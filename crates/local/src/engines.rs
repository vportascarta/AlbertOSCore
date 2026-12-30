//! Liaison avec `albertos-engines`.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::provider::{SpeechToText, TextToSpeech, WakeWord};
use albertos_i18n::tr;
use albertos_link::{Ask, Message, Models, Reply, decode, sizes};
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, timeout};
use wyoming::AudioFormat;

/// Socket que systemd garde ouverte dans l'image ; ailleurs, le programme est lancé d'ici.
const SOCKET: &str = "/run/albertos-engines.sock";
const PROGRAM: &str = "albertos-engines";
/// Pause avant de relancer un programme tombé ; elle double s'il retombe aussitôt.
const RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(60);
/// Au-delà, il tournait bien : la panne suivante repart d'une courte pause.
const STEADY: Duration = Duration::from_secs(60);
/// Attente des moteurs au début d'une demande : ils viennent peut-être de redémarrer.
const READY: Duration = Duration::from_secs(5);
/// Attente d'une réponse, même si les modèles se chargent encore.
const ANSWER: Duration = Duration::from_secs(45);
/// Messages en attente vers le programme : plusieurs secondes de micro.
const QUEUE: usize = 256;

type Jobs = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<Message<Reply>>>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Programme en marche ; tout s'arrête quand son dernier clone disparaît.
#[derive(Clone)]
struct Line {
    asks: mpsc::Sender<Message<Ask>>,
    jobs: Jobs,
}

struct Inner {
    models: watch::Sender<Models>,
    line: watch::Sender<Option<Line>>,
    next: AtomicU64,
}

/// Moteurs vocaux de l'appareil.
///
/// Tant qu'un modèle est choisi, le programme tourne et le garde en mémoire : la première
/// demande n'attend pas son chargement. Les clones désignent les mêmes moteurs.
#[derive(Clone)]
pub struct Engines {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Engines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engines")
            .field("models", &*self.inner.models.borrow())
            .field("running", &self.inner.line.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Engines {
    fn default() -> Self {
        Self::new()
    }
}

impl Engines {
    /// Prépare la liaison ; rien ne démarre avant [`Engines::run`] et un modèle choisi.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                models: watch::Sender::default(),
                line: watch::Sender::new(None),
                next: AtomicU64::new(1),
            }),
        }
    }

    /// Choisit les modèles à garder prêts ; sans aucun, le programme s'arrête.
    pub fn choose(&self, models: Models) {
        self.inner.models.send_if_modified(|current| {
            let changed = *current != models;
            *current = models;
            if changed {
                // Une demande faite aussitôt attend les nouveaux, au lieu de tomber avec les anciens.
                self.inner.line.send_replace(None);
            }
            changed
        });
    }

    /// Fait tourner le programme et le relance s'il tombe, sans fin.
    pub async fn run(self) {
        let mut models = self.inner.models.subscribe();
        let mut pause = RETRY;
        loop {
            let chosen = models.borrow_and_update().clone();
            if chosen == Models::default() {
                if models.changed().await.is_err() {
                    return;
                }
                continue;
            }
            let start = Instant::now();
            let result = tokio::select! {
                // D'autres modèles : le programme repart avec eux.
                _changed = models.changed() => Ok(()),
                result = self.serve(chosen) => result,
            };
            self.inner.line.send_replace(None);
            let Err(error) = result else {
                pause = RETRY;
                continue;
            };
            if start.elapsed() > STEADY {
                pause = RETRY;
            }
            tracing::warn!(%error, ?pause, "{}", tr!("moteurs vocaux arrêtés, nouvel essai bientôt"));
            tokio::select! {
                _changed = models.changed() => {}
                () = sleep(pause) => {}
            }
            pause = (pause * 2).min(LONGEST_RETRY);
        }
    }

    /// Démarre le programme avec `models` et transmet ses réponses jusqu'à ce qu'il tombe.
    async fn serve(&self, models: Models) -> std::io::Result<()> {
        // Gardé jusqu'à la fin : l'abandonner arrête le programme.
        let (stream, _child) = connect().await?;
        let (mut read, mut write) = stream.into_split();
        let (asks, mut queue) = mpsc::channel::<Message<Ask>>(QUEUE);
        let jobs = Jobs::default();
        let open = Message {
            job: 0,
            body: Ask::Open(models),
            sound: Vec::new(),
        };
        write.write_all(&open.encode()?).await?;
        let line = Line {
            asks,
            jobs: Arc::clone(&jobs),
        };
        self.inner.line.send_replace(Some(line));
        let send = async {
            while let Some(ask) = queue.recv().await {
                write.write_all(&ask.encode()?).await?;
            }
            Ok(())
        };
        let receive = async {
            loop {
                let reply = next(&mut read).await?;
                if let Some(job) = lock(&jobs).get(&reply.job) {
                    // La demande a pu être abandonnée entre-temps.
                    drop(job.send(reply));
                }
            }
        };
        let result = tokio::select! {
            result = send => result,
            result = receive => result,
        };
        // Les demandes en cours l'apprennent en perdant leur canal.
        lock(&jobs).clear();
        result
    }

    async fn job(&self, ask: Ask) -> Result<Job, Error> {
        let mut line = self.inner.line.subscribe();
        let ready = async { line.wait_for(Option::is_some).await.ok()?.clone() };
        let line = timeout(READY, ready).await.ok().flatten();
        let line = line.ok_or_else(stopped)?;
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let (sender, replies) = mpsc::unbounded_channel();
        lock(&line.jobs).insert(id, sender);
        let job = Job { id, line, replies };
        job.ask(ask, Vec::new()).await?;
        Ok(job)
    }

    /// Transcription dans l'appareil ; `name` la décrit dans le suivi des demandes.
    #[must_use]
    pub fn speech(&self, name: &str) -> Speech {
        Speech {
            engines: self.clone(),
            name: name.to_owned(),
        }
    }

    /// Mot de réveil dans l'appareil.
    #[must_use]
    pub fn wake(&self) -> Wake {
        Wake {
            engines: self.clone(),
        }
    }
}

