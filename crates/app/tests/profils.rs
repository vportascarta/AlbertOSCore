//! Profils à l'écran, sur un vrai appareil : la fenêtre du NIP, puis ce que voit chacun.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test profils` enregistre les images.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::history::Item;
use albertos::profile::{self, Tiles};
use albertos::view::View;
use albertos::{past, settings, zoom};
use albertos_admin::{Backend, Change};
use albertos_core::config::{Config, HomePage, Module, Secret};
use albertos_core::conversation::Origin;
use albertos_core::memory::Edit;
use albertos_core::people::Who;
use albertos_core::reminder::{Action, Kind, Reminder, Repeat};
use albertos_core::tool::ToolProvider;
use albertos_core::vault::{Content, Kind as CredentialKind};
use albertos_core::voice::Command;
use albertos_core::widget::Widget;
use albertos_core::work::{Outcome, Work};
use albertos_core::{Event, clock};
use albertos_ui::{Logic, MainWindow, Page, ProfileStep, Section, State, WelcomeStep};
use jiff::ToSpan;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, PhysicalSize, PlatformError, Rgb8Pixel,
    SharedPixelBuffer,
};
use tokio::sync::mpsc;

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    ui: MainWindow,
    view: Rc<RefCell<View>>,
    control: Control,
    events: RefCell<mpsc::UnboundedReceiver<Event>>,
    tiles: RefCell<Tiles>,
    commands: RefCell<mpsc::Receiver<Command>>,
}

impl Bench {
    fn new(folder: &Path) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let clock = Rc::new(Cell::new(Duration::from_secs(1)));
        let platform = Offscreen(Rc::clone(&window), Rc::clone(&clock));
        slint::platform::set_platform(Box::new(platform)).unwrap();
        let ui = MainWindow::new().unwrap();
        albertos_ui::connect(&ui);
        albertos::entry::connect(&ui);
        let view = Rc::new(RefCell::new(View::with_clock(&ui, {
            let clock = Rc::clone(&clock);
            move || clock.get()
        })));
        let (events, received) = mpsc::unbounded_channel();
        let control = Control::new(folder, events).unwrap();
        control
            .change(|config| {
                config.welcomed = true;
                config.admin.code = Secret::new("ABCD2345");
            })
            .unwrap();
        let (send, commands) = mpsc::channel(8);
        zoom::connect(&ui);
        settings::connect(&ui, &control);
        past::connect(&ui, &control, &view);
        profile::connect(&ui, &control, &send, &view);
        ui.global::<State>().set_keyboard(true);
        ui.show().unwrap();
        window.set_size(PhysicalSize::new(800, 480));
        let bench = Self {
            window,
            clock,
            ui,
            view,
            control,
            events: RefCell::new(received),
            tiles: RefCell::default(),
            commands: RefCell::new(commands),
        };
        bench.pass(50);
        bench
    }

    /// Fait ce que fait la boucle du programme pendant `millis`.
    fn pass(&self, millis: u64) {
        for _ in 0..millis.div_ceil(8) {
            while let Ok(event) = self.events.borrow_mut().try_recv() {
                let mut tiles = self.tiles.borrow_mut();
                let event = tiles.pass(&self.control, event);
                tiles.show(&self.control, &self.ui, &self.view, event);
            }
            self.clock.set(self.clock.get() + Duration::from_millis(8));
            slint::platform::update_timers_and_animations();
        }
    }

    fn draw(&self, name: &str) {
        self.pass(400);
        let size = self.window.size();
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(size.width, size.height);
        for _ in 0..2 {
            self.window.request_redraw();
            self.window.draw_if_needed(|renderer| {
                renderer.render(pixels.make_mut_slice(), size.width as usize);
            });
            self.pass(300);
        }
        if let Some(folder) = std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from) {
            let path = folder.join(format!("profils-{name}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), size.width, size.height, color).unwrap();
        }
    }

    fn tap(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let send = |event| self.window.dispatch_event(event);
        send(WindowEvent::PointerMoved { position });
        send(WindowEvent::PointerPressed { position, button });
        self.pass(40);
        send(WindowEvent::PointerReleased { position, button });
        send(WindowEvent::PointerExited);
        self.pass(100);
    }

    fn state(&self) -> State<'_> {
        self.ui.global::<State>()
    }

    fn logic(&self) -> Logic<'_> {
        self.ui.global::<Logic>()
    }

    fn open(&self, section: Section) {
        let state = self.state();
        state.set_menu_open(false);
        state.set_section(section);
        state.set_page(Page::Settings);
        self.logic().invoke_opened(section);
        self.pass(50);
    }

    fn labels(&self) -> Vec<String> {
        let form = self.state().get_form();
        let groups: Vec<_> = form.iter().collect();
        let rows = groups.iter().flat_map(|group| group.rows.iter());
        rows.map(|row| row.label.to_string()).collect()
    }

    fn act(&self, label: &str, text: &str, value: i32) {
        let form = self.state().get_form();
        let place = form.iter().enumerate().find_map(|(group, content)| {
            let row = content.rows.iter().position(|row| row.label == label)?;
            Some((group, row))
        });
        let Some((group, row)) = place else {
            panic!("aucune ligne « {label} » : {:?}", self.labels());
        };
        let (group, row) = (i32::try_from(group).unwrap(), i32::try_from(row).unwrap());
        self.logic().invoke_form(group, row, text.into(), value);
        self.pass(50);
    }

    fn type_pin(&self, digits: &str) {
        self.logic().invoke_pad_done(digits.into());
        self.pass(50);
    }

    /// Ouvre le profil de `name`, comme avec le doigt.
    fn enter(&self, name: &str, pin: &str) {
        let person = self.control.people().named(name).unwrap();
        self.logic().invoke_open_profiles();
        self.logic().invoke_pick_person(person.id.into());
        self.type_pin(pin);
    }

    fn id(&self, name: &str) -> String {
        self.control.people().named(name).unwrap().id
    }
}

