//! Prononciation d'un texte, par espeak-ng.
//!
//! La bibliothèque se charge à l'exécution : compiler ne demande pas ses en-têtes. Elle
//! garde tout dans des variables globales, d'où un seul appel à la fois.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::{Mutex, OnceLock, PoisonError};

use libloading::Library;
use unicode_normalization::UnicodeNormalization;

use crate::Outcome;

const LIBRARY: &str = "libespeak-ng.so.1";
/// `AUDIO_OUTPUT_SYNCHRONOUS` : aucun son, on ne veut que la prononciation.
const SILENT: c_int = 2;
/// `espeakINITIALIZE_DONT_EXIT` : une donnée absente ne doit pas arrêter le programme.
const STAY: c_int = 0x8000;
/// `espeakCHARS_UTF8` et `espeakPHONEMES_IPA`.
const UTF8: c_int = 1;
const IPA: c_int = 2;

type Initialize = unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int;
type SetVoice = unsafe extern "C" fn(*const c_char) -> c_int;
type Pronounce =
    unsafe extern "C" fn(*mut *const c_void, c_int, c_int, *mut c_int) -> *const c_char;

struct Espeak {
    set_voice: SetVoice,
    pronounce: Pronounce,
    /// Garde les fonctions ci-dessus en mémoire.
    _library: Library,
}

fn espeak() -> Outcome<&'static Mutex<Espeak>> {
    static ESPEAK: OnceLock<Outcome<Mutex<Espeak>>> = OnceLock::new();
    ESPEAK
        .get_or_init(|| load().map(Mutex::new))
        .as_ref()
        .map_err(Clone::clone)
}

fn load() -> Outcome<Espeak> {
    let detail = |error: libloading::Error| format!("{LIBRARY} : {error}");
    // SAFETY: espeak-ng n'exécute rien au chargement, et les types suivent `speak_lib.h`
    // de la version 1.52, la première à offrir la dernière fonction.
    unsafe {
        let library = Library::new(LIBRARY).map_err(detail)?;
        let initialize: Initialize = *library.get(b"espeak_Initialize\0").map_err(detail)?;
        let set_voice: SetVoice = *library.get(b"espeak_SetVoiceByName\0").map_err(detail)?;
        let pronounce: Pronounce = *library
            .get(b"espeak_TextToPhonemesWithTerminator\0")
            .map_err(detail)?;
        if initialize(SILENT, 0, std::ptr::null(), STAY) < 0 {
            return Err("les données d'espeak-ng sont absentes".to_owned());
        }
        Ok(Espeak {
            set_voice,
            pronounce,
            _library: library,
        })
    }
}

/// Phrases de `text` prononcées dans la langue `voice` d'espeak-ng, comme `fr`.
pub fn phrases(voice: &str, text: &str) -> Outcome<Vec<Vec<i32>>> {
    let voice_name = CString::new(voice).map_err(|error| error.to_string())?;
    // Un octet nul couperait le texte.
    let text = CString::new(text.replace('\0', " ")).map_err(|error| error.to_string())?;
    let espeak = espeak()?.lock().unwrap_or_else(PoisonError::into_inner);
    let mut phrases = Vec::new();
    let mut phrase = String::new();
    // SAFETY: les chaînes finissent par un zéro et vivent jusqu'à la fin de la boucle ; le
    // verrou garantit un seul appel à la fois, et chaque résultat est copié avant le
    // suivant, qui le remplace.
    unsafe {
        if (espeak.set_voice)(voice_name.as_ptr()) != 0 {
            return Err(format!("espeak-ng ne connaît pas la langue {voice}"));
        }
        let mut rest = text.as_ptr().cast::<c_void>();
        while !rest.is_null() {
            let mut end = 0;
            let sounds = (espeak.pronounce)(&raw mut rest, UTF8, IPA, &raw mut end);
            if !sounds.is_null() {
                phrase.push_str(&plain(&CStr::from_ptr(sounds).to_string_lossy()));
            }
            let (mark, last) = mark(end);
            phrase.push_str(mark);
            if last {
                phrases.push(std::mem::take(&mut phrase));
            }
        }
    }
    phrases.push(phrase);
    let codes = |phrase: &String| {
        let letters = phrase.nfd();
        letters
            .map(|letter| u32::from(letter).cast_signed())
            .collect()
    };
    let phrases = phrases.iter().filter(|phrase| !phrase.trim().is_empty());
    Ok(phrases.map(codes).collect())
}

/// Retire les changements de langue, notés « (en)…(fr) », que les voix ne connaissent pas.
fn plain(sounds: &str) -> String {
    let mut inside = false;
    let keep = |letter: &char| {
        match letter {
            '(' => inside = true,
            ')' => {
                inside = false;
                return false;
            }
            _ => {}
        }
        !inside
    };
    sounds.chars().filter(keep).collect()
}

/// Ponctuation d'une fin de proposition, comme Piper l'écrit, et vrai si elle finit la
/// phrase.
fn mark(end: c_int) -> (&'static str, bool) {
    /// La proposition finit une phrase.
    const SENTENCE: c_int = 0x80000;
    let last = end & SENTENCE != 0;
    let mark = match (end & 0x7000, last) {
        (0x2000, _) => "?",
        (0x3000, _) => "!",
        (0x1000, _) => ", ",
        (_, true) => ".",
        _ => " ",
    };
    (mark, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retire_les_changements_de_langue() {
        assert_eq!(plain("lə (en)wˈiːkɛnd(fr) syʁ"), "lə wˈiːkɛnd syʁ");
        assert_eq!(plain("bɔ̃ʒˈuʁ"), "bɔ̃ʒˈuʁ");
    }

    #[test]
    fn garde_la_ponctuation() {
        assert_eq!(mark(0x80000 | 40), (".", true));
        assert_eq!(mark(0x80000 | 0x2000 | 40), ("?", true));
        assert_eq!(mark(0x40000 | 0x1000 | 20), (", ", false));
    }
}
