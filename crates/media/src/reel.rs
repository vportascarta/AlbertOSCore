//! Lecture d'une vidéo : les images suivent le son.
//!
//! `ffmpeg` rend les images et le son mêlés, dans l'ordre. Le son part à son rythme vers le
//! haut-parleur et règle l'horloge ; chaque image attend son moment, et une image en retard
//! est sautée. Pour un direct, rien n'attend : l'image la plus récente se montre.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, sleep};

/// Taille des images au plus : le processeur sert aussi à la voix.
const LARGEST: (u32, u32) = (1_920, 1_080);
/// Images par seconde au plus.
const FASTEST: f64 = 30.0;
/// Écart entre le son et l'image à partir duquel l'horloge saute au lieu de glisser.
const APART: f64 = 0.25;
/// Son encore à jouer quand un morceau vient d'être pris : la réserve de la carte.
const HELD: f64 = 0.12;
/// Retard à partir duquel une image est sautée.
const LATE: f64 = 0.08;

/// Une image prête à montrer, en rouge, vert et bleu.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    /// Largeur.
    pub width: u32,
    /// Hauteur.
    pub height: u32,
    /// Trois octets par pixel, ligne après ligne.
    pub pixels: Arc<Vec<u8>>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({} × {})", self.width, self.height)
    }
}

/// Images demandées à `ffmpeg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub width: u32,
    pub height: u32,
    /// Images par seconde.
    pub rate: u32,
}

impl Shape {
    /// Forme qui remplit `screen` sans déformer. `ffmpeg` agrandit en douceur ; l'écran,
    /// dessiné par le processeur, répéterait des pixels.
    pub fn fit(picture: (u32, u32), rate: Option<f64>, screen: (u32, u32)) -> Self {
        let most = (screen.0.min(LARGEST.0), screen.1.min(LARGEST.1));
        let (width, height) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
        let scale = (f64::from(most.0) / width).min(f64::from(most.1) / height);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "bornés par la taille de l'écran"
        )]
        // `ffmpeg` convertit mieux des côtés pairs.
        let side = |length: f64| ((length * scale / 2.0).round() as u32).max(8) * 2;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "borné juste avant"
        )]
        let rate = rate.unwrap_or(25.0).clamp(1.0, FASTEST).round() as u32;
        Self {
            width: side(width),
            height: side(height),
            rate,
        }
    }
}

/// Moment de la vidéo que l'on entend. Avance seule, et le son la corrige.
#[derive(Debug, Clone)]
pub(crate) struct Clock(Arc<Mutex<(Instant, f64)>>);

impl Clock {
    pub fn new(position: f64) -> Self {
        Self(Arc::new(Mutex::new((Instant::now(), position))))
    }

    pub fn time(&self) -> f64 {
        let (since, base) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        base + since.elapsed().as_secs_f64()
    }

    /// Repart de `position`, au moment où la lecture commence vraiment.
    pub fn start(&self, position: f64) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), position);
    }

    /// Le haut-parleur vient de prendre le son qui finit à `position`.
    pub fn hear(&self, position: f64) {
        let (now, heard) = (self.time(), position - HELD);
        let error = heard - now;
        // Un petit écart se rattrape doucement ; un grand vient d'une coupure.
        let step = if error.abs() > APART {
            error
        } else {
            error * 0.05
        };
        self.start(now + step);
    }

    /// Attend le moment d'une image ; faux si elle arrive trop tard.
    pub async fn wait(&self, position: f64) -> bool {
        loop {
            let ahead = position - self.time();
            if ahead <= 0.002 {
                return ahead > -LATE;
            }
            // Par petits pas : le son peut corriger l'horloge entre-temps.
            sleep(Duration::from_secs_f64(ahead.min(0.05))).await;
        }
    }
}

