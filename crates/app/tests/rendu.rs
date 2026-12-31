//! Dessine l'interface sans fenêtre, à partir du plus petit écran visé.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test rendu` enregistre les images.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::history::Item;
use albertos::past;
use albertos::settings;
use albertos::view::View;
use albertos::zoom;
use albertos_admin::Backend;
use albertos_core::config::{Display, Rest, RestMode};
use albertos_core::conversation::Origin;
use albertos_core::database::Search;
use albertos_core::reminder::{self, Kind, Reminder, Repeat, State as Progress};
use albertos_core::{Event, Phase, widget};
use albertos_i18n::Language;
use albertos_ui::{
    Card, Channel, EntryKind, Fact, FactGroup, FieldKind, FormTone, Grip, Keys, Link, Logic,
    MainWindow, ModulePick, NoticeAction, Page, RestMode as RestChoice, Section, SoundLevel,
    SoundStep, State, Typing, UpdateInfo, UpdateStep, WelcomeStep, WifiNetwork, WifiStep,
};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, Model, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, SharedPixelBuffer,
};

/// Écran en mémoire, dont le test fait avancer l'horloge.
struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

const TILES: &str = r#"[
  {"type":"kpi","title":"Québec","value":"−3","unit":"°C","detail":"Peu nuageux, ressenti −9 °C"},
  {"type":"chart","title":"Prochaines heures","unit":"°C","labels":["12 h","15 h","18 h","21 h","0 h","3 h","6 h"],"values":[-2,1,0.5,-3,-5,-7,-6]},
  {"type":"table","title":"Pièces","columns":["Pièce","Temp."],"rows":[["Salon","21,5 °C"],["Chambre des enfants","19 °C"]]},
  {"type":"actions","title":"Commandes","actions":[{"id":"a","label":"Lampe du salon : allumée","tone":"good"},{"id":"b","label":"Déverrouiller la porte","tone":"danger"}]},
  {"type":"chart","title":"Consommation","unit":"kWh","kind":"bar","labels":["L","M","M","J","V","S","D"],"values":[12,14,9,11,16,21,18]}
]"#;

const CONTROLS: &str = r#"[
  {"type":"controls","title":"Salon","groups":[
    {"title":"Température","icon":"thermometer","value":"21,5","unit":"°C"},
    {"sliders":[{"id":"salon","label":"Plafonnier","value":60,"unit":"%","icon":"lightbulb","toggle":"t","on":true,"tint":"light"}]},
    {"title":"Musique","detail":"Gymnopédie nº 1, Erik Satie","icon":"speaker","on":true,
     "buttons":[{"id":"back","icon":"skip-back","label":"Précédent"},{"id":"play","icon":"pause","label":"Mettre en pause","on":true},
       {"id":"stop","icon":"square","label":"Arrêter"},{"id":"next","icon":"skip-forward","label":"Suivant"},{"id":"mute","icon":"volume-x","label":"Couper le son"}],
     "sliders":[{"id":"volume","label":"Volume","value":35,"unit":"%","icon":"volume-2"}]},
    {"title":"Porte","detail":"déverrouillée","buttons":[{"id":"lock","icon":"lock-open","label":"Verrouiller","on":true,"tint":"danger"}]}]},
  {"type":"controls","title":"Chambre des enfants","groups":[
    {"title":"Chauffage","detail":"chauffage","icon":"flame","on":true,"tint":"heat","value":"20,5","unit":"°",
     "buttons":[{"id":"off","icon":"power","label":"Éteindre"},{"id":"heat","icon":"flame","label":"Chauffage","on":true,"tint":"heat"},{"id":"cool","icon":"snowflake","label":"Climatisation","tint":"cool"}],
     "sliders":[{"id":"temp","label":"Consigne","value":21.5,"min":7,"max":30,"step":0.5,"unit":"°","icon":"thermometer","tint":"heat"}]},
    {"sliders":[{"id":"night","label":"Veilleuse au-dessus du lit","value":0,"unit":"%","icon":"lightbulb-off","toggle":"u","tint":"light"},
      {"id":"fan","label":"Ventilateur","value":2,"max":3,"unit":"/ 3","icon":"fan","toggle":"v","on":true}],
     "buttons":[{"id":"swing","icon":"move-horizontal","label":"Oscillation","on":true},{"id":"way","icon":"rotate-cw","label":"Changer le sens"}]},
    {"title":"Humidité","icon":"droplets","on":true,"tint":"cool","value":"41","unit":"%","level":41},
    {"title":"Fenêtre","detail":"ouverte","icon":"door-open","on":true,"tint":"warning"},
    {"title":"Serrure","detail":"verrouillée","buttons":[{"id":"l2","icon":"lock","label":"Déverrouiller","on":true,"tint":"good"}]}]}
]"#;

/// Lampe de couleur dont les trois curseurs partagent une place.
const COLORS: &str = r##"[
  {"type":"controls","title":"Salon","groups":[
    {"sliders":[
      {"id":"dim","label":"Plafonnier","value":60,"unit":"%","icon":"lightbulb","toggle":"t","on":true,"color":"#2060ff","tab":{"icon":"sun","label":"Intensité"}},
      {"id":"hue","label":"Plafonnier","value":0,"max":360,"icon":"lightbulb","toggle":"t","on":true,"color":"#2060ff","colors":["#ff0000","#ffff00","#00ff00","#00ffff","#0000ff","#ff00ff","#ff0000"],"tab":{"icon":"palette","label":"Couleur"}},
      {"id":"white","label":"Plafonnier","value":4000,"min":2000,"max":6500,"step":50,"unit":"K","icon":"lightbulb","toggle":"t","on":true,"color":"#2060ff","colors":["#ff890e","#ffd1a3","#fffefa"],"tab":{"icon":"thermometer-sun","label":"Blanc"}}]},
    {"title":"Température","icon":"thermometer","value":"21,5","unit":"°C"}]}
]"##;

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    ui: MainWindow,
    view: Rc<RefCell<View>>,
    folder: Option<PathBuf>,
}

