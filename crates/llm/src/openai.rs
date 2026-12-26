use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::Secret;
use albertos_core::provider::{
    Completion, LanguageModel, Message, OnText, SpeechToText, TextToSpeech, ToolCall, ToolSpec,
};
use albertos_core::voice::wav;
use albertos_i18n::tr;
use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, RequestBuilder, Response};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wyoming::AudioFormat;

use crate::sse::Decoder;

/// Attente d'une connexion : au-delà, le serveur est éteint ou injoignable.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Attente entre deux morceaux : couvre le chargement d'un gros modèle par Ollama.
const READ_TIMEOUT: Duration = Duration::from_mins(2);
/// Début d'un message d'erreur du service gardé dans le journal.
const MAX_ERROR: usize = 500;
/// Le format `pcm` de l'API audio est fixé à 24 kHz, 16 bits, mono.
const SPEECH_FORMAT: AudioFormat = AudioFormat {
    rate: 24_000,
    width: 2,
    channels: 1,
};

/// Service compatible avec l'API d'OpenAI, pour le texte et la voix.
#[derive(Debug, Clone)]
pub struct OpenAi {
    http: Client,
    base: String,
    key: Secret,
    model: String,
    voice: String,
    language: String,
}

impl OpenAi {
    /// Prépare l'accès à l'API dont l'adresse de base est `url`, par exemple
    /// `http://localhost:11434/v1`. Une clé vide n'est pas envoyée.
    ///
    /// # Errors
    ///
    /// Échoue si l'adresse est invalide ou si TLS ne peut pas démarrer.
    pub fn new(url: &str, key: Secret) -> Result<Self, Error> {
        reqwest::Url::parse(url).map_err(|error| {
            Error::config(tr!("Adresse du service invalide")).with_source(error)
        })?;
        let http = Client::builder()
            .user_agent(albertos_core::USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(|error| Error::config(tr!("Client HTTP indisponible")).with_source(error))?;
        Ok(Self {
            http,
            base: url.trim_end_matches('/').to_owned(),
            key,
            model: String::new(),
            voice: String::new(),
            language: String::new(),
        })
    }

    /// Choisit le modèle.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// Choisit la voix de synthèse.
    #[must_use]
    pub fn voice(mut self, voice: impl Into<String>) -> Self {
        self.voice = voice.into();
        self
    }

    /// Indique la langue parlée, pour la transcription.
    #[must_use]
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = language.into();
        self
    }

    /// Hôte et modèle, sans la clé ni le reste de l'adresse.
    fn engine(&self) -> Vec<(&'static str, String)> {
        let host = reqwest::Url::parse(&self.base).ok().and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(
                url.port()
                    .map_or(host.clone(), |port| format!("{host}:{port}")),
            )
        });
        vec![
            (
                tr!("Moteur"),
                tr!(
                    "compatible OpenAI ({host})",
                    host = host.unwrap_or_default()
                ),
            ),
            (tr!("Modèle"), self.model.clone()),
        ]
    }

    fn post(&self, path: &str) -> RequestBuilder {
        let request = self.http.post(format!("{}/{path}", self.base));
        if self.key.is_empty() {
            request
        } else {
            request.bearer_auth(self.key.reveal())
        }
    }
}

async fn send(request: RequestBuilder) -> Result<Response, Error> {
    let response = request.send().await.map_err(network)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let detail: String = response
        .text()
        .await
        .unwrap_or_default()
        .chars()
        .take(MAX_ERROR)
        .collect();
    let message = match status.as_u16() {
        401 | 403 => tr!("Le service refuse la clé d'API"),
        404 => tr!("Modèle ou adresse introuvable sur le service"),
        429 => tr!("Le service limite les demandes, réessaie plus tard"),
        _ => tr!("Le service a refusé la demande"),
    };
    Err(Error::provider(message).with_source(tr!("HTTP {status} : {detail}", status, detail)))
}

fn network(error: reqwest::Error) -> Error {
    let message = if error.is_timeout() {
        tr!("Le service met trop de temps à répondre")
    } else {
        tr!("Le service est injoignable")
    };
    Error::provider(message).with_source(error)
}

#[async_trait]
impl LanguageModel for OpenAi {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.engine()
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        let mut body = json!({
            "model": self.model,
            "messages": messages.iter().map(encode).collect::<Vec<_>>(),
            "stream": true,
        });
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|tool| {
                    json!({ "type": "function", "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    }})
                })
                .collect();
        }
        let mut response = send(self.post("chat/completions").json(&body)).await?;
        let mut decoder = Decoder::default();
        let mut reply = Partial::default();
        while let Some(bytes) = response.chunk().await.map_err(network)? {
            for data in decoder.push(&bytes)? {
                if data == "[DONE]" {
                    return Ok(reply.finish());
                }
                reply.push(&data, on_text)?;
            }
        }
        // Certains serveurs ferment sans `[DONE]` ; `finish_reason` suffit alors.
        if reply.finished {
            Ok(reply.finish())
        } else {
            Err(Error::provider(tr!("Le service a coupé la réponse")))
        }
    }
}

