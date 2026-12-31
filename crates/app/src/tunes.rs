//! Pochettes en ligne, et morceaux reconnus sans titre.
//!
//! Les deux sont éteints au départ : un service extérieur apprend ce que l'on écoute. Rien ne
//! part du micro ; l'extrait vient du son que le lecteur joue déjà, et seule son
//! [empreinte](albertos_media::print) sort de l'appareil. Une panne ne se montre pas : la
//! musique n'en dépend pas.
//!
//! Un seul service à la fois : Shazam d'abord quand il manque le titre ou l'artiste, `MusicBrainz`
//! d'abord quand ils sont connus. L'autre ne sert que si le premier n'a pas donné de pochette, et
//! aucun ne cherche une image quand il y en a déjà une.

use std::cmp::Reverse;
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
use tokio::sync::mpsc;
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
/// Temps laissé à la station pour donner elle-même le titre, et au morceau pour commencer.
const HOPE: Duration = Duration::from_secs(12);
/// Attente avant de chercher de nouveau une pochette, et nombre d'essais.
const AGAIN: Duration = Duration::from_secs(30);
const TRIES: u8 = 3;
/// Disques essayés : tous n'ont pas d'image.
const DISCS: usize = 4;

/// Attente du son à reconnaître, après un toucher de la loupe.
const PATIENT: Duration = Duration::from_secs(12);

/// Ce que donne la loupe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Titre et artiste.
    Found(String),
    /// Le service ne le connaît pas.
    Unknown,
    /// Rien n'est parti, ou rien n'est revenu.
    Failed(String),
}

/// Un toucher de la loupe, et à qui répondre.
pub type Asked = Box<dyn FnOnce(Outcome) + Send>;

/// Un morceau reconnu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Tune {
    title: String,
    artist: String,
    cover: String,
}

/// Suit le lecteur et complète ce qu'il montre, tant que le programme tourne.
pub async fn run(control: Control, folder: PathBuf, mut asked: mpsc::Receiver<Asked>) {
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
    // Dernier morceau vu, et la pochette que l'on cherche encore pour lui.
    let mut seen = None;
    let mut search: Option<Search> = None;
    loop {
        tokio::select! {
            () = sleep(Duration::from_secs(1)) => {}
            Some(tell) = asked.recv() => tell(listener.search(&player).await),
        }
        let online = control.config().online;
        let sound = player.now().sound;
        player.set_listening(online.recognize && sound.is_some());
        let Some(now) = sound.filter(|now| now.state == State::Playing) else {
            continue;
        };
        let Some(owner) = now.origin.as_ref().map(|origin| origin.source.clone()) else {
            continue;
        };
        let turn = Turn::of(&now, listener.named.as_ref(), online.recognize);
        if online.recognize && turn != Turn::Look {
            listener.listen(&player, &now, &owner).await;
        }
        if online.covers {
            let song = song(&now).filter(|_| turn == Turn::Look || turn == Turn::Bare);
            let key = song.clone().map(|song| (now.id, now.place, song));
            if key != seen {
                seen = key;
                search = song.map(Search::new);
            }
            // Une image déjà là suffit, même celle de la station : rien ne part.
            if now.picture.is_some() {
                search = None;
            }
            if let Some(current) = &mut search
                && Instant::now() >= current.next
            {
                // Ce que Shazam a nommé sans image, il ne la trouvera pas mieux ensuite.
                let hear = online.recognize && now.live && turn == Turn::Look;
                let hear = hear.then_some(&mut listener);
                let found = current.advance(&covers, hear, &player).await;
                if let Some(picture) = found {
                    // Un autre morceau a pu commencer : le lecteur vérifie le titre.
                    drop(player.set_cover(&owner, now.id, now.place, &now.title, picture));
                    search = None;
                } else if current.left == 0 {
                    search = None;
                }
            }
        }
    }
}

/// Quel service peut servir à ce morceau maintenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// Il manque le titre ou l'artiste : Shazam seul.
    Listen,
    /// Shazam l'a nommé et a donné sa pochette : rien à chercher de plus.
    Named,
    /// Shazam l'a nommé, sans pochette : `MusicBrainz` la cherche avec ce nom.
    Bare,
    /// Titre et artiste viennent de la source : `MusicBrainz` d'abord.
    Look,
}

