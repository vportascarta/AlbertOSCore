//! Joue toutes les demandes sur l'appareil complet et vérifie ce qui en sort.

use albertos_core::reminder::{Action, Kind};
use albertos_core::voice::Command;
use albertos_core::widget::Widget;
use albertos_core::{Event, MicrophoneTest, Phase};
use anyhow::{Context, bail, ensure};

use crate::scenario::{BACKGROUND, CASES, Case, Expect, kind};
use crate::stage::Stage;

/// Vérifie tout et l'affiche ; échoue s'il manque quoi que ce soit.
pub async fn run(stage: &mut Stage) -> anyhow::Result<()> {
    let mut failures = 0;
    let mut report = |about: &str, what: &str, result: anyhow::Result<String>| {
        let (mark, detail) = match result {
            Ok(detail) => ("✓", detail),
            Err(error) => {
                failures += 1;
                ("✗", format!("{error:#}"))
            }
        };
        println!("{mark} {about:<24} {what:<42} {detail}");
    };
    for case in &CASES {
        // Rien ne se retient après un texte venu d'ailleurs : chaque demande est à part.
        stage.control.new_conversation();
        let events = stage.play(Command::Ask(case.ask.to_owned())).await;
        let result = events.and_then(|events| judge(case, &events));
        report(case.about, case.ask, result);
        if case.waits() {
            // Rien d'autre ne se dit tant que la personne n'a pas choisi.
            let chosen = button_named(stage, "cancel").await;
            report("choix", "Annuler", chosen);
        }
    }
    report("voix", "Bouton Parler, faux micro", voice(stage).await);
    report("bouton simple", "Salon : allumer", button(stage).await);
    report("curseur", "Volume à 70 %", slider(stage).await);
    report(
        "accord",
        "Déverrouiller, puis confirmer",
        confirm(stage, "confirm").await,
    );
    report(
        "reverrouillage",
        "Porte : déverrouillée",
        button_named(stage, "lock").await,
    );
    report(
        "refus",
        "Déverrouiller, puis annuler",
        confirm(stage, "cancel").await,
    );
    report(
        "bouton en échec",
        "Lancer l’aspirateur",
        broken(stage).await,
    );
    report(
        "arrière-plan",
        "Tâche lancée, sans conversation",
        background(stage).await,
    );
    report(
        "canaux d'un module",
        "Affiché, silencieux, analysé, ignoré",
        channels(stage).await,
    );
    report("essai du micro", "Écoute puis rejoue", sound(stage).await);
    ensure!(failures == 0, "{failures} vérification(s) en échec");
    println!(
        "Tout est bon : {} demandes, 7 gestes, 1 tâche.",
        CASES.len()
    );
    Ok(())
}

fn judge(case: &Case, events: &[Event]) -> anyhow::Result<String> {
    let widgets: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            Event::Widgets { widgets, .. } => Some(widgets),
            _ => None,
        })
        .flatten()
        .map(kind)
        .collect();
    let failed = events
        .iter()
        .any(|event| matches!(event, Event::ToolEnded { failed: true }));
    let started = events
        .iter()
        .filter(|event| **event == Event::ToolStarted)
        .count();
    let reply = events.iter().rev().find_map(|event| match event {
        Event::Reply(text) => Some(text.as_str()),
        _ => None,
    });
    ensure!(
        events
            .iter()
            .any(|event| matches!(event, Event::Request { text, .. } if text == case.ask)),
        "la demande n'est pas montrée"
    );
    if case.expect == Expect::Failure {
        ensure!(
            events
                .iter()
                .any(|event| matches!(event, Event::Failure(_)))
                && events.last() == Some(&Event::Phase(Phase::Error)),
            "la panne n'est pas montrée"
        );
        return Ok("message d'erreur".to_owned());
    }
    ensure!(reply == Some(case.reply), "réponse : {reply:?}");
    ensure!(started == case.tools.len(), "{started} outil(s) appelé(s)");
    let parts = events
        .iter()
        .filter(|event| matches!(event, Event::ReplyPart(_)))
        .count();
    ensure!(
        parts > 1 || case.waits(),
        "la réponse n'arrive pas au fil de l'eau"
    );
    match case.expect {
        Expect::Widgets(expected) => {
            ensure!(widgets == expected, "widgets : {widgets:?}");
            ensure!(!failed, "l'outil a échoué");
            Ok(if widgets.is_empty() {
                "réponse seule".to_owned()
            } else {
                widgets.join(", ")
            })
        }
        Expect::ToolFailure => {
            ensure!(failed && widgets.is_empty(), "l'échec n'est pas signalé");
            Ok("échec expliqué".to_owned())
        }
        Expect::Failure => bail!("déjà traité"),
    }
}

async fn voice(stage: &mut Stage) -> anyhow::Result<String> {
    let events = stage.play(Command::Talk).await?;
    let mut phases: Vec<Phase> = events
        .iter()
        .filter_map(|event| match event {
            Event::Phase(phase) => Some(*phase),
            _ => None,
        })
        .collect();
    // Transcrire puis répondre comptent chacun pour une réflexion.
    phases.dedup();
    let expected = [
        Phase::Listening,
        Phase::Thinking,
        Phase::Speaking,
        Phase::Idle,
    ];
    ensure!(phases == expected, "étapes : {phases:?}");
    let heard = events
        .iter()
        .any(|event| matches!(event, Event::Level(level) if *level > 0.1));
    ensure!(heard, "aucun volume");
    Ok("écoute, réflexion, réponse lue".to_owned())
}

