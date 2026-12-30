//! Identifiants dont un module se sert, sans jamais les voir.
//!
//! Ceux que la personne a saisis dans ses réglages lui viennent avec eux. Les autres sont dans
//! le [coffre](albertos_core::vault) : il doit les demander, et un toucher les lui prête.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_core::Error;
use albertos_core::config::{Channel, Secret};
use albertos_core::people::owner_of;
use albertos_core::reach::Reach;
use albertos_core::reminder::{Button, Post, Reminders, wall};
use albertos_core::vault::{Content, Credential, Kind, Need, Vault};
use albertos_i18n::tr;
use serde::Serialize;

use crate::accounts::Accounts;
use crate::permission::{HOUSE, Touch};

/// Secret saisi dans les réglages du module, ou prêté le temps d'un appel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    /// Ce que le module reçoit à la place, comme `settings/token`.
    pub(crate) id: String,
    /// Nom du réglage.
    pub(crate) label: String,
    pub(crate) secret: Secret,
    /// Où il peut partir.
    pub(crate) reach: Reach,
}

/// Identifiant trouvé, prêt à placer dans une requête.
pub(crate) struct Found {
    pub(crate) content: Content,
    pub(crate) reach: Reach,
    /// Compte en ligne : son jeton d'accès reste à demander, avec ces droits.
    pub(crate) account: Option<Vec<String>>,
}

/// Ce qu'un identifiant montre au module.
pub(crate) struct Summary {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: Kind,
    pub(crate) service: String,
    pub(crate) ready: bool,
}

/// Échec d'une demande du module.
#[derive(Debug)]
pub(crate) enum Refusal {
    Denied,
    Pending,
    Unknown,
    Expired,
    Failed(String),
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        tracing::warn!(%error, "{}", tr!("identifiant refusé"));
        Self::Failed(error.message().to_owned())
    }
}

/// Identifiants d'un module en marche.
#[derive(Clone)]
pub(crate) struct Keyring {
    pub(crate) module: String,
    /// Son nom affiché.
    pub(crate) source: String,
    pub(crate) own: Vec<Own>,
    pub(crate) vault: Option<Vault>,
    pub(crate) accounts: Option<Accounts>,
    pub(crate) needs: Needs,
}

impl Keyring {
    fn vault(&self) -> Result<&Vault, Refusal> {
        let missing =
            || Refusal::Failed(tr!("le coffre des identifiants ne répond pas").to_owned());
        self.vault.as_ref().ok_or_else(missing)
    }

    /// Identifiant `id`, s'il est à ce module ou lui est prêté. `lent` passe avant : c'est ce
    /// que la personne est en train de saisir.
    pub(crate) fn find(&self, id: &str, lent: &[Own]) -> Result<Found, Refusal> {
        if let Some(own) = lent.iter().chain(&self.own).find(|own| own.id == id) {
            return Ok(Found {
                content: Content {
                    username: String::new(),
                    secret: own.secret.clone(),
                },
                reach: own.reach.clone(),
                account: None,
            });
        }
        let vault = self.vault()?;
        // Un même identifiant peut servir à plusieurs besoins, chacun avec ses adresses.
        let loans = vault.loans(&self.module)?;
        let mut loans = loans.into_iter().filter(|loan| loan.credential.id == id);
        let first = loans.next().ok_or(Refusal::Unknown)?;
        if !first.credential.ready {
            return Err(Refusal::Expired);
        }
        let (mut hosts, mut scopes) = (first.need.hosts, first.need.scopes);
        for loan in loans {
            hosts.extend(loan.need.hosts);
            scopes.extend(loan.need.scopes);
        }
        if let Err(error) = vault.touch(id, wall()) {
            tracing::debug!(%error, "{}", tr!("dernier usage non noté"));
        }
        if first.credential.kind == Kind::Account {
            return Ok(Found {
                content: Content {
                    username: first.content.username,
                    secret: Secret::default(),
                },
                reach: Reach::new(hosts),
                account: Some(scopes),
            });
        }
        Ok(Found {
            content: first.content,
            reach: Reach::new(hosts),
            account: None,
        })
    }

    /// Rend un identifiant du coffre, effacé si aucun autre module ne s'en sert.
    pub(crate) fn release(&self, id: &str) -> Result<(), Refusal> {
        let vault = self.vault()?;
        let mine = vault.loans(&self.module)?;
        if !mine.iter().any(|loan| loan.credential.id == id) {
            return Err(Refusal::Unknown);
        }
        vault.release(id, &self.module)?;
        Ok(())
    }

