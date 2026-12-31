//! Choisir une adresse parmi les appareils trouvés sur le réseau, à la place de la taper.

use std::net::Ipv4Addr;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Backend;
use albertos_core::discover::{self, Found, Sort};
use albertos_i18n::tr;

use super::{Act, Context, Group, Input, Nature, OPEN, Row, Tone};

/// Réponse d'une recherche ; rien tant qu'elle dure.
type Answer = Arc<Mutex<Option<Result<Vec<Found>, String>>>>;

/// Une recherche, et le champ qu'elle remplit.
#[derive(Clone)]
pub(super) struct Finder {
    label: String,
    sort: Sort,
    act: Act,
    /// Le seul appareil à qui demander, ou tous ceux qui s'annoncent.
    at: Option<Ipv4Addr>,
    answer: Answer,
}

/// Cherche `sort`, puis donne l'adresse choisie à `act`, comme si elle était tapée.
pub(super) fn ask(context: &Context, label: String, sort: Sort, act: Act) {
    search(context, label, sort, act, None);
}

fn search(context: &Context, label: String, sort: Sort, act: Act, at: Option<Ipv4Addr>) {
    let answer = Answer::default();
    let (control, asked, heard) = (context.control.clone(), sort.clone(), Arc::clone(&answer));
    tokio::spawn(async move {
        let found = control.find(&asked, at).await;
        let found = found.map_err(|error| error.message().to_owned());
        *heard.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
    });
    OPEN.with_borrow_mut(|open| {
        open.finder = Some(Finder {
            label,
            sort,
            act,
            at,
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

fn nothing(at: Option<Ipv4Addr>) -> String {
    at.map_or_else(
        || {
            tr!("Aucun appareil ne s’annonce. S’il est sur un autre réseau de la maison, écris son adresse IP.")
                .to_owned()
        },
        |ip| {
            tr!(
                "Rien ne répond à {ip}. Vérifie l’adresse, que l’appareil est allumé, et que ton routeur laisse passer d’un réseau à l’autre.",
                ip
            )
        },
    )
}

/// De quoi demander à un seul appareil : celui d'un autre réseau n'entend pas la recherche.
fn by_address(finder: &Finder) -> Row {
    let value = finder.at.map_or_else(String::new, |ip| ip.to_string());
    let finder = finder.clone();
    Row::text(tr!("Adresse IP de l’appareil"), value, |_, _| {})
        .typed(Nature::Address)
        .example("192.168.1.20")
        .hint(tr!("S’il est sur un autre réseau de la maison"))
        .act(move |context, input| {
            let Input::Text(text) = input else {
                return;
            };
            let finder = finder.clone();
            match discover::at(&text) {
                Ok(ip) => search(context, finder.label, finder.sort, finder.act, Some(ip)),
                Err(error) => {
                    let answer = Some(Err(error.message().to_owned()));
                    *finder.answer.lock().unwrap_or_else(PoisonError::into_inner) = answer;
                    OPEN.with_borrow_mut(|open| open.stale = true);
                    context.redraw();
                }
            }
        })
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
        Some(Ok(found)) if found.is_empty() => vec![Row::note(nothing(finder.at), Tone::Neutral)],
        Some(Ok(found)) => {
            let lines = found.into_iter().map(|found| line(&finder, found));
            lines.collect()
        }
    };
    let cancel = |context: &Context| {
        close();
        context.redraw();
    };
    if !busy {
        rows.push(by_address(&finder));
    }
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
                    search(context, again.label, again.sort, again.act, again.at);
                }
            })
    });
    let group = Group::new(finder.label, rows).about(tr!(
        "N’importe quel appareil peut prendre un nom : vérifie que l’adresse est la bonne."
    ));
    Some((vec![group], tr!("Appareils trouvés").to_owned()))
}
