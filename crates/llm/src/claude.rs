use albertos_core::Error;
use albertos_core::attachment::{Attachment, Reads, Sort};
use albertos_core::config::Secret;
use albertos_core::provider::{
    Completion, LanguageModel, Message, OnText, ToolCall, ToolSpec, Usage,
};
use albertos_i18n::tr;
use anthropic::types::messages::{
    ContentBlock, ContentBlockParam, EffortLevel, MessageCreateParams, MessageParam, OutputConfig,
    StopReason, Tool, ToolInputSchema, ToolResultBlockParam, ToolUseBlockParam,
};
use anthropic::{ApiErrorKind, CallError, Client};
use async_trait::async_trait;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};

/// Plafond d'une réponse, réflexion comprise ; les réponses parlées sont courtes.
const MAX_TOKENS: i64 = 16_000;

/// API Messages de Claude, par le SDK officiel.
#[derive(Clone)]
pub struct Claude {
    client: Client,
    model: String,
}

impl std::fmt::Debug for Claude {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claude")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl Claude {
    /// Prépare l'accès au modèle `model` ; une adresse vide vise l'API d'Anthropic.
    ///
    /// # Errors
    ///
    /// Échoue si la clé ou l'adresse est inutilisable.
    pub fn new(url: &str, key: &Secret, model: &str) -> Result<Self, Error> {
        let mut builder = Client::builder().api_key(key.reveal());
        if !url.is_empty() {
            builder = builder.base_url(url);
        }
        let client = builder.build().map_err(|error| {
            Error::config(tr!("Accès à Claude mal configuré")).with_source(error)
        })?;
        Ok(Self {
            client,
            model: model.to_owned(),
        })
    }
}

#[async_trait]
impl LanguageModel for Claude {
    fn details(&self) -> Vec<(&'static str, String)> {
        vec![
            (tr!("Moteur"), tr!("Claude").to_owned()),
            (tr!("Modèle"), self.model.clone()),
        ]
    }

    async fn reads(&self) -> Reads {
        let info = match self.client.models().retrieve(&self.model).await {
            Ok(info) => serde_json::to_value(&info).unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("capacités du modèle inconnues"));
                return Reads::default();
            }
        };
        let has = |name: &str| info["capabilities"][name]["supported"] == true;
        Reads {
            image: has("image_input"),
            document: has("pdf_input"),
            sound: false,
        }
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        let mut params = MessageCreateParams::new(&self.model, encode(messages), MAX_TOKENS)
            // Des commandes courtes : répondre vite compte plus que réfléchir longtemps.
            .output_config(OutputConfig::new().effort(EffortLevel::Low));
        let system: Vec<&str> = messages
            .iter()
            .filter_map(|message| match message {
                Message::System(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if !system.is_empty() {
            params = params.system(system.join("\n\n"));
        }
        for spec in tools {
            let schema = ToolInputSchema::try_from(spec.parameters.clone()).map_err(|error| {
                Error::tool(tr!("schéma invalide pour l'outil {name}", name = spec.name))
                    .with_source(error)
            })?;
            params = params
                .add_tool(Tool::new(&spec.name, schema).description(spec.description.as_str()));
        }

        let stream = self.client.messages().create_stream(&params).accumulate();
        let mut stream = stream.await.map_err(refused)?;
        while let Some(event) = stream.try_next().await.map_err(interrupted)? {
            if let Some(text) = event.text_delta() {
                on_text(text);
            }
        }
        let mut reply = stream.final_message().await.map_err(interrupted)?;
        match &reply.stop_reason {
            Some(StopReason::EndTurn | StopReason::ToolUse) => {}
            Some(StopReason::Refusal) => {
                return Err(Error::provider(tr!(
                    "Claude a refusé de répondre à cette demande"
                )));
            }
            // Un appel d'outil peut alors être incomplet : n'en exécuter aucun.
            other => {
                return Err(Error::provider(tr!("Claude n'a pas terminé sa réponse"))
                    .with_source(format!("{other:?}")));
            }
        }
        // Les tokens relus ou mis en cache sont comptés à part.
        let counted = serde_json::to_value(&reply.usage).unwrap_or_default();
        let count = |name: &str| counted[name].as_u64().unwrap_or_default();
        let usage = Usage {
            input: count("input_tokens")
                + count("cache_read_input_tokens")
                + count("cache_creation_input_tokens"),
            output: count("output_tokens"),
        };
        // L'API refuse les blocs de texte vides dans une demande.
        reply
            .content
            .retain(|block| !matches!(block, ContentBlock::Text(text) if text.text.is_empty()));
        let text = reply.text();
        let calls: Vec<ToolCall> = reply
            .tool_uses()
            .map(|call| ToolCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.input.clone(),
            })
            .collect();
        // Les blocs de réflexion doivent accompagner les résultats des outils.
        let state = if calls.is_empty() {
            None
        } else {
            serde_json::to_value(MessageParam::from(reply)).ok()
        };
        Ok(Completion {
            text,
            calls,
            state,
            usage: Some(usage),
        })
    }
}

