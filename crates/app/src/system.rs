//! Ce que l'appareil dit de lui-même : version, matériel et réseau.
//!
//! Tout est lu dans `/proc` et `/sys` au moment de l'affichage. Une information
//! absente est simplement omise.

use std::fs;
use std::net::IpAddr;
use std::path::Path;

use albertos_admin::device::{Fact, Facts, Mode};
use albertos_core::config::data_folder;
use albertos_host::Contract;
use albertos_i18n::tr;

fn read(path: impl AsRef<Path>) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    // Le modèle d'un Raspberry Pi se termine par un octet nul.
    let text = text.trim_matches(|letter: char| letter.is_whitespace() || letter == '\0');
    (!text.is_empty()).then(|| text.to_owned())
}

/// Fichier que seule l'image contient.
const IMAGE: &str = "/etc/albertos-version";

/// Application sur un ordinateur, ou système complet dans l'image.
///
/// `ALBERTOS_MODE`, `app` ou `os`, force le choix pour un essai.
#[must_use]
pub fn mode() -> Mode {
    let forced = std::env::var("ALBERTOS_MODE").ok();
    choose_mode(forced.as_deref(), Path::new(IMAGE).exists())
}

fn choose_mode(forced: Option<&str>, image: bool) -> Mode {
    match forced {
        Some("app") => Mode::App,
        Some("os") => Mode::Os,
        _ if image => Mode::Os,
        _ => Mode::App,
    }
}

/// Version de l'image, ou celle du programme hors de l'appareil.
#[must_use]
pub fn version() -> String {
    read(IMAGE).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned())
}

/// Version, matériel et état général.
#[must_use]
pub fn about() -> Vec<Facts> {
    let mut software = vec![
        (tr!("Version"), version()),
        (tr!("API des applications"), Contract::current().name),
    ];
    if mode() == Mode::App {
        // Le reste décrirait l'ordinateur, pas AlbertOS.
        software.push((tr!("Mode"), tr!("Application").to_owned()));
        software.push((tr!("Données"), data_folder().display().to_string()));
        return vec![Facts {
            title: tr!("Logiciel").to_owned(),
            facts: software,
        }];
    }
    software.push((tr!("Mode"), tr!("Système complet").to_owned()));
    let build = read("/etc/albertos-build");
    software.extend(build.map(|build| (tr!("Construction"), build)));
    if let Some(slot) = read("/proc/cmdline").as_deref().and_then(slot) {
        software.push((tr!("Emplacement"), slot));
    }
    let data = match read("/run/albertos-data").as_deref() {
        Some("tpm") => Some(tr!("Chiffrées, clé dans la puce TPM")),
        Some(_) => Some(tr!("Non chiffrées, pas de puce TPM")),
        None => None,
    };
    software.extend(data.map(|data| (tr!("Données"), data.to_owned())));
    if let Some(kernel) = read("/proc/sys/kernel/osrelease") {
        software.push((tr!("Noyau Linux"), kernel));
    }

    let mut hardware = Vec::new();
    let model = read("/proc/device-tree/model").or_else(|| read("/sys/class/dmi/id/product_name"));
    hardware.extend(model.map(|model| (tr!("Appareil"), model)));
    hardware.extend(read("/proc/cpuinfo").as_deref().and_then(processor));
    hardware.extend(read("/proc/meminfo").as_deref().and_then(memory));
    if let Some(degrees) = temperature() {
        hardware.push((tr!("Température"), degrees));
    }
    if let Some(uptime) = read("/proc/uptime").as_deref().and_then(uptime) {
        hardware.push((tr!("Allumé depuis"), uptime));
    }
    vec![
        Facts {
            title: tr!("Logiciel").to_owned(),
            facts: software,
        },
        Facts {
            title: tr!("Système").to_owned(),
            facts: hardware,
        },
    ]
}

