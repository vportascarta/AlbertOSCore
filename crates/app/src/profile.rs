//! Fenêtre des profils : choisir quelqu'un, taper son NIP, en choisir un nouveau.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use albertos_admin::Backend;
use albertos_core::people::{Person, Place, Who, check_pin};
use albertos_core::voice::Command;
use albertos_core::widget::Widget;
use albertos_core::{Error, Event};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, Page, PersonChip, ProfileStep, Section, State};
use slint::{ComponentHandle, ModelRc, VecModel};
use tokio::sync::mpsc;

use crate::control::Control;
use crate::view::View;
use crate::{forms, menu, notices};

/// Écart entre deux regards sur l'échange que l'on vient d'arrêter.
const SETTLE: Duration = Duration::from_millis(20);

/// Reçoit un nouveau NIP ; un échec se dit dans la fenêtre.
type Done = Rc<dyn Fn(&str) -> Result<(), Error>>;

/// Ce que le pavé attend.
#[derive(Clone, Default)]
enum Asked {
    #[default]
    Nothing,
    /// Le NIP de cette personne, pour ouvrir son profil.
    Enter(Person),
    /// Un nouveau NIP, deux fois.
    Choose { first: String, done: Done },
}

thread_local! {
    static ASKED: RefCell<Asked> = RefCell::default();
    /// Une fois la fenêtre reliée.
    static HALL: RefCell<Option<Hall>> = const { RefCell::new(None) };
}

fn ask(asked: Asked) {
    ASKED.set(asked);
}

/// Vide le pavé et montre ce qu'il demande.
fn pad(window: &MainWindow, title: &str, about: &str) {
    let state = window.global::<State>();
    state.set_pad_title(title.into());
    state.set_pad_about(about.into());
    state.set_pad_error("".into());
    state.set_pad_digits("".into());
    state.set_profile_step(ProfileStep::Pin);
    state.set_profile_open(true);
}

fn badge(window: &MainWindow, person: Option<&Person>) {
    let state = window.global::<State>();
    let initial = person.map_or_default(Person::initial);
    state.set_pad_initial(initial.into());
    state.set_pad_color(person.map_or(0, |person| person.color.into()));
}

/// Fait choisir un NIP dans la fenêtre, tapé deux fois, puis le donne à `done`.
pub(crate) fn choose_pin(
    window: &MainWindow,
    person: Option<&Person>,
    done: impl Fn(&str) -> Result<(), Error> + 'static,
) {
    badge(window, person);
    let state = window.global::<State>();
    state.set_pad_back(false);
    state.set_pad_rescue(false);
    ask(Asked::Choose {
        first: String::new(),
        done: Rc::new(done),
    });
    first_time(window);
}

fn first_time(window: &MainWindow) {
    pad(
        window,
        tr!("Nouveau NIP"),
        tr!("Choisis de 4 à 12 chiffres, puis touche le crochet."),
    );
}

/// Montre qui est là, et ce qu'il peut ouvrir.
pub fn show(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let (people, here) = (control.household(), control.household().here());
    let chips = people.list().into_iter().map(|person| PersonChip {
        initial: person.initial().into(),
        color: person.color.into(),
        current: here.as_ref().is_some_and(|here| here.id == person.id),
        name: person.name.into(),
        id: person.id.into(),
    });
    state.set_persons(ModelRc::from(Rc::new(chips.collect::<VecModel<_>>())));
    let who = control.who();
    state.set_governs(who.is_admin());
    let initial = here.as_ref().map_or_default(Person::initial);
    state.set_person_initial(initial.into());
    state.set_person_color(here.as_ref().map_or(0, |here| here.color.into()));
    state.set_person_name(here.map_or_default(|here| here.name).into());
    menu::show(window, &who);
}

/// De quoi changer de personne.
#[derive(Clone)]
struct Hall {
    window: slint::Weak<MainWindow>,
    control: Control,
    commands: mpsc::Sender<Command>,
    view: Rc<RefCell<View>>,
}

impl Hall {
    /// Arrête l'échange en cours, puis passe à `person`, ou à la maison. Rien de ce qui se
    /// disait ne doit continuer avec les droits d'un autre. `code` est un code de secours à
    /// montrer ensuite.
    fn change(&self, person: Option<Person>, code: Option<String>) {
        self.view.borrow_mut().dismiss();
        // Pleine, la file contient déjà de quoi interrompre l'échange en cours.
        drop(self.commands.try_send(Command::Stop));
        self.settle(person, code);
    }

