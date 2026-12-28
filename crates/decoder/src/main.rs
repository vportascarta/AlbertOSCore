//! Fait lire un média à `ffmpeg`, à part d'AlbertOS.
//!
//! Un média vient souvent d'Internet, et un décodeur vidéo est un gros programme en C : ce
//! qui le ferait dérailler ne doit rien trouver autour de lui. Ce programme reçoit un
//! travail par la socket de son entrée standard ([`albertos_link::media`]), choisit seul les
//! options de `ffmpeg`, et rend le résultat. `ffmpeg` ne connaît que la boucle locale : ce
//! qu'il y ouvre est transmis à AlbertOS, qui décide où cela mène.

mod command;
mod text;
mod tunnel;

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use albertos_link::media::{FromDecoder, Input, RATE, ToDecoder, Work};
use albertos_link::{Message, read};

use crate::tunnel::Tunnels;

/// Son envoyé à la fois : un vingtième de seconde.
const BLOCK: usize = RATE as usize / 20 * 4;
/// Résultat le plus long d'un travail qui n'en a qu'un.
const MOST: u64 = 15 * 1024 * 1024;
/// Dernières lignes de `ffmpeg` gardées pour expliquer un échec.
const LINES: usize = 6;

/// Bout d'écriture partagé entre les fils.
#[derive(Clone)]
struct Outlet(Arc<Mutex<UnixStream>>);

impl Outlet {
    fn send(&self, job: u64, body: FromDecoder, sound: Vec<u8>) -> io::Result<()> {
        let mut stream = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Message { job, body, sound }.write(&mut *stream)
    }
}

/// Arrête `ffmpeg` quand AlbertOS raccroche, ou quand le travail est fini.
struct Running(Arc<Mutex<Child>>);

impl Drop for Running {
    fn drop(&mut self) {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drop(child.kill());
        drop(child.wait());
    }
}

fn main() -> io::Result<()> {
    // Si la mémoire manque, le noyau doit choisir ce programme, pas l'écran.
    drop(std::fs::write("/proc/self/oom_score_adj", "800"));
    let mut stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let outlet = Outlet(Arc::new(Mutex::new(stream.try_clone()?)));
    let Some(Message {
        body: ToDecoder::Open { input, work },
        ..
    }) = read(&mut stream)?
    else {
        return Err(io::Error::other(
            "le premier message doit donner le travail",
        ));
    };
    if work == Work::Text {
        // AlbertOS raccroche pour arrêter.
        thread::spawn(move || {
            while let Ok(Some(_)) = read::<ToDecoder>(&mut stream) {}
            std::process::exit(0);
        });
        let body = match text::extract(&input) {
            Ok(text) => {
                outlet.send(0, FromDecoder::Result, text.into_bytes())?;
                FromDecoder::Done
            }
            Err(detail) => FromDecoder::Failed { detail },
        };
        return outlet.send(0, body, Vec::new());
    }
    let tunnels = match input {
        Input::File { .. } => None,
        Input::Web { .. } | Input::Camera { .. } => Some(Tunnels::open(outlet.clone())?),
    };
    let port = tunnels.as_ref().map(Tunnels::port);
    let sound = match work {
        Work::Film { sound: true, .. } => Some(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?),
        _ => None,
    };
    let heard = match &sound {
        Some(listener) => Some(listener.local_addr()?.port()),
        None => None,
    };
    let secret = match &input {
        Input::Camera { account, .. } => account.clone(),
        Input::Web { .. } | Input::File { .. } => String::new(),
    };
    let mut child = command::build(&input, &work, port, heard)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (Some(stdout), Some(stderr)) = (stdout, stderr) else {
        return Err(io::Error::other("ffmpeg n'a pas de sortie"));
    };
    let child = Arc::new(Mutex::new(child));
    // AlbertOS raccroche pour arrêter : la lecture se termine, et le programme avec elle.
    let running = Running(Arc::clone(&child));
    thread::spawn(move || {
        let _running = running;
        while let Ok(Some(message)) = read::<ToDecoder>(&mut stream) {
            if let Some(tunnels) = &tunnels {
                tunnels.receive(message);
            }
        }
        std::process::exit(0);
    });
    let titles = outlet.clone();
    let errors = thread::spawn(move || listen(stderr, &titles));
    let sent = forward(stdout, &work, sound, &outlet);
    let status = child
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .wait()?;
    let mut detail = errors.join().unwrap_or_default();
    if !secret.is_empty() {
        detail = detail.replace(&secret, "");
    }
    // Rendre une image vide n'est pas une réussite, même si `ffmpeg` s'en contente.
    let body = if status.success() && sent? > 0 {
        FromDecoder::Done
    } else {
        FromDecoder::Failed { detail }
    };
    outlet.send(0, body, Vec::new())
}

