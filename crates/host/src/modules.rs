use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use albertos_core::config::{
    Channel, Config, Consent, Grant, Module as Settings, Position, Secret, ToolMode,
};
use albertos_core::journal::{Journal, Kind};
use albertos_core::people::{Who, base_of, copy_for, owner_of};
use albertos_core::provider::ToolSpec;
use albertos_core::reach::Reach;
use albertos_core::reminder::{Post, Reminders};
use albertos_core::theme;
use albertos_core::tool::{ToolOutput, ToolProvider};
use albertos_core::vault::{Kind as Sort, Vault};
use albertos_core::widget::{Action, CONSENT, Tone, Widget};
use albertos_core::{Error, Event, clock};
use albertos_i18n::tr;
use albertos_media::studio::Studio;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, mpsc, oneshot};
use url::Url;
use wasmtime::component::Component;

use crate::accounts::{Accounts, Linked};
use crate::contract::{Contract, Support};
use crate::instance::{Limits, MAX_UNKNOWN, Notifier, Runtime, Stage};
use crate::keyring::{Choice, Keyring, Needs, Own, Wanting};
use crate::manifest::{
    FieldKind, List, Manifest, Setting, SettingKind, is_identifier, is_module_id,
};
use crate::permission::{HOUSE, Permission, Questions, Rights, Touch, Uses};
use crate::storage::Shelves;
use crate::worker::{Handle, Loan, Program, Request, spawn};

/// Période de surveillance du dossier : un module déposé apparaît aussitôt, ou presque.
const POLL: Duration = Duration::from_secs(2);
/// Sépare le module de l'outil dans le nom vu par le modèle.
const SEPARATOR: &str = "__";
/// Auteur des modules livrés avant que chacun déclare son identifiant.
const FIRST_VENDOR: &str = "albertos";
/// Ce qu'accorde un bouton de l'hôte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consents {
    /// Une permission d'un module.
    Permission,
    /// Un identifiant, prêté à un module.
    Credential,
    /// Une adresse ou un module.
    Module,
}

/// Noms sous lesquels AlbertOS parle lui-même : un module qui en porterait un signerait à sa place.
fn is_reserved(id: &str) -> bool {
    [HOUSE, "assistant"]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(id))
}

fn bad_name() -> &'static str {
    tr!("nom de module invalide : lettres, chiffres, « - » et « _ », 30 au plus")
}

fn malicious() -> &'static str {
    tr!("application signalée comme malveillante : AlbertOS refuse de la lancer")
}
/// Taille maximale d'un fichier `.wasm`.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Accords en attente ; au-delà, le plus ancien est abandonné.
const MAX_ASKED: usize = 8;
/// Boutons d'accord de l'hôte ; un module ne peut pas deviner la suite.
const GRANT: &str = "host-grant:";
const DENY: &str = "cancel-host:";

/// Situation d'un module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Fichier trouvé, en cours de lecture.
    Loading,
    /// Trouvé, mais pas encore approuvé.
    Waiting,
    /// Approuvé, et propre à chacun : il ne marche que pour qui l'a activé.
    PerPerson,
    /// En marche.
    Running,
    /// Le fichier ou les réglages actuels ne marchent pas.
    Failed,
}

/// Module trouvé dans le dossier.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    /// Nom du fichier sans extension, qui désigne aussi ses réglages.
    pub id: String,
    /// Identifiant qui le désigne dans le magasin, même s'il est d'avant les identifiants.
    pub identity: String,
    /// Situation actuelle.
    pub state: State,
    /// Raison du dernier échec. Une version précédente peut tourner malgré tout.
    pub error: Option<String>,
    /// Contrat que suit le fichier, et ce que cet appareil peut en faire.
    pub contract: Option<Contract>,
    /// Description, si le fichier est lisible.
    pub manifest: Option<Manifest>,
    /// Empreinte du fichier, à approuver.
    pub digest: String,
    /// Place prise par les données que le module garde, en octets.
    pub used: u64,
    /// Dernier usage de chaque permission, en millisecondes depuis 1970.
    pub uses: BTreeMap<Permission, u64>,
}

/// Module qu'on vient d'installer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    /// Même identifiant que [`Status::id`].
    pub id: String,
    /// Vrai s'il remplace une version déjà là, dont il garde les réglages.
    pub updated: bool,
}

/// Geste sur une liste de module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// Rend les éléments.
    List,
    /// Contrôle un élément, sans rien garder.
    Check,
    /// Ajoute ou change un élément.
    Save,
    /// Retire un élément.
    Delete,
}

impl Gesture {
    /// Lit le nom d'un geste.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let all = [Self::List, Self::Check, Self::Save, Self::Delete];
        all.into_iter().find(|gesture| gesture.name() == name)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Check => "check",
            Self::Save => "save",
            Self::Delete => "delete",
        }
    }
}

/// Appel qui attend un toucher à l'écran.
struct Asked {
    token: String,
    source: String,
    /// Exemplaire du module, son outil, et pour qui.
    id: String,
    tool: String,
    who: Who,
    arguments: Value,
    since: Instant,
}

/// Fichier refusé, avec le contrat qu'il suivait s'il a pu être lu.
struct Unread {
    contract: Option<Contract>,
    error: Error,
}

impl Unread {
    fn unknown(error: Error) -> Box<Self> {
        Box::new(Self {
            contract: None,
            error,
        })
    }
}

/// Canal des notifications d'AlbertOS sur les contrats.
const CONTRACTS: &str = "contract";
/// Celui des applications signalées.
const REPORTED: &str = "reported";

/// Fichier compilé et ce qu'il dit de lui-même.
#[derive(Clone)]
struct Loaded {
    component: Component,
    /// Description du module dans toutes ses langues.
    described: String,
    /// La même, dans la langue de l'appareil.
    manifest: Manifest,
    digest: String,
}

/// Version d'un fichier, pour repérer un remplacement.
type Stamp = (SystemTime, u64);

#[derive(Default)]
struct Slot {
    stamp: Option<Stamp>,
    settings: Option<(Settings, Surroundings)>,
    loaded: Option<Loaded>,
    handle: Option<Handle>,
    error: Option<String>,
    /// Contrat du dernier fichier lu, même refusé.
    contract: Option<Contract>,
    /// Vrai si le dernier fichier lu est signalé comme malveillant.
    reported: bool,
}

/// Ce que l'appareil dit à ses modules, en plus de leurs réglages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Surroundings {
    language: String,
    theme: String,
    /// Fuseau en vigueur, comme `America/Toronto`.
    zone: String,
    /// Où est la maison ; relu à chaque demande.
    pub(crate) position: Option<Position>,
}

impl Surroundings {
    fn new(config: &Config) -> Self {
        Self {
            language: config.language.clone(),
            theme: config.display.theme.clone(),
            zone: clock::zone_name(),
            position: config.position.clone(),
        }
    }
}

/// Durée la plus longue que l'on puisse permettre à une tâche.
const MAX_MINUTES: u32 = 240;

/// Réglages voulus pour chaque module, et ce qui les entoure.
pub(crate) type Wanted = Arc<Mutex<(BTreeMap<String, Settings>, Surroundings)>>;

/// Enregistre la réponse d'une personne : module, permission, réponse.
type Decide = Box<dyn Fn(&str, Permission, Consent) + Send + Sync>;

struct Inner {
    folder: PathBuf,
    runtime: Runtime,
    events: mpsc::UnboundedSender<Event>,
    journal: Journal,
    slots: Mutex<BTreeMap<String, Slot>>,
    wanted: Wanted,
    changed: Notify,
    asked: Mutex<Vec<Asked>>,
    reminders: Reminders,
    shelves: Shelves,
    /// Coffre des identifiants, s'il s'est ouvert.
    vault: OnceLock<Vault>,
    accounts: OnceLock<Accounts>,
    uses: Uses,
    questions: Questions,
    needs: Needs,
    /// Vrai si l'assistant peut regarder une image.
    sight: Arc<AtomicBool>,
    /// Enregistre la réponse à une permission.
    decide: OnceLock<Decide>,
    studio: OnceLock<Studio>,
    /// Personne devant l'écran.
    here: Mutex<Who>,
    /// Empreintes des fichiers signalés comme malveillants.
    reported: Mutex<BTreeSet<String>>,
}

/// Ensemble des modules installés.
///
/// Les clones désignent les mêmes modules.
#[derive(Clone)]
pub struct Modules {
    inner: Arc<Inner>,
}

