//! Ce que l'appareil dit de lui-même, à l'écran comme dans la page.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Information affichée : libellé et valeur.
pub type Fact = (&'static str, String);

/// Informations d'un même sujet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Facts {
    /// Titre du groupe.
    pub title: String,
    /// Informations, dans l'ordre d'affichage.
    pub facts: Vec<Fact>,
}

/// Façon dont AlbertOS tourne.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Programme lancé sur un ordinateur, dont le système garde ses propres réglages.
    #[default]
    App,
    /// Image complète : l'écran règle aussi le réseau, l'heure et les mises à jour.
    Os,
}

/// Avancement d'une mise à jour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// Cet appareil n'a pas le service de mise à jour, comme un PC.
    Unavailable,
    /// Rien n'a encore été cherché.
    #[default]
    Idle,
    /// Recherche en cours.
    Checking,
    /// La version en marche est la dernière.
    Latest,
    /// Une version plus récente attend.
    Available,
    /// Téléchargement en cours.
    Downloading,
    /// Écriture dans l'autre emplacement.
    Installing,
    /// Installée ; un redémarrage l'active.
    Ready,
    /// La dernière demande a échoué.
    Failed,
}

/// État décrit par le service de mise à jour.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Update {
    /// Avancement.
    pub step: Step,
    /// Version trouvée, téléchargée ou installée.
    pub version: String,
    /// Part téléchargée, entre 0 et 1.
    pub progress: f32,
    /// Raison d'un échec.
    pub message: String,
}

/// Demande adressée au service de mise à jour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Request {
    /// Chercher une version plus récente.
    Check,
    /// La télécharger et l'installer.
    Install,
    /// Redémarrer l'appareil.
    Restart,
    /// L'éteindre, jusqu'à ce qu'on appuie sur son bouton.
    Shutdown,
}

/// Widget qu'un module propose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetName {
    /// Identifiant, celui des réglages enregistrés.
    pub key: String,
    /// Nom affiché.
    pub name: String,
}

/// Widgets qu'un module propose pour la page de repos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    /// Nom affiché du module.
    pub name: String,
    /// Ses widgets, dans l'ordre.
    pub widgets: Vec<WidgetName>,
}

/// Dossier partagé, tel que le système l'a ouvert.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Share {
    /// Vrai s'il répond.
    pub open: bool,
    /// Place donnée, en kilo-octets.
    pub limit: u64,
    /// Place prise.
    pub used: u64,
    /// Raison d'un échec.
    pub message: String,
    /// Nom de l'appareil sur le réseau, sans `.local`.
    pub host: String,
}

/// Situation de l'appareil.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Device {
    /// Version en marche.
    pub version: String,
    /// Widgets proposés par chaque module, même masqués, par identifiant de module.
    pub widgets: BTreeMap<String, Offer>,
    /// Connexions et adresses.
    pub network: Vec<Facts>,
    /// Logiciel et matériel.
    pub about: Vec<Facts>,
    /// Micros : identifiant ALSA et nom lisible.
    pub inputs: Vec<(String, String)>,
    /// Haut-parleurs, de même.
    pub outputs: Vec<(String, String)>,
    /// Luminosité de l'écran, en pour cent ; rien s'il ne se règle pas d'ici.
    pub brightness: Option<u8>,
    /// Mise à jour en cours.
    pub update: Update,
    /// Dossier partagé.
    pub share: Share,
    /// Dossier des médias, à remplir sur l'ordinateur lui-même ; vide dans l'image.
    pub files: String,
    /// Façon dont AlbertOS tourne ; elle décide des réglages offerts.
    pub mode: Mode,
}

/// Matériel et système, pour la page de débogage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Hardware {
    /// Ordinateur, processeur, son, graphique, disques et réseau.
    pub groups: Vec<Facts>,
    /// Périphériques PCI et USB.
    pub peripherals: Vec<Peripheral>,
    /// Services de systemd, ceux en échec d'abord.
    pub services: Vec<Service>,
    /// Avertissements et erreurs depuis le démarrage, les plus récents d'abord.
    pub messages: Vec<Message>,
}

/// Périphérique PCI ou USB.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Peripheral {
    /// `PCI` ou `USB`.
    pub bus: &'static str,
    /// Adresse sur ce bus.
    pub place: String,
    /// Numéros du fabricant et du modèle, comme `8086:9a49`.
    pub id: String,
    /// Sorte de périphérique.
    pub kind: String,
    /// Fabricant et modèle.
    pub name: String,
    /// Pilote qui s'en occupe ; vide, aucun.
    pub driver: String,
}

/// Service de systemd.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Service {
    /// Nom, sans `.service`.
    pub name: String,
    /// Ce qu'il fait.
    pub about: String,
    /// État général, comme `active` ou `failed`.
    pub active: String,
    /// État précis, comme `running` ou `exited`.
    pub detail: String,
}

/// Message du système.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Message {
    /// Moment, en millisecondes depuis 1970.
    pub time: u64,
    /// Vrai pour une erreur, faux pour un avertissement.
    pub failed: bool,
    /// Programme qui l'a écrit.
    pub source: String,
    /// Texte.
    pub text: String,
}

/// Charge du moment. La page calcule l'activité entre deux lectures.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Load {
    /// Temps occupé et temps total : l'ensemble, puis chaque cœur.
    pub cores: Vec<(u64, u64)>,
    /// Fréquence de chaque cœur.
    pub megahertz: Vec<u32>,
    /// Mémoire totale, en kilooctets.
    pub memory_total: u64,
    /// Mémoire utilisée, en kilooctets.
    pub memory_used: u64,
    /// Mémoire qui garde des fichiers, rendue au besoin, en kilooctets.
    pub memory_cached: u64,
    /// Sondes et degrés Celsius.
    pub temperatures: Vec<(String, i32)>,
}
