//! Données abîmées au hasard, pour les essais de ce qui lit l'extérieur.
//!
//! Rust ne laisse pas une donnée devenir du code, mais une lecture imprudente arrête le programme.
//! Le hasard est toujours le même : un échec se rejoue. `ALBERTOS_ACHARNE=60` donne une minute à
//! chaque essai, au lieu d'une seconde.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// Plus long que ce que l'on garde d'un paquet.
const LONGEST: usize = 64 * 1024;
/// Nombres où les calculs débordent.
const EDGES: [u32; 8] = [0, 1, 0x7F, 0xFF, 0x7FFF, 0xFFFF, 0x7FFF_FFFF, u32::MAX];
/// Morceaux qui ont un sens pour quelqu'un.
const WORDS: [&str; 16] = [
    "\0", "\r\n\r\n", "\"", "\\u0000", "{", "[[[[[[[[", "}", "<a>", "</", "&#0;", "%", "../", "é",
    "\u{202e}", "-1", "1e999",
];

/// Hasard reproductible (xorshift).
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Un nombre plus petit que `most`, ou zéro.
    fn below(&mut self, most: usize) -> usize {
        let most = u64::try_from(most.max(1)).unwrap_or(1);
        usize::try_from(self.next() % most).unwrap_or(0)
    }

    fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[3]
    }

    /// Abîme `bytes` une fois.
    fn spoil(&mut self, bytes: &mut Vec<u8>, seeds: &[&[u8]]) {
        let at = self.below(bytes.len() + 1);
        let end = (at + self.below(32)).min(bytes.len());
        match self.below(9) {
            0 => bytes.truncate(at),
            1 => drop(bytes.drain(at..end)),
            2 => {
                let again = bytes[at..end].to_vec();
                bytes.splice(at..at, again);
            }
            3 => {
                let word = WORDS[self.below(WORDS.len())];
                bytes.splice(at..at, word.bytes());
            }
            4 => {
                let edge = EDGES[self.below(EDGES.len())];
                let size = [1, 2, 4][self.below(3)];
                let edge = if self.below(2) == 0 {
                    edge.to_le_bytes()
                } else {
                    edge.to_be_bytes()
                };
                for (place, byte) in bytes.iter_mut().skip(at).zip(edge).take(size) {
                    *place = byte;
                }
            }
            5 => {
                let other = seeds[self.below(seeds.len())];
                bytes.truncate(at);
                bytes.extend(&other[self.below(other.len())..]);
            }
            6 => bytes.insert(at, self.byte()),
            _ => {
                if let Some(place) = bytes.get_mut(at) {
                    *place = if self.below(2) == 0 {
                        self.byte()
                    } else {
                        *place ^ (1 << self.below(8))
                    };
                }
            }
        }
        bytes.truncate(LONGEST);
    }
}

/// Donne à `eat` des versions abîmées de `seeds`, et de purs hasards, jusqu'à la fin du temps.
///
/// # Panics
///
/// Dès que `eat` panique, avec la donnée en cause, ou s'il met plus de deux secondes.
pub fn feed(seeds: &[&[u8]], eat: impl Fn(&[u8])) {
    let seconds = std::env::var("ALBERTOS_ACHARNE").ok();
    let seconds = seconds.and_then(|text| text.parse().ok()).unwrap_or(1);
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut chance = Chance(0x5DEE_CE66_D1CE_B00B);
    let mut round = 0_usize;
    while Instant::now() < end {
        let mut bytes = match seeds.get(round % (seeds.len() + 1)) {
            Some(seed) => seed.to_vec(),
            None => (0..chance.below(512)).map(|_| chance.byte()).collect(),
        };
        // Les premières passent intactes.
        if round >= seeds.len() && !seeds.is_empty() {
            for _ in 0..=chance.below(6) {
                chance.spoil(&mut bytes, seeds);
            }
        }
        round += 1;
        let start = Instant::now();
        let done = catch_unwind(AssertUnwindSafe(|| eat(&bytes)));
        assert!(done.is_ok(), "donnée {round} : {}", bytes.escape_ascii());
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "donnée {round}, trop lente : {}",
            bytes.escape_ascii()
        );
    }
}

/// Même chose pour ce qui lit du texte.
///
/// # Panics
///
/// Comme [`feed`].
pub fn feed_text(seeds: &[&str], eat: impl Fn(&str)) {
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    feed(&seeds, |bytes| eat(&String::from_utf8_lossy(bytes)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouve_une_lecture_imprudente() {
        let careless = catch_unwind(|| {
            feed(&[b"\x03abc"], |bytes| {
                if let Some(size) = bytes.first() {
                    drop(bytes[1..=usize::from(*size)].to_vec());
                }
            });
        });
        careless.unwrap_err();
        feed(&[b"\x03abc"], |bytes| assert!(bytes.len() <= LONGEST));
    }
}