impl Bench {
    fn new() -> Self {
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
        zoom::connect(&ui);
        ui.global::<Logic>().on_columns_changed({
            let (ui, view) = (ui.as_weak(), Rc::clone(&view));
            move |count| {
                let count = usize::try_from(count).unwrap();
                view.borrow_mut().set_columns(&ui.unwrap(), count);
            }
        });
        let state = ui.global::<State>();
        state.set_clock("14:05".into());
        state.set_date("mercredi 23 décembre".into());
        ui.show().unwrap();
        Self {
            window,
            clock,
            ui,
            view,
            folder: std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from),
        }
    }

    fn apply(&self, event: Event) {
        self.view.borrow_mut().apply(&self.ui, event);
    }

    /// Laisse passer le temps des animations, puis dessine.
    fn draw(&self, name: &str, width: u32, height: u32) -> Vec<u8> {
        self.window.set_size(PhysicalSize::new(width, height));
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
        for _ in 0..6 {
            self.clock
                .set(self.clock.get() + Duration::from_millis(250));
            slint::platform::update_timers_and_animations();
            self.view.borrow_mut().animate(&self.ui);
            self.window.request_redraw();
            self.window.draw_if_needed(|renderer| {
                renderer.render(pixels.make_mut_slice(), usize::try_from(width).unwrap());
            });
        }
        if let Some(folder) = &self.folder {
            let path = folder.join(format!("{name}-{width}x{height}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), width, height, color).unwrap();
        }
        pixels.as_bytes().to_vec()
    }

    /// Donne sa place à chaque élément, sans rien dessiner.
    fn settle(&self, width: u32, height: u32) {
        self.window.set_size(PhysicalSize::new(width, height));
        for _ in 0..3 {
            self.clock
                .set(self.clock.get() + Duration::from_millis(250));
            slint::platform::update_timers_and_animations();
        }
    }

    /// Pose et lève un doigt.
    fn tap(&self, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
            WindowEvent::PointerExited,
        ] {
            self.window.dispatch_event(event);
        }
    }

    /// Glisse un doigt du bord du haut vers le bas.
    fn swipe_down(&self, x: f32) {
        let button = PointerEventButton::Left;
        let at = |y| slint::LogicalPosition::new(x, y);
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position: at(4.0) });
        self.window.dispatch_event(WindowEvent::PointerPressed {
            position: at(4.0),
            button,
        });
        for step in 1..=12_u8 {
            let position = at(4.0 + 15.0 * f32::from(step));
            self.window
                .dispatch_event(WindowEvent::PointerMoved { position });
            self.clock.set(self.clock.get() + Duration::from_millis(16));
            slint::platform::update_timers_and_animations();
        }
        self.window.dispatch_event(WindowEvent::PointerReleased {
            position: at(184.0),
            button,
        });
        self.window.dispatch_event(WindowEvent::PointerExited);
    }

    fn kinds(&self) -> Vec<EntryKind> {
        let entries = self.ui.global::<State>().get_entries();
        entries.iter().map(|entry| entry.kind).collect()
    }
}

const SIZES: [(u32, u32); 3] = [(800, 480), (1280, 720), (1920, 1080)];

fn settings(theme: &str) -> Event {
    Event::Settings {
        online: false,
        voice: true,
        display: Display {
            theme: theme.to_owned(),
            ..Display::default()
        },
    }
}

#[test]
fn parcours_complet() {
    let bench = Bench::new();
    let state = bench.ui.global::<State>();
    bench.apply(settings("ocean"));
    let empty = bench.draw("repos-vide", 1280, 720);
    bench.apply(Event::Tile {
        module: "Maison".to_owned(),
        source: "Maison".to_owned(),
        widgets: widget::parse(TILES).unwrap(),
    });
    for (width, height) in SIZES {
        bench.draw("repos", width, height);
    }
    let calm = bench.draw("repos", 1280, 720);
    assert_ne!(calm, empty);
    // Sans réseau, puis sans Internet : une icône à côté de l'heure, chaque fois la sienne.
    state.set_link(Link::None);
    let alone = bench.draw("sans-reseau", 1280, 720);
    state.set_link(Link::Local);
    let cut = bench.draw("sans-internet", 1280, 720);
    assert!(alone != calm && cut != calm && alone != cut);
    bench.draw("sans-internet", 800, 480);
    state.set_link(Link::Good);

    // Écoute : la conversation remplace les widgets, avec une bulle en attente.
    bench.apply(Event::Phase(Phase::Listening));
    bench.apply(Event::Level(0.7));
    assert_eq!(state.get_page(), Page::Talk);
    assert_eq!(bench.kinds(), [EntryKind::Request]);
    for (width, height) in SIZES {
        bench.draw("ecoute", width, height);
    }
    let listening = bench.draw("ecoute", 800, 480);

    bench.apply(Event::Phase(Phase::Thinking));
    bench.apply(Event::Request {
        text: "Quel temps fait-il à Québec ?".to_owned(),
        trace: 1,
    });
    bench.apply(Event::Turn);
    let thinking = bench.draw("reflexion", 800, 480);
    assert_ne!(listening, thinking);

    // Le modèle parle, appelle un outil, puis conclut : trois éléments distincts.
    bench.apply(Event::ReplyPart("Je regarde.".to_owned()));
    bench.apply(Event::Widgets {
        source: "Météo".to_owned(),
        widgets: widget::parse(TILES).unwrap().into_iter().take(2).collect(),
    });
    bench.apply(Event::Turn);
    bench.apply(Event::ReplyPart("Il fait moins trois ".to_owned()));
    bench.apply(Event::Phase(Phase::Speaking));
    bench.apply(Event::Level(0.6));
    let expected = [
        EntryKind::Request,
        EntryKind::Reply,
        EntryKind::Cards,
        EntryKind::Reply,
    ];
    assert_eq!(bench.kinds(), expected);
    for (width, height) in SIZES {
        bench.draw("reponse", width, height);
    }
    let text = "Il fait moins trois degrés et le ciel est peu nuageux.";
    bench.apply(Event::Reply(text.to_owned()));
    bench.apply(Event::Phase(Phase::Idle));
    assert_eq!(bench.kinds(), expected);
    let last = state.get_entries().row_data(3).unwrap();
    assert_eq!((last.text.as_str(), last.live), (text, false));
    bench.draw("fin", 1280, 720);

    // Une écoute sans parole n'ajoute rien, et referme une conversation vide.
    bench.apply(Event::Phase(Phase::Listening));
    bench.apply(Event::Phase(Phase::Idle));
    assert_eq!(bench.kinds(), expected);
    bench.view.borrow_mut().leave_talk(&bench.ui);
    assert_eq!(state.get_page(), Page::Home);
    bench.apply(Event::Phase(Phase::Listening));
    bench.apply(Event::Phase(Phase::Idle));
    assert_eq!(state.get_page(), Page::Home);

    bench.apply(Event::Phase(Phase::Listening));
    bench.apply(Event::Failure("Le modèle ne répond pas.".to_owned()));
    bench.apply(Event::Phase(Phase::Error));
    assert_eq!(bench.kinds(), [EntryKind::Notice]);
    bench.draw("erreur", 800, 480);
    state.set_typing(true);
    bench.draw("clavier", 800, 480);
    bench.view.borrow_mut().leave_talk(&bench.ui);

    application(&bench);
    // La suite montre un appareil complet.
    state.set_os(true);
    notifications(&bench);
    deplacement(&bench);
    historique(&bench);
    calme(&bench);
    plein_ecran(&bench);
    tailles(&bench);
    reglables(&bench);
    parametres(&bench);
    accueil(&bench);
    langues(&bench);
}

