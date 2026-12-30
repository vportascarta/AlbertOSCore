//! Lecteur : ce qui est ouvert dans la page Média.
//!
//! Un seul fil tient l'état et reçoit les ordres. Le son et la photo, ou la vidéo, ont
//! chacun leur place : regarder une caméra n'arrête pas la musique.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::media::{
    Chapter, Genre, Kept, Kind, Line, Now, Order, Origin, Picture, Playing, State,
};
use albertos_core::voice::{Lane, Speaker};
use albertos_i18n::tr;
use albertos_link::media::{RATE, Work};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use wyoming::AudioFormat;

use crate::capture::{Capture, Input, Pace, ROOM};
use crate::decoder::{Decoder, Info, Output, Session};
use crate::print::Excerpt;
use crate::reel::{Clock, Frame, Shape};
use crate::shelf::Shelf;
use crate::source::Source;

/// Octets d'une seconde de son.
const SECOND: usize = RATE as usize * 4;
/// Morceaux de son gardés d'avance, d'un vingtième de seconde : huit secondes.
const AHEAD: usize = 160;
/// Images gardées d'avance : à 1080p, une cinquantaine de mégaoctets.
const FRAMES: usize = 8;
/// Son gardé d'un direct, en morceaux : au-delà, il prendrait du retard.
const LIVE: usize = 10;
/// Morceaux attendus avant de jouer ce qui vient du réseau : deux secondes.
const RESERVE: usize = 40;
/// Première attente avant de rouvrir un flux coupé ; elle double ensuite.
const RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
/// Essais pour un média qui n'est pas un direct.
const TRIES: u32 = 4;
/// Au-delà, un flux marchait bien : sa prochaine panne repart d'une courte attente.
const STEADY: Duration = Duration::from_secs(30);
/// Moment après lequel « précédent » revient au début.
const RESTART: f64 = 5.0;
/// Secondes écoutées entre deux notes du moment atteint.
const SAVED: f64 = 30.0;
/// Si près de la fin, un média repart du début.
const NEARLY: f64 = 30.0;
/// Chapitres gardés.
const CHAPTERS: usize = 500;
/// Côté d'une couverture, en pixels.
const COVER: (u32, u32) = (720, 720);
/// Taille d'une photo affichée, au plus.
const PHOTO: (u32, u32) = (1_920, 1_920);

/// Commande celui qui envoie le son, comme un téléphone.
#[derive(Clone)]
pub struct Remote(pub Arc<dyn Fn(Order) + Send + Sync>);

impl fmt::Debug for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Remote")
    }
}

impl PartialEq for Remote {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Un média à ouvrir.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Où le prendre.
    pub source: Source,
    /// Titre ; vide, celui du fichier sert.
    pub title: String,
    /// Artiste, station ou lieu ; vide, celui du fichier sert.
    pub subtitle: String,
    /// Titre à défaut des deux autres.
    pub fallback: String,
    /// Image à montrer pour un son.
    pub cover: Option<Source>,
    /// Adresse de cette image, pour les favoris.
    pub cover_url: String,
    /// Vrai pour un direct.
    pub live: bool,
    /// Genre dit par la source ; absent, le contenu le laisse deviner.
    pub genre: Option<Genre>,
    /// Chapitres donnés par la source ; vide, ceux du fichier servent.
    pub chapters: Vec<Chapter>,
    /// Reçoit pause, reprise, suivant et précédent.
    pub remote: Option<Remote>,
    /// Pour le retrouver plus tard.
    pub origin: Option<Origin>,
}

/// Textes d'un média déjà ouvert.
#[derive(Debug, Clone, PartialEq)]
pub struct About {
    /// Titre.
    pub title: String,
    /// Artiste, station ou lieu.
    pub subtitle: String,
    /// Image à montrer.
    pub cover: Option<Source>,
}

/// Numéro et propriétaire de ce qui est à chaque place.
type Owners = Arc<RwLock<[Option<(u32, String)>; 2]>>;

enum Command {
    Open {
        id: u32,
        owner: String,
        name: String,
        items: Vec<Item>,
        start: usize,
    },
    Update(u32, About),
    Close(u32),
    /// Image trouvée ailleurs pour ce média, à ce rang de sa file.
    Picture(u32, usize, Picture),
    /// Pochette du morceau de ce titre.
    Cover(u32, usize, String, Picture),
    Order(Order),
    OrderSound(Order),
    /// Nouvelles d'un média en cours, avec son numéro.
    News(u32, News),
}

enum News {
    Known(Box<Info>),
    Picture(Picture),
    Playing,
    Reconnecting,
    Position(f64),
    Title(String),
    /// Fini, normalement ou non.
    Ended(Option<String>),
}

/// Accès au lecteur ; les clones désignent le même.
#[derive(Clone)]
pub struct Player {
    commands: mpsc::UnboundedSender<Command>,
    playing: watch::Receiver<Playing>,
    /// Qui a ouvert quoi, pour qu'un module ne touche qu'à ce qui est à lui.
    owners: Owners,
    next: Arc<AtomicU32>,
    frames: watch::Receiver<Option<Frame>>,
    screen: Arc<Mutex<(u32, u32)>>,
    excerpt: Ear,
}

/// Dernières secondes de son ; absent si personne n'en a besoin.
type Ear = Arc<Mutex<Option<Excerpt>>>;

impl fmt::Debug for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

