//! Page Média : ce qui joue, et ce que l'on peut ouvrir.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use albertos_admin::Backend;
use albertos_core::media::{
    Chapter, Hearing as Heard, Kept, Kind, Line, Now, Order, Origin, Picture, Playing,
    State as Progress,
};
use albertos_core::people::owner_of;
use albertos_i18n::tr;
use albertos_media::catalog::{Catalog, Entry, Listing, Shop, kind_of};
use albertos_media::reel::reduce;
use albertos_ui::{
    Hearing, Logic, MainWindow, MediaKind, MediaLine, MediaNow, MediaOrder, MediaRow, MediaSource,
    MediaStep, Page, State, TuneStep,
};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel, Weak,
};
use tokio::sync::{mpsc, oneshot};

use crate::control::Control;
use crate::tunes::{Asked, Outcome};
use crate::view::{decode_pixels, glyph};
use crate::{bluetooth, line, tunes};

/// Côté de la pochette dans le rappel, avant l'échelle de l'écran.
const THUMB: f32 = 40.0;
/// Attente après la dernière lettre avant de chercher.
const PAUSE: Duration = Duration::from_millis(500);

/// Image décodée, qui passe d'un fil à l'autre.
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Endroit montré dans les sources.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    source: String,
    folder: String,
    title: String,
}

#[derive(Debug, Default)]
struct Browser {
    /// Dossiers ouverts, du plus haut au plus bas ; vide à l'accueil.
    path: Vec<Place>,
    page: u32,
    /// Change à chaque demande : une réponse en retard ne remplace pas la suivante.
    turn: u64,
}

#[derive(Clone)]
struct Desk {
    window: Weak<MainWindow>,
    control: Control,
    browser: Arc<Mutex<Browser>>,
    /// Place de l'image à l'écran : largeur, puis hauteur, sur 32 bits chacune.
    area: Arc<AtomicU64>,
}

/// Relie la page à `control`.
pub fn connect(window: &MainWindow, control: &Control) {
    let desk = Desk {
        window: window.as_weak(),
        control: control.clone(),
        browser: Arc::default(),
        area: Arc::default(),
    };
    follow(&desk);
    project(&desk);
    let covers = control.folder().join("media/pochettes");
    let (asked, tunes) = mpsc::channel(1);
    tokio::spawn(tunes::run(control.clone(), covers, tunes));
    let logic = window.global::<Logic>();
    logic.on_find_tune({
        let desk = desk.clone();
        move |agreed| desk.find_tune(agreed, &asked)
    });
    logic.on_media({
        let desk = desk.clone();
        move |order, value| desk.order(order, value)
    });
    logic.on_media_screen({
        let desk = desk.clone();
        move |width, height| {
            if let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) {
                desk.player().set_screen(width.max(320), height.max(240));
            }
        }
    });
    logic.on_media_area({
        let desk = desk.clone();
        move |width, height| {
            let side = |length: i32| u64::from(u32::try_from(length).unwrap_or(0));
            desk.area
                .store(side(width) << 32 | side(height), Ordering::Relaxed);
        }
    });
    logic.on_open_media({
        let desk = desk.clone();
        move || {
            if let Some(window) = desk.window.upgrade() {
                let state = window.global::<State>();
                state.set_media_browsing(false);
                state.set_page(Page::Media);
                desk.home(&window);
            }
        }
    });
    logic.on_browse_media({
        let desk = desk.clone();
        move || {
            if let Some(window) = desk.window.upgrade() {
                window.global::<State>().set_media_browsing(true);
                desk.home(&window);
            }
        }
    });
    logic.on_leave_media({
        let desk = desk.clone();
        move || {
            if let Some(window) = desk.window.upgrade() {
                let state = window.global::<State>();
                state.set_media_full(false);
                state.set_media_slides(false);
                state.set_media_browsing(false);
                state.set_page(Page::Home);
                // Une image quitte l'écran avec sa page ; le son continue.
                if desk.player().now().view.is_some() {
                    desk.player().order(Order::Stop);
                }
            }
        }
    });
    connect_sources(&logic, &desk);
}

