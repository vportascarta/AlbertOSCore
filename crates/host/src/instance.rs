use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use albertos_core::journal::{Kind, Recorder};
use albertos_core::reminder::{Post, Reminders};
use albertos_core::{Error, widget};
use albertos_i18n::tr;
use tokio::sync::mpsc;
use tokio::time::timeout;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, ResourceLimiter, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::bindings::Module;
use crate::bindings::albertos::module::{context, database, http, log, notifications, websocket};
use crate::contract::Contract;
use crate::manifest::Topic;
use crate::modules::Wanted;
use crate::network::{Incoming, Network};
use crate::storage::{self, Drawer};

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
/// Interfaces offertes aux modules, pour `context.supports`.
const INTERFACES: [&str; 6] = [
    "log",
    "http",
    "websocket",
    "notifications",
    "database",
    "context",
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
        let summary = tr!("notification {channel}/{id}", channel, id);
        let detail = format!("{title}\n{body}");
        let result = match &self.notifier {
            Some(notifier) => notifier.post(channel, id, title, body).await,
            None => Err(tr!("module non approuvé").to_owned()),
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
        let result = self.network.request(&method, &url, headers, body).await;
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
        let result = self.network.fetch(&method, &url, headers, body).await;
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
        result.map(|answer| http::Response {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        })
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl websocket::Host for Host {
    async fn connect(&mut self, url: String) -> Result<u32, String> {
        let start = Instant::now();
        let result = self.network.connect(&url).await;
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
        let result = self.network.send(socket, message);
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
        INTERFACES.contains(&name.as_str()) || widget::KINDS.contains(&name.as_str())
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
        let result = match self.drawer.clone() {
            Some(drawer) => tokio::task::spawn_blocking(move || work(drawer))
                .await
                .unwrap_or_else(|error| Err(storage::Failure::Sql(error.to_string()))),
            None => Err(storage::Failure::Forbidden(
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

    async fn post(
        &self,
        channel: String,
        id: String,
        title: String,
        body: String,
    ) -> Result<(), String> {
        let topic = self.topic(&channel)?;
        let settings = {
            let wanted = self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
            let module = wanted.0.get(&self.module);
            topic.settings(module.and_then(|module| module.channels.get(&channel)))
        };
        let post = Post {
            module: self.module.clone(),
            source: self.source.clone(),
            topic: topic.label().to_owned(),
            channel,
            id: check_id(id)?,
            title,
            body,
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

    /// Crée une instance neuve, qui ne joint que `hosts`.
    pub(crate) async fn start(
        &self,
        name: &str,
        component: &Component,
        hosts: Vec<String>,
        memory: usize,
        recorder: Recorder,
        access: Option<(Notifier, Option<Drawer>)>,
    ) -> Result<(Instance, mpsc::Receiver<Incoming>), Error> {
        self.contract(component)?.check()?;
        let (notifier, drawer) =
            access.map_or((None, None), |(notifier, drawer)| (Some(notifier), drawer));
        let (network, inbox) = Network::new(hosts).map_err(|error| {
            Error::tool(tr!("réseau du module indisponible")).with_source(error)
        })?;
        let host = Host {
            name: name.to_owned(),
            recorder: recorder.clone(),
            // Contexte vide : ni fichiers, ni réseau, ni variables d'environnement.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: Budget { left: memory },
            network,
            notifier,
            drawer,
        };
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

    pub(crate) async fn call(&mut self, tool: &str, args: &str) -> Result<Reply, Failure> {
        let start = Instant::now();
        let call = self
            .module
            .albertos_module_guest()
            .call_call(&mut self.store, tool, args);
        let result = flatten(guard(self.limit, call).await);
        let summary = tr!("outil {tool}", tool);
        self.note(Kind::Tool, &summary, args, start, &result, |reply| {
            format!("{}\n{}", reply.summary, reply.widgets)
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
        let call = self
            .module
            .albertos_module_guest()
            .call_on_action(&mut self.store, id);
        let result = flatten(guard(self.limit, call).await);
        let summary = tr!("bouton {id}", id);
        self.note(Kind::Action, &summary, "", start, &result, |()| {
            String::new()
        });
        result
    }

    /// Transmet un événement réseau ; vrai si la tuile doit changer.
    pub(crate) async fn receive(&mut self, event: Incoming) -> Result<bool, Failure> {
        let start = Instant::now();
        let (summary, sent, result) = match &event {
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
        .map_err(|error| Error::tool(tr!("le module a planté")).with_source(format!("{error:#}")))
}

fn flatten<T>(result: Result<Result<T, String>, Error>) -> Result<T, Failure> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => Err(Failure::Refused(message)),
        Err(error) => Err(Failure::Crash(error)),
    }
}
