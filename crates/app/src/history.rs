//! Conversations gardées sur l'appareil, pour les relire.
//!
//! Elles vont dans la base de l'appareil. Les photos ne sont pas gardées, ni les
//! boutons : une vieille conversation ne commande plus rien.

use albertos_core::database::{Database, Talk};
use albertos_core::widget::Widget;
use albertos_core::{Error, clock};
use albertos_i18n::tr;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::dates::day;

/// Élément d'une conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Item {
    /// Demande de la personne.
    Request {
        /// Ce qui a été compris.
        text: String,
        /// Numéro de sa trace, pour l'effacer avec elle ; absent des plus anciennes.
        #[serde(default)]
        trace: Option<u64>,
    },
    /// Réponse de l'assistant.
    Reply {
        /// Texte complet.
        text: String,
    },
    /// Widgets d'un outil.
    Cards {
        /// Nom du module.
        source: String,
        /// Blocs affichés.
        widgets: Vec<Widget>,
    },
    /// Message d'erreur.
    Notice {
        /// Ce qui a échoué.
        text: String,
    },
}

/// Conversations gardées ; les clones désignent les mêmes.
#[derive(Debug, Clone)]
pub struct History {
    database: Database,
}

/// Moment d'une conversation, à l'heure de la maison.
#[must_use]
pub fn local(time: u64) -> ZonedDateTime {
    let zone = clock::now().time_zone().clone();
    let time = i64::try_from(time)
        .ok()
        .and_then(|time| Timestamp::from_millisecond(time).ok());
    time.unwrap_or_default().to_zoned_datetime(zone)
}

impl History {
    /// Utilise `database`.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self { database }
    }

    /// Garde une conversation d'`owner`, vide pour la maison ; sans aucune demande, elle est ignorée.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn save(&self, owner: &str, items: Vec<Item>) -> Result<(), Error> {
        let items: Vec<Item> = items.into_iter().filter_map(lighten).collect();
        let mut requests = items.iter().filter_map(|item| match item {
            Item::Request { text, .. } => Some(text),
            _ => None,
        });
        let Some(title) = requests.next().cloned() else {
            return Ok(());
        };
        let content = serde_json::to_string(&items).map_err(|error| {
            Error::config(tr!("Conversation non enregistrée")).with_source(error)
        })?;
        let time = u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0);
        let talk = Talk {
            id: 0,
            time,
            requests: u32::try_from(requests.count())
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            title,
        };
        // La date aussi : « 23 décembre » ou « lundi » retrouvent une conversation.
        let date = local(time);
        let mut words = format!("{} {}", day(&date), date.year());
        for text in items.iter().flat_map(texts) {
            words.push('\n');
            words.push_str(text);
        }
        self.database.add_talk(owner, &talk, &words, &content)
    }

    /// Conversations d'`owner` qui contiennent tous les mots de `text`, la plus récente d'abord.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn list(&self, owner: &str, text: &str) -> Result<Vec<Talk>, Error> {
        self.database.talks(owner, text)
    }

    /// Moment et contenu d'une conversation, si elle n'est pas effacée.
    ///
    /// # Errors
    ///
    /// Échoue si la base est illisible.
    pub fn read(&self, owner: &str, id: u64) -> Result<Option<(u64, Vec<Item>)>, Error> {
        let Some((time, content)) = self.database.talk(owner, id)? else {
            return Ok(None);
        };
        let items = serde_json::from_str(&content)
            .map_err(|error| Error::config(tr!("Conversation illisible")).with_source(error))?;
        Ok(Some((time, items)))
    }

    /// Efface une conversation.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn forget(&self, owner: &str, id: u64) -> Result<(), Error> {
        self.database.forget_talk(owner, id)
    }

    /// Efface toutes les conversations d'`owner`.
    ///
    /// # Errors
    ///
    /// Échoue si la base n'accepte plus d'écriture.
    pub fn clear(&self, owner: &str) -> Result<(), Error> {
        self.database.forget_talks(owner)
    }
}

/// Textes d'un élément où l'on peut chercher.
fn texts(item: &Item) -> Vec<&str> {
    match item {
        Item::Request { text, .. } | Item::Reply { text } | Item::Notice { text } => vec![text],
        Item::Cards { source, widgets } => {
            let mut found = vec![source.as_str()];
            for widget in widgets {
                found.push(widget.name());
                if let Widget::Text { body, .. } = widget {
                    found.push(body);
                }
            }
            found
        }
    }
}

/// Retire ce qui ne doit pas rester : photos et boutons.
fn lighten(item: Item) -> Option<Item> {
    let Item::Cards { source, widgets } = item else {
        return Some(item);
    };
    let widgets: Vec<Widget> = widgets
        .into_iter()
        .filter_map(|widget| match widget {
            Widget::Actions { .. } | Widget::Controls { .. } => None,
            Widget::Image { id, title, alt, .. } => Some(Widget::Text {
                id,
                title,
                body: alt,
            }),
            other => Some(other),
        })
        .collect();
    (!widgets.is_empty()).then_some(Item::Cards { source, widgets })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str) -> Item {
        Item::Request {
            text: text.to_owned(),
            trace: None,
        }
    }

    #[test]
    fn garde_relit_cherche_et_efface() {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("history.db")).unwrap();
        let history = History::new(database);
        history.save("", vec![]).unwrap();
        assert_eq!(history.list("", "").unwrap(), []);
        let json = r#"[{"type":"image","title":"Porte","alt":"Un colis","data":"AAAA"},
            {"type":"actions","actions":[{"id":"a","label":"Ouvrir"}]}]"#;
        let cards = Item::Cards {
            source: "Maison".to_owned(),
            widgets: albertos_core::widget::parse(json).unwrap(),
        };
        history
            .save("", vec![request("Qui est là ?"), cards, request("Merci")])
            .unwrap();
        history.save("", vec![request("Bonjour")]).unwrap();

        let list = history.list("", "").unwrap();
        let titles: Vec<&str> = list.iter().map(|talk| talk.title.as_str()).collect();
        assert_eq!(titles, ["Bonjour", "Qui est là ?"]);
        assert_eq!(list[1].requests, 2);
        assert_eq!(history.list("", "colis PORTE").unwrap(), list[1..]);
        let today = day(&clock::now());
        assert_eq!(history.list("", &today).unwrap().len(), 2);
        assert_eq!(history.list("", "girafe").unwrap(), []);

        let (_, items) = history.read("", list[1].id).unwrap().unwrap();
        assert!(
            matches!(&items[1], Item::Cards { widgets, .. }
                if matches!(widgets.as_slice(), [Widget::Text { body, .. }] if body == "Un colis")),
            "{items:?}"
        );
        // Un numéro deviné n'ouvre ni n'efface rien chez un autre.
        history.save("p1", vec![request("À moi")]).unwrap();
        let mine = history.list("p1", "").unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(history.list("", "moi").unwrap(), []);
        assert!(history.read("", mine[0].id).unwrap().is_none());
        assert!(history.read("p1", list[0].id).unwrap().is_none());
        history.forget("", mine[0].id).unwrap();
        history.forget("", list[1].id).unwrap();
        assert!(history.read("", list[1].id).unwrap().is_none());
        history.clear("").unwrap();
        assert_eq!(history.list("", "").unwrap(), []);
        assert_eq!(history.list("p1", "").unwrap(), mine);
    }
}
