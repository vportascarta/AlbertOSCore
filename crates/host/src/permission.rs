//! Permissions qu'un module demande, et ce que la personne en a dit.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use albertos_core::config::{Channel, Consent, Module as Settings};
use albertos_core::database::Database;
use albertos_core::people::owner_of;
use albertos_core::reach::Means;
use albertos_core::reminder::{Button, Post, Reminders, wall};
use albertos_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::manifest::Access;
use crate::modules::Wanted;

/// Ce qu'un module peut demander.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    /// Joindre des adresses.
    Http,
    /// Garder des connexions ouvertes.
    Websocket,
    /// Montrer et jouer des médias, en proposer.
    Media,
    /// Prévenir la personne.
    Notifications,
    /// Une base, à lui seul.
    Database,
    /// Un dossier, à lui seul.
    Files,
    /// Savoir où est la maison.
    Location,
    /// Se servir d'identifiants gardés par `AlbertOS`.
    Credentials,
    /// Travailler longtemps.
    Background,
}

impl Permission {
    /// Toutes, dans l'ordre où on les montre.
    pub const ALL: [Self; 9] = [
        Self::Http,
        Self::Websocket,
        Self::Media,
        Self::Notifications,
        Self::Database,
        Self::Files,
        Self::Location,
        Self::Credentials,
        Self::Background,
    ];

    /// Nom écrit par les modules et dans la configuration.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Websocket => "websocket",
            Self::Media => "media",
            Self::Notifications => "notifications",
            Self::Database => "database",
            Self::Files => "files",
            Self::Location => "location",
            Self::Credentials => "credentials",
            Self::Background => "background",
        }
    }

    /// Permission de ce nom.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| known.name() == name)
    }

    /// Nom montré à la personne.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Http => tr!("Joindre des adresses"),
            Self::Websocket => tr!("Garder une connexion ouverte"),
            Self::Media => tr!("Médias"),
            Self::Notifications => tr!("Notifications"),
            Self::Database => tr!("Garder des données"),
            Self::Files => tr!("Garder des fichiers"),
            Self::Location => tr!("Position de la maison"),
            Self::Credentials => tr!("Utiliser tes identifiants"),
            Self::Background => tr!("Travailler en arrière-plan"),
        }
    }

    /// Ce qu'elle permet, en une phrase.
    #[must_use]
    pub fn about(self) -> &'static str {
        match self {
            Self::Http => tr!("Envoyer et lire ce qu’il veut, aux adresses permises seulement."),
            Self::Websocket => tr!("Recevoir des nouvelles aux adresses permises, sans attendre."),
            Self::Media => tr!("Jouer, montrer ou proposer des médias, aux adresses permises."),
            Self::Notifications => tr!("Te prévenir. Chaque sorte se règle dans Notifications."),
            Self::Database => tr!("Une base à lui seul, sur l’appareil, avec une place limitée."),
            Self::Files => tr!("Un dossier à lui seul, sur l’appareil, avec une place limitée."),
            Self::Location => tr!("Savoir où est la maison, telle que tu l’as indiquée."),
            Self::Credentials => {
                tr!("Demander un compte ou une clé. Il s’en sert sans jamais voir le mot de passe.")
            }
            Self::Background => {
                tr!("Continuer un long travail. Tu vois chaque tâche et peux l’arrêter.")
            }
        }
    }

    /// Moyen de l'API qu'elle ouvre.
    pub(crate) const fn means(self) -> Option<Means> {
        match self {
            Self::Http => Some(Means::Http),
            Self::Websocket => Some(Means::Websocket),
            Self::Media => Some(Means::Media),
            _ => None,
        }
    }
}

/// Précision demandée pour la position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// À une dizaine de kilomètres.
    #[default]
    Approximate,
    /// Telle qu'elle est saisie.
    Exact,
}

/// Permission demandée par un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
    /// Laquelle.
    pub name: Permission,
    /// Raison, dite par le module.
    #[serde(default)]
    pub why: String,
    /// Vrai si le module marche sans elle : elle n'est alors demandée qu'au premier besoin.
    #[serde(default)]
    pub optional: bool,
    /// Précision, pour la position.
    #[serde(default)]
    pub level: Level,
    /// Adresses, pour `http`, `websocket` et `media`.
    #[serde(default)]
    pub hosts: Vec<Access>,
}

impl Wish {
    /// Réponse en vigueur pour un module autorisé ; rien si la personne n'a pas décidé.
    #[must_use]
    pub fn consent(&self, settings: &Settings) -> Option<Consent> {
        let chosen = settings.permissions.get(self.name.name()).copied();
        chosen.or((!self.optional).then_some(Consent::Granted))
    }
}

/// Où en est une permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    Granted(Level),
    Undecided,
    Denied,
}

/// Moment du dernier usage, puis de la dernière écriture.
type Known = BTreeMap<(String, Permission), (u64, u64)>;

