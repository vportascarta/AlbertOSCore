//! Nature de ce qu'un champ attend, ce qu'on y accepte, et ce que fait chaque touche.

use albertos_host::Digits;
use albertos_i18n::{decimal, language, tr};
use albertos_ui::{Day, FieldKind, Logic, MainWindow, Month};
use jiff::civil::{Date, Time, Weekday};
use jiff::{ToSpan, ZonedDateTime};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::dates;

/// Chiffres d'un nombre, au plus.
const LONGEST: usize = 15;
/// Jours montrés : six semaines, pour que les mois aient la même hauteur.
const SHOWN: i32 = 42;

/// Ce qu'un champ attend : le clavier de l'écran et celui d'un téléphone s'y adaptent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Nature {
    /// N'importe quel texte.
    #[default]
    Text,
    /// Adresse web, IP ou courriel.
    Address,
    /// Nombre, entier et positif sauf mention contraire.
    Number(Digits),
    /// Heure, comme `08:45`.
    Time,
    /// Jour, comme `2027-01-14`.
    Date,
}

impl Nature {
    /// Nombre entier, sans signe.
    pub(crate) const COUNT: Self = Self::Number(Digits {
        decimal: false,
        negative: false,
    });

    /// Nom donné à la page que remplit un téléphone.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Address => "url",
            Self::Number(_) => "number",
            Self::Time => "time",
            Self::Date => "date",
        }
    }

    /// Le même, pour l'écran.
    pub(crate) fn kind(self) -> FieldKind {
        match self {
            Self::Text => FieldKind::Text,
            Self::Address => FieldKind::Address,
            Self::Number(_) => FieldKind::Number,
            Self::Time => FieldKind::Time,
            Self::Date => FieldKind::Date,
        }
    }

    /// Ce qu'il accepte, si c'est un nombre.
    pub(crate) fn digits(self) -> Digits {
        match self {
            Self::Number(digits) => digits,
            _ => Digits::default(),
        }
    }

    /// `text` sous la forme enregistrée, ou rien s'il ne convient pas. Un champ peut rester vide.
    pub(crate) fn read(self, text: &str) -> Option<String> {
        let text = text.trim();
        if text.is_empty() {
            return Some(String::new());
        }
        match self {
            Self::Text | Self::Address => Some(text.to_owned()),
            Self::Number(Digits { decimal, negative }) => {
                let text = text.replace(',', ".").replace('−', "-");
                let digits = text.strip_prefix('-').filter(|_| negative);
                let digits = digits.unwrap_or(&text);
                let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
                let good = |part: &str| {
                    !part.is_empty() && part.chars().all(|letter| letter.is_ascii_digit())
                };
                let fits = good(whole) && good(part) && (decimal || !digits.contains('.'));
                fits.then_some(text)
            }
            Self::Time => {
                // `Time` prend aussi des secondes et des fractions.
                let (hour, minute) = text.split_once(':')?;
                // `7:3` n'est peut-être pas fini.
                let minute = Some(minute).filter(|minute| minute.len() == 2)?;
                let time = Time::new(hour.parse().ok()?, minute.parse().ok()?, 0, 0).ok()?;
                Some(time.strftime("%H:%M").to_string())
            }
            Self::Date => Some(text.parse::<Date>().ok()?.to_string()),
        }
    }
}

/// Relie la saisie de l'écran.
pub fn connect(window: &MainWindow) {
    let logic = window.global::<Logic>();
    logic.on_entry_shown(|kind, text| shown(kind, &text).into());
    logic.on_entry_ready(|kind, text| {
        let nature = match kind {
            FieldKind::Time => Nature::Time,
            // Ses touches n'ont laissé passer que ce que le champ accepte.
            _ => Nature::Number(Digits {
                decimal: true,
                negative: true,
            }),
        };
        nature.read(&text).is_some()
    });
    logic.on_entry_key(|kind, decimal, negative, text, key| match kind {
        FieldKind::Time => time_key(&text, &key).into(),
        _ => number_key(Digits { decimal, negative }, &text, &key).into(),
    });
    logic.on_month(|date, shift| {
        let today = ZonedDateTime::now().date();
        let chosen = date.parse().ok();
        month(chosen, chosen.unwrap_or(today), shift, today)
    });
    logic.on_day_from_today(|days| {
        let today = ZonedDateTime::now().date();
        today.saturating_add(days.days()).to_string().into()
    });
}

