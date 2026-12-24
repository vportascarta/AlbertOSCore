//! Range les catalogues `lang/<langue>/LC_MESSAGES/albertos.po` dans des tables triées.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

fn main() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
    println!("cargo::rerun-if-changed={}", folder.display());
    let path = folder.join("en/LC_MESSAGES/albertos.po");
    println!("cargo::rerun-if-changed={}", path.display());
    let catalog = rspolib::pofile(path.to_str().expect("le chemin du catalogue est en UTF-8"))
        .expect("le catalogue doit être un fichier .po valide");
    let (mut texts, mut plurals) = (Vec::new(), Vec::new());
    for entry in catalog.entries.iter().filter(|entry| !entry.obsolete) {
        if entry.msgid_plural.is_some() {
            if let [one, other] = entry.msgstr_plural.as_slice()
                && !one.is_empty()
                && !other.is_empty()
            {
                plurals.push((&entry.msgid, one, other));
            }
        } else if let Some(text) = entry.msgstr.as_ref().filter(|text| !text.is_empty()) {
            texts.push((&entry.msgid, text));
        }
    }
    // La recherche est dichotomique.
    texts.sort();
    plurals.sort();
    let mut code = String::from("const EN: &[(&str, &str)] = &[\n");
    for (source, text) in texts {
        writeln!(code, "({source:?}, {text:?}),").expect("écrire dans une chaîne n'échoue pas");
    }
    code.push_str("];\nconst EN_PLURALS: &[(&str, [&str; 2])] = &[\n");
    for (source, one, other) in plurals {
        writeln!(code, "({source:?}, [{one:?}, {other:?}]),")
            .expect("écrire dans une chaîne n'échoue pas");
    }
    code.push_str("];\n");
    let output = env::var_os("OUT_DIR").expect("cargo donne OUT_DIR");
    fs::write(Path::new(&output).join("catalogue.rs"), code)
        .expect("le dossier de compilation est accessible en écriture");
}