    fn settle(&self, person: Option<Person>, code: Option<String>) {
        if self.control.session().is_busy() {
            let hall = self.clone();
            slint::Timer::single_shot(SETTLE, move || hall.settle(person, code));
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.control.leave_talk();
        // Gardée d'abord sous le nom de qui parlait.
        let mut view = self.view.borrow_mut();
        view.leave_talk(&window);
        self.control.change_person(person.as_ref());
        view.set_who(self.control.who());
        view.edit(&window, false);
        drop(view);
        forms::close(&window, &self.control);
        ask(Asked::Nothing);
        let state = window.global::<State>();
        state.set_profile_open(false);
        state.set_shade(false);
        state.set_attached("".into());
        state.set_picking(false);
        state.set_past(ModelRc::default());
        state.set_past_talks(ModelRc::default());
        state.set_past_title("".into());
        state.set_past_search("".into());
        // Le son continue ; un média à soi se ferme avec les autres pages.
        if state.get_page() == Page::Media {
            window.global::<Logic>().invoke_leave_media();
        }
        show(&window, &self.control);
        let welcoming = state.get_page() == Page::Welcome;
        if !welcoming {
            state.set_page(Page::Home);
        }
        let first = code.is_some();
        if let Some(code) = code {
            forms::show_rescue(code);
        }
        if welcoming {
            // Le premier démarrage reprend où il en était.
            window.global::<Logic>().invoke_opened(state.get_section());
        } else if first {
            notices::open(&window, Section::Profiles);
        }
    }
}

/// Répond à ce qui vient d'être tapé.
fn typed(hall: &Hall, window: &MainWindow, digits: &str) {
    let state = window.global::<State>();
    let refuse = |error: &Error| {
        state.set_pad_digits("".into());
        state.set_pad_error(error.message().into());
    };
    // Hors du RefCell : la suite peut demander un autre NIP.
    match ASKED.with_borrow(Clone::clone) {
        Asked::Nothing => state.set_profile_open(false),
        Asked::Enter(person) => match hall.control.check_pin(&person.id, digits) {
            Ok(person) => hall.change(Some(person), None),
            Err(error) => refuse(&error),
        },
        Asked::Choose { first, done } if first.is_empty() => {
            if let Err(error) = check_pin(digits) {
                return refuse(&error);
            }
            ask(Asked::Choose {
                first: digits.to_owned(),
                done,
            });
            pad(
                window,
                tr!("Encore une fois"),
                tr!("Pour être sûr de le retenir."),
            );
        }
        Asked::Choose { first, done } => {
            let result = if first == digits {
                done(digits)
            } else {
                Err(Error::config(tr!(
                    "Les deux NIP sont différents. Recommence."
                )))
            };
            match result {
                Ok(()) => {
                    ask(Asked::Nothing);
                    state.set_profile_open(false);
                }
                Err(error) => {
                    ask(Asked::Choose {
                        first: String::new(),
                        done,
                    });
                    first_time(window);
                    refuse(&error);
                }
            }
        }
    }
}

/// Un administrateur a oublié son NIP : le code de secours lui en fait choisir un autre.
fn rescue(hall: &Hall, window: &MainWindow, person: &Person, code: &str) {
    let (hall, code, id) = (hall.clone(), code.to_owned(), person.id.clone());
    choose_pin(window, Some(person), move |pin| {
        let people = hall.control.household();
        let new = people.rescue(&id, &code, pin, Place::Screen)?;
        hall.change(people.find(&id), Some(new));
        Ok(())
    });
}

/// Ouvre le premier profil, que l'écran vient de créer, et montre son code de secours.
pub(crate) fn welcome(code: Option<String>) {
    let hall = HALL.with_borrow(Clone::clone);
    if let Some(hall) = hall {
        hall.change(hall.control.household().list().into_iter().next(), code);
    }
}

/// Relie le rond et la fenêtre.
pub fn connect(
    window: &MainWindow,
    control: &Control,
    commands: &mpsc::Sender<Command>,
    view: &Rc<RefCell<View>>,
) {
    let hall = Hall {
        window: window.as_weak(),
        control: control.clone(),
        commands: commands.clone(),
        view: Rc::clone(view),
    };
    view.borrow_mut().set_who(control.who());
    HALL.set(Some(hall.clone()));
    let logic = window.global::<Logic>();
    let with = |work: fn(&Hall, &MainWindow)| {
        let hall = hall.clone();
        move || {
            if let Some(window) = hall.window.upgrade() {
                work(&hall, &window);
            }
        }
    };
    logic.on_open_profiles(with(|hall, window| {
        show(window, &hall.control);
        let state = window.global::<State>();
        state.set_profile_step(ProfileStep::People);
        state.set_profile_open(true);
    }));
    logic.on_leave_person(with(|hall, _| hall.change(None, None)));
    logic.on_create_profile(with(|_, window| {
        window.global::<State>().set_profile_open(false);
        notices::open(window, Section::Profiles);
    }));
    logic.on_pad_erase(with(|_, window| {
        let state = window.global::<State>();
        let mut digits = String::from(state.get_pad_digits());
        digits.pop();
        state.set_pad_digits(digits.into());
    }));
    logic.on_forgot_pin(with(|_, window| {
        let state = window.global::<State>();
        let admin = ASKED.with_borrow(|asked| match asked {
            Asked::Enter(person) => person.admin,
            _ => false,
        });
        if admin {
            state.set_profile_step(ProfileStep::Rescue);
        } else {
            state.set_pad_error(tr!("Un administrateur peut t’en donner un nouveau.").into());
        }
    }));
    logic.on_pick_person({
        let hall = hall.clone();
        move |id| {
            let person = hall.control.household().find(&id);
            if let (Some(window), Some(person)) = (hall.window.upgrade(), person) {
                let state = window.global::<State>();
                state.set_pad_back(true);
                state.set_pad_rescue(true);
                badge(&window, Some(&person));
                pad(&window, &person.name, tr!("Tape ton NIP."));
                ask(Asked::Enter(person));
            }
        }
    });
    logic.on_pad_done({
        let hall = hall.clone();
        move |digits| {
            if let Some(window) = hall.window.upgrade() {
                typed(&hall, &window, &digits);
            }
        }
    });
    logic.on_rescue(move |code| {
        let person = ASKED.with_borrow(|asked| match asked {
            Asked::Enter(person) => Some(person.clone()),
            _ => None,
        });
        if let (Some(window), Some(person)) = (hall.window.upgrade(), person) {
            rescue(&hall, &window, &person, &code);
        }
    });
    show(window, control);
}

/// Revient à la maison après le calme choisi ; à appeler chaque seconde.
pub fn tick(control: &Control, view: &Rc<RefCell<View>>) {
    let after = u64::from(control.config().profiles.leave_after);
    let calm = view.borrow().calm();
    // Zéro : le profil reste ouvert. Au premier démarrage aussi, jusqu'au bout.
    if after == 0
        || !control.config().welcomed
        || control.household().here().is_none()
        || calm < Duration::from_mins(after)
    {
        return;
    }
    if let Some(hall) = HALL.with_borrow(Clone::clone) {
        hall.change(None, None);
    }
}

/// Tuiles reçues des modules, montrées seulement à qui en a le droit.
#[derive(Debug, Default)]
pub struct Tiles {
    /// Nom, widgets, et si l'écran les a.
    known: BTreeMap<String, (String, Vec<Widget>, bool)>,
}

impl Tiles {
    /// Montre `event` ; après un réglage, aussi ce que d'autres pages ou droits y changent.
    pub fn show(
        &mut self,
        control: &Control,
        window: &MainWindow,
        view: &RefCell<View>,
        event: Event,
    ) {
        let resettled = matches!(event, Event::Settings { .. });
        view.borrow_mut().apply(window, event);
        if resettled {
            for event in self.changed(control) {
                view.borrow_mut().apply(window, event);
            }
        }
    }

