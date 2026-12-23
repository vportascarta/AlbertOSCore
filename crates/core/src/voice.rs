//! Déroulement d'un échange : écoute, réflexion, réponse parlée.
//!
//! [`Session`] reçoit des [`Command`] (toucher, texte) et enchaîne les étapes.
//! Une nouvelle commande interrompt l'échange en cours, y compris la voix.
//! Le matériel est caché derrière [`Microphone`] et [`Speaker`].

use std::fmt;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until};
use wyoming::AudioFormat;

use crate::provider::{SpeechToText, TextToSpeech, WakeWord};
use crate::{Assistant, Error, Event, Phase};

/// Silence qui termine une phrase : plus court, il coupe les hésitations.
const END_SILENCE: Duration = Duration::from_millis(1_200);
/// Attente d'un premier mot avant d'abandonner.
const NO_SPEECH: Duration = Duration::from_secs(6);
/// Durée maximale d'une demande : borne l'écoute si le bruit masque le silence.
const MAX_SPEECH: Duration = Duration::from_secs(30);
/// Avance de lecture : absorbe les à-coups du réseau sans décaler l'animation.
const PLAYBACK_LEAD: Duration = Duration::from_millis(250);
/// Pause avant de rappeler un service de mot de réveil en panne.
const WAKE_RETRY: Duration = Duration::from_secs(10);
/// Blocs audio en attente : environ une seconde de micro.
const QUEUE: usize = 32;

/// Micro au format [`AudioFormat::MIC`].
pub trait Microphone: Send + Sync {
    /// Ouvre le micro ; abandonner le récepteur le referme.
    ///
    /// # Errors
    ///
    /// Échoue si le périphérique est absent ou occupé.
    fn open(&self) -> Result<mpsc::Receiver<Vec<u8>>, Error>;
}

/// Haut-parleur.
#[async_trait]
pub trait Speaker: Send + Sync {
    /// Joue l'audio reçu et rend la main une fois le son terminé.
    ///
    /// Abandonner le futur coupe le son.
    ///
    /// # Errors
    ///
    /// Échoue si le périphérique est absent ou occupé.
    async fn play(&self, audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>) -> Result<(), Error>;
}

/// Demande venue de l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Bouton pour parler : ouvre le micro, ou termine la phrase en cours.
    Talk,
    /// Demande écrite.
    Ask(String),
    /// Arrête l'échange en cours.
    Stop,
}

/// Services vocaux ; une étape absente est sautée.
#[derive(Clone, Default)]
pub struct Voice {
    /// Transcription, nécessaire pour ouvrir le micro.
    pub stt: Option<Arc<dyn SpeechToText>>,
    /// Synthèse ; sans elle, la réponse reste écrite.
    pub tts: Option<Arc<dyn TextToSpeech>>,
    /// Mot de réveil ; sans lui, seul le bouton ouvre le micro.
    pub wake: Option<Arc<dyn WakeWord>>,
}

impl fmt::Debug for Voice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Voice")
            .field("stt", &self.stt.is_some())
            .field("tts", &self.tts.is_some())
            .field("wake", &self.wake.is_some())
            .finish()
    }
}

struct Inner {
    assistant: Assistant,
    voice: RwLock<Voice>,
    changed: Notify,
    microphone: Box<dyn Microphone>,
    speaker: Box<dyn Speaker>,
    events: mpsc::UnboundedSender<Event>,
}