fn stopped() -> Error {
    Error::provider(tr!("Les moteurs vocaux de l’appareil ne répondent pas"))
}

async fn next(read: &mut OwnedReadHalf) -> std::io::Result<Message<Reply>> {
    let mut start = [0; 8];
    read.read_exact(&mut start).await?;
    let (header, sound) = sizes(start)?;
    let (mut header, mut sound) = (vec![0; header], vec![0; sound]);
    read.read_exact(&mut header).await?;
    read.read_exact(&mut sound).await?;
    decode(&header, sound)
}

/// Rejoint le service de l'image, ou lance le programme.
async fn connect() -> std::io::Result<(UnixStream, Option<Child>)> {
    let named = std::env::var_os("ALBERTOS_ENGINES").map(PathBuf::from);
    if named.is_none() && std::path::Path::new(SOCKET).exists() {
        return Ok((UnixStream::connect(SOCKET).await?, None));
    }
    // À côté d'AlbertOS s'il y est, sinon parmi les programmes de l'ordinateur.
    let beside = std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name(PROGRAM));
    let program = named
        .or_else(|| beside.filter(|path| path.is_file()))
        .unwrap_or_else(|| PROGRAM.into());
    let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
    let child = Command::new(program)
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    ours.set_nonblocking(true)?;
    Ok((UnixStream::from_std(ours)?, Some(child)))
}

/// Un travail confié aux moteurs ; l'abandonner l'annule.
struct Job {
    id: u64,
    line: Line,
    replies: mpsc::UnboundedReceiver<Message<Reply>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // Fini ou non, les moteurs peuvent l'oublier ; s'ils sont tombés, il n'y est plus.
        if lock(&self.line.jobs).remove(&self.id).is_some() {
            drop(self.line.asks.try_send(Message {
                job: self.id,
                body: Ask::Cancel,
                sound: Vec::new(),
            }));
        }
    }
}

