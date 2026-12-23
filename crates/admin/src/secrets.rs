use albertos_core::Error;
use albertos_core::config::Config;
use albertos_host::{SettingKind, Status};
use serde_json::{Map, Value, json};

/// Remplace chaque secret par `{"set": bool}` avant l'envoi au navigateur.
pub(crate) fn hide(config: &Config, modules: &[Status]) -> Result<Value, Error> {
    let mut value = to_json(config)?;
    visit(&mut value, modules, &mut |secret| {
        let set = secret.as_str().is_some_and(|text| !text.is_empty());
        *secret = json!({ "set": set });
    });
    Ok(value)
}

/// Relit une configuration venue du navigateur : un secret resté à
/// `{"set": …}` garde sa valeur actuelle, un texte la remplace.
pub(crate) fn restore(mut value: Value, current: &Config) -> Result<Config, Error> {
    let current = to_json(current)?;
    keep(&mut value, &current);
    serde_json::from_value(value)
        .map_err(|error| Error::config("Configuration invalide").with_source(error))
}

fn to_json(config: &Config) -> Result<Value, Error> {
    serde_json::to_value(config)
        .map_err(|error| Error::config("Configuration illisible").with_source(error))
}

fn visit(value: &mut Value, modules: &[Status], hide: &mut impl FnMut(&mut Value)) {
    for part in ["llm", "llm_fallback", "stt", "tts"] {
        if let Some(key) = value[part]
            .as_object_mut()
            .and_then(|p| p.get_mut("api_key"))
        {
            hide(key);
        }
    }
    hide(&mut value["admin"]["code"]);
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
        if item.get("set").is_some_and(Value::is_boolean) {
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

    use albertos_core::config::{Llm, Module, Secret};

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
            },
        );
        let mut hidden = hide(&config, &[]).unwrap();
        assert!(!hidden.to_string().contains("1234"));
        assert_eq!(hidden["llm"]["api_key"]["set"], true);
        assert_eq!(restore(hidden.clone(), &config).unwrap(), config);

        hidden["llm"]["api_key"] = json!("neuve");
        hidden["modules"]["ha"]["settings"]["token"] = json!("");
        let changed = restore(hidden, &config).unwrap();
        assert_eq!(changed.llm.api_key.reveal(), "neuve");
        assert!(changed.modules["ha"].settings["token"].is_empty());
        assert_eq!(changed.admin.code, config.admin.code);
    }
}
