//! Traduit les événements du core en propriétés de l'interface.
//!
//! [`View`] garde l'état affiché : tuiles de la page de repos, fil de la
//! conversation et visage. Il vit sur le fil principal, avec Slint.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use albertos_core::config::{Display, Rest};
use albertos_core::icon;
use albertos_core::people::{Who, owner_of};
use albertos_core::widget::{
    CANCEL, CONSENT, ChartKind, Color as CoreColor, Group, Slider, Tint as CoreTint,
    Tone as CoreTone, Widget,
};
use albertos_core::{Event, Phase as CorePhase};
use albertos_face::Mood;
use albertos_i18n::{self as i18n, Language, tr};
use albertos_ui::{
    Board, BoardIcon, Card, CardAction, CardKind, ControlGroup, Entry, EntryKind, Grip, IconAction,
    IconGlyph, Logic, MainWindow, MediaKind, MediaStep, Page, Phase, SliderItem, State, Step, Tint,
    Tone, Typing, WidgetChoice, WidgetGroup,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};

use crate::avatar::Avatar;
use crate::history::{History, Item};
use crate::layout::{self, Place};
use crate::notices::Notices;
use crate::{menu, notices, sound, theme, welcome, zoom};

/// Côté maximal d'une image : borne la mémoire, une image plus grande est refusée.
const MAX_IMAGE_SIDE: u32 = 4_096;
/// Temps sans geste après lequel une photo ou une caméra quitte l'écran.
const WATCH: Duration = Duration::from_mins(5);
/// Calme après lequel la conversation laisse place à la page de repos.
const LEAVE_AFTER: Duration = Duration::from_mins(1);
/// Temps à ignorer les gestes quand un écran assombri revient.
const DIMMED: Duration = Duration::from_millis(500);
/// Calme avant d'éteindre l'écran, pendant « ne pas déranger ».
const SLEEP_AFTER: Duration = Duration::from_mins(5);
/// Temps sans effet après le réveil de l'écran, à moins d'en choisir un autre.
const GUARD: Duration = Duration::from_millis(500);
/// Déplacement du pointeur qui réveille l'écran, en pixels ; une vibration fait moins.
const STIR: f32 = 8.0;
/// Temps donné au pointeur pour parcourir cette distance.
const STIR_WITHIN: Duration = Duration::from_millis(500);
/// Éléments gardés dans le fil d'une conversation.
const MAX_ENTRIES: usize = 60;
/// Marque un module entièrement masqué.
const WHOLE: &str = "*";

/// Icônes proposées pour une page.
const BOARD_ICONS: [&str; 17] = [
    "house",
    "sofa",
    "lightbulb",
    "zap",
    "thermometer",
    "cloud-sun",
    "headphones",
    "calendar",
    "utensils",
    "bed",
    "bath",
    "baby",
    "car",
    "shield",
    "camera",
    "leaf",
    "star",
];

/// Temps écoulé depuis une origine quelconque.
type Clock = Box<dyn Fn() -> Duration>;

/// Tuile permanente d'un module.
struct Tile {
    /// Nom affiché du module.
    source: String,
    widgets: Vec<Widget>,
}

/// État affiché par une fenêtre.
pub struct View {
    columns: usize,
    /// Page de widgets montrée.
    board: usize,
    /// Moment où une page a laissé sa place d'elle-même.
    turned: Duration,
    /// Une page a été demandée à voix haute : la montrer dès la réponse finie.
    asked: bool,
    display: Display,
    /// Langue dans laquelle l'écran est dessiné.
    language: Language,
    /// Par identifiant de module.
    tiles: BTreeMap<String, Tile>,
    entries: Rc<VecModel<Entry>>,
    phase: CorePhase,
    avatar: Avatar,
    /// Vrai tant qu'une confirmation est affichée.
    asking: bool,
    /// Conversation affichée, telle qu'elle sera gardée.
    thread: Vec<Item>,
    /// Vrai si une tuile a changé pendant qu'un curseur était tenu.
    stale: bool,
    history: Option<History>,
    /// Qui est devant l'écran.
    who: Who,
    notices: Notices,
    /// Widgets affichés, à leur place.
    shown: Vec<Vec<Place>>,
    clock: Clock,
    /// Dernier geste ou dernière parole.
    active: Duration,
    /// Page montrée à la seconde d'avant.
    page: Page,
    /// Temps à ignorer les gestes après le réveil de l'écran.
    guard: Duration,
    /// Moment où les gestes comptent de nouveau, pendant le réveil.
    waking: Option<Duration>,
    /// Où et quand le pointeur a commencé à bouger, écran éteint.
    stirred: Option<(f32, f32, Duration)>,
}

fn save(history: &History, owner: &str, thread: Vec<Item>) {
    if let Err(error) = history.save(owner, thread) {
        tracing::warn!(%error, "{}", tr!("conversation perdue"));
    }
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("phase", &self.phase)
            .field("entries", &self.entries.row_count())
            .finish_non_exhaustive()
    }
}

impl View {
    /// Prépare l'état de `window`.
    #[must_use]
    pub fn new(window: &MainWindow) -> Self {
        let born = Instant::now();
        Self::with_clock(window, move || born.elapsed())
    }

    /// Même chose avec une autre horloge, pour filmer image par image.
    #[must_use]
    pub fn with_clock(window: &MainWindow, clock: impl Fn() -> Duration + 'static) -> Self {
        let entries = Rc::new(VecModel::default());
        window
            .global::<State>()
            .set_entries(ModelRc::from(Rc::clone(&entries)));
        label(window);
        let view = Self {
            columns: 1,
            board: 0,
            turned: Duration::ZERO,
            asked: false,
            display: Display::default(),
            language: i18n::language(),
            tiles: BTreeMap::new(),
            entries,
            phase: CorePhase::Idle,
            // Deux appareils n'ont pas à cligner des yeux ensemble.
            avatar: Avatar::new(std::process::id()),
            asking: false,
            thread: Vec::new(),
            stale: false,
            history: None,
            who: Who::Anyone,
            notices: Notices::new(window),
            shown: Vec::new(),
            active: clock(),
            page: Page::Home,
            guard: GUARD,
            waking: None,
            stirred: None,
            clock: Box::new(clock),
        };
        theme::apply(window, &view.display.theme, view.display.reduce_motion);
        view
    }

