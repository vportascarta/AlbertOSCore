use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use albertos_core::config::Secret;
use albertos_core::journal::{Kind, Recorder};
use albertos_core::media::{Picture, State};
use albertos_core::people::owner_of;
use albertos_core::reach::{Means, Reach, Rule};
use albertos_core::reminder::{Button, Post, Reminders};
use albertos_core::vault::{Kind as Sort, Need};
use albertos_core::work::{Outcome, Running};
use albertos_core::{Error, widget};
use albertos_i18n::tr;
use albertos_media::player::{About, Item};
use albertos_media::source::Source;
use albertos_media::studio::Studio;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::timeout;
use url::Url;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, ResourceLimiter, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::accounts::Lapse;
use crate::bindings::Module;
use crate::bindings::albertos::module::{
    context, credentials, database, files, http, location, log, media, notifications, tasks,
    websocket,
};
use crate::contract::Contract;
use crate::files::{Failure as Unkept, Folder};
use crate::keyring::{Keyring, Own, Refusal};
use crate::manifest::Topic;
use crate::modules::Wanted;
use crate::network::{Fetched, Incoming, Network};
use crate::permission::{Level, Permission, Rights, Standing, denied};
use crate::seal::{Algorithm, Encoding, Form, Seals};
use crate::storage::{self, Drawer};
use crate::task::Tasks;
use crate::worker::Loan;

pub(crate) use crate::bindings::exports::albertos::module::guest::Reply;

/// Mémoire d'un module en marche, tous blocs confondus.
pub(crate) const MAX_MEMORY: usize = 512 * 1024 * 1024;
/// Mémoire d'un module pas encore approuvé : assez pour se décrire.
pub(crate) const MAX_UNKNOWN: usize = 64 * 1024 * 1024;
/// Place d'un élément de table dans l'hôte, arrondie au-dessus.
const ELEMENT: usize = 16;
/// Période à laquelle un module en plein calcul rend la main.
const TICK: Duration = Duration::from_millis(20);
/// Longueur d'une ligne de journal venue d'un module.
const MAX_LOG: usize = 1_000;
/// Longueur de l'identifiant d'une notification.
const MAX_ID: usize = 200;
/// Image d'une notification, en octets.
const MAX_IMAGE: usize = 1024 * 1024;
/// Boutons d'une notification.
const MAX_BUTTONS: usize = 3;
/// Droits et adresses d'un même besoin d'identifiant.
const MAX_NEED: usize = 20;
/// Interfaces offertes aux modules, pour `context.supports`.
const INTERFACES: [&str; 11] = [
    "log",
    "http",
    "websocket",
    "notifications",
    "database",
    "media",
    "context",
    "files",
    "location",
    "credentials",
    "tasks",
];

/// Compte toute la mémoire d'un module : la limite de Wasmtime vaut pour chaque bloc,
/// et un module peut en ouvrir des milliers.
#[derive(Debug)]
struct Budget {
    left: usize,
}

impl Budget {
    fn take(&mut self, size: Option<usize>) -> bool {
        let left = size.and_then(|size| self.left.checked_sub(size));
        self.left = left.unwrap_or(self.left);
        left.is_some()
    }
}

impl ResourceLimiter for Budget {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(self.take(desired.checked_sub(current)))
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let extra = desired.checked_sub(current);
        Ok(self.take(extra.and_then(|extra| extra.checked_mul(ELEMENT))))
    }

    fn instances(&self) -> usize {
        100
    }

    fn tables(&self) -> usize {
        100
    }

    fn memories(&self) -> usize {
        20
    }
}

struct Host {
    name: String,
    recorder: Recorder,
    wasi: WasiCtx,
    table: ResourceTable,
    limits: Budget,
    network: Network,
    /// Absent pendant `describe` : rien n'est encore approuvé.
    notifier: Option<Notifier>,
    /// Absent aussi si le module n'a pas demandé de base.
    drawer: Option<Drawer>,
    /// Absent aussi quand l'appareil n'a pas de lecteur.
    stage: Option<Stage>,
    /// Dossier du module.
    folder: Option<Folder>,
    /// Ce qu'il a le droit de faire ; absent pendant `describe`.
    rights: Option<Rights>,
    keyring: Option<Keyring>,
    /// Comptes en ligne dont un jeton a été placé.
    accounts: BTreeSet<String>,
    /// Secrets prêtés le temps d'un appel.
    lent: Vec<Own>,
    seals: Seals,
    /// Adresse de chaque connexion ouverte : une marque n'y part que si elle lui est liée.
    sockets: HashMap<u32, Url>,
    /// Vrai pendant un appel que la personne a demandé.
    asked: bool,
    /// De quoi lancer une tâche ; absent dans l'exemplaire qui en fait une.
    tasks: Option<Tasks>,
    /// La tâche que fait cet exemplaire.
    work: Option<Arc<Running>>,
    /// Vrai si l'assistant peut regarder une image.
    sight: Arc<AtomicBool>,
}

impl Host {
    /// Demande à se servir d'une permission ; un refus est une réponse normale.
    fn demand(&self, permission: Permission) -> Result<Level, String> {
        match &self.rights {
            Some(rights) => rights.demand(permission, self.asked),
            None => Err(denied(tr!("module non approuvé"))),
        }
    }

    /// Met les secrets à la place des marques, seulement vers leurs adresses.
    fn unseal(&self, url: &str, headers: Headers, body: Option<Vec<u8>>) -> Result<Sent, String> {
        let url = self.seals.open_address(url)?;
        let target = Url::parse(&url).map_err(|error| tr!("adresse invalide : {error}", error))?;
        let headers = headers
            .into_iter()
            .map(|(name, value)| Ok((name, self.seals.open(&value, &target)?)))
            .collect::<Result<_, String>>()?;
        let body = body
            .map(|body| self.seals.open_bytes(body, &target))
            .transpose()?;
        Ok((url, headers, body))
    }

    /// Retire les secrets de ce qu'un serveur a répondu.
    fn hide(&self, answer: Result<Fetched, String>) -> Result<Fetched, String> {
        match answer {
            Ok(answer) => Ok(Fetched {
                status: answer.status,
                headers: answer
                    .headers
                    .into_iter()
                    .map(|(name, value)| (name, self.seals.hide(value)))
                    .collect(),
                body: self.seals.hide_bytes(answer.body),
            }),
            Err(error) => Err(self.seals.hide(error)),
        }
    }
}

type Headers = Vec<(String, String)>;
/// Requête prête à partir : adresse, en-têtes et corps.
type Sent = (String, Headers, Option<Vec<u8>>);

/// Accès d'un module approuvé aux médias.
#[derive(Debug, Clone)]
pub(crate) struct Stage {
    pub(crate) studio: Studio,
    /// Identifiant du module.
    pub(crate) owner: String,
    /// Son nom affiché.
    pub(crate) name: String,
    /// Vrai s'il a demandé à ouvrir des médias.
    pub(crate) opens: bool,
}

impl WasiView for Host {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl log::Host for Host {
    async fn write(&mut self, message: String) {
        let message: String = message.chars().take(MAX_LOG).collect();
        tracing::info!(module = %self.name, message, "module");
        self.recorder.record(Kind::Log, &message, "", false, None);
    }
}

impl notifications::Host for Host {
    async fn notify(
        &mut self,
        channel: String,
        id: String,
        title: String,
        body: String,
    ) -> Result<(), String> {
        self.post(notifications::Notification {
            channel,
            id,
            title,
            body,
            image: None,
            buttons: Vec::new(),
        })
        .await
    }