fn text(id: &str, title: &str) -> Widget {
    let widget = serde_json::json!({ "type": "text", "id": id, "title": title, "body": title });
    serde_json::from_value(widget).unwrap()
}

#[test]
fn chacun_chez_soi() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let bench = Bench::new(folder.path());
    premier_profil(&bench);
    membre(&bench);
    reprise(&bench);
    pages_et_tuiles(&bench);
    listes(&bench);
    memoire(&bench);
    conversations(&bench);
    derniere_etape(&bench);
    jamais(&bench);
    presence(&bench);
    oubli(&bench);
    depart(&bench, folder.path());
}

/// Un profil ouvert pendant le premier démarrage n'en fait pas sortir.
fn reprise(bench: &Bench) {
    let state = bench.state();
    state.set_page(Page::Welcome);
    state.set_section(Section::Profiles);
    bench.enter("Léa", "482913");
    assert_eq!(state.get_page(), Page::Welcome);
    settings::refresh(&bench.ui, &bench.control);
    state.set_page(Page::Home);
    bench.enter("Tom", "2580");
}

/// Le code de l'appareil, un NIP tapé deux fois, puis le code de secours.
fn premier_profil(bench: &Bench) {
    let state = bench.state();
    // Au premier démarrage, personne n'a encore vu ce code : le NIP se choisit tout de suite.
    bench
        .control
        .change(|config| config.welcomed = false)
        .unwrap();
    state.set_page(Page::Welcome);
    state.set_welcome_step(WelcomeStep::Person);
    state.set_section(Section::Profiles);
    bench.logic().invoke_opened(Section::Profiles);
    bench.pass(50);
    settings::refresh(&bench.ui, &bench.control);
    assert!(!state.get_welcome_done());
    bench.act("Prénom", "Léa", 0);
    bench.draw("accueil");
    bench.act("Il ne reste que le NIP", "", 1);
    assert!(state.get_profile_open());
    state.set_profile_open(false);
    bench
        .control
        .change(|config| config.welcomed = true)
        .unwrap();
    state.set_page(Page::Home);
    bench.draw("maison");
    // Le rond, à gauche sous le visage.
    bench.tap(56.0, 273.0);
    assert!(state.get_profile_open(), "le rond ouvre la fenêtre");
    bench.draw("personne");
    bench.logic().invoke_create_profile();
    bench.pass(50);
    assert_eq!(state.get_section(), Section::Profiles);
    bench.act("Prénom", "Léa", 0);
    bench.act("Mot de passe d’administration", "court", 0);
    // La raison reste sur la page, sous le champ.
    assert!(
        bench
            .labels()
            .iter()
            .any(|label| label.contains("10 caractères"))
    );
    bench.draw("mot-refuse");
    // Retenu, il s'efface par la corbeille et se retape.
    let kept = || {
        state.get_form().iter().any(|group| {
            let mut rows = group.rows.iter();
            rows.any(|row| row.on && row.label == "Mot de passe d’administration")
        })
    };
    bench.act("Mot de passe d’administration", "un chat blanc", 0);
    assert!(kept());
    bench.act("Mot de passe d’administration", "", -1);
    assert!(!kept());
    bench.act("Mot de passe d’administration", "un chat noir", 0);
    bench.draw("premier");
    bench.act("Il ne reste que le NIP", "", 1);
    assert!(!state.get_profile_open(), "le code d'abord");
    bench.act("Code d’administration", "FAUX", 0);
    assert!(!state.get_profile_open());
    bench.act("Code d’administration", "abcd2345", 0);
    assert!(state.get_profile_open());
    bench.type_pin("123456");
    assert!(state.get_pad_error().contains("facile"));
    bench.type_pin("482");
    assert!(state.get_pad_error().contains('4'));
    bench.type_pin("482913");
    bench.type_pin("482914");
    assert!(state.get_pad_error().contains("différents"));
    bench.draw("erreur");
    bench.type_pin("482913");
    bench.type_pin("482913");
    assert_eq!(state.get_person_name(), "Léa");
    // Choisi avec le profil : l'administration est prête sans rien redemander.
    let people = bench.control.people();
    people
        .verify_remote(&bench.id("Léa"), "un chat noir")
        .unwrap();
    assert!(bench.control.config().admin.code.is_empty());
    assert_eq!(state.get_section(), Section::Profiles);
    assert!(bench.labels().contains(&"À noter maintenant".to_owned()));
    bench.draw("secours");
    // Le bouton n'a pas de nom de ligne.
    bench.act("", "", 1);
    assert!(bench.labels().contains(&"Léa".to_owned()));
}