/// La langue choisie change tout l'écran sans le relancer, et le français revient.
fn langues(bench: &Bench) {
    let folder = tempfile::tempdir().unwrap();
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let control = Control::new(folder.path(), events).unwrap();
    let mut choose = |code: &str| {
        control.choose_language(code).unwrap();
        while let Ok(event) = received.try_recv() {
            bench.apply(event);
        }
        settings::mirror(&bench.ui, &control);
        // La liste coche la langue des textes, même changée depuis l'administration.
        let state = bench.ui.global::<State>();
        let index = usize::try_from(state.get_language_index()).unwrap();
        assert_eq!(Language::all().nth(index).unwrap().code(), code);
    };
    let state = bench.ui.global::<State>();
    let draw = |language: &str| -> Vec<Vec<u8>> {
        let mut pictures = Vec::new();
        state.set_page(Page::Settings);
        for section in [
            Section::Widgets,
            Section::Talk,
            Section::Notices,
            Section::Sound,
            Section::Voice,
            Section::Themes,
            Section::Screen,
            Section::Language,
            Section::Network,
            Section::Time,
            Section::Modules,
            Section::Update,
            Section::About,
        ] {
            state.set_section(section);
            bench.draw(&format!("{language}-{section:?}"), 1280, 720);
            pictures.push(bench.draw(&format!("{language}-{section:?}"), 800, 480));
        }
        state.set_page(Page::Welcome);
        for step in [
            WelcomeStep::Language,
            WelcomeStep::Voice,
            WelcomeStep::Finish,
        ] {
            state.set_welcome_step(step);
            pictures.push(bench.draw(&format!("{language}-accueil-{step:?}"), 800, 480));
        }
        state.set_page(Page::Home);
        pictures
    };
    choose("fr");
    let french = draw("fr");
    for (code, ocean) in [
        ("en", "Ocean"),
        ("es", "Océano"),
        ("it", "Oceano"),
        ("pt", "Oceano"),
    ] {
        choose(code);
        assert_eq!(state.get_themes().row_data(0).unwrap().name, ocean);
        for (page, (french, other)) in french.iter().zip(&draw(code)).enumerate() {
            assert_ne!(french, other, "la page {page} n'est pas traduite en {code}");
        }
    }
    choose("fr");
    assert_eq!(state.get_themes().row_data(0).unwrap().name, "Océan");
    let picked = Rc::new(Cell::new(-1));
    bench.ui.global::<Logic>().on_choose_language({
        let picked = Rc::clone(&picked);
        move |index| picked.set(index)
    });
    state.set_page(Page::Welcome);
    state.set_welcome_step(WelcomeStep::Language);
    bench.draw("langues", 1280, 720);
    bench.draw("langues", 800, 480);
    // Chaque langue est une ligne ; un toucher rend son rang.
    bench.tap(400.0, 205.0);
    assert_eq!(picked.get(), 1);
    state.set_page(Page::Home);
}

/// Programme lancé sur un ordinateur : rien de ce que règle déjà son système.
fn application(bench: &Bench) {
    let state = bench.ui.global::<State>();
    assert!(!state.get_os());
    state.set_page(Page::Settings);
    state.set_section(Section::Time);
    bench.draw("app-fuseau", 1280, 720);
    let time = bench.draw("app-fuseau", 800, 480);
    state.set_section(Section::About);
    let about = bench.draw("app-apropos", 1280, 720);
    state.set_os(true);
    assert_ne!(bench.draw("os-apropos", 1280, 720), about);
    state.set_section(Section::Time);
    assert_ne!(bench.draw("os-fuseau", 800, 480), time);
    // Deux appareils du même nom : la page dit à quelle adresse celui-ci répond.
    state.set_device_name("Cuisine".into());
    state.set_device_host("cuisine.local".into());
    state.set_section(Section::Network);
    let named = bench.draw("os-nom", 800, 480);
    state.set_device_host("cuisine7.local".into());
    state.set_device_renamed(true);
    assert_ne!(bench.draw("os-nom-pris", 800, 480), named);
    state.set_os(false);

    // L'ordinateur a déjà son réseau : l'accueil n'en parle pas.
    state.set_page(Page::Welcome);
    state.set_welcome_step(WelcomeStep::Language);
    bench.draw("app-accueil", 800, 480);
    bench.tap(SUITE.0, SUITE.1);
    assert_eq!(state.get_welcome_step(), WelcomeStep::Person);
    state.set_admin_address("https://192.168.1.20:8080".into());
    state.set_admin_ready(true);
    state.set_welcome_step(WelcomeStep::Finish);
    bench.draw("app-fin", 800, 480);
    state.set_section(Section::Widgets);
    state.set_page(Page::Home);
}

/// Minuteur permanent, rappel arrivé, tâche à venir : pastilles, volet et bannière.
fn notifications(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let now = reminder::wall();
    let item = |id, kind, title: &str, body: &str, due: u64, progress| Reminder {
        owner: String::new(),
        picture: None,
        buttons: Vec::new(),
        id,
        kind,
        title: title.to_owned(),
        body: body.to_owned(),
        task: 0,
        source: String::new(),
        key: String::new(),
        quiet: false,
        failed: false,
        due,
        length: 600_000,
        repeat: Repeat::None,
        state: progress,
        late: false,
        ringing: false,
    };
    let quiet = bench.draw("notif-aucune", 800, 480);
    let timer = item(
        1,
        Kind::Timer,
        "Pâtes",
        "",
        now + 245_500,
        Progress::Waiting,
    );
    let mut check = item(
        5,
        Kind::Task,
        "Vérifier la maison",
        "Vérifie portes et fenêtres",
        now + 3_000_000,
        Progress::Waiting,
    );
    check.repeat = Repeat::Every(60);
    let found = "La fenêtre de la cuisine est ouverte et il fait 3 °C dehors.";
    let all = vec![
        timer.clone(),
        item(
            2,
            Kind::Reminder,
            "Sortir les poubelles",
            "",
            now,
            Progress::Done,
        ),
        item(
            3,
            Kind::Notice,
            "Vérifier la maison",
            found,
            now,
            Progress::Done,
        ),
        item(
            4,
            Kind::Reminder,
            "Appeler Léa",
            "",
            now + 90_000_000,
            Progress::Waiting,
        ),
        check,
    ];
    bench.apply(Event::Reminders(all.clone()));
    assert_eq!(state.get_notice_count(), 2);
    assert_eq!(state.get_timer_left(), "4:06");
    assert_eq!(state.get_upcoming().row_count(), 2);
    for (width, height) in SIZES {
        bench.draw("notif-pastilles", width, height);
    }
    assert_ne!(bench.draw("notif-pastilles", 800, 480), quiet);

    // La pastille ouvre le volet, un toucher à côté le ferme.
    bench.tap(80.0, 85.0);
    assert!(state.get_shade());
    for (width, height) in SIZES {
        bench.draw("notif-volet", width, height);
    }
    bench.draw("notif-volet", 800, 480);
    bench.tap(20.0, 240.0);
    assert!(!state.get_shade());

    banniere(bench, all);
}

