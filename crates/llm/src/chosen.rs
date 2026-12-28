use std::sync::Arc;

use albertos_core::Error;
use albertos_core::attachment::Reads;
use albertos_core::config::{Llm, LlmKind, is_local};
use albertos_core::provider::{Completion, LanguageModel, Message, OnText, ToolSpec};
use async_trait::async_trait;
use tokio::sync::OnceCell;

/// Un modèle tel que la personne l'a réglé : ce qu'il lit, et ce qu'on peut lui confier.
pub(crate) struct Chosen {
    model: Arc<dyn LanguageModel>,
    /// Choix fait à la main, qui l'emporte sur ce que dit le service.
    reads: Option<Reads>,
    /// Réponse du service, demandée une fois.
    told: OnceCell<Reads>,
    /// Service en ligne ; rien dans la maison.
    online: Option<String>,
    files: bool,
}

impl Chosen {
    pub(crate) fn new(model: Arc<dyn LanguageModel>, config: &Llm) -> Self {
        let address = match config.kind {
            LlmKind::Claude if config.url.is_empty() => "https://api.anthropic.com",
            _ => config.url.as_str(),
        };
        let online = (!is_local(address)).then(|| {
            let url = reqwest::Url::parse(address).ok();
            let host = url.as_ref().and_then(|url| url.host_str());
            host.unwrap_or(address).to_owned()
        });
        Self {
            model,
            reads: config.reads,
            told: OnceCell::new(),
            files: online.is_none() || config.files,
            online,
        }
    }
}

#[async_trait]
impl LanguageModel for Chosen {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.model.details()
    }

    async fn reads(&self) -> Reads {
        if let Some(reads) = self.reads {
            return reads;
        }
        if let Some(told) = self.told.get() {
            return *told;
        }
        let reads = self.model.reads().await;
        // Un service injoignable ne dit rien : on lui redemandera.
        if reads != Reads::default() {
            drop(self.told.set(reads));
        }
        reads
    }

    fn takes_files(&self) -> bool {
        self.files
    }

    fn online(&self) -> Option<String> {
        self.online.clone()
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        self.model.complete(messages, tools, on_text).await
    }
}
