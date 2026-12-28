//! Page servie pour vrai, jointe par un client HTTP.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use albertos_admin::device::{Device, Hardware, Load, Request, Service};
use albertos_admin::pass::{Connect, Field, Passes, Stage, Task};
use albertos_admin::store::Offered;
use albertos_admin::{Backend, Identity, Place, Supply, new_code, serve};
use albertos_core::Error;
use albertos_core::attachment::Reads;
use albertos_core::config::{Config, Position, Secret, Slot};
use albertos_core::conversation::Origin;
use albertos_core::journal::{Journal, Kind};
use albertos_core::reminder::{Action, Reminder};
use albertos_core::vault::{Content, Credential};
use albertos_core::work::Work;
use albertos_host::{Asking, Contract, Gesture, Installed, Status, Wanting};
use albertos_local::{Entry, Library};
use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use wyoming::AudioFormat;

struct Fake(Mutex<Config>, Journal, Passes, Mutex<String>);

#[async_trait]
impl Backend for Fake {
    fn config(&self) -> Config {
        self.0.lock().unwrap().clone()
    }

    fn save(&self, config: Config) -> Result<(), Error> {
        if config.llm.model.is_empty() {
            return Err(Error::config("Indique un modèle"));
        }
        *self.0.lock().unwrap() = config;
        Ok(())
    }

    fn modules(&self) -> Vec<Status> {
        Vec::new()
    }

    fn journal(&self) -> &Journal {
        &self.1
    }

    fn passes(&self) -> &Passes {
        &self.2
    }

    fn device(&self) -> Device {
        Device {
            version: "1.0".to_owned(),
            ..Device::default()
        }
    }

    fn hardware(&self) -> Hardware {
        Hardware {
            services: vec![Service {
                name: "albertos".to_owned(),
                ..Service::default()
            }],
            ..Hardware::default()
        }
    }

    fn load(&self) -> Load {
        Load {
            cores: vec![(1, 2)],
            ..Load::default()
        }
    }

    fn request(&self, request: Request) -> Result<(), Error> {
        match request {
            Request::Check => Ok(()),
            Request::Install | Request::Restart | Request::Shutdown => {
                Err(Error::config("Rien à installer"))
            }
        }
    }

    fn forget(&self) {
        self.1.conversations().clear();
    }

    fn reminders(&self) -> Vec<Reminder> {
        Vec::new()
    }

    fn reads(&self) -> BTreeMap<Slot, Reads> {
        BTreeMap::new()
    }

    async fn try_model(&self, _slot: Slot) -> Result<String, Error> {
        Ok("Il ne lit que du texte.".to_owned())
    }

    fn works(&self) -> Vec<Work> {
        Vec::new()
    }

    fn stop_work(&self, id: u64) -> Result<(), Error> {
        Err(Error::tool(format!("travail {id} inconnu")))
    }

    fn remind(&self, id: u64, action: Action) -> Result<(), Error> {
        match (id, action) {
            (1, Action::Dismiss) => Ok(()),
            _ => Err(Error::tool("aucun minuteur")),
        }
    }

    async fn install(&self, name: &str, _content: &[u8]) -> Result<Installed, Error> {
        Ok(Installed {
            id: name.to_owned(),
            updated: false,
        })
    }

    fn erase(&self, id: &str) -> Result<(), Error> {
        self.uninstall(id)
    }

    async fn edit(
        &self,
        id: &str,
        list: &str,
        gesture: Gesture,
        arguments: &Value,
    ) -> Result<Value, Error> {
        match (id, list, gesture) {
            ("albertos.google-maps", "routes", Gesture::List) => Ok(json!([{ "id": "1" }])),
            ("albertos.google-maps", "routes", Gesture::Save) => Ok(arguments.clone()),
            _ => Err(Error::tool("liste inconnue")),
        }
    }

    async fn store(&self) -> Result<Vec<Offered>, Error> {
        Ok(vec![Offered {
            id: "albertos.meteo".to_owned(),
            name: "Météo".to_owned(),
            version: "0.2.0".to_owned(),
            contract: Contract::current(),
            signed: true,
            ..Offered::default()
        }])
    }

    async fn store_image(&self, file: &str) -> Result<Vec<u8>, Error> {
        Err(Error::config(file))
    }

