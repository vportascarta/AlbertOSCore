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
    /// Mise à jour en cours.
    pub update: Update,
    /// Façon dont AlbertOS tourne ; elle décide des réglages offerts.
    pub mode: Mode,
}
