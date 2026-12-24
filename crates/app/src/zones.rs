//! Fuseaux horaires, rangés par région pour être choisis du doigt.

use albertos_i18n::{mark, translate};
use jiff::tz;

/// Régions proposées, avec leur début dans la base de l'IANA.
const REGIONS: [(&str, &str); 9] = [
    (mark!("Amérique"), "America/"),
    (mark!("Europe"), "Europe/"),
    (mark!("Afrique"), "Africa/"),
    (mark!("Asie"), "Asia/"),
    (mark!("Océanie"), "Australia/"),
    (mark!("Pacifique"), "Pacific/"),
    (mark!("Atlantique"), "Atlantic/"),
    (mark!("Océan Indien"), "Indian/"),
    (mark!("Antarctique"), "Antarctica/"),
];

/// Noms des régions, dans la langue de l'appareil.
pub fn regions() -> impl Iterator<Item = &'static str> {
    REGIONS.iter().map(|(name, _)| translate(name))
}

/// Fuseaux d'une région : identifiant et nom de ville.
#[must_use]
pub fn cities(region: &str) -> Vec<(String, String)> {
    let Some((_, start)) = REGIONS.iter().find(|(name, _)| translate(name) == region) else {
        return Vec::new();
    };
    let mut cities: Vec<(String, String)> = tz::db()
        .available()
        .map(|zone| zone.as_str().to_owned())
        .filter(|zone| zone.starts_with(start))
        .map(|zone| {
            let city = city(&zone);
            (zone, city)
        })
        .collect();
    cities.sort_by(|(_, first), (_, second)| first.cmp(second));
    cities
}

/// Ville d'un fuseau, lisible : `America/Argentina/Buenos_Aires` devient
/// « Buenos Aires (Argentina) ».
#[must_use]
pub fn city(zone: &str) -> String {
    let parts: Vec<String> = zone.split('/').map(|part| part.replace('_', " ")).collect();
    match parts.as_slice() {
        [_, country, city] => format!("{city} ({country})"),
        [.., city] => city.clone(),
        [] => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_les_fuseaux() {
        assert_eq!(regions().count(), 9);
        let cities = cities("Amérique");
        assert!(cities.contains(&("America/Toronto".to_owned(), "Toronto".to_owned())));
        assert_eq!(
            city("America/Argentina/Buenos_Aires"),
            "Buenos Aires (Argentina)"
        );
        assert_eq!(super::cities("Nulle part"), []);
    }
}
