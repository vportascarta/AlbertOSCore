//! Interfaces des fournisseurs : LLM, transcription, synthèse et mot de réveil.
//!
//! Le core définit son propre format de conversation ; chaque adaptateur le
//! traduit. Les services Wyoming sont adaptés ici, les LLM dans `albertos-llm`.

use std::fmt;

use albertos_i18n::tr;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use wyoming::AudioFormat;

use crate::Error;
use crate::attachment::{Attachment, Reads};

/// Appel d'outil demandé par le modèle.
#[derive(Clone, PartialEq)]
pub struct ToolCall {
    /// Identifiant rendu avec le résultat.
    pub id: String,
    /// Nom de l'outil.
    pub name: String,
    /// Arguments JSON.
    pub arguments: Value,
}

impl fmt::Debug for ToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCall")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Message d'une conversation.
///
/// Sa forme `Debug` masque les textes : c'est ce que les gens disent chez eux.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// Consignes données au modèle.
    System(String),
    /// Demande de la personne.
    User(String),
    /// Pièces jointes à la demande qui suit, ou au résultat d'outil qui précède.
    Files {
        /// Celles que ce modèle sait lire.
        files: Vec<Attachment>,
        /// Ce qu'il faut en dire, et les autres en mots.
        note: String,
    },
    /// Réponse du modèle, avec ses appels d'outils.
    Assistant {
        /// Texte, parfois vide quand le modèle appelle un outil.
        text: String,
        /// Outils demandés.
        calls: Vec<ToolCall>,
        /// Voir [`Completion::state`].
        state: Option<Value>,
    },
    /// Résultat d'un outil.
    Tool {
        /// Identifiant de l'appel.
        id: String,
        /// Résumé destiné au modèle.
        content: String,
        /// Vrai si l'outil a échoué.
        failed: bool,
    },
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, length) = match self {
            Self::System(text) => ("System", text.len()),
            Self::User(text) => ("User", text.len()),
            Self::Files { files, .. } => ("Files", files.iter().map(|file| file.data.len()).sum()),
            Self::Assistant { text, .. } => ("Assistant", text.len()),
            Self::Tool { content, .. } => ("Tool", content.len()),
        };
        write!(f, "{name}(<{length} octets masqués>)")
    }
}

/// Outil présenté au modèle.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    /// Nom : lettres, chiffres, `_` et `-` seulement, 64 caractères au plus.
    pub name: String,
    /// À quoi il sert, pour que le modèle sache quand l'appeler.
    pub description: String,
    /// Schéma JSON des arguments.
    pub parameters: Value,
    /// Vrai s'il fait quelque chose, au lieu de seulement renseigner : une réussite
    /// s'entend alors.
    pub acts: bool,
}

/// Tokens d'un tour du modèle, comptés par le service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Envoyés : consignes, conversation et outils, cache compris.
    pub input: u64,
    /// Reçus, réflexion comprise.
    pub output: u64,
}

/// Réponse complète du modèle.
#[derive(Clone, Default, PartialEq)]
pub struct Completion {
    /// Texte de la réponse.
    pub text: String,
    /// Outils à exécuter avant de continuer.
    pub calls: Vec<ToolCall>,
    /// Données propres au fournisseur, à lui rendre telles quelles avec les
    /// résultats des outils. Le core les oublie à la fin de la demande.
    pub state: Option<Value>,
    /// Tokens consommés, si le service le dit.
    pub usage: Option<Usage>,
}

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("calls", &self.calls)
            .finish_non_exhaustive()
    }
}

/// Reçoit les morceaux de texte d'une réponse en cours.
pub type OnText<'a> = dyn FnMut(&str) + Send + 'a;

