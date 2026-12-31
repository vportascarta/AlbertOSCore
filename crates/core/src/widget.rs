//! Blocs affichables produits par les outils et les modules.
//!
//! La forme JSON est le contrat des modules : un tableau d'objets dont le champ
//! `type` vaut `kpi`, `chart`, `table`, `timeline`, `text`, `actions`,
//! `controls` ou `image`.
//!
//! ```
//! use albertos_core::widget::{self, Widget};
//!
//! let widgets = widget::parse(r#"[{"type":"kpi","title":"Salon","value":"21,5","unit":"°C"}]"#)?;
//! assert!(matches!(&widgets[0], Widget::Kpi { unit, .. } if unit == "°C"));
//! # Ok::<(), albertos_core::Error>(())
//! ```

use std::time::Duration;

use albertos_i18n::{mark, tr, translate};
use serde::{Deserialize, Serialize};

use crate::{Error, icon};

/// Nombre maximal de blocs par réponse : au-delà, l'écran devient illisible.
const MAX_WIDGETS: usize = 24;
/// Lignes, points ou étapes par bloc : borne le travail de l'interface.
const MAX_ITEMS: usize = 200;
/// Début de l'identifiant d'un bouton qui annule.
pub const CANCEL: &str = "cancel";
/// Temps laissé pour toucher un bouton de confirmation ; ensuite, la demande s'annule.
pub const CONSENT: Duration = Duration::from_mins(2);
/// Boutons à icône par bloc : ils doivent rester assez larges pour un doigt.
const MAX_BUTTONS: usize = 8;
/// Couleurs le long d'un curseur : assez pour un arc-en-ciel.
const MAX_COLORS: usize = 16;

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

/// Couleur d'un état : une par sens, la même partout. L'icône et le texte le disent aussi.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tint {
    /// En fonction, sans autre sens.
    #[default]
    Accent,
    /// Lumière.
    Light,
    /// Chaleur.
    Heat,
    /// Froid, eau.
    Cool,
    /// En ordre, en sécurité.
    Good,
    /// À surveiller.
    Warning,
    /// Problème, ou porte déverrouillée.
    Danger,
}

/// Couleur exacte, écrite `#rrggbb` : celle d'une lampe, d'une ligne de métro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color {
    /// Rouge.
    pub red: u8,
    /// Vert.
    pub green: u8,
    /// Bleu.
    pub blue: u8,
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let digits = text
            .strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()));
        let number = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
        let [_, red, green, blue] = number
            .ok_or_else(|| tr!("couleur illisible : « {text} », attendu #rrggbb", text))?
            .to_be_bytes();
        Ok(Self { red, green, blue })
    }
}

impl From<Color> for String {
    fn from(color: Color) -> Self {
        format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
    }
}

/// Bouton qui amène un curseur, quand un appareil n'en montre qu'un à la fois.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    /// Nom d'une [icône](crate::icon).
    pub icon: String,
    /// Ce que règle le curseur, pour qui ne voit pas l'icône.
    pub label: String,
}

/// Bouton réduit à son icône.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    /// Identifiant rendu au module par `on-action`.
    pub id: String,
    /// Nom d'une [icône](crate::icon).
    pub icon: String,
    /// Ce que fait le bouton, pour qui ne voit pas l'icône.
    pub label: String,
    /// Vrai s'il est en fonction : il prend alors sa couleur.
    #[serde(default)]
    pub on: bool,
    /// Cette couleur.
    #[serde(default)]
    pub tint: Tint,
}

