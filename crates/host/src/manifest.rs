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
    pub(crate) fn parse(json: &str) -> Result<Self, Error> {
        let manifest: Self = serde_json::from_str(json).map_err(|error| {
            Error::tool(tr!("description du module illisible")).with_source(error)
        })?;
        if manifest.name.trim().is_empty() || manifest.tools.len() > MAX_TOOLS {
            return Err(Error::tool(tr!("module sans nom, ou avec trop d'outils")));
        }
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

/// Les API de LLM n'acceptent que ces caractères, et 64 au plus, préfixe compris.
pub(crate) fn is_identifier(name: &str) -> bool {
    (1..=30).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuse_les_descriptions_fautives() {
        assert_eq!(
            Manifest::parse(r#"{"name":"A"}"#).unwrap().refresh_seconds,
            300
        );
        for json in [
            "",
            "{}",
            r#"{"name":" "}"#,
            r#"{"name":"A","tools":[{"name":"é","description":"","parameters":{}}]}"#,
            r#"{"name":"A","tools":[{"name":"a","description":"","parameters":1}]}"#,
            r#"{"name":"A","channels":[{"name":"mes événements"}]}"#,
        ] {
            assert!(Manifest::parse(json).unwrap_err().is_tool(), "{json}");
        }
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