/// Relie ce qui parcourt les sources.
fn connect_sources(logic: &Logic<'_>, desk: &Desk) {
    logic.on_enter_source({
        let desk = desk.clone();
        move |id| desk.enter_source(&id)
    });
    logic.on_enter_folder({
        let desk = desk.clone();
        move |source, folder, title| {
            desk.browser().path.push(Place {
                source: source.into(),
                folder: folder.into(),
                title: title.into(),
            });
            desk.arrive();
        }
    });
    logic.on_rise_media({
        let desk = desk.clone();
        move |rank| {
            desk.browser()
                .path
                .truncate(usize::try_from(rank).unwrap_or(0));
            desk.arrive();
        }
    });
    logic.on_remove_media({
        let desk = desk.clone();
        move |source, item| {
            desk.remove(Origin {
                source: source.into(),
                item: item.into(),
            });
        }
    });
    logic.on_forget_recent({
        let desk = desk.clone();
        move || {
            desk.catalog().shelf().forget_recent();
            desk.show_kept();
        }
    });
    logic.on_leave_folder({
        let desk = desk.clone();
        move || {
            desk.browser().path.pop();
            desk.arrive();
        }
    });
    logic.on_search_media({
        let desk = desk.clone();
        move |_text| desk.load(false, PAUSE)
    });
    logic.on_more_media({
        let desk = desk.clone();
        move || {
            desk.browser().page += 1;
            desk.load(true, Duration::ZERO);
        }
    });
    let desk = desk.clone();
    logic.on_play_media(move |source, item| {
        desk.play(Origin {
            source: source.into(),
            item: item.into(),
        });
    });
}

impl Desk {
    fn browser(&self) -> MutexGuard<'_, Browser> {
        self.browser.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn catalog(&self) -> &Catalog {
        &self.control.studio().catalog
    }

    fn player(&self) -> &albertos_media::player::Player {
        &self.control.studio().player
    }

    fn order(&self, order: MediaOrder, value: f32) {
        let playing = self.player().now();
        let order = match order {
            MediaOrder::Toggle => Order::Toggle,
            MediaOrder::ToggleSound => return self.player().order_sound(Order::Toggle),
            MediaOrder::Stop => Order::Stop,
            MediaOrder::Next => Order::Next,
            MediaOrder::Previous => Order::Previous,
            MediaOrder::Pick => Order::Pick(rank(value)),
            MediaOrder::Chapter => Order::Chapter(rank(value)),
            MediaOrder::Skip => Order::Skip(f64::from(value)),
            MediaOrder::Seek => {
                let length = playing.front().and_then(|now| now.length);
                Order::Seek(f64::from(value) * length.unwrap_or(0.0))
            }
            MediaOrder::Mute => Order::Mute(value > 0.5),
            MediaOrder::Favorite => Order::Favorite(value > 0.5),
        };
        self.player().order(order);
    }

    /// Ouvre un média ; un échec se lit sur la page.
    fn play(&self, origin: Origin) {
        let desk = self.clone();
        self.tell(true, "");
        tokio::spawn(async move {
            let message = match desk.catalog().open(&origin).await {
                Ok(_) => String::new(),
                Err(error) => error.message().to_owned(),
            };
            let opened = message.is_empty();
            desk.show(move |window| {
                let state = window.global::<State>();
                state.set_media_busy(false);
                state.set_media_message(message.into());
                if opened {
                    state.set_media_browsing(false);
                }
            });
        });
    }

    /// Supprime un fichier ou un dossier, puis relit la liste.
    fn remove(&self, origin: Origin) {
        let desk = self.clone();
        self.tell(true, "");
        tokio::spawn(async move {
            let done = desk.catalog().remove(&origin).await;
            match &done {
                Ok(()) => tracing::info!(item = origin.item, "{}", tr!("média supprimé")),
                Err(error) => {
                    tracing::warn!(%error, item = origin.item, "{}", tr!("média non supprimé"));
                }
            }
            desk.show_kept();
            desk.load(false, Duration::ZERO);
            if let Err(error) = done {
                let message = error.message().to_owned();
                desk.show(move |window| {
                    window.global::<State>().set_media_message(message.into());
                });
            }
        });
    }

    fn show(&self, work: impl FnOnce(&MainWindow) + Send + 'static) {
        // La fenêtre a pu se fermer : il n'y a alors plus rien à montrer.
        drop(
            self.window
                .upgrade_in_event_loop(move |window| work(&window)),
        );
    }

    fn tell(&self, busy: bool, message: &'static str) {
        self.show(move |window| {
            let state = window.global::<State>();
            state.set_media_busy(busy);
            state.set_media_message(message.into());
        });
    }

