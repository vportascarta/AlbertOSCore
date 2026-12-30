//! Minuteurs, rappels et tâches programmées, posés par le modèle, et les notifications
//! qu'ils laissent.
//!
//! Une tâche ne sonne pas : elle fait travailler l'assistant en arrière-plan, et seul ce
//! qu'il trouve à signaler devient une notification.
//!
//! Chacun est écrit dans la [base](crate::database) dès qu'il change : après un
//! redémarrage ou une coupure, ceux qui courent continuent et ceux qui sont passés
//! entre-temps sonnent en retard.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use albertos_i18n::{tr, trn};
use async_trait::async_trait;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::time::sleep;

use crate::config::{Channel, ChannelMode};
use crate::database::Database;
use crate::media::Picture;
use crate::people::Who;
use crate::provider::ToolSpec;
use crate::tool::{ToolOutput, ToolProvider};
use crate::work::Works;
use crate::{Error, Event, clock};

/// Minuteurs et rappels en même temps.
const MAX_ITEMS: usize = 50;
/// Longueur d'une demande programmée, ou de ce qu'elle signale.
const MAX_REQUEST: usize = 1_000;
/// Minutes entre deux exécutions d'une tâche : chacune occupe le modèle, et un service
/// en ligne la facture.
const MIN_EVERY: u32 = 5;
/// Partie d'une notification lue à voix haute.
const MAX_SPOKEN: usize = 200;
/// Notifications affichées par module : la plus ancienne laisse sa place.
const MAX_PER_MODULE: usize = 20;
/// Notifications acceptées d'un module en une heure, et analyses.
const MAX_POSTS: usize = 60;
const MAX_ANALYSES: usize = 12;
const HOUR: Duration = Duration::from_hours(1);
/// Longueur d'un titre.
const MAX_TITLE: usize = 200;
/// Plus long minuteur ; au-delà, un rappel convient mieux.
const MAX_TIMER: Duration = Duration::from_hours(24);
/// Un minuteur terminé sonne au plus ce temps.
const RINGING: Duration = Duration::from_mins(1);
/// Au-delà, une échéance est dite manquée.
const LATE: u64 = 60_000;
/// Écart entre deux vérifications : l'horloge du système peut être réglée entre-temps.
const TICK: Duration = Duration::from_millis(500);
/// Écart à partir duquel l'horloge a été changée, et non lue un peu tard.
const JUMP: u64 = 3_000;

/// Nature d'une échéance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Durée qui s'écoule, montrée en permanence.
    Timer,
    /// Moment choisi, montré quand il arrive.
    Reminder,
    /// Demande faite à l'assistant en arrière-plan.
    Task,
    /// Ce qu'une tâche a trouvé à signaler.
    Notice,
    /// Notification d'un module.
    Module,
}

/// Répétition d'un rappel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Repeat {
    /// Une seule fois.
    #[default]
    None,
    /// Tous les jours.
    Daily,
    /// Du lundi au vendredi.
    Weekdays,
    /// Toutes les semaines.
    Weekly,
    /// Toutes les tant de minutes.
    Every(u32),
}

impl Repeat {
    /// Rythme en toutes lettres ; vide pour une seule fois.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::None => String::new(),
            Self::Daily => tr!("tous les jours").to_owned(),
            Self::Weekdays => tr!("du lundi au vendredi").to_owned(),
            Self::Weekly => tr!("toutes les semaines").to_owned(),
            Self::Every(60) => tr!("toutes les heures").to_owned(),
            Self::Every(1_440) => tr!("toutes les 24 heures").to_owned(),
            Self::Every(minutes) if minutes % 60 == 0 => {
                tr!("toutes les {minutes} heures", minutes = minutes / 60)
            }
            Self::Every(minutes) => tr!("toutes les {minutes} minutes", minutes),
        }
    }
}

/// Avancement d'une échéance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Elle court.
    Waiting,
    /// Minuteur arrêté, avec le temps qui lui reste.
    Paused {
        /// Millisecondes restantes.
        left: u64,
    },
    /// Arrivée ; elle reste affichée jusqu'à ce qu'on l'écarte.
    Done,
}

/// Minuteur ou rappel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "indépendants, et enregistrés tels quels"
)]
pub struct Reminder {
    /// Numéro.
    #[serde(default)]
    pub id: u64,
    /// À qui elle est ; vide pour la maison.
    #[serde(default)]
    pub owner: String,
    /// Nature.
    pub kind: Kind,
    /// Ce qu'il faut rappeler, ou nom de la tâche ; vide pour un minuteur sans nom.
    pub title: String,
    /// Demande d'une tâche, ou texte de ce qu'elle signale.
    #[serde(default)]
    pub body: String,
    /// Tâche qui a laissé cette notification.
    #[serde(default)]
    pub task: u64,
    /// Nom affiché du module qui l'envoie.
    #[serde(default)]
    pub source: String,
    /// Module, canal et identifiant choisi par le module.
    #[serde(default)]
    pub key: String,
    /// Image à montrer ; un redémarrage l'oublie.
    #[serde(skip)]
    pub picture: Option<Picture>,
    /// Boutons de la notification d'un module.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    /// Gardée en silence : ni bannière, ni son.
    #[serde(default)]
    pub quiet: bool,
    /// Vrai si la dernière exécution d'une tâche a échoué.
    #[serde(default)]
    pub failed: bool,
    /// Échéance, en millisecondes depuis 1970.
    pub due: u64,
    /// Durée d'un minuteur, en millisecondes.
    pub length: u64,
    /// Répétition.
    pub repeat: Repeat,
    /// Avancement.
    pub state: State,
    /// Vrai si l'appareil était éteint à l'heure dite.
    pub late: bool,
    /// Vrai tant qu'elle sonne ; un redémarrage la fait taire.
    #[serde(skip_deserializing)]
    pub ringing: bool,
}

impl Reminder {
    fn new(kind: Kind, title: &str, due: u64) -> Self {
        Self {
            id: 0,
            owner: String::new(),
            kind,
            title: title.to_owned(),
            body: String::new(),
            task: 0,
            source: String::new(),
            key: String::new(),
            picture: None,
            buttons: Vec::new(),
            quiet: false,
            failed: false,
            due,
            length: 0,
            repeat: Repeat::None,
            state: State::Waiting,
            late: false,
            ringing: false,
        }
    }

    /// Temps restant à `now`, en millisecondes.
    #[must_use]
    pub fn left(&self, now: u64) -> u64 {
        match self.state {
            State::Waiting => self.due.saturating_sub(now),
            State::Paused { left } => left,
            State::Done => 0,
        }
    }

    /// Phrase dite quand elle arrive.
    #[must_use]
    pub fn announcement(&self) -> String {
        match (self.kind, self.title.as_str()) {
            (Kind::Timer, "") => tr!("Le minuteur est terminé.").to_owned(),
            (Kind::Timer, title) => tr!("Le minuteur « {title} » est terminé.", title),
            (Kind::Reminder | Kind::Task, title) => tr!("Rappel : {title}.", title),
            (Kind::Notice, _) => self.body.clone(),
            (Kind::Module, title) if self.body.is_empty() => {
                tr!("{source} : {title}.", source = self.source, title)
            }
            (Kind::Module, title) => {
                let body: String = self.body.chars().take(MAX_SPOKEN).collect();
                tr!(
                    "{source} : {title}. {body}",
                    source = self.source,
                    title,
                    body
                )
            }
        }
    }
}

/// Geste sur une échéance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// L'annuler ou l'écarter.
    Dismiss,
    /// Arrêter un minuteur, sans le perdre.
    Pause,
    /// Le reprendre.
    Resume,
    /// Lui ajouter du temps ; terminé, il repart pour cette durée.
    Extend(Duration),
    /// Faire une tâche tout de suite, sans changer la suite.
    RunNow,
}

/// Bouton d'une notification ; le toucher appelle le module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    /// Identifiant rendu au module.
    pub id: String,
    /// Texte affiché.
    pub label: String,
}

/// Notification envoyée par un module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Post {
    /// À qui elle est ; vide pour la maison.
    pub owner: String,
    /// Identifiant du module.
    pub module: String,
    /// Son nom affiché.
    pub source: String,
    /// Identifiant du canal.
    pub channel: String,
    /// Nom affiché du canal.
    pub topic: String,
    /// Identifiant choisi par le module : le même remplace la notification.
    pub id: String,
    /// Titre.
    pub title: String,
    /// Texte, venu de l'extérieur.
    pub body: String,
    /// Image à montrer.
    pub picture: Option<Picture>,
    /// Boutons.
    pub buttons: Vec<Button>,
}

impl Post {
    fn key(&self) -> String {
        format!("{}/{}/{}", self.module, self.channel, self.id)
    }

    /// Empreinte du contenu, pour reconnaître une notification déjà vue.
    fn mark(&self) -> i64 {
        let mut hasher = DefaultHasher::new();
        (&self.title, &self.body).hash(&mut hasher);
        hasher.finish().cast_signed()
    }
}

/// Travail à faire en arrière-plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Tâche programmée.
    Task(Reminder),
    /// Notification à analyser, avec le réglage de son canal.
    Analysis(Post, Channel),
}

/// Qui regarde l'écran, et ce qui ne lui est pas montré.
#[derive(Debug, Clone, Default)]
pub struct Viewer {
    /// Personne présente.
    pub who: Who,
    /// Prénom de chacun, par son numéro.
    pub names: BTreeMap<String, String>,
    /// Modules de la maison qui ne lui sont pas permis.
    pub closed: BTreeSet<String>,
}