    /// Garde les conversations dans `history` une fois refermées.
    pub fn keep(&mut self, history: History) {
        self.history = Some(history);
    }

    /// Dit qui est devant l'écran : les conversations suivantes seront à lui. Celle qui est
    /// ouverte doit être refermée d'abord.
    pub fn set_who(&mut self, who: Who) {
        self.who = who;
    }

    /// Temps écoulé depuis le dernier geste ou la dernière parole.
    #[must_use]
    pub fn calm(&self) -> Duration {
        if matches!(self.phase, CorePhase::Idle | CorePhase::Error) {
            (self.clock)().saturating_sub(self.active)
        } else {
            Duration::ZERO
        }
    }

    /// Ajoute les widgets d'une réponse à la conversation.
    fn answer(&mut self, window: &MainWindow, source: String, widgets: Vec<Widget>) {
        self.asking = widgets.iter().any(Widget::asks);
        if self.asking {
            self.avatar.ask((self.clock)());
        }
        self.open_talk(window);
        self.settle_all();
        self.thread.push(Item::Cards {
            source: source.clone(),
            widgets: widgets.clone(),
        });
        self.push(Entry {
            kind: EntryKind::Cards,
            cards: model(cards(&source, &source, widgets)),
            source: source.into(),
            ..Entry::default()
        });
        if self.phase == CorePhase::Thinking {
            self.await_reply();
        }
    }

    /// Répercute un événement du core sur `window`.
    pub fn apply(&mut self, window: &MainWindow, event: Event) {
        let Some(event) = self.attend(window, event) else {
            return;
        };
        let state = window.global::<State>();
        match event {
            Event::Phase(phase) => {
                self.set_phase(window, phase);
                self.doze(window);
            }
            Event::Level(level) => self.avatar.set_level(level, (self.clock)()),
            Event::Request { text, trace } => {
                self.avatar.heard();
                self.open_talk(window);
                self.hear(text, trace);
            }
            // Déjà traités par `attend`.
            Event::Microphone(_)
            | Event::Reminders(_)
            | Event::Works(_)
            | Event::Attached { .. }
            | Event::Rang(_)
            | Event::ShowPage(_)
            | Event::OpenSettings(_) => {}
            Event::Turn => match self.live(EntryKind::Reply) {
                Some(row) if !self.text(row).is_empty() => {
                    self.settle(row);
                    self.await_reply();
                }
                Some(_) => {}
                None => self.await_reply(),
            },
            Event::ReplyPart(part) => self.write(|text| text.push_str(&part)),
            Event::Reply(text) => {
                if !text.is_empty() {
                    self.thread.push(Item::Reply { text: text.clone() });
                }
                self.await_reply();
                if let Some(row) = self.live(EntryKind::Reply) {
                    let mut entry = self.entries.row_data(row).unwrap_or_default();
                    entry.text = text.as_str().into();
                    entry.live = text.is_empty();
                    self.entries.set_row_data(row, entry);
                }
            }
            Event::ToolStarted => self.avatar.tool_started((self.clock)()),
            Event::ToolEnded { failed } => self.avatar.tool_ended(failed, (self.clock)()),
            Event::Acted => self.avatar.approve((self.clock)()),
            Event::Widgets { source, widgets } => self.answer(window, source, widgets),
            Event::Tile {
                module,
                source,
                widgets,
            } => self.place(window, module, source, widgets),
            Event::Failure(message) => {
                self.avatar.fail((self.clock)());
                self.open_talk(window);
                self.settle_all();
                self.thread.push(Item::Notice {
                    text: message.clone(),
                });
                self.push(self.entry(EntryKind::Notice, &message));
                self.active = (self.clock)();
            }
            Event::Settings {
                online,
                voice,
                display,
            } => {
                state.set_online(online);
                state.set_voice(voice);
                if display.theme != self.display.theme
                    || display.reduce_motion != self.display.reduce_motion
                {
                    theme::apply(window, &display.theme, display.reduce_motion);
                }
                zoom::choose(window, display.scale);
                let rotation = Display::ROTATIONS
                    .iter()
                    .position(|&pause| pause == display.rotation);
                state.set_rotation(rotation.and_then(|rank| rank.try_into().ok()).unwrap_or(-1));
                self.display = display;
                self.relabel(window);
                self.refresh(window);
            }
        }
    }

    /// Remet l'écran dans la langue de l'appareil, si elle vient de changer.
    fn relabel(&mut self, window: &MainWindow) {
        if std::mem::replace(&mut self.language, i18n::language()) != self.language {
            label(window);
            self.notices.tick(window, (self.clock)());
        }
    }

    fn set_phase(&mut self, window: &MainWindow, phase: CorePhase) {
        let state = window.global::<State>();
        state.set_phase(convert_phase(phase));
        self.phase = phase;
        self.avatar.set_phase(phase, (self.clock)());
        self.active = (self.clock)();
        match phase {
            CorePhase::Listening => {
                self.open_talk(window);
                self.settle_all();
                self.push(Entry {
                    kind: EntryKind::Request,
                    live: true,
                    ..Entry::default()
                });
            }
            CorePhase::Idle | CorePhase::Error => {
                self.settle_all();
                let asked = std::mem::take(&mut self.asked) && phase == CorePhase::Idle;
                // Une écoute sans parole ne laisse pas une conversation vide, et une page
                // demandée ne reste pas cachée derrière la réponse.
                if asked || (self.entries.row_count() == 0 && !state.get_typing()) {
                    self.leave_talk(window);
                }
            }
            CorePhase::Thinking | CorePhase::Speaking => {}
        }
    }

