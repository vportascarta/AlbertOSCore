//! Favoris et derniers écoutés, gardés dans un fichier.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_core::config::write_private;
use albertos_core::media::{Kind, Origin};
use albertos_i18n::tr;
use serde::{Deserialize, Serialize};

/// Derniers médias gardés.
const RECENT: usize = 20;
/// Favoris au plus.
const FAVORITES: usize = 200;

/// Média que l'on peut rouvrir. L'adresse n'y est pas : elle peut expirer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Où le retrouver.
    pub origin: Origin,
    /// Titre.
    pub title: String,
    /// Artiste, station ou lieu.
    #[serde(default)]
    pub subtitle: String,
    /// Adresse de la couverture, vide s'il n'y en a pas.
    #[serde(default)]
    pub cover: String,
    /// Sorte.
    pub kind: Kind,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Content {
    favorites: Vec<Kept>,
    recent: Vec<Kept>,
}

/// Favoris et derniers écoutés. Les clones désignent le même fichier.
#[derive(Debug, Clone)]
pub struct Shelf {
    content: Arc<Mutex<Content>>,
    file: PathBuf,
}

impl Shelf {
    /// Lit `file` ; absent ou illisible, tout est vide.
    #[must_use]
    pub fn open(file: PathBuf) -> Self {
        let read = std::fs::read_to_string(&file).ok();
        let content = read.and_then(|text| serde_json::from_str(&text).ok());
        Self {
            content: Arc::new(Mutex::new(content.unwrap_or_default())),
            file,
        }
    }

    fn edit(&self, change: impl FnOnce(&mut Content)) {
        let mut content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut content);
        let written = serde_json::to_vec_pretty(&*content)
            .map_err(std::io::Error::other)
            .and_then(|text| write_private(&self.file, &text));
        if let Err(error) = written {
            tracing::warn!(%error, "{}", tr!("favoris non enregistrés"));
        }
    }

    /// Favoris, du plus ancien au plus récent.
    #[must_use]
    pub fn favorites(&self) -> Vec<Kept> {
        let content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        content.favorites.clone()
    }

    /// Derniers écoutés, le plus récent d'abord.
    #[must_use]
    pub fn recent(&self) -> Vec<Kept> {
        let content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        content.recent.clone()
    }

    /// Vrai si `origin` est un favori.
    #[must_use]
    pub fn is_favorite(&self, origin: &Origin) -> bool {
        let content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        content.favorites.iter().any(|kept| kept.origin == *origin)
    }

    /// Ajoute ou retire un favori.
    pub fn set_favorite(&self, kept: Kept, favorite: bool) {
        self.edit(|content| {
            content
                .favorites
                .retain(|known| known.origin != kept.origin);
            if favorite && content.favorites.len() < FAVORITES {
                content.favorites.push(kept);
            }
        });
    }

    /// Note ce qui vient de s'ouvrir.
    pub fn note(&self, kept: Kept) {
        self.edit(|content| {
            content.recent.retain(|known| known.origin != kept.origin);
            content.recent.insert(0, kept);
            content.recent.truncate(RECENT);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(item: &str) -> Kept {
        let (source, item) = ("radio".to_owned(), item.to_owned());
        Kept {
            title: item.clone(),
            origin: Origin { source, item },
            subtitle: String::new(),
            cover: String::new(),
            kind: Kind::Sound,
        }
    }

    #[test]
    fn garde_les_favoris_et_les_derniers() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("favoris.json");
        let shelf = Shelf::open(file.clone());
        shelf.set_favorite(kept("a"), true);
        shelf.set_favorite(kept("a"), true);
        shelf.set_favorite(kept("b"), true);
        shelf.set_favorite(kept("a"), false);
        for item in 0..30 {
            shelf.note(kept(&item.to_string()));
        }
        shelf.note(kept("25"));
        let shelf = Shelf::open(file);
        assert_eq!(shelf.favorites(), [kept("b")]);
        assert!(shelf.is_favorite(&kept("b").origin) && !shelf.is_favorite(&kept("a").origin));
        let recent = shelf.recent();
        assert_eq!((recent.len(), recent[0].title.as_str()), (RECENT, "25"));
        assert_eq!(recent[1].title, "29");
    }
}
