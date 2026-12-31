use std::collections::BTreeSet;

use albertos_core::Error;
use albertos_core::config::{Channel, ChannelMode, ToolMode};
use albertos_core::discover::Sort;
use albertos_core::reach::{Means, Reach, Rule, Width};
use albertos_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::permission::{Permission, Wish};

/// Un module trop bavard ralentit chaque demande : tous ses outils vont au modèle.
const MAX_TOOLS: usize = 32;
/// Canaux de notification, chacun réglable.
const MAX_CHANNELS: usize = 12;
/// Listes réglées dans l'administration.
const MAX_LISTS: usize = 4;

/// Nature d'un réglage, pour le bon champ de saisie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingKind {
    /// Texte libre.
    #[default]
    Text,
    /// Jeton ou mot de passe, jamais réaffiché.
    Secret,
    /// Adresse ; l'enregistrer approuve aussi son hôte.
    Url,
    /// Adresse de courriel.
    Email,
    /// Nombre, avec un point pour les décimales ; voir [`Digits`].
    Number,
    /// Heure, comme `08:45`.
    Time,
    /// Jour, comme `2027-01-14`.
    Date,
    /// Une valeur parmi [`Setting::options`].
    Choice,
    /// `yes` ou `no`.
    Toggle,
}

/// Valeur possible d'un réglage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// Valeur transmise au module.
    pub value: String,
    /// Texte affiché.
    pub label: String,
}

/// Hôte que le module demande à joindre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "AccessForm")]
pub struct Access {
    /// Règle entière, comme `api.ca` ou `https://* media` : c'est elle que l'on approuve.
    pub host: String,
    /// À quoi il sert, pour décider en connaissance de cause.
    pub why: String,
    /// Moyens de l'API par lesquels il sera joint.
    pub means: BTreeSet<Means>,
    /// Largeur, pour avertir ; absente si la règle est mal écrite et ne permettra rien.
    pub width: Option<Width>,
}

/// Un module peut donner l'hôte seul.
#[derive(Deserialize)]
#[serde(untagged)]
enum AccessForm {
    Host(String),
    Full {
        host: String,
        #[serde(default)]
        why: String,
    },
}

impl From<AccessForm> for Access {
    fn from(form: AccessForm) -> Self {
        // Les moyens viennent de la permission où il est écrit.
        match form {
            AccessForm::Host(host) => Self::new(&host, String::new(), &BTreeSet::new()),
            AccessForm::Full { host, why } => Self::new(&host, why, &BTreeSet::new()),
        }
    }
}

impl Access {
    fn new(host: &str, why: String, means: &BTreeSet<Means>) -> Self {
        let host = Rule::write(host, means);
        let rule = Rule::parse(&host);
        Self {
            means: rule
                .as_ref()
                .map_or_else(|| means.clone(), |rule| rule.means().clone()),
            width: rule.map(|rule| rule.width()),
            host,
            why,
        }
    }
}

/// Réglage demandé par un module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// Nom transmis au module.
    pub key: String,
    /// Texte affiché dans l'administration.
    pub label: String,
    /// Explication affichée sous le champ.
    #[serde(default)]
    pub hint: String,
    /// Nature du réglage.
    #[serde(default)]
    pub kind: SettingKind,
    /// Valeur proposée.
    #[serde(default)]
    pub default: String,
    /// Valeurs possibles d'un choix.
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Outil que ce réglage concerne ; vide pour tout le module.
    #[serde(default)]
    pub tool: String,
    /// Ce qu'un nombre accepte.
    #[serde(flatten)]
    pub digits: Digits,
    /// Moyens de joindre l'hôte d'une adresse.
    #[serde(flatten)]
    pub link: Link,
    /// Appareils que la personne peut chercher pour remplir une adresse : `onvif`, ou un
    /// service comme `_home-assistant._tcp`. Le module ne voit que celui qu'elle choisit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub find: String,
}

/// Ce qu'un nombre accepte ; sans rien, il est entier et positif.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digits {
    /// Vrai s'il peut avoir des décimales.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decimal: bool,
    /// Vrai s'il peut être négatif.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
}

