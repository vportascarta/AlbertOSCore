//! Ce qui demande le code d'administration avant d'agir : installer, autoriser, retirer. Le NIP,
//! si un profil est laissé ouvert.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use albertos_core::config::Secret;
use albertos_i18n::tr;

use super::{Act, Context, Group, Input, OPEN, Row, Tone};

/// Temps pendant lequel un code vaut encore pour la même chose : installer un module, c'est
/// aussi lire ce qu'il demande et l'autoriser.
const LASTS: Duration = Duration::from_mins(5);

/// Ce qui attend le code.
#[derive(Clone)]
pub(super) struct Gate {
    subject: String,
    act: Act,
    input: Input,
    message: String,
}

thread_local! {
    /// Dernière chose permise, et quand.
    static PASSED: Cell<Option<(String, Instant)>> = const { Cell::new(None) };
}

fn passed(subject: &str) -> bool {
    let kept = PASSED.take();
    let good = kept
        .as_ref()
        .is_some_and(|(known, at)| known == subject && at.elapsed() < LASTS);
    PASSED.set(kept.filter(|_| good));
    good
}

/// Oublie le code donné : la personne a pu s'éloigner.
pub(super) fn forget() {
    PASSED.set(None);
}

impl Row {
    /// Demande le code avant d'agir, sauf pour refuser ou éteindre. `subject` dit sur quoi : le
    /// code vaut quelques minutes pour la même chose.
    pub(super) fn guarded(self, subject: &str) -> Self {
        self.guard(subject, true)
    }

    /// Même chose, même pour le premier choix d'une liste, qui n'est pas un refus.
    pub(super) fn always_guarded(self, subject: &str) -> Self {
        self.guard(subject, false)
    }

    fn guard(mut self, subject: &str, refusal: bool) -> Self {
        if let Some(act) = self.act.take() {
            let subject = subject.to_owned();
            self.act = Some(Rc::new(move |context, input| {
                let free = refusal && matches!(input, Input::Number(0))
                    || passed(&subject)
                    || !context.control.is_locked();
                if free {
                    return act(context, input);
                }
                let gate = Gate {
                    subject: subject.clone(),
                    act: Rc::clone(&act),
                    input,
                    message: String::new(),
                };
                OPEN.with_borrow_mut(|open| {
                    open.gate = Some(gate);
                    open.stale = true;
                });
                context.redraw();
            }));
        }
        self
    }
}

/// Referme la demande ; rend faux si elle n'était pas ouverte.
pub(super) fn close() -> bool {
    OPEN.with_borrow_mut(|open| {
        open.stale |= open.gate.is_some();
        open.gate.take().is_some()
    })
}

fn answer(context: &Context, code: &str) {
    let Some(mut gate) = OPEN.with_borrow_mut(|open| {
        open.stale = true;
        open.gate.take()
    }) else {
        return;
    };
    match context.control.unlock(code) {
        Ok(()) => {
            PASSED.set(Some((gate.subject, Instant::now())));
            (gate.act)(context, gate.input);
        }
        Err(error) => {
            error.message().clone_into(&mut gate.message);
            OPEN.with_borrow_mut(|open| open.gate = Some(gate));
        }
    }
    context.redraw();
}

/// La demande, si elle est ouverte.
pub(super) fn page(open: bool) -> Option<(Vec<Group>, String)> {
    let gate = OPEN.with_borrow(|open| open.gate.clone())?;
    // Un profil laissé ouvert : le code est le NIP de qui l'a laissé.
    let label = if open {
        tr!("NIP")
    } else {
        tr!("Code d’administration")
    };
    let field = Row::secret(label, &Secret::default(), |_, _| {});
    let mut rows = vec![field.here().act(|context, input| {
        if let Input::Text(code) = input {
            answer(context, &code);
        }
    })];
    if !gate.message.is_empty() {
        rows.push(Row::note(gate.message, Tone::Danger));
    }
    rows.push(Row::button("", tr!("Annuler"), |context| {
        close();
        context.redraw();
    }));
    let (title, about) = if open {
        (
            tr!("Tape ton NIP"),
            tr!("Ton profil reste ouvert : le NIP est redemandé pour ce qui compte."),
        )
    } else {
        (
            tr!("Réservé à qui a le code"),
            tr!("Il est demandé pour installer, autoriser ou retirer une application."),
        )
    };
    let group = Group::new(title, rows).about(about);
    Some((vec![group], title.to_owned()))
}
