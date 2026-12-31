//! Nature de ce qu'un champ attend, et ce qu'on y accepte.

use albertos_host::Digits;
use jiff::civil::{Date, Time};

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
                let time = Time::new(hour.parse().ok()?, minute.parse().ok()?, 0, 0).ok()?;
                Some(time.strftime("%H:%M").to_string())
            }
            Self::Date => Some(text.parse::<Date>().ok()?.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (Nature::Date, "2027-02-29"),
        ];
        for (typed, text) in wrong {
            assert_eq!(typed.read(text), None, "{typed:?} {text}");
        }
    }
}
