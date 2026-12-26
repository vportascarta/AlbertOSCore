//! Modules offerts par le magasin, tels que la page les montre.

use serde::Serialize;

/// Module que l'on peut installer d'ici.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Offered {
    /// Nom qui le désigne dans le magasin.
    pub key: String,
    /// Identifiant déclaré par le module, comme `albertos.meteo`.
    pub id: String,
    /// Nom affiché, dans la langue de l'appareil.
    pub name: String,
    /// Ce qu'il fait.
    pub description: String,
    /// Version offerte.
    pub version: String,
    /// Première version d'AlbertOS où il marche.
    pub minimum: String,
    /// Vrai si celle de l'appareil suffit.
    pub supported: bool,
    /// Taille du fichier, en octets.
    pub size: u64,
    /// Ce qui change dans cette version.
    pub notes: Vec<String>,
}
