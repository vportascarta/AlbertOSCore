//! Appareils de la maison qui s'annoncent, pour choisir une adresse au lieu de la taper.
//!
//! Deux protocoles : mDNS pour un service comme `_home-assistant._tcp`, WS-Discovery pour les
//! caméras ONVIF. Rien ne cherche en continu, et **un nom annoncé ne prouve rien** : la liste
//! montre aussi l'adresse. Un appareil d'un autre réseau de la maison n'entend pas ces questions :
//! on lui parle alors directement, à l'adresse que la personne donne. Un module n'a pas accès à ceci ; il ne reçoit que l'adresse choisie.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use albertos_i18n::tr;
use serde::Serialize;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until, timeout, timeout_at};
use url::Url;

use crate::Error;

/// Port d'où partent les deux recherches. Une réponse vient d'un appareil à qui rien n'a été
/// envoyé directement : le pare-feu de l'image ouvre ce port-là, où rien d'autre n'écoute.
const PORT: u16 = 3702;
const MDNS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)), 5353);
const WS_DISCOVERY: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 3702);
/// Moments où la question part : un paquet se perd souvent en Wi-Fi.
const ASKS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(700),
    Duration::from_millis(1600),
];
const PATIENCE: Duration = Duration::from_secs(3);
const MOST: usize = 32;
const NAME: usize = 60;
/// Enregistrements gardés : un appareil bavard ne remplit pas la mémoire.
const RECORDS: usize = 512;

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;

/// Ce que l'on cherche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sort {
    /// Caméras ONVIF.
    Onvif,
    /// Service mDNS, comme `_home-assistant._tcp`.
    Service(String),
}

impl Sort {
    /// Lit `onvif`, ou le nom d'un service.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text == "onvif" {
            return Some(Self::Onvif);
        }
        let name = text.strip_prefix('_')?.strip_suffix("._tcp")?;
        let fits = (1..=15).contains(&name.len())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        fits.then(|| Self::Service(text.to_ascii_lowercase()))
    }
}

/// Appareil trouvé.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Found {
    /// Nom qu'il se donne.
    pub name: String,
    /// Adresse à mettre dans le champ.
    pub address: String,
}

/// Cherche pendant trois secondes, une recherche à la fois.
///
/// # Errors
///
/// Échoue si l'appareil n'est sur aucun réseau de la maison.
pub async fn find(sort: &Sort) -> Result<Vec<Found>, Error> {
    static ONE: Mutex<()> = Mutex::const_new(());
    let _turn = ONE.lock().await;
    let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
    let ours = interfaces
        .iter()
        .filter_map(|interface| match interface.ip() {
            IpAddr::V4(ip) if at_home(ip) => Some(ip),
            _ => None,
        });
    find_from(sort, ours.collect()).await
}

/// Adresse IP écrite par la personne, si elle est de la maison.
///
/// # Errors
///
/// Échoue si ce n'est pas une adresse IPv4 d'un réseau privé.
pub fn at(text: &str) -> Result<Ipv4Addr, Error> {
    let ip = text.trim().parse().ok().filter(|ip| at_home(*ip));
    ip.ok_or_else(|| Error::config(tr!("Écris une adresse IP de la maison, comme 192.168.1.20")))
}

/// Demande à un seul appareil, à cette adresse, ce qu'il est. Rien d'autre n'est sondé.
///
/// # Errors
///
/// Échoue si la question ne part pas.
pub async fn ask(sort: &Sort, ip: Ipv4Addr) -> Result<Vec<Found>, Error> {
    let port = match sort {
        Sort::Onvif => WS_DISCOVERY.port(),
        Sort::Service(_) => MDNS.port(),
    };
    ask_from(sort, ip, port, usual(sort)).await
}

/// Port habituel de ce que l'on cherche : beaucoup d'appareils ne répondent pas à mDNS d'un
/// autre réseau, mais leur service, lui, se laisse joindre.
fn usual(sort: &Sort) -> Option<u16> {
    let Sort::Service(name) = sort else {
        return None;
    };
    match name.as_str() {
        "_home-assistant._tcp" => Some(8123),
        "_ollama._tcp" => Some(11434),
        "_http._tcp" => Some(80),
        "_https._tcp" => Some(443),
        _ => None,
    }
}

