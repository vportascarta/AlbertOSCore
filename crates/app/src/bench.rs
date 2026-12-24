//! Banc d'essai d'un module : le vrai hôte et la vraie interface, sans appareil.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{Config, Module, Secret, ToolMode};
use albertos_core::database::Database;
use albertos_core::journal::Journal;
use albertos_core::reminder::Reminders;
use albertos_core::tool::ToolProvider;
use albertos_core::widget::Widget;
use albertos_host::{Limits, Manifest, Modules, State, Status};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow};
use anyhow::{Context, bail, ensure};
use serde_json::Value;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel, SharedPixelBuffer};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::view::View;

/// Aide de la commande.
fn usage() -> &'static str {
    tr!("\
albertos module nouveau rust|javascript|python DOSSIER
                            crée un module complet, à part de tout dépôt
albertos module contrat     écrit le contrat module.wit, à copier dans ton projet
albertos module FICHIER.wasm [options] [outil '{\"argument\":1}']

  --reglage CLE=VALEUR   valeur d'un réglage du module (répétable)
  --hote HOTE            hôte permis en plus de ceux que le module déclare (répétable)
  --geste ID             touche un bouton après l'outil (répétable)
  --attendre SECONDES    laisse vivre le module avant de conclure
  --langue CODE          langue du module, comme en ; sinon celle du système
  --image FICHIER.png    dessine les widgets comme à l'écran, en 1280 × 720
  --petit                dessine en 800 × 480")
}

/// Contrat entre AlbertOS et un module, embarqué pour qui n'a pas ce dépôt.
const CONTRACT: &str = include_str!("../../../wit/module.wit");
/// Nom et contenu de chaque fichier.
type Files = &'static [(&'static str, &'static str)];

/// Module d'exemple dans chaque langage : fichiers, puis commandes qui le compilent.
const TEMPLATES: [(&str, Files, &str); 3] = [
    (
        "rust",
        &[
            ("Cargo.toml", include_str!("../../../exemples/rust/Cargo.toml")),
            ("src/lib.rs", include_str!("../../../exemples/rust/src/lib.rs")),
            (".gitignore", "/target\n"),
        ],
        "cargo build --release --target wasm32-wasip2
  albertos module target/wasm32-wasip2/release/jours_feries.wasm next_holidays",
    ),
    (
        "javascript",
        &[
            ("package.json", include_str!("../../../exemples/javascript/package.json")),
            ("module.js", include_str!("../../../exemples/javascript/module.js")),
            (".gitignore", "/node_modules\n*.wasm\n"),
        ],
        "npm install
  npm run build
  albertos module jours-feries.wasm next_holidays",
    ),
    (
        "python",
        &[
            ("requirements.txt", include_str!("../../../exemples/python/requirements.txt")),
            ("module.py", include_str!("../../../exemples/python/module.py")),
            (".gitignore", "/.venv\n__pycache__\n*.wasm\n"),
        ],
        "python3 -m venv .venv
  .venv/bin/pip install -r requirements.txt
  .venv/bin/componentize-py -d wit/module.wit -w module componentize --stub-wasi module -o jours-feries.wasm
  albertos module jours-feries.wasm next_holidays",
    ),
];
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
    /// Langue donnée au module.
    language: String,
    small: bool,
    tool: Option<(String, Value)>,
}