fn membre(bench: &Bench) {
    let state = bench.state();
    bench.act("Une personne de plus", "", 1);
    bench.act("Prénom", "Tom", 0);
    bench.act("Couleur", "", 1);
    bench.act("Il ne reste que le NIP", "", 1);
    bench.type_pin("2580");
    bench.type_pin("2580");
    assert_eq!(bench.control.people().list().len(), 2);
    bench.draw("liste");
    // Partir revient à la page de repos, et le menu ne garde que ce qui est à tous.
    bench.logic().invoke_leave_person();
    bench.pass(100);
    assert!(matches!(
        bench.commands.borrow_mut().try_recv(),
        Ok(Command::Stop)
    ));
    assert_eq!(
        (state.get_page(), state.get_person_name()),
        (Page::Home, "".into())
    );
    let pages = || -> usize {
        state
            .get_menu()
            .iter()
            .map(|group| group.pages.row_count())
            .sum()
    };
    let guest = pages();
    bench.open(Section::Modules);
    assert_eq!(state.get_section(), Section::Screen);
    assert!(
        state.get_profile_open(),
        "la fenêtre propose d'ouvrir un profil"
    );
    bench.draw("qui");
    bench.enter("Tom", "9999");
    assert!(state.get_profile_open() && state.get_person_name().is_empty());
    bench.draw("faux");
    // Un membre n'a pas de code de secours.
    bench.logic().invoke_forgot_pin();
    assert_eq!(state.get_profile_step(), ProfileStep::Pin);
    bench.type_pin("2580");
    assert_eq!(state.get_person_name(), "Tom");
    assert!(pages() > guest);
    bench.open(Section::Access);
    assert_ne!(state.get_section(), Section::Access);
    state.set_profile_open(false);
    bench.open(Section::Profiles);
    assert!(!bench.labels().contains(&"Administrateur".to_owned()));
    bench.draw("tom");
    state.set_menu_open(true);
    bench.draw("menu-tom");
    // Il ne se nomme pas administrateur, et ne touche pas à l'appareil.
    let tom = bench.id("Tom");
    let rise = Change::Edit {
        id: tom.clone(),
        name: "Tom".to_owned(),
        color: 1,
        admin: true,
    };
    bench.control.alter_people(rise).unwrap_err();
    let pin = Change::Pin {
        id: bench.id("Léa"),
        pin: Secret::new("735914"),
    };
    bench.control.alter_people(pin).unwrap_err();
    let mut config = bench.control.config();
    config.wake.paused = true;
    bench.control.save(config).unwrap_err();
}

