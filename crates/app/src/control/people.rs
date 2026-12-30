//! Ce que chacun voit et peut changer, et les gestes sur les profils.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError};

use albertos_admin::device::Offer;
use albertos_admin::{Backend, Change};
use albertos_core::Error;
use albertos_core::config::{Config, HomePage, PEOPLE, Secret};
use albertos_core::people::{
    People, Person, Place, Who, base_of, check_password, copy_for, owner_of,
};
use albertos_core::reminder::{Reminder, Viewer};
use albertos_core::vault::Credential;
use albertos_host::Status;
use albertos_i18n::tr;

use super::Control;

fn reserved() -> Error {
    Error::config(tr!("Réservé à un administrateur"))
}

fn not_yours() -> Error {
    Error::config(tr!("Ce n’est pas à toi"))
}

impl Control {
    /// Le même appareil, vu et réglé par `who`.
    #[must_use]
    pub fn acting_for(&self, who: Who) -> Self {
        Self {
            who: Some(who),
            inner: Arc::clone(&self.inner),
        }
    }

    pub(super) fn need_admin(&self) -> Result<(), Error> {
        self.may_rule("")
    }

    pub(super) fn may_rule(&self, owner: &str) -> Result<(), Error> {
        if self.who().rules(owner) {
            return Ok(());
        }
        Err(if owner.is_empty() {
            reserved()
        } else {
            not_yours()
        })
    }

    /// Identifiant `id`, si la personne peut le changer.
    pub(super) fn own_credential(&self, id: &str) -> Result<Credential, Error> {
        let mut known = self.credentials().into_iter();
        known.find(|known| known.id == id).ok_or_else(not_yours)
    }

    /// Modules à montrer : ceux de la maison qui sont permis, et l'exemplaire de la personne.
    #[must_use]
    pub fn installed(&self) -> Vec<Status> {
        let who = self.who();
        let mut all = self.inner.modules.status();
        all.retain(|status| {
            who.sees(owner_of(&status.id)) && self.inner.modules.admits(&who, &status.id, None)
        });
        all
    }

    /// Widgets proposés par les modules que `who` peut voir.
    pub(super) fn offers(&self, who: &Who) -> BTreeMap<String, Offer> {
        let known = self.inner.widgets.lock();
        let mut known = known.unwrap_or_else(PoisonError::into_inner).clone();
        known.retain(|module, _| who.sees(owner_of(module)));
        known
    }

    /// Vrai si la tuile de `module` peut se montrer à qui est devant l'écran.
    #[must_use]
    pub fn shows(&self, module: &str) -> bool {
        // Celle des tâches est faite ici, déjà pour lui.
        module == crate::works::TILE || self.inner.modules.is_open(module)
    }

    /// Minuteurs, rappels et tâches à montrer. À distance, rien n'est annoncé de ce qui est à un
    /// autre ; à l'écran, « Pour Léa ».
    pub(crate) fn schedule(&self) -> Vec<Reminder> {
        let Some(who) = &self.who else {
            return self.inner.reminders.shown();
        };
        let closed = self.closed(who);
        let mut all = self.inner.reminders.list();
        all.retain(|item| {
            let module = item.key.split('/').next().unwrap_or_default();
            who.sees(&item.owner) && !(item.owner.is_empty() && closed.contains(module))
        });
        all
    }

    pub(crate) fn may_touch(&self, id: u64) -> Result<(), Error> {
        let all = self.inner.reminders.list();
        let known = all.iter().any(|item| item.id == id);
        let shown = match self.who {
            None => self.inner.reminders.can_touch(id),
            Some(_) => self.schedule().iter().any(|item| item.id == id),
        };
        // Déjà parti, le geste dira lui-même qu'il n'y a plus rien.
        if shown || !known {
            Ok(())
        } else {
            Err(not_yours())
        }
    }

    fn closed(&self, who: &Who) -> BTreeSet<String> {
        let modules = self.config().modules.into_keys();
        modules
            .filter(|id| owner_of(id).is_empty() && !self.inner.modules.admits(who, id, None))
            .collect()
    }

    /// Dit à tout ce qui montre quelque chose qui est devant l'écran.
    pub(crate) fn look(&self) {
        self.inner.modules.set_who(self.inner.people.who());
        self.tell_reminders();
        self.show(&self.config());
    }

    fn tell_reminders(&self) {
        let who = self.inner.people.who();
        let names = self.inner.people.list().into_iter();
        self.inner.reminders.set_viewer(Viewer {
            names: names.map(|person| (person.id, person.name)).collect(),
            closed: self.closed(&who),
            who,
        });
    }

