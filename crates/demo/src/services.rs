//! Faux modèle et fausse voix, derrière la même API que les vrais.
//!
//! L'application les joint par HTTP comme Ollama ou `OpenAI` : tout son code sert,
//! seule l'intelligence est écrite d'avance.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Multipart, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::sleep;
use wyoming::AudioFormat;

use crate::scenario::{self, CASES, Expect};

/// Fréquence des paroles de l'API `OpenAI`.
const RATE: u32 = 24_000;
/// Mots par seconde d'une voix posée.
const CALM: f32 = 2.8;

/// Vitesse des faux services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Comme un modèle local et une vraie voix.
    Natural,
    /// Le plus vite possible, pour vérifier.
    Hurried,
}

impl Pace {
    /// Pause entre deux mots écrits.
    const fn word(self) -> Duration {
        Duration::from_millis(match self {
            Self::Natural => 35,
            Self::Hurried => 1,
        })
    }

    /// Mots dits par seconde.
    const fn voice(self) -> f32 {
        match self {
            Self::Natural => CALM,
            Self::Hurried => 60.0,
        }
    }
}

/// Sert les faux services sur `listener`.
pub async fn serve(listener: TcpListener, pace: Pace) -> std::io::Result<()> {
    let app = Router::new()
        .route("/v1/chat/completions", post(chat))
        .route("/v1/audio/transcriptions", post(transcribe))
        .route("/v1/audio/speech", post(speak))
        .with_state(pace);
    axum::serve(listener, app).await
}

async fn chat(State(pace): State<Pace>, Json(request): Json<Value>) -> Response {
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap_or_default();
    let ask = messages
        .get(last_user)
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default();
    let done = messages
        .iter()
        .skip(last_user)
        .filter(|message| message["role"] == "tool")
        .count();
    let case = scenario::find(ask);
    if case.is_some_and(|case| case.expect == Expect::Failure) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let parts = match case.and_then(|case| case.tools.get(done)) {
        Some((name, arguments)) => vec![json!({ "tool_calls": [{
            "index": 0, "id": format!("demo-{done}"), "type": "function",
            "function": { "name": name, "arguments": arguments },
        }] })],
        None => case
            .map_or(scenario::UNKNOWN, |case| case.reply)
            .split_inclusive(' ')
            .map(|word| json!({ "content": word }))
            .collect(),
    };
    let lines = parts
        .into_iter()
        .map(|delta| json!({ "choices": [{ "delta": delta }] }).to_string())
        .chain([
            json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 1_850, "completion_tokens": 42, "total_tokens": 1_892 } })
            .to_string(),
            "[DONE]".to_owned(),
        ])
        .collect::<Vec<_>>();
    let events = stream::unfold(lines.into_iter(), move |mut lines| async move {
        let line = lines.next()?;
        sleep(pace.word()).await;
        Some((Ok::<_, std::io::Error>(format!("data: {line}\n\n")), lines))
    });
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(events),
    )
        .into_response()
}

/// Rend la prochaine demande du scénario, quoi qu'on ait dit.
async fn transcribe(mut form: Multipart) -> Response {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // Lire l'envoi en entier : fermer avant ferait échouer le client.
    while let Ok(Some(field)) = form.next_field().await {
        drop(field.bytes().await);
    }
    let shown = CASES
        .iter()
        .filter(|case| case.expect != Expect::Failure)
        .collect::<Vec<_>>();
    let next = NEXT.fetch_add(1, Ordering::Relaxed) % shown.len();
    Json(json!({ "text": shown[next].ask })).into_response()
}

async fn speak(State(pace): State<Pace>, Json(request): Json<Value>) -> Response {
    let words = request["input"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .count();
    (
        [(header::CONTENT_TYPE, "audio/pcm")],
        murmur(words, pace.voice(), RATE, 0.12),
    )
        .into_response()
}

/// Murmure rythmé comme une phrase de `words` mots, en PCM 16 bits.
fn murmur(words: usize, pace: f32, rate: u32, volume: f32) -> Vec<u8> {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "quelques secondes de son au plus"
    )]
    let (length, rate) = ((words as f32 / pace * rate as f32) as u32, rate as f32);
    (0..length)
        .flat_map(|index| {
            #[expect(clippy::cast_precision_loss, reason = "moins de 2^24 échantillons")]
            let time = index as f32 / rate;
            let wave = (time * 150.0 * std::f32::consts::TAU).sin()
                + 0.4 * (time * 300.0 * std::f32::consts::TAU).sin();
            #[expect(clippy::cast_possible_truncation, reason = "borné par le volume")]
            let sample = (wave * loudness(time) * volume * 20_000.0) as i16;
            sample.to_le_bytes()
        })
        .collect()
}

/// Volume d'une voix qui parle, entre 0 et 1 : des syllabes dans des phrases.
pub fn loudness(time: f32) -> f32 {
    let syllable = (time * std::f32::consts::TAU * 4.1 + (time * 2.3).sin() * 0.9)
        .sin()
        .max(0.0);
    let phrase = 0.7 + 0.3 * (time * std::f32::consts::TAU * 0.37).sin();
    (syllable.powf(0.8) * phrase).clamp(0.0, 1.0)
}

/// Faux micro : une phrase, puis du silence, au rythme d'un vrai.
pub async fn microphone(mut output: impl std::io::Write) -> std::io::Result<()> {
    let spoken = murmur(5, CALM, AudioFormat::MIC.rate, 1.0);
    let block = usize::try_from(AudioFormat::MIC.rate / 10).unwrap_or(1_600);
    // Trente secondes suffisent : l'application ferme le micro bien avant.
    for turn in 0..300 {
        let mut chunk = vec![0; block];
        let voice = spoken.chunks(block).nth(turn).unwrap_or_default();
        chunk[..voice.len()].copy_from_slice(voice);
        output.write_all(&chunk)?;
        output.flush()?;
        sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}