fn pages_et_tuiles(bench: &Bench) {
    let (state, control) = (bench.state(), &bench.control);
    let (lea, tom) = (bench.id("Léa"), bench.id("Tom"));
    // Tom ajoute sa page ; Léa a la sienne.
    bench.logic().invoke_add_board();
    bench.pass(50);
    assert_eq!(state.get_boards().row_count(), 2);
    let seen = state.get_boards().row_data(1).unwrap();
    assert!(seen.mine && !seen.locked);
    assert!(state.get_boards().row_data(0).unwrap().locked);
    // Pas celle de la maison.
    bench.logic().invoke_name_board(0, "À Tom".into());
    assert_eq!(control.config().display.home()[0].name, "");
    bench.logic().invoke_name_board(1, "À Tom".into());
    assert_eq!(control.config().display.home()[1].name, "À Tom");
    control
        .acting_for(control.people().on_behalf(&lea))
        .change_pages(|pages| {
            pages.push(HomePage {
                owner: lea.clone(),
                name: "À Léa".to_owned(),
                ..HomePage::default()
            });
        })
        .unwrap();
    control
        .change(|config| {
            let house = Module {
                enabled: true,
                guest: Some(false),
                ..Module::default()
            };
            config.modules.insert("a.ferme".to_owned(), house.clone());
            let open = Module {
                guest: Some(true),
                ..house
            };
            config.modules.insert("a.ouvert".to_owned(), open);
        })
        .unwrap();
    // Relu par les modules, comme après un vrai réglage.
    let admin = control.acting_for(control.people().on_behalf(&lea));
    admin.save(control.config()).unwrap();
    for (module, title) in [
        ("a.ouvert".to_owned(), "Ouvert"),
        ("a.ferme".to_owned(), "Fermé"),
        (format!("a.agenda@{tom}"), "Agenda de Tom"),
        (format!("a.agenda@{lea}"), "Agenda de Léa"),
    ] {
        control.emit(Event::Tile {
            module,
            source: title.to_owned(),
            widgets: vec![text("w", title)],
        });
    }
    let look = |who: &str| {
        bench.pass(100);
        let columns: Vec<_> = state.get_columns().iter().collect();
        let mut titles: Vec<String> = columns
            .iter()
            .flat_map(|column| column.iter().map(|card| card.title.to_string()))
            .collect();
        titles.sort();
        let boards = state.get_boards();
        let boards: Vec<String> = boards.iter().map(|board| board.name.to_string()).collect();
        println!("{who}: {titles:?} {boards:?}");
        (titles, boards)
    };
    let (titles, boards) = look("Tom");
    assert_eq!(titles, ["Agenda de Tom", "Fermé", "Ouvert"]);
    assert_eq!(boards, ["", "À Tom"]);
    state.set_page(Page::Home);
    bench.draw("page-tom");
    bench.enter("Léa", "482913");
    let (titles, boards) = look("Léa");
    assert_eq!(titles, ["Agenda de Léa", "Fermé", "Ouvert"]);
    assert_eq!(boards, ["", "À Léa"]);
    bench.logic().invoke_leave_person();
    let (titles, boards) = look("maison");
    assert_eq!(titles, ["Ouvert"]);
    assert_eq!(boards, [""]);
}

