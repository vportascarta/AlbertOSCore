//! Configuration : un fichier TOML dans le dossier de données, et un par module, dans le
//! dossier du module, `modules/ID/settings.toml`.
//!
//! Ces fichiers sont lus au démarrage et réécrits à chaque changement. Un module ne voit pas
//! le sien : il pourrait s'approuver lui-même.
//!
//! Chaque fichier contient des clés et des jetons : il est écrit avec des droits
//! réservés à son propriétaire, et remplacé d'un seul coup pour survivre à une
//! coupure de courant.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use albertos_i18n::tr;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::attachment::Reads;
use crate::people::{Who, base_of, copy_for, owner_of};
use crate::reminder::Kind;
use crate::{Error, clock};

const FILE: &str = "config.toml";
/// Dossier des modules ; chacun y a le sien, à son nom.
const MODULES: &str = "modules";
/// Dossier de ce qui est à chacun.
pub const PEOPLE: &str = "people";
/// Réglages d'un module, dans son dossier.
const SETTINGS: &str = "settings.toml";

/// Valeur secrète : jamais montrée par `Debug`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Enveloppe une valeur secrète.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Donne la valeur en clair.
    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// Indique qu'aucune valeur n'est enregistrée.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.is_empty() {
            "Secret(vide)"
        } else {
            "Secret(…)"
        })
    }
}

/// Adaptateur de LLM.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LlmKind {
    /// API compatible OpenAI : Ollama, OpenAI, OpenRouter, Gemini.
    #[default]
    OpenAi,
    /// API Messages de Claude.
    Claude,
}

/// Accès à un LLM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Llm {
    /// Adaptateur à utiliser.
    pub kind: LlmKind,
    /// Adresse de base de l'API.
    pub url: String,
    /// Nom du modèle.
    pub model: String,
    /// Clé d'API, vide pour un service local.
    pub api_key: Secret,
    /// Ce que le modèle sait lire en plus du texte ; absent, c'est demandé à son service.
    pub reads: Option<Reads>,
    /// Confie les pièces jointes à ce service, même s'il est en ligne. Dans la maison, elles
    /// lui sont toujours confiées.
    pub files: bool,
}

/// Place d'un modèle dans la configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Slot {
    /// Celui qui répond.
    Main,
    /// Celui qui prend le relais.
    Fallback,
    /// Celui qui décrit les images.
    Images,
}

impl Slot {
    /// Ses réglages, s'il en a.
    #[must_use]
    pub fn of(self, config: &Config) -> Option<&Llm> {
        match self {
            Self::Main => Some(&config.llm),
            Self::Fallback => config.llm_fallback.as_ref(),
            Self::Images => config.llm_images.as_ref(),
        }
    }

    /// Ses réglages, à changer.
    pub fn of_mut(self, config: &mut Config) -> Option<&mut Llm> {
        match self {
            Self::Main => Some(&mut config.llm),
            Self::Fallback => config.llm_fallback.as_mut(),
            Self::Images => config.llm_images.as_mut(),
        }
    }
}

impl Default for Llm {
    fn default() -> Self {
        Self {
            kind: LlmKind::OpenAi,
            url: "http://localhost:11434/v1".to_owned(),
            model: "qwen3:8b".to_owned(),
            api_key: Secret::default(),
            reads: None,
            files: false,
        }
    }
}

/// Adaptateur d'un service vocal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpeechKind {
    /// Service Wyoming ; l'adresse a la forme `hôte:port`.
    #[default]
    Wyoming,
    /// API audio compatible OpenAI ; l'adresse est une URL.
    OpenAi,
}

/// Accès à un service vocal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speech {
    /// Adaptateur à utiliser.
    pub kind: SpeechKind,
    /// Adresse du service ; vide, l'étape vocale est désactivée.
    pub address: String,
    /// Modèle, pour l'adaptateur OpenAI.
    pub model: String,
    /// Voix de synthèse.
    pub voice: String,
    /// Clé d'API, vide pour un service local.
    pub api_key: Secret,
}

/// Mot de réveil, toujours par Wyoming.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wake {
    /// Adresse `hôte:port` ; vide, seul le bouton ouvre le micro.
    pub address: String,
    /// Modèles écoutés ; vide, tous ceux du service.
    pub names: Vec<String>,
    /// Ne pas écouter pour l'instant : le micro ne s'ouvre qu'avec le bouton. Vaut aussi
    /// pour le mot de l'appareil, et reste après un redémarrage.
    pub paused: bool,
}

/// Voix dans l'appareil : identifiant du modèle de chaque usage ; vide, l'usage passe par
/// son serveur. Tant qu'un modèle n'est pas téléchargé, le serveur sert aussi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Local {
    /// Transcription.
    pub speech: String,
    /// Voix de synthèse.
    pub voice: String,
    /// Mot de réveil.
    pub word: String,
    /// Texte à montrer pour chaque mot de réveil ajouté à la main.
    pub texts: BTreeMap<String, String>,
}

/// Micro, haut-parleur et volumes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Périphérique ALSA du micro.
    pub input: String,
    /// Périphérique ALSA du haut-parleur.
    pub output: String,
    /// Sensibilité du micro, de 0 à 100 ; 50 garde le son tel qu'il arrive.
    pub input_volume: u8,
    /// Volume général, de [`Audio::QUIETEST`] à 100.
    pub output_volume: u8,
    /// Part du volume général laissée à la voix de l'assistant, de 0 à 100.
    pub voice_volume: u8,
    /// Même chose pour les notifications et les sons brefs ; un minuteur garde
    /// toujours au moins [`Audio::QUIETEST`].
    pub notice_volume: u8,
    /// Même chose pour la musique.
    pub music_volume: u8,
    /// Vrai si la musique sort sur [`Audio::music_output`], et le reste sur l'autre.
    pub music_apart: bool,
    /// Haut-parleur de la musique, retenu même quand il ne sert pas.
    pub music_output: String,
    /// Périphérique ALSA de l'entrée ligne ; vide, il n'y en a pas.
    pub line_input: String,
    /// Nom de ce qui y est branché, comme « Platine » ; vide, « Entrée ligne ».
    pub line_name: String,
    /// Force de l'entrée ligne, de 0 à 100 ; 50 garde le son tel qu'il arrive.
    pub line_volume: u8,
}

