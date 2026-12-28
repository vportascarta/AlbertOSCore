//! Mélangeur : une seule sortie ouverte, et plusieurs sons à la fois.
//!
//! Un haut-parleur choisi à la main n'accepte qu'un programme. [`Mixer`] l'ouvre donc une
//! fois et y additionne les sons, chacun sur sa [voie](Lane) et à son volume. La musique
//! baisse d'elle-même quand l'assistant écoute ou parle.
//!
//! La musique peut sortir sur un autre haut-parleur. Chaque carte a alors sa sortie, ouverte et
//! refermée à part, et la musique y baisse aussi quand l'assistant parle sur la première.
//!
//! La sortie s'ouvre au premier son et se referme après quelques secondes de silence. Un
//! fil s'en charge : ouvrir une carte prend du temps, et elle se débranche.

mod convert;
mod mix;
mod output;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::Audio;
use albertos_core::voice::{Lane, Speaker};
use albertos_i18n::tr;
use async_trait::async_trait;
use tokio::sync::{Notify, mpsc};
use wyoming::AudioFormat;

use crate::convert::Converter;
use crate::mix::{Frame, Mix, Progress};
use crate::output::{Card, Output, Silent};

/// Silence après lequel la sortie se referme.
const IDLE: Duration = Duration::from_secs(5);
/// Trames données à la fois : un dixième de seconde, pour ne pas dépasser l'avance.
const BLOCK: usize = 4_800;

struct State {
    mix: Mix,
    /// Panne signalée par la sortie ouverte.
    broken: Option<String>,
    /// Temps entre le calcul d'un bloc et le moment où il s'entend.
    delay: Duration,
    /// Plus personne n'utilise le mélangeur.
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Les deux sorties, refermées avec le dernier mélangeur.
struct Handle {
    main: Arc<Shared>,
    music: Arc<Shared>,
    /// Vrai si la musique a sa propre carte.
    apart: AtomicBool,
    /// Nom ALSA actuel d'un haut-parleur choisi.
    resolve: Resolve,
}

/// Donne le nom actuel d'un périphérique choisi.
type Resolve = Arc<dyn Fn(&str) -> String + Send + Sync>;

impl Drop for Handle {
    fn drop(&mut self) {
        for shared in [&self.main, &self.music] {
            shared.lock().closed = true;
            shared.changed.notify_all();
        }
    }
}

/// Haut-parleur partagé entre tous les sons.
///
/// Les clones désignent la même sortie.
#[derive(Clone)]
pub struct Mixer {
    handle: Arc<Handle>,
}

impl std::fmt::Debug for Mixer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mixer").finish_non_exhaustive()
    }
}

impl Mixer {
    /// Joue sur le haut-parleur de `config`. À chaque ouverture, `resolve` donne le nom
    /// ALSA actuel du périphérique choisi.
    #[must_use]
    pub fn new(config: Audio, resolve: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        let resolve: Resolve = Arc::new(resolve);
        let card = || {
            let resolve = Arc::clone(&resolve);
            Card {
                resolve: Box::new(move |chosen| resolve(chosen)),
            }
        };
        Self::with(config, card(), card(), Arc::clone(&resolve))
    }

    /// Ne fait aucun bruit, mais garde le rythme d'un vrai haut-parleur.
    #[must_use]
    pub fn silent(config: Audio) -> Self {
        Self::with(config, Silent, Silent, Arc::new(str::to_owned))
    }

    fn with(config: Audio, main: impl Output, music: impl Output, resolve: Resolve) -> Self {
        let spoken = Arc::<AtomicBool>::default();
        let apart = AtomicBool::new(is_apart(&config, &resolve));
        let handle = Handle {
            main: start(Mix::new(config.clone(), Arc::clone(&spoken), true), main),
            music: start(Mix::new(config, spoken, false), music),
            apart,
            resolve,
        };
        Self {
            handle: Arc::new(handle),
        }
    }

    /// Sortie de cette voie.
    fn shared(&self, lane: Lane) -> &Arc<Shared> {
        if lane == Lane::Music && self.handle.apart.load(Ordering::Relaxed) {
            &self.handle.music
        } else {
            &self.handle.main
        }
    }

