//! Base de données privée d'un module, dans un fichier à lui.
//!
//! Le module écrit son propre SQL : il est tenu pour hostile. Tout ce qui n'est pas permis
//! par [`allowed`] est refusé, et d'abord `ATTACH`, qui ouvrirait les autres bases de
//! l'appareil. Temps, taille et résultats sont bornés.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use albertos_core::Error;
use albertos_core::config::PEOPLE;
use albertos_core::people::{base_of, owner_of};
use albertos_i18n::tr;
use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, params_from_iter};

use crate::files::{self, Folder};

/// Nom de la base dans le dossier du module.
const DATABASE: &str = "data.db";
/// Mégaoctet, au sens de l'écran.
const MEGABYTE: u64 = 1_000_000;
/// Plus grande limite qu'une personne peut choisir, en mégaoctets.
const MOST: u32 = 1_000;
/// Taille d'un texte, d'un bloc d'octets ou d'une ligne.
const MAX_VALUE: i32 = 1_000_000;
/// Taille d'une page de la base ; la limite de place se compte en pages.
const PAGE: u64 = 4_096;
/// Durée d'une instruction ; le module, lui, attend le réseau plus longtemps.
const MAX_TIME: Duration = Duration::from_secs(2);
/// Attente de la version précédente du module, qui peut finir d'écrire.
const BUSY: Duration = Duration::from_secs(2);
/// Instructions de SQLite entre deux regards à l'horloge.
const STEP: i32 = 100;
/// Écart entre deux mesures de ce qu'une instruction écrit.
const LOOK: Duration = Duration::from_millis(1);
/// Octets qu'une instruction peut écrire en plus de trois fois la place accordée. Un tri
/// passe par des fichiers temporaires, que la limite de place ne compte pas.
const SPILL: u64 = 20 * MEGABYTE;
/// Lignes, puis octets, rendus d'un coup.
const MAX_ROWS: usize = 10_000;
const MAX_ANSWER: usize = 4_000_000;
/// Instructions d'un même lot.
const MAX_BATCH: usize = 1_000;

/// Échec d'une instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// La place accordée est pleine.
    Full,
    /// L'instruction ou sa réponse dépasse une limite.
    TooMuch(String),
    /// L'appareil ne permet pas cette instruction.
    Forbidden(String),
    /// SQLite refuse l'instruction.
    Sql(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => tr!("la place accordée au module est pleine"),
            Self::TooMuch(reason) | Self::Forbidden(reason) | Self::Sql(reason) => reason,
        })
    }
}

/// Réponse à une instruction.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Answer {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<Value>>,
    /// Lignes ajoutées, changées ou effacées.
    pub(crate) changed: u64,
    /// Numéro de la dernière ligne ajoutée.
    pub(crate) inserted: i64,
}

/// Fichiers des modules, un par identifiant.
#[derive(Debug, Clone)]
pub(crate) struct Shelves {
    folder: PathBuf,
}

impl Shelves {
    pub(crate) fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// Dossier de l'exemplaire `id` : celui de la maison, ou celui d'une personne, à côté.
    fn place(&self, id: &str) -> PathBuf {
        let (base, owner) = (base_of(id), owner_of(id));
        match self.folder.parent() {
            Some(root) if !owner.is_empty() => {
                root.join(PEOPLE).join(owner).join("modules").join(base)
            }
            _ => self.folder.join(base),
        }
    }

    /// Base du module `id`, dans son dossier. L'appelant a vérifié la forme de `id` : ni
    /// barre, ni « .. ».
    fn file(&self, id: &str) -> PathBuf {
        self.place(id).join(DATABASE)
    }

    /// Accès du module `id`, limité à `megabytes`. Rien n'est écrit avant son premier appel.
    pub(crate) fn drawer(&self, id: &str, megabytes: u32) -> Drawer {
        Drawer {
            inner: Arc::new(Inner {
                file: self.file(id),
                most: u64::from(megabytes.clamp(1, MOST)) * MEGABYTE,
                base: Mutex::default(),
            }),
        }
    }

    /// Dossier de fichiers du module `id`, limité à `megabytes`.
    pub(crate) fn folder(&self, id: &str, megabytes: u32) -> Folder {
        let most = u64::from(megabytes.clamp(1, MOST)) * MEGABYTE;
        Folder::new(self.place(id), most)
    }

