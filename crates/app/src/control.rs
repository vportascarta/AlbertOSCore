//! Applique la configuration à tous les services, au démarrage et à chaud.

mod people;

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use albertos_admin::device::{Device, Hardware, Load, Mode, Offer, Request, Share, WidgetName};
use albertos_admin::pass::Passes;
use albertos_admin::store::Offered;
use albertos_admin::{
    Backend, Change as PersonChange, Identity, Place, Recollection, Supply, Todo,
};
use albertos_core::attachment::{Helpers, Reads};
use albertos_core::clock;
use albertos_core::config::{
    Audio, Channel, Config, Consent, FollowUp, Module as Settings, Secret, Slot, host_name,
    is_local,
};
use albertos_core::conversation::Conversations;
use albertos_core::database::{Database, Search, Talk};
use albertos_core::discover::{self, Found, Sort};
use albertos_core::journal::Journal;
use albertos_core::memory::{Edit, Memory};
use albertos_core::page::Pages;
use albertos_core::people::{People, Who, base_of, copy_for, owner_of};
use albertos_core::provider::LanguageModel;
use albertos_core::reminder::{Action, Reminder, Reminders};
use albertos_core::tool::{Builtin, ToolProvider};
use albertos_core::vault::{Content, Credential, Kind, Need, Vault};
use albertos_core::voice::{Session, Voice};
use albertos_core::volume::{Change, Target, Volumes};
use albertos_core::widget::Widget;
use albertos_core::work::Work;
use albertos_core::{Assistant, Error, Event};
use albertos_host::{
    Accounts, Asking, Gesture, Installed, Limits, Manifest, Modules, Permission, State, Status,
    Wanting,
};
use albertos_i18n::{Language, mark, set_language, tr, translate};
use albertos_local::{Engines, Entry, Library};
use albertos_media::catalog::Catalog;
use albertos_media::decoder::Decoder;
use albertos_media::folder::Folder;
use albertos_media::player::Player;
use albertos_media::shelf::Shelf;
use albertos_media::studio::Studio;
use albertos_media::tools::{self, MediaTools};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::audio::{Alsa, Direction, devices};
use crate::bluetooth::Bluetooth;
use crate::forms;
use crate::helper::Helper;
use crate::history::{History, Item};
use crate::line::LineIn;
use crate::pieces::{Look, Pieces, Reader};
use crate::reported::Reported;
use crate::{
    bluetooth, hardware, home, layout, line, local, pieces, places, screen, shelf, store, system,
    update, works,
};

/// Attente entre deux lectures de la liste des applications signalées.
const REPORTED: Duration = Duration::from_hours(6);
/// Même chose quand elle n'est pas arrivée : le réseau vient souvent après le démarrage.
const REPORTED_RETRY: Duration = Duration::from_mins(10);

/// Essais, d'un quart de seconde, pour lire un module qui vient d'arriver : l'appareil le
/// compile d'abord.
const COMPILING: usize = 240;

struct Inner {
    folder: PathBuf,
    /// Personnes de la maison, et celle qui est devant l'écran.
    people: People,
    /// Ce que l'assistant retient, pour la maison et pour chacun.
    memory: Memory,
    config: Mutex<Config>,
    /// Sérialise les enregistrements venus de plusieurs navigateurs.
    saving: Mutex<()>,
    assistant: Assistant,
    session: Session,
    modules: Modules,
    audio: Alsa,
    /// Modèles de la voix dans l'appareil, et le programme qui les fait tourner.
    library: Library,
    engines: Engines,
    /// Oreille pendant « Ne pas déranger ».
    rest_ears: Mutex<RestEars>,
    /// Applications signalées comme malveillantes.
    reported: Reported,
    /// Décodeur et lecteur des médias.
    studio: Studio,
    pieces: Pieces,
    /// Ce que sait lire chaque modèle, une fois son service interrogé.
    reads: Mutex<BTreeMap<Slot, Reads>>,
    /// Dernières fiches du magasin montrées : ce que la personne a lu avant d'installer.
    shown: Mutex<BTreeMap<String, Offered>>,
    /// Change à chaque réglage appliqué : une réponse en retard ne compte plus.
    turn: AtomicU64,
    bluetooth: Bluetooth,
    journal: Journal,
    identity: Identity,
    /// Accès ouvert à un téléphone par un code QR.
    passes: Passes,
    /// Coffre des identifiants, s'il s'est ouvert.
    vault: Option<Vault>,
    /// Comptes en ligne, gardés dans le coffre.
    accounts: Option<Accounts>,
    database: Database,
    history: History,
    reminders: Reminders,
    /// Widgets proposés par chaque module, pour choisir ceux de la page de repos.
    widgets: Mutex<BTreeMap<String, Offer>>,
    events: mpsc::UnboundedSender<Event>,
}

/// Ce que « Ne pas déranger » fait de l'écoute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RestEars {
    /// La période en cours coupe l'écoute.
    cut: bool,
    /// Quelqu'un l'a rétablie jusqu'à la fin de cette période.
    lifted: bool,
}

/// Services de l'appareil, réglés par une même configuration.
///
/// Les clones désignent les mêmes services.
#[derive(Clone)]
pub struct Control {
    /// Pour qui il agit ; sinon, pour qui est devant l'écran.
    who: Option<Who>,
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Control")
            .field("folder", &self.inner.folder)
            .finish_non_exhaustive()
    }
}

fn open_vault(folder: &Path, events: &mpsc::UnboundedSender<Event>) -> Option<Vault> {
    let vault = Vault::open(folder).map_err(|error| {
        tracing::error!(%error, "{}", tr!("coffre des identifiants fermé"));
        drop(events.send(Event::Failure(error.message().to_owned())));
    });
    vault.ok()
}

/// Donne le coffre et ses comptes en ligne aux modules.
fn lend(
    vault: Option<&Vault>,
    modules: &Modules,
    config: &Config,
) -> Result<Option<Accounts>, Error> {
    let Some(vault) = vault else {
        return Ok(None);
    };
    modules.set_vault(vault.clone());
    let accounts = Accounts::new(vault.clone(), config)?;
    modules.set_accounts(accounts.clone());
    Ok(Some(accounts))
}

/// Illisibles, les profils n'ouvrent rien : l'écran reste en invité.
fn open_people(folder: &Path, events: &mpsc::UnboundedSender<Event>) -> People {
    People::open(folder).unwrap_or_else(|error| {
        tracing::error!(%error, "{}", tr!("profils inaccessibles"));
        drop(events.send(Event::Failure(error.message().to_owned())));
        People::closed()
    })
}

impl Control {
    fn of(inner: Arc<Inner>) -> Self {
        Self { who: None, inner }
    }

    /// Prépare les services avec la configuration de `folder`.
    ///
    /// Une configuration illisible est mise de côté et signalée à l'écran : un
    /// appareil au mur doit démarrer pour pouvoir être réparé.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est pas accessible en écriture ou si le moteur de
    /// modules ne peut pas démarrer.
    pub fn new(folder: &Path, events: mpsc::UnboundedSender<Event>) -> Result<Self, Error> {
        Self::with_recorder(folder, events, crate::audio::RECORDER.into())
    }

