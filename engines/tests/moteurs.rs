//! Essai des vrais modèles, par le canal qu'utilise AlbertOS. Ignoré par défaut :
//!
//! ```sh
//! ALBERTOS_MODELES=dossier cargo test --release -- --ignored
//! ```
//!
//! Le dossier contient `speech/`, `voice/`, `wake/` et `wake/hey_jarvis_v0.1.onnx`.

use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use albertos_link::{Ask, Message, Models, Reply, read};

struct Engines(Child, UnixStream);

impl Drop for Engines {
    fn drop(&mut self) {
        // Le programme doit s'arrêter de lui-même quand AlbertOS disparaît.
        self.1.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(self.0.wait().unwrap().success());
    }
}

impl Engines {
    fn start(models: Models) -> Self {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_albertos-engines"))
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .spawn()
            .unwrap();
        let mut engines = Self(child, ours);
        engines.ask(0, Ask::Open(models), Vec::new());
        engines
    }

    fn ask(&mut self, job: u64, body: Ask, sound: Vec<u8>) {
        Message { job, body, sound }.write(&mut self.1).unwrap();
        self.1.flush().unwrap();
    }

    fn reply(&mut self) -> Message<Reply> {
        read(&mut self.1)
            .unwrap()
            .expect("le programme s'est arrêté")
    }

    /// Dit `text` et rend le son ramené à 16 kHz.
    fn speak(&mut self, text: &str) -> Vec<u8> {
        let (text, voice) = (text.to_owned(), "siwis".to_owned());
        self.ask(1, Ask::Speak { text, voice }, Vec::new());
        let mut sound = Vec::new();
        loop {
            let message = self.reply();
            match message.body {
                Reply::Sound { rate } => {
                    assert_eq!(rate, 22_050);
                    sound.extend(message.sound);
                }
                Reply::Done => break,
                other => panic!("{other:?}"),
            }
        }
        let samples: Vec<i16> = sound
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        let count = samples.len() * 16_000 / 22_050;
        let slow = (0..count).map(|index| samples[index * 22_050 / 16_000]);
        slow.flat_map(i16::to_le_bytes).collect()
    }

    fn hear(&mut self, job: u64, ask: Ask, sound: &[u8]) -> Reply {
        self.ask(job, ask, Vec::new());
        for chunk in sound.chunks(1_600) {
            self.ask(job, Ask::Sound, chunk.to_vec());
        }
        self.ask(job, Ask::End, Vec::new());
        let message = self.reply();
        assert_eq!(message.job, job);
        message.body
    }
}

#[test]
#[ignore = "demande les vrais modèles"]
fn parle_puis_se_comprend() {
    let folder = PathBuf::from(std::env::var_os("ALBERTOS_MODELES").expect("ALBERTOS_MODELES"));
    let mut engines = Engines::start(Models {
        speech: Some(folder.join("speech")),
        voices: [("siwis".to_owned(), folder.join("voice"))].into(),
        wake: Some(folder.join("wake")),
        words: [(
            "hey_jarvis".to_owned(),
            folder.join("wake/hey_jarvis_v0.1.onnx"),
        )]
        .into(),
    });
    for (text, expected) in [
        ("Allume la lumière du salon.", "lumière du salon"),
        ("Quel temps fait-il demain à Québec ?", "demain à Québec"),
        (
            "Bonjour. La température est de dix-huit degrés, ce matin.",
            "ce matin",
        ),
    ] {
        let start = Instant::now();
        let sound = engines.speak(text);
        let spoken = start.elapsed();
        let start = Instant::now();
        let Reply::Text { text } = engines.hear(2, Ask::Transcribe, &sound) else {
            panic!("aucun texte");
        };
        println!(
            "dit en {spoken:?}, compris en {:?} : {text}",
            start.elapsed()
        );
        assert!(text.contains(expected), "{text}");
    }
    // Une parole ordinaire ne réveille pas.
    let sound = engines.speak("Bonjour, comment ça va ce matin ?");
    let words = Vec::new();
    let quiet = engines.hear(3, Ask::Listen { words }, &sound);
    assert_eq!(quiet, Reply::Done);
    // Une voix ou un mot absent se dit, sans arrêter le programme.
    let (text, voice) = ("Bonjour".to_owned(), "absente".to_owned());
    engines.ask(4, Ask::Speak { text, voice }, Vec::new());
    assert!(matches!(engines.reply().body, Reply::Failed { .. }));
    let words = vec!["autre".to_owned()];
    let wrong = engines.hear(5, Ask::Listen { words }, &[]);
    assert!(matches!(wrong, Reply::Failed { .. }));
    if let Some(jarvis) = std::env::var_os("ALBERTOS_REVEIL") {
        let sound = std::fs::read(jarvis).unwrap();
        let mut long = vec![0; 32_000];
        long.extend(&sound[44..]);
        long.extend(vec![0; 32_000]);
        let words = Vec::new();
        let heard = engines.hear(6, Ask::Listen { words }, &long);
        let word = "hey_jarvis".to_owned();
        assert_eq!(heard, Reply::Heard { word });
    }
}
