//! Micro et haut-parleur par les outils ALSA `arecord` et `aplay`.
//!
//! Des programmes séparés évitent une dépendance à ALSA pour compiler, et se
//! coupent net : arrêter la voix revient à arrêter le programme. Sur un PC, ils
//! passent par `PipeWire`.

use std::process::Stdio;

use albertos_core::Error;
use albertos_core::config::Audio;
use albertos_core::voice::{Microphone, Speaker};
use albertos_i18n::tr;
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

/// Périphériques du noyau : identifiant ALSA et nom lisible.
///
/// `aplay -L` ne donne pas les mêmes noms partout ; `/proc/asound`, si. Le choix par
/// défaut vient en premier.
#[must_use]
pub fn devices(direction: Direction) -> Vec<(String, String)> {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    parse(&read("/proc/asound/pcm"), direction, |card| {
        let name = read(&format!("/proc/asound/card{card}/id"));
        name.trim().to_owned()
    })
}

/// Sens d'un périphérique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Micro.
    Input,
    /// Haut-parleur.
    Output,
}

/// Une ligne par périphérique : « 00-03: HDMI 0 : HDMI 0 : playback 1 ».
fn parse(
    list: &str,
    direction: Direction,
    card_name: impl Fn(u32) -> String,
) -> Vec<(String, String)> {
    let wanted = match direction {
        Direction::Input => "capture",
        Direction::Output => "playback",
    };
    let mut devices = vec![(DEFAULT.to_owned(), tr!("Choix du système").to_owned())];
    devices.extend(list.lines().filter_map(|line| {
        let (place, about) = line.split_once(':')?;
        let (card, device) = place.split_once('-')?;
        let (card, device): (u32, u32) = (card.parse().ok()?, device.trim().parse().ok()?);
        let mut parts = about.split(" : ").map(str::trim);
        let label = parts.next()?.to_owned();
        if !parts.any(|part| part.starts_with(wanted)) {
            return None;
        }
        // Le nom de la carte ne change pas quand on en branche une autre ; son rang, si.
        let name = card_name(card);
        let label = if label.contains(&name) {
            label
        } else {
            format!("{label} ({name})")
        };
        // « plughw » convertit le son au besoin.
        Some((format!("plughw:CARD={name},DEV={device}"), label))
    }));
    devices
}

fn arguments(device: &str, format: AudioFormat) -> Result<Vec<String>, Error> {
    let sample = match format.width {
        1 => "U8",
        2 => "S16_LE",
        3 => "S24_3LE",
        4 => "S32_LE",
        width => {
            return Err(Error::provider(tr!(
                "Son de {width} octets non géré",
                width
            )));
        }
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
        "{}",
        tr!("périphérique audio en échec")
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
            .map_err(|error| {
                Error::provider(tr!("Le micro est indisponible")).with_source(error)
            })?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::provider(tr!("Le micro est indisponible")))?;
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
            Error::provider(tr!("Le haut-parleur est indisponible")).with_source(error)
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
            .ok_or_else(|| Error::provider(tr!("Le haut-parleur est indisponible")))?;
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
            Err(Error::provider(tr!("Le haut-parleur est indisponible")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liste_les_cartes_du_noyau() {
        let list = "00-00: ALC285 Analog : ALC285 Analog : playback 1 : capture 1\n\
            00-03: HDMI 0 : HDMI 0 : playback 1\n\
            01-00: USB Audio : USB Audio : capture 1\nabîmé\n";
        let name = |card| if card == 0 { "PCH" } else { "Table" }.to_owned();
        let ids = |direction| -> Vec<String> {
            let found = parse(list, direction, name);
            found.into_iter().map(|(id, _)| id).collect()
        };
        assert_eq!(
            ids(Direction::Output),
            ["default", "plughw:CARD=PCH,DEV=0", "plughw:CARD=PCH,DEV=3"]
        );
        let inputs = parse(list, Direction::Input, name);
        assert_eq!(inputs[2].0, "plughw:CARD=Table,DEV=0");
        assert_eq!(inputs[2].1, "USB Audio (Table)");
        assert_eq!(parse("", Direction::Input, name).len(), 1);
    }
}
