//! Modules qui proposent des médias, vus comme des sources par la page Média.

use albertos_core::Error;
use albertos_core::media::{Chapter, Genre, Origin};
use albertos_i18n::tr;
use albertos_media::catalog::{Entry, Listing, Provider, Queue, Shop};
use albertos_media::player::Item;
use albertos_media::source::Source;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;

use crate::instance::open_source;
use crate::modules::{Modules, State};

/// Médias d'une file, au plus.
const MOST: usize = 500;

/// Réponse à `@media/resolve`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Resolved {
    #[serde(flatten)]
    one: Track,
    queue: Vec<Track>,
    /// Rang de celui qui était demandé.
    start: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Track {
    id: String,
    url: String,
    headers: Vec<(String, String)>,
    title: String,
    subtitle: String,
    cover: String,
    live: bool,
    genre: Option<Genre>,
    chapters: Vec<Chapter>,
    /// Vrai si l'hôte y a mis un secret ; ce que dit le module est remplacé.
    sealed: bool,
}

fn wrong(error: serde_json::Error) -> Error {
    Error::tool(tr!("réponse du module illisible")).with_source(error)
}

#[async_trait]
impl Provider for Modules {
    fn shops(&self) -> Vec<Shop> {
        let running = self
            .status()
            .into_iter()
            .filter(|status| status.state == State::Running && self.is_open(&status.id));
        let shops = running.filter_map(|status| {
            let offer = status.manifest?.media.source?;
            Some(Shop {
                id: status.id,
                title: offer.title,
                icon: offer.icon,
                search: offer.search,
                browse: offer.browse,
            })
        });
        shops.collect()
    }

    async fn browse(&self, shop: &str, folder: &str, page: u32) -> Result<Listing, Error> {
        let question = json!({ "folder": folder, "page": page });
        listing(self.ask_source(shop, "browse", &question).await?)
    }

    async fn search(&self, shop: &str, text: &str, page: u32) -> Result<Listing, Error> {
        let question = json!({ "text": text, "page": page });
        listing(self.ask_source(shop, "search", &question).await?)
    }

    async fn resolve(&self, shop: &str, item: &str) -> Result<Queue, Error> {
        let answer = self
            .ask_source(shop, "resolve", &json!({ "item": item }))
            .await?;
        let Resolved {
            mut one,
            queue,
            start,
        } = serde_json::from_value(answer).map_err(wrong)?;
        let reach = self.reach(shop);
        let tracks = if queue.is_empty() {
            item.clone_into(&mut one.id);
            vec![one]
        } else {
            queue
        };
        let start = start.min(tracks.len().saturating_sub(1));
        let items = tracks.into_iter().take(MOST).map(|track| {
            // Une couverture refusée ne doit pas empêcher le son.
            let cover = Some(&track.cover).filter(|url| !url.is_empty());
            let cover = cover.and_then(|url| Source::address(url, Vec::new(), reach.clone()).ok());
            Ok(Item {
                source: open_source(&track.url, track.headers, reach.clone(), track.sealed)?,
                title: track.title,
                subtitle: track.subtitle,
                fallback: String::new(),
                cover,
                cover_url: track.cover,
                live: track.live || track.genre == Some(Genre::Radio),
                genre: track.genre,
                chapters: track.chapters,
                remote: None,
                origin: Some(track.id)
                    .filter(|id| !id.is_empty())
                    .map(|item| Origin {
                        source: shop.to_owned(),
                        item,
                    }),
            })
        });
        Ok(Queue {
            items: items.collect::<Result<_, Error>>()?,
            start,
        })
    }
}

fn listing(answer: serde_json::Value) -> Result<Listing, Error> {
    let mut listing: Listing = serde_json::from_value(answer).map_err(wrong)?;
    listing
        .items
        .retain(|entry: &Entry| !entry.id.is_empty() && !entry.title.is_empty());
    Ok(listing)
}
