//! Pochettes en ligne, et morceaux reconnus sans titre.
//!
//! Les deux sont éteints au départ : un service extérieur apprend ce que l'on écoute. Rien ne
//! part du micro ; l'extrait vient du son que le lecteur joue déjà, et seule son
//! [empreinte](albertos_media::print) sort de l'appareil. Une panne ne se montre pas : la
//! musique n'en dépend pas.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use albertos_admin::Backend;
use albertos_core::database::fold;
use albertos_core::media::{Genre, Now, Picture, State};
use albertos_i18n::tr;
use albertos_media::player::{About, Player};
use albertos_media::print::{RATE, print};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::{Instant, sleep};

use crate::control::Control;

/// Le programme se nomme, sans rien dire de la personne.
const NAME: &str = concat!("AlbertOS/", env!("CARGO_PKG_VERSION"));
/// Attente d'une réponse.
const PATIENCE: Duration = Duration::from_secs(12);
/// Taille d'une pochette, au plus.
const LARGEST: usize = 3 * 1024 * 1024;
/// Pochettes gardées sur l'appareil.
const COVERS: usize = 300;
/// Attente après un morceau reconnu, puis après un échec.
const KNOWN: Duration = Duration::from_secs(60);
const UNKNOWN: Duration = Duration::from_secs(30);
/// Attente quand le service se plaint ou ne répond pas.
const REFUSED: Duration = Duration::from_mins(15);
/// Sans rien reconnaître pendant ce temps, le dernier titre s'efface.
const FORGET: Duration = Duration::from_mins(4);
/// Temps laissé à la station pour donner elle-même le titre.
const HOPE: Duration = Duration::from_secs(12);

/// Un morceau reconnu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Tune {
    title: String,
    artist: String,
    cover: String,
}

/// Suit le lecteur et complète ce qu'il montre, tant que le programme tourne.
pub async fn run(control: Control, folder: PathBuf) {
    let client = reqwest::Client::builder()
        .user_agent(NAME)
        .timeout(PATIENCE)
        .https_only(true)
        .build();
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "{}", tr!("pochettes en ligne indisponibles"));
            return;
        }
    };
    let covers = Covers {
        client: client.clone(),
        folder,
    };
    let player = control.studio().player.clone();
    let mut listener = Listener::new(client);
    // Dernier morceau dont la pochette a été cherchée.
    let mut asked = None;
    loop {
        sleep(Duration::from_secs(1)).await;
        let online = control.config().online;
        let sound = player.now().sound;
        player.set_listening(online.recognize && sound.is_some());
        let Some(now) = sound.filter(|now| now.state == State::Playing) else {
            continue;
        };
        let Some(owner) = now.origin.as_ref().map(|origin| origin.source.clone()) else {
            continue;
        };
        if online.recognize {
            listener.listen(&player, &now, &owner).await;
        }
        if online.covers {
            let song = song(&now);
            let key = song.clone().map(|song| (now.id, now.place, song));
            if key != asked {
                let replaced = asked.is_some_and(|(id, ..)| id == now.id);
                asked = key;
                if let Some((title, artist)) = song
                    && (now.picture.is_none() || now.live && replaced)
                    && let Some(picture) = covers.find(&title, &artist).await
                {
                    // Un autre morceau a pu commencer : ce numéro dit si c'est encore le bon.
                    drop(player.set_picture(&owner, now.id, now.place, picture));
                }
            }
        }
    }
}

/// Titre et artiste en cours, si l'on en est sûr. Une radio les donne ensemble.
fn song(now: &Now) -> Option<(String, String)> {
    let (title, artist) = match now.genre {
        Genre::Song => (now.title.as_str(), now.subtitle.as_str()),
        Genre::Radio => {
            let (artist, title) = now.title.split_once(" - ")?;
            (title, artist)
        }
        _ => return None,
    };
    let (title, artist) = (title.trim(), artist.trim());
    (title.len() > 1 && artist.len() > 1).then(|| (title.to_owned(), artist.to_owned()))
}

/// Reconnaît ce qui passe à la radio ou par une prise.
struct Listener {
    client: reqwest::Client,
    /// Média écouté, et depuis quand.
    current: Option<(u32, Instant)>,
    /// Prochain essai.
    next: Instant,
    /// Dernier morceau reconnu.
    found: Option<Instant>,
}

