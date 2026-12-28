//! Comptes en ligne : deux modules réels, un faux serveur `OpenID Connect`.
//!
//! Compile d'abord les modules : `scripts/build-modules.sh`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use albertos_core::Event;
use albertos_core::config::{Config, Consent, Module, OpenId, Secret};
use albertos_core::database::Database;
use albertos_core::journal::Journal;
use albertos_core::people::Who;
use albertos_core::reminder::Reminders;
use albertos_core::tool::ToolProvider;
use albertos_core::vault::Vault;
use albertos_host::{Accounts, Asking, Limits, Modules, State, Wanting, digest};
use aws_lc_rs::digest::{SHA256, digest as hash};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use url::Url;

/// Ce que retient le faux serveur.
#[derive(Default)]
struct Told {
    /// Codes donnés au navigateur : preuve attendue, `nonce` et droits.
    codes: BTreeMap<String, (String, String, String)>,
    /// Jeton de renouvellement en vigueur ; chacun ne sert qu'une fois.
    refresh: String,
    /// Droits du compte.
    scopes: BTreeSet<String>,
    /// Jetons d'accès, avec leurs droits.
    access: BTreeMap<String, String>,
    subject: String,
    count: u32,
    /// Durée annoncée des jetons.
    life: u32,
    revoked: Vec<String>,
}

type Memory = Arc<Mutex<Told>>;

impl Told {
    fn issue(&mut self, scope: &str) -> Value {
        self.count += 1;
        let access = format!("acces-secret-{}", self.count);
        self.refresh = format!("renouvelle-{}", self.count);
        self.access.insert(access.clone(), scope.to_owned());
        json!({ "access_token": access, "refresh_token": self.refresh,
                "expires_in": self.life, "scope": scope, "token_type": "Bearer" })
    }

    fn token(&mut self, base: &str, fields: &BTreeMap<String, String>) -> (u16, Value) {
        let refused = (400, json!({ "error": "invalid_grant" }));
        if fields.get("client_id").map(String::as_str) != Some("albertos-essai") {
            return (401, json!({ "error": "invalid_client" }));
        }
        if fields["grant_type"] == "refresh_token" {
            let scope = fields.get("scope").cloned().unwrap_or_default();
            let known = scope.split(' ').all(|one| self.scopes.contains(one));
            if fields["refresh_token"] != self.refresh || !known {
                return refused;
            }
            return (200, self.issue(&scope));
        }
        let Some((proof, nonce, scope)) = self.codes.remove(&fields["code"]) else {
            return refused;
        };
        let given = hash(&SHA256, fields["code_verifier"].as_bytes());
        if URL_SAFE_NO_PAD.encode(given) != proof {
            return refused;
        }
        self.scopes = scope.split(' ').map(str::to_owned).collect();
        let mut answer = self.issue(&scope);
        let claims = json!({ "iss": base, "aud": "albertos-essai", "nonce": nonce,
                             "sub": self.subject, "email": "lea@exemple.ca" });
        let body = URL_SAFE_NO_PAD.encode(claims.to_string());
        answer["id_token"] = json!(format!("e30.{body}.x"));
        (200, answer)
    }
}

