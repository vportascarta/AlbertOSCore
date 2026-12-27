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
type Pronounce = unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char;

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
    // SAFETY: espeak-ng n'exécute rien au chargement, et les types suivent `speak_lib.h`,
    // inchangés pour ces trois fonctions depuis la version 1.49.
    unsafe {
        let library = Library::new(LIBRARY).map_err(detail)?;
        let initialize: Initialize = *library.get(b"espeak_Initialize\0").map_err(detail)?;
        let set_voice: SetVoice = *library.get(b"espeak_SetVoiceByName\0").map_err(detail)?;
        let pronounce: Pronounce = *library.get(b"espeak_TextToPhonemes\0").map_err(detail)?;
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
    let espeak = espeak()?.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: le nom finit par un zéro, et le verrou garantit un seul appel à la fois.
    if unsafe { (espeak.set_voice)(voice_name.as_ptr()) } != 0 {
        return Err(format!("espeak-ng ne connaît pas la langue {voice}"));
    }
    let mut phrases = Vec::new();
    let mut phrase = String::new();
    for (clause, mark, last) in clauses(text) {
        phrase.push_str(&plain(&espeak.pronounce(clause)?));
        phrase.push_str(mark);
        if last {
            phrases.push(std::mem::take(&mut phrase));
        }
    }
    phrases.push(phrase);
    let codes = |phrase: &String| {
        let letters = phrase.nfd();
        letters
            .map(|letter| u32::from(letter).cast_signed())
            .collect()
    };
    let spoken = |phrase: &&String| phrase.chars().any(char::is_alphabetic);
    Ok(phrases.iter().filter(spoken).map(codes).collect())
}

impl Espeak {
    fn pronounce(&self, clause: &str) -> Outcome<String> {
        // Un octet nul couperait le texte.
        let text = CString::new(clause.replace('\0', " ")).map_err(|error| error.to_string())?;
        let mut rest = text.as_ptr().cast::<c_void>();
        let mut sounds = String::new();
        // Selon sa version, espeak-ng rend tout d'un coup ou s'arrête en chemin.
        while !rest.is_null() {
            // SAFETY: `text` finit par un zéro et vit jusqu'à la fin de la boucle ; le
            // résultat est copié avant l'appel suivant, qui le remplace.
            unsafe {
                let part = (self.pronounce)(&raw mut rest, UTF8, IPA);
                if !part.is_null() {
                    sounds.push_str(&CStr::from_ptr(part).to_string_lossy());
                }
            }
        }
        Ok(sounds)
    }
}

/// Découpe un texte en propositions : ce qui se prononce, la ponctuation à la manière de
/// Piper, et vrai si elle finit la phrase. espeak-ng, lui, laisse la ponctuation de côté.
fn clauses(text: &str) -> Vec<(&str, &'static str, bool)> {
    let mut clauses = Vec::new();
    let mut start = 0;
    let mut letters = text.char_indices().peekable();
    while let Some((place, letter)) = letters.next() {
        let (mark, last) = match letter {
            '?' => ("?", true),
            '!' => ("!", true),
            '.' | '…' => (".", true),
            ',' => (", ", false),
            ';' => ("; ", false),
            ':' => (": ", false),
            _ => continue,
        };
        // « 18,5 », « 14:05 » ou « albertos.local » ne sont pas des pauses.
        let closed = |letter: char| letter.is_whitespace() || "»”\"')]?!.…".contains(letter);
        if letters.peek().is_some_and(|(_, next)| !closed(*next)) {
            continue;
        }
        let clause = &text[start..place];
        if letter == '.' && is_short(clause) {
            continue;
        }
        clauses.push((clause, mark, last));
        start = place + letter.len_utf8();
    }
    clauses.push((&text[start..], " ", false));
    clauses.retain(|(clause, ..)| clause.chars().any(char::is_alphanumeric));
    clauses
}

/// Vrai si le dernier mot est une abréviation, comme dans « M. Tremblay » ou « Dr. No ».
fn is_short(clause: &str) -> bool {
    let word = clause
        .rsplit(|letter: char| !letter.is_alphanumeric())
        .next();
    word.is_some_and(|word| {
        (1..=2).contains(&word.chars().count()) && word.starts_with(char::is_uppercase)
    })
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
        assert_eq!(
            clauses("Bonjour, ça va ? « Oui ! » M. Côté dit : 18,5 à 14:05… Fini"),
            [
                ("Bonjour", ", ", false),
                (" ça va ", "?", true),
                (" « Oui ", "!", true),
                (" » M. Côté dit ", ": ", false),
                (" 18,5 à 14:05", ".", true),
                (" Fini", " ", false),
            ]
        );
        assert!(clauses(" … ! ").is_empty());
    }

    /// Sur un poste sans espeak-ng, il n'y a rien à essayer.
    #[test]
    fn prononce_phrase_par_phrase() {
        let Ok(phrases) = phrases("fr", "Bonjour, ça va ? Il fait 18,5 degrés.") else {
            return;
        };
        let phrases: Vec<String> = phrases
            .iter()
            .map(|phrase| {
                let letters = phrase.iter().map(|code| code.cast_unsigned());
                letters.filter_map(char::from_u32).collect()
            })
            .collect();
        assert_eq!(phrases.len(), 2, "{phrases:?}");
        assert!(
            phrases[0].contains(", ") && phrases[0].ends_with('?'),
            "{phrases:?}"
        );
        assert!(phrases[1].ends_with('.'), "{phrases:?}");
    }
}
