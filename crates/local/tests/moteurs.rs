//! Parle, se comprend et survit à une panne, avec les vrais moteurs. Ignoré par défaut :
//!
//! ```sh
//! ALBERTOS_ENGINES=engines/target/release/albertos-engines ALBERTOS_MODELES=dossier \
//!     cargo test -p albertos-local -- --ignored --nocapture
//! ```
//!
//! Le dossier est celui d'`engines/tests/moteurs.rs`.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use albertos_core::config::Local;
use albertos_core::provider::{SpeechToText, TextToSpeech, WakeWord};
use albertos_link::Models;
use albertos_local::{Change, Engines, Library};
use tokio::sync::mpsc;
use wyoming::AudioFormat;

/// Dit `text` et rend le son ramené à 16 kHz.
async fn speak(engines: &Engines, text: &str) -> Vec<u8> {
    let (sender, mut audio) = mpsc::channel::<(AudioFormat, Vec<u8>)>(8);
    let voice = engines.speech("siwis");
    let collect = async {
        let mut sound = Vec::new();
        while let Some((format, chunk)) = audio.recv().await {
            assert_eq!(format.rate, 22_050);
            sound.extend(chunk);
        }
        sound
    };
    let (result, sound) = tokio::join!(voice.synthesize(text, sender), collect);
    result.unwrap();
    let samples = sound.as_chunks::<2>().0;
    let count = samples.len() * 16_000 / 22_050;
    (0..count)
        .flat_map(|index| samples[index * 22_050 / 16_000])
        .collect()
}

fn microphone(sound: Vec<u8>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, audio) = mpsc::channel(8);
    tokio::spawn(async move {
        for chunk in sound.chunks(1_600) {
            if sender.send(chunk.to_vec()).await.is_err() {
                return;
            }
        }
    });
    audio
}

#[tokio::test]
#[ignore = "demande les vrais modèles"]
async fn parle_et_survit_a_une_panne() {
    let folder = PathBuf::from(std::env::var_os("ALBERTOS_MODELES").expect("ALBERTOS_MODELES"));
    let engines = Engines::new();
    tokio::spawn(engines.clone().run());
    // Rien de choisi : rien ne tourne, et la demande échoue vite.
    let hear = engines.speech("fluid");
    hear.transcribe(microphone(Vec::new())).await.unwrap_err();
    engines.choose(Models {
        speech: Some(folder.join("speech")),
        voices: [("siwis".to_owned(), folder.join("voice"))].into(),
        wake: Some(folder.join("wake")),
        words: [(
            "hey_jarvis".to_owned(),
            folder.join("wake/hey_jarvis_v0.1.onnx"),
        )]
        .into(),
    });
    // Gardés en mémoire : une fois prêts, tout va vite.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for _ in 0..2 {
        let start = Instant::now();
        let sound = speak(&engines, "Quel temps fait-il demain à Québec ?").await;
        let spoken = start.elapsed();
        // L'écoute du mot de réveil et une voix abandonnée ne gênent pas.
        let (sender, audio) = mpsc::channel(8);
        let wake = engines.wake();
        let listening = tokio::spawn(async move { wake.detect(audio).await });
        sender.send(sound.clone()).await.unwrap();
        let (nobody, unheard) = mpsc::channel(1);
        drop(unheard);
        engines
            .speech("siwis")
            .synthesize("Un, deux, trois.", nobody)
            .await
            .unwrap();
        let start = Instant::now();
        let text = hear.transcribe(microphone(sound)).await.unwrap();
        println!(
            "dit en {spoken:?}, compris en {:?} : {text}",
            start.elapsed()
        );
        assert!(text.contains("demain à Québec"), "{text}");
        drop(sender);
        assert!(!listening.await.unwrap().unwrap());
        // Le programme tombe : il revient seul, avec ses modèles.
        let parent = std::process::id().to_string();
        let killed = Command::new("pkill")
            .args(["-9", "-P", &parent, "albertos-engine"])
            .status();
        assert!(killed.unwrap().success());
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    engines.choose(Models::default());
    tokio::time::sleep(Duration::from_millis(500)).await;
    hear.transcribe(microphone(Vec::new())).await.unwrap_err();
}

/// Télécharge pour vrai une voix et un mot de réveil, puis s'en sert ; 70 Mo.
#[tokio::test]
#[ignore = "demande Internet"]
async fn telecharge_et_parle() {
    let folder = tempfile::tempdir().unwrap();
    let library = Library::new(folder.path().join("voice"));
    let (sender, mut changes) = mpsc::unbounded_channel();
    library.on_change(move |change| drop(sender.send(change.clone())));
    let chosen = Local {
        voice: "fr_FR-siwis-medium".to_owned(),
        word: "hey_jarvis".to_owned(),
        ..Local::default()
    };
    for id in [&chosen.voice, &chosen.word] {
        library.install(id).unwrap();
    }
    for _ in 0..2 {
        let change = changes.recv().await.unwrap();
        assert!(matches!(change, Change::Ready { .. }), "{change:?}");
    }
    let models = library.models(&chosen);
    assert_eq!((models.voices.len(), models.words.len()), (1, 1));
    let engines = Engines::new();
    tokio::spawn(engines.clone().run());
    engines.choose(models);
    let voice = engines.speech(&chosen.voice);
    let (sender, mut audio) = mpsc::channel(256);
    voice.synthesize("Bonjour.", sender).await.unwrap();
    assert!(audio.recv().await.is_some());
    assert!(
        !engines
            .wake()
            .detect(microphone(vec![0; 64_000]))
            .await
            .unwrap()
    );
}
