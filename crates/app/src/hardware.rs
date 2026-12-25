//! Matériel, services et messages du système, pour la page de débogage.
//!
//! Tout est seulement lu, sans droit particulier. Une information absente est omise,
//! et les numéros de série ne sont jamais repris.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use albertos_admin::device::{Fact, Facts, Hardware, Load, Message, Peripheral, Service};
use albertos_i18n::tr;
use serde_json::Value;

use crate::helper::Helper;
use crate::wifi;

/// Messages gardés, les plus récents.
const MESSAGES: &str = "300";
/// Variable du BIOS, au nom fixé par la norme UEFI.
const SECURE_BOOT: &str =
    "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";
/// Secteurs du noyau, toujours comptés par 512 octets.
const SECTOR: u64 = 512;

fn read(path: impl AsRef<Path>) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Sortie d'un programme du système, vide s'il échoue.
fn output(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    output.map_or_else(
        |_| String::new(),
        |output| String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// Noms des entrées d'un dossier, triés.
fn names(folder: &str) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Pilote d'un périphérique, d'après son dossier dans `/sys`.
fn driver(device: &str) -> Option<String> {
    let link = fs::read_link(format!("{device}/driver")).ok()?;
    Some(link.file_name()?.to_string_lossy().into_owned())
}

fn yes_no(value: bool) -> String {
    if value { tr!("Oui") } else { tr!("Non") }.to_owned()
}

/// Taille lisible, en unités décimales comme sur l'emballage d'un disque.
fn size(bytes: u64) -> String {
    let megabytes = bytes / 1_000_000;
    match megabytes {
        0..10_000 => tr!("{megabytes} Mo", megabytes),
        _ => tr!("{gigabytes} Go", gigabytes = megabytes / 1_000),
    }
}

/// Description complète, pour la page de débogage. Interroge des programmes : à appeler
/// hors du fil de l'interface.
#[must_use]
pub fn hardware() -> Hardware {
    let devices = udev(&output("udevadm", &["info", "--export-db"]));
    let mut groups = vec![computer(), processor()];
    groups.extend(sound());
    groups.extend(graphics(&devices));
    groups.extend(disks(&devices));
    groups.extend(network());
    groups.retain(|group| !group.facts.is_empty());
    let services = [
        "list-units",
        "--type=service",
        "--all",
        "--no-pager",
        "--output=json",
    ];
    let messages = [
        "-b",
        "-p",
        "warning",
        "-n",
        MESSAGES,
        "-o",
        "json",
        "--no-pager",
    ];
    Hardware {
        groups,
        peripherals: peripherals(&devices),
        services: read_services(&output("systemctl", &services)),
        messages: read_messages(&output("journalctl", &messages)),
    }
}

/// Charge du moment, assez légère pour être relue sans cesse.
#[must_use]
pub fn load() -> Load {
    let cpu = read("/proc/cpuinfo").unwrap_or_default();
    let memory = read("/proc/meminfo").unwrap_or_default();
    let kilobytes = |name: &str| -> u64 {
        let line = memory.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|line| line.trim_start_matches(':').split_whitespace().next())
            .and_then(|value| value.parse().ok())
            .unwrap_or_default()
    };
    let (total, available) = (kilobytes("MemTotal"), kilobytes("MemAvailable"));
    Load {
        cores: cores(&read("/proc/stat").unwrap_or_default()),
        megahertz: cpu
            .lines()
            .filter_map(|line| line.strip_prefix("cpu MHz")?.split_once(':'))
            .filter_map(|(_, value)| value.trim().split('.').next()?.parse().ok())
            .collect(),
        memory_total: total,
        memory_used: total.saturating_sub(available),
        memory_cached: kilobytes("Cached"),
        temperatures: temperatures(),
    }
}

/// Temps occupé et temps total : l'ensemble, puis chaque cœur.
fn cores(stat: &str) -> Vec<(u64, u64)> {
    let lines = stat.lines().take_while(|line| line.starts_with("cpu"));
    lines
        .map(|line| {
            // Les deux derniers champs, le temps des machines invitées, sont déjà comptés.
            let ticks = line.split_whitespace().skip(1).take(8);
            let ticks: Vec<u64> = ticks.filter_map(|tick| tick.parse().ok()).collect();
            let total: u64 = ticks.iter().sum();
            // Inactif, ou en attente d'un disque.
            let idle: u64 = ticks.iter().skip(3).take(2).sum();
            (total - idle, total)
        })
        .collect()
}

fn temperatures() -> Vec<(String, i32)> {
    let folder = "/sys/class/thermal";
    let zones = names(folder).into_iter();
    zones
        .filter(|name| name.starts_with("thermal_zone"))
        .filter_map(|name| {
            let kind = read(format!("{folder}/{name}/type"))?;
            let degrees: i32 = read(format!("{folder}/{name}/temp"))?.parse().ok()?;
            Some((kind, degrees / 1_000))
        })
        // Une sonde absente ou en veille donne une valeur impossible.
        .filter(|(_, degrees)| (1..150).contains(degrees))
        .collect()
}

fn computer() -> Facts {
    let dmi = |name: &str| read(format!("/sys/class/dmi/id/{name}"));
    let mut facts: Vec<Fact> = Vec::new();
    facts.extend(dmi("sys_vendor").map(|vendor| (tr!("Fabricant"), vendor)));
    let model = dmi("product_name").or_else(|| read("/proc/device-tree/model"));
    facts.extend(model.map(|model| (tr!("Modèle"), model)));
    facts.extend(dmi("board_name").map(|board| (tr!("Carte mère"), board)));
    if let Some(version) = dmi("bios_version") {
        let date = dmi("bios_date").unwrap_or_default();
        facts.push((tr!("BIOS"), format!("{version} {date}").trim().to_owned()));
    }
    facts.push((
        tr!("Démarrage UEFI"),
        yes_no(Path::new("/sys/firmware/efi").exists()),
    ));
    // Quatre octets d'attributs, puis la valeur.
    if let Ok(state) = fs::read(SECURE_BOOT) {
        facts.push((tr!("Secure Boot"), yes_no(state.get(4) == Some(&1))));
    }
    facts.push((tr!("Puce TPM 2"), yes_no(Path::new("/dev/tpmrm0").exists())));
    facts.extend(read("/proc/sys/kernel/osrelease").map(|kernel| (tr!("Noyau Linux"), kernel)));
    facts.extend(read("/proc/cmdline").map(|line| (tr!("Options du noyau"), line)));
    Facts {
        title: tr!("Ordinateur").to_owned(),
        facts,
    }
}

fn processor() -> Facts {
    let info = read("/proc/cpuinfo").unwrap_or_default();
    let value = |name: &str| {
        let line = info.lines().find_map(|line| line.strip_prefix(name))?;
        Some(line.split_once(':')?.1.trim().to_owned())
    };
    let mut facts: Vec<Fact> = Vec::new();
    facts.extend(value("model name").map(|name| (tr!("Modèle"), name)));
    facts.extend(value("cpu cores").map(|count| (tr!("Cœurs"), count)));
    let logical = info.lines().filter(|line| line.starts_with("processor"));
    facts.push((tr!("Cœurs logiques"), logical.count().to_string()));
    facts.extend(value("microcode").map(|version| (tr!("Microcode"), version)));
    Facts {
        title: tr!("Processeur").to_owned(),
        facts,
    }
}

/// Une carte son par groupe, puis ce qui explique un micro intégré muet.
fn sound() -> Vec<Facts> {
    let pcm = read("/proc/asound/pcm").unwrap_or_default();
    let mut groups = Vec::new();
    let mut has_codec_microphone = false;
    for card in names("/proc/asound") {
        let Some(rank) = card.strip_prefix("card") else {
            continue;
        };
        let Ok(rank) = rank.parse::<u32>() else {
            continue;
        };
        let codecs: Vec<String> = names(&format!("/proc/asound/{card}"))
            .into_iter()
            .filter(|name| name.starts_with("codec"))
            .filter_map(|name| read(format!("/proc/asound/{card}/{name}")))
            .collect();
        has_codec_microphone |= codecs.iter().any(|codec| has_internal_microphone(codec));
        let mut facts: Vec<Fact> = Vec::new();
        let driver = driver(&format!("/sys/class/sound/{card}/device"));
        facts.extend(driver.map(|driver| (tr!("Pilote"), driver)));
        let chips = codecs
            .iter()
            .filter_map(|codec| codec.lines().next()?.strip_prefix("Codec: "));
        let chips = chips.collect::<Vec<_>>().join(", ");
        if !chips.is_empty() {
            facts.push((tr!("Puces"), chips));
        }
        let (outputs, inputs) = streams(&pcm, rank);
        facts.push((tr!("Sorties"), listed(&outputs)));
        facts.push((tr!("Entrées"), listed(&inputs)));
        let name = read(format!("/proc/asound/{card}/id")).unwrap_or(card);
        groups.push(Facts {
            title: tr!("Carte son {name}", name),
            facts,
        });
    }
    let has_digital_microphone = pcm
        .lines()
        .any(|line| line.contains("DMIC") && line.contains("capture"));
    groups.push(Facts {
        title: tr!("Micro intégré").to_owned(),
        facts: vec![
            (
                tr!("Détecté"),
                yes_no(has_digital_microphone || has_codec_microphone),
            ),
            (
                tr!("Relié à la puce audio Intel (DMIC)"),
                yes_no(has_digital_microphone),
            ),
            (
                tr!("Relié à la puce de la carte son"),
                yes_no(has_codec_microphone),
            ),
            (
                tr!("Table NHLT dans le BIOS"),
                yes_no(Path::new("/sys/firmware/acpi/tables/NHLT").exists()),
            ),
        ],
    });
    groups
}

fn listed(items: &[String]) -> String {
    if items.is_empty() {
        tr!("Aucune").to_owned()
    } else {
        items.join(", ")
    }
}

/// Vrai si la puce déclare un micro soudé, et non une prise.
fn has_internal_microphone(codec: &str) -> bool {
    codec.lines().any(|line| line.contains("[Fixed] Mic"))
}

/// Sorties et entrées d'une carte, d'après des lignes comme
/// « 00-03: HDMI 0 : HDMI 0 : playback 1 ».
fn streams(pcm: &str, card: u32) -> (Vec<String>, Vec<String>) {
    let mut found = (Vec::new(), Vec::new());
    for line in pcm.lines() {
        let Some((place, about)) = line.split_once(':') else {
            continue;
        };
        let rank = place.split('-').next().and_then(|rank| rank.parse().ok());
        if rank != Some(card) {
            continue;
        }
        let name = about.split(" : ").next().unwrap_or_default().trim();
        if about.contains("playback") {
            found.0.push(name.to_owned());
        }
        if about.contains("capture") {
            found.1.push(name.to_owned());
        }
    }
    found
}

type Properties = BTreeMap<String, String>;

/// Propriétés de chaque périphérique, telles que `udevadm` les exporte.
fn udev(export: &str) -> Vec<Properties> {
    let blocks = export.split("\n\n");
    blocks
        .map(|block| {
            let lines = block.lines().filter_map(|line| line.strip_prefix("E: "));
            lines
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        })
        .collect()
}

fn property(device: &Properties, names: &[&str]) -> String {
    let found = names.iter().find_map(|name| device.get(*name));
    // Les noms donnés par le matériel remplacent les espaces par des soulignés.
    found.map_or_else(String::new, |value| {
        let value = value.replace("\\x20", " ").replace('_', " ");
        value.trim().to_owned()
    })
}

fn is(device: &Properties, subsystem: &str, kind: &str) -> bool {
    let has = |key: &str, wanted: &str| device.get(key).is_some_and(|value| value == wanted);
    has("SUBSYSTEM", subsystem) && (kind.is_empty() || has("DEVTYPE", kind))
}

fn peripherals(devices: &[Properties]) -> Vec<Peripheral> {
    let mut found: Vec<Peripheral> = devices
        .iter()
        .filter_map(|device| {
            let vendor = property(device, &["ID_VENDOR_FROM_DATABASE", "ID_VENDOR"]);
            let model = property(device, &["ID_MODEL_FROM_DATABASE", "ID_MODEL"]);
            let name = format!("{vendor} {model}").trim().to_owned();
            let driver = device.get("DRIVER").cloned().unwrap_or_default();
            if is(device, "pci", "") {
                Some(Peripheral {
                    bus: "PCI",
                    place: device.get("PCI_SLOT_NAME").cloned().unwrap_or_default(),
                    id: device.get("PCI_ID").cloned().unwrap_or_default(),
                    kind: property(
                        device,
                        &[
                            "ID_PCI_SUBCLASS_FROM_DATABASE",
                            "ID_PCI_CLASS_FROM_DATABASE",
                        ],
                    ),
                    name,
                    driver,
                })
            } else if is(device, "usb", "usb_device") {
                let id = |key: &str| device.get(key).cloned().unwrap_or_default();
                Some(Peripheral {
                    bus: "USB",
                    place: format!("{}-{}", id("BUSNUM"), id("DEVNUM")),
                    id: format!("{}:{}", id("ID_VENDOR_ID"), id("ID_MODEL_ID")),
                    kind: String::new(),
                    name,
                    driver: usb_drivers(device),
                })
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|left, right| (left.bus, &left.place).cmp(&(right.bus, &right.place)));
    found
}

/// Le pilote utile d'un périphérique USB est celui de ses interfaces.
fn usb_drivers(device: &Properties) -> String {
    let Some(path) = device.get("DEVPATH") else {
        return String::new();
    };
    let folder = format!("/sys{path}");
    let mut drivers: Vec<String> = names(&folder)
        .into_iter()
        .filter(|name| name.contains(':'))
        .filter_map(|name| driver(&format!("{folder}/{name}")))
        .collect();
    drivers.sort();
    drivers.dedup();
    drivers.join(", ")
}

fn graphics(devices: &[Properties]) -> Vec<Facts> {
    let folder = "/sys/class/drm";
    let entries = names(folder);
    let cards = entries
        .iter()
        .filter(|name| name.starts_with("card") && !name.contains('-'));
    cards
        .map(|card| {
            let device = format!("{folder}/{card}/device");
            let place = fs::canonicalize(&device).ok();
            let place = place
                .as_deref()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned());
            let pci = devices
                .iter()
                .find(|device| place.is_some() && device.get("PCI_SLOT_NAME") == place.as_ref());
            let mut facts: Vec<Fact> = Vec::new();
            if let Some(pci) = pci {
                let name = property(pci, &["ID_MODEL_FROM_DATABASE", "PCI_ID"]);
                facts.push((tr!("Modèle"), name));
            }
            facts.extend(driver(&device).map(|driver| (tr!("Pilote"), driver)));
            for connector in entries
                .iter()
                .filter(|name| name.starts_with(&format!("{card}-")))
            {
                let about = |name: &str| read(format!("{folder}/{connector}/{name}"));
                if about("status").as_deref() == Some("connected") {
                    let mode = about("modes").unwrap_or_default();
                    let mode = mode.lines().next().unwrap_or_default().replace('x', " × ");
                    let name = &connector[card.len() + 1..];
                    facts.push((tr!("Écran branché"), format!("{name}, {mode}")));
                }
            }
            Facts {
                title: tr!("Graphique ({card})", card),
                facts,
            }
        })
        .collect()
}

fn disks(devices: &[Properties]) -> Vec<Facts> {
    let mounts = mounts(&output("df", &["-P", "-k"]));
    let volumes: Vec<&Properties> = devices
        .iter()
        .filter(|device| is(device, "block", "disk") || is(device, "block", "partition"))
        .collect();
    let node = |device: &Properties| -> String {
        let name = device.get("DEVNAME").map(String::as_str);
        name.unwrap_or_default()
            .trim_start_matches("/dev/")
            .to_owned()
    };
    let bytes = |name: &str| -> u64 {
        let sectors = read(format!("/sys/class/block/{name}/size"));
        let sectors: Option<u64> = sectors.and_then(|text| text.parse().ok());
        sectors.unwrap_or_default() * SECTOR
    };
    volumes
        .iter()
        .filter(|device| is(device, "block", "disk"))
        .filter_map(|disk| {
            let name = node(disk);
            // Images montées et mémoire : pas du matériel.
            if ["loop", "ram", "zram", "dm-"]
                .iter()
                .any(|kind| name.starts_with(kind))
                || bytes(&name) == 0
            {
                return None;
            }
            let mut facts: Vec<Fact> = vec![
                (tr!("Modèle"), property(disk, &["ID_MODEL"])),
                (tr!("Taille"), size(bytes(&name))),
            ];
            let path = disk.get("DEVPATH")?;
            let bus = property(disk, &["ID_BUS"]);
            // Un boîtier USB se présente souvent comme un disque SCSI ou SATA.
            let bus = if path.contains("/usb") {
                "USB".to_owned()
            } else if name.starts_with("nvme") {
                "NVMe".to_owned()
            } else {
                bus.to_uppercase()
            };
            facts.push((tr!("Branchement"), bus));
            for part in volumes.iter().filter(|part| {
                is(part, "block", "partition")
                    && part
                        .get("DEVPATH")
                        .is_some_and(|inner| inner.starts_with(&format!("{path}/")))
            }) {
                let part_name = node(part);
                let label = property(part, &["ID_PART_ENTRY_NAME"]);
                let kind = property(part, &["ID_FS_TYPE"]);
                let used = mounts.get(&part_name).cloned();
                let about = [part_name.clone(), label, kind, size(bytes(&part_name))];
                let about = about
                    .into_iter()
                    .chain(used)
                    .filter(|text| !text.is_empty());
                facts.push((tr!("Partition"), about.collect::<Vec<_>>().join(", ")));
            }
            facts.retain(|(_, value)| !value.is_empty());
            Some(Facts {
                title: tr!("Disque {name}", name),
                facts,
            })
        })
        .chain(mounts.get("mapper/data").map(|used| Facts {
            title: tr!("Données chiffrées").to_owned(),
            facts: vec![(tr!("Espace"), used.clone())],
        }))
        .collect()
}

/// Espace utilisé de chaque volume monté, par nom sous `/dev`.
fn mounts(table: &str) -> BTreeMap<String, String> {
    let lines = table.lines().skip(1);
    lines
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?.strip_prefix("/dev/")?.to_owned();
            let total: u64 = fields.next()?.parse().ok()?;
            let used: u64 = fields.next()?.parse().ok()?;
            let used = tr!(
                "{used} utilisés sur {total}",
                used = size(used * 1_024),
                total = size(total * 1_024)
            );
            Some((name, used))
        })
        .collect()
}

