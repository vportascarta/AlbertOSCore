//! Vérifie que chaque texte du code est au catalogue, et traduit.
//!
//! `ALBERTOS_TRADUCTIONS=1 cargo test -p albertos-i18n` y ajoute les textes nouveaux et en
//! retire les anciens. Il reste à traduire les `msgstr` vides.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Pluriel de chaque texte du code, absent s'il n'a qu'une forme.
type Texts = BTreeMap<String, Option<String>>;

/// Crates dont les textes ne vont pas à la personne qui se sert de l'appareil.
const SKIPPED: [&str; 2] = ["demo", "i18n"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(folder: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|known| known == extension) {
            found.push(path);
        }
    }
}

/// Lit un texte entre guillemets au début de `code` ; rend aussi ce qui le suit.
fn literal(code: &str) -> Option<(String, &str)> {
    let code = code.trim_start().strip_prefix('"')?;
    let mut text = String::new();
    let mut letters = code.char_indices();
    while let Some((place, letter)) = letters.next() {
        match letter {
            '"' => return Some((text, &code[place + 1..])),
            '\\' => match letters.next()?.1 {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                // Fin de ligne échappée : la suite commence au premier mot.
                '\n' => {
                    let rest = letters.as_str();
                    let blank = rest.len() - rest.trim_start().len();
                    let end = code.len() - rest.len() + blank;
                    while letters.offset() < end {
                        letters.next();
                    }
                }
                other => text.push(other),
            },
            other => text.push(other),
        }
    }
    None
}

/// Textes donnés aux appels `call` dans `code`.
fn calls(code: &str, call: &str, plural: bool, separator: char, found: &mut Texts) {
    for (place, _) in code.match_indices(call) {
        // `include_str!(` finit aussi par `tr!(`.
        if code[..place].ends_with(|letter: char| letter.is_alphanumeric() || letter == '_') {
            continue;
        }
        let mut rest = &code[place + call.len()..];
        if plural && separator == ',' {
            // Le nombre vient d'abord, et peut contenir des virgules ; pas de guillemets.
            rest = &rest[rest.find('"').expect("trn! demande deux textes")..];
        }
        let Some((one, rest)) = literal(rest) else {
            continue;
        };
        let other = rest.trim_start().strip_prefix(separator).and_then(literal);
        let other = other.filter(|_| plural).map(|(other, _)| other);
        assert!(other.is_some() || !plural || separator == '|', "{one}");
        found.insert(one, other);
    }
}

fn rust() -> Texts {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root().join("crates")).unwrap() {
        let entry = entry.unwrap();
        if !SKIPPED.contains(&entry.file_name().to_str().unwrap()) {
            files(&entry.path().join("src"), "rs", &mut paths);
        }
    }
    let mut found = Texts::new();
    for path in paths {
        let code = fs::read_to_string(path).unwrap();
        calls(&code, "tr!(", false, ',', &mut found);
        calls(&code, "mark!(", false, ',', &mut found);
        calls(&code, "trn!(", true, ',', &mut found);
    }
    found
}

fn slint() -> Texts {
    let mut paths = Vec::new();
    files(&root().join("crates/ui/slint"), "slint", &mut paths);
    let mut found = Texts::new();
    for path in paths {
        let code = fs::read_to_string(path).unwrap();
        calls(&code, "@tr(", true, '|', &mut found);
    }
    found
}

/// Noms ou rangs entre accolades.
fn values(text: &str) -> BTreeSet<&str> {
    let parts = text.split('{').skip(1);
    parts.filter_map(|part| part.split('}').next()).collect()
}

fn quote(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", text.replace('\n', "\\n").replace('\t', "\\t"))
}

fn check(texts: &Texts, domain: &str) {
    let path = root().join(format!("lang/en/LC_MESSAGES/{domain}.po"));
    let catalog = rspolib::pofile(path.to_str().unwrap()).unwrap();
    let known: BTreeMap<&str, Vec<&str>> = catalog
        .entries
        .iter()
        .map(|entry| {
            let texts = match entry.msgid_plural {
                Some(_) => entry.msgstr_plural.iter().map(String::as_str).collect(),
                None => entry.msgstr.iter().map(String::as_str).collect(),
            };
            (entry.msgid.as_str(), texts)
        })
        .collect();
    if std::env::var_os("ALBERTOS_TRADUCTIONS").is_some() {
        let mut file = String::from(
            "msgid \"\"\nmsgstr \"\"\n\"Language: en\\n\"\n\
             \"Content-Type: text/plain; charset=UTF-8\\n\"\n\
             \"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n",
        );
        for (one, other) in texts {
            let translated = |rank: usize| {
                let text = known.get(one.as_str()).and_then(|texts| texts.get(rank));
                quote(text.copied().unwrap_or_default())
            };
            write!(file, "\nmsgid {}\n", quote(one)).unwrap();
            if let Some(other) = other {
                writeln!(file, "msgid_plural {}", quote(other)).unwrap();
                writeln!(file, "msgstr[0] {}", translated(0)).unwrap();
                writeln!(file, "msgstr[1] {}", translated(1)).unwrap();
            } else {
                writeln!(file, "msgstr {}", translated(0)).unwrap();
            }
        }
        fs::write(path, file).unwrap();
        return;
    }
    let mut wrong = Vec::new();
    for (one, other) in texts {
        let forms = if other.is_some() { 2 } else { 1 };
        match known.get(one.as_str()) {
            Some(texts) if texts.len() == forms && texts.iter().all(|text| !text.is_empty()) => {
                // Une forme peut taire le nombre : « 1 demande » devient « a request ».
                let last = texts[forms - 1];
                if values(last) != values(other.as_ref().unwrap_or(one)) {
                    wrong.push(format!("valeurs différentes : {one} → {last}"));
                }
            }
            _ => wrong.push(format!("à traduire : {one}")),
        }
    }
    let old = known.keys().filter(|text| !texts.contains_key(**text));
    wrong.extend(old.map(|text| format!("inutile : {text}")));
    assert!(wrong.is_empty(), "{domain}.po :\n{}", wrong.join("\n"));
}

#[test]
fn les_textes_rust_sont_traduits() {
    check(&rust(), "albertos");
}

#[test]
fn les_textes_de_l_ecran_sont_traduits() {
    check(&slint(), "albertos-ui");
}