async fn ask_from(
    sort: &Sort,
    ip: Ipv4Addr,
    port: u16,
    usual: Option<u16>,
) -> Result<Vec<Found>, Error> {
    let lost = |_| Error::config(tr!("Cette adresse n’est pas joignable d’ici."));
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0));
    let socket = socket.await.map_err(lost)?;
    // Relié à cet appareil : une réponse d'un autre n'entre pas.
    socket.connect((ip, port)).await.map_err(lost)?;
    let start = Instant::now();
    let mut known = Known::default();
    let mut packet = vec![0; 9000];
    let ends = ASKS.iter().skip(1).copied().chain([PATIENCE]);
    'asks: for (ask, end) in ASKS.iter().zip(ends) {
        sleep_until(start + *ask).await;
        for question in known.questions(sort) {
            // Un refus précédent revient ici : le port habituel, lui, peut répondre.
            drop(socket.send(&question).await);
        }
        while let Ok(received) = timeout_at(start + end, socket.recv(&mut packet)).await {
            let Ok(length) = received else {
                break;
            };
            known.read(sort, &packet[..length], ip);
            if !known.found(sort).is_empty() {
                break 'asks;
            }
        }
    }
    // Il a pu annoncer une autre de ses adresses, injoignable d'ici : la sienne est celle-ci.
    known.hosts.clear();
    let mut found = known.found(sort);
    if found.is_empty()
        && let (Some(port), Sort::Service(service)) = (usual, sort)
        && let Ok(Ok(_)) = timeout(PATIENCE, TcpStream::connect((ip, port))).await
    {
        found.push(Found {
            name: ip.to_string(),
            address: address(service, ip, port, false),
        });
    }
    Ok(found)
}

async fn find_from(sort: &Sort, ours: Vec<Ipv4Addr>) -> Result<Vec<Found>, Error> {
    let start = Instant::now();
    let (heard, mut packets) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    let mut sockets = Vec::new();
    for ip in ours {
        // Pris par un autre programme, le port cède la place à n'importe lequel.
        let socket = match UdpSocket::bind((ip, PORT)).await {
            Err(_) => UdpSocket::bind((ip, 0)).await,
            bound => bound,
        };
        let Ok(socket) = socket.map(Arc::new) else {
            continue;
        };
        sockets.push(Arc::clone(&socket));
        let heard = heard.clone();
        tasks.spawn(async move {
            let mut packet = vec![0; 9000];
            while let Ok((length, from)) = socket.recv_from(&mut packet).await {
                let content = packet[..length].to_vec();
                if heard.send((content, from.ip())).await.is_err() {
                    break;
                }
            }
        });
    }
    drop(heard);
    let mut known = Known::default();
    let mut reached = false;
    let ends = ASKS.iter().skip(1).copied().chain([PATIENCE]);
    for (ask, end) in ASKS.iter().zip(ends) {
        sleep_until(start + *ask).await;
        for socket in &sockets {
            for question in known.questions(sort) {
                let to = match sort {
                    Sort::Onvif => WS_DISCOVERY,
                    Sort::Service(_) => MDNS,
                };
                reached |= socket.send_to(&question, to).await.is_ok();
            }
        }
        while let Ok(Some((packet, from))) = timeout_at(start + end, packets.recv()).await {
            if let IpAddr::V4(from) = from
                && (at_home(from) || from.is_loopback())
            {
                known.read(sort, &packet, from);
            }
        }
    }
    // Les sockets se ferment ici : le port ne reste ouvert à personne.
    tasks.shutdown().await;
    if !reached {
        return Err(Error::config(tr!(
            "Cet appareil n’est branché à aucun réseau de la maison."
        )));
    }
    Ok(known.found(sort))
}

