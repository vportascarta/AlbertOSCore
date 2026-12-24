//! Traductions des textes d'AlbertOS.
//!
//! Le français est la langue du code et sert de clé : [`tr!`] y cherche le texte dans la
//! langue de l'appareil, et garde celui du code s'il n'y en a pas. Chaque dossier de
//! `lang/` est une langue, français compris.
//!
//! ```
//! use albertos_i18n::{tr, trn};
//!
//! let name = "Salon";
//! assert_eq!(tr!("connexion {name}", name), "connexion Salon");
//! assert_eq!(trn!(1_u64, "{n} minute", "{n} minutes"), "1 minute");
//! ```
//!
//! Le test `catalogue` échoue s'il en manque un texte ;
//! `ALBERTOS_TRADUCTIONS=1 cargo test -p albertos-i18n` les y ajoute, à traduire.

use std::fmt::{self, Display, Write as _};
use std::sync::atomic::{AtomicUsize, Ordering};

include!(concat!(env!("OUT_DIR"), "/catalogue.rs"));

/// Une langue : un dossier de `lang/`.
#[derive(Debug)]
struct Catalog {
    code: &'static str,
    name: &'static str,
    locale: &'static str,
    /// Signe entre l'unité et les décimales.
    decimal: &'static str,
    zero_is_single: bool,
    /// Traductions, triées par texte du code.
    texts: &'static [(&'static str, &'static str)],
    plurals: &'static [(&'static str, [&'static str; 2])],
    page: &'static str,
}

/// Langue d'affichage : une de celles de `lang/`.
///
/// Celle par défaut est le français, langue des textes du code.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Language {
    /// Rang dans [`CATALOGS`], toujours valable.
    place: usize,
}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Language").field(&self.code()).finish()
    }
}

impl Default for Language {
    fn default() -> Self {
        Self { place: SOURCE }
    }
}

impl Language {
    /// Toutes les langues, par ordre de code.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..CATALOGS.len()).map(|place| Self { place })
    }

    /// Langue d'un code comme `en`, `en-CA` ou `en_US.UTF-8`.
    ///
    /// Une langue sans traduction, permise pour la voix, s'affiche en français.
    #[must_use]
    pub fn from_code(code: &str) -> Self {
        let base = code.split(['-', '_', '.']).next().unwrap_or_default();
        Self::all()
            .find(|language| base.eq_ignore_ascii_case(language.code()))
            .unwrap_or_default()
    }

    fn catalog(self) -> &'static Catalog {
        &CATALOGS[self.place]
    }

    /// Code, comme `fr` : le nom du dossier.
    #[must_use]
    pub fn code(self) -> &'static str {
        self.catalog().code
    }

    /// Nom de la langue, dans cette langue.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.catalog().name
    }

    /// Code complet, comme `fr-CA`, pour écrire dates et nombres dans un navigateur.
    #[must_use]
    pub fn locale(self) -> &'static str {
        self.catalog().locale
    }

    /// Textes de la page d'administration, en JSON : une traduction, ou ses deux formes,
    /// pour chaque texte du code.
    #[must_use]
    pub fn page(self) -> &'static str {
        self.catalog().page
    }

    /// Traduit `text`, ou le rend tel quel s'il n'est pas au catalogue.
    #[must_use]
    pub fn translate(self, text: &str) -> &str {
        let texts = self.catalog().texts;
        texts
            .binary_search_by_key(&text, |(source, _)| source)
            .map_or(text, |place| texts[place].1)
    }

    /// Traduit un texte dont la forme dépend de `count`.
    #[must_use]
    pub fn translate_plural(
        self,
        count: u64,
        one: &'static str,
        other: &'static str,
    ) -> &'static str {
        let find = |language: Self| {
            let plurals = language.catalog().plurals;
            let place = plurals.binary_search_by_key(&one, |(source, _)| source);
            place.ok().map(|place| plurals[place].1)
        };
        // Un texte absent s'affiche en français, avec ses règles.
        let (language, [one, other]) = match find(self) {
            Some(forms) => (self, forms),
            None => (Self::default(), [one, other]),
        };
        if count == 1 || count == 0 && language.catalog().zero_is_single {
            one
        } else {
            other
        }
    }
}

/// Langue de l'appareil : une seule pour tout le programme, quel que soit le fil. Un
/// texte manqué pendant un changement s'affiche dans l'ancienne, sans autre effet.
static CURRENT: AtomicUsize = AtomicUsize::new(SOURCE);

/// Langue d'affichage en vigueur.
#[must_use]
pub fn language() -> Language {
    Language {
        place: CURRENT.load(Ordering::Relaxed),
    }
}

/// Change la langue d'affichage de tout le programme.
pub fn set_language(language: Language) {
    CURRENT.store(language.place, Ordering::Relaxed);
}

/// Écrit un nombre déjà mis en forme avec le signe décimal de la langue.
#[must_use]
pub fn decimal(number: &str) -> String {
    number.replace('.', language().catalog().decimal)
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
        let code = |text: &str| Language::from_code(text).code();
        assert_eq!(code("en_US.UTF-8"), "en");
        assert_eq!(code("pt-BR"), "pt");
        assert_eq!(code("xx"), "fr");
        assert_eq!(Language::default().name(), "Français");
        let hours = |code: &str, count| {
            Language::from_code(code).translate_plural(count, "{n} heure", "{n} heures")
        };
        assert_eq!(hours("fr", 0), "{n} heure");
        assert_eq!(hours("en", 0), "{n} hours");
        assert_eq!(hours("en", 1), "{n} hour");
        // Un texte absent suit la règle du français, dans toutes les langues.
        let absent =
            |count| Language::from_code("en").translate_plural(count, "inconnu", "inconnus");
        assert_eq!((absent(0), absent(2)), ("inconnu", "inconnus"));
        assert_eq!(Language::from_code("en").translate("absent"), "absent");
    }
}
