//! Messages échangés avec `albertos-decoder`, le programme qui fait lire un média à `ffmpeg`.
//!
//! Une connexion par travail. Le programme n'a pas de réseau : chaque connexion que `ffmpeg`
//! veut ouvrir passe par ici, sous un numéro, et c'est AlbertOS qui décide où elle mène. Le
//! numéro d'un message est celui de sa connexion.

use serde::{Deserialize, Serialize};

/// Fréquence du son rendu, en 16 bits stéréo.
pub const RATE: u32 = 48_000;
/// Octets qu'une connexion peut recevoir avant d'avoir dit qu'elle les a lus.
pub const WINDOW: usize = 512 * 1024;
/// Octets de réseau dans un message.
pub const CHUNK: usize = 32 * 1024;

/// D'où vient le média.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "kebab-case")]
pub enum Input {
    /// Adresse `http` ou `https`. AlbertOS sert de proxy.
    Web {
        /// Adresse complète.
        url: String,
        /// En-têtes de plus.
        headers: Vec<(String, String)>,
    },
    /// Adresse `rtsp` ou `rtsps`. AlbertOS mène à la caméra et chiffre lui-même.
    Camera {
        /// Compte et mot de passe, déjà encodés, suivis de « @ » ; vide s'il n'y en a pas.
        account: String,
        /// Chemin et question, « / » compris.
        path: String,
    },
    /// Fichier de l'appareil.
    File {
        /// Chemin, déjà contrôlé.
        path: String,
    },
}

/// Ce qu'il faut en tirer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "work", rename_all = "kebab-case")]
pub enum Work {
    /// Description, en JSON de `ffprobe`.
    Probe,
    /// Le texte d'un PDF.
    Text,
    /// Une image JPEG.
    Still {
        /// Largeur au plus.
        width: u32,
        /// Hauteur au plus.
        height: u32,
        /// Moment, en secondes.
        start: f64,
    },
    /// Le son, à [`RATE`].
    Sound {
        /// Moment de départ, en secondes.
        start: f64,
    },
    /// Les images et le son.
    Film {
        /// Moment de départ, en secondes.
        start: f64,
        /// Largeur des images.
        width: u32,
        /// Hauteur des images.
        height: u32,
        /// Images par seconde.
        rate: u32,
        /// Vrai pour avoir aussi le son.
        sound: bool,
        /// Vrai pour un direct : ne rien garder en réserve.
        live: bool,
    },
}

/// D'AlbertOS au programme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "kebab-case")]
pub enum ToDecoder {
    /// Premier message : le travail.
    Open {
        /// Source.
        input: Input,
        /// Résultat voulu.
        work: Work,
    },
    /// Suite d'une connexion ; les octets suivent.
    Data,
    /// Le serveur a fini, ou la connexion est refusée.
    Shut,
}

/// Du programme à AlbertOS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "kebab-case")]
pub enum FromDecoder {
    /// `ffmpeg` ouvre une connexion.
    Connect,
    /// Suite d'une connexion ; les octets suivent.
    Data,
    /// Octets lus par `ffmpeg` : AlbertOS peut en envoyer autant.
    Read {
        /// Nombre d'octets.
        bytes: usize,
    },
    /// `ffmpeg` ferme une connexion.
    Shut,
    /// Résultat de [`Work::Probe`], de [`Work::Text`] ou de [`Work::Still`] ; les octets suivent.
    Result,
    /// Morceau de son.
    Sound,
    /// Une image entière, en rouge, vert et bleu.
    Frame,
    /// Titre en cours, annoncé par une radio.
    Title {
        /// Texte de la station.
        text: String,
    },
    /// Fin du travail.
    Done,
    /// Le travail a échoué.
    Failed {
        /// Dernières lignes de `ffmpeg`, pour le journal.
        detail: String,
    },
}
