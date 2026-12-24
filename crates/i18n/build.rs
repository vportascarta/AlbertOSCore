//! Range les catalogues `lang/<langue>/LC_MESSAGES/albertos.po` dans des tables triées.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

/// Catalogue lu à la compilation, sans les textes à traduire.
struct Catalog {
    texts: Vec<(String, String)>,
    plurals: Vec<(String, [String; 2])>,
}

fn read(folder: &Path, domain: &str) -> Catalog {
    let path = folder.join(format!("en/LC_MESSAGES/{domain}.po"));
    println!("cargo::rerun-if-changed={}", path.display());
    let file = rspolib::pofile(path.to_str().expect("le chemin du catalogue est en UTF-8"))
        .expect("le catalogue doit être un fichier .po valide");
    let mut catalog = Catalog {
        texts: Vec::new(),
        plurals: Vec::new(),
    };
    for entry in file.entries.into_iter().filter(|entry| !entry.obsolete) {
        if entry.msgid_plural.is_some() {
            if let Ok([one, other]) = <[String; 2]>::try_from(entry.msgstr_plural)
                && !one.is_empty()
                && !other.is_empty()
            {
                catalog.plurals.push((entry.msgid, [one, other]));
            }
        } else if let Some(text) = entry.msgstr.filter(|text| !text.is_empty()) {
            catalog.texts.push((entry.msgid, text));
        }
    }
    // La recherche est dichotomique.
    catalog.texts.sort();
    catalog.plurals.sort();
    catalog
}

/// Texte entre guillemets, pour JSON et JavaScript.
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for letter in text.chars() {
        match letter {
            '"' | '\\' => quoted.extend(['\\', letter]),
            letter if letter.is_control() => {
                write!(quoted, "\\u{:04x}", u32::from(letter)).expect(INFALLIBLE);
            }
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

const INFALLIBLE: &str = "écrire dans une chaîne n'échoue pas";

fn main() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
    println!("cargo::rerun-if-changed={}", folder.display());
    let Catalog { texts, plurals } = read(&folder, "albertos");
    let mut code = String::from("const EN: &[(&str, &str)] = &[\n");
    for (source, text) in texts {
        writeln!(code, "({source:?}, {text:?}),").expect(INFALLIBLE);
    }
    code.push_str("];\nconst EN_PLURALS: &[(&str, [&str; 2])] = &[\n");
    for (source, [one, other]) in plurals {
        writeln!(code, "({source:?}, [{one:?}, {other:?}]),").expect(INFALLIBLE);
    }
    code.push_str("];\n");
    // La page d'administration reçoit le sien tel quel.
    let page = read(&folder, "albertos-admin");
    let texts = page.texts.iter();
    let texts = texts.map(|(source, text)| format!("{}:{}", quote(source), quote(text)));
    let plurals = page.plurals.iter().map(|(source, [one, other])| {
        format!("{}:[{},{}]", quote(source), quote(one), quote(other))
    });
    let page: Vec<String> = texts.chain(plurals).collect();
    let page = format!("{{{}}}", page.join(","));
    writeln!(code, "const EN_PAGE: &str = {page:?};").expect(INFALLIBLE);
    let output = env::var_os("OUT_DIR").expect("cargo donne OUT_DIR");
    fs::write(Path::new(&output).join("catalogue.rs"), code)
        .expect("le dossier de compilation est accessible en écriture");
}
