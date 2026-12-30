//! Modules et magasin : versions, contrats, mises à jour et accords.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use albertos_admin::Backend;
use albertos_admin::store::Offered;
use albertos_core::Error;
use albertos_core::config::Module as Settings;
use albertos_core::reach::{Means, Width, allows};
use albertos_host::{
    Access, Contract, FieldKind, Level, Manifest, Permission, SettingKind, Status, Support,
};
use albertos_i18n::tr;

use slint::Image;

use crate::control::Control;
use crate::view::decode_bytes;

/// Ce que l'écran sait du magasin.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    /// Modules offerts, tels que lus la dernière fois.
    pub offers: Vec<Offered>,
    /// Raison du dernier échec.
    pub message: String,
    /// Vrai pendant une lecture.
    pub searching: bool,
    /// Modules en cours de téléchargement.
    pub busy: BTreeSet<String>,
    /// Images demandées, vides tant qu'elles n'arrivent pas.
    images: BTreeMap<String, Arc<[u8]>>,
}

type Shared = Arc<Mutex<Shelf>>;

thread_local! {
    /// Une seule page, dans le fil de l'interface ; les téléchargements en gardent un clone.
    static SHELF: Shared = Shared::default();
    /// Images déjà décodées.
    static PICTURES: RefCell<BTreeMap<String, Image>> = RefCell::default();
}

fn lock(shelf: &Shared) -> MutexGuard<'_, Shelf> {
    shelf.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ce que l'on sait du magasin à cet instant.
#[must_use]
pub fn look() -> Shelf {
    let shelf = SHELF.with(Arc::clone);
    let shelf = lock(&shelf);
    shelf.clone()
}

/// Demande au magasin ce qu'il offre ; [`look`] le rend une fois arrivé.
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

/// Image `file` du magasin, demandée la première fois ; rien tant qu'elle n'est pas là.
pub fn picture(control: &Control, file: &str) -> Option<Image> {
    if let Some(known) = PICTURES.with_borrow(|known| known.get(file).cloned()) {
        return Some(known);
    }
    let shelf = SHELF.with(Arc::clone);
    let kept = lock(&shelf).images.get(file).cloned();
    if let Some(content) = kept {
        let image = decode_bytes(&content).ok()?;
        PICTURES.with_borrow_mut(|known| known.insert(file.to_owned(), image.clone()));
        return Some(image);
    }
    lock(&shelf).images.insert(file.to_owned(), Arc::from([]));
    let (control, file) = (control.clone(), file.to_owned());
    tokio::spawn(async move {
        // Une image absente laisse la page sans elle.
        if let Ok(content) = control.store_image(&file).await {
            lock(&shelf).images.insert(file, content.into());
        }
    });
    None
}

/// Image déjà arrivée, sinon une image vide.
#[must_use]
pub fn shown(file: &str) -> Image {
    PICTURES.with_borrow(|known| known.get(file).cloned().unwrap_or_default())
}

/// Télécharge un module, ou sa nouvelle version. Il attend ensuite un accord, sauf si la
/// personne l'a donné en lisant ce qu'il demande.
pub fn fetch(control: &Control, id: String, agreed: bool) {
    let shelf = SHELF.with(Arc::clone);
    if !lock(&shelf).busy.insert(id.clone()) {
        return;
    }
    let control = control.clone();
    tokio::spawn(async move {
        let done = control.install_from_store(&id, agreed).await;
        let mut shelf = lock(&shelf);
        shelf.busy.remove(&id);
        shelf.message = done.map_or_else(|error| error.message().to_owned(), |_| String::new());
    });
}

