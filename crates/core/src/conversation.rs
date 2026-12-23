//! Trace complète des dernières conversations, pour la page de débogage.
//!
//! Chaque demande donne une [`Conversation`] : écoute, transcription, tours du
//! modèle, outils et synthèse, avec leurs durées. Contrairement au
//! [journal](crate::journal), elle contient les paroles : elle ne quitte jamais la
//! mémoire, et seules les dernières demandes sont gardées. L'enregistrement du
//! micro n'est pas conservé, seulement son volume.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};
use wyoming::AudioFormat;

use crate::provider::{Message, ToolSpec};
use crate::voice::wav;

/// Conversations gardées.
const MAX_CONVERSATIONS: usize = 20;
/// Réponses parlées gardées : le son pèse bien plus que le texte.
const MAX_SOUNDS: usize = 5;
/// Taille d'une réponse parlée, environ une minute et demie de Piper.
const MAX_SOUND: usize = 4 * 1024 * 1024;

/// Ce qui a déclenché une conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    /// Bouton pour parler.
    Button,
    /// Mot de réveil.
    Wake,
    /// Demande écrite.
    Text,
}

/// Avancement d'une conversation ou d'une étape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// En cours.
    Running,
    /// Terminée normalement.
    Done,
    /// Terminée par une erreur.
    Failed,
    /// Coupée par une nouvelle demande ou par « Arrêter ».
    Interrupted,
}

/// Nature d'une étape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepKind {
    /// Micro ouvert.
    Listen,
    /// Parole vers texte.
    Transcribe,
    /// Un tour du modèle.
    Model,
    /// Un outil demandé par le modèle.
    Tool,
    /// Texte vers parole, jusqu'à la fin du son.
    Speak,
}

/// Étape d'une conversation.
#[derive(Clone, Serialize)]
pub struct Step {
    /// Nature de l'étape.
    pub kind: StepKind,
    /// Début, en millisecondes depuis celui de la conversation.
    pub start: u64,
    /// Durée en millisecondes, absente tant que l'étape court.
    pub duration: Option<u64>,
    /// Avancement.
    pub status: Status,
    /// Détails lisibles : moteur, modèle, délais.
    pub details: Vec<(String, String)>,
    /// Ce que l'étape a reçu.
    pub input: String,
    /// Ce qu'elle a produit, ou son erreur.
    pub output: String,
    /// Volume du micro de 0 à 100, toutes les 50 ms.
    pub levels: Vec<u8>,
    /// Données échangées telles quelles.
    pub raw: Value,
}

/// Conversation enregistrée.
#[derive(Clone, Serialize)]
pub struct Conversation {
    /// Numéro croissant, unique depuis le démarrage.
    pub id: u64,
    /// Début, en millisecondes depuis 1970.
    pub time: u64,
    /// Ce qui l'a déclenchée.
    pub origin: Origin,
    /// Avancement.
    pub status: Status,
    /// Durée en millisecondes, absente tant qu'elle court.
    pub duration: Option<u64>,
    /// Demande de la personne, telle que comprise.
    pub request: String,
    /// Réponse de l'assistant.
    pub reply: String,
    /// Erreur montrée à l'écran.
    pub error: String,
    /// Vrai si la réponse parlée peut être réécoutée.
    pub sound: bool,
    /// Étapes, dans l'ordre de leur début.
    pub steps: Vec<Step>,
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Step")
            .field("kind", &self.kind)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Conversation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conversation")
            .field("id", &self.id)
            .field("status", &self.status)
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

struct Sound {
    format: AudioFormat,
    samples: Vec<u8>,
}

struct Record {
    public: Conversation,
    start: Instant,
    sound: Option<Sound>,
}

#[derive(Default)]
struct Store {
    next: u64,
    records: VecDeque<Record>,
}

/// Dernières conversations ; les clones désignent les mêmes.
#[derive(Clone, Default)]
pub struct Conversations {
    store: Arc<Mutex<Store>>,
}

impl fmt::Debug for Conversations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conversations")
            .field("count", &self.lock().records.len())
            .finish()
    }
}