    /// Change les volumes tout de suite, et les haut-parleurs s'ils sont différents. Un son en
    /// cours continue sur le nouveau.
    pub fn set_config(&self, config: &Audio) {
        let apart = is_apart(config, &self.handle.resolve);
        self.handle.apart.store(apart, Ordering::Relaxed);
        for shared in [&self.handle.main, &self.handle.music] {
            shared.lock().mix.set_volumes(config.clone());
            shared.changed.notify_all();
        }
    }
}

/// Vrai si la musique a sa carte à elle : une carte n'accepte qu'un programme, et les deux
/// choix peuvent désigner la même.
fn is_apart(config: &Audio, resolve: &Resolve) -> bool {
    config.music_apart
        && !config.music_output.is_empty()
        && config.music_output != config.output
        && resolve(&config.music_output) != resolve(&config.output)
}

/// Lance le fil d'une sortie.
fn start(mix: Mix, output: impl Output) -> Arc<Shared> {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            mix,
            broken: None,
            delay: Duration::ZERO,
            closed: false,
        }),
        changed: Condvar::new(),
    });
    let kept = Arc::clone(&shared);
    std::thread::spawn(move || keep(&kept, output));
    shared
}

#[async_trait]
impl Speaker for Mixer {
    async fn play(
        &self,
        lane: Lane,
        mut audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let Some((format, first)) = audio.recv().await else {
            return Ok(());
        };
        let mut converter = Converter::new(format)?;
        let mut track = Track::new(self.shared(lane), lane);
        let mut next = Some((format, first));
        while let Some((format, chunk)) = next {
            // Un autre haut-parleur a été choisi : la musique y continue.
            if !Arc::ptr_eq(&track.shared, self.shared(lane)) {
                track = Track::new(self.shared(lane), lane);
            }
            if format != converter.format() {
                track.give(&converter.finish()).await?;
                converter = Converter::new(format)?;
            }
            track.give(&converter.push(&chunk)).await?;
            next = audio.recv().await;
        }
        track.give(&converter.finish()).await?;
        track.finish().await
    }

    fn attend(&self, busy: bool) {
        for shared in [&self.handle.main, &self.handle.music] {
            shared.lock().mix.set_attentive(busy);
        }
    }
}

/// Un son en cours ; l'abandonner le coupe.
struct Track {
    shared: Arc<Shared>,
    id: u64,
    moved: Arc<Notify>,
}

impl Drop for Track {
    fn drop(&mut self) {
        // Déjà fini, il n'est plus dans le mélange.
        self.shared.lock().mix.cut(self.id);
    }
}

impl Track {
    fn new(shared: &Arc<Shared>, lane: Lane) -> Self {
        let moved = Arc::new(Notify::new());
        let shared = Arc::clone(shared);
        let id = shared.lock().mix.add(lane, Arc::clone(&moved));
        shared.changed.notify_all();
        Self { shared, id, moved }
    }

    /// Ajoute `frames`, en attendant qu'il y ait de la place.
    async fn give(&self, frames: &[Frame]) -> Result<(), Error> {
        for block in frames.chunks(BLOCK) {
            self.wait(|progress| *progress != Progress::Full).await?;
            self.shared.lock().mix.push(self.id, block);
        }
        Ok(())
    }

    /// Attend que tout ait été entendu.
    async fn finish(&self) -> Result<(), Error> {
        self.shared.lock().mix.end(self.id);
        self.wait(|progress| *progress == Progress::Done).await?;
        // La carte garde encore les derniers blocs.
        let delay = self.shared.lock().delay;
        tokio::time::sleep(delay).await;
        Ok(())
    }

    async fn wait(&self, ready: impl Fn(&Progress) -> bool + Send) -> Result<(), Error> {
        loop {
            let progress = self.shared.lock().mix.progress(self.id);
            if let Progress::Failed(detail) = progress {
                return Err(
                    Error::provider(tr!("Le haut-parleur est indisponible")).with_source(detail)
                );
            }
            if ready(&progress) {
                return Ok(());
            }
            self.moved.notified().await;
        }
    }
}

/// Ce que le fil de la sortie doit faire.
enum Task {
    Open(String),
    Close,
    Stop,
}