/// Ce qu'enregistrer une adresse permet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// Moyens de l'API ; sans aucun, `http` et `websocket`.
    #[serde(default, rename = "for", skip_serializing_if = "BTreeSet::is_empty")]
    pub means: BTreeSet<Means>,
    /// `all` pour permettre tous les ports de cet appareil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Ports>,
}

/// Ports permis avec une adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ports {
    /// Tous ceux de l'appareil : une caméra répond sur plusieurs.
    All,
}

impl Link {
    /// Règle qui permet l'hôte de `address`, si c'est une adresse.
    #[must_use]
    pub fn rule(&self, address: &str) -> Option<String> {
        let host = crate::modules::host_of(address)?;
        let host = match self.ports {
            None => host,
            Some(Ports::All) => format!("{}:*", host.rsplit_once(':')?.0),
        };
        Some(Rule::write(&host, &self.means))
    }
}

/// Outil offert au modèle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// Nom, tel que le modèle l'appelle.
    pub name: String,
    /// Nom affiché ; sinon, `name`.
    #[serde(default)]
    pub title: String,
    /// À quoi il sert.
    pub description: String,
    /// Mode proposé par le module.
    #[serde(default)]
    pub mode: ToolMode,
    /// Vrai s'il agit au lieu de renseigner.
    #[serde(default)]
    pub acts: bool,
    /// Vrai si le module déconseille de l'ouvrir à qui n'a pas de profil. Il ne peut pas
    /// demander l'inverse.
    #[serde(default)]
    pub private: bool,
    /// Schéma JSON des arguments.
    pub parameters: Value,
}

/// À qui sert un module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// À toute la maison : un seul exemplaire.
    House,
    /// À chacun le sien, comme un agenda.
    User,
}

/// Canal de notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topic {
    /// Identifiant, donné à `notify`.
    pub name: String,
    /// Nom affiché ; sinon, `name`.
    #[serde(default)]
    pub title: String,
    /// Ce que ce canal annonce.
    #[serde(default)]
    pub description: String,
    /// Réglage proposé. Un module ne peut pas proposer l'analyse, qui coûte des appels au
    /// modèle : elle devient un simple affichage.
    #[serde(default)]
    pub mode: ChannelMode,
    /// Consigne proposée si la personne choisit l'analyse.
    #[serde(default)]
    pub prompt: String,
}

impl Topic {
    /// Réglage en vigueur : celui de la personne, sinon celui que le module propose.
    #[must_use]
    pub fn settings(&self, chosen: Option<&Channel>) -> Channel {
        let mut channel = chosen.cloned().unwrap_or_else(|| Channel {
            mode: match self.mode {
                ChannelMode::Analyze => ChannelMode::Show,
                mode => mode,
            },
            ..Channel::default()
        });
        if channel.prompt.trim().is_empty() {
            channel.prompt.clone_from(&self.prompt);
        }
        channel
    }

    /// Nom à montrer.
    #[must_use]
    pub fn label(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }
}

/// Champ du formulaire d'une [`List`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// Nom transmis au module.
    pub key: String,
    /// Texte affiché.
    pub label: String,
    /// Explication affichée sous le champ.
    #[serde(default)]
    pub hint: String,
    /// Nature du champ.
    #[serde(default)]
    pub kind: FieldKind,
    /// Valeur d'un nouvel élément : un texte, ou plusieurs pour [`FieldKind::Many`].
    #[serde(default)]
    pub default: Value,
    /// Valeurs possibles d'un choix.
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Vrai s'il ne peut pas rester vide.
    #[serde(default)]
    pub required: bool,
    /// Ce qu'un nombre accepte.
    #[serde(flatten)]
    pub digits: Digits,
    /// Moyens de joindre l'hôte d'une adresse.
    #[serde(flatten)]
    pub link: Link,
    /// Appareils que la personne peut chercher pour remplir une adresse : `onvif`, ou un
    /// service comme `_home-assistant._tcp`. Le module ne voit que celui qu'elle choisit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub find: String,
}

