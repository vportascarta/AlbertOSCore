//! Échanges complets avec un faux modèle, un faux micro et un faux haut-parleur.

use std::sync::{Arc, Mutex};

use albertos_core::config::FollowUp;
use albertos_core::conversation::{Conversations, Origin, Status, StepKind};
use albertos_core::journal::Journal;
use albertos_core::provider::{
    Completion, LanguageModel, Message, OnText, SpeechToText, TextToSpeech, ToolCall, ToolSpec,
};
use albertos_core::tool::{Builtin, ToolProvider};
use albertos_core::voice::{Command, Microphone, Session, Speaker, Voice};
use albertos_core::{Assistant, Error, Event, Phase};
use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use wyoming::AudioFormat;

/// Rejoue des réponses et garde les conversations reçues.
#[derive(Clone, Default)]
struct Script {
    replies: Arc<Mutex<Vec<Completion>>>,
    seen: Arc<Mutex<Vec<Vec<Message>>>>,
}

impl Script {
    fn new(replies: impl IntoIterator<Item = Completion>) -> Self {
        let mut replies: Vec<_> = replies.into_iter().collect();
        replies.reverse();
        Self {
            replies: Arc::new(Mutex::new(replies)),
            seen: Arc::default(),
        }
    }
}

#[async_trait]
impl LanguageModel for Script {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        self.seen.lock().unwrap().push(messages.to_vec());
        let reply = self.replies.lock().unwrap().pop();
        let reply = reply.ok_or_else(|| Error::provider("panne"))?;
        on_text(&reply.text);
        Ok(reply)
    }
}

async fn ask(assistant: &Assistant, text: &str) -> Result<String, Error> {
    let trace = Conversations::default().begin(Origin::Text);
    let answer = assistant.ask(text, &trace, None).await;
    answer.map(|answer| answer.text)
}

fn say(text: &str) -> Completion {
    Completion {
        text: text.to_owned(),
        ..Completion::default()
    }
}

fn call(name: &str, arguments: serde_json::Value) -> Completion {
    Completion {
        text: String::new(),
        calls: vec![ToolCall {
            id: "appel".to_owned(),
            name: name.to_owned(),
            arguments,
        }],
        state: None,
    }
}

fn tools() -> Vec<Arc<dyn ToolProvider>> {
    vec![Arc::new(Builtin)]
}

#[tokio::test]
async fn un_outil_affiche_et_le_modele_conclut() {
    let script = Script::new([
        call(
            "show_card",
            json!({ "title": "Recette", "body": "Mélanger" }),
        ),
        call("inconnu", json!({})),
        say("Voilà."),
        say("De rien."),
    ]);
    let (events, mut received) = mpsc::unbounded_channel();
    let assistant = Assistant::new(script.clone(), tools(), events, &Journal::default());
    assert_eq!(ask(&assistant, "Une recette ?").await.unwrap(), "Voilà.");
    ask(&assistant, "Merci").await.unwrap();

    let seen = script.seen.lock().unwrap();
    assert!(matches!(&seen[1][3], Message::Tool { failed: false, .. }));
    assert!(matches!(&seen[2][5], Message::Tool { failed: true, .. }));
    // La deuxième demande porte tout le premier échange.
    assert_eq!(seen[3].len(), 8);
    let widgets = std::iter::from_fn(|| received.try_recv().ok())
        .filter(|event| matches!(event, Event::Widgets { .. }))
        .count();
    assert_eq!(widgets, 1);
}

#[tokio::test]
async fn le_repli_prend_le_relais() {
    let (events, _received) = mpsc::unbounded_channel();
    let assistant = Assistant::new(Script::default(), tools(), events, &Journal::default());
    assert!(ask(&assistant, "Bonjour").await.unwrap_err().is_provider());
    assistant.set_models(
        Arc::new(Script::default()),
        Some(Arc::new(Script::new([say("Bonjour")]))),
        "",
    );
    assert_eq!(ask(&assistant, "Bonjour").await.unwrap(), "Bonjour");
}

#[tokio::test]
async fn un_modele_qui_boucle_est_arrete() {
    let (events, _received) = mpsc::unbounded_channel();
    let loops = (0..50).map(|_| call("current_time", json!({})));
    let assistant = Assistant::new(Script::new(loops), tools(), events, &Journal::default());
    ask(&assistant, "Heure ?").await.unwrap_err();
}

struct Mic;

