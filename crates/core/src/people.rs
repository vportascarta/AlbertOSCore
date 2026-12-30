//! Personnes de la maison : qui est là, et ce qui est à chacun.
//!
//! Un administrateur a deux clés : un NIP devant l'écran, un mot de passe dans un navigateur.
//! Un NIP court arrête un curieux, pas qui copie le disque : cette protection-là vient du
//! chiffrement des données. Les échecs sont comptés par personne et par endroit, et survivent
//! au redémarrage : débrancher l'appareil ne redonne pas d'essais.

use std::fmt;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use albertos_i18n::tr;
use aws_lc_rs::{pbkdf2, rand};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Error;
use crate::config::write_private;
use crate::database::fold;
use crate::reminder::wall;

const FILE: &str = "people.db";
/// Sépare un module de la personne que sert cet exemplaire.
const MARK: char = '@';
/// Personnes au plus.
const MOST: usize = 12;
/// Longueur d'un prénom.
const MAX_NAME: usize = 24;
/// Chiffres d'un NIP, au moins et au plus.
const DIGITS: usize = 4;
const MAX_DIGITS: usize = 12;
/// Chiffres du NIP d'un administrateur d'avant les mots de passe : il ouvre encore
/// l'administration dans un navigateur, tant qu'il n'a pas choisi de mot de passe.
const OLD_ADMIN_DIGITS: usize = 6;
/// Longueur d'un mot de passe d'administration.
pub const PASSWORD_LEAST: usize = 10;
const PASSWORD_MOST: usize = 128;
/// Couleurs proposées, dans l'ordre où l'écran les dessine.
pub const COLORS: u8 = 6;
/// Échecs permis avant de faire patienter ; l'attente double ensuite à chaque échec.
const FREE_TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(30);
const MAX_WAIT: Duration = Duration::from_mins(15);
/// Lettres d'un code de secours, sans celles qui se confondent.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const ROUNDS: NonZeroU32 = NonZeroU32::new(100_000).expect("plus de zéro");
/// Un mot de passe s'essaie depuis tout le réseau : chaque essai coûte plus cher.
const PASSWORD_ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).expect("plus de zéro");

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA secure_delete = ON;
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS people (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, folded TEXT NOT NULL UNIQUE,
    color INTEGER NOT NULL, admin INTEGER NOT NULL, digits INTEGER NOT NULL,
    salt BLOB NOT NULL, pin BLOB NOT NULL, stamp INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS present (
    one INTEGER PRIMARY KEY CHECK (one = 1), person TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS rescue (
    one INTEGER PRIMARY KEY CHECK (one = 1), salt BLOB NOT NULL, code BLOB NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS tries (
    person TEXT NOT NULL, place TEXT NOT NULL, count INTEGER NOT NULL, until INTEGER NOT NULL,
    PRIMARY KEY (person, place)) STRICT;
PRAGMA user_version = 2;
";
/// Mot de passe d'administration, ajouté aux profils d'avant.
const PASSWORDS: &str = "
ALTER TABLE people ADD COLUMN password_salt BLOB;
ALTER TABLE people ADD COLUMN password BLOB;
";

/// Personne pour qui l'appareil agit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Who {
    /// N'importe qui : aucun profil n'existe encore, et rien n'est séparé.
    #[default]
    Anyone,
    /// Personne d'identifié : la maison, avec ce qui est permis aux invités.
    Guest,
    /// Une personne qui a donné son NIP.
    Person {
        /// Son numéro.
        id: String,
        /// Vrai si elle règle l'appareil.
        admin: bool,
    },
}

impl Who {
    /// Numéro de la personne ; vide pour la maison.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Person { id, .. } => id,
            Self::Anyone | Self::Guest => "",
        }
    }

    /// Vrai si elle peut régler l'appareil.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        matches!(self, Self::Anyone | Self::Person { admin: true, .. })
    }

    /// Vrai si ce qui appartient à `owner` peut lui être montré : à la maison, ou à elle.
    /// Un administrateur ne voit pas ce qui est à un autre.
    #[must_use]
    pub fn sees(&self, owner: &str) -> bool {
        owner.is_empty() || owner == self.id()
    }

    /// Propriétaires dont elle peut lire les échanges : elle seule, et la maison si elle règle
    /// l'appareil.
    #[must_use]
    pub fn reads(&self) -> [&str; 2] {
        if self.is_admin() {
            ["", self.id()]
        } else {
            [self.id(); 2]
        }
    }

    /// Vrai si elle peut changer ce qui appartient à `owner`.
    #[must_use]
    pub fn rules(&self, owner: &str) -> bool {
        if owner.is_empty() {
            self.is_admin()
        } else {
            owner == self.id()
        }
    }
}