impl Turn {
    fn of(now: &Now, named: Option<&Named>, recognize: bool) -> Self {
        match named.filter(|named| named.title == now.title) {
            Some(named) if named.covered => Self::Named,
            Some(_) => Self::Bare,
            None if recognize && lacks_name(now) => Self::Listen,
            None => Self::Look,
        }
    }
}

/// Vrai pour une radio ou une prise dont on ne sait pas le titre et l'artiste. Le téléphone et
/// les fichiers disent déjà ce qu'ils jouent.
fn lacks_name(now: &Now) -> bool {
    now.genre == Genre::Radio && (!now.titled || song(now).is_none())
}

/// Titre que Shazam a donné à une radio.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    title: String,
    /// Vrai si la pochette est venue avec.
    covered: bool,
}

/// Titre et artiste en cours, si l'on en est sûr. Une radio les donne ensemble.
fn song(now: &Now) -> Option<Song> {
    let (title, artist) = match now.genre {
        Genre::Song => (now.title.as_str(), now.subtitle.as_str()),
        Genre::Radio => {
            let (artist, title) = now.title.split_once(" - ")?;
            (title, artist)
        }
        _ => return None,
    };
    Song::new(title, artist)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Song {
    title: String,
    artist: String,
}

impl Song {
    fn new(title: &str, artist: &str) -> Option<Self> {
        let (title, artist) = (title.trim(), artist.trim());
        (title.len() > 1 && artist.len() > 1).then(|| Self {
            title: title.to_owned(),
            artist: artist.to_owned(),
        })
    }

    /// Le même, écrit autrement : « Titre - Artiste », ou « Titre by Artiste - Station ».
    fn other(&self) -> Option<Self> {
        match self.artist.rsplit_once(" by ") {
            Some((title, artist)) => Self::new(title, artist),
            None => Self::new(&self.artist, &self.title),
        }
    }

    /// Vrai si ce titre et cet artiste désignent ce morceau.
    fn is(&self, title: &str, artist: &str) -> bool {
        let (ours, theirs) = (essence(artist), essence(&self.artist));
        let lead = essence(lead(&self.artist));
        !ours.is_empty()
            && essence(title) == essence(&self.title)
            && (ours == theirs || ours == lead || essence(self::lead(artist)) == lead)
    }
}

/// Note au journal d'où vient une pochette.
fn told(song: &Song, service: &str) {
    tracing::info!(
        title = song.title,
        artist = song.artist,
        service,
        "{}",
        tr!("pochette trouvée")
    );
}

/// Texte sans ce qui est entre parenthèses ou crochets, comme « (Radio Edit) ».
fn bare(text: &str) -> String {
    let mut depth = 0_u32;
    let mut kept = String::new();
    for letter in text.chars() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => kept.push(letter),
            _ => {}
        }
    }
    let kept = kept.trim();
    if kept.is_empty() { text } else { kept }.to_owned()
}

/// Premier artiste d'une collaboration.
fn lead(artist: &str) -> &str {
    let ends = [
        " feat",
        " ft",
        " featuring ",
        " & ",
        ", ",
        " x ",
        " vs",
        " and ",
        " et ",
    ];
    let lower = artist.to_ascii_lowercase();
    let end = ends.iter().filter_map(|end| lower.find(end)).min();
    artist[..end.unwrap_or(artist.len())].trim()
}

/// Ce qui reste d'un nom sans accents, ponctuation, version ni invités.
fn essence(text: &str) -> String {
    let text = fold(&bare(text));
    let end = [" feat", " ft. "]
        .iter()
        .filter_map(|end| text.find(end))
        .min();
    let text = &text[..end.unwrap_or(text.len())];
    text.chars()
        .filter(|letter| letter.is_alphanumeric())
        .collect()
}

/// Recherche d'une pochette, reprise tant qu'elle a une chance.
struct Search {
    song: Song,
    next: Instant,
    /// Essais restants.
    left: u8,
    /// Les disques connus n'ont rien : reste à écouter.
    hearing: bool,
}

impl Search {
    fn new(song: Song) -> Self {
        Self {
            song,
            next: Instant::now(),
            left: TRIES,
            hearing: false,
        }
    }

