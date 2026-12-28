//! Empreinte d'un extrait, pour reconnaître un morceau sans titre.
//!
//! Réécrit d'après `songrec`, de Marin Moulinier et ses contributeurs (GPL-3.0 ou plus), qui a
//! décrit le format de Shazam. Une suite de transformées de Fourier donne la force de chaque
//! fréquence ; on n'en garde que les sommets, qui dépassent leurs voisins dans le temps et en
//! hauteur. L'empreinte ne permet pas de réentendre le son.

use std::collections::VecDeque;
use std::f32::consts::PI;

/// Fréquence de l'extrait.
pub const RATE: usize = 16_000;
/// Échantillons d'une fenêtre, et ceux qui la séparent de la suivante.
const WINDOW: usize = 2_048;
const STEP: usize = 128;
/// Fréquences utiles d'une fenêtre.
const BINS: usize = WINDOW / 2 + 1;
/// Fenêtres gardées : les voisines d'un sommet.
const KEPT: usize = 256;
/// Retard, en fenêtres, de celle où l'on cherche les sommets.
const BEHIND: u32 = 46;
/// Bandes de fréquences, en hertz ; le reste est ignoré.
const BANDS: [(f32, f32); 4] = [
    (250.0, 520.0),
    (520.0, 1_450.0),
    (1_450.0, 3_500.0),
    (3_500.0, 5_501.0),
];

/// Dernières secondes entendues, en mono à [`RATE`].
#[derive(Debug, Default)]
pub struct Excerpt {
    sound: VecDeque<i16>,
    /// Trames à 48 kHz qui n'ont pas encore fait un échantillon.
    rest: Vec<i32>,
}

/// Durée gardée, en échantillons : huit secondes.
const LENGTH: usize = 8 * RATE;

impl Excerpt {
    /// Ajoute du son en 48 kHz, 16 bits, stéréo.
    pub fn push(&mut self, bytes: &[u8]) {
        for &[a, b, c, d] in bytes.as_chunks::<4>().0 {
            let left = i32::from(i16::from_le_bytes([a, b]));
            let right = i32::from(i16::from_le_bytes([c, d]));
            self.rest.push(left + right);
            if self.rest.len() == 3 {
                let sum: i32 = self.rest.drain(..).sum();
                self.sound.push_back(i16::try_from(sum / 6).unwrap_or(0));
            }
        }
        let extra = self.sound.len().saturating_sub(LENGTH);
        self.sound.drain(..extra);
    }

    /// Oublie tout : un autre morceau commence.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// L'extrait, s'il est assez long pour être reconnu.
    #[must_use]
    pub fn take(&self) -> Option<Vec<i16>> {
        (self.sound.len() >= LENGTH).then(|| self.sound.iter().copied().collect())
    }
}

/// Sommet : sa fenêtre, sa force et sa fréquence, au soixante-quatrième de case près.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Peak {
    pass: u32,
    force: u16,
    place: u16,
}

type Line = Box<[f32; BINS]>;

/// Calcule l'empreinte de `sound`, au format attendu par le service.
#[must_use]
pub fn print(sound: &[i16]) -> Vec<u8> {
    let window: Vec<f32> = (0..WINDOW)
        .map(|place| {
            // Fenêtre de Hann, sans ses deux zéros.
            let angle = 2.0 * PI * small(place + 1) / small(WINDOW + 1);
            0.5 * (1.0 - angle.cos())
        })
        .collect();
    let mut recent = [0_i16; WINDOW];
    let zero = || -> Line { Box::new([0.0; BINS]) };
    let mut plain: Vec<Line> = (0..KEPT).map(|_| zero()).collect();
    let mut spread: Vec<Line> = (0..KEPT).map(|_| zero()).collect();
    let mut peaks: [Vec<Peak>; 4] = Default::default();
    for (pass, chunk) in (0_u32..).zip(sound.as_chunks::<STEP>().0) {
        recent.copy_within(STEP.., 0);
        recent[WINDOW - STEP..].copy_from_slice(chunk);
        let now = pass as usize % KEPT;
        *plain[now] = forces(&recent, &window);
        // Un sommet cache ses voisins : plus aigus d'abord, puis plus tôt.
        let mut wide = *plain[now];
        for place in 0..BINS - 2 {
            wide[place] = wide[place].max(wide[place + 1]).max(wide[place + 2]);
        }
        *spread[now] = wide;
        for before in [1, 3, 6] {
            let former = &mut spread[(now + KEPT - before) % KEPT];
            for (former, value) in former.iter_mut().zip(&wide) {
                *former = former.max(*value);
            }
        }
        if pass + 1 >= BEHIND {
            find(&plain, &spread, now + 1, pass + 1 - BEHIND, &mut peaks);
        }
    }
    encode(&peaks, sound.len())
}

