//! Micro et haut-parleur par les outils ALSA `arecord` et `aplay`.
//!
//! Des programmes séparés évitent une dépendance à ALSA pour compiler, et se
//! coupent net : arrêter la voix revient à arrêter le programme. Sur un PC, ils
//! passent par `PipeWire`.

use std::process::Stdio;

use albertos_admin::device::Mode;
use albertos_core::Error;
use albertos_core::config::Audio;
use albertos_core::voice::{Microphone, Speaker};
use albertos_i18n::tr;
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use wyoming::AudioFormat;

use crate::system;

/// Périphérique choisi par ALSA, ou par `PipeWire` sur un PC.
const DEFAULT: &str = "default";
/// 50 ms de micro : assez court pour une animation et une détection vives.
const CHUNK: usize = 1_600;
/// Blocs de micro en attente ; au-delà, `arecord` patiente.
const QUEUE: usize = 32;

/// Carte des PC Intel dont le micro passe par la puce audio du processeur.
const SOF_CARD: &str = "sofhdadsp";
/// Même carte avec le pilote des versions d'avant la 0.4.0, qui ignorait ce micro.
const OLD_CARD: &str = "PCH";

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
        open_mixers();
        Self {
            config: std::sync::Arc::new(std::sync::RwLock::new(config)),
        }
    }

    /// Change de périphériques, dès la prochaine ouverture.
    pub fn set_config(&self, config: Audio) {
        let mut current = self
            .config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let moved = (&current.input, &current.output) != (&config.input, &config.output);
        *current = config;
        drop(current);
        if moved {
            open_mixers();
        }
    }

    fn config(&self) -> Audio {
        self.config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Ouvre les réglages propres aux cartes son, que le noyau laisse souvent muets : le
/// volume choisi, lui, s'applique au son. Sur un PC, le système s'en occupe.
fn open_mixers() {
    if system::mode() != Mode::Os {
        return;
    }
    std::thread::spawn(|| {
        let cards = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
        for card in cards.lines().filter_map(card_rank) {
            for (control, value) in [
                ("Master", ["100%", "unmute"]),
                ("Speaker", ["100%", "unmute"]),
                ("Headphone", ["100%", "unmute"]),
                ("PCM", ["100%", "unmute"]),
                ("Capture", ["0dB", "cap"]),
                ("Dmic0", ["0dB", "cap"]),
            ] {
                // Aucune carte n'a tous ces réglages : un refus est normal.
                drop(
                    std::process::Command::new("amixer")
                        .args(["-q", "-c", card, "sset", control])
                        .args(value)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status(),
                );
            }
        }
    });
}

/// Rang de la carte dans une ligne comme « 0 [PCH ]: HDA-Intel - HDA Intel PCH ».
fn card_rank(line: &str) -> Option<&str> {
    let (rank, _) = line.split_once('[')?;
    let rank = rank.trim();
    rank.parse::<u32>().is_ok().then_some(rank)
}

/// Périphérique `chosen` sous son nom actuel, parmi ceux de `known`.
///
/// Le pilote qui ouvre les micros intégrés change le nom de la carte et le rang de ses
/// sorties HDMI : sans cela, un haut-parleur déjà choisi serait perdu.
#[must_use]
pub fn renamed(chosen: &str, known: &[(String, String)]) -> String {
    let is_known = |id: &str| known.iter().any(|(found, _)| found == id);
    let device = chosen.strip_prefix(&format!("plughw:CARD={OLD_CARD},DEV="));
    let device = match device {
        Some(device) if !is_known(chosen) => match device {
            "7" => "4",
            "8" => "5",
            device => device,
        },
        _ => return chosen.to_owned(),
    };
    let current = format!("plughw:CARD={SOF_CARD},DEV={device}");
    if is_known(&current) {
        current
    } else {
        chosen.to_owned()
    }
}

/// Micro intégré relié à la puce Intel. Le choix d'ALSA serait la prise casque, muette
/// si rien n'y est branché.
fn built_in(known: &[(String, String)]) -> Option<&str> {
    let found = known.iter().find(|(_, label)| label.starts_with("DMIC"));
    found.map(|(id, _)| id.as_str())
}

/// Périphérique à ouvrir pour le choix `chosen`.
fn target(chosen: &str, direction: Direction) -> String {
    if system::mode() != Mode::Os {
        return chosen.to_owned();
    }
    let known = devices(direction);
    let is_default = chosen.is_empty() || chosen == DEFAULT;
    match built_in(&known) {
        Some(id) if is_default && direction == Direction::Input => id.to_owned(),
        _ => renamed(chosen, &known),
    }
}

/// Force du son joué. L'oreille entend mieux les petits écarts : le carré les étale.
fn output_gain(volume: u8) -> f32 {
    (f32::from(volume.clamp(Audio::QUIETEST, 100)) / 100.0).powi(2)
}

/// Force du son capté : rien à 0, tel quel à 50, quatre fois plus fort à 100.
fn input_gain(volume: u8) -> f32 {
    (f32::from(volume.min(100)) / 50.0).powi(2)
}

/// Change la force d'un son reçu en morceaux, coupés n'importe où.
#[derive(Debug)]
struct Volume {
    /// Octets par échantillon.
    width: usize,
    /// Début d'un échantillon dont la fin arrive au morceau suivant.
    rest: Vec<u8>,
}

impl Volume {
    fn new(format: AudioFormat) -> Self {
        Self {
            width: usize::from(format.width).max(1),
            rest: Vec::new(),
        }
    }

    fn apply(&mut self, chunk: &[u8], gain: f32) -> Vec<u8> {
        let mut sound = std::mem::take(&mut self.rest);
        sound.extend_from_slice(chunk);
        self.rest = sound.split_off(sound.len() - sound.len() % self.width);
        for sample in sound.chunks_exact_mut(self.width) {
            scale(sample, gain);
        }
        sound
    }
}

/// Multiplie un échantillon par `gain`, sans dépasser le plus fort possible.
fn scale(sample: &mut [u8], gain: f32) {
    // Aligné à gauche dans 32 bits, un échantillon se traite pareil à toutes les tailles.
    let mut wide = [0; 4];
    let start = wide.len() - sample.len();
    wide[start..].copy_from_slice(sample);
    // Seul le son sur 8 bits n'a pas de signe : son silence est à 128.
    let flip = if sample.len() == 1 { 0x80 } else { 0 };
    wide[3] ^= flip;
    let value = f64::from(i32::from_le_bytes(wide)) * f64::from(gain);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "la conversion s'arrête aux bornes"
    )]
    let mut wide = (value as i32).to_le_bytes();
    wide[3] ^= flip;
    sample.copy_from_slice(&wide[start..]);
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
            .args(arguments(
                &target(&self.config().input, Direction::Input),
                AudioFormat::MIC,
            )?)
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
        let alsa = self.clone();
        tokio::spawn(async move {
            let mut volume = Volume::new(AudioFormat::MIC);
            loop {
                let mut chunk = vec![0; CHUNK];
                tokio::select! {
                    read = stdout.read_exact(&mut chunk) => {
                        if read.is_err() {
                            complain("arecord", &mut child).await;
                            return;
                        }
                        // Relu à chaque bloc : le curseur agit pendant l'essai.
                        let gain = input_gain(alsa.config().input_volume);
                        if sender.send(volume.apply(&chunk, gain)).await.is_err() {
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
            .args(arguments(
                &target(&self.config().output, Direction::Output),
                format,
            )?)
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
        let mut volume = Volume::new(format);
        let mut next = Some(first);
        while let Some(chunk) = next {
            let gain = output_gain(self.config().output_volume);
            if stdin.write_all(&volume.apply(&chunk, gain)).await.is_err() {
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
    fn regle_la_force_du_son() {
        let play = |width: u16, chunks: &[&[u8]], gain| {
            let mut volume = Volume::new(AudioFormat {
                width,
                ..AudioFormat::MIC
            });
            let parts = chunks.iter().map(|chunk| volume.apply(chunk, gain));
            parts.collect::<Vec<_>>().concat()
        };
        let sound: Vec<u8> = [1_000_i16, -1_000, 30_000, -30_000]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let read = |sound: Vec<u8>| -> Vec<i16> {
            let samples = sound.as_chunks::<2>().0.iter();
            samples.map(|pair| i16::from_le_bytes(*pair)).collect()
        };
        assert_eq!(play(2, &[&sound], 1.0), sound);
        // Un échantillon coupé en deux ne devient pas du bruit.
        let cut = play(2, &[&sound[..3], &sound[3..]], 0.5);
        assert_eq!(read(cut), [500, -500, 15_000, -15_000]);
        assert_eq!(
            read(play(2, &[&sound], 4.0)),
            [4_000, -4_000, i16::MAX, i16::MIN]
        );
        assert_eq!(play(1, &[&[128, 228, 28]], 0.5), [128, 178, 78]);
        assert_eq!(play(3, &[&[0, 0, 64]], 0.5), [0, 0, 32]);
        assert_eq!(play(4, &[&[0, 0, 0, 64]], 0.5), [0, 0, 0, 32]);
    }

    #[test]
    fn borne_les_volumes() {
        let same = |left: f32, right: f32| (left - right).abs() < 1e-6;
        assert!(same(output_gain(100), 1.0) && same(output_gain(255), 1.0));
        assert!(same(output_gain(0), output_gain(Audio::QUIETEST)));
        assert!(same(input_gain(0), 0.0) && same(input_gain(50), 1.0));
        assert!(same(input_gain(100), 4.0));
    }

    #[test]
    fn retrouve_les_cartes_apres_le_changement_de_pilote() {
        let list = "00-00: HDA Analog (*) :  : playback 1 : capture 1\n\
            00-03: HDMI1 (*) :  : playback 1\n\
            00-04: HDMI2 (*) :  : playback 1\n\
            00-06: DMIC (*) :  : capture 1\n";
        let known = |direction| parse(list, direction, |_| SOF_CARD.to_owned());
        let (inputs, outputs) = (known(Direction::Input), known(Direction::Output));
        assert_eq!(built_in(&inputs), Some("plughw:CARD=sofhdadsp,DEV=6"));
        assert_eq!(built_in(&outputs), None);
        for (before, after) in [("0", "0"), ("3", "3"), ("7", "4")] {
            assert_eq!(
                renamed(&format!("plughw:CARD=PCH,DEV={before}"), &outputs),
                format!("plughw:CARD=sofhdadsp,DEV={after}")
            );
        }
        for kept in ["default", "plughw:CARD=USB,DEV=0", "plughw:CARD=PCH,DEV=9"] {
            assert_eq!(renamed(kept, &outputs), kept);
        }
        assert_eq!(
            card_rank(" 0 [PCH            ]: HDA-Intel - HDA Intel PCH"),
            Some("0")
        );
        assert_eq!(
            card_rank("                      HDA Intel PCH at 0x6"),
            None
        );
    }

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
