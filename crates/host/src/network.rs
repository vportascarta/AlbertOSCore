use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use albertos_i18n::tr;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{HeaderValue, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Client, Method};
use tokio::net::{UdpSocket, lookup_host};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use url::Url;

/// Durée d'une requête, nettement sous la limite d'un appel de module.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Taille maximale d'une réponse ou d'un message : la liste d'états d'une grande
/// installation Home Assistant fait quelques mégaoctets.
const MAX_BODY: usize = 16 * 1024 * 1024;
/// WebSockets ouverts en même temps par un module.
const MAX_SOCKETS: usize = 4;
/// Messages en attente par connexion ; au-delà, on ralentit le serveur.
const QUEUE: usize = 64;
/// Kibioctets de messages en attente par module : assez pour deux des plus gros.
const WAITING: u32 = 32 * 1024;

/// Pause entre deux essais, en attendant le réseau.
const PROBE: Duration = Duration::from_millis(250);

/// Attend qu'une des adresses de `hosts` se résolve et qu'une route y mène, `limit` au plus.
/// Rien n'est envoyé à ces adresses. Sans adresse, il n'y a rien à attendre.
pub(crate) async fn ready(hosts: Vec<String>, limit: Duration) {
    let search = async {
        while !hosts.is_empty() {
            for host in &hosts {
                if is_reachable(host).await {
                    return;
                }
            }
            sleep(PROBE).await;
        }
    };
    // Passé ce délai, le module essaie quand même : son erreur dira ce qui manque.
    drop(timeout(limit, search).await);
}

async fn is_reachable(host: &str) -> bool {
    let Ok(url) = Url::parse(&format!("https://{}", host.trim())) else {
        return false;
    };
    let (Some(name), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return false;
    };
    let name = name.trim_matches(['[', ']']);
    let Ok(addresses) = lookup_host((name, port)).await else {
        return false;
    };
    for address in addresses {
        let local = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        // « Connecter » un socket UDP cherche seulement une route.
        if let Ok(socket) = UdpSocket::bind(local).await
            && socket.connect(address).await.is_ok()
        {
            return true;
        }
    }
    false
}

/// Événement d'un WebSocket, destiné au module qui l'a ouvert.
#[derive(Debug)]
pub(crate) enum Incoming {
    /// Le message garde sa place réservée jusqu'à ce que le module l'ait lu.
    Message(u32, String, OwnedSemaphorePermit),
    Closed(u32),
}

/// Réponse à une requête, telle que le serveur l'a donnée.
#[derive(Debug)]
pub(crate) struct Fetched {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

/// Accès réseau d'un module, limité aux hôtes approuvés.
#[derive(Debug)]
pub(crate) struct Network {
    http: Client,
    hosts: Vec<String>,
    sockets: HashMap<u32, mpsc::Sender<(String, OwnedSemaphorePermit)>>,
    room: Arc<Semaphore>,
    next: u32,
    inbox: mpsc::Sender<Incoming>,
}

impl Network {
    pub(crate) fn new(hosts: Vec<String>) -> Result<(Self, mpsc::Receiver<Incoming>), String> {
        // Une redirection pourrait mener à un hôte non approuvé.
        let http = Client::builder()
            .redirect(Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .user_agent(albertos_core::USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        let (inbox, received) = mpsc::channel(QUEUE);
        let network = Self {
            http,
            hosts,
            sockets: HashMap::new(),
            room: Arc::new(Semaphore::new(WAITING as usize)),
            next: 1,
            inbox,
        };
        Ok((network, received))
    }

    fn check(&self, url: &str, schemes: [&str; 2]) -> Result<Url, String> {
        let url = Url::parse(url).map_err(|error| tr!("adresse invalide : {error}", error))?;
        if !schemes.contains(&url.scheme()) {
            return Err(tr!(
                "protocole non permis : {scheme}",
                scheme = url.scheme()
            ));
        }
        if is_approved(&url, &self.hosts) {
            Ok(url)
        } else {
            Err(tr!(
                "hôte non approuvé : {host}",
                host = url.host_str().unwrap_or_default()
            ))
        }
    }

    /// Fait une requête de texte ; un statut autre que 2xx est une erreur.
    pub(crate) async fn request(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<String>,
    ) -> Result<String, String> {
        let body = body.map(String::into_bytes);
        let answer = self.fetch(method, url, headers, body).await?;
        let text = String::from_utf8_lossy(&answer.body).into_owned();
        if (200..300).contains(&answer.status) {
            Ok(text)
        } else {
            let detail: String = text.chars().take(300).collect();
            Err(tr!(
                "HTTP {status} : {detail}",
                status = answer.status,
                detail
            ))
        }
    }

    /// Fait une requête et rend la réponse telle quelle, quel que soit son statut.
    pub(crate) async fn fetch(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<Fetched, String> {
        let url = self.check(url, ["http", "https"])?;
        let method = Method::from_bytes(method.as_bytes()).map_err(|error| error.to_string())?;
        let mut request = self.http.request(method, url);
        for (name, value) in headers {
            // Un autre en-tête `Host` viserait un site différent sur le même serveur.
            if name.eq_ignore_ascii_case("host") {
                return Err(tr!("en-tête « Host » non permis").to_owned());
            }
            request = request.header(name, value);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        // L'adresse peut contenir un jeton : ne pas la répéter dans l'erreur.
        let mut response = request
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                (name.as_str().to_owned(), value)
            })
            .collect();
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| error.without_url().to_string())?
        {
            if body.len() + chunk.len() > MAX_BODY {
                return Err(tr!("réponse trop volumineuse").to_owned());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched {
            status,
            headers,
            body,
        })
    }

    pub(crate) async fn connect(&mut self, url: &str) -> Result<u32, String> {
        let url = self.check(url, ["ws", "wss"])?;
        self.sockets.retain(|_, sender| !sender.is_closed());
        if self.sockets.len() >= MAX_SOCKETS {
            return Err(tr!("trop de connexions ouvertes").to_owned());
        }
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|error| error.to_string())?;
        let name = HeaderValue::from_static(albertos_core::USER_AGENT);
        request.headers_mut().insert(USER_AGENT, name);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_BODY))
            .max_frame_size(Some(MAX_BODY));
        let connect = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
        let (socket, _response) = timeout(REQUEST_TIMEOUT, connect)
            .await
            .map_err(|_elapsed| tr!("connexion trop lente").to_owned())?
            .map_err(|error| error.to_string())?;

