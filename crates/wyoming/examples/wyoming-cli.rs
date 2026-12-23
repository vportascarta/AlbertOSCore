//! Essai contre tes vrais services.
//!
//! ```text
//! cargo run --example wyoming-cli -- info serveur:10300
//! cargo run --example wyoming-cli -- stt  serveur:10300 commande.wav
//! cargo run --example wyoming-cli -- tts  serveur:10200 "Bonjour" reponse.wav
//! cargo run --example wyoming-cli -- wake serveur:10400 ok_nabu.wav
//! ```
//!
//! Les WAV en entrée doivent être en 16 kHz, 16 bits, mono.

use std::error::Error;

use tokio::sync::mpsc;
use wyoming::{AudioFormat, Client, SynthesizeOptions};

fn microphone(path: &str) -> Result<mpsc::Receiver<Vec<u8>>, Box<dyn Error>> {
    let mut wav = hound::WavReader::open(path)?;
    let spec = wav.spec();
    if (spec.sample_rate, spec.bits_per_sample, spec.channels) != (16_000, 16, 1) {
        return Err("le WAV doit être en 16 kHz, 16 bits, mono".into());
    }
    let samples = wav.samples::<i16>().collect::<Result<Vec<_>, _>>()?;
    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(async move {
        for part in samples.chunks(1600) {
            let bytes = part.iter().flat_map(|s| s.to_le_bytes()).collect();
            if tx.send(bytes).await.is_err() {
                break;
            }
        }
    });
    Ok(rx)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["info", address] => {
            let info = Client::new(*address).describe().await?;
            println!("{info:#?}");
        }
        ["stt", address, input] => {
            let result = Client::new(*address)
                .transcribe("fr", microphone(input)?, |_| {})
                .await?;
            println!("{}", result.text);
        }
        ["tts", address, text, output] => {
            let client = Client::new(*address);
            let (tx, mut rx) = mpsc::channel::<(AudioFormat, Vec<u8>)>(16);
            let write = async {
                let mut wav = None;
                while let Some((format, chunk)) = rx.recv().await {
                    if format.width != 2 {
                        return Err("seul le PCM 16 bits est écrit".into());
                    }
                    if wav.is_none() {
                        let spec = hound::WavSpec {
                            channels: format.channels,
                            sample_rate: format.rate,
                            bits_per_sample: 16,
                            sample_format: hound::SampleFormat::Int,
                        };
                        wav = Some(hound::WavWriter::create(output, spec)?);
                    }
                    let writer = wav.as_mut().expect("créé ci-dessus");
                    for pair in chunk.chunks_exact(2) {
                        writer.write_sample(i16::from_le_bytes([pair[0], pair[1]]))?;
                    }
                }
                wav.ok_or("aucun son reçu")?.finalize()?;
                Ok::<_, Box<dyn Error>>(())
            };
            let options = SynthesizeOptions::default();
            let (spoken, written) = tokio::join!(client.synthesize(text, &options, tx), write);
            spoken?;
            written?;
        }
        ["wake", address, input] => {
            let found = Client::new(*address)
                .detect(&[], microphone(input)?)
                .await?;
            println!("{found:?}");
        }
        _ => return Err("usage : wyoming-cli info|stt|tts|wake <hôte:port> [...]".into()),
    }
    Ok(())
}
