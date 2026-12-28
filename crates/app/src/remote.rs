//! Boutons d'une enceinte ou d'un casque Bluetooth : pause, suivant, précédent.
//!
//! `bluetoothd` en fait un petit clavier, que le noyau montre dans `/dev/input`. Seuls ces
//! claviers-là sont lus, jamais un vrai.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use albertos_core::media::Order;
use albertos_i18n::tr;
use albertos_media::player::Player;

/// Attente entre deux regards sur les claviers branchés.
const LOOK: Duration = Duration::from_secs(3);
/// Fin du nom que `bluetoothd` donne à ces claviers.
const NAMED: &str = "(AVRCP)";
/// Un événement du noyau, sur 64 bits : une date de 16 octets, une sorte, un code, une valeur.
const EVENT: usize = 24;
/// Sorte des touches.
const KEY: u16 = 1;

/// Suit ces boutons tant que le programme tourne.
pub fn follow(player: Player) {
    std::thread::spawn(move || {
        let mut known = HashSet::new();
        loop {
            let found = keyboards(Path::new("/sys/class/input"));
            for name in found.difference(&known) {
                let (player, name) = (player.clone(), name.clone());
                std::thread::spawn(move || read(&player, &name));
            }
            // Débranché puis relié, il peut reprendre le même numéro.
            known = found;
            std::thread::sleep(LOOK);
        }
    });
}

fn keyboards(folder: &Path) -> HashSet<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    names
        .filter(|name| name.starts_with("event"))
        .filter(|name| {
            let called = fs::read_to_string(folder.join(name).join("device/name"));
            called.is_ok_and(|called| called.trim_end().ends_with(NAMED))
        })
        .collect()
}

/// Lit un clavier jusqu'à ce qu'il parte.
fn read(player: &Player, name: &str) {
    let mut file = match File::open(Path::new("/dev/input").join(name)) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(%error, "{}", tr!("boutons Bluetooth illisibles"));
            return;
        }
    };
    let mut event = [0; EVENT];
    while file.read_exact(&mut event).is_ok() {
        if let Some(order) = order(&event) {
            player.order_sound(order);
        }
    }
}

/// Ce que demande une touche au moment où elle s'enfonce.
fn order(event: &[u8; EVENT]) -> Option<Order> {
    let short = |at: usize| u16::from_ne_bytes([event[at], event[at + 1]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    if short(16) != KEY || value != 1 {
        return None;
    }
    // Les numéros de `linux/input-event-codes.h`.
    Some(match short(18) {
        163 => Order::Next,
        164 => Order::Toggle,
        165 => Order::Previous,
        166 | 201 => Order::Pause,
        200 | 207 => Order::Resume,
        _ => return None,
    })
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
        assert_eq!(order(&event(1, 163, 1)), Some(Order::Next));
        assert_eq!(order(&event(1, 201, 1)), Some(Order::Pause));
        assert_eq!(order(&event(1, 200, 1)), Some(Order::Resume));
        assert_eq!(order(&event(1, 163, 0)), None, "relâchée");
        assert_eq!(order(&event(0, 163, 1)), None, "autre chose qu'une touche");
        assert_eq!(order(&event(1, 30, 1)), None, "une lettre");
    }

    #[test]
    fn ne_lit_que_les_claviers_de_bluetoothd() {
        let folder = tempfile::tempdir().unwrap();
        for (name, called) in [
            ("event3", "Enceinte (AVRCP)\n"),
            ("event4", "Clavier USB\n"),
            ("input9", "Enceinte (AVRCP)\n"),
        ] {
            let device = folder.path().join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("name"), called).unwrap();
        }
        assert_eq!(
            keyboards(folder.path()),
            HashSet::from(["event3".to_owned()])
        );
    }
}