    /// Traite ce qui ne vient pas de la conversation ; rend le reste.
    fn attend(&mut self, window: &MainWindow, event: Event) -> Option<Event> {
        let now = (self.clock)();
        match event {
            Event::Microphone(_) => sound::show(window, &event),
            Event::ShowPage(rank) => {
                self.show_board(window, rank);
                self.asked = true;
            }
            Event::OpenSettings(id) => {
                if let Some(section) = menu::section(id) {
                    notices::open(window, section);
                }
            }
            Event::Reminders(items) => {
                self.notices.set(window, items, now);
                self.follow_ring();
            }
            Event::Attached { names, online } => {
                // La réponse attendue n'a encore rien : la pièce passe avant elle.
                self.settle_all();
                let names = names.join(", ");
                let text = match online {
                    Some(service) => tr!("{names} · part vers {service}", names, service),
                    None => tr!("{names} · reste dans la maison", names),
                };
                self.push(self.entry(EntryKind::Joined, &text));
                self.await_reply();
            }
            Event::Works(works) => self.notices.follow(window, works, now),
            Event::Rang(item) => {
                self.avatar.touch(now);
                self.notices.ring(window, item.id, now);
                self.follow_ring();
            }
            other => return Some(other),
        }
        None
    }

    /// Le visage s'agite tant que ça sonne.
    fn follow_ring(&mut self) {
        self.avatar
            .set_ringing(self.notices.is_ringing(), (self.clock)());
    }

    /// Change le nombre de colonnes de cartes.
    pub fn set_columns(&mut self, window: &MainWindow, columns: usize) {
        self.columns = columns.max(1);
        self.refresh(window);
    }

    /// Note un geste : repousse le retour au repos et réveille le visage.
    pub fn touch(&mut self, _window: &MainWindow) {
        self.active = (self.clock)();
        self.avatar.touch((self.clock)());
    }

    /// Note un toucher sur le visage.
    pub fn pet(&mut self, _window: &MainWindow) {
        self.active = (self.clock)();
        self.avatar.pet((self.clock)());
    }

    /// Note un bouton touché dans un widget.
    pub fn press(&mut self, id: &str) {
        self.asking = false;
        self.active = (self.clock)();
        let now = (self.clock)();
        self.avatar.touch(now);
        if id.starts_with(CANCEL) {
            self.avatar.cancel(now);
        }
    }

    /// Note que la personne interrompt l'échange en cours.
    pub fn dismiss(&mut self) {
        self.avatar.dismiss();
    }

    /// Referme la conversation et l'efface de l'écran.
    pub fn leave_talk(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        self.entries.clear();
        self.asking = false;
        self.store();
        state.set_typing(false);
        state.set_picking(false);
        state.set_attached(SharedString::new());
        window.global::<Typing>().set_open(false);
        if state.get_page() == Page::Talk {
            state.set_page(Page::Home);
        }
        // Un problème lu et refermé ne reste pas affiché au repos.
        if self.phase == CorePhase::Error {
            self.set_phase(window, CorePhase::Idle);
        }
    }

    /// Écrit la demande comprise à la place de l'écoute.
    fn hear(&mut self, text: String, trace: u64) {
        let heard = self.entry(EntryKind::Request, &text);
        match self.live(EntryKind::Request) {
            Some(row) => self.entries.set_row_data(row, heard),
            None => self.push(heard),
        }
        self.thread.push(Item::Request {
            text,
            trace: Some(trace),
        });
        self.await_reply();
    }

    /// Garde la conversation finie, si la personne le veut.
    fn store(&mut self) {
        let thread = std::mem::take(&mut self.thread);
        if let Some(history) = self.history.clone().filter(|_| self.display.history) {
            // Une carte mémoire peut mettre du temps : l'écran n'attend pas.
            let owner = self.who.id().to_owned();
            std::thread::spawn(move || save(&history, &owner, thread));
        }
    }

    /// Garde la conversation en cours avant que le programme ne s'arrête.
    pub fn close(&mut self) {
        let thread = std::mem::take(&mut self.thread);
        if let Some(history) = self.history.as_ref().filter(|_| self.display.history) {
            save(history, self.who.id(), thread);
        }
    }

    /// Entre dans le mode qui déplace les widgets, ou en sort.
    pub fn edit(&mut self, window: &MainWindow, on: bool) {
        let state = window.global::<State>();
        state.set_editing(on);
        if on {
            state.set_page(Page::Home);
        }
        self.active = (self.clock)();
        // Les tuiles reçues entre-temps n'ont pas été dessinées.
        self.refresh(window);
    }

    /// Disposition après un déplacement ; la place des widgets absents est gardée.
    #[must_use]
    pub fn moved(&self, from: (usize, usize), to: (usize, usize)) -> Vec<Vec<Place>> {
        let mut layout = layout::moved(self.shown.clone(), from, to);
        let pages = self.display.home();
        let Some(page) = pages.get(self.board) else {
            return layout;
        };
        let old = layout::chosen(page, layout.len());
        if old.len() == layout.len() {
            for (column, places) in old.iter().enumerate() {
                for place in places {
                    if !layout.iter().flatten().any(|known| known == place) {
                        layout[column].push(place.clone());
                    }
                }
            }
        }
        layout
    }

    /// Page de widgets montrée, et nombre de ses colonnes.
    #[must_use]
    pub fn board(&self) -> (usize, usize) {
        (self.board, self.columns)
    }

