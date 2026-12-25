//! Range les catalogues de chaque dossier de `lang/` dans des tables triées.
//!
//! Un dossier de plus est une langue de plus. L'en-tête de son `albertos.po` la décrit :
//! `X-Name`, `X-Locale`, `X-Decimal` et `Plural-Forms`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

/// Catalogue lu à la compilation, sans les textes à traduire.
struct Catalog {
    header: HashMap<String, String>,
    texts: Vec<(String, String)>,
    plurals: Vec<(String, [String; 2])>,
}

fn read(folder: &Path, language: &str, domain: &str) -> Catalog {
    let path = folder.join(format!("{language}/LC_MESSAGES/{domain}.po"));
    println!("cargo::rerun-if-changed={}", path.display());
    let file = rspolib::pofile(path.to_str().expect("le chemin du catalogue est en UTF-8"))
        .expect("le catalogue doit être un fichier .po valide");
    let mut catalog = Catalog {
        header: file.metadata,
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

/// Catalogue de la page, en JSON.
fn page(catalog: &Catalog) -> String {
    let texts = catalog.texts.iter();
    let texts = texts.map(|(source, text)| format!("{}:{}", quote(source), quote(text)));
    let plurals = catalog.plurals.iter().map(|(source, [one, other])| {
        format!("{}:[{},{}]", quote(source), quote(one), quote(other))
    });
    let fields: Vec<String> = texts.chain(plurals).collect();
    format!("{{{}}}", fields.join(","))
}

/// Vrai si zéro prend le singulier.
fn zero_is_single(rule: &str) -> bool {
    let rule: String = rule.split_whitespace().collect();
    if rule.contains("plural=(n>1)") {
        true
    } else {
        assert!(
            rule.contains("plural=(n!=1)"),
            "Plural-Forms : seuls (n != 1) et (n > 1) sont pris en charge, pas {rule}"
        );
        false
    }
}

fn main() {
    // Lu à l'exécution : Cargo réemploie ce programme après un déplacement du dossier.
    let folder = env::var_os("CARGO_MANIFEST_DIR").expect("lancé par Cargo");
    let folder = Path::new(&folder).join("../../lang");
    println!("cargo::rerun-if-changed={}", folder.display());
    let mut languages: Vec<String> = fs::read_dir(&folder)
        .expect("le dossier lang/ existe")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| folder.join(name).join("LC_MESSAGES/albertos.po").exists())
        .collect();
    languages.sort();
    let source = languages.iter().position(|code| code == "fr");
    let source = source.expect("lang/fr est la langue de repli");
    let mut code = format!("const SOURCE: usize = {source};\n");
    writeln!(code, "static CATALOGS: [Catalog; {}] = [", languages.len()).expect(INFALLIBLE);
    for language in languages {
        let Catalog {
            header,
            texts,
            plurals,
        } = read(&folder, &language, "albertos");
        let field = |name: &str| {
            let value = header.get(name).map(|value| value.trim());
            value.unwrap_or_else(|| panic!("{language}/albertos.po : en-tête {name} absent"))
        };
        let zero_is_single = zero_is_single(field("Plural-Forms"));
        let (name, locale, decimal) = (field("X-Name"), field("X-Locale"), field("X-Decimal"));
        // La page d'administration reçoit le sien tel quel.
        let page = page(&read(&folder, &language, "albertos-admin"));
        writeln!(
            code,
            "Catalog {{ code: {language:?}, name: {name:?}, locale: {locale:?}, \
             decimal: {decimal:?}, zero_is_single: {zero_is_single}, \
             texts: &{texts:?}, plurals: &{plurals:?}, page: {page:?} }},"
        )
        .expect(INFALLIBLE);
    }
    code.push_str("];\n");
    let output = env::var_os("OUT_DIR").expect("cargo donne OUT_DIR");
    fs::write(Path::new(&output).join("catalogue.rs"), code)
        .expect("le dossier de compilation est accessible en écriture");
}
