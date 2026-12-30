//! Contrat entre AlbertOS et ses modules : celui que lit cet hôte, et celui que suit un module.

use albertos_core::Error;
use albertos_i18n::tr;
use serde::Serialize;

/// Contrat que lit cet hôte, celui de `wit/module.wit`.
const CURRENT: &str = "1.0.0-beta.4";
/// Première version d'AlbertOS qui le lit ; change avec lui.
const SINCE: &str = "0.17.0";
/// Début du nom de ce qu'un module exporte.
const GUEST: &str = "albertos:module/guest@";
/// Dernier contrat dont les fonctions n'étaient pas dans une interface.
const LAST_FLAT: &str = "0.2.0";

/// Ce que cet appareil peut faire d'un contrat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    /// Le module peut tourner.
    Supported,
    /// Le module est trop ancien : il lui faut une nouvelle version.
    Outdated,
    /// AlbertOS est trop ancien : il lui faut une mise à jour.
    TooNew,
}

/// Contrat que suit un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Contract {
    /// Numéro complet, comme `1.0.0-beta.1`.
    pub version: String,
    /// Nom qui se lit, comme « v1.beta1 ».
    pub name: String,
    /// Ce que cet appareil peut en faire.
    pub support: Support,
}

impl Default for Contract {
    fn default() -> Self {
        Self::current()
    }
}

impl Contract {
    /// Contrat que lit cet appareil.
    #[must_use]
    pub fn current() -> Self {
        Self::new(CURRENT)
    }

    /// Première version d'AlbertOS qui lit le contrat actuel. Un appareil d'avant la
    /// v1.beta1 ne connaît que ce numéro, dans la fiche d'un module du magasin.
    #[must_use]
    pub const fn since() -> &'static str {
        SINCE
    }

    /// Contrat de ce numéro ; vide, un module d'avant que les contrats soient notés.
    #[must_use]
    pub fn new(version: &str) -> Self {
        let version = if version.is_empty() {
            LAST_FLAT
        } else {
            version
        };
        Self {
            version: version.to_owned(),
            name: name(version),
            support: match rank(version).cmp(&rank(CURRENT)) {
                std::cmp::Ordering::Equal => Support::Supported,
                std::cmp::Ordering::Less => Support::Outdated,
                std::cmp::Ordering::Greater => Support::TooNew,
            },
        }
    }

    /// Contrat d'un composant, d'après les noms de ce qu'il exporte.
    pub(crate) fn of<'a>(exports: impl Iterator<Item = &'a str>) -> Result<Self, Error> {
        let mut found = None;
        for name in exports {
            if let Some(version) = name.strip_prefix(GUEST) {
                found = Some(version);
            } else if name == "describe" {
                found = Some(LAST_FLAT);
            }
        }
        found
            .map(Self::new)
            .ok_or_else(|| Error::tool(tr!("ce fichier n’est pas un module d’AlbertOS")))
    }

    /// Refuse un contrat que cet hôte ne lit pas, avec une phrase qui dit quoi faire.
    pub(crate) fn check(&self) -> Result<(), Error> {
        match self.support {
            Support::Supported => Ok(()),
            Support::Outdated => Err(Error::tool(tr!(
                "elle suit l’ancienne API {version} : installe sa nouvelle version, ses réglages restent",
                version = self.name
            ))),
            Support::TooNew => Err(Error::tool(tr!(
                "elle suit l’API {version}, trop récente : mets d’abord AlbertOS à jour",
                version = self.name
            ))),
        }
    }
}

/// Ordre d'une version de contrat. Une bêta ne ressemble qu'à elle-même et précède la
/// version finale, dont toutes les suivantes de même majeur se valent.
fn rank(version: &str) -> (u32, u32, u32) {
    let (numbers, beta) = version.split_once("-beta.").unwrap_or((version, ""));
    let mut parts = numbers.split('.').map(|part| part.parse().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    // Avant la v1, chaque mineur est un contrat à part.
    let minor = if major == 0 { minor } else { 0 };
    (major, minor, beta.parse().unwrap_or(u32::MAX))
}

/// Version telle qu'on la lit : « v1.beta1 », « v1 » ou « 0.2 ».
fn name(version: &str) -> String {
    let (numbers, beta) = version.split_once("-beta.").unwrap_or((version, ""));
    let mut parts = numbers.split('.');
    let (major, minor) = (parts.next().unwrap_or("0"), parts.next().unwrap_or("0"));
    match (major, beta) {
        ("0", _) => format!("0.{minor}"),
        (_, "") => format!("v{major}"),
        _ => format!("v{major}.beta{beta}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dit_quoi_faire_d_un_autre_contrat() {
        let of = |name: &str| Contract::of([name, "autre"].into_iter());
        let guest = |version: &str| of(&format!("{GUEST}{version}")).unwrap();
        guest(CURRENT).check().unwrap();
        for (version, name, support) in [
            (CURRENT, "v1.beta4", Support::Supported),
            ("0.3.1", "0.3", Support::Outdated),
            ("1.0.0-beta.0", "v1.beta0", Support::Outdated),
            ("1.0.0-beta.1", "v1.beta1", Support::Outdated),
            ("1.0.0-beta.2", "v1.beta2", Support::Outdated),
            ("1.0.0-beta.3", "v1.beta3", Support::Outdated),
            ("1.0.0-beta.5", "v1.beta5", Support::TooNew),
            ("1.0.0", "v1", Support::TooNew),
            ("2.3.0", "v2", Support::TooNew),
        ] {
            let found = guest(version);
            assert_eq!((found.name.as_str(), found.support), (name, support));
        }
        let message = |contract: Contract| contract.check().unwrap_err().to_string();
        assert!(message(of("describe").unwrap()).contains("ancienne API 0.2"));
        assert!(message(Contract::new("")).contains("ancienne API 0.2"));
        assert!(message(guest("1.0.0-beta.5")).contains("API v1.beta5, trop récente"));
        let other = of("wasi:cli/run@0.2.0").unwrap_err().to_string();
        assert!(other.contains("pas un module"), "{other}");
    }

    #[test]
    fn classe_les_versions_du_contrat() {
        let sorted = [
            "0.2.0",
            "0.3.0",
            "1.0.0-beta.1",
            "1.0.0-beta.2",
            "1.0.0-beta.10",
            "1.0.0",
            "2.0.0",
        ];
        assert!(sorted.windows(2).all(|pair| rank(pair[0]) < rank(pair[1])));
        assert_eq!(rank("1.0.0"), rank("1.4.2"));
        assert_eq!(rank("0.2.0"), rank("0.2.9"));
        // Le numéro écrit ici est bien celui du contrat.
        let contract = include_str!("../../../wit/module.wit");
        assert!(contract.starts_with(&format!("package albertos:module@{CURRENT};")));
    }

    #[test]
    fn chaque_version_porte_son_numero() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../wit/versions");
        let mut versions = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap();
            let version = name.strip_prefix("module-").unwrap().to_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                text.starts_with(&format!("package albertos:module@{version};")),
                "{name}"
            );
            versions.push(version);
        }
        assert!(versions.iter().any(|version| version == CURRENT));
    }
}
