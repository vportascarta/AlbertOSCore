use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use albertos_core::config::{Config, Module as Settings, ToolMode};
use albertos_core::journal::{Journal, Kind};
use albertos_core::provider::ToolSpec;
use albertos_core::reminder::Reminders;
use albertos_core::tool::{ToolOutput, ToolProvider};
use albertos_core::widget::{Action, Tone, Widget};
use albertos_core::{Error, Event};
use albertos_i18n::tr;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, mpsc, oneshot};
use url::Url;
use wasmtime::component::Component;

use crate::instance::{Limits, MAX_UNKNOWN, Notifier, Runtime};
use crate::manifest::{Manifest, SettingKind, is_identifier, is_module_id};
use crate::worker::{Handle, Program, Request, spawn};

/// Période de surveillance du dossier : un module déposé apparaît aussitôt, ou presque.
const POLL: Duration = Duration::from_secs(2);
/// Sépare le module de l'outil dans le nom vu par le modèle.
const SEPARATOR: &str = "__";
/// Auteur des modules livrés avant que chacun déclare son identifiant.
const FIRST_VENDOR: &str = "albertos";
fn bad_name() -> &'static str {
    tr!("nom de module invalide : lettres, chiffres, « - » et « _ », 30 au plus")
}
/// Taille maximale d'un fichier `.wasm`.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Validité d'un accord : un bouton oublié à l'écran ne doit plus rien lancer.
const CONSENT: Duration = Duration::from_mins(2);
/// Accords en attente ; au-delà, le plus ancien est abandonné.
const MAX_ASKED: usize = 8;
/// Boutons d'accord de l'hôte ; un module ne peut pas deviner la suite.
const GRANT: &str = "host-grant:";
const DENY: &str = "cancel-host:";

/// Situation d'un module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Fichier trouvé, en cours de lecture.
    Loading,
    /// Trouvé, mais pas encore approuvé.
    Waiting,
    /// En marche.
    Running,
    /// Le fichier ou les réglages actuels ne marchent pas.
    Failed,
}

/// Module trouvé dans le dossier.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    /// Nom du fichier sans extension, qui désigne aussi ses réglages.
    pub id: String,
    /// Situation actuelle.
    pub state: State,
    /// Raison du dernier échec. Une version précédente peut tourner malgré tout.
    pub error: Option<String>,
    /// Description, si le fichier est lisible.
    pub manifest: Option<Manifest>,
    /// Empreinte du fichier, à approuver.
    pub digest: String,
}

/// Module qu'on vient d'installer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    /// Même identifiant que [`Status::id`].
    pub id: String,
    /// Vrai s'il remplace une version déjà là, dont il garde les réglages.
    pub updated: bool,
}

/// Appel qui attend un toucher à l'écran.
struct Asked {
    token: String,
    source: String,
    name: String,
    arguments: Value,
    since: Instant,
}

/// Fichier compilé et ce qu'il dit de lui-même.
#[derive(Clone)]
struct Loaded {
    component: Component,
    /// Description du module dans toutes ses langues.
    described: String,
    /// La même, dans la langue de l'appareil.
    manifest: Manifest,
    digest: String,
}

/// Version d'un fichier, pour repérer un remplacement.
type Stamp = (SystemTime, u64);

#[derive(Default)]
struct Slot {
    stamp: Option<Stamp>,
    settings: Option<(Settings, String)>,
    loaded: Option<Loaded>,
    handle: Option<Handle>,
    error: Option<String>,
}

/// Réglages voulus pour chaque module, et langue.
pub(crate) type Wanted = Arc<Mutex<(BTreeMap<String, Settings>, String)>>;

struct Inner {
    folder: PathBuf,
    runtime: Runtime,
    events: mpsc::UnboundedSender<Event>,
    journal: Journal,
    slots: Mutex<BTreeMap<String, Slot>>,
    wanted: Wanted,
    changed: Notify,
    asked: Mutex<Vec<Asked>>,
    reminders: Reminders,
}

/// Ensemble des modules installés.
///
/// Les clones désignent les mêmes modules.
#[derive(Clone)]
pub struct Modules {
    inner: Arc<Inner>,
}

