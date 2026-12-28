//! Outil qui montre une page de widgets.

use std::fmt;
use std::sync::{Arc, OnceLock};

use albertos_i18n::tr;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::Error;
use crate::people::Who;
use crate::provider::ToolSpec;
use crate::tool::{ToolOutput, ToolProvider};

type List = Box<dyn Fn() -> Vec<String> + Send + Sync>;
type Show = Box<dyn Fn(usize) + Send + Sync>;

/// Outil `show_page`, proposé quand il y a plusieurs pages.
///
/// Les clones montrent les pages du même écran.
#[derive(Clone, Default)]
pub struct Pages {
    screen: Arc<OnceLock<(List, Show)>>,
}

impl fmt::Debug for Pages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pages")
            .field("connected", &self.screen.get().is_some())
            .finish()
    }
}

const SHOW: &str = "show_page";

impl Pages {
    /// Donne les noms des pages, dans l'ordre, et le moyen d'en montrer une par son rang.
    /// Seul le premier compte.
    pub fn connect(
        &self,
        list: impl Fn() -> Vec<String> + Send + Sync + 'static,
        show: impl Fn(usize) + Send + Sync + 'static,
    ) {
        // Déjà relié : le premier reste, comme promis.
        drop(self.screen.set((Box::new(list), Box::new(show))));
    }

    /// Noms offerts au modèle : une page sans nom, ou un nom déjà pris, garde son numéro.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let list = self.screen.get().map(|(list, _)| list());
        for (rank, name) in list.unwrap_or_default().into_iter().enumerate() {
            let name = name.trim();
            let taken = names.iter().any(|known| known == name);
            names.push(if name.is_empty() || taken {
                tr!("Page {number}", number = rank + 1)
            } else {
                name.to_owned()
            });
        }
        names
    }
}

#[async_trait]
impl ToolProvider for Pages {
    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        let names = self.names();
        if names.len() < 2 {
            return Vec::new();
        }
        vec![ToolSpec {
            name: SHOW.to_owned(),
            description: tr!("Montre une page de widgets à l'écran, si la personne la demande.")
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": { "page": { "type": "string", "enum": names } },
                "required": ["page"]
            }),
            acts: false,
        }]
    }

    /// Personne ne regarde l'écran.
    fn in_background(&self) -> bool {
        false
    }

    async fn call(&self, _: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        if name != SHOW {
            return Err(Error::tool(tr!("outil inconnu : {name}", name)));
        }
        let wanted = arguments["page"].as_str().unwrap_or_default().trim();
        let names = self.names();
        let same = |known: &String| known.to_lowercase() == wanted.to_lowercase();
        let (Some(rank), Some((_, show))) = (names.iter().position(same), self.screen.get()) else {
            let names = names.join(", ");
            return Err(Error::tool(tr!(
                "page inconnue. Les pages sont : {names}",
                names
            )));
        };
        show(rank);
        Ok(ToolOutput {
            summary: tr!("Page affichée. Réponds en quelques mots : l'écran la montre déjà.")
                .to_owned(),
            ..ToolOutput::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[tokio::test]
    async fn montre_la_page_demandee() {
        let pages = Pages::default();
        let list = Arc::new(Mutex::new(vec!["Accueil".to_owned()]));
        let shown = Arc::new(Mutex::new(None));
        pages.connect(
            {
                let list = Arc::clone(&list);
                move || list.lock().unwrap().clone()
            },
            {
                let shown = Arc::clone(&shown);
                move |rank| *shown.lock().unwrap() = Some(rank)
            },
        );
        assert!(
            pages.specs(&Who::Anyone).is_empty(),
            "une seule page : rien à montrer"
        );
        for name in ["Énergie", "", "Énergie"] {
            list.lock().unwrap().push(name.to_owned());
        }
        assert_eq!(pages.names(), ["Accueil", "Énergie", "Page 3", "Page 4"]);
        for (asked, rank) in [("énergie", 1), ("Page 3", 2), ("Page 4", 3)] {
            let arguments = json!({ "page": asked });
            pages.call(&Who::Anyone, SHOW, &arguments).await.unwrap();
            assert_eq!(*shown.lock().unwrap(), Some(rank));
        }
        let wrong = pages
            .call(&Who::Anyone, SHOW, &json!({ "page": "Cave" }))
            .await;
        assert!(wrong.unwrap_err().message().contains("Accueil"));
    }
}
