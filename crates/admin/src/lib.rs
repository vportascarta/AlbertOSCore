//! Page web d'administration, servie sur le réseau local.
//!
//! On y entre avec le code affiché à l'écran de l'appareil. Les secrets
//! s'écrivent mais ne se relisent pas : la page sait seulement s'ils existent.
//! La page est chiffrée, avec un certificat que l'appareil se fait lui-même.

pub mod device;
pub mod pass;
mod secrets;
mod secure;
mod server;
pub mod store;

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::Arc;

use albertos_core::Error;
use albertos_core::attachment::Reads;
use albertos_core::config::{Config, Position, Secret, Slot};
use albertos_core::discover::{Found, Sort};
use albertos_core::journal::Journal;
use albertos_core::memory::{Edit, Fact};
use albertos_core::people::{People, Who};
use albertos_core::reminder::{Action, Reminder};
use albertos_core::vault::{Content, Credential};
use albertos_core::work::Work;
use albertos_host::{Asking, Gesture, Installed, Status, Wanting};
use albertos_local::Entry;
use async_trait::async_trait;

use device::{Device, Hardware, Load, Request};
use pass::Passes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use store::Offered;

#[doc(inline)]
pub use secure::Identity;
#[doc(inline)]
pub use server::serve;

/// Adresse ou ville trouvée, à choisir comme position de la maison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    /// Ce qui distingue deux lieux du même nom : ville, région et pays.
    pub about: String,
    /// Position à enregistrer.
    pub position: Position,
}

/// Ce qui attend la personne, à l'accueil des réglages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Todo {
    /// Page du menu où le faire.
    pub page: &'static str,
    /// Ce qui s'ouvre dans cette page, comme un module ; vide pour la page elle-même.
    pub inside: String,
    /// Ce qu'il y a à faire.
    pub title: String,
    /// Pourquoi, ou la raison de la panne.
    pub about: String,
    /// Texte du bouton.
    pub button: String,
    /// Vrai pour une panne.
    pub broken: bool,
}

/// Réponse à un module qui attend un identifiant.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Supply {
    /// Un identifiant déjà gardé.
    Known {
        /// Son numéro.
        id: String,
    },
    /// Un nouveau.
    New {
        /// Nom donné par la personne.
        #[serde(default)]
        label: String,
        /// Ce qu'il contient.
        #[serde(flatten)]
        content: Content,
    },
}

/// Changement d'un profil.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "change", rename_all = "kebab-case")]
pub enum Change {
    /// Un nouveau.
    Add {
        /// Prénom.
        name: String,
        /// NIP.
        pin: Secret,
        /// Rang de sa couleur.
        color: u8,
        /// Vrai s'il règle l'appareil.
        #[serde(default)]
        admin: bool,
        /// Mot de passe d'administration ; vide s'il se choisit plus tard.
        #[serde(default)]
        password: Secret,
    },
    /// Prénom, couleur et droits.
    Edit {
        /// Son numéro.
        id: String,
        /// Prénom.
        name: String,
        /// Rang de sa couleur.
        color: u8,
        /// Vrai s'il règle l'appareil.
        admin: bool,
    },
    /// Nouveau NIP.
    Pin {
        /// Son numéro.
        id: String,
        /// NIP.
        pin: Secret,
    },
    /// Nouveau mot de passe d'administration.
    Password {
        /// Son numéro.
        id: String,
        /// Mot de passe.
        password: Secret,
    },
    /// Supprimé, avec tout ce qui est à lui.
    Remove {
        /// Son numéro.
        id: String,
    },
    /// Nouveau code de secours.
    Rescue,
}

/// Ce que l'assistant retient, tel que le voit une personne.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Recollection {
    /// Pour toute la maison.
    pub home: Vec<Fact>,
    /// Pour elle seule ; rien sans profil ouvert.
    pub mine: Option<Vec<Fact>>,
    /// Vrai si elle peut corriger celle de la maison.
    pub rules: bool,
}

/// Ce que la page peut lire et changer, pour la personne qui s'en sert.
#[async_trait]
pub trait Backend: Send + Sync {
    /// Pour qui il agit.
    fn who(&self) -> Who;

    /// Le même, qui ne montre et ne change que ce que `who` a le droit de voir et de changer.
    fn seen_by(&self, who: Who) -> Arc<dyn Backend>;

    /// Personnes de la maison.
    fn people(&self) -> &People;

    /// Change un profil, et rend le code de secours s'il y en a un nouveau à noter.
    ///
    /// # Errors
    ///
    /// Échoue si la personne n'en a pas le droit, ou si le changement est refusé.
    fn alter_people(&self, change: Change) -> Result<Option<String>, Error>;

    /// Ce que l'assistant retient.
    ///
    /// # Errors
    ///
    /// Échoue si la mémoire ne répond pas.
    fn memory(&self) -> Result<Recollection, Error>;