impl fmt::Debug for Modules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Modules")
            .field("folder", &self.inner.folder)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Modules {
    /// Prépare les modules de `folder` ; [`Modules::watch`] les lance.
    ///
    /// # Errors
    ///
    /// Échoue si le moteur WASM ne peut pas démarrer sur cette machine.
    pub fn new(
        folder: impl Into<PathBuf>,
        config: &Config,
        limits: Limits,
        events: mpsc::UnboundedSender<Event>,
        journal: &Journal,
        reminders: Reminders,
    ) -> Result<Self, Error> {
        Ok(Self {
            inner: Arc::new(Inner {
                folder: folder.into(),
                runtime: Runtime::new(limits)?,
                events,
                journal: journal.clone(),
                slots: Mutex::default(),
                wanted: Arc::new(Mutex::new((
                    config.modules.clone(),
                    config.language.clone(),
                ))),
                changed: Notify::new(),
                asked: Mutex::default(),
                reminders,
            }),
        })
    }

    /// Surveille le dossier et la configuration, sans fin.
    pub async fn watch(&self) {
        loop {
            self.scan().await;
            tokio::select! {
                () = tokio::time::sleep(POLL) => {}
                () = self.inner.changed.notified() => {}
            }
        }
    }

    /// Applique de nouveaux réglages ; seuls les modules touchés redémarrent.
    pub fn set_config(&self, config: &Config) {
        *lock(&self.inner.wanted) = (config.modules.clone(), config.language.clone());
        self.inner.changed.notify_one();
    }

    /// Décrit chaque module trouvé.
    #[must_use]
    pub fn status(&self) -> Vec<Status> {
        lock(&self.inner.slots)
            .iter()
            .map(|(id, slot)| Status {
                id: id.clone(),
                state: if slot.error.is_some() {
                    State::Failed
                } else if slot.handle.is_some() {
                    State::Running
                } else if slot.loaded.is_some() {
                    State::Waiting
                } else {
                    State::Loading
                },
                error: slot.error.clone(),
                manifest: slot.loaded.as_ref().map(|loaded| loaded.manifest.clone()),
                digest: slot
                    .loaded
                    .as_ref()
                    .map_or_else(String::new, |loaded| loaded.digest.clone()),
            })
            .collect()
    }

    /// Transmet un bouton touché au module `source`, donné par son identifiant ou, dans
    /// une conversation, par son nom affiché.
    pub fn action(&self, source: &str, id: &str) {
        if let Some(token) = id.strip_prefix(GRANT) {
            return self.grant(source, token);
        }
        if let Some(token) = id.strip_prefix(DENY) {
            lock(&self.inner.asked).retain(|asked| asked.token != token);
            return;
        }
        let slots = lock(&self.inner.slots);
        let handle = slots
            .get(source)
            .and_then(|slot| slot.handle.as_ref())
            .or_else(|| {
                let mut running = slots.values().filter_map(|slot| slot.handle.as_ref());
                running.find(|handle| handle.name == source)
            });
        let sent = handle.is_some_and(|handle| {
            handle
                .requests
                .try_send(Request::Action(id.to_owned()))
                .is_ok()
        });
        if !sent {
            let message = tr!("{source} : le module ne répond pas", source);
            // L'interface a pu se fermer entre-temps.
            drop(self.inner.events.send(Event::Failure(message)));
        }
    }

    /// Écrit un module dans le dossier surveillé, sans l'approuver.
    ///
    /// Son identifiant dit lequel il met à jour ; `name`, le nom du fichier, ne sert que
    /// s'il n'en déclare pas.
    ///
    /// # Errors
    ///
    /// Échoue si le module ne se décrit pas, si son nom est invalide ou si l'écriture
    /// échoue. Rien n'est alors changé.
    pub async fn install(&self, name: &str, content: &[u8]) -> Result<Installed, Error> {
        self.put(name, content, None).await
    }

    /// Même chose pour un module qui doit porter l'identifiant `id`, comme l'annonce le
    /// magasin.
    ///
    /// # Errors
    ///
    /// Échoue aussi si le fichier contient un autre module.
    pub async fn install_expected(&self, id: &str, content: &[u8]) -> Result<Installed, Error> {
        self.put(id, content, Some(id)).await
    }

    async fn put(
        &self,
        name: &str,
        content: &[u8],
        expected: Option<&str>,
    ) -> Result<Installed, Error> {
        if !content.starts_with(b"\0asm") {
            return Err(Error::tool(tr!(
                "ce fichier n'est pas un module WebAssembly"
            )));
        }
        let language = lock(&self.inner.wanted).1.clone();
        let read = self.read(name, content.to_vec(), &language).await?;
        if let Some(expected) = expected
            && read.manifest.id != expected
        {
            return Err(Error::tool(tr!(
                "ce fichier contient un autre module que {expected}",
                expected
            )));
        }
        let id = {
            let slots = lock(&self.inner.slots);
            let known = slots.iter().map(|(id, slot)| {
                let declared = slot.loaded.as_ref().map(|loaded| &loaded.manifest.id);
                (id.as_str(), declared.map_or("", String::as_str))
            });
            destination(known, name, &read.manifest.id)
        };
        if !is_identifier(&id) && !is_module_id(&id) {
            return Err(Error::tool(bad_name()));
        }
        let updated = lock(&self.inner.slots).contains_key(&id);
        let folder = &self.inner.folder;
        // Écrit à côté puis renomme : la surveillance ne voit jamais un fichier partiel.
        let temporary = folder.join(format!("{id}.tmp"));
        let write = async {
            tokio::fs::create_dir_all(folder).await?;
            tokio::fs::write(&temporary, content).await?;
            tokio::fs::rename(&temporary, self.file(&id)).await
        };
        write
            .await
            .map_err(|error| Error::tool(tr!("module non enregistré")).with_source(error))?;
        self.inner.changed.notify_one();
        Ok(Installed { id, updated })
    }

    /// Arrête le module `id` et efface son fichier ; ses réglages sont à l'appelant.
    ///
    /// # Errors
    ///
    /// Échoue si ce module n'est pas installé ou si son fichier ne s'efface pas.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        // Seul un fichier trouvé dans le dossier peut être effacé, jamais un chemin.
        if !lock(&self.inner.slots).contains_key(id) {
            return Err(Error::tool(tr!("ce module n'est plus installé")));
        }
        match std::fs::remove_file(self.file(id)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::tool(tr!("module non retiré")).with_source(error));
            }
            _ => {}
        }
        let slot = lock(&self.inner.slots).remove(id);
        self.clear(id, slot.and_then(|slot| slot.handle));
        self.inner.changed.notify_one();
        Ok(())
    }

    /// Fichier du module `id`, dont le point n'est pas une extension.
    fn file(&self, id: &str) -> PathBuf {
        self.inner.folder.join(format!("{id}.wasm"))
    }

    async fn scan(&self) {
        let files = match find(&self.inner.folder).await {
            Ok(files) => files,
            Err(error) => {
                tracing::warn!(%error, "{}", tr!("dossier des modules illisible"));
                return;
            }
        };
        let removed: Vec<(String, Slot)> = {
            let mut slots = lock(&self.inner.slots);
            let gone: Vec<String> = slots
                .keys()
                .filter(|id| !files.contains_key(*id))
                .cloned()
                .collect();
            gone.into_iter()
                .filter_map(|id| slots.remove(&id).map(|slot| (id, slot)))
                .collect()
        };
        for (id, slot) in removed {
            self.clear(&id, slot.handle);
        }
        let (wanted, language) = lock(&self.inner.wanted).clone();
        for (id, stamp) in files {
            let settings = (
                // Un canal se règle en marche : inutile de relancer le module.
                Settings {
                    channels: BTreeMap::new(),
                    ..wanted.get(&id).cloned().unwrap_or_default()
                },
                language.clone(),
            );
            self.update(&id, stamp, settings).await;
        }
    }

    /// Met un module à jour si son fichier ou ses réglages ont changé.
    async fn update(&self, id: &str, stamp: Stamp, settings: (Settings, String)) {
        let (new_file, known) = {
            let mut slots = lock(&self.inner.slots);
            let slot = slots.entry(id.to_owned()).or_default();
            let new_file = slot.stamp != Some(stamp);
            if !new_file && slot.settings.as_ref() == Some(&settings) {
                return;
            }
            // Noté d'emblée : une version fautive n'est pas réessayée en boucle.
            slot.stamp = Some(stamp);
            slot.settings = Some(settings.clone());
            (new_file, slot.loaded.clone())
        };
        let loaded = match known {
            // La langue a pu changer : elle fait partie des réglages.
            Some(known) if !new_file => Manifest::parse(&known.described, &settings.1)
                .map(|manifest| Loaded { manifest, ..known }),
            _ => self.load(id, &settings.1).await,
        };
        let result = match loaded {
            Ok(loaded) => {
                let started = self.launch(id, &loaded, &settings).await;
                started.map(|handle| (loaded, handle))
            }
            Err(error) => Err(error),
        };
        let replaced = {
            let mut slots = lock(&self.inner.slots);
            let Some(slot) = slots.get_mut(id) else {
                return;
            };
            match result {
                Ok((loaded, handle)) => {
                    slot.loaded = Some(loaded);
                    slot.error = None;
                    std::mem::replace(&mut slot.handle, handle)
                }
                Err(error) => {
                    tracing::warn!(module = id, %error, "{}", tr!("module refusé"));
                    // Les réglages refusés peuvent être cités : masquer leurs valeurs.
                    let values = settings.0.settings.values();
                    let secrets = values.map(|value| value.reveal().to_owned());
                    self.inner.journal.recorder(id, secrets).record(
                        Kind::Lifecycle,
                        tr!("module refusé"),
                        &error.to_string(),
                        true,
                        None,
                    );
                    slot.error = Some(error.message().to_owned());
                    // L'ancienne version continue, sauf si on vient de la désactiver.
                    if settings.0.enabled {
                        return;
                    }
                    slot.handle.take()
                }
            }
        };
        let still_there = lock(&self.inner.slots)
            .get(id)
            .is_some_and(|slot| slot.handle.is_some());
        if !still_there {
            self.clear(id, replaced);
        }
    }

    async fn load(&self, id: &str, language: &str) -> Result<Loaded, Error> {
        if !is_identifier(id) && !is_module_id(id) {
            return Err(Error::tool(bad_name()));
        }
        // Le modèle ne saurait pas lequel des deux il appelle.
        let clash = lock(&self.inner.slots).iter().any(|(other, slot)| {
            other != id && slot.loaded.is_some() && prefix(other) == prefix(id)
        });
        if clash {
            return Err(Error::tool(tr!(
                "un autre module installé porte presque le même nom : retire-le d'abord"
            )));
        }
        let bytes = tokio::fs::read(self.file(id))
            .await
            .map_err(|error| Error::tool(tr!("fichier de module illisible")).with_source(error))?;
        self.read(id, bytes, language).await
    }

    /// Compile un module et lui demande de se décrire, sans aucune permission.
    async fn read(&self, id: &str, bytes: Vec<u8>, language: &str) -> Result<Loaded, Error> {
        let runtime = &self.inner.runtime;
        let digest = digest(&bytes);
        let component = runtime.compile(bytes).await?;
        let recorder = self.inner.journal.recorder(id, []);
        let (mut instance, _inbox) = runtime
            .start(id, &component, Vec::new(), MAX_UNKNOWN, recorder, None)
            .await?;
        let described = instance.describe().await?;
        Ok(Loaded {
            component,
            manifest: Manifest::parse(&described, language)?,
            described,
            digest,
        })
    }

    async fn launch(
        &self,
        id: &str,
        Loaded {
            component,
            manifest,
            digest,
            ..
        }: &Loaded,
        (settings, language): &(Settings, String),
    ) -> Result<Option<Handle>, Error> {
        // L'accord vaut pour ce fichier, pas pour ce qui le remplacerait.
        if !settings.enabled || settings.approved != *digest {
            return Ok(None);
        }
        let mut values: serde_json::Map<String, Value> = manifest
            .settings
            .iter()
            .map(|setting| (setting.key.clone(), setting.default.clone().into()))
            .collect();
        for (key, value) in &settings.settings {
            if !value.is_empty() {
                values.insert(key.clone(), value.reveal().into());
            }
        }
        // Saisir une adresse vaut approbation de son hôte. Une valeur proposée par le
        // module, que personne n'a enregistrée, n'approuve rien.
        let mut hosts = settings.hosts.clone();
        hosts.extend(
            manifest
                .settings
                .iter()
                .filter(|setting| setting.kind == SettingKind::Url)
                .filter_map(|setting| host_of(settings.settings.get(&setting.key)?.reveal())),
        );
        values.insert("language".to_owned(), json!(language));
        // Un réglage que le module ne déclare pas pourrait être un ancien jeton.
        let public = |key: &str| {
            manifest
                .settings
                .iter()
                .any(|setting| setting.key == key && setting.kind != SettingKind::Secret)
        };
        let secrets = settings
            .settings
            .iter()
            .filter(|(key, _)| !public(key))
            .map(|(_, value)| value.reveal().to_owned());
        let program = Program {
            recorder: self.inner.journal.recorder(id, secrets),
            runtime: self.inner.runtime.clone(),
            id: id.to_owned(),
            notifier: Notifier {
                reminders: self.inner.reminders.clone(),
                module: id.to_owned(),
                source: self.display_name(id, manifest),
                topics: manifest.channels.clone(),
                wanted: Arc::clone(&self.inner.wanted),
            },
            name: self.display_name(id, manifest),
            component: component.clone(),
            hosts,
            settings: Value::Object(values).to_string(),
        };
        spawn(program, manifest.clone(), self.inner.events.clone())
            .await
            .map(Some)
    }

    fn mode(&self, id: &str, tool: &str) -> Option<ToolMode> {
        let chosen = lock(&self.inner.wanted)
            .0
            .get(id)
            .and_then(|settings| settings.tools.get(tool).copied());
        let slots = lock(&self.inner.slots);
        let manifest = &slots.get(id)?.handle.as_ref()?.manifest;
        let known = manifest.tools.iter().find(|known| known.name == tool)?;
        Some(chosen.unwrap_or(known.mode))
    }

    /// Garde un appel de côté et prépare les boutons qui le lancent ou l'annulent.
    fn hold(&self, id: &str, tool: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        let (source, title) = {
            let slots = lock(&self.inner.slots);
            let handle = slots.get(id).and_then(|slot| slot.handle.as_ref());
            let handle = handle.ok_or_else(|| Error::tool(tr!("le module s'est arrêté")))?;
            let known = handle
                .manifest
                .tools
                .iter()
                .find(|known| known.name == tool);
            let title = known.map_or(tool, |known| {
                if known.title.is_empty() {
                    tool
                } else {
                    &known.title
                }
            });
            (handle.name.clone(), title.to_owned())
        };
        let mut token = [0; 16];
        getrandom::fill(&mut token).map_err(|error| {
            Error::tool(tr!("aléa indisponible")).with_source(error.to_string())
        })?;
        let token = digest(&token);
        let mut asked = lock(&self.inner.asked);
        asked.retain(|asked| asked.since.elapsed() < CONSENT);
        if asked.len() >= MAX_ASKED {
            asked.remove(0);
        }
        asked.push(Asked {
            token: token.clone(),
            source: source.clone(),
            name: format!("{}{SEPARATOR}{tool}", prefix(id)),
            arguments: arguments.clone(),
            since: Instant::now(),
        });
        drop(asked);
        // Ce qui sera fait vient d'ici, pas du modèle : on accepte ce qu'on lit.
        let details: Vec<String> = arguments
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| match value {
                Value::String(text) => tr!("{key} : {text}", key, text),
                other => tr!("{key} : {other}", key, other),
            })
            .collect();
        let mut widgets = Vec::new();
        if !details.is_empty() {
            widgets.push(Widget::Text {
                id: String::new(),
                title: title.clone(),
                body: details.join("\n"),
            });
        }
        widgets.push(Widget::Actions {
            id: String::new(),
            title: tr!("Confirmation").to_owned(),
            actions: vec![
                Action {
                    id: format!("{GRANT}{token}"),
                    label: tr!("Autoriser : {title}", title),
                    tone: Tone::Danger,
                },
                Action {
                    id: format!("{DENY}{token}"),
                    label: tr!("Annuler").to_owned(),
                    tone: Tone::Neutral,
                },
            ],
        });
        Ok(ToolOutput {
            source,
            summary: tr!(
                "Rien n'est encore fait : cet outil attend que la personne touche le bouton \
                      à l'écran."
            )
            .to_owned(),
            widgets,
        })
    }

    /// Lance l'appel que la personne vient d'autoriser.
    fn grant(&self, source: &str, token: &str) {
        let asked = {
            let mut asked = lock(&self.inner.asked);
            let place = asked.iter().position(|asked| {
                asked.token == token && asked.source == source && asked.since.elapsed() < CONSENT
            });
            place.map(|place| asked.remove(place))
        };
        let modules = self.clone();
        tokio::spawn(async move {
            let event = match asked {
                None => Event::Failure(tr!("Cette confirmation a expiré").to_owned()),
                Some(asked) => match modules.run(&asked.name, &asked.arguments).await {
                    Ok(output) => {
                        if !output.widgets.is_empty() {
                            let (source, widgets) = (output.source, output.widgets);
                            // L'interface a pu se fermer entre-temps.
                            drop(
                                modules
                                    .inner
                                    .events
                                    .send(Event::Widgets { source, widgets }),
                            );
                        }
                        Event::Acted
                    }
                    Err(error) => Event::Failure(error.message().to_owned()),
                },
            };
            drop(modules.inner.events.send(event));
        });
    }

    /// Module et outil désignés par le nom que voit le modèle.
    fn locate<'a>(&self, name: &'a str) -> Option<(String, &'a str)> {
        let (wanted, tool) = name.split_once(SEPARATOR)?;
        let slots = lock(&self.inner.slots);
        let mut running = slots.iter().filter(|(_, slot)| slot.handle.is_some());
        let (id, _) = running.find(|(id, _)| prefix(id) == wanted)?;
        Some((id.clone(), tool))
    }

    async fn run(&self, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        let unknown = || Error::tool(tr!("outil inconnu : {name}", name));
        let (id, tool) = self.locate(name).ok_or_else(unknown)?;
        let requests = lock(&self.inner.slots)
            .get(&id)
            .and_then(|slot| slot.handle.as_ref())
            .map(|handle| handle.requests.clone())
            .ok_or_else(unknown)?;
        let (reply, answer) = oneshot::channel();
        let request = Request::Call {
            tool: tool.to_owned(),
            args: arguments.to_string(),
            reply,
        };
        let stopped = || Error::tool(tr!("le module s'est arrêté"));
        if requests.send(request).await.is_err() {
            return Err(stopped());
        }
        answer.await.unwrap_or_else(|_closed| Err(stopped()))
    }

    /// Le nom sert à retrouver le module d'un bouton : il doit être unique.
    fn display_name(&self, id: &str, manifest: &Manifest) -> String {
        let taken = lock(&self.inner.slots).iter().any(|(other, slot)| {
            other != id
                && slot
                    .handle
                    .as_ref()
                    .is_some_and(|handle| handle.name == manifest.name)
        });
        if taken {
            format!("{} ({id})", manifest.name)
        } else {
            manifest.name.clone()
        }
    }

    /// Retire la tuile d'un module arrêté.
    fn clear(&self, id: &str, handle: Option<Handle>) {
        if let Some(handle) = handle {
            // L'interface a pu se fermer entre-temps.
            drop(self.inner.events.send(Event::Tile {
                module: id.to_owned(),
                source: handle.name,
                widgets: Vec::new(),
            }));
        }
    }
}