impl Player {
    /// Prépare le lecteur, qui joue sur `speaker`. Demande un moteur tokio en marche.
    #[must_use]
    pub fn new(decoder: Decoder, speaker: Arc<dyn Speaker>, shelf: Shelf) -> Self {
        let (commands, queue) = mpsc::unbounded_channel();
        let (publish, playing) = watch::channel(Playing::default());
        let owners = Arc::default();
        let (film, frames) = watch::channel(None);
        let screen = Arc::new(Mutex::new((1_280, 720)));
        let excerpt = Ear::default();
        let desk = Desk {
            decoder,
            speaker,
            shelf,
            publish,
            owners: Arc::clone(&owners),
            commands: commands.downgrade(),
            decks: [None, None],
            film: Arc::new(film),
            screen: Arc::clone(&screen),
            excerpt: Arc::clone(&excerpt),
        };
        tokio::spawn(desk.run(queue));
        Self {
            commands,
            playing,
            owners,
            next: Arc::new(AtomicU32::new(1)),
            frames,
            screen,
            excerpt,
        }
    }

    /// Ouvre `items` à partir de `start`, pour `owner`, montré sous le nom `name`.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'y a rien à ouvrir.
    pub fn open(
        &self,
        owner: &str,
        name: &str,
        items: Vec<Item>,
        start: usize,
    ) -> Result<u32, Error> {
        if start >= items.len() {
            return Err(Error::tool(tr!("rien à ouvrir")));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.send(Command::Open {
            id,
            owner: owner.to_owned(),
            name: name.to_owned(),
            items,
            start,
        });
        Ok(id)
    }

    /// Change les textes du média `id`, ouvert par `owner`.
    ///
    /// # Errors
    ///
    /// Échoue si ce média n'est plus ouvert, ou l'est par un autre.
    pub fn update(&self, owner: &str, id: u32, about: About) -> Result<(), Error> {
        self.check(owner, id)?;
        self.send(Command::Update(id, about));
        Ok(())
    }

    /// Ferme le média `id`, ouvert par `owner`.
    ///
    /// # Errors
    ///
    /// Échoue si ce média n'est plus ouvert, ou l'est par un autre.
    pub fn close(&self, owner: &str, id: u32) -> Result<(), Error> {
        self.check(owner, id)?;
        self.send(Command::Close(id));
        Ok(())
    }

    /// Ferme tout ce que `owner` a ouvert, parce qu'il quitte l'appareil.
    pub fn leave(&self, owner: &str) {
        let owners = self.owners.read().unwrap_or_else(PoisonError::into_inner);
        for (id, _) in owners.iter().flatten().filter(|known| known.1 == owner) {
            self.send(Command::Close(*id));
        }
    }

    /// Avancement du média `id` ouvert par `owner` ; rien s'il est fermé.
    #[must_use]
    pub fn status(&self, owner: &str, id: u32) -> Option<State> {
        self.check(owner, id).ok()?;
        let playing = self.playing.borrow();
        let both = [playing.sound.as_ref(), playing.view.as_ref()];
        both.into_iter()
            .flatten()
            .find(|now| now.id == id)
            .map(|now| now.state.clone())
    }

    fn check(&self, owner: &str, id: u32) -> Result<(), Error> {
        let owners = self.owners.read().unwrap_or_else(PoisonError::into_inner);
        let mine = |known: &(u32, String)| known.0 == id && known.1 == owner;
        if owners.iter().flatten().any(mine) {
            Ok(())
        } else {
            Err(Error::tool(tr!("ce média n’est plus ouvert")))
        }
    }

    /// Donne un ordre.
    pub fn order(&self, order: Order) {
        self.send(Command::Order(order));
    }

    /// Donne un ordre au son, même derrière une photo ou une vidéo.
    pub fn order_sound(&self, order: Order) {
        self.send(Command::OrderSound(order));
    }

    /// Ce qui est ouvert en ce moment.
    #[must_use]
    pub fn now(&self) -> Playing {
        self.playing.borrow().clone()
    }

    /// Garde, ou non, les dernières secondes de son pour [`Player::excerpt`].
    pub fn set_listening(&self, listening: bool) {
        let mut excerpt = self.excerpt.lock().unwrap_or_else(PoisonError::into_inner);
        if excerpt.is_some() != listening {
            *excerpt = listening.then(Excerpt::default);
        }
    }

    /// Huit dernières secondes entendues, en mono à 16 kHz.
    #[must_use]
    pub fn excerpt(&self) -> Option<Vec<i16>> {
        let excerpt = self.excerpt.lock().unwrap_or_else(PoisonError::into_inner);
        excerpt.as_ref()?.take()
    }

    /// Donne sa pochette au morceau `title` d'une radio ou d'une file, s'il passe toujours.
    ///
    /// # Errors
    ///
    /// Échoue si ce média n'est plus ouvert, ou l'est par un autre.
    pub fn set_cover(
        &self,
        owner: &str,
        id: u32,
        place: usize,
        title: &str,
        picture: Picture,
    ) -> Result<(), Error> {
        self.check(owner, id)?;
        self.send(Command::Cover(id, place, title.to_owned(), picture));
        Ok(())
    }

    /// Donne une image au média `id`, s'il en est toujours au rang `place` de sa file.
    ///
    /// # Errors
    ///
    /// Échoue si ce média n'est plus ouvert, ou l'est par un autre.
    pub fn set_picture(
        &self,
        owner: &str,
        id: u32,
        place: usize,
        picture: Picture,
    ) -> Result<(), Error> {
        self.check(owner, id)?;
        self.send(Command::Picture(id, place, picture));
        Ok(())
    }

    /// Suit les images de la vidéo ouverte.
    #[must_use]
    pub fn frames(&self) -> watch::Receiver<Option<Frame>> {
        self.frames.clone()
    }

    /// Taille de l'écran : une vidéo est décodée à cette taille.
    pub fn set_screen(&self, width: u32, height: u32) {
        *self.screen.lock().unwrap_or_else(PoisonError::into_inner) = (width, height);
    }

    /// Suit ce qui est ouvert.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<Playing> {
        self.playing.clone()
    }

