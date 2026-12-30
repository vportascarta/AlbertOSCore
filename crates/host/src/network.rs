use std::collections::{BTreeMap, HashMap};
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use albertos_core::reach::{Means, Permit, Reach, is_public, usual_port};
use albertos_i18n::tr;
use futures_util::{SinkExt, StreamExt};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderValue, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Client, Method, RequestBuilder};
use tokio::net::{TcpStream, UdpSocket, lookup_host};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::client_async_tls_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use url::Url;

/// Durée d'une requête, nettement sous la limite d'un appel de module.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Taille maximale d'une réponse ou d'un message : la liste d'états d'une grande
/// installation Home Assistant fait quelques mégaoctets.
const MAX_BODY: usize = 16 * 1024 * 1024;
/// Durée d'une demande faite sans attendre : le serveur répond quand il a du nouveau.
const LONG_TIMEOUT: Duration = Duration::from_secs(60);
/// Demandes sans attente en cours, par module.
const MAX_STARTED: usize = 4;
/// WebSockets ouverts en même temps par un module.
const MAX_SOCKETS: usize = 4;
/// Messages en attente par connexion ; au-delà, on ralentit le serveur.
const QUEUE: usize = 64;
/// Kibioctets de messages en attente par module : assez pour deux des plus gros.
const WAITING: u32 = 32 * 1024;

/// Pause entre deux essais, en attendant le réseau.
const PROBE: Duration = Duration::from_millis(250);

/// Attend qu'une des adresses de `reach` se résolve et qu'une route y mène, `limit` au plus.
/// Rien n'est envoyé à ces adresses. Sans adresse, il n'y a rien à attendre.
pub(crate) async fn ready(reach: Reach, limit: Duration) {
    let places: Vec<(&str, u16)> = reach.places().collect();
    let search = async {
        while !places.is_empty() {
            for place in &places {
                if is_reachable(*place).await {
                    return;
                }
            }
            sleep(PROBE).await;
        }
    };
    // Passé ce délai, le module essaie quand même : son erreur dira ce qui manque.
    drop(timeout(limit, search).await);
}