#[expect(clippy::cast_precision_loss, reason = "quelques milliers au plus")]
fn small(number: usize) -> f32 {
    number as f32
}

/// Force de chaque fréquence de la fenêtre.
fn forces(recent: &[i16; WINDOW], window: &[f32]) -> [f32; BINS] {
    let mut points: Vec<(f32, f32)> = recent
        .iter()
        .zip(window)
        .map(|(sample, weight)| (f32::from(*sample) * weight, 0.0))
        .collect();
    fourier(&mut points);
    let mut forces = [0.0; BINS];
    for (force, (real, imaginary)) in forces.iter_mut().zip(points) {
        *force = ((real * real + imaginary * imaginary) / 131_072.0).max(1e-10);
    }
    forces
}

/// Transformée de Fourier rapide, sur place ; la longueur est une puissance de deux.
fn fourier(points: &mut [(f32, f32)]) {
    let length = points.len();
    let bits = length.trailing_zeros();
    for place in 0..length {
        let mirror = place.reverse_bits() >> (usize::BITS - bits);
        if mirror > place {
            points.swap(place, mirror);
        }
    }
    let mut half = 1;
    while half < length {
        for turn in 0..half {
            let (sine, cosine) = (-PI * small(turn) / small(half)).sin_cos();
            for first in (turn..length).step_by(half * 2) {
                let (real, imaginary) = points[first + half];
                let turned = (
                    real * cosine - imaginary * sine,
                    real * sine + imaginary * cosine,
                );
                let base = points[first];
                points[first] = (base.0 + turned.0, base.1 + turned.1);
                points[first + half] = (base.0 - turned.0, base.1 - turned.1);
            }
        }
        half *= 2;
    }
}

/// Cherche les sommets de la fenêtre calculée il y a [`BEHIND`] tours ; `next` est la place de
/// la prochaine.
fn find(plain: &[Line], spread: &[Line], next: usize, pass: u32, peaks: &mut [Vec<Peak>; 4]) {
    let line = &plain[(next + KEPT - 46) % KEPT];
    let near = &spread[(next + KEPT - 49) % KEPT];
    for place in 10..=1_014 {
        let force = line[place];
        if force < 1.0 / 64.0 || force < near[place - 1] {
            continue;
        }
        let beside = [place - 10, place - 7, place - 4, place - 3]
            .into_iter()
            .chain([place + 1, place + 2, place + 5, place + 8])
            .map(|other| near[other])
            .fold(0.0, f32::max);
        if force <= beside {
            continue;
        }
        // Les deux premières sont en arrière ; les autres, modulo 256, aussi.
        let around = [
            203, 211, 165, 172, 179, 186, 193, 200, 214, 221, 228, 235, 242, 249,
        ];
        let around = around.map(|other| spread[(next + other) % KEPT][place - 1]);
        if force <= around.into_iter().fold(beside, f32::max) {
            continue;
        }
        let height = |force: f32| force.ln().max(1.0 / 64.0) * 1_477.3 + 6_144.0;
        let (before, here, after) = (
            height(line[place - 1]),
            height(force),
            height(line[place + 1]),
        );
        let sharpness = here * 2.0 - before - after;
        if sharpness <= 0.0 {
            continue;
        }
        // Le vrai sommet est entre deux cases : la courbe le situe.
        #[expect(clippy::cast_possible_truncation, reason = "moins d'une case")]
        let shift = ((after - before) * 32.0 / sharpness) as i32;
        let exact = i32::try_from(place * 64).unwrap_or(0) + shift;
        let Ok(exact) = u16::try_from(exact) else {
            continue;
        };
        let hertz = f32::from(exact) * (8_000.0 / 1_024.0 / 64.0);
        let band = BANDS
            .iter()
            .position(|(low, high)| (*low..*high).contains(&hertz.floor()));
        if let Some(band) = band {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "borné par le logarithme d'une force de 16 bits"
            )]
            let force = here as u16;
            peaks[band].push(Peak {
                pass,
                force,
                place: exact,
            });
        }
    }
}

