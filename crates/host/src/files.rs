//! Dossier privé d'un module : des fichiers sans sous-dossier, dans une place limitée.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Nom du dossier, à côté de la base du module.
const FOLDER: &str = "files";
/// Taille d'un fichier.
pub(crate) const MAX_FILE: usize = 16 * 1024 * 1024;
/// Fichiers d'un module.
const MAX_FILES: usize = 2_000;
/// Longueur d'un nom.
const MAX_NAME: usize = 100;
/// Fichier en cours d'écriture : son nom ne peut pas être celui d'un module.
const TEMPORARY: &str = ".partiel";

/// Échec d'une opération.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    Full,
    Missing,
    Other(String),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Missing,
            // L'erreur du système cite le chemin : le module n'a pas à le connaître.
            ErrorKind::StorageFull => Self::Full,
            kind => Self::Other(kind.to_string()),
        }
    }
}

/// Dossier d'un seul module.
#[derive(Debug, Clone)]
pub(crate) struct Folder {
    /// Dossier du module, base comprise.
    home: PathBuf,
    /// Place accordée, en octets.
    most: u64,
}

impl Folder {
    pub(crate) fn new(home: PathBuf, most: u64) -> Self {
        Self { home, most }
    }

    fn folder(&self) -> PathBuf {
        self.home.join(FOLDER)
    }

    fn path(&self, name: &str) -> Result<PathBuf, Failure> {
        if is_name(name) {
            Ok(self.folder().join(name))
        } else {
            Err(Failure::Other("name".to_owned()))
        }
    }

    pub(crate) fn list(&self) -> Result<Vec<(String, u64)>, Failure> {
        let entries = match fs::read_dir(self.folder()) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str().filter(|name| is_name(name)) {
                found.push((name.to_owned(), entry.metadata()?.len()));
            }
        }
        found.sort_unstable();
        Ok(found)
    }

    pub(crate) fn read(&self, name: &str) -> Result<Vec<u8>, Failure> {
        Ok(fs::read(self.path(name)?)?)
    }

    pub(crate) fn delete(&self, name: &str) -> Result<(), Failure> {
        Ok(fs::remove_file(self.path(name)?)?)
    }

    /// Écrit tout le fichier, ou n'y touche pas.
    pub(crate) fn write(&self, name: &str, data: &[u8]) -> Result<(), Failure> {
        let path = self.path(name)?;
        if data.len() > MAX_FILE {
            return Err(Failure::Full);
        }
        let others = self.list()?;
        let known = others.iter().any(|(other, _)| other == name);
        if !known && others.len() >= MAX_FILES {
            return Err(Failure::Full);
        }
        let others = others.iter().filter(|(other, _)| other != name);
        let used: u64 = others.map(|(_, size)| size).sum();
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if used.saturating_add(size) > self.most {
            return Err(Failure::Full);
        }
        fs::create_dir_all(self.folder())?;
        let temporary = self.folder().join(TEMPORARY);
        let written = fs::File::create(&temporary).and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()?;
            fs::rename(&temporary, &path)
        });
        if written.is_err() {
            drop(fs::remove_file(&temporary));
        }
        Ok(written?)
    }
}

/// Place prise par les fichiers du module dont le dossier est `home`, en octets.
pub(crate) fn used(home: &Path) -> u64 {
    let entries = fs::read_dir(home.join(FOLDER)).into_iter().flatten();
    let sizes = entries.flatten().filter_map(|entry| entry.metadata().ok());
    sizes.map(|file| file.len()).sum()
}

/// Efface tous les fichiers du module dont le dossier est `home`.
pub(crate) fn erase(home: &Path) -> std::io::Result<()> {
    match fs::remove_dir_all(home.join(FOLDER)) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Un nom sans dossier, qui ne remonte nulle part et ne se cache pas.
fn is_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_module_ne_sort_pas_de_son_dossier() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("settings.toml"), "secret").unwrap();
        let folder = Folder::new(home.path().to_owned(), 1_000);
        for name in [
            "../settings.toml",
            "/etc/passwd",
            "",
            ".",
            "..",
            ".partiel",
            "a/b",
            "é",
        ] {
            assert!(
                matches!(folder.read(name), Err(Failure::Other(_))),
                "{name}"
            );
            folder.write(name, b"x").unwrap_err();
            folder.delete(name).unwrap_err();
        }
        assert_eq!(folder.list().unwrap(), []);
    }

    #[test]
    fn garde_l_ancien_fichier_quand_la_place_manque() {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::new(home.path().to_owned(), 10);
        folder.write("a.txt", b"12345678").unwrap();
        // Remplacer ne compte pas deux fois.
        folder.write("a.txt", b"123456789").unwrap();
        assert_eq!(folder.write("b.txt", b"12"), Err(Failure::Full));
        assert_eq!(folder.write("a.txt", b"12345678901"), Err(Failure::Full));
        assert_eq!(folder.read("a.txt").unwrap(), b"123456789");
        assert_eq!(folder.list().unwrap(), [("a.txt".to_owned(), 9)]);
        assert_eq!(used(home.path()), 9);
        folder.delete("a.txt").unwrap();
        assert_eq!(folder.read("a.txt"), Err(Failure::Missing));
        erase(home.path()).unwrap();
        erase(home.path()).unwrap();
    }
}
