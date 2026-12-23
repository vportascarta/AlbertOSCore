//! Blocs affichables produits par les outils et les modules.
//!
//! La forme JSON est le contrat des modules : un tableau d'objets dont le champ
//! `type` vaut `kpi`, `chart`, `table`, `timeline`, `text`, `actions` ou `image`.
//!
//! ```
//! use albertos_core::widget::{self, Widget};
//!
//! let widgets = widget::parse(r#"[{"type":"kpi","title":"Salon","value":"21,5","unit":"°C"}]"#)?;
//! assert!(matches!(&widgets[0], Widget::Kpi { unit, .. } if unit == "°C"));
//! # Ok::<(), albertos_core::Error>(())
//! ```

use serde::{Deserialize, Serialize};

use crate::Error;

/// Nombre maximal de blocs par réponse : au-delà, l'écran devient illisible.
const MAX_WIDGETS: usize = 24;
/// Lignes, points ou étapes par bloc : borne le travail de l'interface.
const MAX_ITEMS: usize = 200;

/// Importance d'une valeur ou d'un bouton.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tone {
    /// Sans signification particulière.
    #[default]
    Neutral,
    /// Tout va bien, ou appareil allumé.
    Good,
    /// À surveiller.
    Warning,
    /// Problème ou action sensible.
    Danger,
}

/// Forme d'un graphique.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChartKind {
    /// Évolution continue.
    #[default]
    Line,
    /// Quantités à comparer.
    Bar,
}

/// Étape d'une chronologie.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Moment, déjà mis en forme.
    pub time: String,
    /// Ce qui se passe.
    pub label: String,
    /// Précision facultative.
    #[serde(default)]
    pub detail: String,
}

/// Bouton transmis au module quand on le touche.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    /// Identifiant rendu au module par `on-action`.
    pub id: String,
    /// Texte du bouton.
    pub label: String,
    /// Importance de l'action.
    #[serde(default)]
    pub tone: Tone,
}

/// Bloc affichable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Widget {
    /// Une valeur en grand.
    Kpi {
        /// Nom de la mesure.
        title: String,
        /// Valeur déjà mise en forme.
        value: String,
        /// Unité.
        #[serde(default)]
        unit: String,
        /// Précision sous la valeur.
        #[serde(default)]
        detail: String,
        /// Importance de la valeur.
        #[serde(default)]
        tone: Tone,
    },
    /// Une série de valeurs.
    Chart {
        /// Titre du graphique.
        title: String,
        /// Unité des valeurs.
        #[serde(default)]
        unit: String,
        /// Forme du tracé.
        #[serde(default)]
        kind: ChartKind,
        /// Étiquette de chaque valeur.
        labels: Vec<String>,
        /// Valeurs, dans l'ordre des étiquettes.
        values: Vec<f32>,
    },
    /// Un tableau.
    Table {
        /// Titre du tableau.
        title: String,
        /// En-têtes.
        columns: Vec<String>,
        /// Lignes ; chacune a autant de cellules que d'en-têtes.
        rows: Vec<Vec<String>>,
    },
    /// Une suite d'événements datés.
    Timeline {
        /// Titre de la chronologie.
        title: String,
        /// Événements dans l'ordre.
        items: Vec<Step>,
    },
    /// Un texte.
    Text {
        /// Titre facultatif.
        #[serde(default)]
        title: String,
        /// Contenu.
        body: String,
    },
    /// Des boutons.
    Actions {
        /// Titre facultatif.
        #[serde(default)]
        title: String,
        /// Boutons proposés.
        actions: Vec<Action>,
    },
    /// Une image PNG ou JPEG.
    Image {
        /// Titre facultatif.
        #[serde(default)]
        title: String,
        /// Description pour qui ne voit pas l'image.
        alt: String,
        /// Contenu du fichier en base64.
        data: String,
    },
}

impl Widget {
    /// Titre, ou nature du bloc s'il n'en a pas : sert à le désigner dans les
    /// réglages.
    #[must_use]
    pub fn name(&self) -> &str {
        let (title, kind) = match self {
            Self::Kpi { title, .. } => (title, "Valeur"),
            Self::Chart { title, .. } => (title, "Graphique"),
            Self::Table { title, .. } => (title, "Tableau"),
            Self::Timeline { title, .. } => (title, "Chronologie"),
            Self::Text { title, .. } => (title, "Texte"),
            Self::Actions { title, .. } => (title, "Commandes"),
            Self::Image { title, .. } => (title, "Image"),
        };
        if title.is_empty() { kind } else { title }
    }

    fn check(&self) -> Result<(), Error> {
        let (count, coherent) = match self {
            Self::Chart { labels, values, .. } => (
                values.len(),
                labels.len() == values.len() && values.iter().all(|value| value.is_finite()),
            ),
            Self::Table { columns, rows, .. } => (
                rows.len().max(columns.len()),
                rows.iter().all(|row| row.len() == columns.len()),
            ),
            Self::Timeline { items, .. } => (items.len(), true),
            Self::Actions { actions, .. } => (actions.len(), true),
            Self::Kpi { .. } | Self::Text { .. } | Self::Image { .. } => (1, true),
        };
        if !coherent {
            return Err(Error::tool(
                "widget incohérent : étiquettes et valeurs, ou colonnes et cellules, en nombre différent",
            ));
        }
        if count > MAX_ITEMS {
            return Err(Error::tool(format!(
                "widget trop long : {count} éléments, maximum {MAX_ITEMS}"
            )));
        }
        Ok(())
    }
}

/// Lit et valide un tableau JSON de widgets ; une chaîne vide n'en donne aucun.
///
/// # Errors
///
/// Échoue si le JSON est invalide, si un widget est incohérent ou s'il y en a trop.
pub fn parse(json: &str) -> Result<Vec<Widget>, Error> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let widgets: Vec<Widget> = serde_json::from_str(json)
        .map_err(|error| Error::tool("widgets invalides").with_source(error))?;
    if widgets.len() > MAX_WIDGETS {
        return Err(Error::tool(format!(
            "trop de widgets : {}, maximum {MAX_WIDGETS}",
            widgets.len()
        )));
    }
    widgets.iter().try_for_each(Widget::check)?;
    Ok(widgets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuse_les_widgets_incoherents() {
        assert_eq!(parse("").unwrap(), []);
        for json in [
            "{}",
            r#"[{"type":"inconnu"}]"#,
            r#"[{"type":"chart","title":"t","labels":["a"],"values":[1,2]}]"#,
            r#"[{"type":"table","title":"t","columns":["a","b"],"rows":[["1"]]}]"#,
        ] {
            assert!(parse(json).unwrap_err().is_tool(), "{json}");
        }
    }

    #[test]
    fn borne_le_nombre_de_widgets() {
        let many = vec![r#"{"type":"text","body":"x"}"#; MAX_WIDGETS + 1].join(",");
        parse(&format!("[{many}]")).unwrap_err();
    }
}
