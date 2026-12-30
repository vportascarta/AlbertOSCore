//! Voix dans l'appareil, sans serveur ni Internet une fois les modèles téléchargés.
//!
//! [`Library`] garde les modèles sur le disque. [`Engines`] parle au programme qui les fait
//! tourner, le garde prêt tant qu'un usage est choisi, et le relance s'il tombe.

mod catalogue;
mod engines;
mod library;

pub use catalogue::{Kind, WORD_MOST, first_of, voice_for};
pub use engines::{Engines, Speech, Wake};
pub use library::{Change, Entry, Library, State};
