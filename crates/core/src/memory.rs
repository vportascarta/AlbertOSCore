//! Ce que l'assistant retient d'une conversation à l'autre, seulement quand on le lui demande.
//!
//! La maison a sa mémoire, lue par tous, et chaque personne la sienne, dans une base à part :
//! rien ne passe de l'une à l'autre. Un travail en arrière-plan ne peut pas y écrire, ni une
//! demande où est entré un texte venu d'ailleurs, comme une pièce jointe ou la réponse d'un
//! module : un message piégé y resterait.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use albertos_i18n::tr;
use async_trait::async_trait;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Error;
use crate::config::{PEOPLE, write_private};
use crate::database::fold;
use crate::people::Who;
use crate::provider::ToolSpec;
use crate::tool::{ToolOutput, ToolProvider};
use crate::widget;

const FILE: &str = "memory.db";
/// Nom de l'outil.
const EDIT: &str = "edit_memory";
/// Faits par mémoire : tous partent avec chaque demande.
pub const MOST: usize = 50;
/// Longueur d'un fait, en lettres.
pub const MAX_FACT: usize = 200;
/// Chiffres de suite qui, avec un mot comme « code », trahissent un secret.
const CODE_DIGITS: usize = 3;
/// Longueur d'une clé ou d'un jeton, qui mêle lettres et chiffres.
const TOKEN: usize = 20;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA secure_delete = ON;
CREATE TABLE IF NOT EXISTS facts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, text TEXT NOT NULL, folded TEXT NOT NULL UNIQUE) STRICT;
PRAGMA user_version = 1;
";

/// Une chose retenue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fact {
    /// Numéro, jamais repris.
    pub id: i64,
    /// La phrase.
    pub text: String,
}

/// Changement demandé depuis une page de réglages.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Edit {
    /// Un fait de plus.
    Add {
        /// La phrase.
        text: String,
    },
    /// Une phrase corrigée.
    Change {
        /// Son numéro.
        id: i64,
        /// Ce qui la remplace.
        text: String,
    },
    /// Un fait effacé.
    Remove {
        /// Son numéro.
        id: i64,
    },
    /// Tout effacé.
    Clear,
}

struct Inner {
    folder: PathBuf,
    /// Bases ouvertes, par personne ; la maison n'a pas de nom.
    open: Mutex<BTreeMap<String, Connection>>,
    /// Vrai si l'on peut écrire dans celle de la maison sans ouvrir de profil.
    guests: AtomicBool,
}

/// Mémoires de l'appareil. Les clones désignent les mêmes.
#[derive(Clone)]
pub struct Memory {
    inner: Arc<Inner>,
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory").finish_non_exhaustive()
    }
}

fn broken(error: rusqlite::Error) -> Error {
    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        return Error::tool(tr!("C’est déjà retenu"));
    }
    Error::tool(tr!("la mémoire ne répond pas")).with_source(error)
}

fn gone() -> Error {
    Error::tool(tr!("Ce n’est plus dans la mémoire"))
}

/// Vrai si `text` contient de quoi entrer quelque part : cela va dans les identifiants, pas
/// dans un texte envoyé au modèle à chaque demande.
fn is_secret(text: &str) -> bool {
    const ALWAYS: [&str; 8] = [
        "mot de passe",
        "mots de passe",
        "password",
        "passphrase",
        "contrasena",
        "senha",
        "parola d'ordine",
        "cle d'api",
    ];
    const WITH_DIGITS: [&str; 9] = [
        "nip", "pin", "code", "codigo", "codice", "cvv", "cvc", "carte", "card",
    ];
    let plain = fold(text);
    if ALWAYS.iter().any(|word| plain.contains(word)) {
        return true;
    }
    let words = || plain.split(|letter: char| !letter.is_alphanumeric());
    let named = words().any(|word| WITH_DIGITS.contains(&word));
    let postal = ["postal", "postale", "zip"];
    let digits = |word: &str| word.bytes().filter(u8::is_ascii_digit).count();
    let coded = words().any(|word| digits(word) >= CODE_DIGITS);
    if named && coded && !words().any(|word| postal.contains(&word)) {
        return true;
    }
    // Une carte de paiement, en groupes ou d'un trait.
    let mut run = String::new();
    for letter in plain.chars().chain(['.']) {
        if letter.is_ascii_digit() {
            run.push(letter);
        } else if letter != ' ' && letter != '-' {
            if (13..=19).contains(&run.len()) && is_card(&run) {
                return true;
            }
            run.clear();
        }
    }
    // Une clé ou un jeton : long, sans espace, avec des lettres et des chiffres.
    text.split_whitespace().any(|word| {
        let address = word.contains("://") || word.contains('@');
        let letters = word.chars().any(char::is_alphabetic);
        !address && letters && digits(word) >= CODE_DIGITS && word.chars().count() >= TOKEN
    })
}

