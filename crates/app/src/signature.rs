//! Signature des modules du magasin.
//!
//! L'appareil ne fait confiance qu'à l'autorité d'AlbertOS, celle des mises à jour du
//! système. Elle délivre un certificat réservé aux modules : RAUC le refuse, et celui du
//! système ne signe pas de module.

use std::fs;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, CertificateRevocationListDer, UnixTime};
use webpki::aws_lc_rs::{ED25519, RSA_PKCS1_2048_8192_SHA256};
use webpki::{
    CertRevocationList, EndEntityCert, KeyUsage, OwnedCertRevocationList, RevocationOptionsBuilder,
    anchor_from_trusted_cert,
};

/// Autorité et clés révoquées, inscrites dans l'image du système et lues aussi par RAUC.
const TRUST: &str = "/etc/rauc/ota.pem";
/// Usage que l'autorité donne au certificat des modules, et à lui seul :
/// `2.25.207615764452607856608645466808154676648`, le même que dans `scripts/gen-keys.sh`.
const FOR_MODULES: &[u8] = &[
    0x69, 0x82, 0xb8, 0xb1, 0xab, 0xdf, 0xc4, 0xdd, 0xaa, 0x99, 0xf5, 0x8c, 0x8d, 0xf3, 0xbf, 0x9b,
    0xce, 0xf5, 0xbb, 0x28,
];

/// Ce que l'appareil sait de l'autorité d'AlbertOS.
#[derive(Debug, Default)]
pub struct Trust {
    authority: Option<CertificateDer<'static>>,
    revoked: Vec<OwnedCertRevocationList>,
}

impl Trust {
    /// Autorité de cet appareil ; hors de l'image, il n'y en a pas et rien n'est signé.
    #[must_use]
    pub fn of_device() -> Self {
        Self::parse(&fs::read(TRUST).unwrap_or_default())
    }

    pub(crate) fn parse(pem: &[u8]) -> Self {
        Self {
            authority: CertificateDer::from_pem_slice(pem).ok(),
            revoked: CertificateRevocationListDer::pem_slice_iter(pem)
                .filter_map(|list| OwnedCertRevocationList::from_der(&list.ok()?).ok())
                .collect(),
        }
    }

    /// Vrai si `proof` montre qu'AlbertOS a signé ce fichier. Au moindre doute, non : le
    /// module s'installe quand même, mais à la main.
    #[must_use]
    pub fn accepts(&self, file: &Signed<'_>, proof: &Proof<'_>) -> bool {
        self.vouches(&file.message(), proof)
    }

    /// Vrai si la clé des modules a signé `message`, dont la première ligne dit l'usage.
    pub(crate) fn vouches(&self, message: &str, proof: &Proof<'_>) -> bool {
        self.check(message, proof).is_some()
    }

    fn check(&self, message: &str, proof: &Proof<'_>) -> Option<()> {
        let anchor = anchor_from_trusted_cert(self.authority.as_ref()?).ok()?;
        let certificate = CertificateDer::from(STANDARD.decode(proof.certificate).ok()?);
        let signature = STANDARD.decode(proof.signature).ok()?;
        let signer = EndEntityCert::try_from(&certificate).ok()?;
        let lists: Vec<CertRevocationList<'_>> =
            self.revoked.iter().cloned().map(Into::into).collect();
        let lists: Vec<&CertRevocationList<'_>> = lists.iter().collect();
        // Sans liste des clés révoquées, on ne sait rien : c'est un refus.
        let revocation = RevocationOptionsBuilder::new(&lists).ok()?.build();
        signer
            .verify_for_usage(
                &[RSA_PKCS1_2048_8192_SHA256],
                &[anchor],
                &[],
                UnixTime::now(),
                KeyUsage::required(FOR_MODULES),
                Some(revocation),
                None,
            )
            .ok()?;
        signer
            .verify_signature(ED25519, message.as_bytes(), &signature)
            .ok()
    }
}

/// Preuve jointe à la fiche d'un module, en base64.
#[derive(Debug, Clone, Copy)]
pub struct Proof<'a> {
    /// Certificat que l'autorité a délivré pour les modules.
    pub certificate: &'a str,
    /// Signature Ed25519 de [`Signed`].
    pub signature: &'a str,
}

/// Ce que signe la clé : rien d'autre dans une fiche du magasin n'est garanti.
#[derive(Debug, Clone, Copy)]
pub struct Signed<'a> {
    /// Identifiant du module.
    pub id: &'a str,
    /// Sa version : une vieille version signée ne peut pas passer pour une nouvelle.
    pub version: &'a str,
    /// Contrat qu'il suit.
    pub contract: &'a str,
    /// Empreinte SHA-256 du fichier, en hexadécimal minuscule.
    pub sha256: &'a str,
}