fn since(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl Conversations {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn edit(&self, id: u64, change: impl FnOnce(&mut Record)) {
        let mut store = self.lock();
        // Absente si la personne vient d'effacer l'historique.
        if let Some(record) = store.records.iter_mut().find(|r| r.public.id == id) {
            change(record);
        }
    }

    /// Commence une conversation.
    #[must_use]
    pub fn begin(&self, origin: Origin) -> Trace {
        let mut store = self.lock();
        store.next += 1;
        let id = store.next;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(0));
        if store.records.len() >= MAX_CONVERSATIONS {
            store.records.pop_front();
        }
        store.records.push_back(Record {
            public: Conversation {
                id,
                time,
                origin,
                status: Status::Running,
                duration: None,
                request: String::new(),
                reply: String::new(),
                error: String::new(),
                sound: false,
                steps: Vec::new(),
            },
            start: Instant::now(),
            sound: None,
        });
        drop(store);
        Trace {
            conversations: self.clone(),
            id,
        }
    }

    /// Conversations sans leurs étapes, la plus récente d'abord.
    #[must_use]
    pub fn list(&self) -> Vec<Conversation> {
        let store = self.lock();
        let summaries = store.records.iter().rev().map(|record| Conversation {
            steps: Vec::new(),
            request: record.public.request.clone(),
            reply: record.public.reply.clone(),
            error: record.public.error.clone(),
            ..record.public
        });
        summaries.collect()
    }

    /// Conversation complète.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<Conversation> {
        let store = self.lock();
        let record = store.records.iter().find(|r| r.public.id == id);
        record.map(|record| record.public.clone())
    }

    /// Réponse parlée, en fichier WAV.
    #[must_use]
    pub fn sound(&self, id: u64) -> Option<Vec<u8>> {
        let store = self.lock();
        let record = store.records.iter().find(|r| r.public.id == id)?;
        let sound = record.sound.as_ref()?;
        wav(&sound.samples, sound.format).ok()
    }

    /// Efface tout ; les numéros continuent.
    pub fn clear(&self) {
        self.lock().records.clear();
    }
}

/// Conversation en cours d'enregistrement.
///
/// L'abandonner sans [`Trace::finish`] la marque comme interrompue.
#[derive(Debug)]
pub struct Trace {
    conversations: Conversations,
    id: u64,
}

impl Trace {
    fn edit(&self, change: impl FnOnce(&mut Record)) {
        self.conversations.edit(self.id, change);
    }

    /// Note la demande comprise.
    pub fn request(&self, text: &str) {
        self.edit(|record| text.clone_into(&mut record.public.request));
    }

    /// Note la réponse.
    pub fn reply(&self, text: &str) {
        self.edit(|record| text.clone_into(&mut record.public.reply));
    }

    /// Commence une étape.
    #[must_use]
    pub fn step(&self, kind: StepKind, details: Vec<(&'static str, String)>) -> StepTrace {
        let mut index = 0;
        self.edit(|record| {
            index = record.public.steps.len();
            record.public.steps.push(Step {
                kind,
                start: since(record.start),
                duration: None,
                status: Status::Running,
                details: details
                    .into_iter()
                    .map(|(name, value)| (name.to_owned(), value))
                    .collect(),
                input: String::new(),
                output: String::new(),
                levels: Vec::new(),
                raw: Value::Null,
            });
        });
        StepTrace {
            conversations: self.conversations.clone(),
            id: self.id,
            index,
            start: Instant::now(),
        }
    }

    /// Garde un morceau de la réponse parlée.
    pub fn hear(&self, format: AudioFormat, samples: &[u8]) {
        self.edit(|record| {
            let sound = record.sound.get_or_insert_with(|| Sound {
                format,
                samples: Vec::new(),
            });
            if sound.format == format && sound.samples.len() + samples.len() <= MAX_SOUND {
                sound.samples.extend_from_slice(samples);
                record.public.sound = true;
            }
        });
    }

    /// Termine la conversation, avec l'erreur montrée à l'écran s'il y en a une.
    pub fn finish(self, error: Option<&str>) {
        let status = if error.is_some() {
            Status::Failed
        } else {
            Status::Done
        };
        self.close(status, error.unwrap_or_default());
    }

    fn close(&self, status: Status, error: &str) {
        let mut store = self.conversations.lock();
        let record = store.records.iter_mut().find(|r| r.public.id == self.id);
        if let Some(record) = record
            && record.public.status == Status::Running
        {
            record.public.status = status;
            record.public.duration = Some(since(record.start));
            error.clone_into(&mut record.public.error);
        }
        let old = store
            .records
            .iter_mut()
            .rev()
            .filter(|record| record.sound.is_some())
            .skip(MAX_SOUNDS);
        for record in old {
            record.sound = None;
            record.public.sound = false;
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        // Sans effet si `finish` est déjà passé.
        self.close(Status::Interrupted, "");
    }
}

/// Étape en cours d'enregistrement ; l'abandonner la marque comme interrompue.
#[derive(Debug)]
pub struct StepTrace {
    conversations: Conversations,
    id: u64,
    index: usize,
    start: Instant,
}

impl StepTrace {
    fn edit(&self, change: impl FnOnce(&mut Step)) {
        self.conversations.edit(self.id, |record| {
            if let Some(step) = record.public.steps.get_mut(self.index) {
                change(step);
            }
        });
    }

    /// Note ce que l'étape reçoit.
    pub fn input(&self, text: &str) {
        self.edit(|step| text.clone_into(&mut step.input));
    }

    /// Ajoute un détail lisible.
    pub fn detail(&self, name: &str, value: String) {
        self.edit(|step| step.details.push((name.to_owned(), value)));
    }

    /// Ajoute, sous `name`, le temps écoulé depuis le début de l'étape.
    pub fn elapsed(&self, name: &str) {
        let seconds = self.start.elapsed().as_secs_f32();
        self.detail(name, format!("{seconds:.2} s").replace('.', ","));
    }

    /// Ajoute un volume de micro, entre 0 et 1.
    pub fn level(&self, level: f32) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "borné entre 0 et 100 juste avant"
        )]
        let level = (level * 100.0).clamp(0.0, 100.0) as u8;
        self.edit(|step| step.levels.push(level));
    }

    /// Ajoute des données brutes sous `name`.
    pub fn raw(&self, name: &str, value: Value) {
        self.edit(|step| {
            if step.raw.is_null() {
                step.raw = json!({});
            }
            step.raw[name] = value;
        });
    }

    /// Termine l'étape avec ce qu'elle a produit.
    pub fn done(self, output: &str) {
        self.close(Status::Done, output);
    }

    /// Termine l'étape par une erreur.
    pub fn failed(self, error: &str) {
        self.close(Status::Failed, error);
    }

    fn close(&self, status: Status, output: &str) {
        let duration = since(self.start);
        self.edit(|step| {
            if step.status == Status::Running {
                step.status = status;
                step.duration = Some(duration);
                output.clone_into(&mut step.output);
            }
        });
    }
}