/// Modèle de langage qui converse et choisit des outils.
#[async_trait]
pub trait LanguageModel: Send + Sync {
    /// Décrit le service pour la page de débogage, sans clé : nom et valeur.
    fn details(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// Ce que le modèle sait lire en plus du texte, d'après son service ou les réglages.
    async fn reads(&self) -> Reads {
        Reads::default()
    }

    /// Vrai si des pièces jointes peuvent lui être confiées.
    fn takes_files(&self) -> bool {
        true
    }

    /// Nom du service en ligne où part la demande ; rien s'il est dans la maison.
    fn online(&self) -> Option<String> {
        None
    }

    /// Continue la conversation ; `on_text` reçoit le texte dès qu'il arrive.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable, refuse la demande ou répond mal.
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error>;
}

/// Transcription de la parole.
#[async_trait]
pub trait SpeechToText: Send + Sync {
    /// Décrit le service pour la page de débogage, sans clé : nom et valeur.
    fn details(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// Transcrit l'audio au format [`AudioFormat::MIC`] ; fermer le canal termine la phrase.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable ou répond mal.
    async fn transcribe(&self, audio: mpsc::Receiver<Vec<u8>>) -> Result<String, Error>;
}

/// Synthèse vocale.
#[async_trait]
pub trait TextToSpeech: Send + Sync {
    /// Décrit le service pour la page de débogage, sans clé : nom et valeur.
    fn details(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// Synthétise `text` ; abandonner le récepteur interrompt la synthèse.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable ou répond mal.
    async fn synthesize(
        &self,
        text: &str,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error>;
}

/// Détection du mot de réveil, toujours locale.
#[async_trait]
pub trait WakeWord: Send + Sync {
    /// Écoute jusqu'au mot de réveil ; `false` si le canal se ferme avant.
    ///
    /// # Errors
    ///
    /// Échoue si le service est injoignable ou répond mal.
    async fn detect(&self, audio: mpsc::Receiver<Vec<u8>>) -> Result<bool, Error>;
}

/// Service Wyoming, utilisable pour les trois usages vocaux.
#[derive(Debug, Clone)]
pub struct Wyoming {
    client: wyoming::Client,
    address: String,
    language: String,
    voice: Option<String>,
    wake_names: Vec<String>,
}

impl Wyoming {
    /// Prépare l'accès au service `hôte:port` pour la langue `language`.
    pub fn new(address: impl Into<String>, language: impl Into<String>) -> Self {
        let address = address.into();
        Self {
            client: wyoming::Client::new(address.as_str()),
            address,
            language: language.into(),
            voice: None,
            wake_names: Vec::new(),
        }
    }

    /// Choisit la voix de synthèse.
    #[must_use]
    pub fn voice(mut self, voice: Option<String>) -> Self {
        self.voice = voice;
        self
    }

    fn engine(&self) -> Vec<(&'static str, String)> {
        vec![
            (tr!("Moteur"), format!("Wyoming ({})", self.address)),
            (tr!("Langue"), self.language.clone()),
        ]
    }

    /// Limite les mots de réveil écoutés ; une liste vide les accepte tous.
    #[must_use]
    pub fn wake_names(mut self, names: Vec<String>) -> Self {
        self.wake_names = names;
        self
    }
}

#[async_trait]
impl SpeechToText for Wyoming {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.engine()
    }

    async fn transcribe(&self, audio: mpsc::Receiver<Vec<u8>>) -> Result<String, Error> {
        let transcript = self
            .client
            .transcribe(&self.language, audio, |_partial| {})
            .await?;
        Ok(transcript.text)
    }
}

#[async_trait]
impl TextToSpeech for Wyoming {
    fn details(&self) -> Vec<(&'static str, String)> {
        let mut details = self.engine();
        let voice = self.voice.clone();
        details.push((
            tr!("Voix"),
            voice.unwrap_or_else(|| tr!("par défaut").to_owned()),
        ));
        details
    }

    async fn synthesize(
        &self,
        text: &str,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let options = wyoming::SynthesizeOptions {
            voice: self.voice.clone(),
            language: Some(self.language.clone()),
        };
        Ok(self.client.synthesize(text, &options, audio).await?)
    }
}

#[async_trait]
impl WakeWord for Wyoming {
    async fn detect(&self, audio: mpsc::Receiver<Vec<u8>>) -> Result<bool, Error> {
        let names: Vec<&str> = self.wake_names.iter().map(String::as_str).collect();
        Ok(self.client.detect(&names, audio).await?.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_ne_montre_pas_les_paroles() {
        let call = ToolCall {
            id: "1".to_owned(),
            name: "outil".to_owned(),
            arguments: serde_json::json!({ "code": "secret-1234" }),
        };
        let message = Message::Assistant {
            text: "secret-1234".to_owned(),
            calls: vec![call.clone()],
            state: Some(serde_json::json!("secret-1234")),
        };
        assert!(!format!("{message:?}{call:?}").contains("1234"));
    }
}