impl Job {
    async fn ask(&self, body: Ask, sound: Vec<u8>) -> Result<(), Error> {
        let job = self.id;
        let sent = self.line.asks.send(Message { job, body, sound }).await;
        sent.map_err(|_closed| stopped())
    }

    async fn reply(&mut self) -> Result<Message<Reply>, Error> {
        let reply = self.replies.recv().await.ok_or_else(stopped)?;
        match reply.body {
            Reply::Failed { detail } => Err(Error::provider(tr!(
                "Les moteurs vocaux de l’appareil ont échoué"
            ))
            .with_source(detail)),
            _ => Ok(reply),
        }
    }

    /// Envoie le micro jusqu'au bout ; rend une réponse arrivée avant.
    async fn feed(
        &mut self,
        audio: &mut mpsc::Receiver<Vec<u8>>,
    ) -> Result<Option<Message<Reply>>, Error> {
        loop {
            tokio::select! {
                reply = self.reply() => return reply.map(Some),
                chunk = audio.recv() => match chunk {
                    Some(chunk) => self.ask(Ask::Sound, chunk).await?,
                    None => break,
                },
            }
        }
        self.ask(Ask::End, Vec::new()).await?;
        Ok(None)
    }

    async fn answer(&mut self) -> Result<Message<Reply>, Error> {
        let reply = timeout(ANSWER, self.reply()).await;
        reply.unwrap_or_else(|_elapsed| Err(stopped()))
    }
}

/// Transcription ou voix, par les moteurs de l'appareil.
#[derive(Debug, Clone)]
pub struct Speech {
    engines: Engines,
    /// Modèle ou voix.
    name: String,
}

impl Speech {
    fn about(&self) -> Vec<(&'static str, String)> {
        vec![(
            tr!("Moteur"),
            tr!("Dans l’appareil ({name})", name = self.name),
        )]
    }
}

#[async_trait]
impl SpeechToText for Speech {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.about()
    }

    async fn transcribe(&self, mut audio: mpsc::Receiver<Vec<u8>>) -> Result<String, Error> {
        let mut job = self.engines.job(Ask::Transcribe).await?;
        let reply = match job.feed(&mut audio).await? {
            Some(reply) => reply,
            None => job.answer().await?,
        };
        match reply.body {
            Reply::Text { text } => Ok(text),
            _ => Err(stopped()),
        }
    }
}

#[async_trait]
impl TextToSpeech for Speech {
    fn details(&self) -> Vec<(&'static str, String)> {
        self.about()
    }

    async fn synthesize(
        &self,
        text: &str,
        audio: mpsc::Sender<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let (text, voice) = (text.to_owned(), self.name.clone());
        let mut job = self.engines.job(Ask::Speak { text, voice }).await?;
        loop {
            let reply = job.answer().await?;
            let Reply::Sound { rate } = reply.body else {
                return Ok(());
            };
            let format = AudioFormat {
                rate,
                width: 2,
                channels: 1,
            };
            if audio.send((format, reply.sound)).await.is_err() {
                return Ok(());
            }
        }
    }
}

/// Mot de réveil, par les moteurs de l'appareil.
#[derive(Debug, Clone)]
pub struct Wake {
    engines: Engines,
}

#[async_trait]
impl WakeWord for Wake {
    async fn detect(&self, mut audio: mpsc::Receiver<Vec<u8>>) -> Result<bool, Error> {
        let words = Vec::new();
        let mut job = self.engines.job(Ask::Listen { words }).await?;
        let reply = match job.feed(&mut audio).await? {
            Some(reply) => reply,
            None => job.answer().await?,
        };
        Ok(matches!(reply.body, Reply::Heard { .. }))
    }
}
