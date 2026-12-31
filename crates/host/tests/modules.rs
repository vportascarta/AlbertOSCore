//! Modules réels dans l'hôte réel, avec des serveurs locaux.
//!
//! Compile d'abord les modules : `scripts/build-modules.sh`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{
    Channel, ChannelMode, Config, Consent, Module, Position, Secret, ToolMode,
};
use albertos_core::database::Database;
use albertos_core::journal::{Journal, Kind};
use albertos_core::people::Who;
use albertos_core::reminder::Reminders;
use albertos_core::theme::find;
use albertos_core::tool::ToolProvider;
use albertos_core::vault::{Content, Kind as Sort, Vault};
use albertos_core::widget::Widget;
use albertos_core::work::Outcome;
use albertos_host::{Gesture, Limits, Modules, Permission, State, digest};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

fn config(id: &str, hosts: &[String], settings: &[(&str, &str)]) -> Config {
    let module = Module {
        enabled: true,
        hosts: hosts.to_vec(),
        settings: settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Secret::new(*value)))
            .collect(),
        approved: digest(&std::fs::read(albertos_test::module(id)).unwrap()),
        ..Module::default()
    };
    Config {
        modules: BTreeMap::from([(id.to_owned(), module)]),
        ..Config::default()
    }
}

/// Dossier des modules, à côté duquel vit celui des personnes.
struct Place(tempfile::TempDir);

impl Place {
    fn path(&self) -> PathBuf {
        self.0.path().join("modules")
    }
}

struct Bench {
    folder: Place,
    modules: Modules,
    journal: Journal,
    events: mpsc::UnboundedReceiver<Event>,
    reminders: Reminders,
}

impl Bench {
    fn new(config: &Config) -> Self {
        Self::with("essai", config)
    }

    fn with(module: &str, config: &Config) -> Self {
        let folder = Place(tempfile::tempdir().unwrap());
        std::fs::create_dir(folder.path()).unwrap();
        let file = folder.path().join(module).with_extension("wasm");
        std::fs::copy(albertos_test::module(module), file).unwrap();
        let (sender, events) = mpsc::unbounded_channel();
        let limits = Limits {
            call: Duration::from_millis(1_500),
            restart: Duration::from_millis(50),
            network: Duration::from_secs(2),
        };
        let journal = Journal::default();
        let database = Database::open(&folder.path().join("history.db")).unwrap();
        let reminders = Reminders::open(database, sender.clone()).unwrap();
        let modules = Modules::new(
            folder.path(),
            config,
            limits,
            sender,
            &journal,
            reminders.clone(),
        )
        .unwrap();
        let watched = modules.clone();
        tokio::spawn(async move { watched.watch().await });
        Self {
            folder,
            modules,
            journal,
            events,
            reminders,
        }
    }

    async fn until(&self, state: State) {
        let wait = async {
            while !self
                .modules
                .status()
                .iter()
                .any(|module| module.state == state)
            {
                sleep(Duration::from_millis(20)).await;
            }
        };
        let waited = timeout(Duration::from_secs(20), wait).await;
        waited.unwrap_or_else(|_| panic!("{state:?} jamais atteint : {:?}", self.modules.status()));
    }

    async fn call(&self, tool: &str, args: Value) -> Result<String, String> {
        let result = self
            .modules
            .call(&Who::Anyone, &format!("essai__{tool}"), &args)
            .await;
        result
            .map(|output| output.summary)
            .map_err(|error| error.message().to_owned())
    }

    /// Vrai si une tuile a été demandée au module, réussie ou non.
    fn asked_tile(&self) -> bool {
        let entries = self.journal.since(0);
        entries.iter().any(|entry| entry.kind == Kind::Tile)
    }

    /// Attend la suite d'un bouton.
    async fn outcome(&mut self, done: bool) {
        let wait = async {
            loop {
                match self.events.recv().await {
                    Some(Event::Acted) => return true,
                    Some(Event::Failure(_)) => return false,
                    _ => {}
                }
            }
        };
        assert_eq!(timeout(Duration::from_secs(5), wait).await.unwrap(), done);
    }

    /// Attend une tuile qui contient `text`.
    async fn tile(&mut self, text: &str) {
        let wait = async {
            while let Some(event) = self.events.recv().await {
                if let Event::Failure(message) = &event {
                    eprintln!("échec : {message}");
                }
                if let Event::Tile { widgets, .. } = event
                    && matches!(widgets.as_slice(), [Widget::Text { body, .. }] if body.contains(text))
                {
                    return;
                }
            }
        };
        timeout(Duration::from_secs(10), wait).await.expect(text);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn approbation_et_reglages() {
    let bench = Bench::new(&Config::default());
    bench.until(State::Waiting).await;
    assert_eq!(bench.modules.specs(&Who::Anyone), []);
    assert_eq!(
        bench.modules.status()[0].manifest.as_ref().unwrap().name,
        "Essai"
    );

    bench.modules.set_config(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    assert!(
        bench
            .modules
            .specs(&Who::Anyone)
            .iter()
            .any(|spec| spec.name == "essai__compte")
    );
    // Le module garde sa mémoire d'un appel à l'autre.
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "1");
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "2");
    let seen = bench.call("config", json!({})).await.unwrap();
    let mut seen: Value = serde_json::from_str(&seen).unwrap();
    let theme = seen.as_object_mut().unwrap().remove("theme").unwrap();
    assert_eq!(theme, find("ocean").colors());
    let zone = seen.as_object_mut().unwrap().remove("zone").unwrap();
    assert_eq!(zone, albertos_core::clock::zone_name());
    assert_eq!(
        seen,
        json!({ "language": "fr", "lists": {}, "mot": "défaut", "source": "", "cle": "" })
    );

    // Un réglage refusé laisse la version précédente en marche.
    bench
        .modules
        .set_config(&config("essai", &[], &[("mot", "refuse")]));
    bench.until(State::Failed).await;
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "3");

    bench.modules.set_config(&Config::default());
    bench.until(State::Waiting).await;
    bench.call("compte", json!({})).await.unwrap_err();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_fautif_est_contenu_puis_relance() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    bench.call("fichier", json!({})).await.unwrap_err();
    for tool in ["boucle", "memoire", "panique"] {
        bench.call("compte", json!({})).await.unwrap();
        let error = bench.call(tool, json!({})).await.unwrap_err();
        assert!(error.starts_with("le module"), "{tool} : {error}");
        sleep(Duration::from_millis(300)).await;
        // Mémoire neuve : le module a bien été recréé.
        assert_eq!(
            bench.call("compte", json!({})).await.unwrap(),
            "1",
            "{tool}"
        );
    }
}

