//! Ramène un son reçu en morceaux au format du mélangeur.

use albertos_core::Error;
use albertos_i18n::tr;
use wyoming::AudioFormat;

use crate::mix::{Frame, RATE};

/// Trames d'entrée qui servent à calculer une trame de sortie : assez pour que le
/// repliement des aigus ne s'entende pas.
const TAPS: usize = 32;
/// Trames d'entrée nécessaires après celle que l'on calcule.
const AHEAD: usize = TAPS / 2;
/// Part de la bande gardée : le filtre a besoin de place pour descendre.
const BAND: f64 = 0.92;
/// Fréquences admises : au-delà, le service annonce n'importe quoi.
const RATES: std::ops::RangeInclusive<u32> = 4_000..=384_000;

/// Convertit un son : taille des échantillons, canaux et fréquence.
#[derive(Debug)]
pub struct Converter {
    format: AudioFormat,
    /// Début d'une trame dont la fin arrive au morceau suivant.
    rest: Vec<u8>,
    /// Absent si la fréquence est déjà la bonne.
    resampler: Option<Resampler>,
}

impl Converter {
    /// Prépare la conversion de `format`.
    ///
    /// # Errors
    ///
    /// Échoue si le format n'est pas du PCM que l'on sait lire.
    pub fn new(format: AudioFormat) -> Result<Self, Error> {
        if !(1..=4).contains(&format.width) {
            let width = format.width;
            return Err(Error::provider(tr!(
                "Son de {width} octets non géré",
                width
            )));
        }
        if format.channels == 0 || !RATES.contains(&format.rate) {
            return Err(Error::provider(tr!("Format de son non géré")));
        }
        Ok(Self {
            format,
            rest: Vec::new(),
            resampler: (format.rate != RATE).then(|| Resampler::new(format.rate)),
        })
    }

    /// Format attendu.
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    /// Convertit la suite du son.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Frame> {
        let width = usize::from(self.format.width);
        let size = width * usize::from(self.format.channels);
        let mut sound = std::mem::take(&mut self.rest);
        sound.extend_from_slice(chunk);
        self.rest = sound.split_off(sound.len() - sound.len() % size);
        let frames = sound.chunks_exact(size).map(|frame| {
            let left = sample(&frame[..width]);
            // Au-delà de deux canaux, les deux premiers sont ceux de devant.
            let right = frame.get(width..2 * width).map_or(left, sample);
            [left, right]
        });
        match &mut self.resampler {
            Some(resampler) => resampler.push(frames),
            None => frames.collect(),
        }
    }

    /// Rend les dernières trames, une fois tout reçu.
    pub fn finish(&mut self) -> Vec<Frame> {
        match &mut self.resampler {
            Some(resampler) => resampler.push(std::iter::repeat_n([0.0; 2], AHEAD)),
            None => Vec::new(),
        }
    }
}

/// Lit un échantillon de un à quatre octets, entre -1 et 1.
fn sample(bytes: &[u8]) -> f32 {
    // Aligné à gauche dans 32 bits, un échantillon se lit pareil à toutes les tailles.
    let mut wide = [0; 4];
    let start = wide.len() - bytes.len();
    wide[start..].copy_from_slice(bytes);
    // Seul le son sur 8 bits n'a pas de signe : son silence est à 128.
    if bytes.len() == 1 {
        wide[3] ^= 0x80;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "24 bits de précision suffisent à l'oreille"
    )]
    let value = (f64::from(i32::from_le_bytes(wide)) / 2_147_483_648.0) as f32;
    value
}

/// Change la fréquence par un filtre calculé d'avance pour chaque position possible
/// entre deux trames : le rapport reste exact, sans dérive.
#[derive(Debug)]
struct Resampler {
    /// Pour `up` trames rendues, `down` sont lues.
    up: usize,
    down: usize,
    /// `TAPS` coefficients pour chacune des `up` positions.
    filter: Vec<f32>,
    /// Trames encore utiles.
    recent: Vec<Frame>,
    /// Position dans le filtre.
    phase: usize,
}

impl Resampler {
    fn new(rate: u32) -> Self {
        let divisor = greatest_divisor(rate, RATE);
        let whole = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
        let (up, down) = (RATE / divisor, rate / divisor);
        // En descendant, ce que la sortie ne peut pas porter doit disparaître.
        let cutoff = BAND * (f64::from(up) / f64::from(down)).min(1.0);
        let filter = (0..up)
            .flat_map(|phase| coefficients(f64::from(phase) / f64::from(up), cutoff))
            .collect();
        Self {
            up: whole(up),
            down: whole(down),
            filter,
            // Du silence avant le début, pour que la première trame ait son passé.
            recent: vec![[0.0; 2]; AHEAD - 1],
            phase: 0,
        }
    }