fn banniere(bench: &Bench, mut all: Vec<Reminder>) {
    let state = bench.ui.global::<State>();
    // Un clic sur la barre du haut aussi, mais pas ailleurs sur le bord.
    bench.tap(150.0, 8.0);
    assert!(!state.get_shade());
    bench.tap(400.0, 8.0);
    assert!(state.get_shade());
    state.set_shade(false);
    // Glisser depuis le haut ouvre aussi le volet.
    bench.swipe_down(400.0);
    assert!(state.get_shade());
    state.set_shade(false);
    bench.draw("notif-pastilles", 800, 480);

    // Un minuteur sonne : la bannière reste tant qu'on ne l'arrête pas.
    all[0].state = Progress::Done;
    all[0].ringing = true;
    bench.apply(Event::Reminders(all.clone()));
    bench.apply(Event::Rang(all[0].clone()));
    bench.draw("notif-banniere", 1280, 720);
    bench.draw("notif-banniere", 800, 480);
    let pass = |seconds| {
        bench
            .clock
            .set(bench.clock.get() + Duration::from_secs(seconds));
        bench.view.borrow_mut().tick(&bench.ui);
    };
    pass(30);
    assert!(state.get_banner_shown());
    assert!(state.get_ringing());
    let first = bench.draw("notif-sonne", 1280, 720);
    bench
        .clock
        .set(bench.clock.get() + Duration::from_millis(330));
    assert_ne!(bench.draw("notif-sonne", 1280, 720), first);
    bench.draw("notif-sonne", 800, 480);
    let done = Rc::new(RefCell::new(Vec::new()));
    bench.ui.global::<Logic>().on_notice({
        let done = Rc::clone(&done);
        move |id, action| done.borrow_mut().push((id.to_string(), action))
    });
    bench.tap(150.0, 125.0);
    assert_eq!(*done.borrow(), [("1".to_owned(), NoticeAction::Dismiss)]);
    all.remove(0);
    bench.apply(Event::Reminders(all.clone()));
    assert!(!state.get_banner_shown());

    // Un rappel, lui, s'efface de lui-même et reste dans le volet.
    bench.apply(Event::Rang(all[0].clone()));
    assert!(state.get_banner_shown());
    bench.draw("notif-rappel", 800, 480);
    assert!(state.get_ringing());
    pass(5);
    assert!(!state.get_ringing() && state.get_banner_shown());
    pass(8);
    assert!(!state.get_banner_shown());
    assert_eq!(state.get_notice_count(), 2);
    bench.apply(Event::Reminders(Vec::new()));
    state.set_shade(true);
    // Le volume du volet suit celui que l'on demande à la voix, même après un toucher.
    let slider = || {
        let picture = bench.draw("notif-vide", 800, 480);
        picture[800 * 3 * 128..800 * 3 * 156].to_vec()
    };
    let before = slider();
    bench.tap(300.0, 141.0);
    state.set_sound_output_volume(30);
    let quiet = slider();
    state.set_sound_output_volume(80);
    assert!(slider() == before && quiet != before);
    state.set_shade(false);
}

/// Titres de la page de repos, colonne par colonne.
fn titles(bench: &Bench) -> Vec<Vec<String>> {
    let columns = bench.ui.global::<State>().get_columns();
    let titles = |column: ModelRc<Card>| column.iter().map(|card| card.title.into()).collect();
    columns.iter().map(titles).collect()
}

/// Glisse le premier widget de la première colonne en tête de la deuxième.
fn deplacement(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let moves = Rc::new(RefCell::new(Vec::new()));
    bench.ui.global::<Logic>().on_move_widget({
        let moves = Rc::clone(&moves);
        move |from_column, from_row, to_column, to_row| {
            let place = |column, row| {
                let index = |number: i32| usize::try_from(number).unwrap();
                (index(column), index(row))
            };
            let (from, to) = (place(from_column, from_row), place(to_column, to_row));
            moves.borrow_mut().push((from, to));
        }
    });
    bench.draw("repos", 1280, 720);
    let before = titles(bench);
    assert_eq!(before.len(), 2);
    bench.view.borrow_mut().edit(&bench.ui, true);
    bench.draw("edition", 800, 480);
    bench.draw("edition", 1280, 720);

    let at = |x, y| slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let (start, end) = (at(500.0, 150.0), at(1000.0, 100.0));
    bench
        .window
        .dispatch_event(WindowEvent::PointerMoved { position: start });
    let position = start;
    bench
        .window
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    for step in 1..=5_u8 {
        let part = f32::from(step) / 5.0;
        let position = at(
            start.x + (end.x - start.x) * part,
            start.y + (end.y - start.y) * part,
        );
        bench
            .window
            .dispatch_event(WindowEvent::PointerMoved { position });
        slint::platform::update_timers_and_animations();
    }
    bench.draw("edition-glisse", 1280, 720);
    let position = end;
    bench
        .window
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    bench.window.dispatch_event(WindowEvent::PointerExited);
    assert_eq!(*moves.borrow(), [((0, 0), (1, 0))]);

    // La disposition enregistrée revient avec les réglages.
    let layout = bench.view.borrow().moved((0, 0), (1, 0));
    bench.apply(Event::Settings {
        online: false,
        voice: true,
        display: Display {
            layout,
            ..Display::default()
        },
    });
    let after = titles(bench);
    assert_eq!(after[1][0], before[0][0]);
    assert_eq!(after[0], before[0][1..]);
    bench.view.borrow_mut().edit(&bench.ui, false);
    assert!(!state.get_editing());
}

/// Relit et efface de vraies conversations gardées.
fn historique(bench: &Bench) {
    let folder = tempfile::tempdir().unwrap();
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let control = Control::new(folder.path(), events).unwrap();
    past::connect(&bench.ui, &control, &bench.view);
    let (state, logic) = (bench.ui.global::<State>(), bench.ui.global::<Logic>());
    logic.invoke_open_history();
    bench.draw("historique-vide", 800, 480);

    // Ce que la page d'administration suit de chaque demande.
    let followed = control.journal().conversations();
    let ask = |text: &str| {
        let trace = followed.begin(Origin::Text, "");
        trace.request(text);
        let id = trace.id();
        trace.finish(None);
        id
    };
    let request = |text: &str| Item::Request {
        text: text.to_owned(),
        trace: Some(ask(text)),
    };
    // Gardée par une version précédente, sans le numéro.
    ask("Et demain ?");
    let old = Item::Request {
        text: "Et demain ?".to_owned(),
        trace: None,
    };
    let reply = |text: &str| Item::Reply {
        text: text.to_owned(),
    };
    let cards = Item::Cards {
        source: "Météo".to_owned(),
        widgets: widget::parse(TILES).unwrap(),
    };
    for items in [
        vec![request("Éteins la lumière du salon"), reply("C’est fait.")],
        vec![request(
            "Mets un minuteur de dix minutes pour les pâtes et préviens-moi une minute avant la fin",
        )],
        vec![
            request("Quel temps fait-il à Québec ?"),
            cards,
            reply("Il fait moins trois degrés."),
            old,
            reply("Un peu de neige."),
        ],
    ] {
        control.history().save("", items).unwrap();
    }
    logic.invoke_open_history();
    assert_eq!(state.get_page(), Page::History);
    assert_eq!(state.get_past_talks().row_count(), 3);
    bench.draw("historique", 1280, 720);
    let list = bench.draw("historique", 800, 480);

    state.set_past_search("quebec".into());
    bench.draw("historique-recherche", 800, 480);
    let found = state.get_past_talks();
    assert_eq!(found.row_count(), 1);
    logic.invoke_read_talk(found.row_data(0).unwrap().id);
    let kinds: Vec<EntryKind> = state.get_past().iter().map(|entry| entry.kind).collect();
    assert_eq!(kinds.len(), 5);
    bench.draw("historique-relire", 1280, 720);
    assert_ne!(bench.draw("historique-relire", 800, 480), list);
    assert_eq!(followed.search(&Search::default()).len(), 4);
    logic.invoke_forget_talk(found.row_data(0).unwrap().id);
    // La page d'administration l'oublie aussi, et garde les autres.
    let left = followed.search(&Search::default());
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|talk| !talk.request.contains("Québec")));
    assert_eq!(state.get_past_talks().row_count(), 0);
    state.set_past_search("".into());
    bench.draw("historique", 1920, 1080);
    assert_eq!(state.get_past_talks().row_count(), 2);

    // Ne plus garder l'historique efface celui qui l'est.
    logic.invoke_keep_history(false);
    logic.invoke_open_history();
    assert_eq!(state.get_past_talks().row_count(), 0);
    bench.apply(settings("ocean"));
}

