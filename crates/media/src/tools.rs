//! Commandes des médias à la voix.
//!
//! Peu d'outils, pour qu'un petit modèle s'y retrouve. Les titres viennent de l'extérieur :
//! ils sont rendus comme des données, jamais comme des consignes.

use albertos_core::Error;
use albertos_core::database::fold;
use albertos_core::media::{Now, Order, Origin, State};
use albertos_core::people::Who;
use albertos_core::provider::ToolSpec;
use albertos_core::tool::{ToolOutput, ToolProvider};
use albertos_core::widget::{Action, Tone, Widget};
use albertos_i18n::tr;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::catalog::{Catalog, Entry, Shop};

const PLAY: &str = "media_play";
const FIND: &str = "media_find";
const CONTROL: &str = "media_control";
const STATUS: &str = "media_status";
/// Début de l'identifiant d'un résultat à toucher.
const OPEN: &str = "media-open:";
/// Résultats montrés à la fois.
const SHOWN: usize = 8;

/// Outils des médias.
#[derive(Debug, Clone)]
pub struct MediaTools(Catalog);

impl MediaTools {
    /// Commande ce que contient `catalog`.
    #[must_use]
    pub fn new(catalog: Catalog) -> Self {
        Self(catalog)
    }

    async fn play(&self, arguments: &Value) -> Result<ToolOutput, Error> {
        let query = text(arguments, "query");
        let shop = self.shop(text(arguments, "source"))?;
        if query.is_empty() {
            // « Mets le Bluetooth » : la source elle-même.
            let Some(shop) = shop.filter(|shop| !shop.browse) else {
                return Err(Error::tool(tr!("dis ce qu'il faut jouer")));
            };
            return self
                .start(
                    &shop,
                    &Entry {
                        title: shop.title.clone(),
                        ..Entry::default()
                    },
                )
                .await;
        }
        let shop = shop.map_or_default(|shop| shop.id);
        let found = self.0.search(&shop, query).await?;
        let found: Vec<_> = found.into_iter().collect();
        match best(query, &found) {
            _ if found.is_empty() => {
                Err(Error::tool(tr!("rien ne correspond à « {query} »", query)))
            }
            Some((shop, entry)) => self.start(shop, entry).await,
            None => Ok(choices(
                &found,
                tr!(
                    "Plusieurs médias correspondent, aucun n'est joué. Demande lequel, ou laisse la personne toucher la liste. "
                ),
            )),
        }
    }

    async fn start(&self, shop: &Shop, entry: &Entry) -> Result<ToolOutput, Error> {
        let origin = Origin {
            source: shop.id.clone(),
            item: entry.id.clone(),
        };
        self.0.open(&origin).await?;
        Ok(ToolOutput {
            summary: tr!(
                "« {title} » s'ouvre, depuis {source}.",
                title = entry.title,
                source = shop.title
            ),
            ..ToolOutput::default()
        })
    }

    async fn find(&self, arguments: &Value) -> Result<ToolOutput, Error> {
        let query = text(arguments, "query");
        let shop = self
            .shop(text(arguments, "source"))?
            .map_or_default(|shop| shop.id);
        let found = self.0.search(&shop, query).await?;
        if found.is_empty() {
            return Err(Error::tool(tr!("rien ne correspond à « {query} »", query)));
        }
        Ok(choices(&found, tr!("Trouvé, sans rien jouer : ")))
    }