    /// Même chose, avec un autre programme pour lire le micro, pour les essais.
    ///
    /// # Errors
    ///
    /// Échoue comme [`Control::new`].
    pub fn with_recorder(
        folder: &Path,
        events: mpsc::UnboundedSender<Event>,
        recorder: PathBuf,
    ) -> Result<Self, Error> {
        let mut config = Config::load(folder).unwrap_or_else(|error| {
            tracing::error!(%error, "{}", tr!("configuration ignorée"));
            set_aside(folder);
            // Le récepteur vit aussi longtemps que l'interface.
            drop(events.send(Event::Failure(error.message().to_owned())));
            Config::recover(folder)
        });
        set_language(Language::from_code(&config.language));
        let people = open_people(folder, &events);
        // Avec des profils, chacun entre avec son NIP.
        if config.admin.code.is_empty() && people.is_empty() {
            config.admin.code = albertos_admin::new_code();
            config.save(folder)?;
        }
        let (volumes, pages) = (Volumes::default(), Pages::default());
        let model = albertos_llm::OpenAi::new("http://localhost", Secret::default())?;
        let database = Database::open(&folder.join("history.db"))?;
        let reminders = Reminders::open(database.clone(), events.clone())?;
        let journal = Journal::open(database.clone());
        journal.conversations().keep(config.display.history);
        let modules = Modules::new(
            folder.join("modules"),
            &config,
            Limits::default(),
            events.clone(),
            &journal,
            reminders.clone(),
        )?;
        // Sans son coffre, l'appareil sert encore à tout le reste.
        let vault = open_vault(folder, &events);
        let accounts = lend(vault.as_ref(), &modules, &config)?;
        let audio = Alsa::new(config.audio.clone(), recorder);
        let studio = studio(folder, database.clone(), &audio, &modules);
        let pieces = Pieces::new(files(folder), studio.clone());
        let memory = Memory::new(folder);
        memory.allow_guests(config.profiles.guest_memory);
        let mut tools: Vec<Arc<dyn ToolProvider>> = vec![
            Arc::new(Builtin),
            Arc::new(volumes.clone()),
            Arc::new(pages.clone()),
            Arc::new(reminders.clone()),
            Arc::new(modules.clone()),
            Arc::new(memory.clone()),
        ];
        // Sans de quoi lire un média, l'assistant n'en propose pas.
        if studio.decoder.missing().is_none() {
            tools.push(Arc::new(MediaTools::new(studio.catalog.clone())));
            tools.push(Arc::new(Look(pieces.clone())));
        }
        let assistant = Assistant::new(model, tools, events.clone(), &journal);
        assistant.set_people(people.clone());
        assistant.set_memory(memory.clone());
        let session = Session::new(
            assistant.clone(),
            Voice::default(),
            audio.clone(),
            audio.clone(),
            events.clone(),
            &journal,
        );
        let control = Self {
            who: None,
            inner: Arc::new(Inner {
                folder: folder.to_owned(),
                people,
                memory,
                config: Mutex::new(config.clone()),
                saving: Mutex::default(),
                assistant,
                session,
                modules,
                audio,
                library: Library::new(folder.join("voice")),
                engines: Engines::new(),
                rest_ears: Mutex::default(),
                reported: Reported::new(folder),
                bluetooth: start_bluetooth(&studio.catalog),
                studio,
                pieces,
                reads: Mutex::default(),
                shown: Mutex::default(),
                turn: AtomicU64::new(0),
                journal,
                identity: Identity::open(folder)?,
                passes: Passes::default(),
                history: History::new(database.clone()),
                vault,
                accounts,
                database,
                reminders,
                widgets: Mutex::default(),
                events,
            }),
        };
        control.relate(&volumes, &pages);
        // Avant le premier lancement, et même sans réseau.
        let known = control.inner.reported.digests();
        control.inner.modules.set_reported(known);
        control.inner.bluetooth.set(config.bluetooth, &config.name);
        if let Err(error) = control.apply(&config) {
            tracing::error!(%error, "{}", tr!("réglage inutilisable"));
            control.emit(Event::Failure(error.message().to_owned()));
        }
        control.look();
        Ok(control)
    }

    /// Donne aux outils et aux modèles le moyen d'agir sur l'appareil, sans le retenir.
    fn relate(&self, volumes: &Volumes, pages: &Pages) {
        let weak = Arc::downgrade(&self.inner);
        self.inner.library.on_change({
            let weak = Weak::clone(&weak);
            // Un modèle arrivé sert tout de suite.
            move |change| {
                if let Some(inner) = weak.upgrade() {
                    let control = Self::of(inner);
                    local::announce(control.alarms(), change);
                    if let Err(error) = control.refresh_voice() {
                        control.report(&error);
                    }
                }
            }
        });
        self.inner.modules.on_consent({
            let weak = Weak::clone(&weak);
            move |module, permission, consent| {
                if let Some(inner) = weak.upgrade() {
                    let control = Self::of(inner);
                    if let Err(error) = control.allow(module, permission, consent) {
                        control.report(&error);
                    }
                }
            }
        });
        pages.connect(
            {
                let weak = Weak::clone(&weak);
                move || {
                    let config = weak.upgrade().map(|inner| Self::of(inner).config());
                    let display = config.map_or_default(|config| config.display);
                    let who = weak.upgrade().map(|inner| inner.people.who());
                    let display = display.seen_by(&who.unwrap_or(Who::Guest));
                    let pages = display.home().into_owned();
                    pages.into_iter().map(|page| page.name).collect()
                }
            },
            {
                let events = self.inner.events.clone();
                // L'interface a pu se fermer : il n'y a alors plus rien à montrer.
                move |rank| drop(events.send(Event::ShowPage(rank)))
            },
        );
        volumes.connect(move |target, change| {
            let inner = weak
                .upgrade()
                .ok_or_else(|| Error::tool(tr!("L'appareil s'arrête")))?;
            Self::of(inner).set_volume(target, change)
        });
    }