    fn send(&self, command: Command) {
        // Le lecteur vit aussi longtemps que ses accès.
        drop(self.commands.send(command));
    }
}

/// Place du son ou de l'image, avec sa file.
struct Deck {
    now: Now,
    name: String,
    items: Vec<Item>,
    place: usize,
    info: Info,
    /// Lecture en cours ; absente en pause ou pour une photo.
    task: Option<JoinHandle<()>>,
    /// Moment retenu en dernier, pour reprendre là.
    saved: f64,
    /// Vrai si le son a été mis en pause par ce qui est venu devant.
    yielded: bool,
    /// Image donnée par la source, comme le logo d'une station.
    logo: Option<Picture>,
}

impl Deck {
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    /// Un autre morceau passe en direct : la pochette du précédent laisse place au logo.
    fn retitled(&mut self, before: &str) {
        if self.now.live && self.now.title != before {
            self.now.picture.clone_from(&self.logo);
        }
    }

    fn item(&self) -> &Item {
        &self.items[self.place]
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.stop();
    }
}

const SOUND: usize = 0;
const VIEW: usize = 1;

struct Desk {
    decoder: Decoder,
    speaker: Arc<dyn Speaker>,
    shelf: Shelf,
    publish: watch::Sender<Playing>,
    owners: Owners,
    commands: mpsc::WeakUnboundedSender<Command>,
    decks: [Option<Deck>; 2],
    film: Arc<watch::Sender<Option<Frame>>>,
    screen: Arc<Mutex<(u32, u32)>>,
    excerpt: Ear,
}

impl Desk {
    async fn run(mut self, mut queue: mpsc::UnboundedReceiver<Command>) {
        while let Some(command) = queue.recv().await {
            match command {
                Command::Open {
                    id,
                    owner,
                    name,
                    items,
                    start,
                } => self.open(id, owner, name, items, start),
                Command::Update(id, about) => self.update(id, about),
                Command::Close(id) => {
                    if let Some(place) = self.place(id) {
                        self.close(place);
                    }
                }
                Command::Picture(id, rank, picture) => {
                    let deck = self.place(id).and_then(|place| self.decks[place].as_mut());
                    if let Some(deck) = deck.filter(|deck| deck.place == rank) {
                        deck.now.picture = Some(picture);
                    }
                }
                Command::Cover(id, rank, title, picture) => {
                    let deck = self.place(id).and_then(|place| self.decks[place].as_mut());
                    if let Some(deck) =
                        deck.filter(|deck| deck.place == rank && deck.now.title == title)
                    {
                        deck.now.picture = Some(picture);
                    }
                }
                Command::Order(order) => {
                    let place = if self.decks[VIEW].is_some() {
                        VIEW
                    } else {
                        SOUND
                    };
                    self.obey(place, order);
                }
                Command::OrderSound(order) => self.obey(SOUND, order),
                Command::News(id, news) => self.hear(id, news),
            }
            self.show();
        }
    }

    fn show(&self) {
        let now = |place: usize| self.decks[place].as_ref().map(|deck| deck.now.clone());
        let playing = Playing {
            sound: now(SOUND),
            view: now(VIEW),
        };
        self.publish.send_if_modified(|current| {
            let changed = *current != playing;
            *current = playing;
            changed
        });
    }

    fn place(&self, id: u32) -> Option<usize> {
        let mine = |deck: &Option<Deck>| deck.as_ref().is_some_and(|deck| deck.now.id == id);
        self.decks.iter().position(mine)
    }

    fn own(&self, place: usize, owner: Option<(u32, String)>) {
        let mut owners = self.owners.write().unwrap_or_else(PoisonError::into_inner);
        owners[place] = owner;
    }

    fn owner(&self, place: usize) -> Option<String> {
        let owners = self.owners.read().unwrap_or_else(PoisonError::into_inner);
        owners[place].as_ref().map(|(_, owner)| owner.clone())
    }

    /// Ouvre un média. Sa sorte n'est connue qu'après l'avoir examiné : en attendant, il est
    /// à la place du son s'il en a l'air, et change de place ensuite.
    fn open(&mut self, id: u32, owner: String, name: String, items: Vec<Item>, start: usize) {
        let place = if looks_seen(&items[start].source) {
            VIEW
        } else {
            SOUND
        };
        self.close(place);
        self.own(place, Some((id, owner)));
        self.decks[place] = Some(self.deck(id, name, items, start, place));
    }

