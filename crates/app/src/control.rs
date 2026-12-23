//! Applique la configuration à tous les services, au démarrage et à chaud.

use std::fs;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Backend;
use albertos_core::config::{Config, Secret};
use albertos_core::journal::Journal;
use albertos_core::tool::Builtin;
use albertos_core::voice::Session;
use albertos_core::widget::Widget;
use albertos_core::{Assistant, Error, Event};
use albertos_host::{Limits, Modules, Status};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::audio::Alsa;

struct Inner {
    folder: PathBuf,
    config: Mutex<Config>,
    /// Sérialise les enregistrements venus de plusieurs navigateurs.
    saving: Mutex<()>,
    assistant: Assistant,
    session: Session,
    modules: Modules,
    audio: Alsa,
    journal: Journal,
    events: mpsc::UnboundedSender<Event>,
}

/// Services de l'appareil, réglés par une même configuration.
///
/// Les clones désignent les mêmes services.
#[derive(Clone)]
pub struct Control {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Control")
            .field("folder", &self.inner.folder)
            .finish_non_exhaustive()
    }
}

impl Control {
    /// Prépare les services avec la configuration de `folder`.
    ///
    /// Une configuration illisible est mise de côté et signalée à l'écran : un
    /// appareil au mur doit démarrer pour pouvoir être réparé.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est pas accessible en écriture ou si le moteur de
    /// modules ne peut pas démarrer.
    pub fn new(folder: &Path, events: mpsc::UnboundedSender<Event>) -> Result<Self, Error> {
        let mut config = Config::load(folder).unwrap_or_else(|error| {
            tracing::error!(%error, "configuration ignorée");
            set_aside(folder);
            // Le récepteur vit aussi longtemps que l'interface.
            drop(events.send(Event::Failure(error.message().to_owned())));
            Config::default()
        });
        if config.admin.code.is_empty() {
            config.admin.code = albertos_admin::new_code();
            config.save(folder)?;
        }
        let model = albertos_llm::OpenAi::new("http://localhost", Secret::default())?;
        let journal = Journal::default();
        let modules = Modules::new(
            folder.join("modules"),
            &config,
            Limits::default(),
            events.clone(),
            &journal,
        )?;
        let assistant = Assistant::new(
            model,
            vec![Arc::new(Builtin), Arc::new(modules.clone())],
            events.clone(),
            &journal,
        );
        let audio = Alsa::new(config.audio.clone());
        let session = Session::new(
            assistant.clone(),
            albertos_core::voice::Voice::default(),
            audio.clone(),
            audio.clone(),
            events.clone(),
            &journal,
        );
        let control = Self {
            inner: Arc::new(Inner {
                folder: folder.to_owned(),
                config: Mutex::new(config.clone()),
                saving: Mutex::default(),
                assistant,
                session,
                modules,
                audio,
                journal,
                events,
            }),
        };
        if let Err(error) = control.apply(&config) {
            tracing::error!(%error, "réglage inutilisable");
            control.emit(Event::Failure(error.message().to_owned()));
        }
        Ok(control)
    }

    /// Session qui traite les demandes.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.inner.session
    }

    /// Modules installés.
    #[must_use]
    pub fn modules(&self) -> &Modules {
        &self.inner.modules
    }

    fn emit(&self, event: Event) {
        // L'interface a pu se fermer : il n'y a alors plus rien à montrer.
        drop(self.inner.events.send(event));
    }

    /// Construit tout avant de changer quoi que ce soit : un réglage fautif ne
    /// laisse pas l'appareil à moitié configuré.
    fn apply(&self, config: &Config) -> Result<(), Error> {
        let main = albertos_llm::language_model(&config.llm)?;
        let fallback = config
            .llm_fallback
            .as_ref()
            .map(albertos_llm::language_model)
            .transpose()?;
        let voice = albertos_llm::voice(config)?;

        let instructions = format!(
            "Langue de l'appareil : {}.\n{}",
            config.language, config.instructions
        );
        self.inner
            .assistant
            .set_models(main, fallback, &instructions);
        self.emit(Event::Settings {
            online: config.is_online(),
            voice: voice.stt.is_some(),
            reduce_motion: config.display.reduce_motion,
        });
        self.inner.audio.set_config(config.audio.clone());
        self.inner.session.set_voice(voice);
        self.inner.modules.set_config(config);
        Ok(())
    }

    /// Affiche l'adresse et le code d'accès de l'administration.
    pub fn show_access(&self) {
        let admin = self.config().admin;
        let body = match admin.listen.parse::<SocketAddr>() {
            Ok(address) => {
                let host = if address.ip().is_unspecified() {
                    local_address().unwrap_or_else(|| "adresse-de-l-appareil".to_owned())
                } else {
                    address.ip().to_string()
                };
                format!(
                    "Ouvre http://{host}:{} dans un navigateur, puis entre le code {}.",
                    address.port(),
                    admin.code.reveal()
                )
            }
            Err(_) => "La page d'administration est désactivée.".to_owned(),
        };
        self.emit(Event::Widgets {
            source: "AlbertOS".to_owned(),
            widgets: vec![Widget::Text {
                title: "Réglages".to_owned(),
                body,
            }],
        });
    }

    /// Sert la page d'administration, si elle est activée.
    ///
    /// # Errors
    ///
    /// Échoue si l'adresse est déjà prise ou invalide.
    pub async fn serve_admin(&self) -> std::io::Result<()> {
        let listen = self.config().admin.listen;
        if listen.is_empty() {
            return Ok(());
        }
        let listener = TcpListener::bind(&listen).await?;
        tracing::info!(listen, "administration ouverte");
        albertos_admin::serve(listener, Arc::new(self.clone())).await
    }
}

impl Backend for Control {
    fn config(&self) -> Config {
        self.inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn save(&self, config: Config) -> Result<(), Error> {
        let _saving = self
            .inner
            .saving
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if config.admin.code.is_empty() {
            return Err(Error::config("Le code d'accès ne peut pas être vide"));
        }
        self.apply(&config)?;
        config.save(&self.inner.folder)?;
        *self
            .inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = config;
        Ok(())
    }

    fn modules(&self) -> Vec<Status> {
        self.inner.modules.status()
    }

    fn journal(&self) -> &Journal {
        &self.inner.journal
    }

    fn install(&self, id: &str, content: &[u8]) -> Result<(), Error> {
        self.inner.modules.install(id, content)
    }
}

fn set_aside(folder: &Path) {
    let path = folder.join("config.toml");
    if let Err(error) = fs::rename(&path, path.with_extension("invalide.toml")) {
        tracing::error!(%error, "configuration fautive non mise de côté");
    }
}

/// Adresse vue par le réseau local. Aucun paquet n'est envoyé : associer une
/// socket UDP suffit au système pour choisir l'interface de sortie.
fn local_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Adresse réservée à la documentation (RFC 5737), jamais jointe.
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}