    /// Session qui traite les demandes.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.inner.session
    }

    /// Médias de l'appareil.
    #[must_use]
    pub fn studio(&self) -> &Studio {
        &self.inner.studio
    }

    /// Modules installés.
    #[must_use]
    pub fn modules(&self) -> &Modules {
        &self.inner.modules
    }

    /// Envoie `event` à l'écran.
    pub fn emit(&self, event: Event) {
        // L'interface a pu se fermer : il n'y a alors plus rien à montrer.
        drop(self.inner.events.send(event));
    }

    /// Construit tout avant de changer quoi que ce soit : un réglage fautif ne
    /// laisse pas l'appareil à moitié configuré.
    fn apply(&self, config: &Config) -> Result<(), Error> {
        let main = albertos_llm::language_model(&config.llm)?;
        let fallback = config
            .llm_fallback
            .as_ref()
            .map(albertos_llm::language_model)
            .transpose()?;
        let voice = self.voice(config)?;
        clock::set_zone(&config.clock.zone)?;
        update::save(&self.inner.folder, &config.update)?;

        let instructions = format!(
            "Langue de l'appareil : {}.\n{}",
            config.language, config.instructions
        );
        let describer = config.llm_images.as_ref();
        let describer = describer.map(albertos_llm::language_model).transpose()?;
        self.ask_abilities(&main, fallback.as_ref(), describer.as_ref());
        let helpers = Helpers {
            describer,
            scribe: Some(Arc::new(self.reader())),
        };
        self.inner
            .assistant
            .set_models(main, fallback, &instructions, helpers);
        // Avant de prévenir l'écran, qui se redessine dans la nouvelle langue.
        set_language(Language::from_code(&config.language));
        self.inner.audio.set_config(config.audio.clone());
        self.inner.session.set_voice(voice);
        self.give_modules(config);
        if let Some(accounts) = &self.inner.accounts {
            accounts.set_config(config);
        }
        // En dernier : l'écran demande aux modules ce qui est permis.
        self.show(config);
        Ok(())
    }

    /// Lit les documents et les sons dans la maison ; la transcription est prise au moment
    /// de s'en servir, car un modèle peut arriver entre-temps.
    fn reader(&self) -> Reader {
        let weak = Arc::downgrade(&self.inner);
        Reader {
            decoder: self.inner.studio.decoder.clone(),
            ear: Box::new(move || {
                let control = Self::of(weak.upgrade()?);
                let config = control.config();
                let here = control.inner.library.has(&config.local.speech);
                let voice = control.voice(&config).ok()?;
                voice.stt.filter(|_| here || is_local(&config.stt.address))
            }),
        }
    }

    /// Demande à chaque service ce que son modèle lit, sans attendre.
    fn ask_abilities(
        &self,
        main: &Arc<dyn LanguageModel>,
        fallback: Option<&Arc<dyn LanguageModel>>,
        describer: Option<&Arc<dyn LanguageModel>>,
    ) {
        let models = [
            (Slot::Main, Some(main)),
            (Slot::Fallback, fallback),
            (Slot::Images, describer),
        ];
        let models: Vec<_> = models
            .into_iter()
            .filter_map(|(slot, model)| Some((slot, Arc::clone(model?))))
            .collect();
        let turn = self.inner.turn.fetch_add(1, Ordering::SeqCst) + 1;
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(&self.inner);
        runtime.spawn(async move {
            let (mut known, mut sight) = (BTreeMap::new(), false);
            for (slot, model) in models {
                let reads = model.reads().await;
                sight |= slot != Slot::Fallback && reads.image && model.takes_files();
                known.insert(slot, reads);
            }
            let Some(inner) = weak.upgrade() else { return };
            if inner.turn.load(Ordering::SeqCst) != turn {
                return;
            }
            let control = Self::of(inner);
            control.inner.modules.set_sight(sight);
            let mut reads = control.reads_now();
            if *reads != known {
                *reads = known;
                drop(reads);
                control.show(&control.config());
            }
        });
    }

    fn reads_now(&self) -> MutexGuard<'_, BTreeMap<Slot, Reads>> {
        self.inner
            .reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Ce que l'on peut joindre à une demande.
    #[must_use]
    pub fn pieces(&self) -> &Pieces {
        &self.inner.pieces
    }

    /// Vrai si un geste réservé doit demander le code d'administration. Avec des profils, c'est
    /// le NIP qui a ouvert la page.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        let config = self.config();
        // Au premier démarrage, personne n'a encore vu ce code.
        let coded = config.welcomed && !config.admin.code.is_empty();
        self.inner.people.is_empty() && coded || self.left_open()
    }

    /// Vrai si un profil est laissé ouvert pour toujours : n'importe qui peut être devant, et ce
    /// qui compte redemande son NIP.
    #[must_use]
    pub fn left_open(&self) -> bool {
        self.config().profiles.leave_after == 0 && self.inner.people.here().is_some()
    }

    /// Accepte le code d'administration saisi à l'écran, ou le NIP de qui y a laissé son profil.
    ///
    /// # Errors
    ///
    /// Échoue si ce n'est pas le bon.
    pub fn unlock(&self, code: &str) -> Result<(), Error> {
        if let Some(person) = self.inner.people.here() {
            return self.check_pin(&person.id, code.trim()).map(drop);
        }
        let good = self.config().admin.code;
        if code.trim().eq_ignore_ascii_case(good.reveal()) {
            return Ok(());
        }
        Err(Error::config(tr!("Ce n’est pas le bon code.")))
    }

    fn accounts(&self) -> Result<&Accounts, Error> {
        let missing = || Error::config(tr!("le coffre des identifiants ne répond pas"));
        self.inner.accounts.as_ref().ok_or_else(missing)
    }

    /// Adresse de l'administration vue du réseau, et son code d'accès.
    ///
    /// Le code est vide si la page est désactivée, ou si chacun y entre avec son NIP.
    #[must_use]
    pub fn access(&self) -> (String, String) {
        let admin = self.config().admin;
        let Ok(address) = admin.listen.parse::<SocketAddr>() else {
            return (tr!("Page désactivée").to_owned(), String::new());
        };
        let host = if address.ip().is_unspecified() {
            local_address().unwrap_or_else(|| "adresse-de-l-appareil".to_owned())
        } else {
            address.ip().to_string()
        };
        // N'importe qui peut être devant l'écran : avec des profils, il ne montre aucun code.
        let code = if self.inner.people.is_empty() {
            admin.code.reveal().to_owned()
        } else {
            String::new()
        };
        (format!("https://{host}:{}", address.port()), code)
    }

    /// Vrai si l'administration est ouverte : un téléphone peut alors la joindre.
    #[must_use]
    pub fn is_served(&self) -> bool {
        self.config().admin.listen.parse::<SocketAddr>().is_ok()
    }

    /// Empreinte du certificat de l'administration, à comparer dans le navigateur.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        self.inner.identity.fingerprint()
    }

    /// Minuteurs, rappels et tâches programmées.
    #[must_use]
    pub fn alarms(&self) -> &Reminders {
        &self.inner.reminders
    }

    /// Fait sonner ce qui arrive et mène les tâches programmées, sans fin.
    pub async fn background(self) {
        let (session, reminders) = (self.session().clone(), self.alarms().clone());
        tokio::join!(
            albertos_core::background::run(session, reminders, || self.config().notify),
            self.inner.engines.clone().run(),
            self.watch_reported(),
        );
    }

    /// Demande de temps en temps quelles applications sont signalées comme malveillantes.
    async fn watch_reported(&self) {
        loop {
            let known = self.learn_reported().await;
            sleep(if known { REPORTED } else { REPORTED_RETRY }).await;
        }
    }

    /// Lit la liste des applications signalées ; faux si elle n'est pas arrivée. Celle d'avant
    /// sert alors toujours.
    async fn learn_reported(&self) -> bool {
        let url = self.config().update.url;
        if url.is_empty() {
            return true;
        }
        match self.inner.reported.refresh(&url).await {
            Ok(Some(digests)) => self.inner.modules.set_reported(digests),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("applications signalées inconnues"));
                return false;
            }
        }
        true
    }

    /// Conversations gardées sur l'appareil.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.inner.history
    }

    /// Efface une conversation gardée, et ce que la page web a suivi de ses demandes.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_talk(&self, id: u64) -> Result<(), Error> {
        let traces = self.inner.journal.conversations();
        let who = self.who();
        for owner in who.hears().into_iter().filter(|owner| who.rules(owner)) {
            match self.inner.history.read(owner, id) {
                Ok(Some((time, items))) => traces.forget(&followed(traces, time, &items)),
                Ok(None) => {}
                // Illisible, elle s'efface quand même.
                Err(error) => {
                    tracing::warn!(%error, "{}", tr!("traces de la conversation inconnues"));
                }
            }
            self.inner.history.forget(owner, id)?;
        }
        // L'assistant ne doit pas citer ce que l'on vient d'effacer.
        self.inner.assistant.forget();
        Ok(())
    }

    /// Transmet un bouton touché, et reprend la conversation qui l'attendait.
    pub fn press(&self, source: &str, button: &str) {
        self.inner.assistant.choose(button);
        if !tools::is_choice(button) {
            return self.modules().action(source, button);
        }
        let (control, button) = (self.clone(), button.to_owned());
        tokio::spawn(async move {
            let tools = MediaTools::new(control.studio().catalog.clone());
            if let Some(Err(error)) = tools.press(&button).await {
                control.report(&error);
            }
        });
    }

    /// Quitte la conversation à l'écran : une confirmation en attente est abandonnée.
    pub fn leave_talk(&self) {
        self.inner.assistant.abandon();
    }

    /// Commence une nouvelle conversation, comme après un long silence. L'historique reste.
    pub fn new_conversation(&self) {
        self.inner.assistant.forget();
    }

    /// Efface toutes les conversations de la personne : gardées, suivies par la page web, et
    /// celle dont l'assistant se souvient.
    pub fn forget_talks(&self) {
        let who = self.who();
        let mut owners = who.hears().to_vec();
        owners.dedup();
        for owner in owners.into_iter().filter(|owner| who.rules(owner)) {
            self.forget_talks_of(owner);
        }
    }

    /// Conversations de la personne devant l'écran et de la maison qui contiennent `text`, la
    /// plus récente d'abord ; vrai pour celles qu'elle peut effacer.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn talks(&self, text: &str) -> Result<Vec<(Talk, bool)>, Error> {
        let who = self.who();
        let mut owners = who.hears().to_vec();
        owners.dedup();
        let mut found = Vec::new();
        for owner in owners {
            let talks = self.inner.history.list(owner, text)?;
            found.extend(talks.into_iter().map(|talk| (talk, who.rules(owner))));
        }
        found.sort_by_key(|(talk, _)| std::cmp::Reverse(talk.id));
        Ok(found)
    }

    /// Moment et contenu de l'une d'elles, si elle n'est pas effacée.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn talk(&self, id: u64) -> Result<Option<(u64, Vec<Item>)>, Error> {
        let who = self.who();
        let [house, own] = who.hears();
        match self.inner.history.read(own, id)? {
            None if house != own => self.inner.history.read(house, id),
            found => Ok(found),
        }
    }

    fn forget_talks_of(&self, owner: &str) {
        if let Err(error) = self.inner.history.clear(owner) {
            self.report(&error);
        }
        self.inner.journal.conversations().clear(owner);
        self.inner.reminders.works().clear(owner);
        if self.inner.people.who().id() == owner {
            self.inner.assistant.forget();
        }
    }

    /// Enregistre la réponse à une permission, et la fait suivre au module.
    fn allow(&self, module: &str, permission: Permission, consent: Consent) -> Result<(), Error> {
        self.change(|config| {
            // Un module retiré entre-temps ne revient pas dans la configuration.
            if let Some(module) = config.modules.get_mut(module) {
                let name = permission.name().to_owned();
                module.permissions.insert(name, consent);
            }
        })?;
        self.give_modules(&self.config());
        Ok(())
    }

    /// Identifiants qui répondraient à ce besoin du module `module` : ceux de la personne qu'il
    /// sert, puis ceux de la maison.
    pub(crate) fn fitting(&self, module: &str, need: &Need) -> Vec<Credential> {
        let Some(vault) = &self.inner.vault else {
            return Vec::new();
        };
        let mut owners = vec![owner_of(module), ""];
        owners.dedup();
        let lists = owners.into_iter();
        let lists = lists.map(|owner| vault.fitting(owner, need).unwrap_or_default());
        lists.flatten().collect()
    }

    /// Règle un canal de notification, dès son prochain envoi.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn choose_channel(
        &self,
        module: &str,
        channel: &str,
        settings: Channel,
    ) -> Result<(), Error> {
        self.change(|config| {
            // Un module absent de la configuration n'est pas approuvé : rien à régler.
            if let Some(module) = config.modules.get_mut(module) {
                module.channels.insert(channel.to_owned(), settings);
            }
        })?;
        self.give_modules(&self.config());
        Ok(())
    }

    /// Choisit le micro et le haut-parleur, dès la prochaine ouverture.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn choose_audio(&self, audio: Audio) -> Result<(), Error> {
        self.change(|config| config.audio = audio.clone())?;
        self.inner.audio.set_config(audio);
        Ok(())
    }

    /// Règle un volume, tout de suite, et rend sa nouvelle valeur.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn set_volume(&self, target: Target, change: Change) -> Result<u8, Error> {
        let mut level = 0;
        self.change(|config| level = config.audio.set_volume(target, change))?;
        self.inner.audio.set_config(self.config().audio);
        Ok(level)
    }

    /// Dossier des données d'AlbertOS.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.inner.folder
    }

    /// Téléphones et enceintes.
    #[must_use]
    pub fn bluetooth(&self) -> &Bluetooth {
        &self.inner.bluetooth
    }

    /// Modèles de la voix dans l'appareil.
    #[must_use]
    pub fn library(&self) -> &Library {
        &self.inner.library
    }

    /// Services vocaux de `config` : ceux de l'appareil d'abord, puis les serveurs.
    fn voice(&self, config: &Config) -> Result<Voice, Error> {
        let mut voice = albertos_llm::voice(config)?;
        local::complete(&mut voice, config, &self.inner.library, &self.inner.engines);
        // Oreille coupée, le micro ne s'ouvre jamais de lui-même.
        let open = !config.wake.paused && !self.is_resting_deaf();
        voice.ring = open;
        if !open {
            voice.wake = None;
        }
        Ok(voice)
    }

    /// Cesse d'écouter le mot de réveil, ou recommence.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn pause_wake(&self, paused: bool) -> Result<(), Error> {
        self.rest_ears().lifted = !paused;
        self.change(|config| config.wake.paused = paused)?;
        self.refresh_voice()
    }

    fn rest_ears(&self) -> MutexGuard<'_, RestEars> {
        let ears = self.inner.rest_ears.lock();
        ears.unwrap_or_else(PoisonError::into_inner)
    }

    /// Vrai si « Ne pas déranger » coupe l'écoute en ce moment.
    #[must_use]
    pub fn is_resting_deaf(&self) -> bool {
        let ears = *self.rest_ears();
        ears.cut && !ears.lifted
    }

    /// Coupe ou rend l'écoute quand la période « Ne pas déranger » commence ou finit ; à appeler
    /// chaque seconde. Vrai si quelque chose a changé.
    #[must_use = "l’oreille montrée à l’écran a changé"]
    pub fn follow_rest(&self) -> bool {
        let rest = self.config().notify.rest;
        let cut = rest.deaf && rest.is_active();
        let was = std::mem::replace(&mut self.rest_ears().cut, cut);
        if was == cut {
            return false;
        }
        // Chaque période repart de son réglage.
        self.rest_ears().lifted = false;
        if let Err(error) = self.refresh_voice() {
            self.report(&error);
        }
        true
    }

    /// Reprend les services vocaux : un modèle vient d'arriver, de partir ou d'être choisi.
    ///
    /// # Errors
    ///
    /// Échoue si un réglage est inutilisable.
    pub fn refresh_voice(&self) -> Result<(), Error> {
        let config = self.config();
        self.inner.session.set_voice(self.voice(&config)?);
        self.show(&config);
        Ok(())
    }

    /// Choisit quand rouvrir le micro après une réponse.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn choose_follow_up(&self, mode: FollowUp) -> Result<(), Error> {
        self.change(|config| config.follow_up = mode)?;
        self.refresh_voice()
    }

    /// Change les réglages faits à l'écran, sans toucher aux services.
    ///
    /// # Errors
    ///
    /// Échoue si un réglage est inutilisable ou si l'écriture échoue.
    pub fn change(&self, edit: impl FnOnce(&mut Config)) -> Result<(), Error> {
        let _saving = self
            .inner
            .saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = self.config();
        let mut config = before.clone();
        edit(&mut config);
        clock::set_zone(&config.clock.zone)?;
        update::save(&self.inner.folder, &config.update)?;
        config.save(&self.inner.folder)?;
        tell_system(&before, &config)?;
        self.obey_history(&config);
        self.store(config.clone());
        // Ensuite seulement : l'écran relit ce qui est enregistré.
        self.show(&config);
        // Un module qui dessine doit reprendre ses images dans les nouvelles couleurs.
        if before.display.theme != config.display.theme {
            self.give_modules(&config);
        }
        Ok(())
    }

    /// Accepte la nouvelle version du module `id`, si c'est bien celle d'empreinte `digest`.
    ///
    /// # Errors
    ///
    /// Échoue si le fichier a changé entre-temps ou si l'écriture échoue.
    pub fn accept_module(&self, id: &str, digest: &str) -> Result<(), Error> {
        let status = self.inner.modules.status();
        let status = status.iter().find(|status| status.id == id);
        let mut done = Err(Error::config(tr!("Cette application n’est plus installée")));
        self.change(|config| {
            if let (Some(status), Some(settings)) = (status, config.modules.get_mut(id)) {
                done = shelf::accept(settings, status, digest);
            }
        })?;
        done?;
        self.give_modules(&self.config());
        Ok(())
    }

    fn shown(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Offered>> {
        let shown = self.inner.shown.lock();
        shown.unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Autorise le module `id` qu'on vient d'installer, s'il ne demande rien de plus que `read`.
    /// Sinon, il attend un accord comme un autre.
    async fn agree_as_read(&self, id: &str, read: &Manifest) -> Result<(), Error> {
        let asks = |manifest: &Manifest| shelf::asks(manifest, &Settings::default());
        for _ in 0..COMPILING {
            let all = self.inner.modules.status();
            let status = all.into_iter().find(|status| status.id == id);
            let Some(status) = status.filter(|status| status.state != State::Failed) else {
                return Ok(());
            };
            if let Some(manifest) = &status.manifest {
                if asks(manifest) == asks(read) {
                    return self.agree(id, &status.digest);
                }
                return Ok(());
            }
            sleep(Duration::from_millis(250)).await;
        }
        Ok(())
    }

    /// Met à jour les modules signés par AlbertOS, si la personne le veut et si la nouvelle
    /// version ne demande rien de plus. Les autres attendent dans Réglages > Modules.
    pub async fn update_modules(&self) {
        let config = self.config();
        if !config.update.modules || config.update.url.is_empty() {
            return;
        }
        let offers = match store::list(&config.update.url, &config.language).await {
            Ok(offers) => offers,
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("mise à jour des modules impossible"));
                return;
            }
        };
        for status in self.inner.modules.status() {
            let allowed = config
                .modules
                .get(&status.id)
                .is_some_and(|settings| settings.enabled && settings.approved == status.digest);
            let next = shelf::next(&status, &offers).filter(|offer| allowed && offer.signed);
            let Some(offer) = next else { continue };
            match self.renew(&config.update.url, &status, offer).await {
                Ok(true) => {
                    tracing::info!(
                        module = status.id,
                        version = offer.version,
                        "{}",
                        tr!("module mis à jour")
                    );
                }
                Ok(false) => {
                    tracing::info!(
                        module = status.id,
                        version = offer.version,
                        "{}",
                        tr!("la nouvelle version du module attend un accord")
                    );
                }
                Err(error) => {
                    tracing::warn!(module = status.id, %error, "{}", tr!("mise à jour des modules impossible"));
                }
            }
        }
    }

    async fn renew(&self, base: &str, old: &Status, offer: &Offered) -> Result<bool, Error> {
        let content = store::fetch_signed(base, &offer.id, &offer.version).await?;
        let Some(digest) = self.inner.modules.renew(&old.id, &content).await? else {
            return Ok(false);
        };
        self.change(|config| {
            // La personne a pu le désactiver ou en changer pendant le téléchargement.
            if let Some(settings) = config.modules.get_mut(&old.id)
                && settings.enabled
                && settings.approved == old.digest
            {
                settings.approved = digest;
            }
        })?;
        self.give_modules(&self.config());
        Ok(true)
    }

    /// Change la langue de l'écran, de la voix, des réponses et des modules.
    ///
    /// # Errors
    ///
    /// Échoue si la configuration ne s'applique pas ou ne s'enregistre pas.
    pub fn choose_language(&self, code: &str) -> Result<(), Error> {
        let mut config = self.config();
        code.clone_into(&mut config.language);
        // Contrairement à `change`, refait aussi la voix, l'assistant et les modules.
        self.save(config)
    }

    /// Désactiver l'historique efface ce qui était gardé.
    fn obey_history(&self, config: &Config) {
        self.inner
            .journal
            .conversations()
            .keep(config.display.history);
        if self.config().display.history && !config.display.history {
            // C'est toute la maison qui n'en garde plus.
            self.forget_talks_of("");
            for person in self.inner.people.list() {
                self.forget_talks_of(&person.id);
            }
        }
    }

    fn store(&self, config: Config) {
        self.inner.bluetooth.set(config.bluetooth, &config.name);
        self.inner.memory.allow_guests(config.profiles.guest_memory);
        *self
            .inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = config;
    }

    fn show(&self, config: &Config) {
        let served = local::without_replaced(config, &self.inner.library);
        let here = self.inner.library.has(&config.local.speech);
        self.emit(Event::Settings {
            online: served.is_online(),
            voice: here || !config.stt.address.is_empty(),
            display: config.display.seen_by(&self.inner.people.who()),
        });
    }

    /// Retient les widgets que `module` propose pour la page de repos.
    ///
    /// Les choix notés sous les noms affichés, comme avant les identifiants, sont repris.
    pub fn offered(&self, module: &str, source: &str, widgets: &[Widget]) {
        let mut known = self
            .inner
            .widgets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if widgets.is_empty() {
            known.remove(module);
            return;
        }
        let names = widgets.iter().map(|widget| WidgetName {
            key: widget.key().to_owned(),
            name: widget.name().to_owned(),
        });
        let offer = Offer {
            name: source.to_owned(),
            widgets: names.collect(),
        };
        if known.get(module) == Some(&offer) {
            return;
        }
        known.insert(module.to_owned(), offer.clone());
        drop(known);
        let mut display = self.config().display;
        if layout::adopt(&mut display, module, &offer)
            && let Err(error) = self.change(|config| {
                layout::adopt(&mut config.display, module, &offer);
            })
        {
            self.report(&error);
        }
    }

    /// Identifiants des widgets que propose `module`.
    #[must_use]
    pub fn known(&self, module: &str) -> Vec<String> {
        let known = self.inner.widgets.lock();
        let known = known.unwrap_or_else(PoisonError::into_inner);
        let offer = known.get(module).into_iter();
        offer
            .flat_map(|offer| &offer.widgets)
            .map(|widget| widget.key.clone())
            .collect()
    }

    /// Écrit tout de suite ce qui attendait encore, avant un arrêt.
    pub fn close(&self) {
        if let Err(error) = self.inner.database.flush() {
            tracing::warn!(%error, "{}", tr!("journal non enregistré"));
        }
    }

    /// Signale un échec à l'écran.
    pub fn report(&self, error: &Error) {
        tracing::warn!(%error, "{}", tr!("demande de l'écran en échec"));
        self.emit(Event::Failure(error.message().to_owned()));
    }

    /// Sert la page d'administration, si elle est activée.
    ///
    /// # Errors
    ///
    /// Échoue si l'adresse est déjà prise ou invalide.
    pub async fn serve_admin(&self) -> std::io::Result<()> {
        let listen = self.config().admin.listen;
        if listen.is_empty() {
            return Ok(());
        }
        let listener = listen_on(&listen).await?;
        tracing::info!(listen, "{}", tr!("administration ouverte"));
        albertos_admin::serve(
            listener,
            Arc::new(self.clone()),
            self.inner.identity.clone(),
        )
        .await
    }
}

