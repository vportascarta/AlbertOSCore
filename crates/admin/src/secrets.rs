use std::collections::BTreeSet;

use albertos_core::Error;
use albertos_core::config::{Config, Module};
use albertos_core::people::{Who, owner_of};
use albertos_host::{SettingKind, Status, host_of};
use albertos_i18n::tr;
use serde_json::{Map, Value, json};

/// Ce que `who` peut lire de la configuration : un administrateur, tout sauf ce qui est à un
/// autre ; un membre, seulement ce qui est à lui.
pub(crate) fn seen(config: &Config, who: &Who) -> Config {
    let mut seen = if who.is_admin() {
        config.clone()
    } else {
        // Le reste garde ses valeurs de départ : la page n'en montre rien.
        let mut seen = Config {
            language: config.language.clone(),
            ..Config::default()
        };
        seen.display.pages.clone_from(&config.display.pages);
        seen.display.hidden.clone_from(&config.display.hidden);
        for (id, module) in &config.modules {
            let shown = if owner_of(id).is_empty() {
                Module {
                    enabled: module.enabled,
                    approved: module.approved.clone(),
                    ..Module::default()
                }
            } else {
                module.clone()
            };
            seen.modules.insert(id.clone(), shown);
        }
        seen
    };
    seen.display.pages.retain(|page| who.sees(&page.owner));
    seen.display.hidden.retain(|id, _| who.sees(owner_of(id)));
    seen.modules.retain(|id, _| who.sees(owner_of(id)));
    seen
}

/// Remet dans `sent` ce que [`seen`] n'a pas montré. D'un membre, ne reprend que ce qui est à
/// lui, quoi que dise le reste.
pub(crate) fn merge(sent: &Config, current: &Config, who: &Who) -> Config {
    // Ce que la personne a le droit d'écrire vient d'elle ; le reste, de l'appareil.
    let from_her = |owner: &str| who.rules(owner);
    let mut merged = if who.is_admin() {
        sent.clone()
    } else {
        current.clone()
    };
    merged.modules.clear();
    merged.display.hidden.clear();
    for (config, hers) in [(sent, true), (current, false)] {
        for (id, module) in &config.modules {
            if from_her(owner_of(id)) == hers {
                merged.modules.insert(id.clone(), module.clone());
            }
        }
        for (id, hidden) in &config.display.hidden {
            if from_her(owner_of(id)) == hers {
                merged.display.hidden.insert(id.clone(), hidden.clone());
            }
        }
    }
    let pages = |config: &Config, hers: bool| -> Vec<_> {
        let pages = config.display.pages.iter();
        pages
            .filter(|page| from_her(&page.owner) == hers)
            .cloned()
            .collect()
    };
    merged.display.pages = if who.is_admin() {
        [pages(sent, true), pages(current, false)].concat()
    } else {
        [pages(current, false), pages(sent, true)].concat()
    };
    merged
}

/// Remplace chaque secret par `{"set": bool}` avant l'envoi au navigateur.
pub(crate) fn hide(config: &Config, modules: &[Status]) -> Result<Value, Error> {
    let mut value = to_json(config)?;
    visit(&mut value, modules, &mut |secret| {
        let set = secret.as_str().is_some_and(|text| !text.is_empty());
        *secret = json!({ "set": set });
    });
    // Les accès des listes se règlent élément par élément, jamais avec la page entière.
    for module in value["modules"].as_object_mut().into_iter().flatten() {
        if let Some(module) = module.1.as_object_mut() {
            module.remove("grants");
        }
    }
    Ok(value)
}

