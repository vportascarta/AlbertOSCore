//! Clé d'`OpenRouter`, obtenue en s'y connectant : rien à copier ni à taper.
//!
//! Son échange n'est pas celui d'OAuth : le code donne une clé d'API, qui ne se renouvelle pas.
//! Le reste est pareil : la preuve reste ici, et seul le navigateur qui a commencé peut finir.

use albertos_core::Error;
use albertos_core::config::Secret;
use albertos_i18n::tr;
use aws_lc_rs::digest;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::header::CONTENT_TYPE;
use serde_json::json;
use tokio::time::Instant;
use url::Url;

use crate::accounts::{Accounts, MAX_OPEN, OPEN, lock, place, random, read, silent};

/// Page où la personne accepte, ou crée d'abord son compte.
const PAGE: &str = "https://openrouter.ai/auth";
/// Où le code s'échange contre une clé.
const KEYS: &str = "https://openrouter.ai/api/v1/auth/keys";
/// Plafond proposé pour la clé, en dollars américains. La personne peut le changer là-bas.
const LIMIT: &str = "10";

/// Connexion commencée, qui attend son code.
#[derive(Debug)]
pub(crate) struct Opened {
    state: String,
    owner: String,
    verifier: Secret,
    until: Instant,
}

impl Accounts {
    /// Commence une connexion à `OpenRouter` depuis la page `base` de l'appareil, et rend
    /// l'adresse à ouvrir. `name` nommera la clé ; `owner` désigne le navigateur.
    ///
    /// # Errors
    ///
    /// Échoue si aucune adresse de site n'est réglée : le retour passe par lui.
    pub fn begin_model(&self, base: &str, name: &str, owner: &str) -> Result<String, Error> {
        let landing = self.landing()?;
        let verifier = Secret::new(random()?);
        let state = format!("{}.{}", URL_SAFE_NO_PAD.encode(base), random()?);
        let proof = digest::digest(&digest::SHA256, verifier.reveal().as_bytes());
        let mut url = place(PAGE)?;
        url.query_pairs_mut()
            .append_pair("callback_url", &landing)
            .append_pair("state", &state)
            .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(proof))
            .append_pair("code_challenge_method", "S256")
            .append_pair("key_label", name)
            .append_pair("limit", LIMIT);
        let mut opened = lock(&self.inner.models);
        opened.retain(|one| one.until > Instant::now() && one.owner != owner);
        if opened.len() >= MAX_OPEN {
            opened.remove(0);
        }
        opened.push(Opened {
            state,
            owner: owner.to_owned(),
            verifier,
            until: Instant::now() + OPEN,
        });
        Ok(url.into())
    }

    /// Termine cette connexion et rend la clé ; rien si `state` n'est pas celui d'`OpenRouter`.
    ///
    /// # Errors
    ///
    /// Échoue si le service refuse ou ne répond pas.
    pub async fn finish_model(
        &self,
        state: &str,
        code: &str,
        owner: &str,
    ) -> Result<Option<Secret>, Error> {
        self.exchange(&place(KEYS)?, state, code, owner).await
    }

    async fn exchange(
        &self,
        keys: &Url,
        state: &str,
        code: &str,
        owner: &str,
    ) -> Result<Option<Secret>, Error> {
        let opened = {
            let mut all = lock(&self.inner.models);
            all.retain(|one| one.until > Instant::now());
            let place = all
                .iter()
                .position(|one| one.state == state && one.owner == owner);
            place.map(|place| all.remove(place))
        };
        let Some(opened) = opened else {
            return Ok(None);
        };
        let body = json!({
            "code": code,
            "code_verifier": opened.verifier.reveal(),
            "code_challenge_method": "S256",
        });
        let sent = self
            .inner
            .http
            .post(keys.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await;
        let (status, answer) = read(sent.map_err(silent)?).await?;
        match answer["key"].as_str() {
            Some(key) if status == 200 && !key.is_empty() => Ok(Some(Secret::new(key))),
            _ => {
                // Le reste de la réponse peut citer le compte.
                tracing::warn!(status, "{}", tr!("compte en ligne : échange refusé"));
                Err(Error::tool(tr!("Le service a refusé ce compte")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use albertos_core::config::Config;
    use albertos_core::vault::Vault;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    const HERE: &str = "https://192.168.1.20:8443";

    fn accounts(folder: &tempfile::TempDir) -> Accounts {
        let mut config = Config::default();
        config.update.url = "https://maj.exemple.ca/".to_owned();
        Accounts::new(Vault::open(folder.path()).unwrap(), &config).unwrap()
    }

    /// Répond une fois, et rend ce qui a été demandé.
    async fn service(status: &str, body: &str) -> (Url, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let answer = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let served = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut asked = Vec::new();
            while !asked.ends_with(b"}") {
                let mut part = [0; 1024];
                let length = stream.read(&mut part).await.unwrap();
                asked.extend_from_slice(&part[..length]);
            }
            stream.write_all(answer.as_bytes()).await.unwrap();
            String::from_utf8(asked).unwrap()
        });
        (url, served)
    }

    fn query(url: &str, name: &str) -> String {
        let url = Url::parse(url).unwrap();
        let mut pairs = url.query_pairs();
        pairs.find(|(key, _)| key == name).unwrap().1.into_owned()
    }

    #[tokio::test]
    async fn la_cle_ne_va_qu_au_navigateur_qui_a_commence() {
        let folder = tempfile::tempdir().unwrap();
        let accounts = accounts(&folder);
        let page = accounts.begin_model(HERE, "Cuisine", "téléphone").unwrap();
        assert!(page.starts_with(PAGE));
        assert_eq!(
            query(&page, "callback_url"),
            "https://maj.exemple.ca/compte.html"
        );
        // La page du site lit l'appareil au début de cette valeur.
        let state = query(&page, "state");
        let device = URL_SAFE_NO_PAD.decode(state.split('.').next().unwrap());
        assert_eq!(device.unwrap(), HERE.as_bytes());

        let (url, served) = service("200 OK", r#"{"key":"sk-or-essai"}"#).await;
        let stranger = accounts.exchange(&url, &state, "code", "pirate").await;
        assert_eq!(stranger.unwrap(), None);
        let key = accounts.exchange(&url, &state, "code", "téléphone").await;
        assert_eq!(key.unwrap(), Some(Secret::new("sk-or-essai")));
        // Le service reçoit la preuve qui répond à la page ouverte.
        let asked = served.await.unwrap();
        let body: serde_json::Value =
            serde_json::from_str(asked.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let proof = digest::digest(
            &digest::SHA256,
            body["code_verifier"].as_str().unwrap().as_bytes(),
        );
        assert_eq!(
            query(&page, "code_challenge"),
            URL_SAFE_NO_PAD.encode(proof)
        );
        // Un code ne sert qu'une fois.
        let again = accounts.exchange(&url, &state, "code", "téléphone").await;
        assert_eq!(again.unwrap(), None);
    }

    #[tokio::test]
    async fn un_refus_se_dit() {
        let folder = tempfile::tempdir().unwrap();
        let accounts = accounts(&folder);
        let page = accounts.begin_model(HERE, "Cuisine", "téléphone").unwrap();
        let (url, _served) = service("403 Forbidden", r#"{"error":"non"}"#).await;
        let state = query(&page, "state");
        let refused = accounts.exchange(&url, &state, "code", "téléphone").await;
        refused.unwrap_err();
    }
}
