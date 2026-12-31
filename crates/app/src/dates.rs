//! Dates en toutes lettres.

use albertos_i18n::tr;
use jiff::ZonedDateTime;
use jiff::civil::{Date, Weekday};

/// Jour de la semaine, en toutes lettres.
pub(crate) fn weekday(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => tr!("lundi"),
        Weekday::Tuesday => tr!("mardi"),
        Weekday::Wednesday => tr!("mercredi"),
        Weekday::Thursday => tr!("jeudi"),
        Weekday::Friday => tr!("vendredi"),
        Weekday::Saturday => tr!("samedi"),
        Weekday::Sunday => tr!("dimanche"),
    }
}

/// Mois de 1 à 12, en toutes lettres.
pub(crate) fn month(number: i8) -> &'static str {
    match number {
        1 => tr!("janvier"),
        2 => tr!("février"),
        3 => tr!("mars"),
        4 => tr!("avril"),
        5 => tr!("mai"),
        6 => tr!("juin"),
        7 => tr!("juillet"),
        8 => tr!("août"),
        9 => tr!("septembre"),
        10 => tr!("octobre"),
        11 => tr!("novembre"),
        _ => tr!("décembre"),
    }
}

/// Jour dans la langue de l'appareil, comme « mercredi 23 décembre ».
#[must_use]
pub fn day(date: &ZonedDateTime) -> String {
    civil(date.date())
}

/// Le même, sans fuseau.
pub(crate) fn civil(date: Date) -> String {
    let (weekday, month) = (weekday(date.weekday()), month(date.month()));
    tr!("{weekday} {day} {month}", weekday, day = date.day(), month)
}

/// Moment passé ou à venir, vu de `now` : « aujourd'hui à 14:05 », « lundi 21 décembre à 9:30 ».
#[must_use]
pub fn moment(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let days = match (now.date() - then.date()).get_days() {
        0 if now.date() == then.date() => tr!("aujourd’hui").to_owned(),
        1 if now.date().yesterday().is_ok_and(|date| date == then.date()) => tr!("hier").to_owned(),
        -1 if now.date().tomorrow().is_ok_and(|date| date == then.date()) => {
            tr!("demain").to_owned()
        }
        _ if now.year() == then.year() => day(then),
        _ => tr!("{day} {year}", day = day(then), year = then.year()),
    };
    tr!(
        "{day} à {time}",
        day = days,
        time = format_args!("{}:{:02}", then.hour(), then.minute())
    )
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
