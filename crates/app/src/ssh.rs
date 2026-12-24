//! Clés publiques autorisées à ouvrir une session SSH.

use albertos_core::Error;
use albertos_i18n::tr;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

const KINDS: [&str; 5] = [
    "ssh-ed25519",
    "ssh-rsa",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
];

/// Lit une clé par ligne et les rend sous leur forme la plus simple.
///
/// Rien d'autre qu'une clé ne passe : une option comme `command=` changerait ce que
/// le serveur fait de la session.
///
/// # Errors
///
/// Échoue à la première ligne qui n'est pas une clé publique.
pub fn read_keys(text: &str) -> Result<Vec<String>, Error> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines
        .map(|line| {
            let mut words = line.split_whitespace();
            let (kind, key) = (words.next()?, words.next()?);
            let kind = KINDS.into_iter().find(|known| *known == kind)?;
            let content = BASE64_STANDARD.decode(key).ok()?;
            // La clé répète son type, précédé de sa longueur.
            let named = content.get(4..4 + kind.len()) == Some(kind.as_bytes());
            named.then(|| format!("{kind} {key}"))
        })
        .collect::<Option<Vec<String>>>()
        .ok_or_else(|| {
            Error::config(tr!(
                "Colle une clé publique SSH par ligne, comme « ssh-ed25519 AAAA… »"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";

    #[test]
    fn ne_garde_que_des_cles() {
        let keys = read_keys(&format!("\n{KEY} moi@poste\n")).unwrap();
        assert_eq!(keys, [KEY]);
        assert_eq!(read_keys(" \n").unwrap(), Vec::<String>::new());
        for wrong in [
            format!("command=\"sh\" {KEY}"),
            "ssh-ed25519 AAAA".to_owned(),
            KEY.replace("ssh-ed25519", "ssh-rsa"),
            "-----BEGIN OPENSSH PRIVATE KEY-----".to_owned(),
        ] {
            read_keys(&wrong).unwrap_err();
        }
    }
}