/// Enchaîne les échanges, un à la fois.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Session {
    /// Prépare une session ; [`Session::run`] la démarre.
    pub fn new(
        assistant: Assistant,
        voice: Voice,
        microphone: impl Microphone + 'static,
        speaker: impl Speaker + 'static,
        events: mpsc::UnboundedSender<Event>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                assistant,
                voice: RwLock::new(voice),
                changed: Notify::new(),
                microphone: Box::new(microphone),
                speaker: Box::new(speaker),
                events,
            }),
        }
    }

    /// Change les services vocaux, dès le prochain échange.
    pub fn set_voice(&self, voice: Voice) {
        *self
            .inner
            .voice
            .write()
            .unwrap_or_else(PoisonError::into_inner) = voice;
        self.inner.changed.notify_one();
    }

    fn voice(&self) -> Voice {
        self.inner
            .voice
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn emit(&self, event: Event) {
        // L'interface a pu se fermer : la session s'arrête avec ses commandes.
        drop(self.inner.events.send(event));
    }

    /// Traite les commandes jusqu'à la fermeture du canal.
    pub async fn run(self, mut commands: mpsc::Receiver<Command>) {
        let mut next = None;
        loop {
            let command = match next.take() {
                Some(command) => command,
                None => match self.idle(&mut commands).await {
                    Some(command) => command,
                    None => return,
                },
            };
            if command == Command::Stop {
                self.emit(Event::Phase(Phase::Idle));
                continue;
            }
            let (end, ended) = oneshot::channel();
            let mut end = Some(end);
            let listening = AtomicBool::new(false);
            let mut turn = pin!(self.turn(command, ended, &listening));
            next = loop {
                tokio::select! {
                    result = &mut turn => {
                        match result {
                            Ok(()) => self.emit(Event::Phase(Phase::Idle)),
                            Err(error) => {
                                tracing::warn!(%error, "échange interrompu");
                                self.emit(Event::Failure(error.message().to_owned()));
                                self.emit(Event::Phase(Phase::Error));
                            }
                        }
                        break None;
                    }
                    command = commands.recv() => match command {
                        Some(Command::Talk) if listening.load(Ordering::Relaxed) => {
                            if let Some(end) = end.take() {
                                // Échoue si la phrase vient de se terminer : même effet.
                                let _ = end.send(());
                            }
                        }
                        Some(command) => break Some(command),
                        None => return,
                    }
                }
            };
        }
    }

    /// Attend une commande ou le mot de réveil.
    async fn idle(&self, commands: &mut mpsc::Receiver<Command>) -> Option<Command> {
        loop {
            let voice = self.voice();
            let (Some(wake), Some(_)) = (voice.wake, voice.stt) else {
                tokio::select! {
                    command = commands.recv() => return command,
                    () = self.inner.changed.notified() => continue,
                }
            };
            let heard = async {
                match self.inner.microphone.open() {
                    Ok(audio) => wake.detect(audio).await,
                    Err(error) => Err(error),
                }
            };
            tokio::select! {
                command = commands.recv() => return command,
                () = self.inner.changed.notified() => continue,
                heard = heard => match heard {
                    Ok(true) => return Some(Command::Talk),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "mot de réveil indisponible"),
                }
            }
            tokio::select! {
                command = commands.recv() => return command,
                () = self.inner.changed.notified() => {}
                () = sleep(WAKE_RETRY) => {}
            }
        }
    }

    async fn turn(
        &self,
        command: Command,
        end: oneshot::Receiver<()>,
        listening: &AtomicBool,
    ) -> Result<(), Error> {
        let voice = self.voice();
        let request = match command {
            Command::Ask(text) => text,
            Command::Talk => {
                let stt = voice.stt.ok_or_else(|| {
                    Error::config("Aucun service de transcription n'est configuré")
                })?;
                self.listen(stt.as_ref(), end, listening).await?
            }
            Command::Stop => String::new(),
        };
        let request = request.trim();
        if request.is_empty() {
            return Ok(());
        }
        self.emit(Event::Phase(Phase::Thinking));
        let reply = self.inner.assistant.ask(request).await?;
        match voice.tts {
            Some(tts) => self.speak(tts.as_ref(), &reply).await,
            None => Ok(()),
        }
    }

    async fn listen(
        &self,
        stt: &dyn SpeechToText,
        mut end: oneshot::Receiver<()>,
        listening: &AtomicBool,
    ) -> Result<String, Error> {
        let mut microphone = self.inner.microphone.open()?;
        listening.store(true, Ordering::Relaxed);
        self.emit(Event::Phase(Phase::Listening));
        let (audio, received) = mpsc::channel(QUEUE);
        let capture = async move {
            let mut detector = Detector::default();
            let mut verdict = Verdict::Continue;
            while verdict == Verdict::Continue {
                let chunk = tokio::select! {
                    chunk = microphone.recv() => chunk,
                    _ended = &mut end => break,
                };
                let Some(chunk) = chunk else {
                    return Err(Error::provider("Le micro s'est arrêté"));
                };
                let volume = level(&chunk);
                self.emit(Event::Level(display_level(volume)));
                verdict = detector.push(volume, duration(AudioFormat::MIC, chunk.len()));
                if audio.send(chunk).await.is_err() {
                    break;
                }
            }
            listening.store(false, Ordering::Relaxed);
            self.emit(Event::Phase(Phase::Thinking));
            Ok(verdict)
            // `audio` est abandonné ici : c'est la fin de phrase pour le service.
        };
        let mut transcription = pin!(stt.transcribe(received));
        let mut capture = pin!(capture);
        tokio::select! {
            // Une réponse avant la fin de la capture est une erreur ou un service pressé.
            text = &mut transcription => text,
            verdict = &mut capture => match verdict? {
                Verdict::Silent => Ok(String::new()),
                Verdict::Continue | Verdict::Finished => transcription.await,
            },
        }
    }

    async fn speak(&self, tts: &dyn TextToSpeech, text: &str) -> Result<(), Error> {
        let (synthesized, mut received) = mpsc::channel::<(AudioFormat, Vec<u8>)>(QUEUE);
        let (paced, audio) = mpsc::channel(QUEUE);
        let forward = async move {
            let mut played = Duration::ZERO;
            let mut start = None;
            while let Some((format, chunk)) = received.recv().await {
                // Des blocs de 50 ms : l'animation suit la voix, pas les paquets du réseau.
                for part in chunk.chunks(bytes_per(format, Duration::from_millis(50))) {
                    let start = *start.get_or_insert_with(|| {
                        self.emit(Event::Phase(Phase::Speaking));
                        Instant::now()
                    });
                    if let Some(target) = played.checked_sub(PLAYBACK_LEAD) {
                        sleep_until(start + target).await;
                    }
                    played += duration(format, part.len());
                    if format.width == 2 {
                        self.emit(Event::Level(display_level(level(part))));
                    }
                    if paced.send((format, part.to_vec())).await.is_err() {
                        return;
                    }
                }
            }
        };
        let (synthesis, (), playback) = tokio::join!(
            tts.synthesize(text, synthesized),
            forward,
            self.inner.speaker.play(audio)
        );
        synthesis.and(playback)
    }
}

