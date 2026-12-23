use albertos_core::Error;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Un module trop bavard ralentit chaque demande : tous ses outils vont au modèle.
const MAX_TOOLS: usize = 32;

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
}

/// Réglage demandé par un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// Nom transmis au module.
    pub key: String,
    /// Texte affiché dans l'administration.
    pub label: String,
    /// Nature du réglage.
    #[serde(default)]
    pub kind: SettingKind,
    /// Valeur proposée.
    #[serde(default)]
    pub default: String,
}

/// Outil offert au modèle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Tool {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) parameters: Value,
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
    /// Hôtes à approuver, sous la forme `hôte` ou `hôte:port`.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Secondes entre deux rafraîchissements de la tuile.
    #[serde(default = "default_refresh")]
    pub refresh_seconds: u64,
    #[serde(default)]
    pub(crate) tools: Vec<Tool>,
}

fn default_refresh() -> u64 {
    300
}

impl Manifest {
    pub(crate) fn parse(json: &str) -> Result<Self, Error> {
        let manifest: Self = serde_json::from_str(json)
            .map_err(|error| Error::tool("description du module illisible").with_source(error))?;
        if manifest.name.trim().is_empty() || manifest.tools.len() > MAX_TOOLS {
            return Err(Error::tool("module sans nom, ou avec trop d'outils"));
        }
        for tool in &manifest.tools {
            if !is_identifier(&tool.name) || !tool.parameters.is_object() {
                return Err(Error::tool(format!("outil mal décrit : {:?}", tool.name)));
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
        ] {
            assert!(Manifest::parse(json).unwrap_err().is_tool(), "{json}");
        }
    }
}
