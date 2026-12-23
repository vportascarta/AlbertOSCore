//! Dessine l'interface sans fenêtre, à partir du plus petit écran visé.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test rendu` enregistre les images.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use albertos::view::View;
use albertos_core::config::Display;
use albertos_core::{Event, Phase, widget};
use albertos_ui::{
    EntryKind, Fact, FactGroup, Keys, Logic, MainWindow, Page, Section, State, UpdateInfo,
    UpdateStep, WelcomeStep, WifiNetwork, WifiStep,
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
        let view = Rc::new(RefCell::new(View::new(&ui)));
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
        source: "Maison".to_owned(),
        widgets: widget::parse(TILES).unwrap(),
    });
    for (width, height) in SIZES {
        bench.draw("repos", width, height);
    }
    assert_ne!(bench.draw("repos", 1280, 720), empty);

    // Écoute : la conversation remplace les widgets, avec une bulle en attente.
    bench.apply(Event::Phase(Phase::Listening));
    bench.apply(Event::Level(0.7));
    assert_eq!(state.get_page(), Page::Talk);
    assert_eq!(bench.kinds(), [EntryKind::Request]);
    let listening = bench.draw("ecoute", 800, 480);

    bench.apply(Event::Phase(Phase::Thinking));
    bench.apply(Event::Request("Quel temps fait-il à Québec ?".to_owned()));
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

    parametres(&bench);
    accueil(&bench);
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
    state.set_page(Page::Settings);
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for (name, section) in [
        ("widgets", Section::Widgets),
        ("themes", Section::Themes),
        ("reseau", Section::Network),
        ("heure", Section::Time),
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
    state.set_page(Page::Home);
    let mut themes: Vec<Vec<u8>> = Vec::new();
    for theme in ["foret", "amethyste", "braise", "framboise", "clair"] {
        bench.apply(settings(theme));
        let picture = bench.draw(&format!("theme-{theme}"), 1280, 720);
        assert!(
            !themes.contains(&picture),
            "{theme} ressemble à un autre thème"
        );
        themes.push(picture);
    }
}

/// Premier démarrage au doigt, sur le plus petit écran.
fn accueil(bench: &Bench) {
    let state = bench.ui.global::<State>();
    state.set_keyboard(true);
    bench.ui.global::<Keys>().on_pressed({
        let ui = bench.ui.as_weak();
        move |text| {
            let ui = ui.unwrap();
            let window = ui.window();
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
        }
    });
    let chosen = Rc::new(RefCell::new(String::new()));
    bench.ui.global::<Logic>().on_set_code({
        let chosen = Rc::clone(&chosen);
        move |code| {
            *chosen.borrow_mut() = code.into();
            true
        }
    });
    state.set_page(Page::Welcome);
    bench.draw("accueil-code", 1280, 720);
    bench.draw("accueil-code", 800, 480);

    // Le champ ouvre le clavier ; ce qui est tapé n'y entre qu'à la validation.
    bench.tap(400.0, FIELD);
    bench.draw("clavier-vide", 800, 480);
    for key in "albert".chars() {
        let (x, y) = place(key);
        bench.tap(x, y);
    }
    bench.draw("clavier-saisie", 800, 480);
    bench.tap(750.0, 452.0);
    bench.draw("accueil-saisi", 800, 480);
    bench.tap(700.0, FIELD);
    assert_eq!(chosen.borrow().as_str(), "albert");
    assert_eq!(state.get_welcome_step(), WelcomeStep::Wifi);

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
    state.set_admin_address("https://192.168.1.42:8080".into());
    state.set_welcome_step(WelcomeStep::Finish);
    bench.draw("accueil-fin", 1280, 720);
    bench.draw("accueil-fin", 800, 480);
}

/// Hauteur du champ du code, à 800 × 480.
const FIELD: f32 = 310.0;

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