impl fmt::Debug for Modules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Modules")
            .field("folder", &self.inner.folder)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Modules {
    /// Prépare les modules de `folder` ; [`Modules::watch`] les lance.
    ///
    /// # Errors
    ///
    /// Échoue si le moteur WASM ne peut pas démarrer sur cette machine.
    pub fn new(
        folder: impl Into<PathBuf>,
        config: &Config,
        limits: Limits,
        events: mpsc::UnboundedSender<Event>,
        journal: &Journal,
        reminders: Reminders,
    ) -> Result<Self, Error> {
        let folder = folder.into();
        Ok(Self {
            inner: Arc::new(Inner {
                shelves: Shelves::new(&folder),
                vault: OnceLock::new(),
                accounts: OnceLock::new(),
                uses: Uses::new(journal.database().cloned()),
                questions: Questions::new(reminders.clone()),
                needs: Needs::new(reminders.clone()),
                sight: Arc::default(),
                decide: OnceLock::new(),
                folder,
                runtime: Runtime::new(limits)?,
                events,
                journal: journal.clone(),
                slots: Mutex::default(),
                wanted: Arc::new(Mutex::new((
                    assemble(&config.modules),
                    Surroundings::new(config),
                ))),
                changed: Notify::new(),
                asked: Mutex::default(),
                reminders,
                studio: OnceLock::new(),
                here: Mutex::default(),
                reported: Mutex::default(),
            }),
        })
    }

    /// Donne aux modules le lecteur de l'appareil ; à faire avant [`Modules::watch`].
    pub fn set_studio(&self, studio: Studio) {
        // Un seul appareil, un seul lecteur : le premier donné reste.
        drop(self.inner.studio.set(studio));
    }

    /// Donne aux modules le coffre des identifiants ; à faire avant [`Modules::watch`].
    pub fn set_vault(&self, vault: Vault) {
        // Un seul appareil, un seul coffre : le premier donné reste.
        drop(self.inner.vault.set(vault));
    }

    /// Donne aux modules les comptes en ligne ; à faire avant [`Modules::watch`].
    pub fn set_accounts(&self, accounts: Accounts) {
        let needs = self.inner.needs.clone();
        accounts.on_lost(move |credential| needs.tell_lost(credential));
        drop(self.inner.accounts.set(accounts));
    }

    /// Prête un compte tout juste relié au module qui l'attendait, ou prévient ceux qui s'en
    /// servent déjà qu'il marche de nouveau.
    ///
    /// # Errors
    ///
    /// Échoue si le module n'attend plus rien.
    pub fn linked(&self, linked: &Linked) -> Result<(), Error> {
        let (asking, id) = (&linked.asking, &linked.credential);
        self.inner.needs.found(id);
        self.alter(id, |_vault| Ok(()))?;
        if asking.module.is_empty() {
            return Ok(());
        }
        self.lend(&asking.module, &asking.need, id)
    }

    /// Dit comment enregistrer une permission accordée ou refusée sur une notification.
    pub fn on_consent(&self, decide: impl Fn(&str, Permission, Consent) + Send + Sync + 'static) {
        drop(self.inner.decide.set(Box::new(decide)));
    }

    /// Identifiants que des modules attendent.
    #[must_use]
    pub fn wanting(&self) -> Vec<Wanting> {
        self.inner.needs.list()
    }

    /// Prête l'identifiant `credential` au module qui l'attend pour `need`. À n'appeler que
    /// d'un geste de la personne.
    ///
    /// # Errors
    ///
    /// Échoue si le module n'attend plus rien, ou si l'identifiant n'existe plus.
    pub fn lend(&self, module: &str, need: &str, credential: &str) -> Result<(), Error> {
        let gone = || Error::tool(tr!("cette application n’attend plus cet identifiant"));
        let mut known = self.wanting().into_iter();
        let wanting = known
            .find(|wanting| wanting.module == module && wanting.need.name == need)
            .ok_or_else(gone)?;
        let vault = self.inner.vault.get().ok_or_else(gone)?;
        let known = vault.find(credential)?;
        if known.kind == Sort::Account && !known.covers(&wanting.need) {
            return Err(Error::tool(tr!(
                "Il manque des droits à ce compte : repasse par la page du service"
            )));
        }
        vault.lend(credential, module, &wanting.need)?;
        self.inner.needs.settle(module, need);
        self.tell(
            module,
            Request::Credential(need.to_owned(), Some(credential.to_owned())),
        );
        Ok(())
    }

    /// Refuse au module l'identifiant qu'il attend pour `need`.
    ///
    /// # Errors
    ///
    /// Échoue si le refus ne s'enregistre pas.
    pub fn refuse(&self, module: &str, need: &str) -> Result<(), Error> {
        if self.inner.needs.settle(module, need).is_none() {
            return Ok(());
        }
        self.tell(module, Request::Credential(need.to_owned(), None));
        let vault = self.inner.vault.get();
        vault.map_or(Ok(()), |vault| vault.refuse(module, need))
    }

    /// Change l'identifiant `id` par `change`, puis prévient les modules qui s'en servaient :
    /// leurs marques ne valent plus rien.
    ///
    /// # Errors
    ///
    /// Échoue comme `change`, ou si le coffre ne s'est pas ouvert.
    pub fn alter(
        &self,
        id: &str,
        change: impl FnOnce(&Vault) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let missing = || Error::config(tr!("le coffre des identifiants ne répond pas"));
        let vault = self.inner.vault.get().ok_or_else(missing)?;
        let loans = |module: &str| -> BTreeMap<String, String> {
            let loans = vault.loans(module).unwrap_or_default().into_iter();
            loans
                .map(|loan| (loan.need.name, loan.credential.id))
                .collect()
        };
        let users = vault
            .find(id)
            .map_or_default(|credential| credential.modules);
        let before: Vec<_> = users.iter().map(|module| loans(module)).collect();
        change(vault)?;
        for (module, before) in users.iter().zip(before) {
            let now = loans(module);
            for (need, _) in before.into_iter().filter(|(_, lent)| lent == id) {
                let left = now.get(&need).cloned();
                self.tell(module, Request::Credential(need, left));
            }
        }
        Ok(())
    }

    /// Transmet une demande au module `id`, s'il est en marche.
    fn tell(&self, id: &str, request: Request) {
        let slots = lock(&self.inner.slots);
        let handle = slots.get(id).and_then(|slot| slot.handle.as_ref());
        if let Some(Err(error)) = handle.map(|handle| handle.requests.try_send(request)) {
            tracing::warn!(module = id, %error, "{}", tr!("module trop occupé pour être prévenu"));
        }
    }

    /// Surveille le dossier et la configuration, sans fin.
    pub async fn watch(&self) {
        loop {
            self.scan().await;
            tokio::select! {
                () = tokio::time::sleep(POLL) => {}
                () = self.inner.changed.notified() => {}
            }
        }
    }

    /// Applique de nouveaux réglages ; seuls les modules touchés redémarrent.
    pub fn set_config(&self, config: &Config) {
        *lock(&self.inner.wanted) = (assemble(&config.modules), Surroundings::new(config));
        self.inner.changed.notify_one();
    }

    /// Retient les fichiers signalés comme malveillants : ceux qui tournent s'arrêtent, et
    /// aucun ne se lance ni ne s'installe plus.
    pub fn set_reported(&self, digests: BTreeSet<String>) {
        *lock(&self.inner.reported) = digests;
        let touched: Vec<(String, Option<Handle>)> = {
            let mut slots = lock(&self.inner.slots);
            let touched = slots.iter_mut().filter(|(_, slot)| {
                let loaded = slot.loaded.as_ref();
                // Un signalement retiré laisse aussi revenir le module.
                slot.reported || loaded.is_some_and(|loaded| self.is_reported(&loaded.digest))
            });
            touched
                .map(|(id, slot)| {
                    slot.stamp = None;
                    slot.loaded = None;
                    (id.clone(), slot.handle.take())
                })
                .collect()
        };
        for (id, handle) in touched {
            self.clear(&id, handle);
        }
        self.inner.changed.notify_one();
    }

    fn is_reported(&self, digest: &str) -> bool {
        lock(&self.inner.reported).contains(digest)
    }

    /// Décrit chaque module trouvé.
    #[must_use]
    pub fn status(&self) -> Vec<Status> {
        // Dans cet ordre partout où les deux se prennent ensemble.
        let wanted = lock(&self.inner.wanted).0.clone();
        let personal = |id: &str, slot: &Slot| {
            slot.loaded.as_ref().is_some_and(|loaded| {
                let agreed = wanted.get(id);
                let agreed = agreed
                    .is_some_and(|settings| settings.enabled && settings.approved == loaded.digest);
                agreed && owner_of(id).is_empty() && !loaded.manifest.serves_house()
            })
        };
        lock(&self.inner.slots)
            .iter()
            .map(|(id, slot)| Status {
                id: id.clone(),
                identity: identity(
                    base_of(id),
                    slot.loaded
                        .as_ref()
                        .map_or("", |loaded| &loaded.manifest.id),
                ),
                state: if slot.error.is_some() {
                    State::Failed
                } else if slot.handle.is_some() {
                    State::Running
                } else if personal(id, slot) {
                    State::PerPerson
                } else if slot.loaded.is_some() {
                    State::Waiting
                } else {
                    State::Loading
                },
                error: slot.error.clone(),
                contract: slot.contract.clone(),
                manifest: slot.loaded.as_ref().map(|loaded| loaded.manifest.clone()),
                used: self.inner.shelves.used(id),
                uses: self.inner.uses.of(id),
                digest: slot
                    .loaded
                    .as_ref()
                    .map_or_else(String::new, |loaded| loaded.digest.clone()),
            })
            .collect()
    }

    /// Dit qui est devant l'écran : ses boutons et ses médias n'atteignent que ce qui lui est
    /// permis.
    pub fn set_who(&self, who: Who) {
        *lock(&self.inner.here) = who;
    }

    fn here(&self) -> Who {
        lock(&self.inner.here).clone()
    }

    /// Vrai si qui est devant l'écran peut se servir de l'exemplaire `id`.
    #[must_use]
    pub fn is_open(&self, id: &str) -> bool {
        self.admits(&self.here(), id, None)
    }

    /// Vrai si `who` peut se servir de l'exemplaire `id`, ou de son outil `tool`.
    #[must_use]
    pub fn admits(&self, who: &Who, id: &str, tool: Option<&str>) -> bool {
        let owner = owner_of(id);
        if !owner.is_empty() {
            return owner == who.id();
        }
        let wanted = lock(&self.inner.wanted).0.get(id).cloned();
        let settings = wanted.unwrap_or_default();
        match who {
            Who::Anyone | Who::Person { admin: true, .. } => true,
            Who::Person { id, .. } => settings.members.is_none_or(|members| members.contains(id)),
            Who::Guest => match (settings.guest, tool) {
                (Some(false), _) => false,
                // D'avant les profils : la maison continue de marcher, jusqu'à ce qu'on le
                // revoie.
                (None, _) | (_, None) => true,
                (Some(true), Some(tool)) => {
                    let chosen = settings.guest_tools.get(tool).copied();
                    chosen.unwrap_or_else(|| !self.is_private(id, tool))
                }
            },
        }
    }

    fn is_private(&self, id: &str, tool: &str) -> bool {
        let slots = lock(&self.inner.slots);
        let loaded = slots.get(id).and_then(|slot| slot.loaded.as_ref());
        let mut tools = loaded.into_iter().flat_map(|loaded| &loaded.manifest.tools);
        // Inconnu, il reste fermé.
        tools
            .find(|known| known.name == tool)
            .is_none_or(|known| known.private)
    }

    /// Ce qu'accorderait le bouton `id` d'une notification ; rien si ce n'est pas un accord.
    #[must_use]
    pub fn consents(id: &str) -> Option<Consents> {
        if id.starts_with(crate::permission::ALLOW) {
            Some(Consents::Permission)
        } else if id.starts_with(crate::keyring::USE) {
            Some(Consents::Credential)
        } else {
            id.starts_with(GRANT).then_some(Consents::Module)
        }
    }

    /// Transmet un bouton touché au module `source`, donné par son identifiant ou, dans
    /// une conversation, par son nom affiché.
    pub fn action(&self, source: &str, id: &str) {
        if let Some(token) = id.strip_prefix(GRANT) {
            return self.grant(source, token);
        }
        if let Some(token) = id.strip_prefix(DENY) {
            lock(&self.inner.asked).retain(|asked| asked.token != token);
            return;
        }
        let who = self.here();
        let may = |module: &str| who.rules(owner_of(module));
        match self.inner.questions.answer(id, may) {
            Touch::Elsewhere => {}
            Touch::Reserved => return self.reserve(),
            Touch::Expired => return self.expired(),
            Touch::Found((question, consent)) => {
                if let Some(decide) = self.inner.decide.get() {
                    decide(&question.module, question.permission, consent);
                }
                return;
            }
        }
        match self.inner.needs.answer(id, may) {
            Touch::Elsewhere => {}
            Touch::Reserved => return self.reserve(),
            Touch::Expired => return self.expired(),
            Touch::Found((wanting, choice)) => return self.choose(&wanting, choice),
        }
        let known: Vec<(String, String)> = {
            let slots = lock(&self.inner.slots);
            let running = slots
                .iter()
                .filter_map(|(id, slot)| Some((id.clone(), slot.handle.as_ref()?.name.clone())));
            running.collect()
        };
        // Deux personnes ont chacune leur « Agenda » : seul compte celui qui lui est permis.
        let open = |(module, _): &&(String, String)| self.admits(&who, module, None);
        let found = known
            .iter()
            .filter(open)
            .find(|(module, _)| module == source);
        let named = || known.iter().filter(open).find(|(_, name)| name == source);
        let found = found.or_else(named);
        let slots = lock(&self.inner.slots);
        let slot = found.and_then(|(module, _)| slots.get(module));
        let handle = slot.and_then(|slot| slot.handle.as_ref());
        let sent = handle.is_some_and(|handle| {
            handle
                .requests
                .try_send(Request::Action(id.to_owned()))
                .is_ok()
        });
        if !sent {
            let message = tr!("{source} : le module ne répond pas", source);
            // L'interface a pu se fermer entre-temps.
            drop(self.inner.events.send(Event::Failure(message)));
        }
    }

    /// Fait ce qu'un bouton dit d'un identifiant demandé.
    fn choose(&self, wanting: &Wanting, choice: Choice) {
        let (module, need) = (&wanting.module, &wanting.need.name);
        let done = match choice {
            Choice::Use(known) => self.lend(module, need, &known),
            Choice::Refuse => self.refuse(module, need),
            Choice::Open => {
                // L'interface a pu se fermer entre-temps.
                drop(self.inner.events.send(Event::OpenSettings("identifiants")));
                Ok(())
            }
        };
        if let Err(error) = done {
            let message = error.message().to_owned();
            drop(self.inner.events.send(Event::Failure(message)));
        }
    }

    fn reserve(&self) {
        let message = tr!("Ouvre le profil d’un administrateur pour répondre").to_owned();
        drop(self.inner.events.send(Event::Failure(message)));
    }

    fn expired(&self) {
        let message = tr!("Cette confirmation a expiré").to_owned();
        drop(self.inner.events.send(Event::Failure(message)));
    }

    /// Écrit un module dans le dossier surveillé, sans l'approuver.
    ///
    /// Son identifiant dit lequel il met à jour ; `name`, le nom du fichier, ne sert que
    /// s'il n'en déclare pas.
    ///
    /// # Errors
    ///
    /// Échoue si le module ne se décrit pas, si son nom est invalide ou si l'écriture
    /// échoue. Rien n'est alors changé.
    pub async fn install(&self, name: &str, content: &[u8]) -> Result<Installed, Error> {
        self.put(name, content, None).await
    }

    /// Même chose pour un module qui doit porter l'identifiant `id`, comme l'annonce le
    /// magasin.
    ///
    /// # Errors
    ///
    /// Échoue aussi si le fichier contient un autre module.
    pub async fn install_expected(&self, id: &str, content: &[u8]) -> Result<Installed, Error> {
        self.put(id, content, Some(id)).await
    }

    async fn put(
        &self,
        name: &str,
        content: &[u8],
        expected: Option<&str>,
    ) -> Result<Installed, Error> {
        if !content.starts_with(b"\0asm") {
            return Err(Error::tool(tr!(
                "ce fichier n'est pas un module WebAssembly"
            )));
        }
        let language = lock(&self.inner.wanted).1.language.clone();
        let read = self.read(name, content.to_vec(), &language).await;
        let read = read.map_err(|unread| unread.error)?;
        if let Some(expected) = expected
            && read.manifest.id != expected
        {
            return Err(Error::tool(tr!(
                "ce fichier contient un autre module que {expected}",
                expected
            )));
        }
        let id = {
            let slots = lock(&self.inner.slots);
            let known = slots.iter().map(|(id, slot)| {
                let declared = slot.loaded.as_ref().map(|loaded| &loaded.manifest.id);
                (id.as_str(), declared.map_or("", String::as_str))
            });
            destination(known, name, &read.manifest.id)
        };
        if !is_identifier(&id) && !is_module_id(&id) || is_reserved(&id) {
            return Err(Error::tool(bad_name()));
        }
        let updated = lock(&self.inner.slots).contains_key(&id);
        self.write(&id, content).await?;
        Ok(Installed { id, updated })
    }

    /// Remplace le module `id` par une nouvelle version, seulement si elle porte le même
    /// identifiant et ne demande rien de plus. Rend son empreinte, à autoriser, ou rien si
    /// la personne doit d'abord lire ce qu'elle demande ; l'ancienne reste alors en place.
    ///
    /// # Errors
    ///
    /// Échoue si le module n'est pas lisible ou si l'écriture échoue.
    pub async fn renew(&self, id: &str, content: &[u8]) -> Result<Option<String>, Error> {
        let language = lock(&self.inner.wanted).1.language.clone();
        let read = self.read(id, content.to_vec(), &language).await;
        let new = read.map_err(|unread| unread.error)?;
        let alike = lock(&self.inner.slots).get(id).is_some_and(|slot| {
            slot.loaded.as_ref().is_some_and(|old| {
                let (new, old) = (&new.manifest, &old.manifest);
                new.id == old.id && new.asks_no_more_than(old)
            })
        });
        if !alike {
            return Ok(None);
        }
        self.write(id, content).await?;
        Ok(Some(new.digest))
    }

    async fn write(&self, id: &str, content: &[u8]) -> Result<(), Error> {
        let folder = &self.inner.folder;
        // Écrit à côté puis renomme : la surveillance ne voit jamais un fichier partiel.
        let temporary = folder.join(format!("{id}.tmp"));
        let write = async {
            tokio::fs::create_dir_all(folder).await?;
            tokio::fs::write(&temporary, content).await?;
            tokio::fs::rename(&temporary, self.file(id)).await
        };
        write
            .await
            .map_err(|error| Error::tool(tr!("module non enregistré")).with_source(error))?;
        self.inner.changed.notify_one();
        Ok(())
    }

    /// Relance le module `id` tout de suite, sans attendre son prochain essai.
    pub fn restart(&self, id: &str) {
        let handle = lock(&self.inner.slots).get_mut(id).and_then(|slot| {
            // Sans réglages connus, le prochain passage le relance.
            slot.settings = None;
            slot.handle.take()
        });
        self.clear(id, handle);
        self.inner.changed.notify_one();
    }

    /// Efface les données que garde le module `id`, puis le relance. Ses réglages restent.
    ///
    /// # Errors
    ///
    /// Échoue si ce module n'est pas installé ou si ses données ne s'effacent pas.
    pub fn erase(&self, id: &str) -> Result<(), Error> {
        let handle = {
            let mut slots = lock(&self.inner.slots);
            let Some(slot) = slots.get_mut(id) else {
                return Err(Error::tool(tr!("cette application n’est plus installée")));
            };
            // Sans réglages connus, le prochain passage le relance.
            slot.settings = None;
            slot.handle.take()
        };
        self.clear(id, handle);
        let erased = self.inner.shelves.erase(id);
        self.inner.changed.notify_one();
        erased
    }

    /// Arrête le module `id` et efface son fichier ; ses réglages sont à l'appelant.
    ///
    /// # Errors
    ///
    /// Échoue si ce module n'est pas installé ou si son fichier ne s'efface pas.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        // Seul un fichier trouvé dans le dossier peut être effacé, jamais un chemin.
        if !lock(&self.inner.slots).contains_key(id) {
            return Err(Error::tool(tr!("cette application n’est plus installée")));
        }
        match std::fs::remove_file(self.file(id)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::tool(tr!("module non retiré")).with_source(error));
            }
            _ => {}
        }
        let copies: BTreeSet<String> = {
            let mut copies: BTreeSet<String> = lock(&self.inner.wanted).0.keys().cloned().collect();
            copies.extend(lock(&self.inner.slots).keys().cloned());
            copies.retain(|copy| base_of(copy) == id);
            copies
        };
        for copy in &copies {
            self.drop_copy(copy)?;
        }
        self.inner.changed.notify_one();
        Ok(())
    }

    /// Arrête un exemplaire, et efface tout ce qu'il gardait.
    fn drop_copy(&self, id: &str) -> Result<(), Error> {
        let slot = lock(&self.inner.slots).remove(id);
        self.clear(id, slot.and_then(|slot| slot.handle));
        self.inner.questions.forget(id);
        self.inner.needs.forget(id);
        self.inner.uses.forget(id);
        self.inner.reminders.works().forget(id);
        // Arrêté, il ne peut plus rien y écrire.
        self.inner.shelves.erase(id)?;
        if let Some(vault) = self.inner.vault.get() {
            if let Some(accounts) = self.inner.accounts.get() {
                // Ce que lui seul utilisait part avec lui, chez le service aussi.
                let mut known = vault.list("")?;
                if !owner_of(id).is_empty() {
                    known.extend(vault.list(owner_of(id))?);
                }
                for known in known {
                    if known.modules == [id] {
                        tokio::spawn(accounts.revoke(&known.id));
                    }
                }
            }
            vault.forget(id)?;
        }
        Ok(())
    }

    /// Arrête les exemplaires de `person`, et efface ce qu'ils gardaient avec ses
    /// identifiants.
    ///
    /// # Errors
    ///
    /// Échoue si quelque chose ne s'efface pas.
    pub fn forget_person(&self, person: &str) -> Result<(), Error> {
        let copies: BTreeSet<String> = {
            let mut copies: BTreeSet<String> = lock(&self.inner.wanted).0.keys().cloned().collect();
            copies.extend(lock(&self.inner.slots).keys().cloned());
            copies.retain(|copy| owner_of(copy) == person);
            copies
        };
        for copy in &copies {
            self.drop_copy(copy)?;
        }
        if let Some(vault) = self.inner.vault.get() {
            for known in vault.list(person)? {
                if let Some(accounts) = self.inner.accounts.get() {
                    tokio::spawn(accounts.revoke(&known.id));
                }
                self.alter(&known.id, |vault| vault.remove(&known.id))?;
            }
        }
        Ok(())
    }

    /// Fichier du module `id`, dont le point n'est pas une extension.
    fn file(&self, id: &str) -> PathBuf {
        self.inner.folder.join(format!("{}.wasm", base_of(id)))
    }

    async fn scan(&self) {
        let mut files = match find(&self.inner.folder).await {
            Ok(files) => files,
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("dossier des modules illisible"));
                return;
            }
        };
        // Un exemplaire par personne qui s'en sert, à côté de celui de la maison.
        let wanted = lock(&self.inner.wanted).0.clone();
        for copy in wanted.keys().filter(|id| !owner_of(id).is_empty()) {
            if let Some(stamp) = files.get(base_of(copy)).copied() {
                files.insert(copy.clone(), stamp);
            }
        }
        let removed: Vec<(String, Slot)> = {
            let mut slots = lock(&self.inner.slots);
            let gone: Vec<String> = slots
                .keys()
                .filter(|id| !files.contains_key(*id))
                .cloned()
                .collect();
            gone.into_iter()
                .filter_map(|id| slots.remove(&id).map(|slot| (id, slot)))
                .collect()
        };
        for (id, slot) in removed {
            self.clear(&id, slot.handle);
        }
        let (wanted, surroundings) = lock(&self.inner.wanted).clone();
        for (id, stamp) in files {
            let settings = (
                // Un canal se règle en marche : inutile de relancer le module.
                Settings {
                    channels: BTreeMap::new(),
                    ..wanted.get(&id).cloned().unwrap_or_default()
                },
                surroundings.clone(),
            );
            self.update(&id, stamp, settings).await;
        }
    }

    /// Met un module à jour si son fichier ou ses réglages ont changé.
    async fn update(&self, id: &str, stamp: Stamp, settings: (Settings, Surroundings)) {
        self.announce(id, &settings);
        let (new_file, known) = {
            let mut slots = lock(&self.inner.slots);
            let slot = slots.entry(id.to_owned()).or_default();
            let new_file = slot.stamp != Some(stamp);
            let manifest = slot.loaded.as_ref().map(|loaded| &loaded.manifest);
            let themed = manifest.is_some_and(|manifest| manifest.theme);
            let timed = manifest.is_some_and(|manifest| manifest.zone);
            // Un changement de thème ne relance que les modules qui s'en servent, et une
            // permission dont il se passe s'accorde en marche.
            let same = slot.settings.as_ref().is_some_and(|(known, around)| {
                let refused =
                    |settings: &Settings| manifest.and_then(|manifest| missing(manifest, settings));
                let calm = Settings {
                    permissions: settings.0.permissions.clone(),
                    ..known.clone()
                };
                calm == settings.0
                    && refused(known) == refused(&settings.0)
                    && around.language == settings.1.language
                    && (!themed || around.theme == settings.1.theme)
                    && (!timed || around.zone == settings.1.zone)
            });
            if !new_file && same {
                slot.settings = Some(settings);
                return;
            }
            // Noté d'emblée : une version fautive n'est pas réessayée en boucle.
            slot.stamp = Some(stamp);
            slot.settings = Some(settings.clone());
            (new_file, slot.loaded.clone())
        };
        let loaded = match known {
            // La langue a pu changer : elle fait partie des réglages.
            Some(known) if !new_file => Manifest::parse(&known.described, &settings.1.language)
                .map(|manifest| Loaded { manifest, ..known }),
            _ => self.load(id, &settings.1.language).await,
        };
        let result = match loaded {
            Ok(loaded) => {
                let started = self.launch(id, &loaded, &settings).await;
                started.map(|handle| (loaded, handle))
            }
            Err(error) => Err(error),
        };
        let replaced = {
            let mut slots = lock(&self.inner.slots);
            let Some(slot) = slots.get_mut(id) else {
                return;
            };
            match result {
                Ok((loaded, handle)) => {
                    slot.loaded = Some(loaded);
                    slot.error = None;
                    std::mem::replace(&mut slot.handle, handle)
                }
                Err(error) => {
                    tracing::warn!(module = id, %error, "{}", tr!("module refusé"));
                    // Les réglages refusés peuvent être cités : masquer leurs valeurs.
                    let values = settings.0.settings.values();
                    let secrets = values.map(|value| value.reveal().to_owned());
                    self.inner.journal.recorder(id, secrets).record(
                        Kind::Lifecycle,
                        tr!("module refusé"),
                        &error.to_string(),
                        true,
                        None,
                    );
                    slot.error = Some(error.message().to_owned());
                    // L'ancienne version continue, sauf si on vient de la désactiver ou si elle
                    // est signalée.
                    if settings.0.enabled && !slot.reported {
                        return;
                    }
                    slot.handle.take()
                }
            }
        };
        let still_there = lock(&self.inner.slots)
            .get(id)
            .is_some_and(|slot| slot.handle.is_some());
        if !still_there {
            self.clear(id, replaced);
        }
    }

    /// Prévient un module en marche que ses permissions, ou la position, ont changé.
    fn announce(&self, id: &str, (settings, around): &(Settings, Surroundings)) {
        let mut news = Vec::new();
        let slots = lock(&self.inner.slots);
        let Some(slot) = slots.get(id) else { return };
        let (Some((known, before)), Some(handle)) = (&slot.settings, &slot.handle) else {
            return;
        };
        for wish in &handle.manifest.permissions {
            let consent = wish.consent(settings);
            let moved = wish.name == Permission::Location && before.position != around.position;
            if (consent != wish.consent(known) || moved)
                && let Some(consent) = consent
            {
                let granted = consent != Consent::Denied;
                news.push(Request::Permission(wish.name, granted));
            }
        }
        let decided = |permission: Permission| {
            let wish = handle.manifest.wish(permission);
            wish.is_none_or(|wish| wish.consent(settings).is_some())
        };
        self.inner.questions.settle(id, decided);
        drop(slots);
        for request in news {
            self.tell(id, request);
        }
    }

    async fn load(&self, id: &str, language: &str) -> Result<Loaded, Error> {
        if !owner_of(id).is_empty() {
            // Même fichier que celui de la maison, lu juste avant.
            let mut slots = lock(&self.inner.slots);
            let base = slots.get(base_of(id));
            let reported = base.is_some_and(|slot| slot.reported);
            let base = base.and_then(|slot| slot.loaded.clone());
            if let Some(slot) = slots.get_mut(id) {
                slot.reported = reported;
            }
            return base.ok_or_else(|| {
                Error::tool(if reported {
                    malicious()
                } else {
                    tr!("fichier de module illisible")
                })
            });
        }
        if !is_identifier(id) && !is_module_id(id) || is_reserved(id) {
            return Err(Error::tool(bad_name()));
        }
        // Le modèle ne saurait pas lequel des deux il appelle.
        let clash = lock(&self.inner.slots).iter().any(|(other, slot)| {
            other != id
                && owner_of(other).is_empty()
                && slot.loaded.is_some()
                && prefix(other) == prefix(id)
        });
        if clash {
            return Err(Error::tool(tr!(
                "un autre module installé porte presque le même nom : retire-le d'abord"
            )));
        }
        let bytes = tokio::fs::read(self.file(id))
            .await
            .map_err(|error| Error::tool(tr!("fichier de module illisible")).with_source(error))?;
        let reported = self.is_reported(&digest(&bytes));
        let read = self.read(id, bytes, language).await;
        self.tell_reported(id, reported);
        let contract = match &read {
            Ok(_) => Some(Contract::current()),
            Err(unread) => unread.contract.clone(),
        };
        self.tell_contract(id, contract.as_ref());
        if let Some(slot) = lock(&self.inner.slots).get_mut(id) {
            slot.contract = contract;
            slot.reported = reported;
        }
        read.map_err(|unread| unread.error)
    }

    /// Compile et décrit un fichier ; un échec dit aussi quel contrat il suivait.
    async fn read(&self, id: &str, bytes: Vec<u8>, language: &str) -> Result<Loaded, Box<Unread>> {
        let runtime = &self.inner.runtime;
        let digest = digest(&bytes);
        // Avant de le compiler : même se décrire, c'est déjà s'exécuter.
        if self.is_reported(&digest) {
            return Err(Unread::unknown(Error::tool(malicious())));
        }
        let component = runtime.compile(bytes).await.map_err(Unread::unknown)?;
        let contract = runtime.contract(&component).map_err(Unread::unknown)?;
        let describe = async {
            let recorder = self.inner.journal.recorder(id, []);
            let (mut instance, _inbox) = runtime
                .start(
                    id,
                    &component,
                    Reach::default(),
                    MAX_UNKNOWN,
                    recorder,
                    None,
                )
                .await?;
            let described = instance.describe().await?;
            Ok((Manifest::parse(&described, language)?, described))
        };
        let (manifest, described) = describe.await.map_err(|error| {
            Box::new(Unread {
                contract: Some(contract),
                error,
            })
        })?;
        Ok(Loaded {
            component,
            described,
            manifest,
            digest,
        })
    }

    /// Prévient une fois quand un module autorisé ne suit plus le contrat de cet appareil :
    /// après une mise à jour, il quitterait sinon l'écran sans rien dire.
    fn tell_contract(&self, id: &str, contract: Option<&Contract>) {
        let wanted = lock(&self.inner.wanted)
            .0
            .get(id)
            .is_some_and(|settings| settings.enabled);
        let told = match contract.map(|contract| (contract, contract.check())) {
            Some((contract, Err(error))) if wanted => {
                let post = Post {
                    module: "albertos".to_owned(),
                    source: "AlbertOS".to_owned(),
                    channel: CONTRACTS.to_owned(),
                    topic: String::new(),
                    id: id.to_owned(),
                    title: match contract.support {
                        Support::TooNew => {
                            tr!("Mets AlbertOS à jour pour cette application : {id}", id)
                        }
                        _ => tr!("Application à mettre à jour : {id}", id),
                    },
                    body: error.message().to_owned(),
                    ..Post::default()
                };
                self.inner.reminders.post(post, &Channel::default())
            }
            _ => self.inner.reminders.withdraw("albertos", CONTRACTS, id),
        };
        if let Err(error) = told {
            tracing::warn!(module = id, %error, "{}", tr!("notification perdue"));
        }
    }

    /// Dit une fois à la personne pourquoi son application s'est arrêtée.
    fn tell_reported(&self, id: &str, reported: bool) {
        let told = if reported {
            let post = Post {
                module: "albertos".to_owned(),
                source: "AlbertOS".to_owned(),
                channel: REPORTED.to_owned(),
                id: id.to_owned(),
                title: tr!("Application malveillante arrêtée : {id}", id),
                body: tr!("AlbertOS l’a signalée : elle ne se lancera plus. Retire-la, puis change les mots de passe que tu lui avais confiés.").to_owned(),
                ..Post::default()
            };
            self.inner.reminders.post(post, &Channel::default())
        } else {
            self.inner.reminders.withdraw("albertos", REPORTED, id)
        };
        if let Err(error) = told {
            tracing::warn!(module = id, %error, "{}", tr!("notification perdue"));
        }
    }

    async fn launch(
        &self,
        id: &str,
        Loaded {
            component,
            manifest,
            digest,
            ..
        }: &Loaded,
        (settings, surroundings): &(Settings, Surroundings),
    ) -> Result<Option<Handle>, Error> {
        // L'accord vaut pour ce fichier, pas pour ce qui le remplacerait.
        if !settings.enabled || settings.approved != *digest {
            return Ok(None);
        }
        // Signalé pendant qu'on le lisait.
        if self.is_reported(digest) {
            return Err(Error::tool(malicious()));
        }
        let serves = if owner_of(id).is_empty() {
            manifest.serves_house()
        } else {
            manifest.serves_each()
        };
        if !serves {
            return Ok(None);
        }
        if let Some(refused) = missing(manifest, settings) {
            return Err(Error::tool(tr!(
                "elle ne peut pas marcher sans la permission « {name} », que tu as refusée",
                name = refused.title()
            )));
        }
        let reach = allowed(manifest, settings);
        let secrets = hidden(manifest, settings);
        let source = self.display_name(id, manifest);
        let program = Program {
            folder: self.inner.shelves.folder(id, settings.storage),
            rights: Rights {
                module: id.to_owned(),
                source: source.clone(),
                wishes: manifest.permissions.clone(),
                wanted: Arc::clone(&self.inner.wanted),
                uses: self.inner.uses.clone(),
                questions: self.inner.questions.clone(),
            },
            keyring: Keyring {
                module: id.to_owned(),
                source: source.clone(),
                own: own_keys(manifest, settings, &reach),
                vault: self.inner.vault.get().cloned(),
                accounts: self.inner.accounts.get().cloned(),
                needs: self.inner.needs.clone(),
            },
            recorder: self.inner.journal.recorder(id, secrets),
            runtime: self.inner.runtime.clone(),
            id: id.to_owned(),
            notifier: Notifier {
                reminders: self.inner.reminders.clone(),
                module: id.to_owned(),
                source: source.clone(),
                topics: manifest.channels.clone(),
                wanted: Arc::clone(&self.inner.wanted),
            },
            drawer: manifest
                .wish(Permission::Database)
                .map(|_| self.inner.shelves.drawer(id, settings.storage)),
            name: source.clone(),
            component: component.clone(),
            reach,
            stage: self.inner.studio.get().map(|studio| Stage {
                studio: studio.clone(),
                owner: id.to_owned(),
                name: source,
                opens: manifest.media.open,
            }),
            settings: given(manifest, settings, surroundings).to_string(),
            works: self.inner.reminders.works().clone(),
            sight: Arc::clone(&self.inner.sight),
            limit: Duration::from_mins(u64::from(settings.minutes.clamp(1, MAX_MINUTES))),
        };
        spawn(program, manifest.clone(), self.inner.events.clone())
            .await
            .map(Some)
    }

    fn mode(&self, id: &str, tool: &str) -> Option<ToolMode> {
        let chosen = lock(&self.inner.wanted)
            .0
            .get(id)
            .and_then(|settings| settings.tools.get(tool).copied());
        let slots = lock(&self.inner.slots);
        let manifest = &slots.get(id)?.handle.as_ref()?.manifest;
        let known = manifest.tools.iter().find(|known| known.name == tool)?;
        Some(chosen.unwrap_or(known.mode))
    }

    /// Garde un appel de côté et prépare les boutons qui le lancent ou l'annulent.
    fn hold(
        &self,
        who: &Who,
        id: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<ToolOutput, Error> {
        let (source, title) = {
            let slots = lock(&self.inner.slots);
            let handle = slots.get(id).and_then(|slot| slot.handle.as_ref());
            let handle = handle.ok_or_else(|| Error::tool(tr!("le module s'est arrêté")))?;
            let known = handle
                .manifest
                .tools
                .iter()
                .find(|known| known.name == tool);
            let title = known.map_or(tool, |known| {
                if known.title.is_empty() {
                    tool
                } else {
                    &known.title
                }
            });
            (handle.name.clone(), title.to_owned())
        };
        let mut asked = lock(&self.inner.asked);
        asked.retain(|asked| asked.since.elapsed() < CONSENT);
        // La même demande garde son bouton : deux accords ne la feraient pas deux fois.
        let same = asked.iter().position(|asked| {
            (asked.id.as_str(), asked.tool.as_str()) == (id, tool)
                && asked.who == *who
                && asked.arguments == *arguments
        });
        let token = if let Some(place) = same {
            asked.remove(place).token
        } else {
            let mut token = [0; 16];
            getrandom::fill(&mut token).map_err(|error| {
                Error::tool(tr!("aléa indisponible")).with_source(error.to_string())
            })?;
            digest(&token)
        };
        if asked.len() >= MAX_ASKED {
            asked.remove(0);
        }
        asked.push(Asked {
            token: token.clone(),
            source: source.clone(),
            id: id.to_owned(),
            tool: tool.to_owned(),
            who: who.clone(),
            arguments: arguments.clone(),
            since: Instant::now(),
        });
        drop(asked);
        // Ce qui sera fait vient d'ici, pas du modèle : on accepte ce qu'on lit.
        let details: Vec<String> = arguments
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| match value {
                Value::String(text) => tr!("{key} : {text}", key, text),
                other => tr!("{key} : {other}", key, other),
            })
            .collect();
        let mut widgets = Vec::new();
        if !details.is_empty() {
            widgets.push(Widget::Text {
                id: String::new(),
                title: title.clone(),
                body: details.join("\n"),
            });
        }
        widgets.push(Widget::Actions {
            id: String::new(),
            title: tr!("Confirmation").to_owned(),
            actions: vec![
                Action {
                    id: format!("{GRANT}{token}"),
                    label: tr!("Autoriser : {title}", title),
                    tone: Tone::Danger,
                },
                Action {
                    id: format!("{DENY}{token}"),
                    label: tr!("Annuler").to_owned(),
                    tone: Tone::Neutral,
                },
            ],
        });
        Ok(ToolOutput {
            source,
            summary: tr!(
                "Rien n'est encore fait : cet outil attend que la personne touche le bouton \
                      à l'écran."
            )
            .to_owned(),
            widgets,
            images: Vec::new(),
        })
    }

    /// Lance l'appel que la personne vient d'autoriser.
    fn grant(&self, source: &str, token: &str) {
        let who = self.here();
        let asked = {
            let mut asked = lock(&self.inner.asked);
            let place = asked.iter().position(|asked| {
                asked.token == token
                    && asked.source == source
                    && asked.who == who
                    && asked.since.elapsed() < CONSENT
            });
            place.map(|place| asked.remove(place))
        };
        let modules = self.clone();
        tokio::spawn(async move {
            let event = match asked {
                None => Event::Failure(tr!("Cette confirmation a expiré").to_owned()),
                Some(asked) => match modules
                    .run(&asked.id, &asked.tool, &asked.arguments, true)
                    .await
                {
                    Ok(output) => {
                        if !output.widgets.is_empty() {
                            let (source, widgets) = (output.source, output.widgets);
                            // L'interface a pu se fermer entre-temps.
                            drop(
                                modules
                                    .inner
                                    .events
                                    .send(Event::Widgets { source, widgets }),
                            );
                        }
                        Event::Acted
                    }
                    Err(error) => Event::Failure(error.message().to_owned()),
                },
            };
            drop(modules.inner.events.send(event));
        });
    }

    /// Module et outil désignés par le nom que voit le modèle.
    fn locate<'a>(&self, who: &Who, name: &'a str) -> Option<(String, &'a str)> {
        let (wanted, tool) = name.split_once(SEPARATOR)?;
        let slots = lock(&self.inner.slots);
        let mut running = slots
            .iter()
            .filter(|(id, slot)| {
                let owner = owner_of(id);
                slot.handle.is_some() && (owner.is_empty() || owner == who.id())
            })
            .map(|(id, _)| id)
            .filter(|id| prefix(base_of(id)) == wanted);
        // Le sien, plus long, passe avant celui de la maison.
        let id = running.by_ref().max_by_key(|id| id.len())?.clone();
        drop(running);
        drop(slots);
        self.admits(who, &id, Some(tool)).then_some((id, tool))
    }

    async fn run(
        &self,
        id: &str,
        tool: &str,
        arguments: &Value,
        asked: bool,
    ) -> Result<ToolOutput, Error> {
        let requests = lock(&self.inner.slots)
            .get(id)
            .and_then(|slot| slot.handle.as_ref())
            .map(|handle| handle.requests.clone())
            .ok_or_else(|| Error::tool(tr!("le module s'est arrêté")))?;
        let (reply, answer) = oneshot::channel();
        let request = Request::Call {
            tool: tool.to_owned(),
            args: arguments.to_string(),
            asked,
            lent: Loan::default(),
            reply,
        };
        let stopped = || Error::tool(tr!("le module s'est arrêté"));
        if requests.send(request).await.is_err() {
            return Err(stopped());
        }
        answer.await.unwrap_or_else(|_closed| Err(stopped()))
    }

    /// Fait un geste sur la liste `list` du module `id`, pour la page d'administration.
    ///
    /// Le module le reçoit comme un outil nommé `@liste/geste`. Aucun outil ne peut porter
    /// un tel nom : l'assistant n'y a donc pas accès. Une adresse saisie est permise le temps
    /// du geste ; [`Edited::grant`] dit ce qu'il faut retenir une fois l'élément enregistré.
    ///
    /// # Errors
    ///
    /// Échoue si le module est arrêté, n'a pas cette liste ou refuse le geste.
    pub async fn edit(
        &self,
        id: &str,
        list: &str,
        gesture: Gesture,
        arguments: &Value,
    ) -> Result<Edited, Error> {
        let known = {
            let slots = lock(&self.inner.slots);
            let handle = slots.get(id).and_then(|slot| slot.handle.as_ref());
            let handle = handle.ok_or_else(|| {
                Error::tool(tr!(
                    "cette application n’est pas en marche : autorise-la et enregistre ses réglages"
                ))
            })?;
            let known = handle
                .manifest
                .lists
                .iter()
                .find(|known| known.name == list);
            known
                .cloned()
                .ok_or_else(|| Error::tool(tr!("liste inconnue : {list}", list)))?
        };
        let grants = lock(&self.inner.wanted)
            .0
            .get(id)
            .map(|module| module.grants.clone());
        let grants = grants.unwrap_or_default();
        let item = arguments["id"].as_str().unwrap_or_default();
        let mut arguments = arguments.clone();
        let mut grant = match gesture {
            Gesture::Check | Gesture::Save => fill(
                &known,
                &mut arguments,
                grants.get(&format!("{list}/{item}")),
            )?,
            Gesture::List | Gesture::Delete => Grant::default(),
        };
        let reach = Reach::new(&grant.hosts);
        let mut keys = Vec::new();
        for (field, secret) in &grant.secrets {
            // Le module n'a que l'identifiant de ce qui vient d'être saisi, ou rien.
            let given = if secret.is_empty() {
                String::new()
            } else {
                let id = own_id(&["lent", field]);
                keys.push(Own {
                    id: id.clone(),
                    label: field.clone(),
                    secret: secret.clone(),
                    reach: reach.clone(),
                });
                id
            };
            arguments["values"][field] = given.into();
        }
        let lent = Loan { reach, keys };
        let tool = format!("@{list}/{}", gesture.name());
        let mut answer = self.reserved(id, &tool, &arguments, lent).await?;
        let grant = match gesture {
            Gesture::List => {
                mark(&known, &mut answer, &grants);
                None
            }
            Gesture::Check => None,
            Gesture::Delete => Some((format!("{list}/{item}"), None)),
            Gesture::Save if grant == Grant::default() => None,
            Gesture::Save => {
                // Un nouvel élément reçoit son numéro du module.
                let own = answer["id"].as_str().unwrap_or(item).to_owned();
                if own.is_empty() {
                    return Err(Error::tool(tr!("le module n’a pas nommé cet élément")));
                }
                grant.secrets.retain(|_, secret| !secret.is_empty());
                Some((format!("{list}/{own}"), Some(grant)))
            }
        };
        Ok(Edited { answer, grant })
    }

    /// Interroge une source de médias : `@media/browse`, `@media/search` ou
    /// `@media/resolve`.
    ///
    /// # Errors
    ///
    /// Échoue si le module est arrêté, n'est pas une source ou refuse la demande.
    pub async fn ask_source(
        &self,
        id: &str,
        question: &str,
        arguments: &Value,
    ) -> Result<Value, Error> {
        if !self.is_open(id) {
            return Err(Error::tool(tr!(
                "Ouvre ton profil pour te servir de cette application"
            )));
        }
        let tool = format!("@media/{question}");
        self.reserved(id, &tool, arguments, Loan::default()).await
    }

    /// Appelle une fonction que l'assistant ne voit pas, et lit sa réponse.
    async fn reserved(
        &self,
        id: &str,
        tool: &str,
        arguments: &Value,
        lent: Loan,
    ) -> Result<Value, Error> {
        let stopped = || Error::tool(tr!("le module s'est arrêté"));
        let requests = lock(&self.inner.slots)
            .get(id)
            .and_then(|slot| slot.handle.as_ref())
            .map(|handle| handle.requests.clone())
            .ok_or_else(stopped)?;
        let (reply, answer) = oneshot::channel();
        let request = Request::Call {
            tool: tool.to_owned(),
            args: arguments.to_string(),
            asked: false,
            lent,
            reply,
        };
        if requests.send(request).await.is_err() {
            return Err(stopped());
        }
        let output = answer.await.unwrap_or_else(|_closed| Err(stopped()))?;
        serde_json::from_str(&output.summary)
            .map_err(|error| Error::tool(tr!("réponse du module illisible")).with_source(error))
    }

    /// Règles d'adresses en vigueur pour le module `id`, pour ce qu'il donne à jouer.
    #[must_use]
    pub fn reach(&self, id: &str) -> Reach {
        let wanted = lock(&self.inner.wanted);
        let settings = wanted.0.get(id).filter(|settings| settings.enabled);
        let refused = |settings: &&Settings| {
            settings.permissions.get(Permission::Media.name()) == Some(&Consent::Denied)
        };
        settings
            .filter(|settings| !refused(settings))
            .map_or_else(Reach::default, |settings| {
                let grants = settings.grants.values().flat_map(|grant| &grant.hosts);
                // Voir `allowed`.
                Reach::new(&settings.hosts)
                    .outside()
                    .and(Reach::new(grants))
            })
    }

    /// Le nom sert à retrouver le module d'un bouton : il doit être unique.
    fn display_name(&self, id: &str, manifest: &Manifest) -> String {
        let taken = lock(&self.inner.slots).iter().any(|(other, slot)| {
            other != id
                && owner_of(other) == owner_of(id)
                && slot
                    .handle
                    .as_ref()
                    .is_some_and(|handle| handle.name == manifest.name)
        });
        if taken {
            format!("{} ({})", manifest.name, base_of(id))
        } else {
            manifest.name.clone()
        }
    }

    /// Dit si l'assistant peut regarder les images que donnent les modules.
    pub fn set_sight(&self, sight: bool) {
        self.inner.sight.store(sight, Ordering::Relaxed);
    }

    /// Retire la tuile d'un module arrêté.
    fn clear(&self, id: &str, handle: Option<Handle>) {
        if let Some(handle) = handle {
            if let Some(drawer) = &handle.drawer {
                drawer.close();
            }
            // L'interface a pu se fermer entre-temps.
            drop(self.inner.events.send(Event::Tile {
                module: id.to_owned(),
                source: handle.name,
                widgets: Vec::new(),
            }));
        }
    }
}

