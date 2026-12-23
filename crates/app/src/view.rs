//! Traduit les événements du core en propriétés de l'interface.
//!
//! [`View`] garde l'état affiché : tuiles de la page de repos, fil de la
//! conversation et visage. Il vit sur le fil principal, avec Slint.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use albertos_core::config::Display;
use albertos_core::widget::{ChartKind, Tone as CoreTone, Widget};
use albertos_core::{Event, Phase as CorePhase};
use albertos_ui::{
    Card, CardAction, CardKind, Entry, EntryKind, MainWindow, Page, Phase, State, Step, Tone,
    WidgetChoice, WidgetGroup,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};

use crate::avatar::Avatar;
use crate::theme;

/// Côté maximal d'une image : borne la mémoire, une image plus grande est refusée.
const MAX_IMAGE_SIDE: u32 = 4_096;
/// Calme après lequel la conversation laisse place à la page de repos.
const LEAVE_AFTER: Duration = Duration::from_mins(1);
/// Même chose si un bouton attend une réponse ; une confirmation expire à 2 min.
const LEAVE_AFTER_CHOICE: Duration = Duration::from_secs(150);
/// Éléments gardés dans le fil d'une conversation.
const MAX_ENTRIES: usize = 60;
/// Marque un module entièrement masqué.
const WHOLE: &str = "*";
/// Début du nom d'un bouton qui annule, voir `wit/module.wit`.
const CANCEL: &str = "cancel";

/// Temps écoulé depuis une origine quelconque.
type Clock = Box<dyn Fn() -> Duration>;

