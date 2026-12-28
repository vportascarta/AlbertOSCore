//! Boutons d'une enceinte, d'un casque ou d'un micro de conférence : musique, volume, micro
//! coupé, et décrocher.
//!
//! Le noyau montre ces boutons comme de petits claviers, dans `/dev/input` : celui que
//! `bluetoothd` crée pour un appareil Bluetooth, et celui d'une carte son USB. Seuls
//! ceux-là sont lus, jamais un vrai clavier. « Décrocher » n'a pas de touche : il se lit
//! dans les messages bruts de l'appareil, `/dev/hidraw`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use albertos_admin::Backend;
use albertos_core::media::Order;
use albertos_core::volume::{Change, Target};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, Phase, State};
use slint::{ComponentHandle, Weak};

use crate::control::Control;
use crate::sound::show_volumes;

/// Attente entre deux regards sur ce qui est branché.
const LOOK: Duration = Duration::from_secs(3);
/// Fin du nom que `bluetoothd` donne à ses claviers.
const NAMED: &str = "(AVRCP)";
/// Un événement du noyau, sur 64 bits : une date de 16 octets, une sorte, un code, une valeur.
const EVENT: usize = 24;
/// Sorte des touches.
const KEY: u16 = 1;
/// Un appui sur « + » ou « − », en pour cent.
const STEP: i8 = 5;
/// Volume rendu après « muet », si l'on ne connaît pas celui d'avant.
const USUAL: u8 = 50;
/// « Décrocher », dans la page « téléphonie » de l'USB.
const HOOK: u32 = 0x000B_0020;
/// Certains envoient l'appui puis le relâchement, d'autres un état qui dure : un retour plus
/// rapide que ceci n'est qu'un doigt qui se lève.
const PULSE: Duration = Duration::from_millis(400);

/// Ce que demande un bouton.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Wish {
    Music(Order),
    Louder,
    Softer,
    /// Coupe le son, ou le rend.
    Mute,
    /// Coupe l'écoute du mot de réveil, ou la rend.
    Ears,
    /// Parler, ou arrêter.
    Hook,
}

/// De quoi répondre aux boutons.
#[derive(Clone)]
struct Desk {
    window: Weak<MainWindow>,
    control: Control,
    /// Volume d'avant « muet ».
    before: Arc<Mutex<Option<u8>>>,
}

/// Suit ces boutons tant que le programme tourne.
pub fn follow(window: &MainWindow, control: &Control) {
    let desk = Desk {
        window: window.as_weak(),
        control: control.clone(),
        before: Arc::default(),
    };
    std::thread::spawn(move || {
        let mut known = HashSet::new();
        loop {
            let mut found = keyboards(Path::new("/sys/class/input"));
            found.extend(phones(Path::new("/sys/class/hidraw")));
            for name in found.difference(&known) {
                let (desk, name) = (desk.clone(), name.clone());
                std::thread::spawn(move || desk.read(&name));
            }
            // Débranché puis relié, il peut reprendre le même numéro.
            known = found;
            std::thread::sleep(LOOK);
        }
    });
}