    /// Un pas : les disques d'abord, puis l'oreille si la personne l'a permise.
    async fn advance(
        &mut self,
        covers: &Covers,
        listener: Option<&mut Listener>,
        player: &Player,
    ) -> Option<Picture> {
        self.left -= 1;
        self.next = Instant::now() + AGAIN;
        if !self.hearing {
            match covers.find(&self.song).await {
                Ok(Some(picture)) => return Some(picture),
                Ok(None) => {
                    tracing::info!(
                        title = self.song.title,
                        artist = self.song.artist,
                        ecoute = listener.is_some(),
                        "{}",
                        tr!("aucune pochette dans MusicBrainz")
                    );
                    self.hearing = true;
                    // Le titre arrive souvent avant le morceau.
                    self.next = Instant::now() + HOPE;
                    self.left = if listener.is_some() { 2 } else { 0 };
                }
                // En panne ou débordé : le morceau dure assez pour un autre essai.
                Err(error) => {
                    tracing::warn!(
                        %error,
                        title = self.song.title,
                        essais_restants = self.left,
                        "{}",
                        tr!("pochettes en ligne indisponibles")
                    );
                }
            }
            return None;
        }
        let tune = listener?.hear(player).await?;
        if !self.song.is(&tune.title, &tune.artist) {
            tracing::info!(
                annonce = self.song.title,
                entendu = tune.title,
                "{}",
                tr!("Shazam entend un autre morceau, sa pochette est ignorée")
            );
            return None;
        }
        let picture = fetch(&covers.client, &tune.cover).await?;
        covers.keep(&self.song, Some(&picture)).await;
        told(&self.song, "Shazam");
        Some(picture)
    }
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
    named: Option<Named>,
}

