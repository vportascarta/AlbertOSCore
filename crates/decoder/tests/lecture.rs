//! Lit de vrais médias par le vrai programme, depuis des serveurs locaux.
//!
//! `cargo test -p albertos-decoder -- --ignored` ; demande `ffmpeg` sur l'ordinateur.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use albertos_core::reach::Reach;
use albertos_link::media::Work;
use albertos_media::decoder::{Decoder, Output};
use albertos_media::source::Source;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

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