    async fn install_from_store(&self, id: &str) -> Result<Installed, Error> {
        if id != "albertos.meteo" {
            return Err(Error::config("Absent"));
        }
        Ok(Installed {
            id: "albertos.meteo".to_owned(),
            updated: true,
        })
    }

    fn credentials(&self) -> Vec<Credential> {
        Vec::new()
    }

    fn wanting(&self) -> Vec<Wanting> {
        Vec::new()
    }

    fn supply(&self, module: &str, need: &str, supply: Supply) -> Result<(), Error> {
        // Rend ce qui est arrivé, pour l'essai.
        Err(Error::tool(format!("{module} {need} {supply:?}")))
    }

    fn refuse(&self, _module: &str, _need: &str) -> Result<(), Error> {
        Ok(())
    }

    async fn begin_account(
        &self,
        asking: Asking,
        base: &str,
        owner: &str,
    ) -> Result<String, Error> {
        owner.clone_into(&mut self.3.lock().unwrap());
        Ok(format!("{base}/{}", asking.need))
    }

    async fn finish_account(&self, _: &str, code: &str, owner: &str) -> Result<(), Error> {
        if code == "bon" && *self.3.lock().unwrap() == owner {
            return Ok(());
        }
        Err(Error::tool("connexion inconnue"))
    }

    fn replace_credential(&self, id: &str, content: &Content) -> Result<(), Error> {
        Err(Error::tool(format!("{id} {}", content.username)))
    }

    fn remove_credential(&self, _id: &str) -> Result<(), Error> {
        Ok(())
    }

    async fn places(&self, text: &str) -> Result<Vec<Place>, Error> {
        let position = Position {
            place: text.to_owned(),
            ..Position::default()
        };
        let about = "Québec".to_owned();
        Ok(vec![Place { about, position }])
    }

    fn voices(&self) -> Vec<Entry> {
        Library::new("absent".into()).list(&self.config().local.texts)
    }

    fn install_voice(&self, id: &str) -> Result<(), Error> {
        Err(Error::config(id))
    }

    fn remove_voice(&self, _id: &str) -> Result<(), Error> {
        Ok(())
    }

    async fn add_word(&self, text: &str, _content: &[u8]) -> Result<String, Error> {
        Ok(text.to_lowercase())
    }

    fn uninstall(&self, id: &str) -> Result<(), Error> {
        match id {
            "albertos.meteo" => Ok(()),
            _ => Err(Error::tool("ce module n'est plus installé")),
        }
    }
}

/// Sert `backend` et rend de quoi le joindre.
async fn open(backend: &Arc<Fake>) -> (Client, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("https://{}", listener.local_addr().unwrap());
    let served: Arc<dyn Backend> = Arc::<Fake>::clone(backend);
    let folder = tempfile::tempdir().unwrap();
    let identity = Identity::open(folder.path()).unwrap();
    tokio::spawn(serve(listener, served, identity));
    let http = Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    (http, base)
}

