//! Comptes ouverts sur la page de leur service, par OAuth et `OpenID Connect`.
//!
//! La personne se connecte dans son navigateur, chez le service. AlbertOS ne reçoit qu'un code,
//! qu'il échange contre des jetons avec une preuve restée ici (PKCE). Le jeton de
//! renouvellement va dans le [coffre](albertos_core::vault) ; ceux d'accès, courts, restent en
//! mémoire, un par ensemble de droits : un module n'obtient que ceux qui lui sont permis.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::{Config, OpenId, Secret};
use albertos_core::reach::is_public;
use albertos_core::vault::{Content, Credential, Kind, Need, Vault};
use albertos_i18n::tr;
use aws_lc_rs::digest;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Client;
use reqwest::header::CONTENT_TYPE;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;
use url::{Host, Url};

use crate::openrouter::Opened;

/// Nom de Microsoft dans ce que demande un module.
const MICROSOFT: &str = "microsoft";
/// `common` accepte un compte personnel comme un compte de travail.
const MICROSOFT_ISSUER: &str = "https://login.microsoftonline.com/common/v2.0";
/// Où un jeton de Microsoft peut partir : la personne ne sait pas forcément les reconnaître.
const MICROSOFT_HOSTS: [&str; 3] = [
    "graph.microsoft.com",
    "outlook.office.com",
    "outlook.office365.com",
];
/// Page du site qui renvoie le navigateur vers l'appareil.
const RETURN: &str = "compte.html";
/// Même rôle, sur l'appareil.
const LANDING: &str = "/compte";
/// Droits d'identité, demandés en plus de ceux du module.
const IDENTITY: [&str; 4] = ["openid", "profile", "email", "offline_access"];

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER: usize = 1024 * 1024;
/// Temps donné pour se connecter chez le service.
pub(crate) const OPEN: Duration = Duration::from_mins(10);
pub(crate) const MAX_OPEN: usize = 8;
/// Un jeton est renouvelé avant sa fin : la requête qui le porte doit avoir le temps d'arriver.
const MARGIN: Duration = Duration::from_mins(1);
/// Durée d'un jeton dont le service ne dit rien.
const USUAL: u64 = 3600;

/// Pourquoi un jeton manque.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lapse {
    /// Il faut se reconnecter.
    Expired,
    /// Le service ne répond pas, ou mal : réessayer plus tard.
    Failed(String),
}

/// Ce que la personne veut relier.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Asking {
    /// Module qui attend ce compte ; vide pour une simple reconnexion.
    pub module: String,
    /// Nom de son besoin.
    pub need: String,
    /// Compte déjà gardé, à reconnecter ou à élargir.
    pub credential: String,
    /// Vrai pour relier `OpenRouter` au modèle de langage ; le reste est alors vide.
    pub model: bool,
    /// À qui sera le compte ; vide pour la maison. Jamais lu d'une demande.
    #[serde(skip)]
    pub person: String,
}

/// Compte relié.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    /// Son numéro dans le coffre.
    pub credential: String,
    /// Ce qui avait été demandé.
    pub asking: Asking,
}

#[derive(Debug, Clone)]
struct Service {
    name: String,
    issuer: String,
    client: String,
    secret: Secret,
}

#[derive(Debug, Clone, Deserialize)]
struct Metadata {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    revocation_endpoint: String,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: Secret,
    #[serde(default)]
    refresh_token: Secret,
    #[serde(default)]
    id_token: Secret,
    #[serde(default)]
    expires_in: Option<Value>,
    #[serde(default)]
    scope: Option<String>,
}

/// Ce que le coffre garde d'un compte, écrit en JSON à la place du mot de passe.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    refresh: Secret,
    /// Numéro du compte chez le service, pour ne pas le confondre avec un autre.
    subject: String,
}

struct Pending {
    state: String,
    /// Navigateur qui a commencé : lui seul peut finir.
    owner: String,
    verifier: Secret,
    nonce: String,
    landing: String,
    service: Service,
    scopes: Vec<String>,
    asking: Asking,
    until: Instant,
}

struct Pass {
    token: Secret,
    since: Instant,
    until: Instant,
}