impl Request {
    fn read(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let mut request = Self {
            language: albertos_i18n::language().code().to_owned(),
            ..Self::default()
        };
        let mut free = Vec::new();
        while let Some(argument) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .context(tr!("{argument} attend une valeur", argument))
            };
            match argument.as_str() {
                "--reglage" => {
                    let pair = value()?;
                    let (key, value) = pair
                        .split_once('=')
                        .context(tr!("écris --reglage clé=valeur"))?;
                    request.settings.push((key.to_owned(), value.to_owned()));
                }
                "--hote" => request.hosts.push(value()?),
                "--geste" => request.gestures.push(value()?),
                "--attendre" => request.wait = value()?.parse()?,
                "--image" => request.image = Some(value()?.into()),
                "--langue" => request.language = value()?,
                "--petit" => request.small = true,
                other if other.starts_with("--") => bail!(
                    "{}",
                    tr!(
                        "option inconnue : {other}\n\n{usage}",
                        other,
                        usage = usage()
                    )
                ),
                _ => free.push(argument),
            }
        }
        let mut free = free.into_iter();
        request.file = free.next().context(usage())?.into();
        if let Some(tool) = free.next() {
            let arguments = free.next().unwrap_or_else(|| "{}".to_owned());
            let arguments = serde_json::from_str(&arguments).with_context(|| {
                tr!("arguments qui ne sont pas du JSON : {arguments}", arguments)
            })?;
            request.tool = Some((tool, arguments));
        }
        Ok(request)
    }
}

/// Répond à `albertos module …`.
///
/// # Errors
///
/// Échoue si la commande est mal écrite ou si le module ne fait pas ce qu'il doit.
pub fn main(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let first = arguments.next().context(usage())?;
    if first == "contrat" {
        print!("{CONTRACT}");
        return Ok(());
    }
    if first == "nouveau" {
        let language = arguments.next().context(usage())?;
        let folder = PathBuf::from(arguments.next().context(usage())?);
        let commands = create(&language, &folder)?;
        println!("{}\n", tr!("Module créé. Compile-le puis essaie-le :"));
        println!("  cd {}\n  {commands}", folder.display());
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let arguments = std::iter::once(first).chain(arguments);
    if let Some((cards, image, small)) = runtime.block_on(run(arguments))? {
        draw(cards, &image, small)?;
    }
    Ok(())
}

/// Écrit dans `folder` un module complet et son contrat ; rend de quoi le compiler.
fn create(language: &str, folder: &Path) -> anyhow::Result<&'static str> {
    let (_, files, commands) = TEMPLATES
        .iter()
        .find(|(name, ..)| *name == language)
        .with_context(|| {
            tr!(
                "langage inconnu : {language}\n\n{usage}",
                language,
                usage = usage()
            )
        })?;
    ensure!(
        !folder.exists(),
        "{}",
        tr!("{folder} existe déjà", folder = folder.display())
    );
    for (name, content) in files.iter().chain(&[("wit/module.wit", CONTRACT)]) {
        let file = folder.join(name);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&file, content)
            .with_context(|| tr!("impossible d'écrire {file}", file = file.display()))?;
    }
    Ok(commands)
}

