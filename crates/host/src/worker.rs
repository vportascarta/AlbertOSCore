use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use albertos_core::attachment::Attachment;
use albertos_core::journal::{Kind, Recorder};
use albertos_core::reach::Reach;
use albertos_core::tool::ToolOutput;
use albertos_core::work::{Outcome, Running as Work, Works};
use albertos_core::{Error, Event, widget};
use albertos_i18n::tr;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until};
use wasmtime::component::Component;

use crate::bindings::exports::albertos::module::guest::Picture as Image;
use crate::files::Folder;
use crate::instance::{Failure, Granted, Instance, MAX_MEMORY, Notifier, Runtime, Stage};
use crate::keyring::{Keyring, Own};
use crate::manifest::Manifest;
use crate::network::{Incoming, ready};
use crate::permission::{Permission, Rights};
use crate::storage::Drawer;
use crate::task::{Tasks, number};

/// Écart minimal entre deux tuiles : regroupe une rafale de changements d'état.
const MIN_REFRESH: Duration = Duration::from_millis(500);
/// Période de rafraîchissement la plus courte qu'un module peut demander.
const MIN_PERIOD: u64 = 10;
/// Premier nouvel essai après une tuile en échec ; l'attente double ensuite.
const FIRST_RETRY: Duration = Duration::from_secs(2);
/// Attente la plus longue entre deux essais.
const MAX_RETRY: Duration = Duration::from_mins(1);
/// Demandes en attente ; elles viennent d'une seule personne à la fois.
const QUEUE: usize = 16;

/// Ce qu'un appel a de plus que le module : un élément de liste que l'on règle n'est pas
/// encore enregistré.
#[derive(Default)]
pub(crate) struct Loan {
    /// Adresses qu'il peut joindre.
    pub(crate) reach: Reach,
    /// Mots de passe saisis : le module n'en reçoit que l'identifiant.
    pub(crate) keys: Vec<Own>,
}

impl std::fmt::Debug for Loan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loan")
            .field("reach", &self.reach)
            .field("keys", &self.keys.len())
            .finish()
    }
}

/// Demande adressée à un module.
#[derive(Debug)]
pub(crate) enum Request {
    Call {
        tool: String,
        args: String,
        /// Vrai si une personne attend la réponse.
        asked: bool,
        /// Prêté le temps de l'appel.
        lent: Loan,
        reply: oneshot::Sender<Result<ToolOutput, Error>>,
    },
    Action(String),
    /// La personne a répondu à une permission.
    Permission(Permission, bool),
    /// Un identifiant répond à un besoin, ou n'y répond plus.
    Credential(String, Option<String>),
    /// Une tâche a fini, avec ce qu'elle a donné.
    Task(u32, Outcome, String),
}

/// Ce qu'il faut pour lancer, et relancer, un module.
#[derive(Clone)]
pub(crate) struct Program {
    pub(crate) runtime: Runtime,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) component: Component,
    pub(crate) reach: Reach,
    pub(crate) settings: String,
    pub(crate) recorder: Recorder,
    pub(crate) notifier: Notifier,
    /// Base du module, s'il en a demandé une.
    pub(crate) drawer: Option<Drawer>,
    /// Médias de l'appareil, s'il en a.
    pub(crate) stage: Option<Stage>,
    pub(crate) folder: Folder,
    pub(crate) rights: Rights,
    pub(crate) keyring: Keyring,
    pub(crate) works: Works,
    /// Vrai si l'assistant peut regarder une image.
    pub(crate) sight: Arc<AtomicBool>,
    /// Durée permise à une tâche.
    pub(crate) limit: Duration,
}

/// Images d'une réponse données au modèle, et octets de chacune.
const MAX_IMAGES: usize = 4;
const MAX_IMAGE: usize = 2 * 1024 * 1024;

type Running = (Instance, mpsc::Receiver<Incoming>);

impl Program {
    /// Crée un exemplaire : celui qui répond, avec de quoi lancer des `tasks`, ou celui qui
    /// fait `work`.
    pub(crate) async fn start(
        &self,
        tasks: Option<Tasks>,
        work: Option<Arc<Work>>,
    ) -> Result<Running, Error> {
        let start = self.runtime.start(
            &self.id,
            &self.component,
            self.reach.clone(),
            MAX_MEMORY,
            self.recorder.clone(),
            Some(Granted {
                notifier: self.notifier.clone(),
                drawer: self.drawer.clone(),
                stage: self.stage.clone(),
                folder: self.folder.clone(),
                rights: self.rights.clone(),
                keyring: self.keyring.clone(),
                tasks,
                work,
                sight: Arc::clone(&self.sight),
            }),
        );
        let (mut instance, inbox) = start.await?;
        instance.configure(&self.settings).await?;
        Ok((instance, inbox))
    }
}

