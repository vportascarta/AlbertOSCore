//! Connexions que `ffmpeg` ouvre sur la boucle locale, transmises à AlbertOS.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use albertos_link::Message;
use albertos_link::media::{CHUNK, FromDecoder, ToDecoder};

use crate::Outlet;

type Lines = Arc<Mutex<HashMap<u64, Sender<Vec<u8>>>>>;

fn lock(lines: &Lines) -> MutexGuard<'_, HashMap<u64, Sender<Vec<u8>>>> {
    lines.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Port local, et les connexions qui y sont ouvertes.
pub struct Tunnels {
    port: u16,
    lines: Lines,
}

impl Tunnels {
    /// Ouvre un port et transmet ce qui s'y connecte.
    pub fn open(outlet: Outlet) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let lines = Lines::default();
        let kept = Arc::clone(&lines);
        thread::spawn(move || {
            for (stream, line) in listener.incoming().flatten().zip(1..) {
                if connect(stream, line, &kept, &outlet).is_err() {
                    return;
                }
            }
        });
        Ok(Self { port, lines })
    }

    /// Port à donner à `ffmpeg`.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Donne à sa connexion ce qu'AlbertOS a reçu pour elle.
    pub fn receive(&self, message: Message<ToDecoder>) {
        match message.body {
            ToDecoder::Data => {
                if let Some(line) = lock(&self.lines).get(&message.job) {
                    drop(line.send(message.sound));
                }
            }
            // La suite de la file est encore écrite, puis la connexion se ferme.
            ToDecoder::Shut => {
                lock(&self.lines).remove(&message.job);
            }
            ToDecoder::Open { .. } => {}
        }
    }
}

fn connect(stream: TcpStream, line: u64, lines: &Lines, outlet: &Outlet) -> io::Result<()> {
    drop(stream.set_nodelay(true));
    let (sender, queue) = channel::<Vec<u8>>();
    lock(lines).insert(line, sender);
    outlet.send(line, FromDecoder::Connect, Vec::new())?;
    let (mut from, mut to) = (stream.try_clone()?, stream);
    let said = outlet.clone();
    thread::spawn(move || {
        // AlbertOS n'envoie que ce que cette file a déjà rendu : elle reste courte.
        for bytes in queue {
            let read = FromDecoder::Read { bytes: bytes.len() };
            if to.write_all(&bytes).is_err() || said.send(line, read, Vec::new()).is_err() {
                break;
            }
        }
        drop(to.shutdown(Shutdown::Write));
    });
    let (outlet, lines) = (outlet.clone(), Arc::clone(lines));
    thread::spawn(move || {
        let mut chunk = vec![0; CHUNK];
        while let Ok(size @ 1..) = from.read(&mut chunk) {
            if outlet
                .send(line, FromDecoder::Data, chunk[..size].to_vec())
                .is_err()
            {
                break;
            }
        }
        lock(&lines).remove(&line);
        drop(outlet.send(line, FromDecoder::Shut, Vec::new()));
    });
    Ok(())
}