impl Viewer {
    fn hides(&self, item: &Reminder) -> bool {
        let module = item.key.split('/').next().unwrap_or_default();
        item.owner.is_empty() && self.closed.contains(module)
    }
}

struct Item {
    public: Reminder,
    /// Échéance d'un minuteur posé depuis le démarrage, insensible aux réglages de
    /// l'horloge. Après un redémarrage, seule l'heure écrite fait foi.
    anchor: Option<Instant>,
    /// Début de la sonnerie.
    rang: Option<Instant>,
}

struct Inner {
    items: Mutex<Vec<Item>>,
    database: Database,
    events: mpsc::UnboundedSender<Event>,
    /// Tâches à faire, dans l'ordre où elles sont arrivées.
    pending: Mutex<VecDeque<Job>>,
    works: Works,
    viewer: Mutex<Viewer>,
    /// Envois récents de chaque module, et ceux confiés à l'assistant.
    posts: Mutex<BTreeMap<String, [VecDeque<Instant>; 2]>>,
    changed: Notify,
    rang: Notify,
    tasks: Notify,
}

/// Minuteurs et rappels de l'appareil ; les clones désignent les mêmes.
#[derive(Clone)]
pub struct Reminders {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Reminders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reminders")
            .field("count", &self.lock().len())
            .finish_non_exhaustive()
    }
}

/// Heure du système, en millisecondes depuis 1970.
#[must_use]
pub fn wall() -> u64 {
    u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0)
}

fn millis(length: Duration) -> u64 {
    u64::try_from(length.as_millis()).unwrap_or(u64::MAX)
}

fn local(time: u64) -> ZonedDateTime {
    in_zone(time, clock::now().time_zone())
}

fn in_zone(time: u64, zone: &TimeZone) -> ZonedDateTime {
    let time = i64::try_from(time)
        .ok()
        .and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or_default().to_zoned_datetime(zone.clone())
}

fn missing(id: u64) -> Error {
    Error::tool(tr!("aucun minuteur ni rappel numéro {id}", id))
}

impl Reminders {
    /// Reprend ceux de `database` et publie chaque changement sur `events`.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn open(database: Database, events: mpsc::UnboundedSender<Event>) -> Result<Self, Error> {
        let items = database
            .reminders()?
            .into_iter()
            .filter_map(|(id, content)| {
                let mut public: Reminder = serde_json::from_str(&content)
                    .inspect_err(|error| tracing::warn!(id, %error, "{}", tr!("rappel illisible")))
                    .ok()?;
                public.id = id;
                Some(Item {
                    public,
                    anchor: None,
                    rang: None,
                })
            })
            .collect();
        let works = Works::open(database.clone(), events.clone())?;
        let reminders = Self {
            inner: Arc::new(Inner {
                works,
                viewer: Mutex::default(),
                items: Mutex::new(items),
                database,
                events,
                pending: Mutex::default(),
                posts: Mutex::default(),
                changed: Notify::new(),
                rang: Notify::new(),
                tasks: Notify::new(),
            }),
        };
        reminders.publish();
        Ok(reminders)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Item>> {
        self.inner
            .items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self) {
        // L'interface a pu se fermer.
        drop(self.inner.events.send(Event::Reminders(self.shown())));
        self.inner.changed.notify_one();
    }

    fn write(&self, item: &Reminder) -> Result<(), Error> {
        let content = serde_json::to_string(item)
            .map_err(|error| Error::tool(tr!("rappel non enregistré")).with_source(error))?;
        self.inner.database.save_reminder(item.id, &content)
    }

    /// Dit qui regarde l'écran, et publie ce qu'il peut voir.
    pub fn set_viewer(&self, viewer: Viewer) {
        self.inner.works.set_viewer(viewer.who.clone());
        *self
            .inner
            .viewer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = viewer;
        self.publish();
    }

    /// Ce que l'écran peut montrer et dire d'une échéance à qui le regarde. Ce qui est arrivé à
    /// un autre s'annonce sans son contenu ; ce qui l'attend ne se montre pas.
    #[must_use]
    pub fn seen(&self, item: Reminder) -> Option<Reminder> {
        let viewer = self.inner.viewer.lock();
        let viewer = viewer.unwrap_or_else(PoisonError::into_inner);
        let (title, body) = if !viewer.who.sees(&item.owner) {
            if item.state != State::Done {
                return None;
            }
            let name = viewer.names.get(&item.owner).cloned().unwrap_or_default();
            (tr!("Pour {name}", name), String::new())
        } else if viewer.hides(&item) {
            let body = tr!("Ouvre ton profil pour la lire.");
            (tr!("Nouvelle notification").to_owned(), body.to_owned())
        } else {
            return Some(item);
        };
        let source = if item.owner.is_empty() {
            item.source
        } else {
            "AlbertOS".to_owned()
        };
        Some(Reminder {
            kind: Kind::Module,
            title,
            body,
            source,
            task: 0,
            key: String::new(),
            picture: None,
            buttons: Vec::new(),
            ..item
        })
    }

    /// Vrai si qui regarde l'écran peut agir sur l'échéance `id`.
    #[must_use]
    pub fn can_touch(&self, id: u64) -> bool {
        let known = self.list().into_iter().find(|item| item.id == id);
        // Masquée, elle a perdu son contenu : elle n'est pas à toucher.
        known.is_none_or(|item| self.seen(item.clone()) == Some(item))
    }

    /// Ce que l'écran peut montrer, le plus proche d'abord.
    #[must_use]
    pub fn shown(&self) -> Vec<Reminder> {
        let all = self.list().into_iter();
        all.filter_map(|item| self.seen(item)).collect()
    }

