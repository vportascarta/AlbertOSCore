//! Coffre des identifiants : clés d'API, jetons et comptes, saisis une fois et prêtés aux
//! modules que la personne choisit.
//!
//! Un identifiant a un numéro, qui ne donne aucun droit : chaque module a son accord, pour un
//! besoin et des adresses précises. Les secrets sont chiffrés un à un dans une base à part, avec
//! une clé gardée à côté. Cela protège une copie de la base, pas contre qui lit tout le disque.

use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use albertos_i18n::{mark, tr};
use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::config::{Secret, write_private};
use crate::people::owner_of;

const FILE: &str = "vault.db";
const KEY: &str = "vault.key";
/// Identifiants gardés, au plus.
const MAX_KEPT: u32 = 200;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA secure_delete = ON;
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS credentials (
    id TEXT PRIMARY KEY, owner TEXT NOT NULL, kind TEXT NOT NULL, service TEXT NOT NULL,
    label TEXT NOT NULL, sealed BLOB NOT NULL, ready INTEGER NOT NULL, used INTEGER,
    scopes TEXT NOT NULL DEFAULT '[]') STRICT;
CREATE TABLE IF NOT EXISTS loans (
    module TEXT NOT NULL, need TEXT NOT NULL,
    credential TEXT NOT NULL REFERENCES credentials (id) ON DELETE CASCADE,
    hosts TEXT NOT NULL, scopes TEXT NOT NULL, PRIMARY KEY (module, need)) STRICT;
CREATE TABLE IF NOT EXISTS refusals (
    module TEXT NOT NULL, need TEXT NOT NULL, PRIMARY KEY (module, need)) STRICT;
PRAGMA user_version = 1;
";

/// Sorte d'identifiant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Clé ou jeton, seul.
    Token,
    /// Compte et mot de passe.
    Login,
    /// Compte ouvert sur la page du service.
    Account,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Token, Self::Login, Self::Account];

    const fn name(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Login => "login",
            Self::Account => "account",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// Ce qu'un module cherche.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    /// Nom du besoin, propre au module.
    pub name: String,
    /// Sorte voulue.
    pub kind: Kind,
    /// Service, comme `microsoft`.
    pub service: String,
    /// Adresses où il servira, écrites comme des règles.
    pub hosts: Vec<String>,
    /// Droits demandés au service.
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// Ce qui est secret dans un identifiant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    /// Nom du compte ; vide pour un jeton.
    pub username: String,
    /// Mot de passe, clé ou jeton.
    pub secret: Secret,
}

/// Identifiant tel qu'on le montre : jamais ce qu'il contient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Credential {
    /// Numéro, au hasard.
    pub id: String,
    /// À qui il est : vide pour la maison.
    pub owner: String,
    /// Sorte.
    pub kind: Kind,
    /// Service.
    pub service: String,
    /// Nom donné par la personne.
    pub label: String,
    /// Faux s'il faut s'y reconnecter.
    pub ready: bool,
    /// Dernier usage, en millisecondes depuis 1970.
    pub used: Option<u64>,
    /// Droits accordés par le service, pour un compte en ligne.
    pub scopes: Vec<String>,
    /// Modules qui s'en servent.
    pub modules: Vec<String>,
}

impl Credential {
    /// Vrai s'il peut servir à `need` tel quel : connecté, avec tous les droits voulus.
    #[must_use]
    pub fn covers(&self, need: &Need) -> bool {
        let has = |scope: &String| {
            self.scopes
                .iter()
                .any(|own| own.eq_ignore_ascii_case(scope))
        };
        self.ready && (self.kind != Kind::Account || need.scopes.iter().all(has))
    }
}

/// Identifiant permis à un module, prêt à servir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loan {
    /// Ce qu'il est.
    pub credential: Credential,
    /// Ce que ce module en fait, avec les adresses que la personne a acceptées.
    pub need: Need,
    /// Ce qu'il contient ; ne sort jamais vers un module.
    pub content: Content,
}

