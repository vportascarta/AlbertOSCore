//! Banc d'essai d'un module : le vrai hôte et la vraie interface, sans appareil.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{Config, Module, Secret, ToolMode};
use albertos_core::database::Database;
use albertos_core::journal::Journal;
use albertos_core::reminder::Reminders;
use albertos_core::tool::ToolProvider;
use albertos_core::widget::Widget;
use albertos_host::{Limits, Manifest, Modules, State, Status};
use anyhow::{Context, bail, ensure};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

/// Aide de la commande.
pub const USAGE: &str = "\
albertos-demo module FICHIER.wasm [options] [outil '{\"argument\":1}']

  --reglage CLE=VALEUR   valeur d'un réglage du module (répétable)
  --hote HOTE            hôte permis en plus de ceux que le module déclare (répétable)
  --geste ID             touche un bouton après l'outil (répétable)
  --attendre SECONDES    laisse vivre le module avant de conclure
  --image FICHIER.png    dessine les widgets comme à l'écran, en 1280 × 720
  --petit                dessine en 800 × 480";

/// Temps laissé au module pour se décrire, démarrer et donner sa première tuile.
const PATIENCE: Duration = Duration::from_secs(20);

/// Ce que demande la ligne de commande.
#[derive(Debug, Default)]
struct Request {
    file: PathBuf,
    settings: Vec<(String, String)>,
    hosts: Vec<String>,
    gestures: Vec<String>,
    wait: u64,
    image: Option<PathBuf>,
    small: bool,
    tool: Option<(String, Value)>,
}

impl Request {
    fn read(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let mut request = Self::default();
        let mut free = Vec::new();
        while let Some(argument) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .context(format!("{argument} attend une valeur"))
            };
            match argument.as_str() {
                "--reglage" => {
                    let pair = value()?;
                    let (key, value) =
                        pair.split_once('=').context("écris --reglage clé=valeur")?;
                    request.settings.push((key.to_owned(), value.to_owned()));
                }
                "--hote" => request.hosts.push(value()?),
                "--geste" => request.gestures.push(value()?),
                "--attendre" => request.wait = value()?.parse()?,
                "--image" => request.image = Some(value()?.into()),
                "--petit" => request.small = true,
                other if other.starts_with("--") => bail!("option inconnue : {other}\n\n{USAGE}"),
                _ => free.push(argument),
            }
        }
        let mut free = free.into_iter();
        request.file = free.next().context(USAGE)?.into();
        if let Some(tool) = free.next() {
            let arguments = free.next().unwrap_or_else(|| "{}".to_owned());
            let arguments = serde_json::from_str(&arguments)
                .with_context(|| format!("arguments qui ne sont pas du JSON : {arguments}"))?;
            request.tool = Some((tool, arguments));
        }
        Ok(request)
    }
}

/// Essaie un module et montre tout ce qu'il fait ; échoue si une étape échoue.
///
/// Rend les widgets à dessiner, l'image demandée et si elle est petite.
pub async fn run(
    arguments: impl Iterator<Item = String>,
) -> anyhow::Result<Option<(Vec<(String, Vec<Widget>)>, PathBuf, bool)>> {
    let request = Request::read(arguments)?;
    let id = request
        .file
        .file_stem()
        .and_then(|name| name.to_str())
        .context("nom de fichier illisible")?
        .to_owned();
    let folder = tempfile::tempdir()?;
    std::fs::copy(
        &request.file,
        folder.path().join(&id).with_extension("wasm"),
    )
    .with_context(|| format!("module introuvable : {}", request.file.display()))?;

    let journal = Journal::default();
    let (sender, mut events) = mpsc::unbounded_channel();
    let database = Database::open(&folder.path().join("history.db"))?;
    let reminders = Reminders::open(database, sender.clone())?;
    let modules = Modules::new(
        folder.path(),
        &Config::default(),
        Limits::default(),
        sender,
        &journal,
        reminders.clone(),
    )?;
    let watched = modules.clone();
    tokio::spawn(async move { watched.watch().await });

    let mut shown = Vec::new();
    let result = play(&request, &id, &modules, &mut events, &mut shown).await;
    let notices = reminders.list();
    if !notices.is_empty() {
        println!("\n== Notifications : {}", notices.len());
        for notice in notices {
            println!("{} ({})\n    {}", notice.title, notice.key, notice.body);
        }
    }
    println!("\n== Journal");
    for entry in journal.since(0) {
        let mark = if entry.failed { "✗" } else { " " };
        println!("{mark} {}", entry.summary);
        for line in entry.detail.lines().take(6) {
            println!("    {}", line.chars().take(160).collect::<String>());
        }
    }
    result?;
    println!("\nLe module fonctionne.");
    Ok(request.image.map(|image| (shown, image, request.small)))
}

