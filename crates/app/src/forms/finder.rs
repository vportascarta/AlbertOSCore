//! Choisir une adresse parmi les appareils trouvés sur le réseau, à la place de la taper.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Backend;
use albertos_core::discover::{Found, Sort};
use albertos_i18n::tr;

use super::{Act, Context, Group, Input, OPEN, Row, Tone};

/// Réponse d'une recherche ; rien tant qu'elle dure.
type Answer = Arc<Mutex<Option<Result<Vec<Found>, String>>>>;

/// Une recherche, et le champ qu'elle remplit.
#[derive(Clone)]
pub(super) struct Finder {
    label: String,
    sort: Sort,
    act: Act,
    answer: Answer,
}

/// Cherche `sort`, puis donne l'adresse choisie à `act`, comme si elle était tapée.
pub(super) fn ask(context: &Context, label: String, sort: Sort, act: Act) {
    let answer = Answer::default();
    let (control, asked, heard) = (context.control.clone(), sort.clone(), Arc::clone(&answer));
    tokio::spawn(async move {
        let found = control.find(&asked).await;
        let found = found.map_err(|error| error.message().to_owned());
        *heard.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
    });
    OPEN.with_borrow_mut(|open| {
        open.finder = Some(Finder {
            label,
            sort,
            act,
            answer,
        });
        open.stale = true;
    });
    context.redraw();
}

/// Referme la liste. Rend faux si elle n'était pas ouverte.
pub(super) fn close() -> bool {
    OPEN.with_borrow_mut(|open| {
        let was = open.finder.take().is_some();
        open.stale |= was;
        was
    })
}

fn line(finder: &Finder, found: Found) -> Row {
    let address = found.address.clone();
    let field = Rc::clone(&finder.act);
    Row::button(found.name, tr!("Choisir"), move |context| {
        close();
        field(context, Input::Text(address.clone()));
    })
    .hint(found.address)
}

/// La liste, si elle est ouverte.
pub(super) fn page() -> Option<(Vec<Group>, String)> {
    let finder = OPEN.with_borrow(|open| open.finder.clone())?;
    let answer = finder.answer.lock();
    let answer = answer.unwrap_or_else(PoisonError::into_inner).clone();
    let busy = answer.is_none();
    let mut rows = match answer {
        None => vec![Row::note(tr!("Recherche en cours…"), Tone::Neutral)],
        Some(Err(message)) => vec![Row::note(message, Tone::Danger)],
        Some(Ok(found)) if found.is_empty() => vec![Row::note(
            tr!(
                "Aucun appareil ne s’annonce. Vérifie qu’il est allumé et sur le même réseau, ou tape son adresse."
            ),
            Tone::Neutral,
        )],
        Some(Ok(found)) => {
            let lines = found.into_iter().map(|found| line(&finder, found));
            lines.collect()
        }
    };
    let cancel = |context: &Context| {
        close();
        context.redraw();
    };
    rows.push(if busy {
        Row::button("", tr!("Annuler"), cancel)
    } else {
        let again = finder.clone();
        Row::button("", tr!("Chercher encore"), |_| {})
            .also(tr!("Annuler"))
            .act(move |context, input| {
                if matches!(input, Input::Number(2)) {
                    cancel(context);
                } else {
                    let again = again.clone();
                    ask(context, again.label, again.sort, again.act);
                }
            })
    });
    let group = Group::new(finder.label, rows).about(tr!(
        "N’importe quel appareil peut prendre un nom : vérifie que l’adresse est la bonne."
    ));
    Some((vec![group], tr!("Appareils trouvés").to_owned()))
}