/// Résultat d'un geste sur une liste.
#[derive(Debug, Clone, PartialEq)]
pub struct Edited {
    /// Réponse du module, à montrer.
    pub answer: Value,
    /// Élément, sous la forme `liste/numéro`, et ce qu'il faut en retenir ; rien pour
    /// l'oublier.
    pub grant: Option<(String, Option<Grant>)>,
}

/// Lit les adresses et les mots de passe d'un élément saisi. Un mot de passe laissé vide
/// reprend celui de `known`, sauf si l'adresse a changé : il irait à un autre appareil.
fn fill(list: &List, arguments: &mut Value, known: Option<&Grant>) -> Result<Grant, Error> {
    let mut grant = Grant::default();
    let values = &mut arguments["values"];
    for field in list
        .fields
        .iter()
        .filter(|field| field.kind == FieldKind::Url)
    {
        let address = values[&field.key].as_str().unwrap_or_default();
        if !address.is_empty() {
            let rule = field.link.rule(address);
            let rule =
                rule.ok_or_else(|| Error::tool(tr!("adresse incomplète : {address}", address)))?;
            grant.hosts.push(rule);
        }
    }
    let same = known.filter(|known| known.hosts == grant.hosts);
    for field in list
        .fields
        .iter()
        .filter(|field| field.kind == FieldKind::Secret)
    {
        let typed = values[&field.key].as_str().unwrap_or_default();
        let secret = if typed.is_empty() {
            let kept = same.and_then(|known| known.secrets.get(&field.key));
            kept.cloned().unwrap_or_default()
        } else {
            Secret::new(typed)
        };
        grant.secrets.insert(field.key.clone(), secret);
    }
    Ok(grant)
}

