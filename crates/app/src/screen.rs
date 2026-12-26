//! Allume et éteint l'écran de l'appareil.
//!
//! Un écran intégré a un rétroéclairage, que coupe le service privilégié : il se rallume
//! aussitôt. Un moniteur n'en a pas ; il se met en veille quand le signal vidéo s'arrête.

use std::time::Duration;

use albertos_i18n::tr;

use crate::helper::Helper;

/// Temps pendant lequel un écran intégré peut rester noir après son réveil.
const PANEL: Duration = Duration::from_millis(500);
/// Même chose pour un moniteur, qui doit d'abord retrouver le signal.
const MONITOR: Duration = Duration::from_secs(2);

/// Allume ou éteint l'écran.
pub fn light(on: bool) {
    if is_monitor() {
        signal(on);
        return;
    }
    let power = if on { "on" } else { "off" };
    if let Err(error) = Helper::default().ask("screen", &[("power", power)]) {
        tracing::warn!(%error, "{}", tr!("rétroéclairage inchangé"));
    }
}

/// Temps à ignorer les gestes après le réveil, le temps que l'image revienne.
#[must_use]
pub fn guard() -> Duration {
    if is_monitor() { MONITOR } else { PANEL }
}

#[cfg(feature = "device")]
fn is_monitor() -> bool {
    i_slint_backend_linuxkms::screen_is_external()
}

#[cfg(feature = "device")]
fn signal(on: bool) {
    i_slint_backend_linuxkms::set_screen_on(on);
}

/// En fenêtre, l'écran appartient au système de l'ordinateur.
#[cfg(not(feature = "device"))]
fn is_monitor() -> bool {
    false
}

#[cfg(not(feature = "device"))]
fn signal(_on: bool) {}
