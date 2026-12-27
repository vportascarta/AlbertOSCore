//! Appareil complet branché sur les faux services, sans fenêtre.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use albertos::control::Control;
use albertos_core::config::{
    Admin, Channel, ChannelMode, Config, Display, HomePage, Llm, Module, Secret, Speech, SpeechKind,
};
use albertos_core::voice::Command;
use albertos_core::{Event, Phase};
use anyhow::{Context, bail};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::services::{self, Pace};

/// Code d'accès à l'administration de la démonstration.
pub const CODE: &str = "DEMO2026";
/// Au-delà, une réponse n'arrivera plus.
const PATIENCE: Duration = Duration::from_secs(20);

/// Prépare un dossier de données neuf et lance les faux services.
pub async fn prepare(module: &Path, admin: &str, pace: Pace) -> anyhow::Result<TempDir> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    tokio::spawn(services::serve(listener, pace));

    let folder = tempfile::tempdir()?;
    let modules = folder.path().join("modules");
    std::fs::create_dir_all(&modules)?;
    std::fs::copy(module, modules.join("demo.wasm"))
        .with_context(|| format!("module {} absent", module.display()))?;
    let speech = |model: &str| Speech {
        kind: SpeechKind::OpenAi,
        address: base.clone(),
        model: model.to_owned(),
        ..Speech::default()
    };
    let config = Config {
        llm: Llm {
            url: base.clone(),
            model: "demonstration".to_owned(),
            ..Llm::default()
        },
        stt: speech("ecoute"),
        tts: speech("voix"),
        welcomed: true,
        admin: Admin {
            listen: admin.to_owned(),
            code: Secret::new(CODE),
        },
        modules: BTreeMap::from([(
            "demo".to_owned(),
            Module {
                enabled: true,
                approved: albertos_host::digest(&std::fs::read(module)?),
                channels: BTreeMap::from([(
                    "courriel".to_owned(),
                    Channel {
                        mode: ChannelMode::Analyze,
                        ..Channel::default()
                    },
                )]),
                ..Module::default()
            },
        )]),
        display: Display {
            pages: pages(),
            ..Display::default()
        },
        ..Config::default()
    };
    config.save(folder.path())?;
    Ok(folder)
}

/// Les pages de la maison imaginaire, chaque widget à sa place.
fn pages() -> Vec<HomePage> {
    let page = |name: &str, icon: &str, columns: [&[&str]; 2]| HomePage {
        name: name.to_owned(),
        icon: icon.to_owned(),
        layout: columns
            .map(|widgets| {
                let place = |widget: &&str| ["demo".to_owned(), (*widget).to_owned()];
                widgets.iter().map(place).collect()
            })
            .into(),
        ..HomePage::default()
    };
    vec![
        page(
            "Maison",
            "house",
            [
                &["meteo", "salon"],
                &["entree", "cuisine", "chambre", "sous-sol", "scenes"],
            ],
        ),
        page(
            "Énergie",
            "zap",
            [&["consommation", "semaine"], &["en-direct", "pointe"]],
        ),
        page("Journée", "calendar", [&["agenda", "heures"], &["famille"]]),
    ]
}

/// Services de l'appareil, et ce qu'ils disent à l'écran.
#[derive(Debug)]
pub struct Stage {
    /// Services de l'appareil.
    pub control: Control,
    commands: mpsc::Sender<Command>,
    events: mpsc::UnboundedReceiver<Event>,
    /// Tuiles et réglages reçus au démarrage.
    pub opening: Vec<Event>,
    _folder: TempDir,
}

impl Stage {
    /// Démarre l'appareil et attend que le module soit prêt.
    pub async fn new(module: PathBuf, admin: &str, pace: Pace) -> anyhow::Result<Self> {
        let folder = prepare(&module, admin, pace).await?;
        let (sender, events) = mpsc::unbounded_channel();
        let control = Control::new(folder.path(), sender)?;
        let (commands, queue) = mpsc::channel(8);
        tokio::spawn(control.session().clone().run(queue));
        tokio::spawn(control.clone().background());
        let modules = control.modules().clone();
        tokio::spawn(async move { modules.watch().await });
        let mut stage = Self {
            control,
            commands,
            events,
            opening: Vec::new(),
            _folder: folder,
        };
        stage.opening = stage
            .until(|event| matches!(event, Event::Tile { .. }))
            .await
            .context("le module de démonstration ne démarre pas")?;
        Ok(stage)
    }

    /// Envoie une commande et rend tout ce qui se passe jusqu'au repos.
    pub async fn play(&mut self, command: Command) -> anyhow::Result<Vec<Event>> {
        self.commands.send(command).await?;
        self.until(|event| matches!(event, Event::Phase(Phase::Idle | Phase::Error)))
            .await
    }

    /// Touche un bouton de widget et rend ce qui se passe jusqu'à `last`.
    pub async fn press(
        &mut self,
        id: &str,
        last: impl Fn(&Event) -> bool,
    ) -> anyhow::Result<Vec<Event>> {
        self.control.press("Maison", id);
        self.until(last).await
    }

    /// File des commandes, comme celle de l'application.
    pub const fn commands(&self) -> &mpsc::Sender<Command> {
        &self.commands
    }

    /// Envoie une commande sans attendre.
    pub async fn send(&self, command: Command) -> anyhow::Result<()> {
        Ok(self.commands.send(command).await?)
    }

    /// Rend ce qui se passe de soi-même jusqu'à `last`.
    pub async fn wait(&mut self, last: impl Fn(&Event) -> bool) -> anyhow::Result<Vec<Event>> {
        self.until(last).await
    }

    /// Événements déjà arrivés.
    pub fn pending(&mut self) -> Vec<Event> {
        let events: Vec<Event> = std::iter::from_fn(|| self.events.try_recv().ok()).collect();
        for event in &events {
            self.note(event);
        }
        events
    }

    /// Retient les widgets proposés, comme le fait l'application.
    fn note(&self, event: &Event) {
        if let Event::Tile {
            module,
            source,
            widgets,
        } = event
        {
            self.control.offered(module, source, widgets);
        }
    }

    async fn until(&mut self, last: impl Fn(&Event) -> bool) -> anyhow::Result<Vec<Event>> {
        let mut seen = Vec::new();
        loop {
            let Ok(Some(event)) = timeout(PATIENCE, self.events.recv()).await else {
                bail!("rien après {PATIENCE:?}, vu : {seen:?}");
            };
            self.note(&event);
            let done = last(&event);
            seen.push(event);
            if done {
                return Ok(seen);
            }
        }
    }
}