/// Ce que demande une version qui attend un accord ; vide si elle n'en attend pas.
#[must_use]
pub fn asked(status: &Status, settings: Option<&Settings>) -> String {
    match (&status.manifest, settings) {
        (Some(manifest), Some(settings)) if waits(settings, &status.digest) => {
            asks(manifest, settings)
        }
        _ => String::new(),
    }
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
#[must_use]
pub fn described(contract: &Contract) -> String {
    let contract_name = &contract.name;
    match contract.support {
        Support::Supported => tr!("API {contract}, prise en charge", contract = contract_name),
        Support::Outdated => tr!(
            "API {contract}, non prise en charge : mets cette application à jour",
            contract = contract_name
        ),
        Support::TooNew => tr!(
            "API {contract}, non prise en charge : mets AlbertOS à jour",
            contract = contract_name
        ),
    }
}

/// Ce que demande un module, une ligne par point.
#[must_use]
pub fn asks(manifest: &Manifest, settings: &Settings) -> String {
    let mut points = Vec::new();
    let (known, new): (Vec<_>, Vec<_>) = manifest
        .hosts
        .iter()
        // Rien n'a encore été permis à un module qu'on installe : tout y est nouveau.
        .partition(|access| settings.approved.is_empty() || allows(&settings.hosts, &access.host));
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
    if manifest.keeps() {
        points.push(tr!(
            "garder des données sur l’appareil, {storage} Mo au plus",
            storage = settings.storage
        ));
    }
    let personal = [
        Permission::Location,
        Permission::Credentials,
        Permission::Background,
    ];
    for wish in personal.iter().filter_map(|one| manifest.wish(*one)) {
        // Elle ne s'accorde pas avec le module : il la demandera.
        let later = wish.optional.then(|| tr!("facultatif").to_owned());
        let why = Some(wish.why.to_lowercase()).filter(|why| !why.is_empty());
        let notes: Vec<String> = why.into_iter().chain(later).collect();
        let title = match (wish.name, wish.level) {
            (Permission::Location, Level::Exact) => tr!("adresse exacte de la maison").to_owned(),
            (Permission::Location, Level::City) => tr!("ville de la maison").to_owned(),
            _ => wish.name.title().to_lowercase(),
        };
        points.push(if notes.is_empty() {
            title
        } else {
            format!("{title} ({})", notes.join(", "))
        });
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
#[must_use]
pub fn place(access: &Access) -> String {
    match access.width {
        Some(Width::Secure) => tr!("tout Internet, chiffré").to_owned(),
        Some(Width::Clear) => tr!("tout Internet, non chiffré").to_owned(),
        _ => access.host.split(' ').next().unwrap_or_default().to_owned(),
    }
}

/// Ce qu'une règle large permet ; rien pour un hôte et un port.
#[must_use]
pub fn warning(access: &Access) -> Option<String> {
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

/// Une liste, un point par ligne.
#[must_use]
pub fn lines(points: &[String]) -> String {
    let points = points.iter().map(|point| format!("• {point}"));
    points.collect::<Vec<_>>().join("\n")
}

/// Rang d'une version : 0.10.0 après 0.9.2, et une bêta avant la version qu'elle annonce.
pub(crate) fn numbers(version: &str) -> (Vec<u32>, bool, Vec<u32>) {
    let (core, early) = version.split_once('-').unwrap_or((version, ""));
    let read = |text: &str| {
        text.split('.')
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    (read(core), early.is_empty(), read(early))
}

/// Permet les adresses `asked`. Une adresse permise en entier avant que chaque permission ait
/// les siennes ne garde que ce qui est demandé maintenant.
pub(crate) fn permit(hosts: &mut Vec<String>, asked: &[Access]) {
    for access in asked {
        let whole = access.host.split(' ').next().unwrap_or_default();
        hosts.retain(|host| host != whole);
    }
    for access in asked {
        if !hosts.contains(&access.host) {
            hosts.push(access.host.clone());
        }
    }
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
            "Cette application vient de changer : relis ce qu’elle demande"
        )));
    };
    permit(&mut settings.hosts, &manifest.hosts);
    digest.clone_into(&mut settings.approved);
    Ok(())
}

#[cfg(test)]
mod tests {
    use albertos_host::State as Condition;

    use super::*;

    #[test]
    fn une_beta_vient_avant_sa_version() {
        let order = [
            "0.9.2",
            "0.10.0-beta.2",
            "0.10.0-beta.11",
            "0.10.0",
            "1.0.0",
        ];
        assert!(order.is_sorted_by(|a, b| numbers(a) < numbers(b)));
    }

    fn status(id: &str, version: &str, digest: &str, contract: &str) -> Status {
        let described = format!(
            r#"{{"id":"{id}","name":"Bus","version":"{version}","permissions":[
                {{"name":"http","hosts":[{{"host":"a.ca","why":"Lire"}},"b.ca"]}},
                {{"name":"database"}}]}}"#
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
            manifest: readable.then(|| Manifest::parse(&described, "fr").unwrap()),
            digest: digest.to_owned(),
            used: 0,
            uses: BTreeMap::new(),
        }
    }

    fn offer(id: &str, version: &str, contract: &str) -> Offered {
        Offered {
            id: id.to_owned(),
            name: "Bus de ville".to_owned(),
            version: version.to_owned(),
            contract: Contract::new(contract),
            notes: vec!["Plus vite".to_owned()],
            ..Offered::default()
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
            super::next(&installed, &[offered])
                .map_or_else(String::new, |offer| offer.version.clone())
        };
        let have = || status("a.bus", "0.9.2", "d", &current);
        assert_eq!(next(have(), offer("a.bus", "0.10.0", &current)), "0.10.0");
        assert_eq!(next(have(), offer("a.bus", "0.9.2", &current)), "");
        assert_eq!(next(have(), offer("a.bus", "0.9.1", &current)), "");
        assert_eq!(next(have(), offer("b.bus", "0.10.0", &current)), "");
        assert_eq!(next(have(), offer("a.bus", "0.10.0", "9.0.0")), "");
        // Un module d'un ancien contrat ne dit plus rien.
        let old = status("a.bus", "", "", "0.2.0");
        assert_eq!(next(old, offer("a.bus", "0.10.0", &current)), "0.10.0");
        // Installé sous son seul nom, avant les identifiants.
        let mut older = status("bus", "", "", "0.2.0");
        older.identity = "albertos.bus".to_owned();
        assert_eq!(
            next(older, offer("albertos.bus", "0.10.0", &current)),
            "0.10.0"
        );
    }

    #[test]
    fn demande_un_accord_pour_le_fichier_montre_seulement() {
        let new = status("a.bus", "2.0.0", "neuf", &Contract::current().version);
        let asked = |settings: Settings| super::asked(&new, Some(&settings));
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
        assert_eq!(settings.hosts, ["a.ca http", "b.ca http"]);
        accept(&mut Settings::default(), &new, "neuf").unwrap_err();
    }
}
