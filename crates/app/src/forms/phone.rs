//! Remplir un champ depuis un téléphone : la page qui montre le code QR et attend la réponse.

use std::rc::Rc;

use albertos_admin::Backend;
use albertos_admin::pass::{Stage, Task};
use albertos_core::config::Secret;
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, State};
use slint::ComponentHandle;

use super::{Context, Group, Input, OPEN, Row, Tone};
use crate::control::Control;
use crate::welcome;

/// Reçoit les réponses, dans l'ordre des champs.
type Done = Rc<dyn Fn(&Context, Vec<Secret>)>;

/// Ce qui attend un téléphone.
#[derive(Clone)]
pub(super) struct Phone {
    task: Task,
    done: Done,
    /// Adresse que porte le code QR.
    link: String,
    stage: Stage,
}

/// Montre un code QR qui ouvre `task` sur un téléphone, puis donne ses réponses à `done`.
pub(super) fn ask(context: &Context, task: Task, done: impl Fn(&Context, Vec<Secret>) + 'static) {
    let phone = Phone {
        task,
        done: Rc::new(done),
        link: String::new(),
        stage: Stage::Gone,
    };
    begin(context, phone);
}

fn begin(context: &Context, mut phone: Phone) {
    let (address, code) = context.control.access();
    // Sans code d'accès, l'administration est désactivée : la page le dit.
    if !code.is_empty() {
        let ticket = context.control.passes().issue(phone.task.clone());
        phone.link = format!("{address}/pass#{ticket}");
        phone.stage = Stage::Waiting;
        if let Some(window) = context.window() {
            let image = welcome::qr(&phone.link).unwrap_or_default();
            window.global::<State>().set_form_code(image);
        }
    }
    OPEN.with_borrow_mut(|open| {
        open.phone = Some(phone);
        open.stale = true;
    });
    context.redraw();
}

/// Referme la page du code, et coupe le téléphone. Rend faux si elle n'était pas ouverte.
pub(super) fn close(control: &Control) -> bool {
    let open = OPEN.with_borrow_mut(|open| {
        open.stale |= open.phone.is_some();
        open.phone.take().is_some()
    });
    if open {
        control.passes().cancel();
    }
    open
}

/// Relit l'accès. Rend vrai si une réponse vient de changer la page.
pub(super) fn follow(window: &MainWindow, control: &Control) -> bool {
    let waits = OPEN.with_borrow(|open| {
        let phone = open.phone.as_ref();
        phone.is_some_and(|phone| phone.stage != Stage::Gone)
    });
    if !waits {
        return false;
    }
    // La personne regarde son téléphone : l'écran ne doit pas se refermer.
    window.global::<Logic>().invoke_touched();
    let stage = control.passes().look();
    let Stage::Done(answers) = stage else {
        OPEN.with_borrow_mut(|open| {
            if let Some(phone) = &mut open.phone {
                phone.stage = stage;
            }
        });
        return false;
    };
    let phone = OPEN.with_borrow_mut(|open| {
        open.stale = true;
        open.phone.take()
    });
    if let Some(phone) = phone {
        let context = Context {
            window: window.as_weak(),
            control: control.clone(),
        };
        (phone.done)(&context, answers);
        context.redraw();
    }
    true
}

/// La page du code, si elle est ouverte.
pub(super) fn page(control: &Control) -> Option<(Vec<Group>, String)> {
    let phone = OPEN.with_borrow(|open| open.phone.clone())?;
    let cancel = |label| {
        Row::button("", label, |context| {
            close(&context.control);
            context.redraw();
        })
    };
    let again = phone.clone();
    let rows = match phone.stage {
        Stage::Waiting => vec![
            Row::code(
                phone.link,
                tr!(
                    "Photographie ce code avec un téléphone branché au même réseau. Il ne sert qu’une fois, pendant deux minutes, et seulement pour ceci."
                ),
            ),
            Row::state(tr!("Téléphone"), tr!("En attente"), Tone::Neutral),
            Row::note(
                tr!(
                    "Le téléphone avertit que le certificat n’est pas reconnu : l’appareil l’a fait lui-même. Son empreinte : {fingerprint}",
                    fingerprint = control.fingerprint()
                ),
                Tone::Neutral,
            ),
            cancel(tr!("Annuler")),
        ],
        Stage::Linked | Stage::Done(_) => vec![
            Row::state(tr!("Téléphone"), tr!("Relié"), Tone::Good)
                .hint(tr!("Remplis la page qui s’y est ouverte.")),
            cancel(tr!("Couper")).danger(""),
        ],
        Stage::Gone if control.access().1.is_empty() => vec![
            Row::note(
                tr!("La page d’administration est désactivée : le téléphone ne peut pas l’ouvrir."),
                Tone::Danger,
            ),
            cancel(tr!("Fermer")),
        ],
        Stage::Gone => vec![
            Row::note(tr!("Ce code ne sert plus."), Tone::Neutral),
            Row::button("", tr!("Nouveau code"), |_| {})
                .main()
                .also(tr!("Fermer"))
                .act(move |context, input| {
                    if matches!(input, Input::Number(2)) {
                        close(&context.control);
                        context.redraw();
                    } else {
                        begin(context, again.clone());
                    }
                }),
        ],
    };
    let group = Group::new(phone.task.title, rows).about(phone.task.about);
    Some((vec![group], tr!("Avec un téléphone").to_owned()))
}
