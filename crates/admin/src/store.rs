//! Modules offerts par le magasin, tels que la page les montre.

use albertos_host::{Category, Contract, Manifest};
use serde::Serialize;

/// Module que l'on peut installer d'ici.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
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
    /// Les dernières versions, la plus récente d'abord, et ce qu'elles ont changé.
    pub history: Vec<(String, Vec<String>)>,
    /// Qui l'a écrit.
    pub author: String,
    /// Rayon où il est rangé.
    pub category: Category,
    /// Icône, par son nom.
    pub icon: String,
    /// Images de ses widgets : des noms de fichiers du magasin.
    pub images: Vec<String>,
    /// Adresse de son mode d'emploi.
    pub guide: String,
    /// Ce qu'il annonce, pour lire ce qu'il demande avant de l'installer. Le fichier reçu fait
    /// foi : l'accord se donne sur lui.
    pub manifest: Option<Manifest>,
}