fn network() -> Vec<Facts> {
    let folder = "/sys/class/net";
    let signal = wifi::networks(&Helper::default().read("wifi"))
        .into_iter()
        .find(|network| network.connected)
        .map(|network| network.signal);
    names(folder)
        .into_iter()
        .filter_map(|name| {
            let device = format!("{folder}/{name}/device");
            // Une vraie carte a un lien vers son matériel.
            if !Path::new(&device).exists() {
                return None;
            }
            let about = |file: &str| read(format!("{folder}/{name}/{file}"));
            let mut facts: Vec<Fact> = Vec::new();
            facts.extend(driver(&device).map(|driver| (tr!("Pilote"), driver)));
            facts.extend(about("operstate").map(|state| (tr!("État"), state)));
            // Vaut −1 sans câble.
            let speed = about("speed").and_then(|speed| speed.parse::<u32>().ok());
            facts.extend(speed.map(|speed| (tr!("Débit"), tr!("{speed} Mbit/s", speed))));
            let is_wireless = Path::new(&format!("{folder}/{name}/phy80211")).exists();
            if let Some(signal) = signal.filter(|_| is_wireless) {
                facts.push((tr!("Signal"), tr!("{signal} sur 4", signal)));
            }
            Some(Facts {
                title: tr!("Carte réseau {name}", name),
                facts,
            })
        })
        .collect()
}

