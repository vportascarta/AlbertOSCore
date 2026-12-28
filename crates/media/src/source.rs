//! Description d'un média.

use std::fmt;
use std::path::PathBuf;

use albertos_core::Error;
use albertos_core::reach::{Means, Reach, usual_port};
use albertos_i18n::tr;
use url::Url;

use crate::capture::Input;

/// Où prendre un média, et ce qu'il a le droit de joindre.
#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// Adresse du réseau.
    Address {
        /// `http`, `https`, `rtsp` ou `rtsps`.
        url: Url,
        /// En-têtes de plus, pour `http` et `https`.
        headers: Vec<(String, String)>,
        /// Règles de celui qui l'a donnée.
        reach: Reach,
    },
    /// Fichier de l'appareil, déjà contrôlé.
    File(PathBuf),
    /// Prise de ligne ou téléphone, par ALSA.
    Input(Input),
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // L'adresse peut porter un mot de passe ou un jeton.
        match self {
            Self::Address { url, .. } => f
                .debug_struct("Address")
                .field("scheme", &url.scheme())
                .field("host", &url.host_str())
                .finish_non_exhaustive(),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            Self::Input(input) => f.debug_tuple("Input").field(input).finish(),
        }
    }
}

impl Source {
    /// Lit une adresse et contrôle qu'elle est permise.
    ///
    /// # Errors
    ///
    /// Échoue si elle est mal écrite, d'un autre protocole, ou hors des règles.
    pub fn address(
        text: &str,
        headers: Vec<(String, String)>,
        reach: Reach,
    ) -> Result<Self, Error> {
        let url = Url::parse(text.trim())
            .map_err(|error| Error::tool(tr!("adresse invalide : {error}", error)))?;
        if usual_port(url.scheme()).is_none() || matches!(url.scheme(), "ws" | "wss") {
            let scheme = url.scheme();
            return Err(Error::tool(tr!("protocole non permis : {scheme}", scheme)));
        }
        if reach.permits(Means::Media, &url).is_none() {
            return Err(Error::tool(tr!(
                "adresse non permise pour un média : {host}",
                host = url.host_str().unwrap_or_default()
            )));
        }
        Ok(Self::Address {
            url,
            headers,
            reach,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controle_l_adresse_sans_montrer_son_mot_de_passe() {
        let reach = || Reach::new(["192.168.1.49:* media"]);
        let camera = "rtsp://moi:secret@192.168.1.49:554/stream1";
        let source = Source::address(camera, Vec::new(), reach()).unwrap();
        assert!(!format!("{source:?}").contains("secret"));
        for wrong in [
            "file:///etc/passwd",
            "ws://192.168.1.49",
            "rtsp://192.168.1.50/",
            "x",
        ] {
            Source::address(wrong, Vec::new(), reach()).unwrap_err();
        }
    }
}
