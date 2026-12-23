//! Dessine l'interface sans fenêtre, aux tailles d'écran visées.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test rendu` enregistre les images.

use std::path::PathBuf;
use std::rc::Rc;

use albertos::view::View;
use albertos_core::{Event, Phase, widget};
use albertos_ui::{Logic, MainWindow, State, Theme};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel, SharedPixelBuffer};

struct Offscreen(Rc<MinimalSoftwareWindow>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    /// Temps figé : chaque image est reproductible.
    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::from_secs(5)
    }
}

const TILES: &str = r#"[
  {"type":"kpi","title":"Température du salon","value":"21,5","unit":"°C","detail":"Consigne 21 °C","tone":"good"},
  {"type":"chart","title":"Prochaines heures","unit":"°C","labels":["12 h","15 h","18 h","21 h","0 h","3 h","6 h"],"values":[-2,1,0.5,-3,-5,-7,-6]},
  {"type":"table","title":"Pièces","columns":["Pièce","Temp.","Humidité"],"rows":[["Salon","21,5 °C","38 %"],["Chambre des enfants","19 °C","41 %"]]},
  {"type":"timeline","title":"Aujourd'hui","items":[{"time":"14:30","label":"Dentiste","detail":"Rue Principale"},{"time":"18:00","label":"Souper"}]},
  {"type":"actions","title":"Porte d'entrée","actions":[{"id":"unlock","label":"Déverrouiller","tone":"danger"},{"id":"no","label":"Annuler"}]},
  {"type":"chart","title":"Consommation","unit":"kWh","kind":"bar","labels":["L","M","M","J","V","S","D"],"values":[12,14,9,11,16,21,18]}
]"#;

#[test]
fn dessine_chaque_etat_et_chaque_taille() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window)))).unwrap();
    let ui = MainWindow::new().unwrap();
    let state = ui.global::<State>();
    state.set_clock("14:05".into());
    state.set_date("mercredi 23 décembre".into());
    state.set_voice(true);
    let view = Rc::new(std::cell::RefCell::new(View::default()));
    ui.global::<Logic>().on_columns_changed({
        let (ui, view) = (ui.as_weak(), Rc::clone(&view));
        move |count| {
            let count = usize::try_from(count).unwrap();
            view.borrow_mut().set_columns(&ui.unwrap(), count);
        }
    });
    ui.show().unwrap();
    let apply = |event| view.borrow_mut().apply(&ui, event);
    let folder = std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from);

    let draw = |name: &str, width: u32, height: u32| {
        window.set_size(PhysicalSize::new(width, height));
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
        // Deux passes : la première déclenche `columns-changed`.
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|renderer| {
                renderer.render(pixels.make_mut_slice(), usize::try_from(width).unwrap());
            });
        }
        if let Some(folder) = &folder {
            let path = folder.join(format!("{name}-{width}x{height}.png"));
            image::save_buffer(
                path,
                pixels.as_bytes(),
                width,
                height,
                image::ColorType::Rgb8,
            )
            .unwrap();
        }
        pixels.as_bytes().to_vec()
    };

    let empty = draw("vide", 1280, 720);
    apply(Event::Tile {
        source: "Maison".to_owned(),
        widgets: widget::parse(TILES).unwrap(),
    });
    assert_ne!(draw("tuiles", 1280, 720), empty);
    for (width, height) in [(800, 480), (1920, 1080), (720, 1280)] {
        draw("tuiles", width, height);
    }

    apply(Event::Request("Quel temps fait-il dehors ?".to_owned()));
    apply(Event::Level(0.7));
    let mut seen = vec![empty];
    for (name, phase) in [
        ("ecoute", Phase::Listening),
        ("reflexion", Phase::Thinking),
        ("reponse", Phase::Speaking),
        ("erreur", Phase::Error),
    ] {
        match phase {
            Phase::Speaking => apply(Event::Reply(
                "Il fait moins deux degrés et il neige un peu.".to_owned(),
            )),
            Phase::Error => apply(Event::Failure("Le modèle ne répond pas.".to_owned())),
            _ => {}
        }
        apply(Event::Phase(phase));
        apply(Event::Level(0.7));
        let picture = draw(name, 1280, 720);
        assert!(!seen.contains(&picture), "{name} ne se distingue pas");
        seen.push(picture);
        draw(name, 800, 480);
        draw(name, 720, 1280);
    }

    ui.global::<Theme>().set_reduce_motion(true);
    apply(Event::Phase(Phase::Thinking));
    draw("reduit", 1280, 720);
}