    /// Place prise par le module `id`, base et fichiers, en octets.
    pub(crate) fn used(&self, id: &str) -> u64 {
        let size = |path: PathBuf| fs::metadata(path).map_or(0, |file| file.len());
        let base: u64 = companions(&self.file(id)).map(size).sum();
        base + files::used(&self.place(id))
    }

    /// Efface tout ce que le module `id` a gardé.
    pub(crate) fn erase(&self, id: &str) -> Result<(), Error> {
        for path in companions(&self.file(id)) {
            match fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(
                        Error::tool(tr!("données du module non effacées")).with_source(error)
                    );
                }
                _ => {}
            }
        }
        files::erase(&self.place(id)).map_err(|error| {
            Error::tool(tr!("données du module non effacées")).with_source(error)
        })?;
        // Reste le dossier s'il contient encore les réglages.
        drop(fs::remove_dir(self.place(id)));
        Ok(())
    }
}

/// La base et les fichiers que SQLite pose à côté.
fn companions(file: &Path) -> impl Iterator<Item = PathBuf> {
    ["", "-wal", "-shm", "-journal"].into_iter().map(|suffix| {
        let mut path = file.as_os_str().to_owned();
        path.push(suffix);
        path.into()
    })
}

struct Inner {
    file: PathBuf,
    most: u64,
    base: Mutex<Base>,
}

/// La base d'un module, ouverte à son premier appel.
#[derive(Default)]
enum Base {
    #[default]
    Unopened,
    Open(Guarded),
    /// Module arrêté : il n'écrit plus rien, même au milieu d'un appel.
    Closed,
}

/// Base d'un seul module. Les clones désignent la même.
#[derive(Clone)]
pub(crate) struct Drawer {
    inner: Arc<Inner>,
}

impl Drawer {
    /// Exécute une instruction ; bloque le fil le temps de l'écrire.
    pub(crate) fn execute(&self, sql: &str, params: Vec<Value>) -> Result<Answer, Failure> {
        self.with(|base| base.run(sql, params))
    }

    /// Exécute toutes les instructions, ou aucune.
    pub(crate) fn batch(&self, statements: Vec<(String, Vec<Value>)>) -> Result<(), Failure> {
        if statements.len() > MAX_BATCH {
            return Err(Failure::TooMuch(tr!(
                "{max} instructions au plus par lot",
                max = MAX_BATCH
            )));
        }
        self.with(|base| {
            base.host("BEGIN IMMEDIATE")?;
            let work = statements
                .into_iter()
                .try_for_each(|(sql, params)| base.run(&sql, params).map(drop));
            let done = work.and_then(|()| base.host("COMMIT"));
            if done.is_err() {
                // Une base pleine a pu déjà tout annuler d'elle-même.
                drop(base.host("ROLLBACK"));
            }
            done
        })
    }

    /// Ferme la base pour de bon ; attend la fin de l'instruction en cours.
    pub(crate) fn close(&self) {
        *self.lock() = Base::Closed;
    }

    fn lock(&self) -> MutexGuard<'_, Base> {
        self.inner
            .base
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn with<T>(&self, work: impl FnOnce(&Guarded) -> Result<T, Failure>) -> Result<T, Failure> {
        let mut base = self.lock();
        if matches!(*base, Base::Unopened) {
            *base = Base::Open(Guarded::open(&self.inner.file, self.inner.most)?);
        }
        match &*base {
            Base::Open(open) => work(open),
            Base::Unopened | Base::Closed => {
                Err(Failure::Forbidden(tr!("module arrêté").to_owned()))
            }
        }
    }
}

impl std::fmt::Debug for Drawer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drawer")
            .field("file", &self.inner.file)
            .finish_non_exhaustive()
    }
}

/// Connexion dont les garde-fous sont en place.
struct Guarded {
    connection: Connection,
    /// Vrai pendant une instruction de l'hôte, comme `BEGIN`.
    trusted: Arc<AtomicBool>,
    /// Ce que l'instruction en cours a le droit de prendre.
    allowance: Arc<Mutex<Allowance>>,
    /// Octets qu'une instruction peut écrire.
    spill: u64,
}

/// Temps et écritures d'une instruction. Le compte vient du noyau : SQLite ne dit rien de
/// ses fichiers temporaires.
struct Allowance {
    deadline: Instant,
    /// Compte du fil au-delà duquel l'instruction s'arrête.
    written: u64,
    next: Instant,
}