    /// Ouvre le profil de `person`, dont le NIP vient d'être vérifié, ou revient à la maison. Ce
    /// que disait la conversation d'avant est oublié.
    pub fn change_person(&self, person: Option<&Person>) {
        match person {
            Some(person) => self.inner.people.settle(&person.id),
            None => self.inner.people.leave(),
        }
        self.inner.assistant.forget();
        self.look();
    }

    /// Applique les réglages des modules. Un administrateur n'est jamais écarté de l'un d'eux.
    pub(super) fn give_modules(&self, config: &Config) {
        let admins = self.inner.people.list().into_iter();
        let admins: Vec<String> = admins
            .filter(|person| person.admin)
            .map(|person| person.id)
            .collect();
        let mut config = config.clone();
        for module in config.modules.values_mut() {
            if let Some(members) = &mut module.members {
                members.extend(admins.iter().cloned());
            }
        }
        self.inner.modules.set_config(&config);
        // Ce qui est permis sans profil a pu changer.
        self.tell_reminders();
    }

    /// Change un profil. Rend le code de secours, quand il y en a un nouveau à noter.
    ///
    /// # Errors
    ///
    /// Échoue si la personne n'en a pas le droit, ou si le changement est refusé.
    pub(super) fn alter(&self, change: Change) -> Result<Option<String>, Error> {
        let people = &self.inner.people;
        let who = self.who();
        let first = people.is_empty();
        let rescue = match change {
            Change::Add {
                name,
                pin,
                color,
                admin,
                password,
            } => {
                self.need_admin()?;
                // Refusé d'abord : le profil ne doit pas rester à moitié fait.
                if !password.is_empty() {
                    check_password(password.reveal())?;
                }
                let (person, rescue) = people.add(&name, pin.reveal(), color, admin)?;
                if person.admin && !password.is_empty() {
                    people.set_password(&person.id, password.reveal())?;
                }
                rescue
            }
            Change::Edit {
                id,
                name,
                color,
                admin,
            } => {
                let known = people.find(&id).ok_or_else(not_yours)?;
                // Chacun son prénom et sa couleur ; ses droits, jamais lui-même.
                if !who.is_admin() && (who.id() != id || known.admin != admin) {
                    return Err(reserved());
                }
                people.edit(&id, &name, color, admin)?;
                None
            }
            Change::Pin { id, pin } => {
                if !who.is_admin() && who.id() != id {
                    return Err(reserved());
                }
                people.set_pin(&id, pin.reveal())?;
                None
            }
            Change::Password { id, password } => {
                if !who.is_admin() {
                    return Err(reserved());
                }
                people.set_password(&id, password.reveal())?;
                None
            }
            Change::Remove { id } => {
                self.need_admin()?;
                self.remove_person(&id)?;
                None
            }
            Change::Rescue => {
                self.need_admin()?;
                Some(people.renew_rescue()?)
            }
        };
        if first && !people.is_empty() {
            // Il ne servira plus : chacun a son NIP. Retiré, il ne traîne pas dans un fichier.
            self.change(|config| config.admin.code = Secret::default())?;
        }
        self.give_modules(&self.config());
        self.look();
        Ok(rescue)
    }