/// Valeur que l'on règle en glissant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slider {
    /// Identifiant ; `on-action` reçoit `id=valeur` quand le doigt se lève.
    pub id: String,
    /// Ce qui se règle.
    pub label: String,
    /// Valeur actuelle.
    pub value: f64,
    /// Plus petite valeur.
    #[serde(default)]
    pub min: f64,
    /// Plus grande valeur.
    #[serde(default = "hundred")]
    pub max: f64,
    /// Écart entre deux valeurs.
    #[serde(default = "one")]
    pub step: f64,
    /// Unité.
    #[serde(default)]
    pub unit: String,
    /// Nom d'une [icône](crate::icon), à gauche ; vide, il n'y en a pas.
    #[serde(default)]
    pub icon: String,
    /// Identifiant de ce bouton, rendu par `on-action` ; vide, l'icône ne fait rien.
    #[serde(default)]
    pub toggle: String,
    /// Vrai si l'appareil est en fonction.
    #[serde(default)]
    pub on: bool,
    /// Couleur de la barre.
    #[serde(default)]
    pub tint: Tint,
    /// Couleur exacte de l'icône allumée, à la place de `tint`.
    #[serde(default)]
    pub color: Option<Color>,
    /// Couleurs peintes le long de la barre, à écarts égaux, de `min` à `max`.
    #[serde(default)]
    pub colors: Vec<Color>,
    /// Bouton qui amène ce curseur. Si tous ceux du groupe en ont un, un seul se montre.
    #[serde(default)]
    pub tab: Option<Tab>,
}

/// Appareil d'une carte de commandes. Sans bouton ni curseur, son état seulement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Nom, facultatif si les curseurs disent déjà tout.
    #[serde(default)]
    pub title: String,
    /// État ou précision, comme le morceau en cours.
    #[serde(default)]
    pub detail: String,
    /// [Icône](crate::icon) qui montre l'état.
    #[serde(default)]
    pub icon: String,
    /// Vrai si l'appareil est actif : l'icône prend sa couleur.
    #[serde(default)]
    pub on: bool,
    /// Cette couleur.
    #[serde(default)]
    pub tint: Tint,
    /// Mesure, en grand et déjà mise en forme.
    #[serde(default)]
    pub value: String,
    /// Son unité.
    #[serde(default)]
    pub unit: String,
    /// Niveau de 0 à 100, montré par une barre : batterie, humidité, volet.
    #[serde(default)]
    pub level: Option<f64>,
    /// Boutons, de gauche à droite sur une seule ligne.
    #[serde(default)]
    pub buttons: Vec<Button>,
    /// Curseurs, l'un sous l'autre.
    #[serde(default)]
    pub sliders: Vec<Slider>,
}

impl Group {
    /// Vrai si les curseurs se partagent une place, un bouton amenant chacun.
    #[must_use]
    pub fn is_tabbed(&self) -> bool {
        self.sliders.len() > 1 && self.sliders.iter().all(|slider| slider.tab.is_some())
    }

    fn check(&self) -> Result<(), Error> {
        if !self.sliders.iter().all(Slider::is_coherent) {
            return Err(Error::tool(tr!(
                "curseur incohérent : valeur hors de min et max, ou pas invalide"
            )));
        }
        if self
            .level
            .is_some_and(|level| !(0.0..=100.0).contains(&level))
        {
            return Err(Error::tool(tr!("niveau hors de 0 à 100")));
        }
        let mut painted = self.sliders.iter().map(|slider| slider.colors.len());
        if painted.any(|count| count == 1 || count > MAX_COLORS) {
            return Err(Error::tool(tr!(
                "couleurs d'un curseur : il en faut de 2 à {max}",
                max = MAX_COLORS
            )));
        }
        let tabs = self.sliders.iter().filter_map(|slider| slider.tab.as_ref());
        let longest = self.buttons.len().max(tabs.clone().count());
        if longest > MAX_BUTTONS {
            return Err(Error::tool(tr!(
                "trop de boutons sur une ligne : {buttons}, maximum {max}",
                buttons = longest,
                max = MAX_BUTTONS
            )));
        }
        let buttons = self.buttons.iter().map(|button| &button.icon);
        let buttons = buttons.chain(tabs.map(|tab| &tab.icon));
        // Seul un bouton a besoin d'une icône.
        let sliders = self.sliders.iter().map(|slider| &slider.icon);
        let others = sliders.chain([&self.icon]).filter(|name| !name.is_empty());
        let mut icons = buttons.chain(others);
        match icons.find(|name| icon::find(name).is_none()) {
            Some(name) => Err(Error::tool(tr!("icône inconnue : « {name} »", name))),
            None => Ok(()),
        }
    }
}

fn hundred() -> f64 {
    100.0
}

fn one() -> f64 {
    1.0
}

impl Slider {
    fn is_coherent(&self) -> bool {
        // Une valeur qui n'est pas un nombre échoue à chaque comparaison.
        (self.min..=self.max).contains(&self.value)
            && self.max - self.min > 0.0
            && (self.max - self.min).is_finite()
            && self.step > 0.0
            && self.step <= self.max - self.min
    }

