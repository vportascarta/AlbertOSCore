//! Sorties : la carte son, ou une horloge muette.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use albertos_i18n::tr;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, DeviceId, ErrorKind, HostId, SampleFormat, StreamConfig, SupportedBufferSize,
};
use rustix::process::setpriority_process;
use rustix::thread::gettid;

use crate::mix::RATE;

/// Trames demandées à la fois : 40 ms. Moins, un processeur occupé à dessiner hacherait
/// le son ; plus, un son coupé traînerait.
const PERIOD: u32 = 1_920;
/// Échantillons d'une période, gauche et droite.
const SAMPLES: usize = 3_840;
/// Attente maximale de la carte, pour remarquer qu'elle a disparu.
const PATIENCE: Duration = Duration::from_secs(1);
/// Rang du fil du son, au-dessus du dessin et des calculs. Certaines cartes n'acceptent que
/// des blocs de 21 ms : il doit se réveiller à temps.
const PRIORITY: i32 = -11;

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
    fn open(&mut self, device: &str, fill: Fill, broken: Broken) -> Result<Box<dyn Send>, String> {
        let name = (self.resolve)(device);
        let host = cpal::default_host();
        let device = if name.is_empty() || name == "default" {
            host.default_output_device()
        } else {
            let find = |name: &str| host.device_by_id(&DeviceId::new(HostId::Alsa, name));
            // cpal ne connaît que les noms qu'ALSA annonce. Selon sa configuration, une
            // carte y est par son nom ou non, mais toujours par son rang.
            let ranked = by_rank(&name, |card| {
                std::fs::read_link(format!("/proc/asound/{card}")).ok()
            });
            find(&name).or_else(|| find(&ranked?))
        };
        let device = device.ok_or_else(|| tr!("{name} est absent", name))?;
        // Une demande refusée ne doit pas emporter ce qui remplit et ce qui prévient.
        let fill = Arc::new(Mutex::new(fill));
        let broken = Arc::new(Mutex::new(broken));
        let stumbles = Stumbles::default();
        let ask = |buffer_size| {
            let config = StreamConfig {
                channels: 2,
                sample_rate: RATE,
                buffer_size,
            };
            let (fill, broken) = (Arc::clone(&fill), Arc::clone(&broken));
            let counted = Arc::clone(&stumbles.0);
            let mut hurried = false;
            device.build_output_stream(
                config,
                move |out: &mut [i16], info: &cpal::OutputCallbackInfo| {
                    if !hurried {
                        hurried = true;
                        hurry(out.len() / 2);
                    }
                    let time = info.timestamp();
                    let delay = time.playback.saturating_duration_since(time.callback);
                    fill.lock().unwrap_or_else(PoisonError::into_inner)(out, delay);
                },
                move |error| match error.kind() {
                    // Un à-coup se rattrape seul.
                    ErrorKind::Xrun => {
                        counted.fetch_add(1, Ordering::Relaxed);
                    }
                    ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {
                        tracing::debug!(%error, "{}", tr!("à-coup du son"));
                    }
                    _ => broken.lock().unwrap_or_else(PoisonError::into_inner)(error.to_string()),
                },
                Some(PATIENCE),
            )
        };
        let stream = fit(ask, || periods(&device)).map_err(|error| error.to_string())?;
        stream.play().map_err(|error| error.to_string())?;
        Ok(Box::new((stream, stumbles)))
    }
}

/// À-coups d'une sortie ouverte, dits à sa fermeture.
#[derive(Default)]
struct Stumbles(Arc<AtomicU32>);

impl Drop for Stumbles {
    fn drop(&mut self) {
        let count = self.0.load(Ordering::Relaxed);
        if count > 0 {
            tracing::warn!(count, "{}", tr!("à-coups du son"));
        }
    }
}

/// Fait passer le fil du son devant les autres, si le système le permet.
fn hurry(frames: usize) {
    if let Err(error) = setpriority_process(Some(gettid()), PRIORITY) {
        tracing::debug!(%error, "{}", tr!("priorité du son refusée"));
    }
    tracing::debug!(frames, "{}", tr!("sortie audio ouverte"));
}

