//! Mot de réveil, à la manière d'openWakeWord : un spectrogramme, une empreinte du son,
//! puis un petit modèle par mot.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::Outcome;

/// Le micro s'analyse par blocs de 80 ms.
const BLOCK: usize = 1_280;
/// Son d'avant le bloc dont le spectrogramme a besoin.
const BEFORE: usize = 480;
/// Bandes du spectrogramme.
const BANDS: usize = 32;
/// Trames regardées par l'empreinte.
const FRAMES: usize = 76;
/// Taille d'une empreinte.
const PRINT: usize = 96;
/// Note à partir de laquelle un mot est reconnu.
const THRESHOLD: f32 = 0.5;
/// Blocs ignorés au début, comme openWakeWord.
const BLIND: usize = 5;

struct Word {
    session: Mutex<Session>,
    /// Empreintes regardées à la fois.
    prints: usize,
}

struct Shared {
    spectrogram: Mutex<Session>,
    print: Mutex<Session>,
    words: BTreeMap<String, Word>,
}

/// Ce qu'une écoute garde du son passé.
#[derive(Clone)]
struct Memory {
    frames: Vec<f32>,
    prints: Vec<f32>,
}

pub struct Words {
    shared: Arc<Shared>,
    /// Mémoire d'une pièce silencieuse, d'où part chaque écoute.
    quiet: Memory,
}