    fn deck(&self, id: u32, name: String, items: Vec<Item>, start: usize, place: usize) -> Deck {
        let item = &items[start];
        let kind = if place == VIEW {
            Kind::Film
        } else {
            Kind::Sound
        };
        let now = Now {
            id,
            kind,
            genre: item
                .genre
                .unwrap_or(if item.live { Genre::Radio } else { Genre::Song }),
            title: name_of(item).to_owned(),
            subtitle: item.subtitle.clone(),
            source: name.clone(),
            picture: None,
            live: item.live,
            titled: false,
            state: State::Opening,
            position: 0.0,
            length: None,
            has_next: start + 1 < items.len() || item.remote.is_some(),
            has_previous: start > 0 || item.remote.is_some(),
            has_sound: false,
            muted: item.live && place == VIEW,
            favorite: item
                .origin
                .as_ref()
                .is_some_and(|origin| self.shelf.is_favorite(origin)),
            origin: item.origin.clone(),
            queue: queue_of(&items),
            place: start,
            chapters: Arc::default(),
        };
        let (decoder, source, cover) = (
            self.decoder.clone(),
            item.source.clone(),
            item.cover.clone(),
        );
        let news = self.news(id);
        let task = tokio::spawn(async move {
            if let Source::Input(_) = source {
                // Une prise n'a rien à examiner, et l'ouvrir deux fois échouerait.
                let info = Info {
                    sound: true,
                    ..Info::default()
                };
                return news.tell(News::Known(Box::new(info)));
            }
            match decoder.probe(&source).await {
                Ok(info) => {
                    let shown = info.cover.then_some(&source).or(cover.as_ref());
                    let photo = info.picture.is_some() && info.rate.is_none() && !info.sound;
                    let (shown, size) = if photo {
                        (Some(&source), PHOTO)
                    } else {
                        (shown, COVER)
                    };
                    let shown = shown.cloned();
                    news.tell(News::Known(Box::new(info)));
                    if let Some(shown) = shown
                        && let Ok(picture) = decoder.still(&shown, size, 0.0).await
                    {
                        news.tell(News::Picture(Picture(Arc::new(picture))));
                    } else if photo {
                        news.tell(News::Ended(Some(tr!("Photo illisible").to_owned())));
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "{}", tr!("média refusé"));
                    news.tell(News::Ended(Some(error.message().to_owned())));
                }
            }
        });
        // L'examen se termine seul ; il n'est pas ce que « pause » arrête.
        drop(task);
        Deck {
            now,
            name,
            items,
            place: start,
            info: Info::default(),
            task: None,
            saved: 0.0,
            yielded: false,
            logo: None,
        }
    }

    fn news(&self, id: u32) -> Teller {
        Teller {
            id,
            commands: self.commands.clone(),
        }
    }

    /// Retient où l'on en est dans ce qui s'écoute en plusieurs fois.
    fn save(&mut self, place: usize) {
        if let Some(deck) = &mut self.decks[place]
            && deck.now.genre.is_long()
            && let Some(origin) = &deck.now.origin
            && (deck.now.position - deck.saved).abs() > 1.0
        {
            deck.saved = deck.now.position;
            // Il ne restait que le générique.
            let over = |length: f64| deck.now.position >= length - NEARLY && length > 2.0 * NEARLY;
            if deck.now.length.is_some_and(over) {
                self.shelf.set_heard(origin);
            } else {
                self.shelf.set_position(origin, Some(deck.now.position));
            }
        }
    }

    /// Passe au suivant après la fin. Écouté jusqu'au bout, un média repartira du début.
    fn finish(&mut self, place: usize) {
        let Some(deck) = &mut self.decks[place] else {
            return;
        };
        deck.saved = deck.now.position;
        if deck.now.genre.is_long()
            && let Some(origin) = &deck.now.origin
        {
            self.shelf.set_heard(origin);
        }
        if deck.place + 1 < deck.items.len() {
            let to = deck.place + 1;
            self.turn(place, to);
        } else {
            self.close(place);
        }
    }

    /// Ferme une place. La musique mise de côté pour elle reprend.
    fn close(&mut self, place: usize) {
        self.save(place);
        self.decks[place] = None;
        self.own(place, None);
        if place == VIEW {
            self.film.send_replace(None);
        }
        if place == VIEW
            && let Some(deck) = &mut self.decks[SOUND]
            && std::mem::take(&mut deck.yielded)
        {
            self.play(SOUND);
        }
    }

    /// Met la musique de côté pour une vidéo qui a du son.
    fn yield_sound(&mut self) {
        if let Some(deck) = &mut self.decks[SOUND]
            && matches!(
                deck.now.state,
                State::Playing | State::Reconnecting | State::Opening
            )
        {
            deck.stop();
            deck.now.state = State::Paused;
            deck.yielded = true;
        }
    }

    /// Lance, ou relance, la lecture d'une place à son moment actuel.
    fn play(&mut self, place: usize) {
        let news = match &self.decks[place] {
            Some(deck) => self.news(deck.now.id),
            None => return,
        };
        let audible = |deck: &Deck| deck.info.sound && !deck.now.muted;
        if place == VIEW && self.decks[VIEW].as_ref().is_some_and(audible) {
            self.yield_sound();
        }
        let Some(deck) = &mut self.decks[place] else {
            return;
        };
        if deck.now.kind == Kind::Photo {
            deck.now.state = State::Playing;
            return;
        }
        deck.stop();
        deck.now.state = State::Opening;
        // Un extrait à cheval sur deux morceaux n'en reconnaîtrait aucun.
        if let Some(excerpt) = &mut *self.excerpt.lock().unwrap_or_else(PoisonError::into_inner) {
            excerpt.clear();
        }
        let screen = *self.screen.lock().unwrap_or_else(PoisonError::into_inner);
        let film = deck
            .info
            .picture
            .filter(|_| place == VIEW)
            .map(|picture| Film {
                shape: Shape::fit(picture, deck.info.rate, screen),
                sound: deck.info.sound && !deck.now.muted,
                screen: Arc::clone(&self.film),
            });
        let track = Track {
            film,
            excerpt: Arc::clone(&self.excerpt),
            decoder: self.decoder.clone(),
            speaker: Arc::clone(&self.speaker),
            source: deck.item().source.clone(),
            live: deck.now.live,
            near: matches!(deck.item().source, Source::File(_)),
            news,
        };
        deck.task = Some(tokio::spawn(track.run(deck.now.position)));
    }

