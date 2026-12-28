//! Mises à jour, demandées au service privilégié de l'image.
//!
//! RAUC vérifie la signature de ce qu'il installe et refuse de reculer.

use std::fs;
use std::path::Path;

use albertos_admin::device::{Request, Step, Update as Status};
use albertos_core::Error;
use albertos_core::config::{Channel, Update};
use albertos_core::reminder::{Action, Post, Reminder, Reminders};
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

/// Début de la clé des notifications de mise à jour ; la version suit.
const NOTICES: &str = "albertos/update/";
/// Début de la clé de celles sur les contrats des modules, posées par `albertos-host`.
const MODULES: &str = "albertos/contract/";
/// Heures où une notification peut sonner.
const DAY: std::ops::Range<i8> = 8..22;

/// Vrai si `item` annonce une mise à jour d'AlbertOS ou d'un module.
#[must_use]
pub fn is_notice(item: &Reminder) -> bool {
    item.key.starts_with(NOTICES) || is_module(item)
}

/// Vrai si `item` dit qu'un module ne suit pas le contrat de cet appareil.
#[must_use]
pub fn is_module(item: &Reminder) -> bool {
    item.key.starts_with(MODULES)
}

/// Annonce une fois la version trouvée la nuit, et retire l'annonce d'une version dépassée.
///
/// La recherche a lieu à 3 h 30 : l'annonce attend le jour. Une version qui n'a pas tenu
/// n'est pas proposée de nouveau, et rien n'est dit si la nuit l'installe.
///
/// # Errors
///
/// Échoue si la base n'accepte plus d'écriture.
pub fn announce(
    reminders: &Reminders,
    status: &Status,
    current: &str,
    nightly: bool,
    hour: i8,
) -> Result<(), Error> {
    let found = status.step == Step::Available && status.message.is_empty();
    for item in reminders.list() {
        let Some(version) = item.key.strip_prefix(NOTICES) else {
            continue;
        };
        let replaced = found && version != status.version;
        if replaced || version == current || status.step == Step::Latest {
            reminders.act(item.id, Action::Dismiss)?;
        }
    }
    if !found || nightly || !DAY.contains(&hour) {
        return Ok(());
    }
    let post = Post {
        module: "albertos".to_owned(),
        source: "AlbertOS".to_owned(),
        channel: "update".to_owned(),
        topic: String::new(),
        id: status.version.clone(),
        title: tr!("Mise à jour disponible").to_owned(),
        body: tr!(
            "La version {version} est prête à installer.",
            version = status.version
        ),
        ..Post::default()
    };
    // Déjà vue, même écartée ou avant un redémarrage, elle n'est pas redite.
    reminders.post(post, &Channel::default())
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
    let channel = if update.beta { "beta" } else { "stable" };
    fs::write(
        folder.join("update.conf"),
        format!("url={url}\nnightly={nightly}\nchannel={channel}\n"),
    )
    .map_err(|error| {
        Error::config(tr!("Réglages de mise à jour non enregistrés")).with_source(error)
    })
}

#[cfg(test)]
mod tests {
    use albertos_core::database::Database;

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
    fn annonce_une_version_une_seule_fois() {
        let folder = tempfile::tempdir().unwrap();
        let open = || {
            let (events, _received) = tokio::sync::mpsc::unbounded_channel();
            let database = Database::open(&folder.path().join("history.db")).unwrap();
            Reminders::open(database, events).unwrap()
        };
        let of = |step, version: &str, message: &str| Status {
            step,
            version: version.to_owned(),
            message: message.to_owned(),
            ..Status::default()
        };
        let keys = |reminders: &Reminders| -> Vec<String> {
            let list = reminders.list().into_iter();
            list.filter(is_notice).map(|item| item.key).collect()
        };
        let reminders = open();
        let found = of(Step::Available, "0.11.0", "");
        let refused = of(Step::Available, "0.11.0", "Cette version n’a pas tenu.");
        // La nuit, installée d'elle-même, ou déjà mise en échec : rien à dire.
        announce(&reminders, &found, "0.10.0", false, 3).unwrap();
        announce(&reminders, &found, "0.10.0", true, 9).unwrap();
        announce(&reminders, &refused, "0.10.0", false, 9).unwrap();
        assert_eq!(keys(&reminders), Vec::<String>::new());
        announce(&reminders, &found, "0.10.0", false, 9).unwrap();
        announce(&reminders, &found, "0.10.0", false, 9).unwrap();
        assert_eq!(keys(&reminders), ["albertos/update/0.11.0"]);
        // Écartée, elle ne revient pas, même après un redémarrage.
        reminders
            .act(reminders.list()[0].id, Action::Dismiss)
            .unwrap();
        drop(reminders);
        let reminders = open();
        announce(&reminders, &found, "0.10.0", false, 9).unwrap();
        assert_eq!(keys(&reminders), Vec::<String>::new());
        // Une plus récente la remplace, puis disparaît une fois en marche.
        let newer = of(Step::Available, "0.12.0", "");
        announce(&reminders, &newer, "0.10.0", false, 9).unwrap();
        assert_eq!(keys(&reminders), ["albertos/update/0.12.0"]);
        announce(&reminders, &Status::default(), "0.12.0", false, 9).unwrap();
        assert_eq!(keys(&reminders), Vec::<String>::new());
    }

    #[test]
    fn refuse_une_adresse_ambigue() {
        let folder = tempfile::tempdir().unwrap();
        let of = |url: &str| Update {
            url: url.to_owned(),
            nightly: true,
            beta: url.is_empty(),
            ..Update::default()
        };
        save(folder.path(), &of("https://exemple.ca/albertos/")).unwrap();
        let written = fs::read_to_string(folder.path().join("update.conf")).unwrap();
        assert_eq!(
            written,
            "url=https://exemple.ca/albertos\nnightly=yes\nchannel=stable\n"
        );
        save(folder.path(), &of("")).unwrap();
        let written = fs::read_to_string(folder.path().join("update.conf")).unwrap();
        assert_eq!(written, "url=\nnightly=yes\nchannel=beta\n");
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
