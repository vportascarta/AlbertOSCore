//! Une souris qui passe sur un graphique n'en redessine que des morceaux : l'image doit rester
//! celle d'un dessin complet, sans bande plus claire où deux morceaux se croisent.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use albertos::view::View;
use albertos_core::{Event, widget};
use albertos_ui::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel, SharedPixelBuffer};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

const CHART: &str = r#"[{"type":"chart","title":"Prochaines 24 heures","unit":"°C",
    "labels":["23 h","0 h","1 h","2 h","3 h","4 h","5 h","6 h","7 h","8 h"],
    "values":[10,9.8,8,6,4.8,3,2,1,-0.4,0.6]}]"#;

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

#[test]
fn le_survol_ne_laisse_pas_de_trace() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let clock = Rc::new(Cell::new(Duration::from_secs(1)));
    slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window), Rc::clone(&clock))))
        .unwrap();
    let ui = MainWindow::new().unwrap();
    albertos_ui::connect(&ui);
    let view = Rc::new(RefCell::new(View::with_clock(&ui, {
        let clock = Rc::clone(&clock);
        move || clock.get()
    })));
    ui.show().unwrap();
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    view.borrow_mut().apply(
        &ui,
        Event::Tile {
            module: "Maison".to_owned(),
            source: "Maison".to_owned(),
            widgets: widget::parse(CHART).unwrap(),
        },
    );
    let step = |millis| {
        clock.set(clock.get() + Duration::from_millis(millis));
        slint::platform::update_timers_and_animations();
    };
    let paint = |pixels: &mut SharedPixelBuffer<Rgb8Pixel>, kind| {
        window.draw_if_needed(|renderer| {
            renderer.set_repaint_buffer_type(kind);
            renderer.render(pixels.make_mut_slice(), usize::try_from(WIDTH).unwrap());
        });
    };
    let mut shown = SharedPixelBuffer::new(WIDTH, HEIGHT);
    for _ in 0..10 {
        step(250);
        window.request_redraw();
        paint(&mut shown, RepaintBufferType::ReusedBuffer);
    }
    let still = shown.clone();
    // L'écran garde ce qu'il a : seuls les morceaux changés se redessinent.
    for index in 0..40_u8 {
        let position =
            slint::LogicalPosition::new(440.0 + 9.0 * f32::from(index), 90.0 + f32::from(index));
        window.dispatch_event(WindowEvent::PointerMoved { position });
        step(16);
        paint(&mut shown, RepaintBufferType::ReusedBuffer);
    }
    assert_ne!(
        still.as_bytes(),
        shown.as_bytes(),
        "la souris n'a pas atteint le graphique"
    );
    let mut whole = SharedPixelBuffer::new(WIDTH, HEIGHT);
    window.request_redraw();
    paint(&mut whole, RepaintBufferType::NewBuffer);
    if let Some(folder) = std::env::var_os("ALBERTOS_APERCUS").map(std::path::PathBuf::from) {
        for (name, pixels) in [("survole", &shown), ("complet", &whole)] {
            let path = folder.join(format!("graphique-{name}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), WIDTH, HEIGHT, color).unwrap();
        }
    }
    let pairs = shown.as_bytes().iter().zip(whole.as_bytes());
    let wrong = pairs
        .filter(|(one, other)| one.abs_diff(**other) > 2)
        .count();
    assert_eq!(wrong, 0, "le survol laisse des traces");
}