fn encode(message: &Message) -> Value {
    match message {
        Message::System(text) => json!({ "role": "system", "content": text }),
        Message::User(text) => json!({ "role": "user", "content": text }),
        Message::Assistant { text, calls, .. } => {
            let mut value = json!({ "role": "assistant", "content": text });
            if !calls.is_empty() {
                value["tool_calls"] = calls
                    .iter()
                    .map(|call| {
                        json!({ "id": call.id, "type": "function", "function": {
                            "name": call.name,
                            "arguments": call.arguments.to_string(),
                        }})
                    })
                    .collect();
            }
            value
        }
        Message::Tool {
            id,
            content,
            failed,
        } => {
            // Cette API n'a pas de champ d'échec : le texte doit le dire.
            let content = if *failed {
                tr!("ÉCHEC : {content}", content)
            } else {
                content.clone()
            };
            json!({ "role": "tool", "tool_call_id": id, "content": content })
        }
    }
}

#[derive(Debug, Default)]
struct PartialCall {
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

#[derive(Debug, Default)]
struct Partial {
    text: String,
    calls: Vec<PartialCall>,
    finished: bool,
}

impl Partial {
    fn push(&mut self, data: &str, on_text: &mut OnText<'_>) -> Result<(), Error> {
        let event: Value = serde_json::from_str(data).map_err(|error| {
            Error::provider(tr!("Réponse illisible du service")).with_source(error)
        })?;
        if !event["error"].is_null() {
            return Err(Error::provider(tr!("Le service a interrompu la réponse"))
                .with_source(event["error"].to_string()));
        }
        let choice = &event["choices"][0];
        self.finished |= choice["finish_reason"].is_string();
        if let Some(text) = choice["delta"]["content"].as_str()
            && !text.is_empty()
        {
            self.text.push_str(text);
            on_text(text);
        }
        for delta in choice["delta"]["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.push_call(delta);
        }
        Ok(())
    }

    fn push_call(&mut self, delta: &Value) {
        let index = delta["index"].as_u64().unwrap_or_default();
        let id = delta["id"].as_str().unwrap_or_default();
        // Des serveurs donnent le même index à plusieurs appels : l'identifiant tranche.
        let position = self.calls.iter().rposition(|call| {
            call.index == index && (id.is_empty() || call.id.is_empty() || call.id == id)
        });
        let position = position.unwrap_or_else(|| {
            self.calls.push(PartialCall {
                index,
                ..PartialCall::default()
            });
            self.calls.len() - 1
        });
        let call = &mut self.calls[position];
        if call.id.is_empty() {
            id.clone_into(&mut call.id);
        }
        let function = &delta["function"];
        if call.name.is_empty() {
            call.name
                .push_str(function["name"].as_str().unwrap_or_default());
        }
        match &function["arguments"] {
            Value::String(part) => call.arguments.push_str(part),
            Value::Object(whole) => call.arguments = Value::Object(whole.clone()).to_string(),
            _ => {}
        }
    }

    fn finish(self) -> Completion {
        let calls = self.calls.into_iter().enumerate().map(|(position, call)| {
            let arguments = if call.arguments.trim().is_empty() {
                json!({})
            } else {
                // Illisible, il reste un texte : le core le signale au modèle.
                serde_json::from_str(&call.arguments).unwrap_or(Value::String(call.arguments))
            };
            ToolCall {
                id: if call.id.is_empty() {
                    format!("appel-{position}")
                } else {
                    call.id
                },
                name: call.name,
                arguments,
            }
        });
        Completion {
            calls: calls.collect(),
            text: self.text,
            state: None,
        }
    }
}

#[async_trait]
impl SpeechToText for OpenAi {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.engine()
    }

    async fn transcribe(&self, mut audio: mpsc::Receiver<Vec<u8>>) -> Result<String, Error> {
        let mut samples = Vec::new();
        while let Some(chunk) = audio.recv().await {
            samples.extend_from_slice(&chunk);
        }
        let file = Part::bytes(wav(&samples, AudioFormat::MIC)?)
            .file_name("demande.wav")
            .mime_str("audio/wav")
            .map_err(network)?;
        let mut form = Form::new()
            .part("file", file)
            .text("model", self.model.clone())
            .text("response_format", "json");
        if !self.language.is_empty() {
            form = form.text("language", self.language.clone());
        }
        let reply: Value = send(self.post("audio/transcriptions").multipart(form))
            .await?
            .json()
            .await
            .map_err(network)?;
        reply["text"]
            .as_str()
            .map(|text| text.trim().to_owned())
            .ok_or_else(|| Error::provider(tr!("Transcription illisible")))
    }
}

#[async_trait]
impl TextToSpeech for OpenAi {
    fn details(&self) -> Vec<(&'static str, String)> {
        let mut details = self.engine();
        details.push((tr!("Voix"), self.voice.clone()));
        details
    }

    async fn synthesize(
        &self,
        text: &str,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let body = json!({
            "model": self.model,
            "voice": self.voice,
            "input": text,
            "response_format": "pcm",
        });
        let mut response = send(self.post("audio/speech").json(&body)).await?;
        let mut pending = Vec::new();
        while let Some(bytes) = response.chunk().await.map_err(network)? {
            pending.extend_from_slice(&bytes);
            // Le réseau peut couper un échantillon en deux : garde l'octet orphelin.
            let whole = pending.len() - pending.len() % 2;
            let rest = pending.split_off(whole);
            let chunk = std::mem::replace(&mut pending, rest);
            if !chunk.is_empty() && audio.send((SPEECH_FORMAT, chunk)).await.is_err() {
                return Ok(());
            }
        }
        Ok(())
    }
}
