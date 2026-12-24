//! Composants générés depuis `slint/main.slint`.
//!
//! La logique d'affichage est dans le crate `albertos`.

#![allow(
    clippy::all,
    clippy::pedantic,
    unused_qualifications,
    reason = "code généré par slint-build"
)]

slint::include_modules!();

/// Importance d'une valeur ou d'un bouton, partagée avec slint-kit.
pub use slint_kit::ui::{ButtonContentLayout, IconGlyph, Tone};

/// Relie les composants de slint-kit et de SlintPlot à leur code Rust.
///
/// À appeler une fois, avant d'afficher la fenêtre.
pub fn connect(window: &MainWindow) {
    slint_kit::install(window);
    slintplot::register!(window);
}