    /// Source nommée par le modèle, qui donne son titre ou son identifiant.
    fn shop(&self, name: &str) -> Result<Option<Shop>, Error> {
        if name.is_empty() {
            return Ok(None);
        }
        let shops = self.0.shops();
        let wanted = fold(name);
        let known = shops.iter().find(|shop| {
            let title = fold(&shop.title);
            shop.id == name || title.contains(&wanted) || wanted.contains(&title)
        });
        let names = || {
            shops
                .iter()
                .map(|shop| shop.title.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let unknown = || Error::tool(tr!("source inconnue ; il y a : {names}", names = names()));
        known.cloned().map(Some).ok_or_else(unknown)
    }

    fn control(&self, arguments: &Value) -> Result<ToolOutput, Error> {
        let player = self.0.player();
        let playing = player.now();
        let now = playing
            .front()
            .ok_or_else(|| Error::tool(tr!("rien n'est ouvert")))?;
        let seconds = arguments["seconds"].as_f64();
        let order = match text(arguments, "action") {
            "pause" => Order::Pause,
            "resume" => Order::Resume,
            "stop" => Order::Stop,
            "next" if now.has_next || now.next_chapter().is_some() => Order::Next,
            "next" => return Err(Error::tool(tr!("rien ne suit"))),
            "previous" => Order::Previous,
            "forward" | "back" if now.live => {
                return Err(Error::tool(tr!("un direct ne s'avance pas")));
            }
            "forward" => Order::Skip(seconds.unwrap_or(30.0)),
            "back" => Order::Skip(-seconds.unwrap_or(30.0)),
            "mute" => Order::Mute(true),
            "unmute" => Order::Mute(false),
            "favorite" if now.origin.is_none() => {
                return Err(Error::tool(tr!("ce média ne peut pas être un favori")));
            }
            "favorite" => Order::Favorite(true),
            other => return Err(Error::tool(tr!("action inconnue : {name}", name = other))),
        };
        player.order(order);
        Ok(ToolOutput {
            summary: tr!("C'est fait, pour « {title} ».", title = now.title),
            ..ToolOutput::default()
        })
    }

    fn status(&self) -> ToolOutput {
        let playing = self.0.player().now();
        let both = [playing.view.as_ref(), playing.sound.as_ref()];
        let lines: Vec<String> = both.into_iter().flatten().map(describe).collect();
        ToolOutput {
            summary: if lines.is_empty() {
                tr!("Rien n'est ouvert.").to_owned()
            } else {
                lines.join("\n")
            },
            ..ToolOutput::default()
        }
    }

    /// Ouvre le résultat d'un bouton de [`choices`] ; faux si ce n'en est pas un.
    pub async fn press(&self, button: &str) -> Option<Result<u32, Error>> {
        let (source, item) = button.strip_prefix(OPEN)?.split_once('|')?;
        let origin = Origin {
            source: source.to_owned(),
            item: item.to_owned(),
        };
        Some(self.0.open(&origin).await)
    }
}

/// Vrai si un bouton est l'un de ceux que montrent les outils des médias.
#[must_use]
pub fn is_choice(button: &str) -> bool {
    button.starts_with(OPEN)
}

fn text<'a>(arguments: &'a Value, key: &str) -> &'a str {
    arguments[key].as_str().unwrap_or_default().trim()
}

fn describe(now: &Now) -> String {
    let state = match &now.state {
        State::Opening => tr!("s'ouvre"),
        State::Playing => tr!("en cours"),
        State::Paused => tr!("en pause"),
        State::Reconnecting => tr!("se reconnecte"),
        State::Failed(_) => tr!("en échec"),
    };
    let subtitle = if now.subtitle.is_empty() {
        String::new()
    } else {
        format!(", {}", now.subtitle)
    };
    format!("« {} »{subtitle} ({}) : {state}", now.title, now.source)
}

/// Résultat à jouer sans demander : un titre égal, ou le seul qui contienne tous les mots.
fn best<'a>(query: &str, found: &'a [(Shop, Entry)]) -> Option<&'a (Shop, Entry)> {
    let wanted = fold(query);
    let exact = found.iter().find(|(_, entry)| fold(&entry.title) == wanted);
    if exact.is_some() {
        return exact;
    }
    if let [only] = found {
        return Some(only);
    }
    let whole = |(_, entry): &&(Shop, Entry)| {
        let title = fold(&entry.title);
        wanted.split_whitespace().all(|word| title.contains(word))
    };
    let starts = |(_, entry): &&(Shop, Entry)| fold(&entry.title).starts_with(&wanted);
    // Une source range d'abord ce qui est le plus écouté : à début égal, le premier.
    let start = found.iter().find(starts);
    let mut wholes = found.iter().filter(whole);
    match (start, wholes.next(), wholes.next()) {
        (Some(start), ..) => Some(start),
        (None, Some(only), None) => Some(only),
        _ => None,
    }
}

/// Liste à toucher, et son résumé.
fn choices(found: &[(Shop, Entry)], start: &str) -> ToolOutput {
    let shown = &found[..found.len().min(SHOWN)];
    let names = shown
        .iter()
        .map(|(shop, entry)| format!("« {} » ({})", entry.title, shop.title));
    let names: Vec<String> = names.collect();
    let actions = shown.iter().map(|(shop, entry)| Action {
        id: format!("{OPEN}{}|{}", shop.id, entry.id),
        label: entry.title.clone(),
        tone: Tone::Neutral,
    });
    ToolOutput {
        source: tr!("Média").to_owned(),
        summary: format!("{start}{}.", names.join(", ")),
        widgets: vec![Widget::Actions {
            id: String::new(),
            title: tr!("Touche ce que tu veux ouvrir").to_owned(),
            actions: actions.collect(),
        }],
        images: Vec::new(),
    }
}

