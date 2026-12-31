//! Relie l'historique, la suite des conversations et la disposition de l'accueil.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use albertos_admin::Backend;
use albertos_core::clock;
use albertos_core::config::{Display, FollowUp, HomePage};
use albertos_i18n::trn;
use albertos_ui::{FollowUp as Mode, Logic, MainWindow, Page, PastTalk, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::control::Control;
use crate::dates::moment;
use crate::history::local;
use crate::layout;
use crate::view::{View, choose};

/// Lettres d'un nom de page, au plus.
const LONGEST: usize = 24;

/// Relie ces commandes ; `view` garde les conversations à partir de maintenant.
pub fn connect(window: &MainWindow, control: &Control, view: &Rc<RefCell<View>>) {
    view.borrow_mut().keep(control.history().clone());
    let logic = window.global::<Logic>();
    logic.on_open_history({
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            if let Some(window) = window.upgrade() {
                window.global::<State>().set_past_search("".into());
                list(&window, &control);
                window.global::<State>().set_page(Page::History);
            }
        }
    });
    logic.on_search_talks({
        let (window, control) = (window.as_weak(), control.clone());
        move |_text| {
            if let Some(window) = window.upgrade() {
                list(&window, &control);
            }
        }
    });
    logic.on_read_talk({
        let (window, control) = (window.as_weak(), control.clone());
        move |id| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let Ok(id) = id.parse::<u64>() else {
                // Sans identifiant : retour à la liste.
                window.global::<State>().set_past_title("".into());
                return;
            };
            match control.talk(id) {
                Ok(Some((time, items))) => {
                    let state = window.global::<State>();
                    state.set_past(View::replay(items));
                    state.set_past_title(when(time).into());
                }
                Ok(None) => list(&window, &control),
                Err(error) => control.report(&error),
            }
            window.global::<Logic>().invoke_touched();
        }
    });
    logic.on_forget_talk({
        let (window, control) = (window.as_weak(), control.clone());
        move |id| {
            let result = id.parse().map(|id| control.forget_talk(id));
            if let Ok(Err(error)) = result {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                list(&window, &control);
            }
        }
    });
    logic.on_forget_talks({
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            control.forget_talks();
            if let Some(window) = window.upgrade() {
                list(&window, &control);
            }
        }
    });
    connect_settings(window, control);
    connect_home(window, control, view);
    connect_boards(window, control, view);
    show(window, control);
}

