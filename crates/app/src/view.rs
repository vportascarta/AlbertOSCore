//! Traduit les événements du core en propriétés de l'interface.
//!
//! [`View`] garde l'état affiché. Il vit sur le fil principal, avec Slint.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::rc::Rc;

use albertos_core::widget::{ChartKind, Tone as CoreTone, Widget};
use albertos_core::{Event, Phase as CorePhase};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use slint::{ComponentHandle, Image, ModelRc, SharedPixelBuffer, SharedString, VecModel};

use albertos_ui::{Card, CardAction, CardKind, MainWindow, Phase, State, Step, Theme, Tone};

/// Étiquettes lisibles sous un graphique d'une colonne étroite.
const MAX_LABELS: usize = 7;
/// Côté maximal d'une image : borne la mémoire, une image plus grande est refusée.
const MAX_IMAGE_SIDE: u32 = 4_096;

/// État affiché par une fenêtre.
#[derive(Debug)]
pub struct View {
    columns: usize,
    reply: String,
    results: Vec<Card>,
    tiles: BTreeMap<String, Vec<Card>>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            columns: 1,
            reply: String::new(),
            results: Vec::new(),
            tiles: BTreeMap::new(),
        }
    }
}

impl View {
    /// Répercute un événement du core sur `window`.
    pub fn apply(&mut self, window: &MainWindow, event: Event) {
        let state = window.global::<State>();
        match event {
            Event::Phase(phase) => {
                state.set_phase(convert_phase(phase));
                if phase != CorePhase::Listening && phase != CorePhase::Speaking {
                    state.set_level(0.0);
                }
            }
            Event::Level(level) => state.set_level(level),
            Event::Request(text) => {
                state.set_request(text.into());
                state.set_failure(SharedString::default());
                self.results.clear();
                self.refresh(window);
            }
            Event::ReplyPart(part) => {
                self.reply.push_str(&part);
                state.set_reply(self.reply.as_str().into());
            }
            Event::Reply(text) => {
                self.reply = text;
                state.set_reply(self.reply.as_str().into());
            }
            Event::Widgets { source, widgets } => {
                // Une même source remplace sa réponse : le modèle cherche parfois deux fois.
                self.results.retain(|card| card.source != source.as_str());
                self.results.extend(cards(&source, widgets));
                self.refresh(window);
            }
            Event::Tile { source, widgets } => {
                if widgets.is_empty() {
                    self.tiles.remove(&source);
                } else {
                    let cards = cards(&source, widgets);
                    self.tiles.insert(source, cards);
                }
                self.refresh(window);
            }
            Event::Failure(message) => state.set_failure(message.into()),
            Event::Settings {
                online,
                voice,
                reduce_motion,
            } => {
                state.set_online(online);
                state.set_voice(voice);
                window.global::<Theme>().set_reduce_motion(reduce_motion);
            }
        }
    }

    /// Change le nombre de colonnes de cartes.
    pub fn set_columns(&mut self, window: &MainWindow, columns: usize) {
        self.columns = columns.max(1);
        self.refresh(window);
    }

    /// Retire les cartes de la dernière réponse.
    pub fn dismiss(&mut self, window: &MainWindow) {
        self.results.clear();
        self.refresh(window);
    }