    /// Tous ceux dont le module peut se servir.
    pub(crate) fn granted(&self) -> Vec<Summary> {
        let own = self.own.iter().map(|own| Summary {
            id: own.id.clone(),
            name: own.label.clone(),
            kind: Kind::Token,
            service: String::new(),
            ready: true,
        });
        let loans = self.vault.as_ref().map(|vault| vault.loans(&self.module));
        let loans = loans.and_then(Result::ok).unwrap_or_default();
        let mut seen = BTreeSet::new();
        let loans = loans
            .into_iter()
            .map(|loan| loan.credential)
            .filter(|credential| seen.insert(credential.id.clone()))
            .map(|credential| Summary {
                id: credential.id,
                name: credential.label,
                kind: credential.kind,
                service: credential.service,
                ready: credential.ready,
            });
        own.chain(loans).collect()
    }

    /// Cherche de quoi répondre à `need`, sinon le demande à la personne.
    pub(crate) fn request(
        &self,
        need: Need,
        why: String,
        gesture: bool,
    ) -> Result<String, Refusal> {
        if need.kind == Kind::Account && !Accounts::accepts(&need) {
            let wrong = tr!("ce compte ne peut pas servir vers ces adresses");
            return Err(Refusal::Failed(wrong.to_owned()));
        }
        let vault = self.vault()?;
        let loans = vault.loans(&self.module)?;
        let wanted = |known: &Need| {
            // Une adresse ou un droit de plus demande un nouvel accord.
            known.name == need.name
                && known.kind == need.kind
                && known.service.eq_ignore_ascii_case(&need.service)
                && need.hosts.iter().all(|host| known.hosts.contains(host))
                && need.scopes.iter().all(|scope| known.scopes.contains(scope))
        };
        if let Some(loan) = loans.into_iter().find(|loan| wanted(&loan.need)) {
            return if loan.credential.ready {
                Ok(loan.credential.id)
            } else {
                Err(Refusal::Expired)
            };
        }
        if !gesture && vault.is_refused(&self.module, &need.name)? {
            return Err(Refusal::Denied);
        }
        self.needs
            .ask(vault, &self.module, &self.source, need, why, gesture)?;
        Err(Refusal::Pending)
    }
}

/// Identifiant qu'un module attend de la personne.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Wanting {
    /// Identifiant du module.
    pub module: String,
    /// Son nom affiché.
    pub source: String,
    /// Ce qu'il cherche.
    pub need: Need,
    /// Raison, dite par le module.
    pub why: String,
    #[serde(skip)]
    token: String,
    /// Celui que propose le premier bouton.
    #[serde(skip)]
    fitting: Option<String>,
}

/// Réponse lue sur un bouton.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Use(String),
    Open,
    Refuse,
}

const CHANNEL: &str = "credential";
/// Début du nom d'une notification de compte perdu.
const LOST: &str = "perdu/";
pub(crate) const USE: &str = "host-lend:";
const OPEN: &str = "host-choose:";
const REFUSE: &str = "cancel-lend:";
/// Demandes en attente d'un module.
const MAX_WANTING: usize = 5;

/// Demandes d'identifiants en attente. Les clones désignent les mêmes.
#[derive(Clone)]
pub(crate) struct Needs {
    reminders: Reminders,
    open: Arc<Mutex<Vec<Wanting>>>,
    asked: Arc<Mutex<BTreeSet<(String, String)>>>,
}

impl Needs {
    /// Retire les demandes d'avant le démarrage : leurs boutons ne mènent plus à rien.
    pub(crate) fn new(reminders: Reminders) -> Self {
        let prefix = format!("{HOUSE}/{CHANNEL}/");
        for item in reminders.list() {
            if let Some(id) = item.key.strip_prefix(&prefix) {
                drop(reminders.withdraw(HOUSE, CHANNEL, id));
            }
        }
        Self {
            reminders,
            open: Arc::default(),
            asked: Arc::default(),
        }
    }