/// Nature d'un champ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldKind {
    /// Texte libre.
    #[default]
    Text,
    /// Heure, comme `08:45`.
    Time,
    /// Une valeur parmi [`Field::options`].
    Choice,
    /// Plusieurs valeurs parmi [`Field::options`].
    Many,
    /// `yes` ou `no`.
    Toggle,
    /// Adresse ; l'enregistrer approuve aussi son hôte.
    Url,
    /// Adresse de courriel.
    Email,
    /// Nombre, avec un point pour les décimales ; voir [`Digits`].
    Number,
    /// Jour, comme `2027-01-14`.
    Date,
    /// Mot de passe : `AlbertOS` le garde, le module ne le rend jamais.
    Secret,
}

/// Éléments que le module garde et que la personne règle dans l'administration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    /// Identifiant, donné au module à chaque geste.
    pub name: String,
    /// Titre affiché.
    pub title: String,
    /// Explication affichée sous le titre.
    #[serde(default)]
    pub hint: String,
    /// Champs du formulaire.
    pub fields: Vec<Field>,
}

/// Ce que le module fait des médias.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Media {
    /// Vrai s'il ouvre des médias dans la page Média.
    pub open: bool,
    /// Présent s'il propose des médias à chercher ou à parcourir.
    pub source: Option<Offer>,
}

/// Source de médias, telle que la page Média la montre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// Nom affiché.
    pub title: String,
    /// Icône, par son nom.
    #[serde(default)]
    pub icon: String,
    /// Vrai si l'on peut y chercher un texte.
    #[serde(default)]
    pub search: bool,
    /// Vrai si l'on peut la parcourir.
    #[serde(default)]
    pub browse: bool,
}

/// Rayon du magasin où ranger un module.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// Appareils de la maison.
    Home,
    /// Musique, vidéo et images.
    Media,
    /// Météo, trajets, nouvelles.
    Info,
    /// Agenda, courriel, listes.
    Organize,
    /// Caméras, alarmes.
    Security,
    /// Le reste, et ce qu'un `AlbertOS` plus récent saura ranger.
    #[default]
    #[serde(other)]
    Other,
}

impl Category {
    /// Chaque rayon, dans l'ordre du magasin.
    pub const ALL: [Self; 6] = [
        Self::Home,
        Self::Media,
        Self::Info,
        Self::Organize,
        Self::Security,
        Self::Other,
    ];

    /// Nom affiché.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Home => tr!("Maison"),
            Self::Media => tr!("Médias"),
            Self::Info => tr!("Infos et trajets"),
            Self::Organize => tr!("Organisation"),
            Self::Security => tr!("Sécurité"),
            Self::Other => tr!("Autres"),
        }
    }
}

/// Ce qu'un module dit de lui-même.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Identifiant, comme `albertos.meteo`, le même d'une version à l'autre ; vide si le
    /// module n'en déclare pas.
    #[serde(default)]
    pub id: String,
    /// Nom affiché.
    pub name: String,
    /// Version du module.
    #[serde(default)]
    pub version: String,
    /// Phrase de présentation.
    #[serde(default)]
    pub description: String,
    /// Qui l'a écrit, tel que le module le dit : rien ne le prouve.
    #[serde(default)]
    pub author: String,
    /// Rayon du magasin.
    #[serde(default)]
    pub category: Category,
    /// Icône, par son nom.
    #[serde(default)]
    pub icon: String,
    /// À qui il sert.
    #[serde(default = "default_scope")]
    pub scope: Vec<Scope>,
    /// Vrai si le module déconseille de l'ouvrir à qui n'a pas de profil.
    #[serde(default)]
    pub private: bool,
    /// Réglages à saisir.
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// Tout ce qu'il demande, avec ses raisons.
    #[serde(default)]
    pub permissions: Vec<Wish>,
    /// Hôtes à approuver : ceux de ses permissions, réunis par [`Manifest::parse`].
    #[serde(default, skip_deserializing)]
    pub hosts: Vec<Access>,
    /// Secondes entre deux rafraîchissements de la tuile.
    #[serde(default = "default_refresh")]
    pub refresh_seconds: u64,
    /// Outils offerts au modèle.
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Vrai si le module veut les couleurs du thème ; il est alors relancé quand il change.
    #[serde(default)]
    pub theme: bool,
    /// Vrai s'il veut le fuseau horaire ; il est alors relancé quand il change.
    #[serde(default)]
    pub zone: bool,
    /// Sortes de notifications que le module peut envoyer.
    #[serde(default)]
    pub channels: Vec<Topic>,
    /// Listes réglées dans l'administration.
    #[serde(default)]
    pub lists: Vec<List>,
    /// Ce que le module fait des médias.
    #[serde(default)]
    pub media: Media,
}

