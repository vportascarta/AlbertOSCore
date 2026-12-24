//! Demandes adressées au service privilégié de l'image.
//!
//! L'interface tourne sans droits. Elle dépose un fichier par demande dans
//! `/run/albertos/requests` ; `albertos-system`, lancé par systemd, vérifie son
//! contenu, le traite, et décrit ce qui se passe dans des fichiers voisins.

use std::fs;
use std::path::PathBuf;

use albertos_core::Error;
use albertos_core::config::write_private;
use albertos_i18n::tr;

const FOLDER: &str = "/run/albertos";

/// Accès au service privilégié.
#[derive(Debug, Clone)]
pub struct Helper {
    folder: PathBuf,
}

impl Default for Helper {
    fn default() -> Self {
        Self::new(FOLDER)
    }
}

impl Helper {
    /// Utilise le service qui écoute dans `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    fn requests(&self) -> PathBuf {
        self.folder.join("requests")
    }

    /// Vrai sur un appareil ; un PC se règle dans son propre système.
    #[must_use]
    pub fn is_available(&self) -> bool {
        self.requests().is_dir()
    }

    /// Dépose la demande `name`, avec une ligne `clé=valeur` par réglage.
    ///
    /// # Errors
    ///
    /// Échoue si le service n'existe pas ou si une valeur tient sur plusieurs lignes.
    pub fn ask(&self, name: &str, fields: &[(&str, &str)]) -> Result<(), Error> {
        let missing = || Error::config(tr!("Cet appareil ne se règle pas d’ici"));
        if !self.is_available() {
            return Err(missing());
        }
        let mut content = String::new();
        for (key, value) in fields {
            if value.chars().any(char::is_control) {
                return Err(Error::config(tr!(
                    "Un réglage contient un caractère interdit"
                )));
            }
            content.extend([*key, "=", *value, "\n"]);
        }
        write_private(&self.requests().join(name), content.as_bytes())
            .map_err(|error| missing().with_source(error))
    }

    /// Lit ce que le service dit de `name` ; vide s'il n'a encore rien dit.
    #[must_use]
    pub fn read(&self, name: &str) -> Report {
        Report(fs::read_to_string(self.folder.join(name)).unwrap_or_default())
    }
}

/// Lignes `clé=valeur` écrites par le service.
#[derive(Debug, Clone, Default)]
pub struct Report(String);

impl Report {
    /// Valeur de `key`, vide si elle manque.
    #[must_use]
    pub fn get(&self, key: &str) -> &str {
        self.0
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
    }
}
