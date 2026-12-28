//! Choisir au doigt l'icône d'une page de widgets, dans les réglages : la grille s'ouvre, et
//! c'est bien l'icône sous le doigt qui est prise.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::view::View;
use albertos::{past, settings};
use albertos_ui::{Logic, MainWindow, Page, Section, State};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError, Rgb8Pixel, SharedPixelBuffer};
use tokio::sync::mpsc;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

#[tokio::test]
async fn prend_l_icone_touchee() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::from_secs(1)));
    slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window), Rc::clone(&clock))))
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (events, mut received) = mpsc::unbounded_channel();
    let control = Control::new(folder.path(), events).unwrap();
    let ui = MainWindow::new().unwrap();
    albertos_ui::connect(&ui);
    let view = Rc::new(RefCell::new(View::new(&ui)));
    past::connect(&ui, &control, &view);
    settings::connect(&ui, &control);
    ui.show().unwrap();
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    let state = ui.global::<State>();
    ui.global::<Logic>().invoke_add_board();

    let pass = || {
        clock.set(clock.get() + Duration::from_millis(200));
        slint::platform::update_timers_and_animations();
    };
    let mut draw = |name: &str| {
        while let Ok(event) = received.try_recv() {
            view.borrow_mut().apply(&ui, event);
        }
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(WIDTH, HEIGHT);
        for _ in 0..3 {
            pass();
            window.request_redraw();
            window.draw_if_needed(|renderer| {
                renderer.render(pixels.make_mut_slice(), usize::try_from(WIDTH).unwrap());
            });
        }
        if let Some(folder) = std::env::var_os("ALBERTOS_APERCUS").map(std::path::PathBuf::from) {
            let path = folder.join(format!("icone-{name}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), WIDTH, HEIGHT, color).unwrap();
        }
    };
    let tap = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        // La page qui défile garde le doigt un instant avant de le laisser au bouton.
        pass();
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        window.dispatch_event(WindowEvent::PointerExited);
    };
    state.set_page(Page::Settings);
    state.set_section(Section::Widgets);
    draw("ferme");
    // Colonnes de 52 pixels, à partir du bord de la carte : la quatrième, puis la dernière,
    // seule sur la seconde rangée.
    let left = 372.0;
    let icons = state.get_board_icons();
    for (rank, x, y) in [(3, left + 3.0 * 52.0, 257.0), (17, left, 309.0)] {
        tap(left, 197.0);
        draw("ouvert");
        tap(x, y);
        draw("choisi");
        let chosen = state.get_boards().row_data(0).unwrap();
        assert_eq!(chosen.icon, icons.row_data(rank).unwrap().name);
    }
    // L'autre page n'a pas bougé.
    assert_eq!(state.get_boards().row_data(1).unwrap().icon, "");
    state.set_page(Page::Home);
    draw("accueil");
}