/// Pendant « ne pas déranger », rien ne s'affiche et l'écran s'éteint ; un toucher le
/// réveille sans atteindre ce qu'il y a dessous.
#[expect(
    clippy::too_many_lines,
    reason = "un seul parcours, du silence au réveil"
)]
fn repos(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let view = &bench.view;
    bench.ui.global::<Logic>().on_wake({
        let (ui, view) = (bench.ui.as_weak(), Rc::clone(view));
        move || view.borrow_mut().wake(&ui.unwrap())
    });
    bench.ui.global::<Logic>().on_stir({
        let (ui, view) = (bench.ui.as_weak(), Rc::clone(view));
        move |x, y| view.borrow_mut().stir(&ui.unwrap(), x, y)
    });
    let pressed = Rc::new(Cell::new(0));
    bench.ui.global::<Logic>().on_action({
        let pressed = Rc::clone(&pressed);
        move |_source, _id| pressed.set(pressed.get() + 1)
    });
    let rest = |alarms| Rest {
        mode: RestMode::Always,
        alarms,
        screen: true,
        ..Rest::default()
    };
    let pass = |seconds| {
        bench
            .clock
            .set(bench.clock.get() + Duration::from_secs(seconds));
        view.borrow_mut().tick(&bench.ui);
    };
    let timer = Reminder {
        owner: String::new(),
        picture: None,
        buttons: Vec::new(),
        id: 7,
        kind: Kind::Timer,
        title: "Pâtes".to_owned(),
        body: String::new(),
        task: 0,
        source: String::new(),
        key: String::new(),
        quiet: false,
        failed: false,
        due: reminder::wall(),
        length: 600_000,
        repeat: Repeat::None,
        state: Progress::Done,
        late: false,
        ringing: true,
    };
    let ring = |item: &Reminder| {
        bench.apply(Event::Reminders(vec![item.clone()]));
        bench.apply(Event::Rang(item.clone()));
        view.borrow_mut().tick(&bench.ui);
    };

    bench.apply(Event::Reminders(vec![]));
    view.borrow_mut().touch(&bench.ui);
    view.borrow_mut().set_rest(rest(true));
    pass(290);
    assert!(state.get_resting() && !state.get_asleep());
    pass(11);
    assert!(state.get_asleep());
    let dark = bench.draw("endormi", 1280, 720);
    assert!(dark.iter().all(|channel| *channel == 0));
    // Là où se trouve le bouton de la porte : un double clic ne fait que réveiller.
    bench.tap(420.0, 398.0);
    assert!(!state.get_asleep() && state.get_waking());
    bench.tap(420.0, 398.0);
    assert_eq!(pressed.get(), 0);
    bench.draw("reveille", 1280, 720);
    assert!(!state.get_waking());
    bench.tap(420.0, 398.0);
    assert_eq!(pressed.get(), 1);
    pass(301);
    reveils(bench, &pressed);
    view.borrow_mut().touch(&bench.ui);
    pass(290);
    assert!(!state.get_asleep());
    pass(12);
    assert!(state.get_asleep());

    // Une notification attend dans le volet, un minuteur choisi réveille.
    let mut notice = timer.clone();
    notice.kind = Kind::Module;
    ring(&notice);
    assert!(state.get_asleep() && !state.get_banner_shown());
    assert_eq!(state.get_notice_count(), 1);
    ring(&timer);
    assert!(!state.get_asleep() && state.get_banner_shown());
    // Sauf si la personne veut un silence complet.
    bench.apply(Event::Reminders(vec![]));
    view.borrow_mut().set_rest(rest(false));
    pass(301);
    ring(&timer);
    assert!(state.get_asleep() && !state.get_banner_shown());
    // Parler réveille aussi, et la fin de la période.
    bench.apply(Event::Phase(Phase::Listening));
    assert!(!state.get_asleep());
    bench.apply(Event::Phase(Phase::Idle));
    view.borrow_mut().leave_talk(&bench.ui);
    pass(301);
    assert!(state.get_asleep());
    // Le minuteur fini, plus rien ne retient l'écran allumé.
    bench.apply(Event::Reminders(vec![]));
    // Assombri : l'image reste, presque noire, et le premier toucher ne commande rien non plus.
    view.borrow_mut().touch(&bench.ui);
    view.borrow_mut().wake(&bench.ui);
    bench.draw("avant-sombre", 1280, 720);
    view.borrow_mut().set_rest(Rest {
        dim: true,
        ..rest(true)
    });
    pass(301);
    assert!(state.get_asleep() && state.get_dimmed());
    let dim = bench.draw("assombri", 1280, 720);
    let brightest = dim.iter().max().copied();
    assert!((1..=20).contains(&brightest.unwrap()), "{brightest:?}");
    let before = pressed.get();
    bench.tap(420.0, 398.0);
    assert!(!state.get_asleep());
    assert_eq!(pressed.get(), before);
    pass(302);
    assert!(state.get_asleep());
    view.borrow_mut().set_rest(Rest {
        mode: RestMode::Off,
        ..Rest::default()
    });
    pass(1);
    assert!(!state.get_asleep() && !state.get_resting());
    bench.apply(Event::Reminders(vec![]));
}