impl Audio {
    /// Volume le plus bas : un minuteur doit toujours s'entendre.
    pub const QUIETEST: u8 = 20;
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            input: "default".to_owned(),
            output: "default".to_owned(),
            input_volume: 50,
            output_volume: 80,
            // Pleins : une configuration d'avant garde le même son.
            voice_volume: 100,
            notice_volume: 100,
            music_volume: 100,
            music_apart: false,
            music_output: String::new(),
            line_input: String::new(),
            line_name: String::new(),
            line_volume: 50,
        }
    }
}

/// Widgets d'une page, colonne par colonne : identifiants du module et du widget.
pub type Layout = Vec<Vec<[String; 2]>>;

/// Une page de widgets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomePage {
    /// À qui elle est ; vide si toute la maison la voit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// Nom, montré pendant l'édition et compris à la voix ; peut être vide.
    pub name: String,
    /// Icône, par son nom Lucide ; vide, un simple point.
    pub icon: String,
    /// Dernière disposition choisie.
    pub layout: Layout,
    /// Dispositions choisies avec un autre nombre de colonnes ; elles reviennent avec lui.
    pub other_layouts: Vec<Layout>,
}

/// Réglages de l'écran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// Nom du thème de couleurs.
    pub theme: String,
    /// Remplace les animations continues par des images fixes.
    pub reduce_motion: bool,
    /// Widgets retirés de la page de repos : leurs identifiants, par module.
    ///
    /// On note ce qui est masqué et non ce qui est montré, pour qu'un widget
    /// nouveau apparaisse de lui-même.
    pub hidden: BTreeMap<String, Vec<String>>,
    /// Pages de repos, dans l'ordre ; vide, il n'y en a qu'une, faite de `layout`.
    pub pages: Vec<HomePage>,
    /// Disposition d'avant les pages. Elle reste écrite, figée, pour un retour à la version
    /// précédente ; [`Display::home`] la lit tant que personne n'a rien changé.
    pub layout: Layout,
    /// Même chose pour les autres nombres de colonnes.
    pub other_layouts: Vec<Layout>,
    /// Taille de l'affichage, en pour cent ; 0, elle suit l'écran.
    pub scale: u16,
    /// Taille des réglages, qui se lisent de plus près ; 0, elle suit l'écran.
    pub settings_scale: u16,
    /// Luminosité de l'écran, en pour cent ; 0, elle reste telle quelle.
    pub brightness: u8,
    /// Secondes entre deux pages de widgets quand personne ne touche l'écran ; 0, elles ne
    /// changent pas toutes seules.
    pub rotation: u16,
    /// Garde les conversations pour les relire à l'écran.
    pub history: bool,
    /// Montre les tâches, en cours et à venir, sur la page de repos.
    pub tasks: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            theme: "ocean".to_owned(),
            reduce_motion: false,
            hidden: BTreeMap::new(),
            pages: Vec::new(),
            layout: Vec::new(),
            other_layouts: Vec::new(),
            scale: 0,
            settings_scale: 0,
            brightness: 0,
            rotation: 0,
            history: true,
            tasks: false,
        }
    }
}

impl Display {
    /// Le même, avec les seules pages que `who` peut voir.
    #[must_use]
    pub fn seen_by(&self, who: &Who) -> Self {
        let mut seen = self.clone();
        seen.pages.retain(|page| who.sees(&page.owner));
        seen
    }

    /// Rang, parmi toutes les pages, de celle que `who` voit au rang `shown`.
    #[must_use]
    pub fn rank(&self, who: &Who, shown: usize) -> Option<usize> {
        let pages = self.pages.iter().enumerate();
        let mut seen = pages.filter(|(_, page)| who.sees(&page.owner));
        seen.nth(shown).map(|(rank, _)| rank)
    }

    /// Pages de repos au plus.
    pub const MOST_PAGES: usize = 8;
    /// Délais proposés entre deux pages, en secondes.
    pub const ROTATIONS: [u16; 5] = [0, 10, 30, 60, 300];

    /// Pages de repos : toujours au moins une.
    #[must_use]
    pub fn home(&self) -> Cow<'_, [HomePage]> {
        if self.pages.is_empty() {
            Cow::Owned(vec![HomePage {
                layout: self.layout.clone(),
                other_layouts: self.other_layouts.clone(),
                ..HomePage::default()
            }])
        } else {
            Cow::Borrowed(&self.pages)
        }
    }

    /// Même chose, à changer.
    pub fn home_mut(&mut self) -> &mut Vec<HomePage> {
        if self.pages.is_empty() {
            self.pages = self.home().into_owned();
        }
        &mut self.pages
    }
}

/// Mises à jour de l'appareil.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    /// Dossier où les versions sont publiées ; vide, la recherche est désactivée.
    pub url: String,
    /// Installe une nouvelle version la nuit, sans demander.
    pub nightly: bool,
    /// Met à jour la nuit les modules signés, si rien de nouveau n'est demandé.
    pub modules: bool,
    /// Reçoit aussi les versions d'essai, comme `0.11.0-beta.1`.
    pub beta: bool,
}

/// Page d'administration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Admin {
    /// Adresse d'écoute ; vide, la page est désactivée.
    pub listen: String,
    /// Code d'accès, créé au premier démarrage.
    pub code: Secret,
}