    fn refresh(&self, window: &MainWindow) {
        let mut columns = vec![Vec::new(); self.columns];
        // Réponse d'abord, puis tuiles : l'ordre de lecture va de gauche à droite.
        // Une source qui vient de répondre n'a pas besoin de sa tuile en double.
        let answered = |source: &str| {
            self.results
                .iter()
                .any(|card| card.source.as_str() == source)
        };
        let tiles = self
            .tiles
            .iter()
            .filter(|(source, _)| !answered(source))
            .flat_map(|(_, cards)| cards);
        let cards = self.results.iter().chain(tiles);
        for (index, card) in cards.enumerate() {
            columns[index % self.columns].push(card.clone());
        }
        // Des colonnes toutes vides laissent place au message d'accueil.
        if columns[0].is_empty() {
            columns.clear();
        }
        let state = window.global::<State>();
        state.set_columns(model(columns.into_iter().map(model)));
        state.set_has_results(!self.results.is_empty());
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
        CoreTone::Good => Tone::Good,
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
        } => chart(title, &unit, kind, &labels, &values),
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

fn chart(title: String, unit: &str, kind: ChartKind, labels: &[String], values: &[f32]) -> Card {
    let low = values.iter().copied().fold(f32::INFINITY, f32::min);
    let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // Des barres partent de zéro, sinon leur hauteur trompe ; une courbe montre l'écart.
    let (floor, ceiling) = match kind {
        ChartKind::Bar => (low.min(0.0), high.max(0.0)),
        ChartKind::Line => (low, high),
    };
    let range = if ceiling > floor {
        ceiling - floor
    } else {
        1.0
    };
    let bars: Vec<f32> = values.iter().map(|value| (value - floor) / range).collect();
    let number = |value: f32| {
        let text = if value.is_finite() {
            // Zéro ou une décimale, avec la virgule et le signe moins français.
            let rounded = (value * 10.0).round() / 10.0;
            format!("{rounded}").replace('.', ",").replace('-', "−")
        } else {
            "–".to_owned()
        };
        format!("{text} {unit}").trim_end().into()
    };
    Card {
        kind: match kind {
            ChartKind::Line => CardKind::Line,
            ChartKind::Bar => CardKind::Bar,
        },
        title: title.into(),
        line: line(&bars).into(),
        bars: model(bars),
        labels: texts(thin(labels, kind)),
        low: number(low),
        high: number(high),
        ..Card::default()
    }
}

/// Tracé SVG dans une boîte de 100 × 40, avec une marge pour l'épaisseur du trait.
fn line(points: &[f32]) -> String {
    let mut path = String::new();
    let mut x = 0.0_f32;
    let steps = points.iter().skip(1).fold(0.0_f32, |count, _| count + 1.0);
    for (index, point) in points.iter().enumerate() {
        let command = if index == 0 { 'M' } else { 'L' };
        write!(path, "{command}{:.2} {:.2} ", 1.0 + x, 38.0 - point * 36.0)
            .expect("écrire dans une chaîne n'échoue pas");
        x += 98.0 / steps.max(1.0);
    }
    path
}

/// Garde les étiquettes qui tiennent sous le graphique, réparties également.
fn thin(labels: &[String], kind: ChartKind) -> Vec<String> {
    if labels.len() <= MAX_LABELS {
        return labels.to_vec();
    }
    match kind {
        // Chaque barre garde sa place : les étiquettes retirées laissent un vide.
        ChartKind::Bar if labels.len() <= 12 => {
            let every = labels.len().div_ceil(MAX_LABELS);
            labels
                .iter()
                .enumerate()
                .map(|(index, label)| {
                    if index % every == 0 {
                        label.clone()
                    } else {
                        String::new()
                    }
                })
                .collect()
        }
        _ => {
            let last = labels.len() - 1;
            [0, last / 2, last]
                .map(|index| labels[index].clone())
                .to_vec()
        }
    }
}

#[cfg(test)]
mod tests {
    use slint::Model;

    use super::*;

    #[test]
    fn graphique_plat_ou_vide() {
        for values in [&[][..], &[3.0], &[2.0, 2.0]] {
            let labels = vec!["x".to_owned(); values.len()];
            for kind in [ChartKind::Line, ChartKind::Bar] {
                let card = chart(String::new(), "°C", kind, &labels, values);
                assert!(card.bars.iter().all(|bar| (0.0..=1.0).contains(&bar)));
                assert!(!card.line.contains("NaN"), "{}", card.line);
            }
        }
    }

    #[test]
    fn barres_negatives_depuis_zero() {
        let labels = ["a".to_owned(), "b".to_owned()];
        let card = chart(String::new(), "", ChartKind::Bar, &labels, &[5.0, 10.0]);
        assert_eq!(card.bars.iter().collect::<Vec<_>>(), [0.5, 1.0]);
    }

    #[test]
    fn image_illisible_devient_un_texte() {
        let wrong = Widget::Image {
            title: String::new(),
            alt: "Entrée".to_owned(),
            data: "AAAA".to_owned(),
        };
        assert_eq!(card(wrong).kind, CardKind::Text);
    }
}