    /// Supprime un profil, avec tout ce qui lui appartient.
    fn remove_person(&self, id: &str) -> Result<(), Error> {
        let inner = &self.inner;
        if inner.people.here().is_some_and(|person| person.id == id) {
            return Err(Error::config(tr!(
                "Ce profil est ouvert à l’écran : ferme-le d’abord"
            )));
        }
        // D'abord : s'il est le dernier administrateur, rien ne doit s'effacer.
        inner.people.remove(id)?;
        self.change(|config| {
            config.modules.retain(|key, _| owner_of(key) != id);
            config.display.hidden.retain(|key, _| owner_of(key) != id);
            config.display.pages.retain(|page| page.owner != id);
            for module in config.modules.values_mut() {
                if let Some(members) = &mut module.members {
                    members.remove(id);
                }
            }
        })?;
        inner.modules.forget_person(id)?;
        inner.reminders.forget_owner(id)?;
        self.forget_talks_of(id);
        inner.memory.close(id);
        inner.database.forget_owner(id)?;
        let folder = inner.folder.join(PEOPLE).join(id);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::config(tr!("dossier du profil non effacé")).with_source(error))
            }
            _ => Ok(()),
        }
    }

    /// Prépare l'exemplaire du module `base` pour la personne présente, ou l'éteint. Ce qu'il
    /// gardait reste.
    ///
    /// # Errors
    ///
    /// Échoue si aucun profil n'est ouvert ou si l'écriture échoue.
    pub fn take_module(&self, base: &str, on: bool) -> Result<(), Error> {
        let who = self.who();
        if who.id().is_empty() || !self.inner.modules.admits(&who, base, None) {
            return Err(reserved());
        }
        let key = copy_for(base_of(base), who.id());
        self.change(|config| {
            config.modules.entry(key).or_default().enabled = on;
        })?;
        self.give_modules(&self.config());
        Ok(())
    }

    /// Change les pages que voit la personne ; les autres restent telles quelles, à la suite.
    ///
    /// # Errors
    ///
    /// Échoue si elle touche à une page qui n'est pas à elle, ou si l'écriture échoue.
    pub fn change_pages(&self, edit: impl FnOnce(&mut Vec<HomePage>)) -> Result<(), Error> {
        let who = self.who();
        self.change_as(|config| {
            let pages = std::mem::take(config.display.home_mut());
            let (mut seen, others): (Vec<_>, Vec<_>) =
                pages.into_iter().partition(|page| who.sees(&page.owner));
            edit(&mut seen);
            seen.extend(others);
            config.display.pages = seen;
        })
    }

    /// Comme [`Control::change`], si la personne a le droit de faire ce changement.
    ///
    /// # Errors
    ///
    /// Échoue si elle ne l'a pas, ou si l'écriture échoue.
    pub fn change_as(&self, edit: impl FnOnce(&mut Config)) -> Result<(), Error> {
        let before = self.config();
        let mut after = before.clone();
        edit(&mut after);
        restrict(&self.who(), &before, &after)?;
        self.change(|config| *config = after)
    }

    /// Vérifie un NIP tapé à l'écran.
    ///
    /// # Errors
    ///
    /// Échoue si ce n'est pas le bon, ou s'il faut attendre.
    pub fn check_pin(&self, id: &str, pin: &str) -> Result<Person, Error> {
        self.inner.people.verify(id, pin, Place::Screen)
    }

    /// Personnes de la maison.
    #[must_use]
    pub fn household(&self) -> &People {
        &self.inner.people
    }
}

/// Vérifie que `who` a le droit de passer de `before` à `after`.
///
/// Un administrateur règle tout, sauf ce qui est à un autre. Les autres ne changent que leurs
/// modules, leurs pages et ce que l'écran laisse à tous : sa taille, sa lumière et le son.
pub(super) fn restrict(who: &Who, before: &Config, after: &Config) -> Result<(), Error> {
    let foreign = |key: &str| !who.sees(owner_of(key));
    let others = |config: &Config| {
        let modules = config.modules.iter().filter(|(key, _)| foreign(key));
        let hidden = config.display.hidden.iter().filter(|(key, _)| foreign(key));
        let pages = config.display.pages.iter();
        (
            modules
                .map(|(key, own)| (key.clone(), own.clone()))
                .collect::<Vec<_>>(),
            hidden
                .map(|(key, own)| (key.clone(), own.clone()))
                .collect::<Vec<_>>(),
            pages
                .filter(|page| !who.sees(&page.owner))
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    if others(before) != others(after) {
        return Err(not_yours());
    }
    if who.is_admin() {
        return Ok(());
    }
    // Ce qui reste une fois ôté ce qu'il peut changer doit être pareil.
    let mine = |key: &str| !who.id().is_empty() && owner_of(key) == who.id();
    let rest = |config: &Config| {
        let mut rest = config.clone();
        rest.modules.retain(|key, _| !mine(key));
        rest.display.hidden.retain(|key, _| !mine(key));
        // Une page de la maison peut recevoir ses widgets, qu'il est seul à voir.
        rest.display.home_mut();
        rest.display.pages.retain(|page| !mine_page(who, page));
        for page in &mut rest.display.pages {
            for column in std::iter::once(&mut page.layout)
                .chain(&mut page.other_layouts)
                .flatten()
            {
                column.retain(|[module, _]| !mine(module));
            }
        }
        rest.display.scale = 0;
        rest.display.settings_scale = 0;
        rest.display.brightness = 0;
        rest.display.reduce_motion = false;
        rest.audio = albertos_core::config::Audio::default();
        rest
    };
    if rest(before) == rest(after) {
        Ok(())
    } else {
        Err(reserved())
    }
}

fn mine_page(who: &Who, page: &HomePage) -> bool {
    !who.id().is_empty() && page.owner == who.id()
}