/// Rappels, travaux, conversations, journal et enregistrement : rien ne passe d'un à l'autre.
fn listes(bench: &Bench) {
    let control = &bench.control;
    let (lea, tom) = (bench.id("Léa"), bench.id("Tom"));
    let soon = clock::now().checked_add(2.hours()).unwrap();
    let owners = [("", "maison"), (lea.as_str(), "léa"), (tom.as_str(), "tom")];
    for (owner, word) in owners {
        let alarms = control.alarms();
        alarms.remind_for(owner, word, &soon, Repeat::None).unwrap();
        let running = alarms.works().begin(Work {
            owner: owner.to_owned(),
            title: word.to_owned(),
            ..Work::default()
        });
        running.finish(Outcome::Done, "", true);
        let trace = control.journal().conversations().begin(Origin::Text, owner);
        trace.request(word);
        trace.finish(None);
    }
    let words = |who: &Who| {
        let seen = control.acting_for(who.clone());
        let reminders = seen.reminders().into_iter().map(|item| item.title);
        let works = Backend::works(&seen).into_iter().map(|work| work.title);
        (reminders.collect::<Vec<_>>(), works.collect::<Vec<_>>())
    };
    let person = |id: &str| control.people().on_behalf(id);
    let sorted = |mut all: Vec<String>| {
        all.sort();
        all
    };
    for (who, expected) in [
        (Who::Guest, vec!["maison"]),
        (person(&tom), vec!["maison", "tom"]),
        (person(&lea), vec!["léa", "maison"]),
    ] {
        let (reminders, done) = words(&who);
        assert_eq!(sorted(reminders), expected);
        assert_eq!(sorted(done), expected);
    }
    // Un numéro deviné ne donne rien.
    let of = |title: &str| -> Reminder {
        let all = control.alarms().list().into_iter();
        let mut all = all.filter(|item| item.kind == Kind::Reminder);
        all.find(|item| item.title == title).unwrap()
    };
    let as_lea = control.acting_for(person(&lea));
    as_lea.remind(of("tom").id, Action::Dismiss).unwrap_err();
    let as_tom = control.acting_for(person(&tom));
    as_tom.remind(of("tom").id, Action::Dismiss).unwrap();
    let search = |who: &Who| {
        let search = albertos_core::database::Search {
            until: u64::MAX,
            who: who.clone(),
            ..Default::default()
        };
        let found = control.journal().conversations().search(&search);
        sorted(found.into_iter().map(|talk| talk.request).collect())
    };
    assert_eq!(search(&person(&tom)), ["maison", "tom"]);
    assert_eq!(search(&person(&lea)), ["léa", "maison"]);
    // Un compte à quelqu'un ne se voit, ne se prend et ne s'efface que par lui.
    let account = Cell::new(String::new());
    let content = Content {
        username: "léa@exemple.ca".to_owned(),
        secret: Secret::new("mot-de-passe"),
    };
    let modules = control.modules();
    modules
        .alter("", |vault| {
            let about = (CredentialKind::Login, "Courriel", "Compte de Léa");
            account.set(vault.add(&lea, about, &content)?);
            Ok(())
        })
        .unwrap();
    let account = account.take();
    let kept = |who: &Control| who.credentials().len();
    let guest = control.acting_for(Who::Guest);
    assert_eq!((kept(&as_lea), kept(&as_tom), kept(&guest)), (1, 0, 0));
    as_tom.give_credential(&account, &tom).unwrap_err();
    as_tom.remove_credential(&account).unwrap_err();
    as_lea.give_credential(&account, "").unwrap();
    // À la maison, un membre peut s'en servir, pas le régler.
    assert_eq!((kept(&as_lea), kept(&as_tom)), (1, 0));
    // Les réglages d'un autre survivent à un enregistrement qui ne les a pas vus.
    let mut config = control.config();
    config
        .modules
        .insert(format!("a.agenda@{tom}"), Module::default());
    as_lea.save(config).unwrap_err();
    as_tom.uninstall("a.ouvert").unwrap_err();
}

