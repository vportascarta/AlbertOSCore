use std::backtrace::{Backtrace, BacktraceStatus};
use std::fmt;

use albertos_i18n::tr;

type Source = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Provider,
    Tool,
    Config,
}

/// Échec d'un fournisseur, d'un outil ou de la configuration.
#[derive(Debug)]
pub struct Error {
    kind: Kind,
    message: String,
    source: Option<Source>,
    backtrace: Backtrace,
}

impl Error {
    fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            source: None,
            backtrace: Backtrace::capture(),
        }
    }

    /// Échec d'un LLM ou d'un service vocal.
    pub fn provider(message: impl Into<String>) -> Self {
        Self::new(Kind::Provider, message)
    }

    /// Échec d'un outil ; le message est transmis au LLM.
    pub fn tool(message: impl Into<String>) -> Self {
        Self::new(Kind::Tool, message)
    }

    /// Configuration illisible, invalide ou impossible à enregistrer.
    pub fn config(message: impl Into<String>) -> Self {
        Self::new(Kind::Config, message)
    }

    /// Attache la cause d'origine.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<Source>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Indique un échec de fournisseur : un repli peut réussir.
    #[must_use]
    pub fn is_provider(&self) -> bool {
        self.kind == Kind::Provider
    }

    /// Indique un échec d'outil.
    #[must_use]
    pub fn is_tool(&self) -> bool {
        self.kind == Kind::Tool
    }

    /// Indique un problème de configuration.
    #[must_use]
    pub fn is_config(&self) -> bool {
        self.kind == Kind::Config
    }

    /// Phrase courte, sans cause ni trace, à montrer à l'utilisateur.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(source) = &self.source {
            write!(f, "{}", tr!(" : {source}", source))?;
        }
        if self.backtrace.status() == BacktraceStatus::Captured {
            write!(f, "\n{}", self.backtrace)?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_deref().map(|source| source as _)
    }
}

impl From<wyoming::Error> for Error {
    fn from(error: wyoming::Error) -> Self {
        Self::provider(tr!("Le service vocal ne répond pas correctement")).with_source(error)
    }
}