impl Default for Admin {
    fn default() -> Self {
        Self {
            // Le poste seulement : l'image de l'appareil ouvre le réseau local.
            listen: "127.0.0.1:8080".to_owned(),
            code: Secret::default(),
        }
    }
}

/// Autorisations et réglages d'un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Module {
    /// Un module n'est lancé qu'une fois approuvé.
    pub enabled: bool,
    /// Hôtes joignables, sous la forme `hôte` ou `hôte:port`.
    pub hosts: Vec<String>,
    /// Réglages du module, transmis à lui seul.
    pub settings: BTreeMap<String, Secret>,
    /// Empreinte du fichier approuvé : une autre version attend un nouvel accord.
    pub approved: String,
    /// Mode choisi pour un outil ; sinon, celui que le module propose.
    pub tools: BTreeMap<String, ToolMode>,
    /// Réglage choisi pour un canal de notification ; sinon, celui que le module propose.
    pub channels: BTreeMap<String, Channel>,
    /// Place accordée à sa base de données, en mégaoctets.
    pub storage: u32,
    /// Durée permise à une tâche en arrière-plan, en minutes.
    pub minutes: u32,
    /// Adresses et mots de passe des éléments de ses listes, sous `liste/numéro`.
    pub grants: BTreeMap<String, Grant>,
    /// Réponses de la personne, par permission. Sans réponse, une permission nécessaire est
    /// accordée avec le module, et une facultative reste à décider.
    pub permissions: BTreeMap<String, Consent>,
    /// Vrai si l'on peut s'en servir sans ouvrir un profil. Absent d'un module installé avant
    /// les profils : il reste utilisable, et l'écran demande de le revoir.
    #[serde(default = "undecided", skip_serializing_if = "Option::is_none")]
    pub guest: Option<bool>,
    /// Même chose pour un outil ; sinon, ce que le module conseille.
    pub guest_tools: BTreeMap<String, bool>,
    /// Personnes qui peuvent s'en servir, en plus des administrateurs ; absent, toutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<BTreeSet<String>>,
}

fn undecided() -> Option<bool> {
    None
}

/// Réponse de la personne à une permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Consent {
    /// Tout ce que le module demande.
    Granted,
    /// Pour la position seulement : à dix kilomètres près, même s'il demande mieux.
    Approximate,
    /// Pour la position seulement : la ville, même s'il la demande exacte.
    City,
    /// Rien.
    Denied,
}

/// Ce qu'un élément de liste permet au module, et qu'il ne garde pas lui-même.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grant {
    /// Règles d'adresses, comme [`Module::hosts`].
    pub hosts: Vec<String>,
    /// Mots de passe, par champ.
    pub secrets: BTreeMap<String, Secret>,
}

impl Module {
    /// Place accordée au départ, en mégaoctets.
    pub const STORAGE: u32 = 10;
    /// Durée permise au départ à une tâche en arrière-plan, en minutes.
    pub const MINUTES: u32 = 30;
}

impl Default for Module {
    fn default() -> Self {
        Self {
            enabled: false,
            hosts: Vec::new(),
            settings: BTreeMap::new(),
            approved: String::new(),
            tools: BTreeMap::new(),
            channels: BTreeMap::new(),
            grants: BTreeMap::new(),
            permissions: BTreeMap::new(),
            guest: Some(false),
            guest_tools: BTreeMap::new(),
            members: None,
            storage: Self::STORAGE,
            minutes: Self::MINUTES,
        }
    }
}

/// Ce que devient une notification d'un module.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChannelMode {
    /// Affichée, avec un son.
    #[default]
    Show,
    /// Gardée dans le volet, sans bannière ni son.
    Silent,
    /// Confiée à l'assistant, qui n'en montre que ce qui mérite l'attention.
    Analyze,
    /// Ignorée.
    Off,
}

/// Réglage d'un canal de notification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    /// Ce que deviennent ses notifications.
    pub mode: ChannelMode,
    /// Consigne donnée à l'assistant pour les analyser ; vide, une consigne générale.
    pub prompt: String,
    /// Laisse l'analyse se servir des outils. Le texte vient de l'extérieur : un courriel
    /// piégé pourrait alors faire agir l'assistant.
    pub tools: bool,
}

/// Ce que le modèle peut faire d'un outil.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolMode {
    /// L'appeler librement.
    #[default]
    Free,
    /// Le demander : un toucher à l'écran l'exécute.
    Ask,
    /// Ne pas le voir.
    Off,
}

/// Quand rouvrir le micro après une réponse lue à voix haute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FollowUp {
    /// Jamais : il faut le bouton ou le mot de réveil.
    Off,
    /// Si l'assistant pose une question ou attend une suite.
    #[default]
    Question,
    /// Après chaque réponse, jusqu'à un silence.
    Always,
}

/// Minuteurs, rappels et ce que signalent les tâches programmées.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    /// Sonne quand une notification arrive.
    pub sound: bool,
    /// La lit à voix haute, si une synthèse est réglée.
    pub speak: bool,
    /// Quand ne pas déranger.
    pub rest: Rest,
}

/// Quand vaut « Ne pas déranger ».
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestMode {
    /// Jamais.
    Off,
    /// Chaque jour, entre deux heures.
    #[default]
    Schedule,
    /// Dès maintenant, jusqu'à nouvel ordre.
    Always,
}