async fn play(
    request: &Request,
    id: &str,
    modules: &Modules,
    events: &mut mpsc::UnboundedReceiver<Event>,
    shown: &mut Vec<(String, Vec<Widget>)>,
) -> anyhow::Result<()> {
    let status = until(modules, State::Waiting).await?;
    let manifest = status.manifest.context("le module ne s'est pas décrit")?;
    describe(&manifest);
    for (key, _) in &request.settings {
        let known = manifest.settings.iter().any(|setting| setting.key == *key);
        ensure!(known, "réglage non déclaré par le module : {key}");
    }

    // Ce que ferait la personne dans l'administration : tout permettre, outils compris.
    let declared = manifest.hosts.iter().map(|access| access.host.clone());
    let module = Module {
        enabled: true,
        hosts: declared.chain(request.hosts.iter().cloned()).collect(),
        settings: request
            .settings
            .iter()
            .map(|(key, value)| (key.clone(), Secret::new(value.clone())))
            .collect(),
        approved: status.digest,
        tools: manifest
            .tools()
            .map(|tool| (tool.to_owned(), ToolMode::Free))
            .collect(),
        channels: BTreeMap::new(),
    };
    modules.set_config(&Config {
        modules: [(id.to_owned(), module)].into(),
        ..Config::default()
    });
    until(modules, State::Running).await?;
    println!("\nLe module a démarré.");

    // Un module sans tuile n'en envoie pas : l'absence n'est pas une erreur.
    let first = async {
        while let Some(event) = events.recv().await {
            match event {
                Event::Tile { source, widgets } => return Ok(Some((source, widgets))),
                Event::Failure(message) => bail!("tuile : {message}"),
                _ => {}
            }
        }
        Ok(None)
    };
    let pause = Duration::from_secs(if request.tool.is_some() { 3 } else { 8 });
    if let Ok(tile) = timeout(pause, first).await
        && let Some((source, widgets)) = tile?
    {
        show("Tuile", &widgets)?;
        shown.push((source, widgets));
    } else {
        println!("\nPas de tuile reçue : regarde le journal si tu en attendais une.");
    }

    if let Some((tool, arguments)) = &request.tool {
        println!("\n== Outil {tool} {arguments}");
        let output = modules
            .call(&format!("{id}__{tool}"), arguments)
            .await
            .map_err(|error| anyhow::anyhow!("l'outil a échoué : {}", error.message()))?;
        println!("Résumé pour le modèle : {}", output.summary);
        if output.summary.trim().is_empty() {
            println!("Attention : résumé vide, le modèle ne saura pas quoi répondre.");
        }
        show("Widgets", &output.widgets)?;
        shown.push((manifest.name.clone(), output.widgets));
    }
    for gesture in &request.gestures {
        println!("\n== Bouton {gesture}");
        modules.action(&manifest.name, gesture);
        let outcome = async {
            while let Some(event) = events.recv().await {
                match event {
                    Event::Acted => return Ok(()),
                    Event::Failure(message) => bail!("le bouton a échoué : {message}"),
                    _ => {}
                }
            }
            bail!("le module s'est arrêté")
        };
        timeout(PATIENCE, outcome)
            .await
            .context("le bouton n'a rien donné")??;
        println!("Fait.");
    }
    if request.wait > 0 {
        sleep(Duration::from_secs(request.wait)).await;
    }
    while let Ok(event) = events.try_recv() {
        if let Event::Tile { source, widgets } = event {
            show("Tuile rafraîchie", &widgets)?;
            shown.retain(|(known, _)| *known != source);
            shown.push((source, widgets));
        }
    }
    Ok(())
}

/// Attend que le seul module du dossier soit dans l'état voulu.
async fn until(modules: &Modules, wanted: State) -> anyhow::Result<Status> {
    let wait = async {
        loop {
            if let Some(status) = modules.status().into_iter().next() {
                if status.state == State::Failed {
                    bail!("module refusé : {}", status.error.unwrap_or_default());
                }
                if status.state == wanted {
                    return Ok(status);
                }
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(PATIENCE, wait)
        .await
        .context("le module ne répond pas")?
}

fn describe(manifest: &Manifest) {
    println!("== {} {}", manifest.name, manifest.version);
    println!("{}", manifest.description);
    println!("Tuile : toutes les {} s", manifest.refresh_seconds);
    for access in &manifest.hosts {
        println!("Hôte : {} ({})", access.host, access.why);
        if access.why.is_empty() {
            println!("  Attention : dis à quoi sert cet hôte, la personne doit l'approuver.");
        }
    }
    for setting in &manifest.settings {
        println!(
            "Réglage : {} « {} » {:?}, par défaut « {} »",
            setting.key, setting.label, setting.kind, setting.default
        );
    }
    for channel in &manifest.channels {
        println!(
            "Canal : {} « {} » {}",
            channel.name,
            channel.label(),
            channel.description
        );
    }
    println!(
        "Outils : {}",
        manifest.tools().collect::<Vec<_>>().join(", ")
    );
}

fn show(title: &str, widgets: &[Widget]) -> anyhow::Result<()> {
    println!("\n== {title} : {}", widgets.len());
    for widget in widgets {
        let mut text = serde_json::to_string(widget)?;
        if text.len() > 400 {
            text = text.chars().take(400).collect::<String>() + "…";
        }
        println!("{text}");
    }
    Ok(())
}

/// Écrit l'image des widgets.
pub fn draw(cards: Vec<(String, Vec<Widget>)>, path: &Path, small: bool) -> anyhow::Result<()> {
    let size = if small { (800, 480) } else { (1_280, 720) };
    crate::camera::portrait(cards, size, path)?;
    println!("Image : {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_la_ligne_de_commande() {
        let read = |line: &str| Request::read(line.split(' ').map(str::to_owned));
        let request =
            read("a.wasm --reglage ville=Québec=1 --hote h:1 outil {\"a\":1} --geste x").unwrap();
        assert_eq!(request.file, Path::new("a.wasm"));
        assert_eq!(
            request.settings,
            [("ville".to_owned(), "Québec=1".to_owned())]
        );
        assert_eq!(request.gestures, ["x"]);
        assert_eq!(request.tool.unwrap().1["a"], 1);
        for wrong in ["", "a.wasm --reglage", "a.wasm --autre", "a.wasm outil {"] {
            assert!(read(wrong).is_err() || wrong.is_empty(), "{wrong}");
        }
    }
}