fn at_home(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// Ce que les réponses ont appris jusqu'ici.
#[derive(Debug, Default)]
struct Known {
    cameras: BTreeSet<Found>,
    instances: BTreeSet<String>,
    services: BTreeMap<String, (u16, String)>,
    texts: BTreeMap<String, Vec<(String, String)>>,
    hosts: BTreeMap<String, Ipv4Addr>,
    /// Qui a répondu pour chaque instance, faute d'adresse annoncée.
    senders: BTreeMap<String, Ipv4Addr>,
}

impl Known {
    fn questions(&self, sort: &Sort) -> Vec<Vec<u8>> {
        let Sort::Service(service) = sort else {
            return vec![probe()];
        };
        let mut asked = vec![(format!("{service}.local"), PTR)];
        for name in &self.instances {
            match self.services.get(name) {
                None => asked.extend([(name.clone(), SRV), (name.clone(), TXT)]),
                Some((_, host)) if !self.hosts.contains_key(host) => {
                    asked.push((host.clone(), A));
                }
                Some(_) => {}
            }
        }
        // Assez court pour tenir dans un paquet.
        asked.chunks(8).filter_map(question).collect()
    }

    fn read(&mut self, sort: &Sort, packet: &[u8], from: Ipv4Addr) {
        match sort {
            Sort::Onvif => {
                if self.cameras.len() < MOST
                    && let Some(found) = camera(packet, from)
                {
                    self.cameras.insert(found);
                }
            }
            Sort::Service(service) => {
                // Un paquet coupé donne ce qui précède la coupure.
                let suffix = format!(".{service}.local");
                for record in records(packet) {
                    self.learn(record, &suffix, from);
                }
            }
        }
    }

    fn learn(&mut self, (name, data): (String, Data), suffix: &str, from: Ipv4Addr) {
        let size = self.instances.len() + self.services.len() + self.texts.len() + self.hosts.len();
        if size >= RECORDS {
            return;
        }
        match data {
            Data::Pointer(instance) => {
                if instance.to_ascii_lowercase().ends_with(suffix) {
                    self.senders.insert(instance.clone(), from);
                    self.instances.insert(instance);
                }
            }
            Data::Service(port, host) => {
                self.services
                    .insert(name, (port, host.to_ascii_lowercase()));
            }
            Data::Text(pairs) => {
                self.texts.insert(name, pairs);
            }
            Data::Host(ip) => {
                self.hosts.insert(name.to_ascii_lowercase(), ip);
            }
        }
    }

    fn found(&self, sort: &Sort) -> Vec<Found> {
        let Sort::Service(service) = sort else {
            return self.cameras.iter().cloned().collect();
        };
        let suffix = service.len() + ".local".len() + 1;
        let found = self.instances.iter().filter_map(|instance| {
            let (port, host) = self.services.get(instance)?;
            // Un nom ne mène jamais hors de la maison.
            let said = self.hosts.get(host).copied().filter(|ip| at_home(*ip));
            let ip = said.or_else(|| self.senders.get(instance).copied())?;
            let texts = self.texts.get(instance);
            let secure = texts.into_iter().flatten().any(|(key, value)| {
                key.eq_ignore_ascii_case("internal_url") && value.starts_with("https://")
            });
            let address = address(service, ip, *port, secure);
            let name = instance.get(..instance.len().checked_sub(suffix)?)?;
            Some(Found {
                name: clean(name, ip),
                address,
            })
        });
        let found: BTreeSet<Found> = found.collect();
        found.into_iter().take(MOST).collect()
    }
}

/// Adresse d'un service, comme son champ l'attend.
fn address(service: &str, ip: Ipv4Addr, port: u16, secure: bool) -> String {
    let scheme = if secure || service == "_https._tcp" {
        "https"
    } else {
        "http"
    };
    match service {
        "_wyoming._tcp" => format!("{ip}:{port}"),
        "_ollama._tcp" => format!("http://{ip}:{port}/v1"),
        _ => format!("{scheme}://{ip}:{port}"),
    }
}

/// Nom à montrer, sans caractère qui dérangerait la ligne ; sans nom, l'adresse.
fn clean(name: &str, ip: Ipv4Addr) -> String {
    let shown = |letter: &char| !letter.is_control() && !('\u{200b}'..='\u{206f}').contains(letter);
    let name: String = name.chars().filter(shown).take(NAME).collect();
    let name = name.trim();
    if name.is_empty() {
        ip.to_string()
    } else {
        name.to_owned()
    }
}

fn probe() -> Vec<u8> {
    let mut id = [0; 16];
    // Sans hasard, un numéro fixe marche aussi : il ne protège rien.
    aws_lc_rs::rand::fill(&mut id).unwrap_or_default();
    let id = u128::from_be_bytes(id);
    let uuid = format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        id >> 96,
        (id >> 80) & 0xFFFF,
        (id >> 64) & 0xFFF,
        (id >> 48) & 0xFFF,
        id & 0xFFFF_FFFF_FFFF
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{uuid}</w:MessageID><w:To e:mustUnderstand="true">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action e:mustUnderstand="true">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#
    )
    .into_bytes()
}

