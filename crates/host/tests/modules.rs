//! Modules réels dans l'hôte réel, avec des serveurs locaux.
//!
//! Compile d'abord les modules : `scripts/build-modules.sh`.

use std::collections::BTreeMap;
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{Channel, ChannelMode, Config, Module, Secret, ToolMode};
use albertos_core::database::Database;
use albertos_core::journal::{Journal, Kind};
use albertos_core::reminder::Reminders;
use albertos_core::theme::find;
use albertos_core::tool::ToolProvider;
use albertos_core::widget::Widget;
use albertos_host::{Gesture, Limits, Modules, State, digest};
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

struct Bench {
    folder: tempfile::TempDir,
    modules: Modules,
    journal: Journal,
    events: mpsc::UnboundedReceiver<Event>,
}

impl Bench {
    fn new(config: &Config) -> Self {
        Self::with("essai", config)
    }

    fn with(module: &str, config: &Config) -> Self {
        let folder = tempfile::tempdir().unwrap();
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
        let modules =
            Modules::new(folder.path(), config, limits, sender, &journal, reminders).unwrap();
        let watched = modules.clone();
        tokio::spawn(async move { watched.watch().await });
        Self {
            folder,
            modules,
            journal,
            events,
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
        let result = self.modules.call(&format!("essai__{tool}"), &args).await;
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
    assert_eq!(bench.modules.specs(), []);
    assert_eq!(
        bench.modules.status()[0].manifest.as_ref().unwrap().name,
        "Essai"
    );

    bench.modules.set_config(&config("essai", &[], &[]));
    bench.until(State::Running).await;
    assert!(
        bench
            .modules
            .specs()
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
    assert_eq!(
        seen,
        json!({ "language": "fr", "lists": {}, "mot": "défaut", "source": "" })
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
                let offered = bench.modules.specs();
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
    assert_eq!(bench.modules.specs(), []);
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
    let specs = bench.modules.specs();
    assert!(!specs.iter().any(|spec| spec.name == "essai__http"));
    bench.call("http", json!("http://x")).await.unwrap_err();

    let output = bench
        .modules
        .call("essai__compte", &json!({ "combien": 3 }))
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
        let output = bench.modules.call("essai__compte", &arguments).await;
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
            .specs()
            .iter()
            .any(|spec| spec.name.contains("mots"))
    );
    let forged = bench.modules.call("essai__@mots/list", &json!({})).await;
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
    assert!(bench.modules.specs().iter().any(|spec| spec.name == tool));
    let counted = bench.modules.call(tool, &json!({})).await.unwrap();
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
        ("1.0.0-beta.2", true),
        ("1.0.0-beta.3", false),
        ("1.0.0", false),
    ] {
        let mut linker = Linker::<Later>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).unwrap();
        for (name, item) in component.component_type().imports(&engine) {
            let (Some(interface), ComponentItem::ComponentInstance(instance)) =
                (name.strip_suffix("@1.0.0-beta.2"), item.ty)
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

    // Une fois retenue, l'adresse est permise et le module reçoit le mot de passe.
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
    assert_eq!(seen["lists"]["lieux"]["7"]["pass"], "secret-1");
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