    fn enter_source(&self, id: &str) {
        let shops = self.catalog().shops();
        let Some(shop) = shops.into_iter().find(|shop| shop.id == id) else {
            return;
        };
        if !shop.browse {
            // Une entrée ou un téléphone : la source est elle-même ce qui se joue.
            return self.play(Origin {
                source: shop.id,
                item: String::new(),
            });
        }
        self.browser().path = vec![Place {
            source: shop.id,
            folder: String::new(),
            title: shop.title,
        }];
        self.arrive();
    }

    /// Revient à l'accueil des sources.
    fn home(&self, window: &MainWindow) {
        self.browser().path.clear();
        window.global::<State>().set_media_message("".into());
        self.arrive();
    }

    /// Montre le dossier où l'on vient d'arriver, sans la recherche précédente.
    fn arrive(&self) {
        let (path, crumbs, title, source) = {
            let browser = self.browser();
            let names = browser
                .path
                .iter()
                .map(|place| format!("{}/{}", place.source, place.folder));
            let last = browser.path.last();
            (
                names.collect::<Vec<_>>().join(">"),
                browser
                    .path
                    .iter()
                    .map(|place| SharedString::from(place.title.as_str()))
                    .collect::<Vec<_>>(),
                last.map_or_else(String::new, |place| place.title.clone()),
                last.map(|place| place.source.clone()),
            )
        };
        let missing = self.control.studio().decoder.missing();
        // Rien ne se lirait : ne rien proposer, et dire quoi installer.
        let shops = match missing {
            Some(_) => Vec::new(),
            None => self.catalog().shops(),
        };
        let searchable = shops
            .iter()
            .any(|shop| shop.search && source.as_ref().is_none_or(|id| *id == shop.id));
        self.show_kept();
        self.show(move |window| {
            let state = window.global::<State>();
            state.set_media_searchable(searchable);
            state.set_media_path(path.into());
            state.set_media_place(title.into());
            state.set_media_crumbs(model(crumbs.into_iter()));
            state.set_media_search("".into());
            state.set_media_sources(model(shops.iter().map(source_tile)));
            state.set_media_missing(missing.unwrap_or_default().into());
        });
        self.load(false, Duration::ZERO);
    }

    /// Cherche le titre de ce qui joue. Le premier toucher demande l'accord.
    fn find_tune(&self, agreed: bool, asked: &mpsc::Sender<Asked>) {
        let set = |step, text: String| {
            self.show(move |window| {
                let state = window.global::<State>();
                state.set_tune_text(text.into());
                state.set_tune_step(step);
            });
        };
        if !self.control.config().online.ask {
            if !agreed {
                return set(TuneStep::Asking, String::new());
            }
            if let Err(error) = self.control.change(|config| config.online.ask = true) {
                return set(TuneStep::Failed, error.message().to_owned());
            }
        }
        set(TuneStep::Listening, String::new());
        let desk = self.clone();
        // Pleine, la file a déjà une recherche en route.
        drop(asked.try_send(Box::new(move |outcome| {
            desk.show(move |window| {
                let state = window.global::<State>();
                let (step, text) = match outcome {
                    Outcome::Found(tune) => (TuneStep::Found, tune),
                    Outcome::Unknown => (TuneStep::Unknown, String::new()),
                    Outcome::Failed(why) => (TuneStep::Failed, why),
                };
                state.set_tune_text(text.into());
                state.set_tune_step(step);
            });
        })));
    }

    /// Dit de nouveau jusqu'où chaque ligne montrée a été écoutée.
    fn mark_rows(&self) {
        let desk = self.clone();
        self.show(move |window| {
            let rows = window.global::<State>().get_media_rows();
            for (place, mut row) in rows.iter().enumerate() {
                let hearing = desk.hearing(&Origin {
                    source: row.source.to_string(),
                    item: row.item.to_string(),
                });
                if row.hearing != hearing {
                    row.hearing = hearing;
                    rows.set_row_data(place, row);
                }
            }
        });
    }

    fn hearing(&self, origin: &Origin) -> Hearing {
        hearing(self.catalog(), origin)
    }

