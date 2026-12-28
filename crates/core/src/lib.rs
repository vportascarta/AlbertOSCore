//! Cœur d'AlbertOS : le seul à parler au LLM et à gérer la voix.
//!
//! - [`Assistant`] mène la conversation et appelle les outils ;
//! - [`provider`] définit les quatre interfaces des fournisseurs ;
//! - [`tool`] définit ce qu'un outil (intégré ou module) doit offrir ;
//! - [`widget`] décrit ce qui s'affiche ;
//! - [`conversation`] garde la trace des dernières demandes ;
//! - [`database`] garde les deux d'un démarrage à l'autre ;
//! - [`journal`] garde la trace des échanges ;
//! - [`clock`] donne l'heure dans le fuseau choisi ;
//! - [`config`] lit et enregistre la configuration.
//!
//! Le core ne connaît aucun service domotique : tout passe par les outils.

mod assistant;
pub mod attachment;
pub mod background;
pub mod clock;
pub mod config;
pub mod conversation;
pub mod database;
pub mod discover;
mod error;
mod event;
pub mod icon;
pub mod journal;
pub mod media;
pub mod memory;
pub mod menu;
pub mod page;
pub mod people;
pub mod provider;
pub mod reach;
pub mod reminder;
mod sentence;
pub mod sound;
mod stop;
pub mod theme;
pub mod tool;
pub mod vault;
pub mod voice;
pub mod volume;
pub mod widget;
pub mod work;

/// Nom donné aux serveurs joints. Un pare-feu peut bannir qui n'en donne pas ; celui-ci a la
/// forme habituelle d'un programme qui n'est pas un navigateur. `albertos-system` a le même.
pub const USER_AGENT: &str = "Mozilla/5.0 (compatible; AlbertOS)";

#[doc(inline)]
pub use assistant::{Answer, Assistant};
#[doc(inline)]
pub use error::Error;
#[doc(inline)]
pub use event::{Event, MicrophoneTest, Phase};
