use std::collections::BTreeSet;

use albertos_core::Error;
use albertos_core::config::{Channel, ChannelMode, ToolMode};
use albertos_core::reach::{Means, Rule, Width};
use albertos_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Un module trop bavard ralentit chaque demande : tous ses outils vont au modèle.
const MAX_TOOLS: usize = 32;
/// Canaux de notification, chacun réglable.
const MAX_CHANNELS: usize = 12;
/// Listes réglées dans l'administration.
const MAX_LISTS: usize = 4;

/// Nature d'un réglage, pour le bon champ de saisie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingKind {
    /// Texte libre.
    #[default]
    Text,
    /// Jeton ou mot de passe, jamais réaffiché.
    Secret,
    /// Adresse ; l'enregistrer approuve aussi son hôte.
    Url,
    /// Une valeur parmi [`Setting::options`].
    Choice,
    /// `yes` ou `no`.
    Toggle,
}

/// Valeur possible d'un réglage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// Valeur transmise au module.
    pub value: String,
    /// Texte affiché.
    pub label: String,
}

/// Hôte que le module demande à joindre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "AccessForm")]
pub struct Access {
    /// Règle entière, comme `api.ca` ou `https://* media` : c'est elle que l'on approuve.
    pub host: String,
    /// À quoi il sert, pour décider en connaissance de cause.
    pub why: String,
    /// Moyens de l'API par lesquels il sera joint.
    pub means: BTreeSet<Means>,
    /// Largeur, pour avertir ; absente si la règle est mal écrite et ne permettra rien.
    pub width: Option<Width>,
}

/// Un module peut donner l'hôte seul.
#[derive(Deserialize)]
#[serde(untagged)]
enum AccessForm {
    Host(String),
    Full {
        host: String,
        #[serde(default)]
        why: String,
        #[serde(default, rename = "for")]
        means: BTreeSet<Means>,
    },
}

impl From<AccessForm> for Access {
    fn from(form: AccessForm) -> Self {
        let (host, why, means) = match form {
            AccessForm::Host(host) => (host, String::new(), BTreeSet::new()),
            AccessForm::Full { host, why, means } => (host, why, means),
        };
        let host = Rule::write(&host, &means);
        let rule = Rule::parse(&host);
        Self {
            means: rule.as_ref().map_or(means, |rule| rule.means().clone()),
            width: rule.map(|rule| rule.width()),
            host,
            why,
        }
    }
}

/// Réglage demandé par un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// Nom transmis au module.
    pub key: String,
    /// Texte affiché dans l'administration.
    pub label: String,
    /// Explication affichée sous le champ.
    #[serde(default)]
    pub hint: String,
    /// Nature du réglage.
    #[serde(default)]
    pub kind: SettingKind,
    /// Valeur proposée.
    #[serde(default)]
    pub default: String,
    /// Valeurs possibles d'un choix.
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Outil que ce réglage concerne ; vide pour tout le module.
    #[serde(default)]
    pub tool: String,
    /// Moyens de joindre l'hôte d'une adresse.
    #[serde(flatten)]
    pub link: Link,
}

/// Ce qu'enregistrer une adresse permet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// Moyens de l'API ; sans aucun, `http` et `websocket`.
    #[serde(default, rename = "for", skip_serializing_if = "BTreeSet::is_empty")]
    pub means: BTreeSet<Means>,
    /// `all` pour permettre tous les ports de cet appareil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Ports>,
}

/// Ports permis avec une adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ports {
    /// Tous ceux de l'appareil : une caméra répond sur plusieurs.
    All,
}

impl Link {
    /// Règle qui permet l'hôte de `address`, si c'est une adresse.
    #[must_use]
    pub fn rule(&self, address: &str) -> Option<String> {
        let host = crate::modules::host_of(address)?;
        let host = match self.ports {
            None => host,
            Some(Ports::All) => format!("{}:*", host.rsplit_once(':')?.0),
        };
        Some(Rule::write(&host, &self.means))
    }
}

