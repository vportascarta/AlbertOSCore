//! Terminal AlbertOS.
//!
//! Slint garde le fil principal ; tokio fait tourner le reste à côté.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use albertos::bench;
use albertos::control::Control;
use albertos::dates::day;
use albertos::helper::Helper;
use albertos::logs::Logs;
use albertos::notify::{ALIVE, Notifier, READY};
use albertos::screen::Light;
use albertos::view::View;
use albertos::{
    attach, bluetooth, link, local, media, notices, past, profile, remote, screen, settings, sound,
    system, update, works, zoom,
};
use albertos_admin::Backend;
use albertos_admin::device::Mode;
use albertos_core::config::data_folder;
use albertos_core::sound::Sound;
use albertos_core::voice::Command;
use albertos_core::widget::CANCEL;
use albertos_core::{Event, clock};
use albertos_i18n::{Language, set_language, tr};
use albertos_ui::{Grip, Logic, MainWindow, State};
use anyhow::Context;
use mimalloc::MiMalloc;
use slint::ComponentHandle;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

/// Commandes en attente ; une personne ne touche pas plus vite l'écran.
const QUEUE: usize = 8;
/// Trente images par seconde : fluide pour un visage, et tenable par un Pi.
const FRAME: Duration = Duration::from_millis(33);
/// Temps qu'un module met au plus à confirmer une annulation.
const ANSWER: Duration = Duration::from_secs(3);

fn main() -> anyhow::Result<()> {
    // En attendant la configuration, et pour le banc d'essai qui n'en a pas.
    set_language(Language::from_code(&locale()));
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some("module") {
        return bench::main(arguments);
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_unset| EnvFilter::new("info"));
    let logs = Logs::default();
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer())
        .with(logs.clone())
        .init();

    let mode = system::mode();
    tracing::info!(?mode, "{}", tr!("démarrage"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let context = runtime.enter();
    let folder = data_folder();
    let (events, received) = mpsc::unbounded_channel();
    let control = Control::new(&folder, events)
        .with_context(|| tr!("dossier de données {folder}", folder = folder.display()))?;
    logs.follow(control.journal());
    let (commands, queue) = mpsc::channel(QUEUE);

    let window = MainWindow::new().context(tr!("affichage indisponible"))?;
    let view = connect(&window, &control, &commands, received)?;
    view.borrow_mut().set_guard(screen::guard());
    if mode == Mode::Os {
        restore_brightness(&control);
    }
    let face = slint::Timer::default();
    face.start(slint::TimerMode::Repeated, FRAME, {
        let (window, view) = (window.as_weak(), Rc::clone(&view));
        let (control, mut light) = (control.clone(), Light::On);
        move || {
            if let Some(window) = window.upgrade() {
                // Ici plutôt qu'à chaque seconde : l'écran se rallume dès le premier geste.
                if mode == Mode::Os {
                    light = follow_light(&window, &control, light);
                }
                view.borrow_mut().animate(&window);
            }
        }
    });
    let clock = slint::Timer::default();
    show_time(&window);
    clock.start(slint::TimerMode::Repeated, Duration::from_secs(1), {
        let (window, control) = (window.as_weak(), control.clone());
        let view = Rc::clone(&view);
        // Prêt au premier battement : la boucle d'affichage tourne alors pour vrai.
        let notifier = Notifier::from_env();
        let mut state = READY;
        let (mut night, mut modules_night) = (None, None);
        let mut beats = 0;
        move || {
            if let Some(window) = window.upgrade() {
                show_time(&window);
                view.borrow_mut().set_rest(control.config().notify.rest);
                view.borrow_mut().tick(&window);
                if control.follow_rest() {
                    local::show(&window, &control);
                }
                profile::tick(&control, &view);
                settings::refresh(&window, &control);
                // Avant la recherche de version, qui peut redémarrer l'appareil.
                if is_time(&mut modules_night, 3, 10) {
                    let control = control.clone();
                    tokio::spawn(async move { control.update_modules().await });
                }
                if mode == Mode::Os {
                    look_at_night(&mut night);
                    beats = (beats + 1) % 60;
                    if beats == 0 {
                        announce_update(&control);
                    }
                }
            }
            notifier.send(state);
            state = ALIVE;
        }
    });

    runtime.spawn(quit_on_signal());
    runtime.spawn(control.session().clone().run(queue));
    runtime.spawn(control.clone().background());
    let modules = control.modules().clone();
    runtime.spawn(async move { modules.watch().await });
    let page = control.clone();
    runtime.spawn(async move {
        if let Err(error) = page.serve_admin().await {
            tracing::error!(%error, "{}", tr!("administration indisponible"));
        }
    });
    let shown = window.run().context(tr!("affichage interrompu"));
    view.borrow_mut().close();
    control.close();
    drop(context);
    // Un module ou un son en cours ne retarde pas l'arrêt de l'appareil.
    runtime.shutdown_background();
    shown
}

/// Remet la luminosité choisie : l'écran peut l'avoir oubliée avec le courant. Sans choix,
/// la lit seulement, pour la page d'administration.
/// Passe l'écran de `old` à ce que demande l'interface, qu'elle rend.
fn follow_light(window: &MainWindow, control: &Control, old: Light) -> Light {
    let state = window.global::<State>();
    let new = match (state.get_asleep(), state.get_dimmed()) {
        (false, _) => Light::On,
        (true, true) => Light::Dim,
        (true, false) => Light::Off,
    };
    if old != new {
        screen::turn(&Helper::default(), old, new, brightness(control));
    }
    new
}

/// Luminosité à retrouver après un écran assombri. Celle que l'on vient de lire est retenue : un
/// redémarrage pendant la nuit garderait sinon la plus basse.
fn brightness(control: &Control) -> Option<u8> {
    let chosen = control.config().display.brightness;
    if chosen > 0 {
        return Some(chosen);
    }
    let read = screen::brightness(&Helper::default())?.max(screen::DIMMEST);
    let kept = control.change(|config| config.display.brightness = read);
    kept.inspect_err(|error| tracing::warn!(%error, "{}", tr!("luminosité inchangée")))
        .ok()?;
    Some(read)
}

fn restore_brightness(control: &Control) {
    let helper = Helper::default();
    let done = match control.config().display.brightness {
        0 => screen::look_at_brightness(&helper),
        percent => screen::set_brightness(&helper, percent),
    };
    if let Err(error) = done {
        tracing::warn!(%error, "{}", tr!("luminosité inchangée"));
    }
}

/// Ferme l'affichage quand le système arrête le programme : `main` enregistre alors ce qui
/// attendait.
async fn quit_on_signal() {
    let stop = async {
        let mut asked = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = asked.recv() => Ok(()),
            interrupted = tokio::signal::ctrl_c() => interrupted,
        }
    };
    let stopped: std::io::Result<()> = stop.await;
    match stopped {
        // L'affichage a pu se fermer de lui-même entre-temps.
        Ok(()) => drop(slint::quit_event_loop()),
        Err(error) => tracing::warn!(%error, "{}", tr!("arrêt non surveillé")),
    }
}