    /// Efface tout ce qui est à `owner`.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn forget_owner(&self, owner: &str) -> Result<(), Error> {
        for item in self.list() {
            if item.owner == owner {
                self.act(item.id, Action::Dismiss)?;
            }
        }
        self.works().forget_owner(owner);
        Ok(())
    }

    /// Tous, le plus proche d'abord.
    #[must_use]
    pub fn list(&self) -> Vec<Reminder> {
        let now = wall();
        let mut list: Vec<Reminder> = self.lock().iter().map(|item| item.public.clone()).collect();
        list.sort_by_key(|item| (item.left(now), item.due, item.id));
        list
    }

    fn add(&self, mut public: Reminder, anchor: Option<Instant>) -> Result<Reminder, Error> {
        public.title = public.title.trim().chars().take(MAX_TITLE).collect();
        let mut items = self.lock();
        // Ce qui est arrivé ne compte pas : des notifications non lues n'empêchent pas de
        // poser un minuteur.
        let running = items.iter().filter(|item| item.public.state != State::Done);
        if public.state != State::Done && running.count() >= MAX_ITEMS {
            return Err(Error::tool(tr!(
                "déjà {max} minuteurs et rappels : il faut en retirer",
                max = MAX_ITEMS
            )));
        }
        let content = serde_json::to_string(&public)
            .map_err(|error| Error::tool(tr!("rappel non enregistré")).with_source(error))?;
        public.id = self.inner.database.add_reminder(&content)?;
        items.push(Item {
            public: public.clone(),
            anchor,
            rang: public.ringing.then(Instant::now),
        });
        drop(items);
        self.publish();
        Ok(public)
    }

    /// Lance un minuteur.
    ///
    /// # Errors
    ///
    /// Échoue si la durée est nulle ou trop longue, ou si l'écriture échoue.
    pub fn start_timer(&self, title: &str, length: Duration) -> Result<Reminder, Error> {
        if length.is_zero() || length > MAX_TIMER {
            return Err(Error::tool(tr!(
                "un minuteur dure d'une seconde à 24 heures ; au-delà, pose un rappel"
            )));
        }
        let timer = Reminder {
            length: millis(length),
            ..Reminder::new(Kind::Timer, title, wall() + millis(length))
        };
        self.add(timer, Some(Instant::now() + length))
    }

    /// Pose un rappel pour `due`.
    ///
    /// # Errors
    ///
    /// Échoue si le texte est vide, si l'heure est passée ou si l'écriture échoue.
    pub fn remind(
        &self,
        title: &str,
        due: &ZonedDateTime,
        repeat: Repeat,
    ) -> Result<Reminder, Error> {
        self.remind_for("", title, due, repeat)
    }

    /// Pose un rappel à `owner`, que les autres ne lisent pas.
    ///
    /// # Errors
    ///
    /// Échoue comme [`Reminders::remind`].
    pub fn remind_for(
        &self,
        owner: &str,
        title: &str,
        due: &ZonedDateTime,
        repeat: Repeat,
    ) -> Result<Reminder, Error> {
        if title.trim().is_empty() {
            return Err(Error::tool(tr!("il manque ce qu'il faut rappeler")));
        }
        let reminder = Reminder {
            owner: owner.to_owned(),
            repeat,
            ..Reminder::new(Kind::Reminder, title, future(due)?)
        };
        self.add(reminder, None)
    }

    /// Programme une demande que l'assistant fera seul.
    ///
    /// # Errors
    ///
    /// Échoue si la demande est vide, trop fréquente ou déjà passée, ou si l'écriture
    /// échoue.
    pub fn schedule(
        &self,
        title: &str,
        request: &str,
        due: &ZonedDateTime,
        repeat: Repeat,
    ) -> Result<Reminder, Error> {
        self.schedule_for("", title, request, due, repeat)
    }

    /// Même chose pour `owner` : la demande se fait avec ses outils, même en son absence.
    ///
    /// # Errors
    ///
    /// Échoue comme [`Reminders::schedule`].
    pub fn schedule_for(
        &self,
        owner: &str,
        title: &str,
        request: &str,
        due: &ZonedDateTime,
        repeat: Repeat,
    ) -> Result<Reminder, Error> {
        if title.trim().is_empty() || request.trim().is_empty() {
            return Err(Error::tool(tr!(
                "il manque le nom ou la demande de la tâche"
            )));
        }
        if matches!(repeat, Repeat::Every(minutes) if minutes < MIN_EVERY) {
            return Err(Error::tool(tr!(
                "une tâche se répète au plus toutes les {min} minutes",
                min = MIN_EVERY
            )));
        }
        let task = Reminder {
            owner: owner.to_owned(),
            repeat,
            body: request.trim().chars().take(MAX_REQUEST).collect(),
            ..Reminder::new(Kind::Task, title, future(due)?)
        };
        self.add(task, None)
    }

    /// Travaux en arrière-plan.
    #[must_use]
    pub fn works(&self) -> &Works {
        &self.inner.works
    }

    /// Attend le prochain travail à faire.
    pub async fn next_job(&self) -> Job {
        loop {
            let next = self
                .inner
                .pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            if let Some(job) = next {
                return job;
            }
            self.inner.tasks.notified().await;
        }
    }

    fn queue(&self, job: Job) {
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Une tâche plus longue que son intervalle ne s'accumule pas.
        let same = |other: &Job| match (other, &job) {
            (Job::Task(first), Job::Task(second)) => first.id == second.id,
            (Job::Analysis(first, _), Job::Analysis(second, _)) => first.key() == second.key(),
            _ => false,
        };
        if let Some(place) = pending.iter_mut().find(|other| same(other)) {
            *place = job;
        } else {
            pending.push_back(job);
        }
        drop(pending);
        self.inner.tasks.notify_one();
    }

    /// Note ce que `task` a donné : rien à signaler, un texte à montrer, ou un échec.
    ///
    /// Une tâche n'a qu'une notification à la fois. Si la précédente est encore là, elle
    /// est mise à jour sans sonner ; s'il n'y a plus rien à signaler, elle disparaît.
    pub fn report(&self, task: &Reminder, result: &Result<Option<String>, Error>) {
        let mut items = self.lock();
        // Annulée pendant qu'elle travaillait : sa réponse n'intéresse plus personne.
        // Une tâche unique, elle, est retirée dès son départ.
        let source = items.iter().position(|item| item.public.id == task.id);
        if source.is_none() && task.repeat != Repeat::None {
            return;
        }
        let body = match result {
            Ok(None) => None,
            Ok(Some(text)) => Some(text.trim().chars().take(MAX_REQUEST).collect::<String>()),
            // Un échec qui se répète n'est dit qu'une fois.
            Err(_) if task.failed => return,
            Err(error) => Some(tr!(
                "La tâche n’a pas abouti : {message}",
                message = error.message()
            )),
        };
        if let Some(index) = source
            && items[index].public.failed != result.is_err()
        {
            items[index].public.failed = result.is_err();
            self.persist(&items[index].public);
        }
        let shown = items
            .iter()
            .position(|item| item.public.kind == Kind::Notice && item.public.task == task.id);
        match (body, shown) {
            (None, None) => return,
            (None, Some(index)) => {
                let id = items.remove(index).public.id;
                if let Err(error) = self.inner.database.forget_reminder(id) {
                    tracing::error!(%error, "{}", tr!("notification non effacée"));
                }
            }
            (Some(body), Some(index)) => {
                let notice = &mut items[index].public;
                notice.body = body;
                notice.due = wall();
                self.persist(notice);
            }
            (Some(body), None) => {
                drop(items);
                let notice = Reminder {
                    owner: task.owner.clone(),
                    body,
                    task: task.id,
                    state: State::Done,
                    ringing: true,
                    ..Reminder::new(Kind::Notice, &task.title, wall())
                };
                match self.add(notice, None) {
                    Ok(notice) => self.announce(notice),
                    Err(error) => tracing::error!(%error, "{}", tr!("notification perdue")),
                }
                return;
            }
        }
        drop(items);
        self.publish();
    }

    /// Reçoit la notification d'un module et en fait ce que veut `channel`.
    ///
    /// Déjà vue avec le même contenu, elle est ignorée, même si la personne l'a écartée :
    /// un module peut donc la renvoyer à chaque rafraîchissement.
    ///
    /// # Errors
    ///
    /// Échoue si le titre manque, si le module en envoie trop ou si la base est illisible.
    pub fn post(&self, post: Post, channel: &Channel) -> Result<(), Error> {
        if post.title.trim().is_empty() {
            return Err(Error::tool(tr!("une notification a un titre")));
        }
        if channel.mode == ChannelMode::Off {
            return Ok(());
        }
        let key = post.key();
        if !self.inner.database.see(&key, post.mark(), wall())? {
            return Ok(());
        }
        if !self.allows(&post.module, 0, MAX_POSTS) {
            self.inner.database.unsee(&key)?;
            return Err(Error::tool(tr!(
                "trop de notifications : {max} par heure au plus",
                max = MAX_POSTS
            )));
        }
        match channel.mode {
            ChannelMode::Analyze if self.allows(&post.module, 1, MAX_ANALYSES) => {
                self.queue(Job::Analysis(post, channel.clone()));
                Ok(())
            }
            // Un module bavard ne fait pas tourner le modèle sans fin.
            ChannelMode::Analyze | ChannelMode::Silent => self.display(&post, None, true),
            ChannelMode::Show | ChannelMode::Off => self.display(&post, None, false),
        }
    }

    /// Compte un envoi du module ; faux s'il dépasse `most` en une heure.
    fn allows(&self, module: &str, kind: usize, most: usize) -> bool {
        let mut posts = self
            .inner
            .posts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let recent = &mut posts.entry(module.to_owned()).or_default()[kind];
        recent.retain(|time| time.elapsed() < HOUR);
        let allowed = recent.len() < most;
        if allowed {
            recent.push_back(Instant::now());
        }
        allowed
    }

    /// Affiche une notification, avec le texte de l'assistant s'il l'a analysée.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn display(&self, post: &Post, analysis: Option<&str>, quiet: bool) -> Result<(), Error> {
        let key = post.key();
        let shorten = |text: &str, most| text.trim().chars().take(most).collect::<String>();
        let body = shorten(analysis.unwrap_or(&post.body), MAX_REQUEST);
        let mut items = self.lock();
        if let Some(item) = items.iter_mut().find(|item| item.public.key == key) {
            // Toujours affichée : elle change sans sonner de nouveau.
            item.public.title = shorten(&post.title, MAX_TITLE);
            item.public.body = body;
            item.public.picture.clone_from(&post.picture);
            item.public.buttons.clone_from(&post.buttons);
            item.public.due = wall();
            self.persist(&item.public);
            drop(items);
            self.publish();
            return Ok(());
        }
        let prefix = format!("{}/", post.module);
        let mine = |item: &Item| item.public.key.starts_with(&prefix);
        if items.iter().filter(|item| mine(item)).count() >= MAX_PER_MODULE
            && let Some(oldest) = items
                .iter()
                .enumerate()
                .filter(|(_, item)| mine(item))
                .min_by_key(|(_, item)| item.public.due)
                .map(|(index, _)| index)
        {
            let id = items.remove(oldest).public.id;
            self.inner.database.forget_reminder(id)?;
        }
        drop(items);
        let notice = Reminder {
            owner: post.owner.clone(),
            body,
            source: post.source.clone(),
            picture: post.picture.clone(),
            buttons: post.buttons.clone(),
            key,
            quiet,
            state: State::Done,
            ringing: !quiet,
            ..Reminder::new(Kind::Module, &post.title, wall())
        };
        let notice = self.add(notice, None)?;
        if !quiet {
            self.announce(notice);
        }
        Ok(())
    }

    /// Retire la notification d'un module, qui pourra revenir.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn withdraw(&self, module: &str, channel: &str, id: &str) -> Result<(), Error> {
        let key = format!("{module}/{channel}/{id}");
        self.inner.database.unsee(&key)?;
        let shown = self
            .lock()
            .iter()
            .find(|item| item.public.key == key)
            .map(|item| item.public.id);
        shown.map_or(Ok(()), |id| self.act(id, Action::Dismiss).map(drop))
    }

    fn announce(&self, reminder: Reminder) {
        if let Some(shown) = self.seen(reminder) {
            drop(self.inner.events.send(Event::Rang(shown)));
        }
        self.inner.rang.notify_one();
    }

    /// Fait un geste sur l'échéance `id`, et rend ce qu'elle devient.
    ///
    /// # Errors
    ///
    /// Échoue si elle n'existe plus, si le geste ne lui convient pas ou si l'écriture
    /// échoue.
    pub fn act(&self, id: u64, action: Action) -> Result<Reminder, Error> {
        let mut items = self.lock();
        let index = items
            .iter()
            .position(|item| item.public.id == id)
            .ok_or_else(|| missing(id))?;
        let now = wall();
        let item = &mut items[index];
        let mut next = item.public.clone();
        let mut anchor = item.anchor;
        let mut start = |next: &mut Reminder, left: u64| {
            next.state = State::Waiting;
            next.due = now + left;
            next.late = false;
            anchor =
                (next.kind == Kind::Timer).then(|| Instant::now() + Duration::from_millis(left));
        };
        match (action, next.state) {
            (Action::RunNow, _) if next.kind == Kind::Task => {
                drop(items);
                self.queue(Job::Task(next.clone()));
                return Ok(next);
            }
            (Action::RunNow, _) => {
                return Err(Error::tool(tr!("seule une tâche se lance à la demande")));
            }
            (Action::Extend(_), _)
                if matches!(next.kind, Kind::Task | Kind::Notice | Kind::Module) =>
            {
                return Err(Error::tool(tr!(
                    "seul un minuteur ou un rappel se repousse"
                )));
            }
            (Action::Dismiss, _) => {
                self.inner.database.forget_reminder(id)?;
                let gone = items.remove(index).public;
                drop(items);
                self.publish();
                return Ok(gone);
            }
            (Action::Pause | Action::Resume, _) if next.kind != Kind::Timer => {
                return Err(Error::tool(tr!("seul un minuteur se met en pause")));
            }
            (Action::Pause, State::Waiting) => {
                next.state = State::Paused {
                    left: next.left(now),
                };
                anchor = None;
            }
            (Action::Resume, State::Paused { left }) => start(&mut next, left),
            // Déjà fait : rien à changer.
            (Action::Pause, State::Paused { .. }) | (Action::Resume, State::Waiting) => {}
            (Action::Pause | Action::Resume, State::Done) => {
                return Err(Error::tool(tr!("ce minuteur est terminé")));
            }
            (Action::Extend(more), state) => {
                let more = millis(more.min(MAX_TIMER));
                match state {
                    State::Paused { left } => next.state = State::Paused { left: left + more },
                    State::Waiting => {
                        let left = next.left(now) + more;
                        start(&mut next, left);
                    }
                    State::Done => {
                        next.length = 0;
                        start(&mut next, more);
                    }
                }
                next.length += more;
            }
        }
        next.ringing = false;
        self.write(&next)?;
        item.public = next.clone();
        item.anchor = anchor;
        item.rang = None;
        drop(items);
        self.publish();
        Ok(next)
    }

    /// Écarte tout ce qui est arrivé ; ce qui court continue.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn clear_done(&self) -> Result<(), Error> {
        let done: Vec<u64> = self
            .lock()
            .iter()
            .filter(|item| item.public.state == State::Done)
            .map(|item| item.public.id)
            .collect();
        for id in done.into_iter().filter(|id| self.can_touch(*id)) {
            self.act(id, Action::Dismiss)?;
        }
        Ok(())
    }

    /// Ceux qui sonnent.
    #[must_use]
    pub fn ringing(&self) -> Vec<Reminder> {
        let items = self.lock();
        let ringing = items.iter().filter(|item| item.public.ringing);
        ringing.map(|item| item.public.clone()).collect()
    }

    /// Attend que quelque chose sonne.
    pub async fn wait_for_ring(&self) {
        while self.ringing().is_empty() {
            self.inner.rang.notified().await;
        }
    }

    /// Fait taire l'échéance `id`, qui reste affichée.
    pub fn hush(&self, id: u64) {
        let mut items = self.lock();
        let Some(item) = items.iter_mut().find(|item| item.public.id == id) else {
            return;
        };
        if std::mem::take(&mut item.public.ringing) {
            drop(items);
            self.publish();
        }
    }

    /// Surveille les échéances, sans fin.
    pub async fn run(self) {
        loop {
            let waiting = {
                let items = self.lock();
                items
                    .iter()
                    .any(|item| item.public.ringing || matches!(item.public.state, State::Waiting))
            };
            if waiting {
                sleep(TICK).await;
                self.check(wall(), Instant::now());
            } else {
                self.inner.changed.notified().await;
            }
        }
    }

    /// Fait arriver ce qui est échu, à l'heure `now`.
    fn check(&self, now: u64, instant: Instant) {
        let mut items = self.lock();
        let mut changed = false;
        let mut rang = Vec::new();
        let mut next = Vec::new();
        let mut tasks = Vec::new();
        for item in items.iter_mut() {
            if item.rang.is_some_and(|start| instant - start > RINGING) {
                item.rang = None;
                item.public.ringing = false;
                changed = true;
            }
            if item.public.state != State::Waiting {
                continue;
            }
            if let Some(anchor) = item.anchor {
                let left = millis(anchor.saturating_duration_since(instant));
                if (now + left).abs_diff(item.public.due) > JUMP {
                    // L'horloge vient d'être réglée : le minuteur, lui, n'a pas bougé.
                    item.public.due = now + left;
                    changed = true;
                    self.persist(&item.public);
                }
                if left > 0 {
                    continue;
                }
            } else if item.public.due > now {
                continue;
            }
            changed = true;
            if item.public.kind == Kind::Task {
                tasks.push(item.public.clone());
                if item.public.repeat != Repeat::None {
                    // Écrite avant d'agir : une tâche qui ferait planter l'appareil ne
                    // recommence pas à chaque démarrage.
                    item.public.due = following_time(
                        item.public.due,
                        now,
                        item.public.repeat,
                        clock::now().time_zone(),
                    );
                    self.persist(&item.public);
                }
                continue;
            }
            if item.public.repeat != Repeat::None {
                // Le prochain attend déjà pendant que celui-ci s'affiche.
                let mut following = item.public.clone();
                following.due = following_time(
                    item.public.due,
                    now,
                    item.public.repeat,
                    clock::now().time_zone(),
                );
                next.push(following);
                item.public.repeat = Repeat::None;
            }
            item.public.late = now.saturating_sub(item.public.due) > LATE;
            item.public.state = State::Done;
            item.public.ringing = true;
            item.anchor = None;
            item.rang = Some(instant);
            self.persist(&item.public);
            rang.push(item.public.clone());
        }
        // Une tâche unique a fait son temps.
        items.retain(|item| {
            let over = item.public.repeat == Repeat::None
                && tasks.iter().any(|task| task.id == item.public.id);
            if over && let Err(error) = self.inner.database.forget_reminder(item.public.id) {
                tracing::error!(%error, "{}", tr!("tâche non retirée"));
            }
            !over
        });
        drop(items);
        for task in tasks {
            self.queue(Job::Task(task));
        }
        for following in next {
            if let Err(error) = self.add(following, None) {
                tracing::error!(%error, "{}", tr!("répétition perdue"));
            }
        }
        if changed {
            self.publish();
        }
        for reminder in rang {
            self.announce(reminder);
        }
    }

    fn persist(&self, item: &Reminder) {
        // L'alerte compte plus que sa trace : elle a lieu quand même.
        if let Err(error) = self.write(item) {
            tracing::error!(%error, "{}", tr!("rappel non enregistré"));
        }
    }
}

