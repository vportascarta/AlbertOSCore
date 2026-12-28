//! Dossier de médias de l'appareil : ce que l'on y a déposé, et rien d'autre.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use albertos_core::Error;
use albertos_core::database::fold;
use albertos_core::media::{Kind, Origin};
use albertos_i18n::tr;
use async_trait::async_trait;

use crate::catalog::{Entry, Listing, Provider, Queue, Shop, kind_of};
use crate::player::Item;
use crate::source::Source;

/// Identifiant de cette source.
pub const ID: &str = "files";
/// Éléments d'une page.
const PAGE: usize = 100;
/// Résultats d'une recherche.
const FOUND: usize = 50;
/// Fichiers regardés pendant une recherche ; au-delà, elle s'arrête.
const LOOKED: usize = 50_000;
/// Dossiers les plus profonds d'une recherche.
const DEEPEST: usize = 12;

/// Temps laissé au système pour supprimer un gros dossier.
const ERASED: Duration = Duration::from_secs(60);

/// Demande au système de supprimer un chemin du dossier.
pub type Eraser = Arc<dyn Fn(&str) -> Result<(), Error> + Send + Sync>;

/// Médias déposés dans un dossier.
#[derive(Clone)]
pub struct Folder {
    root: PathBuf,
    /// Montre aussi les documents, pour les joindre à une demande.
    documents: bool,
    eraser: Option<Eraser>,
}