/// Caméra d'une réponse ONVIF, à l'adresse d'où elle vient.
fn camera(packet: &[u8], from: Ipv4Addr) -> Option<Found> {
    let text = String::from_utf8_lossy(packet);
    let document = roxmltree::Document::parse(text.trim_end_matches('\0')).ok()?;
    let read = |wanted: &str| {
        let mut nodes = document.descendants();
        let found = nodes.find(|node| node.tag_name().name() == wanted)?;
        found.text().map(ToOwned::to_owned)
    };
    // Une réponse ne peut pas désigner un autre appareil.
    let address = read("XAddrs")?
        .split_whitespace()
        .filter_map(|address| Url::parse(address).ok())
        .find(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str() == Some(&from.to_string())
                && url.username().is_empty()
        })?;
    let scopes = read("Scopes").unwrap_or_default();
    let scope = |prefix: &str| {
        let mut all = scopes.split_whitespace();
        let raw = all.find_map(|scope| scope.strip_prefix(prefix))?;
        Some(decode(raw))
    };
    let model = scope("onvif://www.onvif.org/hardware/").unwrap_or_default();
    let mut name = scope("onvif://www.onvif.org/name/").unwrap_or_default();
    if !name.contains(&model) {
        name = format!("{name} {model}");
    }
    Some(Found {
        name: clean(&name, from),
        address: address.to_string(),
    })
}

/// Défait les `%20` d'une adresse.
fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| first == b'%');
        let code = code.and_then(|code| u8::from_str_radix(str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Question mDNS, d'un port ordinaire : la réponse revient directement ici.
fn question(asked: &[(String, u16)]) -> Option<Vec<u8>> {
    let mut packet = vec![0; 12];
    packet[5] = u8::try_from(asked.len()).ok()?;
    for (name, kind) in asked {
        // Le nom d'une instance peut contenir des points : seule sa fin se découpe.
        let cut = name.find("._").filter(|_| !name.starts_with('_'));
        let (first, rest) = match cut {
            Some(place) => (Some(&name[..place]), &name[place + 1..]),
            None => (None, name.as_str()),
        };
        for label in first.into_iter().chain(rest.split('.')) {
            let size = u8::try_from(label.len())
                .ok()
                .filter(|size| (1..64).contains(size))?;
            packet.push(size);
            packet.extend_from_slice(label.as_bytes());
        }
        packet.push(0);
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&1_u16.to_be_bytes());
    }
    Some(packet)
}

#[derive(Debug, PartialEq, Eq)]
enum Data {
    Pointer(String),
    Service(u16, String),
    Text(Vec<(String, String)>),
    Host(Ipv4Addr),
}

fn word(packet: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]))
}

/// Nom écrit à `at`, et la place qui le suit.
fn name(packet: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut after = None;
    // Des renvois en boucle ne tournent pas sans fin.
    for _ in 0..64 {
        let size = usize::from(*packet.get(at)?);
        match size {
            0 => return Some((labels.join("."), after.unwrap_or(at + 1))),
            1..64 => {
                let label = packet.get(at + 1..at + 1 + size)?;
                labels.push(String::from_utf8_lossy(label).into_owned());
                at += 1 + size;
            }
            192.. => {
                after.get_or_insert(at + 2);
                at = usize::from(word(packet, at)? & 0x3FFF);
            }
            _ => return None,
        }
    }
    None
}

/// Enregistrements utiles d'une réponse mDNS.
fn records(packet: &[u8]) -> Vec<(String, Data)> {
    let mut all = Vec::new();
    read_records(packet, &mut all);
    all
}

