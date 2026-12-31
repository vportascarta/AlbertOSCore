//! Accès d'un téléphone à une seule tâche, ouvert par un code QR à l'écran.
//!
//! Le téléphone remplit un formulaire, et rien d'autre : la page d'administration lui demande
//! toujours le code. Un seul accès existe à la fois. Il s'arrête dès que l'écran ne montre
//! plus sa page.

use std::fmt::Write;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use albertos_core::config::Secret;
use albertos_host::{Asking, Digits};
use serde::Serialize;
use tokio::time::Instant;

use crate::random;

/// Temps donné pour photographier le code, puis pour remplir la page.
const WAIT: Duration = Duration::from_mins(2);
const FILL: Duration = Duration::from_mins(15);
/// L'écran relit l'accès chaque seconde. Sans nouvelles de lui après ce temps, il montre
/// autre chose.
const SILENCE: Duration = Duration::from_secs(10);
/// Longueur d'une réponse, en octets.
const LONGEST: usize = 8 * 1024;

/// Ce qu'un téléphone peut remplir.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Task {
    /// Ce qui est demandé, comme « Clé d'API ».
    pub title: String,
    /// Explication sous le titre.
    pub about: String,
    /// Champs à remplir.
    pub fields: Vec<Field>,
    /// Compte à ouvrir chez un service, au lieu de champs à remplir.
    pub connect: Option<Connect>,
}

/// Compte à ouvrir sur la page de son service.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Connect {
    /// Nom du service, montré sur le bouton.
    pub service: String,
    /// Page où créer ce compte ; vide s'il n'y a rien à proposer.
    pub sign_up: String,
    /// Ce que la connexion doit donner ; le téléphone n'a pas à le choisir.
    #[serde(skip)]
    pub asking: Asking,
}

/// Champ d'une tâche.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Field {
    /// Nom du champ.
    pub label: String,
    /// Explication sous le champ.
    pub hint: String,
    /// Vrai pour un texte à masquer.
    pub secret: bool,
    /// Ce qu'il attend, pour le bon clavier : `url`, `number`, `time`, `date`, ou un texte.
    pub kind: &'static str,
    /// Ce qu'un nombre accepte.
    #[serde(flatten)]
    pub digits: Digits,
    /// Vrai s'il peut rester vide.
    pub optional: bool,
}

/// Où en est l'accès, vu de l'écran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// Aucun, ou trop vieux.
    Gone,
    /// Le code attend un téléphone.
    Waiting,
    /// Un téléphone est relié.
    Linked,
    /// Les réponses, dans l'ordre des champs. L'accès est terminé.
    Done(Vec<Secret>),
}

/// Pourquoi une réponse est refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// L'accès est terminé.
    Closed,
    /// Un champ manque ou est trop long.
    Incomplete,
}

enum State {
    Waiting { ticket: String },
    Linked { cookie: String },
    Done { answers: Vec<Secret> },
}

struct Pass {
    task: Task,
    state: State,
    until: Instant,
    /// Dernière fois que l'écran a montré cette page.
    shown: Instant,
}

/// L'accès en cours, s'il y en a un.
#[derive(Default)]
pub struct Passes(Mutex<Option<Pass>>);

impl std::fmt::Debug for Passes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Passes").finish_non_exhaustive()
    }
}

/// Suite de `N` octets au hasard, en hexadécimal.
pub(crate) fn token<const N: usize>() -> String {
    let mut token = String::with_capacity(2 * N);
    for byte in random::<N>() {
        write!(token, "{byte:02x}").expect("écrire dans une chaîne n'échoue pas");
    }
    token
}