/// Derniers usages, par module et permission. Les clones désignent les mêmes.
#[derive(Clone, Default)]
pub(crate) struct Uses {
    known: Arc<Mutex<Known>>,
    database: Option<Database>,
}

/// Écart entre deux écritures du même usage : une carte mémoire s'use.
const WRITTEN: u64 = 15 * 60 * 1_000;

impl Uses {
    pub(crate) fn new(database: Option<Database>) -> Self {
        let before = database.as_ref().map(Database::uses);
        let before = before.and_then(Result::ok).unwrap_or_default();
        let known = before.into_iter().filter_map(|(module, name, time)| {
            Some(((module, Permission::parse(&name)?), (time, time)))
        });
        Self {
            known: Arc::new(Mutex::new(known.collect())),
            database,
        }
    }

    /// Note un usage, et l'écrit de temps en temps.
    fn note(&self, module: &str, permission: Permission) {
        let now = wall();
        let write = {
            let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            let (used, written) = known.entry((module.to_owned(), permission)).or_default();
            *used = now;
            let write = now.saturating_sub(*written) >= WRITTEN;
            if write {
                *written = now;
            }
            write
        };
        if let Some(database) = self.database.clone().filter(|_| write) {
            let module = module.to_owned();
            // L'écriture va jusqu'au disque : hors des fils de tokio.
            tokio::task::spawn_blocking(move || {
                if let Err(error) = database.note_use(&module, permission.name(), now) {
                    tracing::debug!(%error, "{}", tr!("dernier usage non noté"));
                }
            });
        }
    }

    /// Dernier usage de chaque permission de `module`.
    pub(crate) fn of(&self, module: &str) -> BTreeMap<Permission, u64> {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = known.iter().filter(|((owner, _), _)| owner == module);
        mine.map(|((_, permission), (used, _))| (*permission, *used))
            .collect()
    }

    pub(crate) fn forget(&self, module: &str) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|(owner, _), _| owner != module);
        drop(known);
        if let Some(Err(error)) = self.database.as_ref().map(|base| base.forget_uses(module)) {
            tracing::warn!(module, %error, "{}", tr!("derniers usages non effacés"));
        }
    }
}

/// Module sous lequel `AlbertOS` pose ses propres notifications.
pub(crate) const HOUSE: &str = "albertos";
/// Canal des demandes de permission.
const CHANNEL: &str = "permission";
/// Boutons d'une demande ; un module ne peut pas deviner la suite.
const ALLOW: &str = "host-permit:";
const REFUSE: &str = "cancel-permit:";
/// Début de toute erreur de texte quand la personne n'a pas permis l'appel.
const DENIED: &str = "DENIED";

/// Ce que dit un bouton touché.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Touch<T> {
    /// Il n'est pas de cette sorte.
    Elsewhere,
    /// La demande n'attend plus.
    Expired,
    /// Elle attend une autre personne.
    Reserved,
    Found(T),
}

/// Demande affichée, qui attend un toucher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    token: String,
    pub(crate) module: String,
    pub(crate) permission: Permission,
}

/// Demandes affichées à l'écran. Les clones désignent les mêmes.
#[derive(Clone)]
pub(crate) struct Questions {
    reminders: Reminders,
    open: Arc<Mutex<Vec<Question>>>,
    /// Celles déjà posées sans geste de la personne : une seule fois chacune.
    asked: Arc<Mutex<BTreeSet<(String, Permission)>>>,
}

impl Questions {
    /// Retire les demandes d'avant le démarrage : leurs boutons ne mènent plus à rien.
    pub(crate) fn new(reminders: Reminders) -> Self {
        let prefix = format!("{HOUSE}/{CHANNEL}/");
        for item in reminders.list() {
            if let Some(id) = item.key.strip_prefix(&prefix) {
                drop(reminders.withdraw(HOUSE, CHANNEL, id));
            }
        }
        Self {
            reminders,
            open: Arc::default(),
            asked: Arc::default(),
        }
    }

    fn id(module: &str, permission: Permission) -> String {
        format!("{module}/{}", permission.name())
    }