impl Signed<'_> {
    /// Une ligne par champ, comme l'écrit `scripts/fiche.py` d'`AlbertOSModules`. La
    /// première dit à quoi sert la signature.
    fn message(&self) -> String {
        format!(
            "albertos-module-1\n{}\n{}\n{}\n{}\n",
            self.id, self.version, self.contract, self.sha256
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::*;

    const FILE: Signed<'_> = Signed {
        id: "a.meteo",
        version: "0.2.0",
        contract: "1.0.0-beta.1",
        sha256: "ba7816bf",
    };

    /// Lance le vrai script des clés dans `folder`.
    pub(crate) fn keys(folder: &Path, action: &str) {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/gen-keys.sh");
        let done = Command::new(script)
            .arg(action)
            .env("ALBERTOS_KEYS", folder)
            .env("ALBERTOS_CA_PASS", "essai")
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{action} : {errors}");
    }

    pub(crate) fn trust(folder: &Path) -> Trust {
        let mut pem = fs::read(folder.join("ca.cert.pem")).unwrap();
        pem.extend(fs::read(folder.join("crl.pem")).unwrap());
        Trust::parse(&pem)
    }

    /// Certificat `name` et signature de `file` par sa clé.
    fn sign(folder: &Path, name: &str, file: &Signed<'_>) -> (String, String) {
        sign_text(folder, name, &file.message())
    }

    pub(crate) fn sign_text(folder: &Path, name: &str, text: &str) -> (String, String) {
        let message = folder.join("message");
        fs::write(&message, text).unwrap();
        let done = Command::new("openssl")
            .args(["pkeyutl", "-sign", "-rawin", "-inkey"])
            .arg(folder.join(format!("{name}.key.pem")))
            .arg("-in")
            .arg(&message)
            .output()
            .unwrap();
        let certificate = CertificateDer::from_pem_file(folder.join(format!("{name}.cert.pem")));
        (
            STANDARD.encode(certificate.unwrap()),
            STANDARD.encode(done.stdout),
        )
    }

    fn proof((certificate, signature): &(String, String)) -> Proof<'_> {
        Proof {
            certificate,
            signature,
        }
    }

    #[test]
    fn sans_autorite_rien_n_est_signe() {
        let empty = Proof {
            certificate: "",
            signature: "",
        };
        assert!(!Trust::default().accepts(&FILE, &empty));
        assert!(!Trust::parse(b"abime").accepts(&FILE, &empty));
    }

    #[test]
    #[ignore = "demande openssl"]
    fn n_accepte_que_le_certificat_des_modules_de_son_autorite() {
        let (ours, theirs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ours, theirs) = (ours.path(), theirs.path());
        for folder in [ours, theirs] {
            keys(folder, "creer");
            keys(folder, "modules");
        }
        let device = trust(ours);
        let good = sign(ours, "modules", &FILE);
        assert!(device.accepts(&FILE, &proof(&good)));

        // Chaque champ compte.
        for changed in [
            Signed {
                id: "a.autre",
                ..FILE
            },
            Signed {
                version: "9.0.0",
                ..FILE
            },
            Signed {
                contract: "1.0.0",
                ..FILE
            },
            Signed {
                sha256: "00",
                ..FILE
            },
        ] {
            assert!(!device.accepts(&changed, &proof(&good)), "{changed:?}");
        }
        // Une autre autorité, la clé du système, un certificat emprunté ou une preuve abîmée.
        assert!(!device.accepts(&FILE, &proof(&sign(theirs, "modules", &FILE))));
        assert!(!device.accepts(&FILE, &proof(&sign(ours, "ota", &FILE))));
        let borrowed = (good.0.clone(), sign(theirs, "modules", &FILE).1);
        assert!(!device.accepts(&FILE, &proof(&borrowed)));
        for broken in ["", "pas du base64", "AAAA"] {
            assert!(!device.accepts(&FILE, &proof(&(good.0.clone(), broken.to_owned()))));
            assert!(!device.accepts(&FILE, &proof(&(broken.to_owned(), good.1.clone()))));
        }
        // Sans la liste des clés révoquées, rien n'est sûr.
        let alone = Trust::parse(&fs::read(ours.join("ca.cert.pem")).unwrap());
        assert!(!alone.accepts(&FILE, &proof(&good)));

        // Révoquée, la clé ne vaut plus rien pour un appareil à jour ; la suivante marche.
        keys(ours, "renouveler-modules");
        let device = trust(ours);
        assert!(!device.accepts(&FILE, &proof(&good)));
        assert!(device.accepts(&FILE, &proof(&sign(ours, "modules", &FILE))));
    }
}
