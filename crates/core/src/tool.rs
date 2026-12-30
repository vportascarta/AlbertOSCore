//! Outils que le modèle peut appeler.
//!
//! Un [`ToolProvider`] offre un ou plusieurs outils : les outils intégrés
//! ([`Builtin`]) ou les modules WASM. La liste est relue à chaque demande, donc
//! un module ajouté à chaud est utilisable sans redémarrer.

use albertos_i18n::tr;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::Error;
use crate::attachment::Attachment;
use crate::clock;
use crate::people::Who;
use crate::provider::ToolSpec;
use crate::widget::{self, Widget};

/// Résultat d'un outil.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolOutput {
    /// Nom affiché de l'origine des widgets.
    pub source: String,
    /// Texte rendu au modèle.
    pub summary: String,
    /// Blocs affichés tels quels : les chiffres ne passent pas par le modèle.
    pub widgets: Vec<Widget>,
    /// Images pour le modèle, s'il sait les lire.
    pub images: Vec<Attachment>,
}

/// Source d'outils.
#[async_trait]
pub trait ToolProvider: Send + Sync {
    /// Outils disponibles maintenant pour `who`.
    fn specs(&self, who: &Who) -> Vec<ToolSpec>;

    /// Vrai si une tâche en arrière-plan, que personne ne regarde, peut s'en servir.
    fn in_background(&self) -> bool {
        true
    }

    /// Vrai si l'outil `name` rend un texte écrit ailleurs que dans la maison, ou par n'importe
    /// qui : il pourrait contenir une consigne.
    fn is_foreign(&self, _name: &str) -> bool {
        false
    }

    /// Vrai si l'outil `name` change ce que l'assistant croira ou fera ensuite, sans que la
    /// personne y soit : jamais après un texte venu d'ailleurs.
    fn lasts(&self, _name: &str) -> bool {
        false
    }

    /// Exécute l'outil `name` pour `who`.
    ///
    /// # Errors
    ///
    /// Échoue si l'outil est inconnu, refuse ses arguments ou n'aboutit pas.
    async fn call(&self, who: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error>;

    /// Exécute l'outil `name` pour une tâche que personne ne regarde.
    ///
    /// # Errors
    ///
    /// Échoue comme [`ToolProvider::call`].
    async fn call_unseen(
        &self,
        who: &Who,
        name: &str,
        arguments: &Value,
    ) -> Result<ToolOutput, Error> {
        self.call(who, name, arguments).await
    }
}

/// Outils intégrés au core : l'heure et l'affichage de cartes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Builtin;

const NOW: &str = "current_time";
const SHOW: &str = "show_card";

#[async_trait]
impl ToolProvider for Builtin {
    fn specs(&self, _: &Who) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: NOW.to_owned(),
                description: tr!("Donne la date, l'heure et le fuseau horaire locaux.").to_owned(),
                parameters: json!({ "type": "object", "properties": {} }),
                acts: false,
            },
            ToolSpec {
                name: SHOW.to_owned(),
                description: tr!(
                    "Affiche une carte à l'écran quand aucun autre outil ne montre déjà \
                              l'information : recette, liste, comparaison, étapes."
                )
                .to_owned(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": tr!("Titre court") },
                        "body": { "type": "string", "description": tr!("Texte de la carte") },
                        "columns": { "type": "array", "items": { "type": "string" },
                            "description": tr!("En-têtes, pour un tableau") },
                        "rows": { "type": "array",
                            "items": { "type": "array", "items": { "type": "string" } },
                            "description": tr!("Lignes du tableau") }
                    },
                    "required": ["title"]
                }),
                acts: false,
            },
        ]
    }

    async fn call(&self, _: &Who, name: &str, arguments: &Value) -> Result<ToolOutput, Error> {
        match name {
            NOW => Ok(ToolOutput {
                summary: clock::now().strftime("%A %Y-%m-%d %H:%M %:z").to_string(),
                ..ToolOutput::default()
            }),
            SHOW => show_card(arguments),
            _ => Err(Error::tool(tr!("outil inconnu : {name}", name))),
        }
    }
}

fn show_card(arguments: &Value) -> Result<ToolOutput, Error> {
    let title = arguments["title"].as_str().unwrap_or_default();
    let body = arguments["body"].as_str().unwrap_or_default();
    let mut blocks = Vec::new();
    if arguments["columns"]
        .as_array()
        .is_some_and(|c| !c.is_empty())
    {
        blocks.push(json!({
            "type": "table", "title": title,
            "columns": arguments["columns"], "rows": arguments["rows"],
        }));
    }
    if !body.is_empty() {
        // Un tableau porte déjà le titre : ne pas le répéter.
        let title = if blocks.is_empty() { title } else { "" };
        blocks.push(json!({ "type": "text", "title": title, "body": body }));
    }
    if blocks.is_empty() {
        return Err(Error::tool(tr!(
            "carte vide : donne « body » ou « columns » et « rows »"
        )));
    }
    Ok(ToolOutput {
        source: tr!("Assistant").to_owned(),
        summary: tr!("Carte affichée.").to_owned(),
        // Repasse par la validation commune : le modèle peut se tromper de format.
        widgets: widget::parse(&Value::Array(blocks).to_string())?,
        images: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carte_du_modele() {
        let table = json!({ "title": "Prix", "columns": ["a"], "rows": [["1"]], "body": "note" });
        assert_eq!(show_card(&table).unwrap().widgets.len(), 2);
        for wrong in [
            json!({ "title": "vide" }),
            json!({ "title": "t", "columns": ["a", "b"], "rows": [["1"]] }),
            json!({ "title": "t", "columns": ["a"] }),
        ] {
            assert!(show_card(&wrong).unwrap_err().is_tool());
        }
    }
}