impl Desk {
    /// Lit un appareil jusqu'à ce qu'il parte.
    fn read(&self, name: &str) {
        let raw = name.starts_with("hidraw");
        let folder = Path::new(if raw { "/dev" } else { "/dev/input" });
        let mut file = match File::open(folder.join(name)) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(%error, name, "{}", tr!("boutons du haut-parleur illisibles"));
                return;
            }
        };
        tracing::info!(name, "{}", tr!("boutons du haut-parleur suivis"));
        if raw {
            let Some(place) = description(name).as_deref().and_then(hook) else {
                return;
            };
            let (mut message, mut state) = ([0; 256], Hook::default());
            while let Ok(length @ 1..) = file.read(&mut message) {
                let held = place.read(&message[..length]);
                if held.is_some_and(|held| state.press(held, Instant::now())) {
                    self.obey(Wish::Hook);
                }
            }
        } else {
            let mut event = [0; EVENT];
            while file.read_exact(&mut event).is_ok() {
                if let Some(wish) = wish(&event) {
                    self.obey(wish);
                }
            }
        }
    }

    fn obey(&self, wish: Wish) {
        let volume = |change| {
            if let Err(error) = self.control.set_volume(Target::General, change) {
                tracing::warn!(%error, "{}", tr!("volume non enregistré"));
            }
        };
        match wish {
            Wish::Music(order) => return self.control.studio().player.order_sound(order),
            Wish::Louder => volume(Change::By(STEP)),
            Wish::Softer => volume(Change::By(-STEP)),
            Wish::Mute => volume(Change::To(self.muted())),
            Wish::Ears | Wish::Hook => {}
        }
        let control = self.control.clone();
        // La fenêtre a pu se fermer : il n'y a alors plus rien à montrer.
        drop(self.window.upgrade_in_event_loop(move |window| {
            let (state, logic) = (window.global::<State>(), window.global::<Logic>());
            match wish {
                Wish::Ears => logic.invoke_pause_wake(!state.get_wake_paused()),
                // Comme le bouton de l'écran.
                Wish::Hook if matches!(state.get_phase(), Phase::Thinking | Phase::Speaking) => {
                    logic.invoke_stop();
                }
                Wish::Hook if state.get_voice() => logic.invoke_talk(),
                Wish::Hook => {}
                _ => show_volumes(&window, &control),
            }
        }));
    }

    /// Volume après un appui sur « muet » : rien, ou celui d'avant.
    fn muted(&self) -> u8 {
        let mut before = self.before.lock().unwrap_or_else(PoisonError::into_inner);
        match self.control.config().audio.volume(Target::General) {
            0 => before.take().unwrap_or(USUAL),
            level => {
                *before = Some(level);
                0
            }
        }
    }
}

/// Claviers de `bluetoothd` et des cartes son USB.
fn keyboards(folder: &Path) -> HashSet<String> {
    entries(folder, "event", |entry| {
        let called = fs::read_to_string(entry.join("device/name"));
        called.is_ok_and(|called| called.trim_end().ends_with(NAMED)) || is_sound(entry)
    })
}

/// Cartes son USB qui ont un bouton pour décrocher.
fn phones(folder: &Path) -> HashSet<String> {
    entries(folder, "hidraw", |entry| {
        let described = fs::read(entry.join("device/report_descriptor"));
        described.is_ok_and(|described| hook(&described).is_some()) && is_sound(entry)
    })
}

fn entries(folder: &Path, start: &str, keep: impl Fn(&Path) -> bool) -> HashSet<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    names
        .filter(|name| name.starts_with(start) && keep(&folder.join(name)))
        .collect()
}

/// Vrai si l'appareil USB de cette entrée est aussi une carte son.
fn is_sound(entry: &Path) -> bool {
    let Ok(path) = entry.join("device").canonicalize() else {
        return false;
    };
    let usb = path
        .ancestors()
        .find(|folder| folder.join("idVendor").exists());
    let parts = usb.and_then(|usb| fs::read_dir(usb).ok());
    parts.into_iter().flatten().flatten().any(|part| {
        let class = fs::read_to_string(part.path().join("bInterfaceClass"));
        class.is_ok_and(|class| class.trim() == "01")
    })
}

fn description(name: &str) -> Option<Vec<u8>> {
    let folder = Path::new("/sys/class/hidraw").join(name);
    fs::read(folder.join("device/report_descriptor")).ok()
}