/// État affiché par une fenêtre.
pub struct View {
    columns: usize,
    display: Display,
    tiles: BTreeMap<String, Vec<Widget>>,
    entries: Rc<VecModel<Entry>>,
    phase: CorePhase,
    avatar: Avatar,
    clock: Clock,
    /// Dernier geste ou dernière parole.
    active: Duration,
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
        theme::offer(window);
        let view = Self {
            columns: 1,
            display: Display::default(),
            tiles: BTreeMap::new(),
            entries,
            phase: CorePhase::Idle,
            // Deux appareils n'ont pas à cligner des yeux ensemble.
            avatar: Avatar::new(std::process::id()),
            active: clock(),
            clock: Box::new(clock),
        };
        theme::apply(window, &view.display.theme, view.display.reduce_motion);
        view
    }

    /// Répercute un événement du core sur `window`.
    pub fn apply(&mut self, window: &MainWindow, event: Event) {
        let state = window.global::<State>();
        match event {
            Event::Phase(phase) => self.set_phase(window, phase),
            Event::Level(level) => {
                state.set_level(level);
                self.avatar.set_level(level, (self.clock)());
            }
            Event::Request(text) => {
                self.open_talk(window);
                let heard = self.entry(EntryKind::Request, &text);
                match self.live(EntryKind::Request) {
                    Some(row) => self.entries.set_row_data(row, heard),
                    None => self.push(heard),
                }
                self.await_reply();
            }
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
            Event::Widgets { source, widgets } => {
                if asks(&widgets) {
                    self.avatar.ask((self.clock)());
                }
                self.open_talk(window);
                self.settle_all();
                self.push(Entry {
                    kind: EntryKind::Cards,
                    cards: model(cards(&source, widgets)),
                    source: source.into(),
                    ..Entry::default()
                });
                if self.phase == CorePhase::Thinking {
                    self.await_reply();
                }
            }
            Event::Tile { source, widgets } => {
                let before = self.tiles.get(&source);
                let same = before == Some(&widgets);
                if asks(&widgets) && !before.is_some_and(|before| asks(before)) {
                    self.avatar.ask((self.clock)());
                }
                if widgets.is_empty() {
                    self.tiles.remove(&source);
                } else {
                    self.tiles.insert(source, widgets);
                }
                // Une tuile identique ne redessine rien.
                if !same {
                    self.refresh(window);
                }
            }
            Event::Failure(message) => {
                self.avatar.fail((self.clock)());
                self.open_talk(window);
                self.settle_all();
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
                self.display = display;
                self.refresh(window);
            }
        }
    }

    fn set_phase(&mut self, window: &MainWindow, phase: CorePhase) {
        let state = window.global::<State>();
        state.set_phase(convert_phase(phase));
        if phase != CorePhase::Listening && phase != CorePhase::Speaking {
            state.set_level(0.0);
        }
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
                // Une écoute sans parole ne laisse pas une conversation vide.
                if self.entries.row_count() == 0 && !state.get_typing() {
                    self.leave_talk(window);
                }
            }
            CorePhase::Thinking | CorePhase::Speaking => {}
        }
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
        self.active = (self.clock)();
        let now = (self.clock)();
        self.avatar.touch(now);
        if id.starts_with(CANCEL) {
            self.avatar.cancel(now);
        }
    }

    /// Referme la conversation et l'efface de l'écran.
    pub fn leave_talk(&mut self, window: &MainWindow) {
        let state = window.global::<State>();
        self.entries.clear();
        state.set_typing(false);
        if state.get_page() == Page::Talk {
            state.set_page(Page::Home);
        }
        // Un problème lu et refermé ne reste pas affiché au repos.
        if self.phase == CorePhase::Error {
            self.set_phase(window, CorePhase::Idle);
        }
    }

    /// À appeler chaque seconde : retour au repos, puis sommeil.
    pub fn tick(&mut self, window: &MainWindow) {
        if !matches!(self.phase, CorePhase::Idle | CorePhase::Error) {
            return;
        }
        let state = window.global::<State>();
        let calm = (self.clock)().saturating_sub(self.active);
        let waiting = self.entries.iter().any(|entry| {
            entry
                .cards
                .iter()
                .any(|card| card.kind == CardKind::Actions)
        });
        let patience = if waiting {
            LEAVE_AFTER_CHOICE
        } else {
            LEAVE_AFTER
        };
        if state.get_page() == Page::Talk && !state.get_typing() && calm > patience {
            self.leave_talk(window);
        }
    }

    /// Dessine le visage ; à appeler trente fois par seconde.
    pub fn animate(&mut self, window: &MainWindow) {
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

    fn refresh(&self, window: &MainWindow) {
        let mut columns = vec![Vec::new(); self.columns];
        let shown = self.tiles.iter().flat_map(|(source, widgets)| {
            widgets
                .iter()
                .filter(|widget| !is_hidden(&self.display.hidden, source, widget.name()))
                .map(move |widget| (source, widget))
        });
        for (index, (source, widget)) in shown.enumerate() {
            columns[index % self.columns].extend(cards(source, vec![widget.clone()]));
        }
        // Des colonnes toutes vides laissent place au message d'accueil.
        if columns[0].is_empty() {
            columns.clear();
        }
        let state = window.global::<State>();
        state.set_columns(model(columns.into_iter().map(model)));
        state.set_widget_groups(model(self.tiles.iter().map(|(source, widgets)| {
            let hidden = self.display.hidden.get(source);
            let listed = |name: &str| hidden.is_some_and(|names| names.iter().any(|n| n == name));
            WidgetGroup {
                source: source.into(),
                shown: !listed(WHOLE),
                widgets: model(widgets.iter().map(|widget| WidgetChoice {
                    title: widget.name().into(),
                    shown: !listed(widget.name()),
                })),
            }
        })));
    }
}

/// Note le choix d'afficher ou non un widget ; `name` vide vaut pour tout le module.
pub fn choose(display: &mut Display, source: &str, name: &str, shown: bool) {
    let name = if name.is_empty() { WHOLE } else { name };
    set_hidden(&mut display.hidden, source, name, !shown);
}

fn is_hidden(hidden: &BTreeMap<String, Vec<String>>, source: &str, name: &str) -> bool {
    hidden
        .get(source)
        .is_some_and(|names| names.iter().any(|hidden| hidden == WHOLE || hidden == name))
}