/// Ne pas déranger : les notifications attendent dans le volet, sans bannière ni bruit.
#[expect(
    clippy::struct_excessive_bools,
    reason = "des réglages indépendants, relus par une version précédente"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rest {
    /// Quand.
    pub mode: RestMode,
    /// Début, en minutes depuis minuit.
    pub start: u16,
    /// Fin, exclue ; avant le début, c'est celle du lendemain.
    pub end: u16,
    /// Laisse sonner minuteurs et rappels : la personne en a choisi l'heure.
    pub alarms: bool,
    /// Éteint l'écran quand personne ne le touche.
    pub screen: bool,
    /// L'assombrit au lieu de l'éteindre : un moniteur tactile sans signal n'obéit plus.
    pub dim: bool,
    /// Ne guette plus le mot de réveil. « Parler » marche toujours au toucher.
    pub deaf: bool,
}

impl Default for Rest {
    fn default() -> Self {
        Self {
            mode: RestMode::default(),
            start: 22 * 60,
            end: 7 * 60,
            alarms: true,
            screen: false,
            dim: false,
            deaf: false,
        }
    }
}

impl Rest {
    /// Vrai si la période comprend cette minute de la journée.
    #[must_use]
    pub fn covers(&self, minute: u16) -> bool {
        match self.mode {
            RestMode::Off => false,
            RestMode::Always => true,
            // Deux heures égales ne font aucune période.
            RestMode::Schedule if self.start <= self.end => {
                (self.start..self.end).contains(&minute)
            }
            RestMode::Schedule => minute >= self.start || minute < self.end,
        }
    }

    /// Vrai s'il ne faut pas déranger en ce moment, à l'heure de la maison.
    #[must_use]
    pub fn is_active(&self) -> bool {
        let now = clock::now();
        let minute = i32::from(now.hour()) * 60 + i32::from(now.minute());
        self.covers(u16::try_from(minute).unwrap_or(0))
    }

    /// Vrai si une notification de cette sorte doit attendre en silence.
    #[must_use]
    pub fn holds(&self, kind: Kind) -> bool {
        let chosen = matches!(kind, Kind::Timer | Kind::Reminder);
        self.is_active() && !(chosen && self.alarms)
    }
}

impl Default for Notify {
    fn default() -> Self {
        Self {
            sound: true,
            speak: true,
            rest: Rest::default(),
        }
    }
}

/// Date et heure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    /// Fuseau, comme `America/Toronto` ; vide, celui du système.
    pub zone: String,
    /// Demande l'heure à Internet.
    pub automatic: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            zone: String::new(),
            automatic: true,
        }
    }
}

/// Dossier partagé avec les ordinateurs de la maison, fermé par défaut.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Share {
    /// Ouvre le dossier.
    pub enabled: bool,
    /// Mot de passe du compte `media`, le seul.
    pub password: Secret,
    /// Place donnée au dossier, en gigaoctets ; 0, la moitié du disque libre.
    pub limit: u32,
}

/// Services où l'on ouvre un compte sur leur propre page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Accounts {
    /// Numéro d'application inscrit chez Microsoft.
    pub microsoft: String,
    /// Serveur de comptes de la personne.
    pub server: OpenId,
}

/// Serveur `OpenID Connect`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenId {
    /// Nom que les modules lui donnent.
    pub name: String,
    /// Son adresse, avant `/.well-known`.
    pub issuer: String,
    /// Numéro donné à AlbertOS par ce serveur.
    pub client: String,
    /// Clé qui va avec, si le serveur en demande une.
    pub secret: Secret,
}

/// Services extérieurs qui complètent la page Média, éteints au départ : ils apprennent ce que
/// l'on écoute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Online {
    /// Cherche les pochettes manquantes.
    pub covers: bool,
    /// Reconnaît les morceaux sans titre d'une radio ou d'une entrée.
    pub recognize: bool,
    /// Cherche un titre quand on touche la loupe ; demandé la première fois.
    pub ask: bool,
}

/// Angle en degrés, gardé au cent-millième : à un mètre près.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "f64")]
pub struct Degrees(i32);

impl Degrees {
    /// Précision gardée.
    const UNIT: f64 = 100_000.0;
    /// Précision d'une position approximative : une dizaine de kilomètres.
    const COARSE: i32 = 10_000;

    /// Arrondi à une dizaine de kilomètres.
    #[must_use]
    pub fn coarse(self) -> Self {
        let half = Self::COARSE / 2 * self.0.signum();
        Self((self.0 + half) / Self::COARSE * Self::COARSE)
    }
}

impl From<f64> for Degrees {
    fn from(degrees: f64) -> Self {
        // Hors d'un cercle, ou sans valeur, la conversion s'arrête aux bornes.
        #[expect(clippy::cast_possible_truncation, reason = "borné juste avant")]
        Self((degrees.clamp(-180.0, 180.0) * Self::UNIT).round() as i32)
    }
}

impl From<Degrees> for f64 {
    fn from(degrees: Degrees) -> Self {
        Self::from(degrees.0) / Degrees::UNIT
    }
}

/// Où est la maison, tel que la personne l'a saisi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Position {
    /// Ville ou lieu, pour l'affichage.
    pub place: String,
    /// Code de deux lettres, comme « CA ».
    pub country: String,
    /// Latitude, de -90 à 90.
    pub latitude: Degrees,
    /// Longitude, de -180 à 180.
    pub longitude: Degrees,
    /// Adresse complète ; vide si la maison n'est située que par sa ville.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// Latitude et longitude du centre de la ville, si l'adresse dit mieux.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<[Degrees; 2]>,
}

impl Position {
    /// Ce qu'un module en reçoit à ce niveau. Un niveau plus bas ne laisse rien deviner du
    /// reste : ni la rue dans les coordonnées de la ville, ni la ville à dix kilomètres près.
    #[must_use]
    pub fn at(&self, level: Precision) -> Self {
        let coarse = || (self.latitude.coarse(), self.longitude.coarse());
        let ((latitude, longitude), place, address) = match level {
            Precision::Exact => (
                (self.latitude, self.longitude),
                self.place.clone(),
                self.address.clone(),
            ),
            Precision::City => (
                self.centre
                    .map_or_else(coarse, |[north, east]| (north, east)),
                self.place.clone(),
                String::new(),
            ),
            Precision::Approximate => (coarse(), String::new(), String::new()),
        };
        Self {
            place,
            country: self.country.clone(),
            latitude,
            longitude,
            address,
            centre: None,
        }
    }