    fn show_kept(&self) {
        let favorites = self.kept(self.catalog().shelf().favorites());
        let recent = self.kept(self.catalog().shelf().recent());
        let desk = self.clone();
        self.show(move |window| {
            let state = window.global::<State>();
            let row = |kept: &(Kept, bool)| kept_row(kept, desk.hearing(&kept.0.origin));
            state.set_media_favorites(model(favorites.iter().map(row)));
            state.set_media_recent(model(recent.iter().map(row)));
        });
    }

    /// Médias gardés, et si leur source est encore là.
    fn kept(&self, kept: Vec<Kept>) -> Vec<(Kept, bool)> {
        let known = |kept: Kept| {
            let there = self.catalog().knows(&kept.origin);
            (kept, there)
        };
        // Ce qu'un autre a écouté reste à lui, comme ce que la maison ne lui permet pas. Une
        // source retirée, elle, se voit encore.
        let admin = self.control.who().is_admin();
        let seen = |(kept, there): &(Kept, bool)| {
            *there || admin && owner_of(&kept.origin.source).is_empty()
        };
        kept.into_iter().map(known).filter(seen).collect()
    }

    /// Lit le dossier montré, ou cherche ; `more` ajoute à ce qui est déjà là.
    fn load(&self, more: bool, pause: Duration) {
        let (place, page, turn) = {
            let mut browser = self.browser();
            browser.turn += 1;
            if !more {
                browser.page = 0;
            }
            (browser.path.last().cloned(), browser.page, browser.turn)
        };
        let desk = self.clone();
        self.show(move |window| {
            let state = window.global::<State>();
            // Parcourir et chercher sont des gestes : la page ne se referme pas sous le doigt.
            window.global::<Logic>().invoke_touched();
            let text = state.get_media_search().trim().to_owned();
            if !more {
                state.set_media_rows(ModelRc::default());
                state.set_media_more(false);
            }
            if place.is_none() && text.is_empty() {
                state.set_media_busy(false);
                return;
            }
            state.set_media_busy(true);
            state.set_media_message("".into());
            tokio::spawn(async move {
                tokio::time::sleep(pause).await;
                if desk.browser().turn != turn {
                    return;
                }
                let found = desk.fetch(place, &text, page).await;
                if desk.browser().turn == turn {
                    let known = desk.clone();
                    desk.show(move |window| fill(window, found, more, known.catalog()));
                }
            });
        });
    }

    async fn fetch(
        &self,
        place: Option<Place>,
        text: &str,
        page: u32,
    ) -> Result<(Vec<(String, Entry)>, bool), String> {
        let catalog = self.catalog();
        let said = |error: albertos_core::Error| {
            tracing::warn!(%error, "{}", tr!("source de médias en échec"));
            error.message().to_owned()
        };
        if text.is_empty() {
            let Some(place) = place else {
                return Ok((Vec::new(), false));
            };
            let Listing { items, more } = catalog
                .browse(&place.source, &place.folder, page)
                .await
                .map_err(said)?;
            let items = items.into_iter().map(|entry| (place.source.clone(), entry));
            return Ok((items.collect(), more));
        }
        let source = place.map_or_default(|place| place.source);
        let found = catalog.search(&source, text).await.map_err(said)?;
        let found = found.into_iter().map(|(shop, mut entry)| {
            // Cherché partout, chaque résultat dit d'où il vient.
            if source.is_empty() {
                entry.subtitle = [shop.title.as_str(), &entry.subtitle]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
            }
            (shop.id, entry)
        });
        Ok((found.collect(), false))
    }
}

fn fill(
    window: &MainWindow,
    found: Result<(Vec<(String, Entry)>, bool), String>,
    more: bool,
    catalog: &Catalog,
) {
    let state = window.global::<State>();
    state.set_media_busy(false);
    let (items, rest) = match found {
        Ok(found) => found,
        Err(message) => return state.set_media_message(message.into()),
    };
    if items.is_empty() && !more {
        state.set_media_message(tr!("Rien à montrer ici.").into());
    }
    state.set_media_more(rest);
    let rows = items
        .iter()
        .map(|(source, entry)| row(source, entry, catalog));
    if more {
        let known = state.get_media_rows();
        let all = known.iter().chain(rows).collect::<Vec<_>>();
        state.set_media_rows(ModelRc::new(VecModel::from(all)));
    } else {
        state.set_media_rows(model(rows));
    }
}

fn model<T: Clone + 'static>(rows: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(rows.collect::<VecModel<T>>())
}