/// Relit une configuration venue du navigateur : un secret resté à
/// `{"set": …}` garde sa valeur actuelle, un texte la remplace.
///
/// Un secret ne suit pas un changement de destination : il est effacé, sinon une
/// session volée suffirait à se le faire envoyer.
pub(crate) fn restore(
    mut value: Value,
    current: &Config,
    modules: &[Status],
) -> Result<Config, Error> {
    let current = to_json(current)?;
    for (part, address) in [
        ("llm", "url"),
        ("llm_fallback", "url"),
        ("llm_images", "url"),
        ("stt", "address"),
        ("tts", "address"),
    ] {
        let moved = ["kind", address]
            .iter()
            .any(|field| value[part][field] != current[part][field]);
        if moved && let Some(key) = value[part].get_mut("api_key") {
            forget(key);
        }
        // L'accord valait pour l'ancien service.
        if moved
            && value[part]["files"] == current[part]["files"]
            && value[part]["files"].is_boolean()
        {
            value[part]["files"] = json!(false);
        }
    }
    let issuer = |config: &Value| config["accounts"]["server"]["issuer"].clone();
    if issuer(&value) != issuer(&current) {
        forget(&mut value["accounts"]["server"]["secret"]);
    }
    let mut none = Map::new();
    for (id, module) in value["modules"].as_object_mut().unwrap_or(&mut none) {
        let before = &current["modules"][id.as_str()];
        module["grants"] = match &before["grants"] {
            Value::Null => json!({}),
            grants => grants.clone(),
        };
        let manifest = modules
            .iter()
            .find(|status| status.id == *id)
            .and_then(|status| status.manifest.as_ref());
        let urls: Option<Vec<&str>> = manifest.map(|manifest| {
            let settings = manifest.settings.iter();
            settings
                .filter(|setting| setting.kind == SettingKind::Url)
                .map(|setting| setting.key.as_str())
                .collect()
        });
        let grown = !reach(module, urls.as_deref()).is_subset(&reach(before, urls.as_deref()));
        if grown && let Some(settings) = module["settings"].as_object_mut() {
            settings.values_mut().for_each(forget);
        }
    }
    keep(&mut value, &current);
    serde_json::from_value(value)
        .map_err(|error| Error::config(tr!("Configuration invalide")).with_source(error))
}

/// Efface un secret gardé tel quel ; une valeur saisie reste.
fn forget(secret: &mut Value) {
    if is_kept(secret) {
        *secret = json!("");
    }
}

fn is_kept(value: &Value) -> bool {
    value.get("set").is_some_and(Value::is_boolean)
}

/// Hôtes qu'un module peut joindre. Sans description (`urls` absent), tout texte
/// pourrait être une adresse.
fn reach(module: &Value, urls: Option<&[&str]>) -> BTreeSet<String> {
    let listed = module["hosts"].as_array().into_iter().flatten();
    let mut hosts: BTreeSet<String> = listed
        .filter_map(Value::as_str)
        .map(|host| host.trim().to_ascii_lowercase())
        .collect();
    let settings = module["settings"].as_object().into_iter().flatten();
    hosts.extend(
        settings
            .filter(|(key, _)| urls.is_none_or(|urls| urls.contains(&key.as_str())))
            .filter_map(|(_, value)| host_of(value.as_str()?)),
    );
    hosts
}

fn to_json(config: &Config) -> Result<Value, Error> {
    serde_json::to_value(config)
        .map_err(|error| Error::config(tr!("Configuration illisible")).with_source(error))
}

fn visit(value: &mut Value, modules: &[Status], hide: &mut impl FnMut(&mut Value)) {
    for part in ["llm", "llm_fallback", "llm_images", "stt", "tts"] {
        if let Some(key) = value[part]
            .as_object_mut()
            .and_then(|p| p.get_mut("api_key"))
        {
            hide(key);
        }
    }
    hide(&mut value["admin"]["code"]);
    hide(&mut value["share"]["password"]);
    hide(&mut value["accounts"]["server"]["secret"]);
    let empty = Map::new();
    let configured = value["modules"].as_object_mut();
    for (id, module) in configured.unwrap_or(&mut empty.clone()) {
        let manifest = modules
            .iter()
            .find(|status| status.id == *id)
            .and_then(|status| status.manifest.as_ref());
        let settings = module["settings"].as_object_mut();
        for (key, setting) in settings.unwrap_or(&mut empty.clone()) {
            // Dans le doute (module absent, réglage disparu), la valeur reste cachée.
            let public = manifest.is_some_and(|manifest| {
                manifest
                    .settings
                    .iter()
                    .any(|known| known.key == *key && known.kind != SettingKind::Secret)
            });
            if !public {
                hide(setting);
            }
        }
    }
}