/// Ce que l'assistant retient : à la maison pour tous, le reste à chacun.
fn memoire(bench: &Bench) {
    let (control, tom) = (&bench.control, bench.id("Tom"));
    let add = |text: &str| Edit::Add { text: text.into() };
    let as_tom = control.acting_for(control.people().on_behalf(&tom));
    let guest = control.acting_for(Who::Guest);
    as_tom
        .edit_memory(false, add("Tom est allergique aux noix"))
        .unwrap();
    for (who, home) in [(&as_tom, true), (&guest, true), (&guest, false)] {
        who.edit_memory(home, add("Non")).unwrap_err();
    }
    // Léa écrit à l'écran, d'abord pour elle, puis pour la maison.
    bench.enter("Léa", "482913");
    bench.open(Section::Memory);
    bench.draw("memoire-vide");
    let write = |rank: usize, text: &str| {
        let form = bench.state().get_form();
        let places = form.iter().enumerate().filter_map(|(group, content)| {
            let row = content.rows.iter().position(|row| row.value == "Ajouter")?;
            Some((i32::try_from(group).unwrap(), i32::try_from(row).unwrap()))
        });
        let (group, row) = places.collect::<Vec<_>>()[rank];
        bench.logic().invoke_form(group, row, "".into(), 1);
        bench.pass(50);
        bench.act("À retenir", text, 0);
    };
    write(0, "Léa prend le bus de 7 h 40");
    write(1, "Les poubelles passent le mardi");
    let labels = bench.labels();
    assert!(
        labels.contains(&"Léa prend le bus de 7 h 40".to_owned()),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label.contains("noix")),
        "{labels:?}"
    );
    bench.draw("memoire");
    bench.act("Léa prend le bus de 7 h 40", "", 2);
    bench.draw("memoire-phrase");
    bench.act("À retenir", "Léa prend le bus de 7 h 55", 0);

    let texts = |who: &Control| {
        let known = who.memory().unwrap();
        let all = known
            .home
            .into_iter()
            .chain(known.mine.into_iter().flatten());
        all.map(|fact| fact.text).collect::<Vec<_>>()
    };
    assert_eq!(
        texts(control),
        [
            "Les poubelles passent le mardi",
            "Léa prend le bus de 7 h 55"
        ]
    );
    assert_eq!(
        texts(&as_tom),
        [
            "Les poubelles passent le mardi",
            "Tom est allergique aux noix"
        ]
    );
    bench.logic().invoke_leave_person();
    bench.pass(50);
    // Fermée avec le profil, la page ne montre plus rien.
    assert!(!bench.labels().iter().any(|label| label.contains("bus")));
    assert_eq!(texts(control), Vec::<String>::new());
}

/// Les conversations d'avant le premier profil restent à la maison, que tout le monde voit et que
/// seul un administrateur efface. L'écran dit pourquoi la liste est vide quand aucun profil n'est ouvert.
fn conversations(bench: &Bench) {
    let state = bench.state();
    let (lea, tom) = (bench.id("Léa"), bench.id("Tom"));
    let history = bench.control.history();
    for (owner, title) in [("", "avant"), (&lea, "à Léa"), (&tom, "à Tom")] {
        let text = title.to_owned();
        let asked = Item::Request { text, trace: None };
        history.save(owner, vec![asked]).unwrap();
    }
    let titles = || {
        bench.logic().invoke_open_history();
        let talks = state.get_past_talks();
        let titles = talks.iter().map(|talk| talk.title.to_string());
        titles.collect::<Vec<_>>()
    };
    bench.logic().invoke_leave_person();
    bench.pass(50);
    assert_eq!(titles(), ["avant"]);
    assert!(!state.get_past_mine());
    bench.draw("conversations-ferme");
    bench.enter("Tom", "2580");
    assert_eq!(titles(), ["à Tom", "avant"]);
    let talks = state.get_past_talks();
    assert!(talks.row_data(0).unwrap().mine && !talks.row_data(1).unwrap().mine);
    bench
        .logic()
        .invoke_forget_talk(talks.row_data(1).unwrap().id);
    assert_eq!(titles(), ["à Tom", "avant"]);
    bench.enter("Léa", "482913");
    assert_eq!(titles(), ["à Léa", "avant"]);
    let old = state.get_past_talks().row_data(1).unwrap();
    bench.logic().invoke_read_talk(old.id);
    assert_eq!(state.get_past().row_count(), 1);
    // Tout effacer : ce qui est montré, pas ce qui est à Tom.
    bench.logic().invoke_forget_talks();
    assert_eq!(titles(), [""; 0]);
    assert_eq!(history.list(&tom, "").unwrap().len(), 1);
    state.set_page(Page::Home);
}

