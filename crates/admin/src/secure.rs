//! Connexions chiffrées, avec un certificat que l'appareil se fait lui-même.
//!
//! Aucune autorité ne peut signer pour `albertos.local` : le navigateur avertit à
//! la première visite, et l'empreinte affichée à l'écran permet de vérifier. On
//! n'envoie jamais `Strict-Transport-Security`, qui interdirait de passer outre.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use albertos_core::Error;
use albertos_core::config::write_private;
use albertos_i18n::tr;
use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{Instant, Sleep, sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use tokio_rustls::server::TlsStream;

const FILE: &str = "identity.json";
/// Au-delà de 825 jours, les appareils d'Apple refusent sans laisser le choix.
const LIFE: Duration = Duration::from_hours(800 * 24);
/// Renouvelé avant que le navigateur ne s'en plaigne.
const RENEW: Duration = Duration::from_hours(30 * 24);
/// L'horloge d'un navigateur peut retarder.
const MARGIN: Duration = Duration::from_hours(24);

/// Connexions ouvertes en tout, et par appareil du réseau.
const MAX_OPEN: usize = 64;
const MAX_PER_PEER: usize = 16;
/// Temps laissé pour s'annoncer, puis pour rester sans rien dire.
const HELLO: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_mins(1);
/// Premier octet d'une connexion TLS.
const HANDSHAKE: u8 = 0x16;

/// Certificat de l'appareil et sa clé.
#[derive(Clone)]
pub struct Identity {
    acceptor: TlsAcceptor,
    fingerprint: Arc<str>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    certificate: String,
    key: String,
    /// Fin de validité, en secondes depuis 1970.
    expires: u64,
}

impl Identity {
    /// Lit l'identité gardée dans `folder`, ou en crée une.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est pas accessible en écriture.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        let path = folder.join(FILE);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let known = std::fs::read(&path)
            .ok()
            .and_then(|content| serde_json::from_slice::<Stored>(&content).ok())
            .filter(|stored| stored.expires > (now + RENEW).as_secs());
        if let Some(identity) = known.and_then(|stored| Self::load(&stored).ok()) {
            return Ok(identity);
        }
        let stored = create()?;
        let content = serde_json::to_vec(&stored).map_err(failed)?;
        write_private(&path, &content).map_err(failed)?;
        Self::load(&stored)
    }

    fn load(stored: &Stored) -> Result<Self, Error> {
        let decode = |text: &str| BASE64_STANDARD.decode(text).map_err(failed);
        let certificate = decode(&stored.certificate)?;
        let digest = albertos_host::digest(&certificate).to_ascii_uppercase();
        let pairs: Vec<&str> = (0..digest.len() / 2)
            .map(|index| &digest[index * 2..index * 2 + 2])
            .collect();
        let key = PrivatePkcs8KeyDer::from(decode(&stored.key)?);
        let provider = Arc::new(aws_lc_rs::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(failed)?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate)], key.into())
            .map_err(failed)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            fingerprint: pairs.join(":").into(),
        })
    }

    /// Empreinte SHA-256, telle que les navigateurs l'affichent.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

fn failed(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::config(tr!("Certificat de l'administration indisponible")).with_source(error)
}

fn create() -> Result<Stored, Error> {
    let names = ["albertos.local".to_owned(), "localhost".to_owned()];
    let mut params = rcgen::CertificateParams::new(names).map_err(failed)?;
    let mut name = rcgen::DistinguishedName::new();
    name.push(rcgen::DnType::CommonName, "AlbertOS");
    params.distinguished_name = name;
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let now = SystemTime::now();
    params.not_before = (now - MARGIN).into();
    params.not_after = (now + LIFE).into();
    let key = rcgen::KeyPair::generate().map_err(failed)?;
    let certificate = params.self_signed(&key).map_err(failed)?;
    let expires = (now + LIFE).duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok(Stored {
        certificate: BASE64_STANDARD.encode(certificate.der()),
        key: BASE64_STANDARD.encode(key.serialize_der()),
        expires: expires.as_secs(),
    })
}

/// Appareil au bout d'une connexion.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Peer(pub(crate) IpAddr);

impl Connected<IncomingStream<'_, SecureListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, SecureListener>) -> Self {
        Self(stream.remote_addr().ip())
    }
}

/// Port qui n'accepte que des connexions chiffrées, en nombre limité.
pub(crate) struct SecureListener {
    ready: mpsc::Receiver<(Secure, SocketAddr)>,
    address: SocketAddr,
}

