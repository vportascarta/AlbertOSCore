//! Base SQLite de l'appareil : conversations relues à l'écran, traces de débogage, journal
//! des échanges, favoris et derniers médias écoutés.
//!
//! Les traces y arrivent par lots, toutes les quelques secondes : écrire à chaque
//! message d'un module userait la carte mémoire. Ce qui est effacé est écrasé.

use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use albertos_i18n::tr;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::Value;

use crate::Error;
use crate::conversation::Conversation;
use crate::journal::Entry;
use crate::media::{Hearing, Kept, Kind, Origin};
use crate::people::{Who, owner_of};

/// Attente avant d'écrire ce qui s'est accumulé.
const DELAY: Duration = Duration::from_secs(5);
/// Échanges gardés, toutes sources confondues.
const MAX_ENTRIES: u32 = 20_000;
/// Traces de conversation gardées, avec toutes leurs étapes.
const MAX_TRACES: u32 = 500;
/// Notifications de module reconnues si elles reviennent.
const MAX_SEEN: u32 = 2_000;
/// Conversations gardées pour l'écran.
const MAX_TALKS: u32 = 1_000;
/// Au-delà, une trace est gardée sans ses données brutes.
const MAX_TRACE: usize = 512 * 1024;
/// Échanges en attente ; plus loin, la base est en panne et les plus vieux partent.
const MAX_PENDING: usize = 5_000;
/// Favoris au plus.
const MAX_FAVORITES: u32 = 200;
/// Derniers médias montrés.
const MAX_OPENED: u32 = 20;
/// Médias ouverts dont on retient le moment où l'on s'est arrêté.
const MAX_MEDIA: u32 = 500;
/// Médias dont on retient qu'ils ont été écoutés jusqu'au bout.
const MAX_HEARD: u32 = 5_000;
/// Résultats rendus d'un coup.
const MAX_RESULTS: u32 = 200;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA secure_delete = ON;
CREATE TABLE IF NOT EXISTS talks (
    id INTEGER PRIMARY KEY AUTOINCREMENT, time INTEGER NOT NULL, title TEXT NOT NULL,
    requests INTEGER NOT NULL, words TEXT NOT NULL, items TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS traces (
    id INTEGER PRIMARY KEY, time INTEGER NOT NULL, summary TEXT NOT NULL,
    words TEXT NOT NULL, content TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS journal (
    id INTEGER PRIMARY KEY, time INTEGER NOT NULL, source TEXT NOT NULL, kind TEXT NOT NULL,
    summary TEXT NOT NULL, detail TEXT NOT NULL, failed INTEGER NOT NULL, duration INTEGER) STRICT;
CREATE INDEX IF NOT EXISTS journal_source ON journal (source, id);
CREATE TABLE IF NOT EXISTS reminders (
    id INTEGER PRIMARY KEY AUTOINCREMENT, content TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS works (
    id INTEGER PRIMARY KEY AUTOINCREMENT, content TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS seen (
    key TEXT PRIMARY KEY, mark INTEGER NOT NULL, time INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS media (
    source TEXT NOT NULL, item TEXT NOT NULL, title TEXT NOT NULL, subtitle TEXT NOT NULL,
    cover TEXT NOT NULL, kind TEXT NOT NULL,
    favorite INTEGER, opened INTEGER, position REAL, PRIMARY KEY (source, item)) STRICT;
CREATE TABLE IF NOT EXISTS heard (
    source TEXT NOT NULL, item TEXT NOT NULL, PRIMARY KEY (source, item)) STRICT;
CREATE TABLE IF NOT EXISTS uses (
    module TEXT NOT NULL, permission TEXT NOT NULL, time INTEGER NOT NULL,
    PRIMARY KEY (module, permission)) STRICT;
";

/// Ce que l'on cherche ; un critère vide ou nul ne filtre rien.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Search {
    /// Mots, tous présents, sans égard aux accents ni aux majuscules.
    pub text: String,
    /// Module, ou `assistant`.
    pub source: String,
    /// Nature de l'échange, telle qu'écrite en JSON.
    pub kind: String,
    /// Seulement les échecs.
    pub failed: bool,
    /// Premier moment, en millisecondes depuis 1970.
    pub since: u64,
    /// Premier moment exclu.
    pub until: u64,
    /// Seulement ce qui précède ce numéro, pour lire la suite.
    pub before: u64,
    /// Nombre de résultats, 50 si nul.
    pub limit: u32,
    /// Qui cherche ; jamais lu d'une demande.
    #[serde(skip)]
    pub who: Who,
}

impl Search {
    pub(crate) fn count(&self) -> u32 {
        match self.limit {
            0 => 50,
            limit => limit.min(MAX_RESULTS),
        }
    }

    pub(crate) fn accepts(&self, id: u64, time: u64, words: &str) -> bool {
        (self.before == 0 || id < self.before)
            && time >= self.since
            && (self.until == 0 || time < self.until)
            && contains(words, &fold(&self.text))
    }
}

/// Conversation gardée pour l'écran, sans son contenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    /// Numéro.
    pub id: u64,
    /// Fin, en millisecondes depuis 1970.
    pub time: u64,
    /// Première demande.
    pub title: String,
    /// Nombre de demandes.
    pub requests: u32,
}

#[derive(Default)]
struct Pending {
    entries: Vec<Entry>,
    traces: Vec<Conversation>,
}

struct Inner {
    connection: Mutex<Connection>,
    pending: Mutex<Pending>,
}

/// Base ouverte ; les clones désignent la même.
#[derive(Clone)]
pub struct Database {
    inner: Arc<Inner>,
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Database").finish_non_exhaustive()
    }
}

fn failed(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::config(tr!("Historique inaccessible")).with_source(error)
}

/// Vrai si `SQLite` dit que le fichier lui-même est abîmé.
fn is_broken(error: &Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    std::error::Error::source(error)
        .and_then(|cause| cause.downcast_ref::<rusqlite::Error>())
        .and_then(rusqlite::Error::sqlite_error_code)
        .is_some_and(|code| matches!(code, DatabaseCorrupt | NotADatabase))
}

fn signed(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

fn number(row: &Row<'_>, column: usize) -> rusqlite::Result<u64> {
    Ok(u64::try_from(row.get::<_, i64>(column)?).unwrap_or(0))
}

/// Retire majuscules et accents, pour chercher comme on tape.
#[must_use]
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for letter in text.chars().flat_map(char::to_lowercase) {
        let letter = match letter {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ÿ' | 'ý' => 'y',
            '’' => '\'',
            'œ' => {
                folded.push('o');
                'e'
            }
            'æ' => {
                folded.push('a');
                'e'
            }
            other => other,
        };
        folded.push(letter);
    }
    folded
}

/// Vrai si chaque mot de `folded` est dans `text`.
fn contains(text: &str, folded: &str) -> bool {
    if folded.trim().is_empty() {
        return true;
    }
    let text = fold(text);
    folded.split_whitespace().all(|word| text.contains(word))
}

impl Database {
    /// Ouvre ou crée la base ; un fichier abîmé est mis de côté.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est pas accessible en écriture.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let connection = match connect(path) {
            Ok(connection) => connection,
            // Un disque plein ou occupé passera ; seul un fichier abîmé se remplace.
            Err(error) if !is_broken(&error) => return Err(error),
            Err(error) => {
                tracing::error!(%error, "{}", tr!("historique illisible, remplacé par un neuf"));
                for suffix in ["", "-wal", "-shm"] {
                    let mut file = path.as_os_str().to_owned();
                    file.push(suffix);
                    let mut aside = path.as_os_str().to_owned();
                    aside.push(".abime");
                    aside.push(suffix);
                    // Le fichier peut manquer : l'ouverture qui suit tranchera.
                    drop(fs::rename(file, aside));
                }
                connect(path)?
            }
        };
        let inner = Arc::new(Inner {
            connection: Mutex::new(connection),
            pending: Mutex::default(),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("historique".to_owned())
            .spawn(move || write_often(&weak))
            .map_err(failed)?;
        Ok(Self { inner })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.inner.connection()
    }

    /// Note que `module` vient de se servir de `permission`.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn note_use(&self, module: &str, permission: &str, time: u64) -> Result<(), Error> {
        self.lock()
            .execute(
                "INSERT OR REPLACE INTO uses (module, permission, time) VALUES (?, ?, ?)",
                params![module, permission, signed(time)],
            )
            .map_err(failed)?;
        Ok(())
    }

    /// Dernier usage de chaque permission : module, permission, moment.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn uses(&self) -> Result<Vec<(String, String, u64)>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare("SELECT module, permission, time FROM uses")
            .map_err(failed)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, number(row, 2)?)));
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Oublie les usages d'un module retiré.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_uses(&self, module: &str) -> Result<(), Error> {
        self.lock()
            .execute("DELETE FROM uses WHERE module = ?", [module])
            .map_err(failed)?;
        Ok(())
    }

    pub(crate) fn add_entry(&self, entry: Entry) {
        let mut pending = self.inner.pending();
        if pending.entries.len() >= MAX_PENDING {
            pending.entries.remove(0);
        }
        pending.entries.push(entry);
    }

    pub(crate) fn add_trace(&self, trace: Conversation) {
        self.inner.pending().traces.push(trace);
    }

    /// Écrit tout de suite ce qui attend.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn flush(&self) -> Result<(), Error> {
        self.inner.flush()
    }

    /// Échanges trouvés, du plus récent au plus ancien.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn entries(&self, search: &Search) -> Result<Vec<Entry>, Error> {
        self.flush()?;
        let connection = self.lock();
        let mut query = connection
            .prepare_cached(
                "SELECT id, time, source, kind, summary, detail, failed, duration FROM journal
                 WHERE (?1 = 0 OR id < ?1) AND time >= ?2 AND (?3 = 0 OR time < ?3)
                   AND (?4 = '' OR source = ?4) AND (?5 = '' OR kind = ?5) AND failed >= ?6
                   AND (?7 = '' OR contains(source || ' ' || summary || ' ' || detail, ?7))
                   AND owner_of(source) IN (?9, ?10)
                 ORDER BY id DESC LIMIT ?8",
            )
            .map_err(failed)?;
        let [house, own] = search.who.reads();
        let rows = query.query_map(
            params![
                signed(search.before),
                signed(search.since),
                signed(search.until),
                search.source,
                search.kind,
                search.failed,
                fold(search.text.trim()),
                search.count(),
                house,
                own
            ],
            entry,
        );
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Derniers échanges de chaque source, du plus ancien au plus récent.
    pub(crate) fn latest_entries(&self, per_source: usize) -> Result<Vec<Entry>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare(
                "SELECT id, time, source, kind, summary, detail, failed, duration FROM (
                   SELECT *, row_number() OVER (PARTITION BY source ORDER BY id DESC) AS rank
                   FROM journal) WHERE rank <= ?1 ORDER BY id",
            )
            .map_err(failed)?;
        let rows = query.query_map([i64::try_from(per_source).unwrap_or(i64::MAX)], entry);
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Traces trouvées, sans leurs étapes, de la plus récente à la plus ancienne.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub(crate) fn traces(&self, search: &Search) -> Result<Vec<Conversation>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare_cached(
                "SELECT summary FROM traces
                 WHERE (?1 = 0 OR id < ?1) AND time >= ?2 AND (?3 = 0 OR time < ?3)
                   AND (?4 = '' OR contains(words, ?4)) AND owner IN (?6, ?7)
                 ORDER BY id DESC LIMIT ?5",
            )
            .map_err(failed)?;
        let [house, own] = search.who.hears();
        let rows = query.query_map(
            params![
                signed(search.before),
                signed(search.since),
                signed(search.until),
                fold(search.text.trim()),
                search.count(),
                house,
                own
            ],
            |row| row.get::<_, String>(0),
        );
        let texts: Vec<String> = rows.and_then(Iterator::collect).map_err(failed)?;
        // Une trace d'une version précédente peut être illisible : elle est passée.
        Ok(texts
            .iter()
            .filter_map(|text| serde_json::from_str(text).ok())
            .collect())
    }

    /// Trace complète.
    pub(crate) fn trace(&self, id: u64) -> Result<Option<Conversation>, Error> {
        let text: Option<String> = self
            .lock()
            .query_row(
                "SELECT content FROM traces WHERE id = ?1",
                [signed(id)],
                |row| row.get(0),
            )
            .optional()
            .map_err(failed)?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Plus grand numéro de trace.
    pub(crate) fn last_trace(&self) -> Result<u64, Error> {
        self.lock()
            .query_row("SELECT coalesce(max(id), 0) FROM traces", [], |row| {
                number(row, 0)
            })
            .map_err(failed)
    }

    /// Garde une conversation pour l'écran ; `words` sert à la retrouver.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn add_talk(
        &self,
        owner: &str,
        talk: &Talk,
        words: &str,
        items: &str,
    ) -> Result<(), Error> {
        let connection = self.lock();
        connection
            .execute(
                "INSERT INTO talks (time, title, requests, words, items, owner)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    signed(talk.time),
                    talk.title,
                    talk.requests,
                    words,
                    items,
                    owner
                ],
            )
            .and_then(|_| prune(&connection, "talks", MAX_TALKS))
            .map_err(failed)
    }

    /// Conversations gardées d'`owner` qui contiennent `text`, de la plus récente à la plus ancienne.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn talks(&self, owner: &str, text: &str) -> Result<Vec<Talk>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare_cached(
                "SELECT id, time, title, requests FROM talks
                 WHERE (?1 = '' OR contains(words, ?1)) AND owner = ?3 ORDER BY id DESC LIMIT ?2",
            )
            .map_err(failed)?;
        let rows = query.query_map(params![fold(text.trim()), MAX_RESULTS, owner], |row| {
            Ok(Talk {
                id: number(row, 0)?,
                time: number(row, 1)?,
                title: row.get(2)?,
                requests: row.get(3)?,
            })
        });
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Moment et contenu d'une conversation, tels que donnés à [`Database::add_talk`].
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn talk(&self, owner: &str, id: u64) -> Result<Option<(u64, String)>, Error> {
        self.lock()
            .query_row(
                "SELECT time, items FROM talks WHERE id = ?1 AND owner = ?2",
                params![signed(id), owner],
                |row| Ok((number(row, 0)?, row.get(1)?)),
            )
            .optional()
            .map_err(failed)
    }

    /// Minuteurs et rappels, tels que donnés à [`Database::save_reminder`].
    pub(crate) fn reminders(&self) -> Result<Vec<(u64, String)>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare("SELECT id, content FROM reminders ORDER BY id")
            .map_err(failed)?;
        let rows = query.query_map([], |row| Ok((number(row, 0)?, row.get(1)?)));
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Ajoute un minuteur ou un rappel et rend son numéro.
    pub(crate) fn add_reminder(&self, content: &str) -> Result<u64, Error> {
        self.durably(|connection| {
            connection.execute("INSERT INTO reminders (content) VALUES (?1)", [content])?;
            Ok(u64::try_from(connection.last_insert_rowid()).unwrap_or(0))
        })
    }

    pub(crate) fn save_reminder(&self, id: u64, content: &str) -> Result<(), Error> {
        self.durably(|connection| {
            connection.execute(
                "UPDATE reminders SET content = ?2 WHERE id = ?1",
                params![signed(id), content],
            )?;
            Ok(())
        })
    }

    pub(crate) fn forget_reminder(&self, id: u64) -> Result<(), Error> {
        self.durably(|connection| {
            connection.execute("DELETE FROM reminders WHERE id = ?1", [signed(id)])?;
            Ok(())
        })
    }

    /// Travaux en arrière-plan, tels que donnés à [`Database::save_work`].
    pub(crate) fn works(&self) -> Result<Vec<(u64, String)>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare("SELECT id, content FROM works ORDER BY id")
            .map_err(failed)?;
        let rows = query.query_map([], |row| Ok((number(row, 0)?, row.get(1)?)));
        rows.and_then(Iterator::collect).map_err(failed)
    }

    pub(crate) fn add_work(&self, content: &str) -> Result<u64, Error> {
        self.durably(|connection| {
            connection.execute("INSERT INTO works (content) VALUES (?1)", [content])?;
            Ok(u64::try_from(connection.last_insert_rowid()).unwrap_or(0))
        })
    }

    pub(crate) fn save_work(&self, id: u64, content: &str) -> Result<(), Error> {
        self.durably(|connection| {
            connection.execute(
                "UPDATE works SET content = ?2 WHERE id = ?1",
                params![signed(id), content],
            )?;
            Ok(())
        })
    }

    pub(crate) fn forget_work(&self, id: u64) -> Result<(), Error> {
        self.durably(|connection| {
            connection.execute("DELETE FROM works WHERE id = ?1", [signed(id)])?;
            Ok(())
        })
    }

    /// Note qu'une notification de module est arrivée ; rend faux si elle l'était déjà,
    /// avec le même contenu.
    pub(crate) fn see(&self, key: &str, mark: i64, time: u64) -> Result<bool, Error> {
        let connection = self.lock();
        let fresh = connection
            .execute(
                "INSERT INTO seen (key, mark, time) VALUES (?1, ?2, ?3)
                 ON CONFLICT (key) DO UPDATE SET mark = ?2, time = ?3 WHERE mark <> ?2",
                params![key, mark, signed(time)],
            )
            .map_err(failed)?;
        connection
            .execute(
                "DELETE FROM seen WHERE key IN
                 (SELECT key FROM seen ORDER BY time DESC LIMIT -1 OFFSET ?1)",
                [MAX_SEEN],
            )
            .map_err(failed)?;
        Ok(fresh > 0)
    }

    /// Oublie une notification de module : elle pourra revenir.
    pub(crate) fn unsee(&self, key: &str) -> Result<(), Error> {
        self.lock()
            .execute("DELETE FROM seen WHERE key = ?1", [key])
            .map(drop)
            .map_err(failed)
    }

    /// Médias favoris, du plus ancien au plus récent.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn favorites(&self) -> Result<Vec<Kept>, Error> {
        self.kept("favorite IS NOT NULL ORDER BY favorite")
    }

    /// Derniers médias ouverts, le plus récent d'abord.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn opened(&self) -> Result<Vec<Kept>, Error> {
        self.kept(&format!(
            "opened IS NOT NULL ORDER BY opened DESC LIMIT {MAX_OPENED}"
        ))
    }

    /// Médias qui répondent à `which`, écrit dans ce fichier.
    fn kept(&self, which: &str) -> Result<Vec<Kept>, Error> {
        let connection = self.lock();
        let mut query = connection
            .prepare_cached(&format!(
                "SELECT source, item, title, subtitle, cover, kind FROM media WHERE {which}"
            ))
            .map_err(failed)?;
        let rows = query.query_map([], |row| {
            Ok(Kept {
                origin: Origin {
                    source: row.get(0)?,
                    item: row.get(1)?,
                },
                title: row.get(2)?,
                subtitle: row.get(3)?,
                cover: row.get(4)?,
                kind: Kind::from_name(row.get_ref(5)?.as_str()?),
            })
        });
        rows.and_then(Iterator::collect).map_err(failed)
    }

    /// Vrai si `origin` est un favori.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn is_favorite(&self, origin: &Origin) -> Result<bool, Error> {
        self.lock()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM media
                 WHERE source = ?1 AND item = ?2 AND favorite IS NOT NULL)",
                [&origin.source, &origin.item],
                |row| row.get(0),
            )
            .map_err(failed)
    }

    /// Ajoute un favori, ou le retire. Rend faux s'il y en a déjà trop.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn set_favorite(&self, kept: &Kept, favorite: bool) -> Result<bool, Error> {
        self.durably(|connection| {
            if !favorite {
                connection.execute(
                    "UPDATE media SET favorite = NULL WHERE source = ?1 AND item = ?2",
                    [&kept.origin.source, &kept.origin.item],
                )?;
                return forget_unkept(connection).map(|()| true);
            }
            let count: u32 =
                connection.query_row("SELECT count(favorite) FROM media", [], |row| row.get(0))?;
            if count >= MAX_FAVORITES {
                return Ok(false);
            }
            note_media(connection, kept)?;
            connection.execute(
                "UPDATE media SET favorite = (SELECT coalesce(max(favorite), 0) + 1 FROM media)
                 WHERE source = ?1 AND item = ?2 AND favorite IS NULL",
                [&kept.origin.source, &kept.origin.item],
            )?;
            Ok(true)
        })
    }

    /// Note le média qui vient de s'ouvrir.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn note_opened(&self, kept: &Kept) -> Result<(), Error> {
        let mut connection = self.lock();
        let work = |connection: &Connection| {
            note_media(connection, kept)?;
            connection.execute(
                "UPDATE media SET opened = (SELECT coalesce(max(opened), 0) + 1 FROM media)
                 WHERE source = ?1 AND item = ?2",
                [&kept.origin.source, &kept.origin.item],
            )?;
            forget_unkept(connection)
        };
        let transaction = connection.transaction().map_err(failed)?;
        work(&transaction)
            .and_then(|()| transaction.commit())
            .map_err(failed)
    }

    /// Moment, en secondes, où l'on s'est arrêté dans `origin`.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn position(&self, origin: &Origin) -> Result<Option<f64>, Error> {
        self.lock()
            .query_row(
                "SELECT position FROM media WHERE source = ?1 AND item = ?2",
                [&origin.source, &origin.item],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(failed)
    }

    /// Retient ce moment pour un média déjà noté ; rien l'oublie.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn set_position(&self, origin: &Origin, position: Option<f64>) -> Result<(), Error> {
        self.lock()
            .execute(
                "UPDATE media SET position = ?3 WHERE source = ?1 AND item = ?2",
                params![origin.source, origin.item, position],
            )
            .map(drop)
            .map_err(failed)
    }

    /// Jusqu'où l'on a écouté `origin`.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn hearing(&self, origin: &Origin) -> Result<Hearing, Error> {
        if self
            .position(origin)?
            .is_some_and(|position| position > 0.0)
        {
            return Ok(Hearing::Started);
        }
        let heard: bool = self
            .lock()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM heard WHERE source = ?1 AND item = ?2)",
                [&origin.source, &origin.item],
                |row| row.get(0),
            )
            .map_err(failed)?;
        Ok(if heard { Hearing::Done } else { Hearing::New })
    }

    /// Retient que `origin` a été écouté jusqu'au bout ; il repartira du début.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn set_heard(&self, origin: &Origin) -> Result<(), Error> {
        self.set_position(origin, None)?;
        let connection = self.lock();
        connection
            .execute(
                "INSERT OR REPLACE INTO heard (source, item) VALUES (?1, ?2)",
                [&origin.source, &origin.item],
            )
            .and_then(|_| {
                connection.execute(
                    "DELETE FROM heard WHERE rowid <= (SELECT max(rowid) FROM heard) - ?1",
                    [MAX_HEARD],
                )
            })
            .map(drop)
            .map_err(failed)
    }

    /// Efface les derniers écoutés ; les favoris restent, avec leur moment.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_opened(&self) -> Result<(), Error> {
        let connection = self.lock();
        connection
            .execute_batch(
                "DELETE FROM media WHERE favorite IS NULL;
                 DELETE FROM heard;
                 UPDATE media SET opened = NULL;",
            )
            .and_then(|()| wipe(&connection))
            .map_err(failed)
    }

    /// Oublie `origin`, qui n'existe plus, et ce qui était dans ce dossier si c'en est un.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_item(&self, origin: &Origin) -> Result<(), Error> {
        let connection = self.lock();
        for table in ["media", "heard"] {
            connection
                .execute(
                    &format!(
                        "DELETE FROM {table} WHERE source = ?1
                         AND (item = ?2 OR substr(item, 1, length(?2) + 1) = ?2 || '/')"
                    ),
                    [&origin.source, &origin.item],
                )
                .map_err(failed)?;
        }
        Ok(())
    }

    /// Oublie tout ce qui vient de `source`, parce que son module est supprimé.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_media(&self, source: &str) -> Result<(), Error> {
        let connection = self.lock();
        connection
            .execute("DELETE FROM media WHERE source = ?1", [source])
            .and_then(|_| connection.execute("DELETE FROM heard WHERE source = ?1", [source]))
            .and_then(|_| wipe(&connection))
            .map_err(failed)
    }

    /// Écrit jusqu'au disque avant de rendre la main : une coupure de courant ne doit
    /// pas faire perdre un rappel que l'on vient de confirmer.
    fn durably<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, Error> {
        let connection = self.lock();
        let result = connection
            .execute_batch("PRAGMA synchronous = FULL")
            .and_then(|()| work(&connection));
        connection
            .execute_batch("PRAGMA synchronous = NORMAL")
            .map_err(failed)?;
        result.map_err(failed)
    }

    /// Efface une conversation gardée pour l'écran.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_talk(&self, owner: &str, id: u64) -> Result<(), Error> {
        let connection = self.lock();
        connection
            .execute(
                "DELETE FROM talks WHERE id = ?1 AND owner = ?2",
                params![signed(id), owner],
            )
            .and_then(|_| wipe(&connection))
            .map_err(failed)
    }

    /// Efface les conversations d'`owner` gardées pour l'écran.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_talks(&self, owner: &str) -> Result<(), Error> {
        let connection = self.lock();
        connection
            .execute("DELETE FROM talks WHERE owner = ?1", [owner])
            .and_then(|_| wipe(&connection))
            .map_err(failed)
    }

    /// Efface ces traces, même pas encore écrites.
    pub(crate) fn forget_some(&self, ids: &[u64]) -> Result<(), Error> {
        let connection = self.lock();
        let mut pending = self.inner.pending();
        pending.traces.retain(|trace| !ids.contains(&trace.id));
        drop(pending);
        ids.iter()
            .try_for_each(|id| {
                connection
                    .execute("DELETE FROM traces WHERE id = ?1", [signed(*id)])
                    .map(drop)
            })
            .and_then(|()| wipe(&connection))
            .map_err(failed)
    }

    pub(crate) fn forget_traces(&self, owner: &str) -> Result<(), Error> {
        let connection = self.lock();
        self.inner
            .pending()
            .traces
            .retain(|trace| trace.owner != owner);
        connection
            .execute("DELETE FROM traces WHERE owner = ?1", [owner])
            .and_then(|_| wipe(&connection))
            .map_err(failed)
    }

    /// Efface tout ce qui est à la personne `owner` : conversations, traces et journal.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget_owner(&self, owner: &str) -> Result<(), Error> {
        self.forget_talks(owner)?;
        self.flush()?;
        let connection = self.lock();
        for sql in [
            "DELETE FROM traces WHERE owner = ?1",
            "DELETE FROM journal WHERE owner_of(source) = ?1",
            "DELETE FROM uses WHERE owner_of(module) = ?1",
            "DELETE FROM media WHERE owner_of(source) = ?1",
            "DELETE FROM heard WHERE owner_of(source) = ?1",
            "DELETE FROM seen WHERE instr(key, '@' || ?1 || '/') > 0",
        ] {
            connection.execute(sql, [owner]).map_err(failed)?;
        }
        wipe(&connection).map_err(failed)
    }

    pub(crate) fn forget_entries(&self) -> Result<(), Error> {
        let connection = self.lock();
        self.inner.pending().entries.clear();
        connection
            .execute("DELETE FROM journal", [])
            .and_then(|_| wipe(&connection))
            .map_err(failed)
    }
}