    fn turn(&mut self, place: usize, to: usize) {
        self.save(place);
        let Some(mut deck) = self.decks[place].take() else {
            return;
        };
        deck.stop();
        let (id, items) = (deck.now.id, std::mem::take(&mut deck.items));
        self.decks[place] = Some(self.deck(id, deck.name.clone(), items, to, place));
    }

    fn update(&mut self, id: u32, about: About) {
        let news = self.news(id);
        let decoder = self.decoder.clone();
        if let Some(place) = self.place(id)
            && let Some(deck) = &mut self.decks[place]
        {
            let before = std::mem::replace(&mut deck.now.title, about.title);
            deck.now.subtitle = about.subtitle;
            deck.retitled(&before);
            if let Some(cover) = about.cover {
                tokio::spawn(async move {
                    if let Ok(picture) = decoder.still(&cover, COVER, 0.0).await {
                        news.tell(News::Picture(Picture(Arc::new(picture))));
                    }
                });
            }
        }
    }

    fn obey(&mut self, place: usize, order: Order) {
        let Some(deck) = &mut self.decks[place] else {
            return;
        };
        let stopped = matches!(deck.now.state, State::Paused | State::Failed(_));
        if let Some(Remote(send)) = &deck.item().remote {
            match order {
                // Le téléphone a la file : la suite viendra de lui.
                Order::Next | Order::Previous => return send(order),
                Order::Pause | Order::Stop => send(Order::Pause),
                Order::Resume => send(Order::Resume),
                Order::Toggle => send(if stopped { Order::Resume } else { Order::Pause }),
                _ => {}
            }
        }
        match order {
            Order::Toggle | Order::Resume if stopped => self.play(place),
            Order::Pause | Order::Toggle => {
                if deck.now.kind != Kind::Photo && !stopped {
                    deck.stop();
                    deck.now.state = State::Paused;
                }
                deck.yielded = false;
                self.save(place);
            }
            Order::Stop => self.close(place),
            Order::Next if let Some(start) = deck.now.next_chapter() => self.seek(place, start),
            Order::Chapter(rank) => {
                if let Some(start) = deck.now.chapters.get(rank).map(|chapter| chapter.start) {
                    self.seek(place, start);
                }
            }
            Order::Next if deck.now.has_next => {
                let to = deck.place + 1;
                self.turn(place, to);
            }
            Order::Pick(to) if to != deck.place && to < deck.items.len() => self.turn(place, to),
            // Toucher celui qui joue ne le recommence pas, mais relance celui qui s'est arrêté.
            Order::Pick(to) if to == deck.place && stopped => self.play(place),
            Order::Next | Order::Resume | Order::Pick(_) => {}
            Order::Previous if let Some(start) = back(&deck.now) => self.seek(place, start),
            Order::Previous if deck.now.has_previous && deck.now.position < RESTART => {
                let to = deck.place - 1;
                self.turn(place, to);
            }
            Order::Previous => self.seek(place, 0.0),
            Order::Seek(to) => self.seek(place, to),
            Order::Skip(by) => {
                let to = deck.now.position + by;
                self.seek(place, to);
            }
            Order::Mute(muted) => {
                if deck.now.has_sound && deck.now.muted != muted {
                    deck.now.muted = muted;
                    self.play(place);
                    // Coupé : la musique mise de côté reprend.
                    if muted
                        && let Some(sound) = &mut self.decks[SOUND]
                        && std::mem::take(&mut sound.yielded)
                    {
                        self.play(SOUND);
                    }
                }
            }
            Order::Favorite(favorite) => {
                if let Some(kept) = kept(deck) {
                    // Pas enregistré, le cœur ne prétend pas le contraire.
                    if self.shelf.set_favorite(&kept, favorite) {
                        deck.now.favorite = favorite;
                    }
                }
            }
        }
    }

    fn seek(&mut self, place: usize, to: f64) {
        if let Some(deck) = &mut self.decks[place]
            && !deck.now.live
            && deck.now.kind != Kind::Photo
        {
            // La toute fin passerait au suivant sans que rien ne s'entende.
            let last = deck
                .now
                .length
                .map_or(f64::MAX, |length| (length - 1.0).max(0.0));
            deck.now.position = to.clamp(0.0, last);
            if deck.now.state != State::Paused {
                self.play(place);
            }
        }
    }

