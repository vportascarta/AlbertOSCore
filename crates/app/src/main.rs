//! Terminal AlbertOS.
//!
//! Slint garde le fil principal ; tokio fait tourner le reste à côté.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::helper::Helper;
use albertos::notify::{ALIVE, Notifier, READY};
use albertos::settings;
use albertos::view::View;
use albertos_core::config::data_folder;
use albertos_core::voice::Command;
use albertos_core::{Event, clock};
use albertos_ui::{Logic, MainWindow, State};
use anyhow::Context;
use jiff::civil::Weekday;
use mimalloc::MiMalloc;
use slint::ComponentHandle;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

/// Commandes en attente ; une personne ne touche pas plus vite l'écran.
const QUEUE: usize = 8;
/// Trente images par seconde : fluide pour un visage, et tenable par un Pi.
const FRAME: Duration = Duration::from_millis(33);

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_unset| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _context = runtime.enter();
    let folder = data_folder();
    let (events, received) = mpsc::unbounded_channel();
    let control = Control::new(&folder, events)
        .with_context(|| format!("dossier de données {}", folder.display()))?;
    let (commands, queue) = mpsc::channel(QUEUE);

    let window = MainWindow::new().context("affichage indisponible")?;
    let view = connect(&window, &control, &commands, received)?;
    let face = slint::Timer::default();
    face.start(slint::TimerMode::Repeated, FRAME, {
        let (window, view) = (window.as_weak(), Rc::clone(&view));
        move || {
            if let Some(window) = window.upgrade() {
                view.borrow_mut().animate(&window);
            }
        }
    });
    let clock = slint::Timer::default();
    show_time(&window);
    clock.start(slint::TimerMode::Repeated, Duration::from_secs(1), {
        let (window, control) = (window.as_weak(), control.clone());
        // Prêt au premier battement : la boucle d'affichage tourne alors pour vrai.
        let notifier = Notifier::from_env();
        let mut state = READY;
        let mut night = None;
        move || {
            if let Some(window) = window.upgrade() {
                show_time(&window);
                view.borrow_mut().tick(&window);
                settings::refresh(&window, &control);
                look_at_night(&mut night);
            }
            notifier.send(state);
            state = ALIVE;
        }
    });

    runtime.spawn(control.session().clone().run(queue));
    let modules = control.modules().clone();
    runtime.spawn(async move { modules.watch().await });
    runtime.spawn(async move {
        if let Err(error) = control.serve_admin().await {
            tracing::error!(%error, "administration indisponible");
        }
    });
    window.run().context("affichage interrompu")?;
    Ok(())
}

/// Relie l'écran aux services, dans les deux sens.
fn connect(
    window: &MainWindow,
    control: &Control,
    commands: &mpsc::Sender<Command>,
    mut events: mpsc::UnboundedReceiver<Event>,
) -> anyhow::Result<Rc<RefCell<View>>> {
    albertos_ui::connect(window);
    let view = Rc::new(RefCell::new(View::new(window)));
    let logic = window.global::<Logic>();
    let send = |command: Command| {
        // Pleine, la file contient déjà de quoi interrompre l'échange en cours.
        let commands = commands.clone();
        move || drop(commands.try_send(command.clone()))
    };
    logic.on_talk(send(Command::Talk));
    logic.on_stop(send(Command::Stop));
    logic.on_ask({
        let commands = commands.clone();
        move |text| drop(commands.try_send(Command::Ask(text.into())))
    });
    logic.on_action({
        let (modules, view) = (control.modules().clone(), Rc::clone(&view));
        move |source, id| {
            view.borrow_mut().press(&id);
            modules.action(&source, &id);
        }
    });
    // Donne la vue et la fenêtre à un rappel, tant que la fenêtre existe.
    let with = |work: fn(&mut View, &MainWindow)| {
        let (window, view) = (window.as_weak(), Rc::clone(&view));
        move || {
            if let Some(window) = window.upgrade() {
                work(&mut view.borrow_mut(), &window);
            }
        }
    };
    logic.on_touched(with(View::touch));
    logic.on_petted(with(View::pet));
    logic.on_leave_talk({
        let (stop, leave) = (send(Command::Stop), with(View::leave_talk));
        move || {
            stop();
            leave();
        }
    });
    logic.on_columns_changed({
        let (window, view) = (window.as_weak(), Rc::clone(&view));
        move |count| {
            if let Some(window) = window.upgrade() {
                let count = usize::try_from(count).unwrap_or(1);
                view.borrow_mut().set_columns(&window, count);
            }
        }
    });
    settings::connect(window, control);
    let (weak, shown, control) = (window.as_weak(), Rc::clone(&view), control.clone());
    slint::spawn_local(async move {
        while let Some(event) = events.recv().await {
            let Some(window) = weak.upgrade() else {
                return;
            };
            if let Event::Tile { source, widgets } = &event {
                control.offered(source, widgets);
            }
            shown.borrow_mut().apply(&window, event);
        }
    })
    .context("boucle d'événements indisponible")?;
    Ok(view)
}

/// Demande la recherche de la nuit, une fois par jour, à l'heure de la maison.
fn look_at_night(last: &mut Option<i8>) {
    let now = clock::now();
    if now.hour() == 3 && now.minute() == 30 && *last != Some(now.day()) {
        *last = Some(now.day());
        // Sur un PC, il n'y a rien à mettre à jour.
        drop(Helper::default().ask("nightly", &[]));
    }
}

fn show_time(window: &MainWindow) {
    let now = clock::now();
    let state = window.global::<State>();
    state.set_clock(format!("{:02}:{:02}", now.hour(), now.minute()).into());
    let day = match now.weekday() {
        Weekday::Monday => "lundi",
        Weekday::Tuesday => "mardi",
        Weekday::Wednesday => "mercredi",
        Weekday::Thursday => "jeudi",
        Weekday::Friday => "vendredi",
        Weekday::Saturday => "samedi",
        Weekday::Sunday => "dimanche",
    };
    let month = match now.month() {
        1 => "janvier",
        2 => "février",
        3 => "mars",
        4 => "avril",
        5 => "mai",
        6 => "juin",
        7 => "juillet",
        8 => "août",
        9 => "septembre",
        10 => "octobre",
        11 => "novembre",
        _ => "décembre",
    };
    state.set_date(format!("{day} {} {month}", now.day()).into());
}
