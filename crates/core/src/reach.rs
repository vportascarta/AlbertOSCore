//! Adresses qu'un module peut joindre, et par quel moyen de l'API.
//!
//! Une règle s'écrit comme la personne la lit : `api.exemple.ca`, `192.168.1.49:* http media`
//! ou `https://* media`. Sans moyen, elle vaut pour `http` et `websocket`. L'étoile désigne
//! tout Internet, ou tous les ports d'un appareil ; elle ne couvre jamais la maison.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::is_local;

/// Interface de l'API par laquelle un module joint une adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Means {
    /// Requêtes libres : le module envoie et lit ce qu'il veut.
    Http,
    /// Connexions gardées ouvertes.
    Websocket,
    /// Médias : le module n'en reçoit qu'une image et des informations.
    Media,
}

impl Means {
    /// Nom écrit dans une règle.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Websocket => "websocket",
            Self::Media => "media",
        }
    }

    /// Moyens d'une règle qui n'en nomme aucun.
    #[must_use]
    pub fn usual() -> BTreeSet<Self> {
        BTreeSet::from([Self::Http, Self::Websocket])
    }
}

/// Ports d'un appareil.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    /// Celui du protocole.
    Usual,
    One(u16),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Host {
        name: String,
        port: Port,
    },
    /// Toute adresse publique, chiffrée ou non.
    Internet {
        secure: bool,
    },
}

/// Largeur d'une règle, pour avertir la personne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Width {
    /// Un hôte et un port.
    Narrow,
    /// Tous les ports d'un appareil.
    Device,
    /// Toute adresse publique chiffrée.
    Secure,
    /// Toute adresse publique non chiffrée.
    Clear,
}

/// Une adresse et les moyens de la joindre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    place: Place,
    means: BTreeSet<Means>,
    /// Vrai si le nom doit mener sur Internet, voir [`Reach::outside`].
    outside: bool,
}

impl Rule {
    /// Lit une règle ; rien si elle est mal écrite, ou trop large pour exister.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let place = Place::parse(words.next()?)?;
        let mut means = BTreeSet::new();
        for word in words {
            means.insert(match word {
                "http" => Means::Http,
                "websocket" => Means::Websocket,
                "media" => Means::Media,
                _ => return None,
            });
        }
        if means.is_empty() {
            means = Means::usual();
        }
        Some(Self {
            place,
            means,
            outside: false,
        })
    }

    /// Écrit une règle : l'adresse, puis ses moyens s'ils ne sont pas les moyens habituels.
    #[must_use]
    pub fn write(host: &str, means: &BTreeSet<Means>) -> String {
        let host = host.trim();
        if means.is_empty() || *means == Means::usual() {
            return host.to_owned();
        }
        let means = means.iter().map(|means| means.name());
        std::iter::once(host)
            .chain(means)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Largeur de la règle.
    #[must_use]
    pub fn width(&self) -> Width {
        match &self.place {
            Place::Host {
                port: Port::All, ..
            } => Width::Device,
            Place::Host { .. } => Width::Narrow,
            Place::Internet { secure: true } => Width::Secure,
            Place::Internet { secure: false } => Width::Clear,
        }
    }

    /// Vrai si l'autre règle désigne la même place, par quelque moyen que ce soit.
    #[must_use]
    pub fn is_beside(&self, other: &Self) -> bool {
        self.place == other.place
    }

    /// Moyens permis.
    #[must_use]
    pub fn means(&self) -> &BTreeSet<Means> {
        &self.means
    }
}

impl Place {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "https://*" => return Some(Self::Internet { secure: true }),
            "http://*" => return Some(Self::Internet { secure: false }),
            _ => {}
        }
        // Le dernier « : » d'une adresse IPv6 entre crochets n'est pas suivi de « ] ».
        let (name, port) = match text.rsplit_once(':') {
            Some((name, port)) if !port.ends_with(']') => (name, Some(port)),
            _ => (text, None),
        };
        let port = match port {
            None => Port::Usual,
            Some("*") => Port::All,
            Some(port) => Port::One(port.parse().ok()?),
        };
        let bare = name.trim_matches(['[', ']']);
        if bare.is_empty() || name.contains(['*', '/', '@', '?', '#']) {
            return None;
        }
        let name = bare.to_ascii_lowercase();
        Some(Self::Host { name, port })
    }
}

