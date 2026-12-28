//! Son pris sur l'appareil : une prise de ligne, ou un téléphone en Bluetooth.
//!
//! `arecord` lit le périphérique. Sa carte et celle du haut-parleur n'ont pas la même
//! horloge : à la longue, l'une prendrait de l'avance. [`Pace`] ajuste très peu la vitesse
//! pour garder la réserve courte.

use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};

use albertos_link::media::RATE;

/// Programme d'ALSA qui lit une entrée.
const RECORDER: &str = "arecord";
/// Octets d'un morceau : un cinquantième de seconde.
pub(crate) const CHUNK: usize = RATE as usize / 50 * 4;
/// Morceaux qui attendent, une fois la lecture en régime : quarante millisecondes.
const WANTED: usize = 2;
/// Morceaux en attente au plus ; au-delà, l'entrée est coupée plutôt qu'en retard.
pub(crate) const ROOM: usize = 12;
/// Correction de vitesse : trois pour mille, que l'oreille n'entend pas.
const NUDGE: f32 = 0.003;

/// Périphérique ALSA à écouter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// Nom ALSA.
    pub device: String,
    /// Force, de 0 à 100 ; 50 garde le son tel qu'il arrive.
    pub volume: u8,
}

/// Entrée ouverte ; l'abandonner la referme.
pub(crate) struct Capture {
    child: Child,
    sound: ChildStdout,
    gain: f32,
}

impl Capture {
    pub fn open(input: &Input) -> std::io::Result<Self> {
        let rate = RATE.to_string();
        let mut child = Command::new(RECORDER)
            .args(["-q", "-D", &input.device, "-t", "raw", "-f", "S16_LE"])
            .args(["-c", "2", "-r", &rate, "--buffer-time=200000"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let sound = child.stdout.take();
        let sound = sound.ok_or_else(|| std::io::Error::other("arecord sans sortie"))?;
        // Le même carré que pour le micro : l'oreille entend mieux les petits écarts.
        let gain = (f32::from(input.volume.min(100)) / 50.0).powi(2);
        Ok(Self { child, sound, gain })
    }

    /// Morceau suivant, ou la raison de l'arrêt.
    pub async fn next(&mut self) -> Result<Vec<[i16; 2]>, String> {
        let mut bytes = vec![0; CHUNK];
        if self.sound.read_exact(&mut bytes).await.is_err() {
            let mut detail = String::new();
            if let Some(stderr) = &mut self.child.stderr {
                drop(stderr.read_to_string(&mut detail).await);
            }
            return Err(detail.trim().to_owned());
        }
        let gain = self.gain;
        let louder = |sample: [u8; 2]| {
            let value = f32::from(i16::from_le_bytes(sample)) * gain;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "la conversion s'arrête aux bornes"
            )]
            let value = value.round() as i16;
            value
        };
        let frames = bytes.as_chunks::<4>().0.iter();
        Ok(frames
            .map(|&[a, b, c, d]| [louder([a, b]), louder([c, d])])
            .collect())
    }
}

/// Vitesse de lecture, ajustée à ce qui attend.
#[derive(Debug)]
pub(crate) struct Pace {
    /// Trames d'entrée par trame de sortie.
    speed: f32,
    /// Place dans l'entrée, après les trames gardées.
    at: f32,
    /// Les trois trames d'avant : la courbe en demande quatre.
    last: [[i16; 2]; 3],
}

impl Pace {
    pub fn new() -> Self {
        Self {
            speed: 1.0,
            at: 0.0,
            last: [[0; 2]; 3],
        }
    }

    /// Rend `frames` en octets, un peu plus vite s'il y a `waiting` morceaux en trop, un peu
    /// moins vite s'il en manque.
    pub fn stretch(&mut self, frames: &[[i16; 2]], waiting: usize) -> Vec<u8> {
        self.speed = if waiting > WANTED + 1 {
            1.0 + NUDGE
        } else if waiting + 1 < WANTED {
            1.0 - NUDGE
        } else {
            1.0
        };
        let mut input = self.last.to_vec();
        input.extend_from_slice(frames);
        let mut bytes = Vec::with_capacity((frames.len() + 4) * 4);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "un morceau fait un millier de trames"
        )]
        {
            // La trame à la place `p` se lit entre input[p + 1] et input[p + 2].
            while self.at < frames.len() as f32 {
                let place = self.at as usize;
                let part = self.at - place as f32;
                let side = |pick: fn(&[i16; 2]) -> i16| {
                    let around = [0, 1, 2, 3].map(|step| f32::from(pick(&input[place + step])));
                    (curve(around, part).round() as i16).to_le_bytes()
                };
                bytes.extend(side(|frame| frame[0]));
                bytes.extend(side(|frame| frame[1]));
                self.at += self.speed;
            }
            self.at -= frames.len() as f32;
        };
        let end = input.len() - 3;
        self.last.copy_from_slice(&input[end..]);
        bytes
    }
}

/// Courbe de Hermite entre les deux trames du milieu.
fn curve([a, b, c, d]: [f32; 4], part: f32) -> f32 {
    let slope = 0.5 * (c - a);
    let bend = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let twist = 0.5 * (d - a) + 1.5 * (b - c);
    ((twist * part + bend) * part + slope) * part + b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(length: usize, start: usize) -> Vec<[i16; 2]> {
        let frame = |place: usize| {
            #[expect(clippy::cast_precision_loss, reason = "petits nombres")]
            let angle = (start + place) as f32 * 0.05;
            #[expect(clippy::cast_possible_truncation, reason = "sous la limite")]
            let value = (angle.sin() * 20_000.0) as i16;
            [value, -value]
        };
        (0..length).map(frame).collect()
    }

    #[test]
    fn au_bon_rythme_rien_ne_change() {
        let mut pace = Pace::new();
        let sound = wave(960, 0);
        let out = pace.stretch(&sound, WANTED);
        assert_eq!(out.len(), 960 * 4);
        // Deux trames de retard, celles dont la courbe a besoin.
        let sample = |place: usize| i16::from_le_bytes([out[place * 4], out[place * 4 + 1]]);
        assert_eq!(sample(500), sound[498][0]);
    }

    #[test]
    fn rattrape_sans_claquement() {
        for (waiting, more) in [(6, false), (0, true)] {
            let mut pace = Pace::new();
            let mut out = Vec::new();
            for block in 0..50 {
                out.extend(pace.stretch(&wave(960, block * 960), waiting));
            }
            let frames = out.len() / 4;
            let shift = 48_000_usize.abs_diff(frames);
            assert!((130..160).contains(&shift), "{shift}");
            assert_eq!(frames > 48_000, more);
            // D'une trame à l'autre, l'onde ne saute jamais.
            let left: Vec<i32> = out
                .as_chunks::<4>()
                .0
                .iter()
                .map(|frame| i32::from(i16::from_le_bytes([frame[0], frame[1]])))
                .collect();
            let jump = left.windows(2).map(|pair| (pair[1] - pair[0]).abs()).max();
            assert!(jump.unwrap() < 1_100, "{jump:?}");
        }
    }
}
