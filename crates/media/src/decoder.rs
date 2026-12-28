//! Liaison avec `albertos-decoder`.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use albertos_core::Error;
use albertos_core::media::Chapter;
use albertos_core::reach::Reach;
use albertos_i18n::tr;
use albertos_link::media::{FromDecoder, Input, ToDecoder, Work};
use albertos_link::{Message, decode, sizes};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::process::{Child, Command};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::relay::{Line, Route};
use crate::source::Source;
use crate::trust::Known;

/// Socket que systemd garde ouverte dans l'image ; ailleurs, le programme est lancé d'ici.
const SOCKET: &str = "/run/albertos-decoder.sock";
const PROGRAM: &str = "albertos-decoder";
/// Images et descriptions préparées à la fois, à part de ce qui joue.
const AT_ONCE: usize = 2;
/// Attente d'une image ou d'une description : nettement sous la limite d'un appel de module.
const ANSWER: Duration = Duration::from_secs(20);
/// Messages en attente ; au-delà, `ffmpeg` patiente.
const QUEUE: usize = 16;
/// Pour une vidéo, dont chaque image pèse des mégaoctets.
const FRAMES: usize = 4;

/// Ce que rend un travail qui dure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Morceau de son, 48 kHz, 16 bits, stéréo.
    Sound(Vec<u8>),
    /// Image entière, en rouge, vert et bleu.
    Frame(Vec<u8>),
    /// Titre en cours d'une radio.
    Title(String),
    /// Fin normale.
    Done,
    /// Échec, avec le détail pour le journal.
    Failed(String),
}

/// Description d'un média.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    /// Largeur et hauteur de l'image, telle qu'elle s'affiche.
    pub picture: Option<(u32, u32)>,
    /// Images par seconde ; aucune pour une photo ou une pochette.
    pub rate: Option<f64>,
    /// Vrai s'il y a du son.
    pub sound: bool,
    /// Vrai si l'image n'est qu'une pochette.
    pub cover: bool,
    /// Format de l'image, sinon du son.
    pub codec: String,
    /// Durée, inconnue pour un direct.
    pub seconds: Option<f64>,
    /// Titre inscrit dans le fichier.
    pub title: String,
    /// Artiste inscrit dans le fichier.
    pub artist: String,
    /// Album inscrit dans le fichier.
    pub album: String,
    /// Chapitres inscrits dans le fichier.
    pub chapters: Vec<Chapter>,
}

/// Accès au programme qui décode. Les clones partagent leurs limites.
#[derive(Debug, Clone)]
pub struct Decoder {
    /// Programme à lancer, pour les essais ; sinon, celui de l'image ou de l'ordinateur.
    program: Option<PathBuf>,
    known: Known,
    slots: Arc<Semaphore>,
}