impl Inner {
    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flush(&self) -> Result<(), Error> {
        // La connexion d'abord : un effacement ne peut pas s'intercaler.
        let mut connection = self.connection();
        let pending = std::mem::take(&mut *self.pending());
        if pending.entries.is_empty() && pending.traces.is_empty() {
            return Ok(());
        }
        write(&mut connection, &pending).map_err(failed)
    }
}

fn write_often(inner: &Weak<Inner>) {
    let mut healthy = true;
    loop {
        std::thread::sleep(DELAY);
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let result = inner.flush();
        // L'avertissement est lui-même journalisé : un seul par panne.
        if let (Err(error), true) = (&result, healthy) {
            tracing::warn!(%error, "{}", tr!("journal non enregistré"));
        }
        healthy = result.is_ok();
    }
}

fn connect(path: &Path) -> Result<Connection, Error> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    // SQLite donne à ses fichiers voisins les droits de celui-ci.
    let mut options = fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600)
    };
    options.open(path).map_err(failed)?;
    let connection = Connection::open(path).map_err(failed)?;
    let version: u32 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(failed)?;
    connection.execute_batch(SCHEMA).map_err(failed)?;
    if version < 3 {
        // Une version précédente, si l'appareil y revient, ne connaît pas cette colonne et
        // range tout à la maison.
        for table in ["talks", "traces"] {
            let known: bool = connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = 'owner')",
                    [table],
                    |row| row.get(0),
                )
                .map_err(failed)?;
            if !known {
                connection
                    .execute_batch(&format!(
                        "ALTER TABLE {table} ADD COLUMN owner TEXT NOT NULL DEFAULT ''"
                    ))
                    .map_err(failed)?;
            }
        }
    }
    if version == 1 {
        // Jusqu'à la 0.15.0-beta.4, un mot de passe tapé dans une liste restait lisible dans
        // le journal quand on le vérifiait.
        connection
            .execute(
                "DELETE FROM journal WHERE summary LIKE '%@%/check' OR summary LIKE '%@%/save'",
                [],
            )
            .and_then(|_| wipe(&connection))
            .map_err(failed)?;
    }
    connection
        .execute_batch("PRAGMA user_version = 3")
        .map_err(failed)?;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    connection
        .create_scalar_function("contains", 2, flags, |values| {
            Ok(contains(
                values.get_raw(0).as_str()?,
                values.get_raw(1).as_str()?,
            ))
        })
        .map_err(failed)?;
    connection
        .create_scalar_function("owner_of", 1, flags, |values| {
            Ok(owner_of(values.get_raw(0).as_str()?).to_owned())
        })
        .map_err(failed)?;
    Ok(connection)
}