    /// Le même en une ligne : l'adresse, sinon la ville et le pays, sinon les coordonnées.
    #[must_use]
    pub fn line(&self) -> String {
        if !self.address.is_empty() {
            return self.address.clone();
        }
        let named = [self.place.as_str(), self.country.as_str()];
        let named = named.into_iter().filter(|part| !part.is_empty());
        let named = named.collect::<Vec<_>>().join(", ");
        if !self.place.is_empty() {
            return named;
        }
        let points = [self.latitude, self.longitude].map(|one| f64::from(one).to_string());
        let mut parts = vec![points.join(" ; ")];
        parts.extend(Some(named).filter(|named| !named.is_empty()));
        parts.join(", ")
    }
}

/// Précision de la position donnée à un module, de la moindre à la plus grande.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Precision {
    /// À une dizaine de kilomètres, sans nom de ville.
    #[default]
    Approximate,
    /// La ville, sans l'adresse.
    City,
    /// Telle qu'elle est saisie.
    Exact,
}

/// Configuration complète.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Nom de l'appareil, d'où vient son adresse sur le réseau.
    pub name: String,
    /// Langue de l'écran, de la voix et des réponses.
    pub language: String,
    /// Consignes ajoutées à celles du core.
    pub instructions: String,
    /// LLM principal.
    pub llm: Llm,
    /// LLM de repli quand le principal est en panne.
    pub llm_fallback: Option<Llm>,
    /// Modèle qui décrit les images à ceux qui ne les lisent pas.
    pub llm_images: Option<Llm>,
    /// Transcription.
    pub stt: Speech,
    /// Synthèse.
    pub tts: Speech,
    /// Mot de réveil.
    pub wake: Wake,
    /// Micro et haut-parleur.
    pub audio: Audio,
    /// Voix dans l'appareil.
    pub local: Local,
    /// Écran.
    pub display: Display,
    /// Mises à jour.
    pub update: Update,
    /// Suite d'une conversation parlée.
    pub follow_up: FollowUp,
    /// Notifications.
    pub notify: Notify,
    /// Date et heure.
    pub clock: Clock,
    /// Dossier partagé.
    pub share: Share,
    /// Compléments en ligne de la page Média.
    pub online: Online,
    /// Services des comptes en ligne.
    pub accounts: Accounts,
    /// Position de la maison, donnée aux modules qui y ont droit.
    pub position: Option<Position>,
    /// Bluetooth allumé ; les appareils associés sont gardés par le système.
    pub bluetooth: bool,
    /// Faux tant que l'accueil du premier démarrage n'est pas fini. Une
    /// configuration d'avant l'accueil n'y repasse pas.
    #[serde(default = "yes")]
    pub welcomed: bool,
    /// Page d'administration.
    pub admin: Admin,
    /// Modules, par nom de fichier sans extension.
    pub modules: BTreeMap<String, Module>,
    /// Profils des personnes.
    pub profiles: Profiles,
}

/// Réglages communs aux profils ; les personnes, elles, sont dans [`crate::people`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    /// Minutes de calme avant de revenir à la maison ; 0 : le profil reste ouvert jusqu'au prochain
    /// redémarrage.
    pub leave_after: u16,
    /// Vrai si l'on peut faire retenir quelque chose à la maison sans ouvrir de profil.
    pub guest_memory: bool,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            leave_after: 2,
            guest_memory: false,
        }
    }
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: "AlbertOS".to_owned(),
            language: "fr".to_owned(),
            instructions: String::new(),
            llm: Llm::default(),
            llm_fallback: None,
            llm_images: None,
            stt: Speech::default(),
            tts: Speech::default(),
            wake: Wake::default(),
            audio: Audio::default(),
            local: Local::default(),
            display: Display::default(),
            update: Update::default(),
            follow_up: FollowUp::default(),
            notify: Notify::default(),
            clock: Clock::default(),
            share: Share::default(),
            online: Online::default(),
            accounts: Accounts::default(),
            position: None,
            bluetooth: false,
            welcomed: false,
            admin: Admin::default(),
            modules: BTreeMap::new(),
            profiles: Profiles::default(),
        }
    }
}

/// Signes d'un nom sur le réseau, au plus : `systemd-resolved` peut y ajouter un numéro.
const HOST: usize = 40;

/// Nom sur le réseau tiré de `name` : « Cuisine d'été » donne `cuisine-d-ete`.
#[must_use]
pub fn host_name(name: &str) -> String {
    let mut host = String::new();
    for letter in crate::database::fold(name).chars() {
        if letter.is_ascii_alphanumeric() {
            host.push(letter);
        } else if !host.is_empty() && !host.ends_with('-') {
            host.push('-');
        }
    }
    host.truncate(HOST);
    let host = host.trim_end_matches('-');
    if host.is_empty() {
        "albertos".to_owned()
    } else {
        host.to_owned()
    }
}