fn read_records(packet: &[u8], all: &mut Vec<(String, Data)>) -> Option<()> {
    // Une question, comme celles des autres appareils, n'apprend rien.
    if packet.get(2)? & 0x80 == 0 {
        return None;
    }
    let mut at = 12;
    for _ in 0..word(packet, 4)? {
        at = name(packet, at)?.1 + 4;
    }
    let count = [6, 8, 10]
        .into_iter()
        .filter_map(|place| word(packet, place));
    for _ in 0..count.map(usize::from).sum::<usize>().min(RECORDS) {
        let (owner, next) = name(packet, at)?;
        let kind = word(packet, next)?;
        let start = next + 10;
        let end = start + usize::from(word(packet, next + 8)?);
        let content = packet.get(start..end)?;
        let data = match kind {
            PTR => Some(Data::Pointer(name(packet, start)?.0)),
            SRV => Some(Data::Service(
                word(packet, start + 4)?,
                name(packet, start + 6)?.0,
            )),
            TXT => Some(Data::Text(pairs(content))),
            A => <[u8; 4]>::try_from(content)
                .ok()
                .map(|ip| Data::Host(ip.into())),
            _ => None,
        };
        all.extend(data.map(|data| (owner, data)));
        at = end;
    }
    Some(())
}

fn pairs(mut content: &[u8]) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    while let Some((&size, rest)) = content.split_first()
        && let Some((text, after)) = rest.split_at_checked(usize::from(size))
    {
        let text = String::from_utf8_lossy(text);
        if let Some((key, value)) = text.split_once('=') {
            pairs.push((key.to_owned(), value.to_owned()));
        }
        content = after;
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn des_reponses_piegees_ne_l_arretent_pas() {
        let mut answer = question(&[("Salon._home-assistant._tcp.local".to_owned(), PTR)]).unwrap();
        answer[2] = 0x84;
        answer[7] = 4;
        for (kind, content) in [
            (PTR, &b"\x05Salon\xc0\x12"[..]),
            (SRV, b"\0\0\0\0\x1f\xbb\x02ha\xc0\x0c"),
            (TXT, b"\x05a=b=c\x03d=e"),
            (A, &[192, 168, 1, 9]),
        ] {
            answer.extend([0xC0, 12]);
            answer.extend(kind.to_be_bytes());
            answer.extend([0, 1, 0, 0, 0, 9, 0, u8::try_from(content.len()).unwrap()]);
            answer.extend(content);
        }
        assert_eq!(records(&answer).len(), 4);
        // Un nom qui se renvoie à lui-même.
        let ring = b"\0\0\x84\0\0\0\0\x01\0\0\0\0\xc0\x0c\0\x0c\0\x01\0\0\0\0\0\x02\xc0\x0c";
        albertos_hostile::feed(&[&answer, ring], |packet| drop(records(packet)));

        let home = Ipv4Addr::new(192, 168, 1, 9);
        let found = br#"<e:Envelope xmlns:e="e" xmlns:d="d"><e:Body><d:XAddrs>http://192.168.1.9/onvif</d:XAddrs>
            <d:Scopes>onvif://www.onvif.org/name/Porte%20avant onvif://www.onvif.org/hardware/C100</d:Scopes></e:Body></e:Envelope>"#;
        assert!(camera(found, home).is_some());
        // Autant de niveaux qu'un paquet peut en porter, et des entités qui se multiplient.
        let deep = "<a>".repeat(3_000);
        let bomb = r#"<!DOCTYPE a [<!ENTITY b "bbbbbbbbbb"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;">]><a>&d;&d;</a>"#;
        albertos_hostile::feed(&[found, deep.as_bytes(), bomb.as_bytes()], |packet| {
            drop(camera(packet, home));
        });
    }

    const HERE: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);

    fn sort(text: &str) -> Sort {
        Sort::parse(text).unwrap()
    }

    /// Réponse mDNS avec ces enregistrements ; un nom y est écrit en entier.
    fn answer(records: &[(&str, u16, Vec<u8>)]) -> Vec<u8> {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        packet[7] = u8::try_from(records.len()).unwrap();
        for (owner, kind, data) in records {
            packet.extend(wire(owner));
            packet.extend(kind.to_be_bytes());
            packet.extend([0x80, 1, 0, 0, 0, 120]);
            packet.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            packet.extend(data);
        }
        packet
    }

    fn wire(name: &str) -> Vec<u8> {
        let question = question(&[(name.to_owned(), PTR)]).unwrap();
        question[12..question.len() - 4].to_vec()
    }

    fn service(port: u16, host: &str) -> Vec<u8> {
        let mut data = vec![0, 0, 0, 0];
        data.extend(port.to_be_bytes());
        data.extend(wire(host));
        data
    }

    fn home(ip: [u8; 4], internal: &str) -> Vec<u8> {
        let name = "M. Dupont._home-assistant._tcp.local";
        let text = format!("internal_url={internal}");
        let mut texts = vec![u8::try_from(text.len()).unwrap()];
        texts.extend(text.bytes());
        answer(&[
            ("_home-assistant._tcp.local", PTR, wire(name)),
            (name, SRV, service(8123, "AB12.local")),
            (name, TXT, texts),
            ("ab12.local", A, ip.to_vec()),
        ])
    }

    fn learned(what: &str, packets: &[Vec<u8>]) -> Vec<Found> {
        let (sort, mut known) = (sort(what), Known::default());
        for packet in packets {
            known.read(&sort, packet, HERE);
        }
        known.found(&sort)
    }

    #[test]
    fn lit_ce_qu_un_module_cherche() {
        assert_eq!(Sort::parse("onvif"), Some(Sort::Onvif));
        assert_eq!(sort("_Http._tcp"), Sort::Service("_http._tcp".to_owned()));
        for wrong in [
            "",
            "_tcp",
            "_._tcp",
            "_a.b._tcp",
            "_dns._udp",
            "_a b._tcp",
            "http",
        ] {
            assert_eq!(Sort::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn trouve_home_assistant() {
        let what = "_home-assistant._tcp";
        let found = |address: &str| {
            vec![Found {
                name: "M. Dupont".to_owned(),
                address: address.to_owned(),
            }]
        };
        let near = home([192, 168, 1, 30], "http://x:8123");
        assert_eq!(
            learned(what, &[near.clone(), near]),
            found("http://192.168.1.30:8123")
        );
        let secure = home([192, 168, 1, 30], "https://x");
        assert_eq!(learned(what, &[secure]), found("https://192.168.1.30:8123"));
        // Hors de la maison, seul compte celui qui a répondu.
        let away = home([8, 8, 8, 8], "");
        assert_eq!(learned(what, &[away]), found("http://192.168.1.20:8123"));
        // Un autre service, même envoyé sans qu'on le demande, n'entre pas dans la liste.
        assert_eq!(learned("_wyoming._tcp", &[home([192, 168, 1, 30], "")]), []);
    }

    #[test]
    fn redemande_ce_qui_manque() {
        let what = sort("_wyoming._tcp");
        let name = "Voix._wyoming._tcp.local";
        let mut known = Known::default();
        assert_eq!(
            known.questions(&what),
            [question(&[("_wyoming._tcp.local".to_owned(), PTR)]).unwrap()]
        );
        known.read(
            &what,
            &answer(&[("_wyoming._tcp.local", PTR, wire(name))]),
            HERE,
        );
        assert_eq!(known.found(&what), []);
        let asked = &known.questions(&what)[0];
        assert_eq!(asked[5], 3);
        known.read(
            &what,
            &answer(&[(name, SRV, service(10300, "voix.local"))]),
            HERE,
        );
        assert_eq!(known.found(&what)[0].address, "192.168.1.20:10300");
    }

    #[test]
    fn un_paquet_casse_n_arrete_rien() {
        let whole = home([192, 168, 1, 30], "");
        for end in 0..whole.len() {
            learned("_home-assistant._tcp", &[whole[..end].to_vec()]);
        }
        for place in 0..whole.len() {
            for value in [0, 0x3F, 0xC0, 0xFF] {
                let mut packet = whole.clone();
                packet[place] = value;
                learned("_home-assistant._tcp", &[packet.clone()]);
                learned("onvif", &[packet]);
            }
        }
        // Un renvoi vers lui-même.
        let mut loops = answer(&[]);
        loops[7] = 1;
        loops.extend([0xC0, 12, 0, 12, 0, 1]);
        assert_eq!(records(&loops), []);
    }

    fn match_of(addresses: &str, scopes: &str) -> Vec<u8> {
        format!(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"><s:Body><d:ProbeMatches><d:ProbeMatch><d:Scopes>{scopes}</d:Scopes><d:XAddrs>{addresses}</d:XAddrs></d:ProbeMatch></d:ProbeMatches></s:Body></s:Envelope>"#
        )
        .into_bytes()
    }

    #[test]
    fn trouve_une_camera_la_ou_elle_repond() {
        let scopes = "onvif://www.onvif.org/type/x onvif://www.onvif.org/name/TP-IPC%20Cour onvif://www.onvif.org/hardware/C100";
        let good = "http://10.0.0.9/x http://192.168.1.20:2020/onvif/device_service";
        assert_eq!(
            learned("onvif", &[match_of(good, scopes)]),
            [Found {
                name: "TP-IPC Cour C100".to_owned(),
                address: "http://192.168.1.20:2020/onvif/device_service".to_owned(),
            }]
        );
        assert_eq!(
            learned("onvif", &[match_of("http://192.168.1.20/", "")])[0].name,
            "192.168.1.20"
        );
        for wrong in [
            "http://192.168.1.99/",
            "file:///etc",
            "http://a@192.168.1.20/",
            "",
        ] {
            assert_eq!(learned("onvif", &[match_of(wrong, scopes)]), [], "{wrong}");
        }
        let question = String::from_utf8(probe()).unwrap();
        roxmltree::Document::parse(&question).unwrap();
    }

    #[test]
    fn un_nom_ne_derange_pas_la_liste() {
        assert_eq!(clean("a\n\u{202e}b", HERE), "ab");
        assert_eq!(clean(&"é".repeat(90), HERE).chars().count(), NAME);
        assert_eq!(decode("a%20b%C3%A9%zz%"), "a bé%zz%");
    }

    /// Par de vrais sockets : la question part, et la réponse revient à son port.
    #[tokio::test]
    async fn demande_et_recoit() {
        let camera = UdpSocket::bind(("0.0.0.0", 0)).await.unwrap();
        let there = Ipv4Addr::LOCALHOST;
        let found = tokio::spawn(async move { find_from(&Sort::Onvif, vec![there]).await });
        // Sans attendre la question, faute de pouvoir partager le port 3702 : la réponse suit.
        let answer = match_of("http://127.0.0.1/onvif", "");
        for _ in 0..20 {
            camera.send_to(&answer, (there, PORT)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let found = found.await.unwrap().unwrap();
        assert_eq!(found[0].address, "http://127.0.0.1/onvif");
    }

    #[test]
    fn ne_cherche_qu_a_la_maison() {
        assert_eq!(at(" 192.168.1.20 ").unwrap(), HERE);
        for wrong in [
            "",
            "8.8.8.8",
            "127.0.0.1",
            "192.168.1",
            "camera.local",
            "::1",
        ] {
            at(wrong).unwrap_err();
        }
    }

    #[tokio::test]
    async fn demande_a_une_seule_adresse() {
        let there = Ipv4Addr::LOCALHOST;
        let camera = UdpSocket::bind((there, 0)).await.unwrap();
        let port = camera.local_addr().unwrap().port();
        let answers = tokio::spawn(async move {
            let mut packet = vec![0; 2000];
            let (length, from) = camera.recv_from(&mut packet).await.unwrap();
            assert_eq!(packet[..5], probe()[..5]);
            assert!(length > 100);
            let answer = match_of("http://127.0.0.1/onvif", "");
            camera.send_to(&answer, from).await.unwrap();
        });
        let found = ask_from(&Sort::Onvif, there, port, None).await.unwrap();
        answers.await.unwrap();
        assert_eq!(found[0].address, "http://127.0.0.1/onvif");

        // Muet à la question, mais son service répond à son port habituel.
        let service = tokio::net::TcpListener::bind((there, 0)).await.unwrap();
        let open = service.local_addr().unwrap().port();
        let what = sort("_home-assistant._tcp");
        let found = ask_from(&what, there, port, Some(open)).await.unwrap();
        assert_eq!(found[0].address, format!("http://127.0.0.1:{open}"));
        drop(service);
        let found = ask_from(&what, there, port, Some(open)).await.unwrap();
        assert_eq!(found, []);
    }

    #[tokio::test]
    async fn sans_reseau_le_dit() {
        find_from(&Sort::Onvif, Vec::new()).await.unwrap_err();
    }

    /// Le vrai réseau : montre ce qui s'annonce autour, sans rien exiger.
    #[tokio::test]
    #[ignore = "cherche sur le vrai réseau"]
    async fn cherche_pour_vrai() {
        for what in [
            "onvif",
            "_home-assistant._tcp",
            "_wyoming._tcp",
            "_ollama._tcp",
            "_http._tcp",
        ] {
            println!("{what} : {:?}", find(&sort(what)).await);
        }
    }
}