async fn button(stage: &mut Stage) -> anyhow::Result<String> {
    button_named(stage, "lamp").await
}

/// Lève le doigt d'un curseur, puis retrouve la valeur dans la carte.
async fn slider(stage: &mut Stage) -> anyhow::Result<String> {
    stage
        .press("volume=70", |event| *event == Event::Acted)
        .await?;
    let events = stage
        .play(Command::Ask("Mets de l’ambiance.".to_owned()))
        .await?;
    let kept = events.iter().any(|event| {
        matches!(event, Event::Widgets { widgets, .. } if widgets.iter().any(|widget| {
            matches!(widget, Widget::Controls { groups, .. }
                if groups.iter().flat_map(|group| &group.sliders).any(|slider| slider.id == "volume" && slider.value.to_bits() == 70_f64.to_bits()))
        }))
    });
    ensure!(kept, "le volume n'a pas changé");
    Ok("valeur gardée".to_owned())
}

async fn button_named(stage: &mut Stage, id: &str) -> anyhow::Result<String> {
    let changed = |event: &Event| matches!(event, Event::Tile { .. });
    let events = stage.press(id, changed).await?;
    ensure!(
        events.contains(&Event::Acted),
        "le geste n'est pas confirmé"
    );
    Ok("tuile à jour".to_owned())
}

async fn confirm(stage: &mut Stage, answer: &str) -> anyhow::Result<String> {
    // Un accord resté en attente expire dès le premier geste.
    button_named(stage, "lock").await?;
    button_named(stage, answer).await?;
    Ok("tuile à jour".to_owned())
}

async fn background(stage: &mut Stage) -> anyhow::Result<String> {
    let reminders = stage.control.alarms().clone();
    let all = reminders.list();
    ensure!(
        all.len() == 3,
        "minuteur, rappel et tâche attendus : {all:?}"
    );
    let task = all.iter().find(|item| item.kind == Kind::Task);
    let task = task.context("tâche non programmée")?;
    reminders.act(task.id, Action::RunNow)?;
    let events = stage.wait(|event| matches!(event, Event::Rang(_))).await?;
    ensure!(
        !events.iter().any(|event| matches!(
            event,
            Event::Request { .. } | Event::Reply(_) | Event::Widgets { .. } | Event::Phase(_)
        )),
        "la tâche s'est montrée dans la conversation"
    );
    let Some(Event::Rang(notice)) = events.last() else {
        bail!("aucune notification");
    };
    ensure!(
        notice.body == BACKGROUND[0].reply,
        "notification : {}",
        notice.body
    );
    Ok("une notification, rien d'autre".to_owned())
}

async fn channels(stage: &mut Stage) -> anyhow::Result<String> {
    let reminders = stage.control.alarms().clone();
    let events = stage
        .press("meeting", |event| matches!(event, Event::Rang(_)))
        .await?;
    ensure!(
        matches!(events.last(), Some(Event::Rang(notice)) if notice.title.contains("Dentiste"))
    );
    // L'analyse remplace le texte du courriel par ce qu'il demande vraiment.
    let events = stage
        .press("mail", |event| matches!(event, Event::Rang(_)))
        .await?;
    let expected = BACKGROUND[1].reply;
    ensure!(
        matches!(events.last(), Some(Event::Rang(notice)) if notice.body == expected),
        "courriel mal analysé : {:?}",
        events.last()
    );
    stage
        .press("filter", |event| *event == Event::Acted)
        .await?;
    let before = reminders.list().len();
    stage.press("spam", |event| *event == Event::Acted).await?;
    // Le même rendez-vous, renvoyé par le module, ne revient pas.
    stage
        .press("meeting", |event| *event == Event::Acted)
        .await?;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let list = reminders.list();
    ensure!(list.len() == before, "publicité ou doublon affiché");
    let silent = list.iter().filter(|item| item.quiet).count();
    ensure!(silent == 1, "{silent} notification(s) silencieuse(s)");
    Ok("trois notifications, une publicité écartée".to_owned())
}

async fn sound(stage: &mut Stage) -> anyhow::Result<String> {
    stage.send(Command::TestMicrophone).await?;
    let over = |event: &Event| {
        matches!(
            event,
            Event::Microphone(
                MicrophoneTest::Done | MicrophoneTest::Silent | MicrophoneTest::Failed(_)
            )
        )
    };
    let events = stage.wait(over).await?;
    ensure!(
        events.last() == Some(&Event::Microphone(MicrophoneTest::Done)),
        "essai du micro : {:?}",
        events.last()
    );
    Ok("voix entendue et rejouée".to_owned())
}

async fn broken(stage: &mut Stage) -> anyhow::Result<String> {
    stage
        .press("vacuum", |event| matches!(event, Event::Failure(_)))
        .await?;
    Ok("message d'erreur".to_owned())
}