/// Le code de secours, à l'écran, donne un nouveau NIP et un nouveau code.
fn oubli(bench: &Bench) {
    let state = bench.state();
    let code = bench.control.people().renew_rescue().unwrap();
    bench.enter("Léa", "111222");
    bench.logic().invoke_forgot_pin();
    assert_eq!(state.get_profile_step(), ProfileStep::Rescue);
    bench.draw("rescue");
    bench.logic().invoke_rescue(code.into());
    bench.type_pin("735914");
    bench.type_pin("735914");
    assert_eq!(state.get_person_name(), "Léa");
    assert!(bench.labels().contains(&"À noter maintenant".to_owned()));
}

/// Un profil laissé ouvert ne se ferme pas, mais redemande le NIP pour ce qui compte.
fn jamais(bench: &Bench) {
    let state = bench.state();
    bench.enter("Léa", "482913");
    bench.open(Section::Profiles);
    bench.act("Fermer le profil", "", 5);
    assert_eq!(bench.control.config().profiles.leave_after, 0);
    bench.draw("jamais");
    bench
        .clock
        .set(bench.clock.get() + Duration::from_secs(36_000));
    profile::tick(&bench.control, &bench.view);
    bench.pass(50);
    assert_eq!(state.get_person_name(), "Léa");
    let old = bench.control.people().renew_rescue().unwrap();
    bench.act("Le remplacer", "", 1);
    assert_eq!(bench.labels()[0], "NIP");
    bench.act("NIP", "1379", 0);
    assert_eq!(bench.labels()[0], "NIP");
    bench.act("NIP", "482913", 0);
    assert!(bench.labels().contains(&"À noter maintenant".to_owned()));
    assert_ne!(old, "");
    bench.act("", "", 1);
    // Le mot de passe de l'administration se choisit ici aussi.
    bench.act("Léa", "", 1);
    bench.act("Mot de passe d’administration", "un chat gris", 0);
    let lea = bench.id("Léa");
    if bench.labels()[0] == "NIP" {
        bench.act("NIP", "482913", 0);
    }
    let people = bench.control.people();
    people.verify_remote(&lea, "un chat gris").unwrap();
    let mut config = bench.control.config();
    config.profiles.leave_after = 2;
    bench.control.save(config).unwrap();
}

/// La fin du premier démarrage montre l'adresse de l'administration, déjà protégée, sans
/// rien redemander.
fn derniere_etape(bench: &Bench) {
    let state = bench.state();
    bench.enter("Léa", "482913");
    let welcomed = |on| bench.control.change(|config| config.welcomed = on).unwrap();
    welcomed(false);
    state.set_page(Page::Welcome);
    state.set_welcome_step(WelcomeStep::Finish);
    state.set_section(Section::Access);
    bench.logic().invoke_opened(Section::Access);
    bench.pass(50);
    settings::refresh(&bench.ui, &bench.control);
    assert!(state.get_admin_ready());
    assert!(
        !bench
            .labels()
            .contains(&"Mot de passe d’administration".to_owned())
    );
    bench.draw("fin");
    welcomed(true);
    state.set_page(Page::Home);
}

/// Un geste compte comme une présence, même là où aucun bouton ne le dit.
fn presence(bench: &Bench) {
    let state = bench.state();
    let view = |act: fn(&mut View, &MainWindow)| {
        let (ui, view) = (bench.ui.as_weak(), Rc::clone(&bench.view));
        move || act(&mut view.borrow_mut(), &ui.unwrap())
    };
    bench.logic().on_touched(view(View::touch));
    bench.enter("Léa", "482913");
    bench.open(Section::Online);
    for _ in 0..4 {
        bench.clock.set(bench.clock.get() + Duration::from_secs(90));
        // Un interrupteur, puis le vide sous la page.
        bench.tap(700.0, 150.0);
        bench.pass(50);
        profile::tick(&bench.control, &bench.view);
        bench.pass(50);
        assert_eq!(state.get_person_name(), "Léa");
    }
    state.set_page(Page::Home);
    bench.pass(50);
    bench.view.borrow_mut().touch(&bench.ui);
}

