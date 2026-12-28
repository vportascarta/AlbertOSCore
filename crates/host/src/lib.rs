//! Hôte des modules WASM.
//!
//! [`Modules`] surveille un dossier de fichiers `.wasm`, lance ceux que la
//! configuration approuve et les offre au core comme des outils.
//!
//! - Chaque module vit dans sa propre tâche et sa propre mémoire. Il ne voit que
//!   ses réglages et les hôtes approuvés, jamais le disque ni les autres modules.
//! - L'accord porte sur un fichier précis : une autre version attend le sien.
//! - Un outil peut exiger un toucher à l'écran à chaque appel, quoi qu'en dise le
//!   module.
//! - Un appel trop long ou une panne relance le module sans toucher au reste.
//! - Un fichier remplacé est rechargé à chaud ; si la nouvelle version échoue,
//!   l'ancienne continue.

mod bindings;
mod contract;
mod instance;
mod manifest;
mod modules;
mod network;
#[cfg_attr(not(test), expect(dead_code, reason = "branché avec la v1.beta3"))]
mod seal;
mod sources;
mod storage;
mod worker;

#[doc(inline)]
pub use contract::{Contract, Support};
#[doc(inline)]
pub use instance::Limits;
#[doc(inline)]
pub use manifest::{
    Access, Choice, Field, FieldKind, List, Manifest, Setting, SettingKind, Tool, Topic,
};
pub use modules::{Edited, Gesture};
#[doc(inline)]
pub use modules::{Installed, Modules, State, Status, digest, host_of};
