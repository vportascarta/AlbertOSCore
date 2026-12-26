//! Mises à jour, demandées au service privilégié de l'image.
//!
//! RAUC vérifie la signature de ce qu'il installe et refuse de reculer.

use std::fs;
use std::path::Path;

use albertos_admin::device::{Request, Step, Update as Status};
use albertos_core::Error;
use albertos_core::config::Update;
use albertos_i18n::{mark, tr, translate};

use crate::helper::{Helper, Report};

/// État courant de la mise à jour.
#[must_use]
pub fn status(helper: &Helper) -> Status {
    if helper.is_available() {
        parse(&helper.read("update"))
    } else {
        Status {
            step: Step::Unavailable,
            ..Status::default()
        }
    }
}

/// Dépose une demande.
///
/// # Errors
///
/// Échoue si le service n'existe pas sur cet appareil, ou s'il écrit une mise à jour
/// qu'un arrêt couperait.
pub fn send(helper: &Helper, request: Request) -> Result<(), Error> {
    let name = match request {
        Request::Check => "check",
        Request::Install => "install",
        Request::Restart => "restart",
        Request::Shutdown => "shutdown",
    };
    let stops = matches!(request, Request::Restart | Request::Shutdown);
    if stops && status(helper).step == Step::Installing {
        return Err(Error::config(tr!(
            "Une mise à jour s’installe. Attends qu’elle soit finie."
        )));
    }
    helper.ask(name, &[])
}

/// Messages écrits par `albertos-system`, traduits à la lecture.
const _: [&str; 9] = [
    mark!("Adresse des mises à jour invalide."),
    mark!("Aucune adresse de mise à jour."),
    mark!("Serveur de mises à jour injoignable."),
    mark!("Le serveur annonce une version invalide."),
    mark!("La mise à jour de la clé USB n’est pas signée pour cet appareil."),
    mark!("Cette version n’a pas tenu au dernier essai."),
    mark!("Le fichier reçu n’est pas la version annoncée."),
    mark!("La mise à jour a été refusée."),
    mark!("Le téléchargement a échoué."),
];

fn parse(report: &Report) -> Status {
    let field = |name: &str| report.get(name).to_owned();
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
        message: translate(report.get("message")).to_owned(),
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
        return Err(Error::config(tr!(
            "L’adresse des mises à jour doit commencer par http:// ou https://"
        )));
    }
    let nightly = if update.nightly { "yes" } else { "no" };
    fs::write(
        folder.join("update.conf"),
        format!("url={url}\nnightly={nightly}\n"),
    )
    .map_err(|error| {
        Error::config(tr!("Réglages de mise à jour non enregistrés")).with_source(error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suit_le_service() {
        let folder = tempfile::tempdir().unwrap();
        let helper = Helper::new(folder.path());
        assert_eq!(status(&helper).step, Step::Unavailable);
        send(&helper, Request::Check).unwrap_err();
        fs::create_dir(folder.path().join("requests")).unwrap();
        assert_eq!(status(&helper), Status::default());
        send(&helper, Request::Install).unwrap();
        assert!(folder.path().join("requests/install").exists());
        helper.ask("clock", &[("a", "b\nc")]).unwrap_err();
        let text = "step=downloading\nversion=1.2.0\nprogress=40\n";
        fs::write(folder.path().join("update"), text).unwrap();
        let status = status(&helper);
        assert_eq!(status.step, Step::Downloading);
        assert_eq!(status.version, "1.2.0");
        assert!((status.progress - 0.4).abs() < 0.001);
        send(&helper, Request::Restart).unwrap();
        // Couper le courant pendant l'écriture laisserait une version à moitié installée.
        fs::write(folder.path().join("update"), "step=installing\n").unwrap();
        send(&helper, Request::Shutdown).unwrap_err();
        assert!(!folder.path().join("requests/shutdown").exists());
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