/// Réglages de chaque exemplaire. Celui d'une personne reprend ce qu'un administrateur a décidé
/// pour le module : l'accord, les adresses, la place, et les outils éteints ou à confirmer.
fn assemble(modules: &BTreeMap<String, Settings>) -> BTreeMap<String, Settings> {
    let mut all = BTreeMap::new();
    for (id, own) in modules {
        let owner = owner_of(id);
        if owner.is_empty() {
            all.insert(id.clone(), own.clone());
            continue;
        }
        let Some(base) = modules.get(base_of(id)) else {
            continue;
        };
        let allowed = base.members.as_ref();
        let allowed = allowed.is_none_or(|members| members.contains(owner));
        let mut tools = own.tools.clone();
        for (tool, mode) in &base.tools {
            let mine = tools.get(tool).copied();
            let strict = match (mode, mine) {
                (ToolMode::Off, _) | (_, Some(ToolMode::Off)) => ToolMode::Off,
                (ToolMode::Ask, _) => ToolMode::Ask,
                (ToolMode::Free, mine) => mine.unwrap_or(ToolMode::Free),
            };
            tools.insert(tool.clone(), strict);
        }
        let settings = Settings {
            enabled: base.enabled && own.enabled && allowed,
            approved: base.approved.clone(),
            hosts: base.hosts.clone(),
            storage: base.storage,
            minutes: base.minutes,
            tools,
            ..own.clone()
        };
        all.insert(id.clone(), settings);
    }
    all
}