async fn is_reachable(place: (&str, u16)) -> bool {
    let Ok(addresses) = lookup_host(place).await else {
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
    /// Réponse à une demande faite sans attendre.
    /// Elle garde sa place parmi les demandes en cours jusqu'à ce que le module l'ait lue : non
    /// lues, elles rempliraient la mémoire.
    Response(u32, Result<Fetched, String>, OwnedSemaphorePermit),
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
    /// Pour ce qu'une étoile permet : ne trouve que des adresses d'Internet.
    public: Client,
    reach: Reach,
    /// Règles de plus, le temps d'un appel : l'adresse que la personne est en train de saisir.
    lent: Reach,
    started: Arc<Semaphore>,
    sockets: HashMap<u32, mpsc::Sender<(String, OwnedSemaphorePermit)>>,
    room: Arc<Semaphore>,
    next: u32,
    inbox: mpsc::Sender<Incoming>,
}

impl Network {
    pub(crate) fn new(reach: Reach) -> Result<(Self, mpsc::Receiver<Incoming>), String> {
        // Une redirection pourrait mener à un hôte non approuvé.
        let builder = || {
            Client::builder()
                .redirect(Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .user_agent(albertos_core::USER_AGENT)
        };
        let build = |client: reqwest::ClientBuilder| client.build().map_err(|e| e.to_string());
        let (inbox, received) = mpsc::channel(QUEUE);
        let network = Self {
            http: build(builder().dns_resolver(Arc::new(Inside)))?,
            public: build(builder().dns_resolver(Arc::new(Outside)))?,
            reach,
            lent: Reach::default(),
            started: Arc::new(Semaphore::new(MAX_STARTED)),
            sockets: HashMap::new(),
            room: Arc::new(Semaphore::new(WAITING as usize)),
            next: 1,
            inbox,
        };
        Ok((network, received))
    }

    /// Prête des règles au module, jusqu'au prochain appel de cette fonction.
    pub(crate) fn lend(&mut self, reach: Reach) {
        self.lent = reach;
    }

    /// Règles en vigueur pour `means`, et ce qu'elles permettent pour `url`.
    fn permit(&self, means: Means, url: &Url) -> Option<Permit> {
        let own = self.reach.permits(means, url);
        own.or_else(|| self.lent.permits(means, url))
    }

    /// Règles à donner au relais des médias.
    pub(crate) fn media_reach(&self) -> Reach {
        self.reach.clone().and(self.lent.clone())
    }

    fn check(&self, url: &str, means: Means) -> Result<(Url, Permit), String> {
        let url = Url::parse(url).map_err(|error| tr!("adresse invalide : {error}", error))?;
        let schemes = match means {
            Means::Websocket => ["ws", "wss"],
            Means::Http | Means::Media => ["http", "https"],
        };
        if !schemes.contains(&url.scheme()) {
            return Err(tr!(
                "protocole non permis : {scheme}",
                scheme = url.scheme()
            ));
        }
        if let Some(permit) = self.permit(means, &url) {
            return Ok((url, permit));
        }
        let host = url.host_str().unwrap_or_default();
        let all = [Means::Http, Means::Websocket, Means::Media];
        // `media` a ses protocoles ; ici, seule compte l'adresse.
        let other = all
            .into_iter()
            .find(|other| self.permit(*other, &url).is_some());
        Err(match other {
            Some(other) => tr!(
                "{host} est approuvé pour « {other} », pas pour « {means} »",
                host,
                other = other.name(),
                means = means.name()
            ),
            None => tr!("hôte non approuvé : {host}", host),
        })
    }

    /// Fait une requête de texte ; un statut autre que 2xx est une erreur.
    pub(crate) async fn request(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<String, String> {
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
        receive(self.prepare(method, url, headers, body)?).await
    }

    /// Lance une requête et rend son numéro ; la réponse arrive par la boîte du module.
    pub(crate) fn start(
        &mut self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<u32, String> {
        let request = self
            .prepare(method, url, headers, body)?
            .timeout(LONG_TIMEOUT);
        let started = Arc::clone(&self.started).try_acquire_owned();
        let place = started.map_err(|_full| tr!("trop de demandes en cours").to_owned())?;
        let id = self.next;
        self.next += 1;
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            // Un module arrêté n'attend plus rien : la demande s'arrête aussi.
            let answer = tokio::select! {
                answer = receive(request) => answer,
                () = inbox.closed() => return,
            };
            drop(inbox.send(Incoming::Response(id, answer, place)).await);
        });
        Ok(id)
    }

    fn prepare(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<RequestBuilder, String> {
        let (url, permit) = self.check(url, Means::Http)?;
        let client = match permit {
            Permit::Named => &self.http,
            Permit::Site | Permit::Public => &self.public,
        };
        let method = Method::from_bytes(method.as_bytes()).map_err(|error| error.to_string())?;
        let mut request = client.request(method, url);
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
        Ok(request)
    }

    pub(crate) async fn connect(&mut self, url: &str) -> Result<u32, String> {
        let (url, permit) = self.check(url, Means::Websocket)?;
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
        let connect = async {
            let stream = dial(&url, permit).await?;
            client_async_tls_with_config(request, stream, Some(config), None)
                .await
                .map_err(|error| error.to_string())
        };
        let (socket, _response) = timeout(REQUEST_TIMEOUT, connect)
            .await
            .map_err(|_elapsed| tr!("connexion trop lente").to_owned())??;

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

/// Envoie une requête et lit toute sa réponse.
async fn receive(request: RequestBuilder) -> Result<Fetched, String> {
    // L'adresse peut contenir un jeton : ne pas la répéter dans l'erreur.
    let mut response = request
        .send()
        .await
        .map_err(|error| why(&error.without_url()))?;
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
        .map_err(|error| why(&error.without_url()))?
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

/// Dit pourquoi une demande a échoué. Le client, lui, ne dit que « error sending request ».
fn why(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return tr!("pas de réponse à temps").to_owned();
    }
    let mut last: &(dyn std::error::Error + 'static) = error;
    let mut named = false;
    while let Some(source) = last.source() {
        last = source;
        named |= last.to_string().starts_with("dns error");
        if let Some(broken) = last.downcast_ref::<io::Error>() {
            let known = match broken.kind() {
                io::ErrorKind::TimedOut => Some(tr!("pas de réponse à temps")),
                io::ErrorKind::ConnectionRefused => Some(tr!("connexion refusée par le serveur")),
                io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => {
                    Some(tr!("réseau injoignable"))
                }
                io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => {
                    Some(tr!("connexion coupée"))
                }
                _ => None,
            };
            if let Some(known) = known {
                return known.to_owned();
            }
        }
    }
    let detail = last.to_string();
    if named {
        return tr!("adresse introuvable : {detail}", detail);
    }
    tr!("échec de la demande : {detail}", detail)
}

/// Dernières adresses des noms en « .local », et quand elles ont répondu.
static NEIGHBOURS: Mutex<BTreeMap<String, (Instant, Vec<SocketAddr>)>> =
    Mutex::new(BTreeMap::new());
/// Temps pendant lequel elles servent encore si le nom ne répond plus. Un routeur qui filtre les
/// questions envoyées à tous peut faire taire un nom pour des jours.
const REMEMBERED: Duration = Duration::from_hours(7 * 24);
/// Attente d'un nom dont on connaît déjà une adresse.
const IMPATIENCE: Duration = Duration::from_secs(1);

/// Adresses de `host`. La question d'un nom en « .local » part à tout le réseau, et se perd
/// parfois : sa dernière adresse connue sert alors.
async fn look(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let search = async { lookup_host((host, port)).await.map(Iterator::collect) };
    if name.rsplit('.').next() != Some("local") {
        return search.await;
    }
    let neighbours = || NEIGHBOURS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = neighbours().contains_key(&name);
    let found = if known {
        let late = |_| Err(io::Error::from(io::ErrorKind::TimedOut));
        timeout(IMPATIENCE, search).await.unwrap_or_else(late)
    } else {
        search.await
    };
    remember(&mut neighbours(), name, port, found)
}

/// Retient ce qui vient d'être trouvé, ou rend ce qui l'avait été. L'IPv4 passe devant : une
/// adresse IPv6 de lien, en « fe80 », ne vaut que sur une carte et répond moins souvent.
fn remember(
    known: &mut BTreeMap<String, (Instant, Vec<SocketAddr>)>,
    name: String,
    port: u16,
    found: io::Result<Vec<SocketAddr>>,
) -> io::Result<Vec<SocketAddr>> {
    let before = known.get(&name);
    let before = before.filter(|(seen, _)| seen.elapsed() < REMEMBERED);
    let mut before = before.map_or_else(Vec::new, |(_, places)| places.clone());
    // L'adresse entière est gardée : celle de lien porte aussi sa carte.
    for place in &mut before {
        place.set_port(port);
    }
    let mut places = match found {
        Ok(places) if !places.is_empty() => places,
        other if before.is_empty() => return other,
        _ => return Ok(before),
    };
    // La question de l'IPv4 a pu se perdre seule.
    if !places.iter().any(SocketAddr::is_ipv4) {
        places.extend(before.into_iter().filter(SocketAddr::is_ipv4));
    }
    places.sort_by_key(SocketAddr::is_ipv6);
    known.insert(name, (Instant::now(), places.clone()));
    Ok(places)
}

/// Se connecte à `url` ; un site, ou ce qu'une étoile permet, doit être sur Internet.
async fn dial(url: &Url, permit: Permit) -> Result<TcpStream, String> {
    let host = url.host_str().unwrap_or_default();
    let port = url.port().or_else(|| usual_port(url.scheme()));
    let found = look(host.trim_matches(['[', ']']), port.unwrap_or_default()).await;
    let found: Vec<SocketAddr> = found
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|address| permit == Permit::Named || is_public(address.ip()))
        .collect();
    if found.is_empty() {
        return Err(tr!("hôte non approuvé : {host}", host));
    }
    let stream = TcpStream::connect(&*found).await;
    let stream = stream.map_err(|error| error.to_string())?;
    drop(stream.set_nodelay(true));
    Ok(stream)
}

/// Cherche des noms, et se souvient de ceux de la maison.
struct Inside;

impl Resolve for Inside {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = look(name.as_str(), 0).await?;
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Cherche des noms, et cache ceux qui mènent à la maison.
struct Outside;

impl Resolve for Outside {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = lookup_host((name.as_str(), 0)).await?;
            let found: Vec<SocketAddr> = found.filter(|address| is_public(address.ip())).collect();
            if found.is_empty() {
                let host = name.as_str();
                return Err(tr!("hôte non approuvé : {host}", host).into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_nom_de_la_maison_garde_son_adresse_un_moment() {
        let mut known = BTreeMap::new();
        let address: SocketAddr = "192.168.1.20:8123".parse().unwrap();
        let lost = || Err(io::Error::other("perdu"));
        let name = || "ha.local".to_owned();
        remember(&mut known, name(), 8123, lost()).unwrap_err();
        remember(&mut known, name(), 8123, Ok(vec![address])).unwrap();
        assert_eq!(
            remember(&mut known, name(), 8123, lost()).unwrap(),
            [address]
        );
        remember(&mut known, "autre.local".to_owned(), 80, lost()).unwrap_err();
        // Seule l'adresse de lien répond : l'IPv4 connue passe quand même devant.
        let link: SocketAddr = "[fe80::1%3]:8123".parse().unwrap();
        let both = remember(&mut known, name(), 8123, Ok(vec![link])).unwrap();
        assert_eq!(both, [address, link]);
        assert_eq!(remember(&mut known, name(), 8123, lost()).unwrap(), both);
        known.get_mut("ha.local").unwrap().0 = Instant::now().checked_sub(REMEMBERED).unwrap();
        remember(&mut known, name(), 8123, lost()).unwrap_err();
    }

    #[tokio::test]
    async fn dit_pourquoi_une_demande_echoue() {
        let client = Client::new();
        let ask = async |url: &str| {
            let request = client.get(url).timeout(Duration::from_secs(5));
            receive(request).await.unwrap_err()
        };
        // Un port que rien n'écoute.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let place = port.local_addr().unwrap();
        drop(port);
        let refused = ask(&format!("http://{place}/?jeton=secret")).await;
        assert!(
            refused.contains("refusée") && !refused.contains("secret"),
            "{refused}"
        );
        let absent = ask("http://absent.invalid/?jeton=secret").await;
        assert!(
            absent.contains("introuvable") && !absent.contains("secret"),
            "{absent}"
        );
        let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let request = client.get(format!("http://{}", mute.local_addr().unwrap()));
        let late = receive(request.timeout(Duration::from_millis(200))).await;
        assert!(late.unwrap_err().contains("à temps"));
    }

    #[tokio::test]
    async fn attend_que_le_reseau_mene_quelque_part() {
        let start = std::time::Instant::now();
        let long = Duration::from_mins(1);
        ready(Reach::default(), long).await;
        ready(Reach::new(["127.0.0.1:8123"]), long).await;
        ready(Reach::new(["localhost"]), long).await;
        assert!(start.elapsed() < long / 2, "déjà là");
        let start = std::time::Instant::now();
        let limit = Duration::from_millis(600);
        ready(Reach::new(["absent.invalid"]), limit).await;
        assert!(start.elapsed() >= limit, "attend jusqu'à la limite");
    }

    #[test]
    fn dit_quel_moyen_manque() {
        let (network, _inbox) = Network::new(Reach::new(["ha.local:8123", "a.ca media"])).unwrap();
        network
            .check("http://ha.local:8123/api", Means::Http)
            .unwrap();
        network
            .check("ws://ha.local:8123/api", Means::Websocket)
            .unwrap();
        for (url, words) in [
            (
                "https://a.ca/x",
                "approuvé pour « media », pas pour « http »",
            ),
            ("https://a.ca@pirate.net/", "hôte non approuvé : pirate.net"),
            ("http://ha.local/", "hôte non approuvé"),
            ("rtsp://a.ca/", "protocole non permis"),
        ] {
            let error = network.check(url, Means::Http).unwrap_err();
            assert!(error.contains(words), "{url} : {error}");
        }
    }

    #[tokio::test]
    async fn l_etoile_ne_mene_pas_a_la_maison() {
        let (mut network, _inbox) = Network::new(Reach::new(["http://* http websocket"])).unwrap();
        // Un nom d'Internet pourrait mener ici ; `localhost` en tient lieu.
        let answer = network
            .request("GET", "http://localhost:9/", Vec::new(), None)
            .await;
        answer.unwrap_err();
        let answer = network.connect("ws://localhost:9/").await;
        assert!(answer.unwrap_err().contains("non approuvé"));
    }
}
