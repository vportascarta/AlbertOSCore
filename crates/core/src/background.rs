//! Ce qui se passe sans que personne n'ait rien demandé : sonneries et tâches.

use std::collections::HashSet;
use std::time::Duration;

use tokio::time::{sleep, timeout};

use crate::Error;
use crate::clock;
use crate::config::Notify;
use crate::conversation::Origin;
use crate::reminder::{Job, Kind, Reminder, Reminders};
use crate::sound::Sound;
use crate::voice::Session;

/// Temps que met une sonnerie à se taire une fois arrêtée.
const CHECK: Duration = Duration::from_millis(50);
/// Attente avant de revoir si l'assistant est libre.
const BUSY: Duration = Duration::from_millis(300);
/// Attente après un son qui n'a pas pu être joué.
const RETRY: Duration = Duration::from_secs(5);
/// Une tâche plus longue est abandonnée.
const MAX_TASK: Duration = Duration::from_mins(5);
/// Fait sonner ce qui arrive et mène les tâches programmées, sans fin.
///
/// `settings` est relu à chaque fois : un réglage vaut dès la prochaine sonnerie.
pub async fn run(
    session: Session,
    reminders: Reminders,
    settings: impl Fn() -> Notify + Send + Sync,
) {
    tokio::join!(
        reminders.clone().run(),
        ring(&session, &reminders, &settings),
        work(&session, &reminders),
    );
}

/// Sonne et lit, sans jamais couper une conversation.
async fn ring(session: &Session, reminders: &Reminders, settings: &impl Fn() -> Notify) {
    let mut said: HashSet<u64> = HashSet::new();
    loop {
        reminders.wait_for_ring().await;
        if session.is_busy() {
            sleep(BUSY).await;
            continue;
        }
        let ringing = reminders.ringing();
        said.retain(|id| ringing.iter().any(|item| item.id == *id));
        let settings = settings();
        // Ce que la personne a choisi sonne toujours ; ce qu'une tâche trouve la nuit
        // attend le matin, à l'écran.
        let asleep = settings.quiet && is_night(clock::now().hour());
        let aloud = |item: &Reminder| !(asleep && matches!(item.kind, Kind::Notice | Kind::Module));
        let timer = ringing.iter().any(|item| item.kind == Kind::Timer);
        let known = ringing.iter().all(|item| said.contains(&item.id));
        if settings.sound && ringing.iter().any(aloud) {
            let sound = async {
                match (timer, known) {
                    // Annoncé une fois, un minuteur sonne ensuite sans interruption.
                    (true, true) => session.repeat(Sound::Alarm).await,
                    (true, false) => session.play(Sound::Alarm).await,
                    (false, _) => session.play(Sound::Notification).await,
                }
            };
            tokio::select! {
                result = sound => {
                    if result.is_err() {
                        note(result);
                        // Sans haut-parleur, insister ne ferait que remplir le journal.
                        sleep(RETRY).await;
                    }
                }
                // Arrêté, il se tait aussitôt ; rejoint par un autre, il l'annonce.
                () = changed(reminders, &ringing) => continue,
            }
        }
        for item in ringing {
            if said.insert(item.id) && settings.speak && aloud(&item) && !session.is_busy() {
                note(session.read(&item.announcement()).await);
            }
            // Un minuteur insiste ; le reste ne se dit qu'une fois.
            if item.kind != Kind::Timer {
                reminders.hush(item.id);
            }
        }
        if timer && (known || !settings.sound) {
            // Sans son, ou haut-parleur en panne : ne pas tourner à vide.
            sleep(BUSY).await;
        }
    }
}

/// Attend que ce qui sonne ne soit plus `ringing`.
async fn changed(reminders: &Reminders, ringing: &[Reminder]) {
    let ids = |list: &[Reminder]| list.iter().map(|item| item.id).collect::<Vec<_>>();
    while ids(&reminders.ringing()) == ids(ringing) {
        sleep(CHECK).await;
    }
}

/// Un haut-parleur absent ne retient pas les notifications, qui restent à l'écran.
fn note(result: Result<(), Error>) {
    if let Err(error) = result {
        tracing::warn!(%error, "notification sans son");
    }
}

/// Vrai de 22 h à 7 h.
fn is_night(hour: i8) -> bool {
    !(7..22).contains(&hour)
}

/// Mène les tâches une à une, quand personne ne parle à l'assistant.
async fn work(session: &Session, reminders: &Reminders) {
    loop {
        let job = reminders.next_job().await;
        while session.is_busy() {
            sleep(BUSY).await;
        }
        let origin = match &job {
            Job::Task(_) => Origin::Task,
            Job::Analysis(..) => Origin::Notice,
        };
        let trace = session.journal().conversations().begin(origin);
        let assistant = session.assistant();
        let work = async {
            match &job {
                Job::Task(task) => assistant.check(&task.body, &trace).await,
                Job::Analysis(post, channel) => assistant.analyze(post, channel, &trace).await,
            }
        };
        let result = timeout(MAX_TASK, work)
            .await
            .unwrap_or_else(|_elapsed| Err(Error::provider("Le modèle a mis trop de temps")));
        if let Err(error) = &result {
            tracing::warn!(?origin, %error, "travail en arrière-plan en échec");
        }
        trace.finish(result.as_ref().err().map(Error::message));
        match &job {
            Job::Task(task) => reminders.report(task, &result),
            Job::Analysis(post, _) => {
                let shown = match &result {
                    Ok(None) => Ok(()),
                    Ok(Some(text)) => reminders.display(post, Some(text), false),
                    // Sans modèle, mieux vaut la notification telle quelle que rien.
                    Err(_) => reminders.display(post, None, false),
                };
                if let Err(error) = shown {
                    tracing::error!(%error, "notification perdue");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_nuit_va_de_22_h_a_7_h() {
        let night: Vec<i8> = (0..24).filter(|hour| is_night(*hour)).collect();
        assert_eq!(night, [0, 1, 2, 3, 4, 5, 6, 22, 23]);
    }
}
