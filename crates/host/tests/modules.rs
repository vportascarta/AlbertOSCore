//! Modules réels dans l'hôte réel, avec des serveurs locaux.
//!
//! Compile d'abord les modules : `scripts/build-modules.sh`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{Channel, ChannelMode, Config, Module, Secret, ToolMode};
use albertos_core::database::Database;
use albertos_core::journal::{Journal, Kind};
use albertos_core::reminder::Reminders;
use albertos_core::tool::ToolProvider;
use albertos_core::widget::Widget;
use albertos_host::{Limits, Modules, State, digest};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

fn wasm(name: &str) -> PathBuf {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../modules/target/wasm32-wasip2/release"
    );
    let path = Path::new(folder)
        .join(name.replace('-', "_"))
        .with_extension("wasm");
    assert!(path.exists(), "lance scripts/build-modules.sh");
    path
}

fn config(id: &str, hosts: &[String], settings: &[(&str, &str)]) -> Config {
    let module = Module {
        enabled: true,
        hosts: hosts.to_vec(),
        settings: settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Secret::new(*value)))
            .collect(),
        approved: digest(&std::fs::read(wasm(id)).unwrap()),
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
        std::fs::copy(wasm(module), file).unwrap();
        let (sender, events) = mpsc::unbounded_channel();
        let limits = Limits {
            call: Duration::from_millis(1_500),
            restart: Duration::from_millis(50),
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
    assert_eq!(
        serde_json::from_str::<Value>(&seen).unwrap(),
        json!({ "language": "fr", "mot": "défaut" })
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
    std::fs::copy(wasm("essai"), &path).unwrap();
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
            } else {
                b"HTTP/1.1 302 Found\r\nlocation: /ok\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            };
            stream.write_all(reply).await.unwrap();
        }
    });
    tokio::spawn(async move {
        let (stream, _) = ws.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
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
#[ignore = "demande les modules compilés et Internet"]
async fn meteo_reelle() {
    let bench = Bench::with(
        "meteo",
        &config(
            "meteo",
            &[
                "api.open-meteo.com".to_owned(),
                "geocoding-api.open-meteo.com".to_owned(),
            ],
            &[("city", "Québec")],
        ),
    );
    bench.until(State::Running).await;
    let modules = &bench.modules;
    let output = modules.call("meteo__forecast", &json!({})).await;
    // Un appel réseau peut dépasser le délai court des tests : second essai.
    let output = if let Ok(output) = output {
        output
    } else {
        sleep(Duration::from_secs(1)).await;
        modules.call("meteo__forecast", &json!({})).await.unwrap()
    };
    assert_eq!(output.widgets.len(), 3);
    assert!(
        output.summary.starts_with("Québec maintenant"),
        "{}",
        output.summary
    );
    println!("{}", output.summary);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_module_suit_la_langue() {
    let settings = [("url", "http://127.0.0.1:1"), ("token", "jeton")];
    let mut config = config("home-assistant", &[], &settings);
    let bench = Bench::with("home-assistant", &config);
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
    named("Maison").await;
    "en".clone_into(&mut config.language);
    bench.modules.set_config(&config);
    named("Home").await;
    let unknown = json!({ "entity_id": "light.a", "action": "turn_on" });
    let error = bench.modules.call("home-assistant__control", &unknown);
    let error = error.await.unwrap_err();
    assert!(error.message().starts_with("Home Assistant: "), "{error}");
}

/// Côté WebSocket du faux Home Assistant.
async fn live(stream: TcpStream, states: Value, mut pushed: mpsc::Receiver<Value>) {
    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
    let hello = json!({ "type": "auth_required" });
    socket.send(hello.to_string().into()).await.unwrap();
    let auth = socket.next().await.unwrap().unwrap();
    assert!(auth.to_text().unwrap().contains("\"jeton\""));
    let ok = json!({ "type": "auth_ok" });
    socket.send(ok.to_string().into()).await.unwrap();
    let _get_states = socket.next().await.unwrap().unwrap();
    let result = json!({ "id": 1, "type": "result", "success": true, "result": states });
    socket.send(result.to_string().into()).await.unwrap();
    // Les pièces, demandées parmi des abonnements qui n'attendent pas de réponse.
    let mut left = 3;
    while left > 0 {
        let message = socket.next().await.unwrap().unwrap();
        let message: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        let list = match message["type"].as_str().unwrap() {
            "config/area_registry/list" => json!([{ "area_id": "s", "name": "Salon" }]),
            "config/device_registry/list" => json!([{ "id": "d", "area_id": "s" }]),
            "config/entity_registry/list" => {
                json!([{ "entity_id": "light.salon", "area_id": null, "device_id": "d" }])
            }
            _ => continue,
        };
        left -= 1;
        let answer =
            json!({ "id": message["id"], "type": "result", "success": true, "result": list });
        socket.send(answer.to_string().into()).await.unwrap();
    }
    while let Some(state) = pushed.recv().await {
        let event = json!({ "id": 2, "type": "event", "event": { "data": {
            "entity_id": state["entity_id"], "new_state": state } } });
        socket.send(event.to_string().into()).await.unwrap();
    }
}

/// Faux Home Assistant : états, services et direct sur un même port.
async fn home_assistant() -> (String, mpsc::UnboundedReceiver<Value>, mpsc::Sender<Value>) {
    home_assistant_at("127.0.0.1:0").await
}

async fn home_assistant_at(
    address: &str,
) -> (String, mpsc::UnboundedReceiver<Value>, mpsc::Sender<Value>) {
    let listener = TcpListener::bind(address).await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let (served, services) = mpsc::unbounded_channel();
    let (push, pushed) = mpsc::channel::<Value>(4);
    let mut pushed = Some(pushed);
    let states = json!([
        { "entity_id": "light.salon", "state": "off", "attributes": { "friendly_name": "Lampe salon" } },
        { "entity_id": "lock.entree", "state": "locked", "attributes": { "friendly_name": "Porte" } },
        { "entity_id": "sensor.secret", "state": "42", "attributes": {} },
        // Un appareil de chaque sorte : l'hôte refuse une carte mal formée.
        { "entity_id": "light.couleur", "state": "on", "attributes": { "brightness": 200,
            "supported_color_modes": ["color_temp", "hs"], "hs_color": [30, 90],
            "rgb_color": [255, 140, 25], "color_temp_kelvin": null } },
        { "entity_id": "cover.store", "state": "open", "attributes": { "device_class": "blind",
            "supported_features": 143, "current_position": 40, "current_tilt_position": 70 } },
        { "entity_id": "fan.salon", "state": "on", "attributes": { "supported_features": 7,
            "percentage": 50, "percentage_step": 25, "oscillating": true } },
        { "entity_id": "humidifier.cave", "state": "on", "attributes": { "humidity": 45,
            "current_humidity": 52, "min_humidity": 30, "max_humidity": 80 } },
        { "entity_id": "climate.salon", "state": "heat_cool", "attributes": {
            "supported_features": 2, "min_temp": 7, "max_temp": 30, "target_temp_low": 19,
            "target_temp_high": 24, "hvac_modes": ["off", "heat_cool"] } },
        { "entity_id": "media_player.tele", "state": "playing", "attributes": {
            "supported_features": 316_857, "repeat": "one", "shuffle": true } },
        { "entity_id": "vacuum.robot", "state": "docked", "attributes": { "supported_features": 9756 } },
        { "entity_id": "input_number.delai", "state": "2.5", "attributes": { "min": 0, "max": 10, "step": 0.5 } },
        { "entity_id": "select.mode", "state": "Éco", "attributes": { "options": ["Éco", "Confort"] } },
        { "entity_id": "update.routeur", "state": "on", "attributes": { "supported_features": 1,
            "installed_version": "1.2", "latest_version": "1.3" } },
        { "entity_id": "alarm_control_panel.maison", "state": "armed_home", "attributes": {
            "supported_features": 55, "code_format": null } },
    ]);
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut start = [0; 1024];
            let count = stream.peek(&mut start).await.unwrap();
            if start[..count].starts_with(b"GET /api/websocket") {
                let live = live(stream, states.clone(), pushed.take().unwrap());
                tokio::spawn(live);
                continue;
            }
            let mut buffer = vec![0; 4096];
            let count = stream.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..count]).into_owned();
            assert!(
                request
                    .to_lowercase()
                    .contains("authorization: bearer jeton")
            );
            let line = request.lines().next().unwrap().to_owned();
            let body = if line.starts_with("POST") {
                served.send(json!(line)).unwrap();
                "[]".to_owned()
            } else {
                states.to_string()
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    (host, services, push)
}

/// Au démarrage de l'appareil, les modules partent avant le réseau.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn la_tuile_revient_vite_quand_le_reseau_arrive() {
    // Un port libre, où rien n'écoute encore.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = free.local_addr().unwrap().to_string();
    drop(free);
    let url = format!("http://{host}");
    let settings = [
        ("url", url.as_str()),
        ("token", "jeton"),
        ("controllable", "light.*"),
    ];
    let mut bench = Bench::with("home-assistant", &config("home-assistant", &[], &settings));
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

    let _server = home_assistant_at(&host).await;
    let tile = async {
        loop {
            if let Some(Event::Tile { widgets, .. }) = bench.events.recv().await
                && !widgets.is_empty()
            {
                return;
            }
        }
    };
    // Bien avant la minute que ce module demande entre deux tuiles.
    timeout(Duration::from_secs(10), tile).await.unwrap();
}

fn buttons(widgets: &[Widget]) -> Vec<String> {
    let actions = widgets.iter().filter_map(|widget| match widget {
        Widget::Actions { actions, .. } => Some(actions),
        _ => None,
    });
    actions.flatten().map(|action| action.id.clone()).collect()
}

/// Une liste s'ouvre sur une carte de choix, et une mise à jour attend un accord.
async fn liste_et_mise_a_jour(bench: &mut Bench, services: &mut mpsc::UnboundedReceiver<Value>) {
    let modules = bench.modules.clone();
    modules.action("Maison", "choose:select.mode");
    let opened = async {
        while let Some(event) = bench.events.recv().await {
            if let Event::Tile { widgets, .. } = event
                && buttons(&widgets).contains(&"pick:select.mode=Confort".to_owned())
            {
                return;
            }
        }
    };
    timeout(Duration::from_secs(5), opened).await.unwrap();
    modules.action("Maison", "pick:select.mode=Confort");
    let served = timeout(Duration::from_secs(5), services.recv());
    let served = served.await.unwrap().unwrap();
    assert!(served.as_str().unwrap().contains("/select/select_option "));
    let install = json!({ "entity_id": "update.routeur", "action": "install" });
    assert_eq!(
        buttons(
            &modules
                .call("home-assistant__control", &install)
                .await
                .unwrap()
                .widgets
        )
        .len(),
        2
    );
    services.try_recv().unwrap_err();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn maison() {
    let (host, mut services, push) = home_assistant().await;
    let settings = [
        ("url", format!("http://{host}")),
        ("token", "jeton".to_owned()),
        (
            "controllable",
            "light.*, lock.*, cover.*, fan.*, humidifier.*, climate.*, media_player.*, vacuum.*, \
             input_number.*, select.*, update.*, alarm_control_panel.*"
                .to_owned(),
        ),
        // Vide : la tuile montre quand même les appareils permis.
        ("tiles", String::new()),
    ];
    let settings: Vec<(&str, &str)> = settings.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut bench = Bench::with(
        "home-assistant",
        // L'hôte vient de l'adresse saisie.
        &config("home-assistant", &[], &settings),
    );
    bench.until(State::Running).await;
    let modules = bench.modules.clone();
    let call = async |tool: &str, args: Value| {
        modules
            .call(&format!("home-assistant__{tool}"), &args)
            .await
    };

    // Une entité non permise est invisible.
    let all = call("find", json!({})).await.unwrap();
    assert!(all.summary.contains("light.salon") && !all.summary.contains("secret"));
    call(
        "control",
        json!({ "entity_id": "sensor.secret", "action": "turn_on" }),
    )
    .await
    .unwrap_err();

    let light = json!({ "entity_id": "light.salon", "action": "turn_on" });
    assert!(
        call("control", light)
            .await
            .unwrap()
            .summary
            .starts_with("Fait.")
    );
    assert!(
        services
            .recv()
            .await
            .unwrap()
            .as_str()
            .unwrap()
            .contains("/light/turn_on ")
    );

    // La serrure attend un toucher ; un bouton périmé n'ouvre rien.
    let unlock = json!({ "entity_id": "lock.entree", "action": "unlock" });
    let first = buttons(&call("control", unlock.clone()).await.unwrap().widgets);
    let second = buttons(&call("control", unlock).await.unwrap().widgets);
    modules.action("Maison", &first[0]);
    sleep(Duration::from_millis(300)).await;
    services.try_recv().unwrap_err();
    modules.action("Maison", &second[0]);
    let served = timeout(Duration::from_secs(5), services.recv())
        .await
        .unwrap();
    assert!(served.unwrap().as_str().unwrap().contains("/lock/unlock "));

    liste_et_mise_a_jour(&mut bench, &mut services).await;

    // Un changement en direct met la tuile à jour.
    push.send(json!({ "entity_id": "light.salon", "state": "on",
        "attributes": { "friendly_name": "Lampe salon" } }))
        .await
        .unwrap();
    let wait = async {
        while let Some(event) = bench.events.recv().await {
            if let Event::Tile { widgets, .. } = event
                // La demande d'accord, le salon, puis les autres appareils.
                && let [
                    Widget::Actions { .. },
                    Widget::Controls { title, groups, .. },
                    Widget::Controls { groups: others, .. },
                ] = widgets.as_slice()
                && others.len() == 12
                && title == "Salon"
                && groups[0].detail == "allumé"
                && groups[0].buttons[0].on
            {
                return;
            }
        }
    };
    timeout(Duration::from_secs(10), wait).await.unwrap();

    // Le journal montre chaque échange, sans le jeton d'accès.
    let entries = bench.journal.since(0);
    for kind in [
        Kind::Lifecycle,
        Kind::Tool,
        Kind::Http,
        Kind::Socket,
        Kind::Action,
        Kind::Tile,
    ] {
        assert!(entries.iter().any(|entry| entry.kind == kind), "{kind:?}");
    }
    assert!(
        entries
            .iter()
            .any(|entry| entry.detail.contains("\"access_token\":\"•••\""))
    );
    assert!(!format!("{entries:?}").contains("jeton"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn une_autre_version_attend_un_nouvel_accord() {
    let config = config("essai", &[], &[]);
    let bench = Bench::new(&config);
    bench.until(State::Running).await;
    // Le module « demo » prend la place du fichier approuvé.
    std::fs::copy(wasm("demo"), bench.folder.path().join("essai.wasm")).unwrap();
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