fn default_scope() -> Vec<Scope> {
    vec![Scope::House]
}

fn default_refresh() -> u64 {
    300
}

impl Manifest {
    /// Lit une description et garde ses textes en `language`.
    ///
    /// # Errors
    ///
    /// Échoue si elle est illisible, incomplète, ou se sert de ce qu'elle ne demande pas.
    pub fn parse(json: &str, language: &str) -> Result<Self, Error> {
        let unreadable =
            |error| Error::tool(tr!("description du module illisible")).with_source(error);
        let mut described: Value = serde_json::from_str(json).map_err(unreadable)?;
        choose(&mut described, language);
        let mut manifest: Self = serde_json::from_value(described).map_err(unreadable)?;
        if manifest.name.trim().is_empty() || manifest.tools.len() > MAX_TOOLS {
            return Err(Error::tool(tr!("module sans nom, ou avec trop d'outils")));
        }
        if !manifest.id.is_empty() && !is_module_id(&manifest.id) {
            return Err(Error::tool(tr!(
                "identifiant de module invalide : {id} (attendu : auteur.module, en minuscules, chiffres et tirets, 30 au plus)",
                id = format_args!("{:?}", manifest.id)
            )));
        }
        if manifest.scope.is_empty() {
            return Err(Error::tool(tr!("module qui ne sert à personne")));
        }
        for tool in &manifest.tools {
            if !is_identifier(&tool.name) || !tool.parameters.is_object() {
                return Err(Error::tool(tr!(
                    "outil mal décrit : {name}",
                    name = format_args!("{:?}", tool.name)
                )));
            }
        }
        let is_sound = |list: &List| {
            let mut keys: Vec<&str> = list.fields.iter().map(|field| field.key.as_str()).collect();
            keys.sort_unstable();
            keys.dedup();
            is_identifier(&list.name) && !keys.is_empty() && keys.len() == list.fields.len()
        };
        if manifest.lists.len() > MAX_LISTS || !manifest.lists.iter().all(is_sound) {
            return Err(Error::tool(tr!("liste mal décrite")));
        }
        if manifest.channels.len() > MAX_CHANNELS {
            return Err(Error::tool(tr!("trop de canaux de notification")));
        }
        for channel in &manifest.channels {
            if !is_identifier(&channel.name) {
                return Err(Error::tool(tr!(
                    "canal mal nommé : {name}",
                    name = format_args!("{:?}", channel.name)
                )));
            }
        }
        manifest.check_searches()?;
        manifest.check_permissions()?;
        manifest.hosts = manifest.gather();
        Ok(manifest)
    }

    /// Vrai s'il a un exemplaire pour toute la maison.
    #[must_use]
    pub fn serves_house(&self) -> bool {
        self.scope.contains(&Scope::House)
    }

    /// Vrai s'il a un exemplaire par personne.
    #[must_use]
    pub fn serves_each(&self) -> bool {
        self.scope.contains(&Scope::User)
    }

    /// Permission demandée, avec sa raison.
    #[must_use]
    pub fn wish(&self, permission: Permission) -> Option<&Wish> {
        self.permissions.iter().find(|wish| wish.name == permission)
    }

    /// Vrai si le module garde quelque chose sur l'appareil.
    #[must_use]
    pub fn keeps(&self) -> bool {
        self.wish(Permission::Database)
            .or_else(|| self.wish(Permission::Files))
            .is_some()
    }

