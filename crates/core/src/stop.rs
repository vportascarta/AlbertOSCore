//! Reconnaît, dans une phrase transcrite, la demande de faire taire une sonnerie.
//!
//! Les langues de l'appareil sont toutes essayées : on dit « stop » ou « basta » sans penser
//! au réglage. Se tromper coûte peu, la phrase n'étant lue que pendant qu'un minuteur sonne.

use crate::database::fold;

/// Mots qui arrêtent, sans accent ni majuscule.
const WORDS: &[&str] = &[
    // Compris partout.
    "stop", "stopp", "stoppe", "stopper", "stops", "silence", // Français.
    "arret", "arrete", "arreter", "arretes", "arretez", "assez", "chut", "coupe", "couper",
    "coupez", "eteindre", "eteins", "eteint", "suffit", "annule", "annuler", "termine", "fini",
    // Anglais.
    "cancel", "dismiss", "enough", "quiet", "shush", "mute", "end", // Espagnol.
    "alto", "apaga", "apagalo", "apagar", "basta", "calla", "callate", "cancela", "cancelar",
    "deten", "detener", "detenlo", "detente", "para", "parar", "paralo", "silencio",
    // Italien.
    "annulla", "ferma", "fermalo", "fermare", "fermati", "silenzio", "smetti", "smettila", "spegni",
    "spegnilo", "zitto", "zitta", // Portugais.
    "cala", "chega", "desliga", "desligar", "desligue", "pare", "parem",
];
/// Suites de mots dont aucun ne suffit seul.
const PHRASES: &[&str] = &[
    "c'est bon",
    "ca suffit",
    "tais toi",
    "taisez vous",
    "la ferme",
    "shut up",
    "shut off",
    "turn off",
    "turn it off",
    "that's enough",
    "be quiet",
    "ya esta",
    "va bene cosi",
    "ja chega",
    "esta bom",
];
/// Ce qui demande le contraire.
const UNLESS: &[&str] = &["pas", "jamais", "not", "don't", "dont", "never"];
/// Au-delà, on parle d'autre chose.
const LONGEST: usize = 8;

/// Vrai si `text` demande d'arrêter ce qui sonne.
pub(crate) fn is_stop(text: &str) -> bool {
    let text = fold(text);
    let words: Vec<&str> = text
        .split(|letter: char| !letter.is_alphanumeric() && letter != '\'')
        .map(|word| word.trim_matches('\''))
        .filter(|word| !word.is_empty())
        .collect();
    if words.len() > LONGEST || words.iter().any(|word| UNLESS.contains(word)) {
        return false;
    }
    // « l'arrête » et « n'arrête » : le mot suit l'apostrophe.
    let named = |word: &&str| {
        let last = word.rsplit('\'').next().unwrap_or(word);
        WORDS.contains(word) || WORDS.contains(&last)
    };
    let spaced = format!(" {} ", words.join(" "));
    words.iter().any(named)
        || PHRASES
            .iter()
            .any(|phrase| spaced.contains(&format!(" {phrase} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dans_les_cinq_langues() {
        for text in [
            "Stop.",
            "STOP !",
            "Arrête !",
            "Arrêt.",
            "Arrête le minuteur, s'il te plaît.",
            "Ça suffit.",
            "Tais-toi !",
            "C'est bon.",
            "Coupe la sonnerie",
            "OK Albert, stop.",
            "Enough!",
            "Turn it off.",
            "Shut up",
            "Cancel the timer.",
            "¡Para!",
            "¡Basta ya!",
            "Silencio, por favor.",
            "Apaga la alarma.",
            "Fermati!",
            "Spegni il timer.",
            "Smettila!",
            "Pare!",
            "Desliga o alarme.",
            "Já chega.",
        ] {
            assert!(is_stop(text), "{text}");
        }
    }

    #[test]
    fn laisse_sonner_le_reste() {
        for text in [
            "",
            "...",
            "Bonjour.",
            "N'arrête pas !",
            "Don't stop.",
            "Les pâtes sont prêtes ?",
            "Ajoute cinq minutes.",
            "Quel temps fait-il ?",
            "What time is it?",
            "OK Albert.",
            "Je crois que le facteur va passer avant que la réunion soit finie, on arrête là.",
        ] {
            assert!(!is_stop(text), "{text}");
        }
    }
}