/// Ouvre et ferme la sortie selon ce qu'il y a à jouer.
fn keep(shared: &Arc<Shared>, mut output: impl Output) {
    let mut current: Option<(String, Box<dyn Send>)> = None;
    loop {
        let task = next_task(shared, current.as_ref().map(|(device, _)| device.as_str()));
        // Sans le verrou : fermer attend un bloc que la sortie est peut-être en train de
        // demander. Et avant d'ouvrir : une carte n'accepte qu'un programme.
        current = None;
        match task {
            Task::Stop => return,
            Task::Close => {}
            Task::Open(device) => {
                // Une panne de la sortie précédente ne concerne pas celle-ci.
                shared.lock().broken = None;
                match output.open(&device, fill(shared), broken(shared)) {
                    Ok(stream) => current = Some((device, stream)),
                    Err(detail) => fail(shared, &device, &detail),
                }
            }
        }
    }
}

/// Attend qu'il y ait quelque chose à changer ; `device` est la sortie ouverte.
fn next_task(shared: &Shared, device: Option<&str>) -> Task {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return Task::Stop;
        }
        let playing = !state.mix.is_empty();
        let Some(device) = device else {
            if playing {
                return Task::Open(state.mix.device().to_owned());
            }
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        if let Some(detail) = state.broken.take() {
            drop(state);
            fail(shared, device, &detail);
            return Task::Close;
        }
        if state.mix.device() != device {
            return if playing {
                Task::Open(state.mix.device().to_owned())
            } else {
                Task::Close
            };
        }
        // Rien ne réveille ce fil à la fin d'un son : il vient voir de temps en temps.
        let (after, waited) = shared
            .changed
            .wait_timeout(state, IDLE)
            .unwrap_or_else(PoisonError::into_inner);
        state = after;
        if waited.timed_out() && !playing && state.mix.is_empty() && state.broken.is_none() {
            return Task::Close;
        }
    }
}

fn fail(shared: &Shared, device: &str, detail: &str) {
    tracing::warn!(device, detail, "{}", tr!("périphérique audio en échec"));
    shared.lock().mix.fail(detail);
}

fn fill(shared: &Arc<Shared>) -> output::Fill {
    let shared = Arc::clone(shared);
    Box::new(move |out, delay| {
        let mut state = shared.lock();
        state.mix.render(out);
        // Les échantillons de ce bloc passent après ceux qui attendent déjà.
        let frames = u32::try_from(out.len() / 2).unwrap_or(0);
        state.delay = delay + Duration::from_secs(1) * frames / mix::RATE;
    })
}

