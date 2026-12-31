//! Modèles gardés sur le disque de l'appareil.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::Permissions;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::Local;
use albertos_i18n::tr;
use albertos_link::Models;
use reqwest::{Client, StatusCode, header};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::task::AbortHandle;

use crate::catalogue::{self, File, Kind, MODELS, Model, WORD_MOST};

/// Attente d'une connexion, puis d'un morceau : un gros modèle prend le temps qu'il faut,
/// tant qu'il avance.
const CONNECT: Duration = Duration::from_secs(10);
const STALL: Duration = Duration::from_secs(60);
/// Reprises d'un fichier coupé avant d'abandonner.
const TRIES: u32 = 5;
/// Fin du nom d'un fichier encore incomplet.
const PART: &str = "part";

/// Où en est un modèle.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum State {
    /// Pas sur l'appareil.
    Absent,
    /// Il arrive ; part reçue, entre 0 et 1.
    Downloading {
        /// Part reçue.
        progress: f32,
    },
    /// Prêt.
    Installed,
    /// Le téléchargement a échoué ; il reprendra où il en était.
    Failed {
        /// Phrase à montrer.
        message: String,
    },
}

/// Un modèle, tel qu'on le montre.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// Identifiant, celui des réglages.
    pub id: String,
    /// Usage.
    pub kind: Kind,
    /// Nom affiché ; pour un mot de réveil, ce qu'il faut dire.
    pub name: String,
    /// Code de langue ; vide s'il en connaît plusieurs.
    pub language: String,
    /// Licence ; vide pour un modèle ajouté à la main.
    pub license: String,
    /// Page de ses auteurs.
    pub about: String,
    /// Octets à télécharger, ou sur le disque.
    pub size: u64,
    /// Ajouté à la main.
    pub own: bool,
    /// Où il en est.
    #[serde(flatten)]
    pub state: State,
}

/// Ce qui vient d'arriver à un modèle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Téléchargé et vérifié.
    Ready {
        /// Identifiant.
        id: &'static str,
        /// Nom affiché.
        name: &'static str,
    },
    /// Le téléchargement a échoué.
    Failed {
        /// Identifiant.
        id: &'static str,
        /// Nom affiché.
        name: &'static str,
        /// Phrase à montrer.
        message: String,
    },
    /// Ajouté à la main, ou effacé.
    Other,
}

type Changed = Box<dyn Fn(&Change) + Send + Sync>;

struct Inner {
    folder: PathBuf,
    /// Téléchargements en cours ou ratés, et de quoi arrêter les premiers.
    moving: Mutex<BTreeMap<&'static str, (State, Option<AbortHandle>)>>,
    changed: OnceLock<Changed>,
}

/// Modèles de l'appareil.
///
/// Les clones désignent le même dossier.
#[derive(Clone)]
pub struct Library {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("folder", &self.inner.folder)
            .finish_non_exhaustive()
    }
}