impl Decoder {
    /// Ce qui manque pour lire un média. L'image a tout ; un ordinateur, pas toujours.
    #[must_use]
    pub fn missing(&self) -> Option<&'static str> {
        if self.program.is_none() && Path::new(SOCKET).exists() {
            return None;
        }
        let names = ["ffmpeg", "ffprobe"];
        if !names.iter().all(|name| exists(Path::new(name))) {
            return Some("ffmpeg");
        }
        (!exists(&program(self.program.as_deref()))).then_some(PROGRAM)
    }

    /// Prépare l'accès ; `certificates` retient les caméras déjà vues.
    #[must_use]
    pub fn new(certificates: PathBuf) -> Self {
        Self {
            program: std::env::var_os("ALBERTOS_DECODER").map(PathBuf::from),
            known: Known::open(certificates),
            slots: Arc::new(Semaphore::new(AT_ONCE)),
        }
    }

    /// Lance `program` au lieu de celui de l'image.
    #[must_use]
    pub fn with_program(mut self, program: PathBuf) -> Self {
        self.program = Some(program);
        self
    }

    /// Décrit un média.
    ///
    /// # Errors
    ///
    /// Échoue s'il ne répond pas, n'est pas permis ou est illisible.
    pub async fn probe(&self, source: &Source) -> Result<Info, Error> {
        let bytes = self.result(source, Work::Probe).await?;
        let described: Described =
            serde_json::from_slice(&bytes).map_err(|error| unreadable().with_source(error))?;
        Ok(described.into())
    }

    /// Une image JPEG, de la taille donnée au plus.
    ///
    /// # Errors
    ///
    /// Échoue comme [`Decoder::probe`], ou s'il n'y a pas d'image.
    pub async fn still(
        &self,
        source: &Source,
        (width, height): (u32, u32),
        start: f64,
    ) -> Result<Vec<u8>, Error> {
        let work = Work::Still {
            width: width.max(16),
            height: height.max(16),
            start,
        };
        self.result(source, work).await
    }

    /// Texte d'un fichier PDF ; vide s'il n'a que des images.
    ///
    /// # Errors
    ///
    /// Échoue s'il est illisible ou protégé.
    pub async fn text(&self, source: &Source) -> Result<String, Error> {
        let bytes = self.result(source, Work::Text).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn result(&self, source: &Source, work: Work) -> Result<Vec<u8>, Error> {
        let answer = async {
            let slot = self.slots.acquire().await;
            let _slot = slot.map_err(|error| unreadable().with_source(error))?;
            let mut session = self.connect(source, work).await?;
            let mut result = None;
            while let Some(reply) = session.replies.recv().await {
                match reply {
                    Raw::Result(bytes) => result = Some(bytes),
                    Raw::Output(Output::Done) => break,
                    Raw::Output(Output::Failed(detail)) => {
                        return Err(unreadable().with_source(detail));
                    }
                    Raw::Output(_) => {}
                }
            }
            result.ok_or_else(unreadable)
        };
        let late = || Error::tool(tr!("Le média ne répond pas"));
        timeout(ANSWER, answer).await.map_err(|_elapsed| late())?
    }

    /// Joue un média, son ou film. Abandonner la valeur rendue l'arrête.
    ///
    /// # Errors
    ///
    /// Échoue si le programme ne démarre pas ; la suite se dit par [`Output::Failed`].
    pub async fn play(&self, source: &Source, work: Work) -> Result<Session, Error> {
        self.connect(source, work).await
    }

    async fn connect(&self, source: &Source, work: Work) -> Result<Session, Error> {
        let missing = |error| Error::tool(tr!("Le décodeur ne démarre pas")).with_source(error);
        let (stream, child) = reach_program(self.program.as_deref())
            .await
            .map_err(missing)?;
        let (input, route) = split(source);
        // Une image de vidéo pèse des mégaoctets : elles attendent dans `ffmpeg`, pas ici.
        let room = match work {
            Work::Film { .. } => FRAMES,
            _ => QUEUE,
        };
        let (read, mut write) = stream.into_split();
        let (orders, mut queue) = mpsc::channel::<Message<ToDecoder>>(QUEUE);
        let open = Message {
            job: 0,
            body: ToDecoder::Open { input, work },
            sound: Vec::new(),
        };
        let open = open.encode().map_err(missing)?;
        write.write_all(&open).await.map_err(missing)?;
        let (replies, received) = mpsc::channel(room);
        let mut tasks = JoinSet::new();
        tasks.spawn(async move {
            while let Some(message) = queue.recv().await {
                let Ok(bytes) = message.encode() else { break };
                if write.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let known = self.known.clone();
        tasks.spawn(async move {
            let lost = tr!("décodeur interrompu").to_owned();
            if receive(read, &orders, &replies, route, known)
                .await
                .is_err()
            {
                drop(replies.send(Raw::Output(Output::Failed(lost))).await);
            }
        });
        Ok(Session {
            replies: received,
            _tasks: tasks,
            _child: child,
        })
    }
}

fn unreadable() -> Error {
    Error::tool(tr!("Média illisible"))
}

enum Raw {
    Result(Vec<u8>),
    Output(Output),
}

/// Un travail en cours ; l'abandonner arrête `ffmpeg`.
pub struct Session {
    replies: mpsc::Receiver<Raw>,
    _tasks: JoinSet<()>,
    _child: Option<Child>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Session {
    /// Suite du travail ; rien une fois qu'il est fini.
    pub async fn next(&mut self) -> Option<Output> {
        loop {
            match self.replies.recv().await? {
                Raw::Output(output) => return Some(output),
                Raw::Result(_) => {}
            }
        }
    }
}

/// Sépare ce que le programme doit savoir de ce que le relais contrôle.
fn split(source: &Source) -> (Input, Route) {
    match source {
        // Le lecteur l'écoute lui-même ; ici, elle n'existe pas.
        Source::Input(_) => {
            let path = String::new();
            (Input::File { path }, Route::Proxy(Reach::default()))
        }
        Source::File(path) => {
            let path = path.to_string_lossy().into_owned();
            (Input::File { path }, Route::Proxy(Reach::default()))
        }
        Source::Address {
            url,
            headers,
            reach,
        } if url.scheme().starts_with("http") => {
            let input = Input::Web {
                url: url.to_string(),
                headers: headers.clone(),
            };
            (input, Route::Proxy(reach.clone()))
        }
        Source::Address { url, reach, .. } => {
            let account = match (url.username(), url.password()) {
                ("", None) => String::new(),
                (name, password) => format!("{name}:{}@", password.unwrap_or_default()),
            };
            let mut path = url.path().to_owned();
            if let Some(query) = url.query() {
                path = format!("{path}?{query}");
            }
            let route = Route::Camera(url.clone(), reach.clone());
            (Input::Camera { account, path }, route)
        }
    }
}

/// Lit les messages du programme et fait vivre ses connexions, jusqu'à la fin du travail.
async fn receive(
    mut read: OwnedReadHalf,
    orders: &mpsc::Sender<Message<ToDecoder>>,
    replies: &mpsc::Sender<Raw>,
    route: Route,
    known: Known,
) -> std::io::Result<()> {
    let mut lines = HashMap::new();
    let mut running = JoinSet::new();
    loop {
        let message = next(&mut read).await?;
        let output = match message.body {
            FromDecoder::Connect => {
                let (sender, from) = mpsc::unbounded_channel();
                let room = Line::room();
                lines.insert(message.job, (sender, Arc::clone(&room)));
                let line = Line {
                    id: message.job,
                    from,
                    to: orders.clone(),
                    room,
                };
                running.spawn(line.serve(route.clone(), known.clone()));
                continue;
            }
            FromDecoder::Data => {
                if let Some((sender, _)) = lines.get(&message.job) {
                    drop(sender.send(message.sound));
                }
                continue;
            }
            FromDecoder::Read { bytes } => {
                if let Some((_, room)) = lines.get(&message.job) {
                    room.add_permits(bytes);
                }
                continue;
            }
            FromDecoder::Shut => {
                if let Some((_, room)) = lines.remove(&message.job) {
                    room.close();
                }
                continue;
            }
            FromDecoder::Result => Raw::Result(message.sound),
            FromDecoder::Sound => Raw::Output(Output::Sound(message.sound)),
            FromDecoder::Frame => Raw::Output(Output::Frame(message.sound)),
            FromDecoder::Title { text } => Raw::Output(Output::Title(text)),
            FromDecoder::Done => Raw::Output(Output::Done),
            FromDecoder::Failed { detail } => Raw::Output(Output::Failed(detail)),
        };
        let last = matches!(&output, Raw::Output(Output::Done | Output::Failed(_)));
        if replies.send(output).await.is_err() || last {
            return Ok(());
        }
    }
}

async fn next(read: &mut OwnedReadHalf) -> std::io::Result<Message<FromDecoder>> {
    let mut start = [0; 8];
    read.read_exact(&mut start).await?;
    let (header, sound) = sizes(start)?;
    let (mut header, mut sound) = (vec![0; header], vec![0; sound]);
    read.read_exact(&mut header).await?;
    read.read_exact(&mut sound).await?;
    decode(&header, sound)
}

/// Programme à lancer : à côté d'AlbertOS s'il y est, sinon parmi ceux de l'ordinateur.
fn program(named: Option<&Path>) -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .map(|path| path.with_file_name(PROGRAM));
    named
        .map(Path::to_owned)
        .or_else(|| beside.filter(|path| path.is_file()))
        .unwrap_or_else(|| PROGRAM.into())
}

/// Vrai si `program` est un fichier, ou un nom que l'ordinateur connaît.
fn exists(program: &Path) -> bool {
    if program.components().count() > 1 {
        return program.is_file();
    }
    let folders = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&folders).any(|folder| folder.join(program).is_file())
}

/// Rejoint le service de l'image, ou lance le programme.
async fn reach_program(named: Option<&Path>) -> std::io::Result<(UnixStream, Option<Child>)> {
    if named.is_none() && Path::new(SOCKET).exists() {
        return Ok((UnixStream::connect(SOCKET).await?, None));
    }
    let program = program(named);
    let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
    // Le fermer suffit : il voit la fin de la socket et arrête `ffmpeg` avec lui.
    let child = Command::new(program)
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::null())
        .spawn()?;
    ours.set_nonblocking(true)?;
    Ok((UnixStream::from_std(ours)?, Some(child)))
}

/// Description rendue par `ffprobe`.
#[derive(Deserialize)]
struct Described {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    format: Format,
    #[serde(default)]
    chapters: Vec<Mark>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Mark {
    start_time: String,
    tags: HashMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Format {
    duration: Option<String>,
    tags: HashMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stream {
    codec_type: String,
    codec_name: String,
    width: u32,
    height: u32,
    avg_frame_rate: String,
    nb_frames: Option<String>,
    disposition: HashMap<String, i32>,
    tags: HashMap<String, String>,
    side_data_list: Vec<SideData>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SideData {
    rotation: Option<f64>,
}

impl From<Described> for Info {
    fn from(described: Described) -> Self {
        let Described {
            streams,
            format,
            chapters,
        } = described;
        let kind = |kind: &str| streams.iter().find(|stream| stream.codec_type == kind);
        let (video, audio) = (kind("video"), kind("audio"));
        let tag = |name: &str| {
            let all = [Some(&format.tags), audio.map(|stream| &stream.tags)];
            let mut found = all.into_iter().flatten().flatten();
            let found = found.find(|(key, _)| key.eq_ignore_ascii_case(name));
            found.map_or_else(String::new, |(_, value)| value.trim().to_owned())
        };
        let turned = video.is_some_and(|stream| {
            let sides = stream.side_data_list.iter();
            let mut turns = sides.filter_map(|side| side.rotation);
            turns.any(|turn| (turn.abs() % 180.0 - 90.0).abs() < 1.0)
        });
        let seconds = format.duration.and_then(|text| text.parse().ok());
        let rate = video.and_then(|stream| {
            let (up, down) = stream.avg_frame_rate.split_once('/')?;
            let (up, down): (f64, f64) = (up.parse().ok()?, down.parse().ok()?);
            (down > 0.0 && up > 0.0).then(|| up / down)
        });
        let still = audio.is_none() && seconds.is_some_and(|seconds: f64| seconds < 0.1)
            || video.is_some_and(|stream| {
                matches!(stream.codec_name.as_str(), "png" | "webp") && audio.is_none()
            });
        let single = video.is_some_and(|stream| stream.nb_frames.as_deref() == Some("1"));
        let picture = |stream: &Stream| match (stream.width, stream.height) {
            (0, _) | (_, 0) => None,
            (width, height) if turned => Some((height, width)),
            size => Some(size),
        };
        Self {
            picture: video.and_then(picture),
            // `ffprobe` donne 25 images par seconde à une photo seule.
            rate: rate.filter(|_| !single && !still),
            sound: audio.is_some(),
            cover: video.is_some_and(|stream| stream.disposition.get("attached_pic") == Some(&1)),
            codec: video
                .or(audio)
                .map_or_else(String::new, |stream| stream.codec_name.clone()),
            seconds,
            title: tag("title"),
            artist: tag("artist"),
            album: tag("album"),
            chapters: chapters
                .into_iter()
                .filter_map(|mut mark| {
                    let start = mark.start_time.parse().ok()?;
                    let title = mark.tags.remove("title").unwrap_or_default();
                    Some(Chapter { title, start })
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(json: &str) -> Info {
        serde_json::from_str::<Described>(json).unwrap().into()
    }

    #[test]
    fn reconnait_un_son_une_photo_et_un_film() {
        let song = info(
            r#"{"streams":[{"codec_type":"audio","codec_name":"mp3"},
            {"codec_type":"video","codec_name":"mjpeg","width":500,"height":500,
             "avg_frame_rate":"0/0","disposition":{"attached_pic":1}}],
            "chapters":[{"start_time":"0.000000","tags":{"title":"Thème"}},{"start_time":"61.5"}],
            "format":{"duration":"183.5","tags":{"TITLE":"So What","artist":"Miles Davis"}}}"#,
        );
        assert_eq!(song.chapters[0].title, "Thème");
        assert!((song.chapters[1].start - 61.5).abs() < 1e-9);
        assert!(song.sound && song.cover && song.rate.is_none());
        assert_eq!(
            (song.title.as_str(), song.seconds),
            ("So What", Some(183.5))
        );
        let photo = info(
            r#"{"streams":[{"codec_type":"video","codec_name":"mjpeg","width":4032,"height":3024,
            "avg_frame_rate":"25/1","side_data_list":[{"rotation":-90}]}],
            "format":{"duration":"0.040000"}}"#,
        );
        assert_eq!((photo.picture, photo.rate), (Some((3_024, 4_032)), None));
        let camera = info(
            r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1280,"height":720,
            "avg_frame_rate":"15/1"},{"codec_type":"audio","codec_name":"pcm_alaw"}],"format":{}}"#,
        );
        assert_eq!((camera.rate, camera.seconds), (Some(15.0), None));
        assert!(camera.sound && !camera.cover);
    }
}