/// Le calme ferme le profil ; le supprimer efface tout ce qui est à lui.
fn depart(bench: &Bench, folder: &Path) {
    let state = bench.state();
    // Trop tôt.
    bench.clock.set(bench.clock.get() + Duration::from_secs(60));
    profile::tick(&bench.control, &bench.view);
    bench.pass(50);
    assert_eq!(state.get_person_name(), "Léa");
    bench.clock.set(bench.clock.get() + Duration::from_secs(61));
    profile::tick(&bench.control, &bench.view);
    bench.pass(50);
    assert_eq!(state.get_person_name(), "");
    // Le code à noter ne reste pas pour le suivant.
    bench.enter("Tom", "2580");
    bench.open(Section::Profiles);
    assert!(!bench.labels().contains(&"À noter maintenant".to_owned()));
    let tom = bench.id("Tom");
    let lea = bench.control.people().on_behalf(&bench.id("Léa"));
    let as_lea = bench.control.acting_for(lea);
    let remove = Change::Remove { id: tom.clone() };
    // Son profil est ouvert à l'écran.
    as_lea.alter_people(remove.clone()).unwrap_err();
    bench.logic().invoke_leave_person();
    bench.pass(50);
    let own = folder.join("people").join(&tom);
    std::fs::create_dir_all(own.join("modules/a.agenda")).unwrap();
    as_lea.alter_people(remove).unwrap();
    assert!(!own.exists());
    let config = bench.control.config();
    assert!(config.modules.keys().all(|key| !key.ends_with(&tom)));
    assert!(config.display.pages.iter().all(|page| page.owner != tom));
    assert!(
        bench
            .control
            .alarms()
            .list()
            .iter()
            .all(|item| item.owner != tom)
    );
}

/// Du bouton « Rechercher » au module, qui ne reçoit que l'appareil choisi. Le réseau est
/// le vrai : sans rien qui s'annonce, l'essai s'arrête à la liste vide.
#[test]
#[ignore = "demande les modules compilés, et cherche sur le vrai réseau"]
fn un_module_ne_recoit_que_l_appareil_choisi() {
    let folder = tempfile::tempdir().unwrap();
    let modules = folder.path().join("modules");
    std::fs::create_dir(&modules).unwrap();
    let wasm = albertos_test::module("essai");
    std::fs::copy(&wasm, modules.join("essai.wasm")).unwrap();
    let module = Module {
        enabled: true,
        approved: albertos_host::digest(&std::fs::read(wasm).unwrap()),
        ..Module::default()
    };
    let config = Config {
        modules: [("essai".to_owned(), module)].into(),
        ..Config::default()
    };
    config.save(folder.path()).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let bench = Bench::new(folder.path());
    let watched = bench.control.modules().clone();
    runtime.spawn(async move { watched.watch().await });
    let wait = |done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
            settings::refresh(&bench.ui, &bench.control);
            bench.pass(50);
        }
        panic!("trop long : {:?}", bench.labels());
    };
    let sees = || {
        let nothing = serde_json::json!({});
        let modules = bench.control.modules();
        let answer = modules.call(&Who::Anyone, "essai__config", &nothing);
        runtime.block_on(answer).ok().map(|answer| answer.summary)
    };
    wait(&|| sees().is_some());
    bench.open(Section::Modules);
    bench.logic().invoke_open_module(0);
    bench.pass(50);
    bench.draw("adresse");
    bench.act("Source", "", -3);
    assert_eq!(bench.state().get_form_inside(), "Appareils trouvés");
    let searching = || bench.labels().contains(&"Recherche en cours…".to_owned());
    assert!(searching());
    bench.draw("cherche");
    wait(&|| !searching());
    bench.draw("trouves");
    let form = bench.state().get_form();
    let rows: Vec<_> = form
        .iter()
        .flat_map(|group| group.rows.iter().collect::<Vec<_>>())
        .collect();
    let found: Vec<_> = rows.iter().filter(|row| row.value == "Choisir").collect();
    let Some(chosen) = found.first() else {
        println!("rien ne s'annonce ici");
        return;
    };
    bench.act(&chosen.label, "", 1);
    assert_ne!(bench.state().get_form_inside(), "Appareils trouvés");
    bench.draw("choisi");
    let address = chosen.hint.as_str();
    wait(&|| sees().is_some_and(|seen| seen.contains(address)));
    let given = sees().unwrap();
    assert!(
        found[1..]
            .iter()
            .all(|other| !given.contains(other.hint.as_str()))
    );
    assert!(!given.contains(chosen.label.as_str()), "{given}");
}