impl Library {
    /// Modèles rangés dans `folder`, créé au premier besoin.
    #[must_use]
    pub fn new(folder: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                folder,
                moving: Mutex::default(),
                changed: OnceLock::new(),
            }),
        }
    }

    /// Appelle `changed` quand un modèle arrive, s'en va ou ne se télécharge pas. Seul le premier compte.
    pub fn on_change(&self, changed: impl Fn(&Change) + Send + Sync + 'static) {
        // Déjà relié : le premier reste, comme promis.
        drop(self.inner.changed.set(Box::new(changed)));
    }

    fn tell(&self, change: &Change) {
        if let Some(changed) = self.inner.changed.get() {
            changed(change);
        }
    }

    fn moving(&self) -> MutexGuard<'_, BTreeMap<&'static str, (State, Option<AbortHandle>)>> {
        self.inner
            .moving
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn home(&self, model: &Model) -> PathBuf {
        match model.kind {
            Kind::Speech => self.inner.folder.join("speech").join(model.id),
            Kind::Voice => self.inner.folder.join("voices").join(model.id),
            Kind::Word => self.inner.folder.join("wake"),
        }
    }

    fn own(&self, id: &str) -> PathBuf {
        self.inner.folder.join("words").join(format!("{id}.onnx"))
    }

    /// Fichiers d'un modèle, l'adresse de chacun et sa place.
    fn files(&self, model: &'static Model) -> Vec<(&'static File, String, PathBuf)> {
        let home = self.home(model);
        let place = |base: &str, file: &'static File| {
            (file, format!("{base}/{}", file.name), home.join(file.name))
        };
        let mut files: Vec<_> = model
            .files
            .iter()
            .map(|file| place(model.base, file))
            .collect();
        if model.kind == Kind::Word {
            files.extend(
                catalogue::WAKE
                    .iter()
                    .map(|file| place(catalogue::WAKE_BASE, file)),
            );
        }
        files
    }

    fn is_here(&self, model: &'static Model) -> bool {
        self.files(model)
            .iter()
            .all(|(file, _, path)| length(path) == Some(file.size))
    }

    /// Vrai si `id` est prêt à servir.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        match catalogue::find(id) {
            Some(model) => self.is_here(model),
            None => is_plain(id) && self.own(id).is_file(),
        }
    }

    /// Modèles proposés puis ajoutés à la main, avec le texte choisi pour ces derniers.
    #[must_use]
    pub fn list(&self, texts: &BTreeMap<String, String>) -> Vec<Entry> {
        let moving = self.moving();
        let offered = MODELS.iter().map(|model| Entry {
            id: model.id.to_owned(),
            kind: model.kind,
            name: model.name.to_owned(),
            language: model.language.to_owned(),
            license: model.license.to_owned(),
            about: model.about.to_owned(),
            size: self.files(model).iter().map(|(file, ..)| file.size).sum(),
            own: false,
            state: match moving.get(model.id) {
                Some((state, _)) => state.clone(),
                None if self.is_here(model) => State::Installed,
                None => State::Absent,
            },
        });
        let own = texts.iter().filter_map(|(id, text)| {
            let size = is_plain(id).then(|| length(&self.own(id))).flatten()?;
            Some(Entry {
                id: id.clone(),
                kind: Kind::Word,
                name: text.clone(),
                language: String::new(),
                license: String::new(),
                about: String::new(),
                size,
                own: true,
                state: State::Installed,
            })
        });
        offered.chain(own).collect()
    }

    /// Ce que les moteurs doivent charger pour ces réglages ; un modèle absent est ignoré.
    #[must_use]
    pub fn models(&self, chosen: &Local) -> Models {
        lend(&self.inner.folder);
        let ready = |id: &str, kind| {
            let model = catalogue::find(id).filter(|model| model.kind == kind);
            model.filter(|model| self.is_here(model))
        };
        let mut models = Models {
            speech: ready(&chosen.speech, Kind::Speech).map(|model| self.home(model)),
            ..Models::default()
        };
        if let Some(voice) = ready(&chosen.voice, Kind::Voice) {
            models.voices.insert(voice.id.to_owned(), self.home(voice));
        }
        let word = ready(&chosen.word, Kind::Word)
            .map(|model| self.home(model).join(model.files[0].name))
            .or_else(|| {
                let known = catalogue::find(&chosen.word).is_none() && self.has(&chosen.word);
                known.then(|| self.own(&chosen.word))
            });
        // Un mot ajouté à la main se sert aussi des modèles communs.
        let common = self.inner.folder.join("wake");
        if let Some(word) = word
            && has_common(&common)
        {
            models.words.insert(chosen.word.clone(), word);
            models.wake = Some(common);
        }
        models
    }

    /// Commence ou reprend un téléchargement.
    ///
    /// # Errors
    ///
    /// Échoue si ce modèle n'est pas proposé.
    pub fn install(&self, id: &str) -> Result<(), Error> {
        let model = catalogue::find(id).ok_or_else(unknown)?;
        let mut moving = self.moving();
        if matches!(moving.get(model.id), Some((State::Downloading { .. }, _))) {
            return Ok(());
        }
        let library = self.clone();
        let task = tokio::spawn(async move {
            let result = library.fetch(model).await;
            match &result {
                Ok(()) => drop(library.moving().remove(model.id)),
                Err(error) => {
                    tracing::warn!(model = model.id, %error, "{}", tr!("téléchargement d'un modèle en échec"));
                    let message = error.message().to_owned();
                    library
                        .moving()
                        .insert(model.id, (State::Failed { message }, None));
                }
            }
            let (id, name) = (model.id, model.name);
            library.tell(&match result {
                Ok(()) => Change::Ready { id, name },
                Err(error) => Change::Failed {
                    id,
                    name,
                    message: error.message().to_owned(),
                },
            });
        });
        let state = State::Downloading { progress: 0.0 };
        moving.insert(model.id, (state, Some(task.abort_handle())));
        Ok(())
    }

    /// Arrête un téléchargement ; ce qui est reçu reste, pour le reprendre.
    pub fn stop(&self, id: &str) {
        if let Some(model) = catalogue::find(id)
            && let Some((_, Some(task))) = self.moving().remove(model.id)
        {
            task.abort();
        }
    }

    /// Efface un modèle, ou un mot ajouté à la main.
    ///
    /// # Errors
    ///
    /// Échoue si le disque refuse.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        self.stop(id);
        let paths = match catalogue::find(id) {
            // Les modèles communs restent : d'autres mots s'en servent.
            Some(model) => {
                let home = self.home(model);
                model
                    .files
                    .iter()
                    .map(|file| home.join(file.name))
                    .collect()
            }
            None if is_plain(id) => vec![self.own(id)],
            None => return Err(unknown()),
        };
        for path in paths {
            for path in [part(&path), path] {
                match std::fs::remove_file(&path) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(lost(error));
                    }
                    _ => {}
                }
            }
        }
        self.moving().retain(|known, _| *known != id);
        self.tell(&Change::Other);
        Ok(())
    }

    /// Ajoute un mot de réveil fait ailleurs, et rend son identifiant. Prend aussi les
    /// modèles communs, s'ils manquent.
    ///
    /// # Errors
    ///
    /// Échoue si ce n'est pas un modèle ONNX, ou si le disque ou le réseau refusent.
    pub async fn add_word(&self, name: &str, content: &[u8]) -> Result<String, Error> {
        // Tout modèle ONNX commence par le numéro de son format, le champ 1.
        if content.first() != Some(&0x08) || content.len() > WORD_MOST {
            return Err(Error::config(tr!(
                "Ce fichier n’est pas un modèle de mot de réveil au format ONNX"
            )));
        }
        let id: String = name
            .chars()
            .map(|letter| {
                if letter.is_ascii_alphanumeric() {
                    letter.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .take(48)
            .collect();
        let id = format!("own_{}", id.trim_matches('_'));
        let home = self.inner.folder.join("wake");
        for file in catalogue::WAKE {
            let address = format!("{}/{}", catalogue::WAKE_BASE, file.name);
            get(&address, file, &home.join(file.name), |_| {}).await?;
        }
        let path = self.own(&id);
        store(&path, content).await.map_err(lost)?;
        self.tell(&Change::Other);
        Ok(id)
    }

    async fn fetch(&self, model: &'static Model) -> Result<(), Error> {
        let files = self.files(model);
        let total: u64 = files.iter().map(|(file, ..)| file.size).sum();
        let mut before = 0;
        for (file, address, path) in files {
            get(&address, file, &path, |received| {
                let progress = share(before + received, total);
                if let Some((state, _)) = self.moving().get_mut(model.id) {
                    *state = State::Downloading { progress };
                }
            })
            .await?;
            before += file.size;
        }
        Ok(())
    }
}

/// Laisse le groupe lire les modèles : les moteurs ont leur propre compte, qui en fait partie.
/// Ce qui ne peut pas l'être se verra au chargement du modèle.
fn lend(path: &Path) {
    let Ok(about) = std::fs::symlink_metadata(path) else {
        return;
    };
    let wanted = match about.file_type() {
        kind if kind.is_dir() => 0o750,
        kind if kind.is_file() => 0o640,
        _ => return,
    };
    if about.permissions().mode() & 0o777 != wanted {
        let _ = std::fs::set_permissions(path, Permissions::from_mode(wanted));
    }
    if about.is_dir() {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            lend(&entry.path());
        }
    }
}

fn has_common(folder: &Path) -> bool {
    catalogue::WAKE
        .iter()
        .all(|file| length(&folder.join(file.name)) == Some(file.size))
}

#[expect(clippy::cast_precision_loss, reason = "une barre d'avancement")]
fn share(received: u64, total: u64) -> f32 {
    received as f32 / total.max(1) as f32
}

/// Un identifiant ne sort jamais du dossier.
fn is_plain(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn unknown() -> Error {
    Error::config(tr!("Ce modèle n’est pas proposé"))
}

fn lost(error: std::io::Error) -> Error {
    Error::config(tr!(
        "Le modèle ne peut pas être enregistré : le disque est peut-être plein"
    ))
    .with_source(error)
}

fn length(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|about| about.len())
}

fn part(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{PART}"));
    name.into()
}

async fn store(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        tokio::fs::create_dir_all(folder).await?;
    }
    let part = part(path);
    let mut file = tokio::fs::File::create(&part).await?;
    file.write_all(content).await?;
    // Écrit pour vrai avant de prendre son nom : une coupure ne laisse pas un faux modèle.
    file.sync_all().await?;
    tokio::fs::rename(part, path).await
}

