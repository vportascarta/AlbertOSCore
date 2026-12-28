//! Relie les pages de paramètres à la configuration et au système.

use std::cell::Cell;
use std::rc::Rc;

use albertos_core::Error;
use albertos_i18n::tr;
use albertos_ui::{
    Fact, FactGroup, Logic, MainWindow, Page, Section, State, UpdateInfo, UpdateStep,
};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::control::Control;
use crate::helper::Helper;
use crate::system;
use crate::view::choose;
use crate::{forms, local, menu, notices, past, profile, screen, sound, update, welcome, zoom};
use albertos_admin::Backend;
use albertos_admin::device::{Facts, Request, Step};

/// Relie les commandes des paramètres.
pub fn connect(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_opened({
        let (window, control) = (window.as_weak(), control.clone());
        move |section| {
            if let Some(window) = window.upgrade() {
                let section = allowed(&window, &control, section);
                menu::place(&window, section);
                fill(&window, &control, section);
                forms::open(&window, &control, section);
            }
        }
    });
    connect_display(window, control);
    logic.on_show_group({
        let control = control.clone();
        move |module, shown| {
            let change = control.change_as(|config| {
                choose(
                    &mut config.display,
                    &module,
                    "",
                    shown,
                    &control.known(&module),
                );
            });
            report(&control, change);
        }
    });
    logic.on_show_widget({
        let control = control.clone();
        move |module, key, shown| {
            let change = control.change_as(|config| {
                choose(
                    &mut config.display,
                    &module,
                    &key,
                    shown,
                    &control.known(&module),
                );
            });
            report(&control, change);
        }
    });
    connect_update(window, control);
    forms::connect(window, control);
    local::connect(window, control);
    logic.on_factory_reset({
        let control = control.clone();
        // Seulement d'ici : une session volée dans un navigateur ne doit pas pouvoir
        // tout effacer.
        move || {
            if let Err(error) = Helper::default().ask("reset", &[]) {
                control.report(&error);
            }
        }
    });
    fill(window, control, Section::Update);
    welcome::connect(window, control);
    // Après l'accueil, qui dit si l'image est complète : le menu en dépend.
    menu::connect(window, control);
}

/// La page demandée, ou la première qui est ouverte à qui est là.
fn allowed(window: &MainWindow, control: &Control, section: Section) -> Section {
    let who = control.who();
    if profile::admits(section, &who) {
        return section;
    }
    let state = window.global::<State>();
    state.set_section(Section::Screen);
    // Ouverte par la voix ou une notification : un profil la montrerait.
    if !state.get_menu_open() {
        window.global::<Logic>().invoke_open_profiles();
    }
    Section::Screen
}

/// Mises à jour, redémarrage et arrêt.
fn connect_update(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_nightly({
        let control = control.clone();
        move |on| {
            report(
                &control,
                control.change(|config| config.update.nightly = on),
            );
        }
    });
    let ask = |request: Request| {
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            report(&control, update::send(&Helper::default(), request));
            if let Some(window) = window.upgrade() {
                refresh(&window, &control);
            }
        }
    };
    logic.on_check_update(ask(Request::Check));
    logic.on_install_update(ask(Request::Install));
    logic.on_restart(ask(Request::Restart));
    logic.on_shut_down(ask(Request::Shutdown));
    logic.on_beta({
        let check = ask(Request::Check);
        let control = control.clone();
        move |on| {
            report(&control, control.change(|config| config.update.beta = on));
            // Ce qui a été trouvé venait de l'autre canal.
            if !control.config().update.url.is_empty() {
                check();
            }
        }
    });
}

/// Thème, taille et animations.
fn connect_display(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_choose_theme({
        let control = control.clone();
        move |id| {
            let id = id.to_string();
            report(&control, control.change(|config| config.display.theme = id));
        }
    });
    logic.on_choose_scale({
        let control = control.clone();
        move |percent| {
            let percent = u16::try_from(percent).unwrap_or(0);
            report(
                &control,
                control.change(|config| config.display.scale = percent),
            );
        }
    });
    logic.on_choose_brightness({
        let (window, control) = (window.as_weak(), control.clone());
        move |percent| {
            let percent = u8::try_from(percent.clamp(0, 100)).unwrap_or(100);
            if let Some(window) = window.upgrade() {
                window.global::<State>().set_brightness(percent.into());
            }
            report(
                &control,
                control.change(|config| config.display.brightness = percent),
            );
        }
    });
    logic.on_reduce_motion({
        let control = control.clone();
        move |on| {
            report(
                &control,
                control.change(|config| config.display.reduce_motion = on),
            );
        }
    });
}