#[derive(Default)]
struct Settings {
    microsoft: String,
    server: OpenId,
    /// Adresse du site, sans laquelle un service public ne peut pas renvoyer ici.
    site: String,
}

/// Prévient qu'un compte est à reconnecter.
type Lost = Box<dyn Fn(&Credential) + Send + Sync>;

pub(crate) struct Inner {
    vault: Vault,
    pub(crate) http: Client,
    settings: Mutex<Settings>,
    pending: Mutex<Vec<Pending>>,
    /// Connexions à `OpenRouter`.
    pub(crate) models: Mutex<Vec<Opened>>,
    /// Jetons d'accès, par compte et par droits.
    passes: Mutex<BTreeMap<(String, Vec<String>), Pass>>,
    /// Un renouvellement à la fois : beaucoup de services n'acceptent chaque jeton qu'une fois.
    turn: tokio::sync::Mutex<()>,
    lost: OnceLock<Lost>,
}

/// Comptes en ligne. Les clones désignent les mêmes.
#[derive(Clone)]
pub struct Accounts {
    pub(crate) inner: Arc<Inner>,
}

impl fmt::Debug for Accounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Accounts").finish_non_exhaustive()
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn random() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::tool(tr!("aléa indisponible")).with_source(error.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Vrai pour une adresse de la maison : elle peut se passer de certificat, et revenir droit ici.
fn is_house(url: &Url) -> bool {
    let of_house = |address: IpAddr| !is_public(address);
    match url.host() {
        Some(Host::Ipv4(address)) => of_house(address.into()),
        Some(Host::Ipv6(address)) => of_house(address.into()),
        Some(Host::Domain(name)) => {
            let ends = [".local", ".lan", ".home.arpa", ".internal", ".localhost"];
            name == "localhost" || ends.iter().any(|end| name.ends_with(end))
        }
        None => false,
    }
}

/// Adresse d'un service : chiffrée, sauf si elle reste dans la maison.
pub(crate) fn place(text: &str) -> Result<Url, Error> {
    let wrong = || {
        Error::config(tr!(
            "adresse de service refusée : {address}",
            address = text
        ))
    };
    let url = Url::parse(text).map_err(|error| wrong().with_source(error))?;
    let bare = url.username().is_empty() && url.password().is_none();
    match url.scheme() {
        "https" if bare => Ok(url),
        "http" if bare && is_house(&url) => Ok(url),
        _ => Err(wrong()),
    }
}

pub(crate) fn silent(error: reqwest::Error) -> Error {
    Error::tool(tr!("Le service du compte ne répond pas")).with_source(error.without_url())
}

/// Lit une réponse JSON, avec son statut.
pub(crate) async fn read(response: reqwest::Response) -> Result<(u16, Value), Error> {
    let status = response.status().as_u16();
    let mut response = response;
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(silent)? {
        if body.len() + part.len() > MAX_ANSWER {
            return Err(garbled());
        }
        body.extend_from_slice(&part);
    }
    // L'erreur de serde pourrait citer un jeton.
    let value = serde_json::from_slice(&body).map_err(|_may_quote| garbled())?;
    Ok((status, value))
}

fn garbled() -> Error {
    Error::tool(tr!("réponse illisible du service du compte"))
}

fn form(fields: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}

/// Droits voulus par un module, sans ceux d'identité ni doublon.
fn wanted<'a>(scopes: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let scopes = scopes.into_iter().map(|scope| scope.trim());
    let scopes = scopes.filter(|scope| !scope.is_empty() && !IDENTITY.contains(scope));
    let unique: BTreeSet<&str> = scopes.collect();
    unique.into_iter().map(str::to_owned).collect()
}

/// Vrai si `granted` donne `scope`. Microsoft rend « Mail.Read » avec l'adresse devant.
fn gives(granted: &str, scope: &str) -> bool {
    granted.split_whitespace().any(|one| {
        let short = one.rsplit('/').next().unwrap_or(one);
        one.eq_ignore_ascii_case(scope) || short.eq_ignore_ascii_case(scope)
    })
}