fn source_tile(shop: &Shop) -> MediaSource {
    let known = glyph(&shop.icon);
    MediaSource {
        id: shop.id.as_str().into(),
        title: shop.title.as_str().into(),
        glyph: if known.stroke.is_empty() {
            glyph("library")
        } else {
            known
        },
    }
}

fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Sound => "disc-3",
        Kind::Photo => "image",
        Kind::Film => "film",
    }
}

fn hearing(catalog: &Catalog, origin: &Origin) -> Hearing {
    match catalog.shelf().hearing(origin) {
        Heard::New => Hearing::None,
        Heard::Started => Hearing::Started,
        Heard::Done => Hearing::Done,
    }
}

fn row(source: &str, entry: &Entry, catalog: &Catalog) -> MediaRow {
    let origin = Origin {
        source: source.to_owned(),
        item: entry.id.clone(),
    };
    let kind = kind_of(&entry.id).unwrap_or(Kind::Sound);
    MediaRow {
        source: source.into(),
        item: entry.id.as_str().into(),
        title: entry.title.as_str().into(),
        subtitle: entry.subtitle.as_str().into(),
        folder: entry.folder,
        available: true,
        removable: catalog.removes(source),
        hearing: hearing(catalog, &origin),
        glyph: glyph(if entry.folder { "folder" } else { icon(kind) }),
    }
}

fn kept_row((kept, there): &(Kept, bool), hearing: Hearing) -> MediaRow {
    MediaRow {
        source: kept.origin.source.as_str().into(),
        item: kept.origin.item.as_str().into(),
        title: kept.title.as_str().into(),
        subtitle: kept.subtitle.as_str().into(),
        folder: false,
        available: *there,
        removable: false,
        hearing,
        glyph: glyph(icon(kept.kind)),
    }
}