impl Listener {
    fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            current: None,
            next: Instant::now(),
            found: None,
        }
    }

    async fn listen(&mut self, player: &Player, now: &Now, owner: &str) {
        // Le téléphone et les fichiers disent déjà ce qu'ils jouent.
        if now.genre != Genre::Radio || now.titled {
            return;
        }
        if self.current.is_none_or(|(id, _)| id != now.id) {
            self.current = Some((now.id, Instant::now()));
            self.found = None;
            self.next = Instant::now() + HOPE;
        }
        if Instant::now() < self.next {
            return;
        }
        let Some(sound) = player.excerpt() else {
            return;
        };
        let length = sound.len();
        let print = tokio::task::spawn_blocking(move || print(&sound)).await;
        let Ok(print) = print else { return };
        let found = self.ask(&print, length).await;
        self.next = Instant::now()
            + match &found {
                Ok(Some(_)) => KNOWN,
                Ok(None) => UNKNOWN,
                Err(_) => REFUSED,
            };
        let station = now.queue.get(now.place).map(|line| line.title.clone());
        let station = station.unwrap_or_default();
        match found {
            Ok(Some(tune)) => {
                self.found = Some(Instant::now());
                let about = About {
                    title: format!("{} - {}", tune.artist, tune.title),
                    subtitle: station,
                    cover: None,
                };
                drop(player.update(owner, now.id, about));
                if let Some(picture) = fetch(&self.client, &tune.cover).await {
                    drop(player.set_picture(owner, now.id, now.place, picture));
                }
            }
            // Une publicité ou un animateur : le titre d'avant reste un moment.
            Ok(None) if self.found.is_some_and(|found| found.elapsed() > FORGET) => {
                self.found = None;
                let about = About {
                    title: station,
                    subtitle: String::new(),
                    cover: None,
                };
                drop(player.update(owner, now.id, about));
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(error, "{}", tr!("reconnaissance des titres refusée"));
            }
        }
    }

    /// Demande quel morceau a cette empreinte. L'accès n'est pas officiel : il peut cesser.
    async fn ask(&self, print: &[u8], samples: usize) -> Result<Option<Tune>, String> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let time = u64::try_from(time.as_millis()).unwrap_or(0);
        let mut noise = [0; 32];
        getrandom::fill(&mut noise).map_err(|error| error.to_string())?;
        // Deux numéros au hasard, neufs à chaque demande : rien ne les relie entre elles.
        let url = format!(
            "https://amp.shazam.com/discovery/v5/en/US/android/-/tag/{}/{}\
             ?sync=true&webv3=true&sampling=true&connected=&shazamapiversion=v3&sharehub=true&video=v3",
            identifier(&noise[..16]).to_uppercase(),
            identifier(&noise[16..])
        );
        let uri = format!(
            "data:audio/vnd.shazam.sig;base64,{}",
            BASE64_STANDARD.encode(print)
        );
        let body = json!({
            // Le service veut un lieu ; celui-ci n'est pas le tien.
            "geolocation": { "altitude": 0, "latitude": 0, "longitude": 0 },
            "signature": { "samplems": samples * 1_000 / RATE, "timestamp": time, "uri": uri },
            "timestamp": time,
            "timezone": "Etc/UTC",
        });
        let answer = self
            .client
            .post(url)
            .header("Content-Language", "en_US")
            .json(&body)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.without_url().to_string())?;
        let answer: Value = answer
            .json()
            .await
            .map_err(|error| error.without_url().to_string())?;
        Ok(understand(&answer))
    }
}

