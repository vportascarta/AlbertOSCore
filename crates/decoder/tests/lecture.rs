//! Lit de vrais médias par le vrai programme, depuis des serveurs locaux.
//!
//! `cargo test -p albertos-decoder -- --ignored` ; demande `ffmpeg` sur l'ordinateur.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::database::Database;
use albertos_core::media::{Genre, Kept, Kind, Order, Origin, Picture, Playing, State};
use albertos_core::reach::Reach;
use albertos_core::voice::{Lane, Speaker};
use albertos_link::media::Work;
use albertos_media::capture::Input;
use albertos_media::decoder::{Decoder, Output};
use albertos_media::player::{About, Item, Player};
use albertos_media::shelf::Shelf;
use albertos_media::source::Source;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use wyoming::AudioFormat;

fn make(file: &Path, options: &[&str]) {
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-y"]).args(options).arg(file);
    assert!(command.status().unwrap().success(), "{}", file.display());
}

const TONE: [&str; 4] = ["-f", "lavfi", "-i", "sine=duration=3"];
const FILM: [&str; 4] = [
    "-f",
    "lavfi",
    "-i",
    "testsrc=duration=3:size=320x180:rate=10",
];

fn decoder(folder: &Path) -> Decoder {
    Decoder::new(folder.join("cameras.json"))
        .with_program(PathBuf::from(env!("CARGO_BIN_EXE_albertos-decoder")))
}

/// Sert les fichiers de `folder` ; `/ailleurs` renvoie à `other`. Compte ses connexions.
async fn web(folder: PathBuf, other: String) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::Relaxed);
            let (folder, other) = (folder.clone(), other.clone());
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if stream.read_line(&mut head).await.unwrap_or(0) == 0 {
                        return;
                    }
                }
                let name = head.split(' ').nth(1).unwrap().trim_start_matches('/');
                let answer = if name == "ailleurs" {
                    format!("HTTP/1.1 302 Found\r\nLocation: {other}\r\nContent-Length: 0\r\n\r\n")
                        .into()
                } else if name == "radio" {
                    radio(&std::fs::read(folder.join("son.mp3")).unwrap())
                } else {
                    let content = std::fs::read(folder.join(name)).unwrap_or_default();
                    let mut answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                        content.len()
                    )
                    .into_bytes();
                    answer.extend(content);
                    answer
                };
                drop(stream.get_mut().write_all(&answer).await);
            });
        }
    });
    (port, count)
}

/// Le même son, avec un titre glissé dedans comme le font les radios.
fn radio(sound: &[u8]) -> Vec<u8> {
    let mut answer =
        b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nicy-metaint: 4000\r\n\r\n".to_vec();
    for chunk in sound.chunks(4_000) {
        answer.extend(chunk);
        if chunk.len() == 4_000 {
            let mut title = b"StreamTitle='Miles - So What';".to_vec();
            title.resize(48, 0);
            answer.push(3);
            answer.extend(title);
        }
    }
    answer
}

/// Joue jusqu'à la fin, et rend les octets de son, le nombre d'images et les titres.
async fn play(
    decoder: &Decoder,
    source: &Source,
    work: Work,
) -> Result<(usize, usize, Vec<String>), String> {
    let mut session = decoder.play(source, work).await.unwrap();
    let (mut sound, mut frames, mut titles) = (0, 0, Vec::new());
    loop {
        match session.next().await.expect("une fin") {
            Output::Sound(bytes) => sound += bytes.len(),
            Output::Frame(frame) => {
                assert_eq!(frame.len(), 160 * 90 * 3);
                frames += 1;
            }
            Output::Title(title) => titles.push(title),
            Output::Done => return Ok((sound, frames, titles)),
            Output::Failed(detail) => return Err(detail),
        }
    }
}