impl Config {
    /// Lit la configuration de `folder` ; un fichier absent donne les valeurs par défaut.
    ///
    /// # Errors
    ///
    /// Échoue si le fichier est illisible ou invalide.
    pub fn load(folder: &Path) -> Result<Self, Error> {
        let path = folder.join(FILE);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(
                    Error::config(tr!("{path} est illisible", path = path.display()))
                        .with_source(error),
                );
            }
        };
        let mut config: Self = parse(&path, &text)?;
        config.modules.extend(read_all(folder));
        Ok(config)
    }

    /// Configuration de départ, avec les réglages des modules encore lisibles : ils ont leur
    /// propre fichier, qu'une configuration abîmée n'atteint pas.
    #[must_use]
    pub fn recover(folder: &Path) -> Self {
        Self {
            modules: read_all(folder),
            ..Self::default()
        }
    }

    /// Enregistre la configuration dans `folder`.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est pas accessible en écriture.
    pub fn save(&self, folder: &Path) -> Result<(), Error> {
        let failed = |error: toml::ser::Error| {
            Error::config(tr!("configuration impossible à écrire")).with_source(error)
        };
        let lost = |error: std::io::Error| {
            Error::config(tr!("configuration non enregistrée")).with_source(error)
        };
        save_all(folder, &self.modules)?;
        let path = folder.join(FILE);
        let mut table = toml::Table::try_from(self).map_err(failed)?;
        // Les réglages d'avant la 0.11 restent où ils étaient : une version précédente
        // d'AlbertOS, si l'appareil y revient, ne lit que là.
        let mut before = fs::read_to_string(&path)
            .ok()
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
            .and_then(|mut table| match table.remove("modules") {
                Some(toml::Value::Table(modules)) => Some(modules),
                _ => None,
            })
            .unwrap_or_default();
        before.retain(|id, _| self.modules.contains_key(id));
        table.insert("modules".to_owned(), toml::Value::Table(before));
        let text = toml::to_string_pretty(&table).map_err(failed)?;
        write_private(&path, text.as_bytes()).map_err(lost)
    }

    /// Indique si la voix ou le texte part vers un service en ligne.
    #[must_use]
    pub fn is_online(&self) -> bool {
        let others = [&self.llm_fallback, &self.llm_images];
        !is_local(&self.llm.url)
            || others.into_iter().flatten().any(|llm| !is_local(&llm.url))
            || [&self.stt, &self.tts]
                .iter()
                .any(|speech| !speech.address.is_empty() && !is_local(&speech.address))
    }
}

/// Dossier de données : `ALBERTOS_DATA`, sinon le dossier XDG de l'utilisateur.
#[must_use]
pub fn data_folder() -> PathBuf {
    let from = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    from("ALBERTOS_DATA").map_or_else(
        || {
            from("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| from("HOME").map(|home| PathBuf::from(home).join(".local/share")))
                .unwrap_or_default()
                .join("albertos")
        },
        PathBuf::from,
    )
}

fn parse<T: DeserializeOwned>(path: &Path, text: &str) -> Result<T, Error> {
    // Le message de `toml` cite la ligne fautive, qui peut contenir une clé.
    toml::from_str(text).map_err(|error: toml::de::Error| {
        let line = error
            .span()
            .map_or(0, |span| text[..span.start].matches('\n').count() + 1);
        Error::config(tr!(
            "{path} est invalide, ligne {line}",
            path = path.display(),
            line
        ))
    })
}

/// Vrai si `id` peut nommer un dossier : ni barre, ni « .. ».
fn is_folder_name(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// Dossiers des personnes, chacun avec ses modules.
fn homes(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let entries = fs::read_dir(folder.join(PEOPLE)).into_iter().flatten();
    entries.flatten().filter_map(|entry| {
        let person = entry.file_name().into_string().ok()?;
        Some((person, entry.path().join(MODULES)))
    })
}

/// Réglages des modules de la maison, puis de ceux de chacun, sous `module@personne`.
fn read_all(folder: &Path) -> BTreeMap<String, Module> {
    let mut all = read_modules(&folder.join(MODULES));
    for (person, home) in homes(folder) {
        let own = read_modules(&home).into_iter();
        all.extend(own.map(|(id, module)| (copy_for(&id, &person), module)));
    }
    all
}

fn save_all(folder: &Path, modules: &BTreeMap<String, Module>) -> Result<(), Error> {
    let mut owners: BTreeMap<String, BTreeMap<String, Module>> = homes(folder)
        .map(|(person, _)| (person, BTreeMap::new()))
        .collect();
    owners.insert(String::new(), BTreeMap::new());
    for (key, module) in modules {
        let owner = owners.entry(owner_of(key).to_owned()).or_default();
        owner.insert(base_of(key).to_owned(), module.clone());
    }
    for (person, modules) in owners {
        if person.is_empty() {
            save_modules(&folder.join(MODULES), &modules)?;
        } else if is_folder_name(&person) {
            save_modules(&folder.join(PEOPLE).join(person).join(MODULES), &modules)?;
        }
    }
    Ok(())
}

/// Réglages de chaque module, lus dans son dossier. Un fichier illisible est mis de côté et
/// n'arrête que son module, qui attend de nouveau un accord.
fn read_modules(folder: &Path) -> BTreeMap<String, Module> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let path = entry.path().join(SETTINGS);
            let text = fs::read_to_string(&path).ok()?;
            let module = parse(&path, &text).unwrap_or_else(|error| {
                tracing::error!(module = id, %error, "{}", tr!("réglages du module mis de côté"));
                drop(fs::rename(&path, path.with_extension("invalide.toml")));
                Module::default()
            });
            Some((id, module))
        })
        .collect()
}

