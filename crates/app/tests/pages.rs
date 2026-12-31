//! Pages de widgets : gestes, édition et enregistrement, sur une vraie configuration.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test pages` enregistre les images.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::local;
use albertos::past;
use albertos::view::View;
use albertos_admin::Backend;
use albertos_core::config::RestMode;
use albertos_core::{Event, Phase, widget};
use albertos_ui::{Grip, Logic, MainWindow, Page, Section, State};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, PhysicalSize, PlatformError, Rgb8Pixel,
    SharedPixelBuffer,
};
use tokio::sync::mpsc;

/// Un curseur en haut, puis de quoi remplir plus que l'écran.
const WIDGETS: &str = r#"[
  {"type":"controls","id":"lampe","title":"Lampe","groups":[{"sliders":[{"id":"dim","label":"Plafonnier","value":60,"unit":"%"}]}]},
  {"type":"text","id":"un","title":"Un","body":"Premier texte"},
  {"type":"text","id":"deux","title":"Deux","body":"Deuxième texte"},
  {"type":"text","id":"trois","title":"Trois","body":"Troisième texte"},
  {"type":"text","id":"quatre","title":"Quatre","body":"Quatrième texte"},
  {"type":"text","id":"cinq","title":"Cinq","body":"Cinquième texte"}
]"#;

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
    folder: PathBuf,
    /// Dernière valeur envoyée par le curseur.
    slid: Rc<Cell<f32>>,
}

impl Bench {
    /// Traite les événements reçus et laisse passer `millis`.
    fn pass(&self, millis: u64) {
        for _ in 0..millis.div_ceil(8) {
            while let Ok(event) = self.events.borrow_mut().try_recv() {
                self.view.borrow_mut().apply(&self.ui, event);
            }
            self.clock.set(self.clock.get() + Duration::from_millis(8));
            slint::platform::update_timers_and_animations();
        }
    }

