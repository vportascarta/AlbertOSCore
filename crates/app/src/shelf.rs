//! Page Réglages > Modules : versions, contrats, mises à jour et accords.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use albertos_admin::Backend;
use albertos_admin::store::Offered;
use albertos_core::Error;
use albertos_core::config::Module as Settings;
use albertos_core::reach::{Means, Width};
use albertos_host::{
    Access, Contract, FieldKind, Manifest, SettingKind, State as Condition, Status, Support,
};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, ModuleRow, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::control::Control;

/// Ce que la page sait du magasin.
#[derive(Debug, Default)]
struct Shelf {
    offers: Vec<Offered>,
    /// Raison du dernier échec, ou ce qui vient de réussir.
    message: String,
    searching: bool,
    /// Modules en cours de téléchargement.
    busy: BTreeSet<String>,
}

type Shared = Arc<Mutex<Shelf>>;

thread_local! {
    /// Une seule page, dans le fil de l'interface ; les téléchargements en gardent un clone.
    static SHELF: Shared = Shared::default();
    /// Lignes montrées : les remplacer ferait perdre la position de lecture.
    static SHOWN: RefCell<Vec<ModuleRow>> = const { RefCell::new(Vec::new()) };
}

fn lock(shelf: &Shared) -> MutexGuard<'_, Shelf> {
    shelf.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Relie les boutons de la page.