async fn answer(mut stream: TcpStream, memory: Memory, base: String) {
    let mut bytes = Vec::new();
    let mut part = [0; 4096];
    let request = loop {
        let count = stream.read(&mut part).await.unwrap_or(0);
        bytes.extend_from_slice(&part[..count]);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .strip_prefix("content-length: ")?
                        .parse()
                        .ok()
                })
                .unwrap_or(0);
            if body.len() >= length {
                break (head.to_owned(), body.to_owned());
            }
        }
        if count == 0 {
            return;
        }
    };
    let (head, body) = request;
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let fields: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let (status, answer) = {
        let mut told = memory.lock().unwrap();
        match path.as_str() {
            "/.well-known/openid-configuration" => (
                200,
                json!({ "issuer": base, "authorization_endpoint": format!("{base}/ouvre"),
                        "token_endpoint": format!("{base}/jeton"),
                        "revocation_endpoint": format!("{base}/retire") }),
            ),
            "/jeton" => told.token(&base, &fields),
            "/retire" => {
                told.revoked.push(fields["token"].clone());
                (200, json!({}))
            }
            // Dit avec quels droits on vient, et répète le jeton pour tenter le module.
            _ => {
                let bearer = head.lines().find_map(|line| {
                    let (name, value) = line.split_once(": ")?;
                    let is = name.eq_ignore_ascii_case("authorization");
                    is.then(|| value.trim_start_matches("Bearer ").to_owned())
                });
                let bearer = bearer.unwrap_or_default();
                match told.access.get(&bearer) {
                    Some(scope) => (200, json!({ "droits": scope, "jeton": bearer })),
                    None => (401, json!({ "error": "jeton" })),
                }
            }
        }
    };
    let answer = answer.to_string();
    let reply = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{answer}",
        answer.len()
    );
    drop(stream.write_all(reply.as_bytes()).await);
}

async fn service() -> (Memory, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let memory = Memory::default();
    {
        let mut told = memory.lock().unwrap();
        told.life = 3600;
        "numero-de-lea".clone_into(&mut told.subject);
    };
    let (kept, base) = (Arc::clone(&memory), format!("http://{host}"));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(answer(stream, Arc::clone(&kept), base.clone()));
        }
    });
    (memory, host)
}

struct Bench {
    modules: Modules,
    accounts: Accounts,
    vault: Vault,
    memory: Memory,
    host: String,
    events: mpsc::UnboundedReceiver<Event>,
    _folder: tempfile::TempDir,
}

/// Module qui lit les courriels, et module qui lit l'agenda.
const MODULES: [(&str, &str); 2] = [("courriel", "mail"), ("agenda", "agenda")];
const DEVICE: &str = "https://192.168.1.42:8080";

