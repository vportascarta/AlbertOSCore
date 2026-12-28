//! Travaux en arrière-plan : ce qui tourne, où il en est, comment l'arrêter, et ce qu'il en
//! reste une fois fini.
//!
//! Chaque travail est écrit à son début puis à sa fin. Un appareil qui s'éteint entre les
//! deux le retrouve donc sans fin : il est marqué interrompu, et rien ne repart seul.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use albertos_i18n::tr;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::Event;
use crate::database::Database;
use crate::people::{Who, owner_of};
use crate::reminder::wall;

/// Travaux finis que l'on garde.
const MAX_ENDED: usize = 30;
/// Écart entre deux annonces d'un même avancement : l'écran n'en montre pas plus.
const PACE: Duration = Duration::from_millis(500);
/// Longueur d'un titre, puis d'un message ou d'une raison.
const MAX_TITLE: usize = 80;
const MAX_TEXT: usize = 300;

/// Sorte de travail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Nature {
    /// Tâche programmée, faite par l'assistant.
    #[default]
    Task,
    /// Notification que l'assistant analyse.
    Notice,
    /// Calcul d'un module.
    Module,
    /// Téléchargement.
    Download,
}

/// Comment un travail a fini.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Jusqu'au bout.
    Done,
    /// En échec ; [`Work::reason`] dit pourquoi.
    Failed,
    /// Arrêté par quelqu'un.
    Stopped,
    /// L'appareil ou le module a redémarré.
    Interrupted,
}

impl Outcome {
    /// Nom affiché.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Done => tr!("Terminée"),
            Self::Failed => tr!("En échec"),
            Self::Stopped => tr!("Arrêtée"),
            Self::Interrupted => tr!("Interrompue"),
        }
    }
}

/// Un travail, en cours tant que `outcome` est absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    /// Numéro.
    pub id: u64,
    /// À qui il est ; vide pour la maison.
    pub owner: String,
    /// Sorte.
    pub nature: Nature,
    /// Module qui le fait, par son identifiant ; vide pour l'assistant ou l'appareil.
    pub source: String,
    /// Qui le fait, tel que montré.
    pub name: String,
    /// Sur quoi il porte.
    pub title: String,
    /// Début, en millisecondes depuis 1970.
    pub since: u64,
    /// Fin.
    pub ended: Option<u64>,
    /// Durée permise, en millisecondes ; 0 s'il n'y en a pas à montrer.
    pub limit: u64,
    /// Part faite, entre 0 et 1, si elle est connue.
    pub part: Option<f32>,
    /// Ce qu'il fait en ce moment.
    pub message: String,
    /// Comment il a fini.
    pub outcome: Option<Outcome>,
    /// Ce qu'il a donné, ou pourquoi il a échoué.
    pub reason: String,
    /// Trace de la conversation, 0 s'il n'y en a pas.
    pub trace: u64,
    /// Tâche programmée d'où il vient, 0 sinon.
    pub reminder: u64,
    /// Vrai une fois sa fin dite au module.
    pub told: bool,
}

struct Item {
    work: Work,
    stop: watch::Sender<bool>,
    /// Dernière annonce de son avancement.
    shown: Option<Instant>,
    /// Vrai si une annonce attend la fin du délai.
    late: bool,
}

struct Inner {
    items: Mutex<Vec<Item>>,
    database: Database,
    events: mpsc::UnboundedSender<Event>,
    /// Qui regarde l'écran.
    viewer: Mutex<Who>,
}

/// Tous les travaux de l'appareil ; les clones désignent les mêmes.
#[derive(Clone)]
pub struct Works {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Works {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Works")
            .field("count", &self.lock().len())
            .finish_non_exhaustive()
    }
}