impl Allowance {
    fn new(spill: u64) -> Self {
        let now = Instant::now();
        Self {
            deadline: now + MAX_TIME,
            written: written().unwrap_or(0).saturating_add(spill),
            next: now + LOOK,
        }
    }

    fn is_spent(&mut self) -> bool {
        let now = Instant::now();
        if now > self.deadline {
            return true;
        }
        if now < self.next {
            return false;
        }
        self.next = now + LOOK;
        written().is_some_and(|written| written > self.written)
    }
}

/// Octets écrits par ce fil depuis son départ ; rien si le noyau ne les compte pas.
fn written() -> Option<u64> {
    let counts = fs::read_to_string("/proc/thread-self/io").ok()?;
    counts
        .lines()
        .find_map(|line| line.strip_prefix("wchar: "))?
        .parse()
        .ok()
}

impl Guarded {
    fn open(file: &Path, most: u64) -> Result<Self, Failure> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(|error| Failure::Sql(error.to_string()))?;
        }
        // SQLite donne à ses fichiers voisins les droits de celui-ci.
        let mut options = fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600)
        };
        options
            .open(file)
            .map_err(|error| Failure::Sql(error.to_string()))?;
        let mut connection = Connection::open(file).map_err(explain)?;
        connection.busy_timeout(BUSY).map_err(explain)?;
        // La place rendue par un effacement quitte le fichier ; ce qui est effacé est écrasé.
        connection
            .execute_batch(&format!(
                "PRAGMA page_size = {PAGE}; PRAGMA auto_vacuum = FULL; PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = FULL; PRAGMA secure_delete = ON; PRAGMA cache_size = -1024;
                 PRAGMA journal_size_limit = 1000000; PRAGMA max_page_count = {};",
                most / PAGE
            ))
            .map_err(explain)?;
        for (option, on) in [
            (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
            (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
            (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, false),
            (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, false),
        ] {
            connection.set_db_config(option, on).map_err(explain)?;
        }
        for (limit, value) in [
            (Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE),
            (Limit::SQLITE_LIMIT_SQL_LENGTH, 100_000),
            (Limit::SQLITE_LIMIT_COLUMN, 200),
            (Limit::SQLITE_LIMIT_EXPR_DEPTH, 100),
            (Limit::SQLITE_LIMIT_COMPOUND_SELECT, 50),
            (Limit::SQLITE_LIMIT_VDBE_OP, 100_000),
            (Limit::SQLITE_LIMIT_FUNCTION_ARG, 32),
            (Limit::SQLITE_LIMIT_ATTACHED, 0),
            (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 1_000),
            (Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 1_000),
            (Limit::SQLITE_LIMIT_TRIGGER_DEPTH, 10),
            (Limit::SQLITE_LIMIT_WORKER_THREADS, 0),
        ] {
            connection.set_limit(limit, value).map_err(explain)?;
        }
        let trusted = Arc::new(AtomicBool::new(false));
        let spill = most.saturating_mul(3).saturating_add(SPILL);
        let allowance = Arc::new(Mutex::new(Allowance::new(spill)));
        connection
            .progress_handler(STEP, {
                let allowance = Arc::clone(&allowance);
                Some(move || {
                    let mut allowance = allowance.lock().unwrap_or_else(PoisonError::into_inner);
                    allowance.is_spent()
                })
            })
            .map_err(explain)?;
        // En dernier : les réglages ci-dessus n'auraient pas été permis au module.
        connection
            .authorizer({
                let trusted = Arc::clone(&trusted);
                Some(move |context: AuthContext<'_>| {
                    if trusted.load(Ordering::Relaxed) || allowed(&context) {
                        Authorization::Allow
                    } else {
                        Authorization::Deny
                    }
                })
            })
            .map_err(explain)?;
        Ok(Self {
            connection,
            trusted,
            allowance,
            spill,
        })
    }

    fn arm(&self) {
        let fresh = Allowance::new(self.spill);
        *self
            .allowance
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = fresh;
    }

    /// Exécute une instruction écrite dans ce fichier.
    fn host(&self, sql: &str) -> Result<(), Failure> {
        self.arm();
        self.trusted.store(true, Ordering::Relaxed);
        let done = self.connection.execute_batch(sql).map_err(explain);
        self.trusted.store(false, Ordering::Relaxed);
        done
    }

    /// Exécute une instruction du module.
    fn run(&self, sql: &str, params: Vec<Value>) -> Result<Answer, Failure> {
        self.arm();
        let before = self.connection.total_changes();
        let mut statement = self.connection.prepare(sql).map_err(explain)?;
        let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let mut answer = Answer::default();
        let mut size = 0;
        let mut rows = statement.query(params_from_iter(params)).map_err(explain)?;
        while let Some(row) = rows.next().map_err(explain)? {
            let values = (0..columns.len())
                .map(|index| row.get::<_, Value>(index))
                .collect::<Result<Vec<_>, _>>()
                .map_err(explain)?;
            size += values.iter().map(weight).sum::<usize>();
            if answer.rows.len() >= MAX_ROWS || size > MAX_ANSWER {
                return Err(Failure::TooMuch(
                    tr!("réponse trop longue : ajoute LIMIT à la requête").to_owned(),
                ));
            }
            answer.rows.push(values);
        }
        drop(rows);
        drop(statement);
        answer.columns = columns;
        answer.changed = self.connection.total_changes().saturating_sub(before);
        answer.inserted = self.connection.last_insert_rowid();
        Ok(answer)
    }
}

