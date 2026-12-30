//! Agrandit l'interface sur un grand écran, pour qu'elle se lise toujours de loin.
//!
//! Tout est dessiné pour 1280 × 720. Jusqu'à 1080p, la même mise en page grandit ; au-delà,
//! elle grandit moins vite et la place gagnée sert à des colonnes de plus. Un écran sur un
//! bureau se lit de plus près : la personne peut choisir une autre taille.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use albertos_ui::{Logic, MainWindow, Page, State};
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

/// Plus grande taille offerte, en pour cent.
const LARGEST: u16 = 200;
/// Pas entre deux tailles.
const STEP: u16 = 5;

/// Plus grande taille, en pour cent, qui laisse au moins 800 × 480 pixels logiques.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "borné entre 100 et 200 juste avant"
)]
pub fn largest(width: f32, height: f32) -> u16 {
    let ratio = (width / 800.0).min(height / 480.0) * 100.0;
    let percent = ratio.clamp(100.0, f32::from(LARGEST)) as u16;
    percent / STEP * STEP
}

/// Taille des réglages quand elle suit l'écran : on les lit de près, le doigt dessus, et ils
/// ont besoin de place. Ils grandissent donc deux fois moins que la page de repos.
#[must_use]
pub fn settings(width: f32, height: f32) -> f32 {
    1.0 + (zoom(width, height) - 1.0) / 2.0
}

/// Échelle de `chosen`, en pour cent, ou celle de l'écran s'il vaut 0.
fn scale(chosen: u16, width: f32, height: f32, near: bool) -> f32 {
    if chosen == 0 {
        if near {
            settings(width, height)
        } else {
            zoom(width, height)
        }
    } else {
        f32::from(chosen.clamp(100, largest(width, height))) / 100.0
    }
}

/// Suit la taille choisie dans les réglages, en pour cent ; 0 suit l'écran.
pub fn choose(window: &MainWindow, percent: u16) {
    let state = window.global::<State>();
    let percent = i32::from(percent);
    if state.get_scale() == percent {
        return;
    }
    state.set_scale(percent);
    // Au prochain tour : changer l'échelle ici redessinerait pendant que l'appelant
    // tient encore la vue.
    let weak = window.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        if let Some(window) = weak.upgrade() {
            window.global::<Logic>().invoke_resized();
        }
    });
}

thread_local! {
    /// Taille choisie pour les réglages, en pour cent ; 0 suit l'écran.
    static SETTINGS: Cell<u16> = const { Cell::new(0) };
}

/// Suit la taille choisie pour les réglages.
pub fn choose_settings(window: &MainWindow, percent: u16) {
    if SETTINGS.replace(percent) == percent {
        return;
    }
    let weak = window.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        if let Some(window) = weak.upgrade() {
            window.global::<Logic>().invoke_resized();
        }
    });
}

/// Ajuste l'échelle de `window` au démarrage, puis à chaque changement de taille.
pub fn connect(window: &MainWindow) {
    let (weak, zoom) = (window.as_weak(), Zoom::default());
    let fit = Rc::new(move || {
        if let Some(window) = weak.upgrade() {
            let state = window.global::<State>();
            let near = matches!(state.get_page(), Page::Settings | Page::Welcome);
            let chosen = if near {
                SETTINGS.get()
            } else {
                u16::try_from(state.get_scale()).unwrap_or(0)
            };
            if let Some((largest, applied)) = zoom.fit(window.window(), chosen, near) {
                state.set_scale_largest(largest.into());
                // Le curseur de la page de repos part de sa propre taille.
                if !near {
                    state.set_scale_applied(applied);
                }
            }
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
    /// Ajuste l'échelle de `window` si sa taille, ou celle qui est `chosen`, a changé.
    /// `near` est vrai pour les réglages, qui se lisent de près.
    ///
    /// Rend la plus grande taille possible et celle qui vaut maintenant, en pour cent ;
    /// rien tant que la fenêtre n'a pas de taille.
    pub fn fit(&self, window: &Window, chosen: u16, near: bool) -> Option<(u16, f32)> {
        let current = window.scale_factor();
        if (current - self.applied.get()).abs() > f32::EPSILON {
            self.system.set(current);
        }
        let system = self.system.get();
        let size = window.size().to_logical(system);
        // Pendant le démarrage, la fenêtre n'a pas encore de taille.
        if size.width < 1.0 || size.height < 1.0 {
            return None;
        }
        let own = scale(chosen, size.width, size.height, near);
        let largest = largest(size.width, size.height);
        let scale = system * own;
        self.applied.set(scale);
        if (scale - current).abs() > 0.005 {
            let size = window.size().to_logical(scale);
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.dispatch_event(WindowEvent::Resized { size });
        }
        Some((largest, own * 100.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suit_la_taille_choisie_sans_deborder() {
        for (width, height, expected) in [
            (800.0, 480.0, 100),
            (640.0, 480.0, 100),
            (1024.0, 600.0, 125),
            (1280.0, 720.0, 150),
            (1920.0, 1080.0, 200),
            (3840.0, 2160.0, 200),
        ] {
            assert_eq!(largest(width, height), expected, "{width} × {height}");
        }
        for (chosen, expected) in [(0, 1.5), (100, 1.0), (125, 1.25), (50, 1.0), (900, 2.0)] {
            let found = scale(chosen, 1920.0, 1080.0, false);
            assert!((found - expected).abs() < 0.001, "{chosen} : {found}");
        }
    }

    #[test]
    fn les_reglages_grandissent_moins() {
        for (width, height, expected) in [
            (800.0, 480.0, 1.0),
            (1920.0, 1080.0, 1.25),
            (3840.0, 2160.0, 1.5),
        ] {
            let found = scale(0, width, height, true);
            assert!((found - expected).abs() < 0.001, "{width} : {found}");
        }
        assert!((scale(110, 1920.0, 1080.0, true) - 1.1).abs() < 0.001);
    }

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