        let id = self.next;
        self.next += 1;
        let (sender, mut outgoing) = mpsc::channel::<(String, OwnedSemaphorePermit)>(QUEUE);
        self.sockets.insert(id, sender);
        let inbox = self.inbox.clone();
        let room = Arc::clone(&self.room);
        tokio::spawn(async move {
            let (mut write, mut read) = socket.split();
            loop {
                tokio::select! {
                    message = outgoing.recv() => {
                        // Le module a été arrêté, ou l'envoi échoue : fermer.
                        let Some((message, _room)) = message else { break };
                        if write.send(Message::text(message)).await.is_err() {
                            break;
                        }
                    }
                    message = read.next() => match message {
                        Some(Ok(Message::Text(text))) => {
                            let size = room_for(text.as_str());
                            // Le sémaphore n'est jamais fermé.
                            let Ok(place) = Arc::clone(&room).acquire_many_owned(size).await else {
                                break;
                            };
                            let event = Incoming::Message(id, text.as_str().to_owned(), place);
                            if inbox.send(event).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                        Some(Ok(_)) => {}
                    }
                }
            }
            // Sans destinataire, le module a disparu avec sa connexion.
            drop(inbox.send(Incoming::Closed(id)).await);
        });
        Ok(id)
    }

    pub(crate) fn send(&self, socket: u32, message: String) -> Result<(), String> {
        let place = Arc::clone(&self.room)
            .try_acquire_many_owned(room_for(&message))
            .map_err(|_full| tr!("trop de messages en attente").to_owned())?;
        self.sockets
            .get(&socket)
            .ok_or(tr!("connexion inconnue"))?
            // Attendre ici bloquerait le module, qui ne lirait plus ses messages.
            .try_send((message, place))
            .map_err(|_full_or_closed| tr!("connexion fermée ou saturée").to_owned())
    }

    pub(crate) fn forget(&mut self, socket: u32) {
        self.sockets.remove(&socket);
    }
}

/// Place d'un message, en kibioctets ; il n'en réserve jamais plus que le total.
fn room_for(message: &str) -> u32 {
    u32::try_from(message.len() / 1024 + 1).map_or(WAITING, |size| size.min(WAITING))
}

/// Compare l'hôte et le port. Une entrée sans port n'approuve que le port habituel.
fn is_approved(url: &Url, hosts: &[String]) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let usual = matches!(
        (url.scheme(), url.port_or_known_default()),
        ("http" | "ws", Some(80)) | ("https" | "wss", Some(443))
    );
    let full = url
        .port_or_known_default()
        .map(|port| format!("{host}:{port}"));
    hosts.iter().any(|approved| {
        let approved = approved.trim();
        (usual && approved.eq_ignore_ascii_case(host))
            || full
                .as_ref()
                .is_some_and(|full| approved.eq_ignore_ascii_case(full))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn attend_que_le_reseau_mene_quelque_part() {
        let start = std::time::Instant::now();
        let long = Duration::from_mins(1);
        ready(Vec::new(), long).await;
        ready(vec!["127.0.0.1:8123".to_owned()], long).await;
        ready(vec!["localhost".to_owned()], long).await;
        assert!(start.elapsed() < long / 2, "déjà là");
        let start = std::time::Instant::now();
        let limit = Duration::from_millis(600);
        ready(vec!["absent.invalid".to_owned()], limit).await;
        assert!(start.elapsed() >= limit, "attend jusqu'à la limite");
    }

    #[test]
    fn hotes_approuves() {
        let hosts = ["api.exemple.ca".to_owned(), "ha.local:8123".to_owned()];
        let approved = |url: &str| is_approved(&Url::parse(url).unwrap(), &hosts);
        assert!(approved("https://API.exemple.ca/x"));
        assert!(approved("ws://ha.local:8123/api"));
        for url in [
            "https://api.exemple.ca:8443/",
            "https://api.exemple.ca.pirate.net/",
            "https://api.exemple.ca@pirate.net/",
            "http://ha.local/",
            "http://localhost:8080/",
        ] {
            assert!(!approved(url), "{url}");
        }
    }
}