fn address(url: &str, rules: &[&str]) -> Source {
    Source::address(url, Vec::new(), Reach::new(rules)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn lit_le_reseau_par_le_relais() {
    let folder = tempfile::tempdir().unwrap();
    make(&folder.path().join("son.mp3"), &TONE);
    let hls = [&TONE[..], &["-c:a", "aac", "-hls_time", "1"]].concat();
    make(&folder.path().join("son.m3u8"), &hls);
    let decoder = decoder(folder.path());
    let (hidden, visits) = web(folder.path().to_owned(), String::new()).await;
    let (port, _) = web(
        folder.path().to_owned(),
        format!("http://localhost:{hidden}/son.mp3"),
    )
    .await;
    let rule = format!("127.0.0.1:{port} media");
    let sound = Work::Sound { start: 0.0 };
    // Trois secondes de stéréo en 16 bits, à la marge près de l'encodeur.
    let whole = 500_000..640_000;
    for name in ["son.mp3", "son.m3u8", "radio"] {
        let source = address(&format!("http://127.0.0.1:{port}/{name}"), &[&rule]);
        let (bytes, _, titles) = play(&decoder, &source, sound.clone()).await.unwrap();
        assert!(whole.contains(&bytes), "{name} : {bytes}");
        assert_eq!(titles.is_empty(), name != "radio", "{titles:?}");
    }
    // Une redirection ne mène pas où la règle ne va pas.
    let away = format!("http://127.0.0.1:{port}/ailleurs");
    let refused = play(&decoder, &address(&away, &[&rule]), sound.clone()).await;
    refused.unwrap_err();
    assert_eq!(visits.load(Ordering::Relaxed), 0);
    let both = [rule.as_str(), &format!("localhost:{hidden} media")];
    play(&decoder, &address(&away, &both), sound).await.unwrap();
    assert_eq!(visits.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn lit_les_fichiers() {
    let folder = tempfile::tempdir().unwrap();
    let film = folder.path().join("film.mp4");
    let both = [
        &FILM[..],
        &TONE,
        &["-c:v", "libx264", "-pix_fmt", "yuv420p"],
    ]
    .concat();
    make(&film, &both);
    let decoder = decoder(folder.path());
    let source = Source::File(film);
    let info = decoder.probe(&source).await.unwrap();
    assert_eq!((info.picture, info.sound), (Some((320, 180)), true));
    assert!(info.rate.is_some() && info.seconds.unwrap() > 2.9);
    let still = decoder.still(&source, (200, 200), 1.0).await.unwrap();
    assert!(still.starts_with(&[0xFF, 0xD8]), "un JPEG");
    let work = |start| Work::Film {
        start,
        width: 160,
        height: 90,
        rate: 10,
        sound: true,
        live: false,
    };
    let (sound, frames, _) = play(&decoder, &source, work(0.0)).await.unwrap();
    assert_eq!(frames, 30);
    assert!((500_000..640_000).contains(&sound), "{sound}");
    let (_, frames, _) = play(&decoder, &source, work(2.0)).await.unwrap();
    assert_eq!(frames, 10);
    let missing = Source::File(folder.path().join("rien.mp3"));
    decoder.probe(&missing).await.unwrap_err();
    // Abandonné en route, il ne laisse rien derrière lui.
    let mut session = decoder.play(&source, work(0.0)).await.unwrap();
    session.next().await.unwrap();
    drop(session);
}

/// Caméra réduite au son : PCMU, en paquets RTP dans la connexion elle-même.
async fn camera(stream: impl AsyncRead + AsyncWrite + Unpin) -> Vec<String> {
    let mut stream = BufReader::new(stream);
    let mut asked = Vec::new();
    loop {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if stream.read_line(&mut head).await.unwrap_or(0) == 0 {
                return asked;
            }
        }
        let mut words = head.split(' ');
        let (method, url) = (words.next().unwrap().to_owned(), words.next().unwrap());
        let number = head
            .lines()
            .find_map(|line| line.strip_prefix("CSeq: "))
            .unwrap();
        asked.push(format!("{method} {url}"));
        let allowed = head.contains("Authorization: Basic bW9pOnNlY3JldA==");
        let (status, more, body) = match method.as_str() {
            "OPTIONS" => ("200 OK", "Public: DESCRIBE, SETUP, PLAY\r\n".to_owned(), ""),
            _ if !allowed => (
                "401 Unauthorized",
                "WWW-Authenticate: Basic realm=\"c\"\r\n".to_owned(),
                "",
            ),
            "DESCRIBE" => (
                "200 OK",
                // L'adresse que la caméra se connaît, pas celle que `ffmpeg` a demandée.
                "Content-Base: rtsp://camera.maison/flux/\r\nContent-Type: application/sdp\r\n"
                    .to_owned(),
                "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=e\r\nt=0 0\r\nm=audio 0 RTP/AVP 0\r\na=control:son\r\n",
            ),
            "SETUP" => (
                "200 OK",
                "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n".to_owned(),
                "",
            ),
            _ => ("200 OK", String::new(), ""),
        };
        let answer = format!(
            "RTSP/1.0 {status}\r\nCSeq: {number}\r\nSession: 1\r\n{more}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.get_mut().write_all(answer.as_bytes()).await.unwrap();
        if method == "PLAY" {
            break;
        }
    }
    for rank in 0..400_u16 {
        let mut packet = vec![b'$', 0, 0, 172, 0x80, 0];
        packet.extend(rank.to_be_bytes());
        packet.extend((u32::from(rank) * 160).to_be_bytes());
        packet.extend(1_u32.to_be_bytes());
        packet.extend([0x55; 160]);
        if stream.get_mut().write_all(&packet).await.is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    asked
}

fn certificate() -> TlsAcceptor {
    let made = rcgen::generate_simple_self_signed(["camera".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key);
    TlsAcceptor::from(Arc::new(config.unwrap()))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn joint_une_camera() {
    let folder = tempfile::tempdir().unwrap();
    let decoder = decoder(folder.path());
    let sound = Work::Sound { start: 0.0 };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = tokio::spawn(async move { camera(listener.accept().await.unwrap().0).await });
    let rule = "127.0.0.1:* media";
    let source = address(&format!("rtsp://moi:secret@127.0.0.1:{port}/flux"), &[rule]);
    let heard = |result: Result<(usize, usize, Vec<String>), String>| match result {
        Ok((bytes, ..)) => bytes > 100_000,
        Err(detail) => {
            assert!(!detail.contains("secret"), "{detail}");
            false
        }
    };
    assert!(heard(play(&decoder, &source, sound.clone()).await));
    assert!(served.await.unwrap().len() >= 5);

    // Chiffrée : le premier certificat est retenu, un autre est refusé.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (first, second) = (certificate(), certificate());
    tokio::spawn(async move {
        for acceptor in [first.clone(), first, second] {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(stream) = acceptor.accept(stream).await {
                camera(stream).await;
            }
        }
    });
    let source = address(
        &format!("rtsps://moi:secret@127.0.0.1:{port}/flux"),
        &[rule],
    );
    for expected in [true, true, false] {
        assert_eq!(
            heard(play(&decoder, &source, sound.clone()).await),
            expected
        );
    }
}

/// Haut-parleur qui avale tout, au rythme d'un vrai ou presque, et compte.
#[derive(Default)]
struct Ear {
    heard: AtomicUsize,
    playing: AtomicUsize,
}

struct Here<'a>(&'a Ear);

impl Drop for Here<'_> {
    fn drop(&mut self) {
        self.0.playing.fetch_sub(1, Ordering::Relaxed);
    }
}

#[async_trait::async_trait]
impl Speaker for Ear {
    async fn play(
        &self,
        lane: Lane,
        mut audio: tokio::sync::mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        assert_eq!(lane, Lane::Music);
        self.playing.fetch_add(1, Ordering::Relaxed);
        let _here = Here(self);
        while let Some((format, bytes)) = audio.recv().await {
            assert_eq!((format.rate, format.channels), (48_000, 2));
            self.heard.fetch_add(bytes.len(), Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }
}

fn item(source: Source, title: &str) -> Item {
    Item {
        source,
        title: title.to_owned(),
        subtitle: String::new(),
        fallback: String::new(),
        cover: None,
        cover_url: String::new(),
        live: false,
        genre: None,
        chapters: Vec::new(),
        remote: None,
        origin: Some(Origin {
            source: "essai".to_owned(),
            item: title.to_owned(),
        }),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
#[expect(clippy::too_many_lines, reason = "une seule histoire, dans l'ordre")]
async fn le_lecteur_joue_sa_file_et_montre_une_photo() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| folder.path().join(name);
    let tags = ["-metadata", "title=Titre", "-metadata", "artist=Artiste"];
    make(&file("un.mp3"), &[&TONE[..], &tags].concat());
    make(
        &file("deux.flac"),
        &["-f", "lavfi", "-i", "sine=duration=20"],
    );
    make(
        &file("photo.jpg"),
        &[&FILM[..], &["-frames:v", "1"]].concat(),
    );
    let ear = Arc::new(Ear::default());
    let shelf = Shelf::new(Database::open(&file("history.db")).unwrap());
    let player = Player::new(
        decoder(folder.path()),
        Arc::clone(&ear) as Arc<dyn Speaker>,
        shelf.clone(),
    );
    let mut watch = player.watch();
    let source = |name: &str| Source::File(file(name));
    let songs = vec![
        item(source("un.mp3"), ""),
        item(source("deux.flac"), "Deux"),
    ];
    let id = player.open("a", "Essai", songs, 0).unwrap();
    let wait = Duration::from_secs(10);
    macro_rules! until {
        ($test:expr) => {{
            let found = tokio::time::timeout(wait, watch.wait_for($test)).await;
            let playing: Playing = found.expect("à temps").unwrap().clone();
            playing
        }};
    }
    let first = until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.state == State::Playing))
    .sound
    .unwrap();
    assert_eq!(
        (first.title.as_str(), first.subtitle.as_str()),
        ("Titre", "Artiste")
    );
    assert!(first.has_next && first.length.unwrap() > 2.9);
    // Le premier fini, le suivant vient seul.
    let second = until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.title == "Deux" && now.position > 1.0));
    assert!(!second.sound.unwrap().has_next);
    assert!(ear.heard.load(Ordering::Relaxed) > 600_000);

    // Une photo ne coupe pas la musique ; un autre module n'y touche pas.
    let photo = player
        .open("b", "Photos", vec![item(source("photo.jpg"), "Photo")], 0)
        .unwrap();
    let shown = until!(|p| p.view.as_ref().is_some_and(|now| now.picture.is_some()));
    let view = shown.view.as_ref().unwrap();
    assert_eq!((view.kind, &view.state), (Kind::Photo, &State::Playing));
    assert_eq!(shown.sound.unwrap().state, State::Playing);
    player.close("a", photo).unwrap_err();
    assert_eq!(player.status("b", id), None);
    player.close("b", photo).unwrap();
    until!(|p| p.view.is_none());

    // Pause, reprise au même endroit, avance, favori.
    player.order(Order::Pause);
    let paused = until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.state == State::Paused));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        ear.playing.load(Ordering::Relaxed),
        0,
        "rien ne sort en pause"
    );
    let at = paused.sound.unwrap().position;
    player.order(Order::Resume);
    until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.state == State::Playing && now.position >= at));
    player.order(Order::Seek(15.0));
    until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.position >= 15.0 && now.state == State::Playing));
    player.order(Order::Favorite(true));
    until!(|p| p.sound.as_ref().is_some_and(|now| now.favorite));
    assert_eq!(shelf.favorites()[0].title, "Deux");
    assert_eq!(shelf.recent().len(), 3);
    // Un titre touché dans la liste ; un rang absent ne fait rien.
    player.order(Order::Pick(7));
    player.order(Order::Pick(0));
    let picked = until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.place == 0 && now.state == State::Playing));
    let queue = &picked.sound.as_ref().unwrap().queue;
    assert_eq!((queue.len(), queue[1].title.as_str()), (2, "Deux"));
    player.leave("autre");
    player.leave("a");
    until!(|p| p.sound.is_none());

    // Illisible : une phrase, pas un silence.
    std::fs::write(file("faux.mp3"), "rien").unwrap();
    player
        .open("a", "Essai", vec![item(source("faux.mp3"), "Faux")], 0)
        .unwrap();
    until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| matches!(now.state, State::Failed(_))));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn un_livre_se_parcourt_par_chapitres() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| folder.path().join(name);
    let player = Player::new(
        decoder(folder.path()),
        Arc::new(Ear::default()),
        Shelf::new(Database::open(&file("history.db")).unwrap()),
    );
    let mut watch = player.watch();
    let source = |name: &str| Source::File(file(name));
    macro_rules! until {
        ($test:expr) => {{
            let found = tokio::time::timeout(Duration::from_secs(10), watch.wait_for($test)).await;
            let playing: Playing = found.expect("à temps").unwrap().clone();
            playing
        }};
    }
    // Un livre : « suivant » mène au chapitre suivant, « précédent » au début du sien.
    std::fs::write(
        file("chapitres.txt"),
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=40000\ntitle=Départ\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=40000\nEND=90000\ntitle=Arrivée\n",
    )
    .unwrap();
    let marks = file("chapitres.txt");
    make(
        &file("livre.m4b"),
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=duration=90",
            "-i",
            marks.to_str().unwrap(),
            "-map",
            "0:a",
            "-map_metadata",
            "1",
            "-c:a",
            "aac",
            "-f",
            "mp4",
        ],
    );
    player
        .open("a", "Essai", vec![item(source("livre.m4b"), "Livre")], 0)
        .unwrap();
    let book = until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.title == "Livre" && now.state == State::Playing))
    .sound
    .unwrap();
    let titles: Vec<_> = book.chapters.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(
        (titles, book.chapter()),
        (vec!["Départ", "Arrivée"], Some(0))
    );
    player.order(Order::Next);
    until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.chapter() == Some(1) && now.state == State::Playing));
    player.order(Order::Previous);
    until!(|p| p
        .sound
        .as_ref()
        .is_some_and(|now| now.chapter() == Some(0) && now.state == State::Playing));
    // Fermé puis rouvert, il reprend où l'on s'était arrêté, et au début près de la fin.
    assert_eq!(book.genre, Genre::Book);
    for (at, from) in [(45.0, 45.0), (75.0, 0.0)] {
        player.order(Order::Seek(at));
        until!(|p| p
            .sound
            .as_ref()
            .is_some_and(|now| now.position > at + 0.5 && now.state == State::Playing));
        player.order(Order::Stop);
        until!(|p| p.sound.is_none());
        player
            .open("a", "Essai", vec![item(source("livre.m4b"), "Livre")], 0)
            .unwrap();
        let again = until!(|p| p
            .sound
            .as_ref()
            .is_some_and(|now| now.state == State::Playing));
        let position = again.sound.unwrap().position;
        assert!((from..from + 3.0).contains(&position), "{at} : {position}");
    }
}