    pub(crate) fn list(&self) -> Vec<Wanting> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.clone()
    }

    fn ask(
        &self,
        vault: &Vault,
        module: &str,
        source: &str,
        need: Need,
        why: String,
        gesture: bool,
    ) -> Result<(), Refusal> {
        let first = {
            let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
            asked.insert((module.to_owned(), need.name.clone()))
        };
        if !first && !gesture {
            // Toujours à l'écran, ou écartée sans réponse.
            return Ok(());
        }
        let mut token = [0; 16];
        getrandom::fill(&mut token).map_err(|error| Refusal::Failed(error.to_string()))?;
        let token = crate::modules::digest(&token);
        // Un compte à qui il manque un droit repasse d'abord par la page du service.
        // Celui de la personne passe avant celui de la maison.
        let owner = owner_of(module);
        let mut fitting = vault.fitting(owner, &need)?;
        if !owner.is_empty() {
            fitting.extend(vault.fitting("", &need)?);
        }
        let fitting = fitting.into_iter().find(|known| known.covers(&need));
        let id = format!("{module}/{}", need.name);
        let mut buttons = Vec::new();
        if let Some(known) = &fitting {
            buttons.push(Button {
                id: format!("{USE}{token}"),
                label: tr!("Utiliser « {name} »", name = known.label),
            });
        }
        buttons.push(Button {
            id: format!("{OPEN}{token}"),
            label: tr!("Choisir ou ajouter").to_owned(),
        });
        buttons.push(Button {
            id: format!("{REFUSE}{token}"),
            label: tr!("Refuser").to_owned(),
        });
        let post = Post {
            owner: owner.to_owned(),
            module: HOUSE.to_owned(),
            source: "AlbertOS".to_owned(),
            channel: CHANNEL.to_owned(),
            topic: String::new(),
            id: id.clone(),
            title: tr!(
                "{source} demande un identifiant : {service}",
                source,
                service = need.service
            ),
            body: tr!(
                "{why}\nIl servira seulement vers : {hosts}. {source} ne verra pas le mot de passe.",
                why = why,
                hosts = need.hosts.join(", "),
                source
            )
            .trim()
            .to_owned(),
            buttons,
            ..Post::default()
        };
        let wanting = Wanting {
            module: module.to_owned(),
            source: source.to_owned(),
            need,
            why,
            token,
            fitting: fitting.map(|known| known.id),
        };
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|other| other.module != module || other.need.name != wanting.need.name);
        if open.iter().filter(|other| other.module == module).count() >= MAX_WANTING {
            return Err(Refusal::Failed(tr!("trop de demandes en cours").to_owned()));
        }
        open.push(wanting);
        drop(open);
        let shown = self.reminders.withdraw(HOUSE, CHANNEL, &id);
        shown.and_then(|()| self.reminders.post(post, &Channel::default()))?;
        Ok(())
    }

    /// Lit un bouton touché : la demande, si elle attend encore, avec la réponse.
    pub(crate) fn answer(
        &self,
        button: &str,
        may: impl Fn(&str) -> bool,
    ) -> Touch<(Wanting, Choice)> {
        let known = [USE, OPEN, REFUSE];
        let mut known = known
            .into_iter()
            .filter_map(|kind| Some((kind, button.strip_prefix(kind)?)));
        let Some((kind, token)) = known.next() else {
            return Touch::Elsewhere;
        };
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let found = open.iter().find(|wanting| wanting.token == token).cloned();
        drop(open);
        if found.as_ref().is_some_and(|wanting| !may(&wanting.module)) {
            return Touch::Reserved;
        }
        let answer = found.and_then(|wanting| {
            let choice = match kind {
                USE => Choice::Use(wanting.fitting.clone()?),
                OPEN => Choice::Open,
                _ => Choice::Refuse,
            };
            Some((wanting, choice))
        });
        answer.map_or(Touch::Expired, Touch::Found)
    }

    /// Retire une demande qui a reçu sa réponse, et la rend.
    pub(crate) fn settle(&self, module: &str, need: &str) -> Option<Wanting> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let place = open
            .iter()
            .position(|wanting| wanting.module == module && wanting.need.name == need)?;
        let wanting = open.remove(place);
        drop(open);
        drop(
            self.reminders
                .withdraw(HOUSE, CHANNEL, &format!("{module}/{need}")),
        );
        Some(wanting)
    }

    /// Prévient que le compte `credential` est à reconnecter.
    pub(crate) fn tell_lost(&self, credential: &Credential) {
        let post = Post {
            owner: credential.owner.clone(),
            module: HOUSE.to_owned(),
            source: "AlbertOS".to_owned(),
            channel: CHANNEL.to_owned(),
            topic: String::new(),
            id: format!("{LOST}{}", credential.id),
            title: tr!("Reconnecte {name}", name = credential.label),
            body: tr!(
                "{service} ne veut plus de ce compte. Reconnecte-le dans Réglages > Identifiants.",
                service = credential.service
            ),
            ..Post::default()
        };
        if let Err(error) = self.reminders.post(post, &Channel::default()) {
            tracing::warn!(%error, "{}", tr!("compte perdu non signalé"));
        }
    }

    /// Le compte `id` marche de nouveau : retire la notification.
    pub(crate) fn found(&self, id: &str) {
        drop(
            self.reminders
                .withdraw(HOUSE, CHANNEL, &format!("{LOST}{id}")),
        );
    }

    /// Oublie tout de `module`.
    pub(crate) fn forget(&self, module: &str) {
        for wanting in self.list() {
            if wanting.module == module {
                self.settle(module, &wanting.need.name);
            }
        }
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.retain(|(owner, _)| owner != module);
    }
}
