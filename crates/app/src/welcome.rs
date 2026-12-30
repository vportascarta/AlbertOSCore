//! Accueil du premier démarrage, Wi-Fi, horloge et adresse de l'administration.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use albertos_admin::Backend;
use albertos_admin::device::Mode;
use albertos_core::clock;
use albertos_core::config::{Config, host_name};
use albertos_i18n::{Language, mark, tr, translate};
use albertos_ui::{
    Keys, Logic, MainWindow, Page, Section, State, WelcomeStep, WifiNetwork, WifiStep, Zone,
};
use jiff::{Span, ZonedDateTime};
use qrcodegen::{QrCode, QrCodeEcc};
use slint::platform::WindowEvent;
use slint::{
    ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::control::Control;
use crate::helper::Helper;
use crate::{system, wifi, zones};

/// Signes d'un nom d'appareil, au plus.
const NAME: usize = 40;
/// Marge blanche d'un code QR, en modules : sans elle, des téléphones ne le voient pas.
const QUIET: i32 = 4;
/// Message écrit par `albertos-system`, traduit à la lecture.
const _: &str = mark!("Connexion impossible. Vérifie le mot de passe, puis réessaie.");
/// Temps que met l'horloge du système à suivre un réglage.
const SETTLE: Duration = Duration::from_secs(3);

fn list<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(items.collect::<VecModel<T>>()))
}

/// Relie l'accueil, le clavier et les réglages du système.
pub fn connect(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let logic = window.global::<Logic>();
    let os = system::mode() == Mode::Os;
    state.set_os(os);
    // Un appareil au mur n'a que son écran ; ALBERTOS_KEYBOARD l'essaie sur un PC.
    state.set_keyboard(os || std::env::var_os("ALBERTOS_KEYBOARD").is_some());
    if !control.config().welcomed {
        state.set_page(Page::Welcome);
        state.set_welcome_step(WelcomeStep::Language);
        state.set_welcome_done(true);
    }
    window.global::<Keys>().on_pressed({
        let window = window.as_weak();
        move |text| {
            if let Some(window) = window.upgrade() {
                // Écrire, c'est être là : la page ne doit pas se fermer.
                window.global::<Logic>().invoke_touched();
                let window = window.window();
                window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                window.dispatch_event(WindowEvent::KeyReleased { text });
            }
        }
    });
    logic.on_prepare_address({
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            if let Some(window) = window.upgrade() {
                show_address(&window, &control);
            }
        }
    });
    logic.on_finish_welcome({
        let (window, control) = (window.as_weak(), control.clone());
        move || {
            if let Err(error) = control.change(|config| config.welcomed = true) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                window.global::<State>().set_page(Page::Home);
            }
        }
    });
    connect_name(window, control);
    connect_language(window, control);
    connect_wifi(window, control);
    connect_clock(window, control);
    show_wifi(window);
    show_clock(window, control);
}

fn connect_name(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_host_of(|name| format!("{}.local", host_name(&name)).into());
    logic.on_name_device({
        let (window, control) = (window.as_weak(), control.clone());
        move |name| {
            let name = match name.trim() {
                "" => Config::default().name,
                name => name.chars().take(NAME).collect(),
            };
            if let Err(error) = control.change(|config| config.name = name) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show_name(&window, &control);
            }
        }
    });
    if system::mode() == Mode::Os {
        // Le service dit alors à quel nom l'appareil répond vraiment.
        let host = host_name(&control.config().name);
        drop(Helper::default().ask("hostname", &[("name", &host)]));
    }
    show_name(window, control);
}

/// Relit le nom annoncé : un autre appareil du même nom a pu s'allumer depuis.
pub fn check_name() {
    // Sur un ordinateur, il n'y a rien à relire.
    drop(Helper::default().ask("hostname-status", &[]));
}

/// Montre le nom, et l'adresse à laquelle l'appareil répond.
fn show_name(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let name = control.config().name;
    let host = host_name(&name);
    let report = Helper::default().read("hostname");
    let announced = report.get("shown");
    let renamed = report.get("name") == host && !announced.is_empty() && announced != host;
    let shown = if renamed { announced } else { &host };
    state.set_device_host(format!("{shown}.local").into());
    state.set_device_renamed(renamed);
    state.set_device_name(name.into());
}

fn connect_language(window: &MainWindow, control: &Control) {
    show_language(window, control);
    window.global::<Logic>().on_choose_language({
        let (window, control) = (window.as_weak(), control.clone());
        move |index| {
            let language = usize::try_from(index).ok();
            let Some(language) = language.and_then(|index| Language::all().nth(index)) else {
                return;
            };
            if let Err(error) = control.choose_language(language.code()) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show_language(&window, &control);
            }
        }
    });
}

/// Montre `code` comme langue choisie.
pub fn mark_language(window: &MainWindow, code: &str) {
    let state = window.global::<State>();
    let place = Language::all().position(|language| language.code() == code);
    let place = place.and_then(|place| i32::try_from(place).ok());
    state.set_language_index(place.unwrap_or(-1));
    state.set_language(code.into());
}

