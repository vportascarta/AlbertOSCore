//! Messages échangés avec `albertos-engines`, le programme qui fait tourner les moteurs
//! vocaux de l'appareil.
//!
//! Les deux se parlent par une paire de sockets que personne d'autre ne voit. Un message
//! est fait de deux longueurs, d'un en-tête JSON et d'octets de son. Chaque travail a son
//! numéro : écouter le mot de réveil n'empêche pas de parler.

pub mod media;

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Fréquence du son envoyé aux moteurs : 16 kHz, 16 bits, mono.
pub const RATE: u32 = 16_000;
/// En-tête le plus long : un texte à lire y tient largement.
const MOST_HEADER: u32 = 1024 * 1024;
/// Son le plus long dans un message.
const MOST_SOUND: u32 = 16 * 1024 * 1024;

/// Modèles à faire tourner ; absents, l'usage est éteint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Models {
    /// Dossier du modèle de transcription.
    pub speech: Option<PathBuf>,
    /// Dossier de chaque voix, par son nom.
    pub voices: BTreeMap<String, PathBuf>,
    /// Dossier des deux modèles communs à tous les mots de réveil.
    pub wake: Option<PathBuf>,
    /// Fichier de chaque mot de réveil, par son nom.
    pub words: BTreeMap<String, PathBuf>,
}

/// Demande faite aux moteurs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "kebab-case")]
pub enum Ask {
    /// Premier message : ce qu'il faut charger.
    Open(Models),
    /// Commence une transcription ; le son suit.
    Transcribe,
    /// Commence l'écoute de ces mots, ou de tous si la liste est vide ; le son suit.
    Listen {
        /// Noms des mots.
        words: Vec<String>,
    },
    /// Lit un texte.
    Speak {
        /// Texte d'une phrase ou plus.
        text: String,
        /// Nom de la voix.
        voice: String,
    },
    /// Suite du son, à [`RATE`].
    Sound,
    /// Le son est complet.
    End,
    /// Le résultat n'intéresse plus personne.
    Cancel,
}

/// Réponse des moteurs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "kebab-case")]
pub enum Reply {
    /// Texte entendu ; fin du travail.
    Text {
        /// Ce qui a été compris.
        text: String,
    },
    /// Morceau de voix, en 16 bits mono.
    Sound {
        /// Échantillons par seconde.
        rate: u32,
    },
    /// Mot de réveil entendu ; fin du travail.
    Heard {
        /// Nom du mot.
        word: String,
    },
    /// Fin du travail, sans rien d'autre à dire.
    Done,
    /// Le travail a échoué.
    Failed {
        /// Détail, pour le journal.
        detail: String,
    },
}

/// Un message, avec le numéro de son travail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message<T> {
    /// Travail concerné.
    pub job: u64,
    /// Contenu.
    #[serde(flatten)]
    pub body: T,
    /// Son qui l'accompagne.
    #[serde(skip)]
    pub sound: Vec<u8>,
}

impl<T: Serialize> Message<T> {
    /// Octets du message.
    ///
    /// # Errors
    ///
    /// Échoue s'il dépasse les tailles permises.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let header = serde_json::to_vec(self)?;
        let size = |bytes: &[u8], most| {
            let size = u32::try_from(bytes.len()).ok().filter(|size| *size <= most);
            size.ok_or_else(|| Error::new(ErrorKind::InvalidData, "message trop long"))
        };
        let mut bytes = Vec::with_capacity(8 + header.len() + self.sound.len());
        bytes.extend(size(&header, MOST_HEADER)?.to_le_bytes());
        bytes.extend(size(&self.sound, MOST_SOUND)?.to_le_bytes());
        bytes.extend(header);
        bytes.extend(&self.sound);
        Ok(bytes)
    }

    /// Écrit le message d'un bloc.
    ///
    /// # Errors
    ///
    /// Échoue s'il est trop long ou si l'autre bout est fermé.
    pub fn write(&self, to: &mut impl Write) -> Result<()> {
        to.write_all(&self.encode()?)?;
        to.flush()
    }
}

/// Longueurs de l'en-tête et du son, lues dans les huit premiers octets.
///
/// # Errors
///
/// Échoue si elles dépassent les tailles permises.
pub fn sizes(start: [u8; 8]) -> Result<(usize, usize)> {
    let both = u64::from_le_bytes(start);
    let half = |value: u64| u32::try_from(value & 0xFFFF_FFFF).unwrap_or(u32::MAX);
    let (header, sound) = (half(both), half(both >> 32));
    if header > MOST_HEADER || sound > MOST_SOUND {
        return Err(Error::new(ErrorKind::InvalidData, "message trop long"));
    }
    let size = |size| usize::try_from(size).map_err(Error::other);
    Ok((size(header)?, size(sound)?))
}

/// Assemble un message à partir de son en-tête et de son son.
///
/// # Errors
///
/// Échoue si l'en-tête est illisible.
pub fn decode<T: DeserializeOwned>(header: &[u8], sound: Vec<u8>) -> Result<Message<T>> {
    let mut message: Message<T> = serde_json::from_slice(header)?;
    message.sound = sound;
    Ok(message)
}

/// Lit un message ; rien si l'autre bout s'est fermé entre deux.
///
/// # Errors
///
/// Échoue si le message est coupé ou illisible.
pub fn read<T: DeserializeOwned>(from: &mut impl Read) -> Result<Option<Message<T>>> {
    let mut start = [0; 8];
    match from.read_exact(&mut start) {
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        result => result?,
    }
    let (header, sound) = sizes(start)?;
    let (mut header, mut sound) = (vec![0; header], vec![0; sound]);
    from.read_exact(&mut header)?;
    from.read_exact(&mut sound)?;
    decode(&header, sound).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_message_piege_ne_l_arrete_pas() {
        let body = Reply::Text {
            text: "Déjà".to_owned(),
        };
        let sound = vec![7; 40];
        let good = Message {
            job: 3,
            body,
            sound,
        }
        .encode()
        .unwrap();
        albertos_hostile::feed(&[&good, b"\xff\xff\xff\xff\xff\xff\xff\xff"], |wire| {
            drop(read::<Reply>(&mut &*wire));
            drop(read::<Ask>(&mut &*wire));
        });
    }

    #[test]
    fn aller_retour() {
        let asks = [
            Ask::Open(Models {
                speech: Some("/data/modele".into()),
                ..Models::default()
            }),
            Ask::Speak {
                text: "Déjà l’été ?".to_owned(),
                voice: "siwis".to_owned(),
            },
            Ask::Sound,
            Ask::Cancel,
        ];
        let mut wire = Vec::new();
        for (job, body) in (0..).zip(asks.clone()) {
            let sound = vec![7; usize::try_from(job).unwrap() * 3];
            Message { job, body, sound }.write(&mut wire).unwrap();
        }
        let mut rest = wire.as_slice();
        for (job, body) in (0..).zip(asks) {
            let message: Message<Ask> = read(&mut rest).unwrap().unwrap();
            assert_eq!((message.job, message.body), (job, body));
            assert_eq!(message.sound.len(), usize::try_from(job).unwrap() * 3);
        }
        assert!(read::<Ask>(&mut rest).unwrap().is_none());
    }

    #[test]
    fn refuse_un_message_abime() {
        for wrong in [
            &[255; 8][..],
            &[2, 0, 0, 0, 0, 0, 0, 0, b'{'],
            &[2, 0, 0, 0, 0, 0, 0, 0, b'{', b'}'],
        ] {
            let mut wire = wrong;
            read::<Ask>(&mut wire).unwrap_err();
        }
    }
}