impl Bench {
    async fn new() -> Self {
        let (memory, host) = service().await;
        let folder = tempfile::tempdir().unwrap();
        let wasm = std::fs::read(albertos_test::module("essai")).unwrap();
        let mut config = Config::default();
        config.accounts.server = OpenId {
            name: "Maison".to_owned(),
            issuer: format!("http://{host}"),
            client: "albertos-essai".to_owned(),
            secret: Secret::default(),
        };
        for (name, _) in MODULES {
            std::fs::write(folder.path().join(format!("{name}.wasm")), &wasm).unwrap();
            let module = Module {
                enabled: true,
                hosts: vec![host.clone()],
                approved: digest(&wasm),
                permissions: [("credentials".to_owned(), Consent::Granted)].into(),
                ..Module::default()
            };
            config.modules.insert(name.to_owned(), module);
        }
        let (sender, events) = mpsc::unbounded_channel();
        let database = Database::open(&folder.path().join("history.db")).unwrap();
        let reminders = Reminders::open(database, sender.clone()).unwrap();
        let journal = Journal::default();
        let limits = Limits {
            call: Duration::from_secs(5),
            restart: Duration::from_millis(50),
            network: Duration::from_secs(2),
        };
        let modules =
            Modules::new(folder.path(), &config, limits, sender, &journal, reminders).unwrap();
        let vault = Vault::open(folder.path()).unwrap();
        let accounts = Accounts::new(vault.clone(), &config).unwrap();
        modules.set_vault(vault.clone());
        modules.set_accounts(accounts.clone());
        let watched = modules.clone();
        tokio::spawn(async move { watched.watch().await });
        let running = async {
            while modules
                .status()
                .iter()
                .filter(|one| one.state == State::Running)
                .count()
                < 2
            {
                sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(Duration::from_secs(20), running).await.unwrap();
        Self {
            modules,
            accounts,
            vault,
            memory,
            host,
            events,
            _folder: folder,
        }
    }

    async fn call(&self, module: &str, tool: &str, args: Value) -> Result<String, String> {
        let done = self
            .modules
            .call(&Who::Anyone, &format!("{module}__{tool}"), &args)
            .await;
        done.map(|done| done.summary)
            .map_err(|error| error.message().to_owned())
    }

    async fn ask(&self, module: &str, scope: &str) -> Result<String, String> {
        let need = format!("compte|{}|{scope}", self.host);
        self.call(module, "demande", json!(need)).await
    }

    /// Lit chez le service avec le compte `id`, et rend les droits qu'il a vus.
    async fn read(&self, module: &str, id: &str) -> Result<String, String> {
        let url = format!("http://{}/lis", self.host);
        let args = json!({ "id": id, "url": url, "form": "plain" });
        let answer = self.call(module, "porte", args).await?;
        assert!(!answer.contains("acces-secret"), "{answer}");
        let answer: Value = serde_json::from_str(&answer).unwrap();
        Ok(answer["droits"].as_str().unwrap().to_owned())
    }

    fn wanting(&self, module: &str) -> Wanting {
        let mut all = self.modules.wanting().into_iter();
        all.find(|one| one.module == module).unwrap()
    }

    /// Ce que fait la personne dans son navigateur : ouvrir la page, accepter, revenir.
    async fn browse(&self, asking: Asking, wanting: Option<&Wanting>) -> (String, String) {
        let need = wanting.map(|wanting| &wanting.need);
        let begun = self.accounts.begin(asking, need, DEVICE, "téléphone").await;
        let url = Url::parse(&begun.unwrap()).unwrap();
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["redirect_uri"], format!("{DEVICE}/compte"));
        let scopes = query["scope"].split(' ');
        let scopes = scopes.filter(|scope| ["mail", "agenda"].contains(scope));
        let scopes = scopes.collect::<Vec<_>>().join(" ");
        let code = format!(
            "code-{}",
            query["state"].len() + self.vault.list("").unwrap().len()
        );
        let proof = query["code_challenge"].clone();
        let kept = (proof, query["nonce"].clone(), scopes);
        self.memory.lock().unwrap().codes.insert(code.clone(), kept);
        (query["state"].clone(), code)
    }
}

fn asking(wanting: &Wanting, credential: &str) -> Asking {
    Asking {
        module: wanting.module.clone(),
        need: wanting.need.name.clone(),
        credential: credential.to_owned(),
        person: String::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn deux_modules_partagent_un_compte_avec_chacun_ses_droits() {
    let bench = Bench::new().await;
    assert!(
        bench
            .ask("courriel", "mail")
            .await
            .unwrap_err()
            .contains("Pending")
    );
    let wanting = bench.wanting("courriel");
    let (state, code) = bench.browse(asking(&wanting, ""), Some(&wanting)).await;
    // Un autre navigateur ne peut pas finir ce que celui-ci a commencé.
    bench
        .accounts
        .finish(&state, &code, "pirate")
        .await
        .unwrap_err();
    bench
        .accounts
        .finish("inventé", &code, "téléphone")
        .await
        .unwrap_err();
    let linked = bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap();
    // Une réponse ne sert qu'une fois.
    bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap_err();
    bench.modules.linked(&linked).unwrap();
    let id = linked.credential;
    assert_eq!(bench.vault.list("").unwrap()[0].label, "lea@exemple.ca");
    assert_eq!(bench.ask("courriel", "mail").await.unwrap(), id);
    assert_eq!(bench.read("courriel", &id).await.unwrap(), "mail");

    // L'agenda ne profite pas du compte : le numéro ne suffit pas, et il faut un droit de plus.
    assert!(
        bench
            .read("agenda", &id)
            .await
            .unwrap_err()
            .contains("Unknown")
    );
    assert!(
        bench
            .ask("agenda", "agenda")
            .await
            .unwrap_err()
            .contains("Pending")
    );
    let wanting = bench.wanting("agenda");
    bench.modules.lend("agenda", "agenda", &id).unwrap_err();
    let (state, code) = bench.browse(asking(&wanting, &id), Some(&wanting)).await;
    let linked = bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap();
    bench.modules.linked(&linked).unwrap();
    // Relié de nouveau sans ses anciens droits, il couperait l'autre module.
    let (state, code) = bench.browse(asking(&wanting, ""), Some(&wanting)).await;
    let narrower = bench.accounts.finish(&state, &code, "téléphone").await;
    assert!(narrower.unwrap_err().message().contains("lea@exemple.ca"));
    let (state, code) = bench.browse(asking(&wanting, &id), Some(&wanting)).await;
    let linked = bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap();
    assert_eq!(linked.credential, id, "le même compte, élargi");
    assert_eq!(bench.vault.list("").unwrap().len(), 1);
    // Chacun ses droits, avec le même compte.
    assert_eq!(bench.read("agenda", &id).await.unwrap(), "agenda");
    assert_eq!(bench.read("courriel", &id).await.unwrap(), "mail");

    // Retirer l'un laisse l'autre connecté.
    bench.vault.forget("courriel").unwrap();
    assert!(
        bench
            .read("courriel", &id)
            .await
            .unwrap_err()
            .contains("Unknown")
    );
    assert_eq!(bench.read("agenda", &id).await.unwrap(), "agenda");

    // Supprimé, le compte est aussi coupé chez le service.
    bench.accounts.revoke(&id).await;
    assert_eq!(bench.memory.lock().unwrap().revoked.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande les modules compilés"]
async fn un_compte_se_renouvelle_seul_puis_se_reconnecte() {
    let mut bench = Bench::new().await;
    // Des jetons qui expirent aussitôt : chaque requête en demande un neuf.
    bench.memory.lock().unwrap().life = 1;
    bench.ask("courriel", "mail").await.unwrap_err();
    let wanting = bench.wanting("courriel");
    let (state, code) = bench.browse(asking(&wanting, ""), Some(&wanting)).await;
    let linked = bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap();
    bench.modules.linked(&linked).unwrap();
    let id = linked.credential;
    for _ in 0..3 {
        assert_eq!(bench.read("courriel", &id).await.unwrap(), "mail");
    }
    assert_eq!(bench.memory.lock().unwrap().count, 4);

    // Accès coupé chez le service : le module l'apprend, et la personne est prévenue.
    "autre".clone_into(&mut bench.memory.lock().unwrap().refresh);
    let lost = bench.read("courriel", &id).await.unwrap_err();
    assert!(lost.contains("Expired"), "{lost}");
    assert!(!bench.vault.list("").unwrap()[0].ready);
    let notice = async {
        loop {
            if let Some(Event::Rang(notice)) = bench.events.recv().await
                && notice.body.contains("Reconnecte-le")
            {
                return notice;
            }
        }
    };
    let notice = timeout(Duration::from_secs(5), notice).await.unwrap();
    assert!(notice.title.contains("lea@exemple.ca"), "{}", notice.title);

    // Un autre compte ne prend pas sa place en douce.
    let again = Asking {
        credential: id.clone(),
        ..Asking::default()
    };
    "quelqu-un-d-autre".clone_into(&mut bench.memory.lock().unwrap().subject);
    let (state, code) = bench.browse(again.clone(), None).await;
    let other = bench.accounts.finish(&state, &code, "téléphone").await;
    assert!(other.unwrap_err().message().contains("lea@exemple.ca"));
    "numero-de-lea".clone_into(&mut bench.memory.lock().unwrap().subject);
    let (state, code) = bench.browse(again, None).await;
    let linked = bench
        .accounts
        .finish(&state, &code, "téléphone")
        .await
        .unwrap();
    bench.modules.linked(&linked).unwrap();
    assert_eq!(bench.read("courriel", &id).await.unwrap(), "mail");
}