fn set_hidden(hidden: &mut BTreeMap<String, Vec<String>>, source: &str, name: &str, hide: bool) {
    let names = hidden.entry(source.to_owned()).or_default();
    names.retain(|known| known != name);
    if hide {
        names.push(name.to_owned());
    }
    if names.is_empty() {
        hidden.remove(source);
    }
}

/// Vrai si un widget demande une confirmation : on peut l'annuler.
fn asks(widgets: &[Widget]) -> bool {
    widgets.iter().any(|widget| {
        matches!(widget, Widget::Actions { actions, .. }
            if actions.iter().any(|action| action.id.starts_with(CANCEL)))
    })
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

fn cards(source: &str, widgets: Vec<Widget>) -> Vec<Card> {
    widgets
        .into_iter()
        .map(|widget| Card {
            source: source.into(),
            ..card(widget)
        })
        .collect()
}

fn card(widget: Widget) -> Card {
    match widget {
        Widget::Kpi {
            title,
            value,
            unit,
            detail,
            tone,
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
        } => chart(title, &unit, kind, labels, values),
        Widget::Table {
            title,
            columns,
            rows,
        } => Card {
            kind: CardKind::Table,
            title: title.into(),
            columns: texts(columns),
            rows: model(rows.into_iter().map(texts)),
            ..Card::default()
        },
        Widget::Timeline { title, items } => Card {
            kind: CardKind::Timeline,
            title: title.into(),
            steps: model(items.into_iter().map(|step| Step {
                time: step.time.into(),
                label: step.label.into(),
                detail: step.detail.into(),
            })),
            ..Card::default()
        },
        Widget::Text { title, body } => Card {
            kind: CardKind::Text,
            title: title.into(),
            detail: body.into(),
            ..Card::default()
        },
        Widget::Actions { title, actions } => Card {
            kind: CardKind::Actions,
            title: title.into(),
            actions: model(actions.into_iter().map(|action| CardAction {
                id: action.id.into(),
                label: action.label.into(),
                tone: convert_tone(action.tone),
            })),
            ..Card::default()
        },
        Widget::Image { title, alt, data } => match decode(&data) {
            Ok(picture) => Card {
                kind: CardKind::Image,
                title: title.into(),
                detail: alt.into(),
                picture,
                ..Card::default()
            },
            Err(error) => {
                tracing::warn!(%error, "image illisible");
                Card {
                    kind: CardKind::Text,
                    title: title.into(),
                    detail: format!("Image illisible : {alt}").into(),
                    ..Card::default()
                }
            }
        },
    }
}

fn decode(data: &str) -> anyhow::Result<Image> {
    let bytes = BASE64_STANDARD.decode(data)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    reader.limits(limits);
    let pixels = reader.decode()?.into_rgba8();
    let (width, height) = pixels.dimensions();
    Ok(Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
        pixels.as_raw(),
        width,
        height,
    )))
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
    fn image_illisible_devient_un_texte() {
        let wrong = Widget::Image {
            title: String::new(),
            alt: "Entrée".to_owned(),
            data: "AAAA".to_owned(),
        };
        assert_eq!(card(wrong).kind, CardKind::Text);
    }

    #[test]
    fn masque_un_widget_ou_tout_un_module() {
        let mut hidden = BTreeMap::new();
        set_hidden(&mut hidden, "Météo", "Québec", true);
        assert!(is_hidden(&hidden, "Météo", "Québec"));
        assert!(!is_hidden(&hidden, "Météo", "Prévisions"));
        set_hidden(&mut hidden, "Météo", WHOLE, true);
        assert!(is_hidden(&hidden, "Météo", "Prévisions"));
        // Le choix fait widget par widget survit au module masqué puis remontré.
        set_hidden(&mut hidden, "Météo", WHOLE, false);
        assert!(is_hidden(&hidden, "Météo", "Québec"));
        set_hidden(&mut hidden, "Météo", "Québec", false);
        assert!(hidden.is_empty());
    }
}
