//! Ce qui est ouvert dans la page Média, et les ordres qu'on lui donne.
//!
//! Le lecteur lui-même est dans `albertos-media`. L'écran, l'administration, la voix et les
//! modules passent tous par les mêmes [ordres](Order).

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Sorte de média.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Musique, radio, balado, entrée ligne.
    Sound,
    /// Photo.
    Photo,
    /// Vidéo ou caméra.
    Film,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Photo => "photo",
            Self::Film => "film",
        }
    }

    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "photo" => Self::Photo,
            "film" => Self::Film,
            _ => Self::Sound,
        }
    }
}

/// Genre d'un média, dit par sa source. Il décide de la reprise et des sauts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Genre {
    /// Chanson ou pièce de musique.
    Song,
    /// Radio, sans début ni fin.
    Radio,
    /// Épisode de balado.
    Podcast,
    /// Livre audio.
    Book,
    /// Film ou vidéo.
    Film,
    /// Photo.
    Photo,
}

impl Genre {
    /// Vrai s'il s'écoute en plusieurs fois : il reprend où l'on s'était arrêté, et l'on y
    /// avance ou recule de trente secondes.
    #[must_use]
    pub fn is_long(self) -> bool {
        matches!(self, Self::Podcast | Self::Book | Self::Film)
    }
}

/// Jusqu'où un média a déjà été écouté.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Hearing {
    /// Jamais, ou à peine.
    #[default]
    New,
    /// Commencé : il reprendra où l'on s'est arrêté.
    Started,
    /// Jusqu'au bout.
    Done,
}

/// Avancement d'un média.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "is", content = "why")]
pub enum State {
    /// En train de s'ouvrir.
    Opening,
    /// En cours.
    Playing,
    /// Arrêté par la personne.
    Paused,
    /// Le flux s'est coupé, un nouvel essai vient.
    Reconnecting,
    /// N'a pas pu s'ouvrir, avec une phrase à montrer.
    Failed(String),
}

/// D'où vient un média, pour le retrouver plus tard : son adresse peut expirer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Origin {
    /// Identifiant de la source.
    pub source: String,
    /// Identifiant du média dans cette source.
    pub item: String,
}

/// Média que l'on peut rouvrir. L'adresse n'y est pas : elle peut expirer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// Où le retrouver.
    pub origin: Origin,
    /// Titre.
    pub title: String,
    /// Artiste, station ou lieu.
    pub subtitle: String,
    /// Adresse de la couverture, vide s'il n'y en a pas.
    pub cover: String,
    /// Sorte.
    pub kind: Kind,
}

/// Image encodée, partagée sans copie.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture(pub Arc<Vec<u8>>);

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({} octets)", self.0.len())
    }
}

/// Un média ouvert.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "des faits indépendants, montrés tels quels"
)]
pub struct Now {
    /// Numéro, qui change à chaque ouverture.
    pub id: u32,
    /// Sorte.
    pub kind: Kind,
    /// Genre.
    pub genre: Genre,
    /// Titre.
    pub title: String,
    /// Artiste, station ou lieu.
    pub subtitle: String,
    /// Nom affiché de la source.
    pub source: String,
    /// Couverture d'un son, ou la photo elle-même.
    pub picture: Option<Picture>,
    /// Vrai pour un direct.
    pub live: bool,
    /// Vrai si le flux donne lui-même le titre en cours.
    pub titled: bool,
    /// Avancement.
    pub state: State,
    /// Moment atteint, en secondes.
    pub position: f64,
    /// Durée, si elle est connue.
    pub length: Option<f64>,
    /// Vrai si un autre média suit.
    pub has_next: bool,
    /// Vrai si un autre média précède.
    pub has_previous: bool,
    /// Vrai si une vidéo a du son.
    pub has_sound: bool,
    /// Vrai si ce son est coupé.
    pub muted: bool,
    /// Pour le retrouver ; absent s'il ne se retrouve pas.
    pub origin: Option<Origin>,
    /// Vrai s'il est dans les favoris.
    pub favorite: bool,
    /// File entière, lui compris.
    pub queue: Arc<[Line]>,
    /// Son rang dans la file.
    pub place: usize,
    /// Chapitres, dans l'ordre ; vide s'il n'en a pas au moins deux.
    pub chapters: Arc<[Chapter]>,
}

impl Now {
    /// Rang du chapitre en cours.
    #[must_use]
    pub fn chapter(&self) -> Option<usize> {
        let started = |chapter: &Chapter| chapter.start <= self.position + 0.5;
        self.chapters.iter().rposition(started)
    }

    /// Début du chapitre suivant.
    #[must_use]
    pub fn next_chapter(&self) -> Option<f64> {
        let next = self.chapter().map_or(0, |place| place + 1);
        self.chapters.get(next).map(|chapter| chapter.start)
    }
}

/// Partie d'un balado, d'un livre ou d'un film.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Chapter {
    /// Titre ; vide, l'écran montre son numéro.
    #[serde(default)]
    pub title: String,
    /// Début, en secondes.
    pub start: f64,
}

/// Un média de la file, tel qu'il se lit dans la liste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Titre.
    pub title: String,
    /// Artiste, station ou lieu.
    pub subtitle: String,
}

/// Ce que montre la page Média. Une photo ou une caméra n'arrête pas la musique.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playing {
    /// Son en cours.
    pub sound: Option<Now>,
    /// Photo ou vidéo ouverte.
    pub view: Option<Now>,
}

impl Playing {
    /// Ce qui est au premier plan : la photo ou la vidéo, sinon le son.
    #[must_use]
    pub fn front(&self) -> Option<&Now> {
        self.view.as_ref().or(self.sound.as_ref())
    }
}

/// Ordre donné au lecteur. Sans précision, il porte sur ce qui est au premier plan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "order", content = "value")]
pub enum Order {
    /// Suspend.
    Pause,
    /// Reprend.
    Resume,
    /// Suspend ou reprend.
    Toggle,
    /// Ferme.
    Stop,
    /// Passe au chapitre suivant, sinon au média suivant.
    Next,
    /// Revient au début du chapitre ou du média, ou au précédent.
    Previous,
    /// Passe à ce rang de la file.
    Pick(usize),
    /// Va à ce chapitre.
    Chapter(usize),
    /// Va à ce moment, en secondes.
    Seek(f64),
    /// Avance, ou recule si le nombre est négatif, en secondes.
    Skip(f64),
    /// Coupe ou remet le son d'une vidéo.
    Mute(bool),
    /// Ajoute aux favoris, ou en retire.
    Favorite(bool),
}