fn detail(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn open(environment: &Environment, path: &Path) -> Outcome<Session> {
    Session::builder(environment)
        .map_err(detail)?
        .with_intra_threads(1)
        .map_err(detail)?
        .commit_from_file(path)
        .map_err(|error| format!("{} : {error}", path.display()))
}

/// Applique un modèle à un seul tableau.
fn run(session: &Mutex<Session>, shape: Vec<usize>, values: Vec<f32>) -> Outcome<Vec<f32>> {
    let input = Tensor::from_array((shape, values)).map_err(detail)?;
    let mut session = session.lock().unwrap_or_else(PoisonError::into_inner);
    let output = session.run(ort::inputs![input]).map_err(detail)?;
    let (_, values) = output[0].try_extract_tensor::<f32>().map_err(detail)?;
    Ok(values.to_vec())
}

impl Words {
    /// Charge les modèles communs de `folder` et ceux de `words`. Un mot illisible est
    /// laissé de côté, sauf s'il n'en reste aucun.
    pub fn load(folder: &Path, words: &BTreeMap<String, PathBuf>) -> Outcome<Self> {
        let environment = ort::init().with_telemetry(false).build().map_err(detail)?;
        let mut known = BTreeMap::new();
        let mut wrong = "aucun mot de réveil".to_owned();
        for (name, path) in words {
            match open(&environment, path).and_then(Word::new) {
                Ok(word) => drop(known.insert(name.clone(), word)),
                Err(error) => {
                    crate::warn(&format!("mot de réveil {name} : {error}"));
                    wrong = error;
                }
            }
        }
        if known.is_empty() {
            return Err(wrong);
        }
        let shared = Arc::new(Shared {
            spectrogram: Mutex::new(open(&environment, &folder.join("melspectrogram.onnx"))?),
            print: Mutex::new(open(&environment, &folder.join("embedding_model.onnx"))?),
            words: known,
        });
        let quiet = quiet(&shared)?;
        Ok(Self { shared, quiet })
    }

    /// Commence une écoute de `names`, ou de tous les mots si la liste est vide.
    pub fn listen(&self, names: &[String]) -> Outcome<Listener> {
        let known = self.shared.words.keys();
        let names: Vec<String> = known
            .filter(|name| names.is_empty() || names.contains(name))
            .cloned()
            .collect();
        if names.is_empty() {
            return Err("ce mot de réveil n'est pas installé".to_owned());
        }
        let most = names
            .iter()
            .map(|name| self.shared.words[name].prints)
            .max();
        Ok(Listener {
            shared: Arc::clone(&self.shared),
            names,
            sound: vec![0.0; BEFORE],
            frames: self.quiet.frames.clone(),
            prints: self.quiet.prints[self.quiet.prints.len() - most.unwrap_or(0) * PRINT..]
                .to_vec(),
            blocks: 0,
        })
    }
}

/// Écoute du silence jusqu'à remplir la mémoire. Vide, elle ne ressemble à aucun son : un
/// modèle y reconnaissait son mot une demi-seconde après l'ouverture du micro.
fn quiet(shared: &Arc<Shared>) -> Outcome<Memory> {
    /// Blocs dont les trames remplissent une empreinte, à huit trames par bloc.
    const FILL: usize = FRAMES.div_ceil(8);
    let most = shared.words.values().map(|word| word.prints).max();
    let most = most.unwrap_or(0);
    let mut listener = Listener {
        shared: Arc::clone(shared),
        // Aucun mot : seule la mémoire compte.
        names: Vec::new(),
        sound: vec![0.0; BEFORE],
        frames: vec![1.0; FRAMES * BANDS],
        prints: vec![0.0; most * PRINT],
        blocks: 0,
    };
    listener.push(&vec![0.0; (FILL + most) * BLOCK])?;
    Ok(Memory {
        frames: listener.frames,
        prints: listener.prints,
    })
}

impl Word {
    fn new(session: Session) -> Outcome<Self> {
        let shape = session
            .inputs()
            .first()
            .and_then(|input| input.dtype().tensor_shape());
        // (1, empreintes, 96) : tout autre modèle n'est pas un mot de réveil.
        let prints = match shape.map(|shape| shape.to_vec()).as_deref() {
            Some([_, prints, size]) if usize::try_from(*size) == Ok(PRINT) => {
                usize::try_from(*prints)
                    .ok()
                    .filter(|prints| (1..=128).contains(prints))
            }
            _ => None,
        };
        let prints = prints.ok_or("ce n'est pas un modèle openWakeWord")?;
        Ok(Self {
            session: Mutex::new(session),
            prints,
        })
    }
}

/// Une écoute en cours.
pub struct Listener {
    shared: Arc<Shared>,
    names: Vec<String>,
    /// Son pas encore analysé, après celui d'avant.
    sound: Vec<f32>,
    frames: Vec<f32>,
    prints: Vec<f32>,
    blocks: usize,
}

impl Listener {
    /// Écoute la suite et rend le mot reconnu.
    pub fn push(&mut self, sound: &[f32]) -> Outcome<Option<String>> {
        // Ces modèles attendent des valeurs de 16 bits.
        self.sound
            .extend(sound.iter().map(|value| value * 32_768.0));
        while self.sound.len() >= BEFORE + BLOCK {
            let window = self.sound[..BEFORE + BLOCK].to_vec();
            self.sound.drain(..BLOCK);
            if let Some(word) = self.block(window)? {
                return Ok(Some(word));
            }
        }
        Ok(None)
    }

    fn block(&mut self, window: Vec<f32>) -> Outcome<Option<String>> {
        let frames = run(&self.shared.spectrogram, vec![1, window.len()], window)?;
        // Mise à l'échelle avec laquelle l'empreinte a été entraînée.
        self.frames
            .extend(frames.iter().map(|value| value / 10.0 + 2.0));
        let extra = self.frames.len().saturating_sub(FRAMES * BANDS);
        self.frames.drain(..extra);
        let print = run(
            &self.shared.print,
            vec![1, FRAMES, BANDS, 1],
            self.frames.clone(),
        )?;
        self.prints.drain(..PRINT.min(self.prints.len()));
        self.prints.extend(print.iter().take(PRINT));
        self.blocks += 1;
        for name in &self.names {
            let word = &self.shared.words[name];
            let last = &self.prints[self.prints.len() - word.prints * PRINT..];
            let score = run(&word.session, vec![1, word.prints, PRINT], last.to_vec())?;
            if self.blocks > BLIND && score.first().is_some_and(|score| *score >= THRESHOLD) {
                return Ok(Some(name.clone()));
            }
        }
        Ok(None)
    }
}