    /// Widget affiché à cette colonne et à ce rang.
    #[must_use]
    pub fn place_at(&self, column: usize, row: usize) -> Option<Place> {
        self.shown.get(column)?.get(row).cloned()
    }

    /// Montre la page `rank`, ou la dernière s'il n'y en a pas autant.
    pub fn show_board(&mut self, window: &MainWindow, rank: usize) {
        self.active = (self.clock)();
        self.turn(window, rank);
    }

    fn turn(&mut self, window: &MainWindow, rank: usize) {
        if self.board != rank {
            self.avatar.turn(rank > self.board, (self.clock)());
            self.open_board(window, rank);
        }
    }

    fn open_board(&mut self, window: &MainWindow, rank: usize) {
        self.board = rank;
        self.refresh(window);
    }

    /// Vrai si le visage dort, faute de compagnie.
    #[must_use]
    pub fn is_face_asleep(&self) -> bool {
        self.avatar.mood() == Mood::Asleep
    }

    /// Montre la page suivante si celle-ci a fait son temps.
    fn rotate(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        if state.get_page() != Page::Home || state.get_asleep() {
            return;
        }
        let now = (self.clock)();
        // Un fichier écrit à la main ne doit pas faire clignoter l'écran.
        let pause = Duration::from_secs(self.display.rotation.max(5).into());
        if now.saturating_sub(self.turned.max(self.active)) >= pause {
            self.turned = now;
            let next = self.next_board();
            // Personne n'a rien fait : le visage ne suit pas, et peut s'endormir.
            if next != self.board {
                self.open_board(window, next);
            }
        }
    }

    /// Page suivante qui a quelque chose à montrer ; après la dernière, la première.
    fn next_board(&self) -> usize {
        let pages = self.display.home();
        let mut full = vec![false; pages.len()];
        for (module, tile) in &self.tiles {
            for widget in &tile.widgets {
                if !is_hidden(&self.display.hidden, module, widget.key()) {
                    let place = [module.clone(), widget.key().to_owned()];
                    full[layout::page_of(&pages, &place)] = true;
                }
            }
        }
        (1..=pages.len())
            .map(|step| (self.board + step) % pages.len())
            .find(|&rank| full[rank])
            .unwrap_or(0)
    }

    /// Bulles d'une conversation gardée.
    #[must_use]
    pub fn replay(items: Vec<Item>) -> ModelRc<Entry> {
        model(items.into_iter().map(|item| match item {
            Item::Request { text, .. } => Entry {
                kind: EntryKind::Request,
                text: text.into(),
                ..Entry::default()
            },
            Item::Reply { text } => Entry {
                kind: EntryKind::Reply,
                text: text.into(),
                ..Entry::default()
            },
            Item::Cards { source, widgets } => Entry {
                kind: EntryKind::Cards,
                cards: model(cards(&source, &source, widgets)),
                source: source.into(),
                ..Entry::default()
            },
            Item::Notice { text } => Entry {
                kind: EntryKind::Notice,
                text: text.into(),
                ..Entry::default()
            },
        }))
    }

    /// À appeler chaque seconde : retour au repos, puis sommeil.
    pub fn tick(&mut self, window: &MainWindow) {
        self.notices.tick(window, (self.clock)());
        self.follow_ring();
        let state = window.global::<State>();
        let page = state.get_page();
        if self.page != page {
            self.page = page;
            // Une page que l'on vient d'ouvrir a droit à tout son temps, même si l'écran
            // était au repos depuis longtemps.
            if page != Page::Home {
                self.active = (self.clock)();
            }
        }
        // Un balado ou un livre ne se danse pas.
        let sound = state.get_sound();
        let music = state.get_sound_open() && sound.step == MediaStep::Playing && !sound.long;
        self.avatar.set_music(music, (self.clock)());
        self.doze(window);
        if !matches!(self.phase, CorePhase::Idle | CorePhase::Error) {
            return;
        }
        let calm = (self.clock)().saturating_sub(self.active);
        // Une confirmation reste touchable jusqu'à ce qu'elle expire.
        let patience = if self.asking && state.get_page() == Page::Talk {
            CONSENT
        } else {
            LEAVE_AFTER
        };
        if calm <= patience {
            return;
        }
        match state.get_page() {
            Page::Talk => self.leave_talk(window),
            Page::History => {
                window.global::<Typing>().set_open(false);
                state.set_page(Page::Home);
            }
            // Le son continue sans sa page ; une vidéo que l'on regarde garde la sienne.
            Page::Media => {
                let now = state.get_media();
                let watched = state.get_media_open() && now.kind != MediaKind::Sound;
                let film =
                    now.kind == MediaKind::Film && !now.live && now.step == MediaStep::Playing
                        || state.get_media_slides();
                if !watched || !film && calm > WATCH {
                    window.global::<Logic>().invoke_leave_media();
                }
            }
            Page::Home if state.get_editing() => self.edit(window, false),
            _ => {}
        }
        if self.display.rotation == 0 {
            // Au calme, la première page revient.
            self.turn(window, 0);
        } else {
            self.rotate(window);
        }
        state.set_shade(false);
    }

    /// Change ce que veut dire « ne pas déranger ».
    pub fn set_rest(&mut self, rest: Rest) {
        self.notices.set_rest(rest);
    }

    /// Éteint l'écran pendant la période choisie, ou le rallume si elle se finit, si
    /// quelqu'un parle ou si quelque chose sonne.
    fn doze(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        let rest = self.notices.rest();
        let resting = rest.is_active();
        state.set_resting(resting);
        let busy = !matches!(self.phase, CorePhase::Idle | CorePhase::Error)
            || self.notices.is_ringing()
            || state.get_page() == Page::Welcome;
        if busy {
            self.active = (self.clock)();
        }
        let calm = (self.clock)().saturating_sub(self.active);
        state.set_dimmed(rest.dim);
        self.sleep(window, resting && rest.screen && calm > SLEEP_AFTER);
    }

