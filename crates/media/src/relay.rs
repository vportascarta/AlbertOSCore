//! Relais entre `ffmpeg`, qui n'a pas de réseau, et les adresses permises.
//!
//! Chaque connexion est contrôlée ici, y compris celles que demandent une redirection ou la
//! suite d'un flux en morceaux. Le contrôle porte sur l'adresse trouvée, et c'est à elle que
//! l'on se connecte : un nom ne peut pas changer entre les deux.

use std::io::{Error, ErrorKind, Result};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use albertos_core::reach::{Means, Permit, Reach, is_public, usual_port};
use albertos_i18n::tr;
use albertos_link::Message;
use albertos_link::media::{CHUNK, ToDecoder, WINDOW};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, lookup_host};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use url::Url;

use crate::trust::{self, Known};

/// Attente d'une connexion.
const PATIENCE: Duration = Duration::from_secs(10);
/// Demande la plus longue faite au proxy, en-têtes compris.
const MOST_HEAD: usize = 64 * 1024;

/// Où mènent les connexions d'un travail.
#[derive(Debug, Clone)]
pub enum Route {
    /// Partout où les règles le permettent : `ffmpeg` nous parle comme à un proxy.
    Proxy(Reach),
    /// À une seule adresse.
    Camera(Url, Reach),
}

/// Une connexion de `ffmpeg`.
pub struct Line {
    /// Son numéro.
    pub id: u64,
    /// Octets qu'il envoie.
    pub from: mpsc::UnboundedReceiver<Vec<u8>>,
    /// Vers le programme.
    pub to: mpsc::Sender<Message<ToDecoder>>,
    /// Octets que le programme peut encore recevoir.
    pub room: Arc<Semaphore>,
}

impl Line {
    /// Prépare la place d'une connexion.
    pub fn room() -> Arc<Semaphore> {
        Arc::new(Semaphore::new(WINDOW))
    }

    async fn send(&self, bytes: Vec<u8>) -> Result<()> {
        let size = u32::try_from(bytes.len()).map_err(Error::other)?;
        let place = self.room.acquire_many(size).await;
        place.map_err(Error::other)?.forget();
        let message = Message {
            job: self.id,
            body: ToDecoder::Data,
            sound: bytes,
        };
        self.to.send(message).await.map_err(Error::other)
    }

    /// Mène la connexion à bout, puis la ferme.
    pub async fn serve(mut self, route: Route, known: Known) {
        let result = match route {
            Route::Proxy(reach) => self.proxy(&reach).await,
            Route::Camera(url, reach) => self.camera(&url, &reach, &known).await,
        };
        if let Err(error) = result {
            tracing::debug!(%error, "{}", tr!("connexion d'un média terminée"));
        }
        let message = Message {
            job: self.id,
            body: ToDecoder::Shut,
            sound: Vec::new(),
        };
        // Le programme a pu s'arrêter avant.
        drop(self.to.send(message).await);
    }

    async fn camera(&mut self, url: &Url, reach: &Reach, known: &Known) -> Result<()> {
        let secure = url.scheme() == "rtsps";
        let host = url.host_str().unwrap_or_default();
        let port = url.port().or_else(|| usual_port(url.scheme()));
        let port = port.ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
        let stream = dial(reach, secure, host, port).await?;
        if !secure {
            return self.join(stream).await;
        }
        let home = !is_public(stream.peer_addr()?.ip());
        let place = format!("{host}:{port}");
        let config = trust::client(known, &place, home).map_err(Error::other)?;
        let name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned());
        let name = name.map_err(Error::other)?;
        let connector = TlsConnector::from(Arc::new(config));
        let stream = timeout(PATIENCE, connector.connect(name, stream)).await??;
        self.join(stream).await
    }

    async fn proxy(&mut self, reach: &Reach) -> Result<()> {
        let mut head = Vec::new();
        let end = loop {
            if let Some(end) = head.windows(4).position(|four| four == b"\r\n\r\n") {
                break end + 4;
            }
            if head.len() > MOST_HEAD {
                return Err(ErrorKind::InvalidData.into());
            }
            let Some(bytes) = self.from.recv().await else {
                return Ok(());
            };
            head.extend(bytes);
        };
        let rest = head.split_off(end);
        let request = Request::read(&head).ok_or_else(|| Error::from(ErrorKind::InvalidData))?;
        let stream = dial(reach, request.secure, &request.host, request.port).await;
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                let answer =
                    "HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
                self.send(answer.into()).await?;
                return Err(error);
            }
        };
        if request.secure {
            self.send(b"HTTP/1.1 200 OK\r\n\r\n".to_vec()).await?;
        } else {
            stream.write_all(request.head.as_bytes()).await?;
        }
        stream.write_all(&rest).await?;
        self.join(stream).await
    }

    /// Relie les deux bouts jusqu'à ce que le serveur ou `ffmpeg` raccroche.
    async fn join(&mut self, stream: impl AsyncRead + AsyncWrite + Send) -> Result<()> {
        let (mut read, mut write) = tokio::io::split(stream);
        let mut chunk = vec![0; CHUNK];
        loop {
            tokio::select! {
                bytes = self.from.recv() => match bytes {
                    Some(bytes) => write.write_all(&bytes).await?,
                    None => return Ok(()),
                },
                size = read.read(&mut chunk) => match size? {
                    0 => return Ok(()),
                    size => {
                        // Écrire peut attendre longtemps : une pause garde la connexion.
                        // `ffmpeg` qui raccroche pendant ce temps ferme aussi la place.
                        self.send(chunk[..size].to_vec()).await?;
                    }
                },
            }
        }
    }
}