impl SecureListener {
    pub(crate) fn new(listener: TcpListener, identity: Identity) -> io::Result<Self> {
        let address = listener.local_addr()?;
        let (sender, ready) = mpsc::channel(MAX_OPEN);
        tokio::spawn(accept(listener, identity.acceptor, sender));
        Ok(Self { ready, address })
    }
}

impl Listener for SecureListener {
    type Io = Secure;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Secure, SocketAddr) {
        match self.ready.recv().await {
            Some(ready) => ready,
            // L'accueil s'est arrêté avec le programme.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}

type Peers = Arc<Mutex<HashMap<IpAddr, usize>>>;

/// Place occupée par une connexion, rendue à sa fermeture.
struct Place {
    peers: Peers,
    peer: IpAddr,
    _open: OwnedSemaphorePermit,
}

impl Place {
    fn take(open: &Arc<Semaphore>, peers: &Peers, peer: IpAddr) -> Option<Self> {
        let permit = Arc::clone(open).try_acquire_owned().ok()?;
        let mut counts = peers.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(peer).or_default();
        if *count >= MAX_PER_PEER {
            return None;
        }
        *count += 1;
        drop(counts);
        Some(Self {
            peers: Arc::clone(peers),
            peer,
            _open: permit,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut counts = self.peers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.peer) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.peer);
            }
        }
    }
}

async fn accept(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    ready: mpsc::Sender<(Secure, SocketAddr)>,
) {
    let open = Arc::new(Semaphore::new(MAX_OPEN));
    let peers = Peers::default();
    loop {
        let (stream, address) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("administration : connexion refusée"));
                sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        // Pleine, la page se ferme aux nouveaux venus plutôt que de tout ralentir.
        let Some(place) = Place::take(&open, &peers, address.ip()) else {
            continue;
        };
        let (acceptor, ready) = (acceptor.clone(), ready.clone());
        tokio::spawn(async move {
            // Un appareil lent ou muet n'occupe que sa propre tâche.
            if let Ok(Ok(Some(stream))) = timeout(HELLO, greet(stream, &acceptor)).await {
                let secure = Secure {
                    stream,
                    idle: Box::pin(sleep(IDLE)),
                    _place: place,
                };
                // L'administration a pu s'arrêter entre-temps.
                drop(ready.send((secure, address)).await);
            }
        });
    }
}

/// Chiffre la connexion, ou renvoie vers `https` qui l'a oublié.
async fn greet(
    mut stream: TcpStream,
    acceptor: &TlsAcceptor,
) -> io::Result<Option<TlsStream<TcpStream>>> {
    let mut first = [0];
    stream.peek(&mut first).await?;
    if first[0] == HANDSHAKE {
        return acceptor.accept(stream).await.map(Some);
    }
    let mut request = vec![0; 4_096];
    let length = stream.read(&mut request).await?;
    let request = String::from_utf8_lossy(&request[..length]);
    let host = request.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim())
    });
    let safe = |host: &&str| {
        host.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    };
    if let Some(host) = host.filter(safe) {
        let reply = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://{host}/\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(reply.as_bytes()).await?;
        stream.shutdown().await?;
    }
    Ok(None)
}

/// Connexion chiffrée, fermée si elle reste silencieuse.
pub(crate) struct Secure {
    stream: TlsStream<TcpStream>,
    idle: Pin<Box<Sleep>>,
    _place: Place,
}

impl Secure {
    fn heard(&mut self) {
        self.idle.as_mut().reset(Instant::now() + IDLE);
    }
}

impl AsyncRead for Secure {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Poll::Ready(result) = Pin::new(&mut self.stream).poll_read(cx, buf) {
            self.heard();
            return Poll::Ready(result);
        }
        ready!(self.idle.as_mut().poll(cx));
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl AsyncWrite for Secure {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = ready!(Pin::new(&mut self.stream).poll_write(cx, buf));
        self.heard();
        Poll::Ready(result)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garde_la_meme_identite() {
        let folder = tempfile::tempdir().unwrap();
        let first = Identity::open(folder.path()).unwrap();
        assert_eq!(first.fingerprint().len(), 95);
        let again = Identity::open(folder.path()).unwrap();
        assert_eq!(first.fingerprint(), again.fingerprint());
        // Illisible, elle est refaite : la page doit toujours pouvoir s'ouvrir.
        std::fs::write(folder.path().join(FILE), "abîmé").unwrap();
        let new = Identity::open(folder.path()).unwrap();
        assert_ne!(first.fingerprint(), new.fingerprint());
    }
}
