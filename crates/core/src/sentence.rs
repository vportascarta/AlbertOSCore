use std::mem;

/// Longueur minimale d'une phrase : plus court, « M. » ou « 1. » couperait la voix.
const MIN: usize = 15;
/// Longueur à partir de laquelle un point-virgule ou un deux-points suffit à couper.
const LONG: usize = 60;
/// Longueur à partir de laquelle une virgule suffit : la voix ne doit pas attendre.
const VERY_LONG: usize = 110;

/// Découpe une réponse en phrases à mesure qu'elle arrive.
///
/// La synthèse peut ainsi commencer dès la première phrase, sans attendre la fin.
#[derive(Debug, Default)]
pub(crate) struct Sentences {
    pending: String,
}

impl Sentences {
    /// Ajoute du texte et rend les phrases devenues complètes.
    pub(crate) fn push(&mut self, part: &str) -> Vec<String> {
        self.pending.push_str(part);
        let mut ready = Vec::new();
        while let Some(end) = boundary(&self.pending) {
            let rest = self.pending.split_off(end);
            ready.extend(clean(&mem::replace(&mut self.pending, rest)));
        }
        ready
    }

    /// Rend ce qui reste, à la fin de la réponse.
    pub(crate) fn finish(&mut self) -> Option<String> {
        clean(&mem::take(&mut self.pending))
    }
}

/// Position juste après la première phrase complète.
///
/// Un signe n'est une fin que si un espace le suit : « 21.5 » reste entier, et un
/// signe en fin de texte attend la suite.
fn boundary(text: &str) -> Option<usize> {
    let mut letters = text.char_indices().peekable();
    let mut count = 0;
    while let Some((index, letter)) = letters.next() {
        count += 1;
        let end = index + letter.len_utf8();
        if letter == '\n' {
            return Some(end);
        }
        let enough = match letter {
            '.' | '!' | '?' | '…' => count >= MIN,
            ':' | ';' => count >= LONG,
            ',' => count >= VERY_LONG,
            _ => false,
        };
        if enough && letters.peek().is_some_and(|(_, next)| next.is_whitespace()) {
            return Some(end);
        }
    }
    None
}

/// Retire la mise en forme que la voix lirait ; rien si aucun mot ne reste.
fn clean(text: &str) -> Option<String> {
    let kept: String = text
        .chars()
        .filter(|letter| !matches!(letter, '*' | '#' | '`' | '_' | '|'))
        .collect();
    let words: Vec<&str> = kept.split_whitespace().collect();
    let sentence = words.join(" ");
    sentence
        .chars()
        .any(char::is_alphanumeric)
        .then_some(sentence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str, size: usize) -> Vec<String> {
        let mut sentences = Sentences::default();
        let letters: Vec<char> = text.chars().collect();
        let mut ready: Vec<String> = letters
            .chunks(size)
            .flat_map(|part| sentences.push(&part.iter().collect::<String>()))
            .collect();
        ready.extend(sentences.finish());
        ready
    }

    #[test]
    fn coupe_aux_fins_de_phrase() {
        let text = "Il fait 21.5 degrés au salon. M. Tremblay arrive bientôt !\n**Autre** chose ?";
        for size in [1, 3, 200] {
            assert_eq!(
                split(text, size),
                [
                    "Il fait 21.5 degrés au salon.",
                    "M. Tremblay arrive bientôt !",
                    "Autre chose ?"
                ],
                "morceaux de {size}"
            );
        }
        assert_eq!(split(" \n** --\n", 2).len(), 0);
    }

    #[test]
    fn une_longue_enumeration_n_attend_pas_le_point() {
        let text = "une phrase interminable, ".repeat(12);
        assert!(split(&text, 7).len() > 1);
    }
}