    fn hear(&mut self, id: u32, news: News) {
        let Some(place) = self.place(id) else {
            return;
        };
        let Some(deck) = &mut self.decks[place] else {
            return;
        };
        match news {
            News::Known(info) => self.know(place, *info),
            News::Picture(picture) => {
                deck.logo = Some(picture.clone());
                deck.now.picture = Some(picture);
                if deck.now.kind == Kind::Photo {
                    deck.now.state = State::Playing;
                }
            }
            News::Playing => deck.now.state = State::Playing,
            News::Reconnecting => deck.now.state = State::Reconnecting,
            News::Position(position) => {
                deck.now.position = position;
                // Une coupure de courant ne fait perdre que ces quelques secondes.
                if (position - deck.saved).abs() > SAVED {
                    self.save(place);
                }
            }
            News::Title(title) => {
                // La station garde son nom, le morceau prend le titre.
                let station = deck.item().title.clone();
                deck.now.titled = !title.is_empty();
                let before = std::mem::take(&mut deck.now.title);
                (deck.now.title, deck.now.subtitle) = if title.is_empty() {
                    (station, deck.item().subtitle.clone())
                } else {
                    (title, station)
                };
                deck.retitled(&before);
            }
            News::Ended(None) => self.finish(place),
            News::Ended(Some(why)) => {
                deck.stop();
                deck.now.state = State::Failed(why);
            }
        }
    }

    /// Range un média examiné à sa vraie place, puis le lance.
    fn know(&mut self, place: usize, info: Info) {
        let Some(mut deck) = self.decks[place].take() else {
            return;
        };
        let seen = info.picture.is_some() && !info.cover;
        deck.now.kind = match (seen, info.rate) {
            (false, _) => Kind::Sound,
            (true, None) if !info.sound => Kind::Photo,
            (true, _) => Kind::Film,
        };
        let right = if seen { VIEW } else { SOUND };
        if deck.item().title.is_empty() && !info.title.is_empty() {
            deck.now.title.clone_from(&info.title);
        }
        if deck.now.subtitle.is_empty() {
            deck.now.subtitle = info.artist.clone();
        }
        deck.now.length = if deck.now.live { None } else { info.seconds };
        deck.now.has_sound = info.sound;
        deck.now.chapters = chapters_of(deck.item(), &info, deck.now.length);
        deck.now.genre = genre_of(deck.item(), deck.now.kind, !deck.now.chapters.is_empty());
        deck.now.muted &= right == VIEW;
        deck.info = info;
        if right != place {
            let owner = self.owner(place);
            self.own(place, None);
            let id = deck.now.id;
            self.close(right);
            self.own(right, owner.map(|owner| (id, owner)));
        }
        if let Some(kept) = kept(&deck) {
            self.shelf.note(&kept);
        }
        // Ouvert de nouveau, il reprend où l'on s'était arrêté.
        if deck.now.genre.is_long()
            && deck.now.position <= 0.0
            && let Some(origin) = &deck.now.origin
            && let Some(position) = self.shelf.position(origin)
            && deck
                .now
                .length
                .is_some_and(|length| position < length - NEARLY)
        {
            (deck.now.position, deck.saved) = (position, position);
        }
        let waits = deck.now.state == State::Paused;
        self.decks[right] = Some(deck);
        if !waits {
            self.play(right);
        }
    }
}

/// Genre dit par la source, sinon celui que le contenu laisse deviner.
fn genre_of(item: &Item, kind: Kind, chapters: bool) -> Genre {
    let book = |path: &Path| {
        let end = path.extension();
        end.is_some_and(|end| end.eq_ignore_ascii_case("m4b"))
    };
    match (item.genre, kind, &item.source) {
        (Some(genre), ..) => genre,
        (None, Kind::Photo, _) => Genre::Photo,
        _ if item.live => Genre::Radio,
        (None, Kind::Film, _) => Genre::Film,
        (None, Kind::Sound, Source::File(path)) if chapters || book(path) => Genre::Book,
        (None, Kind::Sound, _) => Genre::Song,
    }
}

/// Où « précédent » mène parmi les chapitres : au début de celui en cours, ou au précédent si
/// l'on y est déjà. Rien au début du premier.
fn back(now: &Now) -> Option<f64> {
    let place = now.chapter()?;
    let start = now.chapters[place].start;
    if now.position - start >= RESTART {
        return Some(start);
    }
    let before = place.checked_sub(1)?;
    Some(now.chapters[before].start)
}

/// Chapitres utiles, dans l'ordre : un seul n'apprend rien, et un moment hors du média mène
/// nulle part.
fn chapters_of(item: &Item, info: &Info, length: Option<f64>) -> Arc<[Chapter]> {
    let known = if item.chapters.is_empty() {
        &info.chapters
    } else {
        &item.chapters
    };
    let Some(length) = length else {
        return Arc::default();
    };
    let inside = known
        .iter()
        .filter(|chapter| (0.0..length).contains(&chapter.start));
    let mut chapters: Vec<Chapter> = inside.take(CHAPTERS).cloned().collect();
    chapters.sort_by(|one, other| one.start.total_cmp(&other.start));
    if chapters.len() < 2 {
        return Arc::default();
    }
    chapters.into()
}

/// Titre donné par la source, ou celui qui le remplace.
fn name_of(item: &Item) -> &str {
    if item.title.is_empty() {
        &item.fallback
    } else {
        &item.title
    }
}

fn queue_of(items: &[Item]) -> Arc<[Line]> {
    let line = |item: &Item| Line {
        title: name_of(item).to_owned(),
        subtitle: item.subtitle.clone(),
    };
    items.iter().map(line).collect()
}