/// Coche la langue en vigueur ; aucune si elle ne vaut que pour la voix.
pub fn show_language(window: &MainWindow, control: &Control) {
    mark_language(window, &control.config().language);
}

fn connect_wifi(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_scan_wifi({
        let window = window.as_weak();
        move || {
            // Sans service, la page dit déjà que le Wi-Fi ne se règle pas ici.
            drop(Helper::default().ask("wifi-scan", &[]));
            if let Some(window) = window.upgrade() {
                show_wifi(&window);
            }
        }
    });
    logic.on_join_wifi({
        let (window, control) = (window.as_weak(), control.clone());
        move |network, password| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let state = window.global::<State>();
            let mut fields = vec![
                ("path", network.path.as_str()),
                ("name", network.name.as_str()),
            ];
            let written = wifi::passphrase(&password);
            if !password.is_empty() {
                let Some(written) = &written else {
                    state.set_wifi_step(WifiStep::Failed);
                    state.set_wifi_message(
                        tr!("Un mot de passe Wi-Fi a de 8 à 63 caractères, sans accent.").into(),
                    );
                    return;
                };
                fields.push(("passphrase", written));
            }
            state.set_wifi_step(WifiStep::Connecting);
            if let Err(error) = Helper::default().ask("wifi-join", &fields) {
                control.report(&error);
            }
        }
    });
}

fn connect_clock(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    logic.on_list_zones({
        let window = window.as_weak();
        move |region| {
            if let Some(window) = window.upgrade() {
                let cities = zones::cities(&region).into_iter().map(|(id, name)| Zone {
                    id: id.into(),
                    name: name.into(),
                });
                window.global::<State>().set_zones(list(cities));
            }
        }
    });
    let changed = |control: &Control, window: &slint::Weak<MainWindow>, result| {
        if let Err(error) = result {
            control.report(&error);
        }
        if let Some(window) = window.upgrade() {
            show_clock(&window, control);
        }
    };
    logic.on_choose_zone({
        let (window, control) = (window.as_weak(), control.clone());
        move |id| {
            let result = control.change(|config| config.clock.zone = id.to_string());
            changed(&control, &window, result);
        }
    });
    logic.on_clock_automatic({
        let (window, control) = (window.as_weak(), control.clone());
        move |on| {
            let result = control.change(|config| config.clock.automatic = on);
            changed(&control, &window, result);
        }
    });
    logic.on_move_clock({
        let (window, control) = (window.as_weak(), control.clone());
        // Des touchers rapprochés s'ajoutent, sans attendre que l'horloge suive.
        let pending: Cell<Option<(jiff::Timestamp, Instant)>> = Cell::new(None);
        move |part, by| {
            let now = clock::now();
            let base = match pending.get() {
                Some((time, asked)) if asked.elapsed() < SETTLE => {
                    time.to_zoned_datetime(now.time_zone().clone())
                }
                _ => now,
            };
            let Some(time) = moved(&base, part, by) else {
                return;
            };
            pending.set(Some((time.timestamp(), Instant::now())));
            let seconds = time.timestamp().as_second().to_string();
            let result = Helper::default().ask("clock", &[("automatic", "no"), ("time", &seconds)]);
            if let Err(error) = result {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show_parts(&window, &time);
            }
        }
    });
}

/// Propose les langues de l'écran et les régions du choix de fuseau.
pub fn offer_choices(window: &MainWindow) {
    let state = window.global::<State>();
    state.set_languages(list(
        Language::all().map(|language| SharedString::from(language.name())),
    ));
    state.set_zone_regions(list(zones::regions().map(SharedString::from)));
}

/// Avance ou recule une partie de la date : année, mois, jour, heure ou minute.
fn moved(time: &ZonedDateTime, part: i32, by: i32) -> Option<ZonedDateTime> {
    let span = Span::new();
    let span = match part {
        0 => span.try_years(by),
        1 => span.try_months(by),
        2 => span.try_days(by),
        3 => span.try_hours(by),
        _ => span.try_minutes(by),
    };
    let time = time.checked_add(span.ok()?).ok()?;
    // Hors de ces bornes, plus aucun certificat ne serait valable.
    (2025..2100).contains(&time.year()).then_some(time)
}

/// Rafraîchit ce qui change seul ; à appeler chaque seconde.
pub fn refresh(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let (page, section) = (state.get_page(), state.get_section());
    let settings = page == Page::Settings;
    if page == Page::Welcome {
        state.set_welcome_done(is_done(control, state.get_welcome_step()));
        let here = control.household().here();
        state.set_admin_ready(here.is_some_and(|person| person.password));
    }
    if page == Page::Welcome || settings && section == Section::Network {
        show_wifi(window);
        show_name(window, control);
    }
    if page == Page::Welcome && state.get_welcome_step() == WelcomeStep::Finish {
        // L'adresse change si le câble n'est branché qu'à cette étape.
        let (address, _) = control.access();
        if state.get_admin_address() != address {
            show_address(window, control);
        }
    }
    if settings && section == Section::Time {
        show_clock(window, control);
    }
}