    fn draw(&self, name: &str) {
        self.pass(400);
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(800, 480);
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(pixels.make_mut_slice(), 800);
        });
        if let Some(folder) = std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from) {
            let path = folder.join(format!("pages-{name}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), 800, 480, color).unwrap();
        }
    }

    /// Glisse un doigt en ligne droite, en `millis`, puis le tient `hold` avant de le lever.
    fn drag(&self, from: (f32, f32), to: (f32, f32), millis: u16, hold: u64) {
        let button = PointerEventButton::Left;
        let send = |event| self.window.dispatch_event(event);
        let position = LogicalPosition::new(from.0, from.1);
        send(WindowEvent::PointerMoved { position });
        send(WindowEvent::PointerPressed { position, button });
        let steps = millis / 16;
        for step in 1..=steps {
            self.pass(16);
            let part = f32::from(step) / f32::from(steps);
            let position = LogicalPosition::new(
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
            send(WindowEvent::PointerMoved { position });
        }
        self.pass(hold.max(8));
        let position = LogicalPosition::new(to.0, to.1);
        send(WindowEvent::PointerReleased { position, button });
        send(WindowEvent::PointerExited);
        self.pass(600);
    }

    fn board(&self) -> i32 {
        self.ui.global::<State>().get_board()
    }

    /// Titres de la page montrée.
    fn titles(&self) -> Vec<String> {
        let columns = self.ui.global::<State>().get_columns();
        let cards = columns
            .iter()
            .flat_map(|column| column.iter().collect::<Vec<_>>());
        cards.map(|card| card.title.into()).collect()
    }
}

fn bench(folder: &std::path::Path) -> Bench {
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
    past::connect(&ui, &control, &view);
    local::connect(&ui, &control);
    // Le curseur du volet, fermé, est au même endroit : il ne doit pas prendre le geste.
    ui.global::<Logic>()
        .on_choose_volume(|_, _| panic!("le volume de l'appareil ne change pas"));
    let slid = Rc::new(Cell::new(0.0));
    ui.global::<Logic>().on_slide({
        let slid = Rc::clone(&slid);
        move |_source, _id, value| slid.set(value)
    });
    ui.global::<Grip>().on_released({
        let (ui, view) = (ui.as_weak(), Rc::clone(&view));
        move || view.borrow_mut().release(&ui.unwrap())
    });
    ui.show().unwrap();
    window.set_size(PhysicalSize::new(800, 480));
    let bench = Bench {
        window,
        clock,
        ui,
        view,
        control,
        events: RefCell::new(received),
        folder: folder.to_owned(),
        slid,
    };
    bench.view.borrow_mut().apply(
        &bench.ui,
        Event::Tile {
            module: "maison".to_owned(),
            source: "Maison".to_owned(),
            widgets: widget::parse(WIDGETS).unwrap(),
        },
    );
    bench.pass(400);
    bench
}

/// Le curseur de la première carte, en 800 × 480.
const SLIDER: f32 = 100.0;

#[test]
fn pages_de_widgets() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let bench = bench(folder.path());
    let (state, logic) = (bench.ui.global::<State>(), bench.ui.global::<Logic>());
    bench.draw("une");
    assert_eq!(state.get_boards().row_count(), 1);
    // Seule, la page ne bouge pas.
    bench.drag((700.0, 300.0), (400.0, 300.0), 160, 0);
    assert_eq!(bench.board(), 0);

    logic.invoke_add_board();
    logic.invoke_name_board(1, "  Énergie ".into());
    logic.invoke_mark_board(1, "zap".into());
    bench.pass(50);
    let boards = state.get_boards();
    let second = boards.row_data(1).unwrap();
    assert_eq!((second.name.as_str(), second.has_icon), ("Énergie", true));
    bench.draw("deux");
    choix(&bench);
    gestes(&bench);
    edition(&bench);

    // Demandée à voix haute, une page attend la fin de la réponse, puis se montre.
    let apply = |event| bench.view.borrow_mut().apply(&bench.ui, event);
    apply(Event::Request {
        text: "Montre la page Énergie".to_owned(),
        trace: 1,
    });
    apply(Event::Phase(Phase::Thinking));
    apply(Event::ShowPage(1));
    apply(Event::Reply("La voilà.".to_owned()));
    assert_eq!(state.get_page(), Page::Talk);
    apply(Event::Phase(Phase::Idle));
    assert_eq!((state.get_page(), bench.board()), (Page::Home, 1));
    // Une minute de calme, et la première revient.
    bench.clock.set(bench.clock.get() + Duration::from_secs(61));
    bench.view.borrow_mut().tick(&bench.ui);
    assert_eq!(bench.board(), 0);

    // Ouverte après un long repos, une page a droit à sa minute, comme les autres.
    for page in [Page::Media, Page::History] {
        bench.clock.set(bench.clock.get() + Duration::from_mins(10));
        state.set_page(page);
        bench.view.borrow_mut().tick(&bench.ui);
        bench.clock.set(bench.clock.get() + Duration::from_secs(50));
        bench.view.borrow_mut().tick(&bench.ui);
        assert_eq!(state.get_page(), page, "refermée trop tôt");
    }
    bench.clock.set(bench.clock.get() + Duration::from_secs(11));
    bench.view.borrow_mut().tick(&bench.ui);
    assert_eq!(state.get_page(), Page::Home);

    defilement(&bench);

    // Un module qui arrive va sur la première page.
    let pages = bench.control.config().display.pages;
    assert_eq!(pages.len(), 2);
    logic.invoke_move_board(0, 1);
    bench.pass(50);
    assert_eq!(state.get_boards().row_data(0).unwrap().name, "Énergie");
    logic.invoke_move_board(0, 1);
    bench.pass(50);
    // Effacer une page rend ses widgets à la première.
    let all = 6;
    assert!(bench.titles().len() < all);
    logic.invoke_remove_board(1);
    bench.pass(50);
    assert_eq!(bench.titles().len(), all);
    logic.invoke_remove_board(0);
    bench.pass(50);
    assert_eq!(state.get_boards().row_count(), 1, "la dernière reste");
    for _ in 0..12 {
        logic.invoke_add_board();
    }
    bench.pass(50);
    assert_eq!(state.get_boards().row_count(), 8);
    state.set_page(Page::Settings);
    state.set_section(Section::Widgets);
    bench.draw("reglages");
    voix(&bench);
}