/// Répercute le lecteur à l'écran, et y mène quand quelque chose s'ouvre.
fn follow(desk: &Desk) {
    let (mut watch, desk) = (desk.player().watch(), desk.clone());
    tokio::spawn(async move {
        let mut decoded: [Option<(Picture, Pixels)>; 2] = [None, None];
        let mut front = None;
        let mut noted = None;
        loop {
            let playing = watch.borrow_and_update().clone();
            let both = [playing.sound.as_ref(), playing.view.as_ref()];
            for (now, known) in both.into_iter().zip(&mut decoded) {
                let picture = now.and_then(|now| now.picture.clone());
                *known = match picture {
                    Some(picture) => match known.take() {
                        Some((same, pixels)) if Arc::ptr_eq(&same.0, &picture.0) => {
                            Some((same, pixels))
                        }
                        _ => decode(picture).await,
                    },
                    None => None,
                };
            }
            let pixels = decoded.clone().map(|known| known.map(|(_, pixels)| pixels));
            // Un média ouvert ou un cœur touché change ce qui est gardé.
            let mark = playing.sound.as_ref().map(|now| {
                let opening = now.state == Progress::Opening;
                (now.id, now.place, now.favorite, opening)
            });
            if mark != noted {
                noted = mark;
                desk.show_kept();
                desk.mark_rows();
                // La loupe parlait du morceau d'avant.
                desk.show(|window| {
                    let state = window.global::<State>();
                    if state.get_tune_step() != TuneStep::Listening {
                        state.set_tune_step(TuneStep::Idle);
                    }
                });
            }
            let id = playing.front().map(|now| now.id);
            let new = id.is_some() && id != front;
            front = id;
            desk.show(move |window| show(window, &playing, pixels, new));
            if watch.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Montre les images de la vidéo. L'écran en retard en saute, sans que rien ne s'accumule.
fn project(desk: &Desk) {
    let (mut frames, desk) = (desk.player().frames(), desk.clone());
    tokio::spawn(async move {
        while frames.changed().await.is_ok() {
            let frame = frames.borrow_and_update().clone();
            let area = desk.area.load(Ordering::Relaxed);
            let half = |value: u64| u32::try_from(value & u64::from(u32::MAX)).unwrap_or(0);
            let frame = match frame {
                Some(frame) => {
                    // L'écran, dessiné par le processeur, sauterait des pixels.
                    let fit =
                        move || reduce(&frame, (half(area >> 32), half(area))).unwrap_or(frame);
                    tokio::task::spawn_blocking(fit).await.ok()
                }
                None => None,
            };
            let (drawn, done) = oneshot::channel();
            desk.show(move |window| {
                let state = window.global::<State>();
                state.set_media_framed(frame.is_some());
                state.set_media_frame(frame.as_ref().map_or_else(Image::default, |frame| {
                    Image::from_rgb8(SharedPixelBuffer::clone_from_slice(
                        &frame.pixels,
                        frame.width,
                        frame.height,
                    ))
                }));
                // Une image de plus peut venir.
                drawn.send(()).unwrap_or_default();
            });
            if done.await.is_err() {
                return;
            }
        }
    });
}

async fn decode(picture: Picture) -> Option<(Picture, Pixels)> {
    let done = tokio::task::spawn_blocking(move || {
        let pixels = decode_pixels(&picture.0);
        pixels.map(|pixels| (picture, pixels))
    });
    match done.await {
        Ok(Ok(decoded)) => Some(decoded),
        Ok(Err(error)) => {
            tracing::warn!(%error, "{}", tr!("image illisible"));
            None
        }
        Err(_) => None,
    }
}

/// Montre ce qui est ouvert ; `new` mène à la page. `pixels` : pochette du son, puis image.
pub fn show(window: &MainWindow, playing: &Playing, pixels: [Option<Pixels>; 2], new: bool) {
    let state = window.global::<State>();
    let edge = (THUMB * window.window().scale_factor()).round();
    if let Some(thumb) = pixels[0].as_ref().and_then(|pixels| thumb(pixels, edge)) {
        state.set_sound_thumb(Image::from_rgba8(thumb));
    }
    let [sound, view] =
        pixels.map(|pixels| pixels.map(|pixels| (glow(&pixels), Image::from_rgba8(pixels))));
    state.set_sound_open(playing.sound.is_some());
    list(&state, playing.sound.as_ref());
    marks(&state, playing.front());
    if let Some(now) = &playing.sound {
        state.set_sound(describe(now, sound.clone()));
    }
    let front = match (&playing.view, &playing.sound) {
        (Some(now), _) => Some(describe(now, view)),
        (None, Some(now)) => Some(describe(now, sound)),
        (None, None) => None,
    };
    state.set_media_open(front.is_some());
    if let Some(front) = front {
        state.set_media(front);
    } else {
        state.set_media_full(false);
        state.set_media_slides(false);
    }
    // À l'accueil de l'appareil, rien ne passe devant son code ou son Wi-Fi.
    if new {
        // Une vidéo n'est pas décodée plus grande que l'écran.
        let size = window.window().size();
        state.set_media_slides(false);
        window.global::<Logic>().invoke_media_screen(
            i32::try_from(size.width).unwrap_or(0),
            i32::try_from(size.height).unwrap_or(0),
        );
    }
    if new && !matches!(state.get_page(), Page::Welcome | Page::Settings) {
        state.set_media_browsing(false);
        state.set_page(Page::Media);
        window.global::<Logic>().invoke_touched();
    }
}

/// Milieu carré d'une pochette, de `side` pixels : l'écran, qui saute des pixels pour
/// réduire, la rendrait illisible.
fn thumb(pixels: &Pixels, side: f32) -> Option<Pixels> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "quelques dizaines de pixels"
    )]
    let side = side.max(1.0) as u32;
    let (width, height) = (pixels.width(), pixels.height());
    let whole =
        image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, pixels.as_bytes())?;
    let edge = width.min(height);
    let (x, y) = ((width - edge) / 2, (height - edge) / 2);
    let square = image::imageops::crop_imm(&whole, x, y, edge, edge);
    let small = image::imageops::thumbnail(&*square, side, side);
    Some(Pixels::clone_from_slice(&small, side, side))
}

/// Couleur qui domine : la moyenne de quelques pixels, où les plus vifs pèsent le plus.
fn glow(pixels: &Pixels) -> Color {
    let pixels = pixels.as_slice();
    let (mut sum, mut weight) = ([0_u64; 3], 0_u64);
    for pixel in pixels.iter().step_by((pixels.len() / 1_024).max(1)) {
        let parts = [pixel.r, pixel.g, pixel.b];
        let vivid = parts.iter().max().unwrap_or(&0) - parts.iter().min().unwrap_or(&0);
        let share = u64::from(vivid) + 1;
        for (sum, part) in sum.iter_mut().zip(parts) {
            *sum += u64::from(part) * share;
        }
        weight += share;
    }
    let [r, g, b] = sum.map(|sum| u8::try_from(sum / weight.max(1)).unwrap_or(u8::MAX));
    Color::from_rgb_u8(r, g, b)
}