fn future(due: &ZonedDateTime) -> Result<u64, Error> {
    let time = u64::try_from(due.timestamp().as_millisecond()).unwrap_or(0);
    if time <= wall() {
        return Err(Error::tool(tr!("cette heure est déjà passée")));
    }
    Ok(time)
}

/// Prochaine fois après `now`, à la même heure locale.
fn following_time(due: u64, now: u64, repeat: Repeat, zone: &TimeZone) -> u64 {
    if let Repeat::Every(minutes) = repeat {
        let step = u64::from(minutes.max(MIN_EVERY)) * 60_000;
        // Après un arrêt, une seule exécution rattrape toutes celles manquées.
        return due + (now.saturating_sub(due) / step + 1) * step;
    }
    let step = if repeat == Repeat::Weekly { 7 } else { 1 };
    let mut time = in_zone(due, zone);
    // Deux ans d'arrêt au plus : la borne évite une boucle sans fin.
    for _ in 0..800 {
        let Ok(later) = time.checked_add(step.days()) else {
            break;
        };
        time = later;
        let rest = matches!(time.weekday(), Weekday::Saturday | Weekday::Sunday);
        let millis = u64::try_from(time.timestamp().as_millisecond()).unwrap_or(0);
        if millis > now && !(repeat == Repeat::Weekdays && rest) {
            return millis;
        }
    }
    now + 86_400_000
}

const TIMER: &str = "set_timer";
const REMIND: &str = "set_reminder";
const LIST: &str = "list_reminders";
const CHANGE: &str = "change_reminder";
const SCHEDULE: &str = "schedule_task";
const STOP: &str = "stop_work";

#[async_trait]
impl ToolProvider for Reminders {
    /// La liste montre aussi ce qu'ont envoyé les modules.
    fn is_foreign(&self, name: &str) -> bool {
        name == LIST
    }