impl Microphone for Mic {
    /// Une seconde de voix, puis du silence sans fin.
    fn open(&self) -> Result<mpsc::Receiver<Vec<u8>>, Error> {
        let (sender, receiver) = mpsc::channel(4);
        tokio::spawn(async move {
            for index in 0_u32.. {
                let sample: i16 = if index < 20 { 8_000 } else { 0 };
                let chunk = std::iter::repeat_n(sample.to_le_bytes(), 800).flatten();
                if sender.send(chunk.collect()).await.is_err() {
                    return;
                }
            }
        });
        Ok(receiver)
    }
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<usize>>);

#[async_trait]
impl Speaker for Output {
    async fn play(&self, mut audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>) -> Result<(), Error> {
        while let Some((_, chunk)) = audio.recv().await {
            *self.0.lock().unwrap() += chunk.len();
        }
        Ok(())
    }
}

struct Speech;

#[async_trait]
impl SpeechToText for Speech {
    async fn transcribe(&self, mut audio: mpsc::Receiver<Vec<u8>>) -> Result<String, Error> {
        while audio.recv().await.is_some() {}
        Ok("Bonjour".to_owned())
    }
}

#[async_trait]
impl TextToSpeech for Speech {
    async fn synthesize(
        &self,
        _text: &str,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        // Dix secondes de son, livrées d'un coup.
        drop(audio.send((AudioFormat::MIC, vec![1; 320_000])).await);
        Ok(())
    }
}

type Bench = (
    mpsc::Sender<Command>,
    mpsc::UnboundedReceiver<Event>,
    Conversations,
);

fn session(output: &Output) -> Bench {
    let replies = [say("Salut"), say("Encore")];
    session_with(output, replies, FollowUp::Question)
}

fn session_with(
    output: &Output,
    replies: impl IntoIterator<Item = Completion>,
    follow_up: FollowUp,
) -> Bench {
    let journal = Journal::default();
    let (events, received) = mpsc::unbounded_channel();
    let model = Script::new(replies);
    let assistant = Assistant::new(model, tools(), events.clone(), &journal);
    let voice = Voice {
        stt: Some(Arc::new(Speech)),
        tts: Some(Arc::new(Speech)),
        wake: None,
        follow_up,
    };
    let session = Session::new(assistant, voice, Mic, output.clone(), events, &journal);
    let (commands, queue) = mpsc::channel(4);
    tokio::spawn(session.run(queue));
    (commands, received, journal.conversations().clone())
}

async fn until(events: &mut mpsc::UnboundedReceiver<Event>, phase: Phase) -> Vec<Phase> {
    let mut phases = Vec::new();
    while let Some(event) = events.recv().await {
        if let Event::Phase(seen) = event {
            if phases.last() != Some(&seen) {
                phases.push(seen);
            }
            if seen == phase {
                return phases;
            }
        }
    }
    panic!("session arrêtée après {phases:?}");
}

#[tokio::test(start_paused = true)]
async fn une_phrase_donne_une_reponse_parlee() {
    let output = Output::default();
    let (commands, mut events, conversations) = session(&output);
    commands.send(Command::Talk).await.unwrap();
    assert_eq!(
        until(&mut events, Phase::Idle).await,
        [
            Phase::Listening,
            Phase::Thinking,
            Phase::Speaking,
            Phase::Idle
        ]
    );
    assert_eq!(*output.0.lock().unwrap(), 320_000);

    let seen = conversations.get(1).unwrap();
    assert_eq!((seen.origin, seen.status), (Origin::Button, Status::Done));
    assert_eq!(
        (seen.request.as_str(), seen.reply.as_str()),
        ("Bonjour", "Salut")
    );
    let kinds: Vec<StepKind> = seen.steps.iter().map(|step| step.kind).collect();
    let expected = [
        StepKind::Listen,
        StepKind::Transcribe,
        StepKind::Model,
        StepKind::Speak,
    ];
    assert_eq!(kinds, expected);
    assert!(seen.steps.iter().all(|step| step.status == Status::Done));
    assert!(seen.steps[0].levels.len() > 20);
    assert_eq!(seen.steps[2].raw["messages"][1]["content"], "Bonjour");
    assert_eq!(conversations.sound(1).unwrap().len(), 320_044);
}