impl fmt::Debug for Folder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folder")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Folder {
    /// Montre `root`, qui peut ne pas encore exister.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            documents: false,
            eraser: None,
        }
    }

    /// Montre aussi les PDF et les textes.
    #[must_use]
    pub fn with_documents(mut self) -> Self {
        self.documents = true;
        self
    }

    /// Tout ce que contient `folder`.
    ///
    /// # Errors
    ///
    /// Échoue si le dossier n'est plus là.
    pub async fn entries(&self, folder: &str) -> Result<Vec<Entry>, Error> {
        let (own, folder) = (self.clone(), folder.to_owned());
        blocking(move || own.list(&folder)).await
    }

    /// Chemin réel de `item`, qui ne sort jamais du dossier.
    ///
    /// # Errors
    ///
    /// Échoue si ce fichier n'est plus là, ou n'est pas de ceux que l'on montre.
    pub async fn path(&self, item: &str) -> Result<PathBuf, Error> {
        let (own, item) = (self.clone(), item.to_owned());
        blocking(move || {
            let path = own.place(&item)?;
            if path.is_file() && own.shows(&item) {
                return Ok(path);
            }
            Err(Error::tool(tr!("ce fichier n’est plus là")))
        })
        .await
    }

    fn shows(&self, name: &str) -> bool {
        kind_of(name).is_some() || self.documents && (is_text(name) || is_document(name))
    }

    /// Supprime par `eraser` : sur un appareil, AlbertOS n'a que le droit de lire.
    #[must_use]
    pub fn with_eraser(mut self, eraser: Eraser) -> Self {
        self.eraser = Some(eraser);
        self
    }

    /// Chemin de `item` lui-même : d'un lien, c'est le lien qui se supprime, pas sa cible.
    fn doomed(&self, item: &str) -> Result<PathBuf, Error> {
        self.place(item)?;
        let (folder, name) = item.rsplit_once('/').unwrap_or(("", item));
        if name.is_empty() {
            return Err(Error::tool(tr!("ce fichier n’est plus là")));
        }
        Ok(self.place(folder)?.join(name))
    }

    fn erase(&self, item: &str) -> Result<(), Error> {
        let path = self.doomed(item)?;
        let done = if path.is_dir() && !path.is_symlink() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        done.map_err(|error| kept().with_source(error))
    }

    /// Chemin réel de `item`. Un lien qui sort du dossier est refusé, comme tout chemin
    /// qui n'est pas simplement plus bas.
    fn place(&self, item: &str) -> Result<PathBuf, Error> {
        let gone = || Error::tool(tr!("ce fichier n’est plus là"));
        let relative = Path::new(item);
        if !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(gone());
        }
        let root = self
            .root
            .canonicalize()
            .map_err(|error| gone().with_source(error))?;
        let path = root.join(relative).canonicalize();
        let path = path.map_err(|error| gone().with_source(error))?;
        if path.starts_with(&root) {
            Ok(path)
        } else {
            Err(gone())
        }
    }

    /// Dossiers puis médias de `folder`, chacun dans l'ordre des noms.
    fn list(&self, folder: &str) -> Result<Vec<Entry>, Error> {
        let mut entries = Vec::new();
        let place = match self.place(folder) {
            Ok(place) => place,
            // Rien n'a encore été déposé.
            Err(_) if folder.is_empty() => return Ok(entries),
            Err(error) => return Err(error),
        };
        let unreadable = |error| Error::tool(tr!("dossier illisible")).with_source(error);
        for file in place.read_dir().map_err(unreadable)?.flatten() {
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            let id = if folder.is_empty() {
                name.clone()
            } else {
                format!("{folder}/{name}")
            };
            // Suit un lien, mais seulement s'il reste dans le dossier.
            let Ok(path) = self.place(&id) else { continue };
            if name.starts_with('.') || (path.is_file() && !self.shows(&name)) {
                continue;
            }
            let title = if path.is_dir() || self.documents {
                name.as_str()
            } else {
                stem(&name)
            };
            entries.push(Entry {
                title: title.to_owned(),
                folder: path.is_dir(),
                id,
                ..Entry::default()
            });
        }
        entries.sort_by_cached_key(|entry| (!entry.folder, natural(&entry.title)));
        Ok(entries)
    }

    fn find(&self, text: &str) -> Vec<Entry> {
        let words: Vec<String> = fold(text).split_whitespace().map(str::to_owned).collect();
        let (mut found, mut looked) = (Vec::new(), 0);
        let mut waiting = vec![(String::new(), 0)];
        while let Some((folder, depth)) = waiting.pop() {
            for mut entry in self.list(&folder).unwrap_or_default() {
                looked += 1;
                if looked > LOOKED || found.len() >= FOUND {
                    return found;
                }
                let (path, name) = (fold(&entry.id), fold(&entry.title));
                // Le nom des dossiers compte aussi : souvent l'artiste ou l'album.
                let all = words.iter().all(|word| path.contains(word));
                let own = words.iter().any(|word| name.contains(word));
                if entry.folder && depth < DEEPEST {
                    waiting.push((entry.id.clone(), depth + 1));
                }
                if all && own {
                    entry.subtitle.clone_from(&folder);
                    found.push(entry);
                }
            }
        }
        found
    }

    fn queue(&self, item: &str) -> Result<Queue, Error> {
        let path = self.place(item)?;
        let folder = item.rsplit_once('/').map_or("", |(folder, _)| folder);
        let (folder, wanted) = if path.is_dir() {
            (item, None)
        } else {
            (folder, Some(item))
        };
        let all = self.list(folder)?;
        let kind = if let Some(wanted) = wanted {
            kind_of(wanted)
        } else {
            // Un album a souvent sa pochette à côté : ce sont ses chansons que l'on veut.
            let mut kinds = all
                .iter()
                .filter(|entry| !entry.folder)
                .map(|entry| kind_of(&entry.id));
            let first = kinds.clone().next().flatten();
            kinds
                .find(|kind| *kind == Some(Kind::Sound))
                .unwrap_or(first)
        };
        // La suite du dossier, mais une photo ne se glisse pas entre deux chansons.
        let alike = all
            .into_iter()
            .filter(|entry| !entry.folder && kind_of(&entry.id) == kind);
        let (mut items, mut start) = (Vec::new(), 0);
        for entry in alike {
            if wanted == Some(entry.id.as_str()) {
                start = items.len();
            }
            items.push(Item {
                source: Source::File(self.place(&entry.id)?),
                // Le titre inscrit dans le fichier vaut mieux ; le nom sert s'il manque.
                title: String::new(),
                subtitle: String::new(),
                fallback: entry.title,
                cover: None,
                cover_url: String::new(),
                live: false,
                genre: None,
                chapters: Vec::new(),
                remote: None,
                origin: Some(Origin {
                    source: ID.to_owned(),
                    item: entry.id,
                }),
            });
        }
        if items.is_empty() {
            return Err(Error::tool(tr!("aucun média dans ce dossier")));
        }
        Ok(Queue { items, start })
    }
}