/// Place d'une valeur dans une réponse, avec son enveloppe.
fn weight(value: &Value) -> usize {
    16 + match value {
        Value::Text(text) => text.len(),
        Value::Blob(bytes) => bytes.len(),
        _ => 0,
    }
}

/// Ce qu'un module peut faire de sa base. Une action inconnue est refusée.
fn allowed(context: &AuthContext<'_>) -> bool {
    match context.action {
        AuthAction::Select
        | AuthAction::Recursive
        | AuthAction::Read { .. }
        | AuthAction::Insert { .. }
        | AuthAction::Update { .. }
        | AuthAction::Delete { .. }
        | AuthAction::CreateTable { .. }
        | AuthAction::CreateIndex { .. }
        | AuthAction::CreateView { .. }
        | AuthAction::CreateTrigger { .. }
        | AuthAction::DropTable { .. }
        | AuthAction::DropIndex { .. }
        | AuthAction::DropView { .. }
        | AuthAction::DropTrigger { .. }
        | AuthAction::AlterTable { .. }
        | AuthAction::Reindex { .. }
        | AuthAction::Analyze { .. } => context.database_name != Some("temp"),
        // La recherche dans des textes. Les autres tables virtuelles restent fermées.
        AuthAction::CreateVtable { module_name, .. }
        | AuthAction::DropVtable { module_name, .. } => module_name.eq_ignore_ascii_case("fts5"),
        // De quoi connaître ses propres tables et suivre leur version.
        AuthAction::Pragma { pragma_name, .. } => [
            "user_version",
            "data_version",
            "table_info",
            "table_xinfo",
            "index_list",
            "index_info",
            "foreign_key_list",
        ]
        .iter()
        .any(|known| pragma_name.eq_ignore_ascii_case(known)),
        AuthAction::Function { function_name } => !["load_extension", "fts3_tokenizer"]
            .iter()
            .any(|closed| function_name.eq_ignore_ascii_case(closed)),
        // `ATTACH`, `VACUUM INTO`, tables temporaires, hors de la place comptée, et
        // transactions, que l'hôte ouvre lui-même dans un lot.
        _ => false,
    }
}