impl Passes {
    fn lock(&self) -> MutexGuard<'_, Option<Pass>> {
        let mut pass = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        pass.take_if(|pass| pass.until <= now || now - pass.shown > SILENCE);
        pass
    }

    /// Ouvre un accès pour `task`, à la place du précédent, et rend ce que le code QR porte.
    #[must_use]
    pub fn issue(&self, task: Task) -> String {
        let (ticket, now) = (token::<16>(), Instant::now());
        *self.lock() = Some(Pass {
            task,
            state: State::Waiting {
                ticket: ticket.clone(),
            },
            until: now + WAIT,
            shown: now,
        });
        ticket
    }

    /// Où en est l'accès ; à appeler tant que l'écran le montre, sinon il s'arrête.
    #[must_use]
    pub fn look(&self) -> Stage {
        let mut kept = self.lock();
        let Some(pass) = kept.as_mut() else {
            return Stage::Gone;
        };
        pass.shown = Instant::now();
        match &mut pass.state {
            State::Waiting { .. } => Stage::Waiting,
            State::Linked { .. } => Stage::Linked,
            State::Done { answers } => {
                let answers = std::mem::take(answers);
                *kept = None;
                Stage::Done(answers)
            }
        }
    }

    /// Ferme l'accès : le téléphone ne peut plus rien envoyer.
    pub fn cancel(&self) {
        *self.lock() = None;
    }

    /// Échange le ticket du code QR contre un cookie. Un ticket ne sert qu'une fois.
    pub(crate) fn redeem(&self, given: &str) -> Option<String> {
        let mut kept = self.lock();
        let pass = kept.as_mut()?;
        if !matches!(&pass.state, State::Waiting { ticket } if ticket == given) {
            return None;
        }
        let cookie = token::<32>();
        pass.state = State::Linked {
            cookie: cookie.clone(),
        };
        pass.until = Instant::now() + FILL;
        Some(cookie)
    }

    /// Tâche ouverte à ce téléphone.
    pub(crate) fn task(&self, given: &str) -> Option<Task> {
        let kept = self.lock();
        let pass = kept.as_ref()?;
        matches!(&pass.state, State::Linked { cookie } if cookie == given)
            .then(|| pass.task.clone())
    }

    /// Termine une tâche sans réponse : le compte vient d'être relié.
    pub(crate) fn complete(&self, given: &str) {
        let mut kept = self.lock();
        if let Some(pass) = kept.as_mut()
            && matches!(&pass.state, State::Linked { cookie } if cookie == given)
        {
            pass.state = State::Done {
                answers: Vec::new(),
            };
        }
    }

    /// Garde les réponses de ce téléphone jusqu'à ce que l'écran les prenne.
    pub(crate) fn finish(&self, given: &str, answers: &[Secret]) -> Result<(), Refusal> {
        let mut kept = self.lock();
        let pass = kept.as_mut().ok_or(Refusal::Closed)?;
        if !matches!(&pass.state, State::Linked { cookie } if cookie == given) {
            return Err(Refusal::Closed);
        }
        let answers: Vec<_> = answers
            .iter()
            .map(|answer| Secret::new(answer.reveal().trim()))
            .collect();
        let fits = answers.len() == pass.task.fields.len()
            && pass.task.fields.iter().zip(&answers).all(|(field, given)| {
                (field.optional || !given.is_empty()) && given.reveal().len() <= LONGEST
            });
        if !fits {
            return Err(Refusal::Incomplete);
        }
        pass.state = State::Done { answers };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::advance;

    use super::*;

    fn task() -> Task {
        Task {
            title: "Clé d'API".to_owned(),
            fields: vec![Field {
                secret: true,
                ..Field::default()
            }],
            ..Task::default()
        }
    }

    fn answer(text: &str) -> Vec<Secret> {
        vec![Secret::new(text)]
    }

    #[tokio::test(start_paused = true)]
    async fn un_code_ne_sert_qu_une_fois_et_pour_une_reponse() {
        let passes = Passes::default();
        let ticket = passes.issue(task());
        assert_eq!(passes.look(), Stage::Waiting);
        assert_eq!(passes.redeem("autre"), None);
        assert_eq!(passes.task(&ticket), None);
        let cookie = passes.redeem(&ticket).unwrap();
        assert_eq!(passes.redeem(&ticket), None);
        assert_eq!(passes.look(), Stage::Linked);
        assert_eq!(passes.task(&cookie), Some(task()));
        assert_eq!(passes.finish("autre", &answer("x")), Err(Refusal::Closed));
        assert_eq!(
            passes.finish(&cookie, &answer("  ")),
            Err(Refusal::Incomplete)
        );
        assert_eq!(passes.finish(&cookie, &[]), Err(Refusal::Incomplete));
        assert_eq!(passes.finish(&cookie, &answer(" cle ")), Ok(()));
        assert_eq!(passes.finish(&cookie, &answer("x")), Err(Refusal::Closed));
        assert_eq!(passes.look(), Stage::Done(answer("cle")));
        assert_eq!(passes.look(), Stage::Gone);
        assert_eq!(passes.task(&cookie), None);
    }

    #[tokio::test(start_paused = true)]
    async fn un_acces_s_arrete_avec_le_temps_ou_avec_l_ecran() {
        let passes = Passes::default();
        // Un nouveau code annule le précédent.
        let old = passes.issue(task());
        let ticket = passes.issue(task());
        assert_eq!(passes.redeem(&old), None);
        // L'écran montre autre chose.
        advance(SILENCE + Duration::from_secs(1)).await;
        assert_eq!(passes.redeem(&ticket), None);
        // Personne ne photographie le code.
        let ticket = passes.issue(task());
        for _ in 0..WAIT.as_secs() {
            advance(Duration::from_secs(1)).await;
            let _ = passes.look();
        }
        assert_eq!(passes.redeem(&ticket), None);
        // L'écran coupe le téléphone.
        let ticket = passes.issue(task());
        let cookie = passes.redeem(&ticket).unwrap();
        passes.cancel();
        assert_eq!(passes.finish(&cookie, &answer("x")), Err(Refusal::Closed));
    }
}