impl Listener {
    fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            current: None,
            next: Instant::now(),
            found: None,
            named: None,
        }
    }

    /// Écoute un morceau que la station nomme, pour sa seule pochette.
    async fn hear(&mut self, player: &Player) -> Option<Tune> {
        if Instant::now() < self.next {
            return None;
        }
        let sound = player.excerpt()?;
        let length = sound.len();
        let print = tokio::task::spawn_blocking(move || print(&sound)).await;
        match self.ask(&print.ok()?, length).await {
            Ok(tune) => tune,
            Err(error) => {
                self.next = Instant::now() + REFUSED;
                tracing::warn!(error, "{}", tr!("reconnaissance des titres refusée"));
                None
            }
        }
    }

    /// Cherche une fois ce que l'appareil joue, parce qu'on l'a demandé.
    async fn search(&mut self, player: &Player) -> Outcome {
        player.set_listening(true);
        let started = Instant::now();
        let sound = loop {
            if let Some(sound) = player.excerpt() {
                break sound;
            }
            let playing = player.now().sound;
            if playing.is_none_or(|now| now.state == State::Paused) || started.elapsed() > PATIENT {
                return Outcome::Failed(tr!("Rien ne joue assez longtemps.").to_owned());
            }
            sleep(Duration::from_millis(250)).await;
        };
        let length = sound.len();
        let print = tokio::task::spawn_blocking(move || print(&sound)).await;
        let Ok(print) = print else {
            return Outcome::Unknown;
        };
        match self.ask(&print, length).await {
            Ok(Some(tune)) => {
                if let Some(now) = player.now().sound {
                    self.show(player, &now, &tune).await;
                }
                Outcome::Found(format!("{} · {}", tune.title, tune.artist))
            }
            Ok(None) => Outcome::Unknown,
            Err(error) => {
                tracing::warn!(error, "{}", tr!("reconnaissance des titres refusée"));
                Outcome::Failed(tr!("Shazam ne répond pas. Réessaie plus tard.").to_owned())
            }
        }
    }

    /// Donne à une radio sans titre celui du morceau reconnu.
    async fn show(&mut self, player: &Player, now: &Now, tune: &Tune) {
        let Some(origin) = now.origin.as_ref().filter(|_| now.genre == Genre::Radio) else {
            return;
        };
        let ours = self.named.as_ref();
        if !lacks_name(now) && ours.is_none_or(|named| named.title != now.title) {
            return;
        }
        self.found = Some(Instant::now());
        let title = format!("{} - {}", tune.artist, tune.title);
        // Le même morceau, réentendu : son image est déjà là.
        if ours.is_some_and(|named| named.covered && named.title == title) {
            return;
        }
        let about = About {
            title: title.clone(),
            subtitle: station(now),
            cover: None,
        };
        drop(player.update(&origin.source, now.id, about));
        let mut covered = false;
        if let Some(picture) = fetch(&self.client, &tune.cover).await {
            drop(player.set_cover(&origin.source, now.id, now.place, &title, picture));
            covered = true;
        }
        self.named = Some(Named { title, covered });
    }

    async fn listen(&mut self, player: &Player, now: &Now, owner: &str) {
        if self.current.is_none_or(|(id, _)| id != now.id) {
            self.current = Some((now.id, Instant::now()));
            self.found = None;
            self.named = None;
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
        match found {
            Ok(Some(tune)) => self.show(player, now, &tune).await,
            // Une publicité ou un animateur : le titre d'avant reste un moment.
            Ok(None) if self.found.is_some_and(|found| found.elapsed() > FORGET) => {
                self.found = None;
                self.named = None;
                let about = About {
                    title: station(now),
                    subtitle: String::new(),
                    cover: None,
                };
                drop(player.update(owner, now.id, about));
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(error, "{}", tr!("reconnaissance des titres refusée"));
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
        let tune = understand(&answer);
        if let Some(tune) = &tune {
            tracing::info!(
                title = tune.title,
                artist = tune.artist,
                "{}",
                tr!("morceau reconnu par Shazam")
            );
        } else {
            tracing::info!("{}", tr!("morceau inconnu de Shazam"));
        }
        Ok(tune)
    }
}

/// Nom de la station, que son titre a pu remplacer.
fn station(now: &Now) -> String {
    let line = now.queue.get(now.place);
    line.map_or_default(|line| line.title.clone())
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
    /// Fichier de la pochette d'un morceau.
    fn file(&self, song: &Song) -> PathBuf {
        // Le numéro change avec la façon de chercher : un ancien « rien » ne compte plus.
        let key = format!("2\n{}\n{}", essence(&song.artist), essence(&song.title));
        self.folder
            .join(identifier(&Sha256::digest(key.as_bytes())[..16]))
    }

    /// Pochette d'un morceau, ou rien s'il n'y en a pas ; une erreur se retente.
    async fn find(&self, song: &Song) -> anyhow::Result<Option<Picture>> {
        // Un fichier vide retient qu'il n'y en a pas : inutile de redemander.
        if let Ok(known) = tokio::fs::read(self.file(song)).await {
            let known = (!known.is_empty()).then(|| Picture(Arc::new(known)));
            if known.is_some() {
                told(song, "appareil");
            }
            return Ok(known);
        }
        let mut picture = None;
        for song in [Some(song.clone()), song.other()].into_iter().flatten() {
            picture = self.discs(&song).await?;
            if picture.is_some() {
                break;
            }
        }
        self.keep(song, picture.as_ref()).await;
        if picture.is_some() {
            told(song, "MusicBrainz");
        }
        Ok(picture)
    }

    /// Image du premier disque de ce morceau qui en a une.
    async fn discs(&self, song: &Song) -> anyhow::Result<Option<Picture>> {
        let quoted = |text: &str| text.replace(['"', '\\'], " ");
        let artist = format!(
            "(artist:\"{}\" OR artist:\"{}\")",
            quoted(&song.artist),
            quoted(lead(&song.artist))
        );
        let title = quoted(&bare(&song.title));
        let query = format!("recording:\"{title}\" AND {artist}");
        let mut discs = albums(&self.ask("recording", &query).await?, song);
        if discs.is_empty() {
            // Un tube n'est parfois connu que par des compilations : reste son propre disque.
            let query = format!("releasegroup:\"{title}\" AND {artist}");
            discs = own(&self.ask("release-group", &query).await?, song);
        }
        for disc in discs.into_iter().take(DISCS) {
            let url = format!("https://coverartarchive.org/release-group/{disc}/front-500");
            if let Some(picture) = fetch(&self.client, &url).await {
                return Ok(Some(picture));
            }
        }
        Ok(None)
    }

    /// Interroge `MusicBrainz`.
    async fn ask(&self, what: &str, query: &str) -> anyhow::Result<Value> {
        let url = reqwest::Url::parse_with_params(
            &format!("https://musicbrainz.org/ws/2/{what}"),
            [("query", query), ("fmt", "json"), ("limit", "100")],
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
            tracing::warn!(attente = ?wait, "{}", tr!("MusicBrainz est débordé, nouvel essai"));
            sleep(wait).await;
            pause *= 2;
        };
        let answer = answer.json().await?;
        // Il demande une question par seconde, au plus.
        sleep(Duration::from_secs(1)).await;
        Ok(answer)
    }

    async fn keep(&self, song: &Song, picture: Option<&Picture>) {
        let bytes = picture.map_or(&[][..], |picture| &picture.0);
        if let Err(error) = self.write(&self.file(song), bytes).await {
            tracing::warn!(%error, "{}", tr!("pochette non gardée"));
        }
    }

    async fn write(&self, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

/// Disques où se trouve un morceau, du plus sûr au moins sûr : l'album qui revient le plus
/// souvent, puis le plus ancien, puis les simples. Le titre et l'artiste doivent être les
/// mêmes : pas de pochette vaut mieux qu'une fausse.
fn albums(answer: &Value, song: &Song) -> Vec<String> {
    let recordings = answer["recordings"].as_array().into_iter().flatten();
    let recordings = recordings.filter(|recording| {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        song.is(
            &text(&recording["title"]),
            &text(&recording["artist-credit"][0]["name"]),
        )
    });
    let releases = recordings
        .filter_map(|recording| recording["releases"].as_array())
        .flatten()
        .filter(|release| release["status"] == "Official")
        // Une compilation montrerait une autre image que celle du disque.
        .filter(|release| is_plain(&release["release-group"]));
    let mut discs: BTreeMap<&str, (bool, Reverse<u32>, &str)> = BTreeMap::new();
    for release in releases {
        let group = &release["release-group"];
        let Some(id) = group["id"].as_str() else {
            continue;
        };
        // Sans date, il passe après les autres.
        let date = release["date"].as_str().filter(|date| !date.is_empty());
        let date = date.unwrap_or("9999");
        let single = group["primary-type"] != "Album";
        let disc = discs.entry(id).or_insert((single, Reverse(0), date));
        disc.1.0 += 1;
        disc.2 = disc.2.min(date);
    }
    let mut discs: Vec<_> = discs.into_iter().map(|(id, rank)| (rank, id)).collect();
    discs.sort_unstable();
    discs.into_iter().map(|(_, id)| id.to_owned()).collect()
}

/// Disques qui portent le nom du morceau.
fn own(answer: &Value, song: &Song) -> Vec<String> {
    let groups = answer["release-groups"].as_array().into_iter().flatten();
    let groups = groups.filter(|group| {
        let title = group["title"].as_str().unwrap_or_default();
        let artist = group["artist-credit"][0]["name"].as_str();
        is_plain(group) && song.is(title, artist.unwrap_or_default())
    });
    groups
        .filter_map(|group| group["id"].as_str().map(str::to_owned))
        .collect()
}

/// Vrai pour un disque de l'artiste, et non une compilation, un concert ou un remix.
fn is_plain(group: &Value) -> bool {
    let kinds = group["secondary-types"].as_array();
    let main = ["Album", "Single", "EP"];
    kinds.is_none_or(Vec::is_empty) && main.iter().any(|kind| group["primary-type"] == *kind)
}

#[cfg(test)]
mod tests {
    use albertos_core::media::Kind;

    use super::*;

    #[test]
    fn une_reponse_piegee_ne_l_arrete_pas() {
        let heard = r#"{"track":{"title":"Été","subtitle":"Léa","images":{"coverarthq":"https://a.ca/x.jpg"}}}"#;
        let found = r#"{"recordings":[{"score":100,"title":"Été","artist-credit":[{"name":"Léa"}],"releases":[{"status":"Official","release-group":{"id":"a","primary-type":"Album","secondary-types":[]}}]}]}"#;
        let song = Song::new("Été", "Léa").unwrap();
        albertos_hostile::feed_text(&[heard, found], |text| {
            if let Ok(answer) = serde_json::from_str::<Value>(text) {
                drop((
                    understand(&answer),
                    albums(&answer, &song),
                    own(&answer, &song),
                ));
            }
        });
    }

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
        let wanted = Song::new("So What (Remastered)", "Miles Davis feat. Bill Evans").unwrap();
        let choose = |all: &[Value]| albums(&json!({ "recordings": all }), &wanted);
        assert_eq!(choose(&all), ["d", "c"], "l'album, puis le simple");
        // Deux albums à égalité : le plus ancien.
        let mut first = release("e", "Album", json!([]));
        first["date"] = json!("1959-08-17");
        all.push(recording("Miles Davis", &[first]));
        assert_eq!(choose(&all), ["e", "d", "c"]);
        all.push(recording("Miles Davis", &[kind_of_blue]));
        assert_eq!(choose(&all), ["d", "e", "c"], "celui qui revient le plus");
        assert_eq!(albums(&json!({}), &wanted), Vec::<String>::new());
    }

    #[test]
    fn un_seul_service_a_la_fois() {
        let playing = |genre, title: &str, titled| Now {
            id: 1,
            kind: Kind::Sound,
            genre,
            title: title.to_owned(),
            subtitle: String::new(),
            source: String::new(),
            picture: None,
            live: true,
            titled,
            state: State::Playing,
            position: 0.0,
            length: None,
            has_next: false,
            has_previous: false,
            has_sound: true,
            muted: false,
            origin: None,
            favorite: false,
            queue: Arc::default(),
            place: 0,
            chapters: Arc::default(),
        };
        let radio = |title: &str, titled| playing(Genre::Radio, title, titled);
        let named = |covered| Named {
            title: "Artiste - Titre".to_owned(),
            covered,
        };
        // Sans titre, ou sans artiste : Shazam seul, même si le nom de la station a un tiret.
        for (title, titled) in [
            ("Radio X", false),
            ("Radio - X", false),
            ("Publicité", true),
        ] {
            let now = radio(title, titled);
            assert_eq!(Turn::of(&now, None, true), Turn::Listen, "{title}");
        }
        let known = radio("Artiste - Titre", true);
        assert_eq!(Turn::of(&known, None, true), Turn::Look);
        // Nommé par Shazam : MusicBrainz ne sert que s'il manque la pochette.
        let heard = radio("Artiste - Titre", false);
        assert_eq!(Turn::of(&heard, Some(&named(true)), true), Turn::Named);
        assert_eq!(Turn::of(&heard, Some(&named(false)), true), Turn::Bare);
        // La station a changé de titre depuis.
        let next = radio("Autre - Morceau", true);
        assert_eq!(Turn::of(&next, Some(&named(true)), true), Turn::Look);
        let file = playing(Genre::Song, "Piste 1", false);
        assert_eq!(Turn::of(&file, None, true), Turn::Look);
    }

    #[test]
    fn reconnait_un_morceau_ecrit_autrement() {
        let song = |title: &str, artist: &str| Song::new(title, artist).unwrap();
        assert!(song("Waves [Robin Schulz Remix]", "Mr. Probz").is("Waves", "Mr Probz"));
        assert!(song("Creep (Clean)", "TLC").is("creep", "TLC"));
        assert!(song("L’été indien", "JOE DASSIN").is("L'ete indien", "Joe Dassin"));
        assert!(song("One", "Abba feat. B").is("One", "Abba"));
        assert!(!song("Waves", "Mr. Probz").is("Waves", "Kanye West"));
        assert!(!song("Two", "Abba").is("One", "Abba"));
        let vinyl = song("Classic Vinyl", "I'll Be Home by Bing Crosby");
        assert_eq!(vinyl.other(), Song::new("I'll Be Home", "Bing Crosby"));
        assert_eq!(song("A1", "B1").other(), Song::new("B1", "A1"));
        assert_eq!(bare("(Tout)"), "(Tout)");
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

    /// `ALBERTOS_TITRES`, une liste JSON de titres de radio, dit combien ont une pochette.
    #[tokio::test]
    #[ignore = "demande Internet"]
    async fn trouve_une_vraie_pochette() {
        let folder = tempfile::tempdir().unwrap();
        // Le même que sur l'appareil : seulement du HTTPS, jusqu'au bout des renvois.
        let client = reqwest::Client::builder().user_agent(NAME);
        let client = client.timeout(PATIENCE).https_only(true).build().unwrap();
        let covers = Covers {
            client,
            folder: folder.path().to_owned(),
        };
        if let Some(titles) = std::env::var_os("ALBERTOS_TITRES") {
            let titles: Vec<String> =
                serde_json::from_slice(&std::fs::read(titles).unwrap()).unwrap();
            for line in titles {
                let (artist, title) = line.split_once(" - ").unwrap();
                let found = covers.find(&Song::new(title, artist).unwrap()).await;
                let size = found.map(|picture| picture.map(|picture| picture.0.len()));
                println!("{line} : {size:?}");
            }
            return;
        }
        let song = |title: &str| Song::new(title, "Miles Davis").unwrap();
        let cover = covers.find(&song("So What")).await.unwrap().unwrap();
        assert!(cover.0.len() > 5_000);
        // La seconde fois, elle vient de l'appareil.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(covers.find(&song("so what")).await.unwrap(), Some(cover));
        let nothing = covers.find(&song("Titre qui n'existe pas")).await;
        assert_eq!(nothing.unwrap(), None);
    }
}
