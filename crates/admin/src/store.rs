//! Modules offerts par le magasin, tels que la page les montre.

use albertos_host::Contract;
use serde::Serialize;

/// Module que l'on peut installer d'ici.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offered {
    /// Identifiant déclaré par le module, comme `albertos.meteo` ; lui seul le désigne.
    pub id: String,
    /// Nom affiché, dans la langue de l'appareil.
    pub name: String,
    /// Ce qu'il fait.
    pub description: String,
    /// Version offerte.
    pub version: String,
    /// Contrat qu'il suit, et ce que l'appareil peut en faire.
    pub contract: Contract,
    /// Vrai si AlbertOS l'a signé : lui seul peut se mettre à jour sans toucher.
    pub signed: bool,
    /// Taille du fichier, en octets.
    pub size: u64,
    /// Ce qui change dans cette version.
    pub notes: Vec<String>,
}