/// Contenu d'un jeton d'identité. Il vient du service lui-même, par une connexion chiffrée :
/// la norme dispense alors de contrôler sa signature.
fn claims(token: &Secret) -> Option<Value> {
    let body = token.reveal().split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(body.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn is_for(claims: &Value, client: &str) -> bool {
    match &claims["aud"] {
        Value::String(one) => one == client,
        Value::Array(all) => all.iter().any(|one| one == client),
        _ => false,
    }
}

impl Accounts {
    /// Prépare les comptes gardés dans `vault`.
    ///
    /// # Errors
    ///
    /// Échoue si le client web ne peut pas démarrer.
    pub fn new(vault: Vault, config: &Config) -> Result<Self, Error> {
        // Une redirection emporterait un code ou un jeton ailleurs.
        let http = Client::builder()
            .redirect(Policy::none())
            .timeout(TIMEOUT)
            .user_agent(albertos_core::USER_AGENT)
            .build()
            .map_err(silent)?;
        let accounts = Self {
            inner: Arc::new(Inner {
                vault,
                http,
                settings: Mutex::default(),
                pending: Mutex::default(),
                models: Mutex::default(),
                passes: Mutex::default(),
                turn: tokio::sync::Mutex::default(),
                lost: OnceLock::new(),
            }),
        };
        accounts.set_config(config);
        Ok(accounts)
    }

    /// Prend les services réglés dans `config`.
    pub fn set_config(&self, config: &Config) {
        *lock(&self.inner.settings) = Settings {
            microsoft: config.accounts.microsoft.trim().to_owned(),
            server: config.accounts.server.clone(),
            site: config.update.url.trim().to_owned(),
        };
    }

    /// Dit quoi faire quand un compte est à reconnecter.
    pub(crate) fn on_lost(&self, tell: impl Fn(&Credential) + Send + Sync + 'static) {
        drop(self.inner.lost.set(Box::new(tell)));
    }

    /// Service que nomme un module, s'il est réglé.
    fn service(&self, name: &str) -> Result<Service, Error> {
        let settings = lock(&self.inner.settings);
        let name = name.trim();
        if name.eq_ignore_ascii_case(MICROSOFT) {
            if settings.microsoft.is_empty() {
                return Err(Error::config(tr!(
                    "Indique d’abord le numéro d’application Microsoft, dans Identifiants"
                )));
            }
            return Ok(Service {
                name: MICROSOFT.to_owned(),
                issuer: MICROSOFT_ISSUER.to_owned(),
                client: settings.microsoft.clone(),
                secret: Secret::default(),
            });
        }
        let server = &settings.server;
        if server.issuer.is_empty()
            || server.client.is_empty()
            || !server.name.trim().eq_ignore_ascii_case(name)
        {
            return Err(Error::config(tr!(
                "Le service « {name} » n’est pas réglé, dans Identifiants",
                name
            )));
        }
        Ok(Service {
            name: server.name.trim().to_owned(),
            issuer: server.issuer.trim().trim_end_matches('/').to_owned(),
            client: server.client.trim().to_owned(),
            secret: server.secret.clone(),
        })
    }

    /// Vrai si un jeton de ce service peut partir vers toutes ces adresses.
    pub(crate) fn accepts(need: &Need) -> bool {
        !need.service.trim().eq_ignore_ascii_case(MICROSOFT)
            || need
                .hosts
                .iter()
                .all(|host| MICROSOFT_HOSTS.contains(&host.as_str()))
    }

    /// Page du site où un service public renvoie le navigateur.
    pub(crate) fn landing(&self) -> Result<String, Error> {
        let site = lock(&self.inner.settings).site.clone();
        let site = Url::parse(&site).and_then(|site| site.join(RETURN));
        let missing =
            |error| Error::config(tr!("aucune adresse de site réglée")).with_source(error);
        Ok(site.map_err(missing)?.to_string())
    }

    async fn discover(&self, service: &Service) -> Result<Metadata, Error> {
        let address = format!("{}/.well-known/openid-configuration", service.issuer);
        let sent = self.inner.http.get(place(&address)?).send().await;
        let (status, value) = read(sent.map_err(silent)?).await?;
        let found: Metadata = serde_json::from_value(value).map_err(|_unreadable| garbled())?;
        // Microsoft y écrit « {tenantid} » : son adresse est fixée ici.
        let same = found.issuer.trim_end_matches('/') == service.issuer;
        if status != 200 || !same && service.name != MICROSOFT {
            return Err(garbled());
        }
        for address in [&found.authorization_endpoint, &found.token_endpoint] {
            place(address)?;
        }
        Ok(found)
    }

    /// Commence une connexion depuis la page `base` de l'appareil, et rend l'adresse du service
    /// à ouvrir. `need` est ce que le module attend ; `owner` désigne le navigateur.
    ///
    /// # Errors
    ///
    /// Échoue si le service n'est pas réglé ou ne répond pas.
    pub async fn begin(
        &self,
        asking: Asking,
        need: Option<&Need>,
        base: &str,
        owner: &str,
    ) -> Result<String, Error> {
        let known = if asking.credential.is_empty() {
            None
        } else {
            Some(self.inner.vault.read(&asking.credential)?.0)
        };
        let name = need.map(|need| need.service.as_str());
        let name = name.or_else(|| known.as_ref().map(|known| known.service.as_str()));
        let service = self.service(name.unwrap_or_default())?;
        let old = known.iter().flat_map(|known| &known.scopes);
        let scopes = wanted(old.chain(need.iter().flat_map(|need| &need.scopes)));
        let metadata = self.discover(&service).await?;
        let mut url = place(&metadata.authorization_endpoint)?;
        let landing = if is_house(&place(&service.issuer)?) {
            format!("{base}{LANDING}")
        } else {
            self.landing()?
        };
        let (verifier, nonce) = (Secret::new(random()?), random()?);
        // La page du site y lit où renvoyer ; le reste est à deviner.
        let state = format!("{}.{}", URL_SAFE_NO_PAD.encode(base), random()?);
        let proof = digest::digest(&digest::SHA256, verifier.reveal().as_bytes());
        let supported = &metadata.scopes_supported;
        let identity = IDENTITY.into_iter().filter(|scope| {
            supported.is_empty() || *scope == "openid" || supported.iter().any(|one| one == scope)
        });
        let all: Vec<&str> = identity.chain(scopes.iter().map(String::as_str)).collect();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &service.client)
            .append_pair("redirect_uri", &landing)
            .append_pair("scope", &all.join(" "))
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(proof))
            .append_pair("code_challenge_method", "S256");
        if let Some(known) = &known {
            url.query_pairs_mut()
                .append_pair("login_hint", &known.label);
        } else {
            // Sinon, le navigateur reprendrait sans rien dire le compte déjà ouvert.
            url.query_pairs_mut()
                .append_pair("prompt", "select_account");
        }
        let mut pending = lock(&self.inner.pending);
        pending.retain(|one| one.until > Instant::now() && one.owner != owner);
        if pending.len() >= MAX_OPEN {
            pending.remove(0);
        }
        pending.push(Pending {
            state,
            owner: owner.to_owned(),
            verifier,
            nonce,
            landing,
            service,
            scopes,
            asking,
            until: Instant::now() + OPEN,
        });
        Ok(url.into())
    }

    /// Termine une connexion avec ce que le service a renvoyé au navigateur `owner`.
    ///
    /// # Errors
    ///
    /// Échoue si elle n'a pas été commencée par ce navigateur, si elle est trop vieille, ou si
    /// le service refuse.
    pub async fn finish(&self, state: &str, code: &str, owner: &str) -> Result<Linked, Error> {
        let pending = {
            let mut open = lock(&self.inner.pending);
            let now = Instant::now();
            open.retain(|one| one.until > now);
            let place = open
                .iter()
                .position(|one| one.state == state && one.owner == owner);
            place.map(|place| open.remove(place))
        };
        let pending = pending.ok_or_else(|| {
            Error::tool(tr!(
                "Cette connexion n’a pas commencé ici, ou elle a expiré : recommence"
            ))
        })?;
        let metadata = self.discover(&pending.service).await?;
        let fields = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &pending.landing),
            ("code_verifier", pending.verifier.reveal()),
        ];
        let tokens = match self.redeem(&pending.service, &metadata, &fields).await {
            Ok(tokens) => tokens,
            Err(Lapse::Expired) => return Err(Error::tool(tr!("Le service a refusé ce compte"))),
            Err(Lapse::Failed(reason)) => return Err(Error::tool(reason)),
        };
        self.keep(pending, &tokens)
    }

    /// Échange un code ou un jeton de renouvellement.
    async fn redeem(
        &self,
        service: &Service,
        metadata: &Metadata,
        fields: &[(&str, &str)],
    ) -> Result<Tokens, Lapse> {
        let failed = |error: Error| {
            tracing::warn!(%error, "{}", tr!("compte en ligne : échange refusé"));
            Lapse::Failed(error.message().to_owned())
        };
        let mut all = vec![("client_id", service.client.as_str())];
        if !service.secret.is_empty() {
            all.push(("client_secret", service.secret.reveal()));
        }
        all.extend_from_slice(fields);
        let sent = self
            .inner
            .http
            .post(place(&metadata.token_endpoint).map_err(failed)?)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form(&all))
            .send()
            .await;
        let (status, value) = read(sent.map_err(silent).map_err(failed)?)
            .await
            .map_err(failed)?;
        if status == 200 {
            return serde_json::from_value(value).map_err(|_may_quote| failed(garbled()));
        }
        // Le reste de la réponse peut citer le compte.
        let code = value["error"].as_str().unwrap_or_default();
        tracing::warn!(status, code, "{}", tr!("compte en ligne : échange refusé"));
        match code {
            "invalid_grant" | "interaction_required" | "consent_required" | "login_required" => {
                Err(Lapse::Expired)
            }
            _ => Err(Lapse::Failed(tr!(
                "le service du compte refuse : HTTP {status} {code}",
                status,
                code
            ))),
        }
    }

    /// Range un compte tout juste ouvert.
    fn keep(&self, pending: Pending, tokens: &Tokens) -> Result<Linked, Error> {
        let refused = || Error::tool(tr!("Le service a refusé ce compte"));
        let claims = claims(&tokens.id_token).unwrap_or_default();
        // Un jeton d'identité fait pour une autre demande serait celui d'une autre personne.
        if !tokens.id_token.is_empty()
            && (claims["nonce"] != pending.nonce.as_str()
                || !is_for(&claims, &pending.service.client))
        {
            return Err(refused());
        }
        if let Some(granted) = &tokens.scope {
            let missing = pending.scopes.iter().filter(|scope| !gives(granted, scope));
            let missing: Vec<&str> = missing.map(String::as_str).collect();
            if !missing.is_empty() {
                return Err(Error::tool(tr!(
                    "Il manque des droits, à accepter sur la page du service : {scopes}",
                    scopes = missing.join(", ")
                )));
            }
        }
        let text = |name: &str| claims[name].as_str().unwrap_or_default().to_owned();
        let subject = text("sub");
        let names = [text("email"), text("preferred_username"), text("name")];
        let label = names.into_iter().find(|name| !name.is_empty());
        let label: String = label
            .unwrap_or_else(|| pending.service.name.clone())
            .chars()
            .take(60)
            .collect();
        let vault = &self.inner.vault;
        let asked = &pending.asking.credential;
        let mut known = None;
        for one in vault.list(&pending.asking.person)? {
            if one.kind != Kind::Account || !one.service.eq_ignore_ascii_case(&pending.service.name)
            {
                continue;
            }
            let kept = kept(&vault.read(&one.id)?.1);
            let same = !subject.is_empty() && kept.subject == subject;
            if one.id == *asked && !same && !kept.subject.is_empty() {
                return Err(Error::tool(tr!(
                    "Ce n’est pas le même compte : reconnecte {name}",
                    name = one.label
                )));
            }
            // Un nouvel accord sans les anciens droits couperait les autres modules.
            if same
                && asked.is_empty()
                && !one.scopes.iter().all(|old| pending.scopes.contains(old))
            {
                return Err(Error::tool(tr!(
                    "{name} est déjà relié : choisis « Compléter » à côté de son nom",
                    name = one.label
                )));
            }
            if one.id == *asked || same && asked.is_empty() {
                known = Some((one, kept));
                break;
            }
        }
        let old = known.as_ref().map(|(_, kept)| kept.refresh.clone());
        let refresh = if tokens.refresh_token.is_empty() {
            old.unwrap_or_default()
        } else {
            tokens.refresh_token.clone()
        };
        let content = content(&label, &Kept { refresh, subject })?;
        let id = if let Some((known, _)) = &known {
            vault.replace(&known.id, &content)?;
            known.id.clone()
        } else {
            vault.add(
                &pending.asking.person,
                (Kind::Account, &pending.service.name, &label),
                &content,
            )?
        };
        let old = known.iter().flat_map(|(known, _)| &known.scopes);
        vault.set_scopes(&id, &wanted(old.chain(&pending.scopes)))?;
        let mut passes = lock(&self.inner.passes);
        passes.retain(|(other, _), _| *other != id);
        passes.insert((id.clone(), pending.scopes.clone()), pass(tokens));
        drop(passes);
        Ok(Linked {
            credential: id,
            asking: pending.asking,
        })
    }

    /// Jeton d'accès du compte `id`, limité à `scopes`, renouvelé s'il le faut.
    pub(crate) async fn token(&self, id: &str, scopes: &[String]) -> Result<Secret, Lapse> {
        let key = (id.to_owned(), wanted(scopes));
        let ready = || {
            let passes = lock(&self.inner.passes);
            let pass = passes.get(&key)?;
            (pass.until > Instant::now() + MARGIN).then(|| pass.token.clone())
        };
        if let Some(token) = ready() {
            return Ok(token);
        }
        let _turn = self.inner.turn.lock().await;
        // Un autre a pu le renouveler pendant l'attente.
        if let Some(token) = ready() {
            return Ok(token);
        }
        let failed = |error: Error| Lapse::Failed(error.message().to_owned());
        let (credential, held) = self.inner.vault.read(id).map_err(failed)?;
        let old = kept(&held);
        if !credential.ready {
            return Err(Lapse::Expired);
        }
        if old.refresh.is_empty() {
            return Err(self.lose(&credential));
        }
        let service = self.service(&credential.service).map_err(failed)?;
        let metadata = self.discover(&service).await.map_err(failed)?;
        let scope = key.1.join(" ");
        let mut fields = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", old.refresh.reveal()),
        ];
        if !scope.is_empty() {
            fields.push(("scope", &scope));
        }
        let tokens = match self.redeem(&service, &metadata, &fields).await {
            Ok(tokens) => tokens,
            Err(Lapse::Expired) => return Err(self.lose(&credential)),
            Err(failed) => return Err(failed),
        };
        if !tokens.refresh_token.is_empty() && tokens.refresh_token != old.refresh {
            let new = Kept {
                refresh: tokens.refresh_token.clone(),
                subject: old.subject,
            };
            let saved = content(&held.username, &new)
                .and_then(|content| self.inner.vault.replace(id, &content));
            saved.map_err(failed)?;
        }
        let pass = pass(&tokens);
        let token = pass.token.clone();
        lock(&self.inner.passes).insert(key, pass);
        Ok(token)
    }

    /// Le service ne veut plus de ce compte : le note, et prévient une seule fois.
    fn lose(&self, credential: &Credential) -> Lapse {
        self.forget(&credential.id);
        if let Err(error) = self.inner.vault.expire(&credential.id) {
            tracing::warn!(%error, "{}", tr!("compte en ligne : état non noté"));
        }
        if let Some(tell) = self.inner.lost.get() {
            tell(credential);
        }
        Lapse::Expired
    }

    /// Un serveur a refusé un jeton du compte `id` : le prochain sera neuf. Un jeton récent
    /// n'est pas en cause, et le renouveler sans fin fatiguerait le service.
    pub(crate) fn distrust(&self, id: &str) {
        lock(&self.inner.passes)
            .retain(|(other, _), pass| other != id || pass.since.elapsed() < MARGIN);
    }

    /// Oublie les jetons d'accès du compte `id`.
    fn forget(&self, id: &str) {
        lock(&self.inner.passes).retain(|(other, _), _| other != id);
    }

    /// Demande au service de couper le compte `id`, avant de le supprimer d'ici. Un échec ne
    /// retient rien : le compte part quand même.
    ///
    /// Le compte est lu tout de suite : il peut être supprimé pendant que la réponse arrive.
    pub fn revoke(&self, id: &str) -> impl Future<Output = ()> + Send + 'static {
        self.forget(id);
        let found = self.inner.vault.read(id).ok();
        let accounts = self.clone();
        async move {
            if let Some((credential, content)) = found
                && credential.kind == Kind::Account
            {
                accounts.farewell(&credential, &kept(&content)).await;
            }
        }
    }

    async fn farewell(&self, credential: &Credential, kept: &Kept) {
        if kept.refresh.is_empty() {
            return;
        }
        let told = async {
            let service = self.service(&credential.service)?;
            let metadata = self.discover(&service).await?;
            if metadata.revocation_endpoint.is_empty() {
                return Ok(());
            }
            let mut fields = vec![
                ("client_id", service.client.as_str()),
                ("token", kept.refresh.reveal()),
            ];
            if !service.secret.is_empty() {
                fields.push(("client_secret", service.secret.reveal()));
            }
            let sent = self
                .inner
                .http
                .post(place(&metadata.revocation_endpoint)?)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(form(&fields));
            sent.send().await.map(drop).map_err(silent)
        };
        if let Err(error) = told.await {
            tracing::info!(%error, "{}", tr!("compte en ligne : retrait non transmis au service"));
        }
    }
}