fn describe(now: &Now, picture: Option<(Color, Image)>) -> MediaNow {
    let (glow, picture) = picture.unzip();
    let place = if now.chapters.is_empty() {
        now.place
    } else {
        now.chapter().unwrap_or(0)
    };
    let length = now.length.filter(|length| *length > 0.0);
    #[expect(clippy::cast_possible_truncation, reason = "une part entre 0 et 1")]
    let part = length.map_or(-1.0, |length| {
        (now.position / length).clamp(0.0, 1.0) as f32
    });
    let (step, message) = match &now.state {
        Progress::Opening => (MediaStep::Opening, ""),
        Progress::Playing => (MediaStep::Playing, ""),
        Progress::Paused => (MediaStep::Paused, ""),
        Progress::Reconnecting => (MediaStep::Reconnecting, ""),
        Progress::Failed(why) => (MediaStep::Failed, why.as_str()),
    };
    MediaNow {
        kind: match now.kind {
            Kind::Sound => MediaKind::Sound,
            Kind::Photo => MediaKind::Photo,
            Kind::Film => MediaKind::Film,
        },
        step,
        title: now.title.as_str().into(),
        subtitle: now.subtitle.as_str().into(),
        source: now.source.as_str().into(),
        pictured: picture.is_some(),
        glow: glow.unwrap_or_default(),
        picture: picture.unwrap_or_default(),
        live: now.live,
        message: message.into(),
        part,
        elapsed: time(now.position).into(),
        total: length.map_or_default(time).into(),
        has_next: now.has_next || now.next_chapter().is_some(),
        has_previous: now.has_previous || !now.chapters.is_empty(),
        has_sound: now.has_sound,
        muted: now.muted,
        savable: now.origin.as_ref().is_some_and(|origin| {
            let source = origin.source.as_str();
            source != bluetooth::ID && source != line::ID
        }),
        favorite: now.favorite,
        place: i32::try_from(place).unwrap_or(i32::MAX),
        chaptered: !now.chapters.is_empty(),
        long: now.genre.is_long(),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "un rang, donné par l'écran"
)]
fn rank(value: f32) -> usize {
    value.max(0.0) as usize
}

/// Refait la liste de lecture si elle a changé, pour ne pas la ramener en haut chaque seconde.
fn list(state: &State<'_>, now: Option<&Now>) {
    let line = |line: &Line| MediaLine {
        title: line.title.as_str().into(),
        subtitle: line.subtitle.as_str().into(),
    };
    let part = |(rank, chapter): (usize, &Chapter)| MediaLine {
        title: if chapter.title.trim().is_empty() {
            tr!("Chapitre {number}", number = rank + 1).into()
        } else {
            chapter.title.trim().into()
        },
        subtitle: time(chapter.start).into(),
    };
    let lines: Vec<MediaLine> = match now {
        Some(now) if !now.chapters.is_empty() => {
            now.chapters.iter().enumerate().map(part).collect()
        }
        Some(now) => now.queue.iter().map(line).collect(),
        None => Vec::new(),
    };
    if !state.get_media_queue().iter().eq(lines.iter().cloned()) {
        state.set_media_queue(model(lines.into_iter()));
    }
}

/// Repères des chapitres sur l'avancement.
fn marks(state: &State<'_>, now: Option<&Now>) {
    #[expect(clippy::cast_possible_truncation, reason = "une part entre 0 et 1")]
    let marks: Vec<f32> = now.map_or_default(|now| {
        let length = now.length.unwrap_or(f64::INFINITY);
        let starts = now.chapters.iter().map(|chapter| chapter.start / length);
        starts.map(|part| part as f32).collect()
    });
    if !state.get_media_marks().iter().eq(marks.iter().copied()) {
        state.set_media_marks(model(marks.into_iter()));
    }
}

/// « 4:05 », ou « 1:04:05 » au-delà d'une heure.
fn time(seconds: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "borné, et les fractions ne se montrent pas"
    )]
    let seconds = seconds.clamp(0.0, 1e9) as u64;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn montre_le_temps() {
        assert_eq!(time(65.9), "1:05");
        assert_eq!(time(3_845.0), "1:04:05");
        assert_eq!(time(-3.0), "0:00");
    }
}