#[tokio::test]
async fn trop_d_essais_font_patienter() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    let backend = Arc::new(Fake(
        Mutex::new(config),
        Journal::default(),
        Passes::default(),
        Mutex::default(),
    ));
    let (http, base) = open(&backend).await;
    let login = async |code: &str| {
        let request = http.post(format!("{base}/api/login"));
        let reply = request.json(&json!({ "code": code })).send().await;
        reply.unwrap().status()
    };
    // Une rafale ne compte que pour un essai jugé.
    let burst = futures_util::future::join_all((0..8).map(|_| login("FAUX"))).await;
    let judged = burst
        .iter()
        .filter(|status| **status == StatusCode::FORBIDDEN);
    assert_eq!(judged.count(), 1);
    for _ in 0..4 {
        assert_eq!(login("FAUX").await, StatusCode::FORBIDDEN);
    }
    assert_eq!(login("ABCD2345").await, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn un_code_qr_n_ouvre_que_sa_tache() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    let backend = Arc::new(Fake(
        Mutex::new(config),
        Journal::default(),
        Passes::default(),
        Mutex::default(),
    ));
    let (http, base) = open(&backend).await;
    let task = Task {
        title: "Clé d'API".to_owned(),
        fields: vec![Field::default()],
        ..Task::default()
    };
    let ticket = backend.passes().issue(task);
    let redeem = async || {
        let request = http.post(format!("{base}/api/pass"));
        let request = request.json(&json!({ "ticket": ticket }));
        request.send().await.unwrap()
    };
    let reply = redeem().await;
    assert_eq!(reply.status(), StatusCode::OK);
    let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(cookie.contains("HttpOnly") && cookie.contains("Path=/api/pass"));
    let cookie = cookie.split(';').next().unwrap();
    let opened: Value = reply.json().await.unwrap();
    assert_eq!(opened["title"], "Clé d'API");
    // Un second téléphone arrive trop tard.
    assert_eq!(redeem().await.status(), StatusCode::UNAUTHORIZED);
    // Ni ce cookie, ni sa valeur sous l'autre nom, n'ouvrent l'administration.
    let value = cookie.split_once('=').unwrap().1;
    for cookie in [cookie.to_owned(), format!("albertos={value}")] {
        for path in ["/api/config", "/api/credentials", "/api/modules"] {
            let request = http.get(format!("{base}{path}")).header("cookie", &cookie);
            let status = request.send().await.unwrap().status();
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path} {cookie}");
        }
    }
    let answer = async |cookie: &str, text: &str| {
        let request = http.post(format!("{base}/api/pass/answer"));
        let request = request.header("cookie", cookie);
        let request = request.json(&json!({ "answers": [text] }));
        request.send().await.unwrap().status()
    };
    assert_eq!(answer("", "cle").await, StatusCode::UNAUTHORIZED);
    assert_eq!(answer(cookie, "").await, StatusCode::BAD_REQUEST);
    assert_eq!(answer(cookie, "cle").await, StatusCode::OK);
    assert_eq!(answer(cookie, "autre").await, StatusCode::UNAUTHORIZED);
    let stage = backend.passes().look();
    assert_eq!(stage, Stage::Done(vec![Secret::new("cle")]));
}