    async fn post(&mut self, notification: notifications::Notification) -> Result<(), String> {
        let (channel, id) = (&notification.channel, &notification.id);
        let summary = tr!("notification {channel}/{id}", channel, id);
        let detail = format!("{}\n{}", notification.title, notification.body);
        let allowed = self.demand(Permission::Notifications);
        let result = match (&self.notifier, allowed) {
            (Some(notifier), Ok(_)) => notifier.post(notification).await,
            (_, Err(refused)) => Err(refused),
            (None, _) => Err(tr!("module non approuvé").to_owned()),
        };
        let failed = result.is_err();
        let detail = match &result {
            Ok(()) => detail,
            Err(error) => format!("{detail}\n← {error}"),
        };
        self.recorder
            .record(Kind::Notice, &summary, &detail, failed, None);
        result
    }

    async fn withdraw(&mut self, channel: String, id: String) -> Result<(), String> {
        match &self.notifier {
            Some(notifier) => notifier.withdraw(channel, id).await,
            None => Err(tr!("module non approuvé").to_owned()),
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl http::Host for Host {
    async fn request(
        &mut self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<String>,
    ) -> Result<String, String> {
        let start = Instant::now();
        let sent = body.clone().unwrap_or_default();
        let ready = self
            .demand(Permission::Http)
            .and_then(|_| self.unseal(&url, headers, body.map(String::into_bytes)));
        let result = match ready {
            Ok((url, headers, body)) => {
                let result = self.network.request(&method, &url, headers, body).await;
                match result {
                    Ok(text) => Ok(self.seals.hide(text)),
                    Err(error) => {
                        if error.starts_with("HTTP 401") {
                            self.distrust();
                        }
                        Err(self.seals.hide(error))
                    }
                }
            }
            Err(refused) => Err(refused),
        };
        let (Ok(answer) | Err(answer)) = &result;
        // Les en-têtes portent souvent un jeton : la page ne les montre pas.
        let detail = if sent.is_empty() {
            answer.clone()
        } else {
            format!("→ {sent}\n← {answer}")
        };
        self.recorder.record(
            Kind::Http,
            &format!("{method} {url}"),
            &detail,
            result.is_err(),
            Some(start.elapsed()),
        );
        result
    }

    async fn fetch(
        &mut self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<http::Response, String> {
        let start = Instant::now();
        let sent = body.as_ref().map_or(0, Vec::len);
        let ready = self
            .demand(Permission::Http)
            .and_then(|_| self.unseal(&url, headers, body));
        let result = match ready {
            Ok((url, headers, body)) => {
                let answer = self.network.fetch(&method, &url, headers, body).await;
                if answer.as_ref().is_ok_and(|answer| answer.status == 401) {
                    self.distrust();
                }
                self.hide(answer)
            }
            Err(refused) => Err(refused),
        };
        // Des octets ne se lisent pas : leur nombre suffit au journal.
        let answer = match &result {
            Ok(answer) => tr!(
                "{sent} octets envoyés, {received} reçus, HTTP {status}",
                sent,
                received = answer.body.len(),
                status = answer.status
            ),
            Err(error) => error.clone(),
        };
        self.recorder.record(
            Kind::Http,
            &format!("{method} {url}"),
            &answer,
            result.is_err(),
            Some(start.elapsed()),
        );
        result.map(Into::into)
    }

    async fn start(
        &mut self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<u32, String> {
        let result = self
            .demand(Permission::Http)
            .and_then(|_| self.unseal(&url, headers, body))
            .and_then(|(url, headers, body)| self.network.start(&method, &url, headers, body));
        let detail = match &result {
            Ok(request) => tr!("demande {request}, la réponse suivra", request),
            Err(error) => error.clone(),
        };
        let summary = format!("{method} {url}");
        self.recorder
            .record(Kind::Http, &summary, &detail, result.is_err(), None);
        result
    }
}

impl From<Fetched> for http::Response {
    fn from(answer: Fetched) -> Self {
        Self {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl media::Host for Host {
    async fn snapshot(&mut self, source: media::Origin, max_width: u32) -> Result<Vec<u8>, String> {
        let start = Instant::now();
        let place = place_of(&source.url);
        let ready = self
            .stage()
            .and_then(|stage| Ok((stage, self.source(source)?)));
        let result = async {
            let (stage, source) = ready?;
            let size = (max_width.min(MAX_SIDE), MAX_SIDE);
            stage
                .studio
                .decoder
                .still(&source, size, 0.0)
                .await
                .map_err(said)
        };
        let result = result.await.map_err(|error: String| self.seals.hide(error));
        let detail = match &result {
            Ok(image) => tr!("image de {size} octets", size = image.len()),
            Err(error) => error.clone(),
        };
        self.note_media(
            &tr!("image de {place}", place),
            &detail,
            result.is_err(),
            start,
        );
        result
    }

    async fn probe(&mut self, source: media::Origin) -> Result<media::Info, String> {
        let start = Instant::now();
        let place = place_of(&source.url);
        let ready = self
            .stage()
            .and_then(|stage| Ok((stage, self.source(source)?)));
        let result = async {
            let (stage, source) = ready?;
            stage.studio.decoder.probe(&source).await.map_err(said)
        };
        let result = result.await.map_err(|error: String| self.seals.hide(error));
        let detail = result
            .as_ref()
            .map_or_else(Clone::clone, |info| info.codec.clone());
        self.note_media(
            &tr!("examen de {place}", place),
            &detail,
            result.is_err(),
            start,
        );
        result.map(|info| media::Info {
            picture: info.picture,
            sound: info.sound,
            codec: info.codec,
            seconds: info.seconds,
        })
    }

    async fn open(&mut self, source: media::Origin, about: media::About) -> Result<u32, String> {
        let start = Instant::now();
        let place = place_of(&source.url);
        let result = self.open_media(source, about);
        let detail = match &result {
            Ok(id) => tr!("média {id}", id),
            Err(error) => error.clone(),
        };
        self.note_media(
            &tr!("ouverture de {place}", place),
            &detail,
            result.is_err(),
            start,
        );
        result
    }

    async fn update(&mut self, id: u32, about: media::About) -> Result<(), String> {
        let stage = self.stage()?;
        let cover = self.cover(about.cover.as_deref());
        let about = About {
            title: about.title,
            subtitle: about.subtitle,
            cover,
        };
        stage
            .studio
            .player
            .update(&stage.owner, id, about)
            .map_err(said)
    }

    async fn close(&mut self, id: u32) -> Result<(), String> {
        let stage = self.stage()?;
        stage.studio.player.close(&stage.owner, id).map_err(said)
    }

    async fn status(&mut self, id: u32) -> media::State {
        let state = self.stage().ok();
        let state = state.and_then(|stage| stage.studio.player.status(&stage.owner, id));
        match state {
            Some(State::Opening) => media::State::Opening,
            Some(State::Playing) => media::State::Playing,
            Some(State::Paused) => media::State::Paused,
            Some(State::Reconnecting) => media::State::Reconnecting,
            Some(State::Failed(_)) | None => media::State::Closed,
        }
    }
}

/// Côté le plus grand d'une image rendue à un module.
const MAX_SIDE: u32 = 1_920;

#[expect(clippy::needless_pass_by_value, reason = "sert à `map_err`")]
fn said(error: Error) -> String {
    tracing::debug!(%error, "{}", tr!("média refusé"));
    error.message().to_owned()
}

fn is_sealed(url: &str, headers: &[(String, String)]) -> bool {
    Seals::marks(url) || headers.iter().any(|(_, value)| Seals::marks(value))
}

/// Source permise par `reach`. Porteuse d'un secret, elle ne joint que son propre hôte : une
/// redirection emmènerait ses en-têtes ailleurs.
pub(crate) fn open_source(
    url: &str,
    headers: Headers,
    reach: Reach,
    sealed: bool,
) -> Result<Source, Error> {
    let source = Source::address(url, headers, reach)?;
    match source {
        Source::Address { url, headers, .. } if sealed => {
            let host = url.host_str().unwrap_or_default();
            let port = albertos_core::reach::usual_port(url.scheme());
            let port = url.port().or(port).unwrap_or_default();
            let only = Rule::write(&format!("{host}:{port}"), &[Means::Media].into());
            Ok(Source::Address {
                url,
                headers,
                reach: Reach::new([only]),
            })
        }
        source => Ok(source),
    }
}

/// Hôte d'une adresse, pour le journal : elle peut porter un mot de passe.
fn place_of(url: &str) -> String {
    let url = url::Url::parse(url).ok();
    let host = url.as_ref().and_then(|url| url.host_str());
    host.unwrap_or("?").to_owned()
}

impl Host {
    fn stage(&self) -> Result<Stage, String> {
        let missing = || tr!("les médias ne sont pas disponibles").to_owned();
        self.stage.clone().ok_or_else(missing)
    }

    fn source(&self, stream: media::Origin) -> Result<Source, String> {
        self.demand(Permission::Media)?;
        let sealed = is_sealed(&stream.url, &stream.headers);
        let (url, headers, _) = self.unseal(&stream.url, stream.headers, None)?;
        let reach = self.network.media_reach();
        open_source(&url, headers, reach, sealed).map_err(said)
    }

    /// Couverture ; une mauvaise adresse ne doit pas empêcher le son.
    fn cover(&self, url: Option<&str>) -> Option<Source> {
        let url = url.filter(|url| !url.is_empty())?;
        let opened = self.seals.open_address(url).ok()?;
        let reach = self.network.media_reach();
        open_source(&opened, Vec::new(), reach, Seals::marks(url)).ok()
    }

    fn open_media(&self, source: media::Origin, about: media::About) -> Result<u32, String> {
        let stage = self.stage()?;
        if !stage.opens {
            return Err(tr!("ce module n’a pas demandé à ouvrir des médias").to_owned());
        }
        if !self.asked {
            let refused = tr!("un média ne s’ouvre que si la personne le demande");
            return Err(refused.to_owned());
        }
        let item = Item {
            source: self.source(source)?,
            cover: self.cover(about.cover.as_deref()),
            // Une marque ne vaudrait plus rien au prochain démarrage.
            cover_url: about
                .cover
                .filter(|url| !Seals::marks(url))
                .unwrap_or_default(),
            title: about.title,
            subtitle: about.subtitle,
            fallback: String::new(),
            live: about.live,
            genre: None,
            chapters: Vec::new(),
            remote: None,
            origin: None,
        };
        let player = &stage.studio.player;
        player
            .open(&stage.owner, &stage.name, vec![item], 0)
            .map_err(said)
    }

    fn note_media(&self, summary: &str, detail: &str, failed: bool, start: Instant) {
        let duration = Some(start.elapsed());
        self.recorder
            .record(Kind::Http, summary, detail, failed, duration);
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl websocket::Host for Host {
    async fn connect(&mut self, url: String) -> Result<u32, String> {
        let start = Instant::now();
        let ready = self
            .demand(Permission::Websocket)
            .and_then(|_| self.unseal(&url, Vec::new(), None));
        let result = match ready {
            Ok((opened, ..)) => {
                let result = self.network.connect(&opened).await;
                if let (Ok(socket), Ok(url)) = (&result, Url::parse(&opened)) {
                    self.sockets.insert(*socket, url);
                }
                result.map_err(|error| self.seals.hide(error))
            }
            Err(refused) => Err(refused),
        };
        let detail = match &result {
            Ok(socket) => tr!("connexion {socket}", socket),
            Err(error) => error.clone(),
        };
        self.recorder.record(
            Kind::Socket,
            &tr!("ouverture de {url}", url),
            &detail,
            result.is_err(),
            Some(start.elapsed()),
        );
        result
    }

    async fn send(&mut self, socket: u32, message: String) -> Result<(), String> {
        let summary = tr!("envoi sur la connexion {socket}", socket);
        let detail = message.clone();
        let result = self
            .demand(Permission::Websocket)
            .and_then(|_| match self.sockets.get(&socket) {
                Some(url) => self.seals.open(&message, url),
                None => Ok(message),
            })
            .and_then(|message| self.network.send(socket, message));
        let failed = result.is_err();
        self.recorder
            .record(Kind::Socket, &summary, &detail, failed, None);
        result
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl context::Host for Host {
    async fn supports(&mut self, name: String) -> bool {
        name == "vision" && self.sight.load(Ordering::Relaxed)
            || INTERFACES.contains(&name.as_str())
            || widget::KINDS.contains(&name.as_str())
    }

    async fn permission(&mut self, name: String) -> context::Access {
        let permission = Permission::parse(&name);
        let standing = self.rights.as_ref().zip(permission);
        match standing.map(|(rights, permission)| rights.standing(permission)) {
            Some(Standing::Granted(_)) => context::Access::Granted,
            Some(Standing::Undecided) => context::Access::Undecided,
            Some(Standing::Denied) | None => context::Access::Denied,
        }
    }

    async fn serves(&mut self) -> context::Owner {
        let own = self.rights.as_ref();
        if own.is_some_and(|rights| !owner_of(&rights.module).is_empty()) {
            context::Owner::Person
        } else {
            context::Owner::House
        }
    }
}

impl Host {
    /// Travaille dans le dossier du module, hors des fils de tokio.
    async fn ask_folder<T: Send + 'static>(
        &mut self,
        what: String,
        work: impl FnOnce(Folder) -> Result<T, Unkept> + Send + 'static,
    ) -> Result<T, files::Error> {
        let start = Instant::now();
        let allowed = self.demand(Permission::Files);
        let (result, answer) = match (self.folder.clone(), allowed) {
            (Some(folder), Ok(_)) => {
                let done = tokio::task::spawn_blocking(move || work(folder)).await;
                let done = done.unwrap_or_else(|error| Err(Unkept::Other(error.to_string())));
                let answer = match &done {
                    Ok(_) => String::new(),
                    Err(Unkept::Full) => tr!("la place accordée au module est pleine").to_owned(),
                    Err(Unkept::Missing) => tr!("fichier absent").to_owned(),
                    Err(Unkept::Other(reason)) => reason.clone(),
                };
                (done.map_err(Into::into), answer)
            }
            (_, Err(refused)) => (Err(files::Error::Denied), refused),
            (None, _) => (Err(files::Error::Denied), String::new()),
        };
        let duration = Some(start.elapsed());
        self.recorder
            .record(Kind::Database, &what, &answer, result.is_err(), duration);
        result
    }
}

impl From<Unkept> for files::Error {
    fn from(failure: Unkept) -> Self {
        match failure {
            Unkept::Full => Self::Full,
            Unkept::Missing => Self::Missing,
            Unkept::Other(reason) => Self::Failed(reason),
        }
    }
}

impl files::Host for Host {
    async fn list(&mut self) -> Result<Vec<files::Entry>, files::Error> {
        let found = self.ask_folder(tr!("liste des fichiers").to_owned(), |folder| folder.list());
        let entries = found.await?.into_iter();
        Ok(entries
            .map(|(name, size)| files::Entry { name, size })
            .collect())
    }

    async fn write(&mut self, name: String, data: Vec<u8>) -> Result<(), files::Error> {
        let what = tr!(
            "écriture du fichier {name}, {size} octets",
            name,
            size = data.len()
        );
        self.ask_folder(what, move |folder| folder.write(&name, &data))
            .await
    }

    async fn read(&mut self, name: String) -> Result<Vec<u8>, files::Error> {
        let what = tr!("lecture du fichier {name}", name);
        self.ask_folder(what, move |folder| folder.read(&name))
            .await
    }

    async fn delete(&mut self, name: String) -> Result<(), files::Error> {
        let what = tr!("suppression du fichier {name}", name);
        self.ask_folder(what, move |folder| folder.delete(&name))
            .await
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl location::Host for Host {
    async fn current(&mut self) -> Result<location::Place, location::Error> {
        let level = self.demand(Permission::Location);
        let position = self.rights.as_ref().and_then(|rights| {
            let wanted = rights.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            wanted.1.position.clone()
        });
        let result = match (level, position) {
            (Err(_), _) => Err(location::Error::Denied),
            (Ok(_), None) => Err(location::Error::Unknown),
            (Ok(level), Some(position)) => {
                let given = position.at(level);
                Ok(location::Place {
                    level: match level {
                        Level::Approximate => location::Level::Area,
                        Level::City => location::Level::City,
                        Level::Exact => location::Level::Exact,
                    },
                    latitude: given.latitude.into(),
                    longitude: given.longitude.into(),
                    country: given.country,
                    name: given.place,
                    address: given.address,
                })
            }
        };
        // Le journal dit qu'elle est partie, pas où est la maison.
        let answer = match &result {
            Ok(place) => match place.level {
                location::Level::Exact => tr!("position exacte donnée"),
                location::Level::City => tr!("ville donnée"),
                location::Level::Area => tr!("position approximative donnée"),
            },
            Err(location::Error::Denied) => tr!("position refusée"),
            Err(location::Error::Unknown) => tr!("position non indiquée"),
        };
        self.recorder
            .record(Kind::Log, answer, "", result.is_err(), None);
        result
    }
}

impl From<Refusal> for credentials::Error {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Denied => Self::Denied,
            Refusal::Pending => Self::Pending,
            Refusal::Unknown => Self::Unknown,
            Refusal::Expired => Self::Expired,
            Refusal::Failed(reason) => Self::Failed(reason),
        }
    }
}

impl From<Sort> for credentials::Kind {
    fn from(kind: Sort) -> Self {
        match kind {
            Sort::Token => Self::Token,
            Sort::Login => Self::Login,
            Sort::Account => Self::Account,
        }
    }
}

impl Host {
    /// Travaille avec le trousseau, hors des fils de tokio : le coffre est sur le disque.
    async fn ask_keys<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(Keyring) -> Result<T, Refusal> + Send + 'static,
    ) -> Result<T, credentials::Error> {
        let keyring = self.keyring.clone().ok_or(credentials::Error::Denied)?;
        let done = tokio::task::spawn_blocking(move || work(keyring)).await;
        done.unwrap_or_else(|error| Err(Refusal::Failed(error.to_string())))
            .map_err(Into::into)
    }

    /// Jeton d'accès du compte en ligne `id`.
    async fn access(&mut self, id: &str, scopes: &[String]) -> Result<Secret, credentials::Error> {
        let accounts = self.keyring.as_ref().and_then(|ring| ring.accounts.clone());
        let accounts = accounts.ok_or(credentials::Error::Unknown)?;
        self.accounts.insert(id.to_owned());
        accounts
            .token(id, scopes)
            .await
            .map_err(|lapse| match lapse {
                Lapse::Expired => credentials::Error::Expired,
                Lapse::Failed(reason) => credentials::Error::Failed(reason),
            })
    }

    /// Un serveur a répondu « non autorisé » : les jetons déjà placés sont peut-être périmés.
    fn distrust(&self) {
        let accounts = self
            .keyring
            .as_ref()
            .and_then(|ring| ring.accounts.as_ref());
        if let Some(accounts) = accounts {
            self.accounts.iter().for_each(|id| accounts.distrust(id));
        }
    }

    /// Fait une marque avec l'identifiant `id`. Ceux des réglages du module sont à lui ; ceux
    /// du coffre demandent la permission.
    async fn mark(
        &mut self,
        id: String,
        make: impl FnOnce(&mut Seals, &crate::keyring::Found) -> Result<String, Error>,
    ) -> Result<String, credentials::Error> {
        let lent = self.lent.clone();
        let own = self.keyring.iter().flat_map(|ring| &ring.own);
        if !own.chain(&lent).any(|own| own.id == id) {
            self.demand(Permission::Credentials)
                .map_err(|_denied| credentials::Error::Denied)?;
        }
        let shown = id.clone();
        let key = id.clone();
        let mut found = self.ask_keys(move |ring| ring.find(&key, &lent)).await;
        if let Ok(found) = &mut found
            && let Some(scopes) = &found.account
        {
            found.content.secret = self.access(&id, scopes).await?;
        }
        let result = found.and_then(|found| {
            make(&mut self.seals, &found)
                .map_err(|error| credentials::Error::Failed(error.message().to_owned()))
        });
        if let Err(error) = &result {
            let summary = tr!("identifiant {id}", id = shown);
            self.recorder
                .record(Kind::Log, &summary, &format!("{error:?}"), true, None);
        }
        result
    }
}

impl credentials::Host for Host {
    async fn request(&mut self, need: credentials::Need) -> Result<String, credentials::Error> {
        self.demand(Permission::Credentials)
            .map_err(|_denied| credentials::Error::Denied)?;
        let bounded = |texts: &[String]| {
            texts.len() <= MAX_NEED && texts.iter().all(|text| text.len() <= MAX_ID)
        };
        // Une étoile ne dit pas où le secret ira.
        let named = |host: &String| {
            Rule::parse(host).is_some_and(|rule| {
                use albertos_core::reach::Width;
                matches!(rule.width(), Width::Narrow | Width::Device)
            })
        };
        if need.name.is_empty()
            || need.hosts.is_empty()
            || !need.hosts.iter().all(named)
            || !bounded(&[need.name.clone(), need.service.clone()])
            || !bounded(&need.hosts)
            || !bounded(&need.scopes)
        {
            let wrong = tr!("besoin mal décrit : un nom, un service et des adresses précises");
            return Err(credentials::Error::Failed(wrong.to_owned()));
        }
        let why: String = need.why.chars().take(MAX_LOG).collect();
        let need = Need {
            name: need.name,
            kind: match need.kind {
                credentials::Kind::Token => Sort::Token,
                credentials::Kind::Login => Sort::Login,
                credentials::Kind::Account => Sort::Account,
            },
            service: need.service,
            hosts: need.hosts,
            scopes: need.scopes,
        };
        let summary = tr!(
            "demande d’un identifiant : {service}",
            service = need.service
        );
        let gesture = self.asked;
        let result = self
            .ask_keys(move |ring| ring.request(need, why, gesture))
            .await;
        let detail = result
            .as_ref()
            .map_or_else(|error| format!("{error:?}"), Clone::clone);
        self.recorder
            .record(Kind::Log, &summary, &detail, false, None);
        result
    }

    async fn granted(&mut self) -> Vec<credentials::Summary> {
        let found = self.ask_keys(|ring| Ok(ring.granted())).await;
        let found = found.unwrap_or_default().into_iter();
        found
            .map(|known| credentials::Summary {
                id: known.id,
                name: known.name,
                kind: known.kind.into(),
                service: known.service,
                ready: known.ready,
            })
            .collect()
    }

    async fn marker(
        &mut self,
        credential: String,
        part: credentials::Part,
        form: credentials::Form,
    ) -> Result<String, credentials::Error> {
        self.mark(credential, move |seals, found| {
            let (content, reach) = (&found.content, &found.reach);
            let form = match form {
                credentials::Form::Basic => {
                    return seals.basic(&content.username, &content.secret, reach);
                }
                credentials::Form::Plain => Form::Plain,
                credentials::Form::Url => Form::Url,
                credentials::Form::Json => Form::Json,
                credentials::Form::Xml => Form::Xml,
            };
            if part == credentials::Part::Username {
                let name = albertos_core::config::Secret::new(content.username.as_str());
                seals.seal(&name, form, reach)
            } else {
                seals.seal(&content.secret, form, reach)
            }
        })
        .await
    }

    async fn digest(
        &mut self,
        credential: String,
        algorithm: credentials::Algorithm,
        before: Vec<u8>,
        after: Vec<u8>,
        encoding: credentials::Encoding,
    ) -> Result<String, credentials::Error> {
        let algorithm = match algorithm {
            credentials::Algorithm::Sha1 => Algorithm::Sha1,
            credentials::Algorithm::Sha256 => Algorithm::Sha256,
            credentials::Algorithm::HmacSha1 => Algorithm::HmacSha1,
            credentials::Algorithm::HmacSha256 => Algorithm::HmacSha256,
        };
        let encoding = match encoding {
            credentials::Encoding::Hex => Encoding::Hex,
            credentials::Encoding::Base64 => Encoding::Base64,
        };
        self.mark(credential, move |seals, found| {
            let around = (before.as_slice(), after.as_slice());
            let secret = &found.content.secret;
            seals.digest(secret, algorithm, around, encoding, &found.reach)
        })
        .await
    }

    async fn release(&mut self, credential: String) -> Result<(), credentials::Error> {
        self.demand(Permission::Credentials)
            .map_err(|_denied| credentials::Error::Denied)?;
        self.seals.retire();
        self.ask_keys(move |ring| ring.release(&credential)).await
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl tasks::Host for Host {
    async fn start(
        &mut self,
        name: String,
        args: String,
        title: String,
    ) -> Result<u32, tasks::Error> {
        self.demand(Permission::Background)
            .map_err(|_denied| tasks::Error::Denied)?;
        // Une tâche n'en lance pas d'autres : personne ne les verrait venir.
        let tasks = self.tasks.as_ref().ok_or(tasks::Error::Denied)?;
        let started = tasks.start(name, args, &title);
        let summary = tr!("tâche « {title} »", title);
        self.recorder
            .record(Kind::Lifecycle, &summary, "", started.is_err(), None);
        started
    }

    async fn stop(&mut self, task: u32) -> Result<(), tasks::Error> {
        self.tasks.as_ref().ok_or(tasks::Error::Denied)?.stop(task)
    }

    async fn progress(&mut self, part: Option<f32>, message: String) -> bool {
        self.work
            .as_ref()
            .is_none_or(|work| work.progress(part, &message))
    }
}

impl database::Host for Host {
    async fn execute(
        &mut self,
        sql: String,
        params: Vec<database::Value>,
    ) -> Result<database::Answer, database::Error> {
        let shown = sql.clone();
        let work = move |drawer: Drawer| {
            drawer.execute(&sql, params.into_iter().map(Into::into).collect())
        };
        self.ask_database(&shown, work, |answer| {
            tr!(
                "{rows} lignes rendues, {changed} changées",
                rows = answer.rows.len(),
                changed = answer.changed
            )
        })
        .await
        .map(Into::into)
    }

    async fn batch(&mut self, statements: Vec<database::Statement>) -> Result<(), database::Error> {
        let shown = statements
            .iter()
            .map(|statement| statement.sql.as_str())
            .collect::<Vec<_>>()
            .join(";\n");
        let statements = statements
            .into_iter()
            .map(|statement| {
                let params = statement.params.into_iter().map(Into::into).collect();
                (statement.sql, params)
            })
            .collect();
        let work = move |drawer: Drawer| drawer.batch(statements);
        self.ask_database(&shown, work, |()| String::new()).await
    }
}

impl Host {
    /// Travaille dans la base du module, hors des fils de tokio : l'écriture va jusqu'au
    /// disque. Le journal garde l'instruction, jamais ses valeurs : ce peut être un jeton.
    async fn ask_database<T: Send + 'static>(
        &mut self,
        sql: &str,
        work: impl FnOnce(Drawer) -> Result<T, storage::Failure> + Send + 'static,
        show: impl FnOnce(&T) -> String,
    ) -> Result<T, database::Error> {
        let start = Instant::now();
        let allowed = self.demand(Permission::Database);
        let result = match (self.drawer.clone(), allowed) {
            (Some(drawer), Ok(_)) => tokio::task::spawn_blocking(move || work(drawer))
                .await
                .unwrap_or_else(|error| Err(storage::Failure::Sql(error.to_string()))),
            (Some(_), Err(refused)) => Err(storage::Failure::Forbidden(refused)),
            (None, _) => Err(storage::Failure::Forbidden(
                tr!("ce module n’a pas demandé de base de données, ou n’est pas approuvé")
                    .to_owned(),
            )),
        };
        let answer = match &result {
            Ok(value) => show(value),
            Err(failure) => failure.to_string(),
        };
        let shown: String = sql.chars().take(MAX_LOG).collect();
        self.recorder.record(
            Kind::Database,
            tr!("base de données"),
            &format!("→ {shown}\n← {answer}"),
            result.is_err(),
            Some(start.elapsed()),
        );
        result.map_err(Into::into)
    }
}

impl From<database::Value> for rusqlite::types::Value {
    fn from(value: database::Value) -> Self {
        match value {
            database::Value::Null => Self::Null,
            database::Value::Integer(number) => Self::Integer(number),
            database::Value::Real(number) => Self::Real(number),
            database::Value::Text(text) => Self::Text(text),
            database::Value::Blob(bytes) => Self::Blob(bytes),
        }
    }
}

impl From<rusqlite::types::Value> for database::Value {
    fn from(value: rusqlite::types::Value) -> Self {
        use rusqlite::types::Value;
        match value {
            Value::Null => Self::Null,
            Value::Integer(number) => Self::Integer(number),
            Value::Real(number) => Self::Real(number),
            Value::Text(text) => Self::Text(text),
            Value::Blob(bytes) => Self::Blob(bytes),
        }
    }
}

impl From<storage::Answer> for database::Answer {
    fn from(answer: storage::Answer) -> Self {
        let row = |row: Vec<rusqlite::types::Value>| row.into_iter().map(Into::into).collect();
        Self {
            columns: answer.columns,
            rows: answer.rows.into_iter().map(row).collect(),
            changed: answer.changed,
            inserted: answer.inserted,
        }
    }
}

impl From<storage::Failure> for database::Error {
    fn from(failure: storage::Failure) -> Self {
        match failure {
            storage::Failure::Full => Self::Full,
            storage::Failure::TooMuch(reason) => Self::TooMuch(reason),
            storage::Failure::Forbidden(reason) => Self::Forbidden(reason),
            storage::Failure::Sql(reason) => Self::Sql(reason),
        }
    }
}

/// Accès d'un module approuvé aux notifications, dans ses seuls canaux.
#[derive(Clone)]
pub(crate) struct Notifier {
    pub(crate) reminders: Reminders,
    pub(crate) module: String,
    pub(crate) source: String,
    /// Canaux déclarés par le module.
    pub(crate) topics: Vec<Topic>,
    /// Réglages, relus à chaque envoi.
    pub(crate) wanted: Wanted,
}

impl Notifier {
    fn topic(&self, channel: &str) -> Result<&Topic, String> {
        let known = self.topics.iter().find(|topic| topic.name == channel);
        known.ok_or_else(|| tr!("canal non déclaré : {channel}", channel))
    }

    async fn post(&self, notification: notifications::Notification) -> Result<(), String> {
        let notifications::Notification {
            channel,
            id,
            title,
            body,
            image,
            buttons,
        } = notification;
        if image.as_ref().is_some_and(|image| image.len() > MAX_IMAGE) {
            return Err(tr!("image de notification trop lourde : 1 Mo au plus").to_owned());
        }
        if buttons.len() > MAX_BUTTONS {
            return Err(tr!("trop de boutons : {max} au plus", max = MAX_BUTTONS));
        }
        let topic = self.topic(&channel)?;
        let settings = {
            let wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            let module = wanted.0.get(&self.module);
            topic.settings(module.and_then(|module| module.channels.get(&channel)))
        };
        let post = Post {
            owner: owner_of(&self.module).to_owned(),
            module: self.module.clone(),
            source: self.source.clone(),
            topic: topic.label().to_owned(),
            channel,
            id: check_id(id)?,
            title,
            body,
            picture: image.map(|image| Picture(Arc::new(image))),
            buttons: buttons
                .into_iter()
                .map(|button| Button {
                    id: button.id,
                    label: button.label,
                })
                .collect(),
        };
        let reminders = self.reminders.clone();
        // L'écriture va jusqu'au disque : hors des fils de tokio.
        finish(tokio::task::spawn_blocking(move || reminders.post(post, &settings)).await)
    }

    async fn withdraw(&self, channel: String, id: String) -> Result<(), String> {
        self.topic(&channel)?;
        let (reminders, module, id) = (self.reminders.clone(), self.module.clone(), check_id(id)?);
        let work = move || reminders.withdraw(&module, &channel, &id);
        finish(tokio::task::spawn_blocking(work).await)
    }
}

fn check_id(id: String) -> Result<String, String> {
    if id.is_empty() || id.len() > MAX_ID {
        return Err(tr!(
            "identifiant de notification : 1 à {max} octets",
            max = MAX_ID
        ));
    }
    Ok(id)
}

fn finish(done: Result<Result<(), Error>, tokio::task::JoinError>) -> Result<(), String> {
    match done {
        Ok(result) => result.map_err(|error| error.message().to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

/// Ce qu'un module approuvé peut faire de plus.
pub(crate) struct Granted {
    pub(crate) notifier: Notifier,
    pub(crate) drawer: Option<Drawer>,
    pub(crate) stage: Option<Stage>,
    pub(crate) folder: Folder,
    pub(crate) rights: Rights,
    pub(crate) keyring: Keyring,
    pub(crate) tasks: Option<Tasks>,
    pub(crate) work: Option<Arc<Running>>,
    /// Vrai si l'assistant peut regarder une image.
    pub(crate) sight: Arc<AtomicBool>,
}

/// Délais appliqués aux modules.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Durée maximale d'un appel, réseau compris.
    pub call: Duration,
    /// Pause avant de relancer un module en panne : évite une boucle de plantages.
    pub restart: Duration,
    /// Attente la plus longue du réseau avant la première tuile.
    pub network: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // Au-delà, la personne a cessé d'attendre.
            call: Duration::from_secs(30),
            restart: Duration::from_secs(10),
            // Un Wi-Fi lent s'y connecte ; une adresse mal écrite se signale encore vite.
            network: Duration::from_secs(15),
        }
    }
}

/// Moteur WASM partagé par tous les modules.
#[derive(Clone)]
pub(crate) struct Runtime {
    pub(crate) limits: Limits,
    engine: Engine,
    linker: Arc<Linker<Host>>,
}

impl Runtime {
    pub(crate) fn new(limits: Limits) -> Result<Self, Error> {
        let failed = |error: wasmtime::Error| {
            Error::tool(tr!("moteur de modules indisponible")).with_source(error.to_string())
        };
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(failed)?;
        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(failed)?;
        Module::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| host).map_err(failed)?;
        // Un fil à part : il doit battre même si un module occupe tout le reste.
        let weak = engine.weak();
        std::thread::spawn(move || {
            while let Some(engine) = weak.upgrade() {
                engine.increment_epoch();
                drop(engine);
                std::thread::sleep(TICK);
            }
        });
        Ok(Self {
            limits,
            engine,
            linker: Arc::new(linker),
        })
    }

    /// Compile un module, sur un fil réservé aux longs calculs.
    pub(crate) async fn compile(&self, bytes: Vec<u8>) -> Result<Component, Error> {
        let engine = self.engine.clone();
        tokio::task::spawn_blocking(move || Component::from_binary(&engine, &bytes))
            .await
            .map_err(|error| Error::tool(tr!("compilation du module arrêtée")).with_source(error))?
            .map_err(|error| {
                Error::tool(tr!("fichier de module invalide")).with_source(format!("{error:#}"))
            })
    }

    /// Contrat que suit un module, d'après ce qu'il exporte.
    pub(crate) fn contract(&self, component: &Component) -> Result<Contract, Error> {
        let kind = component.component_type();
        Contract::of(kind.exports(&self.engine).map(|(name, _)| name))
    }

    /// Crée une instance neuve, qui ne joint que ce que permet `reach`.
    pub(crate) async fn start(
        &self,
        name: &str,
        component: &Component,
        reach: Reach,
        memory: usize,
        recorder: Recorder,
        access: Option<Granted>,
    ) -> Result<(Instance, mpsc::Receiver<Incoming>), Error> {
        self.contract(component)?.check()?;
        let (network, inbox) = Network::new(reach).map_err(|error| {
            Error::tool(tr!("réseau du module indisponible")).with_source(error)
        })?;
        let mut host = Host {
            name: name.to_owned(),
            recorder: recorder.clone(),
            // Contexte vide : ni fichiers, ni réseau, ni variables d'environnement.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: Budget { left: memory },
            network,
            notifier: None,
            drawer: None,
            stage: None,
            folder: None,
            rights: None,
            keyring: None,
            accounts: BTreeSet::new(),
            lent: Vec::new(),
            seals: Seals::of(name),
            sockets: HashMap::new(),
            asked: false,
            tasks: None,
            work: None,
            sight: Arc::default(),
        };
        if let Some(granted) = access {
            host.notifier = Some(granted.notifier);
            host.drawer = granted.drawer;
            host.stage = granted.stage;
            host.folder = Some(granted.folder);
            host.rights = Some(granted.rights);
            host.keyring = Some(granted.keyring);
            host.tasks = granted.tasks;
            host.work = granted.work;
            host.sight = granted.sight;
        }
        let mut store = Store::new(&self.engine, host);
        store.limiter(|host| &mut host.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_async_yield_and_update(1);
        let start = Module::instantiate_async(&mut store, component, &self.linker);
        let limit = self.limits.call;
        let module = guard(limit, start).await.map_err(|error| {
            // Une fonction de trop vient des options de l'outil qui a produit le composant.
            let detail = std::error::Error::source(&error).map(ToString::to_string);
            match detail {
                Some(detail) if detail.contains("not found in the linker") => {
                    Error::tool(tr!("le module demande une fonction hors de l’API"))
                        .with_source(detail)
                }
                _ => error,
            }
        })?;
        let instance = Instance {
            store,
            module,
            limit,
            recorder,
        };
        Ok((instance, inbox))
    }
}

/// Question posée à une source de médias : ce qu'il faut pour jouer un élément.
const RESOLVE: &str = "@media/resolve";

/// Module en mémoire. Après une erreur [`Failure::Crash`], il faut le recréer.
pub(crate) struct Instance {
    store: Store<Host>,
    module: Module,
    limit: Duration,
    recorder: Recorder,
}

/// Échec d'un appel.
#[derive(Debug)]
pub(crate) enum Failure {
    /// Le module a répondu par une erreur ; il reste utilisable.
    Refused(String),
    /// Le module a planté ou dépassé une limite.
    Crash(Error),
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Refused(message) => Self::tool(message),
            Failure::Crash(error) => error,
        }
    }
}

impl Instance {
    pub(crate) async fn describe(&mut self) -> Result<String, Error> {
        guard(
            self.limit,
            self.module
                .albertos_module_guest()
                .call_describe(&mut self.store),
        )
        .await
    }

    pub(crate) async fn configure(&mut self, config: &str) -> Result<(), Failure> {
        let start = Instant::now();
        let call = self
            .module
            .albertos_module_guest()
            .call_configure(&mut self.store, config);
        let result = flatten(guard(self.limit, call).await);
        self.note(
            Kind::Lifecycle,
            tr!("démarrage"),
            "",
            start,
            &result,
            |()| String::new(),
        );
        result
    }

    /// Fait une tâche, sans autre limite que celle de qui l'attend.
    pub(crate) async fn run(&mut self, name: &str, args: &str) -> Result<String, Failure> {
        let start = Instant::now();
        let call = self
            .module
            .albertos_module_guest()
            .call_run(&mut self.store, name, args);
        let result = flatten(call.await.map_err(crashed));
        let summary = tr!("tâche {name}", name);
        self.note(
            Kind::Lifecycle,
            &summary,
            args,
            start,
            &result,
            String::clone,
        );
        result
    }

    /// Dit au premier exemplaire comment une tâche a fini.
    pub(crate) async fn ended(
        &mut self,
        task: u32,
        outcome: Outcome,
        answer: &str,
    ) -> Result<bool, Failure> {
        let start = Instant::now();
        let outcome = match outcome {
            Outcome::Done => tasks::Outcome::Done,
            Outcome::Failed => tasks::Outcome::Failed,
            Outcome::Stopped => tasks::Outcome::Stopped,
            Outcome::Interrupted => tasks::Outcome::Interrupted,
        };
        let call = self.module.albertos_module_guest().call_on_task(
            &mut self.store,
            task,
            outcome,
            answer,
        );
        let result = guard(self.limit, call).await.map_err(Failure::Crash);
        let summary = tr!("fin de la tâche {task}", task);
        self.note(Kind::Lifecycle, &summary, "", start, &result, |_| {
            String::new()
        });
        result
    }

    /// Appelle un outil. `asked` dit que la personne attend la réponse ; `lent` ne sert
    /// que le temps de l'appel.
    pub(crate) async fn call(
        &mut self,
        tool: &str,
        args: &str,
        asked: bool,
        lent: Loan,
    ) -> Result<Reply, Failure> {
        let start = Instant::now();
        let usual = self.recorder.clone();
        let secrets = lent.keys.iter().map(|own| own.secret.reveal().to_owned());
        self.recorder = usual.hiding(secrets);
        self.store.data_mut().recorder = self.recorder.clone();
        self.store.data_mut().asked = asked;
        self.store.data_mut().network.lend(lent.reach);
        self.store.data_mut().lent = lent.keys;
        let call = self
            .module
            .albertos_module_guest()
            .call_call(&mut self.store, tool, args);
        let result = flatten(guard(self.limit, call).await);
        self.store.data_mut().asked = false;
        self.store.data_mut().network.lend(Reach::default());
        self.store.data_mut().lent = Vec::new();
        let summary = tr!("outil {tool}", tool);
        self.note(Kind::Tool, &summary, args, start, &result, |reply| {
            format!("{}\n{}", reply.summary, reply.widgets)
        });
        self.store.data_mut().recorder = usual.clone();
        self.recorder = usual;
        if tool == RESOLVE {
            return result.and_then(|reply| self.unseal_media(reply));
        }
        result
    }

    /// Met les secrets dans ce qu'une source donne à jouer : cette réponse va au lecteur de
    /// l'appareil, jamais au modèle ni au journal.
    fn unseal_media(&self, reply: Reply) -> Result<Reply, Failure> {
        fn open(host: &Host, value: &mut Value) -> Result<(), String> {
            let url = value["url"].as_str().unwrap_or_default().to_owned();
            let headers: Headers =
                serde_json::from_value(value["headers"].clone()).unwrap_or_default();
            // Un module ne dit pas lui-même qu'une adresse porte un secret.
            let sealed = is_sealed(&url, &headers);
            if let Some(fields) = value.as_object_mut() {
                fields.insert("sealed".to_owned(), json!(sealed));
            }
            if sealed {
                let (url, headers, _) = host.unseal(&url, headers, None)?;
                value["url"] = json!(url);
                value["headers"] = json!(headers);
            }
            Ok(())
        }
        // Illisible, l'appelant le dira.
        let Ok(mut answer) = serde_json::from_str::<Value>(&reply.summary) else {
            return Ok(reply);
        };
        let host = self.store.data();
        let mut done = Ok(());
        for track in queue_of(&mut answer) {
            done = done.and_then(|()| open(host, track));
        }
        done.and_then(|()| open(host, &mut answer))
            .map_err(Failure::Refused)?;
        Ok(Reply {
            summary: answer.to_string(),
            ..reply
        })
    }

    /// Dit au module ce que la personne a répondu à une permission ; vrai si la tuile doit
    /// changer.
    pub(crate) async fn permitted(&mut self, name: &str, granted: bool) -> Result<bool, Failure> {
        let start = Instant::now();
        let call =
            self.module
                .albertos_module_guest()
                .call_on_permission(&mut self.store, name, granted);
        let result = guard(self.limit, call).await.map_err(Failure::Crash);
        let summary = if granted {
            tr!("permission {name} accordée", name)
        } else {
            tr!("permission {name} refusée", name)
        };
        self.note(Kind::Lifecycle, &summary, "", start, &result, |_| {
            String::new()
        });
        result
    }

    /// Dit au module quel identifiant répond à un besoin, ou qu'il n'y en a plus.
    pub(crate) async fn supplied(
        &mut self,
        need: &str,
        credential: Option<String>,
    ) -> Result<bool, Failure> {
        let start = Instant::now();
        // Celui d'avant a pu être retiré ou remplacé : ses marques ne valent plus rien.
        self.store.data_mut().seals.retire();
        let call = self.module.albertos_module_guest().call_on_credential(
            &mut self.store,
            need,
            credential.as_ref(),
        );
        let result = guard(self.limit, call).await.map_err(Failure::Crash);
        let summary = tr!("identifiant pour « {need} »", need);
        let detail = credential.as_deref().unwrap_or_else(|| tr!("aucun"));
        self.note(Kind::Lifecycle, &summary, detail, start, &result, |_| {
            String::new()
        });
        result
    }

    pub(crate) async fn refresh(&mut self) -> Result<String, Failure> {
        let start = Instant::now();
        let call = self
            .module
            .albertos_module_guest()
            .call_refresh(&mut self.store);
        let result = flatten(guard(self.limit, call).await);
        self.note(Kind::Tile, "tuile", "", start, &result, Clone::clone);
        result
    }

    pub(crate) async fn action(&mut self, id: &str) -> Result<(), Failure> {
        let start = Instant::now();
        self.store.data_mut().asked = true;
        let call = self
            .module
            .albertos_module_guest()
            .call_on_action(&mut self.store, id);
        let result = flatten(guard(self.limit, call).await);
        self.store.data_mut().asked = false;
        let summary = tr!("bouton {id}", id);
        self.note(Kind::Action, &summary, "", start, &result, |()| {
            String::new()
        });
        result
    }

    /// Transmet un événement réseau ; vrai si la tuile doit changer.
    pub(crate) async fn receive(&mut self, event: Incoming) -> Result<bool, Failure> {
        let start = Instant::now();
        let event = match event {
            Incoming::Response(request, answer, _place) => {
                let answer = self.store.data().hide(answer);
                return self.respond(start, request, answer).await;
            }
            Incoming::Message(socket, text, room) => {
                Incoming::Message(socket, self.store.data().seals.hide(text), room)
            }
            event @ Incoming::Closed(_) => event,
        };
        let (summary, sent, result) = match &event {
            Incoming::Response(..) => return Ok(false),
            Incoming::Message(socket, text, _room) => {
                let call = self.module.albertos_module_guest().call_on_message(
                    &mut self.store,
                    *socket,
                    text,
                );
                let result = guard(self.limit, call).await.map_err(Failure::Crash);
                (
                    tr!("reçu sur la connexion {socket}", socket),
                    text.as_str(),
                    result,
                )
            }
            Incoming::Closed(socket) => {
                self.store.data_mut().network.forget(*socket);
                self.store.data_mut().sockets.remove(socket);
                let call = self
                    .module
                    .albertos_module_guest()
                    .call_on_close(&mut self.store, *socket);
                let result = guard(self.limit, call).await.map_err(Failure::Crash);
                (
                    tr!("connexion {socket} fermée", socket),
                    "",
                    result.map(|()| true),
                )
            }
        };
        self.note(Kind::Socket, &summary, sent, start, &result, |_| {
            String::new()
        });
        result
    }

    /// Transmet la réponse à une demande faite sans attendre.
    async fn respond(
        &mut self,
        start: Instant,
        request: u32,
        answer: Result<Fetched, String>,
    ) -> Result<bool, Failure> {
        let sent = match &answer {
            Ok(answer) => format!("HTTP {}, {} o", answer.status, answer.body.len()),
            Err(error) => error.clone(),
        };
        let answer = answer.map(Into::into);
        let call = self.module.albertos_module_guest().call_on_response(
            &mut self.store,
            request,
            answer.as_ref().map_err(String::as_str),
        );
        let result = guard(self.limit, call).await.map_err(Failure::Crash);
        let summary = tr!("réponse à la demande {request}", request);
        self.note(Kind::Http, &summary, &sent, start, &result, |_| {
            String::new()
        });
        result
    }

    /// Journalise un appel au module, avec ce qui est entré et sorti.
    fn note<T>(
        &self,
        kind: Kind,
        summary: &str,
        sent: &str,
        start: Instant,
        result: &Result<T, Failure>,
        show: impl FnOnce(&T) -> String,
    ) {
        let answer = match result {
            Ok(value) => show(value),
            Err(Failure::Refused(message)) => message.clone(),
            Err(Failure::Crash(error)) => error.to_string(),
        };
        let detail = match (sent.is_empty(), answer.is_empty()) {
            (false, false) => format!("→ {sent}\n← {answer}"),
            (false, true) => sent.to_owned(),
            (true, _) => answer,
        };
        let duration = Some(start.elapsed());
        self.recorder
            .record(kind, summary, &detail, result.is_err(), duration);
    }
}

async fn guard<T>(
    limit: Duration,
    call: impl Future<Output = wasmtime::Result<T>>,
) -> Result<T, Error> {
    timeout(limit, call)
        .await
        .map_err(|_elapsed| Error::tool(tr!("le module met trop de temps à répondre")))?
        .map_err(crashed)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "donnée telle quelle à map_err"
)]
fn crashed(error: wasmtime::Error) -> Error {
    Error::tool(tr!("le module a planté")).with_source(format!("{error:#}"))
}

fn flatten<T>(result: Result<Result<T, String>, Error>) -> Result<T, Failure> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => Err(Failure::Refused(message)),
        Err(error) => Err(Failure::Crash(error)),
    }
}

/// Médias d'une file. `get_mut` et non `answer["queue"]`, qui écrirait `null` dans la réponse
/// d'un module sans file : elle ne se lirait plus.
fn queue_of(answer: &mut Value) -> impl Iterator<Item = &mut Value> {
    let queue = answer.get_mut("queue").and_then(Value::as_array_mut);
    queue.into_iter().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_seul_media_n_a_pas_de_file() {
        let mut one = serde_json::json!({ "url": "https://a.ca/x" });
        assert_eq!(queue_of(&mut one).count(), 0);
        assert_eq!(one, serde_json::json!({ "url": "https://a.ca/x" }));
        let mut many = serde_json::json!({ "queue": [{ "url": "a" }, { "url": "b" }] });
        assert_eq!(queue_of(&mut many).count(), 2);
    }
}
