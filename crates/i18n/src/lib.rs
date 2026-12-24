//! Traductions des textes d'AlbertOS.
//!
//! Le français est la langue du code et sert de clé : [`tr!`] y cherche la traduction
//! dans la langue de l'appareil, et garde le français s'il n'y en a pas.
//!
//! ```
//! use albertos_i18n::{tr, trn};
//!
//! let name = "Salon";
//! assert_eq!(tr!("connexion {name}", name), "connexion Salon");
//! assert_eq!(trn!(1_u64, "{n} minute", "{n} minutes"), "1 minute");
//! ```
//!
//! Les catalogues sont dans `lang/`. Le test `catalogue` échoue s'il en manque un texte ;
//! `ALBERTOS_TRADUCTIONS=1 cargo test -p albertos-i18n` les y ajoute, à traduire.

use std::borrow::Cow;
use std::fmt::{Display, Write as _};
use std::sync::atomic::{AtomicU8, Ordering};

include!(concat!(env!("OUT_DIR"), "/catalogue.rs"));

/// Langue d'affichage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    /// Français, langue des textes du code.
    #[default]
    French,
    /// Anglais.
    English,
}

impl Language {
    /// Toutes les langues, dans l'ordre où on les propose.
    pub const ALL: [Self; 2] = [Self::French, Self::English];

    /// Langue d'un code comme `en`, `en-CA` ou `en_US.UTF-8`.
    ///
    /// Une langue sans traduction, permise pour la voix, s'affiche en français.
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        let base = code.split(['-', '_', '.']).next().unwrap_or_default();
        if base.eq_ignore_ascii_case("en") {
            Self::English
        } else {
            Self::French
        }
    }

    /// Code à deux lettres.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::French => "fr",
            Self::English => "en",
        }
    }

    /// Nom de la langue, dans cette langue.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::French => "Français",
            Self::English => "English",
        }
    }

    /// Traduit `text`, ou le rend tel quel s'il n'est pas au catalogue.
    #[must_use]
    pub fn translate(self, text: &str) -> &str {
        let table = match self {
            Self::French => return text,
            Self::English => EN,
        };
        table
            .binary_search_by_key(&text, |(source, _)| source)
            .map_or(text, |place| table[place].1)
    }

    /// Textes de la page d'administration, en JSON : une traduction, ou ses deux formes,
    /// pour chaque texte français. Vide en français.
    #[must_use]
    pub const fn page(self) -> &'static str {
        match self {
            Self::French => "{}",
            Self::English => EN_PAGE,
        }
    }

    /// Traduit un texte dont la forme dépend de `count`.
    #[must_use]
    pub fn translate_plural(
        self,
        count: u64,
        one: &'static str,
        other: &'static str,
    ) -> &'static str {
        // Zéro est singulier en français, pluriel en anglais.
        let ([one, other], single) = match self {
            Self::French => ([one, other], count < 2),
            Self::English => {
                let place = EN_PLURALS.binary_search_by_key(&one, |(source, _)| source);
                match place {
                    Ok(place) => (EN_PLURALS[place].1, count == 1),
                    Err(_absent) => ([one, other], count < 2),
                }
            }
        };
        if single { one } else { other }
    }
}

/// Langue de l'appareil : une seule pour tout le programme, quel que soit le fil. Un
/// texte manqué pendant un changement s'affiche dans l'ancienne, sans autre effet.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Langue d'affichage en vigueur.
#[must_use]
pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::English,
        _ => Language::French,
    }
}

/// Change la langue d'affichage de tout le programme.
pub fn set_language(language: Language) {
    let value = match language {
        Language::French => 0,
        Language::English => 1,
    };
    CURRENT.store(value, Ordering::Relaxed);
}

/// Écrit un nombre déjà mis en forme avec la virgule ou le point de la langue.
#[must_use]
pub fn decimal(number: &str) -> Cow<'_, str> {
    match language() {
        Language::French => Cow::Owned(number.replace('.', ",")),
        Language::English => Cow::Borrowed(number),
    }
}

/// Traduit un texte connu seulement à l'exécution, comme celui d'un service du système.
///
/// Les textes possibles sont déclarés avec [`mark!`].
#[must_use]
pub fn translate(text: &str) -> &str {
    language().translate(text)
}

/// Traduit un texte ; ses `{valeurs}` sont données ensuite, par leur nom.
///
/// Rend un `&'static str` sans valeur, et une `String` avec.
#[macro_export]
macro_rules! tr {
    ($text:literal $(,)?) => {
        $crate::language().translate($text)
    };
    ($text:literal, $($name:ident $(= $value:expr)?),+ $(,)?) => {
        $crate::_private::fill(
            $crate::language().translate($text),
            &[$((stringify!($name), &$crate::_value!($name $(= $value)?))),+],
        )
    };
}

/// Traduit un texte au singulier ou au pluriel ; `{n}` y vaut le nombre donné.
#[macro_export]
macro_rules! trn {
    ($count:expr, $one:literal, $other:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {{
        let count = u64::from($count);
        $crate::_private::fill(
            $crate::language().translate_plural(count, $one, $other),
            &[("n", &count) $(, (stringify!($name), &$crate::_value!($name $(= $value)?)))*],
        )
    }};
}

/// Met un texte au catalogue sans le traduire encore, pour une constante.
#[macro_export]
macro_rules! mark {
    ($text:literal) => {
        $text
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! _value {
    ($name:ident) => {
        $name
    };
    ($name:ident = $value:expr) => {
        $value
    };
}

#[doc(hidden)]
pub mod _private {
    pub use super::fill;
}

/// Remplace chaque `{nom}` de `text` par sa valeur ; un nom inconnu reste écrit.
#[doc(hidden)]
#[must_use]
pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut filled = String::with_capacity(text.len() + 16 * values.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        filled.push_str(before);
        let found = after.split_once('}').and_then(|(name, after)| {
            let (_, value) = values.iter().find(|(known, _)| *known == name)?;
            Some((value, after))
        });
        if let Some((value, after)) = found {
            write!(filled, "{value}").expect("écrire dans une chaîne n'échoue pas");
            rest = after;
        } else {
            filled.push('{');
            rest = after;
        }
    }
    filled.push_str(rest);
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remplit_par_nom_sans_relire_les_valeurs() {
        let values: &[(&str, &dyn Display)] = &[("a", &"{b}"), ("b", &2)];
        assert_eq!(fill("{b} {a} {c} {", values), "2 {b} {c} {");
    }

    #[test]
    fn choisit_la_langue_et_le_nombre() {
        assert_eq!(Language::from_code("en_US.UTF-8"), Language::English);
        assert_eq!(Language::from_code("es"), Language::French);
        let forms = |language: Language, count| {
            language.translate_plural(count, "inconnu {n}", "inconnus {n}")
        };
        assert_eq!(forms(Language::French, 0), "inconnu {n}");
        assert_eq!(forms(Language::English, 2), "inconnus {n}");
        assert_eq!(Language::English.translate("absent"), "absent");
    }
}