/// `text` tel qu'on le lit dans la langue de l'appareil.
fn shown(kind: FieldKind, text: &str) -> String {
    match (kind, text.parse::<Date>()) {
        (FieldKind::Number, _) => decimal(text).replace('-', "−"),
        (FieldKind::Date, Ok(date)) => {
            tr!("{day} {year}", day = dates::civil(date), year = date.year())
        }
        _ => text.to_owned(),
    }
}

/// Nombre après une touche.
fn number_key(accepts: Digits, text: &str, key: &str) -> String {
    let (sign, digits) = text
        .strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest));
    let many = digits.chars().filter(char::is_ascii_digit).count() >= LONGEST;
    let (sign, digits) = match key {
        // Le signe s'en va en dernier.
        "back" if digits.is_empty() => ("", String::new()),
        "back" => {
            let mut digits = digits.to_owned();
            digits.pop();
            (sign, digits)
        }
        "-" if accepts.negative => (if sign.is_empty() { "-" } else { "" }, digits.to_owned()),
        "." if accepts.decimal && !digits.contains('.') => {
            let whole = if digits.is_empty() { "0" } else { digits };
            (sign, format!("{whole}."))
        }
        "-" | "." => return text.to_owned(),
        _ if many => return text.to_owned(),
        _ if digits == "0" => (sign, key.to_owned()),
        _ => (sign, format!("{digits}{key}")),
    };
    format!("{sign}{digits}")
}

/// Heure après une touche : les deux points se mettent seuls, et `7:` devient `07:`. Une heure
/// complète laisse la place à la suivante.
fn time_key(text: &str, key: &str) -> String {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let write = |digits: &str| match digits.split_at_checked(2) {
        Some((hour, minute)) => format!("{hour}:{minute}"),
        None => digits.to_owned(),
    };
    match (key, digits.len()) {
        ("back", 0) => String::new(),
        // Un point de moins laisserait l'heure telle quelle.
        ("back", count) => {
            let kept = &digits[..count - 1];
            if kept.len() == 2 {
                format!("{kept}:")
            } else {
                write(kept)
            }
        }
        (":", 1) => format!("0{digits}:"),
        (":", _) => text.to_owned(),
        (_, 0 | 4) if key > "2" => format!("0{key}:"),
        (_, 0 | 4) => key.to_owned(),
        (_, 1) if digits == "2" && key > "3" => text.to_owned(),
        (_, 2) if key > "5" => text.to_owned(),
        _ => write(&format!("{digits}{key}")),
    }
}

/// Mois à `shift` mois de `from`, où `chosen` est choisi.
fn month(chosen: Option<Date>, from: Date, shift: i32, today: Date) -> Month {
    let first = from.first_of_month().saturating_add(shift.months());
    // En anglais et en portugais, la semaine commence le dimanche.
    let start = match language().code() {
        "en" | "pt" => Weekday::Sunday,
        _ => Weekday::Monday,
    };
    let before = i32::from(first.weekday().since(start));
    let days = (0..SHOWN).map(|place| {
        let date = first.saturating_add((place - before).days());
        if date.month() != first.month() || date.year() != first.year() {
            return Day::default();
        }
        Day {
            date: date.to_string().into(),
            number: date.day().to_string().into(),
            name: shown(FieldKind::Date, &date.to_string()).into(),
            chosen: chosen == Some(date),
            today: date == today,
        }
    });
    let weekdays = start.cycle_forward().take(7).map(|day| {
        let short: String = dates::weekday(day).chars().take(3).collect();
        SharedString::from(short)
    });
    Month {
        title: format!("{} {}", dates::month(first.month()), first.year()).into(),
        weekdays: ModelRc::new(weekdays.collect::<VecModel<_>>()),
        days: ModelRc::new(days.collect::<VecModel<_>>()),
    }
}

