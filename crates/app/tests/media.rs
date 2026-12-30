//! Dessine la page Média, sans fenêtre.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test media` enregistre les images.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use albertos::media::{Pixels, show};
use albertos::view::{View, glyph};
use albertos_core::media::{Chapter, Genre, Kind, Line, Now, Origin, Playing, State as Progress};
use albertos_ui::{
    Hearing, Logic, MainWindow, MediaOrder, MediaRow, MediaSource, Page, State, TuneStep,
};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel,
    Rgba8Pixel, SharedPixelBuffer,
};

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
    folder: Option<PathBuf>,
}

impl Bench {
    /// Dessine l'écran à deux tailles et l'enregistre si on le demande.
    fn draw(&self, name: &str) {
        for (width, height) in [(800, 480), (1_280, 720), (1_920, 1_080)] {
            self.draw_at(name, width, height);
        }
    }

    /// Laisse passer 0,8 s à cette taille, et rend l'écran.
    fn draw_at(&self, name: &str, width: u32, height: u32) -> Vec<u8> {
        self.window.set_size(PhysicalSize::new(width, height));
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
        // Une page qui arrive n'existe qu'une fois dessinée : ses animations suivent.
        for _ in 0..8 {
            self.clock
                .set(self.clock.get() + Duration::from_millis(100));
            slint::platform::update_timers_and_animations();
            self.window.request_redraw();
            let drawn = self.window.draw_if_needed(|renderer| {
                let stride = usize::try_from(width).unwrap();
                renderer.render(pixels.make_mut_slice(), stride);
            });
            assert!(drawn, "{name}");
        }
        if let Some(folder) = &self.folder {
            let path = folder.join(format!("media-{name}-{width}x{height}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), width, height, color).unwrap();
        }
        pixels.as_bytes().to_vec()
    }

    fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            self.window.dispatch_event(event);
            // Dans une liste, un appui attend un peu : il pourrait la faire défiler.
            self.clock
                .set(self.clock.get() + Duration::from_millis(150));
            slint::platform::update_timers_and_animations();
        }
    }
}

/// Dégradé qui tient lieu de pochette ou de photo.
fn picture(width: u32, height: u32) -> Pixels {
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    for (rank, pixel) in (0_u32..).zip(pixels.make_mut_slice()) {
        let (x, y) = (rank % width, rank / width);
        let part = |value: u32, most: u32| u8::try_from(value * 255 / most).unwrap();
        *pixel = Rgba8Pixel::new(part(x, width), 90, part(y, height), 255);
    }
    pixels
}

const ALBUM: [&str; 9] = [
    "Freddie Freeloader",
    "So What",
    "Blue in Green",
    "All Blues",
    "Flamenco Sketches",
    "Flamenco Sketches, autre prise",
    "Milestones",
    "Un titre de morceau bien trop long pour tenir sur une seule ligne de cette liste",
    "Stella by Starlight",
];

fn now(kind: Kind) -> Now {
    Now {
        id: 1,
        kind,
        genre: Genre::Song,
        title: "So What".to_owned(),
        subtitle: "Miles Davis, Kind of Blue".to_owned(),
        source: "Mes fichiers".to_owned(),
        picture: None,
        live: false,
        titled: false,
        state: Progress::Playing,
        position: 125.0,
        length: Some(545.0),
        has_next: true,
        has_previous: true,
        has_sound: true,
        muted: false,
        origin: Some(Origin {
            source: "files".to_owned(),
            item: "x".to_owned(),
        }),
        favorite: true,
        queue: ALBUM
            .iter()
            .map(|title| Line {
                title: (*title).to_owned(),
                subtitle: "Miles Davis".to_owned(),
            })
            .collect(),
        place: 1,
        chapters: Arc::default(),
    }
}