/// Ce que demande une touche au moment où elle s'enfonce.
fn wish(event: &[u8; EVENT]) -> Option<Wish> {
    let short = |at: usize| u16::from_ne_bytes([event[at], event[at + 1]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    // 1, elle s'enfonce ; 2, elle est tenue.
    if short(16) != KEY || !matches!(value, 1 | 2) {
        return None;
    }
    // Les numéros de `linux/input-event-codes.h`.
    match short(18) {
        114 => return Some(Wish::Softer),
        115 => return Some(Wish::Louder),
        _ if value == 2 => return None,
        _ => {}
    }
    Some(match short(18) {
        113 => Wish::Mute,
        248 => Wish::Ears,
        163 => Wish::Music(Order::Next),
        164 => Wish::Music(Order::Toggle),
        165 => Wish::Music(Order::Previous),
        166 | 201 => Wish::Music(Order::Pause),
        200 | 207 => Wish::Music(Order::Resume),
        _ => return None,
    })
}

/// État de « décrocher ».
#[derive(Debug, Default)]
struct Hook {
    held: bool,
    changed: Option<Instant>,
}

impl Hook {
    /// Vrai si ce message est un nouvel appui.
    fn press(&mut self, held: bool, now: Instant) -> bool {
        if std::mem::replace(&mut self.held, held) == held {
            return false;
        }
        let quick = self
            .changed
            .is_some_and(|before| now.duration_since(before) < PULSE);
        self.changed = Some(now);
        !quick
    }
}

/// Où se trouve un bouton dans les messages de l'appareil.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    /// Numéro du message, écrit dans son premier octet ; absent s'il n'y en a qu'un.
    report: Option<u8>,
    bit: usize,
}

impl Spot {
    fn read(self, message: &[u8]) -> Option<bool> {
        let body = match self.report {
            Some(report) => message.strip_prefix(&[report])?,
            None => message,
        };
        Some(body.get(self.bit / 8)? >> (self.bit % 8) & 1 == 1)
    }
}

/// Cherche « décrocher » dans la description que l'appareil donne de ses messages, selon la
/// norme HID de l'USB.
fn hook(description: &[u8]) -> Option<Spot> {
    let (mut page, mut size, mut count, mut report) = (0, 0_usize, 0_usize, None);
    let mut usages: Vec<u32> = Vec::new();
    let mut lowest = 0;
    // Bits déjà décrits, pour chaque numéro de message.
    let mut used = [0_usize; 256];
    let mut rest = description;
    while let [head, after @ ..] = rest {
        let length = match head & 3 {
            3 => 4,
            length => usize::from(length),
        };
        let (data, after) = after.split_at_checked(length)?;
        rest = after;
        let value = data
            .iter()
            .rev()
            .fold(0, |value, byte| value << 8 | u32::from(*byte));
        let number = usize::try_from(value).ok()?;
        // Un usage sur quatre octets porte déjà sa page.
        let whole = if length == 4 {
            value
        } else {
            page << 16 | value
        };
        match head >> 2 {
            // Page, taille, numéro et nombre valent jusqu'au prochain.
            0b00_0001 => page = value,
            0b01_1101 => size = number,
            0b10_0001 => report = Some(u8::try_from(value).ok()?),
            0b10_0101 => count = number,
            0b00_0010 => usages.push(whole),
            0b00_0110 => lowest = whole,
            0b00_1010 => usages.extend((lowest..=whole).take(usize::from(u8::MAX))),
            // Des champs que l'appareil envoie.
            0b10_0000 => {
                let start = &mut used[usize::from(report.unwrap_or(0))];
                let place = usages.iter().position(|usage| *usage == HOOK);
                // Le bit 1 dit « un champ par bouton », et non une liste de numéros.
                if let Some(place) = place.filter(|place| value & 2 != 0 && *place < count) {
                    let bit = *start + place * size;
                    return Some(Spot { report, bit });
                }
                *start = start.checked_add(size.checked_mul(count)?)?;
                usages.clear();
            }
            // Autres champs, et débuts ou fins de groupe : leurs usages ne nous parlent pas.
            0b10_0100 | 0b10_1100 | 0b10_1000 | 0b11_0000 => usages.clear(),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u16, code: u16, value: i32) -> [u8; EVENT] {
        let mut event = [7; EVENT];
        event[16..18].copy_from_slice(&kind.to_ne_bytes());
        event[18..20].copy_from_slice(&code.to_ne_bytes());
        event[20..].copy_from_slice(&value.to_ne_bytes());
        event
    }

    #[test]
    fn comprend_les_boutons_d_une_enceinte() {
        let pressed = |code| wish(&event(1, code, 1));
        assert_eq!(pressed(163), Some(Wish::Music(Order::Next)));
        assert_eq!(pressed(201), Some(Wish::Music(Order::Pause)));
        assert_eq!(pressed(115), Some(Wish::Louder));
        assert_eq!(pressed(113), Some(Wish::Mute));
        assert_eq!(pressed(248), Some(Wish::Ears));
        assert_eq!(pressed(30), None, "une lettre");
        assert_eq!(wish(&event(1, 115, 2)), Some(Wish::Louder), "tenue");
        assert_eq!(
            wish(&event(1, 113, 2)),
            None,
            "tenue, elle ne compte qu'une fois"
        );
        assert_eq!(wish(&event(1, 163, 0)), None, "relâchée");
        assert_eq!(wish(&event(0, 163, 1)), None, "autre chose qu'une touche");
    }

    #[test]
    fn trouve_decrocher_dans_la_description() {
        // Volume et muet dans le message 1, puis téléphonie dans le message 2.
        let described = [
            0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x01, 0x15, 0x00, 0x25, 0x01, 0x09, 0xE9,
            0x09, 0xEA, 0x09, 0xE2, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, 0x95, 0x05, 0x81, 0x01,
            0xC0, 0x05, 0x0B, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x2F, 0x09, 0x20, 0x75,
            0x01, 0x95, 0x02, 0x81, 0x02, 0x95, 0x06, 0x81, 0x01, 0xC0,
        ];
        let place = hook(&described).unwrap();
        assert_eq!((place.report, place.bit), (Some(2), 1));
        assert_eq!(place.read(&[2, 0b10]), Some(true));
        assert_eq!(place.read(&[2, 0b01]), Some(false));
        assert_eq!(place.read(&[1, 0b10]), None, "un autre message");
        assert_eq!(place.read(&[2]), None, "un message coupé");
        assert_eq!(hook(&described[..28]), None);
        // Une description abîmée ne fait rien de pire.
        for end in 0..described.len() {
            hook(&described[..end]);
        }
        assert_eq!(
            hook(&[0x75, 0xFF, 0x97, 0xFF, 0xFF, 0xFF, 0xFF, 0x81, 0x02]),
            None
        );
    }

    #[test]
    fn un_appui_ne_compte_qu_une_fois() {
        let (mut state, start) = (Hook::default(), Instant::now());
        let at = |millis| start + Duration::from_millis(millis);
        // Un bouton qui revient tout de suite.
        assert!(state.press(true, at(0)));
        assert!(!state.press(true, at(20)));
        assert!(!state.press(false, at(90)));
        // Un état qui dure : décrocher, puis raccrocher.
        assert!(state.press(true, at(5_000)));
        assert!(state.press(false, at(9_000)));
    }

    #[test]
    fn ne_lit_que_les_boutons_du_son() {
        let folder = tempfile::tempdir().unwrap();
        let class = folder.path().join("class");
        // Une carte son et un clavier, chacun avec ses parties.
        for (usb, kind, name) in [("1-1", "01", "event3"), ("1-2", "03", "event4")] {
            let part = folder.path().join(usb).join("part0");
            fs::create_dir_all(&part).unwrap();
            fs::write(part.join("bInterfaceClass"), format!("{kind}\n")).unwrap();
            fs::write(folder.path().join(usb).join("idVendor"), "1234\n").unwrap();
            let input = folder.path().join(usb).join("part1/input");
            fs::create_dir_all(&input).unwrap();
            fs::write(input.join("name"), "Appareil USB\n").unwrap();
            fs::create_dir_all(class.join(name)).unwrap();
            std::os::unix::fs::symlink(input, class.join(name).join("device")).unwrap();
        }
        for (name, called) in [
            ("event5", "Enceinte (AVRCP)\n"),
            ("input9", "Autre (AVRCP)\n"),
        ] {
            let device = class.join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("name"), called).unwrap();
        }
        let found = ["event3", "event5"].map(str::to_owned);
        assert_eq!(keyboards(&class), HashSet::from(found));
    }
}