/// Emplacement A ou B d'où l'appareil a démarré.
fn slot(command: &str) -> Option<String> {
    command
        .split_whitespace()
        .find_map(|word| word.strip_prefix("rauc.slot="))
        .map(str::to_owned)
}

fn processor(info: &str) -> Option<Fact> {
    let cores = info
        .lines()
        .filter(|line| line.starts_with("processor"))
        .count();
    let name = info
        .lines()
        .find_map(|line| line.strip_prefix("model name")?.split_once(':'))
        .map(|(_, name)| name.trim().to_owned());
    match (name, cores) {
        (_, 0) => None,
        (Some(name), cores) => Some((
            tr!("Processeur"),
            tr!("{name}, {cores} cœurs logiques", name, cores),
        )),
        (None, cores) => Some((tr!("Processeur"), tr!("{cores} cœurs logiques", cores))),
    }
}

fn memory(info: &str) -> Option<Fact> {
    let kilobytes = |name: &str| -> Option<u64> {
        let line = info.lines().find_map(|line| line.strip_prefix(name))?;
        line.trim_start_matches(':')
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let (total, free) = (kilobytes("MemTotal")?, kilobytes("MemAvailable")?);
    let used = total.saturating_sub(free) / 1_024;
    Some((
        tr!("Mémoire"),
        tr!(
            "{used} Mo utilisés sur {total} Mo",
            used,
            total = total / 1_024
        ),
    ))
}

fn uptime(text: &str) -> Option<String> {
    let seconds: u64 = text.split('.').next()?.parse().ok()?;
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    Some(match (days, hours) {
        (0, 0) => tr!("{minutes} min", minutes),
        (0, _) => tr!(
            "{hours} h {minutes}",
            hours,
            minutes = format_args!("{minutes:02}")
        ),
        (1, _) => tr!("1 jour, {hours} h", hours),
        _ => tr!("{days} jours, {hours} h", days, hours),
    })
}

fn temperature() -> Option<String> {
    let zones = fs::read_dir("/sys/class/thermal").ok()?;
    let hottest = zones
        .flatten()
        .filter_map(|zone| read(zone.path().join("temp"))?.parse::<i32>().ok())
        .max()?;
    Some(format!("{} °C", hottest / 1_000))
}

/// Connexions actives, leurs adresses, la passerelle et les serveurs de noms.
#[must_use]
pub fn network() -> Vec<Facts> {
    let mut groups: Vec<Facts> = Vec::new();
    let addresses = if_addrs::get_if_addrs().unwrap_or_default();
    let mut names: Vec<String> = fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        // Une carte réelle a un lien vers son matériel, un pont de conteneurs non.
        .filter(|name| {
            Path::new("/sys/class/net")
                .join(name)
                .join("device")
                .exists()
        })
        .collect();
    names.sort();
    for name in names {
        let folder = Path::new("/sys/class/net").join(&name);
        let wireless = folder.join("wireless").exists() || folder.join("phy80211").exists();
        let up = read(folder.join("operstate")).is_some_and(|state| state == "up");
        let mut facts = vec![(
            tr!("État"),
            if up {
                tr!("Connecté")
            } else {
                tr!("Non connecté")
            }
            .to_owned(),
        )];
        let mine = addresses.iter().filter(|address| address.name == name);
        for address in mine {
            match address.ip() {
                IpAddr::V4(ip) => facts.push((tr!("Adresse IPv4"), ip.to_string())),
                // Les adresses de lien ne servent pas à joindre l'appareil.
                IpAddr::V6(ip) if !ip.is_unicast_link_local() => {
                    facts.push((tr!("Adresse IPv6"), ip.to_string()));
                }
                IpAddr::V6(_) => {}
            }
        }
        facts.extend(read(folder.join("address")).map(|mac| (tr!("Adresse MAC"), mac)));
        let kind = if wireless { "Wi-Fi" } else { tr!("Câble") };
        groups.push(Facts {
            title: format!("{kind} ({name})"),
            facts,
        });
    }

    let mut common = Vec::new();
    if let Some(host) = read("/proc/sys/kernel/hostname") {
        common.push((tr!("Nom sur le réseau"), format!("{host}.local")));
    }
    if let Some(gateway) = read("/proc/net/route").as_deref().and_then(gateway) {
        common.push((tr!("Passerelle"), gateway));
    }
    let servers = read("/run/systemd/resolve/resolv.conf").or_else(|| read("/etc/resolv.conf"));
    let servers: Vec<String> = servers
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|line| line.strip_prefix("nameserver "))
        .map(|server| server.trim().to_owned())
        .collect();
    if !servers.is_empty() {
        common.push((tr!("Serveurs de noms"), servers.join(", ")));
    }
    groups.push(Facts {
        title: tr!("Réseau local").to_owned(),
        facts: common,
    });
    groups
}

