//! Allume et éteint l'écran de l'appareil.
//!
//! Un écran intégré a un rétroéclairage, que coupe le service privilégié : il se rallume
//! aussitôt. Un moniteur n'en a pas ; il se met en veille quand le signal vidéo s'arrête.

use std::time::Duration;

use albertos_core::Error;
use albertos_i18n::tr;

use crate::helper::Helper;

/// Temps pendant lequel un écran intégré peut rester noir après son réveil.
const PANEL: Duration = Duration::from_millis(500);
/// Même chose pour un moniteur, qui doit d'abord retrouver le signal.
const MONITOR: Duration = Duration::from_secs(2);

/// Luminosité la plus basse, en pour cent : l'écran doit rester lisible pour la remonter.
pub const DIMMEST: u8 = 10;

/// Règle la luminosité, en pour cent.
///
/// # Errors
///
/// Échoue si cet appareil ne règle pas son écran lui-même.
pub fn set_brightness(helper: &Helper, percent: u8) -> Result<(), Error> {
    let value = percent.clamp(DIMMEST, 100).to_string();
    helper.ask("brightness", &[("output", name()), ("value", &value)])
}

/// Demande la luminosité actuelle ; la réponse vient dans [`brightness`].
///
/// # Errors
///
/// Échoue si cet appareil ne règle pas son écran lui-même.
pub fn look_at_brightness(helper: &Helper) -> Result<(), Error> {
    helper.ask("brightness", &[("output", name())])
}

/// Dernière luminosité lue, en pour cent ; rien si l'écran ne se règle pas d'ici.
#[must_use]
pub fn brightness(helper: &Helper) -> Option<u8> {
    let value = helper.read("brightness").get("value").parse().ok()?;
    (value <= 100).then_some(value)
}

/// Ce que montre l'écran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    /// L'image, à sa luminosité.
    On,
    /// Un voile presque noir, et la luminosité au plus bas si l'écran la règle.
    Dim,
    /// Rien, et plus de signal vers un moniteur.
    Off,
}

/// Passe l'écran de `old` à `new`. `bright` est la luminosité à retrouver, si on la connaît.
pub fn turn(helper: &Helper, old: Light, new: Light, bright: Option<u8>) {
    if (old == Light::Off) != (new == Light::Off) {
        light(new != Light::Off);
    }
    if (old == Light::Dim) != (new == Light::Dim)
        && let Some(bright) = bright
    {
        let percent = if new == Light::Dim { DIMMEST } else { bright };
        if let Err(error) = set_brightness(helper, percent) {
            tracing::warn!(%error, "{}", tr!("luminosité inchangée"));
        }
    }
}

/// Allume ou éteint l'écran.
fn light(on: bool) {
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

#[cfg(feature = "device")]
fn name() -> &'static str {
    i_slint_backend_linuxkms::screen_name().unwrap_or_default()
}

/// En fenêtre, l'écran appartient au système de l'ordinateur.
#[cfg(not(feature = "device"))]
fn is_monitor() -> bool {
    false
}

#[cfg(not(feature = "device"))]
fn signal(_on: bool) {}

#[cfg(not(feature = "device"))]
fn name() -> &'static str {
    ""
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn regle_et_lit_la_luminosite() {
        let folder = tempfile::tempdir().unwrap();
        let helper = Helper::new(folder.path());
        set_brightness(&helper, 50).unwrap_err();
        assert_eq!(brightness(&helper), None);
        fs::create_dir(folder.path().join("requests")).unwrap();
        // Un écran noir ne pourrait plus se remonter.
        set_brightness(&helper, 0).unwrap();
        let asked = fs::read_to_string(folder.path().join("requests/brightness")).unwrap();
        assert_eq!(asked, "output=\nvalue=10\n");
        for (report, expected) in [
            ("value=\n", None),
            ("value=70\n", Some(70)),
            ("value=900\n", None),
        ] {
            fs::write(folder.path().join("brightness"), report).unwrap();
            assert_eq!(brightness(&helper), expected, "{report}");
        }
    }
}
