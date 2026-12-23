//! Hôte des modules WASM.
//!
//! [`Modules`] surveille un dossier de fichiers `.wasm`, lance ceux que la
//! configuration approuve et les offre au core comme des outils.
//!
//! - Chaque module vit dans sa propre tâche et sa propre mémoire. Il ne voit que
//!   ses réglages et les hôtes approuvés, jamais le disque ni les autres modules.
//! - Un appel trop long ou une panne relance le module sans toucher au reste.
//! - Un fichier remplacé est rechargé à chaud ; si la nouvelle version échoue,
//!   l'ancienne continue.

mod bindings;
mod instance;
mod manifest;
mod modules;
mod network;
mod worker;

#[doc(inline)]
pub use instance::Limits;
#[doc(inline)]
pub use manifest::{Manifest, Setting, SettingKind};
#[doc(inline)]
pub use modules::{Modules, State, Status};
