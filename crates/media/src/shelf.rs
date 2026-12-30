//! Favoris et derniers écoutés, gardés dans la base de l'appareil.
//!
//! La musique ne s'arrête pas pour une base en panne : un échec va dans le journal, et la
//! liste est vide.

use albertos_core::Error;
use albertos_core::database::Database;
use albertos_core::media::{Hearing, Kept, Origin};
use albertos_i18n::tr;

/// Favoris et derniers écoutés. Les clones désignent la même base.
#[derive(Debug, Clone)]
pub struct Shelf {
    database: Database,
}

fn or_empty<T: Default>(read: Result<T, Error>) -> T {
    read.unwrap_or_else(|error| {
        tracing::warn!(%error, "{}", tr!("favoris illisibles"));
        T::default()
    })
}

fn told<T>(written: Result<T, Error>) -> Option<T> {
    let failed = |error| tracing::warn!(%error, "{}", tr!("favoris non enregistrés"));
    written.map_err(failed).ok()
}

impl Shelf {
    /// Garde les médias dans `database`.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self { database }
    }

    /// Favoris, du plus ancien au plus récent.
    #[must_use]
    pub fn favorites(&self) -> Vec<Kept> {
        or_empty(self.database.favorites())
    }

    /// Derniers écoutés, le plus récent d'abord.
    #[must_use]
    pub fn recent(&self) -> Vec<Kept> {
        or_empty(self.database.opened())
    }

    /// Vrai si `origin` est un favori.
    #[must_use]
    pub fn is_favorite(&self, origin: &Origin) -> bool {
        or_empty(self.database.is_favorite(origin))
    }

    /// Ajoute ou retire un favori, et dit si c'est enregistré.
    #[must_use]
    pub fn set_favorite(&self, kept: &Kept, favorite: bool) -> bool {
        told(self.database.set_favorite(kept, favorite)).unwrap_or(false)
    }

    /// Note ce qui vient de s'ouvrir.
    pub fn note(&self, kept: &Kept) {
        told(self.database.note_opened(kept));
    }

    /// Moment où l'on s'est arrêté dans `origin`, en secondes.
    #[must_use]
    pub fn position(&self, origin: &Origin) -> Option<f64> {
        or_empty(self.database.position(origin))
    }

    /// Retient ce moment ; rien l'oublie.
    pub fn set_position(&self, origin: &Origin, position: Option<f64>) {
        told(self.database.set_position(origin, position));
    }

    /// Jusqu'où l'on a écouté `origin`.
    #[must_use]
    pub fn hearing(&self, origin: &Origin) -> Hearing {
        or_empty(self.database.hearing(origin))
    }

    /// Retient qu'il a été écouté jusqu'au bout ; il repartira du début.
    pub fn set_heard(&self, origin: &Origin) {
        told(self.database.set_heard(origin));
    }

    /// Efface les derniers écoutés, sauf les favoris.
    pub fn forget_recent(&self) {
        told(self.database.forget_opened());
    }

    /// Oublie `origin`, supprimé de l'appareil, et ce qu'il contenait.
    pub fn forget_item(&self, origin: &Origin) {
        told(self.database.forget_item(origin));
    }

    /// Oublie tout ce qui vient de `source`, supprimée de l'appareil.
    pub fn forget(&self, source: &str) {
        told(self.database.forget_media(source));
    }
}

#[cfg(test)]
mod tests {
    use albertos_core::media::Kind;

    use super::*;

    fn kept(source: &str, item: &str) -> Kept {
        Kept {
            title: item.to_owned(),
            origin: Origin {
                source: source.to_owned(),
                item: item.to_owned(),
            },
            subtitle: String::new(),
            cover: String::new(),
            kind: Kind::Sound,
        }
    }

    #[test]
    fn distingue_commence_et_ecoute() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
        let episode = kept("balados", "7");
        let state = || shelf.hearing(&episode.origin);
        assert_eq!(state(), Hearing::New);
        shelf.note(&episode);
        assert_eq!(state(), Hearing::New);
        shelf.set_position(&episode.origin, Some(61.5));
        assert_eq!(state(), Hearing::Started);
        shelf.set_heard(&episode.origin);
        assert_eq!(
            (state(), shelf.position(&episode.origin)),
            (Hearing::Done, None)
        );
        // Repris, il est de nouveau en cours.
        shelf.set_position(&episode.origin, Some(5.0));
        assert_eq!(state(), Hearing::Started);
        shelf.forget_recent();
        assert_eq!(state(), Hearing::New);
    }

    #[test]
    fn garde_les_favoris_et_les_derniers() {
        let folder = tempfile::tempdir().unwrap();
        let open = || Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
        let shelf = open();
        let radio = |item: &str| kept("radio", item);
        for (item, favorite) in [("a", true), ("a", true), ("b", true), ("a", false)] {
            assert!(shelf.set_favorite(&radio(item), favorite));
        }
        for item in 0..30 {
            shelf.note(&radio(&item.to_string()));
        }
        shelf.note(&radio("25"));
        // Écouté, un favori reste à sa place et le demeure une fois sorti des derniers.
        shelf.note(&radio("b"));
        shelf.set_position(&radio("25").origin, Some(61.5));
        // Sorti de la liste montrée, un média garde quand même le moment atteint.
        shelf.set_position(&radio("0").origin, Some(5.0));
        drop(shelf);
        let shelf = open();
        assert_eq!(shelf.favorites(), [radio("b")]);
        assert!(shelf.is_favorite(&radio("b").origin) && !shelf.is_favorite(&radio("a").origin));
        let recent = shelf.recent();
        let first = recent.iter().take(3).map(|kept| kept.title.as_str());
        assert_eq!(first.collect::<Vec<_>>(), ["b", "25", "29"]);
        assert_eq!(recent.len(), 20);
        shelf.note(&radio("25"));
        assert_eq!(shelf.position(&radio("25").origin), Some(61.5));
        assert_eq!(shelf.position(&radio("0").origin), Some(5.0));
        shelf.set_position(&radio("25").origin, None);
        assert_eq!(shelf.position(&radio("25").origin), None);
    }

    #[test]
    fn efface_les_derniers_ou_un_dossier() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
        let files = ["a/1", "a/2", "ab", "b"].map(|item| kept("files", item));
        for file in &files {
            assert!(shelf.set_favorite(file, true));
        }
        let other = kept("radio", "a");
        shelf.note(&other);
        shelf.note(&files[3]);
        shelf.set_position(&files[3].origin, Some(9.0));
        shelf.forget_item(&kept("files", "a").origin);
        assert_eq!(shelf.favorites(), [files[2].clone(), files[3].clone()]);
        assert_eq!(shelf.recent(), [files[3].clone(), other.clone()]);
        shelf.forget_recent();
        assert_eq!(shelf.recent(), []);
        assert_eq!(shelf.favorites().len(), 2);
        assert_eq!(shelf.position(&files[3].origin), Some(9.0));
        assert_eq!(shelf.position(&other.origin), None);
    }

    #[test]
    fn un_module_supprime_emporte_ses_favoris() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
        for one in [kept("radio", "a"), kept("files", "a")] {
            assert!(shelf.set_favorite(&one, true));
            shelf.note(&one);
        }
        shelf.forget("radio");
        assert_eq!(shelf.favorites(), [kept("files", "a")]);
        assert_eq!(shelf.recent(), [kept("files", "a")]);
    }
}