    fn push(&mut self, frames: impl Iterator<Item = Frame>) -> Vec<Frame> {
        self.recent.extend(frames);
        let mut ready = Vec::with_capacity(self.recent.len() * self.up / self.down + 1);
        let mut start = 0;
        while let Some(window) = self.recent.get(start..start + TAPS) {
            let filter = &self.filter[self.phase * TAPS..][..TAPS];
            let mut frame = [0.0; 2];
            for (taken, weight) in window.iter().zip(filter) {
                frame[0] += taken[0] * weight;
                frame[1] += taken[1] * weight;
            }
            ready.push(frame);
            self.phase += self.down;
            start += self.phase / self.up;
            self.phase %= self.up;
        }
        // En descendant de beaucoup, le pas peut dépasser ce qui est reçu.
        let passed = start.min(self.recent.len());
        self.phase += (start - passed) * self.up;
        self.recent.drain(..passed);
        ready
    }
}

/// Sinus cardinal adouci, à la position `offset` entre deux trames.
fn coefficients(offset: f64, cutoff: f64) -> [f32; TAPS] {
    use std::f64::consts::PI;
    let mut weights = [0.0_f64; TAPS];
    let mut distance = 1.0 - f64::from(u32::try_from(AHEAD).unwrap_or(0)) - offset;
    let half = f64::from(u32::try_from(AHEAD).unwrap_or(1));
    for weight in &mut weights {
        let angle = PI * cutoff * distance;
        let wave = if angle.abs() < 1e-9 {
            1.0
        } else {
            angle.sin() / angle
        };
        // Fenêtre de Blackman : nulle aux deux bouts.
        let place = PI * distance / half;
        *weight = wave * (0.42 + 0.5 * place.cos() + 0.08 * (2.0 * place).cos());
        distance += 1.0;
    }
    // Chaque position rend un son continu à la même force.
    let sum: f64 = weights.iter().sum();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "la précision du son n'en demande pas plus"
    )]
    let weights = weights.map(|weight| (weight / sum) as f32);
    weights
}

fn greatest_divisor(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(rate: u32, width: u16, channels: u16) -> AudioFormat {
        AudioFormat {
            rate,
            width,
            channels,
        }
    }

    fn convert(format: AudioFormat, chunks: &[&[u8]]) -> Vec<Frame> {
        let mut converter = Converter::new(format).unwrap();
        let mut frames: Vec<Frame> = chunks
            .iter()
            .flat_map(|part| converter.push(part))
            .collect();
        frames.extend(converter.finish());
        frames
    }

    fn close(left: f32, right: f32) -> bool {
        (left - right).abs() < 0.01
    }

    #[test]
    fn lit_toutes_les_tailles() {
        for (width, bytes) in [
            (1, &[192_u8, 64][..]),
            (2, &[0, 64, 0, 192]),
            (3, &[0, 0, 64, 0, 0, 192]),
            (4, &[0, 0, 0, 64, 0, 0, 0, 192]),
        ] {
            let frames = convert(format(RATE, width, 1), &[bytes]);
            assert_eq!(frames, [[0.5, 0.5], [-0.5, -0.5]], "{width} octets");
        }
        // Le troisième canal est laissé de côté.
        let six = [0, 64, 0, 192, 1, 1];
        assert_eq!(convert(format(RATE, 2, 3), &[&six]), [[0.5, -0.5]]);
    }

    #[test]
    fn un_echantillon_coupe_ne_devient_pas_du_bruit() {
        let sound = [0, 64, 0, 192, 0, 64, 0, 192];
        let whole = convert(format(RATE, 2, 2), &[&sound]);
        assert_eq!(
            convert(
                format(RATE, 2, 2),
                &[&sound[..3], &sound[3..5], &sound[5..]]
            ),
            whole
        );
    }

    #[test]
    fn garde_la_duree_et_la_hauteur() {
        for rate in [8_000, 16_000, 22_050, 24_000, 44_100, 96_000, 192_000] {
            // Une seconde à 440 Hz, livrée par petits morceaux.
            let sound: Vec<u8> = (0..rate)
                .flat_map(|index| {
                    let time = f64::from(index) / f64::from(rate);
                    let wave = (time * 440.0 * std::f64::consts::TAU).sin() * 16_000.0;
                    #[expect(clippy::cast_possible_truncation, reason = "borné par 16 000")]
                    let wave = wave as i16;
                    wave.to_le_bytes()
                })
                .collect();
            let chunks: Vec<&[u8]> = sound.chunks(333).collect();
            let frames = convert(format(rate, 2, 1), &chunks);
            assert!(
                frames.len().abs_diff(48_000) <= 20,
                "{rate} : {}",
                frames.len()
            );
            for (index, frame) in (0_u32..).zip(&frames).skip(200).take(47_000) {
                let time = f64::from(index) / f64::from(RATE);
                let wave = (time * 440.0 * std::f64::consts::TAU).sin() * 16_000.0 / 32_768.0;
                #[expect(clippy::cast_possible_truncation, reason = "valeur d'essai")]
                let wave = wave as f32;
                assert!(close(frame[0], wave), "{rate}, trame {index}");
            }
        }
    }

    #[test]
    fn refuse_un_format_impossible() {
        for wrong in [format(RATE, 5, 1), format(RATE, 2, 0), format(0, 2, 1)] {
            assert!(Converter::new(wrong).unwrap_err().is_provider());
        }
    }
}