    /// Valeur permise la plus proche de `value`.
    #[must_use]
    pub fn snap(&self, value: f64) -> f64 {
        let steps = ((value - self.min) / self.step).round();
        // 0,1 + 0,2 ne doit pas donner 0,30000000000000004.
        let value = ((self.min + steps * self.step) * 1000.0).round() / 1000.0;
        value.clamp(self.min, self.max)
    }

    /// Message rendu au module pour `value`.
    #[must_use]
    pub fn action(&self, value: f64) -> String {
        format!("{}={}", self.id, self.snap(value))
    }
}

/// Bloc affichable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Widget {
    /// Une valeur en grand.
    Kpi {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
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
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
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
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        /// Titre du tableau.
        title: String,
        /// En-têtes.
        columns: Vec<String>,
        /// Lignes ; chacune a autant de cellules que d'en-têtes.
        rows: Vec<Vec<String>>,
    },
    /// Une suite d'événements datés.
    Timeline {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        /// Titre de la chronologie.
        title: String,
        /// Événements dans l'ordre.
        items: Vec<Step>,
    },
    /// Un texte.
    Text {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        /// Titre facultatif.
        #[serde(default)]
        title: String,
        /// Contenu.
        body: String,
    },
    /// Des boutons.
    Actions {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        /// Titre facultatif.
        #[serde(default)]
        title: String,
        /// Boutons proposés.
        actions: Vec<Action>,
    },
    /// Des appareils que l'on commande : boutons à icône et curseurs.
    Controls {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
        /// Titre facultatif, comme le nom d'une pièce.
        #[serde(default)]
        title: String,
        /// Appareils, l'un sous l'autre.
        groups: Vec<Group>,
    },
    /// Une image PNG ou JPEG.
    Image {
        /// Identifiant qui ne change ni avec la langue ni avec le titre.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id: String,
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
    /// Identifiant, titre et nature du bloc.
    fn labels(&self) -> (&str, &str, &'static str) {
        match self {
            Self::Kpi { id, title, .. } => (id, title, mark!("Valeur")),
            Self::Chart { id, title, .. } => (id, title, mark!("Graphique")),
            Self::Table { id, title, .. } => (id, title, mark!("Tableau")),
            Self::Timeline { id, title, .. } => (id, title, mark!("Chronologie")),
            Self::Text { id, title, .. } => (id, title, mark!("Texte")),
            Self::Actions { id, title, .. } => (id, title, mark!("Commandes")),
            Self::Controls { id, title, .. } => (id, title, mark!("Réglages")),
            Self::Image { id, title, .. } => (id, title, mark!("Image")),
        }
    }

    /// Ce qui désigne le widget dans les réglages enregistrés : son identifiant, sinon
    /// son titre, sinon sa nature.
    #[must_use]
    pub fn key(&self) -> &str {
        match self.labels() {
            ("", "", kind) => kind,
            ("", title, _) => title,
            (id, ..) => id,
        }
    }

    /// Titre à montrer, ou nature du bloc s'il n'en a pas.
    #[must_use]
    pub fn name(&self) -> &str {
        match self.labels() {
            (_, "", kind) => translate(kind),
            (_, title, _) => title,
        }
    }

    /// Vrai s'il demande une confirmation : on peut l'annuler.
    #[must_use]
    pub fn asks(&self) -> bool {
        matches!(self, Self::Actions { actions, .. }
            if actions.iter().any(|action| action.id.starts_with(CANCEL)))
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
            Self::Controls { groups, .. } => {
                groups.iter().try_for_each(Group::check)?;
                let lines = groups.iter().map(|group| group.sliders.len().max(1));
                (lines.sum(), true)
            }
            Self::Kpi { .. } | Self::Text { .. } | Self::Image { .. } => (1, true),
        };
        if !coherent {
            return Err(Error::tool(tr!(
                "widget incohérent : étiquettes et valeurs, ou colonnes et cellules, en nombre différent"
            )));
        }
        if count > MAX_ITEMS {
            return Err(Error::tool(tr!(
                "widget trop long : {count} éléments, maximum {max}",
                count,
                max = MAX_ITEMS
            )));
        }
        Ok(())
    }
}

