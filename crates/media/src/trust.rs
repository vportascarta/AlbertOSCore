//! Confiance dans le certificat d'une caméra.
//!
//! Aucune autorité ne signe pour un appareil de la maison. Le premier certificat vu à une
//! adresse est donc retenu, et un autre est refusé ensuite.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_core::config::write_private;
use albertos_i18n::tr;
use sha2::{Digest, Sha256};
use tokio_rustls::rustls::client::WebPkiServerVerifier;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{CryptoProvider, aws_lc_rs};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
};

/// Empreintes retenues, par adresse.
#[derive(Debug, Clone, Default)]
pub struct Known {
    inner: Arc<Mutex<BTreeMap<String, String>>>,
    file: Option<PathBuf>,
}

impl Known {
    /// Lit les empreintes de `file` ; absent ou illisible, il n'y en a aucune.
    pub fn open(file: PathBuf) -> Self {
        let read = std::fs::read_to_string(&file).ok();
        let known = read.and_then(|text| serde_json::from_str(&text).ok());
        Self {
            inner: Arc::new(Mutex::new(known.unwrap_or_default())),
            file: Some(file),
        }
    }

    /// Vrai si `print` est l'empreinte retenue pour `place`, ou la première.
    fn accept(&self, place: &str, print: &str) -> bool {
        let mut known = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(first) = known.get(place) {
            return first == print;
        }
        known.insert(place.to_owned(), print.to_owned());
        if let (Some(file), Ok(text)) = (&self.file, serde_json::to_string_pretty(&*known))
            && let Err(error) = write_private(file, text.as_bytes())
        {
            tracing::warn!(%error, "{}", tr!("empreintes des caméras non enregistrées"));
        }
        true
    }
}

/// Réglages TLS vers `place` : une adresse de la maison est reconnue par son empreinte,
/// une adresse d'Internet par une autorité.
pub fn client(known: &Known, place: &str, home: bool) -> Result<ClientConfig, Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()?;
    if home {
        let verifier = Arc::new(Print {
            known: known.clone(),
            place: place.to_owned(),
            provider,
        });
        let builder = builder
            .dangerous()
            .with_custom_certificate_verifier(verifier);
        return Ok(builder.with_no_client_auth());
    }
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|error| Error::General(error.to_string()))?;
    Ok(builder.with_webpki_verifier(verifier).with_no_client_auth())
}

#[derive(Debug)]
struct Print {
    known: Known,
    place: String,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Print {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let mut print = String::with_capacity(64);
        for byte in Sha256::digest(end_entity) {
            // Écrire dans une chaîne n'échoue pas.
            let _ = write!(print, "{byte:02x}");
        }
        if self.known.accept(&self.place, &print) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        tokio_rustls::rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        tokio_rustls::rustls::crypto::verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retient_le_premier_certificat() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("cameras.json");
        let known = Known::open(file.clone());
        assert!(known.accept("camera:322", "aa"));
        assert!(known.accept("camera:322", "aa"));
        assert!(!known.accept("camera:322", "bb"));
        // Et s'en souvient après un redémarrage.
        assert!(!Known::open(file).accept("camera:322", "bb"));
    }
}
