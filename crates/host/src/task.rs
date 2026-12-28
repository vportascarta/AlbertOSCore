//! Travail long d'un module, dans un second exemplaire : le premier continue de répondre.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use albertos_core::work::{Nature, Outcome, Running, Work, Works};
use albertos_i18n::tr;
use tokio::sync::mpsc::WeakSender;
use tokio::time::{sleep, timeout};

use crate::bindings::albertos::module::tasks::Error;
use crate::instance::Failure;
use crate::worker::{Program, Request};

/// Temps laissé à une tâche pour s'arrêter d'elle-même.
const GRACE: Duration = Duration::from_secs(5);
/// Écart entre deux regards sur le module : s'il s'arrête, sa tâche aussi.
const LOOK: Duration = Duration::from_millis(250);
/// Priorité du calcul : la voix, l'écran et la musique passent avant.
const NICE: i32 = 10;
/// Taille de ce que reçoit une tâche.
const MAX_ARGS: usize = 1024 * 1024;

/// De quoi lancer les tâches d'un module.
#[derive(Clone)]
pub(crate) struct Tasks {
    pub(crate) program: Box<Program>,
    pub(crate) works: Works,
    /// Demandes du module : fermées, il s'est arrêté.
    pub(crate) queue: WeakSender<Request>,
    /// Durée permise.
    pub(crate) limit: Duration,
    /// Travail en cours, 0 s'il n'y en a pas.
    pub(crate) current: Arc<AtomicU64>,
}

impl Tasks {
    pub(crate) fn start(&self, name: String, args: String, title: &str) -> Result<u32, Error> {
        if name.is_empty() || title.trim().is_empty() || args.len() > MAX_ARGS {
            let message = tr!("il faut un nom, un titre, et 1 Mo d’arguments au plus");
            return Err(Error::Failed(message.to_owned()));
        }
        // Retenu d'abord : le même module ne peut pas en lancer deux à la fois.
        let free = self
            .current
            .compare_exchange(0, u64::MAX, Ordering::SeqCst, Ordering::SeqCst);
        if free.is_err() {
            return Err(Error::Busy);
        }
        let running = self.works.begin(Work {
            nature: Nature::Module,
            source: self.program.id.clone(),
            name: self.program.name.clone(),
            title: title.to_owned(),
            limit: u64::try_from(self.limit.as_millis()).unwrap_or(0),
            ..Work::default()
        });
        let id = running.id();
        self.current.store(id, Ordering::SeqCst);
        let (task, runtime) = (self.clone(), tokio::runtime::Handle::current());
        // Un fil à part, moins prioritaire que le reste de l'appareil.
        let thread = std::thread::Builder::new().name("tache".to_owned());
        let spawned = thread.spawn(move || {
            if let Err(error) = rustix::process::nice(NICE) {
                tracing::debug!(%error, "priorité inchangée");
            }
            runtime.block_on(task.carry(running, &name, &args));
        });
        if let Err(error) = spawned {
            self.current.store(0, Ordering::SeqCst);
            return Err(Error::Failed(error.to_string()));
        }
        Ok(number(id))
    }

    pub(crate) fn stop(&self, task: u32) -> Result<(), Error> {
        let id = self.current.load(Ordering::SeqCst);
        if id != 0 && number(id) == task && self.works.stop(id) {
            return Ok(());
        }
        Err(Error::Failed(
            tr!("cette tâche n’est plus en cours").to_owned(),
        ))
    }

    async fn carry(self, running: Running, name: &str, args: &str) {
        let running = Arc::new(running);
        let id = running.id();
        let (outcome, answer) = self.run(&running, name, args).await;
        self.current.store(0, Ordering::SeqCst);
        let queue = self.queue.upgrade();
        // Le module arrêté l'apprendra à son retour.
        let told = queue.is_some();
        if let Some(running) = Arc::into_inner(running) {
            let shown = if outcome == Outcome::Failed {
                &answer
            } else {
                ""
            };
            running.finish(outcome, shown, told);
        }
        if let Some(queue) = queue {
            // Il a pu s'arrêter entre-temps.
            drop(queue.send(Request::Task(number(id), outcome, answer)).await);
        }
    }

    async fn run(&self, running: &Arc<Running>, name: &str, args: &str) -> (Outcome, String) {
        let work = async {
            let (mut instance, _inbox) = self
                .program
                .start(None, Some(Arc::clone(running)))
                .await
                .map_err(Failure::Crash)?;
            instance.run(name, args).await
        };
        let stop = async {
            running.stopped().await;
            sleep(GRACE).await;
        };
        let gone = async {
            while self.queue.upgrade().is_some() {
                sleep(LOOK).await;
            }
        };
        let minutes = self.limit.as_secs() / 60;
        tokio::select! {
            done = timeout(self.limit, work) => match done {
                Err(_elapsed) => (
                    Outcome::Failed,
                    tr!("arrêtée après {minutes} minutes, la durée permise", minutes),
                ),
                Ok(_) if running.is_stopped() => (Outcome::Stopped, String::new()),
                Ok(Ok(answer)) => (Outcome::Done, answer),
                Ok(Err(Failure::Refused(message))) => (Outcome::Failed, message),
                Ok(Err(Failure::Crash(error))) => (Outcome::Failed, error.message().to_owned()),
            },
            () = stop => (Outcome::Stopped, String::new()),
            () = gone => (Outcome::Interrupted, String::new()),
        }
    }
}

/// Numéro d'un travail, tel que le module le connaît.
pub(crate) fn number(id: u64) -> u32 {
    u32::try_from(id & u64::from(u32::MAX)).unwrap_or(0)
}