/// Clé de contrôle d'une carte de paiement.
fn is_card(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(rank, digit)| {
            let value = u32::from(digit - b'0') * if rank % 2 == 1 { 2 } else { 1 };
            if value > 9 { value - 9 } else { value }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// `text` sur une ligne, s'il peut être retenu.
fn clean(text: &str) -> Result<String, Error> {
    let spaced = |letter: char| if letter.is_control() { ' ' } else { letter };
    let text: String = text.chars().map(spaced).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(Error::tool(tr!("Écris ce qu’il faut retenir")));
    }
    if text.chars().count() > MAX_FACT {
        return Err(Error::tool(tr!(
            "Trop long : une phrase de {most} lettres au plus",
            most = MAX_FACT
        )));
    }
    if is_secret(&text) {
        return Err(Error::tool(tr!(
            "Un code ou un mot de passe ne se retient pas ici : il partirait vers le modèle à chaque demande. Garde-le dans Réglages > Identifiants."
        )));
    }
    Ok(text)
}

fn read(connection: &Connection) -> rusqlite::Result<Vec<Fact>> {
    let mut query = connection.prepare_cached("SELECT id, text FROM facts ORDER BY id")?;
    let found = query.query_map([], |row| {
        Ok(Fact {
            id: row.get(0)?,
            text: row.get(1)?,
        })
    })?;
    found.collect()
}

fn open(path: &Path) -> Result<Connection, Error> {
    if !path.exists() {
        write_private(path, &[])
            .map_err(|error| Error::tool(tr!("la mémoire ne répond pas")).with_source(error))?;
    }
    let connection = Connection::open(path).map_err(broken)?;
    connection.execute_batch(SCHEMA).map_err(broken)?;
    Ok(connection)
}

impl Memory {
    /// Mémoires rangées dans `folder`, ouvertes au premier besoin.
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self {
            inner: Arc::new(Inner {
                folder: folder.to_owned(),
                open: Mutex::default(),
                guests: AtomicBool::new(false),
            }),
        }
    }

    /// Permet, ou non, d'ajouter à celle de la maison sans ouvrir de profil.
    pub fn allow_guests(&self, allowed: bool) {
        self.inner.guests.store(allowed, Ordering::Relaxed);
    }

    fn path(&self, owner: &str) -> PathBuf {
        let folder = &self.inner.folder;
        if owner.is_empty() {
            folder.join(FILE)
        } else {
            folder.join(PEOPLE).join(owner).join(FILE)
        }
    }

    fn with<T>(
        &self,
        owner: &str,
        act: impl FnOnce(&Connection) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let open_now = self.inner.open.lock();
        let mut open_now = open_now.unwrap_or_else(PoisonError::into_inner);
        if !open_now.contains_key(owner) {
            open_now.insert(owner.to_owned(), open(&self.path(owner))?);
        }
        act(&open_now[owner])
    }

    /// Ce qui est retenu pour `owner`, du plus ancien au plus récent ; vide pour la maison.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne répond pas.
    pub fn list(&self, owner: &str) -> Result<Vec<Fact>, Error> {
        // Lire ne crée rien : la plupart des gens n'auront jamais rien fait retenir.
        if !self.path(owner).exists() {
            return Ok(Vec::new());
        }
        self.with(owner, |connection| read(connection).map_err(broken))
    }

    /// Change la mémoire de `owner`, et rend la phrase ajoutée, corrigée ou effacée. Les droits
    /// sont à vérifier avant.
    ///
    /// # Errors
    ///
    /// Échoue si la mémoire est pleine, si la phrase ne convient pas ou n'existe plus, ou si la
    /// base ne répond pas.
    pub fn edit(&self, owner: &str, edit: Edit) -> Result<String, Error> {
        self.with(owner, |connection| {
            let find = |id: i64| {
                let known = read(connection).map_err(broken)?;
                known
                    .into_iter()
                    .find(|fact| fact.id == id)
                    .ok_or_else(gone)
            };
            match edit {
                Edit::Add { text } => {
                    let text = clean(&text)?;
                    if read(connection).map_err(broken)?.len() >= MOST {
                        return Err(Error::tool(tr!(
                            "La mémoire est pleine : {most} faits au plus. Efface-en un d’abord.",
                            most = MOST
                        )));
                    }
                    let add = "INSERT INTO facts (text, folded) VALUES (?1, ?2)";
                    let added = connection.execute(add, params![text, fold(&text)]);
                    added.map_err(broken)?;
                    Ok(text)
                }
                Edit::Change { id, text } => {
                    let text = clean(&text)?;
                    find(id)?;
                    let change = "UPDATE facts SET text = ?2, folded = ?3 WHERE id = ?1";
                    let changed = connection.execute(change, params![id, text, fold(&text)]);
                    changed.map_err(broken)?;
                    Ok(text)
                }
                Edit::Remove { id } => {
                    let fact = find(id)?;
                    let removed = connection.execute("DELETE FROM facts WHERE id = ?1", [id]);
                    removed.map_err(broken)?;
                    Ok(fact.text)
                }
                Edit::Clear => {
                    connection
                        .execute("DELETE FROM facts", [])
                        .map_err(broken)?;
                    Ok(String::new())
                }
            }
        })
    }

    /// Referme la base de `owner`, avant que son dossier soit effacé.
    pub fn close(&self, owner: &str) {
        let open_now = self.inner.open.lock();
        let mut open_now = open_now.unwrap_or_else(PoisonError::into_inner);
        open_now.remove(owner);
    }

    /// Ce que le modèle doit savoir pour répondre à `who`. Rien de ce qui est à un autre.
    #[must_use]
    pub fn brief(&self, who: &Who) -> String {
        let mut lines = Vec::new();
        let mut write = |owner: &str, letter: char, title: &str| {
            let facts = self.list(owner).unwrap_or_else(|error| {
                tracing::warn!(%error, "{}", tr!("mémoire illisible"));
                Vec::new()
            });
            if !facts.is_empty() {
                lines.push(title.to_owned());
            }
            let facts = facts.into_iter();
            lines.extend(facts.map(|fact| format!("- [{letter}{}] {}", fact.id, fact.text)));
        };
        write("", HOME, "Pour toute la maison :");
        if !who.id().is_empty() {
            write(
                who.id(),
                OWN,
                "Pour la personne qui te parle, et elle seule :",
            );
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "Ce qu'on t'a demandé de retenir ; sers-t'en quand c'est utile, sans le réciter ni \
             donner les numéros entre crochets.\n{}",
            lines.join("\n")
        )
    }

    /// Fait ce que demande le modèle pour `who`.
    fn obey(&self, who: &Who, arguments: &Value) -> Result<ToolOutput, Error> {
        let word = |key: &str| arguments[key].as_str().unwrap_or_default().trim();
        let guest = *who == Who::Guest;
        if guest && !self.inner.guests.load(Ordering::Relaxed) {
            return Err(Error::tool(tr!(
                "Personne n’a ouvert son profil : rien n’est retenu. Propose à la personne d’ouvrir le sien, avec le rond sous ton visage."
            )));
        }
        let action = word("action");
        let text = word("text").to_owned();
        let (owner, edit) = if action == "add" {
            let home = who.id().is_empty() || arguments["for_home"].as_bool() == Some(true);
            (if home { "" } else { who.id() }, Edit::Add { text })
        } else {
            let mut id = word("id").trim_matches(['[', ']']).chars();
            let owner = match id.next() {
                Some(HOME) => "",
                Some(OWN) if !who.id().is_empty() => who.id(),
                _ => return Err(gone()),
            };
            let id = id.as_str().parse().map_err(|_unreadable| gone())?;
            // Chacun peut ajouter à la maison ; défaire ce qu'un autre a dit est réservé.
            if !who.rules(owner) {
                return Err(Error::tool(tr!(
                    "Seul un administrateur corrige ou efface la mémoire de la maison"
                )));
            }
            let edit = match action {
                "change" => Edit::Change { id, text },
                "remove" => Edit::Remove { id },
                _ => return Err(Error::tool(tr!("action inconnue : {action}", action))),
            };
            (owner, edit)
        };
        let removed = matches!(edit, Edit::Remove { .. });
        let fact = self.edit(owner, edit)?;
        let place = if owner.is_empty() {
            tr!("Mémoire de la maison")
        } else {
            tr!("Ta mémoire")
        };
        let title = if removed {
            tr!("Oublié")
        } else {
            tr!("Retenu")
        };
        let mut summary = format!("{title} : {fact}");
        if owner.is_empty() && !removed && *who != Who::Anyone {
            summary.push(' ');
            summary.push_str(tr!(
                "C’est dans la mémoire de la maison : dis à la personne que tout le monde peut l’entendre, même sans profil."
            ));
        }
        let card = json!([{ "type": "text", "title": title, "body": fact }]);
        Ok(ToolOutput {
            source: place.to_owned(),
            summary,
            widgets: widget::parse(&card.to_string())?,
            images: Vec::new(),
        })
    }
}