/// Ouvre une sortie par `ask` avec une taille de bloc qu'elle accepte : la nôtre, sinon la
/// plus proche parmi celles de `range`, sinon la sienne.
fn fit<T>(
    mut ask: impl FnMut(BufferSize) -> Result<T, cpal::Error>,
    range: impl FnOnce() -> Option<(u32, u32)>,
) -> Result<T, cpal::Error> {
    let refused = |error: &cpal::Error| error.kind() == ErrorKind::UnsupportedConfig;
    let first = ask(BufferSize::Fixed(PERIOD));
    if !first.as_ref().is_err_and(refused) {
        return first;
    }
    if let Some((least, most)) = range() {
        let nearest = ask(BufferSize::Fixed(PERIOD.min(most).max(least)));
        if !nearest.as_ref().is_err_and(refused) {
            return nearest;
        }
    }
    ask(BufferSize::Default)
}

/// Tailles de bloc que `device` accepte pour notre son.
fn periods(device: &cpal::Device) -> Option<(u32, u32)> {
    let configs = device.supported_output_configs().ok()?;
    configs
        .filter(|config| {
            config.channels() == 2
                && config.sample_format() == SampleFormat::I16
                && (config.min_sample_rate()..=config.max_sample_rate()).contains(&RATE)
        })
        .find_map(|config| match config.buffer_size() {
            SupportedBufferSize::Range { min, max } => Some((*min, *max)),
            SupportedBufferSize::Unknown => None,
        })
}

/// Remplace le nom de la carte par son rang : `plughw:CARD=PCH,DEV=0` devient
/// `plughw:CARD=0,DEV=0`. `link` lit où mène le nom d'une carte, comme `card0`.
fn by_rank(name: &str, link: impl Fn(&str) -> Option<PathBuf>) -> Option<String> {
    let (kind, rest) = name.split_once(":CARD=")?;
    let (card, device) = rest.split_once(',').unwrap_or((rest, "DEV=0"));
    // Un nom, jamais un chemin.
    if card.is_empty() || card.contains(['/', '.']) {
        return None;
    }
    let target = link(card)?;
    let rank: u32 = target.to_str()?.strip_prefix("card")?.parse().ok()?;
    Some(format!("{kind}:CARD={rank},{device}"))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Ouvre une carte imitée qui n'accepte que `least..=most`, et rend la taille retenue.
    fn opened(least: u32, most: u32, told: Option<(u32, u32)>) -> Result<BufferSize, ErrorKind> {
        let ask = |size| match size {
            BufferSize::Fixed(size) if !(least..=most).contains(&size) => {
                Err(cpal::Error::new(ErrorKind::UnsupportedConfig))
            }
            size => Ok(size),
        };
        fit(ask, || told).map_err(|error| error.kind())
    }

    #[test]
    fn s_adapte_aux_blocs_de_la_carte() {
        let fixed = |size| Ok(BufferSize::Fixed(size));
        assert_eq!(opened(64, 8_192, None), fixed(PERIOD));
        // Le mini PC : une seule taille, plus petite que la nôtre.
        assert_eq!(opened(1_024, 1_024, Some((1_024, 1_024))), fixed(1_024));
        assert_eq!(opened(4_096, 8_192, Some((4_096, 8_192))), fixed(4_096));
        // Elle ne dit rien, ou se trompe : la sienne.
        assert_eq!(opened(1_024, 1_024, None), Ok(BufferSize::Default));
        assert_eq!(opened(512, 512, Some((64, 8_192))), Ok(BufferSize::Default));
    }

    #[test]
    fn une_carte_occupee_n_est_demandee_qu_une_fois() {
        let mut asked = 0;
        let result = fit(
            |_| {
                asked += 1;
                Err::<(), _>(cpal::Error::new(ErrorKind::DeviceBusy))
            },
            || unreachable!(),
        );
        assert_eq!(result.unwrap_err().kind(), ErrorKind::DeviceBusy);
        assert_eq!(asked, 1);
    }

    #[test]
    fn trouve_une_carte_par_son_rang() {
        let link = |card: &str| (card == "sofhdadsp").then(|| PathBuf::from("card1"));
        for (name, expected) in [
            ("plughw:CARD=sofhdadsp,DEV=3", Some("plughw:CARD=1,DEV=3")),
            ("plughw:CARD=sofhdadsp", Some("plughw:CARD=1,DEV=0")),
            ("plughw:CARD=absente,DEV=0", None),
            ("plughw:CARD=../x,DEV=0", None),
            ("default", None),
        ] {
            assert_eq!(by_rank(name, link).as_deref(), expected, "{name}");
        }
    }
}