    /// Le texte d'une tâche sera suivi comme une demande de la personne.
    fn lasts(&self, name: &str) -> bool {
        name == SCHEDULE
    }

    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        let spec = |name: &str, description: &str, parameters: Value| ToolSpec {
            name: name.to_owned(),
            description: description.to_owned(),
            parameters,
            acts: name != LIST,
        };
        vec![
            spec(
                TIMER,
                tr!(
                    "Lance un minuteur, affiché avec son compte à rebours. Pour une durée : « dix \
                 minutes pour les pâtes »."
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "hours": { "type": "integer" },
                        "minutes": { "type": "integer" },
                        "seconds": { "type": "integer" },
                        "label": { "type": "string", "description": tr!("Nom court, seulement si la personne dit à quoi il sert : « Pâtes »") }
                    }
                }),
            ),
            spec(
                REMIND,
                tr!(
                    "Pose un rappel, montré et lu à l'heure dite. Donne « time », ou « in_minutes » \
                 pour un délai. Si la personne ne dit pas quand, demande-le-lui."
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": tr!("Ce qu'il faut rappeler, court : « Sortir les poubelles »") },
                        "time": { "type": "string", "description": tr!("Heure locale sur 24 heures, comme 18:30") },
                        "day": { "type": "string", "description": tr!("today, tomorrow, un jour comme monday, ou une date AAAA-MM-JJ. Absent : la prochaine fois qu'il sera cette heure") },
                        "in_minutes": { "type": "integer", "description": tr!("Délai en minutes, à la place de time") },
                        "repeat": { "type": "string", "enum": ["none", "daily", "weekdays", "weekly"], "description": tr!("Seulement si la personne demande une répétition") }
                    },
                    "required": ["text"]
                }),
            ),
            spec(
                SCHEDULE,
                tr!(
                    "Programme une demande que tu feras plus tard, seul et en silence, avec tes \
                 outils ; la personne n'est prévenue que s'il y a quelque chose à signaler. Pour \
                 une surveillance ou une action à heure fixe : « vérifie la maison toutes les \
                 heures ». Pour seulement rappeler un texte, utilise set_reminder."
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": tr!("Nom court : « Vérifier la maison »") },
                        "request": { "type": "string", "description": tr!("Demande complète et autonome, avec ce qui mérite d'être signalé : « Vérifie portes, fenêtres et températures ; signale ce qui est ouvert ou anormal »") },
                        "every_minutes": { "type": "integer", "description": tr!("Intervalle en minutes, 5 au moins : 60 pour toutes les heures. À la place de time") },
                        "time": { "type": "string", "description": tr!("Heure locale sur 24 heures, comme 22:00") },
                        "day": { "type": "string", "description": tr!("today, tomorrow, un jour comme monday, ou une date AAAA-MM-JJ") },
                        "repeat": { "type": "string", "enum": ["none", "daily", "weekdays", "weekly"], "description": tr!("Répétition, avec time") }
                    },
                    "required": ["name", "request"]
                }),
            ),
            spec(
                LIST,
                tr!(
                    "Donne les minuteurs, rappels et tâches programmées, avec leur numéro et le temps restant."
                ),
                json!({ "type": "object", "properties": {} }),
            ),
            spec(
                CHANGE,
                tr!(
                    "Modifie un minuteur, un rappel ou une tâche programmée : l'annuler ou arrêter sa sonnerie, le mettre en \
                 pause, le reprendre, lui ajouter du temps."
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["cancel", "pause", "resume", "extend"] },
                        "id": { "type": "integer", "description": tr!("Numéro donné par list_reminders. Inutile s'il n'y en a qu'un") },
                        "minutes": { "type": "integer", "description": tr!("Minutes à ajouter, pour extend") }
                    },
                    "required": ["action"]
                }),
            ),
            spec(
                STOP,
                tr!(
                    "Arrête un travail en arrière-plan que list_reminders montre en cours, comme une analyse."
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "id": { "type": "integer", "description": tr!("Numéro du travail. Inutile s'il n'y en a qu'un") }
                    }
                }),
            ),
        ]
    }

    /// Une tâche ne doit pas en créer d'autres sans que personne ne le voie.
    fn in_background(&self) -> bool {
        false
    }

    async fn call(&self, who: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        let summary = match name {
            TIMER => self.tool_timer(arguments),
            REMIND => self.tool_remind(who, arguments),
            SCHEDULE => self.tool_schedule(who, arguments),
            LIST => Ok(self.describe(who)),
            CHANGE => self.tool_change(who, arguments),
            STOP => self.tool_stop(who, arguments),
            _ => Err(Error::tool(tr!("outil inconnu : {name}", name))),
        }?;
        // Rien à montrer dans le fil : la notification est déjà à l'écran.
        Ok(ToolOutput {
            source: tr!("Rappels").to_owned(),
            summary,
            widgets: Vec::new(),
            images: Vec::new(),
        })
    }
}

/// Lit un nombre, même donné en texte : de petits modèles le font.
fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| {
            let number = value.as_f64()?;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "borné juste avant"
            )]
            (0.0..1e9).contains(&number).then_some(number as u64)
        })
        .or_else(|| value.as_str()?.trim().parse().ok())
}

fn text<'a>(arguments: &'a Value, key: &str) -> &'a str {
    arguments[key].as_str().unwrap_or_default().trim()
}

impl Reminders {
    fn tool_timer(&self, arguments: &Value) -> Result<String, Error> {
        let part = |key: &str, unit: u64| {
            number(&arguments[key])
                .unwrap_or(0)
                .min(100_000)
                .saturating_mul(unit)
        };
        let seconds = part("hours", 3_600) + part("minutes", 60) + part("seconds", 1);
        let timer = self.start_timer(text(arguments, "label"), Duration::from_secs(seconds))?;
        Ok(tr!(
            "Minuteur {id} lancé pour {length}, fin à {end}.",
            id = timer.id,
            length = spoken(timer.length),
            end = local(timer.due).strftime("%H:%M")
        ))
    }

    fn tool_remind(&self, who: &Who, arguments: &Value) -> Result<String, Error> {
        let now = clock::now();
        let due = if let Some(minutes) = number(&arguments["in_minutes"]).filter(|n| *n > 0) {
            let minutes = i64::try_from(minutes.min(5_000_000)).unwrap_or(0);
            now.checked_add(minutes.minutes())
                .map_err(|error| Error::tool(tr!("délai trop long")).with_source(error))?
        } else {
            moment(&now, text(arguments, "day"), text(arguments, "time"))?
        };
        let repeat = repetition(arguments)?;
        let reminder = self.remind_for(who.id(), text(arguments, "text"), &due, repeat)?;
        Ok(tr!(
            "Rappel {id} posé pour {when}{repeated}.",
            id = reminder.id,
            when = when(&due, &now),
            repeated = repeated(repeat)
        ))
    }

    fn tool_schedule(&self, who: &Who, arguments: &Value) -> Result<String, Error> {
        let now = clock::now();
        let every = number(&arguments["every_minutes"]).filter(|minutes| *minutes > 0);
        let (due, repeat) = if let Some(minutes) = every {
            let minutes = u32::try_from(minutes.min(43_200)).unwrap_or(43_200);
            let due = now
                .checked_add(i64::from(minutes).minutes())
                .map_err(|error| Error::tool(tr!("délai trop long")).with_source(error))?;
            (due, Repeat::Every(minutes))
        } else {
            let due = moment(&now, text(arguments, "day"), text(arguments, "time"))?;
            (due, repetition(arguments)?)
        };
        let (name, request) = (text(arguments, "name"), text(arguments, "request"));
        let task = self.schedule_for(who.id(), name, request, &due, repeat)?;
        Ok(tr!(
            "Tâche {id} programmée, première fois {when}{repeated}. La personne ne sera prévenue que s'il y a \
             quelque chose à signaler.",
            id = task.id,
            when = when(&due, &now),
            repeated = repeated(repeat)
        ))
    }

    fn tool_change(&self, who: &Who, arguments: &Value) -> Result<String, Error> {
        let action = match text(arguments, "action") {
            "cancel" | "stop" => Action::Dismiss,
            "pause" => Action::Pause,
            "resume" => Action::Resume,
            "extend" => {
                let minutes = number(&arguments["minutes"]).filter(|minutes| *minutes > 0);
                let minutes = minutes.ok_or_else(|| Error::tool(tr!("il manque « minutes »")))?;
                Action::Extend(Duration::from_secs(minutes.min(1_440) * 60))
            }
            other => return Err(Error::tool(tr!("action inconnue : {other}", other))),
        };
        let id = match number(&arguments["id"]) {
            Some(id) => id,
            None => self.only_one(who, action)?,
        };
        let known = self.list();
        // Ce qui est à un autre n'existe pas pour elle.
        if !known
            .iter()
            .any(|item| item.id == id && who.sees(&item.owner))
        {
            return Err(missing(id));
        }
        let after = self.act(id, action)?;
        let name = match (after.kind, after.title.as_str()) {
            (Kind::Timer, "") => tr!("Le minuteur").to_owned(),
            (Kind::Timer, title) => tr!("Le minuteur « {title} »", title),
            (Kind::Task, title) => tr!("La tâche « {title} »", title),
            (Kind::Reminder, title) => tr!("Le rappel « {title} »", title),
            (Kind::Notice | Kind::Module, title) => tr!("La notification « {title} »", title),
        };
        Ok(match action {
            Action::Dismiss => tr!("{name} est annulé.", name),
            Action::Pause => tr!(
                "{name} est en pause, il reste {left}.",
                name,
                left = spoken(after.left(0))
            ),
            Action::RunNow => tr!("{name} commence.", name),
            Action::Resume | Action::Extend(_) => {
                tr!(
                    "{name} : il reste {left}.",
                    name,
                    left = spoken(after.left(wall()))
                )
            }
        })
    }

    fn tool_stop(&self, who: &Who, arguments: &Value) -> Result<String, Error> {
        let mut running = self.works().list();
        running.retain(|work| work.outcome.is_none() && who.sees(&work.owner));
        let wanted = match (number(&arguments["id"]), running.as_slice()) {
            (Some(id), _) => running.iter().find(|work| work.id == id),
            (None, [one]) => Some(one),
            (None, []) => return Err(Error::tool(tr!("aucun travail n’est en cours"))),
            (None, _) => {
                return Err(Error::tool(tr!(
                    "il y en a plusieurs, donne « id » :\n{list}",
                    list = self.describe(who)
                )));
            }
        };
        match wanted {
            Some(work) if self.works().stop(work.id) => {
                Ok(tr!("« {title} » s’arrête.", title = work.title))
            }
            _ => Err(Error::tool(tr!("aucun travail n’est en cours"))),
        }
    }