/// Écrit les réglages de chaque module dans son dossier, et retire ceux des modules partis.
fn save_modules(folder: &Path, modules: &BTreeMap<String, Module>) -> Result<(), Error> {
    let failed = || Error::config(tr!("réglages du module non enregistrés"));
    for (id, module) in modules {
        if !is_folder_name(id) {
            return Err(failed().with_source(id.clone()));
        }
        let path = folder.join(id).join(SETTINGS);
        let text = toml::to_string_pretty(module).map_err(|error| failed().with_source(error))?;
        // Récrire un fichier identique userait la carte mémoire pour rien.
        if fs::read_to_string(&path).is_ok_and(|known| known == text) {
            continue;
        }
        write_private(&path, text.as_bytes()).map_err(|error| failed().with_source(error))?;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let gone = entry
            .file_name()
            .to_str()
            .is_some_and(|id| !modules.contains_key(id));
        let path = entry.path().join(SETTINGS);
        if gone && path.is_file() {
            fs::remove_file(&path).map_err(|error| failed().with_source(error))?;
            // Reste le dossier s'il contient encore des données.
            drop(fs::remove_dir(entry.path()));
        }
    }
    Ok(())
}

/// Écrit un fichier réservé à son propriétaire, d'un seul coup.
///
/// # Errors
///
/// Échoue si le dossier n'est pas accessible en écriture.
pub fn write_private(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600)
    };
    let mut file = options.open(&temporary)?;
    file.write_all(content)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    // Le renommage n'est durable qu'une fois le dossier écrit sur le disque.
    fs::File::open(folder)?.sync_all()
}

/// Reconnaît une adresse du réseau local, donnée en URL ou en `hôte:port`.
///
/// Un nom sans point ou en `.local`, `.lan`, `.home.arpa` est local. En cas de
/// doute la réponse est `false` : mieux vaut un avertissement de trop.
#[must_use]
pub fn is_local(address: &str) -> bool {
    let url = if address.contains("://") {
        Url::parse(address)
    } else {
        Url::parse(&format!("tcp://{address}"))
    };
    let Ok(url) = url else { return false };
    let ip = match url.host() {
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip),
        Some(Host::Domain(name)) => {
            // Hors http(s), `url` laisse les adresses IPv4 sous forme de nom.
            let Ok(ip) = name.parse() else {
                return is_local_name(name);
            };
            ip
        }
        None => return false,
    };
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