/// Se connecte à `host` si les règles le permettent.
async fn dial(reach: &Reach, secure: bool, host: &str, port: u16) -> Result<TcpStream> {
    let refused = || {
        let place = format!("{host}:{port}");
        Error::new(
            ErrorKind::PermissionDenied,
            tr!("adresse non permise pour un média : {host}", host = place),
        )
    };
    let permit = reach.reaches(Means::Media, secure, host, port);
    let permit = permit.ok_or_else(refused)?;
    let name = host.trim_matches(['[', ']']);
    let found = timeout(PATIENCE, lookup_host((name, port))).await??;
    let found: Vec<SocketAddr> = found
        .filter(|address| permit == Permit::Named || is_public(address.ip()))
        .collect();
    if found.is_empty() {
        return Err(refused());
    }
    let stream = timeout(PATIENCE, TcpStream::connect(&*found)).await??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// Demande faite au proxy.
#[derive(Debug, PartialEq, Eq)]
struct Request {
    secure: bool,
    host: String,
    port: u16,
    /// Pour une demande en clair, ce qu'il faut envoyer au serveur.
    head: String,
}

impl Request {
    fn read(head: &[u8]) -> Option<Self> {
        let head = std::str::from_utf8(head).ok()?;
        let (first, lines) = head.split_once("\r\n")?;
        let mut words = first.split(' ');
        let (method, target, version) = (words.next()?, words.next()?, words.next()?);
        if method == "CONNECT" {
            let url = Url::parse(&format!("https://{target}")).ok()?;
            return Some(Self {
                secure: true,
                host: url.host_str()?.to_owned(),
                port: url.port().unwrap_or(443),
                head: String::new(),
            });
        }
        let url = Url::parse(target)
            .ok()
            .filter(|url| url.scheme() == "http")?;
        let mut path = url.path().to_owned();
        if let Some(query) = url.query() {
            path = format!("{path}?{query}");
        }
        // La connexion ne sert qu'une fois : la suivante sera contrôlée à son tour.
        let mut head = format!("{method} {path} {version}\r\nConnection: close\r\n");
        for line in lines.split("\r\n").filter(|line| !line.is_empty()) {
            let name = line.split(':').next().unwrap_or_default();
            if !name.eq_ignore_ascii_case("connection")
                && !name.to_ascii_lowercase().starts_with("proxy-")
            {
                head.push_str(line);
                head.push_str("\r\n");
            }
        }
        head.push_str("\r\n");
        Some(Self {
            secure: false,
            host: url.host_str()?.to_owned(),
            port: url.port().unwrap_or(80),
            head,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_demande_piegee_ne_l_arrete_pas() {
        let plain = b"GET http://a.ca:8000/flux?x=1 HTTP/1.1\r\nHost: a.ca:8000\r\n\r\n";
        let secret = b"CONNECT [2001:41d0::1]:443 HTTP/1.1\r\n\r\n";
        albertos_hostile::feed(&[plain, secret], |head| {
            if let Some(request) = Request::read(head).filter(|request| !request.secure) {
                // Une seule demande part, jamais une deuxième glissée dans la première.
                assert_eq!(request.head.matches("\r\n\r\n").count(), 1);
                assert!(request.head.ends_with("\r\n\r\n"));
            }
        });
    }

    #[test]
    fn lit_les_demandes_du_proxy() {
        let head = b"GET http://a.ca:8000/flux?x=1 HTTP/1.1\r\nHost: a.ca:8000\r\n\
                     Connection: keep-alive\r\nProxy-Authorization: x\r\nIcy-MetaData: 1\r\n\r\n";
        let request = Request::read(head).unwrap();
        assert_eq!((request.host.as_str(), request.port), ("a.ca", 8_000));
        assert_eq!(
            request.head,
            "GET /flux?x=1 HTTP/1.1\r\nConnection: close\r\nHost: a.ca:8000\r\nIcy-MetaData: 1\r\n\r\n"
        );
        let request = Request::read(b"CONNECT [2001:41d0::1]:443 HTTP/1.1\r\n\r\n").unwrap();
        assert!(request.secure && request.port == 443);
        for wrong in [
            "GET /flux HTTP/1.1\r\n\r\n",
            "GET https://a.ca/ HTTP/1.1\r\n\r\n",
            "x\r\n\r\n",
        ] {
            assert_eq!(Request::read(wrong.as_bytes()), None);
        }
    }

    #[tokio::test]
    async fn un_nom_public_ne_mene_pas_a_la_maison() {
        let reach = Reach::new(["http://* media"]);
        let error = dial(&reach, false, "localhost", 80).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    }
}