/// Chaque geste réveille l'écran éteint, sans rien commander.
fn reveils(bench: &Bench, pressed: &Cell<i32>) {
    let state = bench.ui.global::<State>();
    let position = slint::LogicalPosition::new(420.0, 398.0);
    let button = PointerEventButton::Left;
    let send = |event| bench.window.dispatch_event(event);
    let shift = |x: f32| {
        let position = slint::LogicalPosition::new(420.0 + x, 398.0);
        send(WindowEvent::PointerMoved { position });
    };
    let sleep = || {
        bench
            .clock
            .set(bench.clock.get() + Duration::from_secs(301));
        bench.view.borrow_mut().tick(&bench.ui);
        bench.draw("endormi", 1280, 720);
        assert!(state.get_asleep());
    };

    // Une vibration ne réveille pas, un vrai mouvement oui.
    for step in 0..20_u8 {
        shift(f32::from(step % 2) * 3.0);
    }
    assert!(state.get_asleep());
    shift(40.0);
    assert!(!state.get_asleep());

    sleep();
    send(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert!(!state.get_asleep());

    sleep();
    let text = slint::SharedString::from("a");
    send(WindowEvent::KeyPressed { text: text.clone() });
    send(WindowEvent::KeyReleased { text });
    assert!(!state.get_asleep());

    // Un doigt posé trop longtemps n'atteint pas la page en se levant.
    sleep();
    send(WindowEvent::PointerPressed { position, button });
    assert!(!state.get_asleep());
    bench.draw("reveille", 1280, 720);
    assert!(state.get_waking());
    send(WindowEvent::PointerReleased { position, button });
    send(WindowEvent::PointerExited);
    bench.draw("reveille", 1280, 720);
    assert!(!state.get_waking());
    assert_eq!(pressed.get(), 1);
}

/// Règle le volume du doigt, pendant que le module renvoie sa tuile.
fn glisse_un_curseur(bench: &Bench, meanwhile: Event) {
    let sent = Rc::new(RefCell::new(Vec::new()));
    bench.ui.global::<Logic>().on_slide({
        let (sent, view) = (Rc::clone(&sent), Rc::clone(&bench.view));
        move |source, id, value| {
            let action = view.borrow_mut().slide(&source, &id, value);
            sent.borrow_mut().push(action);
        }
    });
    bench.ui.global::<Grip>().on_released({
        let (ui, view) = (bench.ui.as_weak(), Rc::clone(&bench.view));
        move || view.borrow_mut().release(&ui.unwrap())
    });
    bench.draw("reglables", 1280, 720);
    let at = |x| slint::LogicalPosition::new(x, 344.0);
    let button = PointerEventButton::Left;
    let touch = |event| bench.window.dispatch_event(event);
    touch(WindowEvent::PointerMoved {
        position: at(500.0),
    });
    touch(WindowEvent::PointerPressed {
        position: at(500.0),
        button,
    });
    assert!(bench.ui.global::<Grip>().get_held());
    let shown = titles(bench);
    // Redessiner maintenant arracherait le curseur au doigt.
    bench.apply(meanwhile);
    touch(WindowEvent::PointerMoved {
        position: at(623.0),
    });
    assert!(sent.borrow().is_empty());
    touch(WindowEvent::PointerReleased {
        position: at(623.0),
        button,
    });
    touch(WindowEvent::PointerExited);
    assert_eq!(*sent.borrow(), ["volume=50"]);
    assert!(!bench.ui.global::<Grip>().get_held());
    assert_eq!(titles(bench), shown);
    bench.draw("reglables-glisse", 1280, 720);
}

/// En plein écran, la taille précède la fenêtre et ne change jamais.
fn plein_ecran(bench: &Bench) {
    bench.draw("plein-ecran", 1920, 1080);
    // Une autre interface sur le même écran, déjà à sa taille.
    bench
        .window
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    bench.window.dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(1920.0, 1080.0),
    });
    zoom::connect(&bench.ui);
    bench
        .clock
        .set(bench.clock.get() + Duration::from_millis(20));
    slint::platform::update_timers_and_animations();
    let scale = bench.ui.window().scale_factor();
    assert!((scale - 1.5).abs() < 0.01, "{scale}");
}

/// La taille choisie change l'échelle et le nombre de colonnes, et l'automatique revient.
fn tailles(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let choose = |scale| {
        bench.apply(Event::Settings {
            online: false,
            voice: true,
            display: Display {
                scale,
                ..Display::default()
            },
        });
    };
    bench.apply(Event::Tile {
        module: "Maison".to_owned(),
        source: "Maison".to_owned(),
        widgets: widget::parse(TILES).unwrap(),
    });
    state.set_page(Page::Home);
    for (width, height, percent, columns) in [
        (1920, 1080, 100, 4),
        (1920, 1080, 125, 3),
        (1920, 1080, 150, 2),
        (3840, 2160, 100, 9),
        (3840, 2160, 125, 7),
        (3840, 2160, 150, 5),
        (3840, 2160, 200, 4),
        (1920, 1080, 0, 2),
        (3840, 2160, 0, 4),
        // Plus grand que ce qui tient : l'écran garde 800 × 480 pixels logiques.
        (1280, 720, 200, 1),
    ] {
        choose(percent);
        // Dessiner en 4K est long : une seule image suffit à voir un texte coupé.
        if width < 3840 || percent == 100 {
            bench.draw(&format!("taille-{percent}"), width, height);
        } else {
            bench.settle(width, height);
        }
        let found = state.get_columns().row_count();
        assert_eq!(found, columns, "{width} × {height} à {percent} %");
    }
    assert!((bench.ui.window().scale_factor() - 1.5).abs() < 0.01);
    // Les réglages, là où il y a le plus de place à remplir.
    state.set_page(Page::Settings);
    state.set_section(Section::Screen);
    choose(100);
    bench.draw("taille-reglage", 1920, 1080);
    state.set_page(Page::Home);
    bench.apply(settings("ocean"));
    bench.draw("repos", 1280, 720);
}

/// Lampe dont un bouton amène chaque réglage : intensité, couleur, blanc.
fn couleurs(bench: &Bench) {
    let tile = |hue: u32| Event::Tile {
        module: "Maison".to_owned(),
        source: "Maison".to_owned(),
        widgets: widget::parse(&COLORS.replace("\"value\":0,", &format!("\"value\":{hue},")))
            .unwrap(),
    };
    bench.apply(tile(0));
    let sent = Rc::new(RefCell::new(Vec::new()));
    bench.ui.global::<Logic>().on_slide({
        let (sent, view) = (Rc::clone(&sent), Rc::clone(&bench.view));
        move |source, id, value| {
            let action = view.borrow_mut().slide(&source, &id, value);
            sent.borrow_mut().push(action);
        }
    });
    // La carte seule : le visage, à gauche, bouge d'une image à l'autre.
    let card = |name: &str| -> Vec<u8> {
        let picture = bench.draw(name, 1280, 720);
        let lines = picture.chunks(1280 * 3).take(260);
        lines.flat_map(|line| line[372 * 3..].to_vec()).collect()
    };
    let first = card("couleurs");
    // Le bouton de la palette amène l'arc-en-ciel ; son milieu est la teinte 180.
    bench.tap(591.0, 152.0);
    assert!(card("couleurs-teinte") != first);
    bench.tap(623.0, 102.0);
    assert_eq!(*sent.borrow(), ["hue=180"]);
    let chosen = card("couleurs-choisie");
    // La tuile que renvoie le module ne ramène pas à l'intensité.
    bench.apply(tile(180));
    assert!(card("couleurs-renvoyee") == chosen);
    bench.tap(725.0, 152.0);
    bench.apply(settings("clair"));
    bench.draw("couleurs-blanc", 1280, 720);
    bench.draw("couleurs-blanc", 800, 480);
    bench.apply(settings("ocean"));
    card("couleurs");
    bench.tap(457.0, 152.0);
    bench.apply(tile(0));
    assert!(card("couleurs") == first);
    assert_eq!(sent.borrow().len(), 1);
}

/// Boutons à icône et curseurs d'une tuile.
fn reglables(bench: &Bench) {
    couleurs(bench);
    let tile = |volume: u32| {
        let json = CONTROLS.replace("\"value\":35", &format!("\"value\":{volume}"));
        Event::Tile {
            module: "Maison".to_owned(),
            source: "Maison".to_owned(),
            widgets: widget::parse(&json).unwrap(),
        }
    };
    bench.apply(tile(35));
    bench.apply(settings("clair"));
    bench.draw("reglables-clair", 1280, 720);
    bench.apply(settings("ocean"));
    bench.draw("reglables", 1280, 720);
    bench.draw("reglables", 800, 480);
    glisse_un_curseur(bench, tile(80));
    repos(bench);
    // Une colonne sur le petit écran, deux en 1080p, quatre en 4K.
    for (width, height, scale, columns) in [
        (1920, 1080, 1.5, 2),
        (2560, 1440, 1.5, 3),
        (3840, 2160, 2.0, 4),
        (800, 480, 1.0, 1),
    ] {
        bench.draw("reglables", width, height);
        let found = bench.ui.window().scale_factor();
        assert!((found - scale).abs() < 0.01, "{width} : {found}");
        assert_eq!(titles(bench).len(), columns, "{width}");
    }
}