    /// Une recherche ne remplit qu'une adresse.
    fn check_searches(&self) -> Result<(), Error> {
        let settings = self.settings.iter();
        let settings = settings.map(|item| (&item.find, item.kind == SettingKind::Url));
        let fields = self.lists.iter().flat_map(|list| &list.fields);
        let fields = fields.map(|field| (&field.find, field.kind == FieldKind::Url));
        for (find, url) in settings.chain(fields) {
            if !find.is_empty() && (!url || Sort::parse(find).is_none()) {
                return Err(Error::tool(tr!(
                    "recherche d’appareils mal décrite : {name}",
                    name = format_args!("{find:?}")
                )));
            }
        }
        Ok(())
    }

    /// Un module qui oublie de demander ce dont il se sert échouerait plus tard, sans que son
    /// auteur sache pourquoi.
    fn check_permissions(&self) -> Result<(), Error> {
        let mut seen = BTreeSet::new();
        for wish in &self.permissions {
            if !seen.insert(wish.name) {
                return Err(Error::tool(tr!(
                    "permission demandée deux fois : {name}",
                    name = wish.name.name()
                )));
            }
            if wish.name.means().is_none() && !wish.hosts.is_empty() {
                return Err(Error::tool(tr!(
                    "la permission {name} n’a pas d’adresses",
                    name = wish.name.name()
                )));
            }
        }
        let mut needed = Vec::new();
        if !self.channels.is_empty() {
            needed.push(Permission::Notifications);
        }
        if self.media.open || self.media.source.is_some() {
            needed.push(Permission::Media);
        }
        match needed.into_iter().find(|name| !seen.contains(name)) {
            Some(missing) => Err(Error::tool(tr!(
                "ce module se sert de {name} sans demander cette permission",
                name = missing.name()
            ))),
            None => Ok(()),
        }
    }

    /// Adresses de toutes les permissions. La même, demandée par `http` et `websocket`, n'en
    /// fait qu'une : la personne la permet d'un geste.
    fn gather(&self) -> Vec<Access> {
        let mut hosts: Vec<Access> = Vec::new();
        for wish in &self.permissions {
            let Some(means) = wish.name.means() else {
                continue;
            };
            for access in &wish.hosts {
                let place = access.host.split_whitespace().next().unwrap_or_default();
                let why = match access.why.as_str() {
                    "" => &wish.why,
                    why => why,
                };
                let same = hosts.iter_mut().find(|known| {
                    means != Means::Media
                        && !known.means.contains(&Means::Media)
                        && known.host.split_whitespace().next() == Some(place)
                });
                match same {
                    Some(known) => {
                        let mut all = known.means.clone();
                        all.insert(means);
                        *known = Access::new(place, known.why.clone(), &all);
                    }
                    None => hosts.push(Access::new(place, why.to_owned(), &[means].into())),
                }
            }
        }
        hosts
    }