/// Lettres qui précèdent un numéro : la maison, puis la personne.
const HOME: char = 'm';
const OWN: char = 'p';

#[async_trait]
impl ToolProvider for Memory {
    fn specs(&self, who: &Who) -> Vec<ToolSpec> {
        let mut properties = json!({
            "action": { "type": "string", "enum": ["add", "change", "remove"] },
            "text": { "type": "string", "description": tr!("Pour add et change : une phrase courte et complète, qui se comprend seule : « Les poubelles passent le mardi »") },
            "id": { "type": "string", "description": tr!("Pour change et remove : le numéro entre crochets, comme m3") }
        });
        if !who.id().is_empty() {
            properties["for_home"] = json!({ "type": "boolean", "description": tr!("Vrai seulement si la personne demande que toute la maison le sache") });
        }
        vec![ToolSpec {
            name: EDIT.to_owned(),
            description: tr!(
                "Retient, corrige ou oublie un fait pour les prochains jours, seulement quand la personne le demande : « retiens que… », « oublie que… ». Ne dis pas que tu retiens quelque chose sans l'appeler."
            )
            .to_owned(),
            parameters: json!({ "type": "object", "properties": properties, "required": ["action"] }),
            acts: true,
        }]
    }

    fn in_background(&self) -> bool {
        false
    }