pub fn connect(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_check_modules({
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            search(&control);
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_nightly_modules({
        let (window, control) = (window.as_weak(), control.clone());
        move |on| {
            if let Err(error) = control.change(|config| config.update.modules = on) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_update_module({
        let (window, control) = (window.as_weak(), control.clone());
        move |id| {
            fetch(&control, id.into());
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_accept_module({
        let (window, control) = (window.as_weak(), control.clone());
        move |id, digest| {
            if let Err(error) = control.accept_module(&id, &digest) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
}

/// Demande au magasin ce qu'il offre ; [`show`] le montre une fois arrivé.
pub fn search(control: &Control) {
    if control.config().update.url.is_empty() {
        return;
    }
    let shelf = SHELF.with(Arc::clone);
    if std::mem::replace(&mut lock(&shelf).searching, true) {
        return;
    }
    let control = control.clone();
    // L'interface tourne dans le contexte de tokio.
    tokio::spawn(async move {
        let found = control.store().await;
        let mut shelf = lock(&shelf);
        shelf.searching = false;
        shelf.message.clear();
        match found {
            Ok(offers) => shelf.offers = offers,
            Err(error) => error.message().clone_into(&mut shelf.message),
        }
    });
}

/// Télécharge la nouvelle version d'un module ; elle attend ensuite un accord.
fn fetch(control: &Control, id: String) {
    let shelf = SHELF.with(Arc::clone);
    if !lock(&shelf).busy.insert(id.clone()) {
        return;
    }
    let control = control.clone();
    tokio::spawn(async move {
        let done = control.install_from_store(&id).await;
        let mut shelf = lock(&shelf);
        shelf.busy.remove(&id);
        shelf.message = done.map_or_else(|error| error.message().to_owned(), |_| String::new());
    });
}

/// Montre l'état des modules ; à appeler chaque seconde quand la page est ouverte.
pub fn show(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let shelf = SHELF.with(Arc::clone);
    let shelf = lock(&shelf);
    let config = control.config();
    let rows = rows(
        control.modules().status(),
        &shelf.offers,
        &config.modules,
        &shelf.busy,
    );
    state.set_modules_configured(!config.update.url.is_empty());
    state.set_modules_nightly(config.update.modules);
    state.set_modules_searching(shelf.searching);
    state.set_modules_message(shelf.message.as_str().into());
    state.set_module_contract(Contract::current().name.into());
    SHOWN.with_borrow_mut(|shown| {
        if *shown != rows {
            shown.clone_from(&rows);
            state.set_modules(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
    });
}

fn rows(
    installed: Vec<Status>,
    offers: &[Offered],
    settings: &BTreeMap<String, Settings>,
    busy: &BTreeSet<String>,
) -> Vec<ModuleRow> {
    let row = |status: Status| {
        let own = &status.identity;
        let version = status.manifest.as_ref().map_or("", |found| &found.version);
        let next = next(&status, offers);
        let settings = settings.get(&status.id);
        let name = status.manifest.as_ref().map(|manifest| &manifest.name);
        let name = name.or_else(|| {
            let known = offers.iter().find(|offer| offer.id == *own);
            known.map(|offer| &offer.name)
        });
        let asks = match (&status.manifest, settings) {
            (Some(manifest), Some(settings)) if waits(settings, &status.digest) => {
                asks(manifest, settings)
            }
            _ => String::new(),
        };
        let condition = match status.state {
            Condition::Loading => tr!("Lecture en cours"),
            Condition::Running => tr!("En marche"),
            Condition::Failed => tr!("En panne"),
            Condition::Waiting if asks.is_empty() => {
                tr!("À autoriser dans la page d’administration")
            }
            Condition::Waiting => tr!("Attend ton accord"),
        };
        let about = if version.is_empty() {
            condition.to_owned()
        } else {
            format!("{} · {condition}", tr!("Version {version}", version))
        };
        let contract = status.contract.as_ref();
        ModuleRow {
            name: name.unwrap_or(&status.id).into(),
            about: about.into(),
            contract: contract.map_or_else(String::new, described).into(),
            supported: contract.is_none_or(|found| found.support == Support::Supported),
            // Le contrat dit déjà pourquoi un module non pris en charge ne marche pas.
            error: match (&status.error, contract) {
                (Some(error), Some(found)) if found.support == Support::Supported => error.into(),
                (Some(error), None) => error.into(),
                _ => "".into(),
            },
            next: next.map_or("", |offer| &offer.version).into(),
            signed: next.is_some_and(|offer| offer.signed),
            notes: next
                .map_or_else(String::new, |offer| lines(&offer.notes))
                .into(),
            busy: busy.contains(own),
            store: own.into(),
            asks: asks.into(),
            id: status.id.as_str().into(),
            digest: status.digest.as_str().into(),
        }
    };
    installed.into_iter().map(row).collect()
}

/// Version plus récente de ce module, que cet appareil sait lire.
#[must_use]
pub fn next<'a>(status: &Status, offers: &'a [Offered]) -> Option<&'a Offered> {
    let version = status.manifest.as_ref().map_or("", |found| &found.version);
    offers.iter().find(|offer| {
        offer.id == status.identity
            && offer.contract.support == Support::Supported
            && numbers(&offer.version) > numbers(version)
    })
}

/// Vrai si une version déjà autorisée a été remplacée par ce fichier.
fn waits(settings: &Settings, digest: &str) -> bool {
    settings.enabled
        && !settings.approved.is_empty()
        && !digest.is_empty()
        && settings.approved != digest
}

/// Dit si le contrat est pris en charge, et sinon quoi mettre à jour.
fn described(contract: &Contract) -> String {
    let contract_name = &contract.name;
    match contract.support {
        Support::Supported => tr!("API {contract}, prise en charge", contract = contract_name),
        Support::Outdated => tr!(
            "API {contract}, non prise en charge : mets ce module à jour",
            contract = contract_name
        ),
        Support::TooNew => tr!(
            "API {contract}, non prise en charge : mets AlbertOS à jour",
            contract = contract_name
        ),
    }
}

/// Ce que demande une nouvelle version, une ligne par point.
fn asks(manifest: &Manifest, settings: &Settings) -> String {
    let mut points = Vec::new();
    let (known, new): (Vec<_>, Vec<_>) = manifest
        .hosts
        .iter()
        .partition(|access| settings.hosts.contains(&access.host));
    let listed = |hosts: &[&Access]| {
        let hosts = hosts.iter().map(|access| match access.why.as_str() {
            "" => place(access),
            why => format!("{} ({})", place(access), why.to_lowercase()),
        });
        hosts.collect::<Vec<_>>().join(", ")
    };
    if !known.is_empty() {
        points.push(tr!("joindre {hosts}", hosts = listed(&known)));
    }
    if !new.is_empty() {
        points.push(tr!(
            "joindre une adresse que tu n’as pas permise : {hosts}",
            hosts = listed(&new)
        ));
    }
    points.extend(manifest.hosts.iter().filter_map(warning));
    if manifest.media.open {
        points.push(tr!("ouvrir des médias quand tu le demandes").to_owned());
    }
    if let Some(source) = &manifest.media.source {
        points.push(tr!("proposer des médias : {title}", title = source.title));
    }
    let mut kinds = manifest.settings.iter().map(|setting| setting.kind);
    let mut fields = manifest.lists.iter().flat_map(|list| &list.fields);
    if kinds.any(|kind| kind == SettingKind::Url)
        || fields.any(|field| field.kind == FieldKind::Url)
    {
        points.push(tr!("joindre l’adresse saisie dans ses réglages").to_owned());
    }
    if manifest.database {
        points.push(tr!(
            "garder des données sur l’appareil, {storage} Mo au plus",
            storage = settings.storage
        ));
    }
    if !manifest.channels.is_empty() {
        let names = manifest.channels.iter().map(|channel| {
            if channel.title.is_empty() {
                channel.name.as_str()
            } else {
                channel.title.as_str()
            }
        });
        let names = names.collect::<Vec<_>>().join(", ");
        points.push(tr!("t’envoyer des notifications : {names}", names));
    }
    let tools = manifest.titles().collect::<Vec<_>>().join(", ");
    if !tools.is_empty() {
        points.push(tr!("offrir ces outils à l’assistant : {tools}", tools));
    }
    if points.is_empty() {
        points.push(tr!("rien de particulier").to_owned());
    }
    lines(&points)
}

/// Adresse d'une règle, sans ses moyens.
fn place(access: &Access) -> String {
    match access.width {
        Some(Width::Secure) => tr!("tout Internet, chiffré").to_owned(),
        Some(Width::Clear) => tr!("tout Internet, non chiffré").to_owned(),
        _ => access.host.split(' ').next().unwrap_or_default().to_owned(),
    }
}

/// Ce qu'une règle large permet ; rien pour un hôte et un port.
fn warning(access: &Access) -> Option<String> {
    let free = access.means.iter().any(|means| *means != Means::Media);
    let text = match (access.width?, free) {
        (Width::Narrow, _) => return None,
        (Width::Device, _) => {
            let host = access.host.split(":*").next().unwrap_or_default();
            return Some(tr!("ATTENTION : joindre tous les services de {host}", host));
        }
        (Width::Secure, false) => {
            tr!(
                "ATTENTION : jouer un média de n’importe quel site, ce qui peut cacher quelques données"
            )
        }
        (Width::Secure, true) => {
            tr!("ATTENTION : envoyer ce qu’il sait à n’importe quel site d’Internet")
        }
        (Width::Clear, false) => {
            tr!("ATTENTION : jouer un média non chiffré, que le réseau peut lire ou changer")
        }
        (Width::Clear, true) => {
            tr!("ATTENTION : envoyer ce qu’il sait sans chiffrement, à n’importe quel site")
        }
    };
    Some(text.to_owned())
}

fn lines(points: &[String]) -> String {
    let points = points.iter().map(|point| format!("• {point}"));
    points.collect::<Vec<_>>().join("\n")
}

/// Nombres d'une version, pour ranger 0.10.0 après 0.9.2.
fn numbers(version: &str) -> Vec<u32> {
    let parts = version.split(['.', '-']);
    parts.filter_map(|part| part.parse().ok()).collect()
}

/// Accepte le fichier d'empreinte `digest`, et permet les adresses qu'il demande.
///
/// # Errors
///
/// Échoue si le fichier a changé depuis qu'il a été montré, ou n'a jamais été autorisé.
pub fn accept(settings: &mut Settings, status: &Status, digest: &str) -> Result<(), Error> {
    let shown = status.digest == digest && waits(settings, digest);
    let Some(manifest) = status.manifest.as_ref().filter(|_| shown) else {
        return Err(Error::config(tr!(
            "Ce module vient de changer : relis ce qu’il demande"
        )));
    };
    for access in &manifest.hosts {
        if !settings.hosts.contains(&access.host) {
            settings.hosts.push(access.host.clone());
        }
    }
    digest.clone_into(&mut settings.approved);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(id: &str, version: &str, digest: &str, contract: &str) -> Status {
        let described = format!(
            r#"{{"id":"{id}","name":"Bus","version":"{version}","database":true,
                "hosts":[{{"host":"a.ca","why":"Lire"}},{{"host":"b.ca"}}]}}"#
        );
        let contract = Contract::new(contract);
        let readable = contract.support == Support::Supported;
        Status {
            id: id.to_owned(),
            identity: id.to_owned(),
            state: if readable {
                Condition::Waiting
            } else {
                Condition::Failed
            },
            error: (!readable).then(|| "refusé".to_owned()),
            contract: Some(contract),
            manifest: readable.then(|| serde_json::from_str(&described).unwrap()),
            digest: digest.to_owned(),
            used: 0,
        }
    }

    fn offer(id: &str, version: &str, contract: &str) -> Offered {
        Offered {
            id: id.to_owned(),
            name: "Bus de ville".to_owned(),
            description: String::new(),
            version: version.to_owned(),
            contract: Contract::new(contract),
            signed: false,
            size: 0,
            notes: vec!["Plus vite".to_owned()],
        }
    }

    fn approved(digest: &str) -> Settings {
        Settings {
            enabled: true,
            approved: digest.to_owned(),
            hosts: vec!["a.ca".to_owned()],
            ..Settings::default()
        }
    }

    #[test]
    fn propose_une_version_plus_recente_que_l_appareil_sait_lire() {
        let current = Contract::current().version;
        let next = |installed: Status, offered: Offered| {
            let rows = rows(
                vec![installed],
                &[offered],
                &BTreeMap::new(),
                &BTreeSet::new(),
            );
            (rows[0].next.to_string(), rows[0].name.to_string())
        };
        let have = || status("a.bus", "0.9.2", "d", &current);
        assert_eq!(next(have(), offer("a.bus", "0.10.0", &current)).0, "0.10.0");
        assert_eq!(next(have(), offer("a.bus", "0.9.2", &current)).0, "");
        assert_eq!(next(have(), offer("a.bus", "0.9.1", &current)).0, "");
        assert_eq!(next(have(), offer("b.bus", "0.10.0", &current)).0, "");
        assert_eq!(next(have(), offer("a.bus", "0.10.0", "9.0.0")).0, "");
        // Un module d'un ancien contrat ne dit plus rien : le magasin donne son nom.
        let old = status("a.bus", "", "", "0.2.0");
        let found = next(old, offer("a.bus", "0.10.0", &current));
        assert_eq!(found, ("0.10.0".to_owned(), "Bus de ville".to_owned()));
        // Installé sous son seul nom, avant les identifiants.
        let mut older = status("bus", "", "", "0.2.0");
        older.identity = "albertos.bus".to_owned();
        let found = next(older, offer("albertos.bus", "0.10.0", &current));
        assert_eq!(found, ("0.10.0".to_owned(), "Bus de ville".to_owned()));
    }

    #[test]
    fn demande_un_accord_pour_le_fichier_montre_seulement() {
        let new = status("a.bus", "2.0.0", "neuf", &Contract::current().version);
        let asked = |settings: Settings| {
            let all = BTreeMap::from([("a.bus".to_owned(), settings)]);
            rows(vec![new.clone()], &[], &all, &BTreeSet::new())[0]
                .asks
                .to_string()
        };
        // Jamais autorisé, retiré ou déjà accepté : rien à accepter d'ici.
        assert_eq!(asked(Settings::default()), "");
        let off = Settings {
            enabled: false,
            ..approved("vieux")
        };
        assert_eq!(asked(off), "");
        assert_eq!(asked(approved("neuf")), "");
        // L'adresse nouvelle est dite à part.
        let shown = asked(approved("vieux"));
        let lines: Vec<&str> = shown.lines().collect();
        assert!(
            lines[0].contains("a.ca (lire)") && !lines[0].contains("b.ca"),
            "{shown}"
        );
        assert!(lines[1].contains("b.ca"), "{shown}");
        assert!(lines[2].contains("10"), "{shown}");

        let mut settings = approved("vieux");
        accept(&mut settings, &new, "autre").unwrap_err();
        assert_eq!(settings, approved("vieux"));
        accept(&mut settings, &new, "neuf").unwrap();
        assert_eq!(settings.approved, "neuf");
        assert_eq!(settings.hosts, ["a.ca", "b.ca"]);
        accept(&mut Settings::default(), &new, "neuf").unwrap_err();
    }
}
