use albertos_core::Error;
use albertos_core::config::{Channel, ChannelMode, ToolMode};
use albertos_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Un module trop bavard ralentit chaque demande : tous ses outils vont au modèle.
const MAX_TOOLS: usize = 32;
/// Canaux de notification, chacun réglable.
const MAX_CHANNELS: usize = 12;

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
    /// Sous la forme `hôte` ou `hôte:port`.
    pub host: String,
    /// À quoi il sert, pour décider en connaissance de cause.
    pub why: String,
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
    },
}

impl From<AccessForm> for Access {
    fn from(form: AccessForm) -> Self {
        match form {
            AccessForm::Host(host) => Self {
                host,
                why: String::new(),
            },
            AccessForm::Full { host, why } => Self { host, why },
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
}

/// Outil offert au modèle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Tool {
    pub(crate) name: String,
    /// Nom affiché ; sinon, `name`.
    #[serde(default)]
    pub(crate) title: String,
    pub(crate) description: String,
    /// Mode proposé par le module.
    #[serde(default)]
    pub(crate) mode: ToolMode,
    /// Vrai s'il agit au lieu de renseigner.
    #[serde(default)]
    pub(crate) acts: bool,
    pub(crate) parameters: Value,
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
    /// Première version d'AlbertOS où le module marche, comme `0.8.0` ; vide si toutes
    /// conviennent.
    #[serde(default, rename = "albertos")]
    pub minimum: String,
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
    #[serde(default)]
    pub(crate) tools: Vec<Tool>,
    /// Sortes de notifications que le module peut envoyer.
    #[serde(default)]
    pub channels: Vec<Topic>,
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
        require(&manifest.minimum, env!("CARGO_PKG_VERSION"))?;
        for tool in &manifest.tools {
            if !is_identifier(&tool.name) || !tool.parameters.is_object() {
                return Err(Error::tool(tr!(
                    "outil mal décrit : {name}",
                    name = format_args!("{:?}", tool.name)
                )));
            }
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

    /// Noms des outils offerts au modèle.
    pub fn tools(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| tool.name.as_str())
    }
}

/// Vrai si cette version d'AlbertOS suffit à un module qui demande au moins `minimum`.
#[must_use]
pub fn supports(minimum: &str) -> bool {
    require(minimum, env!("CARGO_PKG_VERSION")).is_ok()
}

/// Refuse un module qui demande une version d'AlbertOS plus récente que `current`.
fn require(minimum: &str, current: &str) -> Result<(), Error> {
    if minimum.is_empty() {
        return Ok(());
    }
    let wanted = numbers(minimum).ok_or_else(|| {
        Error::tool(tr!(
            "version d'AlbertOS mal écrite : {minimum} (attendu : 0.8.0)",
            minimum
        ))
    })?;
    if numbers(current).is_some_and(|current| current < wanted) {
        return Err(Error::tool(tr!(
            "ce module demande AlbertOS {minimum} ou plus récent, et cet appareil a la {current}",
            minimum,
            current
        )));
    }
    Ok(())
}

/// Une version d'essai a déjà ce qu'annonce la version finale : son suffixe ne compte pas.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let version = version
        .split_once('-')
        .map_or(version, |(number, _)| number);
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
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
            r#"{"name":"A","albertos":"9999.0.0"}"#,
            r#"{"name":"A","albertos":"0.8"}"#,
        ] {
            assert!(Manifest::parse(json, "fr").unwrap_err().is_tool(), "{json}");
        }
    }

    #[test]
    fn compare_la_version_demandee() {
        for accepted in ["", "0.8.0", "0.7.12", "0.10.0"] {
            require(accepted, "0.10.0").unwrap();
        }
        for refused in ["0.10.1", "0.11.0", "1.0.0", "dix"] {
            require(refused, "0.10.0").unwrap_err();
        }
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