fn report(control: &Control, result: Result<(), Error>) {
    if let Err(error) = result {
        control.report(&error);
    }
}

/// Remet l'écran d'accord avec les réglages enregistrés : la voix ou l'administration ont pu
/// changer un volume, un modèle ou la langue.
pub fn mirror(window: &MainWindow, control: &Control) {
    sound::show_volumes(window, control);
    local::show(window, control);
    welcome::show_language(window, control);
    profile::show(window, control);
    zoom::choose_settings(window, control.config().display.settings_scale);
}

/// Met à jour la page de paramètres ouverte ; à appeler chaque seconde.
pub fn refresh(window: &MainWindow, control: &Control) {
    welcome::refresh(window, control);
    let state = window.global::<State>();
    if state.get_page() != Page::Settings {
        return;
    }
    let section = state.get_section();
    if section == Section::Voice {
        local::show(window, control);
    }
    // Seule la mise à jour change d'elle-même ; relire le reste ferait perdre la
    // position de lecture.
    if section == Section::Update {
        fill(window, control, section);
    }
    if section == Section::Screen {
        show_brightness(window);
    }
    forms::refresh(window, control);
}

/// Montre la luminosité lue, sauf si elle n'a pas changé : la dernière lecture peut
/// précéder ce que la personne vient de choisir.
fn show_brightness(window: &MainWindow) {
    thread_local! {
        static SEEN: Cell<Option<u8>> = const { Cell::new(None) };
    }
    let found = screen::brightness(&Helper::default());
    if SEEN.replace(found) != found {
        let state = window.global::<State>();
        state.set_brightness(found.map_or(-1, i32::from));
    }
}

fn fill(window: &MainWindow, control: &Control, section: Section) {
    let state = window.global::<State>();
    match section {
        Section::Model
        | Section::Widgets
        | Section::Themes
        | Section::Time
        | Section::Sound
        | Section::Bluetooth
        | Section::Files
        | Section::Online
        | Section::Modules
        | Section::Permissions
        | Section::Credentials
        | Section::Place
        | Section::Profiles
        | Section::Memory
        | Section::Store
        | Section::Tasks
        | Section::Talks
        | Section::Journal
        | Section::Hardware => {}
        Section::Screen => {
            if state.get_os()
                && let Err(error) = screen::look_at_brightness(&Helper::default())
            {
                tracing::warn!(%error, "{}", tr!("luminosité inconnue"));
            }
        }
        Section::Voice => local::show(window, control),
        Section::Language => welcome::show_language(window, control),
        Section::Talk => past::show(window, control),
        Section::Notices => notices::show(window, control),
        Section::Network => {
            state.set_network(groups(system::network()));
            welcome::check_name();
            window.global::<Logic>().invoke_scan_wifi();
        }
        Section::Access => welcome::show_address(window, control),
        Section::About => state.set_about(groups(system::about())),
        Section::Update => {
            let status = update::status(&Helper::default());
            let update = control.config().update;
            state.set_update(UpdateInfo {
                step: match status.step {
                    Step::Unavailable => UpdateStep::Unavailable,
                    Step::Idle => UpdateStep::Idle,
                    Step::Checking => UpdateStep::Checking,
                    Step::Latest => UpdateStep::Latest,
                    Step::Available => UpdateStep::Available,
                    Step::Downloading => UpdateStep::Downloading,
                    Step::Installing => UpdateStep::Installing,
                    Step::Ready => UpdateStep::Ready,
                    Step::Failed => UpdateStep::Failed,
                },
                current: system::version().into(),
                next: status.version.into(),
                progress: status.progress,
                message: status.message.into(),
                nightly: update.nightly,
                beta: update.beta,
                trial: system::version().contains('-'),
                configured: !update.url.is_empty(),
            });
        }
    }
}

fn groups(all: Vec<Facts>) -> ModelRc<FactGroup> {
    let all = all.into_iter().map(|group| FactGroup {
        title: group.title.into(),
        facts: ModelRc::from(Rc::new(
            group
                .facts
                .into_iter()
                .map(|(label, value)| Fact {
                    label: label.into(),
                    value: value.into(),
                })
                .collect::<VecModel<_>>(),
        )),
    });
    ModelRc::from(Rc::new(all.collect::<VecModel<_>>()))
}