/// Personne à qui sert l'exemplaire `key` d'un module ; vide pour celui de la maison.
#[must_use]
pub fn owner_of(key: &str) -> &str {
    key.split_once(MARK).map_or("", |(_, person)| person)
}

/// Module dont `key` est un exemplaire.
#[must_use]
pub fn base_of(key: &str) -> &str {
    key.split_once(MARK).map_or(key, |(base, _)| base)
}

/// Exemplaire du module `base` pour `person` ; celui de la maison si elle est vide.
#[must_use]
pub fn copy_for(base: &str, person: &str) -> String {
    if person.is_empty() {
        base.to_owned()
    } else {
        format!("{base}{MARK}{person}")
    }
}

/// Profil d'une personne.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    /// Numéro, jamais repris.
    pub id: String,
    /// Prénom.
    pub name: String,
    /// Rang de sa couleur, sous [`COLORS`].
    pub color: u8,
    /// Vrai si elle règle l'appareil.
    pub admin: bool,
    /// Vrai si elle a un mot de passe pour l'administration dans un navigateur.
    pub password: bool,
    /// Change avec son NIP, son mot de passe et ses droits : les accès ouverts avant ne valent plus.
    #[serde(skip)]
    pub stamp: u64,
}

impl Person {
    /// Pour qui l'appareil agit quand elle est là.
    #[must_use]
    pub fn who(&self) -> Who {
        Who::Person {
            id: self.id.clone(),
            admin: self.admin,
        }
    }

    /// Première lettre de son prénom, en majuscule.
    #[must_use]
    pub fn initial(&self) -> String {
        self.name
            .chars()
            .take(1)
            .flat_map(char::to_uppercase)
            .collect()
    }
}

/// D'où un NIP est tapé. Chaque endroit a ses échecs : un appareil du réseau ne peut pas
/// fermer l'écran du mur à quelqu'un.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// À l'écran.
    Screen,
    /// Depuis un navigateur.
    Network,
}

impl Place {
    const fn name(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Network => "network",
        }
    }
}

struct Inner {
    /// Rien si la base ne s'est pas ouverte : personne n'entre, et l'écran reste en invité.
    connection: Option<Mutex<Connection>>,
    known: Mutex<Vec<Person>>,
    /// Personne présente devant l'écran.
    here: Mutex<String>,
}

/// Profils de l'appareil. Les clones désignent les mêmes.
#[derive(Clone)]
pub struct People {
    inner: Arc<Inner>,
}

impl fmt::Debug for People {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("People")
            .field("count", &self.list().len())
            .finish_non_exhaustive()
    }
}

fn broken(error: rusqlite::Error) -> Error {
    Error::config(tr!("profils inaccessibles")).with_source(error)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    rand::fill(&mut bytes)
        .map_err(|error| Error::config(tr!("aléa indisponible")).with_source(error.to_string()))?;
    Ok(bytes)
}

/// Sel neuf et empreinte de `text`.
fn seal(text: &str, rounds: NonZeroU32) -> Result<([u8; 16], [u8; 32]), Error> {
    let salt = random::<16>()?;
    let mut print = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        &salt,
        text.as_bytes(),
        &mut print,
    );
    Ok((salt, print))
}

fn is_sealed(text: &str, salt: &[u8], print: &[u8], rounds: NonZeroU32) -> bool {
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        salt,
        text.as_bytes(),
        print,
    )
    .is_ok()
}

/// Vérifie qu'un NIP convient, avant de l'accepter.
///
/// # Errors
///
/// Échoue avec la raison à montrer.
pub fn check_pin(pin: &str) -> Result<(), Error> {
    if !(DIGITS..=MAX_DIGITS).contains(&pin.len()) || !pin.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(Error::config(tr!(
            "Le NIP doit avoir de {least} à {most} chiffres",
            least = DIGITS,
            most = MAX_DIGITS
        )));
    }
    let digits = pin.as_bytes();
    let step = |by: i16| {
        digits
            .windows(2)
            .all(|two| i16::from(two[1]) - i16::from(two[0]) == by)
    };
    if step(0) || step(1) || step(-1) {
        return Err(Error::config(tr!("Ce NIP est trop facile à deviner")));
    }
    Ok(())
}

/// Vérifie qu'un mot de passe d'administration convient, avant de l'accepter.
///
/// # Errors
///
/// Échoue avec la raison à montrer.
pub fn check_password(text: &str) -> Result<(), Error> {
    let length = text.chars().count();
    if !(PASSWORD_LEAST..=PASSWORD_MOST).contains(&length) {
        return Err(Error::config(tr!(
            "Le mot de passe doit avoir au moins {least} caractères",
            least = PASSWORD_LEAST
        )));
    }
    let first = text.chars().next();
    if text.chars().all(|letter| Some(letter) == first)
        || text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(Error::config(tr!(
            "Ce mot de passe est trop facile à deviner"
        )));
    }
    Ok(())
}

