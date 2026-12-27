//! Sorties : la carte son, ou une horloge muette.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use albertos_i18n::tr;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, DeviceId, ErrorKind, HostId, StreamConfig};

use crate::mix::RATE;

/// Trames demandées à la fois : 40 ms. Moins, un processeur occupé à dessiner hacherait
/// le son ; plus, un son coupé traînerait.
const PERIOD: u32 = 1_920;
/// Échantillons d'une période, gauche et droite.
const SAMPLES: usize = 3_840;
/// Attente maximale de la carte, pour remarquer qu'elle a disparu.
const PATIENCE: Duration = Duration::from_secs(1);

/// Remplit un bloc ; la durée dit dans combien de temps il s'entendra.
pub type Fill = Box<dyn FnMut(&mut [i16], Duration) + Send>;
/// Signale une panne, une fois la sortie ouverte.
pub type Broken = Box<dyn FnMut(String) + Send>;

/// Endroit où le son sort.
pub trait Output: Send + 'static {
    /// Ouvre `device` et demande du son jusqu'à l'abandon de la valeur rendue.
    ///
    /// # Errors
    ///
    /// Rend le détail technique si le périphérique est absent ou occupé.
    fn open(&mut self, device: &str, fill: Fill, broken: Broken) -> Result<Box<dyn Send>, String>;
}

/// Carte son, par ALSA.
pub struct Card {
    /// Nom actuel du périphérique choisi.
    pub resolve: Box<dyn Fn(&str) -> String + Send>,
}

impl Output for Card {
    fn open(
        &mut self,
        device: &str,
        mut fill: Fill,
        mut broken: Broken,
    ) -> Result<Box<dyn Send>, String> {
        let name = (self.resolve)(device);
        let host = cpal::default_host();
        let device = if name.is_empty() || name == "default" {
            host.default_output_device()
        } else {
            host.device_by_id(&DeviceId::new(HostId::Alsa, &name))
        };
        let device = device.ok_or_else(|| tr!("{name} est absent", name))?;
        let config = StreamConfig {
            channels: 2,
            sample_rate: RATE,
            buffer_size: BufferSize::Fixed(PERIOD),
        };
        let stream = device.build_output_stream(
            config,
            move |out: &mut [i16], info: &cpal::OutputCallbackInfo| {
                let time = info.timestamp();
                fill(out, time.playback.saturating_duration_since(time.callback));
            },
            move |error| match error.kind() {
                // Un à-coup se rattrape seul.
                ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {
                    tracing::debug!(%error, "{}", tr!("à-coup du son"));
                }
                _ => broken(error.to_string()),
            },
            Some(PATIENCE),
        );
        let stream = stream.map_err(|error| error.to_string())?;
        stream.play().map_err(|error| error.to_string())?;
        Ok(Box::new(stream))
    }
}

/// Sortie muette, au rythme d'une vraie : démonstration et essais.
pub struct Silent;

/// Arrête l'horloge muette quand la sortie se ferme.
struct Clock(Arc<AtomicBool>);

impl Drop for Clock {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Output for Silent {
    fn open(&mut self, _: &str, mut fill: Fill, _: Broken) -> Result<Box<dyn Send>, String> {
        let stopped = Arc::new(AtomicBool::new(false));
        let clock = Clock(Arc::clone(&stopped));
        let period = Duration::from_secs(1) * PERIOD / RATE;
        std::thread::spawn(move || {
            let mut out = [0; SAMPLES];
            while !stopped.load(Ordering::Relaxed) {
                fill(&mut out, Duration::ZERO);
                std::thread::sleep(period);
            }
        });
        Ok(Box::new(clock))
    }
}