/// Adresses permises par la personne, celles de ses réglages et de ses listes comprises.
fn allowed(manifest: &Manifest, settings: &Settings) -> Reach {
    // Saisir une adresse vaut approbation de son hôte. Une valeur proposée par le module, que
    // personne n'a enregistrée, n'approuve rien.
    let urls = manifest.settings.iter();
    let urls = urls.filter(|setting| setting.kind == SettingKind::Url);
    let typed = urls.filter_map(|setting| {
        let address = settings.settings.get(&setting.key)?.reveal();
        setting.link.rule(address)
    });
    let listed = settings.grants.values().flat_map(|grant| &grant.hosts);
    // Une adresse saisie par la personne peut mener chez elle ; un site qu'un module a demandé, non.
    Reach::new(&settings.hosts)
        .outside()
        .and(Reach::new(listed.cloned().chain(typed)))
}

/// Valeurs à masquer dans le journal du module.
fn hidden(manifest: &Manifest, settings: &Settings) -> Vec<String> {
    // Un réglage que le module ne déclare pas pourrait être un ancien jeton.
    let public = |key: &str| {
        let mut known = manifest.settings.iter();
        known.any(|setting| setting.key == key && setting.kind != SettingKind::Secret)
    };
    let own = settings.settings.iter().filter(|(key, _)| !public(key));
    let listed = settings.grants.values();
    let listed = listed.flat_map(|grant| grant.secrets.values());
    let all = own.map(|(_, value)| value).chain(listed);
    all.map(|value| value.reveal().to_owned()).collect()
}