#[tokio::test]
async fn un_telephone_ouvre_le_compte_demande_et_lui_seul() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    let backend = Arc::new(Fake(
        Mutex::new(config),
        Journal::default(),
        Passes::default(),
        Mutex::default(),
    ));
    let (http, base) = open(&backend).await;
    let asking = Asking {
        need: "mail".to_owned(),
        ..Asking::default()
    };
    let ticket = backend.passes().issue(Task {
        connect: Some(Connect {
            service: "Microsoft".to_owned(),
            asking,
        }),
        ..Task::default()
    });
    let post = async |path: &str, cookie: &str, body: Value| {
        let request = http.post(format!("{base}{path}"));
        let request = request.header("cookie", cookie).json(&body);
        request.send().await.unwrap()
    };
    let nothing = post("/api/pass/account", "", json!({})).await;
    assert_eq!(nothing.status(), StatusCode::UNAUTHORIZED);
    let reply = post("/api/pass", "", json!({ "ticket": ticket })).await;
    let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
    let cookie = cookie.split(';').next().unwrap();
    // Ce qu'il demanderait lui-même ne compte pas.
    let other = json!({ "need": "autre", "credential": "x" });
    let reply = post("/api/pass/account", cookie, other.clone()).await;
    let opened: Value = reply.json().await.unwrap();
    assert_eq!(opened["url"], format!("{base}/mail"));
    let refused = post("/api/accounts", cookie, other).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let back = |code: &str| json!({ "state": "x", "code": code });
    let stranger = post("/api/account", "albertos-pass=autre", back("bon")).await;
    assert_eq!(stranger.status(), StatusCode::UNAUTHORIZED);
    let wrong = post("/api/account", cookie, back("mauvais")).await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    assert_eq!(backend.passes().look(), Stage::Linked);
    let done = post("/api/account", cookie, back("bon")).await;
    assert_eq!(done.status(), StatusCode::OK);
    assert_eq!(backend.passes().look(), Stage::Done(vec![]));
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "un seul parcours, du début à la fin")]
async fn entree_lecture_et_enregistrement() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    config.llm.api_key = Secret::new("cle-1234");
    let backend = Arc::new(Fake(
        Mutex::new(config),
        Journal::default(),
        Passes::default(),
        Mutex::default(),
    ));
    let (http, base) = open(&backend).await;
    // Sans chiffrement, on est renvoyé vers la bonne adresse.
    let plain = http
        .get(base.replace("https", "http"))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(plain.headers()["location"], format!("{base}/"));
    let url = |path: &str| format!("{base}{path}");

    let page = http.get(url("/")).send().await.unwrap();
    assert!(page.headers().contains_key("content-security-policy"));
    for cookie in ["", "albertos=", "albertos=x"] {
        for path in [
            "/api/config",
            "/api/menu",
            "/api/modules",
            "/api/device",
            "/api/hardware",
            "/api/hardware/load",
            "/api/store",
            "/api/reminders",
            "/api/journal",
            "/api/journal/search?text=a",
            "/api/conversations",
            "/api/conversations/1",
            "/api/conversations/1/sound",
        ] {
            let reply = http
                .get(url(path))
                .header("cookie", cookie)
                .send()
                .await
                .unwrap();
            assert_eq!(reply.status(), StatusCode::UNAUTHORIZED, "{path} {cookie}");
        }
    }
    let login = async |code: &str| {
        let request = http.post(url("/api/login")).json(&json!({ "code": code }));
        request.send().await.unwrap()
    };
    assert_eq!(login("FAUX").await.status(), StatusCode::FORBIDDEN);
    let reply = login(" abcd2345 ").await;
    let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let cookie = cookie.split(';').next().unwrap();

    let reply = http
        .get(url("/api/config"))
        .header("cookie", cookie)
        .send()
        .await
        .unwrap();
    let mut value: Value = reply.json().await.unwrap();
    assert!(!value.to_string().contains("1234"));
    value["language"] = json!("en");
    let save = async |value: &Value| {
        let request = http.put(url("/api/config")).header("cookie", cookie);
        request.json(value).send().await.unwrap().status()
    };
    assert_eq!(save(&value).await, StatusCode::OK);
    assert_eq!(backend.config().language, "en");
    // Les textes suivent, et se lisent même avant l'entrée.
    let texts = async || {
        let reply = http.get(url("/lang.js")).send().await.unwrap();
        reply.text().await.unwrap()
    };
    let english = texts().await;
    assert!(english.starts_with("export const language = \"en\";"));
    assert!(english.contains("\"Enregistrer\":\"Save\""), "{english}");
    backend.0.lock().unwrap().language = "fr".to_owned();
    let french = texts().await;
    assert!(french.contains("\"Enregistrer\":\"Enregistrer\""));
    // Le choix offert vient des dossiers de `lang/`.
    assert!(french.contains("[\"en\",\"English\"]"));
    assert_eq!(backend.config().llm.api_key.reveal(), "cle-1234");
    let recorder = backend.journal().recorder("maison", []);
    recorder.record(Kind::Tool, "un", "", false, None);
    recorder.record(Kind::Tool, "deux", "", true, None);
    let journal = async |query: &str| -> Vec<Value> {
        let request = http.get(url(&format!("/api/journal{query}")));
        let reply = request.header("cookie", cookie).send().await.unwrap();
        reply.json().await.unwrap()
    };
    assert_eq!(journal("").await.len(), 2);
    assert_eq!(journal("?after=1").await[0]["summary"], "deux");
    let trace = backend.journal().conversations().begin(Origin::Text);
    trace.request("Bonjour");
    trace.hear(AudioFormat::MIC, &[0; 4]);
    trace.finish(None);
    let get = async |path: &str| {
        let request = http.get(url(path)).header("cookie", cookie);
        request.send().await.unwrap()
    };
    let device: Value = get("/api/device").await.json().await.unwrap();
    assert_eq!(device["mode"], "app");
    let menu: Vec<Value> = get("/api/menu").await.json().await.unwrap();
    assert_eq!(menu[0]["pages"][0]["id"], "modele");
    assert!(menu[0]["icon"]["stroke"].is_string());
    let list: Vec<Value> = get("/api/conversations").await.json().await.unwrap();
    assert_eq!(list[0]["request"], "Bonjour");
    let sound = get("/api/conversations/1/sound").await;
    assert_eq!(sound.headers()["content-type"], "audio/wav");
    let missing = get("/api/conversations/9").await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let device: Value = get("/api/device").await.json().await.unwrap();
    assert_eq!(device["version"], "1.0");
    assert_eq!(device["update"]["step"], "idle");
    let ask = async |request: &str, cookie: &str| {
        let request = http.post(url(&format!("/api/device/{request}")));
        let reply = request.header("cookie", cookie).send().await.unwrap();
        reply.status()
    };
    assert_eq!(ask("check", cookie).await, StatusCode::OK);
    assert_eq!(ask("check", "").await, StatusCode::UNAUTHORIZED);
    assert_eq!(ask("install", cookie).await, StatusCode::BAD_REQUEST);
    assert_eq!(ask("format", cookie).await, StatusCode::BAD_REQUEST);

    assert_eq!(get("/api/reminders").await.status(), 200);
    for (id, status) in [(1, 200), (2, 400)] {
        let cancel = http.delete(url(&format!("/api/reminders/{id}")));
        let answer = cancel.header("cookie", cookie).send().await.unwrap();
        assert_eq!(answer.status(), status);
    }
    // Le point d'un identifiant passe dans l'adresse ; sans entrée, rien ne se retire.
    let module = |id: &str| http.delete(url(&format!("/api/modules/{id}")));
    let refused = module("albertos.meteo").send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for (id, expected) in [("albertos.meteo", 200), ("autre", 400)] {
        let reply = module(id).header("cookie", cookie).send().await.unwrap();
        assert_eq!(reply.status(), expected, "{id}");
    }
    // Les listes d'un module passent telles quelles, une fois entré.
    let lists = "/api/modules/albertos.google-maps/lists/routes";
    let refused = http.get(url(lists)).send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let items: Value = get(lists).await.json().await.unwrap();
    assert_eq!(items, json!([{ "id": "1" }]));
    for (gesture, expected) in [("save", 200), ("check", 400), ("inconnu", 404)] {
        let change = http.post(url(&format!("{lists}/{gesture}")));
        let change = change.json(&json!({ "values": { "name": "Travail" } }));
        let reply = change.header("cookie", cookie).send().await.unwrap();
        assert_eq!(reply.status(), expected, "{gesture}");
    }

    let erase = |id: &str| http.delete(url(&format!("/api/modules/{id}/data")));
    let refused = erase("albertos.meteo").send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for (id, expected) in [("albertos.meteo", 200), ("autre", 400)] {
        let reply = erase(id).header("cookie", cookie).send().await.unwrap();
        assert_eq!(reply.status(), expected, "{id}");
    }
    let offered: Value = get("/api/store").await.json().await.unwrap();
    assert_eq!(offered[0]["version"], "0.2.0");
    assert_eq!(offered[0]["contract"]["support"], "supported");
    let install = |id: &str| http.post(url(&format!("/api/store/{id}")));
    let refused = install("albertos.meteo").send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for (id, expected) in [("albertos.meteo", 200), ("autre", 400)] {
        let reply = install(id).header("cookie", cookie).send().await.unwrap();
        assert_eq!(reply.status(), expected, "{id}");
    }
    let clear = http.delete(url("/api/journal")).header("cookie", cookie);
    assert_eq!(clear.send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(journal("").await.len(), 0);
    let missing = get("/api/conversations/1").await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    value["llm"]["model"] = json!("");
    assert_eq!(save(&value).await, StatusCode::BAD_REQUEST);

    // Changer le code ferme les sessions ouvertes avec l'ancien.
    backend.0.lock().unwrap().admin.code = Secret::new("nouveau7");
    assert_eq!(get("/api/config").await.status(), StatusCode::UNAUTHORIZED);
    // La casse du code choisi ne compte pas.
    let reply = login("Nouveau7").await;
    let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
    let post = |path: &str| http.post(url(path)).header("cookie", &cookie);
    assert_eq!(
        post("/api/logout").send().await.unwrap().status(),
        StatusCode::OK
    );
    let after = post("/api/logout").send().await.unwrap();
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn codes_differents() {
    let (first, second) = (new_code(), new_code());
    assert_eq!(first.reveal().len(), 8);
    assert_ne!(first, second);
}