#[async_trait::async_trait]
impl Backend for Control {
    fn who(&self) -> Who {
        let here = || self.inner.people.who();
        self.who.clone().unwrap_or_else(here)
    }

    fn seen_by(&self, who: Who) -> Arc<dyn Backend> {
        Arc::new(self.acting_for(who))
    }

    fn people(&self) -> &People {
        &self.inner.people
    }

    fn alter_people(&self, change: PersonChange) -> Result<Option<String>, Error> {
        self.alter(change)
    }

    fn memory(&self) -> Result<Recollection, Error> {
        let who = self.who();
        let own = |id| self.inner.memory.list(id);
        Ok(Recollection {
            home: if who == Who::Guest {
                Vec::new()
            } else {
                own("")?
            },
            mine: (!who.id().is_empty()).then(|| own(who.id())).transpose()?,
            rules: who.is_admin(),
        })
    }

    fn edit_memory(&self, home: bool, edit: Edit) -> Result<(), Error> {
        let who = self.who();
        let owner = if home { "" } else { who.id() };
        // Sans profil ouvert, « la mienne » n'est celle de personne.
        if !home && owner.is_empty() {
            return Err(Error::config(tr!("Ouvre d’abord ton profil")));
        }
        self.may_rule(owner)?;
        self.inner.memory.edit(owner, edit).map(drop)
    }

