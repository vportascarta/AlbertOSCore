//! Fournisseurs joints par HTTP, choisis dans la configuration.
//!
//! - [`OpenAi`] parle l'API « chat completions » commune à Ollama, OpenAI,
//!   OpenRouter et Gemini, ainsi que l'API audio d'OpenAI ;
//! - [`Claude`] parle l'API Messages avec le SDK officiel ;
//! - [`language_model`] et [`voice`] construisent les adaptateurs configurés.
//!
//! Ollama : cette API garde la taille de contexte réglée sur le serveur, donc
//! AlbertOS ne force pas le rechargement d'un modèle partagé avec d'autres clients.

mod chosen;
mod claude;
mod openai;
mod sse;

use std::sync::Arc;

use albertos_core::Error;
use albertos_core::config::{Config, Llm, LlmKind, Speech, SpeechKind};
use albertos_core::provider::{LanguageModel, SpeechToText, TextToSpeech, WakeWord, Wyoming};
use albertos_core::voice::Voice;

#[doc(inline)]
pub use claude::Claude;
#[doc(inline)]
pub use openai::OpenAi;

/// Construit l'adaptateur décrit par `config`.
///
/// # Errors
///
/// Échoue si l'adresse ou la clé est inutilisable.
pub fn language_model(config: &Llm) -> Result<Arc<dyn LanguageModel>, Error> {
    let model: Arc<dyn LanguageModel> = match config.kind {
        LlmKind::OpenAi => {
            Arc::new(OpenAi::new(&config.url, config.api_key.clone())?.model(&config.model))
        }
        LlmKind::Claude => Arc::new(Claude::new(&config.url, &config.api_key, &config.model)?),
    };
    Ok(Arc::new(chosen::Chosen::new(model, config)))
}

/// Construit les services vocaux ; une adresse vide désactive l'étape.
///
/// # Errors
///
/// Échoue si une adresse ou une clé est inutilisable.
pub fn voice(config: &Config) -> Result<Voice, Error> {
    let wyoming = |speech: &Speech| Wyoming::new(&speech.address, &config.language);
    let stt: Option<Arc<dyn SpeechToText>> = match (&config.stt.kind, &config.stt.address) {
        (_, address) if address.is_empty() => None,
        (SpeechKind::Wyoming, _) => Some(Arc::new(wyoming(&config.stt))),
        (SpeechKind::OpenAi, _) => Some(Arc::new(online(&config.stt, &config.language)?)),
    };
    let tts: Option<Arc<dyn TextToSpeech>> = match (&config.tts.kind, &config.tts.address) {
        (_, address) if address.is_empty() => None,
        (SpeechKind::Wyoming, _) => {
            let voice = Some(config.tts.voice.clone()).filter(|voice| !voice.is_empty());
            Some(Arc::new(wyoming(&config.tts).voice(voice)))
        }
        (SpeechKind::OpenAi, _) => Some(Arc::new(online(&config.tts, &config.language)?)),
    };
    let wake = &config.wake;
    let wake: Option<Arc<dyn WakeWord>> = if wake.address.is_empty() {
        None
    } else {
        let service = Wyoming::new(&wake.address, &config.language);
        Some(Arc::new(service.wake_names(wake.names.clone())))
    };
    Ok(Voice {
        stt,
        tts,
        wake,
        follow_up: config.follow_up,
        sounds: config.notify.sound,
        ring: false,
    })
}

fn online(speech: &Speech, language: &str) -> Result<OpenAi, Error> {
    Ok(OpenAi::new(&speech.address, speech.api_key.clone())?
        .model(&speech.model)
        .voice(&speech.voice)
        .language(language))
}