/// Outil offert au modèle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// Nom, tel que le modèle l'appelle.
    pub name: String,
    /// Nom affiché ; sinon, `name`.
    #[serde(default)]
    pub title: String,
    /// À quoi il sert.
    pub description: String,
    /// Mode proposé par le module.
    #[serde(default)]
    pub mode: ToolMode,
    /// Vrai s'il agit au lieu de renseigner.
    #[serde(default)]
    pub acts: bool,
    /// Schéma JSON des arguments.
    pub parameters: Value,
}

/// Canal de notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topic {
    /// Identifiant, donné à `notify`.
    pub name: String,
    /// Nom affiché ; sinon, `name`.
    #[serde(default)]
    pub title: String,
    /// Ce que ce canal annonce.
    #[serde(default)]
    pub description: String,
    /// Réglage proposé. Un module ne peut pas proposer l'analyse, qui coûte des appels au
    /// modèle : elle devient un simple affichage.
    #[serde(default)]
    pub mode: ChannelMode,
    /// Consigne proposée si la personne choisit l'analyse.
    #[serde(default)]
    pub prompt: String,
}

impl Topic {
    /// Réglage en vigueur : celui de la personne, sinon celui que le module propose.
    #[must_use]
    pub fn settings(&self, chosen: Option<&Channel>) -> Channel {
        let mut channel = chosen.cloned().unwrap_or_else(|| Channel {
            mode: match self.mode {
                ChannelMode::Analyze => ChannelMode::Show,
                mode => mode,
            },
            ..Channel::default()
        });
        if channel.prompt.trim().is_empty() {
            channel.prompt.clone_from(&self.prompt);
        }
        channel
    }

    /// Nom à montrer.
    #[must_use]
    pub fn label(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }
}

/// Champ du formulaire d'une [`List`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// Nom transmis au module.
    pub key: String,
    /// Texte affiché.
    pub label: String,
    /// Explication affichée sous le champ.
    #[serde(default)]
    pub hint: String,
    /// Nature du champ.
    #[serde(default)]
    pub kind: FieldKind,
    /// Valeur d'un nouvel élément : un texte, ou plusieurs pour [`FieldKind::Many`].
    #[serde(default)]
    pub default: Value,
    /// Valeurs possibles d'un choix.
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Vrai s'il ne peut pas rester vide.
    #[serde(default)]
    pub required: bool,
    /// Moyens de joindre l'hôte d'une adresse.
    #[serde(flatten)]
    pub link: Link,
}

/// Nature d'un champ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldKind {
    /// Texte libre.
    #[default]
    Text,
    /// Heure, comme `08:45`.
    Time,
    /// Une valeur parmi [`Field::options`].
    Choice,
    /// Plusieurs valeurs parmi [`Field::options`].
    Many,
    /// `yes` ou `no`.
    Toggle,
    /// Adresse ; l'enregistrer approuve aussi son hôte.
    Url,
    /// Mot de passe : `AlbertOS` le garde, le module ne le rend jamais.
    Secret,
}

/// Éléments que le module garde et que la personne règle dans l'administration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    /// Identifiant, donné au module à chaque geste.
    pub name: String,
    /// Titre affiché.
    pub title: String,
    /// Explication affichée sous le titre.
    #[serde(default)]
    pub hint: String,
    /// Champs du formulaire.
    pub fields: Vec<Field>,
}

/// Ce que le module fait des médias.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Media {
    /// Vrai s'il ouvre des médias dans la page Média.
    pub open: bool,
    /// Présent s'il propose des médias à chercher ou à parcourir.
    pub source: Option<Offer>,
}

/// Source de médias, telle que la page Média la montre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// Nom affiché.
    pub title: String,
    /// Icône, par son nom.
    #[serde(default)]
    pub icon: String,
    /// Vrai si l'on peut y chercher un texte.
    #[serde(default)]
    pub search: bool,
    /// Vrai si l'on peut la parcourir.
    #[serde(default)]
    pub browse: bool,
}