/// Les pages défilent seules au calme, sautent une page vide, et s'arrêtent au toucher.
fn defilement(bench: &Bench) {
    let (state, logic) = (bench.ui.global::<State>(), bench.ui.global::<Logic>());
    let after = |seconds: u64| {
        bench
            .clock
            .set(bench.clock.get() + Duration::from_secs(seconds));
        bench.view.borrow_mut().tick(&bench.ui);
        bench.board()
    };
    logic.invoke_add_board();
    logic.invoke_choose_rotation(2);
    bench.pass(50);
    assert_eq!(bench.control.config().display.rotation, 30);
    assert_eq!(
        (state.get_rotation(), state.get_boards().row_count()),
        (2, 3)
    );
    bench.view.borrow_mut().show_board(&bench.ui, 0);
    assert_eq!(after(59), 0, "une minute de calme d'abord");
    assert_eq!(after(2), 1);
    assert_eq!(after(29), 1);
    // La troisième page est vide : la première revient.
    assert_eq!(after(2), 0);
    assert_eq!(after(31), 1);
    // Une page choisie reste une minute.
    bench.view.borrow_mut().show_board(&bench.ui, 1);
    assert_eq!(after(40), 1);
    assert_eq!(after(21), 0);
    // Personne n'est là : le visage s'endort et le reste, même quand les pages défilent.
    let mut boards = std::collections::BTreeSet::new();
    let mut asleep = 0;
    for second in 0..720 {
        boards.insert(after(1));
        bench.view.borrow_mut().animate(&bench.ui);
        asleep += i32::from(second >= 420 && bench.view.borrow().is_face_asleep());
    }
    assert_eq!(boards.len(), 2, "les pages défilent toujours");
    // Il sursaute parfois dans son sommeil.
    assert!(asleep > 270, "endormi {asleep} s sur 300");
    bench.view.borrow_mut().show_board(&bench.ui, 0);
    // Dans les réglages, rien ne bouge derrière.
    state.set_page(Page::Settings);
    assert_eq!(after(90), 0);
    state.set_section(Section::Widgets);
    // La liste est sous les pages : l'image la montre après un défilement.
    bench.draw("defilement-haut");
    bench.window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(560.0, 310.0),
        delta_x: 0.0,
        delta_y: -330.0,
    });
    bench.draw("defilement");
    state.set_page(Page::Home);
    logic.invoke_choose_rotation(0);
    logic.invoke_remove_board(2);
    bench.pass(50);
    bench.view.borrow_mut().show_board(&bench.ui, 0);
}

/// Choisir la page d'un widget dans les réglages l'y emmène, et le montre s'il était masqué.
fn choix(bench: &Bench) {
    let (state, logic) = (bench.ui.global::<State>(), bench.ui.global::<Logic>());
    let before = bench.control.config();
    let seen = |key: &str| {
        let groups = state.get_widget_groups();
        let widgets = groups.row_data(0).unwrap().widgets;
        let widget = widgets.iter().find(|widget| widget.key == key).unwrap();
        (widget.shown, widget.board)
    };
    let places: Vec<String> = state.get_widget_places().iter().map(Into::into).collect();
    assert_eq!(places, ["Ne pas afficher", "Page 1", "Énergie"]);
    assert_eq!(seen("deux"), (true, 0));
    let hidden = |config: &mut albertos_core::config::Config| {
        let names = config
            .display
            .hidden
            .entry("maison".to_owned())
            .or_default();
        names.push("deux".to_owned());
    };
    bench.control.change(hidden).unwrap();
    bench.pass(50);
    assert!(!seen("deux").0);
    logic.invoke_place_widget("maison".into(), "deux".into(), 1);
    bench.pass(50);
    assert_eq!(seen("deux"), (true, 1));
    assert!(!bench.titles().contains(&"Deux".to_owned()));
    state.set_page(Page::Settings);
    state.set_section(Section::Widgets);
    bench.draw("choix");
    clavier(bench);
    state.set_page(Page::Home);
    bench
        .control
        .change(|config| config.display = before.display)
        .unwrap();
    bench.pass(50);
}

/// Un vrai clavier atteint aussi les contrôles faits à la main : ici, les thèmes.
fn clavier(bench: &Bench) {
    bench.ui.global::<State>().set_section(Section::Themes);
    let picked = Rc::new(RefCell::new(String::new()));
    bench.ui.global::<Logic>().on_choose_theme({
        let picked = Rc::clone(&picked);
        move |theme| *picked.borrow_mut() = theme.into()
    });
    bench.draw("themes");
    let press = |key: Key| {
        let text = slint::SharedString::from(key);
        let window = &bench.window;
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        bench.pass(50);
    };
    // À reculons depuis le haut : la fin de la page vient d'abord.
    for _ in 0..4 {
        press(Key::Backtab);
        press(Key::Return);
    }
    bench.draw("clavier");
    assert!(
        !picked.borrow().is_empty(),
        "aucun thème atteint au clavier"
    );
}

