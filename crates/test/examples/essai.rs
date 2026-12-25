//! Module fautif : chaque outil éprouve une limite de l'hôte.

#[allow(clippy::pedantic, reason = "code généré")]
mod bindings {
    wit_bindgen::generate!({ path: "../../wit", world: "module" });
}

use std::cell::{Cell, RefCell};

use bindings::{Guest, Reply};

thread_local! {
    static CONFIG: RefCell<String> = const { RefCell::new(String::new()) };
    static CALLS: Cell<u32> = const { Cell::new(0) };
    static HEARD: RefCell<String> = const { RefCell::new(String::new()) };
}

struct Essai;

fn tool(name: &str) -> String {
    format!(r#"{{"name":"{name}","description":"Essai","parameters":{{"type":"object"}}}}"#)
}

impl Guest for Essai {
    fn describe() -> String {
        let tools = [
            "compte", "config", "http", "ws", "boucle", "memoire", "panique", "fichier", "notifie",
        ]
        .map(tool)
        .join(",");
        format!(
            r#"{{"id":"albertos.essai","name":{{"fr":"Essai","en":"Trial"}},"settings":[{{"key":"mot","label":"Mot","default":"défaut"}},{{"key":"source","label":"Source","kind":"url"}}],"channels":[{{"name":"infos"}}],"tools":[{tools}]}}"#
        )
    }

    fn configure(config: String) -> Result<(), String> {
        if config.contains("refuse") {
            return Err("réglage refusé".to_owned());
        }
        CONFIG.set(config);
        Ok(())
    }

    fn call(tool: String, args: String) -> Result<Reply, String> {
        let summary = match tool.as_str() {
            "compte" => {
                CALLS.set(CALLS.get() + 1);
                CALLS.get().to_string()
            }
            "config" => CONFIG.with_borrow(Clone::clone),
            "http" => bindings::http_request("GET", args.trim_matches('"'), &[], None)?,
            "ws" => {
                let url = args.trim_matches('"');
                let socket = bindings::ws_connect(url)?;
                bindings::ws_send(socket, "bonjour")?;
                socket.to_string()
            }
            "boucle" => loop {
                std::hint::black_box(());
            },
            "memoire" => {
                let hog = vec![1_u8; 600 * 1024 * 1024];
                std::hint::black_box(&hog).len().to_string()
            }
            "notifie" => {
                bindings::notify(args.trim_matches('"'), "1", "Titre", "Texte")?;
                String::new()
            }
            "panique" => panic!("volontaire"),
            "fichier" => std::fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?,
            _ => return Err("inconnu".to_owned()),
        };
        Ok(Reply {
            summary,
            widgets: String::new(),
        })
    }

    fn refresh() -> Result<String, String> {
        // Avec une source, la tuile a besoin du réseau.
        let source = CONFIG.with_borrow(|config| {
            let (_, rest) = config.split_once(r#""source":""#)?;
            Some(rest.split_once('"')?.0.to_owned())
        });
        if let Some(source) = source.filter(|source| !source.is_empty()) {
            HEARD.set(bindings::http_request("GET", &source, &[], None)?);
        }
        let heard = HEARD.with_borrow(Clone::clone);
        Ok(format!(r#"[{{"type":"text","body":"tuile {heard}"}}]"#))
    }

    fn on_action(id: String) -> Result<(), String> {
        HEARD.set(format!("action {id}"));
        Ok(())
    }

    fn on_message(_socket: u32, message: String) -> bool {
        HEARD.set(message);
        true
    }

    fn on_close(_socket: u32) {
        HEARD.set("fermé".to_owned());
    }
}

bindings::export!(Essai with_types_in bindings);