/// Essaie un module et montre tout ce qu'il fait ; échoue si une étape échoue.
///
/// Rend les widgets à dessiner, l'image demandée et si elle est petite.
async fn run(
    arguments: impl Iterator<Item = String>,
) -> anyhow::Result<Option<(Vec<(String, Vec<Widget>)>, PathBuf, bool)>> {
    let request = Request::read(arguments)?;
    let id = request
        .file
        .file_stem()
        .and_then(|name| name.to_str())
        .context(tr!("nom de fichier illisible"))?
        .to_owned();
    let folder = tempfile::tempdir()?;
    std::fs::copy(
        &request.file,
        folder.path().join(&id).with_extension("wasm"),
    )
    .with_context(|| tr!("module introuvable : {file}", file = request.file.display()))?;

    let journal = Journal::default();
    let (sender, mut events) = mpsc::unbounded_channel();
    let database = Database::open(&folder.path().join("history.db"))?;
    let reminders = Reminders::open(database, sender.clone())?;
    let modules = Modules::new(
        folder.path(),
        &Config {
            language: request.language.clone(),
            ..Config::default()
        },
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
        println!(
            "\n{}",
            tr!("== Notifications : {notices}", notices = notices.len())
        );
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
    println!("\n{}", tr!("Le module fonctionne."));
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
    let manifest = status
        .manifest
        .context(tr!("le module ne s'est pas décrit"))?;
    describe(&manifest);
    for (key, _) in &request.settings {
        let known = manifest.settings.iter().any(|setting| setting.key == *key);
        ensure!(
            known,
            "{}",
            tr!("réglage non déclaré par le module : {key}", key)
        );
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
        language: request.language.clone(),
        ..Config::default()
    });
    until(modules, State::Running).await?;
    println!("\n{}", tr!("Le module a démarré."));

    let pause = Duration::from_secs(if request.tool.is_some() { 3 } else { 8 });
    if let Ok(tile) = timeout(pause, first_tile(events)).await
        && let Some((source, widgets)) = tile?
    {
        show(tr!("Tuile"), &widgets)?;
        shown.push((source, widgets));
    } else {
        println!(
            "\n{}",
            tr!("Pas de tuile reçue : regarde le journal si tu en attendais une.")
        );
    }

    if let Some((tool, arguments)) = &request.tool {
        println!("\n{}", tr!("== Outil {tool} {arguments}", tool, arguments));
        let output = modules
            .call(&format!("{id}__{tool}"), arguments)
            .await
            .map_err(|error| {
                anyhow::anyhow!(
                    "{}",
                    tr!("l'outil a échoué : {message}", message = error.message())
                )
            })?;
        println!(
            "{}",
            tr!(
                "Résumé pour le modèle : {summary}",
                summary = output.summary
            )
        );
        if output.summary.trim().is_empty() {
            println!(
                "{}",
                tr!("Attention : résumé vide, le modèle ne saura pas quoi répondre.")
            );
        }
        show(tr!("Widgets"), &output.widgets)?;
        shown.push((manifest.name.clone(), output.widgets));
    }
    for gesture in &request.gestures {
        press(modules, &manifest.name, gesture, events).await?;
    }
    if request.wait > 0 {
        sleep(Duration::from_secs(request.wait)).await;
    }
    while let Ok(event) = events.try_recv() {
        if let Event::Tile {
            source, widgets, ..
        } = event
        {
            show(tr!("Tuile rafraîchie"), &widgets)?;
            shown.retain(|(known, _)| *known != source);
            shown.push((source, widgets));
        }
    }
    Ok(())
}

/// Première tuile reçue. Un module sans tuile n'en envoie pas : ce n'est pas une erreur.
async fn first_tile(
    events: &mut mpsc::UnboundedReceiver<Event>,
) -> anyhow::Result<Option<(String, Vec<Widget>)>> {
    while let Some(event) = events.recv().await {
        match event {
            Event::Tile {
                source, widgets, ..
            } => return Ok(Some((source, widgets))),
            Event::Failure(message) => bail!("{}", tr!("tuile : {message}", message)),
            _ => {}
        }
    }
    Ok(None)
}

/// Touche un bouton et attend que le module l'ait traité.
async fn press(
    modules: &Modules,
    module: &str,
    gesture: &str,
    events: &mut mpsc::UnboundedReceiver<Event>,
) -> anyhow::Result<()> {
    println!("\n{}", tr!("== Bouton {gesture}", gesture));
    modules.action(module, gesture);
    let outcome = async {
        while let Some(event) = events.recv().await {
            match event {
                Event::Acted => return Ok(()),
                Event::Failure(message) => {
                    bail!("{}", tr!("le bouton a échoué : {message}", message))
                }
                _ => {}
            }
        }
        bail!("{}", tr!("le module s'est arrêté"))
    };
    timeout(PATIENCE, outcome)
        .await
        .context(tr!("le bouton n'a rien donné"))??;
    println!("Fait.");
    Ok(())
}

