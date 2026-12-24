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
pub mod background;
pub mod clock;
pub mod config;
pub mod conversation;
pub mod database;
mod error;
mod event;
pub mod icon;
pub mod journal;
pub mod provider;
pub mod reminder;
mod sentence;
pub mod sound;
pub mod tool;
pub mod voice;
pub mod widget;

#[doc(inline)]
pub use assistant::{Answer, Assistant};
#[doc(inline)]
pub use error::Error;
#[doc(inline)]
pub use event::{Event, MicrophoneTest, Phase};