    /// Éteint ou rallume l'écran. Les gestes restent sans effet le temps qu'il se rallume.
    fn sleep(&mut self, window: &MainWindow, asleep: bool) {
        let state = window.global::<State>();
        if state.get_asleep() == asleep {
            return;
        }
        // Personne ne regarde une vidéo écran éteint.
        if asleep && state.get_page() == Page::Media {
            window.global::<Logic>().invoke_leave_media();
        }
        // Assombri, l'écran montre aussitôt son image ; reste à avaler un double toucher.
        let guard = if state.get_dimmed() {
            self.guard.min(DIMMED)
        } else {
            self.guard
        };
        self.waking = (!asleep).then(|| (self.clock)() + guard);
        self.stirred = None;
        state.set_waking(!asleep);
        state.set_asleep(asleep);
    }

    /// Change le temps à ignorer les gestes après le réveil de l'écran.
    pub fn set_guard(&mut self, guard: Duration) {
        self.guard = guard;
    }

    /// Réveille l'écran, sans rien toucher d'autre.
    pub fn wake(&mut self, window: &MainWindow) {
        self.touch(window);
        self.sleep(window, false);
    }

    /// Réveille l'écran, ou note une présence, si le pointeur, venu en `x` et `y`, a vraiment
    /// bougé : une souris posée tremble parfois.
    pub fn stir(&mut self, window: &MainWindow, x: f32, y: f32) {
        let now = (self.clock)();
        match self.stirred {
            Some((from_x, from_y, since)) if now.saturating_sub(since) <= STIR_WITHIN => {
                if (x - from_x).hypot(y - from_y) >= STIR {
                    if window.global::<State>().get_asleep() {
                        self.wake(window);
                    } else {
                        self.stirred = None;
                        self.touch(window);
                    }
                }
            }
            _ => self.stirred = Some((x, y, now)),
        }
    }

    /// Rend la page à la personne, une fois l'écran rallumé et le doigt levé.
    fn finish_waking(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        if self.waking.is_some_and(|until| (self.clock)() >= until) && !state.get_held() {
            self.waking = None;
            state.set_waking(false);
        }
    }

    /// Dessine le visage ; à appeler trente fois par seconde.
    pub fn animate(&mut self, window: &MainWindow) {
        // Écran éteint : ne rien dessiner laisse l'appareil se reposer aussi.
        if window.global::<State>().get_asleep() {
            return;
        }
        self.finish_waking(window);
        let typing = window.global::<State>().get_typing();
        let still = self.display.reduce_motion;
        if let Some(eyes) = self.avatar.draw((self.clock)(), typing, still) {
            show_eyes(window, &eyes.left, &eyes.right);
        }
    }

    fn open_talk(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        // L'accueil se finit avant toute conversation.
        if !matches!(state.get_page(), Page::Talk | Page::Welcome) {
            state.set_page(Page::Talk);
        }
        self.active = (self.clock)();
    }

    #[expect(clippy::unused_self, reason = "se lit comme les autres gestes du fil")]
    fn entry(&self, kind: EntryKind, text: &str) -> Entry {
        Entry {
            kind,
            text: text.into(),
            ..Entry::default()
        }
    }

    fn push(&self, entry: Entry) {
        if self.entries.row_count() >= MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }

    /// Ligne encore en train d'arriver, si elle est la dernière.
    fn live(&self, kind: EntryKind) -> Option<usize> {
        let row = self.entries.row_count().checked_sub(1)?;
        let entry = self.entries.row_data(row)?;
        (entry.live && entry.kind == kind).then_some(row)
    }

    fn text(&self, row: usize) -> SharedString {
        self.entries.row_data(row).unwrap_or_default().text
    }

    fn await_reply(&self) {
        if self.live(EntryKind::Reply).is_none() {
            self.push(Entry {
                kind: EntryKind::Reply,
                live: true,
                ..Entry::default()
            });
        }
    }

    /// Complète la réponse en cours ; seule sa ligne est redessinée.
    fn write(&self, change: impl FnOnce(&mut String)) {
        self.await_reply();
        if let Some(row) = self.live(EntryKind::Reply)
            && let Some(mut entry) = self.entries.row_data(row)
        {
            let mut text = entry.text.to_string();
            change(&mut text);
            entry.text = text.into();
            self.entries.set_row_data(row, entry);
        }
    }

    fn settle(&self, row: usize) {
        if let Some(mut entry) = self.entries.row_data(row) {
            entry.live = false;
            self.entries.set_row_data(row, entry);
        }
    }

    /// Fige ce qui arrivait, et retire ce qui n'a rien reçu.
    fn settle_all(&self) {
        for row in (0..self.entries.row_count()).rev() {
            let entry = self.entries.row_data(row).unwrap_or_default();
            if entry.live && entry.text.is_empty() {
                self.entries.remove(row);
            } else if entry.live {
                self.settle(row);
            }
        }
    }

    /// Remplace la tuile d'un module ; une liste vide la retire.
    fn place(&mut self, window: &MainWindow, module: String, source: String, widgets: Vec<Widget>) {
        let tile = self.tiles.get(&module);
        let renamed = tile.is_some_and(|tile| tile.source != source);
        let before = tile.map(|tile| &tile.widgets);
        let same = before == Some(&widgets) && !renamed;
        if widgets.iter().any(Widget::asks)
            && !before.is_some_and(|before| before.iter().any(Widget::asks))
        {
            self.avatar.ask((self.clock)());
        }
        if widgets.is_empty() {
            self.tiles.remove(&module);
        } else {
            self.tiles.insert(module, Tile { source, widgets });
        }
        // Une tuile identique ne redessine rien, et redessiner pendant qu'on déplace un
        // widget l'arracherait au doigt.
        if same || window.global::<State>().get_editing() {
            return;
        }
        // Un curseur tenu, pareil : la tuile attend que le doigt se lève.
        if window.global::<Grip>().get_held() {
            self.stale = true;
        } else {
            self.refresh(window);
        }
    }