fn check_name(name: &str) -> Result<String, Error> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(Error::config(tr!(
            "Écris un prénom de {most} lettres au plus",
            most = MAX_NAME
        )));
    }
    Ok(name)
}

fn taken(error: rusqlite::Error) -> Error {
    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        return Error::config(tr!("Quelqu’un porte déjà ce prénom ici"));
    }
    broken(error)
}

fn unknown() -> Error {
    Error::config(tr!("Ce profil n’existe plus"))
}

fn wrong() -> Error {
    Error::config(tr!("Ce n’est pas le bon NIP."))
}

fn millis(length: Duration) -> i64 {
    i64::try_from(length.as_millis()).unwrap_or(i64::MAX)
}

fn now() -> i64 {
    i64::try_from(wall()).unwrap_or(i64::MAX)
}

fn read(connection: &Connection) -> rusqlite::Result<Vec<Person>> {
    let mut query = connection.prepare(
        "SELECT id, name, color, admin, stamp, password IS NOT NULL FROM people ORDER BY rowid",
    )?;
    let found = query.query_map([], |row| {
        Ok(Person {
            id: row.get(0)?,
            name: row.get(1)?,
            color: row.get(2)?,
            admin: row.get(3)?,
            stamp: row.get::<_, i64>(4)?.cast_unsigned(),
            password: row.get(5)?,
        })
    })?;
    found.collect()
}

fn admins(connection: &Connection) -> rusqlite::Result<u32> {
    connection.query_row("SELECT count(*) FROM people WHERE admin", [], |row| {
        row.get(0)
    })
}

impl People {
    /// Ouvre ou crée les profils de `folder`.
    ///
    /// # Errors
    ///
    /// Échoue si la base ne s'ouvre pas. Elle n'est jamais remplacée par une neuve, qui
    /// ouvrirait tout à n'importe qui : l'appelant prend alors [`People::closed`].
    pub fn open(folder: &Path) -> Result<Self, Error> {
        let path = folder.join(FILE);
        if !path.exists() {
            write_private(&path, &[])
                .map_err(|error| Error::config(tr!("profils inaccessibles")).with_source(error))?;
        }
        let connection = Connection::open(&path).map_err(broken)?;
        connection.execute_batch(SCHEMA).map_err(broken)?;
        let ready = connection.query_row(
            "SELECT count(*) FROM pragma_table_info('people') WHERE name = 'password'",
            [],
            |row| row.get::<_, u32>(0),
        );
        if ready.map_err(broken)? == 0 {
            connection.execute_batch(PASSWORDS).map_err(broken)?;
        }
        let known = read(&connection).map_err(broken)?;
        Ok(Self::with(Some(connection), known))
    }

    /// Profils illisibles : personne ne peut entrer, et rien n'est ouvert pour autant.
    #[must_use]
    pub fn closed() -> Self {
        Self::with(None, Vec::new())
    }

    fn with(connection: Option<Connection>, known: Vec<Person>) -> Self {
        Self {
            inner: Arc::new(Inner {
                connection: connection.map(Mutex::new),
                known: Mutex::new(known),
                here: Mutex::default(),
            }),
        }
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, Error> {
        let connection = self.inner.connection.as_ref();
        connection
            .map(lock)
            .ok_or_else(|| Error::config(tr!("profils inaccessibles")))
    }

    fn refresh(&self, connection: &Connection) -> Result<(), Error> {
        *lock(&self.inner.known) = read(connection).map_err(broken)?;
        Ok(())
    }

    /// Tous, dans l'ordre où ils ont été créés.
    #[must_use]
    pub fn list(&self) -> Vec<Person> {
        lock(&self.inner.known).clone()
    }

    /// Vrai si aucun profil n'a encore été créé.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.connection.is_some() && lock(&self.inner.known).is_empty()
    }