    fn lasts(&self, _name: &str) -> bool {
        true
    }

    async fn call(&self, who: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        if name != EDIT {
            return Err(Error::tool(tr!("outil inconnu : {name}", name)));
        }
        let (memory, who, arguments) = (self.clone(), who.clone(), arguments.clone());
        // L'écriture va jusqu'au disque : hors des fils de tokio.
        let done = tokio::task::spawn_blocking(move || memory.obey(&who, &arguments)).await;
        done.map_err(|error| Error::tool(tr!("la mémoire ne répond pas")).with_source(error))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, admin: bool) -> Who {
        Who::Person {
            id: id.to_owned(),
            admin,
        }
    }

    fn add(text: &str) -> Value {
        json!({ "action": "add", "text": text })
    }

    #[test]
    fn chacun_sa_memoire_et_celle_de_la_maison_pour_tous() {
        let folder = tempfile::tempdir().unwrap();
        let memory = Memory::new(folder.path());
        let (lea, tom) = (person("lea", true), person("tom", false));
        memory.obey(&lea, &add("Léa aime le thé")).unwrap();
        let mut shared = add("Les poubelles passent le mardi");
        shared["for_home"] = json!(true);
        let said = memory.obey(&tom, &shared).unwrap().summary;
        assert!(said.contains("maison"), "{said}");

        // Après un redémarrage.
        let memory = Memory::new(folder.path());
        assert!(memory.brief(&lea).contains("[p1] Léa aime le thé"));
        for who in [&tom, &Who::Guest, &Who::Anyone] {
            let brief = memory.brief(who);
            assert!(brief.contains("[m1] Les poubelles"), "{brief}");
            assert!(!brief.contains("Léa"), "{brief}");
        }

        // Un membre ne défait pas ce que la maison retient, ni ce qui est à un autre.
        let remove = |id: &str| json!({ "action": "remove", "id": id });
        for (who, id) in [
            (&tom, "m1"),
            (&tom, "p1"),
            (&Who::Anyone, "p1"),
            (&lea, "x"),
        ] {
            memory.obey(who, &remove(id)).unwrap_err();
        }
        memory.obey(&lea, &remove("[m1]")).unwrap();
        assert_eq!(memory.brief(&tom), "");

        memory.close("lea");
        std::fs::remove_dir_all(folder.path().join(PEOPLE).join("lea")).unwrap();
        assert_eq!(memory.list("lea").unwrap(), []);
    }