    /// Un curseur vient d'être réglé ; rend le message destiné au module.
    ///
    /// La tuile garde la nouvelle valeur en attendant celle du module, sinon le curseur
    /// reviendrait un instant en arrière.
    pub fn slide(&mut self, module: &str, id: &str, value: f32) -> String {
        let value = f64::from(value);
        let tile = self.tiles.get_mut(module).into_iter();
        let groups = tile
            .flat_map(|tile| &mut tile.widgets)
            .flat_map(|widget| match widget {
                Widget::Controls { groups, .. } => groups.iter_mut(),
                _ => [].iter_mut(),
            });
        let mut sliders = groups.flat_map(|group| group.sliders.iter_mut());
        if let Some(slider) = sliders.find(|slider| slider.id == id) {
            slider.value = slider.snap(value);
            return slider.action(value);
        }
        // Dans une conversation, la carte n'est pas une tuile.
        format!("{id}={}", (value * 1000.0).round() / 1000.0)
    }

    /// Le doigt quitte un curseur : dessine ce qui est arrivé pendant ce temps.
    pub fn release(&mut self, window: &MainWindow) {
        if std::mem::take(&mut self.stale) {
            self.refresh(window);
        }
    }

    fn refresh(&mut self, window: &MainWindow) {
        self.stale = false;
        let pages = self.display.home();
        self.board = self.board.min(pages.len() - 1);
        let widgets: Vec<(&String, &str, &Widget)> = self
            .tiles
            .iter()
            .flat_map(|(module, tile)| {
                let source = tile.source.as_str();
                tile.widgets
                    .iter()
                    .map(move |widget| (module, source, widget))
            })
            .filter(|(module, _, widget)| !is_hidden(&self.display.hidden, module, widget.key()))
            .filter(|(module, _, widget)| {
                let place = [(*module).clone(), widget.key().to_owned()];
                layout::page_of(&pages, &place) == self.board
            })
            .collect();
        let places: Vec<Place> = widgets
            .iter()
            .map(|(module, _, widget)| [(*module).clone(), widget.key().to_owned()])
            .collect();
        let arranged = layout::arrange(
            layout::chosen(&pages[self.board], self.columns),
            &places,
            self.columns,
        );
        let mut columns: Vec<Vec<Card>> = arranged
            .iter()
            .map(|column| {
                let widgets = column.iter().map(|index| widgets[*index]);
                widgets
                    .flat_map(|(module, source, widget)| {
                        cards(module, source, vec![widget.clone()])
                    })
                    .collect()
            })
            .collect();
        self.shown = arranged
            .into_iter()
            .map(|column| {
                column
                    .into_iter()
                    .map(|index| places[index].clone())
                    .collect()
            })
            .collect();
        // Des colonnes toutes vides laissent place au message d'accueil.
        if widgets.is_empty() {
            columns.clear();
        }
        let state = window.global::<State>();
        // La page change avant son contenu : l'arrivée est animée avec les bons widgets.
        state.set_boards(model(pages.iter().map(|page| Board {
            name: page.name.as_str().into(),
            icon: page.icon.as_str().into(),
            has_icon: icon::find(&page.icon).is_some(),
            glyph: glyph(&page.icon),
            mine: !page.owner.is_empty(),
            locked: !self.who.rules(&page.owner),
        })));
        state.set_board(i32::try_from(self.board).unwrap_or(0));
        state.set_columns(model(columns.into_iter().map(model)));
        let names = pages.iter().enumerate().map(|(rank, page)| {
            if page.name.is_empty() {
                tr!("Page {number}", number = rank + 1).into()
            } else {
                SharedString::from(page.name.as_str())
            }
        });
        let places = std::iter::once(tr!("Ne pas afficher").into()).chain(names);
        state.set_widget_places(model(places));
        // Ceux de la maison ne se masquent que pour toute la maison.
        let tiles = self.tiles.iter();
        let tiles = tiles.filter(|(module, _)| self.who.rules(owner_of(module)));
        state.set_widget_groups(model(tiles.map(|(module, tile)| {
            let shown = |widget: &Widget| !is_hidden(&self.display.hidden, module, widget.key());
            WidgetGroup {
                module: module.into(),
                source: tile.source.as_str().into(),
                shown: tile.widgets.iter().any(shown),
                widgets: model(tile.widgets.iter().map(|widget| {
                    WidgetChoice {
                        key: widget.key().into(),
                        title: widget.name().into(),
                        shown: shown(widget),
                        board: i32::try_from(layout::page_of(
                            &pages,
                            &[module.clone(), widget.key().to_owned()],
                        ))
                        .unwrap_or(0),
                    }
                })),
            }
        })));
    }
}

/// Écrit dans la langue de l'appareil les textes qui ne changent pas d'eux-mêmes.
fn label(window: &MainWindow) {
    // Sans ce choix, Slint suivrait la langue du système.
    let code = i18n::language().code();
    if let Err(error) = slint::select_bundled_translation(code) {
        tracing::error!(%error, "{}", tr!("langue de l'écran inchangée"));
    }
    theme::offer(window);
    welcome::offer_choices(window);
    let icons = std::iter::once("").chain(BOARD_ICONS);
    window
        .global::<State>()
        .set_board_icons(model(icons.map(|name| BoardIcon {
            name: name.into(),
            glyph: glyph(if name.is_empty() {
                "circle-small"
            } else {
                name
            }),
        })));
}

