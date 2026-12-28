//! Déroulement d'un échange : écoute, réflexion, réponse parlée.
//!
//! [`Session`] reçoit des [`Command`] (toucher, texte) et enchaîne les étapes.
//! Une nouvelle commande interrompt l'échange en cours, y compris la voix.
//! Le matériel est caché derrière [`Microphone`] et [`Speaker`].

use std::collections::VecDeque;
use std::fmt;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use albertos_i18n::tr;
use async_trait::async_trait;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use wyoming::AudioFormat;

use crate::attachment::Attachment;
use crate::config::FollowUp;
use crate::conversation::{Origin, StepKind, StepTrace, Trace};
use crate::journal::Journal;
use crate::provider::{SpeechToText, TextToSpeech, WakeWord};
use crate::sentence::Sentences;
use crate::sound::Sound;
use crate::stop::is_stop;
use crate::{Assistant, Error, Event, MicrophoneTest, Phase};

/// Pause entre deux sonneries d'un minuteur.
const PAUSE: Duration = Duration::from_secs(2);
/// La même, quand on peut dire « stop » : il faut le temps de le dire.
const HEARD_PAUSE: Duration = Duration::from_secs(3);
/// Une sonnerie attend la fin d'une phrase, mais pas celle d'un bruit continu.
const HOLD: Duration = Duration::from_secs(6);
/// Son gardé d'avant une phrase : le début d'un mot, ou un « stop » lancé sur la sonnerie.
const BEFORE: Duration = Duration::from_millis(500);
/// Temps que met une sonnerie à s'éteindre dans la pièce.
const ECHO: Duration = Duration::from_millis(150);
/// Silence qui termine un mot d'arrêt, plus vite qu'une demande.
const WORD_SILENCE: Duration = Duration::from_millis(500);
/// Au-delà, la phrase est lue telle quelle : une télévision ne se tait pas.
const MAX_WORDS: Duration = Duration::from_secs(4);
/// Attente d'une transcription pendant une sonnerie.
const PATIENCE: Duration = Duration::from_secs(8);
/// Réflexion trop courte pour qu'un son serve à quelque chose.
const THINK_DELAY: Duration = Duration::from_millis(700);
/// Pause entre deux sons de réflexion.
const THINK_PAUSE: Duration = Duration::from_millis(1_600);
/// Au-delà, le haut-parleur est en panne : l'écoute commence sans signal.
const CUE: Duration = Duration::from_millis(1_200);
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
/// Repos du mot de réveil après une annulation : ni son signal ni la fin d'une phrase ne
/// relancent l'écoute.
const WAKE_REST: Duration = Duration::from_secs(2);
/// Durée d'un essai du micro.
const TEST: Duration = Duration::from_secs(4);
/// Volume affiché à partir duquel un essai a capté une voix.
const AUDIBLE: f32 = 0.15;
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

/// Voie d'un son : chacune a son volume, et plusieurs se superposent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Ce que dit l'assistant.
    Voice,
    /// Sons brefs : notifications, gestes et conversation.
    Notice,
    /// Minuteur terminé : s'entend même si les notifications sont coupées.
    Alarm,
    /// Musique, qui baisse quand l'assistant écoute ou parle.
    Music,
    /// Essai du matériel : le volume général seul.
    Test,
}

/// Haut-parleur.
#[async_trait]
pub trait Speaker: Send + Sync {
    /// Joue l'audio reçu sur `lane` et rend la main une fois le son terminé.
    ///
    /// Abandonner le futur coupe le son.
    ///
    /// # Errors
    ///
    /// Échoue si le périphérique est absent ou occupé.
    async fn play(
        &self,
        lane: Lane,
        audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error>;

    /// Dit qu'un échange commence ou finit : la musique s'efface pendant ce temps.
    fn attend(&self, _busy: bool) {}
}

/// Demande venue de l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Bouton pour parler : ouvre le micro, ou termine la phrase en cours.
    Talk,
    /// Demande écrite.
    Ask(String),
    /// Demande écrite, avec ses pièces jointes.
    AskAbout(String, Vec<Attachment>),
    /// Arrête l'échange en cours.
    Stop,
    /// Écoute quelques secondes, puis rejoue ce qui a été entendu.
    TestMicrophone,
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
    /// Quand rouvrir le micro après une réponse.
    pub follow_up: FollowUp,
    /// Accompagne la conversation de sons brefs.
    pub sounds: bool,
    /// Ouvre le micro pendant qu'un minuteur sonne, pour l'arrêter d'un mot.
    pub ring: bool,
}