/// Ajoute un média, ou met ses textes à jour.
fn note_media(connection: &Connection, kept: &Kept) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO media (source, item, title, subtitle, cover, kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (source, item) DO UPDATE
         SET title = ?3, subtitle = ?4, cover = ?5, kind = ?6",
        params![
            kept.origin.source,
            kept.origin.item,
            kept.title,
            kept.subtitle,
            kept.cover,
            kept.kind.name()
        ],
    )?;
    Ok(())
}

/// Efface les médias qui ne sont ni favoris, ni ouverts depuis longtemps.
fn forget_unkept(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        "DELETE FROM media WHERE favorite IS NULL AND (opened IS NULL OR opened <=
         (SELECT opened FROM media WHERE opened IS NOT NULL
          ORDER BY opened DESC LIMIT 1 OFFSET ?1))",
        [MAX_MEDIA],
    )?;
    Ok(())
}

/// Vide aussi le journal d'écriture de SQLite, où l'effacé resterait lisible.
fn wipe(connection: &Connection) -> rusqlite::Result<()> {
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_row| Ok(()))
}

/// Garde les `count` derniers de `table`, nom écrit dans ce fichier.
fn prune(connection: &Connection, table: &str, count: u32) -> rusqlite::Result<()> {
    connection.execute(
        &format!(
            "DELETE FROM {table} WHERE id <=
             (SELECT id FROM {table} ORDER BY id DESC LIMIT 1 OFFSET ?1)"
        ),
        [count],
    )?;
    Ok(())
}