/// Ce qu'un module dit de lui-même.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Identifiant, comme `albertos.meteo`, le même d'une version à l'autre ; vide si le
    /// module n'en déclare pas.
    #[serde(default)]
    pub id: String,
    /// Nom affiché.
    pub name: String,
    /// Version du module.
    #[serde(default)]
    pub version: String,
    /// Phrase de présentation.
    #[serde(default)]
    pub description: String,
    /// Réglages à saisir.
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// Hôtes à approuver.
    #[serde(default)]
    pub hosts: Vec<Access>,
    /// Secondes entre deux rafraîchissements de la tuile.
    #[serde(default = "default_refresh")]
    pub refresh_seconds: u64,
    /// Outils offerts au modèle.
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Vrai si le module garde des données dans sa base privée.
    #[serde(default)]
    pub database: bool,
    /// Vrai si le module veut les couleurs du thème ; il est alors relancé quand il change.
    #[serde(default)]
    pub theme: bool,
    /// Sortes de notifications que le module peut envoyer.
    #[serde(default)]
    pub channels: Vec<Topic>,
    /// Listes réglées dans l'administration.
    #[serde(default)]
    pub lists: Vec<List>,
    /// Ce que le module fait des médias.
    #[serde(default)]
    pub media: Media,
}

fn default_refresh() -> u64 {
    300
}

impl Manifest {
    /// Lit une description et garde ses textes en `language`.
    pub(crate) fn parse(json: &str, language: &str) -> Result<Self, Error> {
        let unreadable =
            |error| Error::tool(tr!("description du module illisible")).with_source(error);
        let mut described: Value = serde_json::from_str(json).map_err(unreadable)?;
        choose(&mut described, language);
        let manifest: Self = serde_json::from_value(described).map_err(unreadable)?;
        if manifest.name.trim().is_empty() || manifest.tools.len() > MAX_TOOLS {
            return Err(Error::tool(tr!("module sans nom, ou avec trop d'outils")));
        }
        if !manifest.id.is_empty() && !is_module_id(&manifest.id) {
            return Err(Error::tool(tr!(
                "identifiant de module invalide : {id} (attendu : auteur.module, en minuscules, chiffres et tirets, 30 au plus)",
                id = format_args!("{:?}", manifest.id)
            )));
        }
        for tool in &manifest.tools {
            if !is_identifier(&tool.name) || !tool.parameters.is_object() {
                return Err(Error::tool(tr!(
                    "outil mal décrit : {name}",
                    name = format_args!("{:?}", tool.name)
                )));
            }
        }
        let is_sound = |list: &List| {
            let mut keys: Vec<&str> = list.fields.iter().map(|field| field.key.as_str()).collect();
            keys.sort_unstable();
            keys.dedup();
            is_identifier(&list.name) && !keys.is_empty() && keys.len() == list.fields.len()
        };
        if manifest.lists.len() > MAX_LISTS || !manifest.lists.iter().all(is_sound) {
            return Err(Error::tool(tr!("liste mal décrite")));
        }
        if manifest.channels.len() > MAX_CHANNELS {
            return Err(Error::tool(tr!("trop de canaux de notification")));
        }
        for channel in &manifest.channels {
            if !is_identifier(&channel.name) {
                return Err(Error::tool(tr!(
                    "canal mal nommé : {name}",
                    name = format_args!("{:?}", channel.name)
                )));
            }
        }
        Ok(manifest)
    }

