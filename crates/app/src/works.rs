//! Travaux en arrière-plan, tels que l'écran les montre : textes, tuile et téléchargements.

use std::collections::BTreeMap;
use std::time::Duration;

use albertos_admin::Backend;
use albertos_core::reminder::{Kind, State};
use albertos_core::widget::{Step, Widget};
use albertos_core::work::{Nature, Outcome, Work};
use albertos_core::{Event, clock};
use albertos_i18n::tr;
use albertos_local::State as Moving;
use jiff::Timestamp;
use tokio::time::sleep;

use crate::control::Control;

/// Nom sous lequel la page de repos connaît la tuile.
pub(crate) const TILE: &str = "albertos.taches";
/// Lignes de la tuile.
const ROWS: usize = 6;
/// Écart entre deux regards sur un téléchargement.
const LOOK: Duration = Duration::from_millis(500);

/// Part faite, comme « 42 % » ; vide si elle n'est pas connue.
#[must_use]
pub fn percent(work: &Work) -> String {
    let part = work.part.map(|part| format!("{:.0} %", part * 100.0));
    part.unwrap_or_default()
}

/// Heure d'un moment en millisecondes depuis 1970, comme `18:05`.
fn hour(time: u64) -> String {
    let time = i64::try_from(time).unwrap_or(i64::MAX);
    let zone = clock::now().time_zone().clone();
    Timestamp::from_millisecond(time).map_or_else(
        |_| String::new(),
        |time| time.to_zoned_datetime(zone).strftime("%H:%M").to_string(),
    )
}

/// Qui le fait, depuis quand, et où il en est.
#[must_use]
pub fn about(work: &Work) -> String {
    let mut lines = vec![tr!(
        "{name}, depuis {time}",
        name = work.name,
        time = hour(work.since)
    )];
    if work.limit > 0 {
        let minutes = work.limit.div_ceil(60_000);
        lines[0].push_str(&tr!(", {minutes} min au plus", minutes));
    }
    let step = [percent(work), work.message.clone()];
    let step: Vec<String> = step.into_iter().filter(|text| !text.is_empty()).collect();
    if !step.is_empty() {
        lines.push(step.join(" · "));
    }
    lines.join("\n")
}

/// Qui l'a fait, quand il a fini, et ce qu'il en reste à dire.
#[must_use]
pub fn ending(work: &Work) -> String {
    let when = work.ended.map_or_else(String::new, super::forms::when);
    let first = format!("{}, {when}", work.name);
    if work.reason.is_empty() {
        first
    } else {
        format!("{first}\n{}", work.reason)
    }
}

/// Tuile des travaux en cours et de ce qui vient ; vide si la personne n'en veut pas.
#[must_use]
pub fn tile(control: &Control) -> Event {
    let mut items = Vec::new();
    if control.config().display.tasks {
        let running = control.alarms().works().shown().into_iter();
        let running = running.filter(|work| work.outcome.is_none());
        items.extend(running.map(|work| Step {
            time: tr!("En cours").to_owned(),
            detail: percent(&work),
            label: work.title,
        }));
        let next = control.alarms().shown().into_iter();
        let next = next.filter(|item| {
            item.state == State::Waiting && matches!(item.kind, Kind::Task | Kind::Reminder)
        });
        items.extend(next.map(|item| Step {
            time: super::forms::when(item.due),
            label: item.title,
            detail: String::new(),
        }));
        items.truncate(ROWS);
        if items.is_empty() {
            items.push(Step {
                time: String::new(),
                label: tr!("Rien de programmé").to_owned(),
                detail: String::new(),
            });
        }
    }
    let title = tr!("Tâches").to_owned();
    let widgets = if items.is_empty() {
        Vec::new()
    } else {
        vec![Widget::Timeline {
            id: "taches".to_owned(),
            title: title.clone(),
            items,
        }]
    };
    Event::Tile {
        module: TILE.to_owned(),
        source: title,
        widgets,
    }
}

/// Suit le téléchargement du modèle de voix `id`, avec les autres travaux.
pub(crate) async fn follow(control: Control, id: String) {
    let look = || {
        let all = control.library().list(&BTreeMap::new());
        all.into_iter().find(|entry| entry.id == id)
    };
    let Some(entry) = look() else { return };
    let running = control.alarms().works().begin(Work {
        nature: Nature::Download,
        name: "AlbertOS".to_owned(),
        title: tr!("Télécharger {name}", name = entry.name),
        ..Work::default()
    });
    let (outcome, reason) = loop {
        match look().map(|entry| entry.state) {
            Some(Moving::Downloading { progress }) => {
                if running.progress(Some(progress), "") {
                    control.library().stop(&id);
                    break (Outcome::Stopped, String::new());
                }
            }
            Some(Moving::Installed) => break (Outcome::Done, String::new()),
            Some(Moving::Failed { message }) => break (Outcome::Failed, message),
            // Arrêté depuis la page de la voix.
            Some(Moving::Absent) | None => break (Outcome::Stopped, String::new()),
        }
        sleep(LOOK).await;
    };
    running.finish(outcome, &reason, true);
}