    fn config(&self) -> Config {
        self.inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn save(&self, config: Config) -> Result<(), Error> {
        let _saving = self
            .inner
            .saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = self.config();
        // Le premier administrateur a pris la place du code.
        if self.inner.people.is_empty() {
            check_code(config.admin.code.reveal())?;
        }
        people::restrict(&self.who(), &before, &config)?;
        let mut config = config;
        local::follow_language(&self.config(), &mut config);
        self.apply(&config)?;
        config.save(&self.inner.folder)?;
        let told = tell_system(&self.config(), &config);
        self.obey_history(&config);
        self.store(config.clone());
        // L'écran relit ce qui est enregistré, comme les volumes.
        self.show(&config);
        local::fetch_chosen(&config, &self.inner.library);
        told
    }

    fn modules(&self) -> Vec<Status> {
        self.installed()
    }

    fn passes(&self) -> &Passes {
        &self.inner.passes
    }

    fn journal(&self) -> &Journal {
        &self.inner.journal
    }

    fn device(&self) -> Device {
        let who = self.who();
        if !who.is_admin() {
            // Le réseau et le système sont à qui règle l'appareil.
            return Device {
                version: system::version(),
                widgets: self.offers(&who),
                mode: system::mode(),
                ..Device::default()
            };
        }
        Device {
            version: system::version(),
            widgets: self.offers(&who),
            network: match system::mode() {
                Mode::Os => system::network(),
                Mode::App => Vec::new(),
            },
            about: system::about(),
            inputs: devices(Direction::Input),
            outputs: devices(Direction::Output),
            brightness: screen::brightness(&Helper::default()),
            update: update::status(&Helper::default()),
            share: share(&Helper::default()),
            files: match system::mode() {
                Mode::Os => String::new(),
                Mode::App => files(&self.inner.folder).display().to_string(),
            },
            mode: system::mode(),
        }
    }

    fn hardware(&self) -> Hardware {
        hardware::hardware()
    }

    fn load(&self) -> Load {
        hardware::load()
    }

    fn request(&self, request: Request) -> Result<(), Error> {
        update::send(&Helper::default(), request)
    }

    fn forget(&self) {
        self.forget_talks();
    }

    fn reminders(&self) -> Vec<Reminder> {
        self.schedule()
    }

    fn reads(&self) -> BTreeMap<Slot, Reads> {
        self.reads_now().clone()
    }

    async fn try_model(&self, slot: Slot) -> Result<String, Error> {
        let missing = || Error::config(tr!("ce modèle n’est pas réglé"));
        let config = self.config();
        let llm = slot.of(&config).ok_or_else(missing)?;
        let found = pieces::try_model(llm).await?;
        let tried = llm.clone();
        self.change(|config| {
            // La personne a pu choisir un autre modèle pendant l'essai.
            if let Some(llm) = slot.of_mut(config)
                && *llm == tried
            {
                llm.reads = Some(found);
            }
        })?;
        self.apply(&self.config())?;
        Ok(match (found.image, found.document) {
            (true, true) => tr!("Il lit les images et les documents PDF."),
            (true, false) => tr!("Il lit les images, pas les documents PDF."),
            (false, true) => tr!("Il lit les documents PDF, pas les images."),
            (false, false) => tr!("Il ne lit que du texte."),
        }
        .to_owned())
    }

    fn works(&self) -> Vec<Work> {
        let who = self.who();
        let mut works = self.inner.reminders.works().list();
        works.retain(|work| who.sees(&work.owner));
        works
    }

    fn stop_work(&self, id: u64) -> Result<(), Error> {
        let known = Backend::works(self).iter().any(|work| work.id == id);
        if known && self.inner.reminders.works().stop(id) {
            return Ok(());
        }
        Err(Error::tool(tr!("Ce travail est déjà fini.")))
    }

    fn remind(&self, id: u64, action: Action) -> Result<(), Error> {
        self.may_touch(id)?;
        self.inner.reminders.act(id, action).map(drop)
    }

    async fn install(&self, name: &str, content: &[u8]) -> Result<Installed, Error> {
        self.need_admin()?;
        self.inner.modules.install(name, content).await
    }

    fn erase(&self, id: &str) -> Result<(), Error> {
        self.may_rule(owner_of(id))?;
        self.inner.modules.erase(id)
    }

    async fn find(&self, sort: &Sort, at: Option<Ipv4Addr>) -> Result<Vec<Found>, Error> {
        // Ce que la maison a comme appareils ne regarde pas un invité.
        if self.who() == Who::Guest {
            return Err(Error::config(tr!("Ouvre d’abord ton profil")));
        }
        match at {
            Some(ip) => discover::ask(sort, ip).await,
            None => discover::find(sort).await,
        }
    }

    async fn edit(
        &self,
        id: &str,
        list: &str,
        gesture: Gesture,
        arguments: &Value,
    ) -> Result<Value, Error> {
        self.may_rule(owner_of(id))?;
        let edited = self
            .inner
            .modules
            .edit(id, list, gesture, arguments)
            .await?;
        if let Some((key, grant)) = edited.grant {
            self.change(|config| {
                let module = config.modules.entry(id.to_owned()).or_default();
                match grant {
                    Some(grant) => drop(module.grants.insert(key, grant)),
                    None => drop(module.grants.remove(&key)),
                }
            })?;
            self.give_modules(&self.config());
        }
        Ok(edited.answer)
    }

    async fn store(&self) -> Result<Vec<Offered>, Error> {
        let config = self.config();
        let offers = store::list(&config.update.url, &config.language).await?;
        let shown = offers.iter().map(|offer| (offer.id.clone(), offer.clone()));
        *self.shown() = shown.collect();
        Ok(offers)
    }

    async fn store_image(&self, file: &str) -> Result<Vec<u8>, Error> {
        store::image(&self.config().update.url, file).await
    }

    async fn install_from_store(&self, id: &str, agreed: bool) -> Result<Installed, Error> {
        self.need_admin()?;
        let url = self.config().update.url;
        // Jamais relue : le magasin a pu changer depuis que la personne l'a vue.
        let shown = self.shown().get(id).cloned();
        let content = match &shown {
            Some(offer) if offer.signed => store::fetch_signed(&url, id, &offer.version).await?,
            _ => store::fetch(&url, id).await?,
        };
        // Le signalement a pu paraître depuis la dernière lecture.
        self.learn_reported().await;
        let read = shown.filter(|_| agreed).and_then(|offer| offer.manifest);
        let installed = self.inner.modules.install_expected(id, &content).await?;
        if let Some(read) = read.filter(|_| !installed.updated) {
            self.agree_as_read(&installed.id, &read).await?;
        }
        Ok(installed)
    }

    fn todo(&self) -> Vec<Todo> {
        home::list(self)
    }

    fn agree(&self, id: &str, digest: &str) -> Result<(), Error> {
        self.need_admin()?;
        let all = self.inner.modules.status();
        let status = all.iter().find(|one| one.id == id && one.digest == digest);
        let manifest = status.and_then(|status| status.manifest.as_ref());
        // Seulement le fichier que la personne vient de lire.
        let Some(manifest) = manifest.filter(|_| !digest.is_empty()) else {
            return Err(Error::config(tr!(
                "Cette application vient de changer : relis ce qu’elle demande"
            )));
        };
        let who = self.who();
        let known = self.config();
        let new = known
            .modules
            .get(id)
            .is_none_or(|own| own.approved.is_empty());
        self.change(|config| {
            let own = config.modules.entry(id.to_owned()).or_default();
            // Rallumer la même version garde les adresses que la personne a choisies.
            if own.approved != digest {
                shelf::permit(&mut own.hosts, &manifest.hosts);
            }
            own.enabled = true;
            digest.clone_into(&mut own.approved);
            // L'installer, c'est s'en servir.
            if new && manifest.serves_each() && !who.id().is_empty() {
                let mine = copy_for(id, who.id());
                config.modules.entry(mine).or_default().enabled = true;
            }
        })?;
        self.give_modules(&self.config());
        Ok(())
    }

    fn restart(&self, id: &str) -> Result<(), Error> {
        self.may_rule(owner_of(id))?;
        self.inner.modules.restart(id);
        Ok(())
    }

    fn credentials(&self) -> Vec<Credential> {
        let Some(vault) = &self.inner.vault else {
            return Vec::new();
        };
        let who = self.who();
        let mut owners = who.reads().to_vec();
        owners.dedup();
        let lists = owners.into_iter().filter(|owner| who.rules(owner));
        let lists = lists.map(|owner| vault.list(owner).unwrap_or_default());
        lists.flatten().collect()
    }

    fn wanting(&self) -> Vec<Wanting> {
        let who = self.who();
        let mut all = self.inner.modules.wanting();
        all.retain(|one| who.rules(owner_of(&one.module)));
        all
    }

    fn supply(&self, module: &str, need: &str, supply: Supply) -> Result<(), Error> {
        self.may_rule(owner_of(module))?;
        let (label, content) = match supply {
            Supply::Known { id } => return self.inner.modules.lend(module, need, &id),
            Supply::New { label, content } => (label, content),
        };
        let gone = || Error::tool(tr!("cette application n’attend plus cet identifiant"));
        let mut all = self.wanting().into_iter();
        let wanting = all.find(|one| one.module == module && one.need.name == need);
        let need = wanting.ok_or_else(gone)?.need;
        if need.kind == Kind::Account {
            return Err(Error::config(tr!(
                "Un compte en ligne se relie depuis la page du service"
            )));
        }
        let missing = || Error::config(tr!("le coffre des identifiants ne répond pas"));
        let vault = self.inner.vault.as_ref().ok_or_else(missing)?;
        // Sans nom, celui du compte ou du service le fait reconnaître.
        let names = [
            label.trim(),
            content.username.as_str(),
            need.service.as_str(),
        ];
        let label = names.into_iter().find(|name| !name.is_empty());
        let label: String = label.unwrap_or_default().chars().take(60).collect();
        let id = vault.add(
            owner_of(module),
            (need.kind, &need.service, &label),
            &content,
        )?;
        let lent = self.inner.modules.lend(module, &need.name, &id);
        if lent.is_err() {
            // Personne ne s'en sert : il ne resterait que pour rien.
            vault.remove(&id)?;
        }
        lent
    }

    fn refuse(&self, module: &str, need: &str) -> Result<(), Error> {
        self.may_rule(owner_of(module))?;
        self.inner.modules.refuse(module, need)
    }

    async fn begin_account(
        &self,
        asking: Asking,
        base: &str,
        owner: &str,
    ) -> Result<String, Error> {
        if asking.model {
            self.may_rule("")?;
            let name = self.config().name;
            let name = if name.is_empty() { "AlbertOS" } else { &name };
            return self.accounts()?.begin_model(base, name, owner);
        }
        let mut all = self.wanting().into_iter();
        let wanting = all.find(|one| one.module == asking.module && one.need.name == asking.need);
        if wanting.is_none() && !asking.module.is_empty() {
            return Err(Error::tool(tr!(
                "cette application n’attend plus cet identifiant"
            )));
        }
        let need = wanting.map(|wanting| wanting.need);
        let mut asking = asking;
        asking.person = if asking.module.is_empty() {
            self.own_credential(&asking.credential)?.owner
        } else {
            owner_of(&asking.module).to_owned()
        };
        self.may_rule(&asking.person)?;
        self.accounts()?
            .begin(asking, need.as_ref(), base, owner)
            .await
    }

    async fn finish_account(&self, state: &str, code: &str, owner: &str) -> Result<bool, Error> {
        let accounts = self.accounts()?;
        if let Some(key) = accounts.finish_model(state, code, owner).await? {
            self.change(|config| forms::link_model(&mut config.llm, key))?;
            return Ok(true);
        }
        let linked = accounts.finish(state, code, owner).await?;
        self.inner.modules.linked(&linked)?;
        Ok(false)
    }

    fn replace_credential(&self, id: &str, content: &Content) -> Result<(), Error> {
        self.own_credential(id)?;
        let modules = &self.inner.modules;
        modules.alter(id, |vault| vault.replace(id, content))
    }

    fn give_credential(&self, id: &str, owner: &str) -> Result<(), Error> {
        self.own_credential(id)?;
        self.may_rule(owner)?;
        let modules = &self.inner.modules;
        modules.alter(id, |vault| vault.give(id, owner))
    }

    fn remove_credential(&self, id: &str) -> Result<(), Error> {
        self.own_credential(id)?;
        if let Some(accounts) = &self.inner.accounts {
            tokio::spawn(accounts.revoke(id));
        }
        self.inner.modules.alter(id, |vault| vault.remove(id))
    }

    async fn places(&self, text: &str) -> Result<Vec<Place>, Error> {
        places::search(text, &self.config().language).await
    }

    fn voices(&self) -> Vec<Entry> {
        self.inner.library.list(&self.config().local.texts)
    }

    fn install_voice(&self, id: &str) -> Result<(), Error> {
        self.inner.library.install(id)?;
        tokio::spawn(works::follow(self.clone(), id.to_owned()));
        Ok(())
    }

    fn remove_voice(&self, id: &str) -> Result<(), Error> {
        local::remove(self, id)
    }

    async fn add_word(&self, text: &str, content: &[u8]) -> Result<String, Error> {
        let text: String = text.trim().chars().take(40).collect();
        if text.is_empty() {
            return Err(Error::config(tr!("Écris le texte à montrer pour ce mot")));
        }
        let id = self.inner.library.add_word(&text, content).await?;
        self.change(|config| {
            config.local.texts.insert(id.clone(), text);
        })?;
        Ok(id)
    }

    fn uninstall(&self, id: &str) -> Result<(), Error> {
        self.need_admin()?;
        self.inner.modules.remove(id)?;
        // Ce qu'il jouait s'arrête, et ce qu'on en gardait part avec lui.
        self.studio().player.leave(id);
        self.studio().catalog.shelf().forget(id);
        self.change(|config| {
            // Avec l'exemplaire de chacun.
            config.modules.retain(|key, _| base_of(key) != id);
            config.display.hidden.retain(|key, _| base_of(key) != id);
        })?;
        self.give_modules(&self.config());
        Ok(())
    }
}

/// Traces des demandes d'une conversation finie à `time`.
fn followed(traces: &Conversations, time: u64, items: &[Item]) -> Vec<u64> {
    let requests = items.iter().filter_map(|item| match item {
        Item::Request { text, trace } => Some((text, *trace)),
        _ => None,
    });
    requests
        .filter_map(|(text, trace)| {
            trace.or_else(|| {
                // Gardée avant que le numéro ne le soit : la dernière demande semblable.
                let search = Search {
                    text: text.clone(),
                    until: time.saturating_add(1),
                    ..Search::default()
                };
                let mut found = traces.search(&search).into_iter();
                found.find(|trace| trace.request == *text).map(|t| t.id)
            })
        })
        .collect()
}

/// Messages écrits par `albertos-system`, traduits à la lecture.
const _: [&str; 4] = [
    mark!("Le mot de passe est trop court."),
    mark!("La place du dossier ne se limite pas sur cet appareil : il reste fermé."),
    mark!("Le mot de passe n’a pas été enregistré."),
    mark!("Le dossier ne s’est pas ouvert."),
];

/// Ce que le système dit du dossier partagé.
pub(crate) fn share(helper: &Helper) -> Share {
    // La place prise change sans que personne ne le demande : la réponse servira au prochain
    // passage. Sans service, il n'y a pas de dossier.
    drop(helper.ask("share-status", &[]));
    let report = helper.read("share");
    let size = |key: &str| report.get(key).parse().unwrap_or(0);
    let name = helper.read("hostname");
    let host = Some(name.get("shown")).filter(|host| !host.is_empty());
    Share {
        open: report.get("open") == "yes",
        limit: size("limit"),
        used: size("used"),
        message: translate(report.get("message")).to_owned(),
        host: host.unwrap_or("albertos").to_owned(),
    }
}

/// Transmet au système ce qui vient de changer et qu'il est seul à pouvoir faire.
fn tell_system(before: &Config, after: &Config) -> Result<(), Error> {
    let helper = Helper::default();
    // Un ordinateur garde le nom que lui donne son système.
    if before.name != after.name && helper.is_available() {
        helper.ask("hostname", &[("name", &host_name(&after.name))])?;
    }
    if before.clock.automatic != after.clock.automatic {
        let automatic = if after.clock.automatic { "yes" } else { "no" };
        helper.ask("clock", &[("automatic", automatic)])?;
    }
    if before.share != after.share {
        let password = after.share.password.reveal();
        // Le compte de ce mot de passe ouvre tout le dossier, à toute la maison.
        if after.share.enabled && password.chars().count() < 8 {
            return Err(Error::config(tr!(
                "Le mot de passe du dossier partagé doit avoir au moins 8 signes"
            )));
        }
        let enabled = if after.share.enabled { "yes" } else { "no" };
        let limit = after.share.limit.to_string();
        let fields = [
            ("enabled", enabled),
            ("password", password),
            ("limit", limit.as_str()),
        ];
        helper.ask("share", &fields)?;
    }
    let brightness = after.display.brightness;
    if before.display.brightness != brightness && brightness > 0 {
        screen::set_brightness(&helper, brightness)?;
    }
    Ok(())
}

/// Le code se tape au doigt et se lit à voix haute : lettres et chiffres seulement.
///
/// # Errors
///
/// Échoue avec la raison à montrer.
pub fn check_code(code: &str) -> Result<(), Error> {
    if !(6..=32).contains(&code.len()) || !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(Error::config(tr!(
            "Le code doit avoir au moins 6 lettres ou chiffres, sans accent"
        )));
    }
    let first = code.as_bytes()[0];
    if code.bytes().all(|byte| byte == first) || "0123456789".contains(code) {
        return Err(Error::config(tr!("Ce code est trop facile à deviner")));
    }
    Ok(())
}

