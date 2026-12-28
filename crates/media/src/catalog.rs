//! Sources de médias : le dossier de l'appareil, les modules, et ce que l'on y trouve.

use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::media::{Kept, Kind, Now, Order, Origin};
use albertos_i18n::tr;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::player::{Item, Player};
use crate::shelf::Shelf;

/// Attente d'une source quand on cherche dans toutes : une lente ne retarde pas les autres.
const PATIENCE: Duration = Duration::from_secs(6);

/// Une source, telle que la page la montre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shop {
    /// Identifiant.
    pub id: String,
    /// Nom affiché.
    pub title: String,
    /// Icône, par son nom.
    pub icon: String,
    /// Vrai si l'on peut y chercher un texte.
    pub search: bool,
    /// Vrai si l'on peut la parcourir ; sinon, la toucher la joue.
    pub browse: bool,
}

/// Un média ou un dossier d'une source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Identifiant dans sa source.
    pub id: String,
    /// Titre.
    pub title: String,
    /// Artiste, pays, ou ce qui aide à le reconnaître.
    pub subtitle: String,
    /// Adresse d'une image.
    pub cover: String,
    /// Vrai pour un dossier.
    pub folder: bool,
}

/// Une page de résultats.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listing {
    /// Médias et dossiers.
    pub items: Vec<Entry>,
    /// Vrai s'il en reste.
    pub more: bool,
}

/// Ce qu'il faut jouer, et par où commencer.
#[derive(Debug, Clone, PartialEq)]
pub struct Queue {
    /// File entière.
    pub items: Vec<Item>,
    /// Rang de celui qui a été demandé.
    pub start: usize,
}

/// Fournit une ou plusieurs sources.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Sources disponibles maintenant.
    fn shops(&self) -> Vec<Shop>;

    /// Contenu d'un dossier de `shop` ; vide, son accueil.
    ///
    /// # Errors
    ///
    /// Échoue si la source ne répond pas.
    async fn browse(&self, shop: &str, folder: &str, page: u32) -> Result<Listing, Error>;

    /// Cherche `text` dans `shop`.
    ///
    /// # Errors
    ///
    /// Échoue si la source ne répond pas.
    async fn search(&self, shop: &str, text: &str, page: u32) -> Result<Listing, Error>;

    /// Dit comment jouer `item`.
    ///
    /// # Errors
    ///
    /// Échoue s'il n'existe plus, ou si la source ne répond pas.
    async fn resolve(&self, shop: &str, item: &str) -> Result<Queue, Error>;

    /// Vrai si ce qui est dans `shop` se supprime d'ici.
    fn removes(&self, _shop: &str) -> bool {
        false
    }

    /// Supprime `item` pour de bon, avec son contenu si c'est un dossier.
    ///
    /// # Errors
    ///
    /// Échoue si la source ne le permet pas.
    async fn remove(&self, _shop: &str, _item: &str) -> Result<(), Error> {
        Err(Error::tool(tr!("cette source ne se modifie pas d’ici")))
    }
}

/// Toutes les sources de l'appareil. Les clones désignent les mêmes.
#[derive(Clone)]
pub struct Catalog {
    providers: Arc<RwLock<Vec<Arc<dyn Provider>>>>,
    player: Player,
    shelf: Shelf,
}

impl fmt::Debug for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalog").finish_non_exhaustive()
    }
}

impl Catalog {
    /// Commence sans source ; ce qu'on y choisit s'ouvre dans `player`.
    #[must_use]
    pub fn new(player: Player, shelf: Shelf) -> Self {
        Self {
            providers: Arc::default(),
            player,
            shelf,
        }
    }

    /// Ajoute des sources.
    pub fn add(&self, provider: Arc<dyn Provider>) {
        let mut providers = self
            .providers
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        providers.push(provider);
    }

    fn all(&self) -> Vec<(Arc<dyn Provider>, Shop)> {
        let providers = self
            .providers
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let shops = providers.iter().flat_map(|provider| {
            let shops = provider.shops().into_iter();
            shops
                .map(|shop| (Arc::clone(provider), shop))
                .collect::<Vec<_>>()
        });
        shops.collect()
    }

    fn find_shop(&self, id: &str) -> Result<(Arc<dyn Provider>, Shop), Error> {
        let known = self.all().into_iter().find(|(_, shop)| shop.id == id);
        known.ok_or_else(|| Error::tool(tr!("cette source n’est plus là")))
    }

    /// Lecteur où s'ouvre ce que l'on choisit.
    #[must_use]
    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Favoris et derniers écoutés.
    #[must_use]
    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    /// Sources disponibles maintenant.
    #[must_use]
    pub fn shops(&self) -> Vec<Shop> {
        self.all().into_iter().map(|(_, shop)| shop).collect()
    }

