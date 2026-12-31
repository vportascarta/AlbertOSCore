//! Sons de l'appareil, embarqués dans le programme.

use wyoming::AudioFormat;

use crate::voice::Lane;

/// Son à jouer selon ce qui arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// Un minuteur est terminé ; revient jusqu'à ce qu'on l'arrête.
    Alarm,
    /// Un rappel arrive, ou une tâche a quelque chose à signaler.
    Notification,
    /// Une demande ou un bouton a échoué.
    Error,
    /// À la personne de parler : une écoute commence, ou recommence.
    Listen,
    /// L'assistant réfléchit ; revient tant que la réponse n'est pas là.
    Thinking,
    /// Une action est faite.
    Success,
    /// La personne arrête une conversation, ou annule une action.
    Cancel,
}

impl Sound {
    /// Voie où il se joue.
    pub(crate) fn lane(self) -> Lane {
        if self == Self::Alarm {
            Lane::Alarm
        } else {
            Lane::Notice
        }
    }

    fn file(self) -> &'static [u8] {
        match self {
            Self::Alarm => include_bytes!("../sounds/alarm.wav"),
            Self::Notification => include_bytes!("../sounds/notification.wav"),
            Self::Error => include_bytes!("../sounds/error.wav"),
            Self::Listen => include_bytes!("../sounds/listen.wav"),
            Self::Thinking => include_bytes!("../sounds/thinking.wav"),
            Self::Success => include_bytes!("../sounds/success.wav"),
            Self::Cancel => include_bytes!("../sounds/cancel.wav"),
        }
    }

    /// Format et échantillons ; rien si le fichier n'est pas un WAV non compressé.
    pub(crate) fn samples(self) -> Option<(AudioFormat, Vec<u8>)> {
        read(self.file())
    }
}

/// Lit un fichier WAV : des blocs nommés, dont `fmt ` puis `data`.
fn read(file: &[u8]) -> Option<(AudioFormat, Vec<u8>)> {
    let mut rest = file.strip_prefix(b"RIFF")?.get(8..)?;
    let short = |bytes: &[u8]| Some(u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?));
    let long = |bytes: &[u8]| Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?));
    let mut format = None;
    while rest.len() >= 8 {
        let name = &rest[..4];
        let length = usize::try_from(long(&rest[4..])?).ok()?;
        // Un enregistreur interrompu annonce parfois plus que ce qu'il a écrit.
        let content = &rest[8..rest.len().min(8 + length)];
        match name {
            b"fmt " => {
                // 1 : échantillons PCM, sans compression.
                if short(content)? != 1 {
                    return None;
                }
                format = Some(AudioFormat {
                    channels: short(content.get(2..)?)?,
                    rate: long(content.get(4..)?)?,
                    width: short(content.get(14..)?)? / 8,
                });
            }
            b"data" => return Some((format?, content.to_vec())),
            _ => {}
        }
        // Les blocs sont alignés sur deux octets.
        rest = rest.get(8 + length + length % 2..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_wav_piege_ne_l_arrete_pas() {
        let good = include_bytes!("../sounds/listen.wav");
        albertos_hostile::feed(&[&good[..200]], |file| drop(read(file)));
    }

    #[test]
    fn chaque_son_se_lit() {
        for sound in [
            Sound::Alarm,
            Sound::Notification,
            Sound::Error,
            Sound::Listen,
            Sound::Thinking,
            Sound::Success,
            Sound::Cancel,
        ] {
            let (format, samples) = sound.samples().unwrap();
            assert_eq!((format.rate, format.width, format.channels), (44_100, 2, 1));
            let tenths = samples.len() / (4_410 * 2);
            assert!((3..50).contains(&tenths), "{sound:?} : {tenths} dixièmes");
            // Une écoute n'attend pas la fin d'un long carillon.
            assert!(sound != Sound::Listen || tenths < 5);
        }
    }

    #[test]
    fn un_fichier_abime_ne_joue_rien() {
        let file = Sound::Error.file();
        for wrong in [&b""[..], b"RIFF", &file[..30], b"OggS0000WAVE"] {
            assert!(read(wrong).is_none());
        }
        assert!(read(&file[..2_000]).is_some());
    }
}