    /// Profil `id`.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<Person> {
        self.list().into_iter().find(|person| person.id == id)
    }

    /// Profil de ce prénom, sans égard aux accents ni aux majuscules.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<Person> {
        let wanted = fold(name.trim());
        let mut known = self.list().into_iter();
        known.find(|person| fold(&person.name) == wanted)
    }

    /// Pour qui agit l'appareil quand il fait quelque chose pour `owner`, même absent.
    #[must_use]
    pub fn on_behalf(&self, owner: &str) -> Who {
        if self.is_empty() {
            return Who::Anyone;
        }
        self.find(owner).map_or(Who::Guest, |person| person.who())
    }

    /// Personne devant l'écran.
    #[must_use]
    pub fn here(&self) -> Option<Person> {
        let id = lock(&self.inner.here).clone();
        self.find(&id)
    }

    /// Pour qui agit l'écran.
    #[must_use]
    pub fn who(&self) -> Who {
        let id = lock(&self.inner.here).clone();
        self.on_behalf(&id)
    }

    /// Ouvre le profil `id` à l'écran.
    ///
    /// # Errors
    ///
    /// Échoue si le NIP n'est pas le bon, ou s'il faut attendre.
    pub fn enter(&self, id: &str, pin: &str) -> Result<Person, Error> {
        let person = self.verify(id, pin, Place::Screen)?;
        self.settle(id);
        Ok(person)
    }

    /// Ouvre à l'écran le profil `id`, dont le NIP vient d'être [vérifié](Self::verify).
    pub fn settle(&self, id: &str) {
        id.clone_into(&mut lock(&self.inner.here));
        self.note_present(id);
    }

    /// Rouvre le profil laissé ouvert avant un redémarrage ; `stay` : il ne se ferme jamais
    /// seul. Sinon, l'oublie.
    pub fn resume(&self, stay: bool) {
        if !stay {
            return self.note_present("");
        }
        let kept = self.connection().ok().and_then(|connection| {
            let mut query = connection.prepare("SELECT person FROM present").ok()?;
            query.query_row([], |row| row.get::<_, String>(0)).ok()
        });
        if let Some(person) = kept.and_then(|id| self.find(&id)) {
            *lock(&self.inner.here) = person.id;
        }
    }

    /// Retient qui est là. Perdu, il faudra seulement retaper son NIP.
    fn note_present(&self, id: &str) {
        if let Ok(connection) = self.connection() {
            let kept = if id.is_empty() {
                connection.execute("DELETE FROM present", [])
            } else {
                connection.execute(
                    "INSERT OR REPLACE INTO present (one, person) VALUES (1, ?)",
                    [id],
                )
            };
            drop(kept);
        }
    }

    /// Revient à la maison.
    pub fn leave(&self) {
        lock(&self.inner.here).clear();
        self.note_present("");
    }

    /// Vérifie le NIP de `id`.
    ///
    /// # Errors
    ///
    /// Échoue si ce n'est pas le bon, ou s'il faut attendre.
    pub fn verify(&self, id: &str, pin: &str, place: Place) -> Result<Person, Error> {
        let connection = self.connection()?;
        let sealed: Option<(Vec<u8>, Vec<u8>)> = connection
            .query_row("SELECT salt, pin FROM people WHERE id = ?", [id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .map_err(broken)?;
        let (salt, print) = sealed.ok_or_else(unknown)?;
        count_try(&connection, id, place)?;
        if !is_sealed(pin.trim(), &salt, &print, ROUNDS) {
            return Err(wrong());
        }
        forgive(&connection, id, Some(place))?;
        drop(connection);
        self.find(id).ok_or_else(unknown)
    }

    /// Vérifie ce que `id` tape dans un navigateur : son mot de passe pour un administrateur,
    /// son NIP pour un membre.
    ///
    /// # Errors
    ///
    /// Échoue si ce n'est pas le bon, s'il faut attendre, ou si un administrateur n'a pas encore
    /// de quoi entrer.
    pub fn verify_remote(&self, id: &str, secret: &str) -> Result<Person, Error> {
        let person = self.find(id).ok_or_else(unknown)?;
        if !person.admin {
            return self.verify(id, secret, Place::Network);
        }
        let connection = self.connection()?;
        let (digits, sealed) = connection
            .query_row(
                "SELECT digits, password_salt, password FROM people WHERE id = ?",
                [id],
                |row| {
                    let sealed: (Option<Vec<u8>>, Option<Vec<u8>>) = (row.get(1)?, row.get(2)?);
                    Ok((row.get::<_, i64>(0)?, sealed.0.zip(sealed.1)))
                },
            )
            .map_err(broken)?;
        let Some((salt, print)) = sealed else {
            drop(connection);
            if usize::try_from(digits).unwrap_or(0) >= OLD_ADMIN_DIGITS {
                return self.verify(id, secret, Place::Network);
            }
            return Err(Error::config(tr!(
                "Choisis d’abord ton mot de passe d’administration sur l’écran, dans Réglages > Profils"
            )));
        };
        // Le calcul est long exprès : que l'écran ne l'attende pas.
        drop(connection);
        // Pas d'attente par personne : n'importe quel appareil du réseau empêcherait la vraie
        // d'entrer. L'administration compte les essais par adresse, et un mot de passe est long.
        let _one = one_at_a_time();
        if !is_sealed(secret, &salt, &print, PASSWORD_ROUNDS) {
            return Err(wrong());
        }
        Ok(person)
    }

    /// Prend le temps d'une vérification : un prénom inconnu ne se reconnaît pas à la vitesse de
    /// la réponse.
    pub fn pretend(&self) {
        let _one = one_at_a_time();
        let _never = is_sealed("", &[0; 16], &[0; 32], PASSWORD_ROUNDS);
    }

    /// Remplace le mot de passe d'administration de `id`. Ses pages ouvertes se ferment.
    ///
    /// # Errors
    ///
    /// Échoue si elle n'est pas administratrice, si le mot de passe ne convient pas ou si
    /// l'écriture échoue.
    pub fn set_password(&self, id: &str, password: &str) -> Result<(), Error> {
        if !self.find(id).ok_or_else(unknown)?.admin {
            return Err(Error::config(tr!(
                "Un membre entre avec son NIP, sans mot de passe"
            )));
        }
        check_password(password)?;
        let (salt, print) = seal(password, PASSWORD_ROUNDS)?;
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE people SET password_salt = ?2, password = ?3, stamp = max(stamp + 1, ?4)
                 WHERE id = ?1",
                params![id, salt, print, now()],
            )
            .map_err(broken)?;
        forgive(&connection, id, Some(Place::Network))?;
        self.refresh(&connection)
    }

    /// Crée un profil. Le premier est administrateur ; il reçoit aussi un code de secours, à
    /// noter, qui ne sera plus jamais montré.
    ///
    /// # Errors
    ///
    /// Échoue si le prénom est pris, si le NIP ne convient pas ou si l'écriture échoue.
    pub fn add(
        &self,
        name: &str,
        pin: &str,
        color: u8,
        admin: bool,
    ) -> Result<(Person, Option<String>), Error> {
        let mut connection = self.connection()?;
        let first = lock(&self.inner.known).is_empty();
        let admin = admin || first;
        let name = check_name(name)?;
        check_pin(pin)?;
        if lock(&self.inner.known).len() >= MOST {
            return Err(Error::config(tr!(
                "déjà {most} profils : il faut en retirer",
                most = MOST
            )));
        }
        let id = random::<4>()?.map(|byte| format!("{byte:02x}")).concat();
        let id = format!("p{id}");
        let (salt, print) = seal(pin, ROUNDS)?;
        let rescue = if first { Some(new_rescue()?) } else { None };
        let transaction = connection.transaction().map_err(broken)?;
        transaction
            .execute(
                "INSERT INTO people (id, name, folded, color, admin, digits, salt, pin, stamp)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    name,
                    fold(&name),
                    color % COLORS,
                    admin,
                    i64::try_from(pin.len()).unwrap_or(0),
                    salt,
                    print,
                    now()
                ],
            )
            .map_err(taken)?;
        if let Some(code) = &rescue {
            save_rescue(&transaction, code)?;
        }
        transaction.commit().map_err(broken)?;
        self.refresh(&connection)?;
        drop(connection);
        let person = self.find(&id).ok_or_else(unknown)?;
        Ok((person, rescue))
    }

    /// Change le prénom, la couleur et les droits de `id`.
    ///
    /// # Errors
    ///
    /// Échoue si le prénom est pris ou si plus personne ne pourrait régler l'appareil.
    pub fn edit(&self, id: &str, name: &str, color: u8, admin: bool) -> Result<(), Error> {
        let name = check_name(name)?;
        let connection = self.connection()?;
        let was: bool = connection
            .query_row("SELECT admin FROM people WHERE id = ?", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(broken)?
            .ok_or_else(unknown)?;
        if was && !admin && admins(&connection).map_err(broken)? < 2 {
            return Err(last_admin());
        }
        connection
            .execute(
                "UPDATE people SET name = ?2, folded = ?3, color = ?4, admin = ?5,
                 password_salt = CASE WHEN ?5 THEN password_salt END,
                 password = CASE WHEN ?5 THEN password END,
                 stamp = CASE WHEN admin = ?5 THEN stamp ELSE max(stamp + 1, ?6) END
                 WHERE id = ?1",
                params![id, name, fold(&name), color % COLORS, admin, now()],
            )
            .map_err(taken)?;
        self.refresh(&connection)
    }

    /// Remplace le NIP de `id`, et oublie ses échecs.
    ///
    /// # Errors
    ///
    /// Échoue si le NIP ne convient pas ou si l'écriture échoue.
    pub fn set_pin(&self, id: &str, pin: &str) -> Result<(), Error> {
        self.find(id).ok_or_else(unknown)?;
        check_pin(pin)?;
        let (salt, print) = seal(pin, ROUNDS)?;
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE people SET salt = ?2, pin = ?3, digits = ?4, stamp = max(stamp + 1, ?5)
                 WHERE id = ?1",
                params![
                    id,
                    salt,
                    print,
                    i64::try_from(pin.len()).unwrap_or(0),
                    now()
                ],
            )
            .map_err(broken)?;
        forgive(&connection, id, None)?;
        self.refresh(&connection)
    }

    /// Remplace ce que l'administrateur `id` a oublié, avec le code de secours : son NIP à
    /// l'écran, son mot de passe dans un navigateur. Rend le nouveau code : l'ancien ne sert
    /// qu'une fois.
    ///
    /// # Errors
    ///
    /// Échoue si le code n'est pas le bon, s'il faut attendre ou si `new` ne convient pas.
    pub fn rescue(&self, id: &str, code: &str, new: &str, place: Place) -> Result<String, Error> {
        if !self.find(id).ok_or_else(unknown)?.admin {
            return Err(Error::config(tr!(
                "Le code de secours est pour un administrateur : lui peut changer ton NIP"
            )));
        }
        match place {
            Place::Screen => check_pin(new)?,
            Place::Network => check_password(new)?,
        }
        let connection = self.connection()?;
        // Compté à part : se tromper de NIP ne retarde pas le code qui en sort.
        // Par le réseau, l'administration compte déjà par adresse : voir `verify_remote`.
        if place == Place::Screen {
            count_try(&connection, "rescue", place)?;
        }
        let sealed: Option<(Vec<u8>, Vec<u8>)> = connection
            .query_row("SELECT salt, code FROM rescue", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .map_err(broken)?;
        let good =
            sealed.is_some_and(|(salt, print)| is_sealed(&plain(code), &salt, &print, ROUNDS));
        if !good {
            return Err(Error::config(tr!("Ce n’est pas le bon code de secours.")));
        }
        let next = new_rescue()?;
        save_rescue(&connection, &next)?;
        forgive(&connection, "rescue", None)?;
        drop(connection);
        match place {
            Place::Screen => self.set_pin(id, new)?,
            Place::Network => self.set_password(id, new)?,
        }
        Ok(next)
    }

    /// Donne un nouveau code de secours ; l'ancien ne vaut plus rien.
    ///
    /// # Errors
    ///
    /// Échoue si l'écriture échoue.
    pub fn renew_rescue(&self) -> Result<String, Error> {
        let new = new_rescue()?;
        save_rescue(&*self.connection()?, &new)?;
        Ok(new)
    }

    /// Supprime le profil `id`. Ce qui lui appartient ailleurs est à l'appelant.
    ///
    /// # Errors
    ///
    /// Échoue si plus personne ne pourrait régler l'appareil, ou si l'écriture échoue.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        let connection = self.connection()?;
        let person = self.find(id).ok_or_else(unknown)?;
        if person.admin && admins(&connection).map_err(broken)? < 2 {
            return Err(last_admin());
        }
        connection
            .execute("DELETE FROM people WHERE id = ?", [id])
            .map_err(broken)?;
        forgive(&connection, id, None)?;
        self.refresh(&connection)?;
        drop(connection);
        let mut here = lock(&self.inner.here);
        if *here == id {
            here.clear();
        }
        Ok(())
    }
}