/// Les modèles de l'appareil, le message d'une installation, et le mot à dire.
fn voix(bench: &Bench) {
    let state = bench.ui.global::<State>();
    state.set_section(Section::Voice);
    local::show(&bench.ui, &bench.control);
    assert_eq!(state.get_local_voices().row_count(), 5);
    assert!(!state.get_word_local());
    let words = state.get_local_words();
    let mut word = words.row_data(0).unwrap();
    assert!(!word.installed && word.about.contains("CC BY-NC-SA"));
    word.chosen = true;
    word.progress = 0.45;
    word.status = "Téléchargement : 45 % de 4 Mo. Tu peux quitter cette page.".into();
    words.set_row_data(0, word);
    bench.draw("voix");
    // Un mot ajouté à la main garde son texte, et le visage dit quoi dire.
    state.set_wake_word("OK Albert".into());
    state.set_voice(true);
    state.set_wake_possible(true);
    state.set_page(Page::Home);
    bench.draw("mot");
    // L'oreille coupe l'écoute, l'enregistre, et la reprend.
    bench.drag((240.0, 260.0), (240.0, 260.0), 16, 0);
    assert!(bench.control.config().wake.paused);
    state.set_wake_possible(true);
    state.set_wake_paused(true);
    bench.draw("mot-coupe");
    bench.drag((240.0, 260.0), (240.0, 260.0), 16, 0);
    assert!(!bench.control.config().wake.paused);
    // « Ne pas déranger » la coupe aussi, sans changer ce réglage ; la toucher la rend jusqu'à
    // la fin de la période.
    let rest = |mode| {
        let set = bench.control.change(|config| {
            config.notify.rest.mode = mode;
            config.notify.rest.deaf = true;
        });
        set.unwrap();
        bench.control.follow_rest()
    };
    assert!(rest(RestMode::Always) && bench.control.is_resting_deaf());
    assert!(!bench.control.follow_rest());
    albertos::local::show(&bench.ui, &bench.control);
    assert!(state.get_wake_paused() && !bench.control.config().wake.paused);
    bench.control.pause_wake(false).unwrap();
    assert!(!bench.control.is_resting_deaf());
    assert!(rest(RestMode::Off) && !bench.control.is_resting_deaf());
    assert!(rest(RestMode::Always) && bench.control.is_resting_deaf());
    assert!(rest(RestMode::Off));
}

/// Le même doigt défile, règle un curseur ou change de page.
fn gestes(bench: &Bench) {
    let first = bench.titles();
    // Vif ou lent, un geste de côté change de page ; trop court, non.
    bench.drag((700.0, 300.0), (450.0, 310.0), 96, 0);
    assert_eq!(bench.board(), 1);
    assert_eq!(bench.titles(), [] as [String; 0]);
    bench.draw("vide");
    // Au bout, il n'y a plus rien.
    bench.drag((700.0, 300.0), (450.0, 300.0), 160, 0);
    assert_eq!(bench.board(), 1);
    bench.drag((400.0, 300.0), (700.0, 290.0), 480, 0);
    assert_eq!((bench.board(), bench.titles()), (0, first));
    bench.drag((700.0, 300.0), (670.0, 300.0), 160, 0);
    assert_eq!(bench.board(), 0);

    // Un défilement, même un peu de travers, ne change pas de page.
    bench.drag((600.0, 400.0), (520.0, 120.0), 240, 0);
    assert_eq!(bench.board(), 0);
    bench.drag((520.0, 120.0), (600.0, 440.0), 240, 0);
    assert_eq!(bench.board(), 0);
    bench.pass(1_500);

    // Un curseur garde le doigt, même vif, et la page ne bouge pas.
    for millis in [640, 64] {
        bench.drag((420.0, SLIDER), (740.0, SLIDER), millis, 200);
        let high = bench.slid.get();
        assert!(high > 85.0, "{millis} ms : {high}");
        assert_eq!(bench.board(), 0);
        bench.drag((740.0, SLIDER), (420.0, SLIDER), millis, 200);
        let low = bench.slid.get();
        assert!(low < 45.0, "{millis} ms : {low}");
        assert_eq!(bench.board(), 0);
        assert!(!bench.ui.global::<Grip>().get_held());
    }

    // Un toucher sur un point montre sa page.
    bench.drag((556.0, 472.0), (556.0, 472.0), 16, 0);
    assert_eq!(bench.board(), 1);
    bench.drag((524.0, 472.0), (524.0, 472.0), 16, 0);
    assert_eq!(bench.board(), 0);
}

/// Tenu au bord, un widget passe sur la page voisine.
fn edition(bench: &Bench) {
    bench.view.borrow_mut().edit(&bench.ui, true);
    bench.draw("edition");
    // Le doigt ne fait que passer près du bord : rien ne part.
    bench.drag((500.0, 130.0), (780.0, 130.0), 320, 100);
    assert_eq!(bench.board(), 0);
    let before = bench.titles();
    bench.drag((500.0, 130.0), (780.0, 130.0), 320, 900);
    assert_eq!(bench.board(), 1);
    assert_eq!(bench.titles(), before[..1]);
    bench.draw("emmene");
    let saved = Control::new(&bench.folder, mpsc::unbounded_channel().0).unwrap();
    let pages = saved.config().display.pages;
    assert_eq!(pages[1].layout[0].len(), 1, "enregistré");
    bench.view.borrow_mut().edit(&bench.ui, false);
}