/// Ce que `configure` donne au module : ses réglages, sans aucun secret, et ce qu'il doit
/// savoir de l'appareil.
fn given(manifest: &Manifest, settings: &Settings, around: &Surroundings) -> Value {
    let mut values = serde_json::Map::new();
    // Un réglage qu'il ne déclare plus ne le regarde pas.
    for setting in &manifest.settings {
        let kept = settings.settings.get(&setting.key);
        let value = match kept.filter(|value| !value.is_empty()) {
            None => setting.default.clone(),
            Some(_) if setting.kind == SettingKind::Secret => own_id(&["settings", &setting.key]),
            Some(value) => value.reveal().to_owned(),
        };
        values.insert(setting.key.clone(), value.into());
    }
    let mut lists = serde_json::Map::new();
    for (key, grant) in &settings.grants {
        if let Some((list, item)) = key.split_once('/') {
            let ids = grant.secrets.keys();
            let ids = ids.map(|field| (field.clone(), own_id(&["lists", key, field]).into()));
            lists.entry(list).or_insert_with(|| json!({}))[item] = Value::Object(ids.collect());
        }
    }
    if !manifest.lists.is_empty() {
        values.insert("lists".to_owned(), lists.into());
    }
    values.insert("language".to_owned(), json!(around.language));
    if manifest.theme {
        let colors = theme::find(&around.theme).colors();
        values.insert("theme".to_owned(), colors);
    }
    if manifest.zone {
        values.insert("zone".to_owned(), json!(around.zone));
    }
    Value::Object(values)
}