/// Transmet ce que rend `ffmpeg`, et dit combien d'octets.
fn forward(
    stdout: impl Read,
    work: &Work,
    sound: Option<TcpListener>,
    outlet: &Outlet,
) -> io::Result<u64> {
    match *work {
        Work::Probe | Work::Text | Work::Still { .. } => {
            let mut result = Vec::new();
            let size = stdout.take(MOST).read_to_end(&mut result)?;
            if size > 0 {
                outlet.send(0, FromDecoder::Result, result)?;
            }
            Ok(size as u64)
        }
        Work::Sound { .. } => blocks(stdout, BLOCK, |block| {
            outlet.send(0, FromDecoder::Sound, block)
        }),
        Work::Film { width, height, .. } => {
            let (ended, end) = channel::<()>();
            if let Some(listener) = sound {
                let outlet = outlet.clone();
                thread::spawn(move || {
                    let _ended = ended;
                    if let Ok((stream, _)) = listener.accept() {
                        drop(blocks(stream, BLOCK, |block| {
                            outlet.send(0, FromDecoder::Sound, block)
                        }));
                    }
                });
            } else {
                drop(ended);
            }
            let size = width as usize * height as usize * 3;
            let total = blocks(stdout, size, |frame| {
                if frame.len() < size {
                    return Ok(());
                }
                outlet.send(0, FromDecoder::Frame, frame)
            })?;
            // La fin du son suit celle des images ; sans connexion, il ne viendra pas.
            let _ended = end.recv_timeout(Duration::from_secs(2));
            Ok(total)
        }
    }
}

/// Lit par morceaux de `size` octets ; le dernier peut être plus court.
fn blocks(
    mut from: impl Read,
    size: usize,
    mut give: impl FnMut(Vec<u8>) -> io::Result<()>,
) -> io::Result<u64> {
    let mut total = 0;
    loop {
        let mut block = Vec::with_capacity(size);
        let read = from.by_ref().take(size as u64).read_to_end(&mut block)?;
        if read == 0 {
            return Ok(total);
        }
        total += read as u64;
        give(block)?;
    }
}

/// Suit ce que dit `ffmpeg` : les titres d'une radio, et ses dernières plaintes.
fn listen(stderr: impl Read, outlet: &Outlet) -> String {
    let mut last: VecDeque<String> = VecDeque::new();
    for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        if let Some((_, text)) = line.split_once("Metadata update for StreamTitle: ") {
            let text = text.trim().to_owned();
            drop(outlet.send(0, FromDecoder::Title { text }, Vec::new()));
        } else if line.contains("[error]") || line.contains("[fatal]") {
            if last.len() == LINES {
                last.pop_front();
            }
            last.push_back(line.trim().to_owned());
        }
    }
    Vec::from(last).join("\n")
}

/// Programme `name`, à côté de celui-ci s'il y est, sinon parmi ceux de l'ordinateur.
fn program(name: &str) -> Command {
    let mut command = Command::new(name);
    // Ni proxy, ni réglage venu d'ailleurs.
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coupe_en_morceaux() {
        let mut sizes = Vec::new();
        let total = blocks(&[0; 25][..], 10, |block| {
            sizes.push(block.len());
            Ok(())
        });
        assert_eq!(total.unwrap(), 25);
        assert_eq!(sizes, [10, 10, 5]);
    }

    #[test]
    fn suit_les_titres_et_les_erreurs() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let outlet = Outlet(Arc::new(Mutex::new(theirs)));
        let text = "[http @ 0x1] [verbose] Metadata update for StreamTitle: Miles - So What\n\
                    [info] Stream #0\n[error] Connection refused\n";
        assert_eq!(
            listen(text.as_bytes(), &outlet),
            "[error] Connection refused"
        );
        let message: Message<FromDecoder> = read(&mut &ours).unwrap().unwrap();
        let text = "Miles - So What".to_owned();
        assert_eq!(message.body, FromDecoder::Title { text });
    }
}