/// Module en marche ; l'abandonner l'arrête.
#[derive(Debug)]
pub(crate) struct Handle {
    pub(crate) name: String,
    pub(crate) manifest: Manifest,
    pub(crate) requests: mpsc::Sender<Request>,
    pub(crate) drawer: Option<Drawer>,
}

/// Lance `program` ; rend la main une fois le module initialisé.
pub(crate) async fn spawn(
    program: Program,
    manifest: Manifest,
    events: mpsc::UnboundedSender<Event>,
) -> Result<Handle, Error> {
    let (requests, queue) = mpsc::channel(QUEUE);
    let tasks = Tasks {
        works: program.works.clone(),
        queue: requests.downgrade(),
        limit: program.limit,
        current: Arc::default(),
        program: Box::new(program.clone()),
    };
    let running = program.start(Some(tasks.clone()), None).await?;
    // Ce que faisait le module quand il s'est arrêté : à lui de voir s'il recommence.
    for work in program.works.untold(&program.id) {
        let lost = Request::Task(number(work.id), Outcome::Interrupted, String::new());
        // Une file pleine ne perd que des tâches déjà perdues.
        drop(requests.try_send(lost));
    }
    let handle = Handle {
        name: program.name.clone(),
        manifest: manifest.clone(),
        requests,
        drawer: program.drawer.clone(),
    };
    let worker = Worker {
        period: Duration::from_secs(manifest.refresh_seconds.max(MIN_PERIOD)),
        program,
        tasks,
        events,
        due: Instant::now(),
        refreshed: None,
        failures: 0,
    };
    tokio::spawn(worker.run(running, queue));
    Ok(handle)
}

/// Images d'une réponse, pour le modèle : peu, petites, et vraiment des images.
fn seen(images: Vec<Image>) -> Vec<Attachment> {
    let small = images
        .into_iter()
        .filter(|image| image.data.len() <= MAX_IMAGE);
    let known = small.filter_map(|image| Attachment::image(&image.alt, Arc::new(image.data)));
    known.take(MAX_IMAGES).collect()
}

struct Worker {
    program: Program,
    tasks: Tasks,
    events: mpsc::UnboundedSender<Event>,
    period: Duration,
    /// Prochain rafraîchissement.
    due: Instant,
    refreshed: Option<Instant>,
    /// Tuiles en échec d'affilée.
    failures: u32,
}

impl Worker {
    async fn run(mut self, running: Running, mut queue: mpsc::Receiver<Request>) {
        let mut running = Some(running);
        // Au démarrage de l'appareil, le réseau arrive après les modules : sans lui, la
        // première tuile échouerait. Les demandes, elles, sont servies tout de suite.
        let reach = self.program.reach.clone();
        let network = ready(reach, self.program.runtime.limits.network);
        tokio::pin!(network);
        let mut waiting = true;
        loop {
            let Some((mut instance, mut inbox)) = running.take() else {
                // En panne : répondre aux demandes jusqu'à la relance.
                let retry = Instant::now() + self.program.runtime.limits.restart;
                loop {
                    tokio::select! {
                        () = sleep_until(retry) => break,
                        request = queue.recv() => match request {
                            Some(request) => refuse(request),
                            None => return,
                        }
                    }
                }
                match self.program.start(Some(self.tasks.clone()), None).await {
                    Ok(started) => {
                        self.due = Instant::now();
                        running = Some(started);
                    }
                    Err(error) => {
                        tracing::warn!(module = %self.program.id, %error, "{}", tr!("relance impossible"));
                    }
                }
                continue;
            };
            let result = tokio::select! {
                request = queue.recv() => match request {
                    Some(request) => self.serve(&mut instance, request).await,
                    None => return,
                },
                Some(event) = inbox.recv() => match instance.receive(event).await {
                    Ok(true) => {
                        self.soon();
                        Ok(())
                    }
                    Ok(false) => Ok(()),
                    Err(failure) => Err(failure),
                },
                () = &mut network, if waiting => {
                    waiting = false;
                    Ok(())
                }
                () = sleep_until(self.due), if !waiting => self.refresh(&mut instance).await,
            };
            match result {
                Err(Failure::Crash(error)) => {
                    tracing::warn!(module = %self.program.id, %error, "{}", tr!("module arrêté"));
                    let delay = self.program.runtime.limits.restart.as_secs();
                    let summary = tr!("module arrêté, relance dans {delay} s", delay);
                    self.program.recorder.record(
                        Kind::Lifecycle,
                        &summary,
                        &error.to_string(),
                        true,
                        None,
                    );
                }
                Err(Failure::Refused(message)) => {
                    tracing::warn!(module = %self.program.id, message, "{}", tr!("module en échec"));
                    running = Some((instance, inbox));
                }
                Ok(()) => running = Some((instance, inbox)),
            }
        }
    }