/// Ce qu'il faut retenir d'un média pour le rouvrir. Rien d'un téléphone ou d'une prise :
/// débranchés, ils ne mèneraient nulle part, et leur source est déjà sur la page.
fn kept(deck: &Deck) -> Option<Kept> {
    let item = deck.item();
    if let Source::Input(_) = item.source {
        return None;
    }
    Some(Kept {
        origin: item.origin.clone()?,
        title: if item.title.is_empty() {
            deck.now.title.clone()
        } else {
            item.title.clone()
        },
        subtitle: if item.subtitle.is_empty() {
            deck.now.subtitle.clone()
        } else {
            item.subtitle.clone()
        },
        cover: item.cover_url.clone(),
        kind: deck.now.kind,
    })
}

/// Vrai si une adresse annonce plutôt une image qu'un son.
fn looks_seen(source: &Source) -> bool {
    let name = match source {
        Source::Address { url, .. } if url.scheme().starts_with("rtsp") => return true,
        Source::Address { url, .. } => url.path().to_owned(),
        Source::File(path) => path.to_string_lossy().into_owned(),
        Source::Input(_) => return false,
    };
    let end = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let seen = [
        "jpg", "jpeg", "png", "webp", "mp4", "mkv", "mov", "avi", "webm", "m4v", "ts",
    ];
    seen.contains(&end.as_str())
}

/// Sépare les images et le son d'une vidéo. En direct, ce qui ne se montre pas tout de suite se
/// perd ; sinon, `ffmpeg` attend.
async fn sort(
    mut session: Session,
    images: mpsc::Sender<Vec<u8>>,
    sound: mpsc::Sender<Vec<u8>>,
    live: bool,
) -> Result<(), String> {
    loop {
        let (to, bytes) = match session.next().await {
            Some(Output::Frame(pixels)) => (&images, pixels),
            Some(Output::Sound(bytes)) => (&sound, bytes),
            Some(Output::Title(_)) => continue,
            Some(Output::Done) => return Ok(()),
            Some(Output::Failed(detail)) => return Err(detail),
            None => return Err(String::new()),
        };
        if live {
            drop(to.try_send(bytes));
        } else if to.send(bytes).await.is_err() {
            return Ok(());
        }
    }
}

/// Donne des nouvelles au lecteur, s'il vit encore.
#[derive(Clone)]
struct Teller {
    id: u32,
    commands: mpsc::WeakUnboundedSender<Command>,
}

impl Teller {
    fn tell(&self, news: News) {
        if let Some(commands) = self.commands.upgrade() {
            drop(commands.send(Command::News(self.id, news)));
        }
    }
}

/// Lecture d'un son ou d'une vidéo.
struct Track {
    decoder: Decoder,
    speaker: Arc<dyn Speaker>,
    source: Source,
    live: bool,
    /// Vrai pour un fichier de l'appareil, qui n'a pas besoin de réserve.
    near: bool,
    news: Teller,
    /// Images à montrer ; absent pour un son.
    film: Option<Film>,
    excerpt: Ear,
}

/// Ce qu'une vidéo demande de plus.
struct Film {
    shape: Shape,
    /// Faux si le son est coupé : il n'est alors même pas décodé.
    sound: bool,
    screen: Arc<watch::Sender<Option<Frame>>>,
}

impl Track {
    /// Retient ce son, si quelqu'un veut le reconnaître.
    fn note(&self, bytes: &[u8]) {
        let mut excerpt = self.excerpt.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(excerpt) = &mut *excerpt {
            excerpt.push(bytes);
        }
    }

    /// Joue à partir de `position`, et rouvre un flux coupé.
    async fn run(self, mut position: f64) {
        let mut pause = RETRY;
        let mut failures = 0;
        loop {
            let start = Instant::now();
            let ended = match &self.film {
                None if let Source::Input(input) = &self.source => self.listen(input).await,
                Some(film) => self.show(film, &mut position).await,
                None => self.once(&mut position).await,
            };
            let why = match ended {
                Ok(()) if !self.live => return self.news.tell(News::Ended(None)),
                Ok(()) => String::new(),
                Err(why) => why,
            };
            if start.elapsed() > STEADY {
                (pause, failures) = (RETRY, 0);
            }
            failures += 1;
            tracing::warn!(why, failures, "{}", tr!("lecture interrompue"));
            if self.near || !self.live && failures >= TRIES {
                let why = tr!("La lecture s’est arrêtée").to_owned();
                return self.news.tell(News::Ended(Some(why)));
            }
            self.news.tell(News::Reconnecting);
            sleep(pause).await;
            pause = (pause * 2).min(LONGEST_RETRY);
        }
    }

