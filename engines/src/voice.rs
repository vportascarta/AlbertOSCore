//! Synthèse, avec les voix de Piper.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsVitsModelConfig,
};

use crate::{Lazy, Outcome, phonemes};

/// Son envoyé à la fois : un dixième de seconde.
const PARTS: usize = 10;
/// Silence entre deux phrases, en dixièmes de seconde.
const PAUSE: usize = 2;

struct Voice {
    engine: OfflineTts,
    /// Langue d'espeak-ng, comme `fr` ou `pt-br`.
    language: String,
}

/// Voix installées ; chacune se charge à sa première phrase.
pub struct Voices(BTreeMap<String, (PathBuf, Lazy<Voice>)>);

impl Voices {
    /// Prépare ces voix, sans rien charger.
    pub fn new(folders: BTreeMap<String, PathBuf>) -> Self {
        let voices = folders.into_iter();
        Self(
            voices
                .map(|(name, folder)| (name, (folder, Lazy::new())))
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Outcome<Arc<Voice>> {
        let (folder, voice) = self
            .0
            .get(name)
            .ok_or_else(|| format!("la voix {name} n'est pas installée"))?;
        voice.get(|| load(folder))
    }

    /// Charge les voix et leur fait dire un mot à blanc : le premier est plus lent.
    pub fn warm_up(&self) -> Outcome<()> {
        let mut voices = self.0.keys();
        voices.try_for_each(|name| self.speak(name, "Oui.", |_, _| true))
    }

    /// Lit `text` phrase par phrase ; `out` reçoit la fréquence et le son, et rend faux
    /// pour arrêter.
    pub fn speak(
        &self,
        name: &str,
        text: &str,
        mut out: impl FnMut(u32, Vec<u8>) -> bool,
    ) -> Outcome<()> {
        let voice = self.get(name)?;
        let phrases = phonemes::phrases(&voice.language, text)?;
        let many = phrases.len();
        for (index, phrase) in phrases.into_iter().enumerate() {
            let config = GenerationConfig {
                phoneme_codepoints: Some(vec![phrase]),
                ..GenerationConfig::default()
            };
            let sound = voice
                .engine
                .generate_with_config("", &config, None::<fn(&[f32], f32) -> bool>)
                .ok_or("la voix n'a rien rendu")?;
            let rate = u32::try_from(sound.sample_rate()).map_err(|error| error.to_string())?;
            let part = usize::try_from(rate).unwrap_or(0) / PARTS;
            let mut samples = sound.samples().to_vec();
            if index + 1 < many {
                samples.resize(samples.len() + part * PAUSE, 0.0);
            }
            for chunk in samples.chunks(part.max(1)) {
                if !out(rate, bytes(chunk)) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

fn load(folder: &Path) -> Outcome<Voice> {
    let missing = || format!("{} n'est pas une voix de Piper", folder.display());
    let files = std::fs::read_dir(folder).map_err(|error| error.to_string())?;
    let mut files = files.filter_map(|entry| Some(entry.ok()?.path()));
    let model = files.find(|path| path.extension().is_some_and(|end| end == "onnx"));
    let model = model.ok_or_else(missing)?;
    let mut about = model.clone().into_os_string();
    about.push(".json");
    let about = std::fs::read(about).map_err(|_| missing())?;
    let about: serde_json::Value = serde_json::from_slice(&about).map_err(|_| missing())?;
    let language = about["espeak"]["voice"].as_str().ok_or_else(missing)?;
    let tokens = folder.join("tokens.txt");
    if !tokens.is_file() {
        return Err(missing());
    }
    let setting = |name: &str, usual: f32| {
        #[expect(clippy::cast_possible_truncation, reason = "un réglage proche de 1")]
        let value = about["inference"][name].as_f64().map(|value| value as f32);
        value.unwrap_or(usual)
    };
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: Some(model.display().to_string()),
                tokens: Some(tokens.display().to_string()),
                noise_scale: setting("noise_scale", 0.667),
                noise_scale_w: setting("noise_w", 0.8),
                length_scale: setting("length_scale", 1.0),
                ..OfflineTtsVitsModelConfig::default()
            },
            num_threads: 2,
            ..OfflineTtsModelConfig::default()
        },
        ..OfflineTtsConfig::default()
    };
    Ok(Voice {
        engine: OfflineTts::create(&config).ok_or_else(missing)?,
        language: language.to_owned(),
    })
}

fn bytes(samples: &[f32]) -> Vec<u8> {
    let samples = samples.iter().flat_map(|sample| {
        #[expect(clippy::cast_possible_truncation, reason = "borné juste avant")]
        let sample = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
        sample.to_le_bytes()
    });
    samples.collect()
}