/// Une minute sans rien faire ramène à la page de repos, même clavier ouvert.
fn calme(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let pass = |seconds| {
        bench
            .clock
            .set(bench.clock.get() + Duration::from_secs(seconds));
        bench.view.borrow_mut().tick(&bench.ui);
    };
    for page in [Page::Talk, Page::History] {
        bench.view.borrow_mut().touch(&bench.ui);
        if page == Page::Talk {
            bench.apply(Event::Request {
                text: "Bonjour".to_owned(),
                trace: 1,
            });
            bench.apply(Event::Reply("Bonjour !".to_owned()));
            bench.apply(Event::Phase(Phase::Idle));
            state.set_typing(true);
        }
        state.set_page(page);
        bench.ui.global::<Typing>().set_open(true);
        // La minute compte à partir de l'ouverture, vue à la seconde suivante.
        pass(0);
        pass(58);
        assert_eq!(state.get_page(), page);
        pass(3);
        assert_eq!(state.get_page(), Page::Home);
        assert!(!bench.ui.global::<Typing>().get_open());
    }
}

fn survol(bench: &Bench) {
    let state = bench.ui.global::<State>();
    // La zone claire d'un réglage survolé.
    state.set_section(Section::Notices);
    bench.draw("survol", 800, 480);
    let position = slint::LogicalPosition::new(500.0, 250.0);
    bench
        .window
        .dispatch_event(WindowEvent::PointerMoved { position });
    bench.draw("survol", 800, 480);
    bench.window.dispatch_event(WindowEvent::PointerExited);
}

fn modules_a_mettre_a_jour(state: &State<'_>) {
    let pick = |name: &str, about: &str, status: &str, tone| ModulePick {
        id: name.into(),
        name: name.into(),
        about: about.into(),
        status: status.into(),
        tone,
        glyph: albertos::view::glyph("puzzle"),
    };
    state.set_modules(ModelRc::from([
        pick(
            "Home Assistant",
            "Version 0.3.0",
            "À autoriser",
            FormTone::Warning,
        ),
        pick(
            "Météo",
            "Version 0.2.0 disponible",
            "En panne",
            FormTone::Danger,
        ),
    ]));
}

fn son_et_canaux(state: &State<'_>) {
    let texts = |list: &[&str]| {
        let list: Vec<slint::SharedString> = list.iter().map(|text| (*text).into()).collect();
        ModelRc::from(list.as_slice())
    };
    state.set_sound_outputs(texts(&["Choix du système", "HDA Intel PCH, HDMI 0"]));
    state.set_sound_inputs(texts(&["Choix du système", "USB Audio, micro de table"]));
    state.set_sound_input(1);
    let channel = |id: &str, name: &str, about: &str, mode, prompt: &str| Channel {
        module: "demo".into(),
        id: id.into(),
        name: name.into(),
        about: about.into(),
        mode,
        prompt: prompt.into(),
    };
    let asked = "Dis-moi en une phrase si je dois répondre.";
    state.set_channels(ModelRc::from([
        channel(
            "courriel",
            "Maison : Courriels",
            "À chaque nouveau message.",
            2,
            asked,
        ),
        channel("agenda", "Maison : Rendez-vous", "Un peu avant.", 0, ""),
    ]));
}

fn calme_la_nuit(state: &State<'_>) {
    state.set_rest_mode(RestChoice::Schedule);
    state.set_rest_start(22 * 60 + 30);
    state.set_rest_end(7 * 60);
    state.set_rest_alarms(true);
}

fn parametres(bench: &Bench) {
    let state = bench.ui.global::<State>();
    let facts = |title: &str, facts: &[(&str, &str)]| FactGroup {
        title: title.into(),
        facts: ModelRc::from(
            facts
                .iter()
                .map(|(label, value)| Fact {
                    label: (*label).into(),
                    value: (*value).into(),
                })
                .collect::<Vec<_>>()
                .as_slice(),
        ),
    };
    state.set_network(ModelRc::from([
        facts(
            "Câble (enp0s5)",
            &[
                ("État", "Connecté"),
                ("Adresse IPv4", "192.168.1.42"),
                ("Adresse IPv6", "2001:db8:85a3:8d3:1319:8a2e:370:7348"),
            ],
        ),
        facts(
            "Réseau local",
            &[
                ("Nom sur le réseau", "albertos.local"),
                ("Passerelle", "192.168.1.1"),
            ],
        ),
    ]));
    state.set_about(ModelRc::from([facts(
        "Logiciel",
        &[("Version", "0.2.0"), ("Emplacement", "A")],
    )]));
    calme_la_nuit(&state);
    state.set_admin_address("http://192.168.1.42:8080".into());
    state.set_admin_code("K7QF2MXA".into());
    state.set_update(UpdateInfo {
        step: UpdateStep::Downloading,
        current: "0.2.0".into(),
        next: "0.3.0".into(),
        progress: 0.4,
        configured: true,
        ..UpdateInfo::default()
    });
    modules_a_mettre_a_jour(&state);
    state.set_page(Page::Settings);
    son_et_canaux(&state);
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for (name, section) in [
        ("widgets", Section::Widgets),
        ("conversation", Section::Talk),
        ("notifications", Section::Notices),
        ("son", Section::Sound),
        ("themes", Section::Themes),
        ("affichage", Section::Screen),
        ("reseau", Section::Network),
        ("heure", Section::Time),
        ("modules", Section::Modules),
        ("maj", Section::Update),
        ("apropos", Section::About),
    ] {
        state.set_section(section);
        bench.draw(&format!("param-{name}"), 1280, 720);
        let picture = bench.draw(&format!("param-{name}"), 800, 480);
        assert!(
            !seen.contains(&picture),
            "{name} ressemble à une autre page"
        );
        seen.push(picture);
    }
    survol(bench);
    state.set_page(Page::Home);
    let mut themes: Vec<Vec<u8>> = Vec::new();
    for theme in [
        "foret",
        "amethyste",
        "braise",
        "framboise",
        "clair",
        "clairiere",
        "lilas",
        "abricot",
        "petale",
    ] {
        bench.apply(settings(theme));
        let picture = bench.draw(&format!("theme-{theme}"), 1280, 720);
        assert!(
            !themes.contains(&picture),
            "{theme} ressemble à un autre thème"
        );
        themes.push(picture);
    }
}

/// Bouton qui mène à l'étape suivante, en 800 × 480.
const SUITE: (f32, f32) = (720.0, 446.0);

