//! Journal des échanges, pour comprendre ce que font les modules et l'assistant.
//!
//! Les derniers sont en mémoire, et tous vont dans la [base](crate::database) de
//! l'appareil. Les paroles n'y sont jamais écrites. Un [`Recorder`] masque les secrets
//! de sa source avant d'enregistrer quoi que ce soit.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use albertos_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::conversation::Conversations;
use crate::database::{Database, Search};

/// Entrées gardées par source : un module bavard n'efface pas celles des autres.
const MAX_ENTRIES: usize = 300;
/// Longueur d'un détail ; au-delà, une liste d'états remplirait la mémoire.
const MAX_DETAIL: usize = 4_000;
/// Longueur d'un résumé, sur une ligne de la page.
const MAX_SUMMARY: usize = 300;
/// Début de secret assez long pour être reconnaissable en fin de texte coupé.
const MIN_FRAGMENT: usize = 4;
const MASK: &str = "•••";

/// Nature d'un échange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Démarrage, réglage, panne ou relance.
    Lifecycle,
    /// Ligne écrite par le module.
    Log,
    /// Outil appelé par le modèle.
    Tool,
    /// Requête HTTP.
    Http,
    /// Message ou état d'un WebSocket.
    Socket,
    /// Bouton touché à l'écran.
    Action,
    /// Tuile rafraîchie.
    Tile,
    /// Notification envoyée par un module.
    Notice,
    /// Instruction dans la base privée d'un module.
    Database,
    /// Appel au LLM.
    Model,
}

/// Échange enregistré.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Numéro croissant.
    pub id: u64,
    /// Moment, en millisecondes depuis 1970.
    pub time: u64,
    /// Module, ou `assistant`.
    pub source: String,
    /// Nature de l'échange.
    pub kind: Kind,
    /// Résumé sur une ligne.
    pub summary: String,
    /// Contenu échangé, coupé s'il est long.
    pub detail: String,
    /// Vrai si l'échange a échoué.
    pub failed: bool,
    /// Durée en millisecondes, si elle a un sens.
    pub duration: Option<u64>,
}

#[derive(Debug, Default)]
struct Store {
    next: u64,
    entries: BTreeMap<String, VecDeque<Entry>>,
}

/// Journal partagé ; les clones écrivent au même endroit.
#[derive(Debug, Clone, Default)]
pub struct Journal {
    store: Arc<Mutex<Store>>,
    conversations: Conversations,
    database: Option<Database>,
}

impl Journal {
    /// Base où il écrit, s'il en a une.
    #[must_use]
    pub fn database(&self) -> Option<&Database> {
        self.database.as_ref()
    }

    /// Reprend le journal et les conversations de `database`, puis y écrit la suite.
    #[must_use]
    pub fn open(database: Database) -> Self {
        let mut store = Store::default();
        let latest = database
            .latest_entries(MAX_ENTRIES)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "{}", tr!("journal précédent illisible"));
                Vec::new()
            });
        for entry in latest {
            store.next = entry.id;
            let entries = store.entries.entry(entry.source.clone()).or_default();
            entries.push_back(entry);
        }
        Self {
            store: Arc::new(Mutex::new(store)),
            conversations: Conversations::open(database.clone()),
            database: Some(database),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Crée l'accès de `source`, qui masquera `secrets` partout.
    pub fn recorder(
        &self,
        source: impl Into<String>,
        secrets: impl IntoIterator<Item = String>,
    ) -> Recorder {
        let recorder = Recorder {
            journal: self.clone(),
            source: source.into(),
            secrets: Arc::default(),
        };
        recorder.hiding(secrets)
    }

    /// Dernières conversations, avec leurs étapes.
    #[must_use]
    pub fn conversations(&self) -> &Conversations {
        &self.conversations
    }

    /// Entrées postérieures à `after`, dans l'ordre. Zéro les donne toutes.
    #[must_use]
    pub fn since(&self, after: u64) -> Vec<Entry> {
        let store = self.lock();
        let mut entries: Vec<Entry> = store
            .entries
            .values()
            .flatten()
            .filter(|entry| entry.id > after)
            .cloned()
            .collect();
        entries.sort_by_key(|entry| entry.id);
        entries
    }

    /// Échanges trouvés, du plus récent au plus ancien, même d'avant le démarrage.
    #[must_use]
    pub fn search(&self, search: &Search) -> Vec<Entry> {
        let Some(database) = &self.database else {
            return Vec::new();
        };
        database.entries(search).unwrap_or_else(|error| {
            tracing::warn!(%error, "{}", tr!("recherche impossible dans le journal"));
            Vec::new()
        })
    }

    /// Efface tout ; les numéros continuent.
    pub fn clear(&self) {
        // Le verrou est gardé : rien ne s'ajoute entre les deux effacements.
        let mut store = self.lock();
        store.entries.clear();
        let result = self.database.as_ref().map(Database::forget_entries);
        // Un message de `tracing` peut revenir dans ce journal.
        drop(store);
        if let Some(Err(error)) = result {
            tracing::error!(%error, "{}", tr!("journal non effacé"));
        }
    }
}

/// Accès au journal pour une source, avec ses secrets à masquer.
#[derive(Clone)]
pub struct Recorder {
    journal: Journal,
    source: String,
    secrets: Arc<[String]>,
}