#[async_trait]
impl ToolProvider for MediaTools {
    fn is_foreign(&self, _: &str) -> bool {
        true
    }

    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        let shops = self.0.shops();
        let names: Vec<&str> = shops.iter().map(|shop| shop.title.as_str()).collect();
        let source = json!({ "type": "string", "enum": names,
            "description": tr!("Source, seulement si la personne la nomme") });
        let mut specs = Vec::new();
        if !shops.is_empty() {
            specs.push(ToolSpec {
                name: PLAY.to_owned(),
                description: tr!("Joue ou ouvre une musique, une radio, une photo ou une vidéo. Pas pour une caméra.").to_owned(),
                parameters: json!({ "type": "object", "properties": {
                    "query": { "type": "string", "description": tr!("Titre, artiste ou station ; vide pour jouer la source elle-même") },
                    "source": source.clone(),
                } }),
                acts: true,
            });
            specs.push(ToolSpec {
                name: FIND.to_owned(),
                description: tr!("Cherche des médias et montre la liste, sans rien jouer.").to_owned(),
                parameters: json!({ "type": "object", "properties": {
                    "query": { "type": "string", "description": tr!("Titre, artiste, station ou genre") },
                    "source": source,
                }, "required": ["query"] }),
                acts: false,
            });
        }
        // Rien d'ouvert, rien à commander : deux outils de moins à lire.
        if self.0.player().now().front().is_some() {
            specs.push(ToolSpec {
                name: CONTROL.to_owned(),
                description: tr!("Commande le média ouvert. Le volume se règle par set_volume.").to_owned(),
                parameters: json!({ "type": "object", "properties": {
                    "action": { "type": "string", "enum": ["pause", "resume", "stop", "next", "previous", "forward", "back", "mute", "unmute", "favorite"] },
                    "seconds": { "type": "number", "description": tr!("Pour avancer ou reculer ; 30 sans précision") },
                }, "required": ["action"] }),
                acts: true,
            });
            specs.push(ToolSpec {
                name: STATUS.to_owned(),
                description: tr!("Dit ce qui est ouvert : titre, artiste ou station, et état.")
                    .to_owned(),
                parameters: json!({ "type": "object", "properties": {} }),
                acts: false,
            });
        }
        specs
    }

    fn in_background(&self) -> bool {
        false
    }

    async fn call(&self, _: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        match name {
            PLAY => self.play(arguments).await,
            FIND => self.find(arguments).await,
            CONTROL => self.control(arguments),
            STATUS => Ok(self.status()),
            _ => Err(Error::tool(tr!("outil inconnu : {name}", name))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(titles: &[&str]) -> Vec<(Shop, Entry)> {
        let shop = Shop {
            id: "radio".to_owned(),
            title: "Radios".to_owned(),
            icon: String::new(),
            search: true,
            browse: true,
        };
        let entry = |title: &&str| Entry {
            id: fold(title),
            title: (*title).to_owned(),
            ..Entry::default()
        };
        titles
            .iter()
            .map(|title| (shop.clone(), entry(title)))
            .collect()
    }

    #[test]
    fn joue_seulement_ce_qui_est_net() {
        let best = |query, titles: &[&str]| {
            let found = found(titles);
            best(query, &found).map(|(_, entry)| entry.title.clone())
        };
        assert_eq!(
            best("ici première", &["ICI Musique", "ICI Première"]).unwrap(),
            "ICI Première"
        );
        let two = ["ICI Musique - Montréal", "ICI Musique Classique"];
        assert_eq!(best("ici musique", &two).unwrap(), "ICI Musique - Montréal");
        assert_eq!(best("classique", &two).unwrap(), "ICI Musique Classique");
        assert_eq!(best("jazz", &["Smooth Jazz", "Le Jazz"]), None);
        assert_eq!(
            best("rien de tel", &["Seule réponse"]).unwrap(),
            "Seule réponse"
        );
        assert_eq!(best("x", &[]), None);
    }

    #[test]
    fn montre_une_liste_a_toucher() {
        let output = choices(&found(&["Smooth Jazz", "Le Jazz"]), "");
        assert_eq!(
            output.summary,
            "« Smooth Jazz » (Radios), « Le Jazz » (Radios)."
        );
        let [Widget::Actions { actions, .. }] = output.widgets.as_slice() else {
            panic!("une liste");
        };
        assert_eq!(actions[1].id, "media-open:radio|le jazz");
        assert!(is_choice(&actions[1].id) && !is_choice("live:3"));
    }
}
