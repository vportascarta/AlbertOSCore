//! Vraie interface, dessinée en mémoire avec une horloge que l'on avance.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use albertos::menu;
use albertos::view::View;
use albertos::{forms, notices, past, settings};
use albertos_core::Event;
use albertos_ui::{
    Fact, FactGroup, FormGroup, FormKind, FormRow, FormTone, Grip, LocalModel, Logic, MainWindow,
    ModulePick, Section, State, UpdateInfo, UpdateStep,
};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel,
    SharedString, VecModel,
};
use tokio::runtime::Runtime;

use crate::music;
use crate::stage::Stage;

/// Images par seconde.
pub const RATE: u32 = 30;
/// Temps laissé aux services, qui vivent dans le vrai temps, après un geste.
const SETTLE: Duration = Duration::from_millis(400);

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

/// Appareil filmé.
pub struct Camera<'a> {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    runtime: &'a Runtime,
    /// Services de l'appareil.
    pub stage: Stage,
    /// Fenêtre de l'application.
    pub ui: MainWindow,
    /// État affiché.
    pub view: Rc<RefCell<View>>,
    width: u32,
    pixels: Vec<Rgb8Pixel>,
}

impl<'a> Camera<'a> {
    /// Ouvre l'interface sur `stage`, dans une image de `width` × `height` pixels.
    pub fn new(
        runtime: &'a Runtime,
        stage: Stage,
        (width, height): (u32, u32),
        scale: f32,
    ) -> anyhow::Result<Self> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        let clock = Rc::new(Cell::new(Duration::from_secs(1)));
        slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&window), Rc::clone(&clock))))
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let ui = MainWindow::new()?;
        albertos_ui::connect(&ui);
        let time = Rc::clone(&clock);
        let view = Rc::new(RefCell::new(View::with_clock(&ui, move || time.get())));
        let mut camera = Self {
            window,
            clock,
            runtime,
            stage,
            ui,
            view,
            width: 0,
            pixels: Vec::new(),
        };
        camera.connect();
        camera.resize((width, height), scale);
        camera.ui.show()?;
        for event in std::mem::take(&mut camera.stage.opening) {
            camera.apply(event);
        }
        Ok(camera)
    }

    fn connect(&self) {
        let logic = self.ui.global::<Logic>();
        settings::connect(&self.ui, &self.stage.control);
        past::connect(&self.ui, &self.stage.control, &self.view);
        notices::connect(&self.ui, &self.stage.control, self.stage.commands());
        music::connect(&self.ui);
        logic.on_list_sound({
            let ui = self.ui.as_weak();
            move || {
                if let Some(ui) = ui.upgrade() {
                    pretend(&ui, Section::Sound);
                }
            }
        });
        // L'appareil filmé est imaginaire : rien du poste ne doit paraître.
        logic.on_opened({
            let (ui, control) = (self.ui.as_weak(), self.stage.control.clone());
            move |section| {
                if let Some(ui) = ui.upgrade() {
                    pretend(&ui, section);
                    // Ces pages ne montrent que la démonstration : ce sont les vraies.
                    if matches!(section, Section::Start | Section::Profiles) {
                        forms::open(&ui, &control, section);
                    }
                }
            }
        });
        logic.on_columns_changed({
            let (ui, view) = (self.ui.as_weak(), Rc::clone(&self.view));
            move |count| {
                if let Some(ui) = ui.upgrade() {
                    let count = usize::try_from(count).unwrap_or(1);
                    view.borrow_mut().set_columns(&ui, count);
                }
            }
        });
        logic.on_touched(self.with(View::touch));
        logic.on_petted(self.with(View::pet));
        logic.on_leave_talk(self.with(View::leave_talk));
        logic.on_action({
            let (view, control) = (Rc::clone(&self.view), self.stage.control.clone());
            move |source, id| {
                view.borrow_mut().press(&id);
                control.press(&source, &id);
            }
        });
        logic.on_slide({
            let (view, modules) = (Rc::clone(&self.view), self.stage.control.modules().clone());
            move |source, id, value| {
                let action = view.borrow_mut().slide(&source, &id, value);
                modules.action(&source, &action);
            }
        });
        self.ui
            .global::<Grip>()
            .on_released(self.with(View::release));
        logic.on_pause_wake({
            let ui = self.ui.as_weak();
            move |paused| {
                if let Some(ui) = ui.upgrade() {
                    ui.global::<State>().set_wake_paused(paused);
                }
            }
        });
        for section in [
            Section::Network,
            Section::Update,
            Section::About,
            Section::Voice,
        ] {
            pretend(&self.ui, section);
        }
        let state = self.ui.global::<State>();
        state.set_os(true);
        menu::show(&self.ui, &albertos_core::people::Who::Anyone);
        state.set_keyboard(false);
        state.set_zone_name("Toronto".into());
        state.set_clock("8:05".into());
        state.set_date("mercredi 23 décembre".into());
    }

    fn with(&self, work: fn(&mut View, &MainWindow)) -> impl Fn() + 'static {
        let (ui, view) = (self.ui.as_weak(), Rc::clone(&self.view));
        move || {
            if let Some(ui) = ui.upgrade() {
                work(&mut view.borrow_mut(), &ui);
            }
        }
    }

    /// Change la taille de l'image et son échelle.
    pub fn resize(&mut self, (width, height): (u32, u32), scale: f32) {
        self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        self.window.set_size(PhysicalSize::new(width, height));
        self.width = width;
        let count = usize::try_from(width * height).unwrap_or_default();
        self.pixels = vec![Rgb8Pixel::default(); count];
        self.window.request_redraw();
    }

    /// Montre un événement.
    pub fn apply(&self, event: Event) {
        self.view.borrow_mut().apply(&self.ui, event);
    }

    /// Avance d'une image et la dessine.
    pub fn frame(&mut self) -> &[Rgb8Pixel] {
        self.clock
            .set(self.clock.get() + Duration::from_secs(1) / RATE);
        for event in self.stage.pending() {
            self.apply(event);
        }
        slint::platform::update_timers_and_animations();
        self.view.borrow_mut().animate(&self.ui);
        let width = usize::try_from(self.width).unwrap_or_default();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut self.pixels, width);
        });
        &self.pixels
    }

    /// Dessine sans faire avancer le visage, après `change`.
    pub fn still(&mut self, change: impl FnOnce()) -> &[Rgb8Pixel] {
        self.skip(Duration::from_millis(500));
        change();
        let width = usize::try_from(self.width).unwrap_or_default();
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut self.pixels, width);
        });
        &self.pixels
    }

    /// Largeur et hauteur de l'image.
    pub fn size(&self) -> (usize, usize) {
        let width = usize::try_from(self.width).unwrap_or(1).max(1);
        (width, self.pixels.len() / width)
    }

    /// Laisse passer du temps sans garder les images.
    pub fn skip(&mut self, length: Duration) {
        let end = self.clock.get() + length;
        while self.clock.get() < end {
            self.frame();
        }
    }

    /// Déplace le doigt posé.
    pub fn slide(&self, (x, y): (f32, f32)) {
        let position = LogicalPosition::new(x, y);
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
    }

    /// Pose ou lève un doigt, en coordonnées de l'interface.
    pub fn finger(&mut self, (x, y): (f32, f32), down: bool) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        if down {
            self.window
                .dispatch_event(WindowEvent::PointerMoved { position });
            self.window
                .dispatch_event(WindowEvent::PointerPressed { position, button });
        } else {
            self.window
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            self.window.dispatch_event(WindowEvent::PointerExited);
            // Un module répond dans le vrai temps, pas dans celui du film.
            self.runtime.block_on(tokio::time::sleep(SETTLE));
        }
    }

    /// Joue une demande sur l'appareil et rend ses événements, à montrer au rythme
    /// voulu.
    pub fn ask(&mut self, text: &str) -> anyhow::Result<Vec<Event>> {
        let command = albertos_core::voice::Command::Ask(text.to_owned());
        self.runtime.block_on(self.stage.play(command))
    }
}