fn connect_settings(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_keep_history({
        let (window, control) = (window.as_weak(), control.clone());
        move |on| {
            if let Err(error) = control.change(|config| config.display.history = on) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_choose_follow_up({
        let (window, control) = (window.as_weak(), control.clone());
        move |mode| {
            let mode = match mode {
                Mode::Off => FollowUp::Off,
                Mode::Question => FollowUp::Question,
                Mode::Always => FollowUp::Always,
            };
            if let Err(error) = control.choose_follow_up(mode) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
}

/// Déplacement des widgets de la page de repos.
fn connect_home(window: &MainWindow, control: &Control, view: &Rc<RefCell<View>>) {
    let logic = window.global::<Logic>();
    logic.on_edit_home({
        let (window, view) = (window.as_weak(), Rc::clone(view));
        move |on| {
            if let Some(window) = window.upgrade() {
                view.borrow_mut().edit(&window, on);
            }
        }
    });
    logic.on_place_widget({
        let (control, view) = (control.clone(), Rc::clone(view));
        move |module, key, to| {
            let Ok(to) = usize::try_from(to) else { return };
            let (_, count) = view.borrow().board();
            let place: layout::Place = [module.into(), key.into()];
            let [module, key] = &place;
            let result = control.change_as(|config| {
                let known = control.known(module);
                choose(&mut config.display, module, key, true, &known);
            });
            let result = result.and_then(|()| {
                control.change_pages(|pages| {
                    // Déjà là, il garde sa place.
                    if layout::page_of(pages, &place) != to {
                        layout::send(pages, &place, to, count);
                    }
                })
            });
            if let Err(error) = result {
                control.report(&error);
            }
        }
    });
    logic.on_move_widget({
        let (window, control, view) = (window.as_weak(), control.clone(), Rc::clone(view));
        move |from_column, from_row, to_column, to_row| {
            let place = |column: i32, row: i32| {
                Some((usize::try_from(column).ok()?, usize::try_from(row).ok()?))
            };
            let (Some(from), Some(to)) = (place(from_column, from_row), place(to_column, to_row))
            else {
                return;
            };
            let (layout, (board, _)) = (view.borrow().moved(from, to), view.borrow().board());
            let result = control.change_pages(|pages| {
                if let Some(page) = pages.get_mut(board) {
                    layout::keep(page, layout);
                }
            });
            if let Err(error) = result {
                control.report(&error);
            }
            // Le réglage revient par un événement ; l'édition, elle, continue.
            if let Some(window) = window.upgrade() {
                window.global::<Logic>().invoke_touched();
            }
        }
    });
}

/// Pages de widgets : en changer, en ajouter, les nommer, les ranger.
fn connect_boards(window: &MainWindow, control: &Control, view: &Rc<RefCell<View>>) {
    let logic = window.global::<Logic>();
    let show = {
        let (window, view) = (window.as_weak(), Rc::clone(view));
        move |rank: usize| {
            if let Some(window) = window.upgrade() {
                view.borrow_mut().show_board(&window, rank);
            }
        }
    };
    logic.on_show_board({
        let show = show.clone();
        move |rank| show(usize::try_from(rank).unwrap_or(0))
    });
    logic.on_send_widget({
        let (control, view, show) = (control.clone(), Rc::clone(view), show.clone());
        move |column, row, to| {
            let index = |number: i32| usize::try_from(number).ok();
            let (Some(column), Some(row), Some(to)) = (index(column), index(row), index(to)) else {
                return;
            };
            let ((_, count), place) = (view.borrow().board(), view.borrow().place_at(column, row));
            let Some(place) = place else {
                return;
            };
            // La page d'abord : le réglage revient par un événement, qui la redessine.
            show(to);
            change(&control, |pages| {
                layout::send(pages, &place, to, count);
            });
        }
    });
    logic.on_add_board({
        let (control, show) = (control.clone(), show);
        let window = window.as_weak();
        move || {
            let mut last = 0;
            change(&control, |pages| {
                if pages.len() < Display::MOST_PAGES {
                    // Un membre ne règle que ce qui est à lui.
                    let who = control.who();
                    let owner = if who.is_admin() { "" } else { who.id() };
                    pages.push(HomePage {
                        owner: owner.to_owned(),
                        ..HomePage::default()
                    });
                }
                last = pages.len() - 1;
            });
            // Pendant l'édition, la nouvelle page s'ouvre une fois le réglage revenu.
            let show = show.clone();
            if window
                .upgrade()
                .is_some_and(|window| window.global::<State>().get_editing())
            {
                slint::Timer::single_shot(Duration::from_millis(50), move || show(last));
            }
        }
    });
    connect_changes(window, control);
}

/// Régler les pages de widgets, sans en changer.
fn connect_changes(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_choose_rotation({
        let control = control.clone();
        move |rank| {
            let rank = usize::try_from(rank).unwrap_or(0);
            let pause = Display::ROTATIONS.get(rank).copied().unwrap_or(0);
            if let Err(error) = control.change_as(|config| config.display.rotation = pause) {
                control.report(&error);
            }
        }
    });
    logic.on_name_board({
        let control = control.clone();
        move |rank, name| {
            edit(&control, rank, |page| {
                page.name = name.trim().chars().take(LONGEST).collect();
            });
        }
    });
    logic.on_mark_board({
        let control = control.clone();
        move |rank, icon| edit(&control, rank, |page| page.icon = icon.into())
    });
    logic.on_own_board({
        let control = control.clone();
        move |rank, mine| {
            let who = control.who();
            edit(&control, rank, |page| {
                let owner = if mine { who.id() } else { "" };
                owner.clone_into(&mut page.owner);
            });
        }
    });
    logic.on_move_board({
        let control = control.clone();
        move |rank, by| {
            let index = |number: i32| usize::try_from(number).ok();
            if let (Some(from), Some(to)) = (index(rank), index(rank + by)) {
                change(&control, |pages| {
                    if from.max(to) < pages.len() {
                        pages.swap(from, to);
                    }
                });
            }
        }
    });
    logic.on_remove_board({
        let control = control.clone();
        move |rank| {
            let rank = usize::try_from(rank).unwrap_or(usize::MAX);
            change(&control, |pages| {
                // Ses widgets, qui n'ont plus de place, vont sur la première page.
                if pages.len() > 1 && rank < pages.len() {
                    pages.remove(rank);
                }
            });
        }
    });
}

fn change(control: &Control, edit: impl FnOnce(&mut Vec<HomePage>)) {
    if let Err(error) = control.change_pages(edit) {
        control.report(&error);
    }
}

fn edit(control: &Control, rank: i32, edit: impl FnOnce(&mut HomePage)) {
    let rank = usize::try_from(rank).unwrap_or(usize::MAX);
    change(control, |pages| {
        if let Some(page) = pages.get_mut(rank) {
            edit(page);
        }
    });
}

/// Montre les réglages de la conversation.
pub fn show(window: &MainWindow, control: &Control) {
    let (config, state) = (control.config(), window.global::<State>());
    state.set_keep_history(config.display.history);
    state.set_follow_up(match config.follow_up {
        FollowUp::Off => Mode::Off,
        FollowUp::Question => Mode::Question,
        FollowUp::Always => Mode::Always,
    });
}

fn list(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let found = control.talks(&state.get_past_search());
    let found = found.unwrap_or_else(|error| {
        control.report(&error);
        Vec::new()
    });
    let any = found.iter().any(|(_, mine)| *mine);
    let talks = found.into_iter().map(|(talk, mine)| PastTalk {
        mine,
        id: talk.id.to_string().into(),
        title: talk.title.into(),
        about: match talk.requests {
            1 => when(talk.time),
            count => trn!(
                count,
                "{when} · {n} demande",
                "{when} · {n} demandes",
                when = when(talk.time)
            ),
        }
        .into(),
    });
    state.set_past_title("".into());
    state.set_past_mine(any);
    state.set_past_talks(ModelRc::new(talks.collect::<VecModel<_>>()));
    window.global::<Logic>().invoke_touched();
}

/// Moment avec sa majuscule : il ouvre la ligne et sert de titre.
fn when(time: u64) -> String {
    let text = moment(&local(time), &clock::now());
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}