/// Attend que le seul module du dossier soit dans l'état voulu.
async fn until(modules: &Modules, wanted: State) -> anyhow::Result<Status> {
    let wait = async {
        loop {
            if let Some(status) = modules.status().into_iter().next() {
                if status.state == State::Failed {
                    bail!(
                        "{}",
                        tr!(
                            "module refusé : {reason}",
                            reason = status.error.unwrap_or_default()
                        )
                    );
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
        .context(tr!("le module ne répond pas"))?
}

fn describe(manifest: &Manifest) {
    println!("== {} {}", manifest.name, manifest.version);
    println!("{}", manifest.description);
    println!(
        "{}",
        tr!(
            "Tuile : toutes les {seconds} s",
            seconds = manifest.refresh_seconds
        )
    );
    for access in &manifest.hosts {
        println!(
            "{}",
            tr!(
                "Hôte : {host} ({why})",
                host = access.host,
                why = access.why
            )
        );
        if access.why.is_empty() {
            println!(
                "{}",
                tr!("  Attention : dis à quoi sert cet hôte, la personne doit l'approuver.")
            );
        }
    }
    for setting in &manifest.settings {
        println!(
            "{}",
            tr!(
                "Réglage : {key} « {label} » {kind}, par défaut « {default} »",
                key = setting.key,
                label = setting.label,
                kind = format_args!("{:?}", setting.kind),
                default = setting.default
            )
        );
    }
    for channel in &manifest.channels {
        println!(
            "{}",
            tr!(
                "Canal : {name} « {label} » {description}",
                name = channel.name,
                label = channel.label(),
                description = channel.description
            )
        );
    }
    println!(
        "{}",
        tr!(
            "Outils : {tools}",
            tools = manifest.tools().collect::<Vec<_>>().join(", ")
        )
    );
}

fn show(title: &str, widgets: &[Widget]) -> anyhow::Result<()> {
    println!(
        "\n{}",
        tr!("== {title} : {widgets}", title, widgets = widgets.len())
    );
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
fn draw(cards: Vec<(String, Vec<Widget>)>, path: &Path, small: bool) -> anyhow::Result<()> {
    let size = if small { (800, 480) } else { (1_280, 720) };
    portrait(cards, size, path)?;
    println!("{}", tr!("Image : {path}", path = path.display()));
    Ok(())
}

/// Dessine des widgets sur la page de repos, sans aucun service.
fn portrait(
    cards: Vec<(String, Vec<Widget>)>,
    (width, height): (u32, u32),
    path: &Path,
) -> anyhow::Result<()> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::from_secs(1)));
    slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window), Rc::clone(&clock))))
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let ui = MainWindow::new()?;
    albertos_ui::connect(&ui);
    let time = Rc::clone(&clock);
    let view = Rc::new(RefCell::new(View::with_clock(&ui, move || time.get())));
    ui.global::<Logic>().on_columns_changed({
        let (ui, view) = (ui.as_weak(), Rc::clone(&view));
        move |count| {
            if let Some(ui) = ui.upgrade() {
                let count = usize::try_from(count).unwrap_or(1);
                view.borrow_mut().set_columns(&ui, count);
            }
        }
    });
    // Un identifiant à chacun : la tuile et la réponse d'un module se voient ensemble.
    for (index, (source, widgets)) in cards.into_iter().enumerate() {
        view.borrow_mut().apply(
            &ui,
            Event::Tile {
                module: index.to_string(),
                source,
                widgets,
            },
        );
    }
    window.set_size(PhysicalSize::new(width, height));
    ui.show()?;
    let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
    for _ in 0..4 {
        clock.set(clock.get() + Duration::from_millis(500));
        slint::platform::update_timers_and_animations();
        view.borrow_mut().animate(&ui);
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            let width = usize::try_from(width).unwrap_or_default();
            renderer.render(pixels.make_mut_slice(), width);
        });
    }
    image::save_buffer(
        path,
        pixels.as_bytes(),
        width,
        height,
        image::ColorType::Rgb8,
    )?;
    Ok(())
}

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cree_un_module_dans_chaque_langage() {
        let folder = tempfile::tempdir().unwrap();
        for (language, files, _) in TEMPLATES {
            let project = folder.path().join(language);
            create(language, &project).unwrap();
            assert!(files.iter().all(|(name, _)| project.join(name).is_file()));
            let contract = std::fs::read_to_string(project.join("wit/module.wit")).unwrap();
            assert_eq!(contract, CONTRACT);
            // Ne remplace jamais un travail commencé.
            create(language, &project).unwrap_err();
        }
        create("cobol", &folder.path().join("cobol")).unwrap_err();
    }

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
