//! Volumes de l'appareil, et l'outil qui les règle à la voix.

use std::fmt;
use std::sync::{Arc, OnceLock};

use albertos_i18n::tr;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::Error;
use crate::config::Audio;
use crate::people::Who;
use crate::provider::ToolSpec;
use crate::tool::{ToolOutput, ToolProvider};

/// Volume que l'on peut régler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Tout l'appareil.
    General,
    /// La voix de l'assistant.
    Voice,
    /// Les notifications et les sons brefs.
    Notices,
    /// La musique.
    Music,
}

/// Changement demandé, en pour cent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Ce volume précis.
    To(u8),
    /// Plus fort, ou moins fort.
    By(i8),
}

impl Audio {
    /// Volume de `target`, en pour cent.
    #[must_use]
    pub fn volume(&self, target: Target) -> u8 {
        match target {
            Target::General => self.output_volume,
            Target::Voice => self.voice_volume,
            Target::Notices => self.notice_volume,
            Target::Music => self.music_volume,
        }
    }

    /// Règle le volume de `target`, dans ses limites, et rend le résultat.
    pub fn set_volume(&mut self, target: Target, change: Change) -> u8 {
        let value = match change {
            Change::To(value) => value,
            Change::By(step) => self.volume(target).min(100).saturating_add_signed(step),
        };
        let quietest = if target == Target::General {
            Self::QUIETEST
        } else {
            0
        };
        let value = value.clamp(quietest, 100);
        *match target {
            Target::General => &mut self.output_volume,
            Target::Voice => &mut self.voice_volume,
            Target::Notices => &mut self.notice_volume,
            Target::Music => &mut self.music_volume,
        } = value;
        value
    }
}

type Setter = Box<dyn Fn(Target, Change) -> Result<u8, Error> + Send + Sync>;

/// Outil `set_volume`.
///
/// Les clones règlent le même appareil.
#[derive(Clone, Default)]
pub struct Volumes {
    set: Arc<OnceLock<Setter>>,
}

impl fmt::Debug for Volumes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Volumes")
            .field("connected", &self.set.get().is_some())
            .finish()
    }
}

const SET: &str = "set_volume";

impl Volumes {
    /// Donne le moyen de changer un volume et de l'enregistrer. Seul le premier compte.
    pub fn connect(
        &self,
        set: impl Fn(Target, Change) -> Result<u8, Error> + Send + Sync + 'static,
    ) {
        // Déjà relié : le premier reste, comme promis.
        drop(self.set.set(Box::new(set)));
    }
}

#[async_trait]
impl ToolProvider for Volumes {
    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        if self.set.get().is_none() {
            return Vec::new();
        }
        vec![ToolSpec {
            name: SET.to_owned(),
            description: tr!(
                "Règle le volume de cet appareil. Donne « level » pour un volume précis, ou \
                 « change » pour plus fort ou moins fort : 20 ou -20 si la personne ne dit pas \
                 de combien."
            )
            .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string", "enum": ["general", "voice", "notifications", "music"],
                        "description": tr!("general : tout l'appareil, si la personne ne précise pas. voice : ta voix seulement") },
                    "level": { "type": "integer", "minimum": 0, "maximum": 100 },
                    "change": { "type": "integer", "minimum": -100, "maximum": 100 }
                }
            }),
            acts: true,
        }]
    }

    /// Personne n'est là pour demander un autre volume.
    fn in_background(&self) -> bool {
        false
    }

    async fn call(&self, _: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        let set = match self.set.get() {
            Some(set) if name == SET => set,
            _ => return Err(Error::tool(tr!("outil inconnu : {name}", name))),
        };
        let target = match arguments["target"].as_str().unwrap_or("general") {
            "general" => Target::General,
            "voice" => Target::Voice,
            "notifications" => Target::Notices,
            "music" => Target::Music,
            other => return Err(Error::tool(tr!("volume inconnu : {other}", other))),
        };
        let level = set(target, change(arguments)?)?;
        let summary = match target {
            Target::General => tr!("Volume général : {level} %", level),
            Target::Voice => tr!("Volume de la voix : {level} %", level),
            Target::Notices => tr!("Volume des notifications : {level} %", level),
            Target::Music => tr!("Volume de la musique : {level} %", level),
        };
        Ok(ToolOutput {
            summary,
            ..ToolOutput::default()
        })
    }
}

fn change(arguments: &Value) -> Result<Change, Error> {
    // Un modèle remplit parfois les deux : le volume précis l'emporte.
    if let Some(level) = arguments["level"].as_i64() {
        let level = u8::try_from(level.clamp(0, 100)).unwrap_or(100);
        return Ok(Change::To(level));
    }
    match arguments["change"].as_i64() {
        Some(step) if step != 0 => {
            let step = i8::try_from(step.clamp(-100, 100)).unwrap_or(0);
            Ok(Change::By(step))
        }
        _ => Err(Error::tool(tr!("donne « level » ou « change »"))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[tokio::test]
    async fn regle_les_volumes_a_la_voix() {
        let volumes = Volumes::default();
        assert!(
            volumes.specs(&Who::Anyone).is_empty(),
            "rien à régler sans appareil"
        );
        let audio = Arc::new(Mutex::new(Audio::default()));
        volumes.connect({
            let audio = Arc::clone(&audio);
            move |target, change| Ok(audio.lock().unwrap().set_volume(target, change))
        });
        for (arguments, target, expected) in [
            (json!({ "level": 50 }), Target::General, 50),
            // Un minuteur doit toujours s'entendre.
            (json!({ "change": -100 }), Target::General, 20),
            (
                json!({ "target": "music", "change": -20 }),
                Target::Music,
                80,
            ),
            (
                json!({ "target": "music", "change": 60 }),
                Target::Music,
                100,
            ),
            (
                json!({ "target": "notifications", "level": 0 }),
                Target::Notices,
                0,
            ),
            (
                json!({ "target": "voice", "level": 300 }),
                Target::Voice,
                100,
            ),
        ] {
            let output = volumes.call(&Who::Anyone, SET, &arguments).await.unwrap();
            assert_eq!(audio.lock().unwrap().volume(target), expected);
            assert!(output.summary.contains(&expected.to_string()));
        }
        for wrong in [
            json!({}),
            json!({ "change": 0 }),
            json!({ "target": "four", "level": 1 }),
        ] {
            assert!(
                volumes
                    .call(&Who::Anyone, SET, &wrong)
                    .await
                    .unwrap_err()
                    .is_tool()
            );
        }
    }
}