/// Octets d'un bloc de `length`, jamais nul et aligné sur un échantillon complet.
fn bytes_per(format: AudioFormat, length: Duration) -> usize {
    let frame = usize::from(format.width) * usize::from(format.channels);
    let frames = u128::from(format.rate) * length.as_millis() / 1_000;
    frame.max(1) * usize::try_from(frames).unwrap_or(1).max(1)
}

fn duration(format: AudioFormat, bytes: usize) -> Duration {
    let rate = u64::from(format.rate) * u64::from(format.width) * u64::from(format.channels);
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    Duration::from_micros(bytes.saturating_mul(1_000_000) / rate.max(1))
}

/// Volume efficace d'un bloc PCM 16 bits, entre 0 et 1.
fn level(chunk: &[u8]) -> f32 {
    let samples = chunk
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0);
    let (sum, count) = samples.fold((0.0_f32, 0.0_f32), |(sum, count), sample| {
        (sum + sample * sample, count + 1.0)
    });
    if count > 0.0 {
        (sum / count).sqrt()
    } else {
        0.0
    }
}

/// La voix occupe le bas de l'échelle : la racine rend l'animation lisible.
fn display_level(volume: f32) -> f32 {
    (volume * 4.0).sqrt().min(1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Continue,
    Finished,
    Silent,
}

/// Détecte la fin de la parole en comparant le volume au bruit de fond.
#[derive(Debug)]
struct Detector {
    noise: f32,
    elapsed: Duration,
    silence: Duration,
    speech: Duration,
}

impl Default for Detector {
    fn default() -> Self {
        Self {
            noise: 0.01,
            elapsed: Duration::ZERO,
            silence: Duration::ZERO,
            speech: Duration::ZERO,
        }
    }
}

impl Detector {
    fn push(&mut self, volume: f32, length: Duration) -> Verdict {
        /// Volume minimal d'une voix, pour ne pas réagir au souffle d'un micro.
        const FLOOR: f32 = 0.012;
        /// Parole nécessaire avant de guetter le silence : ignore un claquement.
        const ENOUGH: Duration = Duration::from_millis(200);

        self.elapsed += length;
        if volume > (self.noise * 2.5).max(FLOOR) {
            self.speech += length;
            self.silence = Duration::ZERO;
            // Monte très lentement : un bruit continu finit par compter comme du fond.
            self.noise += (volume - self.noise) * 0.005;
        } else {
            self.silence += length;
            self.noise += (volume - self.noise) * 0.1;
        }
        let spoke = self.speech >= ENOUGH;
        if self.elapsed >= MAX_SPEECH || (spoke && self.silence >= END_SILENCE) {
            Verdict::Finished
        } else if !spoke && self.elapsed >= NO_SPEECH {
            Verdict::Silent
        } else {
            Verdict::Continue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(50);

    fn listen(volumes: impl IntoIterator<Item = f32>) -> (Verdict, usize) {
        let mut detector = Detector::default();
        let mut count = 0;
        for volume in volumes {
            count += 1;
            let verdict = detector.push(volume, STEP);
            if verdict != Verdict::Continue {
                return (verdict, count);
            }
        }
        (Verdict::Continue, count)
    }

    #[test]
    fn fin_de_parole() {
        let quiet = |n| std::iter::repeat_n(0.003, n);
        let voice = |n| std::iter::repeat_n(0.1, n);
        // Une hésitation de 0,5 s ne coupe pas la phrase.
        let phrase = quiet(20).chain(voice(20)).chain(quiet(10)).chain(voice(20));
        assert_eq!(listen(phrase.chain(quiet(100))), (Verdict::Finished, 94));
        assert_eq!(listen(quiet(1_000)), (Verdict::Silent, 120));
        // Un claquement seul n'est pas une phrase.
        assert_eq!(listen(voice(1).chain(quiet(1_000))).0, Verdict::Silent);
        assert_eq!(listen(voice(1_000)).0, Verdict::Finished);
    }

    #[test]
    fn mesures_audio() {
        let loud: Vec<u8> = std::iter::repeat_n(i16::MAX.to_le_bytes(), 800)
            .flatten()
            .collect();
        assert!(level(&loud) > 0.99);
        assert!(level(&[]).abs() < f32::EPSILON);
        assert_eq!(duration(AudioFormat::MIC, loud.len()), STEP);
        assert_eq!(bytes_per(AudioFormat::MIC, STEP), loud.len());
    }
}
