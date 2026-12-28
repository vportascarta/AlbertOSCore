//! Médias : ce qui se joue, se regarde ou se montre dans une tuile.
//!
//! - [`source`] décrit un média et d'où il vient.
//! - [`decoder`] en tire une image, du son ou un film, par un programme isolé.
//!
//! Tout ce que `ffmpeg` joint passe par un relais, qui ne mène qu'aux adresses permises.

pub mod decoder;
mod relay;
pub mod source;
mod trust;