/// Télécharge un fichier là où il s'était arrêté, et vérifie son empreinte.
async fn get(
    address: &str,
    file: &File,
    path: &Path,
    mut received: impl FnMut(u64),
) -> Result<(), Error> {
    if length(path) == Some(file.size) {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(lost)?;
    }
    let client = Client::builder()
        .user_agent(albertos_core::USER_AGENT)
        .connect_timeout(CONNECT)
        .read_timeout(STALL)
        .build()
        .map_err(away)?;
    let part = part(path);
    let mut tries = 0;
    loop {
        match resume(&client, address, file, &part, &mut received).await {
            Ok(()) => break,
            Err(Trouble::Final(error)) => return Err(error),
            Err(Trouble::Cut(error)) => {
                tries += 1;
                if tries >= TRIES {
                    return Err(away(error));
                }
                tokio::time::sleep(Duration::from_secs(u64::from(tries) * 2)).await;
            }
        }
    }
    let checked = part.clone();
    let digest = tokio::task::spawn_blocking(move || digest(&checked)).await;
    let digest = digest
        .map_err(std::io::Error::other)
        .and_then(|digest| digest);
    if digest.map_err(lost)? != file.sha256 {
        tokio::fs::remove_file(&part).await.map_err(lost)?;
        return Err(Error::config(tr!(
            "Le modèle reçu n’est pas celui attendu : il a été effacé"
        )));
    }
    tokio::fs::rename(part, path).await.map_err(lost)
}