fn broken(shared: &Arc<Shared>) -> output::Broken {
    let shared = Arc::clone(shared);
    Box::new(move |detail| {
        shared.lock().broken = Some(detail);
        shared.changed.notify_all();
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    use tokio::time::timeout;

    use super::*;

    /// Sortie d'essai : compte ses ouvertures, refuse « absent » et lâche « fragile ».
    #[derive(Clone, Default)]
    struct Bench {
        opened: Arc<AtomicUsize>,
        loudest: Arc<Mutex<i16>>,
    }

    impl Output for Bench {
        fn open(
            &mut self,
            device: &str,
            mut fill: output::Fill,
            mut broken: output::Broken,
        ) -> Result<Box<dyn Send>, String> {
            if device == "absent" {
                return Err("absent".to_owned());
            }
            self.opened.fetch_add(1, Ordering::Relaxed);
            if device == "fragile" {
                broken("débranché".to_owned());
            }
            let loudest = Arc::clone(&self.loudest);
            let heard: output::Fill = Box::new(move |out, delay| {
                fill(out, delay);
                let mut loudest = loudest.lock().unwrap();
                *loudest = out.iter().copied().fold(*loudest, i16::max);
            });
            Silent.open(device, heard, broken)
        }
    }

    fn mixer(config: Audio, bench: Bench) -> Mixer {
        Mixer::with(config, bench.clone(), bench, Arc::new(str::to_owned))
    }

    fn config(output: &str) -> Audio {
        Audio {
            output: output.to_owned(),
            output_volume: 100,
            ..Audio::default()
        }
    }

    /// Un son continu de `millis`, d'un quart de la force maximale.
    fn tone(millis: usize) -> mpsc::Receiver<(AudioFormat, Vec<u8>)> {
        let (sender, audio) = mpsc::channel(1);
        let sound = [0_u8, 32].repeat(millis * 16);
        tokio::spawn(async move { sender.send((AudioFormat::MIC, sound)).await });
        audio
    }

    #[tokio::test]
    async fn plusieurs_sons_sur_une_seule_sortie() {
        let bench = Bench::default();
        let mixer = mixer(config("default"), bench.clone());
        let start = Instant::now();
        let (long, short) = tokio::join!(
            mixer.play(Lane::Test, tone(600)),
            mixer.play(Lane::Notice, tone(300))
        );
        long.unwrap();
        short.unwrap();
        let length = start.elapsed();
        assert!(length >= Duration::from_millis(550), "{length:?}");
        assert!(length < Duration::from_millis(1_500), "{length:?}");
        assert_eq!(bench.opened.load(Ordering::Relaxed), 1);
        // Deux quarts font une moitié, un peu dépassée par le filtre à l'attaque.
        let loudest = *bench.loudest.lock().unwrap();
        assert!((16_000..20_000).contains(&loudest), "{loudest}");
    }

    #[tokio::test]
    async fn abandonner_un_son_le_coupe() {
        let mixer = mixer(config("default"), Bench::default());
        let cut = timeout(
            Duration::from_millis(200),
            mixer.play(Lane::Voice, tone(5_000)),
        );
        assert!(cut.await.is_err(), "le son devait durer");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(mixer.handle.main.lock().mix.is_empty());
    }

    #[tokio::test]
    async fn une_panne_se_dit_et_se_repare() {
        let bench = Bench::default();
        let mixer = mixer(config("absent"), bench.clone());
        let limit = Duration::from_secs(3);
        for wrong in ["absent", "fragile"] {
            mixer.set_config(&config(wrong));
            let result = timeout(limit, mixer.play(Lane::Voice, tone(1_000))).await;
            let error = result.unwrap().unwrap_err();
            assert_eq!(error.message(), "Le haut-parleur est indisponible");
        }
        mixer.set_config(&config("default"));
        let result = timeout(limit, mixer.play(Lane::Voice, tone(100))).await;
        result.unwrap().unwrap();
    }

    #[tokio::test]
    async fn change_de_haut_parleur_pendant_un_son() {
        let bench = Bench::default();
        let mixer = mixer(config("default"), bench.clone());
        let change = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            mixer.set_config(&config("autre"));
        };
        let (played, ()) = tokio::join!(mixer.play(Lane::Voice, tone(500)), change);
        played.unwrap();
        assert_eq!(bench.opened.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn la_musique_a_sa_propre_sortie() {
        let (voice, music) = (Bench::default(), Bench::default());
        let apart = |music_output: &str| Audio {
            music_apart: true,
            music_output: music_output.to_owned(),
            ..config("emeet")
        };
        let mixer = Mixer::with(
            apart("emeet"),
            voice.clone(),
            music.clone(),
            Arc::new(str::to_owned),
        );
        let opened = |bench: &Bench| bench.opened.load(Ordering::Relaxed);
        // La même carte ne s'ouvre qu'une fois.
        mixer.play(Lane::Music, tone(100)).await.unwrap();
        assert_eq!((opened(&voice), opened(&music)), (1, 0));
        // La musique passe sur l'autre sans s'arrêter ; la voix reste où elle est.
        let song = async {
            let (sender, audio) = mpsc::channel(1);
            let give = async move {
                for _ in 0..10 {
                    let sound = [0_u8, 32].repeat(100 * 16);
                    sender.send((AudioFormat::MIC, sound)).await.unwrap();
                }
            };
            tokio::join!(mixer.play(Lane::Music, audio), give).0
        };
        let change = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            mixer.set_config(&apart("chaîne"));
            mixer.play(Lane::Voice, tone(200)).await
        };
        let (song, spoken) = tokio::join!(song, change);
        song.unwrap();
        spoken.unwrap();
        assert_eq!((opened(&voice), opened(&music)), (1, 1));
        assert!(*music.loudest.lock().unwrap() > 1_000);
    }
}