    /// Change ce qu'il retient, pour la maison si `home`, sinon pour la personne.
    ///
    /// # Errors
    ///
    /// Échoue si elle n'en a pas le droit, ou si la phrase ne convient pas.
    fn edit_memory(&self, home: bool, edit: Edit) -> Result<(), Error>;

    /// Configuration en vigueur.
    fn config(&self) -> Config;

    /// Vérifie, enregistre et applique une configuration.
    ///
    /// # Errors
    ///
    /// Échoue si un réglage est inutilisable ou si l'écriture échoue.
    fn save(&self, config: Config) -> Result<(), Error>;

    /// Situation des modules installés.
    fn modules(&self) -> Vec<Status>;

    /// Journal des échanges, montré par la page de débogage.
    fn journal(&self) -> &Journal;

    /// Situation de l'appareil : widgets proposés, réseau, système, mise à jour.
    fn device(&self) -> Device;

    /// Matériel, services et messages du système ; lent, appelé hors du serveur.
    fn hardware(&self) -> Hardware;

    /// Charge du moment.
    fn load(&self) -> Load;

    /// Demande une recherche, une installation ou un redémarrage.
    ///
    /// # Errors
    ///
    /// Échoue si l'appareil n'a pas de service de mise à jour.
    fn request(&self, request: Request) -> Result<(), Error>;

    /// Efface toutes les conversations, y compris celles gardées sur l'appareil.
    fn forget(&self);

    /// Minuteurs, rappels, tâches programmées et notifications.
    fn reminders(&self) -> Vec<Reminder>;

    /// Ce que sait lire chaque modèle réglé.
    fn reads(&self) -> BTreeMap<Slot, Reads>;

    /// Essaie un modèle avec des fichiers connus, retient ce qu'il lit et le dit.
    ///
    /// # Errors
    ///
    /// Échoue si le modèle ne répond pas.
    async fn try_model(&self, slot: Slot) -> Result<String, Error>;

    /// Travaux en arrière-plan : ceux en cours, puis les derniers finis.
    fn works(&self) -> Vec<Work>;

    /// Arrête le travail `id`.
    ///
    /// # Errors
    ///
    /// Échoue s'il est déjà fini.
    fn stop_work(&self, id: u64) -> Result<(), Error>;

    /// Fait un geste sur l'un d'eux.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou si le geste ne lui convient pas.
    fn remind(&self, id: u64, action: Action) -> Result<(), Error>;

    /// Installe un module, ou remplace celui de même identifiant, sans l'approuver.
    /// `name` est le nom du fichier, pour un module qui n'a pas d'identifiant.
    ///
    /// # Errors
    ///
    /// Échoue si le module est refusé ou si l'écriture échoue.
    async fn install(&self, name: &str, content: &[u8]) -> Result<Installed, Error>;

    /// Efface les données que garde le module `id` ; ses réglages restent.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'est pas installé ou si ses données ne s'effacent pas.
    fn erase(&self, id: &str) -> Result<(), Error>;

    /// Fait un geste sur une liste du module `id`, et rend sa réponse.
    ///
    /// # Errors
    ///
    /// Échoue si le module est arrêté, n'a pas cette liste ou refuse le geste.
    async fn edit(
        &self,
        id: &str,
        list: &str,
        gesture: Gesture,
        arguments: &Value,
    ) -> Result<Value, Error>;

    /// Appareils du réseau qui s'annoncent, ou celui de l'adresse `at`, pour remplir un champ.
    ///
    /// # Errors
    ///
    /// Échoue sans profil ouvert, ou si l'appareil n'est sur aucun réseau.
    async fn find(&self, sort: &Sort, at: Option<Ipv4Addr>) -> Result<Vec<Found>, Error>;

    /// Ce qui attend la personne : un réglage qui manque, un accord, une panne.
    fn todo(&self) -> Vec<Todo>;

    /// Autorise le module `id`, si son fichier est toujours celui d'empreinte `digest`.
    ///
    /// # Errors
    ///
    /// Échoue si le fichier a changé, si la personne n'en a pas le droit ou si l'écriture échoue.
    fn agree(&self, id: &str, digest: &str) -> Result<(), Error>;

    /// Relance un module en panne.
    ///
    /// # Errors
    ///
    /// Échoue si la personne n'en a pas le droit.
    fn restart(&self, id: &str) -> Result<(), Error>;

    /// Modules offerts par le magasin, lus sur le site des versions.
    ///
    /// # Errors
    ///
    /// Échoue si aucune adresse n'est réglée ou si le magasin est illisible.
    async fn store(&self) -> Result<Vec<Offered>, Error>;

