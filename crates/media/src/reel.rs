//! Lecture d'une vidéo : les images suivent le son.
//!
//! `ffmpeg` rend les images et le son mêlés, dans l'ordre. Le son part à son rythme vers le
//! haut-parleur et règle l'horloge ; chaque image attend son moment, et une image en retard
//! est sautée. Pour un direct, rien n'attend : l'image la plus récente se montre.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, sleep};

/// Taille des images au plus : l'écran les agrandit, et le processeur sert aussi à la voix.
const LARGEST: (u32, u32) = (1_280, 720);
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
    /// Forme qui tient dans `screen` sans agrandir, pour une vidéo de cette taille.
    pub fn fit(picture: (u32, u32), rate: Option<f64>, screen: (u32, u32)) -> Self {
        let most = (screen.0.min(LARGEST.0), screen.1.min(LARGEST.1));
        let (width, height) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
        let scale = (f64::from(most.0) / width)
            .min(f64::from(most.1) / height)
            .min(1.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduit_sans_deformer_ni_agrandir() {
        let shape = |picture, screen| Shape::fit(picture, Some(29.97), screen);
        let full = shape((3_840, 2_160), (1_920, 1_080));
        assert_eq!((full.width, full.height, full.rate), (1_280, 720, 30));
        let small = shape((640, 360), (1_920, 1_080));
        assert_eq!((small.width, small.height), (640, 360));
        let tall = shape((1_080, 1_920), (800, 480));
        assert_eq!((tall.width, tall.height), (270, 480));
        assert_eq!(Shape::fit((640, 360), Some(120.0), (800, 480)).rate, 30);
        assert_eq!(Shape::fit((1, 1), None, (800, 480)).rate, 25);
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