impl fmt::Debug for Recorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recorder")
            .field("source", &self.source)
            .field("secrets", &self.secrets.len())
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// Le même accès, qui masque aussi `secrets`, comme un mot de passe que l'on vient de
    /// taper.
    #[must_use]
    pub fn hiding(&self, secrets: impl IntoIterator<Item = String>) -> Self {
        let new = secrets.into_iter().filter(|secret| !secret.is_empty());
        let new = new.flat_map(|secret| {
            // Tel quel, dans une adresse, et dans du JSON.
            let json = serde_json::Value::from(secret.as_str()).to_string();
            let json = json[1..json.len() - 1].to_owned();
            [encoded(&secret), json, secret]
        });
        let mut secrets: Vec<String> = self.secrets.iter().cloned().chain(new).collect();
        // Le plus long d'abord : un secret peut en contenir un autre.
        secrets.sort_by(|one, other| other.len().cmp(&one.len()).then_with(|| one.cmp(other)));
        secrets.dedup();
        Self {
            secrets: secrets.into(),
            ..self.clone()
        }
    }

    /// Enregistre un échange réussi ou, si `failed`, échoué.
    pub fn record(
        &self,
        kind: Kind,
        summary: &str,
        detail: &str,
        failed: bool,
        duration: Option<Duration>,
    ) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let millis = |length: Duration| u64::try_from(length.as_millis()).unwrap_or(u64::MAX);
        let mut entry = Entry {
            id: 0,
            time: now.map_or(0, millis),
            source: self.source.clone(),
            kind,
            summary: self.clean(summary, MAX_SUMMARY),
            detail: self.clean(detail, MAX_DETAIL),
            failed,
            duration: duration.map(millis),
        };
        let mut store = self.journal.lock();
        store.next += 1;
        entry.id = store.next;
        if let Some(database) = &self.journal.database {
            database.add_entry(entry.clone());
        }
        let entries = store.entries.entry(self.source.clone()).or_default();
        if entries.len() >= MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    /// Coupe puis masque. Couper d'abord évite de parcourir des mégaoctets.
    fn clean(&self, text: &str, max: usize) -> String {
        let end = text.char_indices().nth(max).map(|(index, _)| index);
        let mut kept = text[..end.unwrap_or(text.len())].to_owned();
        for secret in self.secrets.iter() {
            kept = kept.replace(secret.as_str(), MASK);
        }
        if end.is_some() {
            // La coupure a pu tomber au milieu d'un secret.
            for secret in self.secrets.iter() {
                let fragment = (MIN_FRAGMENT..secret.len())
                    .rev()
                    .filter_map(|length| secret.get(..length))
                    .find(|fragment| kept.ends_with(fragment));
                if let Some(fragment) = fragment {
                    kept.truncate(kept.len() - fragment.len());
                }
            }
            kept.push('…');
        }
        kept
    }
}

/// Texte tel qu'une adresse l'écrit : « $ » y devient « %24 ».
fn encoded(text: &str) -> String {
    let written = text.bytes().map(|byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            char::from(byte).to_string()
        } else {
            format!("%{byte:02X}")
        }
    });
    written.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masque_les_secrets_meme_coupes() {
        let journal = Journal::default();
        let secret = "jeton-tres-secret".to_owned();
        let recorder = journal.recorder("maison", [secret.clone(), String::new()]);
        recorder.record(Kind::Http, &secret, &format!("a {secret} b"), false, None);
        for padding in (MAX_DETAIL - 20)..=MAX_DETAIL {
            let detail = format!("{}{secret}{}", "x".repeat(padding), "y".repeat(50));
            recorder.record(Kind::Socket, "", &detail, false, None);
        }
        let entries = journal.since(0);
        assert_eq!(entries[0].detail, "a ••• b");
        for entry in &entries {
            let text = format!("{}{}", entry.summary, entry.detail);
            assert!(!text.contains("jeton"), "{}", &text[text.len() - 40..]);
        }
        assert!(!format!("{recorder:?}").contains("jeton"));
    }

    #[test]
    fn masque_aussi_un_secret_dans_une_adresse_ou_du_json() {
        let journal = Journal::default();
        let known = journal.recorder("caméra", ["ancien".to_owned()]);
        let recorder = known.hiding(["a$b\"c@d".to_owned()]);
        let detail = r#"ancien rtsp://moi:a%24b%22c%40d@1.2.3.4/x {"password":"a$b\"c@d"} a$b"c@d"#;
        recorder.record(Kind::Tool, "", detail, false, None);
        let hidden = r#"••• rtsp://moi:•••@1.2.3.4/x {"password":"•••"} •••"#;
        assert_eq!(journal.since(0)[0].detail, hidden);
    }

    #[test]
    fn borne_par_source() {
        let journal = Journal::default();
        journal
            .recorder("calme", [])
            .record(Kind::Log, "seul", "", false, None);
        let chatty = journal.recorder("bavard", []);
        for _ in 0..MAX_ENTRIES + 10 {
            chatty.record(Kind::Log, "bla", "", false, None);
        }
        let entries = journal.since(0);
        assert_eq!(entries.len(), MAX_ENTRIES + 1);
        assert_eq!(entries[0].summary, "seul");
        assert_eq!(journal.since(entries.last().unwrap().id), []);
        journal.clear();
        assert_eq!(journal.since(0), []);
    }
}