fn away(error: reqwest::Error) -> Error {
    Error::config(tr!("Le modèle ne se télécharge pas : vérifie la connexion")).with_source(error)
}

enum Trouble {
    /// Le réseau a lâché : la suite peut reprendre.
    Cut(reqwest::Error),
    Final(Error),
}

async fn resume(
    client: &Client,
    address: &str,
    file: &File,
    part: &Path,
    received: &mut impl FnMut(u64),
) -> Result<(), Trouble> {
    let full = |error| Trouble::Final(lost(error));
    let mut done = length(part).filter(|done| *done <= file.size).unwrap_or(0);
    if done == file.size {
        return Ok(());
    }
    let mut request = client.get(address);
    if done > 0 {
        request = request.header(header::RANGE, format!("bytes={done}-"));
    }
    let response = request.send().await.map_err(Trouble::Cut)?;
    let mut response = response.error_for_status().map_err(|error| {
        let gone = error
            .status()
            .is_some_and(|status| status.is_client_error());
        if gone {
            Trouble::Final(away(error))
        } else {
            Trouble::Cut(error)
        }
    })?;
    // Un serveur qui ne sait pas reprendre renvoie tout.
    if response.status() != StatusCode::PARTIAL_CONTENT {
        done = 0;
    }
    let mut output = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(done == 0)
        .append(done > 0)
        .open(part)
        .await
        .map_err(full)?;
    received(done);
    while let Some(chunk) = response.chunk().await.map_err(Trouble::Cut)? {
        done += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if done > file.size {
            // Le disque de l'appareil ne se remplit pas d'un fichier qui n'est pas le bon.
            drop(output);
            tokio::fs::remove_file(part).await.map_err(full)?;
            return Err(Trouble::Final(Error::config(tr!(
                "Le modèle reçu n’est pas celui attendu : il a été effacé"
            ))));
        }
        output.write_all(&chunk).await.map_err(full)?;
        received(done);
    }
    output.sync_all().await.map_err(full)
}