struct Inner {
    connection: Mutex<Connection>,
    key: RandomizedNonceKey,
}

/// Coffre ouvert ; les clones désignent le même.
#[derive(Clone)]
pub struct Vault {
    inner: Arc<Inner>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").finish_non_exhaustive()
    }
}

/// Phrase commune aux échecs de la base, qui ne disent rien d'utile à la personne.
const BROKEN: &str = mark!("le coffre des identifiants ne répond pas");

fn broken(error: rusqlite::Error) -> Error {
    Error::config(albertos_i18n::translate(BROKEN)).with_source(error)
}

fn random<const SIZE: usize>() -> Result<[u8; SIZE], Error> {
    let mut bytes = [0; SIZE];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|_nothing_said| Error::config(tr!("aléa indisponible")))?;
    Ok(bytes)
}

impl Vault {
    /// Ouvre le coffre de `folder`, ou le crée.
    ///
    /// # Errors
    ///
    /// Échoue si la base ou sa clé ne peut être ni lue ni écrite. Une clé perdue n'est jamais
    /// remplacée tant que la base existe : ce serait perdre les identifiants sans le dire.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        let (file, key_file) = (folder.join(FILE), folder.join(KEY));
        let unreadable = |error: std::io::Error| {
            Error::config(tr!("clé du coffre des identifiants illisible")).with_source(error)
        };
        let key = match fs::read(&key_file) {
            Ok(key) => key,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !file.exists() => {
                let key = random::<32>()?.to_vec();
                write_private(&key_file, &key).map_err(unreadable)?;
                key
            }
            Err(error) => return Err(unreadable(error)),
        };
        let key = RandomizedNonceKey::new(&AES_256_GCM, &key).map_err(|_wrong_size| {
            Error::config(tr!("clé du coffre des identifiants illisible"))
        })?;
        if !file.exists() {
            // Créée d'abord : SQLite la ferait lisible par tous.
            write_private(&file, &[]).map_err(unreadable)?;
        }
        let connection = Connection::open(&file).map_err(broken)?;
        connection.execute_batch(SCHEMA).map_err(broken)?;
        Ok(Self {
            inner: Arc::new(Inner {
                connection: Mutex::new(connection),
                key,
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        let connection = &self.inner.connection;
        connection.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Le numéro est lié au contenu : échanger deux lignes de la base les rend illisibles.
    fn seal(&self, id: &str, content: &Content) -> Result<Vec<u8>, Error> {
        let refused = || Error::config(tr!("identifiant non enregistré"));
        let mut bytes =
            serde_json::to_vec(content).map_err(|error| refused().with_source(error))?;
        let sealed = self
            .inner
            .key
            .seal_in_place_append_tag(Aad::from(id), &mut bytes);
        let nonce = sealed.map_err(|_nothing_said| refused())?;
        Ok([nonce.as_ref().as_slice(), &bytes].concat())
    }

    fn unseal(&self, id: &str, sealed: &[u8]) -> Result<Content, Error> {
        let damaged = || Error::config(tr!("identifiant illisible : saisis-le de nouveau"));
        let (nonce, bytes) = sealed.split_at_checked(NONCE_LEN).ok_or_else(damaged)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_wrong_size| damaged())?;
        let mut bytes = bytes.to_vec();
        let opened = self
            .inner
            .key
            .open_in_place(nonce, Aad::from(id), &mut bytes);
        let opened = opened.map_err(|_nothing_said| damaged())?;
        // Le message de serde pourrait citer le contenu.
        serde_json::from_slice(opened).map_err(|_may_quote| damaged())
    }

    /// Garde un nouvel identifiant et rend son numéro. Aucun module n'y a encore droit.
    ///
    /// # Errors
    ///
    /// Échoue si le secret est vide, s'il y en a trop, ou si l'écriture échoue.
    pub fn add(
        &self,
        owner: &str,
        (kind, service, label): (Kind, &str, &str),
        content: &Content,
    ) -> Result<String, Error> {
        if content.secret.is_empty() {
            return Err(Error::config(tr!("un identifiant ne peut pas être vide")));
        }
        let id = random::<8>()?;
        let id = format!("{:016x}", u64::from_be_bytes(id));
        let sealed = self.seal(&id, content)?;
        let connection = self.lock();
        let count: u32 = connection
            .query_row("SELECT count(*) FROM credentials", [], |row| row.get(0))
            .map_err(broken)?;
        if count >= MAX_KEPT {
            return Err(Error::config(tr!(
                "déjà {max} identifiants : il faut en retirer",
                max = MAX_KEPT
            )));
        }
        connection
            .execute(
                "INSERT INTO credentials (id, owner, kind, service, label, sealed, ready)
                 VALUES (?, ?, ?, ?, ?, ?, 1)",
                params![id, owner, kind.name(), service, label, sealed],
            )
            .map_err(broken)?;
        Ok(id)
    }

    /// Remplace ce que contient `id` ; les accords restent.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus, ou si l'écriture échoue.
    pub fn replace(&self, id: &str, content: &Content) -> Result<(), Error> {
        if content.secret.is_empty() {
            return Err(Error::config(tr!("un identifiant ne peut pas être vide")));
        }
        let sealed = self.seal(id, content)?;
        let changed = self.lock().execute(
            "UPDATE credentials SET sealed = ?, ready = 1 WHERE id = ?",
            params![sealed, id],
        );
        known(changed.map_err(broken)?)
    }

    /// Note que le service refuse `id` : il faut s'y reconnecter.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus, ou si l'écriture échoue.
    pub fn expire(&self, id: &str) -> Result<(), Error> {
        let changed = self
            .lock()
            .execute("UPDATE credentials SET ready = 0 WHERE id = ?", [id]);
        known(changed.map_err(broken)?)
    }

    /// Efface `id`, et l'accès de tous les modules qui s'en servaient.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus, ou si l'écriture échoue.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        let changed = self
            .lock()
            .execute("DELETE FROM credentials WHERE id = ?", [id]);
        known(changed.map_err(broken)?)
    }

    /// Tous les identifiants d'`owner` ; vide pour la maison.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne se lit pas.
    pub fn list(&self, owner: &str) -> Result<Vec<Credential>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare(
                "SELECT id, owner, kind, service, label, ready, used, scopes FROM credentials
                 WHERE owner = ? ORDER BY service, label, id",
            )
            .map_err(broken)?;
        let found = query.query_map([owner], credential).map_err(broken)?;
        let mut found: Vec<Credential> = found.collect::<Result<_, _>>().map_err(broken)?;
        for credential in &mut found {
            credential.modules = users(&connection, &credential.id)?;
        }
        Ok(found)
    }

    /// L'identifiant `id`, à qui qu'il soit, sans ce qu'il contient.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou si la base ne se lit pas.
    pub fn find(&self, id: &str) -> Result<Credential, Error> {
        let owner: Option<String> = self
            .lock()
            .query_row("SELECT owner FROM credentials WHERE id = ?", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(broken)?;
        let all = self.list(&owner.ok_or_else(unknown)?)?;
        let mut all = all.into_iter();
        all.find(|known| known.id == id).ok_or_else(unknown)
    }

    /// Donne l'identifiant `id` à `owner`, ou le rend à la maison si c'est vide. Les modules
    /// d'un autre n'y ont plus droit.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou si l'écriture échoue.
    pub fn give(&self, id: &str, owner: &str) -> Result<(), Error> {
        let known = self.find(id)?;
        let connection = self.lock();
        connection
            .execute("UPDATE credentials SET owner = ? WHERE id = ?", [owner, id])
            .map_err(broken)?;
        for module in known.modules {
            if !owner.is_empty() && owner_of(&module) != owner {
                connection
                    .execute(
                        "DELETE FROM loans WHERE credential = ? AND module = ?",
                        [id, &module],
                    )
                    .map_err(broken)?;
            }
        }
        Ok(())
    }

    /// Lit l'identifiant `id` et ce qu'il contient ; ne doit jamais sortir vers un module.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus ou ne se lit pas.
    pub fn read(&self, id: &str) -> Result<(Credential, Content), Error> {
        let connection = self.lock();
        let found = connection
            .query_row(
                "SELECT id, owner, kind, service, label, ready, used, scopes, sealed
                 FROM credentials WHERE id = ?",
                [id],
                |row| Ok((credential(row)?, row.get::<_, Vec<u8>>(8)?)),
            )
            .optional()
            .map_err(broken)?;
        let (mut credential, sealed) = found.ok_or_else(unknown)?;
        credential.modules = users(&connection, id)?;
        Ok((credential, self.unseal(id, &sealed)?))
    }

    /// Note les droits que le service a accordés à `id`.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus, ou si l'écriture échoue.
    pub fn set_scopes(&self, id: &str, scopes: &[String]) -> Result<(), Error> {
        let scopes = serde_json::to_string(scopes)
            .map_err(|error| Error::config(tr!("identifiant non enregistré")).with_source(error))?;
        let changed = self.lock().execute(
            "UPDATE credentials SET scopes = ? WHERE id = ?",
            params![scopes, id],
        );
        known(changed.map_err(broken)?)
    }

    /// Ceux d'`owner` qui conviennent à ce que cherche un module, à lui proposer.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne se lit pas.
    pub fn fitting(&self, owner: &str, need: &Need) -> Result<Vec<Credential>, Error> {
        let mut found = self.list(owner)?;
        found.retain(|credential| {
            credential.kind == need.kind && credential.service.eq_ignore_ascii_case(&need.service)
        });
        Ok(found)
    }

    /// Permet à `module` de se servir d'`id` pour ce besoin, vers ces adresses et elles
    /// seules. À n'appeler que d'un toucher de la personne.
    ///
    /// # Errors
    ///
    /// Échoue si `id` n'existe plus ou n'est pas de cette sorte, ou si l'écriture échoue.
    pub fn lend(&self, id: &str, module: &str, need: &Need) -> Result<(), Error> {
        let unreadable =
            |error| Error::config(tr!("identifiant non enregistré")).with_source(error);
        let hosts = serde_json::to_string(&need.hosts).map_err(unreadable)?;
        let scopes = serde_json::to_string(&need.scopes).map_err(unreadable)?;
        let connection = self.lock();
        // Celui d'une personne ne sert qu'à ses modules ; celui de la maison sert à tous.
        let kind: Option<String> = connection
            .query_row(
                "SELECT kind FROM credentials WHERE id = ? AND owner IN ('', ?)",
                [id, owner_of(module)],
                |row| row.get(0),
            )
            .optional()
            .map_err(broken)?;
        if kind.as_deref() != Some(need.kind.name()) {
            return Err(unknown());
        }
        connection
            .execute(
                "INSERT OR REPLACE INTO loans (module, need, credential, hosts, scopes)
                 VALUES (?, ?, ?, ?, ?)",
                params![module, need.name, id, hosts, scopes],
            )
            .map_err(broken)?;
        connection
            .execute(
                "DELETE FROM refusals WHERE module = ? AND need = ?",
                [module, &need.name],
            )
            .map_err(broken)?;
        Ok(())
    }

    /// Retient que la personne a refusé ce besoin : il ne sera plus demandé sans un geste.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn refuse(&self, module: &str, need: &str) -> Result<(), Error> {
        self.lock()
            .execute(
                "INSERT OR IGNORE INTO refusals (module, need) VALUES (?, ?)",
                [module, need],
            )
            .map_err(broken)?;
        Ok(())
    }

    /// Vrai si la personne a refusé ce besoin.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne se lit pas.
    pub fn is_refused(&self, module: &str, need: &str) -> Result<bool, Error> {
        self.lock()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM refusals WHERE module = ? AND need = ?)",
                [module, need],
                |row| row.get(0),
            )
            .map_err(broken)
    }

    /// Ce que `module` peut utiliser, et rien des autres.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne se lit pas. Un identifiant illisible n'arrête pas les autres : il
    /// revient comme expiré, sans contenu.
    pub fn loans(&self, module: &str) -> Result<Vec<Loan>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare(
                "SELECT id, owner, kind, service, label, ready, used, credentials.scopes, sealed,
                 need, hosts, loans.scopes FROM loans JOIN credentials ON id = credential WHERE module = ? ORDER BY need",
            )
            .map_err(broken)?;
        let rows = query
            .query_map([module], |row| {
                let texts = |column| {
                    let text: String = row.get(column)?;
                    // Mal écrite, une liste ne permet rien.
                    Ok::<Vec<String>, rusqlite::Error>(
                        serde_json::from_str(&text).unwrap_or_default(),
                    )
                };
                let credential = credential(row)?;
                let need = Need {
                    name: row.get(9)?,
                    kind: credential.kind,
                    service: credential.service.clone(),
                    hosts: texts(10)?,
                    scopes: texts(11)?,
                };
                let sealed: Vec<u8> = row.get(8)?;
                Ok((credential, need, sealed))
            })
            .map_err(broken)?;
        let rows: Vec<_> = rows.collect::<Result<_, _>>().map_err(broken)?;
        let mut loans = Vec::new();
        for (mut credential, need, sealed) in rows {
            credential.modules = users(&connection, &credential.id)?;
            let content = self.unseal(&credential.id, &sealed).unwrap_or_else(|error| {
                tracing::error!(credential = credential.id, %error, "{}", tr!("identifiant illisible"));
                credential.ready = false;
                Content::default()
            });
            loans.push(Loan {
                credential,
                need,
                content,
            });
        }
        Ok(loans)
    }

    /// Note que `id` vient de servir, à `now` en millisecondes depuis 1970.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn touch(&self, id: &str, now: u64) -> Result<(), Error> {
        let now = i64::try_from(now).unwrap_or(i64::MAX);
        self.lock()
            .execute(
                "UPDATE credentials SET used = ? WHERE id = ?",
                params![now, id],
            )
            .map_err(broken)?;
        Ok(())
    }

    /// Retire l'accès de `module` à `id`, et l'efface si plus aucun module ne s'en sert. Rend
    /// vrai s'il a été effacé.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn release(&self, id: &str, module: &str) -> Result<bool, Error> {
        self.withdraw(module, Some(id))
            .map(|removed| !removed.is_empty())
    }

    /// Retire tous les accès de `module`, qu'on désinstalle. Rend le nom de ce que lui seul
    /// utilisait, et qui est effacé.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue ; rien n'est alors changé.
    pub fn forget(&self, module: &str) -> Result<Vec<String>, Error> {
        self.withdraw(module, None)
    }

    fn withdraw(&self, module: &str, id: Option<&str>) -> Result<Vec<String>, Error> {
        let mut connection = self.lock();
        let change = connection.transaction().map_err(broken)?;
        let removed = {
            // Seulement ce que ce module utilisait : un identifiant que personne n'emploie
            // encore vient d'être saisi, et ne le regarde pas.
            let mut query = change
                .prepare(
                    "DELETE FROM loans WHERE module = ?1 AND (?2 IS NULL OR credential = ?2)
                     RETURNING credential",
                )
                .map_err(broken)?;
            let freed = query
                .query_map(params![module, id], |row| row.get::<_, String>(0))
                .map_err(broken)?;
            let freed: Vec<String> = freed.collect::<Result<_, _>>().map_err(broken)?;
            let mut removed = Vec::new();
            for id in freed {
                let label = change
                    .query_row(
                        "DELETE FROM credentials WHERE id = ?1
                         AND NOT EXISTS (SELECT 1 FROM loans WHERE credential = ?1)
                         RETURNING label",
                        [&id],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(broken)?;
                removed.extend(label);
            }
            removed
        };
        if id.is_none() {
            change
                .execute("DELETE FROM refusals WHERE module = ?", [module])
                .map_err(broken)?;
        }
        change.commit().map_err(broken)?;
        Ok(removed)
    }
}