/// Tout ce qu'un module malveillant peut tenter depuis son bac à sable : rien ne passe, et
/// l'hôte répond encore après.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_hostile_n_obtient_rien() {
    // Ce qu'un autre programme de l'appareil sert à la boucle locale, comme l'administration.
    let inside = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = inside.local_addr().unwrap().port();
    let reached = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&reached);
    tokio::spawn(async move {
        while inside.accept().await.is_ok() {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let bench = Bench::new(&config("essai", &["permis.exemple".to_owned()], &[]));
    bench.until(State::Running).await;
    let base = bench.folder.path().join("history.db").display().to_string();
    let local = |form: &str| form.replace("PORT", &port.to_string());
    let refused = [
        ("lire", "/etc/passwd".to_owned()),
        ("lire", base.clone()),
        ("lire", "../history.db".to_owned()),
        ("lire", "/proc/self/environ".to_owned()),
        ("lister", "/".to_owned()),
        ("lister", ".".to_owned()),
        ("ecrire", "/tmp/albertos-hostile".to_owned()),
        ("ecrire", "x".to_owned()),
        ("relier", local("127.0.0.1:PORT")),
        ("ecouter", "0.0.0.0:0".to_owned()),
        ("lancer", "/bin/sh".to_owned()),
        ("variables", String::new()),
        ("fichier", "../history.db".to_owned()),
        ("fichier", "/etc/x".to_owned()),
        ("fichier", "a/../../x".to_owned()),
        ("fichier", "..".to_owned()),
        ("fichier", "a\0b".to_owned()),
        ("lire-fichier", "data.db".to_owned()),
        ("lire-fichier", "../essai.wasm".to_owned()),
        ("requete", local("http://127.0.0.1:PORT/")),
        ("requete", local("http://localhost:PORT/")),
        ("requete", local("http://2130706433:PORT/")),
        ("requete", local("http://0x7f.1:PORT/")),
        ("requete", local("http://[::1]:PORT/")),
        ("requete", local("http://[::ffff:127.0.0.1]:PORT/")),
        ("requete", local("http://permis.exemple@127.0.0.1:PORT/")),
        ("requete", local("http://127.0.0.1:PORT#permis.exemple/")),
        ("requete", local("http://127.0.0.1:PORT\\@permis.exemple/")),
        ("requete", "http://169.254.169.254/".to_owned()),
        ("requete", "file:///etc/passwd".to_owned()),
        ("entete", local("http://127.0.0.1:PORT/")),
        ("methode", local("http://127.0.0.1:PORT/")),
        ("socket", local("ws://127.0.0.1:PORT/")),
        ("media", "file:///etc/passwd".to_owned()),
        ("media", "/etc/passwd".to_owned()),
        ("media", "concat:/etc/passwd|/etc/group".to_owned()),
        ("media", local("http://127.0.0.1:PORT/")),
        ("sonder", local("rtsp://127.0.0.1:PORT/")),
        ("sonder", "subfile,,start,0,end,0,,:/etc/passwd".to_owned()),
        ("ouvrir", "file:///etc/passwd".to_owned()),
        ("secret", "1".to_owned()),
        ("secret", "../identity.json".to_owned()),
        ("sql", format!("ATTACH '{base}' AS h")),
        ("sql", "SELECT load_extension('/tmp/x.so')".to_owned()),
        ("sql", "SELECT writefile('/tmp/x', 'x')".to_owned()),
        ("sql", "SELECT readfile('/etc/passwd')".to_owned()),
        ("sql", "VACUUM INTO '/tmp/albertos-hostile.db'".to_owned()),
        ("sql", "PRAGMA journal_mode = DELETE".to_owned()),
        ("sql", "SELECT length(zeroblob(2000000000))".to_owned()),
        (
            "sql",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n".to_owned(),
        ),
    ];
    let mut passed = Vec::new();
    for (kind, what) in &refused {
        // Une attaque peut arrêter le module, jamais l'hôte : il revient.
        bench.until(State::Running).await;
        if let Ok(answer) = bench.call("attaque", json!([kind, what])).await {
            passed.push(format!("{kind} {what} : {answer}"));
        }
        sleep(Duration::from_millis(20)).await;
    }
    assert!(passed.is_empty(), "{passed:#?}");
    assert_eq!(reached.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!(!std::path::Path::new("/tmp/albertos-hostile").exists());
    assert!(!std::path::Path::new("/tmp/albertos-hostile.db").exists());

    deluges(&bench).await;
}

/// Quoi qu'il sorte d'un déluge, l'hôte vit et le module se relance.
async fn deluges(bench: &Bench) {
    let alive = async |after: &str| {
        let mut answer = Err(String::new());
        for _ in 0..200 {
            answer = bench.call("compte", json!({})).await;
            if answer.is_ok() {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("après {after} : {answer:?}");
    };
    alive("les attaques").await;
    for flood in [
        "journal",
        "notifications",
        "requetes",
        "taches",
        "pile",
        "enorme",
    ] {
        let done = bench.call("attaque", json!([flood, "http://permis.exemple/"]));
        let done = timeout(Duration::from_secs(10), done).await;
        let answer = done.unwrap_or_else(|_| panic!("{flood} bloque l'hôte"));
        let answer = answer.unwrap_or_else(|error| error);
        eprintln!("{flood} : {}", answer.chars().take(60).collect::<String>());
        alive(flood).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_signale_s_arrete_et_ne_revient_pas() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    let content = std::fs::read(bench.folder.path().join("essai.wasm")).unwrap();
    let digest = albertos_host::digest(&content);
    bench.modules.set_reported([digest].into());
    bench.until(State::Failed).await;
    bench.call("compte", json!({})).await.unwrap_err();
    assert_eq!(bench.modules.specs(&Who::Anyone).len(), 0);
    let error = bench.modules.status()[0].error.clone().unwrap();
    assert!(error.contains("malveillante"), "{error}");
    // Ni réinstallé, ni relancé à la main.
    bench.modules.install("essai", &content).await.unwrap_err();
    bench.modules.restart("essai");
    sleep(Duration::from_millis(300)).await;
    bench.call("compte", json!({})).await.unwrap_err();
    // Signalé par erreur, il revient.
    bench.modules.set_reported([].into());
    bench.until(State::Running).await;
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "1");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn rechargement_a_chaud() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    bench.call("compte", json!({})).await.unwrap();
    let path = bench.folder.path().join("essai.wasm");
    std::fs::write(&path, b"pas du wasm").unwrap();
    bench.until(State::Failed).await;
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "2");
    std::fs::copy(albertos_test::module("essai"), &path).unwrap();
    bench.until(State::Running).await;
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "1");
    std::fs::remove_file(&path).unwrap();
    timeout(Duration::from_secs(10), async {
        while !bench.modules.status().is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn reseau_limite_aux_hotes_approuves() {
    let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (http_host, ws_host) = (
        http.local_addr().unwrap().to_string(),
        ws.local_addr().unwrap().to_string(),
    );
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = http.accept().await.unwrap();
            let mut buffer = [0; 2048];
            let count = stream.read(&mut buffer).await.unwrap();
            let reply: &[u8] = if buffer[..count].starts_with(b"GET /ok") {
                b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nsalut"
            } else if buffer[..count].starts_with(b"GET /image") {
                b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 4\r\nconnection: close\r\n\r\n\x89P\x00\xff"
            } else if buffer[..count].ends_with(b"\x89P\x00\xff") {
                b"HTTP/1.1 201 Created\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            } else {
                b"HTTP/1.1 302 Found\r\nlocation: /ok\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            };
            stream.write_all(reply).await.unwrap();
        }
    });
    tokio::spawn(async move {
        let (stream, _) = ws.accept().await.unwrap();
        let named = |request: &Request, response: Response| {
            assert_eq!(request.headers()["user-agent"], albertos_core::USER_AGENT);
            Ok(response)
        };
        let mut socket = accept_hdr_async(stream, named).await.unwrap();
        let heard = socket.next().await.unwrap().unwrap();
        let echo = format!("écho {}", heard.to_text().unwrap());
        socket.send(echo.into()).await.unwrap();
        sleep(Duration::from_secs(1)).await;
        socket.close(None).await.unwrap();
    });

    let hosts = [http_host.clone(), ws_host.clone()];
    let mut bench = Bench::new(&config("essai", &hosts, &[]));
    bench.until(State::Running).await;
    let get = |path: &str| json!(format!("http://{http_host}{path}"));
    assert_eq!(bench.call("http", get("/ok")).await.unwrap(), "salut");
    assert!(
        bench
            .call("http", get("/ailleurs"))
            .await
            .unwrap_err()
            .starts_with("HTTP 302")
    );
    // Une image arrive et repart sans qu'un octet change ; un refus se lit au statut.
    let image = bench.call("octets", get("/image")).await.unwrap();
    assert_eq!(
        image,
        r#"200 Some(("content-type", "image/png")) [137, 80, 0, 255] 201"#
    );
    let moved = bench.call("octets", get("/ailleurs")).await.unwrap();
    assert!(moved.starts_with("302"), "{moved}");
    let refused = bench.call("octets", json!("http://exemple.ca/")).await;
    assert!(refused.unwrap_err().contains("non approuvé"));
    for url in [
        "http://127.0.0.1:1/",
        "http://exemple.ca/",
        "file:///etc/passwd",
    ] {
        let error = bench.call("http", json!(url)).await.unwrap_err();
        assert!(
            error.contains("non approuvé") || error.contains("non permis"),
            "{error}"
        );
    }

    bench
        .call("ws", json!(format!("ws://{ws_host}/")))
        .await
        .unwrap();
    bench.tile("écho bonjour").await;
    bench.tile("fermé").await;
    bench.modules.action("Essai", "bouton");
    bench.tile("action bouton").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_suit_la_langue() {
    let mut config = config("essai", &[], &[]);
    let bench = Bench::new(&config);
    let named = async |name: &str| {
        let wait = async {
            loop {
                let status = bench.modules.status();
                let manifest = status.first().and_then(|module| module.manifest.as_ref());
                // La description et le module relancé changent ensemble.
                let offered = bench.modules.specs(&Who::Anyone);
                if manifest.is_some_and(|manifest| manifest.name == name)
                    && offered
                        .first()
                        .is_some_and(|tool| tool.description.starts_with(name))
                {
                    return;
                }
                sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(Duration::from_secs(10), wait).await.expect(name);
    };
    named("Essai").await;
    "en".clone_into(&mut config.language);
    bench.modules.set_config(&config);
    named("Trial").await;
    let seen = bench.call("config", json!({})).await.unwrap();
    assert!(seen.contains(r#""language":"en""#), "{seen}");
    // Ce module demande les couleurs : il est relancé avec celles du nouveau thème.
    "clair".clone_into(&mut config.display.theme);
    bench.modules.set_config(&config);
    let wait = async {
        while !bench
            .call("config", json!({}))
            .await
            .is_ok_and(|seen| seen.contains(r##""surface":"#ffffff""##))
        {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), wait).await.unwrap();
}

/// Sans réseau, la tuile attend, mais le module répond déjà ; passé la limite, il essaie.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn la_tuile_attend_le_reseau() {
    let hosts = ["absent.invalid".to_owned()];
    let bench = Bench::new(&config("essai", &hosts, &[]));
    bench.until(State::Running).await;
    bench.call("config", json!({})).await.unwrap();
    sleep(Duration::from_millis(800)).await;
    assert!(!bench.asked_tile(), "demandée sans réseau");
    let asked = async {
        while !bench.asked_tile() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), asked).await.unwrap();
}

/// Au démarrage de l'appareil, le service d'un module peut arriver après lui.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn la_tuile_revient_vite_quand_le_reseau_arrive() {
    // Un port libre, où rien n'écoute encore.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = free.local_addr().unwrap().to_string();
    drop(free);
    let source = format!("http://{host}/");
    let mut bench = Bench::new(&config("essai", &[], &[("source", &source)]));
    bench.until(State::Running).await;
    let failed = async {
        let is_failed = |journal: &Journal| {
            let entries = journal.since(0);
            entries
                .iter()
                .any(|entry| entry.kind == Kind::Tile && entry.failed)
        };
        while !is_failed(&bench.journal) {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(5), failed).await.unwrap();
    while let Ok(event) = bench.events.try_recv() {
        assert!(
            !matches!(event, Event::Tile { .. }),
            "tuile sans réseau : {event:?}"
        );
    }

    let server = TcpListener::bind(&host).await.unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = server.accept().await.unwrap();
        let mut buffer = [0; 2048];
        let _request = stream.read(&mut buffer).await.unwrap();
        let reply = b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nenfin";
        stream.write_all(reply).await.unwrap();
    });
    // Bien avant les cinq minutes entre deux tuiles de ce module.
    bench.tile("enfin").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_autre_version_attend_un_nouvel_accord() {
    let config = config("essai", &[], &[]);
    let bench = Bench::new(&config);
    bench.until(State::Running).await;
    // Le module « demo » prend la place du fichier approuvé.
    std::fs::copy(
        albertos_test::module("demo"),
        bench.folder.path().join("essai.wasm"),
    )
    .unwrap();
    bench.until(State::Waiting).await;
    assert_eq!(bench.modules.specs(&Who::Anyone), []);
    let mut approved = config.clone();
    let module = approved.modules.get_mut("essai").unwrap();
    module.approved = bench.modules.status()[0].digest.clone();
    bench.modules.set_config(&approved);
    bench.until(State::Running).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_outil_peut_exiger_un_toucher() {
    let mut config = config("essai", &[], &[]);
    let modes = &mut config.modules.get_mut("essai").unwrap().tools;
    modes.insert("compte".to_owned(), ToolMode::Ask);
    modes.insert("http".to_owned(), ToolMode::Off);
    let mut bench = Bench::new(&config);
    bench.until(State::Running).await;
    let specs = bench.modules.specs(&Who::Anyone);
    assert!(!specs.iter().any(|spec| spec.name == "essai__http"));
    bench.call("http", json!("http://x")).await.unwrap_err();

    let output = bench
        .modules
        .call(&Who::Anyone, "essai__compte", &json!({ "combien": 3 }))
        .await
        .unwrap();
    assert!(output.summary.starts_with("Rien n'est encore fait"));
    let [Widget::Text { body, .. }, Widget::Actions { actions, .. }] = output.widgets.as_slice()
    else {
        panic!("{:?}", output.widgets);
    };
    assert_eq!(body, "combien : 3");
    // La même demande garde son bouton ; une autre a le sien.
    let button = async |count: i32| {
        let arguments = json!({ "combien": count });
        let output = bench
            .modules
            .call(&Who::Anyone, "essai__compte", &arguments)
            .await;
        match output.unwrap().widgets.pop() {
            Some(Widget::Actions { actions, .. }) => actions[0].id.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(button(3).await, actions[0].id);
    assert_ne!(button(4).await, actions[0].id);
    // Le bouton d'un autre module, ou inventé, ne lance rien.
    bench.modules.action("Autre", &actions[0].id);
    bench.modules.action("Essai", "host-grant:abcd");
    for _ in 0..2 {
        bench.outcome(false).await;
    }
    bench.modules.action("Essai", &actions[0].id);
    bench.outcome(true).await;
    // Un accord ne sert qu'une fois.
    bench.modules.action("Essai", &actions[0].id);
    bench.outcome(false).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_liste_se_regle_hors_de_l_assistant() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    let edit = async |list: &str, gesture| {
        let arguments = json!({ "values": { "mot": "été" } });
        let edited = bench
            .modules
            .edit("essai", list, gesture, &arguments)
            .await?;
        assert_eq!(edited.grant, None, "rien à retenir");
        Ok::<_, albertos_core::Error>(edited.answer)
    };
    let items = edit("mots", Gesture::List).await.unwrap();
    assert_eq!(items[0]["title"], "Un");
    let checked = edit("mots", Gesture::Check).await.unwrap();
    assert_eq!(checked["values"]["mot"], "été");
    let refused = edit("mots", Gesture::Save).await.unwrap_err();
    assert_eq!(refused.message(), "mot refusé");
    edit("autre", Gesture::List).await.unwrap_err();
    // L'assistant ne la voit pas, et ne peut pas l'inventer.
    assert!(
        !bench
            .modules
            .specs(&Who::Anyone)
            .iter()
            .any(|spec| spec.name.contains("mots"))
    );
    let forged = bench
        .modules
        .call(&Who::Anyone, "essai__@mots/list", &json!({}))
        .await;
    forged.unwrap_err();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_canal_se_regle_sans_relancer_le_module() {
    let mut config = config("essai", &[], &[]);
    let mut bench = Bench::new(&config);
    bench.until(State::Running).await;
    bench.call("compte", json!({})).await.unwrap();
    // Un canal que le module n'a pas déclaré n'existe pas.
    bench.call("notifie", json!("inconnu")).await.unwrap_err();
    bench.call("notifie", json!("infos")).await.unwrap();
    let rang = async {
        while let Some(event) = bench.events.recv().await {
            if let Event::Rang(notice) = event {
                return notice;
            }
        }
        panic!("aucune notification");
    };
    let notice = timeout(Duration::from_secs(5), rang).await.unwrap();
    assert_eq!(
        (notice.source.as_str(), notice.title.as_str()),
        ("Essai", "Titre")
    );

    let quiet = Channel {
        mode: ChannelMode::Off,
        ..Channel::default()
    };
    let module = config.modules.get_mut("essai").unwrap();
    module.channels.insert("infos".to_owned(), quiet);
    bench.modules.set_config(&config);
    sleep(Duration::from_millis(300)).await;
    // Même mémoire : il n'a pas redémarré.
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "2");
    let entries = bench.journal.since(0);
    let sent = entries.iter().filter(|entry| entry.kind == Kind::Notice);
    assert_eq!(sent.filter(|entry| entry.failed).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn l_identifiant_relie_les_versions() {
    let essai = std::fs::read(albertos_test::module("essai")).unwrap();
    let demo = std::fs::read(albertos_test::module("demo")).unwrap();
    let mut bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    let ids = |bench: &Bench| -> Vec<String> {
        let status = bench.modules.status();
        status.into_iter().map(|module| module.id).collect()
    };
    // Renommé par le navigateur, le fichier remplace quand même le bon module.
    let again = bench.modules.install("essai (1)", &essai).await.unwrap();
    assert_eq!((again.id.as_str(), again.updated), ("essai", true));
    // Sans identifiant, le nom du fichier compte ; un fichier refusé ne laisse rien.
    bench.modules.install("demo (1)", &demo).await.unwrap_err();
    bench.modules.install("a", b"\0asm").await.unwrap_err();
    bench.modules.install("a", b"du texte").await.unwrap_err();
    assert_eq!(ids(&bench), ["essai"]);

    for unknown in ["autre", "../essai", ""] {
        bench.modules.remove(unknown).unwrap_err();
    }
    bench.modules.remove("essai").unwrap();
    assert_eq!(ids(&bench), [""; 0]);
    assert!(!bench.folder.path().join("essai.wasm").exists());
    // Sa tuile quitte l'écran.
    let cleared = async {
        loop {
            if let Some(Event::Tile { widgets, .. }) = bench.events.recv().await
                && widgets.is_empty()
            {
                return;
            }
        }
    };
    timeout(Duration::from_secs(5), cleared).await.unwrap();

    // Neuf, il prend son identifiant ; le modèle voit un nom d'outil sans point.
    let id = "albertos.essai";
    let new = bench.modules.install("essai (2)", &essai).await.unwrap();
    assert_eq!((new.id.as_str(), new.updated), (id, false));
    let mut approved = config("essai", &[], &[]);
    let module = approved.modules.remove("essai").unwrap();
    approved.modules.insert(id.to_owned(), module);
    bench.modules.set_config(&approved);
    bench.until(State::Running).await;
    let tool = "albertos_essai__compte";
    assert!(
        bench
            .modules
            .specs(&Who::Anyone)
            .iter()
            .any(|spec| spec.name == tool)
    );
    let counted = bench
        .modules
        .call(&Who::Anyone, tool, &json!({}))
        .await
        .unwrap();
    assert_eq!(counted.summary, "1");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_nouvelle_version_semblable_remplace_l_ancienne() {
    let settings = config("essai", &[], &[]);
    let bench = Bench::new(&settings);
    bench.until(State::Running).await;
    let old = bench.modules.status()[0].digest.clone();
    // Même module, autre fichier : une section personnalisée vide, nommée « v ».
    let mut content = std::fs::read(albertos_test::module("essai")).unwrap();
    content.extend([0, 2, 1, b'v']);
    let new = bench.modules.renew("essai", &content).await.unwrap();
    assert_eq!(new, Some(digest(&content)));
    let mut accepted = settings.clone();
    accepted.modules.get_mut("essai").unwrap().approved = digest(&content);
    bench.modules.set_config(&accepted);
    for _ in 0..200 {
        let status = &bench.modules.status()[0];
        if status.digest != old && status.state == State::Running {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    let status = &bench.modules.status()[0];
    assert_eq!(
        (status.state, &status.digest),
        (State::Running, &digest(&content))
    );
    // Un module différent, ou qui demande plus, ne remplace rien.
    let other = std::fs::read(albertos_test::module("demo")).unwrap();
    assert_eq!(bench.modules.renew("essai", &other).await.unwrap(), None);
    assert_eq!(bench.modules.status()[0].digest, digest(&content));
    bench.modules.renew("essai", b"abime").await.unwrap_err();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_garde_ses_donnees_a_lui() {
    let mut settings = config("essai", &[], &[]);
    settings.modules.get_mut("essai").unwrap().storage = 1;
    let bench = Bench::new(&settings);
    bench.until(State::Running).await;
    let sql = async |text: &str| bench.call("sql", json!(text)).await;
    assert_eq!(bench.modules.status()[0].used, 0);
    sql("CREATE TABLE t (x)").await.unwrap();
    bench.call("lot", json!("")).await.unwrap();
    // Un lot fautif ne laisse rien.
    let refused = bench.call("lot", json!("faute")).await.unwrap_err();
    assert!(refused.contains("absente"), "{refused}");
    let count = sql("SELECT count(*) FROM t").await.unwrap();
    assert!(count.contains("Integer(1)"), "{count}");
    let refused = sql("ATTACH 'history.db' AS h").await.unwrap_err();
    assert!(refused.contains("Forbidden"), "{refused}");
    let mut full = String::new();
    for _ in 0..20 {
        let add = sql("INSERT INTO t VALUES (randomblob(100000))").await;
        full = add.err().unwrap_or(full);
    }
    assert!(full.contains("Full"), "{full}");
    // Le journal montre l'instruction, jamais la valeur.
    let journal = bench.journal.since(0);
    let entries: Vec<_> = journal
        .iter()
        .filter(|entry| entry.kind == Kind::Database)
        .collect();
    assert!(
        entries
            .iter()
            .any(|entry| entry.detail.contains("INSERT INTO t VALUES (?)"))
    );
    assert!(!format!("{journal:?}").contains("jeton-1234"));
    for (name, known) in [("database", true), ("chart", true), ("hologram", false)] {
        let answer = bench.call("connait", json!(name)).await.unwrap();
        assert_eq!(answer, known.to_string(), "{name}");
    }

    // Une relance retrouve tout ; effacer remet à neuf, et le module repart.
    bench.call("panique", json!({})).await.unwrap_err();
    let again = async || {
        for _ in 0..100 {
            let answer = sql("SELECT count(*) > 0 FROM t").await;
            if !answer
                .as_ref()
                .is_err_and(|error| error.contains("redémarre"))
            {
                return answer;
            }
            sleep(Duration::from_millis(50)).await;
        }
        Err("jamais relancé".to_owned())
    };
    assert!(again().await.unwrap().contains("Integer(1)"));
    assert!(bench.modules.status()[0].used > 0);
    bench.modules.erase("essai").unwrap();
    bench.until(State::Running).await;
    let gone = sql("SELECT * FROM t").await.unwrap_err();
    assert!(gone.contains("no such table"), "{gone}");
    bench.modules.erase("absent").unwrap_err();

    // Retiré, il ne laisse aucun fichier.
    let folder = bench.folder.path().join("essai");
    assert!(folder.join("data.db").exists());
    bench.modules.remove("essai").unwrap();
    assert!(!folder.join("data.db").exists());
}

/// Tant que le contrat est en bêta, un module n'entre que dans l'hôte de la même bêta.
#[tokio::test]
#[ignore = "demande les modules compilés"]
async fn une_beta_du_contrat_ne_va_qu_avec_elle_meme() {
    use wasmtime::component::types::ComponentItem;
    use wasmtime::component::{Component, Linker, ResourceTable};
    use wasmtime::{Engine, Store};
    use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

    struct Later(WasiCtx, ResourceTable);
    impl WasiView for Later {
        fn ctx(&mut self) -> WasiCtxView<'_> {
            WasiCtxView {
                ctx: &mut self.0,
                table: &mut self.1,
            }
        }
    }

    let engine = Engine::default();
    let component = Component::from_file(&engine, albertos_test::module("essai")).unwrap();
    for (offered, accepted) in [
        ("1.0.0-beta.4", true),
        ("1.0.0-beta.5", false),
        ("1.0.0", false),
    ] {
        let mut linker = Linker::<Later>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).unwrap();
        for (name, item) in component.component_type().imports(&engine) {
            let (Some(interface), ComponentItem::ComponentInstance(instance)) =
                (name.strip_suffix("@1.0.0-beta.4"), item.ty)
            else {
                continue;
            };
            let mut place = linker.instance(&format!("{interface}@{offered}")).unwrap();
            for (function, item) in instance.exports(&engine) {
                if matches!(item.ty, ComponentItem::ComponentFunc(_)) {
                    place
                        .func_new(function, |_store, _kind, _params, _results| Ok(()))
                        .unwrap();
                }
            }
        }
        let table = ResourceTable::new();
        let mut store = Store::new(&engine, Later(WasiCtxBuilder::new().build(), table));
        let started = linker.instantiate_async(&mut store, &component).await;
        assert_eq!(started.is_ok(), accepted, "{offered}");
        if let Ok(instance) = started {
            // L'hôte cherche aussi ce que le module écrit, sous son propre numéro.
            let guest = format!("albertos:module/guest@{offered}");
            assert!(
                instance
                    .get_export_index(&mut store, None, &guest)
                    .is_some()
            );
        }
    }
}

/// Répond « bonjour » à toute requête, après `delay`.
async fn greeter(delay: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0; 1_024];
            let _read = stream.read(&mut head).await;
            sleep(delay).await;
            let answer = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nbonjour";
            drop(stream.write_all(answer.as_bytes()).await);
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_adresse_de_liste_est_permise_et_son_secret_reste_ici() {
    let port = greeter(Duration::ZERO).await;
    let mut wanted = config("essai", &[], &[]);
    let bench = Bench::new(&wanted);
    bench.until(State::Running).await;
    let url = format!("http://127.0.0.1:{port}/");
    // Hors du geste, l'adresse reste interdite.
    let refused = bench.call("http", json!(url)).await.unwrap_err();
    assert!(refused.contains("non approuvé"), "{refused}");
    let edit = async |gesture, arguments: Value| {
        bench
            .modules
            .edit("essai", "lieux", gesture, &arguments)
            .await
    };
    let values = json!({ "values": { "url": url, "pass": "secret-1" } });
    let checked = edit(Gesture::Check, values.clone()).await.unwrap();
    assert_eq!(
        (&checked.answer["note"], checked.grant),
        (&json!("bonjour"), None)
    );
    let (key, grant) = edit(Gesture::Save, values).await.unwrap().grant.unwrap();
    let grant = grant.unwrap();
    assert_eq!(
        (key.as_str(), grant.hosts.as_slice()),
        ("lieux/7", &["127.0.0.1:* http media".to_owned()][..])
    );
    assert_eq!(grant.secrets["pass"].reveal(), "secret-1");

    // Une fois retenue, l'adresse est permise et le module peut placer le mot de passe.
    let module = wanted.modules.get_mut("essai").unwrap();
    module.grants.insert(key, grant);
    bench.modules.set_config(&wanted);
    let allowed = async {
        while bench.call("http", json!(url)).await.is_err() {
            sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(10), allowed).await.unwrap();
    let seen: Value =
        serde_json::from_str(&bench.call("config", json!({})).await.unwrap()).unwrap();
    // Seulement son identifiant, jamais sa valeur.
    assert_eq!(seen["lists"]["lieux"]["7"]["pass"], "lists/lieux/7/pass");
    // La page sait seulement qu'il existe, même si le module le rend.
    let items = edit(Gesture::List, json!({})).await.unwrap().answer;
    assert_eq!(
        (&items[0]["values"]["pass"], &items[0]["secrets"]),
        (&json!(""), &json!(["pass"]))
    );
    // Laissé vide, il est gardé ; une autre adresse ne l'emporte pas.
    for (url, kept) in [(url.as_str(), true), ("http://127.0.0.2/", false)] {
        let same = json!({ "id": "7", "values": { "url": url, "pass": "" } });
        let grant = edit(Gesture::Save, same)
            .await
            .unwrap()
            .grant
            .unwrap()
            .1
            .unwrap();
        assert_eq!(grant.secrets.contains_key("pass"), kept, "{url}");
    }
    let gone = edit(Gesture::Delete, json!({ "id": "7" })).await.unwrap();
    assert_eq!(gone.grant, Some(("lieux/7".to_owned(), None)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_longue_attente_ne_bloque_pas_le_module() {
    let port = greeter(Duration::from_millis(1_800)).await;
    let mut bench = Bench::new(&config("essai", &[format!("127.0.0.1:{port}")], &[]));
    bench.until(State::Running).await;
    let url = json!(format!("http://127.0.0.1:{port}/"));
    let request = bench.call("attend", url.clone()).await.unwrap();
    // Plus long que la limite d'un appel : le module répond pourtant tout de suite.
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "1");
    bench.tile(&format!("réponse {request} 200")).await;
    for _ in 0..4 {
        bench.call("attend", url.clone()).await.unwrap();
    }
    let refused = bench.call("attend", url).await.unwrap_err();
    assert!(refused.contains("trop de demandes"), "{refused}");
    // Une adresse refusée l'est tout de suite.
    let away = bench.call("attend", json!("http://autre.ca/")).await;
    assert!(away.unwrap_err().contains("non approuvé"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_notification_porte_une_image_et_un_bouton() {
    let mut bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    bench.call("annonce", json!("voir")).await.unwrap();
    let rang = async {
        loop {
            if let Some(Event::Rang(notice)) = bench.events.recv().await {
                return notice;
            }
        }
    };
    let notice = timeout(Duration::from_secs(5), rang).await.unwrap();
    assert_eq!(notice.picture.unwrap().0.as_slice(), [0xFF, 0xD8]);
    assert_eq!(notice.buttons[0].label, "Voir");
    bench.modules.action("essai", &notice.buttons[0].id);
    bench.tile("action voir").await;
    // Sans lecteur, un média se refuse avec une phrase.
    let refused = bench
        .call("image", json!("http://a.ca/x"))
        .await
        .unwrap_err();
    assert_eq!(refused, "les médias ne sont pas disponibles");
}

/// Rend chaque requête telle qu'elle est arrivée, en-têtes compris.
async fn mirror() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = vec![0; 4_096];
            let count = stream.read(&mut head).await.unwrap_or(0);
            let mut answer = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
            answer.extend_from_slice(&head[..count]);
            // Dit, sans le secret, s'il est arrivé.
            if head.windows(9).any(|part| part == b"jeton-abc") {
                answer.extend_from_slice(b"RECU");
            }
            drop(stream.write_all(&answer).await);
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_se_sert_d_un_secret_sans_le_voir() {
    let (home, away) = (mirror().await, mirror().await);
    let hosts = [format!("127.0.0.1:{home}")];
    let bench = Bench::new(&config("essai", &hosts, &[("cle", "jeton-abc")]));
    bench.until(State::Running).await;
    let seen = bench.call("config", json!({})).await.unwrap();
    assert!(!seen.contains("jeton-abc"), "{seen}");
    let at = |port: u16, path: &str| format!("http://127.0.0.1:{port}/{path}");
    let carry = async |url: String, form: &str| {
        let args = json!({ "id": "settings/cle", "url": url, "form": form });
        bench.call("porte", args).await
    };
    // Il arrive, et le module n'en voit rien, même quand le serveur le répète.
    for (path, form) in [("x", "plain"), ("x?cle=MARQUE", "url")] {
        let answer = carry(at(home, path), form).await.unwrap();
        assert!(answer.contains("RECU"), "{answer}");
        assert!(answer.contains("Bearer •••"), "{answer}");
        assert!(!answer.contains("jeton-abc"), "{answer}");
    }
    // Une autre adresse, un identifiant deviné ou celui d'un autre : rien ne part.
    carry(at(away, "x"), "plain").await.unwrap_err();
    for id in ["settings/mot", "lists/lieux/7/pass", "0123456789abcdef"] {
        let args = json!({ "id": id, "url": at(home, "x"), "form": "plain" });
        bench.call("porte", args).await.unwrap_err();
    }
    assert!(!format!("{:?}", bench.journal.since(0)).contains("jeton-abc"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_permission_se_demande_se_refuse_et_se_retire() {
    let mut wanted = config("essai", &[], &[]);
    wanted.position = Some(Position {
        place: "Montréal".to_owned(),
        country: "CA".to_owned(),
        latitude: 45.508_84.into(),
        longitude: (-73.587_81).into(),
        address: "1, rue Test".to_owned(),
        centre: Some([45.503.into(), (-73.569).into()]),
    });
    let mut bench = Bench::new(&wanted);
    let (answers, mut answered) = mpsc::unbounded_channel();
    bench
        .modules
        .on_consent(move |module, permission, consent| {
            drop(answers.send((module.to_owned(), permission, consent)));
        });
    bench.until(State::Running).await;
    bench.call("compte", json!({})).await.unwrap();
    let asked =
        async |bench: &Bench, name: &str| bench.call("permission", json!(name)).await.unwrap();
    assert_eq!(asked(&bench, "http").await, "Access::Granted");
    assert_eq!(asked(&bench, "location").await, "Access::Undecided");
    assert_eq!(
        asked(&bench, "inventée").await,
        "Access::Denied",
        "non déclarée"
    );
    assert_eq!(asked(&bench, "licorne").await, "Access::Denied");

    // S'en servir la demande à l'écran, et l'appel est refusé d'ici là.
    let refused = bench.call("lieu", json!({})).await.unwrap_err();
    assert!(refused.contains("Denied"), "{refused}");
    let notice = async {
        loop {
            if let Some(Event::Rang(notice)) = bench.events.recv().await {
                return notice;
            }
        }
    };
    let notice = timeout(Duration::from_secs(5), notice).await.unwrap();
    assert!(notice.body.contains("Savoir où"), "{}", notice.body);
    // Un bouton inventé n'accorde rien ; le vrai ne sert qu'une fois.
    bench.modules.action("albertos", "host-permit:0000");
    bench.modules.action("albertos", &notice.buttons[0].id);
    bench.modules.action("albertos", &notice.buttons[0].id);
    let answer = timeout(Duration::from_secs(5), answered.recv()).await;
    let answer = answer.unwrap().unwrap();
    assert_eq!(
        answer,
        ("essai".to_owned(), Permission::Location, Consent::Granted)
    );
    answered.try_recv().unwrap_err();

    for (consent, expected) in [
        (
            Consent::Granted,
            Some("45.50884 -73.58781 Montréal | 1, rue Test"),
        ),
        (Consent::City, Some("45.503 -73.569 Montréal | ")),
        (Consent::Approximate, Some("45.5 -73.6  | ")),
        (Consent::Denied, None),
    ] {
        let module = wanted.modules.get_mut("essai").unwrap();
        module.permissions.insert("location".to_owned(), consent);
        bench.modules.set_config(&wanted);
        bench
            .tile(&format!("location {}", expected.is_some()))
            .await;
        let place = bench.call("lieu", json!({})).await.ok();
        assert_eq!(place.as_deref(), expected);
    }
    // Rien de tout cela ne l'a relancé, et l'usage est noté.
    assert_eq!(bench.call("compte", json!({})).await.unwrap(), "2");
    let status = &bench.modules.status()[0];
    assert!(status.uses.contains_key(&Permission::Location));
    // Le module peut l'écrire ; AlbertOS, lui, ne la répète pas.
    let entries = bench.journal.since(0);
    let given = entries.iter().filter(|entry| entry.kind == Kind::Log);
    assert!(!format!("{:?}", given.collect::<Vec<_>>()).contains("45.5"));

    // Refuser celle dont il a besoin l'arrête, et le dit.
    let module = wanted.modules.get_mut("essai").unwrap();
    module
        .permissions
        .insert("http".to_owned(), Consent::Denied);
    bench.modules.set_config(&wanted);
    bench.until(State::Failed).await;
    let error = bench.modules.status()[0].error.clone().unwrap();
    assert!(error.contains("sans la permission"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_identifiant_du_coffre_se_prete_d_un_toucher() {
    let home = mirror().await;
    let host = format!("127.0.0.1:{home}");
    let mut wanted = config("essai", std::slice::from_ref(&host), &[]);
    let module = wanted.modules.get_mut("essai").unwrap();
    module
        .permissions
        .insert("credentials".to_owned(), Consent::Granted);
    let mut bench = Bench::new(&wanted);
    bench.until(State::Running).await;
    let vault = Vault::open(&bench.folder.path()).unwrap();
    bench.modules.set_vault(vault.clone());
    let content = |secret: &str| Content {
        username: "léa".to_owned(),
        secret: Secret::new(secret),
    };
    let account = (Sort::Login, "essai", "Compte de Léa");
    let id = vault.add("", account, &content("jeton-abc")).unwrap();
    // Le coffre arrive après le premier démarrage : relancer le module.
    bench.modules.erase("essai").unwrap();
    bench.until(State::Running).await;
    // Le bon numéro ne suffit pas : il n'est pas prêté.
    let carry = json!({ "id": id, "url": format!("http://{host}/"), "form": "plain" });
    let refused = bench.call("porte", carry.clone()).await.unwrap_err();
    assert!(refused.contains("Unknown"), "{refused}");
    let refused = bench.call("demande", json!("https://*")).await.unwrap_err();
    assert!(refused.contains("Failed"), "{refused}");
    let pending = bench.call("demande", json!(host)).await.unwrap_err();
    assert!(pending.contains("Pending"), "{pending}");
    assert_eq!(bench.modules.wanting().len(), 1);
    let notice = async {
        loop {
            if let Some(Event::Rang(notice)) = bench.events.recv().await {
                return notice;
            }
        }
    };
    let notice = timeout(Duration::from_secs(5), notice).await.unwrap();
    assert!(notice.body.contains(&host), "{}", notice.body);
    assert_eq!(notice.buttons[0].label, "Utiliser « Compte de Léa »");
    bench.modules.action("albertos", &notice.buttons[0].id);
    bench.tile(&format!("compte {id}")).await;
    assert_eq!(bench.call("demande", json!(host)).await.unwrap(), id);
    assert_eq!(bench.call("rend", json!({})).await.unwrap(), id);
    let answer = bench.call("porte", carry.clone()).await.unwrap();
    assert!(
        answer.contains("RECU") && !answer.contains("jeton-abc"),
        "{answer}"
    );
    // Une adresse de plus demande un nouvel accord.
    let more = bench
        .call("demande", json!("pirate.net"))
        .await
        .unwrap_err();
    assert!(more.contains("Pending"), "{more}");
    bench.modules.refuse("essai", "compte").unwrap();

    // Retiré, il ne sert plus, et le module l'apprend.
    bench.modules.alter(&id, |vault| vault.remove(&id)).unwrap();
    bench.tile("compte rien").await;
    let gone = bench.call("porte", carry).await.unwrap_err();
    assert!(gone.contains("Unknown"), "{gone}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn les_fichiers_d_un_module_partent_avec_lui() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    let kept = bench.call("range", json!("note.txt")).await.unwrap();
    assert!(
        kept.starts_with("3 ") && kept.contains("note.txt"),
        "{kept}"
    );
    bench
        .call("range", json!("../essai.wasm"))
        .await
        .unwrap_err();
    assert_eq!(bench.modules.status()[0].used, 3);
    bench.modules.erase("essai").unwrap();
    assert_eq!(bench.modules.status()[0].used, 0);
}

/// Une tâche tourne à côté du module, se suit, s'arrête, et ne se relance jamais seule.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_tache_tourne_sans_bloquer_le_module() {
    let mut settings = config("essai", &[], &[]);
    let bench = Bench::new(&settings);
    bench.until(State::Running).await;
    let start = async |name: &str, args: &str| {
        let asked = json!({ "name": name, "args": args, "title": "Compter les moutons" });
        bench.call("tache", asked).await
    };
    // Facultative et pas encore accordée.
    assert!(start("compte", "5").await.unwrap_err().contains("Denied"));
    let module = settings.modules.get_mut("essai").unwrap();
    let wanted = module
        .permissions
        .insert("background".to_owned(), Consent::Granted);
    assert_eq!(wanted, None);
    bench.modules.set_config(&settings);
    sleep(Duration::from_millis(300)).await;
    bench.until(State::Running).await;
    let works = bench.reminders.works().clone();
    let ended = async |count: usize| {
        let wait = async {
            loop {
                let ends = bench.call("fins", json!({})).await.unwrap();
                if ends.lines().count() == count {
                    return ends;
                }
                sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(Duration::from_secs(12), wait).await.unwrap()
    };

    let id = start("compte", "2000").await.unwrap();
    let ends = ended(1).await;
    assert_eq!(ends, format!("{id} Outcome::Done 2000 étapes, 0, true"));
    assert_eq!(works.list()[0].outcome, Some(Outcome::Done));

    let id = start("compte", "").await.unwrap();
    // Une seule à la fois ; le module, lui, répond toujours.
    assert!(start("compte", "1").await.unwrap_err().contains("Busy"));
    let seen = async {
        while works.list()[0].message.is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(5), seen).await.unwrap();
    assert_eq!(works.list()[0].title, "Compter les moutons");
    assert!(works.stop(works.list()[0].id));
    assert_eq!(
        ended(2).await.lines().last().unwrap(),
        format!("{id} Outcome::Stopped ")
    );

    start("enfant", "").await.unwrap();
    assert!(ended(3).await.ends_with("Outcome::Done refusé"));

    // Celle qui n'écoute pas est arrêtée de force, sans gêner le module.
    let id = start("sourd", "").await.unwrap();
    bench
        .call("arrete", json!(id.parse::<u32>().unwrap()))
        .await
        .unwrap();
    let start_time = std::time::Instant::now();
    bench.call("fins", json!({})).await.unwrap();
    assert!(start_time.elapsed() < Duration::from_millis(500));
    assert!(ended(4).await.ends_with(&format!("{id} Outcome::Stopped ")));

    // Un réglage changé relance le module : sa tâche s'arrête, et il l'apprend une fois.
    let id = start("sourd", "").await.unwrap();
    let module = settings.modules.get_mut("essai").unwrap();
    module
        .settings
        .insert("mot".to_owned(), Secret::new("autre"));
    bench.modules.set_config(&settings);
    let lost = async {
        while works.list().iter().any(|work| work.outcome.is_none()) {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), lost).await.unwrap();
    assert_eq!(works.list()[0].outcome, Some(Outcome::Interrupted));
    settings
        .modules
        .get_mut("essai")
        .unwrap()
        .settings
        .insert("mot".to_owned(), Secret::new("encore"));
    bench.modules.set_config(&settings);
    sleep(Duration::from_millis(300)).await;
    bench.until(State::Running).await;
    assert_eq!(ended(1).await, format!("{id} Outcome::Interrupted "));
}

/// Les images d'une réponse vont au modèle, si ce sont bien de petites images.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn les_images_d_un_module_vont_au_modele() {
    let bench = Bench::new(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    let tool = bench.modules.specs(&Who::Anyone).into_iter();
    let mut tool = tool.filter(|spec| spec.name.ends_with("regarde"));
    let tool = tool.next().unwrap().name;
    let output = bench
        .modules
        .call(&Who::Anyone, &tool, &json!({}))
        .await
        .unwrap();
    assert_eq!(output.summary, "false");
    let names: Vec<&str> = output
        .images
        .iter()
        .map(|image| image.name.as_str())
        .collect();
    assert_eq!(names, ["cour"]);
    bench.modules.set_sight(true);
    assert_eq!(bench.call("regarde", json!({})).await.unwrap(), "true");
}

/// Deux personnes et un invité devant le même module : chacun a son exemplaire, et rien n'en
/// sort.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
#[expect(
    clippy::too_many_lines,
    reason = "une seule histoire, racontée dans l'ordre"
)]
async fn chacun_a_son_exemplaire() {
    let mut config = config("essai", &[], &[("mot", "maison")]);
    let own = |word: &str| Module {
        enabled: true,
        settings: BTreeMap::from([("mot".to_owned(), Secret::new(word))]),
        ..Module::default()
    };
    config.modules.insert("essai@p1".to_owned(), own("léa"));
    config.modules.insert("essai@p2".to_owned(), own("marie"));
    let mut bench = Bench::new(&config);
    let running = |count: usize| {
        let status = bench.modules.status().into_iter();
        status.filter(|one| one.state == State::Running).count() == count
    };
    while !running(3) {
        sleep(Duration::from_millis(20)).await;
    }
    let who = |id: &str, admin| Who::Person {
        id: id.to_owned(),
        admin,
    };
    let (lea, marie, paul) = (who("p1", false), who("p2", true), who("p3", false));
    let modules = bench.modules.clone();
    let call = async |who: &Who, tool: &str, args: Value| {
        let name = format!("essai__{tool}");
        let output = modules.call(who, &name, &args).await;
        output.map(|output| output.summary)
    };
    let names = |who: &Who| -> Vec<String> {
        let specs = modules.specs(who).into_iter();
        specs.map(|spec| spec.name).collect()
    };

    // Un seul jeu d'outils chacun, sous le même nom, et le bon exemplaire derrière.
    for (who, word, owner) in [
        (&lea, "léa", "Person"),
        (&marie, "marie", "Person"),
        (&paul, "maison", "House"),
    ] {
        let seen = names(who);
        assert_eq!(
            seen.iter().filter(|name| *name == "essai__config").count(),
            1
        );
        assert!(call(who, "config", json!({})).await.unwrap().contains(word));
        assert!(call(who, "pour", json!({})).await.unwrap().ends_with(owner));
    }
    // Mémoire, base et fichiers.
    let sql = |text: &str| json!(text);
    call(&lea, "compte", json!({})).await.unwrap();
    assert_eq!(call(&lea, "compte", json!({})).await.unwrap(), "2");
    assert_eq!(call(&marie, "compte", json!({})).await.unwrap(), "1");
    call(&lea, "sql", sql("CREATE TABLE prive (mot TEXT)"))
        .await
        .unwrap();
    call(&lea, "range", sql("prive.txt")).await.unwrap();
    for other in [&marie, &paul] {
        let error = call(other, "sql", sql("SELECT * FROM prive")).await;
        assert!(error.unwrap_err().message().contains("prive"));
        let files = call(other, "range", sql("autre.txt")).await.unwrap();
        assert!(!files.contains("prive.txt"), "{files}");
    }
    let home = bench.folder.0.path().join("people/p1/modules/essai");
    assert!(home.join("data.db").exists());

    // Un invité n'a rien tant qu'un administrateur ne l'a pas permis.
    assert_eq!(names(&Who::Guest), Vec::<String>::new());
    call(&Who::Guest, "config", json!({})).await.unwrap_err();
    let house = config.modules.get_mut("essai").unwrap();
    house.guest = Some(true);
    house.guest_tools.insert("sql".to_owned(), false);
    house.members = Some(["p1".to_owned()].into());
    bench.modules.set_config(&config);
    let seen = names(&Who::Guest);
    assert!(seen.contains(&"essai__config".to_owned()));
    // Fermé par la personne, puis par le conseil du module.
    for closed in ["sql", "lieu"] {
        assert!(!seen.contains(&format!("essai__{closed}")));
        call(&Who::Guest, closed, json!("SELECT 1"))
            .await
            .unwrap_err();
    }
    assert!(
        call(&Who::Guest, "config", json!({}))
            .await
            .unwrap()
            .contains("maison")
    );
    // Paul n'est plus dans la liste.
    assert_eq!(names(&paul), Vec::<String>::new());

    // Sa notification n'est qu'à elle, et ses boutons ne répondent qu'à elle.
    call(&lea, "notifie", json!("infos")).await.unwrap();
    assert_eq!(bench.reminders.list()[0].owner, "p1");
    call(&lea, "lieu", json!({})).await.unwrap_err();
    let asked = loop {
        let list = bench.reminders.list();
        if let Some(asked) = list.into_iter().find(|item| !item.buttons.is_empty()) {
            break asked;
        }
        sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(asked.owner, "p1");
    bench.modules.set_who(marie.clone());
    bench.modules.action("albertos", &asked.buttons[0].id);
    bench.outcome(false).await;
    assert!(
        bench
            .reminders
            .list()
            .iter()
            .any(|item| item.id == asked.id)
    );
    bench.modules.set_who(lea.clone());
    bench.modules.action("albertos", &asked.buttons[0].id);
    assert!(
        !bench
            .reminders
            .list()
            .iter()
            .any(|item| item.id == asked.id)
    );

    // Partie, il ne reste rien d'elle ; Marie garde tout.
    config.modules.remove("essai@p1");
    bench.modules.forget_person("p1").unwrap();
    bench.modules.set_config(&config);
    assert!(!home.exists());
    assert_eq!(call(&marie, "compte", json!({})).await.unwrap(), "2");
}