impl Drop for StepTrace {
    fn drop(&mut self) {
        // Sans effet si l'étape est déjà terminée.
        self.close(Status::Interrupted, "");
    }
}

/// Montre une conversation dans la forme commune aux API de LLM.
pub(crate) fn describe_messages(messages: &[Message]) -> Value {
    let calls = |calls: &[crate::provider::ToolCall]| -> Vec<Value> {
        calls
            .iter()
            .map(|call| json!({ "id": call.id, "name": call.name, "arguments": call.arguments }))
            .collect()
    };
    messages
        .iter()
        .map(|message| match message {
            Message::System(text) => json!({ "role": "system", "content": text }),
            Message::User(text) => json!({ "role": "user", "content": text }),
            Message::Assistant {
                text, calls: asked, ..
            } => json!({ "role": "assistant", "content": text, "tool_calls": calls(asked) }),
            Message::Tool {
                id,
                content,
                failed,
            } => json!({ "role": "tool", "id": id, "content": content, "failed": failed }),
        })
        .collect()
}

pub(crate) fn describe_tools(tools: &[ToolSpec]) -> Value {
    tools
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abandonner_marque_comme_interrompu() {
        let conversations = Conversations::default();
        let trace = conversations.begin(Origin::Text);
        let done = trace.step(StepKind::Model, vec![("Modèle", "essai".to_owned())]);
        done.done("ok");
        let cut = trace.step(StepKind::Speak, Vec::new());
        drop(cut);
        drop(trace);
        let seen = conversations.get(1).unwrap();
        assert_eq!(seen.status, Status::Interrupted);
        assert!(seen.duration.is_some());
        let statuses: Vec<Status> = seen.steps.iter().map(|step| step.status).collect();
        assert_eq!(statuses, [Status::Done, Status::Interrupted]);
    }

    #[test]
    fn borne_les_conversations_et_les_sons() {
        let conversations = Conversations::default();
        for _ in 0..MAX_CONVERSATIONS + 5 {
            let trace = conversations.begin(Origin::Button);
            trace.request("secret-1234");
            trace.hear(AudioFormat::MIC, &[0; 4]);
            trace.hear(AudioFormat::MIC, &vec![0; MAX_SOUND]);
            trace.finish(None);
        }
        let list = conversations.list();
        assert_eq!(list.len(), MAX_CONVERSATIONS);
        assert!(list[0].id > list[1].id);
        assert_eq!(list.iter().filter(|c| c.sound).count(), MAX_SOUNDS);
        // En-tête WAV de 44 octets, et le bloc démesuré refusé.
        assert_eq!(conversations.sound(list[0].id).unwrap().len(), 48);
        assert!(conversations.sound(list[MAX_SOUNDS].id).is_none());
        assert!(!format!("{list:?}").contains("1234"));

        let running = conversations.begin(Origin::Wake);
        conversations.clear();
        running.request("après l'effacement");
        running.finish(None);
        assert_eq!(conversations.list().len(), 0);
    }
}