    /// Vrai si cette version ne demande rien que `old` ne demandait déjà : ni adresse, ni
    /// base, ni sorte de notification, ni outil, et aucun outil plus libre qu'avant.
    #[must_use]
    pub fn asks_no_more_than(&self, old: &Self) -> bool {
        let is_url = |setting: &&Setting| setting.kind == SettingKind::Url;
        let hosts = self
            .hosts
            .iter()
            .all(|access| old.hosts.iter().any(|known| known.host == access.host));
        let addresses = self.settings.iter().filter(is_url).all(|setting| {
            let mut known = old.settings.iter().filter(is_url);
            known.any(|known| known.key == setting.key)
        });
        let channels = self.channels.iter().all(|channel| {
            let mut known = old.channels.iter();
            known.any(|known| known.name == channel.name)
        });
        let tools = self.tools.iter().all(|tool| {
            old.tools.iter().any(|known| {
                known.name == tool.name && known.mode == tool.mode && known.acts == tool.acts
            })
        });
        let database = old.database || !self.database;
        let media = (old.media.open || !self.media.open)
            && (old.media.source.is_some() || self.media.source.is_none());
        // Une adresse saisie dans une liste permet son hôte, elle aussi.
        let links = |manifest: &Self| -> Vec<(String, Link)> {
            let settings = manifest.settings.iter().filter(is_url);
            let settings = settings.map(|setting| (setting.key.clone(), setting.link.clone()));
            let fields = manifest.lists.iter().flat_map(|list| {
                let urls = list
                    .fields
                    .iter()
                    .filter(|field| field.kind == FieldKind::Url);
                urls.map(|field| (format!("{}/{}", list.name, field.key), field.link.clone()))
            });
            settings.chain(fields).collect()
        };
        let known = links(old);
        let links = links(self).iter().all(|link| known.contains(link));
        hosts && addresses && channels && tools && database && media && links
    }

    /// Titres des outils, tels que la personne les lit.
    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| match tool.title.as_str() {
            "" => tool.name.as_str(),
            title => title,
        })
    }

    /// Noms des outils offerts au modèle.
    pub fn tools(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| tool.name.as_str())
    }
}

/// Remplace chaque texte donné en plusieurs langues par celui de `language`, sinon par le
/// français, sinon par l'anglais.
///
/// Un tel texte est un objet dont les clés sont des codes de langue, comme
/// `{"fr": "Ville", "en": "City"}`.
fn choose(value: &mut Value, language: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| choose(item, language)),
        Value::Object(fields) => {
            let is_code =
                |key: &str| key.len() == 2 && key.bytes().all(|letter| letter.is_ascii_lowercase());
            let translated = (fields.contains_key("fr") || fields.contains_key("en"))
                && fields
                    .iter()
                    .all(|(key, text)| is_code(key) && text.is_string());
            if translated {
                let base = language.split(['-', '_']).next().unwrap_or_default();
                let found = [base, "fr", "en"]
                    .into_iter()
                    .find(|code| fields.contains_key(*code))
                    .and_then(|code| fields.remove(code));
                *value = found.unwrap_or_default();
            } else {
                fields
                    .values_mut()
                    .for_each(|field| choose(field, language));
            }
        }
        _ => {}
    }
}