    /// Image du magasin, en PNG.
    ///
    /// # Errors
    ///
    /// Échoue si elle n'arrive pas.
    async fn store_image(&self, file: &str) -> Result<Vec<u8>, Error>;

    /// Télécharge le module d'identifiant `id` du magasin et l'installe. `agreed` : la
    /// personne a lu ce qu'il demande, et l'autorise si le fichier reçu ne demande rien d'autre.
    ///
    /// # Errors
    ///
    /// Échoue si le fichier n'est pas celui qui est annoncé, ou s'il est refusé.
    async fn install_from_store(&self, id: &str, agreed: bool) -> Result<Installed, Error>;

    /// Accès ouvert à un téléphone par un code QR à l'écran.
    fn passes(&self) -> &Passes;

    /// Identifiants gardés dans le coffre, sans ce qu'ils contiennent.
    fn credentials(&self) -> Vec<Credential>;

    /// Identifiants que des modules attendent.
    fn wanting(&self) -> Vec<Wanting>;

    /// Répond au besoin `need` du module `module`.
    ///
    /// # Errors
    ///
    /// Échoue si le module n'attend plus rien, ou si l'identifiant ne s'enregistre pas.
    fn supply(&self, module: &str, need: &str, supply: Supply) -> Result<(), Error>;

    /// Refuse au module `module` l'identifiant qu'il attend.
    ///
    /// # Errors
    ///
    /// Échoue si le refus ne s'enregistre pas.
    fn refuse(&self, module: &str, need: &str) -> Result<(), Error>;

    /// Commence la connexion d'un compte en ligne, depuis la page `base` de l'appareil, et rend
    /// l'adresse du service à ouvrir. `owner` désigne le navigateur, seul à pouvoir finir.
    ///
    /// # Errors
    ///
    /// Échoue si le service n'est pas réglé ou ne répond pas.
    async fn begin_account(&self, asking: Asking, base: &str, owner: &str)
    -> Result<String, Error>;

    /// Termine cette connexion avec ce que le service a renvoyé, et prête le compte au module
    /// qui l'attendait. Rend vrai si c'était celle du modèle de langage.
    ///
    /// # Errors
    ///
    /// Échoue si ce navigateur ne l'a pas commencée, ou si le service refuse.
    async fn finish_account(&self, state: &str, code: &str, owner: &str) -> Result<bool, Error>;

    /// Remplace ce que contient l'identifiant `id`.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou si l'écriture échoue.
    fn replace_credential(&self, id: &str, content: &Content) -> Result<(), Error>;

    /// Donne l'identifiant `id` à `owner`, ou à la maison si c'est vide.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'est pas à la personne, ou si l'écriture échoue.
    fn give_credential(&self, id: &str, owner: &str) -> Result<(), Error>;

    /// Supprime l'identifiant `id`, pour tous les modules.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou si l'écriture échoue.
    fn remove_credential(&self, id: &str) -> Result<(), Error>;

    /// Villes dont le nom ressemble à `text`, cherchées sur Internet.
    ///
    /// # Errors
    ///
    /// Échoue si le service de recherche ne répond pas.
    async fn places(&self, text: &str) -> Result<Vec<Place>, Error>;

    /// Modèles de la voix dans l'appareil, proposés ou ajoutés.
    fn voices(&self) -> Vec<Entry>;

    /// Commence à télécharger le modèle `id`, ou reprend.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'est pas proposé.
    fn install_voice(&self, id: &str) -> Result<(), Error>;

    /// Arrête le téléchargement du modèle `id` et l'efface.
    ///
    /// # Errors
    ///
    /// Échoue s'il est inconnu ou si le disque refuse.
    fn remove_voice(&self, id: &str) -> Result<(), Error>;

    /// Ajoute un mot de réveil, montré par `text`, et rend son identifiant.
    ///
    /// # Errors
    ///
    /// Échoue si le fichier n'est pas un modèle ONNX ou si l'écriture échoue.
    async fn add_word(&self, text: &str, content: &[u8]) -> Result<String, Error>;

    /// Retire le module `id` avec ses réglages, ses secrets et ses permissions.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'est pas installé ou si l'écriture échoue.
    fn uninstall(&self, id: &str) -> Result<(), Error>;
}

/// Crée un code d'accès facile à recopier.
///
/// # Panics
///
/// Panique si le système ne fournit pas d'aléa : aucun code ne serait sûr.
#[must_use]
pub fn new_code() -> Secret {
    // 32 signes sans ceux qu'on confond (0/O, 1/I) : 40 bits en 8 signes, assez
    // quand une tentative prend une seconde.
    const SIGNS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let code: String = random::<8>()
        .iter()
        .map(|byte| char::from(SIGNS[usize::from(byte % 32)]))
        .collect();
    Secret::new(code)
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("le système doit fournir de l'aléa");
    bytes
}