/// Informations d'un appareil imaginaire.
fn pretend(ui: &MainWindow, section: Section) {
    let state = ui.global::<State>();
    menu::place(ui, section);
    state.set_form(ModelRc::default());
    match section {
        Section::Start
        | Section::Model
        | Section::Files
        | Section::Online
        | Section::Permissions
        | Section::Credentials
        | Section::Profiles
        | Section::Memory
        | Section::Place
        | Section::Store
        | Section::Tasks
        | Section::Talks
        | Section::Journal
        | Section::Hardware
        | Section::Widgets
        | Section::Talk
        | Section::Themes
        | Section::Screen
        | Section::Time
        | Section::Bluetooth
        | Section::Language => {}
        Section::Voice => voice(&state),
        Section::Notices => ui.global::<Logic>().invoke_list_channels(),
        Section::Sound => {
            let list = |texts: &[&str]| {
                let texts = texts.iter().map(|text| SharedString::from(*text));
                ModelRc::new(texts.collect::<VecModel<_>>())
            };
            state.set_sound_outputs(list(&["Choix du système", "Enceinte USB"]));
            state.set_sound_output(1);
            state.set_sound_inputs(list(&["Choix du système", "Micro de table USB"]));
            state.set_sound_input(1);
        }
        Section::Modules => {
            let row = |name: &str, version: &str| ModulePick {
                id: name.into(),
                name: name.into(),
                about: format!("Version {version}").into(),
                status: "En marche".into(),
                tone: FormTone::Good,
                glyph: albertos::view::glyph("puzzle"),
            };
            state.set_modules(ModelRc::from([
                row("Météo", "0.6.0"),
                row("Home Assistant", "0.6.0"),
                row("Agenda", "0.2.0"),
                row("Caméras", "0.4.0"),
                row("Google Maps", "0.5.0"),
                row("Radios", "0.3.0"),
                row("Balados", "0.3.0"),
            ]));
            // La première est ouverte.
            let line = |label: &str, hint: &str, kind, value: &str| FormRow {
                kind,
                label: label.into(),
                hint: hint.into(),
                value: value.into(),
                on: true,
                tone: FormTone::Good,
                ..FormRow::default()
            };
            state.set_form(ModelRc::from([FormGroup {
                title: "Météo".into(),
                about: "Le temps qu’il fait, et celui qui vient.".into(),
                rows: ModelRc::from([
                    line("État", "", FormKind::State, "En marche"),
                    line(
                        "Se servir de cette application",
                        "Éteinte, elle ne fait plus rien, et garde ses réglages.",
                        FormKind::Toggle,
                        "",
                    ),
                    line("Position", "Permise : la ville", FormKind::Value, "Québec"),
                ]),
                ..FormGroup::default()
            }]));
        }
        Section::Network => state.set_network(groups(&[
            (
                "Wi-Fi (wlan0)",
                &[
                    ("État", "Connecté"),
                    ("Adresse IPv4", "192.168.1.42"),
                    ("Adresse MAC", "02:00:5e:10:00:42"),
                ],
            ),
            (
                "Réseau local",
                &[
                    ("Nom sur le réseau", "albertos.local"),
                    ("Passerelle", "192.168.1.1"),
                    ("Serveurs de noms", "192.168.1.1"),
                ],
            ),
        ])),
        Section::Access => {
            state.set_admin_address("https://albertos.local:8080".into());
            state.set_admin_code(crate::stage::CODE.into());
        }
        Section::About => {
            state.set_about(groups(&[
                (
                    "Logiciel",
                    &[
                        ("Version", "1.0.0"),
                        ("Emplacement", "A"),
                        ("Noyau Linux", "6.18"),
                    ],
                ),
                (
                    "Système",
                    &[
                        ("Processeur", "4 cœurs logiques"),
                        ("Mémoire", "412 Mo utilisés sur 3 906 Mo"),
                        ("Température", "46 °C"),
                        ("Allumé depuis", "12 jours, 4 h"),
                    ],
                ),
            ]));
        }
        Section::Update => update(ui, UpdateStep::Available, 0.0),
    }
}

