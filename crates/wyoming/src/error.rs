use std::backtrace::{Backtrace, BacktraceStatus};
use std::fmt;

use albertos_i18n::tr;

#[derive(Debug)]
pub(crate) enum ErrorKind {
    Io(std::io::Error),
    Json(serde_json::Error),
    Protocol(String),
    Service { text: String, code: Option<String> },
    Closed,
    Timeout(&'static str),
}

/// Échec d'un échange avec un service Wyoming.
#[derive(Debug)]
pub struct Error {
    kind: ErrorKind,
    backtrace: Backtrace,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            backtrace: Backtrace::capture(),
        }
    }

    pub(crate) fn protocol(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Protocol(message.into()))
    }

    /// Indique que le service n'a pas répondu à temps.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self.kind, ErrorKind::Timeout(_))
    }

    /// Indique que le service a fermé la connexion avant de répondre.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        matches!(self.kind, ErrorKind::Closed)
    }

    /// Indique que le service a répondu par un message `error`.
    #[must_use]
    pub fn is_service(&self) -> bool {
        matches!(self.kind, ErrorKind::Service { .. })
    }

    /// Code d'erreur fourni par le service, s'il y en a un.
    #[must_use]
    pub fn service_code(&self) -> Option<&str> {
        match &self.kind {
            ErrorKind::Service { code, .. } => code.as_deref(),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ErrorKind::Io(error) => write!(f, "{}", tr!("connexion Wyoming : {error}", error))?,
            ErrorKind::Json(error) => {
                write!(f, "{}", tr!("JSON Wyoming invalide : {error}", error))?;
            }
            ErrorKind::Protocol(message) => write!(
                f,
                "{}",
                tr!("message Wyoming invalide : {message}", message)
            )?,
            ErrorKind::Service { text, .. } => {
                write!(f, "{}", tr!("erreur du service : {text}", text))?;
            }
            ErrorKind::Closed => f.write_str(tr!("le service a fermé la connexion"))?,
            ErrorKind::Timeout(what) => write!(f, "{}", tr!("délai dépassé : {what}", what))?,
        }
        if self.backtrace.status() == BacktraceStatus::Captured {
            write!(f, "\n{}", self.backtrace)?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            ErrorKind::Io(error) => Some(error),
            ErrorKind::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::new(ErrorKind::Io(error))
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorKind::Json(error))
    }
}
