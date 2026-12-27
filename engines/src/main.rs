//! Moteurs vocaux de l'appareil, tous sur ONNX Runtime et le processeur.
//!
//! AlbertOS lance ce programme et lui parle par la socket reçue comme entrée standard
//! ([`albertos_link`]). Il est à part parce qu'il prend beaucoup de mémoire et repose sur
//! du C++ : s'il tombe, l'écran continue. Il s'arrête quand AlbertOS s'arrête.

mod phonemes;
mod speech;
mod voice;
mod wake;

use std::collections::HashMap;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use albertos_link::{Ask, Message, Models, Reply, read};

use crate::speech::Transcriber;
use crate::voice::Voices;
use crate::wake::Words;

/// Résultat d'un travail ; l'erreur est un détail pour le journal.
type Outcome<T> = Result<T, String>;

/// Un moteur chargé au premier besoin, puis gardé.
struct Lazy<T>(Mutex<Option<Arc<T>>>);

impl<T> Lazy<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn get(&self, load: impl FnOnce() -> Outcome<T>) -> Outcome<Arc<T>> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = &*slot {
            return Ok(Arc::clone(engine));
        }
        let engine = Arc::new(load()?);
        *slot = Some(Arc::clone(&engine));
        Ok(engine)
    }
}

struct Engines {
    models: Models,
    speech: Lazy<Transcriber>,
    voices: Voices,
    words: Lazy<Words>,
}

impl Engines {
    fn speech(&self) -> Outcome<Arc<Transcriber>> {
        let folder = self.models.speech.as_deref();
        self.speech
            .get(|| Transcriber::load(folder.ok_or("aucun modèle de transcription")?))
    }

    fn words(&self) -> Outcome<Arc<Words>> {
        self.words.get(|| {
            let folder = self.models.wake.as_deref();
            Words::load(
                folder.ok_or("aucun modèle de mot de réveil")?,
                &self.models.words,
            )
        })
    }
}

/// Bout d'écriture partagé entre les travaux.
#[derive(Clone)]
struct Outlet(Arc<Mutex<UnixStream>>);

impl Outlet {
    /// Envoie une réponse ; faux si AlbertOS n'est plus là.
    fn send(&self, job: u64, body: Reply, sound: Vec<u8>) -> bool {
        let mut stream = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Message { job, body, sound }.write(&mut *stream).is_ok()
    }
}

fn main() -> io::Result<()> {
    // Si la mémoire manque, le noyau doit choisir ce programme, pas l'écran.
    drop(std::fs::write("/proc/self/oom_score_adj", "800"));
    let mut stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let outlet = Outlet(Arc::new(Mutex::new(stream.try_clone()?)));
    let Some(Message {
        body: Ask::Open(models),
        ..
    }) = read(&mut stream)?
    else {
        return Err(io::Error::other(
            "le premier message doit donner les modèles",
        ));
    };
    let engines = Arc::new(Engines {
        voices: Voices::new(models.voices.clone()),
        models,
        speech: Lazy::new(),
        words: Lazy::new(),
    });
    warm_up(&engines);
    let mut jobs: HashMap<u64, Sender<Vec<u8>>> = HashMap::new();
    while let Some(Message { job, body, sound }) = read(&mut stream)? {
        match body {
            // Un travail fini n'écoute plus : la suite de son audio se perd sans dommage.
            Ask::Sound => {
                if let Some(audio) = jobs.get(&job) {
                    drop(audio.send(sound));
                }
            }
            // Pour le travail, la fin du son et l'abandon se voient pareil ; AlbertOS
            // ignore la réponse de ce qu'il a abandonné.
            Ask::End | Ask::Cancel => {
                jobs.remove(&job);
            }
            Ask::Open(_) => {}
            Ask::Transcribe | Ask::Listen { .. } | Ask::Speak { .. } => {
                let (sender, audio) = channel();
                jobs.insert(job, sender);
                let (engines, outlet) = (Arc::clone(&engines), outlet.clone());
                thread::spawn(move || {
                    let reply = work(&engines, &outlet, job, body, &audio);
                    let reply = reply.unwrap_or_else(|detail| Reply::Failed { detail });
                    outlet.send(job, reply, Vec::new());
                });
            }
        }
    }
    Ok(())
}

/// Charge d'avance ce qui servira : la première demande n'attend pas.
fn warm_up(engines: &Arc<Engines>) {
    let engines = Arc::clone(engines);
    thread::spawn(move || {
        if engines.models.wake.is_some() {
            complain(engines.words().map(drop));
        }
        if engines.models.speech.is_some() {
            // Un essai à blanc : le premier calcul est plusieurs fois plus lent.
            let silence = [0.0; 16_000];
            complain(
                engines
                    .speech()
                    .map(|speech| drop(speech.transcribe(&silence))),
            );
        }
        complain(engines.voices.warm_up());
    });
}

fn complain(result: Outcome<()>) {
    if let Err(detail) = result {
        warn(&detail);
    }
}

/// Écrit un avertissement ; dans l'image, « <4> » le range parmi ceux du journal.
fn warn(detail: &str) {
    let level = std::env::var_os("JOURNAL_STREAM").map_or("", |_| "<4>");
    eprintln!("{level}{detail}");
}

fn work(
    engines: &Engines,
    outlet: &Outlet,
    job: u64,
    ask: Ask,
    audio: &Receiver<Vec<u8>>,
) -> Outcome<Reply> {
    match ask {
        Ask::Transcribe => {
            let sound: Vec<u8> = audio.iter().flatten().collect();
            let text = engines.speech()?.transcribe(&samples(&sound));
            Ok(Reply::Text { text })
        }
        Ask::Listen { words } => {
            let mut listener = engines.words()?.listen(&words)?;
            // Un échantillon peut être coupé entre deux morceaux.
            let mut rest = Vec::new();
            for chunk in audio {
                rest.extend(chunk);
                let whole = rest.split_off(rest.len() - rest.len() % 2);
                let sound = std::mem::replace(&mut rest, whole);
                if let Some(word) = listener.push(&samples(&sound))? {
                    return Ok(Reply::Heard { word });
                }
            }
            Ok(Reply::Done)
        }
        Ask::Speak { text, voice } => {
            engines.voices.speak(&voice, &text, |rate, sound| {
                // Abandonné : le canal du travail est fermé.
                let wanted = !matches!(
                    audio.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected)
                );
                wanted && outlet.send(job, Reply::Sound { rate }, sound)
            })?;
            Ok(Reply::Done)
        }
        Ask::Open(_) | Ask::Sound | Ask::End | Ask::Cancel => Ok(Reply::Done),
    }
}

/// Échantillons entre -1 et 1.
fn samples(sound: &[u8]) -> Vec<f32> {
    let pairs = sound.as_chunks::<2>().0.iter();
    pairs
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0)
        .collect()
}
