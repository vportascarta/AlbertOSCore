//! Transcription, par un modèle de la famille Parakeet TDT.

use std::path::Path;

use albertos_link::RATE;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

use crate::Outcome;

/// Au-delà de quatre fils, le gain est faible et l'écran manque de processeur.
const THREADS: usize = 4;
/// Silence ajouté autour de la parole : sans lui, les derniers mots se perdent.
const SILENCE: usize = 8_000;

pub struct Transcriber(OfflineRecognizer);

impl Transcriber {
    /// Charge le modèle de `folder`.
    pub fn load(folder: &Path) -> Outcome<Self> {
        let file = |name: &str| {
            let path = folder.join(name);
            // Une bibliothèque en C++ arrête le programme si un fichier manque.
            let known = path.is_file().then(|| path.display().to_string());
            known.ok_or_else(|| format!("{} est absent", path.display()))
        };
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: Some(file("encoder-model.int8.onnx")?),
            decoder: Some(file("decoder.int8.onnx")?),
            joiner: Some(file("joiner.int8.onnx")?),
        };
        config.model_config.tokens = Some(file("tokens.txt")?);
        config.model_config.model_type = Some("nemo_transducer".to_owned());
        config.model_config.provider = Some(provider());
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        config.model_config.num_threads = i32::try_from(threads.min(THREADS)).unwrap_or(1);
        let engine = OfflineRecognizer::create(&config);
        engine
            .map(Self)
            .ok_or_else(|| format!("{} ne se charge pas", folder.display()))
    }

    /// Transcrit une parole entière.
    pub fn transcribe(&self, speech: &[f32]) -> String {
        if speech.is_empty() {
            return String::new();
        }
        let mut sound = vec![0.0; SILENCE + speech.len() + SILENCE];
        sound[SILENCE..][..speech.len()].copy_from_slice(speech);
        let stream = self.0.create_stream();
        stream.accept_waveform(i32::try_from(RATE).unwrap_or(16_000), &sound);
        self.0.decode(&stream);
        clean(
            &stream
                .get_result()
                .map(|result| result.text)
                .unwrap_or_default(),
        )
    }
}

/// Le modèle connaît le signe des degrés mais ne sait pas l'écrire.
fn clean(text: &str) -> String {
    let mut clean = String::new();
    for (index, part) in text.split("<unk>").enumerate() {
        if index > 0 && clean.ends_with(|last: char| last.is_ascii_digit()) {
            clean.push('°');
        }
        clean.push_str(part);
    }
    clean.trim().to_owned()
}

/// Sans ce réglage, les fils d'ONNX Runtime tournent à vide après chaque phrase.
fn provider() -> String {
    const REST: &str = "SessionConfig.session.intra_op.allow_spinning=0\n\
        SessionConfig.session.inter_op.allow_spinning=0\n";
    let path = std::env::temp_dir().join(format!("albertos-engines-{}.cfg", std::process::id()));
    if std::fs::write(&path, REST).is_ok() {
        format!("cpu:{}", path.display())
    } else {
        "cpu".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rend_les_degres() {
        assert_eq!(clean(" à 18<unk>. "), "à 18°.");
        assert_eq!(clean("un <unk>mot"), "un mot");
        assert_eq!(clean(""), "");
    }
}