    /// Celui dont on parle sans le nommer : celui qui sonne, sinon le seul possible.
    fn only_one(&self, who: &Who, action: Action) -> Result<u64, Error> {
        if let (Action::Dismiss | Action::Extend(_), [one]) = (action, self.ringing().as_slice())
            && who.sees(&one.owner)
        {
            return Ok(one.id);
        }
        let candidates: Vec<u64> = self
            .list()
            .into_iter()
            .filter(|item| who.sees(&item.owner))
            .filter(|item| match action {
                Action::Dismiss => item.state != State::Done,
                Action::Pause => item.kind == Kind::Timer && item.state == State::Waiting,
                Action::Resume => matches!(item.state, State::Paused { .. }),
                Action::Extend(_) => item.kind == Kind::Timer && item.state != State::Done,
                Action::RunNow => item.kind == Kind::Task,
            })
            .map(|item| item.id)
            .collect();
        match candidates.as_slice() {
            [one] => Ok(*one),
            [] => Err(Error::tool(tr!("aucun minuteur ni rappel ne convient"))),
            _ => Err(Error::tool(tr!(
                "il y en a plusieurs, donne « id » :\n{list}",
                list = self.describe(who)
            ))),
        }
    }

    fn describe(&self, who: &Who) -> String {
        let (now, today) = (wall(), clock::now());
        let mut lines = String::new();
        for work in self.works().list() {
            if work.outcome.is_some() || !who.sees(&work.owner) {
                continue;
            }
            let part = work.part.map(|part| format!(", {:.0} %", part * 100.0));
            lines.push_str(&tr!(
                "En cours, travail {id} : « {title} » ({name}), depuis {time}{part}",
                id = work.id,
                title = work.title,
                name = work.name,
                time = spoken(now.saturating_sub(work.since)),
                part = part.unwrap_or_default()
            ));
            lines.push('\n');
        }
        for item in self.list() {
            if !who.sees(&item.owner) {
                continue;
            }
            let name = match (item.kind, item.title.as_str()) {
                (Kind::Timer, "") => tr!("minuteur").to_owned(),
                (Kind::Timer, title) => tr!("minuteur « {title} »", title),
                (Kind::Reminder, title) => tr!("rappel « {title} »", title),
                (Kind::Task, title) => tr!("tâche « {title} » ({body})", title, body = item.body),
                (Kind::Notice | Kind::Module, title) => tr!("notification « {title} »", title),
            };
            let state = match (item.state, item.kind) {
                (State::Done, _) => tr!("arrivé, pas encore écarté").to_owned(),
                (State::Paused { left }, _) => {
                    tr!("en pause, reste {left}", left = spoken(left))
                }
                (State::Waiting, Kind::Timer) => {
                    tr!("reste {left}", left = spoken(item.left(now)))
                }
                (State::Waiting, _) => {
                    let moment = when(&local(item.due), &today);
                    format!("{moment}{}", repeated(item.repeat))
                }
            };
            writeln!(
                lines,
                "{}",
                tr!("{id} : {name}, {state}", id = item.id, name, state)
            )
            .expect("écrire dans une chaîne n'échoue pas");
        }
        if lines.is_empty() {
            lines.push_str(tr!("Aucun minuteur ni rappel."));
        }
        lines.trim_end().to_owned()
    }
}

fn repetition(arguments: &Value) -> Result<Repeat, Error> {
    Ok(match text(arguments, "repeat") {
        "" | "none" => Repeat::None,
        "daily" => Repeat::Daily,
        "weekdays" => Repeat::Weekdays,
        "weekly" => Repeat::Weekly,
        other => return Err(Error::tool(tr!("répétition inconnue : {other}", other))),
    })
}

fn repeated(repeat: Repeat) -> String {
    match repeat {
        Repeat::None => String::new(),
        other => format!(", {}", other.label()),
    }
}

/// Moment pour le modèle, qui calcule mal les dates : jour nommé et date complète.
fn when(time: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let days = now
        .date()
        .until(time.date())
        .map_or(0, |span| span.get_days());
    let hour = time.strftime("%H:%M");
    match days {
        0 => tr!("aujourd'hui à {hour}", hour),
        1 => tr!("demain à {hour}", hour),
        _ => tr!("{date} à {hour}", date = time.strftime("%A %Y-%m-%d"), hour),
    }
}

/// Durée en toutes lettres.
fn spoken(length: u64) -> String {
    let seconds = length.div_ceil(1_000);
    let parts = [
        (
            seconds / 3_600,
            trn!(seconds / 3_600, "{n} heure", "{n} heures"),
        ),
        (
            seconds / 60 % 60,
            trn!(seconds / 60 % 60, "{n} minute", "{n} minutes"),
        ),
        (
            seconds % 60,
            trn!(seconds % 60, "{n} seconde", "{n} secondes"),
        ),
    ];
    let words: Vec<String> = parts
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, text)| text)
        .collect();
    if words.is_empty() {
        trn!(0_u64, "{n} seconde", "{n} secondes")
    } else {
        words.join(" ")
    }
}

