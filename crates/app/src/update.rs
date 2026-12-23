//! Mises à jour, demandées à un service privilégié de l'image.
//!
//! L'interface tourne sans droits. Elle dépose une demande dans
//! `/run/albertos/requests` ; `albertos-update`, lancé par systemd, la traite et
//! décrit son avancement dans `/run/albertos/update`. Il n'accepte que ces
//! demandes-là, et RAUC vérifie la signature de ce qu'il installe.

use std::fs;
use std::path::{Path, PathBuf};

use albertos_core::Error;
use albertos_core::config::Update;

const FOLDER: &str = "/run/albertos";

/// Avancement d'une mise à jour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Step {
    /// Cet appareil n'a pas le service de mise à jour, comme un PC.
    Unavailable,
    /// Rien n'a encore été cherché.
    #[default]
    Idle,
    /// Recherche en cours.
    Checking,
    /// La version en marche est la dernière.
    Latest,
    /// Une version plus récente attend.
    Available,
    /// Téléchargement en cours.
    Downloading,
    /// Écriture dans l'autre emplacement.
    Installing,
    /// Installée ; un redémarrage l'active.
    Ready,
    /// La dernière demande a échoué.
    Failed,
}

/// État décrit par le service.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// Avancement.
    pub step: Step,
    /// Version trouvée, téléchargée ou installée.
    pub version: String,
    /// Part téléchargée, entre 0 et 1.
    pub progress: f32,
    /// Raison d'un échec.
    pub message: String,
}

/// Demande adressée au service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Chercher une version plus récente.
    Check,
    /// La télécharger et l'installer.
    Install,
    /// Redémarrer l'appareil.
    Restart,
}

/// Accès au service de mise à jour.
#[derive(Debug, Clone)]
pub struct Updater {
    folder: PathBuf,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new(FOLDER)
    }
}

impl Updater {
    /// Utilise le service qui écoute dans `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    fn requests(&self) -> PathBuf {
        self.folder.join("requests")
    }

    /// Lit l'état courant.
    #[must_use]
    pub fn status(&self) -> Status {
        if !self.requests().is_dir() {
            return Status {
                step: Step::Unavailable,
                ..Status::default()
            };
        }
        fs::read_to_string(self.folder.join("update"))
            .map_or_else(|_| Status::default(), |text| parse(&text))
    }

    /// Dépose une demande.
    ///
    /// # Errors
    ///
    /// Échoue si le service n'existe pas sur cet appareil.
    pub fn send(&self, request: Request) -> Result<(), Error> {
        let name = match request {
            Request::Check => "check",
            Request::Install => "install",
            Request::Restart => "restart",
        };
        fs::write(self.requests().join(name), "").map_err(|error| {
            Error::config("Le service de mise à jour ne répond pas").with_source(error)
        })
    }
}

fn parse(text: &str) -> Status {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
            .to_owned()
    };
    let percent: f32 = field("progress").parse().unwrap_or(0.0);
    Status {
        step: match field("step").as_str() {
            "checking" => Step::Checking,
            "latest" => Step::Latest,
            "available" => Step::Available,
            "downloading" => Step::Downloading,
            "installing" => Step::Installing,
            "ready" => Step::Ready,
            "failed" => Step::Failed,
            _ => Step::Idle,
        },
        version: field("version"),
        progress: (percent / 100.0).clamp(0.0, 1.0),
        message: field("message"),
    }
}

/// Écrit pour le service les réglages dont il a besoin, dans le dossier de données.
///
/// # Errors
///
/// Échoue si l'adresse est invalide ou si l'écriture échoue.
pub fn save(folder: &Path, update: &Update) -> Result<(), Error> {
    let url = update.url.trim_end_matches('/');
    // Le service relit cette ligne avec des droits élevés : rien d'ambigu n'y entre.
    let safe = url
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b":/.-_~%".contains(&byte));
    let http = url.starts_with("https://") || url.starts_with("http://");
    if !(url.is_empty() || safe && http) {
        return Err(Error::config(
            "L’adresse des mises à jour doit commencer par http:// ou https://",
        ));
    }
    let nightly = if update.nightly { "yes" } else { "no" };
    fs::write(
        folder.join("update.conf"),
        format!("url={url}\nnightly={nightly}\n"),
    )
    .map_err(|error| Error::config("Réglages de mise à jour non enregistrés").with_source(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suit_le_service() {
        let folder = tempfile::tempdir().unwrap();
        let updater = Updater::new(folder.path());
        assert_eq!(updater.status().step, Step::Unavailable);
        updater.send(Request::Check).unwrap_err();
        fs::create_dir(folder.path().join("requests")).unwrap();
        assert_eq!(updater.status(), Status::default());
        updater.send(Request::Install).unwrap();
        assert!(folder.path().join("requests/install").exists());
        let status = "step=downloading\nversion=1.2.0\nprogress=40\n";
        fs::write(folder.path().join("update"), status).unwrap();
        let status = updater.status();
        assert_eq!(status.step, Step::Downloading);
        assert_eq!(status.version, "1.2.0");
        assert!((status.progress - 0.4).abs() < 0.001);
    }

    #[test]
    fn refuse_une_adresse_ambigue() {
        let folder = tempfile::tempdir().unwrap();
        let of = |url: &str| Update {
            url: url.to_owned(),
            nightly: true,
        };
        save(folder.path(), &of("https://exemple.ca/albertos/")).unwrap();
        let written = fs::read_to_string(folder.path().join("update.conf")).unwrap();
        assert_eq!(written, "url=https://exemple.ca/albertos\nnightly=yes\n");
        save(folder.path(), &of("")).unwrap();
        for url in [
            "ftp://x",
            "https://x/$(reboot)",
            "https://x\nnightly=no",
            "x",
        ] {
            save(folder.path(), &of(url)).unwrap_err();
        }
    }
}