/// Ce que le module reçoit à la place d'un secret de ses réglages.
fn own_id(parts: &[&str]) -> String {
    parts.join("/")
}

/// Secrets saisis dans les réglages du module et dans ses listes, avec leurs adresses.
fn own_keys(manifest: &Manifest, settings: &Settings, reach: &Reach) -> Vec<Own> {
    let secret = |setting: &&Setting| setting.kind == SettingKind::Secret;
    let named = manifest
        .settings
        .iter()
        .filter(secret)
        .filter_map(|setting| {
            let secret = settings.settings.get(&setting.key)?;
            Some(Own {
                id: own_id(&["settings", &setting.key]),
                label: setting.label.clone(),
                secret: secret.clone(),
                reach: reach.clone(),
            })
        });
    let listed = settings.grants.iter().flat_map(|(key, grant)| {
        grant.secrets.iter().map(move |(field, secret)| Own {
            id: own_id(&["lists", key, field]),
            label: field.clone(),
            secret: secret.clone(),
            // Celui d'une caméra ne part pas vers une autre.
            reach: Reach::new(&grant.hosts),
        })
    });
    let all = named.chain(listed);
    all.filter(|own| !own.secret.is_empty()).collect()
}

/// Permission nécessaire que la personne a refusée : le module ne peut pas marcher.
fn missing(manifest: &Manifest, settings: &Settings) -> Option<Permission> {
    let mut wishes = manifest.permissions.iter();
    let refused =
        wishes.find(|wish| !wish.optional && wish.consent(settings) == Some(Consent::Denied));
    refused.map(|wish| wish.name)
}