/// Les API de LLM n'acceptent que ces caractères, et 64 au plus, préfixe compris.
pub(crate) fn is_identifier(name: &str) -> bool {
    (1..=30).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Identifiant déclaré par un module : `auteur.module`.
///
/// Sans `_`, il reste unique une fois le point remplacé dans les noms d'outils.
pub(crate) fn is_module_id(id: &str) -> bool {
    let is_part = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    id.len() <= 30
        && id
            .split_once('.')
            .is_some_and(|(vendor, module)| is_part(vendor) && is_part(module))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_identifiant_dit_l_auteur_et_le_module() {
        for id in ["albertos.home-assistant", "a.b", "7up.x2"] {
            assert!(is_module_id(id), "{id}");
        }
        for id in [
            "",
            "meteo",
            ".meteo",
            "albertos.",
            "a.b.c",
            "Albertos.meteo",
            "a.-b",
            "a_b.c",
            "a.../x",
            "albertos.un-nom-beaucoup-trop-long",
        ] {
            assert!(!is_module_id(id), "{id}");
        }
    }

    #[test]
    fn refuse_les_descriptions_fautives() {
        assert_eq!(
            Manifest::parse(r#"{"name":"A"}"#, "fr")
                .unwrap()
                .refresh_seconds,
            300
        );
        for json in [
            "",
            "{}",
            r#"{"name":" "}"#,
            r#"{"name":"A","tools":[{"name":"é","description":"","parameters":{}}]}"#,
            r#"{"name":"A","tools":[{"name":"a","description":"","parameters":1}]}"#,
            r#"{"name":"A","channels":[{"name":"mes événements"}]}"#,
            r#"{"name":"A","id":"meteo"}"#,
        ] {
            assert!(Manifest::parse(json, "fr").unwrap_err().is_tool(), "{json}");
        }
    }

    #[test]
    fn remarque_tout_ce_qu_une_version_demande_de_plus() {
        let read = |more: &str| {
            let json = format!(r#"{{"name":"A","version":"2"{more}}}"#);
            Manifest::parse(&json, "fr").unwrap()
        };
        let full = r#","database":true,"hosts":[{"host":"a.ca"}],
            "settings":[{"key":"url","label":"U","kind":"url"},{"key":"ville","label":"V"}],
            "channels":[{"name":"c"}],
            "tools":[{"name":"t","description":"","parameters":{},"mode":"ask"}]"#;
        let old = read(full);
        assert!(old.asks_no_more_than(&old));
        // Demander moins, ou un réglage de plus, ne change rien aux permissions.
        assert!(read("").asks_no_more_than(&old));
        assert!(read(r#","settings":[{"key":"pays","label":"P"}]"#).asks_no_more_than(&old));
        for more in [
            r#","hosts":[{"host":"b.ca"}]"#,
            r#","settings":[{"key":"autre","label":"U","kind":"url"}]"#,
            r#","settings":[{"key":"ville","label":"V","kind":"url"}]"#,
            r#","channels":[{"name":"d"}]"#,
            r#","tools":[{"name":"u","description":"","parameters":{}}]"#,
            r#","tools":[{"name":"t","description":"","parameters":{}}]"#,
            r#","tools":[{"name":"t","description":"","parameters":{},"mode":"ask","acts":true}]"#,
        ] {
            assert!(!read(more).asks_no_more_than(&old), "{more}");
        }
        assert!(!read(r#","database":true"#).asks_no_more_than(&read("")));
    }

    #[test]
    fn choisit_les_textes_de_la_langue() {
        let json = r#"{"name":{"fr":"Météo","en":"Weather"},"description":"Seul",
            "settings":[{"key":"id","label":{"en":"City"},"options":[{"value":"a","label":{"fr":"Un","en":"One"}}]}],
            "tools":[{"name":"t","description":"","parameters":{"properties":{"en":{"type":"string"}}}}]}"#;
        let read = |language: &str| Manifest::parse(json, language).unwrap();
        assert_eq!(read("en-CA").name, "Weather");
        assert_eq!(read("en").settings[0].options[0].label, "One");
        // Une langue absente prend le français, ou l'anglais s'il est seul.
        assert_eq!(read("es").name, "Météo");
        assert_eq!(read("fr").settings[0].label, "City");
        assert_eq!(read("fr").description, "Seul");
        // Un paramètre d'outil nommé « en » n'est pas une traduction.
        assert!(read("fr").tools[0].parameters["properties"]["en"].is_object());
    }

    #[test]
    fn le_choix_de_la_personne_l_emporte() {
        let topic: Topic =
            serde_json::from_str(r#"{"name":"mail","mode":"analyze","prompt":"Trie"}"#).unwrap();
        assert_eq!(topic.settings(None).mode, ChannelMode::Show);
        assert_eq!(topic.label(), "mail");
        let chosen = Channel {
            mode: ChannelMode::Analyze,
            ..Channel::default()
        };
        assert_eq!(topic.settings(Some(&chosen)).prompt, "Trie");
        let own = Channel {
            prompt: "Résume".to_owned(),
            ..chosen
        };
        assert_eq!(topic.settings(Some(&own)).prompt, "Résume");
    }
}