/// Dossier de médias de l'appareil, que l'on remplit depuis un ordinateur.
const SHARED: &str = "/data/media";

/// Dossier des médias : partagé sur un appareil, simple dossier sur un ordinateur.
pub(crate) fn files(folder: &Path) -> PathBuf {
    match system::mode() {
        Mode::Os => PathBuf::from(SHARED),
        Mode::App => folder.join("media/fichiers"),
    }
}

/// Prépare le lecteur et ses sources : le dossier de l'appareil, puis les modules.
fn studio(folder: &Path, database: Database, audio: &Alsa, modules: &Modules) -> Studio {
    // La personne doit le trouver avant d'y mettre quelque chose.
    if system::mode() == Mode::App
        && let Err(error) = fs::create_dir_all(files(folder))
    {
        tracing::warn!(%error, "{}", tr!("dossier illisible"));
    }
    let own = folder.join("media");
    let decoder = Decoder::new(own.join("cameras.json"));
    let shelf = Shelf::new(database);
    // La 0.15.0-beta.4 gardait un téléphone et une prise parmi les derniers écoutés.
    for source in [bluetooth::ID, line::ID] {
        shelf.forget(source);
    }
    let player = Player::new(decoder.clone(), Arc::new(audio.clone()), shelf.clone());
    let catalog = Catalog::new(player.clone(), shelf);
    let mut shared = Folder::new(files(folder));
    if system::mode() == Mode::Os {
        shared = shared.with_eraser(Arc::new(|item| {
            Helper::default().ask("media-delete", &[("path", item)])
        }));
    }
    catalog.add(Arc::new(shared));
    catalog.add(Arc::new(LineIn(audio.clone())));
    catalog.add(Arc::new(modules.clone()));
    let studio = Studio {
        decoder,
        player,
        catalog,
    };
    modules.set_studio(studio.clone());
    studio
}