/// Note le choix d'afficher ou non un widget ; `name` vide vaut pour tout le module.
///
/// `known` donne les identifiants des widgets du module. L'interrupteur du module suit les leurs : tous
/// masqués, il l'est aussi ; en montrer un le remontre, sans les autres.
pub fn choose(display: &mut Display, module: &str, name: &str, shown: bool, known: &[String]) {
    let hidden = display.hidden.remove(module).unwrap_or_default();
    let whole = hidden.iter().any(|name| name == WHOLE);
    let mut names = match (name, shown) {
        ("", true) => Vec::new(),
        ("", false) => vec![WHOLE.to_owned()],
        _ if whole => known.to_vec(),
        _ => hidden,
    };
    if !name.is_empty() {
        names.retain(|other| other != name);
        if !shown {
            names.push(name.to_owned());
        }
        if !known.is_empty() && known.iter().all(|name| names.contains(name)) {
            names = vec![WHOLE.to_owned()];
        }
    }
    if !names.is_empty() {
        display.hidden.insert(module.to_owned(), names);
    }
}

fn is_hidden(hidden: &BTreeMap<String, Vec<String>>, module: &str, name: &str) -> bool {
    hidden
        .get(module)
        .is_some_and(|names| names.iter().any(|hidden| hidden == WHOLE || hidden == name))
}

fn show_eyes(window: &MainWindow, left: &str, right: &str) {
    let state = window.global::<State>();
    // Au repos les yeux bougent peu : ne rien redessiner ménage l'appareil.
    if state.get_eye_left() != left {
        state.set_eye_left(left.into());
    }
    if state.get_eye_right() != right {
        state.set_eye_right(right.into());
    }
}

fn model<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from_iter(items)))
}

fn texts(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    model(items.into_iter().map(SharedString::from))
}

fn convert_phase(phase: CorePhase) -> Phase {
    match phase {
        CorePhase::Idle => Phase::Idle,
        CorePhase::Listening => Phase::Listening,
        CorePhase::Thinking => Phase::Thinking,
        CorePhase::Speaking => Phase::Speaking,
        CorePhase::Error => Phase::Error,
    }
}

fn convert_tone(tone: CoreTone) -> Tone {
    match tone {
        CoreTone::Neutral => Tone::Neutral,
        CoreTone::Good => Tone::Success,
        CoreTone::Warning => Tone::Warning,
        CoreTone::Danger => Tone::Danger,
    }
}

fn cards(module: &str, source: &str, widgets: Vec<Widget>) -> Vec<Card> {
    widgets
        .into_iter()
        .map(|widget| {
            let name = widget.key().into();
            Card {
                module: module.into(),
                source: source.into(),
                name,
                ..card(widget)
            }
        })
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "l'écran n'a pas besoin de plus de précision"
)]
fn narrow(value: f64) -> f32 {
    value as f32
}

fn paint(color: CoreColor) -> Color {
    Color::from_rgb_u8(color.red, color.green, color.blue)
}

/// Noir ou blanc, selon ce qui se lit le mieux sur `color`.
fn ink(color: CoreColor) -> Color {
    let linear = |channel: u8| (f64::from(channel) / 255.0).powf(2.2);
    let luminance =
        0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue);
    // Au-delà, le noir contraste plus que le blanc.
    if luminance > 0.18 {
        Color::from_rgb_u8(0, 0, 0)
    } else {
        Color::from_rgb_u8(255, 255, 255)
    }
}

fn slider(slider: Slider) -> SliderItem {
    let tab = slider.tab.as_ref();
    SliderItem {
        has_paint: slider.color.is_some(),
        paint: slider.color.map_or_default(paint),
        ink: slider.color.map_or_default(ink),
        colors: model(slider.colors.into_iter().map(paint)),
        tab_glyph: glyph(tab.map_or("", |tab| &tab.icon)),
        tab_label: tab.map_or("", |tab| &tab.label).into(),
        id: slider.id.into(),
        label: slider.label.into(),
        value: narrow(slider.value),
        minimum: narrow(slider.min),
        maximum: narrow(slider.max),
        step: narrow(slider.step),
        unit: slider.unit.into(),
        has_icon: !slider.icon.is_empty(),
        glyph: glyph(&slider.icon),
        toggle: slider.toggle.into(),
        on: slider.on,
        tint: convert_tint(slider.tint),
    }
}

fn convert_tint(tint: CoreTint) -> Tint {
    match tint {
        CoreTint::Accent => Tint::Accent,
        CoreTint::Light => Tint::Light,
        CoreTint::Heat => Tint::Heat,
        CoreTint::Cool => Tint::Cool,
        CoreTint::Good => Tint::Good,
        CoreTint::Warning => Tint::Warning,
        CoreTint::Danger => Tint::Danger,
    }
}

/// Dessin d'une icône ; son nom a été vérifié en lisant le widget.
#[must_use]
pub fn glyph(name: &str) -> IconGlyph {
    let icon = icon::find(name);
    IconGlyph {
        stroke: icon.map_or("", |icon| icon.stroke).into(),
        fill: icon.map_or("", |icon| icon.fill).into(),
        viewbox: 24.0,
    }
}