/// Vrai si la liste écrite `rules` permet déjà tout ce que permet `rule`.
#[must_use]
pub fn allows(rules: &[String], rule: &str) -> bool {
    match Rule::parse(rule) {
        Some(wanted) => Reach::new(rules).covers(&wanted),
        None => rules.iter().any(|known| known == rule),
    }
}

/// Retire de la liste écrite `rules` ce que permet `rule`, et garde le reste.
pub fn withdraw(rules: &mut Vec<String>, rule: &str) {
    let Some(gone) = Rule::parse(rule) else {
        return rules.retain(|known| known != rule);
    };
    rules.retain_mut(|text| {
        let Some(known) = Rule::parse(text).filter(|known| known.is_beside(&gone)) else {
            return true;
        };
        let left: BTreeSet<Means> = known.means.difference(&gone.means).copied().collect();
        let host = text.split_whitespace().next().unwrap_or_default();
        *text = Rule::write(host, &left);
        !left.is_empty()
    });
}

/// Ce que la règle trouvée permet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permit {
    /// L'adresse est nommée : elle peut être dans la maison.
    Named,
    /// L'adresse est nommée, mais c'est un site : elle doit être publique, voir [`is_public`].
    Site,
    /// Couverte par une étoile : seulement si elle est publique, voir [`is_public`].
    Public,
}

/// Règles accordées.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach(Vec<Rule>);

impl Reach {
    /// Lit des règles ; celles qui sont mal écrites ne permettent rien.
    pub fn new<T: AsRef<str>>(rules: impl IntoIterator<Item = T>) -> Self {
        let rules = rules.into_iter();
        Self(
            rules
                .filter_map(|rule| Rule::parse(rule.as_ref()))
                .collect(),
        )
    }

    /// Vrai si ces règles permettent déjà tout ce que permet `rule`. Une étoile ne compte que
    /// pour elle-même : la personne a lu des adresses, pas ce qu'elles couvrent.
    #[must_use]
    pub fn covers(&self, rule: &Rule) -> bool {
        rule.means.iter().all(|means| {
            let mut known = self.0.iter();
            known.any(|known| known.is_beside(rule) && known.means.contains(means))
        })
    }

    /// Ces règles, pour les seuls moyens que garde `keep`.
    #[must_use]
    pub fn only(mut self, keep: impl Fn(Means) -> bool) -> Self {
        for rule in &mut self.0 {
            rule.means.retain(|means| keep(*means));
        }
        self.0.retain(|rule| !rule.means.is_empty());
        self
    }

    /// Ces règles, dont les sites doivent rester sur Internet. La personne a lu un nom de site :
    /// son auteur ne doit pas pouvoir le faire mener à un appareil de la maison.
    #[must_use]
    pub fn outside(mut self) -> Self {
        for rule in &mut self.0 {
            rule.outside = matches!(&rule.place, Place::Host { name, .. }
                if name.parse::<IpAddr>().is_err() && !is_local(name));
        }
        self
    }

    /// Ces règles, et celles de `other`.
    #[must_use]
    pub fn and(mut self, other: Self) -> Self {
        self.0.extend(other.0);
        self
    }

    /// Appareils et sites nommés, avec un port à essayer.
    pub fn places(&self) -> impl Iterator<Item = (&str, u16)> {
        self.0.iter().filter_map(|rule| match &rule.place {
            Place::Host { name, port } => Some((
                name.as_str(),
                match port {
                    Port::One(port) => *port,
                    Port::Usual | Port::All => 443,
                },
            )),
            Place::Internet { .. } => None,
        })
    }

    /// Vrai si un secret lié à ces règles peut partir vers `url`, quel que soit le moyen.
    ///
    /// Une étoile ne nomme personne : elle ne suffit pas. Sans chiffrement, il faut un appareil
    /// de la maison, ou un port écrit exprès : le secret se lirait sinon en chemin.
    #[must_use]
    pub fn trusts(&self, url: &Url) -> bool {
        let secure = matches!(url.scheme(), "https" | "wss" | "rtsps");
        let host = url.host_str().unwrap_or_default();
        // 554 est le port habituel d'une caméra : l'écrire n'est pas l'avoir choisi.
        let usual = matches!(url.port(), None | Some(80 | 554));
        if !secure && usual && !is_local(host) {
            return false;
        }
        [Means::Http, Means::Websocket, Means::Media]
            .into_iter()
            .any(|means| matches!(self.permits(means, url), Some(Permit::Named | Permit::Site)))
    }