fn digest(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0; 1024 * 1024];
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
    }
    let mut text = String::new();
    for byte in hasher.finalize() {
        write!(text, "{byte:02x}").expect("écrire dans une chaîne n'échoue pas");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    use super::*;

    /// Serveur d'un seul fichier, qui coupe la première réponse au milieu.
    async fn server(content: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/modele", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut cut = true;
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 4096];
                let read = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).to_lowercase();
                let from = request
                    .split_once("range: bytes=")
                    .and_then(|(_, rest)| rest.split_once('-'))
                    .map_or(0, |(from, _)| from.parse().unwrap());
                let rest = &content[from..];
                let status = if from > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
                    rest.len()
                );
                stream.write_all(head.as_bytes()).await.unwrap();
                let half = std::mem::replace(&mut cut, false);
                let sent = if half { rest.len() / 2 } else { rest.len() };
                stream.write_all(&rest[..sent]).await.unwrap();
            }
        });
        address
    }

    fn expected(content: &[u8], sha256: &'static str) -> File {
        File {
            name: "modele",
            size: u64::try_from(content.len()).unwrap(),
            sha256,
        }
    }

    const CONTENT: &[u8] = b"0123456789";
    const SHA: &str = "84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882";

    #[tokio::test]
    async fn reprend_un_telechargement_coupe() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a/modele");
        let address = server(CONTENT).await;
        let mut seen = Vec::new();
        get(&address, &expected(CONTENT, SHA), &path, |done| {
            seen.push(done);
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), CONTENT);
        assert!(seen.contains(&5) && seen.last() == Some(&10), "{seen:?}");
        assert!(!part(&path).exists());
    }

    #[tokio::test]
    async fn refuse_un_autre_fichier() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("modele");
        let wrong = "0".repeat(64).leak();
        let address = server(CONTENT).await;
        let error = get(&address, &expected(CONTENT, wrong), &path, |_| {}).await;
        assert!(error.unwrap_err().is_config());
        // Plus long que prévu : arrêté avant de remplir le disque.
        let short = File {
            size: 3,
            ..expected(CONTENT, SHA)
        };
        get(&address, &short, &path, |_| {}).await.unwrap_err();
        assert!(!path.exists() && !part(&path).exists());
    }

    #[tokio::test]
    async fn garde_les_mots_ajoutes() {
        let folder = tempfile::tempdir().unwrap();
        let library = Library::new(folder.path().to_owned());
        library.add_word("x", b"PK\x03\x04").await.unwrap_err();
        // Sans réseau : les modèles communs sont déjà là.
        let common = folder.path().join("wake");
        std::fs::create_dir_all(&common).unwrap();
        for file in catalogue::WAKE {
            let empty = std::fs::File::create(common.join(file.name)).unwrap();
            empty.set_len(file.size).unwrap();
        }
        let id = library.add_word("OK Albert!", &[8, 1]).await.unwrap();
        assert_eq!(id, "own_ok_albert");
        let texts = [(id.clone(), "OK Albert".to_owned())].into();
        let list = library.list(&texts);
        let own = list.last().unwrap();
        assert!(own.own && own.name == "OK Albert" && own.state == State::Installed);
        let chosen = Local {
            word: id.clone(),
            voice: "fr_FR-siwis-medium".to_owned(),
            ..Local::default()
        };
        let models = library.models(&chosen);
        assert_eq!(models.words.len(), 1);
        // Le groupe des moteurs les lit, et personne d'autre.
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&common), 0o750);
        assert_eq!(mode(models.words.values().next().unwrap()), 0o640);
        assert!(models.voices.is_empty(), "la voix n'est pas téléchargée");
        for wrong in ["../config", "", "inconnu/x"] {
            assert!(!library.has(wrong));
            library.remove(wrong).unwrap_err();
        }
        library.remove(&id).unwrap();
        assert!(library.models(&chosen).wake.is_none());
    }
}