#[tokio::test(start_paused = true)]
async fn reprendre_la_parole_coupe_la_voix() {
    let output = Output::default();
    let (commands, mut events, conversations) = session(&output);
    commands
        .send(Command::Ask("Bonjour".to_owned()))
        .await
        .unwrap();
    until(&mut events, Phase::Speaking).await;
    commands.send(Command::Talk).await.unwrap();
    until(&mut events, Phase::Listening).await;
    assert!(*output.0.lock().unwrap() < 320_000);
    // Un second toucher termine la phrase sans attendre le silence.
    commands.send(Command::Talk).await.unwrap();
    until(&mut events, Phase::Speaking).await;
    commands.send(Command::Stop).await.unwrap();
    until(&mut events, Phase::Idle).await;
    // La voix coupée laisse une trace interrompue, avec la réponse déjà écrite.
    let cut = conversations.get(1).unwrap();
    assert_eq!(
        (cut.origin, cut.status),
        (Origin::Text, Status::Interrupted)
    );
    assert_eq!(cut.reply, "Salut");
    assert_eq!(cut.steps.last().unwrap().status, Status::Interrupted);
}

/// Compte les écoutes jusqu'à ce que la session se taise pour de bon.
async fn listens(replies: Vec<Completion>, follow_up: FollowUp, command: Command) -> usize {
    let (commands, mut events, _) = session_with(&Output::default(), replies, follow_up);
    commands.send(command).await.unwrap();
    let mut count = 0;
    // L'horloge du test saute les attentes : une minute de calme ne coûte rien.
    let quiet = std::time::Duration::from_secs(60);
    while let Ok(Some(event)) = tokio::time::timeout(quiet, events.recv()).await {
        count += usize::from(event == Event::Phase(Phase::Listening));
    }
    count
}

#[tokio::test(start_paused = true)]
async fn une_question_rouvre_le_micro() {
    let question = || vec![say("Pour quelle pièce ?"), say("C'est fait.")];
    let answers = |mode, command| listens(question(), mode, command);
    assert_eq!(answers(FollowUp::Question, Command::Talk).await, 2);
    assert_eq!(answers(FollowUp::Off, Command::Talk).await, 1);
    // Qui écrit ne veut pas forcément parler.
    let written = Command::Ask("Allume".to_owned());
    assert_eq!(answers(FollowUp::Question, written).await, 0);

    // Le modèle peut aussi attendre une suite sans poser de question.
    let dictation = vec![
        call("wait_for_person", json!({})),
        say("Je t'écoute."),
        say("C'est noté."),
    ];
    assert_eq!(
        listens(dictation, FollowUp::Question, Command::Talk).await,
        2
    );
    // Toujours : la troisième réponse manque, et l'échec arrête la conversation.
    let always = vec![say("Un."), say("Deux.")];
    assert_eq!(listens(always, FollowUp::Always, Command::Talk).await, 3);
}

/// Donne une phrase tout de suite, puis réfléchit longtemps avant la suivante.
struct Slow;

#[async_trait]
impl LanguageModel for Slow {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolSpec],
        on_text: &mut OnText<'_>,
    ) -> Result<Completion, Error> {
        on_text("Voici une première phrase. Et ");
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        on_text("la suite.");
        Ok(say("Voici une première phrase. Et la suite."))
    }
}

#[tokio::test(start_paused = true)]
async fn la_voix_commence_avant_la_fin_de_la_reponse() {
    let journal = Journal::default();
    let (events, mut received) = mpsc::unbounded_channel();
    let assistant = Assistant::new(Slow, tools(), events.clone(), &journal);
    let voice = Voice {
        tts: Some(Arc::new(Speech)),
        ..Voice::default()
    };
    let output = Output::default();
    let session = Session::new(assistant, voice, Mic, output.clone(), events, &journal);
    let (commands, queue) = mpsc::channel(4);
    tokio::spawn(session.run(queue));
    let start = tokio::time::Instant::now();
    commands
        .send(Command::Ask("Raconte".to_owned()))
        .await
        .unwrap();
    until(&mut received, Phase::Speaking).await;
    assert!(start.elapsed().as_secs() < 1, "{:?}", start.elapsed());
    until(&mut received, Phase::Idle).await;
    // Deux phrases de dix secondes, lues l'une après l'autre.
    assert_eq!(*output.0.lock().unwrap(), 640_000);
    let seen = journal.conversations().get(1).unwrap();
    let speech = seen.steps.last().unwrap();
    assert_eq!(speech.input, "Voici une première phrase. Et la suite.");
}
