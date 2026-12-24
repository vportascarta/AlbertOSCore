//! Agrandit l'interface sur un grand écran, pour qu'elle se lise toujours de loin.
//!
//! Tout est dessiné pour 1280 × 720. Jusqu'à 1080p, la même mise en page grandit ; au-delà,
//! elle grandit moins vite et la place gagnée sert à des colonnes de plus.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use albertos_ui::{Logic, MainWindow};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Timer, Window};

/// Agrandissement pour une fenêtre de cette taille, en pixels logiques du système.
#[must_use]
pub fn zoom(width: f32, height: f32) -> f32 {
    let ratio = (width / 1280.0).min(height / 720.0);
    if ratio <= 1.0 {
        1.0
    } else if ratio <= 1.5 {
        ratio
    } else {
        // 1,5 du 1080p au 1440p, puis jusqu'à 2 en 4K.
        1.5 + (ratio.min(3.0) - 2.0).max(0.0) * 0.5
    }
}

/// Ajuste l'échelle de `window` au démarrage, puis à chaque changement de taille.
pub fn connect(window: &MainWindow) {
    let (weak, zoom) = (window.as_weak(), Zoom::default());
    let fit = Rc::new(move || {
        if let Some(window) = weak.upgrade() {
            zoom.fit(window.window());
        }
    });
    window.global::<Logic>().on_resized({
        let fit = Rc::clone(&fit);
        move || fit()
    });
    // En plein écran, la taille est là dès le départ et ne change jamais : le premier
    // ajustement attend seulement que la boucle d'affichage tourne.
    Timer::single_shot(Duration::ZERO, move || fit());
}

/// Suit la taille de la fenêtre et l'échelle choisie par le système.
#[derive(Debug, Default)]
pub struct Zoom {
    /// Échelle du système.
    system: Cell<f32>,
    /// Dernière échelle posée ici ; une autre vient du système.
    applied: Cell<f32>,
}

impl Zoom {
    /// Ajuste l'échelle de `window` si sa taille a changé.
    pub fn fit(&self, window: &Window) {
        let current = window.scale_factor();
        if (current - self.applied.get()).abs() > f32::EPSILON {
            self.system.set(current);
        }
        let system = self.system.get();
        let size = window.size().to_logical(system);
        // Pendant le démarrage, la fenêtre n'a pas encore de taille.
        if size.width < 1.0 || size.height < 1.0 {
            return;
        }
        let scale = system * zoom(size.width, size.height);
        self.applied.set(scale);
        if (scale - current).abs() > 0.005 {
            let size = window.size().to_logical(scale);
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.dispatch_event(WindowEvent::Resized { size });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grandit_puis_laisse_la_place_aux_colonnes() {
        for (width, height, expected) in [
            (800.0, 480.0, 1.0),
            (1280.0, 720.0, 1.0),
            (1920.0, 1080.0, 1.5),
            (2560.0, 1440.0, 1.5),
            (3840.0, 2160.0, 2.0),
            // Un écran très large ne grandit que de ce que permet sa hauteur.
            (3440.0, 720.0, 1.0),
            (7680.0, 4320.0, 2.0),
        ] {
            let found = zoom(width, height);
            assert!(
                (found - expected).abs() < 0.01,
                "{width} × {height} : {found}"
            );
        }
    }
}