/// Services de systemd, ceux en échec d'abord.
fn read_services(json: &str) -> Vec<Service> {
    let units: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let mut services: Vec<Service> = units
        .iter()
        .map(|unit| {
            let text = |key: &str| unit[key].as_str().unwrap_or_default().to_owned();
            Service {
                name: text("unit").trim_end_matches(".service").to_owned(),
                about: text("description"),
                active: text("active"),
                detail: text("sub"),
            }
        })
        .collect();
    services.sort_by_key(|service| service.active != "failed");
    services
}

/// Avertissements et erreurs depuis le démarrage, du plus récent au plus ancien.
fn read_messages(lines: &str) -> Vec<Message> {
    let entries = lines
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let mut messages: Vec<Message> = entries
        .filter_map(|entry| {
            let number = |key: &str| entry[key].as_str()?.parse::<u64>().ok();
            Some(Message {
                time: number("__REALTIME_TIMESTAMP")? / 1_000,
                // De 0 à 3, une erreur ; 4, un avertissement.
                failed: number("PRIORITY")? < 4,
                source: entry["SYSLOG_IDENTIFIER"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                text: without_addresses(entry["MESSAGE"].as_str()?),
            })
        })
        .collect();
    messages.reverse();
    messages
}

/// Cache les adresses MAC, qui suivent un appareil partout où on colle un rapport.
fn without_addresses(text: &str) -> String {
    let is_address = |part: &str| {
        part.len() == 17
            && part.bytes().enumerate().all(|(place, byte)| {
                if place % 3 == 2 {
                    byte == b':'
                } else {
                    byte.is_ascii_hexdigit()
                }
            })
    };
    text.split_inclusive(|letter: char| !letter.is_ascii_hexdigit() && letter != ':')
        .map(|part| {
            let word = part.trim_end_matches(|letter: char| !letter.is_ascii_hexdigit());
            if is_address(word) {
                part.replace(word, "xx:xx:xx:xx:xx:xx")
            } else {
                part.to_owned()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_cartes_son() {
        let pcm = "00-00: ALC3204 Analog : ALC3204 Analog : playback 1 : capture 1\n\
            00-03: HDMI 0 : HDMI 0 : playback 1\n01-00: USB Audio : USB Audio : capture 1\n";
        let (outputs, inputs) = streams(pcm, 0);
        assert_eq!(outputs, ["ALC3204 Analog", "HDMI 0"]);
        assert_eq!(inputs, ["ALC3204 Analog"]);
        assert_eq!(streams(pcm, 1).1, ["USB Audio"]);
        assert!(has_internal_microphone(
            "Codec: X\n  Pin Default 0x90a60130: [Fixed] Mic at Int N/A"
        ));
        assert!(!has_internal_microphone(
            "  Pin Default 0x04a11040: [Jack] Mic at Ext Right"
        ));
    }

    #[test]
    fn lit_les_peripheriques() {
        let export = "P: /devices/a\nE: SUBSYSTEM=pci\nE: DRIVER=i915\nE: PCI_ID=8086:9A49\n\
            E: PCI_SLOT_NAME=0000:00:02.0\nE: ID_VENDOR_FROM_DATABASE=Intel Corporation\n\
            E: ID_SERIAL_SHORT=SECRET\n\nP: /devices/b\nE: SUBSYSTEM=usb\n\
            E: DEVTYPE=usb_interface\n\nP: /devices/c\nE: SUBSYSTEM=usb\nE: DEVTYPE=usb_device\n\
            E: ID_VENDOR=Logitech\nE: ID_MODEL=USB\\x20Receiver\nE: BUSNUM=001\nE: DEVNUM=002\n";
        let found = peripherals(&udev(export));
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].bus, found[0].driver.as_str()), ("PCI", "i915"));
        assert_eq!(found[1].name, "Logitech USB Receiver");
        assert!(!format!("{found:?}").contains("SECRET"));
    }

    #[test]
    fn lit_la_charge_et_l_espace() {
        let stat = "cpu  10 0 10 70 10 0 0 0 5 0\ncpu0 1 0 1 8 0 0 0 0 0 0\nintr 5\n";
        assert_eq!(cores(stat), [(20, 100), (2, 10)]);
        let table = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
            /dev/sda4 1000000 500000 500000 50% /data\ntmpfs 1 1 1 1% /run\n";
        assert_eq!(mounts(table)["sda4"], "512 Mo utilisés sur 1024 Mo");
        assert_eq!(size(250_059_350_016), "250 Go");
    }

    #[test]
    fn lit_les_services_et_les_messages() {
        let units = r#"[{"unit":"a.service","active":"active","sub":"running","description":"A"},
            {"unit":"b.service","active":"failed","sub":"failed","description":"B"}]"#;
        let services = read_services(units);
        assert_eq!(
            (services[0].name.as_str(), services[1].name.as_str()),
            ("b", "a")
        );
        assert_eq!(read_services("rien"), []);
        let line = |priority: &str, text: &str| {
            format!(
                r#"{{"__REALTIME_TIMESTAMP":"1798156011163928","PRIORITY":"{priority}","SYSLOG_IDENTIFIER":"kernel","MESSAGE":"{text}"}}"#
            )
        };
        let text = format!(
            "{}\n{}\nabîmé\n",
            line("4", "ancien"),
            line("3", "lien 02:aB:00:00:01:00 perdu à 12:30:45")
        );
        let messages = read_messages(&text);
        assert_eq!(messages[0].text, "lien xx:xx:xx:xx:xx:xx perdu à 12:30:45");
        assert!(messages[0].failed && !messages[1].failed);
        assert_eq!(messages[0].time, 1_798_156_011_163);
    }

    #[test]
    fn decrit_cette_machine() {
        let found = hardware();
        assert!(found.groups.iter().any(|group| group.title == "Processeur"));
        let load = load();
        assert!(load.memory_used <= load.memory_total && load.cores.len() > 1);
    }
}
