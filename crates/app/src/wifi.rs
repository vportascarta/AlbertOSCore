//! Réseaux Wi-Fi vus par `iwd`, que le service privilégié interroge pour nous.

use serde_json::Value;

use crate::helper::Report;

/// Réseau à portée.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Network {
    /// Nom diffusé.
    pub name: String,
    /// Chemin D-Bus du réseau.
    pub path: String,
    /// Force du signal, de 0 à 4.
    pub signal: i32,
    /// Vrai s'il demande un mot de passe.
    pub secured: bool,
    /// Vrai si l'appareil en a déjà le mot de passe.
    pub known: bool,
    /// Vrai si l'appareil s'en sert.
    pub connected: bool,
}

/// Lit les réseaux dans les réponses JSON de `busctl`, du plus fort au plus faible.
#[must_use]
pub fn networks(report: &Report) -> Vec<Network> {
    let parse = |key: &str| serde_json::from_str::<Value>(report.get(key)).unwrap_or_default();
    let (ordered, objects) = (parse("ordered"), parse("objects"));
    let listed = ordered["data"][0].as_array().cloned().unwrap_or_default();
    listed
        .iter()
        .filter_map(|entry| {
            let (path, strength) = (entry[0].as_str()?, entry[1].as_i64()?);
            let network = &objects["data"][0][path]["net.connman.iwd.Network"];
            let kind = network["Type"]["data"].as_str()?;
            // Les réseaux d'entreprise demandent un compte : pas depuis cet écran.
            if kind == "8021x" {
                return None;
            }
            let name = network["Name"]["data"].as_str()?;
            Some(Network {
                name: name.replace(char::is_control, "?"),
                path: path.to_owned(),
                // En centièmes de dBm.
                signal: match strength {
                    -5_500.. => 4,
                    -6_500.. => 3,
                    -7_500.. => 2,
                    -8_500.. => 1,
                    _ => 0,
                },
                secured: kind != "open",
                known: network["KnownNetwork"].is_object(),
                connected: network["Connected"]["data"] == true,
            })
        })
        .collect()
}

/// Vérifie un mot de passe WPA et l'écrit comme `iwd` l'attend dans son fichier.
#[must_use]
pub fn passphrase(text: &str) -> Option<String> {
    let valid =
        (8..=63).contains(&text.len()) && text.bytes().all(|byte| (32..127).contains(&byte));
    valid.then(|| {
        let escaped = text.replace('\\', "\\\\");
        // Une espace en tête serait ignorée à la lecture.
        match escaped.strip_prefix(' ') {
            Some(rest) => format!("\\s{rest}"),
            None => escaped,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helper::Helper;

    #[test]
    fn lit_les_reseaux() {
        let folder = tempfile::tempdir().unwrap();
        let ordered = r#"{"type":"a(on)","data":[[["/a",-4200],["/b",-8000],["/c",-5000]]]}"#;
        let network = |name: &str, kind: &str, rest: &str| {
            format!(
                r#"{{"net.connman.iwd.Network":{{"Name":{{"type":"s","data":"{name}"}},"Type":{{"type":"s","data":"{kind}"}},"Connected":{{"type":"b","data":false}}{rest}}}}}"#
            )
        };
        let objects = format!(
            r#"{{"type":"a","data":[{{"/a":{},"/b":{},"/c":{}}}]}}"#,
            network(
                "Maison",
                "psk",
                r#","KnownNetwork":{"type":"o","data":"/k"}"#
            ),
            network("Café", "open", ""),
            network("Bureau", "8021x", "")
        );
        let report = format!("step=idle\nordered={ordered}\nobjects={objects}\n");
        std::fs::write(folder.path().join("wifi"), report).unwrap();
        let found = networks(&Helper::new(folder.path()).read("wifi"));
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].name.as_str(), found[0].signal), ("Maison", 4));
        assert!(found[0].secured && found[0].known && !found[1].secured);
        assert_eq!(found[1].signal, 1);
        assert_eq!(networks(&Report::default()), []);
    }

    #[test]
    fn ecrit_un_mot_de_passe_sans_l_abimer() {
        assert_eq!(passphrase("motdepasse").unwrap(), "motdepasse");
        assert_eq!(passphrase(r" a\b 1234").unwrap(), r"\sa\\b 1234");
        for wrong in ["court", "accentué", "deux\nlignes1", &"x".repeat(64)] {
            assert!(passphrase(wrong).is_none(), "{wrong}");
        }
    }
}