fn short(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

impl Works {
    /// Relit les derniers travaux ; ceux qui tournaient encore sont interrompus.
    pub(crate) fn open(
        database: Database,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<Self, crate::Error> {
        let mut items = Vec::new();
        for (id, content) in database.works()? {
            let Ok(mut work) = serde_json::from_str::<Work>(&content) else {
                database.forget_work(id)?;
                continue;
            };
            work.id = id;
            let lost = work.outcome.is_none();
            if lost {
                work.outcome = Some(Outcome::Interrupted);
                work.ended = Some(wall());
            }
            items.push(Item {
                work,
                stop: watch::Sender::new(false),
                shown: None,
                late: false,
            });
        }
        let works = Self {
            inner: Arc::new(Inner {
                items: Mutex::new(items),
                database,
                events,
                viewer: Mutex::default(),
            }),
        };
        for work in works.list() {
            works.persist(&work);
        }
        Ok(works)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Item>> {
        self.inner
            .items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn persist(&self, work: &Work) {
        let saved = serde_json::to_string(work)
            .map_err(|error| crate::Error::tool(tr!("travail non enregistré")).with_source(error))
            .and_then(|content| self.inner.database.save_work(work.id, &content));
        if let Err(error) = saved {
            tracing::warn!(%error, "{}", tr!("travail non enregistré"));
        }
    }

    fn publish(&self) {
        // L'interface a pu se fermer.
        drop(self.inner.events.send(Event::Works(self.shown())));
    }

    fn publish_in(&self, id: u64, wait: Duration) {
        let works = self.clone();
        let later = async move {
            tokio::time::sleep(wait).await;
            if let Some(item) = works.lock().iter_mut().find(|item| item.work.id == id) {
                item.late = false;
                item.shown = Some(Instant::now());
            }
            works.publish();
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(later);
        } else if let Some(item) = self.lock().iter_mut().find(|item| item.work.id == id) {
            // Sans minuterie, la prochaine annonce s'en charge.
            item.late = false;
        }
    }

    pub(crate) fn set_viewer(&self, who: Who) {
        *self
            .inner
            .viewer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = who;
        self.publish();
    }

    /// Ceux que peut voir qui regarde l'écran.
    #[must_use]
    pub fn shown(&self) -> Vec<Work> {
        let viewer = self.inner.viewer.lock();
        let who = viewer.unwrap_or_else(PoisonError::into_inner).clone();
        let mut list = self.list();
        list.retain(|work| who.sees(&work.owner));
        list
    }

    /// Ceux en cours, le plus ancien d'abord, puis les finis, le dernier d'abord.
    #[must_use]
    pub fn list(&self) -> Vec<Work> {
        let items = self.lock();
        let all = || items.iter().map(|item| item.work.clone());
        let mut list: Vec<Work> = all().filter(|work| work.outcome.is_none()).collect();
        let mut ended: Vec<Work> = all().filter(|work| work.outcome.is_some()).collect();
        ended.sort_by_key(|work| std::cmp::Reverse((work.ended, work.id)));
        list.append(&mut ended);
        list
    }

    /// Commence un travail. Le rendre sans l'avoir fini le marque interrompu.
    #[must_use]
    pub fn begin(&self, work: Work) -> Running {
        let owner = if work.owner.is_empty() {
            owner_of(&work.source).to_owned()
        } else {
            work.owner
        };
        let mut work = Work {
            owner,
            title: short(&work.title, MAX_TITLE),
            since: wall(),
            ended: None,
            outcome: None,
            ..work
        };
        let content = serde_json::to_string(&work).unwrap_or_default();
        work.id = self
            .inner
            .database
            .add_work(&content)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "{}", tr!("travail non enregistré"));
                // Sans base, il lui faut quand même un numéro à lui.
                self.lock()
                    .iter()
                    .map(|item| item.work.id)
                    .max()
                    .unwrap_or(0)
                    + 1
            });
        let (stop, stopped) = watch::channel(false);
        let id = work.id;
        self.lock().push(Item {
            work,
            stop,
            shown: None,
            late: false,
        });
        self.publish();
        Running {
            works: self.clone(),
            id,
            stopped,
            ended: false,
        }
    }

    /// Demande au travail `id` de s'arrêter ; rend faux s'il est déjà fini.
    #[must_use]
    pub fn stop(&self, id: u64) -> bool {
        let items = self.lock();
        let mut running = items.iter().filter(|item| item.work.outcome.is_none());
        running.find(|item| item.work.id == id).is_some_and(|item| {
            item.stop.send_replace(true);
            true
        })
    }

    /// Travaux interrompus du module `source`, chacun rendu une seule fois.
    #[must_use]
    pub fn untold(&self, source: &str) -> Vec<Work> {
        let mut lost = Vec::new();
        for item in self.lock().iter_mut() {
            let work = &mut item.work;
            if work.source == source && work.outcome == Some(Outcome::Interrupted) && !work.told {
                work.told = true;
                lost.push(work.clone());
            }
        }
        for work in &lost {
            self.persist(work);
        }
        lost
    }

    /// Arrête et oublie ce que faisait le module `source`.
    pub fn forget(&self, source: &str) {
        self.drop_ended(|work| work.source == source);
        for item in self.lock().iter().filter(|item| item.work.source == source) {
            item.stop.send_replace(true);
        }
        self.publish();
    }

    /// Oublie les travaux finis d'`owner`, ou ceux de la maison.
    pub fn clear(&self, owner: &str) {
        self.drop_ended(|work| work.owner == owner);
        self.publish();
    }

    /// Arrête et oublie ce qui est à `owner`.
    pub(crate) fn forget_owner(&self, owner: &str) {
        self.drop_ended(|work| work.owner == owner);
        for item in self.lock().iter().filter(|item| item.work.owner == owner) {
            item.stop.send_replace(true);
        }
        self.publish();
    }

    fn drop_ended(&self, gone: impl Fn(&Work) -> bool) {
        let mut ids = Vec::new();
        self.lock().retain(|item| {
            let leaves = item.work.outcome.is_some() && gone(&item.work);
            if leaves {
                ids.push(item.work.id);
            }
            !leaves
        });
        for id in ids {
            if let Err(error) = self.inner.database.forget_work(id) {
                tracing::warn!(%error, "{}", tr!("travail non effacé"));
            }
        }
    }

    fn end(&self, id: u64, outcome: Outcome, reason: &str, told: bool) {
        let ended = {
            let mut items = self.lock();
            let Some(item) = items.iter_mut().find(|item| item.work.id == id) else {
                return;
            };
            let work = &mut item.work;
            work.outcome = Some(outcome);
            work.ended = Some(wall());
            work.reason = short(reason, MAX_TEXT);
            work.message.clear();
            work.told = told;
            work.clone()
        };
        self.persist(&ended);
        let old = self.list();
        let old = old.iter().filter(|work| work.outcome.is_some());
        let old: Vec<u64> = old.skip(MAX_ENDED).map(|work| work.id).collect();
        self.drop_ended(|work| old.contains(&work.id));
        self.publish();
    }
}

/// Un travail en cours, tenu par ce qui le fait.
#[derive(Debug)]
pub struct Running {
    works: Works,
    id: u64,
    stopped: watch::Receiver<bool>,
    ended: bool,
}

impl Running {
    /// Numéro du travail.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Dit où il en est ; rend vrai s'il faut s'arrêter.
    #[must_use]
    pub fn progress(&self, part: Option<f32>, message: &str) -> bool {
        let mut items = self.works.lock();
        let item = items.iter_mut().find(|item| item.work.id == self.id);
        let wait = item.and_then(|item| {
            item.work.part = part
                .filter(|part| part.is_finite())
                .map(|part| part.clamp(0.0, 1.0));
            item.work.message = short(message, MAX_TEXT);
            let since = item.shown.map_or(PACE, |shown| shown.elapsed());
            if since >= PACE {
                item.shown = Some(Instant::now());
                return Some(Duration::ZERO);
            }
            (!std::mem::replace(&mut item.late, true)).then(|| PACE.saturating_sub(since))
        });
        drop(items);
        match wait {
            None => {}
            Some(Duration::ZERO) => self.works.publish(),
            // Le dernier mot d'une rafale se montre aussi : rien d'autre ne viendra peut-être.
            Some(wait) => self.works.publish_in(self.id, wait),
        }
        *self.stopped.borrow()
    }

    /// Vrai si quelqu'un a demandé l'arrêt.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        *self.stopped.borrow()
    }

    /// Attend que quelqu'un demande l'arrêt.
    pub async fn stopped(&self) {
        let mut stopped = self.stopped.clone();
        if stopped.wait_for(|stopped| *stopped).await.is_err() {
            // Oublié : plus personne ne peut l'arrêter.
            std::future::pending::<()>().await;
        }
    }

    /// Finit le travail ; `told` dit que son module l'apprend par ailleurs.
    pub fn finish(mut self, outcome: Outcome, reason: &str, told: bool) {
        self.ended = true;
        self.works.end(self.id, outcome, reason, told);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.ended {
            self.works.end(self.id, Outcome::Interrupted, "", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(folder: &std::path::Path) -> Works {
        let database = Database::open(&folder.join("history.db")).unwrap();
        Works::open(database, mpsc::unbounded_channel().0).unwrap()
    }

    #[tokio::test]
    async fn le_dernier_avancement_d_une_rafale_se_montre() {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("history.db")).unwrap();
        let (events, mut received) = mpsc::unbounded_channel();
        let running = Works::open(database, events)
            .unwrap()
            .begin(named("Rafale", "a.b"));
        for step in 0..100 {
            assert!(!running.progress(None, &step.to_string()));
        }
        tokio::time::sleep(PACE * 2).await;
        let mut seen = Vec::new();
        while let Ok(Event::Works(list)) = received.try_recv() {
            seen.push(list[0].message.clone());
        }
        // Le début, la première étape, puis la dernière : pas cent annonces.
        assert_eq!(seen, ["", "0", "99"]);
    }

    fn named(title: &str, source: &str) -> Work {
        Work {
            title: title.to_owned(),
            source: source.to_owned(),
            nature: Nature::Module,
            ..Work::default()
        }
    }

    #[tokio::test]
    async fn un_travail_se_suit_s_arrete_et_se_retient() {
        let folder = tempfile::tempdir().unwrap();
        let works = open(folder.path());
        let first = works.begin(named("Un", "a.b"));
        let second = works.begin(named("Deux", "a.b"));
        assert!(!first.progress(Some(4.0), "en route"));
        assert_eq!(works.list()[0].part, Some(1.0));
        assert!(works.stop(first.id()));
        first.stopped().await;
        assert!(first.progress(None, "") && first.is_stopped() && !second.is_stopped());
        let id = first.id();
        first.finish(Outcome::Stopped, "", true);
        assert!(!works.stop(id), "déjà fini");
        // L'appareil s'éteint avant la fin du second.
        std::mem::forget(second);
        drop(works);

        let works = open(folder.path());
        let state = |works: &Works| -> Vec<(String, Option<Outcome>)> {
            let list = works.list().into_iter();
            list.map(|work| (work.title, work.outcome)).collect()
        };
        assert!(state(&works).contains(&("Un".to_owned(), Some(Outcome::Stopped))));
        assert!(state(&works).contains(&("Deux".to_owned(), Some(Outcome::Interrupted))));
        assert_eq!(works.untold("autre").len(), 0);
        assert_eq!(works.untold("a.b").len(), 1);
        // Dit une seule fois, même après un autre redémarrage.
        assert_eq!(works.untold("a.b").len(), 0);
        assert_eq!(open(folder.path()).untold("a.b").len(), 0);

        for count in 0..MAX_ENDED + 5 {
            let running = works.begin(named(&count.to_string(), "c.d"));
            running.finish(Outcome::Done, "", true);
        }
        assert_eq!(works.list().len(), MAX_ENDED);
        works.forget("c.d");
        assert_eq!(works.list().len(), 0);
    }
}
