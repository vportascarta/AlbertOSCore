use crate::config::Display;
use crate::reminder::Reminder;
use crate::widget::Widget;
use crate::work::Work;

/// Ce que fait l'assistant, montré par l'animation de l'interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    /// Rien en cours.
    #[default]
    Idle,
    /// Le micro est ouvert.
    Listening,
    /// Transcription, LLM ou outil en cours.
    Thinking,
    /// La réponse est lue à voix haute.
    Speaking,
    /// La dernière demande a échoué.
    Error,
}

/// Déroulement d'un essai du micro.
#[derive(Debug, Clone, PartialEq)]
pub enum MicrophoneTest {
    /// La personne parle ; volume entre 0 et 1.
    Level(f32),
    /// Ce qu'elle a dit est rejoué.
    Replaying,
    /// Terminé : elle a dû s'entendre.
    Done,
    /// Le micro marche mais n'a rien capté.
    Silent,
    /// Le micro ou le haut-parleur ne répond pas.
    Failed(String),
}

/// Changement à montrer à l'écran.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Nouvelle activité de l'assistant.
    Phase(Phase),
    /// Volume du micro ou de la voix, entre 0 et 1.
    Level(f32),
    /// Nouvelle demande.
    Request {
        /// Ce qui a été compris.
        text: String,
        /// Numéro de sa [trace](crate::conversation::Conversation).
        trace: u64,
    },
    /// Nouveau tour du modèle : le texte suivant forme un autre message.
    Turn,
    /// Suite de la réponse en cours.
    ReplyPart(String),
    /// Texte complet du tour en cours ; remplace les morceaux déjà reçus.
    Reply(String),
    /// Un outil commence.
    ToolStarted,
    /// Un outil a fini.
    ToolEnded {
        /// Vrai s'il n'a pas abouti.
        failed: bool,
    },
    /// Un module a fait ce qu'un bouton demandait.
    Acted,
    /// Widgets produits par l'outil `source` pour la demande en cours.
    Widgets {
        /// Nom du module ou de l'outil.
        source: String,
        /// Blocs à afficher.
        widgets: Vec<Widget>,
    },
    /// Tuile permanente de `source` ; une liste vide la retire.
    Tile {
        /// Identifiant du module, qui ne change pas avec la langue.
        module: String,
        /// Nom affiché du module.
        source: String,
        /// Blocs à afficher.
        widgets: Vec<Widget>,
    },
    /// La personne demande une page de réglages, par son identifiant dans le [menu](crate::menu).
    OpenSettings(&'static str),
    /// La personne demande une page de widgets, par son rang.
    ShowPage(usize),
    /// Minuteurs et rappels, à chaque changement, le plus proche d'abord.
    Reminders(Vec<Reminder>),
    /// Des pièces jointes partent avec la demande : leurs noms, et le service en ligne qui les
    /// reçoit, s'il y en a un.
    Attached {
        /// Noms.
        names: Vec<String>,
        /// Service en ligne.
        online: Option<String>,
    },
    /// Travaux en arrière-plan, à chaque changement : ceux en cours, puis les derniers finis.
    Works(Vec<Work>),
    /// Un minuteur est terminé ou un rappel arrive.
    Rang(Reminder),
    /// Avancement d'un essai du micro.
    Microphone(MicrophoneTest),
    /// Message d'erreur destiné à l'utilisateur.
    Failure(String),
    /// Réglages qui changent l'affichage.
    Settings {
        /// Vrai si la voix ou le texte part vers un service en ligne.
        online: bool,
        /// Vrai si le bouton pour parler est utilisable.
        voice: bool,
        /// Thème, animations et widgets masqués.
        display: Display,
    },
}
