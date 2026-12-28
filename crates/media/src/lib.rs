//! Médias : ce qui se joue, se regarde ou se montre dans une tuile.
//!
//! - [`source`] décrit un média et d'où il vient.
//! - [`decoder`] en tire une image, du son ou un film, par un programme isolé.
//! - [`player`] tient ce qui est ouvert dans la page Média.
//! - [`catalog`] réunit les sources, dont le [dossier](folder) de l'appareil.
//! - [`tools`] les commande à la voix.
//! - [`reel`] accorde les images d'une vidéo à son son.
//! - [`shelf`] garde les favoris et les derniers écoutés.
//!
//! Tout ce que `ffmpeg` joint passe par un relais, qui ne mène qu'aux adresses permises.

pub mod capture;
pub mod catalog;
pub mod decoder;
pub mod folder;
pub mod player;
pub mod print;
pub mod reel;
mod relay;
pub mod shelf;
pub mod source;
pub mod studio;
pub mod tools;
mod trust;
