//! Copie les messages du programme dans le journal, à côté de ceux des modules.

use std::fmt::{self, Write as _};
use std::sync::{Arc, OnceLock};

use albertos_core::journal::{Journal, Kind, Recorder};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Source de ces messages dans le journal.
const SOURCE: &str = "albertos";

/// Couche de `tracing`, muette tant que [`Logs::follow`] n'a pas été appelé.
#[derive(Debug, Clone, Default)]
pub struct Logs {
    recorder: Arc<OnceLock<Recorder>>,
}

impl Logs {
    /// Écrit désormais dans `journal`.
    pub fn follow(&self, journal: &Journal) {
        self.recorder.get_or_init(|| journal.recorder(SOURCE, []));
    }
}

#[derive(Default)]
struct Text {
    message: String,
    fields: String,
}

impl Visit for Text {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let written = if field.name() == "message" {
            write!(self.message, "{value:?}")
        } else {
            writeln!(self.fields, "{} = {value:?}", field.name())
        };
        debug_assert!(written.is_ok(), "écrire dans une chaîne n'échoue pas");
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.record_debug(field, &format_args!("{value}"));
    }
}

impl<S: Subscriber> Layer<S> for Logs {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let Some(recorder) = self.recorder.get() else {
            return;
        };
        let mut text = Text::default();
        event.record(&mut text);
        let level = *event.metadata().level();
        let detail = format!("{level} {}\n{}", event.metadata().target(), text.fields);
        recorder.record(
            Kind::Log,
            &text.message,
            detail.trim_end(),
            level <= Level::WARN,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn copie_les_messages_avec_leurs_champs() {
        let (logs, journal) = (Logs::default(), Journal::default());
        let subscriber = tracing_subscriber::registry().with(logs.clone());
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("trop tôt");
            logs.follow(&journal);
            tracing::warn!(port = 8080, "page indisponible");
        });
        let entries = journal.since(0);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].summary, "page indisponible");
        assert!(entries[0].detail.contains("port = 8080"));
        assert!(entries[0].failed);
    }
}