#[cfg(test)]
mod tests {
    use slint::Model;

    use super::*;

    #[test]
    fn les_touches_ecrivent_un_nombre() {
        let all = Digits {
            decimal: true,
            negative: true,
        };
        let press = |accepts, keys: &[&str]| {
            let start = String::new();
            keys.iter()
                .fold(start, |text, key| number_key(accepts, &text, key))
        };
        assert_eq!(press(all, &["-", "1", ".", "5"]), "-1.5");
        assert_eq!(press(all, &[".", "2", ".", "5"]), "0.25");
        assert_eq!(press(all, &["1", "-", "-", "-"]), "-1");
        assert_eq!(press(all, &["-", "1", "back", "back", "back"]), "");
        assert_eq!(press(Digits::default(), &["-", "0", "8", ".", "0"]), "80");
        assert_eq!(press(all, &["9"; 20]).len(), LONGEST);
    }

    #[test]
    fn les_touches_ecrivent_une_heure() {
        let press = |start: &str, keys: &[&str]| {
            let start = start.to_owned();
            keys.iter().fold(start, |text, key| time_key(&text, key))
        };
        assert_eq!(press("", &["7", "3", "0"]), "07:30");
        assert_eq!(press("", &["1", ":", "0", "5"]), "01:05");
        assert_eq!(press("", &["2", "4", "3", "9", "5", "9"]), "23:59");
        assert_eq!(press("07:30", &["1"]), "1");
        assert_eq!(press("07:30", &["back"]), "07:3");
        assert_eq!(press("07:30", &["back", "back"]), "07:");
        assert_eq!(press("07:30", &["back"; 6]), "");
    }

    #[test]
    fn un_mois_a_ses_jours_a_leur_place() {
        let today = "2027-01-14".parse().unwrap();
        let january = month(None, today, 0, today);
        assert_eq!(january.title, "janvier 2027");
        assert_eq!(january.weekdays.row_data(0).unwrap(), "lun");
        // Le 1er est un vendredi.
        let first = january.days.row_data(4).unwrap();
        assert_eq!((first.number.as_str(), first.today), ("1", false));
        assert_eq!(first.name, "vendredi 1 janvier 2027");
        assert_eq!(january.days.row_data(3).unwrap(), Day::default());
        assert!(january.days.row_data(17).unwrap().today);
        let february = month(Some(today), "2027-01-31".parse().unwrap(), 1, today);
        assert_eq!(
            february
                .days
                .iter()
                .filter(|day| !day.date.is_empty())
                .count(),
            28
        );
        assert_eq!(month(None, today, -13, today).title, "décembre 2025");
    }

    #[test]
    fn un_champ_n_accepte_que_sa_nature() {
        let number = |decimal, negative| Nature::Number(Digits { decimal, negative });
        let good = [
            (Nature::Text, " bonjour ", "bonjour"),
            (Nature::Text, "", ""),
            (number(false, false), "8123", "8123"),
            (number(true, true), "−1,5", "-1.5"),
            (number(true, false), "0.25", "0.25"),
            (Nature::Time, "7:05", "07:05"),
            (Nature::Time, "", ""),
            (Nature::Date, "2028-02-29", "2028-02-29"),
        ];
        for (typed, text, kept) in good {
            assert_eq!(typed.read(text).as_deref(), Some(kept), "{typed:?} {text}");
        }
        let wrong = [
            (number(false, false), "-1"),
            (number(false, true), "1,5"),
            (number(true, true), "1,2,3"),
            (number(true, true), "inf"),
            (number(true, true), "-"),
            (Nature::Time, "24:00"),
            (Nature::Time, "8h30"),
            (Nature::Time, "07:3"),
            (Nature::Date, "2027-02-29"),
        ];
        for (typed, text) in wrong {
            assert_eq!(typed.read(text), None, "{typed:?} {text}");
        }
    }
}