fn is_local_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    !name.contains('.')
        || [".local", ".lan", ".home.arpa", ".localhost"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_nom_donne_une_adresse() {
        assert_eq!(host_name("Cuisine d’été"), "cuisine-d-ete");
        assert_eq!(host_name("  Salon 2 ! "), "salon-2");
        assert_eq!(host_name("AlbertOS"), "albertos");
        assert_eq!(host_name("日本"), "albertos");
        assert_eq!(host_name(&"a".repeat(80)).len(), HOST);
    }

    #[test]
    fn ne_pas_deranger_suit_les_heures_choisies() {
        let covered =
            |rest: &Rest| -> Vec<u16> { (0..24).filter(|hour| rest.covers(hour * 60)).collect() };
        let night = Rest::default();
        assert_eq!(covered(&night), [0, 1, 2, 3, 4, 5, 6, 22, 23]);
        assert!(!night.covers(21 * 60 + 59) && night.covers(6 * 60 + 59));
        let nap = Rest {
            start: 13 * 60,
            end: 15 * 60,
            ..night.clone()
        };
        assert_eq!(covered(&nap), [13, 14]);
        let nothing = Rest {
            start: 60,
            end: 60,
            ..night.clone()
        };
        assert_eq!(covered(&nothing), [] as [u16; 0]);
        let always = Rest {
            mode: RestMode::Always,
            ..night.clone()
        };
        assert_eq!(covered(&always).len(), 24);
        assert!(always.holds(Kind::Module) && !always.holds(Kind::Timer));
        let silent = Rest {
            alarms: false,
            ..always
        };
        assert!(silent.holds(Kind::Timer));
        let off = Rest {
            mode: RestMode::Off,
            ..night
        };
        assert_eq!(covered(&off), [] as [u16; 0]);
    }

    #[test]
    fn une_position_s_arrondit_a_dix_kilometres() {
        for (exact, coarse) in [
            (45.508_84, 45.5),
            (-73.587_81, -73.6),
            (0.04, 0.0),
            (500.0, 180.0),
        ] {
            let coarse = Degrees::from(coarse);
            assert_eq!(Degrees::from(exact).coarse(), coarse, "{exact}");
        }
        assert!((f64::from(Degrees::from(45.508_84)) - 45.508_84).abs() < 1e-9);
    }

    #[test]
    fn aller_retour_prive() {
        let folder = tempfile::tempdir().unwrap();
        let mut config = Config::load(folder.path()).unwrap();
        assert_eq!(config, Config::default());
        config.llm.api_key = Secret::new("sk-1234");
        config.llm_fallback = Some(Llm::default());
        config.modules.insert(
            "ha".to_owned(),
            Module {
                enabled: true,
                hosts: vec!["ha:8123".to_owned()],
                settings: BTreeMap::from([("token".to_owned(), Secret::new("jeton-1234"))]),
                approved: "abcd".to_owned(),
                tools: BTreeMap::from([("ouvrir".to_owned(), ToolMode::Ask)]),
                channels: BTreeMap::from([(
                    "courriel".to_owned(),
                    Channel {
                        mode: ChannelMode::Analyze,
                        prompt: "Trie".to_owned(),
                        tools: false,
                    },
                )]),
                storage: 25,
                minutes: 5,
                grants: BTreeMap::from([(
                    "cameras/1".to_owned(),
                    Grant {
                        hosts: vec!["10.0.0.2:* media".to_owned()],
                        secrets: BTreeMap::from([("pass".to_owned(), Secret::new("cam"))]),
                    },
                )]),
                permissions: BTreeMap::from([("location".to_owned(), Consent::Approximate)]),
                guest: Some(true),
                guest_tools: BTreeMap::from([("ouvrir".to_owned(), false)]),
                members: Some(BTreeSet::from(["p1".to_owned()])),
            },
        );
        config.position = Some(Position {
            place: "Montréal".to_owned(),
            country: "CA".to_owned(),
            latitude: 45.508_84.into(),
            longitude: (-73.587_81).into(),
            address: "275, rue Notre-Dame Est, Montréal".to_owned(),
            centre: Some([45.503.into(), (-73.569).into()]),
        });
        config.save(folder.path()).unwrap();
        assert_eq!(Config::load(folder.path()).unwrap(), config);
        assert!(!format!("{config:?}").contains("1234"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder.path().join(FILE))
                .unwrap()
                .permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn un_niveau_plus_bas_ne_laisse_rien_deviner() {
        let mut home = Position {
            place: "Montréal".to_owned(),
            country: "CA".to_owned(),
            latitude: 45.508_84.into(),
            longitude: (-73.554_14).into(),
            address: "275, rue Notre-Dame Est, Montréal".to_owned(),
            centre: Some([45.503.into(), (-73.569).into()]),
        };
        let given = |home: &Position, level| {
            let given = home.at(level);
            let (north, east) = (f64::from(given.latitude), f64::from(given.longitude));
            assert_eq!(given.centre, None);
            (north, east, given.line())
        };
        let exact = "275, rue Notre-Dame Est, Montréal".to_owned();
        assert_eq!(
            given(&home, Precision::Exact),
            (45.508_84, -73.554_14, exact)
        );
        let city = "Montréal, CA".to_owned();
        assert_eq!(
            given(&home, Precision::City),
            (45.503, -73.569, city.clone())
        );
        let area = "45.5 ; -73.6, CA".to_owned();
        assert_eq!(given(&home, Precision::Approximate), (45.5, -73.6, area));
        // Sans centre connu, la ville arrondit : la saisie est peut-être une adresse.
        home.centre = None;
        assert_eq!(given(&home, Precision::City), (45.5, -73.6, city));
        assert!(Precision::Approximate < Precision::City && Precision::City < Precision::Exact);
    }

    #[test]
    fn chaque_module_a_son_fichier() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let of = |id: &str| root.join(MODULES).join(id).join(SETTINGS);
        // Une configuration d'avant la 0.11, sans place accordée.
        let old = "[modules.\"a.meteo\"]\nenabled = true\n[modules.\"a.meteo\".settings]\nville = \"Laval\"\n[modules.vieux]\nenabled = true\n";
        fs::write(root.join(FILE), old).unwrap();
        let mut config = Config::load(root).unwrap();
        assert_eq!(config.modules["a.meteo"].storage, Module::STORAGE);
        let meteo = |config: &mut Config, city: &str| {
            let module = config.modules.get_mut("a.meteo").unwrap();
            module
                .settings
                .insert("ville".to_owned(), Secret::new(city));
        };
        meteo(&mut config, "Québec");
        config
            .modules
            .insert("b.neuf".to_owned(), Module::default());
        config.save(root).unwrap();
        assert!(of("a.meteo").exists() && of("b.neuf").exists());
        assert_eq!(Config::load(root).unwrap(), config);
        // Une version précédente d'AlbertOS retrouve ce qu'elle avait écrit, et rien d'autre.
        let kept: toml::Table =
            toml::from_str(&fs::read_to_string(root.join(FILE)).unwrap()).unwrap();
        let kept = kept["modules"].as_table().unwrap();
        assert_eq!(kept["a.meteo"]["settings"]["ville"].as_str(), Some("Laval"));
        assert_eq!(kept.len(), 2);

        // Installé avant les profils, il reste à revoir ; un nouveau est fermé aux invités.
        assert_eq!(config.modules["a.meteo"].guest, None);
        assert_eq!(config.modules["b.neuf"].guest, Some(false));
        // Chacun a les siens, dans son dossier.
        let own = root.join(PEOPLE).join("p1/modules/b.neuf").join(SETTINGS);
        config
            .modules
            .insert("b.neuf@p1".to_owned(), Module::default());
        config.save(root).unwrap();
        assert!(own.exists());
        assert_eq!(Config::load(root).unwrap(), config);
        config.modules.remove("b.neuf@p1");
        config.save(root).unwrap();
        assert!(!own.exists());

        // Retiré, un module ne laisse ses secrets nulle part.
        config.modules.remove("a.meteo");
        config.save(root).unwrap();
        assert!(!of("a.meteo").exists());
        assert!(
            !fs::read_to_string(root.join(FILE))
                .unwrap()
                .contains("Laval")
        );
        // Un fichier abîmé n'arrête que son module, qui redemande un accord.
        fs::write(of("vieux"), "enabled = tru").unwrap();
        let config = Config::load(root).unwrap();
        assert_eq!(config.modules["vieux"], Module::default());
        assert!(config.modules.contains_key("b.neuf"));
        assert!(of("vieux").with_extension("invalide.toml").exists());
        // Un nom ne sort jamais du dossier.
        for id in ["../ailleurs", "/etc", "..", "a/b", ""] {
            let mut config = Config::default();
            config.modules.insert(id.to_owned(), Module::default());
            config.save(root).unwrap_err();
        }
    }

    #[test]
    fn erreur_sans_secret() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(FILE), "\n[llm]\napi_key = sk-1234\n").unwrap();
        let message = Config::load(folder.path()).unwrap_err().to_string();
        assert!(message.contains("ligne 3"), "{message}");
        assert!(!message.contains("1234"), "{message}");
    }

    #[test]
    fn distingue_local_et_en_ligne() {
        for local in [
            "http://localhost:11434/v1",
            "192.168.1.10:10300",
            "serveur:10200",
            "http://ollama.lan",
            "[::1]:10300",
        ] {
            assert!(is_local(local), "{local}");
        }
        for online in [
            "https://api.openai.com/v1",
            "8.8.8.8:10300",
            "",
            "https://local.example.com",
        ] {
            assert!(!is_local(online), "{online}");
        }
    }
}