fn unknown() -> Error {
    Error::config(tr!("cet identifiant n’existe plus"))
}

fn known(changed: usize) -> Result<(), Error> {
    if changed == 0 { Err(unknown()) } else { Ok(()) }
}

fn credential(row: &Row<'_>) -> rusqlite::Result<Credential> {
    let kind: String = row.get(2)?;
    let used: Option<i64> = row.get(6)?;
    let scopes: String = row.get(7)?;
    Ok(Credential {
        id: row.get(0)?,
        owner: row.get(1)?,
        kind: Kind::parse(&kind).ok_or(rusqlite::Error::InvalidQuery)?,
        service: row.get(3)?,
        label: row.get(4)?,
        ready: row.get(5)?,
        used: used.and_then(|time| u64::try_from(time).ok()),
        scopes: serde_json::from_str(&scopes).unwrap_or_default(),
        modules: Vec::new(),
    })
}

fn users(connection: &Connection, id: &str) -> Result<Vec<String>, Error> {
    let mut query = connection
        .prepare_cached("SELECT DISTINCT module FROM loans WHERE credential = ? ORDER BY module")
        .map_err(broken)?;
    let found = query.query_map([id], |row| row.get(0)).map_err(broken)?;
    found.collect::<Result<_, _>>().map_err(broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(name: &str, host: &str) -> Need {
        Need {
            name: name.to_owned(),
            kind: Kind::Token,
            service: "Maison".to_owned(),
            hosts: vec![host.to_owned()],
            scopes: Vec::new(),
        }
    }

    fn token(secret: &str) -> Content {
        Content {
            username: String::new(),
            secret: Secret::new(secret),
        }
    }

    const HOME: (Kind, &str, &str) = (Kind::Token, "maison", "Jeton du salon");

    #[test]
    fn un_module_ne_voit_que_ce_qu_on_lui_prete() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::open(folder.path()).unwrap();
        let id = vault.add("", HOME, &token("jeton-1234")).unwrap();
        assert_eq!(vault.loans("a.un").unwrap(), []);
        let wanted = need("api", "ha.local:8123");
        assert_eq!(vault.fitting("", &wanted).unwrap()[0].id, id);
        // Ni une autre personne, ni un autre service, ni une autre sorte.
        assert_eq!(vault.fitting("léa", &wanted).unwrap(), []);
        let other = Need {
            service: "ailleurs".to_owned(),
            ..wanted.clone()
        };
        assert_eq!(vault.fitting("", &other).unwrap(), []);
        let login = Need {
            kind: Kind::Login,
            ..wanted.clone()
        };
        vault.lend(&id, "a.un", &login).unwrap_err();
        vault.lend("0000000000000000", "a.un", &wanted).unwrap_err();

        vault.lend(&id, "a.un", &wanted).unwrap();
        let loans = vault.loans("a.un").unwrap();
        assert_eq!(loans[0].content.secret.reveal(), "jeton-1234");
        assert_eq!(loans[0].need.hosts, ["ha.local:8123"]);
        assert_eq!(vault.loans("a.deux").unwrap(), []);
        assert!(!format!("{loans:?}").contains("1234"));
    }

    #[test]
    fn retirer_l_un_laisse_l_autre() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::open(folder.path()).unwrap();
        let shared = vault.add("", HOME, &token("partagé")).unwrap();
        let alone = vault
            .add("", (Kind::Token, "x", "Seul"), &token("seul"))
            .unwrap();
        let fresh = vault
            .add("", (Kind::Token, "y", "Neuf"), &token("neuf"))
            .unwrap();
        vault.lend(&shared, "a.un", &need("api", "a.ca")).unwrap();
        vault.lend(&shared, "a.deux", &need("api", "b.ca")).unwrap();
        vault.lend(&alone, "a.un", &need("x", "x.ca")).unwrap();
        assert_eq!(vault.list("").unwrap()[0].modules, ["a.deux", "a.un"]);
        // Désinstallé, il emporte ce que lui seul utilisait, et rien d'autre.
        assert_eq!(vault.forget("a.un").unwrap(), ["Seul"]);
        let left: Vec<String> = vault
            .list("")
            .unwrap()
            .into_iter()
            .map(|credential| credential.id)
            .collect();
        assert!(left.contains(&shared) && left.contains(&fresh) && left.len() == 2);
        assert_eq!(vault.loans("a.deux").unwrap().len(), 1);
        // Un module ne peut rien effacer qu'il n'utilise pas.
        assert!(!vault.release(&fresh, "a.deux").unwrap());
        assert!(vault.release(&shared, "a.deux").unwrap());
        assert_eq!(vault.list("").unwrap().len(), 1);
        // Effacé par la personne, il quitte aussi les modules.
        vault.lend(&fresh, "a.deux", &need("api", "y.ca")).unwrap();
        vault.remove(&fresh).unwrap();
        assert_eq!(vault.loans("a.deux").unwrap(), []);
        vault.remove(&fresh).unwrap_err();
    }

    #[test]
    fn remplacer_garde_les_accords() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::open(folder.path()).unwrap();
        let id = vault.add("", HOME, &token("ancien")).unwrap();
        vault.lend(&id, "a.un", &need("api", "a.ca")).unwrap();
        vault.expire(&id).unwrap();
        assert!(!vault.loans("a.un").unwrap()[0].credential.ready);
        vault.replace(&id, &token("nouveau")).unwrap();
        vault.touch(&id, 42).unwrap();
        // Tout survit à une fermeture.
        drop(vault);
        let vault = Vault::open(folder.path()).unwrap();
        let loan = vault.loans("a.un").unwrap().remove(0);
        assert_eq!(loan.content.secret.reveal(), "nouveau");
        assert!(loan.credential.ready);
        assert_eq!(loan.credential.used, Some(42));
        vault.replace(&id, &token("")).unwrap_err();
        vault.add("", HOME, &token("")).unwrap_err();
    }

    #[test]
    fn la_base_seule_ne_dit_rien() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::open(folder.path()).unwrap();
        let login = Content {
            username: "lea@exemple.ca".to_owned(),
            secret: Secret::new("jeton-1234"),
        };
        let first = vault.add("", HOME, &login).unwrap();
        let second = vault.add("", HOME, &token("autre-5678")).unwrap();
        vault.lend(&first, "a.un", &need("un", "a.ca")).unwrap();
        vault.lend(&second, "a.un", &need("zwei", "a.ca")).unwrap();
        // Échanger deux secrets dans la base les rend illisibles, sans arrêter le module.
        vault
            .lock()
            .execute(
                "UPDATE credentials SET sealed = (SELECT sealed FROM credentials WHERE id = ?)",
                [&first],
            )
            .unwrap();
        let loans = vault.loans("a.un").unwrap();
        let ready: Vec<bool> = loans.iter().map(|loan| loan.credential.ready).collect();
        assert_eq!(ready, [true, false]);
        assert!(loans[1].content.secret.is_empty());
        drop(vault);
        for entry in fs::read_dir(folder.path()).unwrap() {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            for secret in ["jeton-1234", "autre-5678", "lea@exemple.ca"] {
                let secret = secret.as_bytes();
                assert!(!bytes.windows(secret.len()).any(|part| part == secret));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&path).unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "{}", path.display());
            }
        }
        // Une clé perdue se dit ; en faire une autre perdrait tout en silence.
        fs::remove_file(folder.path().join(KEY)).unwrap();
        Vault::open(folder.path()).unwrap_err();
        assert!(!folder.path().join(KEY).exists());
    }
}