/// Vrai si un réseau mène ailleurs que sur l'appareil.
#[must_use]
pub fn is_connected() -> bool {
    read("/proc/net/route")
        .as_deref()
        .and_then(gateway)
        .is_some()
}

/// Vrai si un câble mène ailleurs que sur l'appareil.
#[must_use]
pub fn is_wired() -> bool {
    read("/proc/net/route").is_some_and(|routes| {
        ways_out(&routes).any(|name| {
            let folder = Path::new("/sys/class/net").join(name);
            !folder.join("wireless").exists() && !folder.join("phy80211").exists()
        })
    })
}

/// Interfaces qui ont une passerelle.
fn ways_out(routes: &str) -> impl Iterator<Item = &str> {
    routes
        .lines()
        .skip(1)
        .filter(|line| gateway(&format!("\n{line}")).is_some())
        .filter_map(|line| line.split_whitespace().next())
}

/// Passerelle par défaut, écrite en hexadécimal petit-boutiste par le noyau.
fn gateway(routes: &str) -> Option<String> {
    routes.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace().skip(1);
        let (destination, gateway) = (fields.next()?, fields.next()?);
        let address = u32::from_str_radix(gateway, 16).ok()?;
        (destination == "00000000" && address != 0)
            .then(|| IpAddr::from(address.to_le_bytes()).to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnait_le_mode() {
        assert_eq!(choose_mode(None, false), Mode::App);
        assert_eq!(choose_mode(None, true), Mode::Os);
        assert_eq!(choose_mode(Some("app"), true), Mode::App);
        assert_eq!(choose_mode(Some("os"), false), Mode::Os);
        assert_eq!(choose_mode(Some("autre"), true), Mode::Os);
    }

    #[test]
    fn lit_les_formats_du_noyau() {
        let routes = "Iface\tDestination\tGateway\nens3\t0002000A\t00000000\n\
                      ens3\t00000000\t0202000A\t0003\n";
        assert_eq!(gateway(routes).as_deref(), Some("10.0.2.2"));
        assert_eq!(gateway("Iface\n"), None);
        assert_eq!(ways_out(routes).collect::<Vec<_>>(), ["ens3"]);
        let info = "MemTotal:  2048000 kB\nMemAvailable: 1024000 kB\n";
        assert_eq!(memory(info).unwrap().1, "1000 Mo utilisés sur 2000 Mo");
        assert_eq!(slot("ro rauc.slot=B quiet").as_deref(), Some("B"));
        assert_eq!(uptime("45.12 3").unwrap(), "0 min");
        assert_eq!(uptime("7500.0 3").unwrap(), "2 h 05");
        assert_eq!(uptime("200000.0 3").unwrap(), "2 jours, 7 h");
    }

    #[test]
    fn decrit_cette_machine() {
        assert!(about()[0].facts.iter().any(|(name, _)| *name == "Version"));
        assert_eq!(network().last().unwrap().title, "Réseau local");
    }
}