/// Sortes de widgets que l'écran sait dessiner, comme elles s'écrivent en JSON.
pub const KINDS: [&str; 8] = [
    "kpi", "chart", "table", "timeline", "text", "actions", "controls", "image",
];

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
        .map_err(|error| Error::tool(tr!("widgets invalides")).with_source(error))?;
    if widgets.len() > MAX_WIDGETS {
        return Err(Error::tool(tr!(
            "trop de widgets : {widgets}, maximum {max}",
            widgets = widgets.len(),
            max = MAX_WIDGETS
        )));
    }
    widgets.iter().try_for_each(Widget::check)?;
    Ok(widgets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn des_widgets_pieges_ne_l_arretent_pas() {
        let seeds = [
            r#"[{"type":"chart","title":"t","labels":["a","b"],"values":[1,2.5]}]"#,
            r#"[{"type":"table","title":"t","columns":["a","b"],"rows":[["1","2"]]}]"#,
            r##"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":10,"step":5,"colors":["#ff0000","#00ff00"]}]}]}]"##,
            r#"[{"type":"actions","actions":[{"id":"a","label":"Ouvrir"}]}]"#,
        ];
        albertos_hostile::feed_text(&seeds, |json| drop(parse(json)));
    }

    #[test]
    fn refuse_les_widgets_incoherents() {
        assert_eq!(parse("").unwrap(), []);
        for json in [
            "{}",
            r#"[{"type":"inconnu"}]"#,
            r#"[{"type":"chart","title":"t","labels":["a"],"values":[1,2]}]"#,
            r#"[{"type":"table","title":"t","columns":["a","b"],"rows":[["1"]]}]"#,
            r#"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":101}]}]}]"#,
            r#"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":0,"step":0}]}]}]"#,
            r#"[{"type":"controls","groups":[{"buttons":[{"id":"a","label":"a","icon":"licorne"}]}]}]"#,
            r##"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":0,"colors":["#ff0000"]}]}]}]"##,
            r##"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":0,"color":"#f00"}]}]}]"##,
            r##"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":0,"color":"#+12345"}]}]}]"##,
            r#"[{"type":"controls","groups":[{"sliders":[{"id":"a","label":"a","value":0,"tab":{"icon":"licorne","label":"a"}}]}]}]"#,
        ] {
            assert!(parse(json).unwrap_err().is_tool(), "{json}");
        }
    }

    #[test]
    fn un_curseur_rend_une_valeur_permise() {
        let json = r#"[{"type":"controls","groups":[{"sliders":[
            {"id":"t","label":"Salon","value":20.5,"min":5,"max":30,"step":0.1}]}]}]"#;
        let widgets = parse(json).unwrap();
        let [Widget::Controls { groups, .. }] = widgets.as_slice() else {
            panic!("un seul bloc");
        };
        let sliders = &groups[0].sliders;
        assert_eq!(sliders[0].action(20.299_999), "t=20.3");
        assert_eq!(sliders[0].action(-4.0), "t=5");
        assert_eq!(sliders[0].action(99.0), "t=30");
    }

    #[test]
    fn des_curseurs_partagent_une_place() {
        let group = |second: &str| -> Group {
            let json = r##"{"sliders":[
                {"id":"a","label":"a","value":1,"color":"#FF8000","tab":{"icon":"sun","label":"a"}},
                {"id":"b","label":"b","value":1,"colors":["#ff0000","#00ff00"]SECOND}]}"##;
            serde_json::from_str(&json.replace("SECOND", second)).unwrap()
        };
        let tabbed = group(r#","tab":{"icon":"palette","label":"b"}"#);
        tabbed.check().unwrap();
        assert!(tabbed.is_tabbed());
        assert_eq!(String::from(tabbed.sliders[0].color.unwrap()), "#ff8000");
        // Sans bouton pour y revenir, un curseur caché serait perdu : tous se montrent.
        assert!(!group("").is_tabbed());
    }

    #[test]
    fn borne_le_nombre_de_widgets() {
        let many = vec![r#"{"type":"text","body":"x"}"#; MAX_WIDGETS + 1].join(",");
        parse(&format!("[{many}]")).unwrap_err();
    }
}
