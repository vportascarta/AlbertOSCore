//! Modules WebAssembly qui essaient AlbertOS : ils sont dans `examples/`.
//!
//! `scripts/build-modules.sh` les compile.

use std::path::{Path, PathBuf};

/// Fichier compilé du module `name` : `demo` ou `essai`.
///
/// # Panics
///
/// Si le module n'est pas compilé.
#[must_use]
pub fn module(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release/examples")
        .join(name)
        .with_extension("wasm");
    assert!(path.exists(), "lance scripts/build-modules.sh");
    path
}
