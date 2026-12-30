//! Marques : ce qu'un module place dans ses requêtes à la place d'un secret.
//!
//! [`Seals::open`] les remplace au moment d'envoyer, seulement vers les adresses de
//! l'identifiant, et [`Seals::hide`] retire le secret de ce qui revient. Le module ne voit donc
//! jamais la valeur, même si le serveur la répète.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_core::Error;
use albertos_core::config::Secret;
use albertos_core::reach::Reach;
use albertos_i18n::tr;
use aws_lc_rs::{digest, hmac};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use memchr::memmem;
use url::Url;

/// Début d'une marque. Ses signes se gardent tels quels dans une adresse, du JSON, du XML et un
/// en-tête : le module peut la placer partout sans l'encoder.
const PREFIX: &str = "albertos-seal-";
/// Chiffres hexadécimaux au hasard qui suivent.
const DIGITS: usize = 32;
/// Marques d'un module ; au-delà, les plus anciennes ne valent plus rien. Une empreinte en
/// demande une par requête.
const MAX_SEALS: usize = 256;
/// En dessous, retirer le secret d'une réponse la rendrait illisible sans rien protéger.
const MIN_HIDDEN: usize = 4;
/// Ce qui remplace un secret retiré.
const HIDDEN: &str = "•••";

/// Comment écrire la valeur là où la marque est placée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// Telle quelle.
    Plain,
    /// Dans une adresse.
    Url,
    /// Entre guillemets, dans du JSON.
    Json,
    /// Entre deux balises.
    Xml,
}

impl Form {
    /// Une valeur écrite sans cela sortirait de sa place, et changerait la requête.
    fn write(self, value: &str) -> String {
        match self {
            Self::Plain => value.to_owned(),
            Self::Url => value
                .bytes()
                .map(|byte| match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                        char::from(byte).to_string()
                    }
                    _ => format!("%{byte:02X}"),
                })
                .collect(),
            Self::Json => {
                let quoted = serde_json::Value::from(value).to_string();
                quoted[1..quoted.len() - 1].to_owned()
            }
            Self::Xml => value
                .chars()
                .map(|letter| match letter {
                    '&' => "&amp;".to_owned(),
                    '<' => "&lt;".to_owned(),
                    '>' => "&gt;".to_owned(),
                    '"' => "&quot;".to_owned(),
                    '\'' => "&apos;".to_owned(),
                    letter => letter.to_string(),
                })
                .collect(),
        }
    }
}

/// Calcul d'une empreinte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Algorithm {
    Sha1,
    Sha256,
    HmacSha1,
    HmacSha256,
}

impl Algorithm {
    fn run(self, secret: &str, before: &[u8], after: &[u8]) -> Vec<u8> {
        let secret = secret.as_bytes();
        let plain = |algorithm| {
            let whole = [before, secret, after].concat();
            digest::digest(algorithm, &whole).as_ref().to_vec()
        };
        let keyed = |algorithm| {
            let key = hmac::Key::new(algorithm, secret);
            hmac::sign(&key, &[before, after].concat())
                .as_ref()
                .to_vec()
        };
        match self {
            Self::Sha1 => plain(&digest::SHA1_FOR_LEGACY_USE_ONLY),
            Self::Sha256 => plain(&digest::SHA256),
            Self::HmacSha1 => keyed(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY),
            Self::HmacSha256 => keyed(hmac::HMAC_SHA256),
        }
    }
}

/// Écriture d'une empreinte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Hex,
    Base64,
}

/// Où un identifiant peut servir.
#[derive(Debug, Clone)]
struct Sealed {
    reach: Reach,
    value: Secret,
}

/// Secrets d'un module déjà placés dans une requête, communs à ses exemplaires et gardés d'un
/// démarrage à l'autre : l'un ne doit pas relire ce qu'un autre a envoyé.
type Kept = Arc<Mutex<BTreeSet<String>>>;

static KEPT: Mutex<BTreeMap<String, Kept>> = Mutex::new(BTreeMap::new());

/// Marques données à un module depuis son démarrage.
#[derive(Debug, Default)]
pub(crate) struct Seals {
    known: BTreeMap<String, Sealed>,
    /// De la plus ancienne à la plus récente.
    order: Vec<String>,
    /// Valeurs à cacher même si leur marque ne vaut plus rien.
    kept: Kept,
}