/// Vrai si `name` finit par l'une de ces extensions.
fn ends(name: &str, wanted: &[&str]) -> bool {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    wanted.iter().any(|wanted| end.eq_ignore_ascii_case(wanted))
}

/// Vrai pour un fichier de texte, d'après son nom.
#[must_use]
pub fn is_text(name: &str) -> bool {
    ends(
        name,
        &["txt", "md", "csv", "json", "log", "ics", "vcf", "srt"],
    )
}

fn is_document(name: &str) -> bool {
    ends(name, &["pdf"])
}

fn kept() -> Error {
    Error::tool(tr!("ce fichier n’a pas pu être supprimé"))
}

/// Nom sans la fin qui dit son format.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Ordre où « 2 » vient avant « 10 ».
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let digits = rest
            .find(|letter: char| !letter.is_ascii_digit())
            .unwrap_or(rest.len());
        let (number, after) = rest.split_at(digits);
        let words = after
            .find(|letter: char| letter.is_ascii_digit())
            .unwrap_or(after.len());
        let (text, after) = after.split_at(words);
        // Ce qui n'a pas de numéro vient après.
        parts.push((number.parse().unwrap_or(u64::MAX), text.to_lowercase()));
        rest = after;
    }
    parts
}

#[async_trait]
impl Provider for Folder {
    fn shops(&self) -> Vec<Shop> {
        vec![Shop {
            id: ID.to_owned(),
            title: tr!("Mes fichiers").to_owned(),
            icon: "folder-open".to_owned(),
            search: true,
            browse: true,
        }]
    }

    async fn browse(&self, _: &str, folder: &str, page: u32) -> Result<Listing, Error> {
        let (own, folder) = (self.clone(), folder.to_owned());
        let all = blocking(move || own.list(&folder)).await?;
        let start = usize::try_from(page).unwrap_or(0).saturating_mul(PAGE);
        Ok(Listing {
            more: all.len() > start.saturating_add(PAGE),
            items: all.into_iter().skip(start).take(PAGE).collect(),
        })
    }

    async fn search(&self, _: &str, text: &str, _: u32) -> Result<Listing, Error> {
        let (own, text) = (self.clone(), text.to_owned());
        let items = blocking(move || Ok(own.find(&text))).await?;
        Ok(Listing { items, more: false })
    }

    async fn resolve(&self, _: &str, item: &str) -> Result<Queue, Error> {
        let (own, item) = (self.clone(), item.to_owned());
        blocking(move || own.queue(&item)).await
    }

    fn removes(&self, _: &str) -> bool {
        true
    }

    async fn remove(&self, _: &str, item: &str) -> Result<(), Error> {
        let (own, wanted) = (self.clone(), item.to_owned());
        let Some(eraser) = &self.eraser else {
            return blocking(move || own.erase(&wanted)).await;
        };
        let path = blocking(move || own.doomed(&wanted)).await?;
        eraser(item)?;
        let gone = async {
            while tokio::fs::symlink_metadata(&path).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(ERASED, gone)
            .await
            .map_err(|_elapsed| kept())
    }
}

/// Lit le disque hors des fils de tokio.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| Error::tool(tr!("dossier illisible")).with_source(error))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench() -> (tempfile::TempDir, Folder) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("media");
        for file in [
            "Miles Davis/Kind of Blue/2 Freddie.mp3",
            "Miles Davis/Kind of Blue/10 Fin.mp3",
            "Miles Davis/Kind of Blue/1 So What.mp3",
            "Miles Davis/Kind of Blue/pochette.jpg",
            "Été/plage.JPG",
            "notes.txt",
            ".cache/x.mp3",
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        std::fs::write(folder.path().join("secret.mp3"), "x").unwrap();
        std::os::unix::fs::symlink(folder.path().join("secret.mp3"), root.join("lien.mp3"))
            .unwrap();
        std::os::unix::fs::symlink("/etc", root.join("etc")).unwrap();
        (folder, Folder::new(root))
    }