/// Commence par une majuscule : un module décrit souvent un état en minuscules.
fn capitalize(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn device(group: Group) -> ControlGroup {
    let (tabs, sliders) = if group.is_tabbed() {
        (group.sliders, Vec::new())
    } else {
        (Vec::new(), group.sliders)
    };
    ControlGroup {
        title: group.title.into(),
        detail: capitalize(&group.detail).into(),
        has_icon: !group.icon.is_empty(),
        glyph: glyph(&group.icon),
        on: group.on,
        tint: convert_tint(group.tint),
        value: group.value.into(),
        unit: group.unit.into(),
        has_level: group.level.is_some(),
        level: narrow(group.level.unwrap_or(0.0)),
        buttons: model(group.buttons.into_iter().map(|button| IconAction {
            id: button.id.into(),
            label: button.label.into(),
            glyph: glyph(&button.icon),
            on: button.on,
            tint: convert_tint(button.tint),
        })),
        sliders: model(sliders.into_iter().map(slider)),
        tabs: model(tabs.into_iter().map(slider)),
    }
}

fn card(widget: Widget) -> Card {
    match widget {
        Widget::Kpi {
            title,
            value,
            unit,
            detail,
            tone,
            ..
        } => Card {
            kind: CardKind::Kpi,
            title: title.into(),
            value: value.into(),
            unit: unit.into(),
            detail: detail.into(),
            tone: convert_tone(tone),
            ..Card::default()
        },
        Widget::Chart {
            title,
            unit,
            kind,
            labels,
            values,
            ..
        } => chart(title, &unit, kind, labels, values),
        Widget::Table {
            title,
            columns,
            rows,
            ..
        } => Card {
            kind: CardKind::Table,
            title: title.into(),
            columns: texts(columns),
            rows: model(rows.into_iter().map(texts)),
            ..Card::default()
        },
        Widget::Timeline { title, items, .. } => Card {
            kind: CardKind::Timeline,
            title: title.into(),
            steps: model(items.into_iter().map(|step| Step {
                time: step.time.into(),
                label: step.label.into(),
                detail: step.detail.into(),
            })),
            ..Card::default()
        },
        Widget::Text { title, body, .. } => Card {
            kind: CardKind::Text,
            title: title.into(),
            detail: body.into(),
            ..Card::default()
        },
        Widget::Actions { title, actions, .. } => Card {
            kind: CardKind::Actions,
            title: title.into(),
            actions: model(actions.into_iter().map(|action| CardAction {
                id: action.id.into(),
                label: action.label.into(),
                tone: convert_tone(action.tone),
            })),
            ..Card::default()
        },
        Widget::Controls { title, groups, .. } => Card {
            kind: CardKind::Controls,
            title: title.into(),
            groups: model(groups.into_iter().map(device)),
            ..Card::default()
        },
        Widget::Image {
            title, alt, data, ..
        } => match decode(&data) {
            Ok(picture) => Card {
                kind: CardKind::Image,
                title: title.into(),
                detail: alt.into(),
                picture,
                ..Card::default()
            },
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("image illisible"));
                Card {
                    kind: CardKind::Text,
                    title: title.into(),
                    detail: tr!("Image illisible : {alt}", alt).into(),
                    ..Card::default()
                }
            }
        },
    }
}

fn decode(data: &str) -> anyhow::Result<Image> {
    decode_bytes(&BASE64_STANDARD.decode(data)?)
}

/// Lit une image JPEG ou PNG, dont la taille est bornée.
///
/// # Errors
///
/// Échoue si elle est illisible ou trop grande.
pub fn decode_bytes(bytes: &[u8]) -> anyhow::Result<Image> {
    decode_pixels(bytes).map(Image::from_rgba8)
}

/// Même chose, sous une forme qui passe d'un fil à l'autre.
///
/// # Errors
///
/// Échoue si elle est illisible ou trop grande.
pub fn decode_pixels(bytes: &[u8]) -> anyhow::Result<SharedPixelBuffer<Rgba8Pixel>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    reader.limits(limits);
    let pixels = reader.decode()?.into_rgba8();
    let (width, height) = pixels.dimensions();
    Ok(SharedPixelBuffer::clone_from_slice(
        pixels.as_raw(),
        width,
        height,
    ))
}

fn chart(
    title: String,
    unit: &str,
    kind: ChartKind,
    labels: Vec<String>,
    values: Vec<f32>,
) -> Card {
    Card {
        kind: match kind {
            ChartKind::Line => CardKind::Line,
            ChartKind::Bar => CardKind::Bar,
        },
        title: title.into(),
        unit: if unit.is_empty() {
            SharedString::default()
        } else {
            format!(" {unit}").into()
        },
        labels: texts(labels),
        values: model(values),
        ..Card::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_image_piegee_ne_l_arrete_pas() {
        let mut seeds = Vec::new();
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let mut file = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_fn(24, 16, |x, y| {
                let shade = |place: u32| u8::try_from(place * 9).unwrap_or(0);
                image::Rgb([shade(x), shade(y), 40])
            })
            .write_to(&mut file, format)
            .unwrap();
            seeds.push(file.into_inner());
        }
        let seeds: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        albertos_hostile::feed(&seeds, |file| drop(decode_pixels(file)));
    }

    #[test]
    fn image_illisible_devient_un_texte() {
        let wrong = Widget::Image {
            id: String::new(),
            title: String::new(),
            alt: "Entrée".to_owned(),
            data: "AAAA".to_owned(),
        };
        assert_eq!(card(wrong).kind, CardKind::Text);
    }

    #[test]
    fn l_interrupteur_du_module_suit_ses_widgets() {
        let known = ["Québec".to_owned(), "Prévisions".to_owned()];
        let mut display = Display::default();
        let mut set = |name: &str, shown| {
            choose(&mut display, "Météo", name, shown, &known);
            let hidden = |name: &str| is_hidden(&display.hidden, "Météo", name);
            (hidden("Québec"), hidden("Prévisions"), hidden("Nouveau"))
        };
        assert_eq!(set("Québec", false), (true, false, false));
        // Le dernier masqué emporte le module, et ce qui viendra.
        assert_eq!(set("Prévisions", false), (true, true, true));
        assert_eq!(set("Québec", true), (false, true, false));
        assert_eq!(set("Prévisions", true), (false, false, false));
        assert_eq!(set("", false), (true, true, true));
        assert_eq!(set("", true), (false, false, false));
        assert!(display.hidden.is_empty());
    }
}