/// Premier démarrage au doigt, sur le plus petit écran.
fn accueil(bench: &Bench) {
    let state = bench.ui.global::<State>();
    state.set_keyboard(true);
    state.set_page(Page::Welcome);
    state.set_welcome_step(WelcomeStep::Language);
    for (width, height) in [(1920, 1080), (1280, 720), (800, 480)] {
        bench.draw("accueil-langue", width, height);
    }
    bench.tap(SUITE.0, SUITE.1);
    assert_eq!(state.get_welcome_step(), WelcomeStep::Network);
    bench.draw("accueil-reseau", 800, 480);
    state.set_connected(true);
    state.set_wired(true);
    state.set_welcome_done(true);
    bench.draw("accueil-cable", 800, 480);
    bench.draw("accueil-cable", 1280, 720);
    state.set_connected(false);
    state.set_wired(false);
    state.set_welcome_done(false);

    let network = |name: &str, signal, secured, connected| WifiNetwork {
        name: name.into(),
        path: name.into(),
        signal,
        secured,
        connected,
        ..WifiNetwork::default()
    };
    state.set_wifi_step(WifiStep::Idle);
    state.set_wifi(ModelRc::from([
        network("Maison", 4, true, false),
        network("Voisin du dessus avec un nom interminable", 2, true, false),
        network("Café", 1, false, false),
    ]));
    bench.draw("accueil-wifi", 1280, 720);
    bench.draw("accueil-wifi", 800, 480);
    state.set_welcome_step(WelcomeStep::Voice);
    state.set_sound_step(SoundStep::Idle);
    bench.draw("accueil-son", 1280, 720);
    state.set_sound_step(SoundStep::Listening);
    state.set_sound_level(0.6);
    bench.draw("accueil-son-essai", 800, 480);
    bench.draw("accueil-son-essai", 1280, 720);
    state.set_admin_address("https://192.168.1.42:8080".into());
    state.set_admin_ready(false);
    state.set_welcome_step(WelcomeStep::Finish);
    bench.draw("accueil-fin-sans-profil", 1280, 720);
    state.set_admin_ready(true);
    bench.draw("accueil-fin", 1280, 720);
    bench.draw("accueil-fin", 800, 480);
    state.set_page(Page::Settings);
    state.set_section(Section::Sound);
    state.set_sound_step(SoundStep::Idle);
    bench.draw("volume", 800, 480);
    regle_le_volume(bench);
    tape_un_nom(bench);
    claviers(bench);
}

/// Le clavier de l'écran : ce qui est tapé n'entre dans le champ qu'à la validation.
fn tape_un_nom(bench: &Bench) {
    let state = bench.ui.global::<State>();
    bench.ui.global::<Keys>().on_pressed({
        let ui = bench.ui.as_weak();
        move |text| {
            let ui = ui.unwrap();
            let window = ui.window();
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
        }
    });
    let named = Rc::new(RefCell::new(String::new()));
    bench.ui.global::<Logic>().on_name_device({
        let named = Rc::clone(&named);
        move |name| *named.borrow_mut() = name.into()
    });
    let os = state.get_os();
    state.set_os(true);
    state.set_device_name("".into());
    state.set_section(Section::Network);
    bench.draw("nom", 800, 480);
    bench.tap(NAME.0, NAME.1);
    bench.draw("clavier-vide", 800, 480);
    for key in "albert".chars() {
        let (x, y) = place(key);
        bench.tap(x, y);
    }
    bench.draw("clavier-saisie", 800, 480);
    bench.tap(750.0, 452.0);
    bench.draw("nom-saisi", 800, 480);
    bench.tap(KEEP.0, KEEP.1);
    assert_eq!(named.borrow().as_str(), "albert");
    state.set_os(os);
}

/// Chaque nature de champ a son clavier, et n'enregistre que ce qui lui convient.
fn claviers(bench: &Bench) {
    let typing = bench.ui.global::<Typing>();
    let open = |name: &str, text: &str, kind| {
        typing.invoke_start_kind(99, name.into(), text.into(), kind, true, true);
    };
    let sizes = [(800, 480), (1280, 720), (1920, 1080)];
    open("Adresse", "http://192.168.1.20:8123", FieldKind::Address);
    for (width, height) in sizes {
        bench.draw("clavier-adresse", width, height);
    }
    // La suite s'écrit après ce qui est déjà là.
    bench.draw("clavier-adresse", 800, 480);
    bench.tap(296.0, 448.0);
    assert_eq!(typing.get_text(), "http://192.168.1.20:8123.");
    typing.invoke_start(99, "Mot de passe du Wi-Fi".into(), "secret".into(), true);
    bench.draw("clavier-secret", 800, 480);
    // Du bas vers le haut du pavé, 440 pixels au milieu de l'écran.
    let key = |column: f32, row: f32| {
        bench.tap(
            180.0 + 111.5 * column + 52.0,
            480.0 - 8.0 - 62.0 * row - 28.0,
        );
    };
    open("Décalage de la sonde", "", FieldKind::Number);
    bench.draw("clavier-nombre", 800, 480);
    for (column, row) in [(3.0, 2.0), (0.0, 1.0), (3.0, 1.0), (1.0, 2.0)] {
        key(column, row);
    }
    assert_eq!(typing.get_text(), "-1.5");
    for (width, height) in sizes {
        bench.draw("clavier-nombre-saisi", width, height);
    }
    bench.draw("clavier-nombre-saisi", 800, 480);
    key(2.5, 0.0);
    assert!(!typing.get_open());
    open("Départ", "", FieldKind::Time);
    bench.draw("clavier-heure-vide", 800, 480);
    key(0.0, 3.0);
    key(2.0, 1.0);
    // Une heure à moitié tapée ne se valide pas.
    key(2.5, 0.0);
    assert!(typing.get_open());
    key(1.0, 0.0);
    assert_eq!(typing.get_text(), "07:30");
    bench.draw("clavier-heure", 800, 480);
    key(2.5, 0.0);
    assert!(!typing.get_open());
    open("Date de début", "2027-01-14", FieldKind::Date);
    for (width, height) in sizes {
        bench.draw("clavier-date", width, height);
    }
    typing.invoke_cancel();
    bench.draw("clavier-ferme", 800, 480);
}

/// Un toucher sur le curseur choisit le volume et le fait entendre.
fn regle_le_volume(bench: &Bench) {
    let set = Rc::new(RefCell::new(Vec::new()));
    bench.ui.global::<Logic>().on_choose_volume({
        let set = Rc::clone(&set);
        move |level, value| set.borrow_mut().push((level, value))
    });
    let tried = Rc::new(Cell::new(0));
    bench.ui.global::<Logic>().on_test_speaker({
        let tried = Rc::clone(&tried);
        move |_| tried.set(tried.get() + 1)
    });
    bench.tap(VOLUME.0, VOLUME.1);
    assert_eq!(*set.borrow(), [(SoundLevel::General, 70)]);
    assert_eq!(tried.get(), 1, "le nouveau volume s'entend aussitôt");
}

/// 70 % du curseur du volume, dans Réglages > Son en 800 × 480.
const VOLUME: (f32, f32) = (630.0, 243.0);
/// Champ du nom de l'appareil et son bouton, dans Réglages > Réseau en 800 × 480.
const NAME: (f32, f32) = (300.0, 182.0);
const KEEP: (f32, f32) = (705.0, 182.0);

/// Centre d'une touche, à 800 × 480.
fn place(key: char) -> (f32, f32) {
    let rows = ["qwertyuiop", "asdfghjklé"];
    let (row, column) = rows
        .iter()
        .enumerate()
        .find_map(|(row, keys)| Some((row, keys.chars().position(|other| other == key)?)))
        .or_else(|| {
            "zxcvbnm"
                .chars()
                .position(|other| other == key)
                .map(|column| (2, column))
        })
        .unwrap();
    let count = f32::from(u16::try_from(column).unwrap());
    let (x, y) = if row == 2 {
        // La touche des majuscules, une fois et demie plus large, ouvre la rangée.
        (135.0 + 66.3 * count, 392.0)
    } else {
        (
            8.0 + 79.0 * count + 36.0,
            if row == 0 { 280.0 } else { 336.0 },
        )
    };
    (x, y)
}