/// Vrai si l'étape n'attend plus rien, d'après ce que l'accueil des réglages réclamerait.
fn is_done(control: &Control, step: WelcomeStep) -> bool {
    let waiting = control.todo();
    let page = match step {
        WelcomeStep::Language => return true,
        WelcomeStep::Network => return system::is_connected(),
        WelcomeStep::Apps => return !Backend::modules(control).is_empty(),
        WelcomeStep::Finish => return waiting.is_empty(),
        // Son mot de passe se choisit à la dernière étape.
        WelcomeStep::Person => return !control.household().is_empty(),
        WelcomeStep::Home => "position",
        WelcomeStep::Model => "modele",
        WelcomeStep::Voice => "voix",
    };
    !waiting.iter().any(|todo| todo.page == page)
}

fn show_wifi(window: &MainWindow) {
    let state = window.global::<State>();
    state.set_connected(system::is_connected());
    state.set_wired(system::is_wired());
    let helper = Helper::default();
    let report = helper.read("wifi");
    let step = match report.get("step") {
        // Pas encore de réponse : la première recherche est en route.
        "" if helper.is_available() => WifiStep::Scanning,
        "" | "unavailable" => WifiStep::Unavailable,
        "scanning" => WifiStep::Scanning,
        "connecting" => WifiStep::Connecting,
        "failed" => WifiStep::Failed,
        _ => WifiStep::Idle,
    };
    state.set_wifi_step(step);
    state.set_wifi_message(translate(report.get("message")).into());
    let networks: Vec<WifiNetwork> = wifi::networks(&report)
        .into_iter()
        .map(|network| WifiNetwork {
            name: network.name.into(),
            path: network.path.into(),
            signal: network.signal,
            secured: network.secured,
            known: network.known,
            connected: network.connected,
        })
        .collect();
    // Remplacer une liste identique interromprait un toucher en cours.
    let shown = state.get_wifi();
    if !slint::Model::iter(&shown).eq(networks.iter().cloned()) {
        state.set_wifi(list(networks.into_iter()));
    }
}

fn show_clock(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let clock = control.config().clock;
    let now = clock::now();
    let zone = clock::zone_name();
    state.set_zone_name(zones::city(&zone).into());
    state.set_zone(zone.into());
    state.set_clock_automatic(clock.automatic);
    show_parts(window, &now);
}

fn show_parts(window: &MainWindow, time: &ZonedDateTime) {
    let parts = [
        time.year().to_string(),
        format!("{:02}", time.month()),
        format!("{:02}", time.day()),
        format!("{:02}", time.hour()),
        format!("{:02}", time.minute()),
    ];
    window
        .global::<State>()
        .set_clock_parts(list(parts.into_iter().map(SharedString::from)));
}

/// Montre `address` en texte et en code QR.
pub fn show_pairing(window: &MainWindow, address: &str) {
    let state = window.global::<State>();
    state.set_admin_qr(qr(address).unwrap_or_default());
    state.set_admin_address(address.into());
}

/// Montre l'adresse de l'administration, en texte et en code QR.
pub fn show_address(window: &MainWindow, control: &Control) {
    let state = window.global::<State>();
    let (address, code) = control.access();
    show_pairing(window, &address);
    state.set_admin_code(code.into());
    state.set_admin_fingerprint(control.fingerprint().into());
}

/// Dessine `text` en code QR.
pub(crate) fn qr(text: &str) -> Option<Image> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let side = code.size() + 2 * QUIET;
    let mut pixels =
        SharedPixelBuffer::<Rgb8Pixel>::new(u32::try_from(side).ok()?, u32::try_from(side).ok()?);
    let places = (0..side).flat_map(|y| (0..side).map(move |x| (x, y)));
    for (pixel, (x, y)) in pixels.make_mut_slice().iter_mut().zip(places) {
        // Hors du code, `get_module` répond « clair » : c'est la marge.
        let shade = if code.get_module(x - QUIET, y - QUIET) {
            0
        } else {
            255
        };
        *pixel = Rgb8Pixel::new(shade, shade, shade);
    }
    Some(Image::from_rgb8(pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regle_l_horloge_sans_sortir_du_calendrier() {
        let time: ZonedDateTime = "2027-01-31T10:00[America/Toronto]".parse().unwrap();
        let month = moved(&time, 1, 1).unwrap();
        assert_eq!((month.month(), month.day()), (2, 28));
        assert_eq!(moved(&time, 4, -1).unwrap().hour(), 9);
        assert!(moved(&time, 0, 100).is_none());
    }

    #[test]
    fn dessine_un_code_avec_sa_marge() {
        let image = qr("https://192.168.1.42:8080").unwrap();
        assert!(image.size().width > 25);
        let pixels = image.to_rgb8().unwrap();
        assert_eq!(pixels.as_slice()[0].r, 255);
    }
}