    async fn once(&self, position: &mut f64) -> Result<(), String> {
        let work = Work::Sound { start: *position };
        let session = self.decoder.play(&self.source, work).await;
        let mut session = session.map_err(|error| error.to_string())?;
        let (ahead, mut ready) = mpsc::channel::<Vec<u8>>(AHEAD);
        let read = async move {
            loop {
                match session.next().await {
                    Some(Output::Sound(bytes)) => {
                        if ahead.send(bytes).await.is_err() {
                            return Ok(());
                        }
                    }
                    Some(Output::Title(title)) => self.news.tell(News::Title(title)),
                    Some(Output::Frame(_)) => {}
                    Some(Output::Done) => return Ok(()),
                    Some(Output::Failed(detail)) => return Err(detail),
                    None => return Err(String::new()),
                }
            }
        };
        let (sound, heard) = mpsc::channel(1);
        let feed = async {
            let mut told = None;
            loop {
                // À court, il refait sa réserve plutôt que de hacher.
                if !self.near && ready.is_empty() {
                    while ready.len() < RESERVE && !ready.is_closed() {
                        sleep(Duration::from_millis(50)).await;
                    }
                }
                let Some(bytes) = ready.recv().await else {
                    break;
                };
                #[expect(clippy::cast_precision_loss, reason = "un morceau est court")]
                let seconds = bytes.len() as f64 / SECOND as f64;
                let format = AudioFormat {
                    rate: RATE,
                    width: 2,
                    channels: 2,
                };
                self.note(&bytes);
                if sound.send((format, bytes)).await.is_err() {
                    break;
                }
                *position += seconds;
                if told.is_none() {
                    self.news.tell(News::Playing);
                }
                #[expect(clippy::cast_possible_truncation, reason = "des secondes entières")]
                let whole = *position as i64;
                if told != Some(whole) {
                    told = Some(whole);
                    self.news.tell(News::Position(*position));
                }
            }
            drop(sound);
        };
        let speak = async {
            let played = self.speaker.play(Lane::Music, heard).await;
            played.map_err(|error| error.to_string())
        };
        let (read, (), spoken) = tokio::join!(read, feed, speak);
        spoken.and(read)
    }

    /// Fait entendre une entrée de l'appareil, jusqu'à ce qu'elle s'arrête.
    async fn listen(&self, input: &Input) -> Result<(), String> {
        let mut capture = Capture::open(input).map_err(|error| error.to_string())?;
        let (sound, mut heard) = mpsc::channel(ROOM);
        let (out, played) = mpsc::channel(1);
        let read = async move {
            loop {
                let frames = capture.next().await?;
                // Trop en retard, l'entrée saute plutôt que de traîner.
                if let Err(mpsc::error::TrySendError::Closed(_)) = sound.try_send(frames) {
                    return Ok(());
                }
            }
        };
        let pace = async move {
            let mut pace = Pace::new();
            let mut told = false;
            while let Some(frames) = heard.recv().await {
                let bytes = pace.stretch(&frames, heard.len());
                self.note(&bytes);
                let format = AudioFormat {
                    rate: RATE,
                    width: 2,
                    channels: 2,
                };
                if out.send((format, bytes)).await.is_err() {
                    break;
                }
                if !std::mem::replace(&mut told, true) {
                    self.news.tell(News::Playing);
                }
            }
        };
        let speak = async {
            let played = self.speaker.play(Lane::Music, played).await;
            played.map_err(|error| error.to_string())
        };
        let (read, (), spoken) = tokio::join!(read, pace, speak);
        spoken.and(read)
    }

    /// Joue une vidéo à partir de `position`, une fois.
    async fn show(&self, film: &Film, position: &mut f64) -> Result<(), String> {
        let Shape {
            width,
            height,
            rate,
        } = film.shape;
        let work = Work::Film {
            start: *position,
            width,
            height,
            rate,
            sound: film.sound,
            live: self.live,
        };
        let session = self.decoder.play(&self.source, work).await;
        let session = session.map_err(|error| error.to_string())?;
        let (images, mut shown) = mpsc::channel(if self.live { 2 } else { FRAMES });
        let (ahead, mut ready) = mpsc::channel::<Vec<u8>>(if self.live { LIVE } else { AHEAD });
        let live = self.live;
        let read = sort(session, images, ahead, self.live);
        let start = *position;
        let clock = Clock::new(start);
        let (sound, heard) = mpsc::channel(1);
        // Le son et l'image partent ensemble, une fois quelques images prêtes.
        let (go, mut gone) = watch::channel(false);
        let feed = async {
            drop(gone.wait_for(|gone| *gone).await);
            let mut at = start;
            while let Some(bytes) = ready.recv().await {
                #[expect(clippy::cast_precision_loss, reason = "un morceau est court")]
                let seconds = bytes.len() as f64 / SECOND as f64;
                let format = AudioFormat {
                    rate: RATE,
                    width: 2,
                    channels: 2,
                };
                if sound.send((format, bytes)).await.is_err() {
                    break;
                }
                at += seconds;
                clock.hear(at);
            }
            drop(sound);
        };
        let paint = async {
            while !live && !self.near && shown.len() < FRAMES && !shown.is_closed() {
                sleep(Duration::from_millis(20)).await;
            }
            let (mut count, mut told) = (0_u32, None);
            while let Some(pixels) = shown.recv().await {
                if count == 0 {
                    clock.start(start);
                    go.send_replace(true);
                    self.news.tell(News::Playing);
                }
                let at = start + f64::from(count) / f64::from(rate);
                count = count.saturating_add(1);
                // La dernière image d'un retard se montre quand même : l'écran ne se fige pas.
                if !live && !clock.wait(at).await && !shown.is_empty() {
                    continue;
                }
                film.screen.send_replace(Some(Frame {
                    width,
                    height,
                    pixels: Arc::new(pixels),
                }));
                *position = at;
                #[expect(clippy::cast_possible_truncation, reason = "des secondes entières")]
                let whole = at as i64;
                if told != Some(whole) {
                    told = Some(whole);
                    self.news.tell(News::Position(at));
                }
            }
            // Sans une seule image, le son attendrait pour toujours.
            go.send_replace(true);
        };
        let speak = async {
            if !film.sound {
                return Ok(());
            }
            let played = self.speaker.play(Lane::Music, heard).await;
            played.map_err(|error| error.to_string())
        };
        let (read, (), (), spoken) = tokio::join!(read, feed, paint, speak);
        spoken.and(read)
    }
}
