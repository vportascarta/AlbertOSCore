//! Page servie pour vrai, jointe par un client HTTP.

use std::sync::{Arc, Mutex};

use albertos_admin::device::{Device, Request};
use albertos_admin::{Backend, new_code, serve};
use albertos_core::Error;
use albertos_core::config::{Config, Secret};
use albertos_core::conversation::Origin;
use albertos_core::journal::{Journal, Kind};
use albertos_host::Status;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use wyoming::AudioFormat;

struct Fake(Mutex<Config>, Journal);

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

    fn device(&self) -> Device {
        Device {
            version: "1.0".to_owned(),
            ..Device::default()
        }
    }

    fn request(&self, request: Request) -> Result<(), Error> {
        match request {
            Request::Check => Ok(()),
            Request::Install | Request::Restart => Err(Error::config("Rien à installer")),
        }
    }

    fn install(&self, _id: &str, _content: &[u8]) -> Result<(), Error> {
        Ok(())
    }
}

#[tokio::test]
async fn entree_lecture_et_enregistrement() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    config.llm.api_key = Secret::new("cle-1234");
    let backend = Arc::new(Fake(Mutex::new(config), Journal::default()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served: Arc<dyn Backend> = Arc::<Fake>::clone(&backend);
    tokio::spawn(serve(listener, served));
    let http = Client::new();
    let url = |path: &str| format!("{base}{path}");

    let page = http.get(url("/")).send().await.unwrap();
    assert!(page.headers().contains_key("content-security-policy"));
    for cookie in ["", "albertos=", "albertos=x"] {
        for path in [
            "/api/config",
            "/api/modules",
            "/api/device",
            "/api/journal",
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

    let clear = http.delete(url("/api/journal")).header("cookie", cookie);
    assert_eq!(clear.send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(journal("").await.len(), 0);
    let missing = get("/api/conversations/1").await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    value["llm"]["model"] = json!("");
    assert_eq!(save(&value).await, StatusCode::BAD_REQUEST);
}

#[test]
fn codes_differents() {
    let (first, second) = (new_code(), new_code());
    assert_eq!(first.reveal().len(), 8);
    assert_ne!(first, second);
}