impl fmt::Debug for Voice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Voice")
            .field("stt", &self.stt.is_some())
            .field("tts", &self.tts.is_some())
            .field("wake", &self.wake.is_some())
            .field("follow_up", &self.follow_up)
            .field("sounds", &self.sounds)
            .field("ring", &self.ring)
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
    journal: Journal,
    /// Vrai pendant un échange.
    busy: AtomicBool,
    /// Un échange commence : ce qui parle seul doit se taire.
    started: Notify,
    /// Un minuteur sonne.
    ringing: AtomicBool,
    /// Sons en cours, que le micro entendrait.
    sounding: AtomicUsize,
    /// Quelqu'un parle pendant une sonnerie : la suivante attend.
    hearing: AtomicBool,
    /// On a demandé d'arrêter la sonnerie.
    silenced: Notify,
}

/// Compte un son tant qu'il joue, même s'il est abandonné.
struct Sounding<'a>(&'a AtomicUsize);

impl<'a> Sounding<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Sounding<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Retient la sonnerie tant qu'une phrase est en cours, même abandonnée.
struct Hearing<'a>(&'a AtomicBool);

impl Hearing<'_> {
    fn set(&self, heard: bool) {
        self.0.store(heard, Ordering::Relaxed);
    }
}

impl Drop for Hearing<'_> {
    fn drop(&mut self) {
        self.set(false);
    }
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
        journal: &Journal,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                assistant,
                voice: RwLock::new(voice),
                changed: Notify::new(),
                microphone: Box::new(microphone),
                speaker: Box::new(speaker),
                events,
                journal: journal.clone(),
                busy: AtomicBool::new(false),
                started: Notify::new(),
                ringing: AtomicBool::new(false),
                sounding: AtomicUsize::new(0),
                hearing: AtomicBool::new(false),
                silenced: Notify::new(),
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

    /// Vrai pendant une écoute, une réflexion ou une réponse.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.inner.busy.load(Ordering::Relaxed)
    }

    /// Dit qu'un minuteur sonne ou se tait : le micro s'ouvre entre deux sonneries.
    pub(crate) fn set_ringing(&self, ringing: bool) {
        if self.inner.ringing.swap(ringing, Ordering::Relaxed) != ringing {
            self.inner.changed.notify_one();
        }
    }

    /// Attend qu'on demande d'arrêter la sonnerie.
    pub(crate) async fn silenced(&self) {
        self.inner.silenced.notified().await;
    }

    /// Transcription à utiliser pour guetter un mot d'arrêt, si un minuteur sonne.
    fn ring_listener(&self, voice: &Voice) -> Option<Arc<dyn SpeechToText>> {
        let wanted = voice.ring && self.inner.ringing.load(Ordering::Relaxed);
        voice.stt.clone().filter(|_| wanted)
    }

    pub(crate) fn assistant(&self) -> &Assistant {
        &self.inner.assistant
    }

    pub(crate) fn journal(&self) -> &Journal {
        &self.inner.journal
    }

    /// Joue un son court, coupé si un échange commence.
    ///
    /// # Errors
    ///
    /// Échoue si le haut-parleur est absent ou occupé.
    pub async fn play(&self, sound: Sound) -> Result<(), Error> {
        tokio::select! {
            result = self.sound(sound) => result,
            () = self.inner.started.notified() => Ok(()),
        }
    }

    /// Rejoue `sound` après une pause, encore et encore, jusqu'à être abandonné ou
    /// jusqu'au début d'un échange.
    pub(crate) async fn repeat(&self, sound: Sound) -> Result<(), Error> {
        let again = async {
            loop {
                if self.ring_listener(&self.voice()).is_some() {
                    sleep(HEARD_PAUSE).await;
                    let quiet = async {
                        while self.inner.hearing.load(Ordering::Relaxed) {
                            sleep(ECHO).await;
                        }
                    };
                    // Un bruit continu ne fait pas taire un minuteur.
                    let _waited = timeout(HOLD, quiet).await;
                } else {
                    sleep(PAUSE).await;
                }
                self.sound(sound).await?;
            }
        };
        tokio::select! {
            result = again => result,
            () = self.inner.started.notified() => Ok(()),
        }
    }

    /// Fait entendre `lane` à son volume, pour le régler ; coupé si un échange commence.
    ///
    /// # Errors
    ///
    /// Échoue si le haut-parleur est absent ou occupé.
    pub async fn sample(&self, lane: Lane) -> Result<(), Error> {
        tokio::select! {
            result = self.sound_on(lane, Sound::Notification) => result,
            () = self.inner.started.notified() => Ok(()),
        }
    }

    async fn sound(&self, sound: Sound) -> Result<(), Error> {
        self.sound_on(sound.lane(), sound).await
    }

    async fn sound_on(&self, lane: Lane, sound: Sound) -> Result<(), Error> {
        let Some((format, samples)) = sound.samples() else {
            return Ok(());
        };
        let _sounding = Sounding::new(&self.inner.sounding);
        let (sender, audio) = mpsc::channel(1);
        let feed = async move {
            // Le haut-parleur a pu refuser : son erreur le dira.
            drop(sender.send((format, samples)).await);
        };
        let (result, ()) = tokio::join!(self.inner.speaker.play(lane, audio), feed);
        result
    }

    /// Accompagne la conversation d'un son, si la personne en veut. Un haut-parleur en
    /// panne ne la retient pas.
    async fn cue(&self, sound: Sound) {
        if self.voice().sounds
            && let Err(error) = self.sound(sound).await
        {
            tracing::debug!(%error, ?sound, "{}", tr!("conversation sans son"));
        }
    }

    /// Fait patienter pendant la réflexion, et dit chaque action réussie, jusqu'à `end`.
    async fn hum(&self, end: oneshot::Receiver<()>) {
        let mut acted = self.inner.assistant.acted();
        let mut end = pin!(end);
        let mut wait = THINK_DELAY;
        loop {
            let think = async {
                sleep(wait).await;
                self.cue(Sound::Thinking).await;
            };
            tokio::select! {
                biased;
                // Joué en entier, même si la réponse arrive : c'est une nouvelle.
                Ok(()) = acted.changed() => self.cue(Sound::Success).await,
                _ended = &mut end => return,
                () = think => wait = THINK_PAUSE,
            }
        }
    }

    /// Lit `text` pour essayer la voix ; coupé si un échange commence.
    ///
    /// # Errors
    ///
    /// Échoue si la synthèse ou le haut-parleur sont en panne.
    pub async fn say(&self, text: &str) -> Result<(), Error> {
        self.read(text).await
    }

    /// Lit `text`, s'il y a une synthèse ; coupé si un échange commence.
    pub(crate) async fn read(&self, text: &str) -> Result<(), Error> {
        let Some(tts) = self.voice().tts else {
            return Ok(());
        };
        let _sounding = Sounding::new(&self.inner.sounding);
        let (sender, audio) = mpsc::channel(QUEUE);
        let speech = async {
            let synthesis = tts.synthesize(text, sender);
            let playback = self.inner.speaker.play(Lane::Voice, audio);
            let (synthesized, played) = tokio::join!(synthesis, playback);
            synthesized.and(played)
        };
        tokio::select! {
            result = speech => result,
            () = self.inner.started.notified() => Ok(()),
        }
    }

    async fn test_microphone(&self) -> MicrophoneTest {
        let mut microphone = match self.inner.microphone.open() {
            Ok(microphone) => microphone,
            Err(error) => return MicrophoneTest::Failed(error.message().to_owned()),
        };
        let mut heard = Vec::new();
        let mut loudest = 0.0_f32;
        let end = Instant::now() + TEST;
        while let Ok(Some(chunk)) = tokio::time::timeout_at(end, microphone.recv()).await {
            let volume = display_level(level(&chunk));
            loudest = loudest.max(volume);
            self.emit(Event::Microphone(MicrophoneTest::Level(volume)));
            heard.extend(chunk);
        }
        drop(microphone);
        if heard.is_empty() {
            return MicrophoneTest::Failed(tr!("Le micro ne répond pas").to_owned());
        }
        if loudest < AUDIBLE {
            return MicrophoneTest::Silent;
        }
        self.emit(Event::Microphone(MicrophoneTest::Replaying));
        let (sender, audio) = mpsc::channel(1);
        let feed = async move {
            // Le haut-parleur a pu refuser : son erreur le dira.
            drop(sender.send((AudioFormat::MIC, heard)).await);
        };
        let (played, ()) = tokio::join!(self.inner.speaker.play(Lane::Test, audio), feed);
        match played {
            Ok(()) => MicrophoneTest::Done,
            Err(error) => MicrophoneTest::Failed(error.message().to_owned()),
        }
    }

    fn emit(&self, event: Event) {
        // L'interface a pu se fermer : la session s'arrête avec ses commandes.
        drop(self.inner.events.send(event));
    }

    /// Traite les commandes jusqu'à la fermeture du canal.
    pub async fn run(self, mut commands: mpsc::Receiver<Command>) {
        let mut next = None;
        // Vrai si la commande reçue a coupé un échange.
        let mut cut = false;
        // Fin du repos du mot de réveil.
        let mut rested = Instant::now();
        loop {
            let (command, origin) = match next.take() {
                Some((command, Some(origin))) => (command, origin),
                Some((command @ (Command::Ask(_) | Command::AskAbout(..)), None)) => {
                    (command, Origin::Text)
                }
                Some((command, None)) => (command, Origin::Button),
                None => match self.idle(&mut commands, rested).await {
                    Some(start) => start,
                    None => return,
                },
            };
            let was_cut = std::mem::take(&mut cut);
            if command == Command::Stop {
                self.emit(Event::Phase(Phase::Idle));
                if was_cut {
                    rested = Instant::now() + WAKE_REST;
                    // À part : la prochaine demande n'attend pas la fin du son.
                    let session = self.clone();
                    tokio::spawn(async move {
                        tokio::select! {
                            () = session.cue(Sound::Cancel) => {}
                            () = session.inner.started.notified() => {}
                        }
                    });
                }
                continue;
            }
            if command == Command::TestMicrophone {
                // Ici, et non à part : le mot de réveil a rendu le micro.
                self.inner.speaker.attend(true);
                let step = self.test_microphone().await;
                self.inner.speaker.attend(false);
                self.emit(Event::Microphone(step));
                continue;
            }
            self.inner.busy.store(true, Ordering::Relaxed);
            self.inner.speaker.attend(true);
            self.inner.started.notify_waiters();
            let (end, ended) = oneshot::channel();
            let mut end = Some(end);
            let listening = AtomicBool::new(false);
            let trace = self
                .inner
                .journal
                .conversations()
                .begin(origin, self.inner.assistant.who().id());
            let mut turn = pin!(self.follow(command, ended, &listening, trace));
            next = loop {
                tokio::select! {
                    result = &mut turn => {
                        match result {
                            Ok(more) => {
                                self.emit(Event::Phase(Phase::Idle));
                                if more {
                                    // La suite garde l'origine : mot de réveil ou bouton.
                                    break Some((Command::Talk, Some(origin)));
                                }
                            }
                            Err(error) => {
                                tracing::warn!(%error, "{}", tr!("échange interrompu"));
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
                        Some(command) => {
                            cut = true;
                            break Some((command, None));
                        }
                        None => return,
                    }
                }
            };
            self.inner.busy.store(false, Ordering::Relaxed);
            self.inner.speaker.attend(false);
        }
    }

    /// Attend une commande ou le mot de réveil, et dit ce qui est arrivé. Le micro reste
    /// fermé jusqu'à `rested`.
    async fn idle(
        &self,
        commands: &mut mpsc::Receiver<Command>,
        rested: Instant,
    ) -> Option<(Command, Origin)> {
        let named = |command: Command| {
            let origin = match command {
                Command::Ask(_) | Command::AskAbout(..) => Origin::Text,
                Command::Talk | Command::Stop | Command::TestMicrophone => Origin::Button,
            };
            (command, origin)
        };
        loop {
            let voice = self.voice();
            let ring = self.ring_listener(&voice);
            let wake = voice.wake.filter(|_| voice.stt.is_some());
            if ring.is_none() && wake.is_none() {
                tokio::select! {
                    command = commands.recv() => return command.map(named),
                    () = self.inner.changed.notified() => continue,
                }
            }
            let heard = async {
                sleep_until(rested).await;
                let audio = self.inner.microphone.open()?;
                match (&ring, &wake) {
                    (Some(stt), wake) => self.hear_stop(audio, stt.as_ref(), wake.as_deref()).await,
                    (None, Some(wake)) => wake.detect(audio).await,
                    (None, None) => Ok(false),
                }
            };
            tokio::select! {
                command = commands.recv() => return command.map(named),
                () = self.inner.changed.notified() => continue,
                heard = heard => match heard {
                    Ok(true) => return Some((Command::Talk, Origin::Wake)),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "{}", tr!("mot de réveil indisponible")),
                }
            }
            tokio::select! {
                command = commands.recv() => return command.map(named),
                () = self.inner.changed.notified() => {}
                () = sleep(WAKE_RETRY) => {}
            }
        }
    }

    /// Guette un mot d'arrêt entre deux sonneries, et le mot de réveil s'il y en a un.
    ///
    /// Rend vrai pour le mot de réveil. Ce qui n'arrête rien est oublié aussitôt.
    async fn hear_stop(
        &self,
        mut microphone: mpsc::Receiver<Vec<u8>>,
        stt: &dyn SpeechToText,
        wake: Option<&dyn WakeWord>,
    ) -> Result<bool, Error> {
        let (copy, audio) = mpsc::channel(QUEUE);
        let called = async {
            if let Some(wake) = wake
                && matches!(wake.detect(audio).await, Ok(true))
            {
                return Ok(true);
            }
            // Sans mot de réveil, ou s'il est en panne, le mot d'arrêt suffit.
            std::future::pending().await
        };
        let stopped = async {
            let hearing = Hearing(&self.inner.hearing);
            loop {
                let words = self.words(&mut microphone, &copy, &hearing).await?;
                let (sender, received) = mpsc::channel(QUEUE);
                let feed = async move {
                    for chunk in words {
                        if sender.send(chunk).await.is_err() {
                            break;
                        }
                    }
                };
                let transcribe = async { tokio::join!(stt.transcribe(received), feed).0 };
                // Le micro continue de tourner : ce qu'il entend va au mot de réveil.
                let drain = async {
                    while let Some(chunk) = microphone.recv().await {
                        drop(copy.try_send(chunk));
                    }
                };
                let text = tokio::select! {
                    text = timeout(PATIENCE, transcribe) => text,
                    () = drain => return Err(Error::provider(tr!("Le micro s'est arrêté"))),
                };
                hearing.set(false);
                match text {
                    Ok(Ok(text)) if is_stop(&text) => {
                        self.inner.silenced.notify_one();
                        return Ok(false);
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "{}", tr!("mot d'arrêt non transcrit"));
                    }
                    Ok(Ok(_)) | Err(_) => {}
                }
            }
        };
        tokio::select! {
            called = called => called,
            stopped = stopped => stopped,
        }
    }

    /// Attend quelques mots dits hors de la sonnerie, et les rend avec ce qui les précède.
    async fn words(
        &self,
        microphone: &mut mpsc::Receiver<Vec<u8>>,
        copy: &mpsc::Sender<Vec<u8>>,
        hearing: &Hearing<'_>,
    ) -> Result<Vec<Vec<u8>>, Error> {
        let mut detector = Detector::default();
        let mut kept: VecDeque<Vec<u8>> = VecDeque::new();
        let mut length = Duration::ZERO;
        let mut clear = Instant::now();
        loop {
            let Some(chunk) = microphone.recv().await else {
                return Err(Error::provider(tr!("Le micro s'est arrêté")));
            };
            // Plein, le mot de réveil a pris du retard : il a de quoi écouter.
            drop(copy.try_send(chunk.clone()));
            let (volume, time) = (level(&chunk), duration(AudioFormat::MIC, chunk.len()));
            kept.push_back(chunk);
            length += time;
            if self.inner.sounding.load(Ordering::Relaxed) > 0 {
                clear = Instant::now() + ECHO;
            }
            let deaf = Instant::now() < clear;
            if deaf {
                detector.rest();
            } else {
                detector.push(volume, time);
            }
            hearing.set(!detector.speech.is_zero());
            if detector.has_spoken() {
                if detector.silence >= WORD_SILENCE || length >= MAX_WORDS {
                    return Ok(kept.into());
                }
                continue;
            }
            // Un claquement seul, ou rien : ne garder que l'instant d'avant.
            if detector.silence >= WORD_SILENCE {
                detector.rest();
            }
            while detector.speech.is_zero() && length > BEFORE {
                let Some(old) = kept.pop_front() else { break };
                length = length.saturating_sub(duration(AudioFormat::MIC, old.len()));
            }
        }
    }

    /// Mène un échange et clôt sa trace ; abandonné, il est noté comme interrompu.
    ///
    /// Rend vrai si la personne est attendue pour la suite.
    async fn follow(
        &self,
        command: Command,
        end: oneshot::Receiver<()>,
        listening: &AtomicBool,
        trace: Trace,
    ) -> Result<bool, Error> {
        let result = self.turn(command, end, listening, &trace).await;
        trace.finish(result.as_ref().err().map(Error::message));
        result
    }

    async fn turn(
        &self,
        command: Command,
        end: oneshot::Receiver<()>,
        listening: &AtomicBool,
        trace: &Trace,
    ) -> Result<bool, Error> {
        let voice = self.voice();
        // Une demande écrite n'ouvre pas le micro : la personne tape.
        let spoken_to = matches!(command, Command::Talk);
        let mut files = Vec::new();
        let request = match command {
            Command::Ask(text) => text,
            Command::AskAbout(text, given) => {
                files = given;
                text
            }
            Command::Talk => {
                let stt = voice.stt.ok_or_else(|| {
                    Error::config(tr!("Aucun service de transcription n'est configuré"))
                })?;
                self.listen(stt.as_ref(), end, listening, trace).await?
            }
            Command::Stop | Command::TestMicrophone => String::new(),
        };
        let request = request.trim();
        if request.is_empty() {
            return Ok(false);
        }
        // Dit après le mot de réveil, un mot d'arrêt n'a pas besoin du modèle non plus.
        if spoken_to && self.inner.ringing.load(Ordering::Relaxed) && is_stop(request) {
            self.inner.silenced.notify_one();
            return Ok(false);
        }
        self.emit(Event::Phase(Phase::Thinking));
        let Some(tts) = voice.tts else {
            let (end, ended) = oneshot::channel();
            let answer = async {
                let answer = self.inner.assistant.ask(request, files, trace, None).await;
                // Échoue si l'attente est déjà finie : même effet.
                let _ = end.send(());
                answer
            };
            let (answer, ()) = tokio::join!(answer, self.hum(ended));
            return answer.map(|_answer| false);
        };
        // La voix lit chaque phrase dès qu'elle est complète, pendant que le modèle
        // écrit la suite.
        let (spoken, heard) = mpsc::unbounded_channel();
        let answer = async move {
            self.inner
                .assistant
                .ask(request, files, trace, Some(&spoken))
                .await
            // `spoken` est abandonné ici : la voix sait que la réponse est finie.
        };
        let (answer, speech) = tokio::join!(answer, self.speak(tts.as_ref(), heard, trace));
        let answer = answer?;
        speech?;
        // Devant une confirmation, le micro attend le doigt, même s'il se rouvre toujours.
        Ok(spoken_to
            && !answer.paused
            && match voice.follow_up {
                FollowUp::Off => false,
                FollowUp::Question => answer.expects_more,
                FollowUp::Always => true,
            })
    }

    async fn listen(
        &self,
        stt: &dyn SpeechToText,
        mut end: oneshot::Receiver<()>,
        listening: &AtomicBool,
        trace: &Trace,
    ) -> Result<String, Error> {
        let heard = trace.step(StepKind::Listen, Vec::new());
        let mut microphone = match self.inner.microphone.open() {
            Ok(microphone) => microphone,
            Err(error) => {
                heard.failed(&error.to_string());
                return Err(error);
            }
        };
        listening.store(true, Ordering::Relaxed);
        self.emit(Event::Phase(Phase::Listening));
        // Le micro tourne déjà, mais ce qu'il entend du signal est jeté.
        let mut cue = pin!(tokio::time::timeout(CUE, self.cue(Sound::Listen)));
        loop {
            tokio::select! {
                biased;
                _played = &mut cue => break,
                chunk = microphone.recv() => if chunk.is_none() {
                    break;
                },
            }
        }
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
                    heard.failed(tr!("le micro s'est arrêté"));
                    return Err(Error::provider(tr!("Le micro s'est arrêté")));
                };
                let volume = level(&chunk);
                let shown = display_level(volume);
                self.emit(Event::Level(shown));
                heard.level(shown);
                verdict = detector.push(volume, duration(AudioFormat::MIC, chunk.len()));
                if audio.send(chunk).await.is_err() {
                    break;
                }
            }
            listening.store(false, Ordering::Relaxed);
            self.emit(Event::Phase(Phase::Thinking));
            heard.done(match verdict {
                Verdict::Continue => tr!("Fin demandée par le bouton"),
                Verdict::Finished => tr!("Fin de la parole détectée"),
                Verdict::Silent => tr!("Aucune parole entendue"),
            });
            Ok(verdict)
            // `audio` est abandonné ici : c'est la fin de phrase pour le service.
        };
        let mut transcription = pin!(stt.transcribe(received));
        let mut capture = pin!(capture);
        tokio::select! {
            // Une réponse avant la fin de la capture est une erreur ou un service pressé.
            text = &mut transcription => {
                conclude(trace.step(StepKind::Transcribe, stt.details()), &text);
                text
            }
            verdict = &mut capture => match verdict? {
                Verdict::Silent => Ok(String::new()),
                Verdict::Continue | Verdict::Finished => {
                    // Mesurée depuis la fin de la parole : c'est l'attente ressentie.
                    let step = trace.step(StepKind::Transcribe, stt.details());
                    let text = transcription.await;
                    conclude(step, &text);
                    text
                }
            },
        }
    }

    /// Lit `text` phrase par phrase, à mesure qu'il arrive.
    async fn speak(
        &self,
        tts: &dyn TextToSpeech,
        mut text: mpsc::UnboundedReceiver<String>,
        trace: &Trace,
    ) -> Result<(), Error> {
        // Commence avec la première phrase : une réponse sans texte n'a pas d'étape.
        let step = OnceLock::new();
        let (synthesized, received) = mpsc::channel::<(AudioFormat, Vec<u8>)>(QUEUE);
        let (paced, audio) = mpsc::channel(QUEUE);
        // Un seul son à la fois : la voix attend que l'attente se taise.
        let (begin, ready) = oneshot::channel();
        let playback = async {
            self.hum(ready).await;
            self.inner.speaker.play(Lane::Voice, audio).await
        };
        let synthesis = async {
            let mut sentences = Sentences::default();
            let mut read = String::new();
            let mut result = Ok(());
            let synthesized = synthesized;
            loop {
                let part = text.recv().await;
                let ready = match &part {
                    Some(part) => sentences.push(part),
                    None => sentences.finish().into_iter().collect(),
                };
                for sentence in ready {
                    let step = step.get_or_init(|| trace.step(StepKind::Speak, tts.details()));
                    if !read.is_empty() {
                        read.push(' ');
                    }
                    read.push_str(&sentence);
                    step.input(&read);
                    if result.is_ok() {
                        result = tts.synthesize(&sentence, synthesized.clone()).await;
                    }
                }
                if part.is_none() {
                    return result;
                }
            }
        };
        let (synthesis, (), playback) = tokio::join!(
            synthesis,
            self.pace(received, paced, begin, &step, trace),
            playback
        );
        let result = synthesis.and(playback);
        if let Some(step) = step.into_inner() {
            conclude(
                step,
                &result.as_ref().map(|()| tr!("Réponse lue en entier")),
            );
        }
        result
    }

    /// Transmet le son au rythme où il est joué, pour que l'animation suive la voix.
    async fn pace(
        &self,
        mut received: mpsc::Receiver<(AudioFormat, Vec<u8>)>,
        paced: mpsc::Sender<(AudioFormat, Vec<u8>)>,
        begin: oneshot::Sender<()>,
        step: &OnceLock<StepTrace>,
        trace: &Trace,
    ) {
        let mut due: Option<Instant> = None;
        // Abandonné, même sans un mot de réponse, il finit aussi l'attente.
        let mut begin = Some(begin);
        while let Some((format, chunk)) = received.recv().await {
            trace.hear(format, &chunk);
            if let Some(begin) = begin.take() {
                let _ = begin.send(());
            }
            // Des blocs de 50 ms : l'animation suit la voix, pas les paquets du réseau.
            for part in chunk.chunks(bytes_per(format, Duration::from_millis(50))) {
                let now = Instant::now();
                if due.is_none() {
                    if let Some(step) = step.get() {
                        step.elapsed(tr!("Premier son après"));
                        step.detail(tr!("Fréquence"), format!("{} Hz", format.rate));
                    }
                    self.emit(Event::Phase(Phase::Speaking));
                }
                // Entre deux phrases le son a pu s'épuiser : on repart de maintenant.
                let start = due.map_or(now, |due| due.max(now));
                if let Some(early) = start.checked_sub(PLAYBACK_LEAD)
                    && early > now
                {
                    sleep_until(early).await;
                }
                due = Some(start + duration(format, part.len()));
                if format.width == 2 {
                    self.emit(Event::Level(display_level(level(part))));
                }
                if paced.send((format, part.to_vec())).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Clôt une étape avec son texte ou son erreur.
fn conclude<T: AsRef<str>, E: fmt::Display>(step: StepTrace, result: &Result<T, E>) {
    match result {
        Ok(text) => step.done(text.as_ref()),
        Err(error) => step.failed(&error.to_string()),
    }
}

/// Ajoute l'en-tête WAV à du PCM.
///
/// # Errors
///
/// Échoue si l'enregistrement dépasse 4 Go, limite du format.
pub fn wav(samples: &[u8], format: AudioFormat) -> Result<Vec<u8>, Error> {
    /// En-tête WAV sans les huit premiers octets, qui ne se comptent pas.
    const HEADER: u32 = 36;
    let length = u32::try_from(samples.len())
        .ok()
        .filter(|length| length.checked_add(HEADER).is_some())
        .ok_or_else(|| Error::provider(tr!("Enregistrement trop long")))?;
    let frame = format.width * format.channels;
    let mut file = Vec::with_capacity(samples.len() + 44);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(length + HEADER).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16_u32.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&format.channels.to_le_bytes());
    file.extend_from_slice(&format.rate.to_le_bytes());
    file.extend_from_slice(&(format.rate * u32::from(frame)).to_le_bytes());
    file.extend_from_slice(&frame.to_le_bytes());
    file.extend_from_slice(&(format.width * 8).to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&length.to_le_bytes());
    file.extend_from_slice(samples);
    Ok(file)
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
    /// Parole nécessaire avant de guetter le silence : ignore un claquement.
    const ENOUGH: Duration = Duration::from_millis(200);

    /// Vrai si assez de parole a été entendue pour faire une phrase.
    fn has_spoken(&self) -> bool {
        self.speech >= Self::ENOUGH
    }

    /// Oublie ce qui a été entendu, sauf le bruit de fond.
    fn rest(&mut self) {
        *self = Self {
            noise: self.noise,
            ..Self::default()
        };
    }

    fn push(&mut self, volume: f32, length: Duration) -> Verdict {
        /// Volume minimal d'une voix, pour ne pas réagir au souffle d'un micro.
        const FLOOR: f32 = 0.012;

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
        let spoke = self.has_spoken();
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