fn keep(value: &mut Value, current: &Value) {
    let Value::Object(map) = value else { return };
    for (key, item) in map {
        let old = &current[key.as_str()];
        if is_kept(item) {
            *item = if old.is_string() {
                old.clone()
            } else {
                json!("")
            };
        } else {
            keep(item, old);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use albertos_core::config::{Grant, Llm, Secret};

    use super::*;

    #[test]
    fn les_secrets_ne_sortent_pas_et_survivent() {
        let mut config = Config::default();
        config.llm.api_key = Secret::new("cle-1234");
        config.llm_fallback = Some(Llm {
            api_key: Secret::new("repli-1234"),
            ..Llm::default()
        });
        config.admin.code = Secret::new("code-1234");
        config.modules.insert(
            "ha".to_owned(),
            Module {
                enabled: true,
                hosts: Vec::new(),
                settings: BTreeMap::from([("token".to_owned(), Secret::new("jeton-1234"))]),
                grants: BTreeMap::from([(
                    "cameras/1".to_owned(),
                    Grant {
                        hosts: vec!["10.0.0.2:* media".to_owned()],
                        secrets: BTreeMap::from([("pass".to_owned(), Secret::new("cam-1234"))]),
                    },
                )]),
                ..Module::default()
            },
        );
        let mut hidden = hide(&config, &[]).unwrap();
        assert!(!hidden.to_string().contains("1234"));
        assert_eq!(hidden["llm"]["api_key"]["set"], true);
        assert_eq!(restore(hidden.clone(), &config, &[]).unwrap(), config);

        hidden["llm"]["api_key"] = json!("neuve");
        hidden["modules"]["ha"]["settings"]["token"] = json!("");
        let changed = restore(hidden, &config, &[]).unwrap();
        assert_eq!(changed.llm.api_key.reveal(), "neuve");
        assert!(changed.modules["ha"].settings["token"].is_empty());
        assert_eq!(changed.admin.code, config.admin.code);
    }

    #[test]
    fn un_secret_ne_suit_pas_une_nouvelle_adresse() {
        let mut config = Config::default();
        config.llm.api_key = Secret::new("cle");
        config.stt.address = "https://un.exemple/v1".to_owned();
        config.stt.api_key = Secret::new("cle");
        let settings = [("url", "http://ha.local:8123"), ("token", "jeton")];
        config.modules.insert(
            "ha".to_owned(),
            Module {
                enabled: true,
                hosts: vec!["api.exemple".to_owned()],
                settings: settings
                    .map(|(key, value)| (key.to_owned(), Secret::new(value)))
                    .into(),
                ..Module::default()
            },
        );
        let manifest = json!({ "name": "HA", "settings": [
            { "key": "url", "label": "", "kind": "url" },
            { "key": "token", "label": "", "kind": "secret" }] });
        let status = [Status {
            id: "ha".to_owned(),
            state: albertos_host::State::Running,
            error: None,
            manifest: Some(serde_json::from_value(manifest).unwrap()),
            used: 0,
            uses: BTreeMap::new(),
            contract: None,
            identity: String::new(),
            digest: String::new(),
        }];
        let sent = hide(&config, &status).unwrap();
        let token = |change: &dyn Fn(&mut Value)| {
            let mut value = sent.clone();
            change(&mut value);
            let config = restore(value, &config, &status).unwrap();
            config.modules["ha"].settings["token"].reveal().to_owned()
        };
        assert_eq!(token(&|_| {}), "jeton");
        // Un chemin ou un hôte retiré ne mène nulle part ailleurs.
        let url = |value: &mut Value, url: &str| {
            value["modules"]["ha"]["settings"]["url"] = json!(url);
        };
        assert_eq!(
            token(&|value| url(value, "http://ha.local:8123/x")),
            "jeton"
        );
        assert_eq!(
            token(&|value| value["modules"]["ha"]["hosts"] = json!([])),
            "jeton"
        );
        assert_eq!(token(&|value| url(value, "http://pirate:8123")), "");
        assert_eq!(
            token(&|value| value["modules"]["ha"]["hosts"] = json!(["api.exemple", "pirate"])),
            ""
        );
        let mut value = sent.clone();
        value["llm"]["url"] = json!("https://pirate/v1");
        value["stt"]["address"] = json!("https://pirate/v1");
        let moved = restore(value, &config, &status).unwrap();
        assert!(moved.llm.api_key.is_empty() && moved.stt.api_key.is_empty());
    }
}
