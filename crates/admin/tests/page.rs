//! Page servie pour vrai, jointe par un client HTTP.

use std::sync::{Arc, Mutex};

use albertos_admin::{Backend, new_code, serve};
use albertos_core::Error;
use albertos_core::config::{Config, Secret};
use albertos_host::Status;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::net::TcpListener;

struct Fake(Mutex<Config>);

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

    fn install(&self, _id: &str, _content: &[u8]) -> Result<(), Error> {
        Ok(())
    }
}

#[tokio::test]
async fn entree_lecture_et_enregistrement() {
    let mut config = Config::default();
    config.admin.code = Secret::new("ABCD2345");
    config.llm.api_key = Secret::new("cle-1234");
    let backend = Arc::new(Fake(Mutex::new(config)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served: Arc<dyn Backend> = Arc::<Fake>::clone(&backend);
    tokio::spawn(serve(listener, served));
    let http = Client::new();
    let url = |path: &str| format!("{base}{path}");

    let page = http.get(url("/")).send().await.unwrap();
    assert!(page.headers().contains_key("content-security-policy"));
    for cookie in ["", "albertos=", "albertos=x"] {
        for path in ["/api/config", "/api/modules"] {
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
    value["llm"]["model"] = json!("");
    assert_eq!(save(&value).await, StatusCode::BAD_REQUEST);
}

#[test]
fn codes_differents() {
    let (first, second) = (new_code(), new_code());
    assert_eq!(first.reveal().len(), 8);
    assert_ne!(first, second);
}
