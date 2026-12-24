//! Micro et haut-parleur par les outils ALSA `arecord` et `aplay`.
//!
//! Des programmes séparés évitent une dépendance à ALSA pour compiler, et se
//! coupent net : arrêter la voix revient à arrêter le programme. Sur un PC, ils
//! passent par `PipeWire`.

use std::process::Stdio;

use albertos_core::Error;
use albertos_core::config::Audio;
use albertos_core::voice::{Microphone, Speaker};
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use wyoming::AudioFormat;

/// Périphérique choisi par ALSA, ou par `PipeWire` sur un PC.
const DEFAULT: &str = "default";
/// 50 ms de micro : assez court pour une animation et une détection vives.
const CHUNK: usize = 1_600;
/// Blocs de micro en attente ; au-delà, `arecord` patiente.
const QUEUE: usize = 32;

/// Périphériques ALSA de l'appareil.
#[derive(Debug, Clone)]
pub struct Alsa {
    /// Choix de la configuration, relu à chaque ouverture.
    config: std::sync::Arc<std::sync::RwLock<Audio>>,
}

impl Alsa {
    /// Utilise les périphériques de `config`.
    #[must_use]
    pub fn new(config: Audio) -> Self {
        Self {
            config: std::sync::Arc::new(std::sync::RwLock::new(config)),
        }
    }

    /// Change de périphériques, dès la prochaine ouverture.
    pub fn set_config(&self, config: Audio) {
        *self
            .config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = config;
    }

    fn config(&self) -> Audio {
        self.config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Périphériques d'un programme ALSA : identifiant et nom lisible.
///
/// Le choix par défaut vient en premier. La liste est vide si le programme manque.
#[must_use]
pub fn devices(program: Direction) -> Vec<(String, String)> {
    let program = match program {
        Direction::Input => "arecord",
        Direction::Output => "aplay",
    };
    let output = std::process::Command::new(program).arg("-L").output();
    match output {
        Ok(output) => parse(&String::from_utf8_lossy(&output.stdout)),
        Err(error) => {
            tracing::warn!(program, %error, "liste des périphériques indisponible");
            Vec::new()
        }
    }
}

/// Sens d'un périphérique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Micro.
    Input,
    /// Haut-parleur.
    Output,
}

/// Un nom commence une ligne ; sa description suit, en retrait.
fn parse(list: &str) -> Vec<(String, String)> {
    let mut devices = vec![(DEFAULT.to_owned(), "Choix du système".to_owned())];
    let mut lines = list.lines().peekable();
    while let Some(name) = lines.next() {
        let about = lines.next_if(|line| line.starts_with(char::is_whitespace));
        while lines
            .next_if(|line| line.starts_with(char::is_whitespace))
            .is_some()
        {}
        // « plughw » convertit le son au besoin ; les autres noms mènent aux mêmes cartes.
        if name.starts_with("plughw:") {
            let label = about.map_or(name, str::trim).to_owned();
            devices.push((name.to_owned(), label));
        }
    }
    devices
}

fn arguments(device: &str, format: AudioFormat) -> Result<Vec<String>, Error> {
    let sample = match format.width {
        1 => "U8",
        2 => "S16_LE",
        3 => "S24_3LE",
        4 => "S32_LE",
        width => return Err(Error::provider(format!("Son de {width} octets non géré"))),
    };
    let device = if device.is_empty() { "default" } else { device };
    Ok([
        "-q",
        "-D",
        device,
        "-t",
        "raw",
        "-f",
        sample,
        "-r",
        &format.rate.to_string(),
        "-c",
        &format.channels.to_string(),
    ]
    .map(str::to_owned)
    .to_vec())
}

async fn complain(program: &str, child: &mut Child) {
    let mut detail = String::new();
    if let Some(stderr) = &mut child.stderr
        && let Err(error) = stderr.read_to_string(&mut detail).await
    {
        detail = error.to_string();
    }
    tracing::warn!(
        program,
        detail = detail.trim(),
        "périphérique audio en échec"
    );
}

impl Microphone for Alsa {
    fn open(&self) -> Result<mpsc::Receiver<Vec<u8>>, Error> {
        let mut child = Command::new("arecord")
            .args(arguments(&self.config().input, AudioFormat::MIC)?)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| Error::provider("Le micro est indisponible").with_source(error))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::provider("Le micro est indisponible"))?;
        let (sender, receiver) = mpsc::channel(QUEUE);
        tokio::spawn(async move {
            loop {
                let mut chunk = vec![0; CHUNK];
                tokio::select! {
                    read = stdout.read_exact(&mut chunk) => {
                        if read.is_err() {
                            complain("arecord", &mut child).await;
                            return;
                        }
                        if sender.send(chunk).await.is_err() {
                            return;
                        }
                    }
                    // Libère le micro dès que l'écoute est abandonnée.
                    () = sender.closed() => return,
                }
            }
        });
        Ok(receiver)
    }
}

#[async_trait]
impl Speaker for Alsa {
    async fn play(&self, mut audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>) -> Result<(), Error> {
        let Some((format, first)) = audio.recv().await else {
            return Ok(());
        };
        let failed = |error: std::io::Error| {
            Error::provider("Le haut-parleur est indisponible").with_source(error)
        };
        let mut child = Command::new("aplay")
            .args(arguments(&self.config().output, format)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(failed)?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::provider("Le haut-parleur est indisponible"))?;
        let mut next = Some(first);
        while let Some(chunk) = next {
            if stdin.write_all(&chunk).await.is_err() {
                break;
            }
            next = audio.recv().await.map(|(_, chunk)| chunk);
        }
        // Fermer l'entrée laisse `aplay` finir ce qu'il a reçu.
        drop(stdin);
        let status = child.wait().await.map_err(failed)?;
        if status.success() {
            Ok(())
        } else {
            complain("aplay", &mut child).await;
            Err(Error::provider("Le haut-parleur est indisponible"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liste_les_cartes_une_seule_fois() {
        let list = "null\n    Discard all samples\ndefault\n    Default\n\
            hw:CARD=PCH,DEV=0\n    HDA Intel PCH, ALC285 Analog\n    Direct\n\
            plughw:CARD=PCH,DEV=0\n    HDA Intel PCH, ALC285 Analog\n    Hardware\n\
            plughw:CARD=USB,DEV=0\nfront:CARD=PCH,DEV=0\n";
        let devices = parse(list);
        let names: Vec<&str> = devices.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["default", "plughw:CARD=PCH,DEV=0", "plughw:CARD=USB,DEV=0"]
        );
        assert_eq!(devices[1].1, "HDA Intel PCH, ALC285 Analog");
        assert_eq!(devices[2].1, "plughw:CARD=USB,DEV=0");
        assert_eq!(parse("").len(), 1);
    }
}
