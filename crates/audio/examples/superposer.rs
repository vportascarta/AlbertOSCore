//! Superpose trois sons sur un vrai haut-parleur : une note tenue pour la musique, une
//! note répétée pour les notifications, une autre pour la voix.
//!
//! ```sh
//! cargo run -p albertos-audio --example superposer -- plughw:CARD=USB,DEV=0
//! ```
//!
//! La note grave doit baisser pendant la plus aiguë, puis revenir, sans coupure.

use std::time::{Duration, Instant};

use albertos_audio::Mixer;
use albertos_core::Error;
use albertos_core::config::Audio;
use albertos_core::voice::{Lane, Speaker};
use tokio::sync::mpsc;
use tokio::time::sleep;
use wyoming::AudioFormat;

/// Une note de `seconds`, qui commence et finit en douceur.
fn note(pitch: f64, seconds: u32, rate: u32) -> mpsc::Receiver<(AudioFormat, Vec<u8>)> {
    let format = AudioFormat {
        rate,
        width: 2,
        channels: 1,
    };
    let count = rate * seconds;
    let sound = (0..count).flat_map(|index| {
        let time = f64::from(index) / f64::from(rate);
        let edge = f64::from(index.min(count - index)) / f64::from(rate) * 20.0;
        let wave = (time * pitch * std::f64::consts::TAU).sin() * edge.min(1.0) * 8_000.0;
        #[expect(clippy::cast_possible_truncation, reason = "borné par 8 000")]
        let wave = wave as i16;
        wave.to_le_bytes()
    });
    let (sender, audio) = mpsc::channel(1);
    // La file est vide : l'envoi réussit toujours.
    drop(sender.try_send((format, sound.collect())));
    audio
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "default".to_owned());
    let mixer = Mixer::new(
        Audio {
            output,
            output_volume: 60,
            ..Audio::default()
        },
        str::to_owned,
    );
    let start = Instant::now();
    let notices = async {
        for _ in 0..3 {
            sleep(Duration::from_secs(2)).await;
            mixer.play(Lane::Notice, note(880.0, 1, 44_100)).await?;
        }
        Ok(())
    };
    let voice = async {
        sleep(Duration::from_secs(3)).await;
        mixer.play(Lane::Voice, note(440.0, 3, 22_050)).await
    };
    let music = mixer.play(Lane::Music, note(220.0, 10, 48_000));
    tokio::try_join!(music, notices, voice)?;
    println!(
        "10 s de son jouées en {:.2} s",
        start.elapsed().as_secs_f32()
    );
    Ok(())
}