    /// Pose la question. `gesture` : la personne vient de demander quelque chose au module.
    fn ask(&self, module: &str, source: &str, wish: &Wish, gesture: bool) {
        let permission = wish.name;
        let key = (module.to_owned(), permission);
        let first = {
            let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
            asked.insert(key)
        };
        if !first && !gesture {
            return;
        }
        let mut token = [0; 16];
        if getrandom::fill(&mut token).is_err() {
            return;
        }
        let token = crate::modules::digest(&token);
        let id = Self::id(module, permission);
        let post = Post {
            owner: owner_of(module).to_owned(),
            module: HOUSE.to_owned(),
            source: "AlbertOS".to_owned(),
            channel: CHANNEL.to_owned(),
            topic: String::new(),
            id: id.clone(),
            title: tr!(
                "{source} demande : {permission}",
                source,
                permission = permission.title()
            ),
            body: match wish.why.as_str() {
                "" => permission.about().to_owned(),
                why => format!("{why}\n{}", permission.about()),
            },
            buttons: vec![
                Button {
                    id: format!("{ALLOW}{token}"),
                    label: tr!("Autoriser").to_owned(),
                },
                Button {
                    id: format!("{REFUSE}{token}"),
                    label: tr!("Refuser").to_owned(),
                },
            ],
            ..Post::default()
        };
        let question = Question {
            token,
            module: module.to_owned(),
            permission,
        };
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|other| (&other.module, other.permission) != (&question.module, permission));
        open.push(question);
        drop(open);
        let reminders = self.reminders.clone();
        tokio::task::spawn_blocking(move || {
            // Écartée puis redemandée d'un geste, elle doit revenir.
            let shown = reminders.withdraw(HOUSE, CHANNEL, &id);
            let shown = shown.and_then(|()| reminders.post(post, &Channel::default()));
            if let Err(error) = shown {
                tracing::warn!(%error, "{}", tr!("demande de permission non affichée"));
            }
        });
    }

    /// Lit un bouton touché : la demande, si elle attend encore, avec la réponse.
    pub(crate) fn answer(
        &self,
        button: &str,
        may: impl Fn(&str) -> bool,
    ) -> Touch<(Question, Consent)> {
        let (token, consent) = match (button.strip_prefix(ALLOW), button.strip_prefix(REFUSE)) {
            (Some(token), _) => (token, Consent::Granted),
            (_, Some(token)) => (token, Consent::Denied),
            _ => return Touch::Elsewhere,
        };
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let place = open.iter().position(|question| question.token == token);
        if place.is_some_and(|place| !may(&open[place].module)) {
            return Touch::Reserved;
        }
        let question = place.map(|place| open.remove(place));
        drop(open);
        question.map_or(Touch::Expired, |question| {
            // Répondue, elle n'a plus rien à faire à l'écran.
            let id = Self::id(&question.module, question.permission);
            drop(self.reminders.withdraw(HOUSE, CHANNEL, &id));
            Touch::Found((question, consent))
        })
    }

    /// Retire les demandes de `module` qui ont reçu une réponse, d'où qu'elle vienne.
    pub(crate) fn settle(&self, module: &str, decided: impl Fn(Permission) -> bool) {
        let gone: Vec<Question> = {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            open.extract_if(.., |question| {
                question.module == module && decided(question.permission)
            })
            .collect()
        };
        for question in gone {
            let id = Self::id(module, question.permission);
            drop(self.reminders.withdraw(HOUSE, CHANNEL, &id));
        }
    }

    /// Oublie tout de `module` : installé de nouveau, il pourra demander.
    pub(crate) fn forget(&self, module: &str) {
        self.settle(module, |_| true);
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.retain(|(owner, _)| owner != module);
    }
}

/// Ce qu'un module en marche a le droit de faire, relu à chaque appel : une permission
/// retirée cesse tout de suite.
#[derive(Clone)]
pub(crate) struct Rights {
    pub(crate) module: String,
    /// Son nom affiché.
    pub(crate) source: String,
    pub(crate) wishes: Vec<Wish>,
    pub(crate) wanted: Wanted,
    pub(crate) uses: Uses,
    pub(crate) questions: Questions,
}

impl Rights {
    fn wish(&self, permission: Permission) -> Option<&Wish> {
        self.wishes.iter().find(|wish| wish.name == permission)
    }

    pub(crate) fn standing(&self, permission: Permission) -> Standing {
        let Some(wish) = self.wish(permission) else {
            return Standing::Denied;
        };
        let wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = wanted.0.get(&self.module).filter(|own| own.enabled);
        let Some(settings) = settings else {
            return Standing::Denied;
        };
        match wish.consent(settings) {
            None => Standing::Undecided,
            Some(Consent::Denied) => Standing::Denied,
            Some(Consent::Approximate) => Standing::Granted(Level::Approximate),
            Some(Consent::Granted) => Standing::Granted(wish.level),
        }
    }

    /// Demande à se servir de `permission` ; `gesture` dit si la personne attend le résultat.
    /// Pas encore décidée, elle est demandée à l'écran et refusée pour cette fois.
    pub(crate) fn demand(&self, permission: Permission, gesture: bool) -> Result<Level, String> {
        match self.standing(permission) {
            Standing::Granted(level) => {
                self.uses.note(&self.module, permission);
                Ok(level)
            }
            Standing::Undecided => {
                if let Some(wish) = self.wish(permission) {
                    self.questions
                        .ask(&self.module, &self.source, wish, gesture);
                }
                Err(denied(&tr!(
                    "la permission « {name} » attend une réponse à l’écran",
                    name = permission.title()
                )))
            }
            Standing::Denied => Err(denied(&tr!(
                "la permission « {name} » n’est pas accordée",
                name = permission.title()
            ))),
        }
    }
}

/// Erreur de texte que le module reconnaît à son début.
pub(crate) fn denied(reason: &str) -> String {
    format!("{DENIED}: {reason}")
}