/// Prépare le Bluetooth. Sur un ordinateur, c'est l'affaire de son système.
fn start_bluetooth(catalog: &Catalog) -> Bluetooth {
    let bluetooth = Bluetooth::default();
    // La démonstration se dit appareil pour ses images, mais tourne sur un ordinateur : elle
    // y éteindrait la puce, et la souris avec.
    if system::mode() == Mode::Os && Helper::default().is_available() {
        catalog.add(Arc::new(bluetooth.clone()));
        let (bluetooth, catalog) = (bluetooth.clone(), catalog.clone());
        tokio::spawn(async move {
            // Sans puce, appeler BlueZ le ferait démarrer pour rien. Une clé USB peut venir plus tard.
            while !Path::new("/sys/class/bluetooth").exists() {
                tokio::time::sleep(PORT_RETRY).await;
            }
            match zbus::Connection::system().await {
                Ok(bus) => bluetooth.run(bus, catalog).await,
                Err(error) => tracing::warn!(%error, "{}", tr!("Bluetooth indisponible")),
            }
        });
    }
    bluetooth
}

fn set_aside(folder: &Path) {
    let path = folder.join("config.toml");
    if let Err(error) = fs::rename(&path, path.with_extension("invalide.toml")) {
        tracing::error!(%error, "{}", tr!("configuration fautive non mise de côté"));
    }
}

