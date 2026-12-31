//! Applications signalées comme malveillantes.
//!
//! Le magasin publie leurs empreintes dans une liste signée par la clé des modules. L'appareil
//! ne lance plus un fichier signalé, et n'en installe pas. Une empreinte ne reconnaît qu'un
//! fichier précis : ce sont les permissions qui protègent d'un module encore inconnu.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use albertos_core::Error;
use albertos_i18n::tr;
use serde::Deserialize;

use crate::signature::{Proof, Trust};
use crate::store;

/// Nom de la liste dans le magasin, et sur l'appareil.
const FILE: &str = "signales.json";
/// Taille maximale de la liste : une dizaine de milliers d'applications.
pub(crate) const MOST: usize = 4 * 1024 * 1024;

/// Liste telle qu'elle est servie. Le texte signé reste entier : rien n'est à remettre en forme.
#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(rename = "liste")]
    list: String,
    #[serde(rename = "certificat")]
    certificate: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
struct List {
    /// Monte à chaque changement : une vieille liste ne remplace jamais une nouvelle.
    #[serde(rename = "numero")]
    number: u64,
    modules: Vec<Module>,
}

#[derive(Debug, Deserialize)]
struct Module {
    sha256: String,
}

impl List {
    fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    fn digests(&self) -> BTreeSet<String> {
        let modules = self.modules.iter();
        modules.map(|one| one.sha256.to_ascii_lowercase()).collect()
    }
}

/// Texte de la liste, si AlbertOS l'a signée.
fn open(content: &[u8], trust: &Trust) -> Option<String> {
    let envelope: Envelope = serde_json::from_slice(content).ok()?;
    let proof = Proof {
        certificate: &envelope.certificate,
        signature: &envelope.signature,
    };
    // La première ligne dit à quoi sert la signature : celle d'un module n'y passe pas.
    let message = format!("albertos-signales-1\n{}", envelope.list);
    trust.vouches(&message, &proof).then_some(envelope.list)
}

/// Dernière liste reçue, gardée sur l'appareil.
#[derive(Debug)]
pub(crate) struct Reported {
    path: PathBuf,
}

impl Reported {
    pub(crate) fn new(folder: &Path) -> Self {
        Self {
            path: folder.join(FILE),
        }
    }

    fn kept(&self) -> Option<List> {
        // Contrôlée à son arrivée : un certificat échu depuis ne doit pas la faire oublier.
        List::parse(&fs::read_to_string(&self.path).ok()?)
    }

    /// Empreintes connues, sans réseau.
    pub(crate) fn digests(&self) -> BTreeSet<String> {
        self.kept()
            .map_or_else(BTreeSet::new, |list| list.digests())
    }

    /// Demande la liste au magasin `base`. Rend les empreintes si elle est plus récente.
    ///
    /// # Errors
    ///
    /// Échoue si le magasin est injoignable, si la liste n'est pas signée ou si elle ne
    /// s'enregistre pas. Celle d'avant sert toujours.
    pub(crate) async fn refresh(&self, base: &str) -> Result<Option<BTreeSet<String>>, Error> {
        let content = store::reported(base, FILE).await?;
        self.take(&content, &Trust::of_device())
    }

    fn take(&self, content: &[u8], trust: &Trust) -> Result<Option<BTreeSet<String>>, Error> {
        let text = open(content, trust);
        let Some((text, list)) = text.and_then(|text| List::parse(&text).map(|list| (text, list)))
        else {
            return Err(Error::config(tr!(
                "La liste des applications signalées n’est pas signée par AlbertOS"
            )));
        };
        if self.kept().is_some_and(|kept| kept.number >= list.number) {
            return Ok(None);
        }
        self.keep(&text).map_err(|error| {
            Error::config(tr!(
                "La liste des applications signalées ne s’enregistre pas"
            ))
            .with_source(error)
        })?;
        Ok(Some(list.digests()))
    }

    /// Écrite à côté puis renommée : une coupure laisse la précédente.
    fn keep(&self, text: &str) -> std::io::Result<()> {
        let temporary = self.path.with_extension("tmp");
        let mut file = fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::json;

    use super::*;
    use crate::signature::tests::{keys, sign_text, trust};

    #[test]
    fn une_liste_piegee_n_est_jamais_acceptee() {
        let good =
            br#"{"liste":"{\"numero\":1,\"modules\":[]}","certificat":"MIID","signature":"AAAA"}"#;
        let nobody = Trust::parse(b"");
        albertos_hostile::feed(&[good], |file| assert!(open(file, &nobody).is_none()));
    }

    fn list(number: u64, digests: &[&str]) -> String {
        let modules: Vec<_> = digests.iter().map(|one| json!({ "sha256": one })).collect();
        json!({ "numero": number, "modules": modules }).to_string()
    }

    fn served(folder: &Path, purpose: &str, list: &str) -> Vec<u8> {
        let (certificate, signature) = sign_text(folder, "modules", &format!("{purpose}\n{list}"));
        json!({ "liste": list, "certificat": certificate, "signature": signature })
            .to_string()
            .into_bytes()
    }

    #[test]
    #[ignore = "demande openssl"]
    fn seule_une_liste_signee_et_plus_recente_compte() {
        let (ours, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ours = ours.path();
        keys(ours, "creer");
        keys(ours, "modules");
        let trust = trust(ours);
        let reported = Reported::new(home.path());
        assert!(reported.digests().is_empty());

        let purpose = "albertos-signales-1";
        let first = served(ours, purpose, &list(2, &["AB", "cd"]));
        let known = BTreeSet::from(["ab".to_owned(), "cd".to_owned()]);
        assert_eq!(reported.take(&first, &trust).unwrap(), Some(known.clone()));
        assert_eq!(reported.digests(), known);
        // Rejouée, plus vieille, changée, signée pour autre chose ou pas signée.
        assert_eq!(reported.take(&first, &trust).unwrap(), None);
        let old = served(ours, purpose, &list(1, &[]));
        assert_eq!(reported.take(&old, &trust).unwrap(), None);
        let changed = String::from_utf8(first).unwrap().replace("cd", "ce");
        reported.take(changed.as_bytes(), &trust).unwrap_err();
        let other = served(ours, "albertos-module-1", &list(3, &[]));
        reported.take(&other, &trust).unwrap_err();
        let bare =
            json!({ "liste": list(3, &[]), "certificat": STANDARD.encode("x"), "signature": "" });
        reported
            .take(bare.to_string().as_bytes(), &trust)
            .unwrap_err();
        assert_eq!(reported.digests(), known);
        // Un signalement retiré par erreur se corrige par une liste plus récente.
        let empty = served(ours, purpose, &list(3, &[]));
        assert_eq!(
            reported.take(&empty, &trust).unwrap(),
            Some(BTreeSet::new())
        );
    }
}