    /// Contenu d'un dossier.
    ///
    /// # Errors
    ///
    /// Échoue si la source n'est plus là ou ne répond pas.
    pub async fn browse(&self, shop: &str, folder: &str, page: u32) -> Result<Listing, Error> {
        let (provider, _) = self.find_shop(shop)?;
        provider.browse(shop, folder, page).await
    }

    /// Cherche dans une source, ou dans toutes si `shop` est vide. Rend aussi la source de
    /// chaque résultat.
    ///
    /// # Errors
    ///
    /// Échoue si aucune source n'a pu répondre.
    pub async fn search(&self, shop: &str, text: &str) -> Result<Vec<(Shop, Entry)>, Error> {
        let shops = self.all().into_iter();
        let shops: Vec<_> = shops
            .filter(|(_, known)| known.search && (shop.is_empty() || known.id == shop))
            .collect();
        if shops.is_empty() {
            return Err(Error::tool(tr!("aucune source où chercher")));
        }
        let mut asked = JoinSet::new();
        for (rank, (provider, shop)) in shops.into_iter().enumerate() {
            let text = text.to_owned();
            asked.spawn(async move {
                let answer = timeout(PATIENCE, provider.search(&shop.id, &text, 0)).await;
                let late = || Error::tool(tr!("cette source ne répond pas"));
                (rank, shop, answer.unwrap_or_else(|_elapsed| Err(late())))
            });
        }
        let (mut found, mut failure) = (Vec::new(), None);
        while let Some(answer) = asked.join_next().await {
            match answer {
                Ok((rank, shop, Ok(listing))) => found.push((rank, shop, listing.items)),
                Ok((_, shop, Err(error))) => {
                    tracing::warn!(shop = shop.id, %error, "{}", tr!("recherche de médias en échec"));
                    failure = Some(error);
                }
                Err(_) => {}
            }
        }
        if let (true, Some(failure)) = (found.is_empty(), failure) {
            return Err(failure);
        }
        // L'ordre des sources, pas celui de leur rapidité.
        found.sort_by_key(|(rank, ..)| *rank);
        let entries = found
            .into_iter()
            .flat_map(|(_, shop, items)| items.into_iter().map(move |entry| (shop.clone(), entry)));
        Ok(entries.collect())
    }

    /// Ouvre un média dans le lecteur.
    ///
    /// # Errors
    ///
    /// Échoue si sa source n'est plus là ou ne le trouve plus.
    pub async fn open(&self, origin: &Origin) -> Result<u32, Error> {
        let (provider, shop) = self.find_shop(&origin.source)?;
        let queue = provider.resolve(&shop.id, &origin.item).await?;
        self.player
            .open(&shop.id, &shop.title, queue.items, queue.start)
    }

    /// Vrai si ce que montre cette source se supprime d'ici.
    #[must_use]
    pub fn removes(&self, shop: &str) -> bool {
        let known = self.find_shop(shop);
        known.is_ok_and(|(provider, _)| provider.removes(shop))
    }

    /// Supprime un média ou un dossier pour de bon : il s'arrête s'il joue, et n'est plus
    /// ni favori ni récent.
    ///
    /// # Errors
    ///
    /// Échoue si sa source ne le permet pas ou n'y arrive pas.
    pub async fn remove(&self, origin: &Origin) -> Result<(), Error> {
        let (provider, shop) = self.find_shop(&origin.source)?;
        let within = |now: &Now| {
            now.origin.as_ref().is_some_and(|playing| {
                let rest = playing.item.strip_prefix(&origin.item);
                playing.source == origin.source
                    && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        };
        let playing = self.player.now();
        if playing.view.as_ref().is_some_and(within) {
            self.player.order(Order::Stop);
        }
        if playing.sound.as_ref().is_some_and(within) {
            self.player.order_sound(Order::Stop);
        }
        provider.remove(&shop.id, &origin.item).await?;
        self.shelf.forget_item(origin);
        Ok(())
    }

    /// Rouvre un favori ou un média récent.
    ///
    /// # Errors
    ///
    /// Échoue comme [`Catalog::open`].
    pub async fn reopen(&self, kept: &Kept) -> Result<u32, Error> {
        self.open(&kept.origin).await
    }

    /// Vrai si la source de `origin` est là : un favori d'un module retiré reste, grisé.
    #[must_use]
    pub fn knows(&self, origin: &Origin) -> bool {
        self.all().iter().any(|(_, shop)| shop.id == origin.source)
    }
}

/// Sorte d'un fichier, d'après la fin de son nom.
#[must_use]
pub fn kind_of(name: &str) -> Option<Kind> {
    let (_, end) = name.rsplit_once('.')?;
    match end.to_ascii_lowercase().as_str() {
        "mp3" | "m4a" | "aac" | "flac" | "ogg" | "oga" | "opus" | "wav" | "wma" => {
            Some(Kind::Sound)
        }
        "jpg" | "jpeg" | "png" | "webp" => Some(Kind::Photo),
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "ts" => Some(Kind::Film),
        _ => None,
    }
}