/// Trouve le moment voulu à partir d'un jour et d'une heure donnés par le modèle.
fn moment(now: &ZonedDateTime, day: &str, time: &str) -> Result<ZonedDateTime, Error> {
    if time.is_empty() {
        return Err(Error::tool(tr!(
            "il manque l'heure : demande-la à la personne"
        )));
    }
    // « 18h30 » et « 9:00 » sont fréquents chez les modèles.
    let digits = time.to_ascii_lowercase().replace([' ', 'h'], ":");
    let mut parts = digits.split(':').filter(|part| !part.is_empty());
    let mut part = |missing: i8| parts.next().map_or(Some(missing), |part| part.parse().ok());
    let time = match (part(-1), part(0)) {
        (Some(hour), Some(minute)) => Time::new(hour, minute, 0, 0).ok(),
        _ => None,
    }
    .ok_or_else(|| Error::tool(tr!("heure illisible : {time}, attendu 18:30", time)))?;
    let today = now.date();
    let named = |name: &str| {
        Some(match name {
            "monday" | "lundi" | "lunes" | "lunedì" | "segunda" | "segunda-feira" => {
                Weekday::Monday
            }
            "tuesday" | "mardi" | "martes" | "martedì" | "terça" | "terça-feira" => {
                Weekday::Tuesday
            }
            "wednesday" | "mercredi" | "miércoles" | "mercoledì" | "quarta" | "quarta-feira" => {
                Weekday::Wednesday
            }
            "thursday" | "jeudi" | "jueves" | "giovedì" | "quinta" | "quinta-feira" => {
                Weekday::Thursday
            }
            "friday" | "vendredi" | "viernes" | "venerdì" | "sexta" | "sexta-feira" => {
                Weekday::Friday
            }
            "saturday" | "samedi" | "sábado" | "sabato" => Weekday::Saturday,
            "sunday" | "dimanche" | "domingo" | "domenica" => Weekday::Sunday,
            _ => return None,
        })
    };
    let at = |date: Date| {
        date.to_datetime(time)
            .to_zoned_datetime(now.time_zone().clone())
            .map_err(|error| Error::tool(tr!("date impossible")).with_source(error))
    };
    let later = |days: i32| {
        today
            .checked_add(days.days())
            .map_err(|error| Error::tool(tr!("date impossible")).with_source(error))
    };
    let day = day.to_lowercase();
    let due = match day.as_str() {
        "" => {
            let due = at(today)?;
            if due > *now { due } else { at(later(1)?)? }
        }
        "today" | "aujourd'hui" | "hoy" | "oggi" | "hoje" => at(today)?,
        "tomorrow" | "demain" | "mañana" | "domani" | "amanhã" => at(later(1)?)?,
        name => {
            if let Some(weekday) = named(name) {
                let days = i32::from(today.weekday().until(weekday));
                let due = at(later(days)?)?;
                if due > *now { due } else { at(later(7)?)? }
            } else {
                let date: Date = name.parse().map_err(|error: jiff::Error| {
                    Error::tool(tr!("jour illisible : {name}", name)).with_source(error)
                })?;
                at(date)?
            }
        }
    };
    if due <= *now {
        return Err(Error::tool(tr!("cette heure est déjà passée")));
    }
    Ok(due)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench {
        folder: tempfile::TempDir,
        reminders: Reminders,
        events: mpsc::UnboundedReceiver<Event>,
    }

    impl Bench {
        fn new() -> Self {
            Self::again(tempfile::tempdir().unwrap())
        }

        fn again(folder: tempfile::TempDir) -> Self {
            let database = Database::open(&folder.path().join("history.db")).unwrap();
            let (sender, events) = mpsc::unbounded_channel();
            Self {
                reminders: Reminders::open(database, sender).unwrap(),
                folder,
                events,
            }
        }

        fn restart(self) -> Self {
            let Self {
                folder, reminders, ..
            } = self;
            drop(reminders);
            Self::again(folder)
        }

        fn rang(&mut self) -> Vec<String> {
            std::iter::from_fn(|| self.events.try_recv().ok())
                .filter_map(|event| match event {
                    Event::Rang(reminder) => Some(reminder.announcement()),
                    _ => None,
                })
                .collect()
        }

        async fn ask(&self, tool: &str, arguments: Value) -> Result<String, String> {
            let result = self.reminders.call(&Who::Anyone, tool, &arguments).await;
            result
                .map(|output| output.summary)
                .map_err(|error| error.message().to_owned())
        }
    }

    fn at(text: &str) -> ZonedDateTime {
        format!("{text}[America/Toronto]").parse().unwrap()
    }

    const MINUTE: u64 = 60_000;

    #[tokio::test]
    async fn un_minuteur_court_se_suspend_et_sonne() {
        let mut bench = Bench::new();
        let said = bench
            .ask(TIMER, json!({ "minutes": 10, "label": "Pâtes" }))
            .await
            .unwrap();
        assert!(said.contains("10 minutes"), "{said}");
        let (now, instant) = (wall(), Instant::now());
        bench
            .reminders
            .check(now + 9 * MINUTE, instant + Duration::from_mins(9));
        assert_eq!(bench.rang(), [""; 0]);
        bench
            .ask(CHANGE, json!({ "action": "pause" }))
            .await
            .unwrap();
        bench
            .reminders
            .check(now + 60 * MINUTE, instant + Duration::from_hours(1));
        assert_eq!(bench.rang(), [""; 0]);
        let said = bench.ask(CHANGE, json!({ "action": "resume" })).await;
        assert!(said.unwrap().contains("10 minutes"));
        bench
            .ask(CHANGE, json!({ "action": "extend", "minutes": "5" }))
            .await
            .unwrap();
        let later = Instant::now() + Duration::from_mins(15);
        bench.reminders.check(wall() + 15 * MINUTE, later);
        assert_eq!(bench.rang(), ["Le minuteur « Pâtes » est terminé."]);
        assert_eq!(bench.reminders.ringing().len(), 1);
        // Sans numéro, « arrête » vise celui qui sonne.
        bench.ask(TIMER, json!({ "seconds": 30 })).await.unwrap();
        bench
            .ask(CHANGE, json!({ "action": "cancel" }))
            .await
            .unwrap();
        assert_eq!(bench.reminders.ringing(), []);
        assert_eq!(bench.reminders.list().len(), 1);
    }

    #[test]
    fn se_tait_au_bout_d_une_minute_mais_reste_affiche() {
        let bench = Bench::new();
        bench
            .reminders
            .start_timer("", Duration::from_secs(1))
            .unwrap();
        let start = Instant::now() + Duration::from_secs(2);
        bench.reminders.check(wall() + 2_000, start);
        assert_eq!(bench.reminders.ringing().len(), 1);
        bench
            .reminders
            .check(wall() + 90_000, start + Duration::from_secs(61));
        assert_eq!(bench.reminders.ringing(), []);
        assert_eq!(bench.reminders.list()[0].state, State::Done);
        bench.reminders.clear_done().unwrap();
        assert_eq!(bench.reminders.list(), []);
    }

    #[test]
    fn suit_apres_un_redemarrage() {
        let bench = Bench::new();
        let timers = &bench.reminders;
        let pasta = timers
            .start_timer("Pâtes", Duration::from_mins(10))
            .unwrap();
        let paused = timers.start_timer("Thé", Duration::from_mins(4)).unwrap();
        timers.act(paused.id, Action::Pause).unwrap();
        let soon = clock::now().checked_add(30.minutes()).unwrap();
        timers
            .remind("Sortir les poubelles", &soon, Repeat::None)
            .unwrap();

        let mut bench = bench.restart();
        let list = bench.reminders.list();
        assert_eq!(list.len(), 3);
        assert!(list.contains(&pasta));
        assert!(matches!(list[0].state, State::Paused { left } if left > 230_000));
        // Éteint pendant deux heures : tout est annoncé, et dit en retard.
        bench.reminders.check(wall() + 120 * MINUTE, Instant::now());
        assert_eq!(bench.rang().len(), 2);
        assert!(bench.reminders.ringing().iter().all(|item| item.late));

        // Déjà annoncé : affiché, mais muet.
        let mut bench = bench.restart();
        bench.reminders.check(wall() + 121 * MINUTE, Instant::now());
        assert_eq!(bench.rang(), [""; 0]);
        assert_eq!(bench.reminders.list().len(), 3);
    }

    #[test]
    fn un_reglage_de_l_horloge_ne_change_pas_un_minuteur() {
        let mut bench = Bench::new();
        bench
            .reminders
            .start_timer("", Duration::from_mins(5))
            .unwrap();
        // L'horloge avance d'une heure, mais une seule minute s'est écoulée.
        let (now, instant) = (wall(), Instant::now() + Duration::from_mins(1));
        bench.reminders.check(now + 61 * MINUTE, instant);
        assert_eq!(bench.rang(), [""; 0]);
        let left = bench.reminders.list()[0].left(now + 61 * MINUTE);
        assert!((239_000..=240_000).contains(&left), "{left}");
    }

    #[test]
    fn se_repete_a_la_meme_heure() {
        let mut bench = Bench::new();
        let due = clock::now().checked_add(1.minutes()).unwrap();
        let first = bench
            .reminders
            .remind("Pilule", &due, Repeat::Daily)
            .unwrap();
        bench.reminders.check(first.due + 1_000, Instant::now());
        assert_eq!(bench.rang(), ["Rappel : Pilule."]);
        let list = bench.reminders.list();
        assert_eq!(list.len(), 2);
        assert_eq!(local(list[1].due).time(), local(first.due).time());
        assert_eq!(list[1].repeat, Repeat::Daily);
        // Vendredi soir, puis lundi.
        let millis =
            |time: ZonedDateTime| u64::try_from(time.timestamp().as_millisecond()).unwrap();
        let zone = TimeZone::get("America/Toronto").unwrap();
        let friday = millis(at("2026-12-25T18:00"));
        assert_eq!(
            following_time(friday, friday + 1, Repeat::Weekdays, &zone),
            millis(at("2026-12-28T18:00"))
        );
        // Le passage à l'heure d'été garde 7 h du matin.
        let saturday = millis(at("2027-03-13T07:00"));
        assert_eq!(
            following_time(saturday, saturday + 1, Repeat::Daily, &zone),
            millis(at("2027-03-14T07:00"))
        );
    }

    #[test]
    fn comprend_les_moments_du_modele() {
        // Un mercredi.
        let now = at("2026-12-23T14:00");
        for (day, time, expected) in [
            ("", "18:30", "2026-12-23T18:30"),
            ("", "9:00", "2026-12-24T09:00"),
            ("today", "14:01", "2026-12-23T14:01"),
            ("tomorrow", "18h30", "2026-12-24T18:30"),
            ("Friday", "8h", "2026-12-25T08:00"),
            ("wednesday", "13:00", "2026-12-30T13:00"),
            ("wednesday", "15:00", "2026-12-23T15:00"),
            ("2027-01-02", "07:05:00", "2027-01-02T07:05"),
        ] {
            assert_eq!(
                moment(&now, day, time).unwrap(),
                at(expected),
                "{day} {time}"
            );
        }
        for (day, time) in [
            ("today", "9:00"),
            ("", ""),
            ("", "midi"),
            ("bientôt", "9:00"),
            ("", "25:00"),
        ] {
            moment(&now, day, time).unwrap_err();
        }
    }

    #[tokio::test]
    async fn une_tache_ne_signale_que_ce_qui_le_merite() {
        let mut bench = Bench::new();
        let ask = json!({ "name": "Maison", "request": "Vérifie tout", "every_minutes": 60 });
        let said = bench.ask(SCHEDULE, ask).await.unwrap();
        assert!(said.contains("toutes les heures"), "{said}");
        let start = wall();
        // Éteint trois heures : une seule exécution, puis la suite.
        bench.reminders.check(start + 200 * MINUTE, Instant::now());
        let Job::Task(task) = bench.reminders.next_job().await else {
            panic!("une tâche était attendue");
        };
        assert_eq!(
            (task.kind, task.body.as_str()),
            (Kind::Task, "Vérifie tout")
        );
        assert!(bench.reminders.inner.pending.lock().unwrap().is_empty());
        let due = bench.reminders.list()[0].due;
        assert!(due > start + 200 * MINUTE && due <= start + 260 * MINUTE);
        assert_eq!(bench.rang(), [""; 0]);

        bench.reminders.report(&task, &Ok(None));
        assert_eq!(bench.reminders.list().len(), 1);
        bench
            .reminders
            .report(&task, &Ok(Some("Fenêtre ouverte.".to_owned())));
        assert_eq!(bench.rang(), ["Fenêtre ouverte."]);
        // Toujours affichée : mise à jour sans sonner de nouveau.
        bench
            .reminders
            .report(&task, &Ok(Some("Deux fenêtres.".to_owned())));
        assert_eq!(bench.rang(), [""; 0]);
        assert_eq!(bench.reminders.list().len(), 2);

        // Elle survit au redémarrage, puis part d'elle-même une fois tout réglé.
        let mut bench = bench.restart();
        let notices = bench.reminders.list();
        assert!(notices.iter().any(|item| item.body == "Deux fenêtres."));
        bench.reminders.report(&task, &Ok(None));
        assert_eq!(bench.reminders.list().len(), 1);

        // Une panne est dite une fois.
        bench
            .reminders
            .report(&task, &Err(Error::provider("panne")));
        assert_eq!(bench.rang().len(), 1);
        let task = bench
            .reminders
            .list()
            .into_iter()
            .find(|item| item.id == task.id)
            .unwrap();
        assert!(task.failed);
        bench
            .reminders
            .report(&task, &Err(Error::provider("panne")));
        assert_eq!(bench.rang(), [""; 0]);

        // Annulée en plein travail : plus de nouvelles.
        bench.reminders.act(task.id, Action::Dismiss).unwrap();
        bench.reminders.clear_done().unwrap();
        bench
            .reminders
            .report(&task, &Ok(Some("trop tard".to_owned())));
        assert_eq!(bench.reminders.list(), []);
    }

    #[tokio::test]
    async fn un_module_notifie_selon_son_canal() {
        let mut bench = Bench::new();
        let post = |id: &str, body: &str| Post {
            module: "agenda".to_owned(),
            source: "Agenda".to_owned(),
            channel: "events".to_owned(),
            topic: "Rendez-vous".to_owned(),
            id: id.to_owned(),
            title: "Dentiste".to_owned(),
            body: body.to_owned(),
            ..Post::default()
        };
        let mode = |mode| Channel {
            mode,
            ..Channel::default()
        };
        let show = mode(ChannelMode::Show);
        bench.reminders.post(post("1", "à 9 h 30"), &show).unwrap();
        assert_eq!(bench.rang(), ["Agenda : Dentiste. à 9 h 30"]);
        // La même revient sans bruit ; changée, elle est mise à jour sur place.
        bench.reminders.post(post("1", "à 9 h 30"), &show).unwrap();
        bench.reminders.post(post("1", "à 10 h"), &show).unwrap();
        assert_eq!(bench.rang(), [""; 0]);
        let list = bench.reminders.list();
        assert_eq!((list.len(), list[0].body.as_str()), (1, "à 10 h"));

        // Écartée, elle ne revient pas, même après un redémarrage.
        bench.reminders.act(list[0].id, Action::Dismiss).unwrap();
        let mut bench = bench.restart();
        bench.reminders.post(post("1", "à 10 h"), &show).unwrap();
        assert_eq!(bench.reminders.list(), []);
        // Retirée par le module, elle peut revenir.
        bench.reminders.withdraw("agenda", "events", "1").unwrap();
        bench.reminders.post(post("1", "à 10 h"), &show).unwrap();
        assert_eq!(bench.rang().len(), 1);
        bench.reminders.withdraw("agenda", "events", "1").unwrap();
        assert_eq!(bench.reminders.list(), []);

        bench
            .reminders
            .post(post("2", ""), &mode(ChannelMode::Silent))
            .unwrap();
        assert_eq!(bench.rang(), [""; 0]);
        assert!(bench.reminders.list()[0].quiet);
        bench
            .reminders
            .post(post("3", ""), &mode(ChannelMode::Off))
            .unwrap();
        assert_eq!(bench.reminders.list().len(), 1);
        bench
            .reminders
            .post(post("4", "x"), &mode(ChannelMode::Analyze))
            .unwrap();
        assert_eq!(bench.reminders.list().len(), 1);
        let job = bench.reminders.next_job().await;
        assert!(matches!(job, Job::Analysis(post, _) if post.id == "4"));

        // Un module bavard est borné : à l'écran, en analyses et en envois.
        let analyze = mode(ChannelMode::Analyze);
        for index in 0..40 {
            bench
                .reminders
                .post(post(&format!("b{index}"), ""), &analyze)
                .unwrap();
        }
        assert_eq!(
            bench.reminders.inner.pending.lock().unwrap().len(),
            MAX_ANALYSES - 1
        );
        assert_eq!(bench.reminders.list().len(), MAX_PER_MODULE);
        let sent = (0..40).filter(|index| {
            bench
                .reminders
                .post(post(&format!("c{index}"), ""), &show)
                .is_ok()
        });
        assert!(sent.count() < 20);
        bench
            .reminders
            .start_timer("", Duration::from_mins(1))
            .unwrap();
    }

    #[tokio::test]
    async fn une_tache_unique_part_une_fois() {
        let bench = Bench::new();
        let due = clock::now().checked_add(1.minutes()).unwrap();
        let task = bench
            .reminders
            .schedule("Éteindre", "Éteins tout", &due, Repeat::None)
            .unwrap();
        bench
            .reminders
            .schedule("Trop", "x", &due, Repeat::Every(1))
            .unwrap_err();
        bench.reminders.check(task.due + 1, Instant::now());
        assert_eq!(bench.reminders.list(), []);
        let job = bench.reminders.next_job().await;
        assert!(matches!(job, Job::Task(job) if job.id == task.id));
        bench
            .reminders
            .report(&task, &Ok(Some("Porte ouverte.".to_owned())));
        assert_eq!(bench.reminders.list()[0].kind, Kind::Notice);
    }

    #[tokio::test]
    async fn guide_le_modele_quand_il_se_trompe() {
        let bench = Bench::new();
        for (tool, arguments, hint) in [
            (TIMER, json!({}), "un minuteur dure"),
            (TIMER, json!({ "hours": 48 }), "rappel"),
            (REMIND, json!({ "text": "Appeler" }), "heure"),
            (REMIND, json!({ "text": " ", "in_minutes": 5 }), "manque"),
            (CHANGE, json!({ "action": "cancel" }), "aucun"),
            (CHANGE, json!({ "action": "cancel", "id": 99 }), "99"),
        ] {
            let error = bench.ask(tool, arguments).await.unwrap_err();
            assert!(error.contains(hint), "{error}");
        }
        bench.ask(TIMER, json!({ "minutes": 1 })).await.unwrap();
        bench
            .ask(REMIND, json!({ "text": "Appeler Léa", "in_minutes": 90 }))
            .await
            .unwrap();
        let error = bench
            .ask(CHANGE, json!({ "action": "cancel" }))
            .await
            .unwrap_err();
        assert!(
            error.contains("Appeler Léa") && error.contains("minuteur"),
            "{error}"
        );
        for _ in 0..MAX_ITEMS - 2 {
            bench.ask(TIMER, json!({ "minutes": 1 })).await.unwrap();
        }
        bench.ask(TIMER, json!({ "minutes": 1 })).await.unwrap_err();
    }

    #[tokio::test]
    async fn les_rappels_de_chacun_restent_a_lui() {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("h.db")).unwrap();
        let (events, _received) = mpsc::unbounded_channel();
        let reminders = Reminders::open(database, events).unwrap();
        let who = |id: &str| Who::Person {
            id: id.to_owned(),
            admin: true,
        };
        let (lea, marie) = (who("p1"), who("p2"));
        let ask = async |who: &Who, tool: &str, arguments: Value| {
            let result = reminders.call(who, tool, &arguments).await;
            result.map(|output| output.summary)
        };
        ask(&lea, REMIND, json!({ "text": "Dentiste", "in_minutes": 5 }))
            .await
            .unwrap();
        ask(&lea, TIMER, json!({ "minutes": 5, "label": "Pâtes" }))
            .await
            .unwrap();
        let id = reminders
            .list()
            .iter()
            .find(|item| item.title == "Dentiste")
            .unwrap()
            .id;
        assert!(
            ask(&lea, LIST, json!({}))
                .await
                .unwrap()
                .contains("Dentiste")
        );
        for other in [&marie, &Who::Guest] {
            let list = ask(other, LIST, json!({})).await.unwrap();
            // Un minuteur est à toute la maison.
            assert!(
                !list.contains("Dentiste") && list.contains("Pâtes"),
                "{list}"
            );
            ask(other, CHANGE, json!({ "id": id, "action": "cancel" }))
                .await
                .unwrap_err();
        }
        let post = |owner: &str, module: &str| Post {
            owner: owner.to_owned(),
            module: module.to_owned(),
            source: "Courriel".to_owned(),
            channel: "c".to_owned(),
            title: "Résultat du médecin".to_owned(),
            body: "privé".to_owned(),
            buttons: vec![Button {
                id: "b".to_owned(),
                label: "Lire".to_owned(),
            }],
            ..Post::default()
        };
        reminders
            .post(post("p1", "courriel@p1"), &Channel::default())
            .unwrap();
        reminders
            .post(post("", "cameras"), &Channel::default())
            .unwrap();
        let look = |who: &Who| {
            reminders.set_viewer(Viewer {
                who: who.clone(),
                names: BTreeMap::from([("p1".to_owned(), "Léa".to_owned())]),
                closed: match who {
                    Who::Guest => BTreeSet::from(["cameras".to_owned()]),
                    _ => BTreeSet::new(),
                },
            });
            let shown = reminders.shown();
            let told: Vec<String> = shown.iter().map(Reminder::announcement).collect();
            (shown.len(), format!("{shown:?}{told:?}"))
        };
        let (count, own) = look(&lea);
        assert!(
            count == 4 && own.matches("Résultat du médecin").count() == 4,
            "{own}"
        );
        let (count, seen) = look(&marie);
        // Celle des caméras, titre et phrase, et rien de Léa que son prénom.
        assert!(count == 3 && seen.matches("médecin").count() == 2, "{seen}");
        assert!(seen.contains("Pour Léa") && !seen.contains("Dentiste"));
        let (count, seen) = look(&Who::Guest);
        assert!(
            count == 3 && !seen.contains("médecin") && !seen.contains("privé"),
            "{seen}"
        );
        // Un invité n'écarte pas ce qu'il ne peut pas lire.
        reminders.clear_done().unwrap();
        assert_eq!(look(&lea).0, 4);
        reminders.forget_owner("p1").unwrap();
        assert!(!format!("{:?}", reminders.list()).contains("p1"));
    }
}