fn pass(tokens: &Tokens) -> Pass {
    // Certains services l'écrivent entre guillemets.
    let life = match &tokens.expires_in {
        Some(Value::String(text)) => text.parse().ok(),
        Some(value) => value.as_u64(),
        None => None,
    };
    let now = Instant::now();
    // Une durée absurde ne doit pas déborder.
    let life = life.unwrap_or(USUAL).min(24 * 3600);
    Pass {
        token: tokens.access_token.clone(),
        since: now,
        until: now + Duration::from_secs(life),
    }
}

fn kept(content: &Content) -> Kept {
    serde_json::from_str(content.secret.reveal()).unwrap_or_default()
}

fn content(label: &str, kept: &Kept) -> Result<Content, Error> {
    let text = serde_json::to_string(kept)
        .map_err(|error| Error::config(tr!("identifiant non enregistré")).with_source(error))?;
    Ok(Content {
        username: label.to_owned(),
        secret: Secret::new(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_adresse_de_service_est_chiffree_ou_de_la_maison() {
        for good in [
            "https://login.exemple.ca/a",
            "http://192.168.1.5:8080/a",
            "http://sso.local/a",
            "http://127.0.0.1:9000",
        ] {
            place(good).unwrap();
        }
        for bad in [
            "http://login.exemple.ca/a",
            "https://moi:passe@exemple.ca/a",
            "file:///etc/passwd",
            "http://8.8.8.8/",
            "rien",
        ] {
            place(bad).unwrap_err();
        }
    }

    #[test]
    fn reconnait_les_droits_ecrits_en_entier() {
        let granted = "openid https://graph.microsoft.com/Mail.Read Calendars.Read";
        assert!(gives(granted, "Mail.Read") && gives(granted, "calendars.read"));
        assert!(!gives(granted, "Mail.Send"));
        let scopes = ["b", "openid", " a ", "b", ""].map(str::to_owned);
        assert_eq!(wanted(&scopes), ["a", "b"]);
    }

    #[test]
    fn un_jeton_de_microsoft_ne_part_que_chez_microsoft() {
        let mut need = Need {
            name: "mail".to_owned(),
            kind: Kind::Account,
            service: "Microsoft".to_owned(),
            hosts: vec!["graph.microsoft.com".to_owned()],
            scopes: Vec::new(),
        };
        assert!(Accounts::accepts(&need));
        need.hosts.push("pirate.net".to_owned());
        assert!(!Accounts::accepts(&need));
    }
}