    #[test]
    fn un_invite_n_ecrit_que_si_on_le_permet() {
        let folder = tempfile::tempdir().unwrap();
        let memory = Memory::new(folder.path());
        let refused = memory.obey(&Who::Guest, &add("Le chat s'appelle Moka"));
        assert!(refused.unwrap_err().message().contains("profil"));
        memory.allow_guests(true);
        let guest = |arguments| memory.obey(&Who::Guest, &arguments);
        guest(add("Le chat s'appelle Moka")).unwrap();
        guest(json!({ "action": "remove", "id": "m1" })).unwrap_err();
    }

    #[test]
    fn corrige_refuse_les_doublons_et_se_remplit() {
        let folder = tempfile::tempdir().unwrap();
        let memory = Memory::new(folder.path());
        let add = |text: &str| Edit::Add { text: text.into() };
        assert_eq!(memory.edit("", add(" Un\n fait ")).unwrap(), "Un fait");
        let twice = memory.edit("", add("un FAIT")).unwrap_err();
        assert!(twice.message().contains("déjà"), "{twice}");
        let text = "Autre".to_owned();
        memory.edit("", Edit::Change { id: 1, text }).unwrap();
        assert_eq!(memory.list("").unwrap()[0].text, "Autre");
        for count in 1..MOST {
            memory.edit("", add(&format!("fait {count}"))).unwrap();
        }
        memory.edit("", add("de trop")).unwrap_err();
        memory.edit("", add(&"a".repeat(MAX_FACT + 1))).unwrap_err();
        memory.edit("", Edit::Clear).unwrap();
        assert_eq!(memory.list("").unwrap(), []);
    }

    #[test]
    fn refuse_les_secrets() {
        for secret in [
            "Le mot de passe du wifi est Soleil",
            "My PIN is 4821",
            "le code de la porte : 4821",
            "Ma carte est la 4242 4242 4242 4242",
            "utilise sk-ant-api03-Zk82hQpL91xx",
            "La contraseña es luna",
        ] {
            assert!(is_secret(secret), "{secret}");
        }
        for fact in [
            "Les poubelles passent le mardi à 7 h 30",
            "Le code postal est 75001",
            "Mamie est née en 1948",
            "Le numéro du plombier est le 514 555 0199",
            "Le site est https://exemple.ca/recettes/2026/tarte",
            "Il y a un pin de 12 mètres au fond du jardin",
        ] {
            assert!(!is_secret(fact), "{fact}");
        }
    }
}