fn write(connection: &mut Connection, pending: &Pending) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    {
        let mut insert = transaction.prepare_cached(
            "INSERT OR REPLACE INTO journal (id, time, source, kind, summary, detail, failed, duration)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for entry in &pending.entries {
            let kind = serde_json::to_value(entry.kind).unwrap_or_default();
            insert.execute(params![
                signed(entry.id),
                signed(entry.time),
                entry.source,
                kind.as_str(),
                entry.summary,
                entry.detail,
                entry.failed,
                entry.duration.map(signed)
            ])?;
        }
    }
    for trace in &pending.traces {
        let mut trace = trace.clone();
        // Le son reste en mémoire : il pèse trop pour être gardé.
        trace.sound = false;
        let mut content = serde_json::to_string(&trace).unwrap_or_default();
        if content.len() > MAX_TRACE {
            for step in &mut trace.steps {
                step.raw = Value::Null;
            }
            content = serde_json::to_string(&trace).unwrap_or_default();
        }
        let words = trace.words();
        trace.steps = Vec::new();
        transaction.execute(
            "INSERT OR REPLACE INTO traces (id, time, summary, words, content, owner)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                signed(trace.id),
                signed(trace.time),
                serde_json::to_string(&trace).unwrap_or_default(),
                words,
                content,
                trace.owner
            ],
        )?;
    }
    prune(&transaction, "journal", MAX_ENTRIES)?;
    prune(&transaction, "traces", MAX_TRACES)?;
    transaction.commit()
}

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    let kind = serde_json::from_value(Value::String(row.get(3)?)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, error.into())
    })?;
    Ok(Entry {
        id: number(row, 0)?,
        time: number(row, 1)?,
        source: row.get(2)?,
        kind,
        summary: row.get(4)?,
        detail: row.get(5)?,
        failed: row.get(6)?,
        duration: row
            .get::<_, Option<i64>>(7)?
            .and_then(|duration| u64::try_from(duration).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation::Origin;
    use crate::journal::{Journal, Kind};

    fn search(text: &str) -> Search {
        Search {
            text: text.to_owned(),
            ..Search::default()
        }
    }

    #[test]
    fn oublie_les_mots_de_passe_des_anciens_journaux() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let old = |version: u32| {
            let connection = connect(&path).unwrap();
            for (id, summary) in [
                (1, "outil @cameras/check"),
                (2, "tool @cameras/save"),
                (3, "tuile"),
            ] {
                connection
                    .execute(
                        "INSERT OR REPLACE INTO journal VALUES (?1, 1, 'caméra', 'tool', ?2, 'motdepasse', 0, NULL)",
                        params![id, summary],
                    )
                    .unwrap();
            }
            connection
                .pragma_update(None, "user_version", version)
                .unwrap();
        };
        let count = || -> u32 {
            let connection = connect(&path).unwrap();
            let count = "SELECT count(*) FROM journal";
            connection.query_row(count, [], |row| row.get(0)).unwrap()
        };
        old(1);
        assert_eq!(count(), 1);
        // Une fois seulement : ce qui s'écrit ensuite est masqué.
        old(2);
        assert_eq!(count(), 3);
    }

    #[test]
    fn retrouve_le_journal_et_les_traces_apres_un_redemarrage() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        {
            let database = Database::open(&path).unwrap();
            let journal = Journal::open(database.clone());
            let recorder = journal.recorder("maison", ["jeton".to_owned()]);
            recorder.record(Kind::Http, "Volets ouverts à l'étage", "jeton", false, None);
            recorder.record(Kind::Tool, "Lumière", "100 %", true, Some(DELAY));
            let trace = journal.conversations().begin(Origin::Text, "");
            trace.request("Ouvre les volets de l’étage");
            trace.finish(None);
            database.flush().unwrap();
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        };
        let database = Database::open(&path).unwrap();
        let journal = Journal::open(database.clone());
        assert_eq!(journal.since(0).len(), 2);
        assert_eq!(journal.since(0)[1].duration, Some(5_000));
        // Sans accent ni majuscule, dans n'importe quel ordre, un « % » n'est qu'un signe.
        assert_eq!(journal.search(&search("ETAGE volets")).len(), 1);
        assert_eq!(journal.search(&search("100 %")).len(), 1);
        assert_eq!(journal.search(&search("jeton")), []);
        let failures = Search {
            failed: true,
            kind: "tool".to_owned(),
            ..Search::default()
        };
        assert_eq!(journal.search(&failures)[0].summary, "Lumière");
        let older = Search {
            before: 2,
            ..Search::default()
        };
        assert_eq!(journal.search(&older)[0].id, 1);

        let talks = journal.conversations();
        assert_eq!(talks.search(&search("l'etage")).len(), 1);
        assert_eq!(talks.search(&search("cave")).len(), 0);
        assert_eq!(talks.get(1).unwrap().request, "Ouvre les volets de l’étage");
        // Les numéros continuent : l'ancienne n'est pas remplacée.
        let next = talks.begin(Origin::Wake, "");
        next.request("Bonjour");
        next.finish(None);
        let ids: Vec<u64> = talks
            .search(&search(""))
            .iter()
            .map(|talk| talk.id)
            .collect();
        assert_eq!(ids, [2, 1]);
        talks.keep(false);
        talks.begin(Origin::Text, "").finish(None);
        database.flush().unwrap();
        assert_eq!(database.traces(&search("")).unwrap().len(), 2);

        // Une seule s'efface, écrite ou non, en mémoire ou non.
        let last = talks.begin(Origin::Text, "");
        last.request("À oublier");
        talks.keep(true);
        let id = last.id();
        last.finish(None);
        talks.forget(&[id, 1]);
        database.flush().unwrap();
        assert!(talks.get(id).is_none() && talks.get(1).is_none());
        assert!(talks.get(2).is_some());

        journal.clear();
        talks.clear("");
        database.flush().unwrap();
        assert_eq!(journal.search(&search("")), []);
        assert_eq!(talks.search(&search("")).len(), 0);
        for suffix in ["", "-wal"] {
            let file = folder.path().join(format!("history.db{suffix}"));
            let content = fs::read(file).unwrap_or_default();
            let found = content.windows(6).any(|part| part == b"volets");
            assert!(!found, "effacé mais encore lisible{suffix}");
        }
    }

    #[test]
    fn garde_un_nombre_borne_et_remplace_un_fichier_abime() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        fs::write(&path, "ceci n'est pas une base, mais alors pas du tout").unwrap();
        let database = Database::open(&path).unwrap();
        assert!(folder.path().join("history.db.abime").exists());
        {
            let connection = database.lock();
            for index in 0..10_u32 {
                let talk = params![index, format!("{index}")];
                connection
                    .execute(
                        "INSERT INTO talks (time, title, requests, words, items)
                         VALUES (?1, ?2, 1, ?2, '[]')",
                        talk,
                    )
                    .unwrap();
            }
            prune(&connection, "talks", 3).unwrap();
        };
        let titles: Vec<String> = database
            .talks("", "")
            .unwrap()
            .into_iter()
            .map(|talk| talk.title)
            .collect();
        assert_eq!(titles, ["9", "8", "7"]);
        database.forget_talk("", 9).unwrap();
        assert_eq!(database.talks("", "").unwrap().len(), 2);
        assert_eq!(database.talk("", 9).unwrap(), None);
    }

    #[test]
    fn une_panne_passagere_ne_vide_pas_l_historique() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("h.db");
        let talk = Talk {
            id: 0,
            time: 1,
            title: "gardée".to_owned(),
            requests: 1,
        };
        let database = Database::open(&path).unwrap();
        database.add_talk("", &talk, "", "[]").unwrap();
        drop(database);
        // Occupée par un autre : l'ouverture échoue, et la base reste où elle est.
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE")
            .unwrap();
        Database::open(&path).unwrap_err();
        drop(other);
        assert_eq!(
            Database::open(&path).unwrap().talks("", "").unwrap().len(),
            1
        );
        // Abîmée pour de bon : mise de côté.
        fs::write(&path, "rien d'une base de données, vraiment rien du tout").unwrap();
        for suffix in ["-wal", "-shm"] {
            drop(fs::remove_file(folder.path().join(format!("h.db{suffix}"))));
        }
        let new = Database::open(&path).unwrap();
        assert_eq!(new.talks("", "").unwrap(), []);
        assert!(folder.path().join("h.db.abime").exists());
    }

    #[test]
    fn chacun_ne_lit_que_ce_qui_est_a_lui() {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("h.db")).unwrap();
        let journal = Journal::open(database.clone());
        let people = [
            Who::Guest,
            Who::Person {
                id: "p1".to_owned(),
                admin: true,
            },
            Who::Person {
                id: "p2".to_owned(),
                admin: false,
            },
        ];
        for who in &people {
            let id = who.id();
            let talk = Talk {
                id: 0,
                time: 1,
                title: format!("de {id}"),
                requests: 1,
            };
            database.add_talk(id, &talk, "secret", "[]").unwrap();
            let trace = journal.conversations().begin(Origin::Text, id);
            trace.request(&format!("de {id}"));
            trace.finish(None);
            let source = crate::people::copy_for("assistant", id);
            let recorder = journal.recorder(source, []);
            recorder.record(
                crate::journal::Kind::Model,
                &format!("de {id}"),
                "",
                false,
                None,
            );
        }
        database.flush().unwrap();
        // Relus de la mémoire, puis du disque.
        for journal in [journal, Journal::open(database.clone())] {
            let seen = people.each_ref().map(|who| {
                let search = Search {
                    who: who.clone(),
                    ..Search::default()
                };
                let titles = database.talks(who.id(), "").unwrap().into_iter();
                let traces = journal.conversations().search(&search).into_iter();
                let entries = journal.search(&search).into_iter();
                (
                    titles.map(|talk| talk.title).collect::<Vec<_>>(),
                    traces.map(|trace| trace.request).collect::<Vec<_>>(),
                    entries.map(|entry| entry.summary).collect::<Vec<_>>(),
                )
            });
            let all = |texts: &[&str]| {
                texts
                    .iter()
                    .map(|text| (*text).to_owned())
                    .collect::<Vec<_>>()
            };
            let own = |text: &str| (all(&[text]), all(&[text]), all(&[text]));
            assert_eq!(seen[0], own("de "));
            assert_eq!(
                seen[1],
                (
                    all(&["de p1"]),
                    all(&["de p1", "de "]),
                    all(&["de p1", "de "])
                )
            );
            // La maison est à tous, mais son journal à qui règle l'appareil.
            assert_eq!(
                seen[2],
                (all(&["de p2"]), all(&["de p2", "de "]), all(&["de p2"]))
            );
        }
        let known = database.talks("p2", "").unwrap()[0].id;
        assert_eq!(database.talk("p1", known).unwrap(), None);
        database.forget_talk("p1", known).unwrap();
        assert!(database.talk("p2", known).unwrap().is_some());
        // Parti, il ne reste rien de lui, et les autres gardent tout.
        database.forget_owner("p2").unwrap();
        assert_eq!(database.talks("p2", "").unwrap(), []);
        assert_eq!(database.talks("p1", "").unwrap().len(), 1);
        let search = Search {
            who: people[2].clone(),
            ..Search::default()
        };
        let left = database.traces(&search).unwrap();
        assert!(left.iter().all(|trace| trace.owner.is_empty()));
        assert_eq!(database.entries(&search).unwrap(), []);
    }
}
