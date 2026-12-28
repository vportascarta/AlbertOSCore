use std::time::Duration;

use albertos_core::Error;
use albertos_core::attachment::{Attachment, Reads, Sort};
use albertos_core::config::{Secret, is_local};
use albertos_core::provider::{
    Completion, LanguageModel, Message, OnText, SpeechToText, TextToSpeech, ToolCall, ToolSpec,
    Usage,
};
use albertos_core::voice::wav;
use albertos_i18n::tr;
use async_trait::async_trait;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, RequestBuilder, Response};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::timeout;
use wyoming::AudioFormat;

use crate::sse::Decoder;

/// Attente d'une connexion : au-delà, le serveur est éteint ou injoignable.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Attente de la fiche d'un modèle.
const CARD_TIMEOUT: Duration = Duration::from_secs(8);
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

/// Ce que Gemini accepte à la place d'une signature qu'il n'a pas donnée, par exemple quand
/// il prend le relais d'un autre modèle : <https://ai.google.dev/gemini-api/docs/thought-signatures>.
const NO_SIGNATURE: &str = "skip_thought_signature_validator";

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

    /// Vrai pour Gemini, qui exige la signature de ses appels d'outils.
    fn is_google(&self) -> bool {
        let url = reqwest::Url::parse(&self.base).ok();
        url.as_ref()
            .and_then(reqwest::Url::host_str)
            .is_some_and(|host| host.ends_with(".googleapis.com"))
    }

    fn post(&self, path: &str) -> RequestBuilder {
        self.signed(self.http.post(format!("{}/{path}", self.base)))
    }

    /// Ce que le modèle lit, d'après la fiche d'Ollama ou la liste d'OpenRouter ; les autres
    /// services ne le disent pas.
    async fn told(&self) -> Result<Reads, Error> {
        let unreadable =
            |error| Error::provider(tr!("Réponse illisible du service")).with_source(error);
        if self.base.starts_with("https://openrouter.ai/") {
            let list = self.signed(self.http.get(format!("{}/models", self.base)));
            let list: Value = send(list).await?.json().await.map_err(unreadable)?;
            let known = list["data"].as_array().into_iter().flatten();
            let mut known = known.filter(|model| model["id"] == self.model.as_str());
            let inputs = known
                .next()
                .map(|model| model["architecture"]["input_modalities"].clone());
            return Ok(announced(
                &inputs.unwrap_or_default(),
                ["image", "file", "audio"],
            ));
        }
        // Seul Ollama a cette adresse ; ailleurs, elle ne ferait que déranger le service.
        let Some(root) = self
            .base
            .strip_suffix("/v1")
            .filter(|_| is_local(&self.base))
        else {
            return Ok(Reads::default());
        };
        let card = self.signed(self.http.post(format!("{root}/api/show")));
        let card = send(card.json(&json!({ "model": self.model }))).await?;
        let card: Value = card.json().await.map_err(unreadable)?;
        Ok(announced(&card["capabilities"], ["vision", "", "audio"]))
    }

    fn signed(&self, request: RequestBuilder) -> RequestBuilder {
        if self.key.is_empty() {
            request
        } else {
            request.bearer_auth(self.key.reveal())
        }
    }
}

