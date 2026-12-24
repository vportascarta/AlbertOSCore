//! Dates en toutes lettres.

use jiff::ZonedDateTime;
use jiff::civil::Weekday;

/// Jour en français, comme « mercredi 23 décembre ».
#[must_use]
pub fn day(date: &ZonedDateTime) -> String {
    let day = match date.weekday() {
        Weekday::Monday => "lundi",
        Weekday::Tuesday => "mardi",
        Weekday::Wednesday => "mercredi",
        Weekday::Thursday => "jeudi",
        Weekday::Friday => "vendredi",
        Weekday::Saturday => "samedi",
        Weekday::Sunday => "dimanche",
    };
    let month = match date.month() {
        1 => "janvier",
        2 => "février",
        3 => "mars",
        4 => "avril",
        5 => "mai",
        6 => "juin",
        7 => "juillet",
        8 => "août",
        9 => "septembre",
        10 => "octobre",
        11 => "novembre",
        _ => "décembre",
    };
    format!("{day} {} {month}", date.day())
}

/// Moment passé ou à venir, vu de `now` : « aujourd'hui à 14:05 », « lundi 21 décembre à 9:30 ».
#[must_use]
pub fn moment(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let days = match (now.date() - then.date()).get_days() {
        0 if now.date() == then.date() => "aujourd’hui".to_owned(),
        1 if now.date().yesterday().is_ok_and(|date| date == then.date()) => "hier".to_owned(),
        -1 if now.date().tomorrow().is_ok_and(|date| date == then.date()) => "demain".to_owned(),
        _ if now.year() == then.year() => day(then),
        _ => format!("{} {}", day(then), then.year()),
    };
    format!("{days} à {}:{:02}", then.hour(), then.minute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn situe_un_moment() {
        let at = |text: &str| -> ZonedDateTime { format!("{text}[UTC]").parse().unwrap() };
        let now = at("2026-12-23T18:00");
        assert_eq!(moment(&at("2026-12-23T09:05"), &now), "aujourd’hui à 9:05");
        assert_eq!(moment(&at("2026-12-22T23:59"), &now), "hier à 23:59");
        assert_eq!(moment(&at("2026-12-24T07:00"), &now), "demain à 7:00");
        assert_eq!(
            moment(&at("2026-11-22T08:00"), &now),
            "dimanche 22 novembre à 8:00"
        );
        assert_eq!(
            moment(&at("2025-12-23T08:00"), &now),
            "mardi 23 décembre 2025 à 8:00"
        );
    }
}