    /// Avance le rafraîchissement, sans dépasser la cadence permise.
    fn soon(&mut self) {
        let earliest = self
            .refreshed
            .map_or_else(Instant::now, |last| last + MIN_REFRESH);
        self.due = self.due.min(earliest);
    }

    async fn refresh(&mut self, instance: &mut Instance) -> Result<(), Failure> {
        self.due = Instant::now() + self.period;
        let result = instance.refresh().await;
        let now = Instant::now();
        self.refreshed = Some(now);
        let widgets = result.and_then(|tile| {
            widget::parse(&tile).map_err(|error| Failure::Refused(error.to_string()))
        });
        if widgets.is_err() {
            // Le réseau, ou le service, revient souvent tout seul.
            self.due = now + retry_delay(self.failures, self.period);
            self.failures = self.failures.saturating_add(1);
        } else {
            self.failures = 0;
        }
        let widgets = widgets?;
        self.emit(Event::Tile {
            module: self.program.id.clone(),
            source: self.program.name.clone(),
            widgets,
        });
        Ok(())
    }

    async fn serve(&mut self, instance: &mut Instance, request: Request) -> Result<(), Failure> {
        match request {
            Request::Call {
                tool,
                args,
                asked,
                lent,
                reply,
            } => {
                let (answer, outcome) = match instance.call(&tool, &args, asked, lent).await {
                    Ok(result) => {
                        let output = widget::parse(&result.widgets).map(|widgets| ToolOutput {
                            source: self.program.name.clone(),
                            summary: result.summary,
                            widgets,
                            images: seen(result.images),
                        });
                        (output, Ok(()))
                    }
                    Err(Failure::Refused(message)) => (Err(Error::tool(message)), Ok(())),
                    Err(Failure::Crash(error)) => (
                        Err(Error::tool(error.message().to_owned())),
                        Err(Failure::Crash(error)),
                    ),
                };
                // Une liste changée dans l'administration change souvent la tuile.
                if answer.is_ok() && matches!(tool.rsplit_once('/'), Some((_, "save" | "delete"))) {
                    self.soon();
                }
                // La demande a pu être interrompue entre-temps.
                drop(reply.send(answer));
                outcome
            }
            Request::Permission(permission, granted) => {
                let changed = instance.permitted(permission.name(), granted).await;
                self.told(changed)
            }
            Request::Credential(need, id) => {
                let changed = instance.supplied(&need, id).await;
                self.told(changed)
            }
            Request::Task(id, outcome, answer) => {
                let changed = instance.ended(id, outcome, &answer).await;
                self.told(changed)
            }
            Request::Action(id) => {
                let result = instance.action(&id).await;
                if let Err(failure) = &result {
                    let reason = match failure {
                        Failure::Refused(message) => message.as_str(),
                        Failure::Crash(error) => error.message(),
                    };
                    self.emit(Event::Failure(tr!(
                        "{name} : {reason}",
                        name = self.program.name,
                        reason
                    )));
                } else {
                    self.emit(Event::Acted);
                }
                self.soon();
                result
            }
        }
    }

    /// Avance la tuile si le module dit qu'elle doit changer.
    fn told(&mut self, changed: Result<bool, Failure>) -> Result<(), Failure> {
        if changed? {
            self.soon();
        }
        Ok(())
    }

    fn emit(&self, event: Event) {
        // L'interface a pu se fermer : le module n'a alors plus rien à montrer.
        drop(self.events.send(event));
    }
}

/// Attente avant de redemander une tuile, quand `failures` échecs précédaient celui-ci.
fn retry_delay(failures: u32, period: Duration) -> Duration {
    FIRST_RETRY
        .saturating_mul(2_u32.saturating_pow(failures))
        .min(MAX_RETRY)
        .min(period)
}

fn refuse(request: Request) {
    if let Request::Call { reply, .. } = request {
        // La demande a pu être interrompue entre-temps.
        drop(reply.send(Err(Error::tool(tr!(
            "le module redémarre, réessaie bientôt"
        )))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_essais_s_espacent_sans_depasser_la_periode() {
        let delays = |period| {
            [0, 1, 2, 4, 5, u32::MAX]
                .map(|failures| retry_delay(failures, Duration::from_secs(period)).as_secs())
        };
        assert_eq!(delays(900), [2, 4, 8, 32, 60, 60]);
        assert_eq!(delays(10), [2, 4, 8, 10, 10, 10]);
    }
}