/// Attente avant de redemander un port occupé.
const PORT_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

/// Ouvre le port `address`. Occupé, ou sur une adresse que le réseau n'a pas encore donnée, il
/// est redemandé jusqu'à ce qu'il s'ouvre : l'administration ne manque pas jusqu'au prochain
/// démarrage.
async fn listen_on(address: &str) -> std::io::Result<TcpListener> {
    let mut told = false;
    loop {
        match TcpListener::bind(address).await {
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::AddrInUse | ErrorKind::AddrNotAvailable
                ) =>
            {
                if !std::mem::replace(&mut told, true) {
                    tracing::warn!(%error, "{}", tr!("port de l'administration pris, nouvel essai"));
                }
                tokio::time::sleep(PORT_RETRY).await;
            }
            opened => return opened,
        }
    }
}

/// Adresse vue par le réseau local. Aucun paquet n'est envoyé : associer une
/// socket UDP suffit au système pour choisir l'interface de sortie.
fn local_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Adresse réservée à la documentation (RFC 5737), jamais jointe.
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn redemande_un_port_occupe() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = taken.local_addr().unwrap().to_string();
        let opened = tokio::spawn({
            let address = address.clone();
            async move { listen_on(&address).await }
        });
        tokio::time::sleep(PORT_RETRY * 2).await;
        assert!(!opened.is_finished(), "attend que le port se libère");
        drop(taken);
        let listener = opened.await.unwrap().unwrap();
        assert_eq!(listener.local_addr().unwrap().to_string(), address);
        // Une adresse invalide ne s'arrangera pas en attendant.
        listen_on("pas une adresse").await.unwrap_err();
    }
}
