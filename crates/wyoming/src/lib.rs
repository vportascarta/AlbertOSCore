//! Client du protocole Wyoming : transcription, synthèse vocale et mot de réveil.
//!
//! Un message Wyoming est une ligne JSON (`type`, `data_length`, `payload_length`),
//! suivie de `data_length` octets de JSON puis de `payload_length` octets binaires.
//! Le protocole n'a ni chiffrement ni authentification : réserve-le au réseau local.

mod client;
mod error;
mod event;

pub use client::{Client, Detection, Info, SynthesizeOptions, Transcript};
pub use error::Error;

/// Format d'un flux PCM signé, petit-boutiste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    /// Fréquence en hertz.
    pub rate: u32,
    /// Octets par échantillon.
    pub width: u16,
    /// Nombre de canaux.
    pub channels: u16,
}

impl AudioFormat {
    /// Format attendu par Whisper et openWakeWord : 16 kHz, 16 bits, mono.
    pub const MIC: Self = Self {
        rate: 16_000,
        width: 2,
        channels: 1,
    };
}