    /// Cherche une règle pour joindre `url` par `means`.
    #[must_use]
    pub fn permits(&self, means: Means, url: &Url) -> Option<Permit> {
        let secure = matches!(url.scheme(), "https" | "wss" | "rtsps");
        let port = url.port().or_else(|| usual_port(url.scheme()))?;
        self.reaches(means, secure, url.host_str()?, port)
    }

    /// Cherche une règle pour joindre ce port de `host` par `means`.
    #[must_use]
    pub fn reaches(&self, means: Means, secure: bool, host: &str, port: u16) -> Option<Permit> {
        let host = host.trim_matches(['[', ']']);
        let (mut public, mut site) = (false, false);
        for rule in self.0.iter().filter(|rule| rule.means.contains(&means)) {
            match &rule.place {
                Place::Host {
                    name,
                    port: allowed,
                } if name.eq_ignore_ascii_case(host) => {
                    let right = match allowed {
                        Port::All => true,
                        Port::One(allowed) => *allowed == port,
                        Port::Usual if secure => matches!(port, 443 | 322),
                        Port::Usual => matches!(port, 80 | 554),
                    };
                    if right && !rule.outside {
                        return Some(Permit::Named);
                    }
                    site |= right;
                }
                Place::Internet { secure: wanted } if *wanted == secure => public = true,
                Place::Host { .. } | Place::Internet { .. } => {}
            }
        }
        if site {
            return Some(Permit::Site);
        }
        // Une adresse écrite en chiffres ne passera par aucune recherche de nom.
        let literal: Option<IpAddr> = host.parse().ok();
        (public && literal.is_none_or(is_public)).then_some(Permit::Public)
    }
}

/// Port habituel d'un protocole, de ceux que `url` ne connaît pas aussi.
#[must_use]
pub fn usual_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "rtsp" => Some(554),
        "rtsps" => Some(322),
        _ => None,
    }
}

/// Vrai si une adresse est sur Internet : ni la maison, ni l'appareil, ni un usage réservé.
#[must_use]
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(address) => is_public_v4(address),
            None => is_public_v6(address) && !is_neighbour(address),
        },
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, third, _] = address.octets();
    let reserved = matches!(first, 0 | 10 | 127 | 224..)
        || matches!(
            (first, second, third),
            (100, 64..=127, _)
                | (169, 254, _)
                | (172, 16..=31, _)
                | (192, 0, 0 | 2)
                | (192, 88, 99)
                | (192, 168, _)
                | (198, 18 | 19, _)
                | (198, 51, 100)
                | (203, 0, 113)
        );
    !reserved
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let [first, second, ..] = address.segments();
    // 2000::/3 est Internet ; 2002 et 2001:0 peuvent cacher une adresse IPv4 de la maison.
    (0x2000..=0x3FFF).contains(&first)
        && first != 0x2002
        && !(first == 0x2001 && matches!(second, 0 | 0x0DB8))
}