/// Retire tout mot de passe qu'un module rendrait, et dit seulement lesquels sont gardés.
fn mark(list: &List, items: &mut Value, grants: &BTreeMap<String, Grant>) {
    let secrets = || {
        list.fields
            .iter()
            .filter(|field| field.kind == FieldKind::Secret)
    };
    for item in items.as_array_mut().into_iter().flatten() {
        let id = item["id"].as_str().unwrap_or_default();
        let grant = grants.get(&format!("{}/{id}", list.name));
        let kept: Vec<&str> = secrets()
            .map(|field| field.key.as_str())
            .filter(|key| grant.is_some_and(|grant| grant.secrets.contains_key(*key)))
            .collect();
        let kept = json!(kept);
        for field in secrets() {
            item["values"][&field.key] = json!("");
        }
        item["secrets"] = kept;
    }
}

/// Début du nom des outils d'un module : les API de LLM refusent le point.
fn prefix(id: &str) -> String {
    id.replace('.', "_")
}

/// Identifiant d'un module installé sous `id` et qui déclare `own`, vide s'il n'en déclare
/// pas ou ne se lit plus. Installé avant que les modules se nomment, il porte le nom seul :
/// il n'y avait alors que ceux d'`AlbertOS`.
fn identity(id: &str, own: &str) -> String {
    if !own.is_empty() {
        own.to_owned()
    } else if id.contains('.') {
        id.to_owned()
    } else {
        format!("{FIRST_VENDOR}.{id}")
    }
}

/// Module que remplace un fichier nommé `name` et d'identifiant `declared`, ou son nom s'il
/// est nouveau. `known` donne chaque module installé et l'identifiant qu'il déclare.
fn destination<'a>(
    known: impl Iterator<Item = (&'a str, &'a str)>,
    name: &str,
    declared: &str,
) -> String {
    if declared.is_empty() {
        return name.to_owned();
    }
    let mut before = None;
    for (id, own) in known {
        if own == declared || id == declared {
            return id.to_owned();
        }
        if identity(id, own) == declared {
            before = Some(id.to_owned());
        }
    }
    before.unwrap_or_else(|| declared.to_owned())
}

/// Hôte et port d'une adresse, sous la forme approuvée dans la configuration.
#[must_use]
pub fn host_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

/// Empreinte d'un fichier de module, celle que l'on approuve.
#[must_use]
pub fn digest(content: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(content) {
        // Écrire dans une chaîne n'échoue pas.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

async fn find(folder: &Path) -> std::io::Result<BTreeMap<String, Stamp>> {
    let mut files = BTreeMap::new();
    let mut entries = match tokio::fs::read_dir(folder).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(files),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let is_wasm = path
            .extension()
            .is_some_and(|extension| extension == "wasm");
        let (true, Some(id)) = (is_wasm, path.file_stem().and_then(|stem| stem.to_str())) else {
            continue;
        };
        let metadata = tokio::fs::metadata(&path).await?;
        if metadata.is_file() && metadata.len() <= MAX_FILE {
            files.insert(id.to_owned(), (metadata.modified()?, metadata.len()));
        }
    }
    Ok(files)
}

#[async_trait]
impl ToolProvider for Modules {
    fn is_foreign(&self, _: &str) -> bool {
        true
    }

    fn specs(&self, who: &Who) -> Vec<ToolSpec> {
        let wanted = lock(&self.inner.wanted).0.clone();
        let running: Vec<(String, String, Vec<crate::manifest::Tool>)> = {
            let slots = lock(&self.inner.slots);
            let own = |id: &str| slots.get(id).is_some_and(|slot| slot.handle.is_some());
            let running = slots.iter().filter(|(id, _)| {
                let owner = owner_of(id);
                if owner.is_empty() {
                    // Le sien passe avant celui de la maison.
                    who.id().is_empty() || !own(&copy_for(id, who.id()))
                } else {
                    owner == who.id()
                }
            });
            let running = running.filter_map(|(id, slot)| {
                let handle = slot.handle.as_ref()?;
                Some((
                    id.clone(),
                    handle.name.clone(),
                    handle.manifest.tools.clone(),
                ))
            });
            running.collect()
        };
        running
            .iter()
            .flat_map(|(id, name, tools)| {
                let chosen = wanted.get(id).map(|settings| &settings.tools);
                let offered = tools.iter().filter(move |tool| {
                    let mode = chosen.and_then(|modes| modes.get(&tool.name));
                    *mode.unwrap_or(&tool.mode) != ToolMode::Off
                        && self.admits(who, id, Some(&tool.name))
                });
                offered.map(move |tool| ToolSpec {
                    name: format!("{}{SEPARATOR}{}", prefix(base_of(id)), tool.name),
                    description: format!("{name} : {}", tool.description),
                    parameters: tool.parameters.clone(),
                    acts: tool.acts,
                })
            })
            .collect()
    }

    async fn call(&self, who: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        self.obey(who, name, arguments, true).await
    }

    async fn call_unseen(
        &self,
        who: &Who,
        name: &str,
        arguments: &Value,
    ) -> Result<ToolOutput, Error> {
        self.obey(who, name, arguments, false).await
    }
}

impl Modules {
    async fn obey(
        &self,
        who: &Who,
        name: &str,
        arguments: &Value,
        asked: bool,
    ) -> Result<ToolOutput, Error> {
        let unknown = || Error::tool(tr!("outil inconnu : {name}", name));
        let (id, tool) = self.locate(who, name).ok_or_else(unknown)?;
        match self.mode(&id, tool).ok_or_else(unknown)? {
            ToolMode::Free => self.run(&id, tool, arguments, asked).await,
            ToolMode::Ask => self.hold(who, &id, tool, arguments),
            ToolMode::Off => Err(unknown()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_identifiant_dit_quel_module_remplacer() {
        let id = "albertos.meteo";
        let place = |known: &[(&'static str, &'static str)], declared: &str| {
            destination(known.iter().copied(), "meteo-1", declared)
        };
        assert_eq!(place(&[], id), id);
        assert_eq!(place(&[], ""), "meteo-1");
        assert_eq!(place(&[("autre", id)], id), "autre");
        // Un module d'avant les identifiants garde ses réglages.
        assert_eq!(place(&[("meteo", "")], id), "meteo");
        assert_eq!(place(&[("meteo", ""), ("z", id)], id), "z");
        // Celui d'un autre auteur n'est pas touché.
        assert_eq!(place(&[("meteo", "")], "autre.meteo"), "autre.meteo");
        assert_eq!(place(&[("meteo", "autre.meteo")], id), id);
    }
}