fn encode(messages: &[Message]) -> Vec<MessageParam> {
    let mut encoded = Vec::with_capacity(messages.len());
    let mut results: Vec<ContentBlockParam> = Vec::new();
    for message in messages {
        // Tous les résultats d'un tour vont dans un seul message.
        if !matches!(message, Message::Tool { .. }) && !results.is_empty() {
            encoded.push(MessageParam::user(std::mem::take(&mut results)));
        }
        match message {
            Message::System(_) => {}
            Message::User(text) => encoded.push(MessageParam::user(text.as_str())),
            Message::Files { files, note } => encoded.push(MessageParam::user(joined(files, note))),
            Message::Assistant { text, calls, state } => {
                encoded.push(restore(state.as_ref()).unwrap_or_else(|| assistant(text, calls)));
            }
            Message::Tool {
                id,
                content,
                failed,
            } => results.push(
                ToolResultBlockParam::new(id)
                    .content(content.as_str())
                    .is_error(*failed)
                    .into(),
            ),
        }
    }
    if !results.is_empty() {
        encoded.push(MessageParam::user(results));
    }
    encoded
}

/// Les pièces, puis ce qu'il faut en dire.
fn joined(files: &[Attachment], note: &str) -> Vec<ContentBlockParam> {
    let blocks = files.iter().filter_map(|file| {
        let kind = match file.sort {
            Sort::Image => "image",
            Sort::Document => "document",
            Sort::Text | Sort::Sound => return None,
        };
        let source = json!({
            "type": "base64",
            "media_type": file.mime(),
            "data": BASE64_STANDARD.encode(file.data.as_slice()),
        });
        serde_json::from_value(json!({ "type": kind, "source": source })).ok()
    });
    let mut blocks: Vec<ContentBlockParam> = blocks.collect();
    if !note.is_empty() {
        blocks.push(note.into());
    }
    blocks
}

fn restore(state: Option<&Value>) -> Option<MessageParam> {
    state.and_then(|state| MessageParam::try_from(state.clone()).ok())
}

fn assistant(text: &str, calls: &[ToolCall]) -> MessageParam {
    let mut blocks: Vec<ContentBlockParam> = Vec::new();
    if !text.is_empty() {
        blocks.push(text.into());
    }
    blocks.extend(calls.iter().map(|call| {
        ToolUseBlockParam::builder()
            .id(&call.id)
            .name(&call.name)
            .input(call.arguments.clone())
            .build()
            .into()
    }));
    MessageParam::assistant(blocks)
}

fn refused(error: CallError) -> Error {
    let message = match &error {
        CallError::Api(api) => match api.kind() {
            ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => {
                tr!("Claude refuse la clé d'API")
            }
            ApiErrorKind::NotFound => tr!("Modèle Claude introuvable"),
            ApiErrorKind::RateLimit | ApiErrorKind::Overloaded => {
                tr!("Claude limite les demandes, réessaie plus tard")
            }
            _ => tr!("Claude a refusé la demande"),
        },
        CallError::Timeout(_) => tr!("Claude met trop de temps à répondre"),
        _ => tr!("Claude est injoignable"),
    };
    Error::provider(message).with_source(error)
}

fn interrupted(error: anthropic::StreamError) -> Error {
    Error::provider(tr!("Claude a coupé la réponse")).with_source(error)
}