    /// Vrai si cette version ne demande rien que `old` ne demandait déjà : ni permission, ni
    /// adresse, ni sorte de notification, ni outil, et aucun outil plus libre qu'avant.
    #[must_use]
    pub fn asks_no_more_than(&self, old: &Self) -> bool {
        let is_url = |setting: &&Setting| setting.kind == SettingKind::Url;
        // Celle dont le module se passait devient nécessaire : la refuser l'arrêterait.
        let permissions = self.permissions.iter().all(|wish| {
            old.wish(wish.name)
                .is_some_and(|known| known.level >= wish.level && known.optional <= wish.optional)
        });
        let known = Reach::new(old.hosts.iter().map(|access| &access.host));
        let hosts = self
            .hosts
            .iter()
            .all(|access| Rule::parse(&access.host).is_none_or(|rule| known.covers(&rule)));
        let addresses = self.settings.iter().filter(is_url).all(|setting| {
            let mut known = old.settings.iter().filter(is_url);
            known.any(|known| known.key == setting.key)
        });
        let channels = self.channels.iter().all(|channel| {
            let mut known = old.channels.iter();
            known.any(|known| known.name == channel.name)
        });
        let tools = self.tools.iter().all(|tool| {
            old.tools.iter().any(|known| {
                known.name == tool.name && known.mode == tool.mode && known.acts == tool.acts
            })
        });
        let media = (old.media.open || !self.media.open)
            && (old.media.source.is_some() || self.media.source.is_none());
        // Un secret devenu un simple texte lui serait donné en clair.
        let secrets = |manifest: &Self| -> BTreeSet<String> {
            let settings = manifest.settings.iter();
            let settings = settings.filter(|setting| setting.kind == SettingKind::Secret);
            settings.map(|setting| setting.key.clone()).collect()
        };
        let kept = secrets(self);
        let mut shown = self
            .settings
            .iter()
            .filter(|item| !kept.contains(&item.key));
        let before = secrets(old);
        let secrets = !shown.any(|setting| before.contains(&setting.key));
        // Une adresse saisie dans une liste permet son hôte, elle aussi.
        let links = |manifest: &Self| -> Vec<(String, Link)> {
            let settings = manifest.settings.iter().filter(is_url);
            let settings = settings.map(|setting| (setting.key.clone(), setting.link.clone()));
            let fields = manifest.lists.iter().flat_map(|list| {
                let urls = list
                    .fields
                    .iter()
                    .filter(|field| field.kind == FieldKind::Url);
                urls.map(|field| (format!("{}/{}", list.name, field.key), field.link.clone()))
            });
            settings.chain(fields).collect()
        };
        let known = links(old);
        let links = links(self).iter().all(|link| known.contains(link));
        permissions && secrets && hosts && addresses && channels && tools && media && links
    }

    /// Titres des outils, tels que la personne les lit.
    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| match tool.title.as_str() {
            "" => tool.name.as_str(),
            title => title,
        })
    }

    /// Noms des outils offerts au modèle.
    pub fn tools(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| tool.name.as_str())
    }
}

/// Remplace chaque texte donné en plusieurs langues par celui de `language`, sinon par le
/// français, sinon par l'anglais.
///
/// Un tel texte est un objet dont les clés sont des codes de langue, comme
/// `{"fr": "Ville", "en": "City"}`.
fn choose(value: &mut Value, language: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| choose(item, language)),
        Value::Object(fields) => {
            let is_code =
                |key: &str| key.len() == 2 && key.bytes().all(|letter| letter.is_ascii_lowercase());
            let translated = (fields.contains_key("fr") || fields.contains_key("en"))
                && fields
                    .iter()
                    .all(|(key, text)| is_code(key) && text.is_string());
            if translated {
                let base = language.split(['-', '_']).next().unwrap_or_default();
                let found = [base, "fr", "en"]
                    .into_iter()
                    .find(|code| fields.contains_key(*code))
                    .and_then(|code| fields.remove(code));
                *value = found.unwrap_or_default();
            } else {
                fields
                    .values_mut()
                    .for_each(|field| choose(field, language));
            }
        }
        _ => {}
    }
}