#[expect(clippy::needless_pass_by_value, reason = "se donne à `map_err`")]
fn explain(error: rusqlite::Error) -> Failure {
    match error.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => Failure::Full,
        Some(ErrorCode::TooBig) => Failure::TooMuch(tr!(
            "valeur trop longue : {max} octets au plus",
            max = MAX_VALUE
        )),
        Some(ErrorCode::OperationInterrupted) => {
            Failure::TooMuch(tr!("instruction trop longue à exécuter").to_owned())
        }
        Some(ErrorCode::AuthorizationForStatementDenied) => {
            Failure::Forbidden(tr!("instruction non permise à un module").to_owned())
        }
        _ => Failure::Sql(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    /// Un module, son voisin et ce que l'appareil garde de secret à côté.
    struct Bench {
        folder: tempfile::TempDir,
        vault: Shelves,
        drawer: Drawer,
    }

    impl Bench {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let secret = Connection::open(folder.path().join("history.db")).unwrap();
            secret
                .execute_batch(
                    "CREATE TABLE talks (words TEXT); INSERT INTO talks VALUES ('secret')",
                )
                .unwrap();
            let vault = Shelves::new(folder.path().join("storage"));
            let drawer = vault.drawer("a.module", 1);
            Self {
                folder,
                vault,
                drawer,
            }
        }

        fn run(&self, sql: &str) -> Result<Answer, Failure> {
            self.drawer.execute(sql, vec![])
        }
    }

    #[test]
    fn garde_et_relit() {
        let bench = Bench::new();
        assert_eq!(bench.vault.used("a.module"), 0);
        bench
            .run("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT, extra)")
            .unwrap();
        let insert = "INSERT INTO notes (body, extra) VALUES (?1, ?2)";
        let blob = Value::Blob(vec![0, 255]);
        for extra in [
            Value::Null,
            Value::Integer(7),
            Value::Real(0.5),
            blob.clone(),
        ] {
            let answer = bench
                .drawer
                .execute(insert, vec![text("été"), extra])
                .unwrap();
            assert_eq!(answer.changed, 1);
        }
        let answer = bench
            .run("SELECT id, extra FROM notes ORDER BY id DESC LIMIT 2")
            .unwrap();
        assert_eq!(answer.columns, ["id", "extra"]);
        assert_eq!(
            answer.rows,
            [
                vec![Value::Integer(4), blob],
                vec![Value::Integer(3), Value::Real(0.5)]
            ]
        );
        // Une valeur donnée à part n'est jamais lue comme du SQL.
        let trick = text("'); DROP TABLE notes; --");
        bench
            .drawer
            .execute(insert, vec![trick, Value::Null])
            .unwrap();
        let count = bench.run("SELECT count(*) FROM notes").unwrap();
        assert_eq!(count.rows, [[Value::Integer(5)]]);
        assert!(bench.vault.used("a.module") > 0);
        // Une nouvelle version du module retrouve tout, et sait où elle en est.
        bench.run("PRAGMA user_version = 3").unwrap();
        let again = bench.vault.drawer("a.module", 1);
        let version = again.execute("PRAGMA user_version", vec![]).unwrap();
        assert_eq!(version.rows, [[Value::Integer(3)]]);
    }

    #[test]
    fn un_lot_passe_entier_ou_pas_du_tout() {
        let bench = Bench::new();
        bench.run("CREATE TABLE t (x UNIQUE)").unwrap();
        let add = |x| {
            (
                "INSERT INTO t VALUES (?)".to_owned(),
                vec![Value::Integer(x)],
            )
        };
        bench.drawer.batch(vec![add(1), add(2)]).unwrap();
        bench.drawer.batch(vec![add(3), add(1)]).unwrap_err();
        // Le module ne ferme pas la transaction de l'hôte.
        let escape = ("COMMIT".to_owned(), vec![]);
        let refused = bench.drawer.batch(vec![add(4), escape]).unwrap_err();
        assert!(matches!(refused, Failure::Forbidden(_)), "{refused:?}");
        let rows = bench.run("SELECT x FROM t ORDER BY x").unwrap().rows;
        assert_eq!(rows, [[Value::Integer(1)], [Value::Integer(2)]]);
        let many = (0..=1_000).map(add).collect();
        assert!(matches!(bench.drawer.batch(many), Err(Failure::TooMuch(_))));
    }

    #[test]
    fn ne_voit_ni_les_autres_modules_ni_l_appareil() {
        let bench = Bench::new();
        bench.run("CREATE TABLE t (x)").unwrap();
        let other = bench.vault.drawer("b.module", 1);
        other.execute("CREATE TABLE prive (x)", vec![]).unwrap();
        let history = bench.folder.path().join("history.db");
        let neighbour = bench.folder.path().join("storage/b.module/data.db");
        let copy = bench.folder.path().join("copie.db");
        let mut attacks: Vec<String> = [&history, &neighbour, &copy]
            .iter()
            .flat_map(|path| {
                let path = path.display();
                [
                    format!("ATTACH '{path}' AS vol"),
                    format!("ATTACH 'file:{path}?mode=ro' AS vol"),
                    format!("VACUUM INTO '{path}'"),
                    format!("CREATE VIRTUAL TABLE v USING csv(filename='{path}')"),
                    format!("SELECT load_extension('{path}')"),
                    format!("SELECT readfile('{path}')"),
                    format!("SELECT writefile('{path}', 'x')"),
                ]
            })
            .collect();
        attacks.extend(
            [
                "ATTACH ':memory:' AS m",
                "DETACH main",
                "VACUUM",
                "BEGIN",
                "SAVEPOINT s",
                "PRAGMA database_list",
                "SELECT * FROM pragma_database_list",
                "SELECT * FROM pragma_database_list()",
                "PRAGMA max_page_count = 1000000",
                "PRAGMA main.max_page_count = 1000000",
                "PRAGMA journal_mode = DELETE",
                "PRAGMA writable_schema = ON",
                "PRAGMA temp_store_directory = '/'",
                "PRAGMA trusted_schema = ON",
                "PRAGMA hard_heap_limit = 1",
                "PRAGMA key = 'x'",
                "PRAGMA wal_checkpoint",
                "CREATE TEMP TABLE hors_limite (x)",
                "CREATE TABLE temp.hors_limite (x)",
                "CREATE TEMP VIEW v AS SELECT 1",
                "CREATE VIRTUAL TABLE v USING dbstat(main)",
                "CREATE VIRTUAL TABLE v USING fts3(x)",
                "CREATE VIRTUAL TABLE v USING rtree(id, a, b)",
                "SELECT fts3_tokenizer('simple')",
                "UPDATE sqlite_schema SET sql = 'x'",
                "DELETE FROM sqlite_schema",
                "INSERT INTO sqlite_schema VALUES ('table', 'a', 'a', 1, 'x')",
                "SELECT 1; ATTACH ':memory:' AS m",
                "",
            ]
            .map(str::to_owned),
        );
        for attack in attacks {
            let result = bench.run(&attack);
            assert!(result.is_err(), "{attack} : {result:?}");
            let guarded = [
                "ATTACH",
                "VACUUM",
                "BEGIN",
                "PRAGMA",
                "CREATE TEMP",
                "CREATE VIRTUAL",
            ];
            if guarded.iter().any(|start| attack.starts_with(start)) {
                // Refusé par la règle, et non parce que le fichier manque ou que la syntaxe cloche.
                assert!(
                    matches!(result, Err(Failure::Forbidden(_))),
                    "{attack} : {result:?}"
                );
            }
        }
        // Caché dans une vue ou un déclencheur, ce n'est pas permis non plus.
        bench
            .run("CREATE VIEW ruse AS SELECT * FROM pragma_database_list")
            .and_then(|_| bench.run("SELECT * FROM ruse"))
            .unwrap_err();
        assert!(!copy.exists());
        let names = bench
            .run("SELECT name FROM sqlite_schema ORDER BY 1")
            .unwrap();
        let listed = format!("{:?}", names.rows);
        assert!(
            !listed.contains("prive") && !listed.contains("talks"),
            "{listed}"
        );
        // La base marche encore après tout cela, et l'historique est intact.
        bench.run("INSERT INTO t VALUES (1)").unwrap();
        let secret = Connection::open(history).unwrap();
        let words: String = secret
            .query_row("SELECT words FROM talks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(words, "secret");
    }

    #[test]
    fn ne_depasse_pas_sa_place() {
        let bench = Bench::new();
        bench.run("CREATE TABLE t (x)").unwrap();
        let add = "INSERT INTO t VALUES (randomblob(100000))";
        let mut kept = 0;
        let refused = loop {
            match bench.run(add) {
                Ok(_) => kept += 1,
                Err(error) => break error,
            }
            assert!(kept < 20, "aucune limite");
        };
        assert_eq!(refused, Failure::Full);
        assert!(kept >= 7, "{kept}");
        let used = bench.vault.used("a.module");
        assert!(used < 5_000_000, "{used}");
        // Pleine, elle se lit et se vide encore ; la place revient.
        bench.run("DELETE FROM t").unwrap();
        bench.run(add).unwrap();
        // Une limite plus haute vaut dès la prochaine ouverture.
        let larger = bench.vault.drawer("a.module", 3);
        for _ in 0..20 {
            larger.execute(add, vec![]).unwrap();
        }
        // Une limite trop basse garde les données, et refuse d'en ajouter.
        drop(larger);
        let lower = bench.vault.drawer("a.module", 1);
        let count = lower.execute("SELECT count(*) FROM t", vec![]).unwrap();
        assert_eq!(count.rows, [[Value::Integer(21)]]);
        let mut refused = false;
        for _ in 0..5 {
            refused |= lower.execute(add, vec![]) == Err(Failure::Full);
        }
        assert!(refused);
    }

    #[test]
    fn n_occupe_pas_l_appareil() {
        let bench = Bench::new();
        let endless = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)";
        for attack in [
            format!("{endless} SELECT max(x) FROM c"),
            format!("{endless} SELECT count(*) FROM c, c AS d"),
            format!("{endless} SELECT x FROM c ORDER BY x DESC"),
            format!("{endless} SELECT length(group_concat(x)) FROM c"),
            format!("{endless} SELECT x FROM c"),
            format!("{endless} SELECT randomblob(900000) FROM c"),
            "SELECT randomblob(2000000)".to_owned(),
            "SELECT zeroblob(2000000000)".to_owned(),
            "SELECT replace(hex(zeroblob(400000)), '00', hex(zeroblob(100000)))".to_owned(),
            format!("SELECT {}1{}", "(".repeat(5_000), ")".repeat(5_000)),
            format!("SELECT '{}'", "x".repeat(200_000)),
        ] {
            let start = Instant::now();
            let result = bench.run(&attack);
            let shown: String = attack.chars().take(90).collect();
            assert!(result.is_err(), "{shown}");
            assert!(
                start.elapsed() < MAX_TIME * 2,
                "{shown} : {:?}",
                start.elapsed()
            );
        }
        bench.run("SELECT 1").unwrap();
    }

    /// Un tri passe par des fichiers temporaires : ils n'échappent pas à la limite.
    #[test]
    #[cfg(target_os = "linux")]
    fn n_ecrit_pas_des_gigaoctets_a_cote() {
        assert!(written().is_some(), "le noyau ne compte pas les écritures");
        for attack in [
            "SELECT x, zeroblob(900000) AS b FROM c ORDER BY b, x DESC",
            "SELECT randomblob(900000) AS b FROM c ORDER BY b",
            "SELECT x FROM (SELECT x, zeroblob(900000) AS z FROM c GROUP BY z, x)",
            "SELECT count(DISTINCT randomblob(900000)) FROM c",
        ] {
            let bench = Bench::new();
            let endless = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)";
            bench.run("CREATE TABLE t (x)").unwrap();
            let before = written().unwrap();
            let refused = bench.run(&format!("{endless} {attack}"));
            let spilled = written().unwrap() - before;
            assert!(
                matches!(refused, Err(Failure::TooMuch(_))),
                "{attack} : {refused:?}"
            );
            assert!(spilled < 60 * MEGABYTE, "{attack} : {spilled}");
        }
    }

    #[test]
    fn cherche_dans_les_textes() {
        let bench = Bench::new();
        bench
            .run("CREATE VIRTUAL TABLE pages USING fts5(body)")
            .unwrap();
        for body in ["Rendez-vous chez le dentiste", "Acheter du lait"] {
            bench
                .drawer
                .execute("INSERT INTO pages VALUES (?)", vec![text(body)])
                .unwrap();
        }
        let found = bench.run("SELECT rowid FROM pages WHERE pages MATCH 'lait'");
        assert_eq!(found.unwrap().rows, [[Value::Integer(2)]]);
        bench
            .run("INSERT INTO pages_data VALUES (1, 'x')")
            .unwrap_err();
        bench.run("DROP TABLE pages").unwrap();
    }

    #[test]
    fn efface_un_module_sans_toucher_aux_autres() {
        let bench = Bench::new();
        let other = bench.vault.drawer("b.module", 1);
        for drawer in [&bench.drawer, &other] {
            drawer.execute("CREATE TABLE t (x)", vec![]).unwrap();
        }
        bench.drawer.close();
        bench.vault.erase("a.module").unwrap();
        assert_eq!(bench.vault.used("a.module"), 0);
        // Un appel resté en route ne recrée rien.
        let late = bench.run("CREATE TABLE t (x)");
        assert!(matches!(late, Err(Failure::Forbidden(_))), "{late:?}");
        assert_eq!(bench.vault.used("a.module"), 0);
        assert!(bench.vault.used("b.module") > 0);
        let fresh = bench.vault.drawer("a.module", 1);
        fresh.execute("SELECT * FROM t", vec![]).unwrap_err();
        // Rien à effacer n'est pas un échec.
        bench.vault.erase("jamais.vu").unwrap();
    }
}