/// Début du nom des outils d'un module : les API de LLM refusent le point.
fn prefix(id: &str) -> String {
    id.replace('.', "_")
}

/// Module que remplace un fichier nommé `name` et d'identifiant `declared`, ou son nom s'il
/// est nouveau. `known` donne chaque module installé et l'identifiant qu'il déclare.
fn destination<'a>(
    known: impl Iterator<Item = (&'a str, &'a str)>,
    name: &str,
    declared: &str,
) -> String {
    if declared.is_empty() {
        return name.to_owned();
    }
    // Installé avant que les modules se nomment, il porte le nom seul et n'en déclare pas.
    let old = declared
        .split_once('.')
        .filter(|(vendor, _)| *vendor == FIRST_VENDOR)
        .map(|(_, module)| module);
    let mut before = None;
    for (id, own) in known {
        if own == declared || id == declared {
            return id.to_owned();
        }
        if own.is_empty() && Some(id) == old {
            before = Some(id.to_owned());
        }
    }
    before.unwrap_or_else(|| declared.to_owned())
}

/// Hôte et port d'une adresse, sous la forme approuvée dans la configuration.
#[must_use]
pub fn host_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

/// Empreinte d'un fichier de module, celle que l'on approuve.
#[must_use]
pub fn digest(content: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(content) {
        // Écrire dans une chaîne n'échoue pas.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

async fn find(folder: &Path) -> std::io::Result<BTreeMap<String, Stamp>> {
    let mut files = BTreeMap::new();
    let mut entries = match tokio::fs::read_dir(folder).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(files),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let is_wasm = path
            .extension()
            .is_some_and(|extension| extension == "wasm");
        let (true, Some(id)) = (is_wasm, path.file_stem().and_then(|stem| stem.to_str())) else {
            continue;
        };
        let metadata = tokio::fs::metadata(&path).await?;
        if metadata.is_file() && metadata.len() <= MAX_FILE {
            files.insert(id.to_owned(), (metadata.modified()?, metadata.len()));
        }
    }
    Ok(files)
}

#[async_trait]
impl ToolProvider for Modules {
    fn specs(&self) -> Vec<ToolSpec> {
        let wanted = lock(&self.inner.wanted).0.clone();
        let slots = lock(&self.inner.slots);
        let running = slots
            .iter()
            .filter_map(|(id, slot)| Some((id, slot.handle.as_ref()?)));
        running
            .flat_map(|(id, handle)| {
                let chosen = wanted.get(id).map(|settings| &settings.tools);
                let offered = handle.manifest.tools.iter().filter(move |tool| {
                    let mode = chosen.and_then(|modes| modes.get(&tool.name));
                    *mode.unwrap_or(&tool.mode) != ToolMode::Off
                });
                offered.map(move |tool| ToolSpec {
                    name: format!("{}{SEPARATOR}{}", prefix(id), tool.name),
                    description: format!("{} : {}", handle.name, tool.description),
                    parameters: tool.parameters.clone(),
                    acts: tool.acts,
                })
            })
            .collect()
    }

    async fn call(&self, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        let unknown = || Error::tool(tr!("outil inconnu : {name}", name));
        let (id, tool) = self.locate(name).ok_or_else(unknown)?;
        match self.mode(&id, tool).ok_or_else(unknown)? {
            ToolMode::Free => self.run(name, arguments).await,
            ToolMode::Ask => self.hold(&id, tool, arguments),
            ToolMode::Off => Err(unknown()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_identifiant_dit_quel_module_remplacer() {
        let id = "albertos.meteo";
        let place = |known: &[(&'static str, &'static str)], declared: &str| {
            destination(known.iter().copied(), "meteo-1", declared)
        };
        assert_eq!(place(&[], id), id);
        assert_eq!(place(&[], ""), "meteo-1");
        assert_eq!(place(&[("autre", id)], id), "autre");
        // Un module d'avant les identifiants garde ses réglages.
        assert_eq!(place(&[("meteo", "")], id), "meteo");
        assert_eq!(place(&[("meteo", ""), ("z", id)], id), "z");
        // Celui d'un autre auteur n'est pas touché.
        assert_eq!(place(&[("meteo", "")], "autre.meteo"), "autre.meteo");
        assert_eq!(place(&[("meteo", "autre.meteo")], id), id);
    }
}
