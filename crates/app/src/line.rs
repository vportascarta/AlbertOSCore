//! Entrée ligne : une platine ou un téléviseur branché à l'appareil, comme source de la page
//! Média.

use albertos_core::media::Origin;
use albertos_core::{Error, media::Genre};
use albertos_i18n::tr;
use albertos_media::capture::Input;
use albertos_media::catalog::{Listing, Provider, Queue, Shop};
use albertos_media::player::Item;
use albertos_media::source::Source;
use async_trait::async_trait;

use crate::audio::Alsa;

/// Identifiant de la source.
pub const ID: &str = "line";

/// La prise choisie dans les réglages, si elle l'est.
#[derive(Debug)]
pub struct LineIn(pub Alsa);

#[async_trait]
impl Provider for LineIn {
    fn shops(&self) -> Vec<Shop> {
        let config = self.0.config();
        if config.line_input.is_empty() {
            return Vec::new();
        }
        let title = if config.line_name.trim().is_empty() {
            tr!("Entrée ligne").to_owned()
        } else {
            config.line_name.trim().to_owned()
        };
        vec![Shop {
            id: ID.to_owned(),
            title,
            icon: "cable".to_owned(),
            search: false,
            browse: false,
        }]
    }

    async fn browse(&self, _: &str, _: &str, _: u32) -> Result<Listing, Error> {
        Ok(Listing::default())
    }

    async fn search(&self, _: &str, _: &str, _: u32) -> Result<Listing, Error> {
        Ok(Listing::default())
    }

    async fn resolve(&self, _: &str, _: &str) -> Result<Queue, Error> {
        let title = self.shops().pop().map(|shop| shop.title);
        let title = title.ok_or_else(|| {
            Error::tool(tr!("aucune entrée ligne n’est choisie dans les réglages"))
        })?;
        let config = self.0.config();
        Ok(Queue {
            items: vec![Item {
                source: Source::Input(Input {
                    device: config.line_input,
                    volume: config.line_volume,
                }),
                title,
                subtitle: String::new(),
                fallback: String::new(),
                cover: None,
                cover_url: String::new(),
                live: true,
                genre: Some(Genre::Radio),
                chapters: Vec::new(),
                remote: None,
                origin: Some(Origin {
                    source: ID.to_owned(),
                    item: String::new(),
                }),
            }],
            start: 0,
        })
    }
}