/// Vrai si une adresse IPv6 est dans le même réseau que l'appareil : à la maison, chaque
/// objet a souvent une adresse d'Internet.
fn is_neighbour(address: Ipv6Addr) -> bool {
    let near = |ours: Ipv6Addr| ours.segments()[..4] == address.segments()[..4];
    let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
    interfaces.iter().any(|interface| match interface.ip() {
        IpAddr::V6(ours) => near(ours),
        IpAddr::V4(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_site_demande_ne_mene_pas_a_la_maison() {
        let asked = Reach::new(["api.ca", "ha.local", "192.168.1.4"]).outside();
        let at = |reach: &Reach, url: &str| reach.permits(Means::Http, &Url::parse(url).unwrap());
        assert_eq!(at(&asked, "https://api.ca/"), Some(Permit::Site));
        assert_eq!(at(&asked, "http://ha.local/"), Some(Permit::Named));
        assert_eq!(at(&asked, "http://192.168.1.4/"), Some(Permit::Named));
        assert!(asked.trusts(&Url::parse("https://api.ca/").unwrap()));
        // Saisi par la personne, le même nom peut mener chez elle.
        let typed = asked.and(Reach::new(["api.ca"]));
        assert_eq!(at(&typed, "https://api.ca/"), Some(Permit::Named));
        // Le port d'une caméra ne vaut pas un port choisi.
        let site = Reach::new(["api.ca"]);
        assert!(!site.trusts(&Url::parse("http://api.ca:554/").unwrap()));
    }

    fn permits(rules: &[&str], means: Means, url: &str) -> Option<Permit> {
        Reach::new(rules).permits(means, &Url::parse(url).unwrap())
    }

    #[test]
    fn une_adresse_vaut_pour_son_port_et_ses_moyens() {
        let rules = [
            "a.ca",
            "ha:8123",
            "192.168.1.49:* http media",
            "[fd00::1]:81",
        ];
        for (means, url, expected) in [
            (Means::Http, "https://a.ca/x", true),
            (Means::Http, "http://A.CA", true),
            (Means::Websocket, "wss://a.ca", true),
            (Means::Media, "https://a.ca", false),
            (Means::Http, "https://a.ca:8443", false),
            (Means::Http, "https://b.a.ca", false),
            (Means::Http, "http://ha:8123/api", true),
            (Means::Http, "http://ha", false),
            (Means::Http, "http://192.168.1.49:2020/onvif", true),
            (Means::Media, "rtsp://192.168.1.49:554/stream1", true),
            (Means::Websocket, "ws://192.168.1.49:2020", false),
            (Means::Http, "http://[fd00::1]:81/", true),
        ] {
            let found = permits(&rules, means, url);
            assert_eq!(found, expected.then_some(Permit::Named), "{means:?} {url}");
        }
    }

    #[test]
    fn une_regle_se_compare_par_ce_qu_elle_permet() {
        let list = |rules: &[&str]| -> Vec<String> {
            rules.iter().map(|rule| (*rule).to_owned()).collect()
        };
        // Accordée avant que chaque permission ait ses adresses, elle vaut encore.
        assert!(allows(&list(&["a.ca"]), "a.ca http"));
        assert!(allows(&list(&["a.ca http", "a.ca websocket"]), "a.ca"));
        assert!(!allows(&list(&["a.ca http"]), "a.ca"));
        assert!(!allows(&list(&["https://* http"]), "a.ca http"));
        assert!(!allows(&list(&["a.ca:*"]), "a.ca"));

        let mut rules = list(&["a.ca", "b.ca", "a.ca media"]);
        withdraw(&mut rules, "a.ca http");
        assert_eq!(rules, ["a.ca websocket", "b.ca", "a.ca media"]);
        withdraw(&mut rules, "a.ca media");
        assert_eq!(rules, ["a.ca websocket", "b.ca"]);
        let only = Reach::new(["a.ca", "b.ca media"]).only(|means| means == Means::Http);
        assert_eq!(only, Reach::new(["a.ca http"]));
    }

    #[test]
    fn nomme_les_places_a_attendre() {
        let reach = Reach::new(["a.ca", "ha:8123", "cam:*", "https://* media"]);
        let places: Vec<_> = reach.places().collect();
        assert_eq!(places, [("a.ca", 443), ("ha", 8_123), ("cam", 443)]);
    }

    #[test]
    fn l_etoile_ne_couvre_pas_la_maison() {
        let rules = ["https://* media", "http://* media"];
        for (url, expected) in [
            ("https://radio.exemple/flux", true),
            ("http://1.1.1.1/flux", true),
            ("http://192.168.1.1/", false),
            ("http://127.0.0.1:8080/", false),
            ("http://[::1]/", false),
            ("http://[::ffff:192.168.1.1]/", false),
            ("http://169.254.169.254/", false),
            ("http://100.100.0.1/", false),
        ] {
            let found = permits(&rules, Means::Media, url);
            assert_eq!(found, expected.then_some(Permit::Public), "{url}");
        }
        assert_eq!(permits(&rules, Means::Http, "https://a.ca"), None);
        // Seulement chiffré : une adresse en clair reste refusée.
        assert_eq!(permits(&rules[..1], Means::Media, "http://a.ca"), None);
    }

    #[test]
    fn refuse_une_regle_mal_ecrite_ou_trop_large() {
        for wrong in [
            "",
            "*",
            "*:*",
            "192.168.1.*",
            "*.ca",
            "a.ca:x",
            "a.ca ftp",
            "https://a.ca",
            "http://*:80",
            ":80",
        ] {
            assert_eq!(Rule::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn se_relit_telle_qu_ecrite() {
        let media = BTreeSet::from([Means::Media]);
        assert_eq!(Rule::write("https://*", &media), "https://* media");
        assert_eq!(Rule::write(" a.ca ", &Means::usual()), "a.ca");
        assert_eq!(Rule::write("a.ca", &BTreeSet::new()), "a.ca");
        for (rule, width) in [
            ("a.ca:80", Width::Narrow),
            ("a.ca:* media", Width::Device),
            ("https://* media", Width::Secure),
            ("http://*", Width::Clear),
        ] {
            assert_eq!(Rule::parse(rule).unwrap().width(), width);
        }
    }
}