/// Langue du système, vide si elle n'est pas réglée.
fn locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

/// Relie ce qui interrompt un échange : arrêter, annuler, ou fermer la conversation.
fn connect_stop(
    window: &MainWindow,
    control: &Control,
    commands: &mpsc::Sender<Command>,
    view: &Rc<RefCell<View>>,
) {
    let stop = {
        let (commands, view) = (commands.clone(), Rc::clone(view));
        move || {
            view.borrow_mut().dismiss();
            // Pleine, la file contient déjà de quoi interrompre l'échange en cours.
            drop(commands.try_send(Command::Stop));
        }
    };
    let logic = window.global::<Logic>();
    logic.on_stop(stop.clone());
    logic.on_leave_talk({
        let (window, control, view) = (window.as_weak(), control.clone(), Rc::clone(view));
        move || {
            stop();
            control.leave_talk();
            if let Some(window) = window.upgrade() {
                view.borrow_mut().leave_talk(&window);
            }
        }
    });
}

/// Relie l'écran aux services, dans les deux sens.
fn connect(
    window: &MainWindow,
    control: &Control,
    commands: &mpsc::Sender<Command>,
    mut events: mpsc::UnboundedReceiver<Event>,
) -> anyhow::Result<Rc<RefCell<View>>> {
    albertos_ui::connect(window);
    albertos::entry::connect(window);
    let view = Rc::new(RefCell::new(View::new(window)));
    let logic = window.global::<Logic>();
    let send = |command: Command| {
        // Pleine, la file contient déjà de quoi interrompre l'échange en cours.
        let commands = commands.clone();
        move || drop(commands.try_send(command.clone()))
    };
    logic.on_talk(send(Command::Talk));
    attach::connect(window, control, commands);
    // Dernière annulation, tant que le module ne l'a pas confirmée.
    let refused = Rc::new(Cell::new(None::<Instant>));
    logic.on_action({
        let view = Rc::clone(&view);
        let (control, cancelled) = (control.clone(), Rc::clone(&refused));
        move |source, id| {
            view.borrow_mut().press(&id);
            if id.starts_with(CANCEL) {
                // Tout de suite : le module peut n'avoir rien à répondre.
                cancelled.set(Some(Instant::now()));
                chime(&control, Sound::Cancel);
            }
            control.press(&source, &id);
        }
    });
    logic.on_slide({
        let (modules, view) = (control.modules().clone(), Rc::clone(&view));
        move |source, id, value| {
            let action = view.borrow_mut().slide(&source, &id, value);
            modules.action(&source, &action);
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
    window.global::<Grip>().on_released(with(View::release));
    logic.on_touched(with(View::touch));
    logic.on_wake(with(View::wake));
    follow_pointer(window, &view);
    logic.on_petted(with(View::pet));
    connect_stop(window, control, commands, &view);
    zoom::connect(window);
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
    past::connect(window, control, &view);
    profile::connect(window, control, commands, &view);
    notices::connect(window, control, commands);
    tokio::spawn(link::follow(window.as_weak(), control.clone()));
    sound::connect(window, control, commands);
    media::connect(window, control);
    bluetooth::connect(window, control);
    if system::mode() == Mode::Os {
        remote::follow(window, control);
    }
    let (weak, shown, control) = (window.as_weak(), Rc::clone(&view), control.clone());
    let mut tiles = profile::Tiles::default();
    slint::spawn_local(async move {
        while let Some(event) = events.recv().await {
            let Some(window) = weak.upgrade() else {
                return;
            };
            if let Event::Tile {
                module,
                source,
                widgets,
            } = &event
            {
                control.offered(module, source, widgets);
            }
            let event = tiles.pass(&control, event);
            match event {
                Event::Settings { .. } => {
                    settings::mirror(&window, &control);
                    // La personne vient peut-être de la demander, ou de la retirer.
                    control.emit(works::tile(&control));
                }
                Event::Works(_) | Event::Reminders(_) if control.config().display.tasks => {
                    control.emit(works::tile(&control));
                }
                Event::Failure(_) => chime(&control, Sound::Error),
                // Le module confirme une annulation : elle a déjà son propre son.
                Event::Acted if refused.take().is_some_and(|at| at.elapsed() < ANSWER) => {}
                Event::Acted if !control.session().is_busy() => {
                    chime(&control, Sound::Success);
                }
                _ => {}
            }
            tiles.show(&control, &window, &shown, event);
        }
    })
    .context(tr!("boucle d'événements indisponible"))?;
    Ok(view)
}

/// Réveille l'écran éteint quand le pointeur bouge.
fn follow_pointer(window: &MainWindow, view: &Rc<RefCell<View>>) {
    let (weak, view) = (window.as_weak(), Rc::clone(view));
    window.global::<Logic>().on_stir(move |x, y| {
        if let Some(window) = weak.upgrade() {
            view.borrow_mut().stir(&window, x, y);
        }
    });
}

/// Joue un son bref, si la personne en veut. L'écran dit la même chose.
fn chime(control: &Control, sound: Sound) {
    if control.config().notify.sound {
        let session = control.session().clone();
        tokio::spawn(async move {
            if let Err(error) = session.play(sound).await {
                tracing::debug!(%error, ?sound, "{}", tr!("geste sans son"));
            }
        });
    }
}

/// Vrai une fois par jour, à cette heure de la maison.
fn is_time(last: &mut Option<i8>, hour: i8, minute: i8) -> bool {
    let now = clock::now();
    let due = now.hour() == hour && now.minute() == minute && *last != Some(now.day());
    if due {
        *last = Some(now.day());
    }
    due
}

/// Demande la recherche de la nuit, une fois par jour, à l'heure de la maison.
fn look_at_night(last: &mut Option<i8>) {
    if is_time(last, 3, 30)
        && let Err(error) = Helper::default().ask("nightly", &[])
    {
        tracing::warn!(%error, "{}", tr!("recherche de la nuit impossible"));
    }
}

/// Dit qu'une version attend, si la personne ne l'installe pas la nuit.
fn announce_update(control: &Control) {
    let status = update::status(&Helper::default());
    let nightly = control.config().update.nightly;
    let (current, hour) = (system::version(), clock::now().hour());
    if let Err(error) = update::announce(control.alarms(), &status, &current, nightly, hour) {
        tracing::warn!(%error, "{}", tr!("notification perdue"));
    }
}

fn show_time(window: &MainWindow) {
    let now = clock::now();
    let state = window.global::<State>();
    state.set_clock(format!("{:02}:{:02}", now.hour(), now.minute()).into());
    state.set_date(day(&now).into());
}