/// Seize octets écrits comme un identifiant au hasard.
fn identifier(noise: &[u8]) -> String {
    let mut text = String::new();
    for (place, byte) in noise.iter().enumerate() {
        if matches!(place, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let byte = match place {
            6 => byte & 0x0F | 0x40,
            8 => byte & 0x3F | 0x80,
            _ => *byte,
        };
        write!(text, "{byte:02x}").expect("écrire dans une chaîne n'échoue pas");
    }
    text
}

fn understand(answer: &Value) -> Option<Tune> {
    let track = &answer["track"];
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
    let tune = Tune {
        title: text(&track["title"]),
        artist: text(&track["subtitle"]),
        cover: text(&track["images"]["coverart"]),
    };
    (!tune.title.is_empty() && !tune.artist.is_empty()).then_some(tune)
}

/// Télécharge une image, sans dépasser une taille raisonnable.
async fn fetch(client: &reqwest::Client, url: &str) -> Option<Picture> {
    if !url.starts_with("https://") {
        return None;
    }
    let mut answer = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LARGEST {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let image = bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(b"\x89PNG");
    image.then(|| Picture(Arc::new(bytes)))
}

/// Pochettes de Cover Art Archive, retrouvées par `MusicBrainz` et gardées sur l'appareil.
struct Covers {
    client: reqwest::Client,
    folder: PathBuf,
}

impl Covers {
    async fn find(&self, title: &str, artist: &str) -> Option<Picture> {
        let key = Sha256::digest(format!("{}\n{}", fold(artist), fold(title)));
        let name = identifier(&key[..16]);
        let file = self.folder.join(name);
        // Un fichier vide retient qu'il n'y en a pas : inutile de redemander.
        if let Ok(known) = tokio::fs::read(&file).await {
            return (!known.is_empty()).then(|| Picture(Arc::new(known)));
        }
        let picture = match self.search(title, artist).await {
            Ok(Some(group)) => {
                let url = format!("https://coverartarchive.org/release-group/{group}/front-500");
                fetch(&self.client, &url).await
            }
            Ok(None) => None,
            // En panne : un autre jour, peut-être.
            Err(error) => {
                tracing::debug!(%error, "{}", tr!("pochettes en ligne indisponibles"));
                return None;
            }
        };
        let bytes = picture.as_ref().map_or(&[][..], |picture| &picture.0);
        if let Err(error) = self.keep(&file, bytes).await {
            tracing::warn!(%error, "{}", tr!("pochette non gardée"));
        }
        picture
    }

    async fn search(&self, title: &str, artist: &str) -> anyhow::Result<Option<String>> {
        let quoted = |text: &str| text.replace(['"', '\\'], " ");
        let query = format!(
            "recording:\"{}\" AND artist:\"{}\"",
            quoted(title),
            quoted(artist)
        );
        let url = reqwest::Url::parse_with_params(
            "https://musicbrainz.org/ws/2/recording",
            [("query", query.as_str()), ("fmt", "json"), ("limit", "100")],
        )?;
        // Ce service libre est souvent débordé. Sa limite est commune à tous ses visiteurs :
        // l'attente qu'il demande, une seconde, est un minimum qui ne suffit pas toujours.
        let mut pause = Duration::from_secs(1);
        let answer = loop {
            let answer = self.client.get(url.clone()).send().await?;
            let busy = answer.status() == StatusCode::SERVICE_UNAVAILABLE;
            let wait = pause.max(asked_wait(answer.headers()));
            if !busy || wait > PATIENCE {
                break answer.error_for_status()?;
            }
            sleep(wait).await;
            pause *= 2;
        };
        Ok(album(&answer.json().await?, title, artist))
    }

    async fn keep(&self, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
        tokio::fs::create_dir_all(&self.folder).await?;
        tokio::fs::write(file, bytes).await?;
        let mut known = Vec::new();
        let mut entries = tokio::fs::read_dir(&self.folder).await?;
        while let Some(entry) = entries.next_entry().await? {
            known.push((entry.metadata().await?.modified()?, entry.path()));
        }
        known.sort();
        let extra = known.len().saturating_sub(COVERS);
        for (_, path) in known.into_iter().take(extra) {
            tokio::fs::remove_file(path).await?;
        }
        Ok(())
    }
}

/// Attente demandée par un service débordé, dans `Retry-After`.
fn asked_wait(headers: &HeaderMap) -> Duration {
    let seconds = headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok());
    let seconds = seconds.and_then(|text| text.trim().parse().ok());
    seconds.map_or(Duration::ZERO, Duration::from_secs)
}

/// Album d'un morceau, si le titre et l'artiste sont bien les mêmes : pas de pochette vaut
/// mieux qu'une fausse.
fn album(answer: &Value, title: &str, artist: &str) -> Option<String> {
    let same = |one: &Value, other: &str| fold(one.as_str().unwrap_or_default()) == fold(other);
    let recordings = answer["recordings"].as_array()?.iter().filter(|recording| {
        recording["score"].as_u64().unwrap_or(0) >= 90
            && same(&recording["title"], title)
            && same(&recording["artist-credit"][0]["name"], artist)
    });
    let releases: Vec<&Value> = recordings
        .filter_map(|recording| recording["releases"].as_array())
        .flatten()
        .filter(|release| release["status"] == "Official")
        .map(|release| &release["release-group"])
        // Une compilation montrerait une autre image que celle du disque.
        .filter(|group| {
            group["secondary-types"]
                .as_array()
                .is_none_or(Vec::is_empty)
        })
        .collect();
    let usual = |kinds: &[&str]| {
        let mut counts = BTreeMap::new();
        for group in &releases {
            if kinds.iter().any(|kind| group["primary-type"] == *kind) {
                *counts.entry(group["id"].as_str()?).or_insert(0) += 1;
            }
        }
        let most = *counts.values().max()?;
        let mut first = counts.iter().filter(|(_, count)| **count == most);
        // Deux albums à égalité : impossible de savoir lequel.
        let (id, _) = first.next()?;
        first.next().is_none().then(|| (*id).to_owned())
    };
    usual(&["Album"]).or_else(|| usual(&["Single", "EP"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choisit_l_album_et_non_une_compilation() {
        let release = |id: &str, kind: &str, more: Value| {
            json!({
                "status": "Official",
                "release-group": { "id": id, "primary-type": kind, "secondary-types": more },
            })
        };
        let recording = |artist: &str, releases: &[Value]| {
            json!({
                "score": 100,
                "title": "So what",
                "artist-credit": [{ "name": artist }],
                "releases": releases,
            })
        };
        let kind_of_blue = release("d", "Album", Value::Null);
        let mut all = vec![
            recording("Autre", &[release("a", "Album", json!([]))]),
            recording(
                "Miles Davis",
                &[release("b", "Album", json!(["Compilation"]))],
            ),
            recording("Miles Davis", &[release("c", "Single", json!([]))]),
            recording("Miles Davis", std::slice::from_ref(&kind_of_blue)),
        ];
        let choose = |all: &[Value]| album(&json!({ "recordings": all }), "So What", "Miles Davis");
        assert_eq!(choose(&all).as_deref(), Some("d"));
        // Un autre album à égalité : pas de pochette, puis celui qui revient le plus.
        all.push(recording(
            "Miles Davis",
            &[release("e", "Album", json!([]))],
        ));
        assert_eq!(choose(&all).as_deref(), Some("c"), "le seul disque sûr");
        all.push(recording("Miles Davis", &[kind_of_blue]));
        assert_eq!(choose(&all).as_deref(), Some("d"));
        assert_eq!(album(&json!({}), "a", "b"), None);
    }

    #[test]
    fn respecte_l_attente_demandee() {
        let asked = |value: &'static str| {
            let value = reqwest::header::HeaderValue::from_static(value);
            asked_wait(&HeaderMap::from_iter([(RETRY_AFTER, value)]))
        };
        assert_eq!(asked("7"), Duration::from_secs(7));
        assert_eq!(asked("plus tard"), Duration::ZERO);
        assert_eq!(asked_wait(&HeaderMap::new()), Duration::ZERO);
    }

    #[test]
    fn lit_un_morceau_reconnu() {
        let answer = json!({ "track": { "title": "So What", "subtitle": "Miles Davis", "images": { "coverart": "https://a/b.jpg" } } });
        assert_eq!(understand(&answer).unwrap().artist, "Miles Davis");
        assert_eq!(understand(&json!({ "matches": [] })), None);
        let one = identifier(&[0xAB; 16]);
        assert_eq!(one, "abababab-abab-4bab-abab-abababababab");
    }

    /// `ALBERTOS_EXTRAIT` : du son brut, mono, 16 bits, 16 kHz.
    #[tokio::test]
    #[ignore = "demande Internet et un extrait"]
    async fn reconnait_un_vrai_extrait() {
        let bytes = std::fs::read(std::env::var_os("ALBERTOS_EXTRAIT").unwrap()).unwrap();
        let sound: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .take(8 * RATE)
            .collect();
        let client = reqwest::Client::builder().user_agent(NAME).build().unwrap();
        let listener = Listener::new(client.clone());
        let found = listener.ask(&print(&sound), sound.len()).await.unwrap();
        println!("reconnu : {found:?}");
        let tune = found.expect("un morceau");
        assert!(fetch(&client, &tune.cover).await.is_some());
    }

    #[tokio::test]
    #[ignore = "demande Internet"]
    async fn trouve_une_vraie_pochette() {
        let folder = tempfile::tempdir().unwrap();
        let client = reqwest::Client::builder().user_agent(NAME).build().unwrap();
        let covers = Covers {
            client,
            folder: folder.path().to_owned(),
        };
        let cover = covers.find("So What", "Miles Davis").await.unwrap();
        assert!(cover.0.len() > 5_000);
        // La seconde fois, elle vient de l'appareil.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(covers.find("so what", "MILES DAVIS").await, Some(cover));
        assert_eq!(
            covers.find("Titre qui n'existe pas", "Miles Davis").await,
            None
        );
    }
}