/// Prend le son à sa vitesse, comme une vraie carte.
struct Card;

#[async_trait::async_trait]
impl Speaker for Card {
    async fn play(
        &self,
        _: Lane,
        mut audio: tokio::sync::mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        let start = tokio::time::Instant::now();
        let mut length = 0.0;
        while let Some((_, bytes)) = audio.recv().await {
            length += f64::from(u32::try_from(bytes.len()).unwrap()) / 192_000.0;
            tokio::time::sleep_until(start + Duration::from_secs_f64(length)).await;
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn une_video_suit_son_son() {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| folder.path().join(name);
    make(
        &file("film.mp4"),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=640x360:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=6",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ],
    );
    let player = Player::new(
        decoder(folder.path()),
        Arc::new(Card),
        Shelf::new(Database::open(&file("history.db")).unwrap()),
    );
    player.set_screen(320, 240);
    let (mut frames, mut watch) = (player.frames(), player.watch());
    let movie = item(Source::File(file("film.mp4")), "Film");
    player.open("a", "Essai", vec![movie], 0).unwrap();
    let limit = Duration::from_secs(10);
    let first = tokio::time::timeout(limit, frames.wait_for(Option::is_some)).await;
    let first = first.expect("une image").unwrap().clone().unwrap();
    // Réduite à l'écran, sans déformer.
    assert_eq!((first.width, first.height), (320, 180));
    assert_eq!(first.pixels.len(), 320 * 180 * 3);
    let (start, mut seen, mut last) = (tokio::time::Instant::now(), 1, first);
    while start.elapsed() < Duration::from_secs(3) {
        tokio::time::timeout(limit, frames.changed())
            .await
            .expect("la suite")
            .unwrap();
        let frame = frames.borrow_and_update().clone().unwrap();
        assert_ne!(frame, last, "chaque image est nouvelle");
        (seen, last) = (seen + 1, frame);
    }
    let now = player.now().view.unwrap();
    assert_eq!((now.kind, now.genre), (Kind::Film, Genre::Film));
    println!("{seen} images en 3 s, à {} s", now.position);
    assert!((65..=80).contains(&seen), "{seen}");
    assert!((2.0..3.6).contains(&now.position), "{}", now.position);
    // Coupé, le film continue sans son ; en pause, l'image reste.
    player.order(Order::Mute(true));
    let muted = |playing: &Playing| {
        let view = playing.view.as_ref();
        view.is_some_and(|now| now.muted && now.state == State::Playing)
    };
    tokio::time::timeout(limit, watch.wait_for(muted))
        .await
        .unwrap()
        .unwrap();
    player.order(Order::Pause);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(frames.borrow_and_update().is_some());
    assert!(!frames.has_changed().unwrap());
    // Fermé, l'écran n'en garde rien, et le film reprendra là.
    player.order(Order::Stop);
    tokio::time::timeout(limit, frames.wait_for(Option::is_none))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn une_radio_change_de_pochette_avec_le_morceau() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("son.flac");
    make(&file, &["-f", "lavfi", "-i", "sine=duration=60"]);
    let player = Player::new(
        decoder(folder.path()),
        Arc::new(Ear::default()),
        Shelf::new(Database::open(&folder.path().join("history.db")).unwrap()),
    );
    let mut watch = player.watch();
    let station = Item {
        live: true,
        ..item(Source::File(file), "Station")
    };
    let id = player.open("a", "Radio", vec![station], 0).unwrap();
    let picture = |byte| Picture(Arc::new(vec![byte]));
    let named = |title: &str| About {
        title: title.to_owned(),
        subtitle: "Station".to_owned(),
        cover: None,
    };
    let wait = Duration::from_secs(10);
    let playing = watch.wait_for(|playing| {
        let sound = playing.sound.as_ref();
        sound.is_some_and(|now| now.state == State::Playing)
    });
    drop(tokio::time::timeout(wait, playing).await.expect("à temps"));
    player.update("a", id, named("Un")).unwrap();
    player.set_cover("a", id, 0, "Un", picture(1)).unwrap();
    // Trouvée trop tard, celle d'un autre morceau ne se montre pas.
    player.set_cover("a", id, 0, "Zéro", picture(0)).unwrap();
    player.update("a", id, named("Un")).unwrap();
    player.order(Order::Pause);
    let paused = watch.wait_for(|playing| {
        let sound = playing.sound.as_ref();
        sound.is_some_and(|now| now.state == State::Paused)
    });
    let shown = tokio::time::timeout(wait, paused).await.expect("à temps");
    let shown = shown.unwrap().sound.clone().unwrap();
    assert_eq!(shown.picture, Some(picture(1)));
    // Le morceau suivant ne garde pas la pochette du précédent.
    player.update("a", id, named("Deux")).unwrap();
    let next = watch.wait_for(|playing| {
        let sound = playing.sound.as_ref();
        sound.is_some_and(|now| now.title == "Deux")
    });
    let shown = tokio::time::timeout(wait, next).await.expect("à temps");
    assert_eq!(shown.unwrap().sound.as_ref().unwrap().picture, None);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn un_telephone_ne_reste_pas_dans_les_derniers() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("son.flac");
    make(&file, &["-f", "lavfi", "-i", "sine=duration=5"]);
    let shelf = Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
    let ear = Arc::new(Ear::default());
    let player = Player::new(decoder(folder.path()), ear, shelf.clone());
    let mut watch = player.watch();
    let phone = Source::Input(Input {
        device: "nulle-part".to_owned(),
        volume: 50,
    });
    for (source, title) in [(phone, "Téléphone"), (Source::File(file), "Fichier")] {
        player
            .open("a", "Essai", vec![item(source, title)], 0)
            .unwrap();
        let started = watch.wait_for(|playing| {
            let sound = playing.sound.as_ref();
            sound.is_some_and(|now| now.title == title && now.state != State::Opening)
        });
        let limit = Duration::from_secs(10);
        drop(tokio::time::timeout(limit, started).await.expect("à temps"));
        player.order(Order::Favorite(true));
    }
    let limit = tokio::time::Instant::now() + Duration::from_secs(5);
    while shelf.favorites().is_empty() && tokio::time::Instant::now() < limit {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let titles = |kept: Vec<Kept>| kept.into_iter().map(|kept| kept.title).collect::<Vec<_>>();
    assert_eq!(titles(shelf.recent()), ["Fichier"]);
    assert_eq!(titles(shelf.favorites()), ["Fichier"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande ffmpeg"]
async fn une_video_1080p_tient_son_rythme() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("film.mp4");
    let picture = "testsrc2=duration=6:size=1920x1080:rate=30";
    make(&file, &["-f", "lavfi", "-i", picture, "-c:v", "mpeg4"]);
    let player = Player::new(
        decoder(folder.path()),
        Arc::new(Card),
        Shelf::new(Database::open(&folder.path().join("history.db")).unwrap()),
    );
    player.set_screen(1_920, 1_080);
    let mut frames = player.frames();
    let movie = item(Source::File(file), "Film");
    player.open("a", "Essai", vec![movie], 0).unwrap();
    let limit = Duration::from_secs(10);
    let first = tokio::time::timeout(limit, frames.wait_for(Option::is_some)).await;
    let size = first.expect("une image").unwrap().clone().unwrap();
    assert_eq!(
        (size.width, size.height),
        (1_920, 1_080),
        "sans être réduite"
    );
    let (start, mut seen) = (tokio::time::Instant::now(), 1);
    while start.elapsed() < Duration::from_secs(3) {
        let next = tokio::time::timeout(limit, frames.changed()).await;
        next.expect("la suite").unwrap();
        frames.borrow_and_update();
        seen += 1;
    }
    println!("{seen} images de 1080p en 3 s");
    assert!(seen >= 80, "{seen}");
}