/// Écrit l'empreinte : un en-tête, puis les sommets de chaque bande.
fn encode(peaks: &[Vec<Peak>; 4], samples: usize) -> Vec<u8> {
    let mut body = Vec::new();
    for (band, peaks) in (0_u32..).zip(peaks) {
        if peaks.is_empty() {
            continue;
        }
        let mut list = Vec::new();
        let mut pass = 0;
        for peak in peaks {
            if peak.pass - pass >= 255 {
                list.push(0xFF);
                list.extend(peak.pass.to_le_bytes());
                pass = peak.pass;
            }
            list.push(u8::try_from(peak.pass - pass).unwrap_or(0));
            list.extend(peak.force.to_le_bytes());
            list.extend(peak.place.to_le_bytes());
            pass = peak.pass;
        }
        body.extend((0x6003_0040 + band).to_le_bytes());
        body.extend(size(list.len()).to_le_bytes());
        let padding = list.len().next_multiple_of(4) - list.len();
        body.extend(list);
        body.extend(std::iter::repeat_n(0, padding));
    }
    let total = size(body.len() + 8);
    // 0,24 seconde de plus que l'extrait, comme le fait le service.
    let length = size(samples + RATE * 24 / 100);
    let after = [
        total,
        0x9411_9C00,
        0,
        0,
        0,
        3 << 27,
        0,
        0,
        length,
        (15 << 19) + 0x4_0000,
        0x4000_0000,
        total,
    ];
    let mut rest: Vec<u8> = after.iter().flat_map(|word| word.to_le_bytes()).collect();
    rest.extend(body);
    let mut print = 0xCAFE_2580_u32.to_le_bytes().to_vec();
    print.extend(crc32fast::hash(&rest).to_le_bytes());
    print.extend(rest);
    print
}

fn size(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouve_la_frequence_d_un_son_pur() {
        // Un son de 1 000 Hz qui s'éteint par moments : ses sommets sont dans la deuxième bande.
        let sound: Vec<i16> = (0..LENGTH)
            .map(|place| {
                let time = small(place % 160_000) / small(RATE);
                let force = if place / 8_000 % 2 == 0 {
                    12_000.0
                } else {
                    0.0
                };
                #[expect(clippy::cast_possible_truncation, reason = "sous la limite")]
                let sample = ((2.0 * PI * 1_000.0 * time).sin() * force) as i16;
                sample
            })
            .collect();
        let print = print(&sound);
        let word = |place: usize| u32::from_le_bytes(print[place..place + 4].try_into().unwrap());
        assert_eq!((word(0), word(12)), (0xCAFE_2580, 0x9411_9C00));
        assert_eq!(word(4), crc32fast::hash(&print[8..]));
        assert_eq!(word(8) as usize, print.len() - 48);
        assert_eq!(word(40) as usize, LENGTH + 3_840);
        // Première liste de sommets : bande de 520 à 1 450 Hz, premier sommet vers 1 000 Hz.
        let mut place = 56;
        while word(place) != 0x6003_0041 {
            place += 8 + (word(place + 4) as usize).next_multiple_of(4);
        }
        let first = u16::from_le_bytes([print[place + 11], print[place + 12]]);
        let hertz = f32::from(first) * (8_000.0 / 1_024.0 / 64.0);
        assert!((950.0..1_050.0).contains(&hertz), "{hertz}");
    }

    #[test]
    fn le_silence_n_a_pas_de_sommet() {
        assert_eq!(print(&vec![0; LENGTH]).len(), 56);
    }

    #[test]
    fn garde_les_huit_dernieres_secondes() {
        let mut excerpt = Excerpt::default();
        let second: Vec<u8> = [0x10, 0x00, 0x10, 0x00].repeat(48_000);
        for _ in 0..7 {
            excerpt.push(&second);
        }
        assert_eq!(excerpt.take(), None);
        for _ in 0..5 {
            excerpt.push(&second);
        }
        let sound = excerpt.take().unwrap();
        assert_eq!((sound.len(), sound[0]), (LENGTH, 16));
        excerpt.clear();
        assert_eq!(excerpt.take(), None);
    }
}
