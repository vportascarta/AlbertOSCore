//! Page Accueil : ce qui attend la personne, puis les grandes entrées du menu.

use albertos_admin::{Backend, Todo};
use albertos_core::menu::MENU;
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, State};
use slint::ComponentHandle;

use super::{Context, Group, Row, Tone, enter};
use crate::control::Control;
use crate::{home, menu};

fn go(context: &Context, page: &str, inside: &str) {
    let (Some(section), Some(window)) = (menu::section(page), context.window()) else {
        return;
    };
    window.global::<State>().set_section(section);
    window.global::<Logic>().invoke_opened(section);
    if !inside.is_empty() {
        enter(context, vec![inside.to_owned()]);
    }
}

fn line(todo: Todo) -> Row {
    let (page, inside) = (todo.page, todo.inside);
    let row = Row::button(todo.title, todo.button, move |context| {
        go(context, page, &inside);
    });
    row.hint(todo.about)
}

pub(super) fn page(window: &MainWindow, control: &Control) -> Vec<Group> {
    let waiting: Vec<Row> = home::list(control).into_iter().map(line).collect();
    let waiting = if waiting.is_empty() {
        vec![Row::state(
            tr!("Rien ne t’attend"),
            tr!("Tout est prêt"),
            Tone::Good,
        )]
    } else {
        waiting
    };
    let (os, who) = (window.global::<State>().get_os(), control.who());
    let doors = MENU.iter().skip(1).filter_map(|section| {
        let pages: Vec<_> = section.shown(os, &who).collect();
        let first = pages.first()?.id;
        let names: Vec<&str> = pages.iter().map(|page| page.title()).collect();
        Some(
            Row::open(section.title(), move |context| go(context, first, ""))
                .icon(section.icon)
                .hint(names.join(", ")),
        )
    });
    vec![
        Group::new(tr!("À faire"), waiting),
        Group::new(tr!("Réglages"), doors.collect()),
    ]
}