fn last_admin() -> Error {
    Error::config(tr!(
        "Il faut au moins un administrateur : nomme quelqu’un d’autre d’abord"
    ))
}

/// Code de secours, en trois groupes de quatre signes.
fn new_rescue() -> Result<String, Error> {
    let letters = random::<12>()?.map(|byte| char::from(LETTERS[usize::from(byte % 32)]));
    let groups: Vec<String> = letters
        .chunks(4)
        .map(|group| group.iter().collect())
        .collect();
    Ok(groups.join("-"))
}

/// Le code sans ses tirets ni ses espaces, en majuscules.
fn plain(code: &str) -> String {
    let kept = code.chars().filter(char::is_ascii_alphanumeric);
    kept.map(|letter| letter.to_ascii_uppercase()).collect()
}

fn save_rescue(connection: &Connection, code: &str) -> Result<(), Error> {
    let (salt, print) = seal(&plain(code), ROUNDS)?;
    connection
        .execute(
            "INSERT OR REPLACE INTO rescue (one, salt, code) VALUES (1, ?, ?)",
            params![salt, print],
        )
        .map(drop)
        .map_err(broken)
}

/// Un seul mot de passe se vérifie à la fois : en envoyer cent n'occupe pas tout l'appareil.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Compte un essai avant de le juger : en envoyer cent à la fois n'aide pas.
fn count_try(connection: &Connection, person: &str, place: Place) -> Result<(), Error> {
    let known: Option<(u32, i64)> = connection
        .query_row(
            "SELECT count, until FROM tries WHERE person = ? AND place = ?",
            [person, place.name()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(broken)?;
    let (count, until) = known.unwrap_or_default();
    let now = now();
    // L'horloge a pu reculer : on n'attend jamais plus que la plus longue attente.
    let left = (until - now).min(millis(MAX_WAIT));
    if left > 0 {
        return Err(Error::config(tr!(
            "Trop d'essais. Attends {seconds} s.",
            seconds = left / 1_000 + 1
        )));
    }
    let count = count.saturating_add(1);
    let wait = count.checked_sub(FREE_TRIES).map_or(0, |times| {
        millis((WAIT * 2_u32.pow(times.min(10))).min(MAX_WAIT))
    });
    connection
        .execute(
            "INSERT OR REPLACE INTO tries (person, place, count, until) VALUES (?, ?, ?, ?)",
            params![person, place.name(), count, now + wait],
        )
        .map(drop)
        .map_err(broken)
}

fn forgive(connection: &Connection, person: &str, place: Option<Place>) -> Result<(), Error> {
    let place = place.map_or("", Place::name);
    connection
        .execute(
            "DELETE FROM tries WHERE person = ?1 AND (?2 = '' OR place = ?2)",
            [person, place],
        )
        .map(drop)
        .map_err(broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_nip_ouvre_un_seul_profil_et_les_echecs_font_attendre() {
        let folder = tempfile::tempdir().unwrap();
        let people = People::open(folder.path()).unwrap();
        assert_eq!(people.who(), Who::Anyone);
        // Le premier est administrateur, quoi qu'on dise.
        people.add("Marie", "482", 0, false).unwrap_err();
        let (marie, rescue) = people.add(" Marie ", "482915", 0, false).unwrap();
        assert!(marie.admin && rescue.is_some());
        assert_eq!(people.who(), Who::Guest);
        let (lea, none) = people.add("Léa", "4829", 7, false).unwrap();
        assert_eq!((lea.color, none, lea.initial()), (1, None, "L".to_owned()));
        people.add("lea", "7391", 0, false).unwrap_err();
        for easy in ["1234", "4321", "0000", "12", "12a4", "1234567890123"] {
            check_pin(easy).unwrap_err();
        }
        assert_eq!(people.named("LEA").unwrap().id, lea.id);

        people.enter(&lea.id, "482915").unwrap_err();
        assert_eq!(people.here(), None);
        people.enter(&lea.id, "4829").unwrap();
        assert_eq!(people.who(), lea.who());
        assert!(!people.who().is_admin());

        // Des échecs du réseau ne ferment pas l'écran, et survivent au redémarrage.
        for _ in 0..FREE_TRIES {
            people.verify(&lea.id, "9999", Place::Network).unwrap_err();
        }
        let people = People::open(folder.path()).unwrap();
        assert_eq!(people.who(), Who::Guest);
        let late = people.verify(&lea.id, "4829", Place::Network).unwrap_err();
        assert!(late.message().contains("30"), "{}", late.message());
        people.enter(&lea.id, "4829").unwrap();
        // Un administrateur remplace un NIP oublié, et l'attente tombe.
        people.set_pin(&lea.id, "7391").unwrap();
        assert!(people.find(&lea.id).unwrap().stamp > lea.stamp);
        people.verify(&lea.id, "7391", Place::Network).unwrap();
    }

    #[test]
    fn il_reste_toujours_un_administrateur() {
        let folder = tempfile::tempdir().unwrap();
        let people = People::open(folder.path()).unwrap();
        let (marie, rescue) = people.add("Marie", "482915", 0, true).unwrap();
        let (lea, _) = people.add("Léa", "4829", 1, false).unwrap();
        people.remove(&marie.id).unwrap_err();
        people.edit(&marie.id, "Marie", 0, false).unwrap_err();
        people.edit(&lea.id, "Léa", 1, true).unwrap();

        let code = rescue.unwrap();
        let typed = code.replace('-', " ").to_lowercase();
        let place = Place::Screen;
        people
            .rescue(&marie.id, "AAAA", "605172", place)
            .unwrap_err();
        let next = people.rescue(&marie.id, &typed, "605172", place).unwrap();
        people.enter(&marie.id, "605172").unwrap();
        // Il ne sert qu'une fois.
        people
            .rescue(&marie.id, &code, "605173", place)
            .unwrap_err();
        assert_ne!(next, code);

        people.remove(&marie.id).unwrap();
        assert_eq!(people.who(), Who::Guest);
        assert_eq!(people.on_behalf(&marie.id), Who::Guest);
    }

    #[test]
    fn un_administrateur_entre_du_reseau_avec_un_mot_de_passe() {
        let folder = tempfile::tempdir().unwrap();
        let people = People::open(folder.path()).unwrap();
        let (marie, code) = people.add("Marie", "482915", 0, true).unwrap();
        let (lea, _) = people.add("Léa", "4829", 1, false).unwrap();
        // Un NIP d'avant sert encore ; un NIP court, jamais.
        people.verify_remote(&marie.id, "482915").unwrap();
        people.set_pin(&marie.id, "7391").unwrap();
        people.verify_remote(&marie.id, "7391").unwrap_err();
        for weak in ["court", "aaaaaaaaaaaa", "8264019375"] {
            people.set_password(&marie.id, weak).unwrap_err();
        }
        let before = people.find(&marie.id).unwrap();
        people.set_password(&marie.id, "un chat gris").unwrap();
        let after = people.find(&marie.id).unwrap();
        assert!(!before.password && after.password && after.stamp > before.stamp);
        people.verify_remote(&marie.id, "un chat gris").unwrap();
        // Qui se trompe exprès n'empêche pas la vraie d'entrer.
        for _ in 0..=FREE_TRIES {
            people.verify_remote(&marie.id, "7391").unwrap_err();
        }
        people.verify_remote(&marie.id, "un chat gris").unwrap();
        // Le NIP reste celui de l'écran, et un membre n'a que lui.
        people.enter(&marie.id, "7391").unwrap();
        people.set_password(&lea.id, "un chat gris").unwrap_err();
        people.verify_remote(&lea.id, "4829").unwrap();
        // Oublié, le code de secours en donne un autre sans toucher au NIP.
        let code = code.unwrap();
        people
            .rescue(&marie.id, &code, "un chien roux", Place::Network)
            .unwrap();
        people.verify_remote(&marie.id, "un chien roux").unwrap();
        people.enter(&marie.id, "7391").unwrap();
        // Redevenue membre, elle n'a plus de mot de passe.
        people.edit(&lea.id, "Léa", 1, true).unwrap();
        people.edit(&marie.id, "Marie", 0, false).unwrap();
        assert!(!people.find(&marie.id).unwrap().password);
    }

    #[test]
    fn un_profil_jamais_ferme_revient_apres_un_redemarrage() {
        let folder = tempfile::tempdir().unwrap();
        let people = People::open(folder.path()).unwrap();
        let (marie, _) = people.add("Marie", "4829", 0, true).unwrap();
        people.enter(&marie.id, "4829").unwrap();
        let again = |stay| {
            let people = People::open(folder.path()).unwrap();
            people.resume(stay);
            people.here().map(|person| person.id)
        };
        assert_eq!(again(true), Some(marie.id.clone()));
        assert_eq!(again(false), None);
        // Fermé, ou oublié par un réglage changé, il ne revient pas.
        assert_eq!(again(true), None);
        people.settle(&marie.id);
        people.leave();
        assert_eq!(again(true), None);
    }

    #[test]
    fn des_profils_d_avant_gagnent_un_mot_de_passe() {
        let folder = tempfile::tempdir().unwrap();
        let old = Connection::open(folder.path().join(FILE)).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        drop(old);
        for _ in 0..2 {
            People::open(folder.path()).unwrap();
        }
        let people = People::open(folder.path()).unwrap();
        let (marie, _) = people.add("Marie", "4829", 0, true).unwrap();
        people.set_password(&marie.id, "un chat gris").unwrap();
    }

    #[test]
    fn des_profils_illisibles_n_ouvrent_rien() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join(FILE),
            "pas une base, mais un texte assez long",
        )
        .unwrap();
        People::open(folder.path()).unwrap_err();
        let people = People::closed();
        assert_eq!(people.who(), Who::Guest);
        people.add("Marie", "482915", 0, true).unwrap_err();
    }

    #[test]
    fn chacun_voit_la_maison_et_ce_qui_est_a_lui() {
        let who = |id: &str, admin| Who::Person {
            id: id.to_owned(),
            admin,
        };
        let (marie, lea) = (who("p1", true), who("p2", false));
        assert!(lea.sees("") && lea.sees("p2") && !lea.sees("p1"));
        assert!(!marie.sees("p2") && !Who::Guest.sees("p2"));
        assert!(marie.rules("") && !lea.rules("") && lea.rules("p2") && !marie.rules("p2"));
        assert!(Who::Anyone.rules("") && !Who::Guest.rules(""));
        assert_eq!(copy_for("a.b", "p1"), "a.b@p1");
        assert_eq!((base_of("a.b@p1"), owner_of("a.b@p1")), ("a.b", "p1"));
        assert_eq!((base_of("a.b"), owner_of("a.b")), ("a.b", ""));
    }
}