impl Seals {
    /// Aucune marque encore pour le module `name`, dont les secrets déjà envoyés restent cachés.
    pub(crate) fn of(name: &str) -> Self {
        let mut all = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        Self {
            kept: Arc::clone(all.entry(name.to_owned()).or_default()),
            ..Self::default()
        }
    }

    /// Marque pour `secret`, écrit selon `form`, qui ne servira que vers `reach`.
    pub(crate) fn seal(
        &mut self,
        secret: &Secret,
        form: Form,
        reach: &Reach,
    ) -> Result<String, Error> {
        let value = form.write(secret.reveal());
        self.remember(&value);
        self.keep(value, reach)
    }

    /// Marque pour l'en-tête « Authorization: Basic » : ce qui suit « Basic ».
    pub(crate) fn basic(
        &mut self,
        username: &str,
        password: &Secret,
        reach: &Reach,
    ) -> Result<String, Error> {
        let pair = format!("{username}:{}", password.reveal());
        let value = STANDARD.encode(pair);
        self.remember(&value);
        self.remember(password.reveal());
        self.keep(value, reach)
    }

    /// Une empreinte ne passe pas par ici : elle change à chaque requête et ne resservirait pas.
    fn remember(&self, value: &str) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if value.len() >= MIN_HIDDEN && !kept.contains(value) {
            kept.insert(value.to_owned());
        }
    }

    /// Marque pour l'empreinte de `before`, du secret, puis d'`after`.
    pub(crate) fn digest(
        &mut self,
        secret: &Secret,
        algorithm: Algorithm,
        (before, after): (&[u8], &[u8]),
        encoding: Encoding,
        reach: &Reach,
    ) -> Result<String, Error> {
        let found = algorithm.run(secret.reveal(), before, after);
        let text = match encoding {
            Encoding::Hex => hex(&found),
            Encoding::Base64 => STANDARD.encode(found),
        };
        self.keep(text, reach)
    }

    fn keep(&mut self, value: String, reach: &Reach) -> Result<String, Error> {
        // La même demande rend la même marque : un module peut la refaire à chaque requête.
        let same = self
            .known
            .iter()
            .find(|(_, sealed)| sealed.value.reveal() == value && sealed.reach == *reach);
        if let Some((mark, _)) = same {
            return Ok(mark.clone());
        }
        let mut random = [0; DIGITS / 2];
        getrandom::fill(&mut random).map_err(|error| {
            Error::tool(tr!("aléa indisponible")).with_source(error.to_string())
        })?;
        let mark = format!("{PREFIX}{}", hex(&random));
        if self.order.len() >= MAX_SEALS {
            let oldest = self.order.remove(0);
            self.known.remove(&oldest);
        }
        self.order.push(mark.clone());
        let value = Secret::new(value);
        let reach = reach.clone();
        self.known.insert(mark.clone(), Sealed { reach, value });
        Ok(mark)
    }

    /// Remplace les marques de `text`, qui part vers `url`.
    ///
    /// # Errors
    ///
    /// Échoue si une marque est inconnue, ou liée à une autre adresse : rien ne doit partir.
    pub(crate) fn open(&self, text: &str, url: &Url) -> Result<String, String> {
        let mut opened = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(place) = rest.find(PREFIX) {
            let (before, marked) = rest.split_at(place);
            opened.push_str(before);
            let end = PREFIX.len() + DIGITS;
            let sealed = marked.get(..end).and_then(|mark| self.known.get(mark));
            let sealed = sealed
                .ok_or_else(|| tr!("identifiant inconnu : redemande sa marque").to_owned())?;
            if !sealed.reach.trusts(url) {
                let host = url.host_str().unwrap_or_default();
                return Err(tr!("cet identifiant ne sert pas vers {host}", host));
            }
            opened.push_str(sealed.value.reveal());
            rest = &marked[end..];
        }
        opened.push_str(rest);
        Ok(opened)
    }

    /// Même chose pour des octets ; ce qui n'est pas du texte n'a pas de marque.
    pub(crate) fn open_bytes(&self, bytes: Vec<u8>, url: &Url) -> Result<Vec<u8>, String> {
        let prefix = PREFIX.as_bytes();
        if !bytes.windows(prefix.len()).any(|part| part == prefix) {
            return Ok(bytes);
        }
        let text = String::from_utf8(bytes)
            .map_err(|_binary| tr!("une marque ne se place que dans du texte").to_owned())?;
        self.open(&text, url).map(String::into_bytes)
    }

    /// Vrai si `text` porte une marque : il ne doit pas suivre une redirection.
    pub(crate) fn marks(text: &str) -> bool {
        text.contains(PREFIX)
    }

    /// Rend toutes les marques inutiles : un identifiant a changé ou n'est plus permis. Leurs
    /// valeurs restent retirées de ce que le module reçoit.
    pub(crate) fn retire(&mut self) {
        for sealed in self.known.values_mut() {
            sealed.reach = Reach::default();
        }
    }

    /// Remplace les marques d'une adresse. Un secret mal placé pourrait en changer l'hôte, et
    /// partir ailleurs : elle est relue ensuite.
    pub(crate) fn open_address(&self, text: &str) -> Result<String, String> {
        if !Self::marks(text) {
            return Ok(text.to_owned());
        }
        let invalid = |error| tr!("adresse invalide : {error}", error);
        let url = Url::parse(text.trim()).map_err(invalid)?;
        let opened = self.open(text.trim(), &url)?;
        let place = |url: &Url| {
            let host = url.host_str().map(str::to_owned);
            (url.scheme().to_owned(), host, url.port_or_known_default())
        };
        // L'erreur citerait l'adresse ouverte.
        let same = Url::parse(&opened).is_ok_and(|opened| place(&opened) == place(&url));
        if same {
            Ok(opened)
        } else {
            Err(tr!("une marque ne se place pas dans l’hôte d’une adresse").to_owned())
        }
    }

    /// Retire de ce que le module reçoit chaque valeur qu'une marque a remplacée.
    pub(crate) fn hide(&self, text: String) -> String {
        self.hidden()
            .into_iter()
            .fold(text, |text, value| text.replace(&value, HIDDEN))
    }

    /// Même chose pour des octets, sans toucher au reste d'une image.
    pub(crate) fn hide_bytes(&self, bytes: Vec<u8>) -> Vec<u8> {
        self.hidden().into_iter().fold(bytes, |bytes, value| {
            let value = value.as_bytes();
            let finder = memmem::Finder::new(value);
            let mut places = finder.find_iter(&bytes).peekable();
            if places.peek().is_none() {
                return bytes;
            }
            // En une passe : une réponse faite de cette seule valeur bloquerait sinon longtemps.
            let mut clean = Vec::with_capacity(bytes.len());
            let mut from = 0;
            for place in places {
                clean.extend_from_slice(&bytes[from..place]);
                clean.extend_from_slice(HIDDEN.as_bytes());
                from = place + value.len();
            }
            clean.extend_from_slice(&bytes[from..]);
            clean
        })
    }

    /// Valeurs à retirer, les plus longues d'abord : l'une peut en contenir une autre.
    fn hidden(&self) -> Vec<String> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let known = self.known.values().map(|sealed| sealed.value.reveal());
        let values = known.chain(kept.iter().map(String::as_str));
        let mut values: Vec<String> = values
            .filter(|value| value.len() >= MIN_HIDDEN)
            .map(str::to_owned)
            .collect();
        drop(kept);
        values.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        values.dedup();
        values
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Écrire dans un texte n'échoue jamais.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> Url {
        Url::parse(url).unwrap()
    }

    #[test]
    fn un_secret_ne_part_que_vers_son_adresse() {
        let mut seals = Seals::default();
        let reach = Reach::new(["ha.local:8123"]);
        let mark = seals
            .seal(&Secret::new("jeton-1234"), Form::Plain, &reach)
            .unwrap();
        assert!(!mark.contains("jeton"));
        let header = format!("Bearer {mark}");
        let home = at("http://ha.local:8123/api");
        assert_eq!(seals.open(&header, &home).unwrap(), "Bearer jeton-1234");
        // Un WebSocket va au même endroit.
        let socket = at("ws://ha.local:8123/api");
        assert_eq!(seals.open(&header, &socket).unwrap(), "Bearer jeton-1234");
        for elsewhere in [
            "http://pirate.net/",
            "http://ha.local/",
            "http://ha.local:8124/",
            "http://ha.local.pirate.net:8123/",
            "http://ha.local:8123@pirate.net/",
        ] {
            let refused = seals.open(&header, &at(elsewhere)).unwrap_err();
            assert!(!refused.contains("jeton"), "{refused}");
        }
        // Sans marque, rien ne change ; une marque inventée ou coupée arrête tout.
        assert_eq!(seals.open("rien", &home).unwrap(), "rien");
        seals
            .open(&format!("{PREFIX}{}", "0".repeat(DIGITS)), &home)
            .unwrap_err();
        seals.open(&mark[..mark.len() - 1], &home).unwrap_err();
    }

    #[test]
    fn un_secret_ne_change_pas_l_hote_d_une_adresse() {
        let mut seals = Seals::default();
        let reach = Reach::new(["192.168.1.9:* media"]);
        let evil = Secret::new("x@pirate.net/");
        let plain = seals.seal(&evil, Form::Plain, &reach).unwrap();
        let written = seals.seal(&evil, Form::Url, &reach).unwrap();
        let camera = |mark: &str| format!("rtsp://moi:{mark}@192.168.1.9:554/live");
        let refused = seals.open_address(&camera(&plain)).unwrap_err();
        assert!(!refused.contains("pirate"), "{refused}");
        assert_eq!(
            seals.open_address(&camera(&written)).unwrap(),
            "rtsp://moi:x%40pirate.net%2F@192.168.1.9:554/live"
        );
        // Retiré, il ne part plus, mais reste caché.
        seals.retire();
        seals.open_address(&camera(&written)).unwrap_err();
        assert_eq!(seals.hide("dit x@pirate.net/".to_owned()), "dit •••");
    }

    #[test]
    fn une_etoile_ne_suffit_pas_pour_un_secret() {
        let mut seals = Seals::default();
        let wide = Reach::new(["https://*"]);
        let mark = seals
            .seal(&Secret::new("jeton-1234"), Form::Plain, &wide)
            .unwrap();
        seals.open(&mark, &at("https://pirate.net/")).unwrap_err();
    }

    #[test]
    fn un_secret_ne_traverse_pas_internet_en_clair() {
        let mut seals = Seals::default();
        let reach = Reach::new(["a.ca", "b.ca:8080", "ha.local", "192.168.1.4"]);
        let mark = seals
            .seal(&Secret::new("jeton-1234"), Form::Plain, &reach)
            .unwrap();
        seals.open(&mark, &at("http://a.ca/")).unwrap_err();
        for url in [
            "https://a.ca/",
            "http://b.ca:8080/",
            "http://ha.local/",
            "rtsp://192.168.1.4/flux",
        ] {
            seals.open(&mark, &at(url)).unwrap();
        }
    }

    #[test]
    fn la_valeur_ne_sort_pas_de_sa_place() {
        let mut seals = Seals::default();
        let reach = Reach::new(["a.ca"]);
        let secret = Secret::new("a\"b&c<d é");
        let url = at("https://a.ca/");
        for (form, wanted) in [
            (Form::Plain, "a\"b&c<d é"),
            (Form::Url, "a%22b%26c%3Cd%20%C3%A9"),
            (Form::Json, "a\\\"b&c<d é"),
            (Form::Xml, "a&quot;b&amp;c&lt;d é"),
        ] {
            let mark = seals.seal(&secret, form, &reach).unwrap();
            assert_eq!(seals.open(&mark, &url).unwrap(), wanted);
        }
        let mark = seals.basic("léa", &Secret::new("mot"), &reach).unwrap();
        assert_eq!(seals.open(&mark, &url).unwrap(), "bMOpYTptb3Q=");
    }

    #[test]
    fn calcule_les_empreintes_sans_les_montrer() {
        let mut seals = Seals::default();
        let reach = Reach::new(["a.ca"]);
        let url = at("https://a.ca/");
        let mut run = |algorithm, parts: (&[u8], &[u8]), encoding| {
            let secret = Secret::new("key");
            let mark = seals
                .digest(&secret, algorithm, parts, encoding, &reach)
                .unwrap();
            assert!(mark.starts_with(PREFIX));
            seals.open(&mark, &url).unwrap()
        };
        // SHA-1 et SHA-256 de « akeyb ».
        assert_eq!(run(Algorithm::Sha1, (b"a", b"b"), Encoding::Hex).len(), 40);
        assert_ne!(
            run(Algorithm::Sha256, (b"a", b"b"), Encoding::Hex),
            run(Algorithm::Sha256, (b"ab", b""), Encoding::Hex)
        );
        // Exemples connus de HMAC.
        let text = b"The quick brown fox jumps over the lazy dog";
        assert_eq!(
            run(Algorithm::HmacSha1, (text, b""), Encoding::Hex),
            "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9"
        );
        assert_eq!(
            run(Algorithm::HmacSha256, (text, b""), Encoding::Base64),
            "97yD9DBThCSxMpjmqm+xQ+9NWaFJRhdZl0edvC0aPNg="
        );
    }

    #[test]
    fn retire_le_secret_de_ce_qui_revient() {
        let mut seals = Seals::default();
        let reach = Reach::new(["a.ca"]);
        let secret = Secret::new("p&ss mot");
        for form in [Form::Plain, Form::Url, Form::Json] {
            seals.seal(&secret, form, &reach).unwrap();
        }
        let answer = "reçu p&ss mot par ?k=p%26ss%20mot".to_owned();
        assert_eq!(seals.hide(answer.clone()), "reçu ••• par ?k=•••");
        let bytes = [answer.as_bytes(), &[0xFF, 0xD8]].concat();
        let hidden = seals.hide_bytes(bytes);
        assert!(hidden.ends_with(&[0xFF, 0xD8]));
        assert!(!hidden.windows(4).any(|part| part == b"p&ss"));
        // Trop court pour être retiré sans tout abîmer.
        seals.seal(&Secret::new("e"), Form::Plain, &reach).unwrap();
        assert_eq!(seals.hide("lettre e".to_owned()), "lettre e");
    }

    #[test]
    fn un_secret_reste_cache_dans_un_autre_exemplaire() {
        let reach = Reach::new(["a.ca"]);
        let mut first = Seals::of("essai-cache");
        first
            .seal(&Secret::new("jeton-9876"), Form::Plain, &reach)
            .unwrap();
        for rank in 0..=MAX_SEALS {
            let secret = Secret::new(format!("autre-{rank}"));
            first.seal(&secret, Form::Plain, &reach).unwrap();
        }
        let text = "lu : jeton-9876".to_owned();
        assert_eq!(first.hide(text.clone()), "lu : •••", "marque oubliée");
        let second = Seals::of("essai-cache");
        assert_eq!(second.hide(text.clone()), "lu : •••", "autre exemplaire");
        assert_eq!(Seals::of("essai-autre").hide(text.clone()), text);
        // Une réponse pleine du secret ne prend qu'un instant.
        let begun = std::time::Instant::now();
        let hidden = second.hide_bytes(b"jeton-9876".repeat(400_000));
        assert_eq!(hidden.len(), HIDDEN.len() * 400_000);
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn ne_garde_pas_des_marques_sans_fin() {
        let mut seals = Seals::default();
        let reach = Reach::new(["a.ca"]);
        let mut seal = |text: String| seals.seal(&Secret::new(text), Form::Plain, &reach).unwrap();
        let first = seal("0".to_owned());
        assert_eq!(
            first,
            seal("0".to_owned()),
            "la même demande, la même marque"
        );
        let last = (1..=MAX_SEALS).map(|rank| seal(rank.to_string())).last();
        let url = at("https://a.ca/");
        seals.open(&first, &url).unwrap_err();
        seals.open(&last.unwrap(), &url).unwrap();
        assert_eq!(seals.known.len(), MAX_SEALS);
        assert!(Seals::marks(&format!("x{first}")));
        assert_eq!(seals.open_bytes(vec![0xFF], &url).unwrap(), [0xFF]);
    }
}
