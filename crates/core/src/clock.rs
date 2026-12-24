//! Heure locale, dans le fuseau choisi sur l'appareil.
//!
//! La racine est en lecture seule : le fuseau du système ne change pas. Tout ce qui
//! montre ou dit l'heure passe donc par ici.

use std::sync::{PoisonError, RwLock};

use albertos_i18n::tr;
use jiff::ZonedDateTime;
use jiff::tz::TimeZone;

use crate::Error;

static ZONE: RwLock<Option<TimeZone>> = RwLock::new(None);

/// Choisit le fuseau, comme `America/Toronto` ; vide, celui du système.
///
/// # Errors
///
/// Échoue si le fuseau est inconnu ; le précédent reste alors en vigueur.
pub fn set_zone(name: &str) -> Result<(), Error> {
    let zone = if name.is_empty() {
        None
    } else {
        let zone = TimeZone::get(name)
            .map_err(|error| Error::config(tr!("Fuseau horaire inconnu")).with_source(error))?;
        Some(zone)
    };
    *ZONE.write().unwrap_or_else(PoisonError::into_inner) = zone;
    Ok(())
}

/// Date et heure actuelles dans le fuseau choisi.
#[must_use]
pub fn now() -> ZonedDateTime {
    let now = ZonedDateTime::now();
    match &*ZONE.read().unwrap_or_else(PoisonError::into_inner) {
        Some(zone) => now.with_time_zone(zone.clone()),
        None => now,
    }
}

/// Nom IANA du fuseau en vigueur.
#[must_use]
pub fn zone_name() -> String {
    if let Some(name) = now().time_zone().iana_name() {
        return name.to_owned();
    }
    // `/etc/localtime` peut ne pas dire son nom ; Debian et Buildroot l'écrivent à côté.
    std::fs::read_to_string("/etc/timezone")
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| TimeZone::get(name).is_ok())
        .unwrap_or_else(|| "UTC".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suit_le_fuseau_choisi() {
        set_zone("Asia/Tokyo").unwrap();
        assert_eq!(now().offset().seconds(), 9 * 3_600);
        set_zone("Mars/Olympus").unwrap_err();
        assert_eq!(now().offset().seconds(), 9 * 3_600);
        set_zone("").unwrap();
    }
}
