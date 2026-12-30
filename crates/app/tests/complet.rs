//! Un réglage de la configuration se change à l'écran et dans l'administration.
//!
//! L'essai cherche le nom de chaque réglage dans le code des deux côtés : il repère un oubli, pas
//! un réglage mal branché.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use albertos_core::config::{Channel, Config, Grant, HomePage, Llm, Module};
use serde_json::Value;

/// Réglages qu'un seul côté montre, ou aucun, et pourquoi.
const APART: &[(&str, &str)] = &[
    // Le micro se coupe sur le visage, là où l'on voit qu'il écoute.
    ("paused", "écran"),
    // Un fichier de l'ordinateur s'ajoute depuis l'ordinateur.
    ("texts", "administration"),
    // Le geste de déplacer un widget, et ce qu'il laisse.
    ("other_layouts", "écran"),
    // Ce que permet un élément de liste, écrit en l'enregistrant.
    ("grants", "écran"),
    // Ce que le programme retient seul.
    ("welcomed", "écran"),
    // L'accord donné au premier toucher de la loupe.
    ("ask", "écran"),
    // L'adresse d'écoute : en changer à distance couperait la page.
    ("listen", ""),
];

fn names(value: &Value, found: &mut BTreeSet<String>) {
    if let Value::Object(fields) = value {
        for (name, value) in fields {
            found.insert(name.clone());
            names(value, found);
        }
    }
    if let Value::Array(items) = value {
        for item in items {
            names(item, found);
        }
    }
}

fn read(folder: &Path, extension: &str, text: &mut String) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read(&path, extension, text);
        } else if path.extension().is_some_and(|found| found == extension) {
            text.push_str(&fs::read_to_string(path).unwrap());
        }
    }
}

fn words(folder: &str, extension: &str) -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut text = String::new();
    read(&root, extension, &mut text);
    text.split(|letter: char| !letter.is_alphanumeric() && letter != '_')
        .map(str::to_owned)
        .collect()
}

#[test]
fn chaque_reglage_se_change_des_deux_cotes() {
    // Tout ce qui est facultatif, rempli, pour que chaque nom apparaisse.
    let module = Module {
        channels: [(String::new(), Channel::default())].into(),
        grants: [(String::new(), Grant::default())].into(),
        ..Module::default()
    };
    let mut config = Config {
        llm_fallback: Some(Llm::default()),
        modules: [(String::new(), module)].into(),
        ..Config::default()
    };
    config.display.pages = vec![HomePage::default()];
    let mut settings = BTreeSet::new();
    names(&serde_json::to_value(&config).unwrap(), &mut settings);
    settings.remove("");

    let sides = [
        ("écran", words("src", "rs")),
        ("administration", words("../admin/web", "js")),
    ];
    let mut missing = Vec::new();
    for name in &settings {
        for (side, known) in &sides {
            let apart = APART
                .iter()
                .any(|(setting, only)| setting == name && only != side);
            if !apart && !known.contains(name) {
                missing.push(format!("{name} : {side}"));
            }
        }
    }
    assert!(missing.is_empty(), "réglages absents : {missing:#?}");
}