/// Réduit une image pour qu'elle tienne dans `area`, en mêlant les pixels voisins. Rien si
/// elle y tient déjà.
#[must_use]
pub fn reduce(frame: &Frame, area: (u32, u32)) -> Option<Frame> {
    let (width, height) = (u64::from(frame.width), u64::from(frame.height));
    let (across, down) = (u64::from(area.0), u64::from(area.1));
    if across == 0 || down == 0 || width <= across && height <= down {
        return None;
    }
    // Le côté qui dépasse le plus décide.
    let (wide, tall) = if width * down > height * across {
        (across, (height * across / width).max(1))
    } else {
        ((width * down / height).max(1), down)
    };
    // Position de chaque pixel dans l'image, et part du suivant, sur 256.
    let places = |from: u64, to: u64| -> Vec<(usize, usize, u32)> {
        let place = |rank: u64| {
            let exact = ((2 * rank + 1) * from * 128 / to).saturating_sub(128);
            let (start, share) = (exact / 256, exact % 256);
            let next = (start + 1).min(from - 1);
            (index(start), index(next), u32::try_from(share).unwrap_or(0))
        };
        (0..to).map(place).collect()
    };
    let columns = places(width, wide);
    let line = index(width) * 3;
    let mut pixels = Vec::with_capacity(index(wide * tall) * 3);
    for (row, next, down) in places(height, tall) {
        let above = &frame.pixels[row * line..][..line];
        let below = &frame.pixels[next * line..][..line];
        for &(left, right, along) in &columns {
            for part in 0..3 {
                let mix = |line: &[u8]| {
                    u32::from(line[left * 3 + part]) * (256 - along)
                        + u32::from(line[right * 3 + part]) * along
                };
                let mixed = mix(above) * (256 - down) + mix(below) * down;
                pixels.push(u8::try_from(mixed >> 16).unwrap_or(u8::MAX));
            }
        }
    }
    Some(Frame {
        width: u32::try_from(wide).ok()?,
        height: u32::try_from(tall).ok()?,
        pixels: Arc::new(pixels),
    })
}

fn index(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remplit_l_ecran_sans_deformer() {
        let shape = |picture, screen| Shape::fit(picture, Some(29.97), screen);
        let full = shape((3_840, 2_160), (1_920, 1_080));
        assert_eq!((full.width, full.height, full.rate), (1_920, 1_080, 30));
        let small = shape((640, 360), (1_920, 1_080));
        assert_eq!((small.width, small.height), (1_920, 1_080));
        let tall = shape((1_080, 1_920), (800, 480));
        assert_eq!((tall.width, tall.height), (270, 480));
        assert_eq!(Shape::fit((640, 360), Some(120.0), (800, 480)).rate, 30);
        assert_eq!(Shape::fit((1, 1), None, (800, 480)).rate, 25);
    }

    #[test]
    fn reduit_en_melant_les_voisins() {
        let frame = |width: u32, height: u32, pixels: Vec<u8>| Frame {
            width,
            height,
            pixels: Arc::new(pixels),
        };
        // Un damier devient gris, au lieu de garder un pixel sur deux.
        let check =
            (0..16_u32 * 8).flat_map(|at| [if (at + at / 16) % 2 == 0 { 0 } else { 255 }; 3]);
        let small = reduce(&frame(16, 8, check.collect()), (8, 100)).unwrap();
        assert_eq!((small.width, small.height), (8, 4));
        assert!(small.pixels.iter().all(|part| (126..=128).contains(part)));
        let plain = frame(3, 2, vec![200; 18]);
        assert_eq!(reduce(&plain, (2, 2)).unwrap().pixels[..], [200; 6]);
        assert_eq!(reduce(&plain, (3, 2)), None);
        assert_eq!(reduce(&plain, (0, 0)), None);
    }

    #[tokio::test(start_paused = true)]
    async fn les_images_suivent_le_son() {
        let clock = Clock::new(10.0);
        assert!(clock.wait(10.5).await);
        assert!((clock.time() - 10.5).abs() < 0.01);
        // Une coupure : le son reprend plus loin en arrière, l'horloge y va d'un coup.
        clock.hear(9.0);
        assert!((clock.time() - 8.88).abs() < 0.01);
        // Un petit écart se rattrape sans saut.
        clock.hear(9.1);
        assert!((clock.time() - 8.885).abs() < 0.01);
        assert!(!clock.wait(8.0).await, "trop tard");
    }
}