/// Les API de LLM n'acceptent que ces caractères, et 64 au plus, préfixe compris.
pub(crate) fn is_identifier(name: &str) -> bool {
    (1..=30).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Identifiant déclaré par un module : `auteur.module`.
///
/// Sans `_`, il reste unique une fois le point remplacé dans les noms d'outils.
pub(crate) fn is_module_id(id: &str) -> bool {
    let is_part = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    id.len() <= 30
        && id
            .split_once('.')
            .is_some_and(|(vendor, module)| is_part(vendor) && is_part(module))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_manifeste_piege_ne_l_arrete_pas() {
        let seeds = [
            r#"{"name":"A","id":"a.b","version":"1.2.3","description":"é","tools":[{"name":"a","description":"","parameters":{}}],
                "permissions":[{"name":"network","hosts":["a.ca","*.b.ca"]},{"name":"notifications"}],"channels":[{"name":"x"}]}"#,
            r#"{"name":"A","settings":[{"key":"url","label":"Adresse","kind":"url"},{"key":"n","label":"N","kind":"secret"}]}"#,
        ];
        albertos_hostile::feed_text(&seeds, |json| drop(Manifest::parse(json, "fr")));
    }

    #[test]
    fn un_identifiant_dit_l_auteur_et_le_module() {
        for id in ["albertos.home-assistant", "a.b", "7up.x2"] {
            assert!(is_module_id(id), "{id}");
        }
        for id in [
            "",
            "meteo",
            ".meteo",
            "albertos.",
            "a.b.c",
            "Albertos.meteo",
            "a.-b",
            "a_b.c",
            "a.../x",
            "albertos.un-nom-beaucoup-trop-long",
        ] {
            assert!(!is_module_id(id), "{id}");
        }
    }

    #[test]
    fn refuse_les_descriptions_fautives() {
        assert_eq!(
            Manifest::parse(r#"{"name":"A"}"#, "fr")
                .unwrap()
                .refresh_seconds,
            300
        );
        for json in [
            "",
            "{}",
            r#"{"name":" "}"#,
            r#"{"name":"A","tools":[{"name":"é","description":"","parameters":{}}]}"#,
            r#"{"name":"A","tools":[{"name":"a","description":"","parameters":1}]}"#,
            r#"{"name":"A","permissions":[{"name":"notifications"}],"channels":[{"name":"mes événements"}]}"#,
            r#"{"name":"A","id":"meteo"}"#,
            r#"{"name":"A","permissions":[{"name":"licorne"}]}"#,
            r#"{"name":"A","permissions":[{"name":"files"},{"name":"files"}]}"#,
            r#"{"name":"A","permissions":[{"name":"files","hosts":["a.ca"]}]}"#,
            r#"{"name":"A","channels":[{"name":"infos"}]}"#,
            r#"{"name":"A","media":{"open":true}}"#,
        ] {
            assert!(Manifest::parse(json, "fr").unwrap_err().is_tool(), "{json}");
        }
    }

    #[test]
    fn un_nombre_dit_ce_qu_il_accepte() {
        let read = |kind: &str| {
            let text = format!(
                r#"{{"name":"A","settings":[{{"key":"n","label":"N",{kind}}}],
                "lists":[{{"name":"l","title":"L","fields":[{{"key":"n","label":"N",{kind}}}]}}]}}"#
            );
            Manifest::parse(&text, "fr").unwrap()
        };
        let count = read(r#""kind":"number""#);
        assert_eq!(count.settings[0].digits, Digits::default());
        let shift = read(r#""kind":"number","decimal":true,"negative":true"#);
        let both = Digits {
            decimal: true,
            negative: true,
        };
        assert_eq!(shift.settings[0].digits, both);
        assert_eq!(shift.lists[0].fields[0].digits, both);
        for kind in ["email", "date", "time"] {
            read(&format!(r#""kind":"{kind}""#));
        }
    }

    #[test]
    fn remarque_tout_ce_qu_une_version_demande_de_plus() {
        let read = |more: &str| {
            let json = format!(r#"{{"name":"A","version":"2"{more}}}"#);
            Manifest::parse(&json, "fr").unwrap()
        };
        let full = r#","permissions":[{"name":"database"},{"name":"location"},{"name":"notifications"},
                {"name":"http","hosts":["a.ca"]}],
            "settings":[{"key":"url","label":"U","kind":"url"},{"key":"ville","label":"V"}],
            "channels":[{"name":"c"}],
            "tools":[{"name":"t","description":"","parameters":{},"mode":"ask"}]"#;
        let old = read(full);
        assert!(old.asks_no_more_than(&old));
        // Demander moins, ou un réglage de plus, ne change rien aux permissions.
        assert!(read("").asks_no_more_than(&old));
        assert!(read(r#","settings":[{"key":"pays","label":"P"}]"#).asks_no_more_than(&old));
        for more in [
            r#","permissions":[{"name":"http","hosts":["b.ca"]}]"#,
            r#","permissions":[{"name":"files"}]"#,
            r#","permissions":[{"name":"location","level":"exact"}]"#,
            r#","permissions":[{"name":"websocket","hosts":["a.ca"]}]"#,
            r#","settings":[{"key":"autre","label":"U","kind":"url"}]"#,
            r#","settings":[{"key":"ville","label":"V","kind":"url"}]"#,
            r#","permissions":[{"name":"notifications"}],"channels":[{"name":"d"}]"#,
            r#","tools":[{"name":"u","description":"","parameters":{}}]"#,
            r#","tools":[{"name":"t","description":"","parameters":{}}]"#,
            r#","tools":[{"name":"t","description":"","parameters":{},"mode":"ask","acts":true}]"#,
        ] {
            assert!(!read(more).asks_no_more_than(&old), "{more}");
        }
        let secret = read(r#","settings":[{"key":"cle","label":"C","kind":"secret"}]"#);
        let shown = read(r#","settings":[{"key":"cle","label":"C"}]"#);
        assert!(!shown.asks_no_more_than(&secret));
        assert!(secret.asks_no_more_than(&shown));
        let optional = read(r#","permissions":[{"name":"files","optional":true}]"#);
        let needed = read(r#","permissions":[{"name":"files"}]"#);
        assert!(!needed.asks_no_more_than(&optional));
        assert!(optional.asks_no_more_than(&needed));
    }

    #[test]
    fn une_recherche_ne_remplit_qu_une_adresse() {
        let read = |more: &str| {
            let json = format!(r#"{{"name":"A","settings":[{{"key":"k","label":"K",{more}}}]}}"#);
            Manifest::parse(&json, "fr")
        };
        for good in ["onvif", "_home-assistant._tcp"] {
            read(&format!(r#""kind":"url","find":"{good}""#)).unwrap();
        }
        for wrong in [r#""find":"onvif""#, r#""kind":"url","find":"*""#] {
            read(wrong).unwrap_err();
        }
    }

    #[test]
    fn reunit_les_adresses_des_permissions() {
        let json = r#"{"name":"A","permissions":[
            {"name":"http","why":"Lire","hosts":["a.ca",{"host":"b.ca","why":"Images"}]},
            {"name":"websocket","hosts":["a.ca"]},
            {"name":"media","hosts":["a.ca","https://*"]}]}"#;
        let hosts = Manifest::parse(json, "fr").unwrap().hosts;
        let read: Vec<_> = hosts
            .iter()
            .map(|access| (access.host.as_str(), access.why.as_str()))
            .collect();
        // Sans moyen nommé, « a.ca » reste la règle que la personne a déjà acceptée.
        assert_eq!(
            read,
            [
                ("a.ca", "Lire"),
                ("b.ca http", "Images"),
                ("a.ca media", ""),
                ("https://* media", "")
            ]
        );
    }

    #[test]
    fn choisit_les_textes_de_la_langue() {
        let json = r#"{"name":{"fr":"Météo","en":"Weather"},"description":"Seul",
            "settings":[{"key":"id","label":{"en":"City"},"options":[{"value":"a","label":{"fr":"Un","en":"One"}}]}],
            "tools":[{"name":"t","description":"","parameters":{"properties":{"en":{"type":"string"}}}}]}"#;
        let read = |language: &str| Manifest::parse(json, language).unwrap();
        assert_eq!(read("en-CA").name, "Weather");
        assert_eq!(read("en").settings[0].options[0].label, "One");
        // Une langue absente prend le français, ou l'anglais s'il est seul.
        assert_eq!(read("es").name, "Météo");
        assert_eq!(read("fr").settings[0].label, "City");
        assert_eq!(read("fr").description, "Seul");
        // Un paramètre d'outil nommé « en » n'est pas une traduction.
        assert!(read("fr").tools[0].parameters["properties"]["en"].is_object());
    }

    #[test]
    fn le_choix_de_la_personne_l_emporte() {
        let topic: Topic =
            serde_json::from_str(r#"{"name":"mail","mode":"analyze","prompt":"Trie"}"#).unwrap();
        assert_eq!(topic.settings(None).mode, ChannelMode::Show);
        assert_eq!(topic.label(), "mail");
        let chosen = Channel {
            mode: ChannelMode::Analyze,
            ..Channel::default()
        };
        assert_eq!(topic.settings(Some(&chosen)).prompt, "Trie");
        let own = Channel {
            prompt: "Résume".to_owned(),
            ..chosen
        };
        assert_eq!(topic.settings(Some(&own)).prompt, "Résume");
    }
}