    /// Retient une tuile, et rend l'événement à montrer : la même, ou rien à sa place.
    pub fn pass(&mut self, control: &Control, event: Event) -> Event {
        let Event::Tile {
            module,
            source,
            widgets,
        } = event
        else {
            return event;
        };
        let open = control.shows(&module);
        let shown = if open { widgets.clone() } else { Vec::new() };
        if widgets.is_empty() {
            self.known.remove(&module);
        } else {
            let kept = (source.clone(), widgets, open);
            self.known.insert(module.clone(), kept);
        }
        Event::Tile {
            module,
            source,
            widgets: shown,
        }
    }

    /// Tuiles qui paraissent ou s'effacent : la personne, ou ce qui est permis, a changé.
    pub fn changed(&mut self, control: &Control) -> Vec<Event> {
        let mut events = Vec::new();
        for (module, (source, widgets, shown)) in &mut self.known {
            let open = control.shows(module);
            if std::mem::replace(shown, open) != open {
                events.push(Event::Tile {
                    module: module.clone(),
                    source: source.clone(),
                    widgets: if open { widgets.clone() } else { Vec::new() },
                });
            }
        }
        events
    }
}

/// Vrai si `who` peut ouvrir la page `section`.
#[must_use]
pub(crate) fn admits(section: Section, who: &Who) -> bool {
    menu::id(section).is_some_and(|page| page.admits(who))
}