/// Voix dans l'appareil : un modèle installé pour chaque usage.
fn voice(state: &State) {
    state.set_local_words(models(&[
        // Un mot que la personne ajoute : AlbertOS ne le fournit pas.
        ("OK Albert", "ajouté par toi · 1 Mo"),
        ("Hey Jarvis", "4 Mo · CC BY-NC-SA 4.0"),
        ("Hey Mycroft", "4 Mo · CC BY-NC-SA 4.0"),
    ]));
    state.set_local_speech(models(&[("Fluid Speech Pro", "801 Mo · CC BY 4.0")]));
    state.set_local_voices(models(&[
        ("Siwis", "français · 64 Mo · CC BY 4.0"),
        ("Tom", "français · 64 Mo · CC0"),
    ]));
    state.set_voice_place(0);
    state.set_word_local(true);
    state.set_speech_local(true);
    state.set_voice_local(true);
    state.set_wake_possible(true);
    state.set_wake_word("OK Albert".into());
}

/// Modèles de la voix dans l'appareil : le premier est installé et choisi.
fn models(all: &[(&str, &str)]) -> ModelRc<LocalModel> {
    let rows = all
        .iter()
        .enumerate()
        .map(|(rank, (name, about))| LocalModel {
            id: (*name).into(),
            name: (*name).into(),
            about: (*about).into(),
            chosen: rank == 0,
            installed: rank == 0,
            progress: -1.0,
            ..LocalModel::default()
        });
    ModelRc::new(rows.collect::<VecModel<_>>())
}

/// Montre une étape de mise à jour.
pub fn update(ui: &MainWindow, step: UpdateStep, progress: f32) {
    ui.global::<State>().set_update(UpdateInfo {
        step,
        current: "1.0.0".into(),
        next: "1.1.0".into(),
        progress,
        configured: true,
        nightly: true,
        ..UpdateInfo::default()
    });
}

fn groups(all: &[(&str, &[(&str, &str)])]) -> ModelRc<FactGroup> {
    let all = all.iter().map(|(title, facts)| {
        let facts = facts.iter().map(|(label, value)| Fact {
            label: (*label).into(),
            value: (*value).into(),
        });
        FactGroup {
            title: (*title).into(),
            facts: ModelRc::new(facts.collect::<VecModel<_>>()),
        }
    });
    ModelRc::new(all.collect::<VecModel<_>>())
}