    #[test]
    fn ne_montre_que_les_medias_du_dossier() {
        let (_folder, media) = bench();
        let titles = |folder: &str| -> Vec<String> {
            let entries = media.list(folder).unwrap();
            entries.into_iter().map(|entry| entry.title).collect()
        };
        assert_eq!(titles(""), ["Miles Davis", "Été"]);
        let album = titles("Miles Davis/Kind of Blue");
        assert_eq!(album, ["1 So What", "2 Freddie", "10 Fin", "pochette"]);
        for wrong in [
            "..",
            "../secret.mp3",
            "/etc/passwd",
            "etc/passwd",
            "lien.mp3",
            "absent",
        ] {
            media.place(wrong).unwrap_err();
        }
        let nothing = Folder::new("/nulle/part".into()).list("");
        assert_eq!(nothing.unwrap(), []);
    }

    #[test]
    fn joue_la_suite_du_dossier() {
        let (_folder, media) = bench();
        let queue = media
            .queue("Miles Davis/Kind of Blue/2 Freddie.mp3")
            .unwrap();
        assert_eq!((queue.items.len(), queue.start), (3, 1));
        let whole = media.queue("Miles Davis/Kind of Blue").unwrap();
        assert_eq!((whole.items.len(), whole.start), (3, 0));
        assert_eq!(whole.items[0].fallback, "1 So What");
        media.queue("Miles Davis").unwrap_err();
    }

    #[tokio::test]
    async fn supprime_un_fichier_un_lien_ou_un_dossier() {
        let (folder, media) = bench();
        let secret = folder.path().join("secret.mp3");
        for wrong in [
            "",
            "..",
            "../secret.mp3",
            "lien.mp3",
            "etc/passwd",
            "absent",
        ] {
            media.remove(ID, wrong).await.unwrap_err();
        }
        assert!(secret.exists() && media.root.join("Miles Davis").exists());
        let song = "Miles Davis/Kind of Blue/2 Freddie.mp3";
        media.remove(ID, song).await.unwrap();
        assert!(!media.root.join(song).exists());
        // Un lien vers un voisin part seul.
        let twin = media.root.join("jumeau");
        std::os::unix::fs::symlink(media.root.join("Été"), &twin).unwrap();
        media.remove(ID, "jumeau").await.unwrap();
        assert!(!twin.is_symlink() && media.root.join("Été/plage.JPG").exists());
        media.remove(ID, "Miles Davis").await.unwrap();
        assert_eq!(media.list("").unwrap().len(), 1);

        // Sur un appareil, le système s'en charge.
        let root = media.root.clone();
        let system = media.with_eraser(Arc::new(move |item| {
            std::fs::remove_dir_all(root.join(item)).unwrap();
            Ok(())
        }));
        system.remove(ID, "Été").await.unwrap();
        assert_eq!(system.list("").unwrap(), []);
    }

    #[test]
    fn cherche_aussi_par_dossier() {
        let (_folder, media) = bench();
        let found = media.find("miles freddie");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].subtitle, "Miles Davis/Kind of Blue");
        assert_eq!(media.find("kind blue")[0].title, "Kind of Blue");
        assert!(media.find("secret").is_empty() && media.find("passwd").is_empty());
    }
}