/// Capacités trouvées dans `list`, sous les noms de l'image, du document et du son.
fn announced(list: &Value, [image, document, sound]: [&str; 3]) -> Reads {
    let has = |name: &str| {
        let list = list.as_array().into_iter().flatten();
        !name.is_empty() && list.clone().any(|item| item == name)
    };
    Reads {
        image: has(image),
        document: has(document),
        sound: has(sound),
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

    async fn reads(&self) -> Reads {
        match timeout(CARD_TIMEOUT, self.told()).await {
            Ok(Ok(reads)) => reads,
            Ok(Err(error)) => {
                tracing::warn!(%error, "{}", tr!("capacités du modèle inconnues"));
                Reads::default()
            }
            Err(_elapsed) => Reads::default(),
        }
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        let mut body = json!({
            "model": self.model,
            "messages": encode_all(messages, self.is_google()),
            "stream": true,
            "stream_options": { "include_usage": true },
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
        let mut response = match send(self.post("chat/completions").json(&body)).await {
            // Un service plus strict ne connaît pas cette option : on se passe du compte.
            Err(error) if error.to_string().contains("stream_options") => {
                if let Some(fields) = body.as_object_mut() {
                    fields.remove("stream_options");
                }
                send(self.post("chat/completions").json(&body)).await?
            }
            sent => sent?,
        };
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

/// Traduit la conversation. Avec `signed`, un appel d'outil de la demande en cours qui n'a pas
/// de signature reçoit celle que Gemini accepte à sa place : sans elle, il refuse tout.
fn encode_all(messages: &[Message], signed: bool) -> Vec<Value> {
    let asked = messages
        .iter()
        .rposition(|message| matches!(message, Message::User(_)));
    let mut encoded: Vec<Value> = messages.iter().map(encode).collect();
    if signed {
        for message in encoded.iter_mut().skip(asked.unwrap_or_default()) {
            // Des appels faits ensemble, seul le premier est signé.
            if let Some(call) = message.pointer_mut("/tool_calls/0")
                && call
                    .pointer("/extra_content/google/thought_signature")
                    .is_none()
            {
                call["extra_content"] = json!({ "google": { "thought_signature": NO_SIGNATURE } });
            }
        }
    }
    // Certains modèles refusent deux messages de suite de la personne : les pièces et la
    // demande n'en font qu'un.
    for place in (1..messages.len()).rev() {
        if matches!(messages[place], Message::User(_))
            && matches!(messages[place - 1], Message::Files { .. })
        {
            let asked = encoded.remove(place)["content"].take();
            let files = &mut encoded[place - 1]["content"];
            if let Some(parts) = files.as_array_mut() {
                parts.push(json!({ "type": "text", "text": asked }));
            } else {
                let whole = format!(
                    "{}\n\n{}",
                    files.as_str().unwrap_or_default(),
                    asked.as_str().unwrap_or_default()
                );
                *files = json!(whole.trim_start());
            }
        }
    }
    encoded
}

/// Les pièces, puis ce qu'il faut en dire. Sans pièce, un simple texte : des serveurs ne
/// connaissent que lui.
fn joined(files: &[Attachment], note: &str) -> Value {
    if files.is_empty() {
        return json!(note);
    }
    let mut parts: Vec<Value> = files
        .iter()
        .map(|file| {
            let data = BASE64_STANDARD.encode(file.data.as_slice());
            let url = format!("data:{};base64,{data}", file.mime());
            match file.sort {
                Sort::Image => json!({ "type": "image_url", "image_url": { "url": url } }),
                Sort::Sound => json!({
                    "type": "input_audio",
                    "input_audio": { "data": data, "format": "wav" },
                }),
                Sort::Document | Sort::Text => json!({
                    "type": "file",
                    "file": { "filename": file.name, "file_data": url },
                }),
            }
        })
        .collect();
    if !note.is_empty() {
        parts.push(json!({ "type": "text", "text": note }));
    }
    parts.into()
}

fn encode(message: &Message) -> Value {
    match message {
        Message::System(text) => json!({ "role": "system", "content": text }),
        Message::User(text) => json!({ "role": "user", "content": text }),
        Message::Files { files, note } => {
            json!({ "role": "user", "content": joined(files, note) })
        }
        Message::Assistant { text, calls, state } => {
            let mut value = json!({ "role": "assistant", "content": text });
            if !calls.is_empty() {
                value["tool_calls"] = calls
                    .iter()
                    .map(|call| {
                        let mut value = json!({ "id": call.id, "type": "function", "function": {
                            "name": call.name,
                            "arguments": call.arguments.to_string(),
                        }});
                        let extra = state
                            .as_ref()
                            .and_then(|state| state["extra"].get(&call.id));
                        if let Some(extra) = extra {
                            value["extra_content"] = extra.clone();
                        }
                        value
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
    /// Donnée du service à lui rendre avec l'appel, comme la signature de Gemini.
    extra: Value,
}

#[derive(Debug, Default)]
struct Partial {
    text: String,
    calls: Vec<PartialCall>,
    finished: bool,
    usage: Option<Usage>,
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
        // Donné une fois à la fin, ou à chaque morceau en augmentant : le dernier compte.
        let count = |name: &str| event["usage"][name].as_u64();
        if let Some(input) = count("prompt_tokens") {
            // La réflexion de Gemini n'est que dans le total.
            let output = count("completion_tokens").unwrap_or_default();
            let whole = count("total_tokens").unwrap_or_default();
            self.usage = Some(Usage {
                input,
                output: output.max(whole.saturating_sub(input)),
            });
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
        if delta["extra_content"].is_object() {
            call.extra = delta["extra_content"].clone();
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
        let mut extras = serde_json::Map::new();
        let calls = self.calls.into_iter().enumerate().map(|(position, call)| {
            let arguments = if call.arguments.trim().is_empty() {
                json!({})
            } else {
                // Illisible, il reste un texte : le core le signale au modèle.
                serde_json::from_str(&call.arguments).unwrap_or(Value::String(call.arguments))
            };
            let id = if call.id.is_empty() {
                format!("appel-{position}")
            } else {
                call.id
            };
            if !call.extra.is_null() {
                extras.insert(id.clone(), call.extra);
            }
            ToolCall {
                id,
                name: call.name,
                arguments,
            }
        });
        let calls = calls.collect();
        Completion {
            calls,
            text: self.text,
            state: (!extras.is_empty()).then(|| json!({ "extra": extras })),
            usage: self.usage,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Quand Gemini prend le relais d'un autre modèle, les appels de celui-ci n'ont pas de
    /// signature : ceux de la demande en cours reçoivent celle qu'il accepte à la place.
    #[test]
    fn signe_les_appels_venus_d_ailleurs() {
        let call = |id: &str| ToolCall {
            id: id.to_owned(),
            name: "meteo".to_owned(),
            arguments: json!({}),
        };
        let asked = |ids: &[&str], state| Message::Assistant {
            text: String::new(),
            calls: ids.iter().map(|id| call(id)).collect(),
            state,
        };
        let google = |mark: &str| json!({ "google": { "thought_signature": mark } });
        let messages = [
            Message::User("Hier ?".to_owned()),
            asked(&["vieux"], None),
            Message::User("Et demain ?".to_owned()),
            asked(&["a", "b"], Some(json!({ "role": "assistant" }))),
            asked(&["c"], Some(json!({ "extra": { "c": google("scellé") } }))),
        ];
        let sent = encode_all(&messages, true);
        let extra = |message: usize, call: usize| {
            sent[message]["tool_calls"][call]
                .get("extra_content")
                .cloned()
        };
        assert_eq!(
            extra(1, 0),
            None,
            "les demandes passées ne sont pas vérifiées"
        );
        assert_eq!(extra(3, 0), Some(google(NO_SIGNATURE)));
        assert_eq!(extra(3, 1), None);
        assert_eq!(extra(4, 0), Some(google("scellé")));
        let others = encode_all(&messages[..4], false);
        assert!(others[3]["tool_calls"][0].get("extra_content").is_none());

        let google_url = "https://generativelanguage.googleapis.com/v1beta/openai";
        let is_google = |url| OpenAi::new(url, Secret::default()).unwrap().is_google();
        assert!(is_google(google_url) && !is_google("https://api.openai.com/v1"));
    }
}
