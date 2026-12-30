//! Lien avec l'extérieur : dit à l'écran, et au journal, quand Internet ne répond plus.
//!
//! Une connexion s'ouvre puis se ferme, sans rien envoyer : chez le serveur des mises à jour
//! d'abord, déjà connu de l'appareil. Deux services de noms publics ne servent que s'il se tait,
//! pour ne pas prendre sa panne pour celle d'Internet.

use std::fs;
use std::time::Duration;

use albertos_admin::Backend;
use albertos_i18n::tr;
use albertos_ui::{Link, MainWindow, State};
use slint::{ComponentHandle, Weak};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};
use url::Url;

use crate::control::Control;

/// Services qui répondent partout, par leur nom : il faut aussi savoir le trouver.
const WITNESSES: [(&str, u16); 2] = [("one.one.one.one", 443), ("dns.quad9.net", 443)];
/// Attente d'une réponse.
const PATIENCE: Duration = Duration::from_secs(6);
/// Entre deux essais quand tout va bien, puis pendant une panne.
const CALM: Duration = Duration::from_mins(2);
const TROUBLE: Duration = Duration::from_secs(15);
/// Échecs de suite avant de le dire : un seul peut être un hasard.
const SURE: u8 = 2;

/// Vrai si une route mène hors du réseau, d'après les tables du noyau.
fn leads_out(v4: &str, v6: &str) -> bool {
    let fields = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let up = |flags: &str| u32::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 != 0);
    let zero = |text: &str| text.bytes().all(|byte| byte == b'0');
    v4.lines().skip(1).map(fields).any(|line| {
        let mask = line.get(7);
        line.get(1).is_some_and(|to| zero(to))
            && mask.is_some_and(|mask| zero(mask))
            && line.get(3).is_some_and(|flags| up(flags))
    }) || v6.lines().map(fields).any(|line| {
        line.first().is_some_and(|to| zero(to))
            && line.get(1).is_some_and(|size| zero(size))
            && line.get(8).is_some_and(|flags| up(flags))
            && line.last().is_some_and(|card| card != "lo")
    })
}

async fn answers(host: &str, port: u16) -> bool {
    let done = timeout(PATIENCE, TcpStream::connect((host, port))).await;
    done.is_ok_and(|stream| stream.is_ok())
}

async fn probe(control: &Control) -> Link {
    let read = |path| fs::read_to_string(path).unwrap_or_default();
    if !leads_out(&read("/proc/net/route"), &read("/proc/net/ipv6_route")) {
        return Link::None;
    }
    let own = Url::parse(&control.config().update.url).ok();
    let own = own.and_then(|url| Some((url.host_str()?.to_owned(), url.port_or_known_default()?)));
    if let Some((host, port)) = own
        && answers(&host, port).await
    {
        return Link::Good;
    }
    for (host, port) in WITNESSES {
        if answers(host, port).await {
            return Link::Good;
        }
    }
    Link::Local
}

/// Suit le lien tant que le programme tourne.
pub async fn follow(window: Weak<MainWindow>, control: Control) {
    let (mut shown, mut failures) = (Link::Good, 0_u8);
    let mut since = Instant::now();
    loop {
        let now = probe(&control).await;
        failures = if now == Link::Good {
            0
        } else {
            failures.saturating_add(1)
        };
        if now != shown && (now == Link::Good || failures >= SURE) {
            match now {
                Link::Good => tracing::info!(
                    secondes = since.elapsed().as_secs(),
                    "{}",
                    tr!("Internet répond de nouveau")
                ),
                Link::None => tracing::warn!("{}", tr!("aucun réseau")),
                Link::Local => {
                    tracing::warn!("{}", tr!("réseau présent, mais Internet ne répond pas"));
                }
            }
            if shown == Link::Good {
                since = Instant::now();
            }
            shown = now;
            let told = window.upgrade_in_event_loop(move |window| {
                window.global::<State>().set_link(now);
            });
            if told.is_err() {
                return;
            }
        }
        sleep(if now == Link::Good { CALM } else { TROUBLE }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnait_une_route_vers_l_exterieur() {
        let head = "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n";
        let local = "wlan0 0001A8C0 00000000 0001 0 0 0 00FFFFFF 0 0 0\n";
        let out = "wlan0 00000000 0101A8C0 0003 0 0 0 00000000 0 0 0\n";
        assert!(leads_out(&format!("{head}{out}{local}"), ""));
        assert!(!leads_out(&format!("{head}{local}"), ""));
        let zero = "0".repeat(32);
        let six = |card| format!("{zero} 00 {zero} 00 fe80 00000400 1 0 00000003 {card}\n");
        assert!(leads_out("", &six("wlan0")));
        assert!(!leads_out("", &six("lo")));
        assert!(!leads_out("", ""));
    }
}