fn rows(all: &[(&str, &str, bool, &str)]) -> ModelRc<MediaRow> {
    let rows = all.iter().map(|(title, subtitle, folder, icon)| MediaRow {
        source: "radio".into(),
        item: (*title).into(),
        title: (*title).into(),
        subtitle: (*subtitle).into(),
        folder: *folder,
        available: true,
        removable: false,
        hearing: match *title {
            "So What" => Hearing::Started,
            "FIP" => Hearing::Done,
            _ => Hearing::None,
        },
        glyph: glyph(icon),
    });
    ModelRc::from(rows.collect::<Vec<_>>().as_slice())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "chaque état de la page, dans l'ordre"
)]
fn la_page_media_se_lit_a_chaque_etat() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::from_secs(1)));
    slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window), Rc::clone(&clock))))
        .unwrap();
    let ui = MainWindow::new().unwrap();
    albertos_ui::connect(&ui);
    let _view = View::new(&ui);
    ui.show().unwrap();
    let state = ui.global::<State>();
    state.set_clock("14:05".into());
    state.set_date("mercredi 23 décembre".into());
    state.set_voice(true);
    let bench = Bench {
        window,
        clock,
        folder: std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from),
    };
    let orders = Rc::new(RefCell::new(Vec::new()));
    ui.global::<Logic>().on_media({
        let orders = Rc::clone(&orders);
        move |order, _value| orders.borrow_mut().push(order)
    });

    // Un son, avec puis sans pochette ; la page s'ouvre d'elle-même.
    let mut playing = Playing {
        sound: Some(now(Kind::Sound)),
        view: None,
    };
    show(&ui, &playing, [Some(picture(400, 400)), None], true);
    assert_eq!(state.get_page(), Page::Media);
    bench.draw("son");
    // La loupe : l'accord, puis le titre trouvé.
    for (step, text) in [
        (TuneStep::Asking, ""),
        (TuneStep::Listening, ""),
        (TuneStep::Found, "So What · Miles Davis"),
    ] {
        state.set_tune_text(text.into());
        state.set_tune_step(step);
        bench.draw(&format!("loupe-{step:?}").to_lowercase());
    }
    state.set_tune_step(TuneStep::Idle);
    let radio = playing.sound.as_mut().unwrap();
    radio.live = true;
    radio.length = None;
    radio.queue = radio.queue.iter().take(1).cloned().collect();
    radio.title =
        "Un très long titre de morceau qui ne tient jamais sur une seule ligne".to_owned();
    radio.state = Progress::Reconnecting;
    show(&ui, &playing, [None, None], false);
    bench.draw("radio");
    // Encore plus long, il passe sur une ligne et va d'un bout à l'autre.
    let radio = playing.sound.as_mut().unwrap();
    let title = radio.title.clone();
    radio.title = format!("{title}, {title}, {title}, puis la fin");
    show(&ui, &playing, [None, None], false);
    playing.sound.as_mut().unwrap().state = Progress::Paused;
    show(&ui, &playing, [None, None], false);
    let seen: HashSet<_> = (0..12)
        .map(|step| bench.draw_at(&format!("defile-{step}"), 800, 480))
        .collect();
    assert!(seen.len() > 3, "le titre défile : {}", seen.len());
    playing.sound.as_mut().unwrap().state = Progress::Reconnecting;
    playing.sound.as_mut().unwrap().title = title;

    // Le rappel, sur la page de repos ; son bouton met le son en pause.
    state.set_page(Page::Home);
    playing.sound.as_mut().unwrap().state = Progress::Playing;
    show(&ui, &playing, [None, None], false);
    bench.draw("rappel");
    show(&ui, &playing, [Some(picture(720, 500)), None], false);
    bench.draw("rappel-pochette");
    assert_eq!(
        state.get_page(),
        Page::Home,
        "ce qui jouait déjà ne ramène pas la page"
    );

    // Une photo par-dessus, puis en plein écran, puis une caméra qui ne répond pas.
    playing.view = Some(now(Kind::Photo));
    show(&ui, &playing, [None, Some(picture(600, 400))], true);
    bench.draw("photo");
    state.set_media_full(true);
    bench.draw("plein-ecran");
    state.set_media_full(false);
    let camera = playing.view.as_mut().unwrap();
    camera.kind = Kind::Film;
    camera.live = true;
    camera.muted = true;
    camera.title = "Cour".to_owned();
    camera.state = Progress::Failed("Le média ne répond pas".to_owned());
    show(&ui, &playing, [None, None], false);
    bench.draw("camera");

    // Parcourir : l'accueil, puis un dossier.
    show(&ui, &Playing::default(), [None, None], false);
    state.set_media_searchable(true);
    let sources = [
        ("Mes fichiers", "folder-open"),
        ("Radios", "radio"),
        ("Bluetooth", "bluetooth"),
    ];
    let sources = sources.map(|(title, icon)| MediaSource {
        id: title.into(),
        title: title.into(),
        glyph: glyph(icon),
    });
    state.set_media_sources(ModelRc::from(sources.as_slice()));
    state.set_media_favorites(rows(&[
        ("ICI Musique", "Montréal", false, "disc-3"),
        ("FIP", "Paris", false, "disc-3"),
    ]));
    state.set_media_recent(rows(&[
        ("So What", "Miles Davis", false, "disc-3"),
        ("Plage", "", false, "image"),
    ]));
    bench.draw("accueil");
    // Beaucoup de sources passent sur plusieurs lignes.
    let few = state.get_media_sources();
    let many = [
        "Mes fichiers",
        "Radios",
        "Balados",
        "Caméras",
        "Entrée ligne",
        "Bluetooth",
        "Bibliothèque",
    ];
    let icons = [
        "folder-open",
        "radio",
        "headphones",
        "cctv",
        "cable",
        "bluetooth",
        "library",
    ];
    for count in [4, 5, 7] {
        let sources: Vec<_> = many
            .iter()
            .zip(icons)
            .take(count)
            .map(|(title, icon)| MediaSource {
                id: (*title).into(),
                title: (*title).into(),
                glyph: glyph(icon),
            })
            .collect();
        assert!(sources.iter().all(|source| !source.glyph.stroke.is_empty()));
        state.set_media_sources(ModelRc::from(sources.as_slice()));
        bench.draw(&format!("sources-{count}"));
    }
    state.set_media_sources(few);
    state.set_media_path("radio/genre".into());
    state.set_media_place("Jazz".into());
    state.set_media_rows(rows(&[
        ("Classique", "", true, "folder"),
        ("Jazz Radio", "France, MP3 128 kbit/s", false, "disc-3"),
    ]));
    bench.draw("dossier");
    // Un dossier de l'appareil, profond, dont on supprime une ligne.
    let removed = Rc::new(RefCell::new(Vec::new()));
    ui.global::<Logic>().on_remove_media({
        let removed = Rc::clone(&removed);
        move |_source, item| removed.borrow_mut().push(item)
    });
    state.set_media_path("files/a>files/a/b".into());
    let names = [
        "Mes fichiers",
        "Musique classique et contemporaine",
        "Miles Davis",
        "Kind of Blue, édition du cinquantième anniversaire",
    ];
    let crumbs = names.map(slint::SharedString::from);
    state.set_media_crumbs(ModelRc::from(crumbs.as_slice()));
    let mut files: Vec<_> = rows(&[
        ("Bonus", "", true, "folder"),
        ("So What", "", false, "disc-3"),
    ])
    .iter()
    .collect();
    for file in &mut files {
        file.removable = true;
        file.item = file.title.clone();
    }
    state.set_media_rows(ModelRc::from(files.as_slice()));
    bench.draw("fichiers");
    // Dessiné en dernier en 1 920 × 1 080 : la corbeille du dossier, au bout de sa ligne.
    bench.click(1_846.0, 202.0);
    assert!(removed.borrow().is_empty(), "rien sans confirmation");
    bench.draw("supprimer");
    bench.click(1_810.0, 200.0);
    assert_eq!(removed.borrow()[..], ["Bonus"]);
    // Des chapitres, à la place de la liste de lecture.
    let mut book = now(Kind::Sound);
    book.chapters = [("Introduction", 0.0), ("", 90.0), ("La suite", 300.0)]
        .map(|(title, start)| Chapter {
            title: title.to_owned(),
            start,
        })
        .into();
    book.genre = Genre::Book;
    playing.sound = Some(book);
    playing.view = None;
    show(&ui, &playing, [Some(picture(400, 400)), None], true);
    let second = state.get_media_queue().row_data(1).unwrap();
    assert_eq!(
        (second.title.as_str(), second.subtitle.as_str()),
        ("Chapitre 2", "1:30")
    );
    assert_eq!(state.get_media().place, 1);
    bench.draw("chapitres");
    // Une radio n'a pas de suite : les favoris prennent la place.
    let mut station = now(Kind::Sound);
    (station.live, station.length) = (true, None);
    station.queue = station.queue.iter().take(1).cloned().collect();
    playing.sound = Some(station);
    playing.view = None;
    show(&ui, &playing, [None, None], true);
    bench.draw("station");
    assert!(orders.borrow().is_empty(), "dessiner ne commande rien");

    // Au doigt : le gros bouton du lecteur.
    show(
        &ui,
        &Playing {
            sound: Some(now(Kind::Sound)),
            view: None,
        },
        [None, None],
        true,
    );
    bench.draw("son-2");
    let (mut found, mut y) = (false, 240.0);
    while !found && y < 420.0 {
        let mut x = 700.0;
        while !found && x < 1_000.0 {
            bench.click(x, y);
            found = orders.borrow().contains(&MediaOrder::Toggle);
            x += 45.0;
        }
        y += 45.0;
    }
    assert!(found, "le bouton de lecture se touche");
}
