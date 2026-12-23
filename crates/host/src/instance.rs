use std::sync::Arc;
use std::time::Duration;

use albertos_core::Error;
use tokio::sync::mpsc;
use tokio::time::timeout;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::bindings::{Module, ModuleImports};
use crate::manifest::Manifest;
use crate::network::{Incoming, Network};

pub(crate) use crate::bindings::Reply;

/// Mémoire d'un module : large pour du JSON, sans danger pour un Pi de 1 Go.
const MAX_MEMORY: usize = 64 * 1024 * 1024;
/// Période à laquelle un module en plein calcul rend la main.
const TICK: Duration = Duration::from_millis(20);
/// Longueur d'une ligne de journal venue d'un module.
const MAX_LOG: usize = 1_000;

struct Host {
    name: String,
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
    network: Network,
}

impl WasiView for Host {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "le contrat rend toutes les fonctions asynchrones"
)]
impl ModuleImports for Host {
    async fn log(&mut self, message: String) {
        let message: String = message.chars().take(MAX_LOG).collect();
        tracing::info!(module = %self.name, message, "module");
    }

    async fn http_request(
        &mut self,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<String>,
    ) -> Result<String, String> {
        self.network.request(&method, &url, headers, body).await
    }

    async fn ws_connect(&mut self, url: String) -> Result<u32, String> {
        self.network.connect(&url).await
    }

    async fn ws_send(&mut self, socket: u32, message: String) -> Result<(), String> {
        self.network.send(socket, message)
    }
}

/// Délais appliqués aux modules.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Durée maximale d'un appel, réseau compris.
    pub call: Duration,
    /// Pause avant de relancer un module en panne : évite une boucle de plantages.
    pub restart: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // Au-delà, la personne a cessé d'attendre.
            call: Duration::from_secs(30),
            restart: Duration::from_secs(10),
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
            Error::tool("moteur de modules indisponible").with_source(error.to_string())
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
            .map_err(|error| Error::tool("compilation du module arrêtée").with_source(error))?
            .map_err(|error| {
                Error::tool("fichier de module invalide").with_source(format!("{error:#}"))
            })
    }

    /// Crée une instance neuve, qui ne joint que `hosts`.
    pub(crate) async fn start(
        &self,
        name: &str,
        component: &Component,
        hosts: Vec<String>,
    ) -> Result<(Instance, mpsc::Receiver<Incoming>), Error> {
        let (network, inbox) = Network::new(hosts)
            .map_err(|error| Error::tool("réseau du module indisponible").with_source(error))?;
        let host = Host {
            name: name.to_owned(),
            // Contexte vide : ni fichiers, ni réseau, ni variables d'environnement.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new().memory_size(MAX_MEMORY).build(),
            network,
        };
        let mut store = Store::new(&self.engine, host);
        store.limiter(|host| &mut host.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_async_yield_and_update(1);
        let start = Module::instantiate_async(&mut store, component, &self.linker);
        let limit = self.limits.call;
        let module = guard(limit, start).await?;
        let instance = Instance {
            store,
            module,
            limit,
        };
        Ok((instance, inbox))
    }
}

/// Module en mémoire. Après une erreur [`Failure::Crash`], il faut le recréer.
pub(crate) struct Instance {
    store: Store<Host>,
    module: Module,
    limit: Duration,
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
    pub(crate) async fn describe(&mut self) -> Result<Manifest, Failure> {
        let json = guard(self.limit, self.module.call_describe(&mut self.store))
            .await
            .map_err(Failure::Crash)?;
        Manifest::parse(&json).map_err(Failure::Crash)
    }

    pub(crate) async fn init(&mut self, config: &str) -> Result<(), Failure> {
        flatten(guard(self.limit, self.module.call_init(&mut self.store, config)).await)
    }

    pub(crate) async fn call(&mut self, tool: &str, args: &str) -> Result<Reply, Failure> {
        flatten(
            guard(
                self.limit,
                self.module.call_call(&mut self.store, tool, args),
            )
            .await,
        )
    }

    pub(crate) async fn refresh(&mut self) -> Result<String, Failure> {
        flatten(guard(self.limit, self.module.call_refresh(&mut self.store)).await)
    }

    pub(crate) async fn action(&mut self, id: &str) -> Result<(), Failure> {
        flatten(guard(self.limit, self.module.call_on_action(&mut self.store, id)).await)
    }

    /// Transmet un événement réseau ; vrai si la tuile doit changer.
    pub(crate) async fn receive(&mut self, event: Incoming) -> Result<bool, Failure> {
        match event {
            Incoming::Message(socket, text) => {
                let call = self.module.call_on_message(&mut self.store, socket, &text);
                guard(self.limit, call).await.map_err(Failure::Crash)
            }
            Incoming::Closed(socket) => {
                self.store.data_mut().network.forget(socket);
                guard(
                    self.limit,
                    self.module.call_on_close(&mut self.store, socket),
                )
                .await
                .map_err(Failure::Crash)?;
                Ok(true)
            }
        }
    }
}

async fn guard<T>(
    limit: Duration,
    call: impl Future<Output = wasmtime::Result<T>>,
) -> Result<T, Error> {
    timeout(limit, call)
        .await
        .map_err(|_elapsed| Error::tool("le module met trop de temps à répondre"))?
        .map_err(|error| Error::tool("le module a planté").with_source(format!("{error:#}")))
}

fn flatten<T>(result: Result<Result<T, String>, Error>) -> Result<T, Failure> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => Err(Failure::Refused(message)),
        Err(error) => Err(Failure::Crash(error)),
    }
}
