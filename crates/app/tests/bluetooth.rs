//! Le Bluetooth devant un faux `BlueZ`, sur un bus D-Bus à part.
//!
//! `cargo test -p albertos --test bluetooth -- --ignored` ; demande `dbus-daemon`.

#![expect(
    clippy::unused_self,
    clippy::needless_pass_by_value,
    clippy::used_underscore_binding,
    reason = "les signatures sont celles de D-Bus"
)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use albertos::bluetooth::{Bluetooth, View};
use albertos_core::Error;
use albertos_core::database::Database;
use albertos_core::media::{Order, Playing, State};
use albertos_core::voice::{Lane, Speaker};
use albertos_media::catalog::{Catalog, Provider};
use albertos_media::decoder::Decoder;
use albertos_media::player::Player;
use albertos_media::shelf::Shelf;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};
use wyoming::AudioFormat;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, connection, interface};

const ADAPTER: &str = "/org/bluez/hci0";
const PHONE: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF";
const PLAYER: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/player0";

struct Mute;

#[async_trait::async_trait]
impl Speaker for Mute {
    async fn play(
        &self,
        _: Lane,
        mut audio: mpsc::Receiver<(AudioFormat, Vec<u8>)>,
    ) -> Result<(), Error> {
        while audio.recv().await.is_some() {}
        Ok(())
    }
}

/// Bus à part, arrêté avec l'essai.
struct Bus(Child, String);

impl Drop for Bus {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

fn bus() -> Bus {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    Bus(child, address.trim().to_owned())
}

type Said = Arc<Mutex<Vec<String>>>;

struct Adapter {
    powered: bool,
    discoverable: bool,
    alias: String,
    said: Said,
}

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.powered
    }
    #[zbus(property)]
    fn set_powered(&mut self, on: bool) {
        self.powered = on;
    }
    #[zbus(property)]
    fn discoverable(&self) -> bool {
        self.discoverable
    }
    #[zbus(property)]
    fn set_discoverable(&mut self, on: bool) {
        self.discoverable = on;
    }
    #[zbus(property)]
    fn pairable(&self) -> bool {
        self.discoverable
    }
    #[zbus(property)]
    fn set_pairable(&mut self, _on: bool) {}
    #[zbus(property)]
    fn discoverable_timeout(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn set_discoverable_timeout(&mut self, seconds: u32) {
        self.said.lock().unwrap().push(format!("visible {seconds}"));
    }
    #[zbus(property)]
    fn pairable_timeout(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn set_pairable_timeout(&mut self, _seconds: u32) {}
    #[zbus(property)]
    fn discovering(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        self.alias.clone()
    }
    #[zbus(property)]
    fn set_alias(&mut self, alias: String) {
        self.alias = alias;
    }
    fn remove_device(&self, device: ObjectPath<'_>) {
        self.said.lock().unwrap().push(format!("oublie {device}"));
    }
}

struct Phone {
    paired: bool,
    connected: bool,
    trusted: bool,
}

#[interface(name = "org.bluez.Device1")]
impl Phone {
    #[zbus(property)]
    fn alias(&self) -> String {
        "Pixel".to_owned()
    }
    #[zbus(property)]
    fn address(&self) -> String {
        "AA:BB:CC:DD:EE:FF".to_owned()
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        self.paired
    }
    #[zbus(property)]
    fn connected(&self) -> bool {
        self.connected
    }
    #[zbus(property)]
    fn trusted(&self) -> bool {
        self.trusted
    }
    #[zbus(property)]
    fn set_trusted(&mut self, trusted: bool) {
        self.trusted = trusted;
    }
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> Vec<String> {
        vec!["0000110a-0000-1000-8000-00805f9b34fb".to_owned()]
    }
}

struct Music {
    title: String,
    playing: bool,
    said: Said,
}

#[interface(name = "org.bluez.MediaPlayer1")]
impl Music {
    #[zbus(property)]
    fn status(&self) -> String {
        if self.playing { "playing" } else { "paused" }.to_owned()
    }
    #[zbus(property)]
    fn device(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(PHONE).unwrap()
    }
    #[zbus(property)]
    fn track(&self) -> HashMap<String, OwnedValue> {
        let text = |text: &str| Value::from(text.to_owned()).try_to_owned().unwrap();
        HashMap::from([
            ("Title".to_owned(), text(&self.title)),
            ("Artist".to_owned(), text("Miles Davis")),
        ])
    }
    fn play(&self) {
        self.said.lock().unwrap().push("joue".to_owned());
    }
    fn pause(&self) {
        self.said.lock().unwrap().push("pause".to_owned());
    }
    fn next(&self) {
        self.said.lock().unwrap().push("suivant".to_owned());
    }
}

/// Retient qui se présente comme agent, pour lui demander un code.
struct Manager(watch::Sender<Option<String>>);

#[interface(name = "org.bluez.AgentManager1")]
impl Manager {
    fn register_agent(
        &self,
        _agent: ObjectPath<'_>,
        ability: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        assert_eq!(ability, "DisplayYesNo");
        let sender = header.sender().map(ToString::to_string);
        self.0.send_replace(sender);
    }
    fn request_default_agent(&self, _agent: ObjectPath<'_>) {}
}

async fn seen(views: &mut watch::Receiver<View>, test: impl FnMut(&View) -> bool) -> View {
    let found = timeout(Duration::from_secs(5), views.wait_for(test)).await;
    found.expect("à temps").unwrap().clone()
}

async fn heard(
    playing: &mut watch::Receiver<Playing>,
    test: impl FnMut(&Playing) -> bool,
) -> Playing {
    let found = timeout(Duration::from_secs(5), playing.wait_for(test)).await;
    found.expect("à temps").unwrap().clone()
}

/// Demande à l'agent de confirmer `code`, comme `BlueZ` pendant une association.
async fn confirm(bluez: &Connection, agent: &str, code: u32) -> bool {
    let path = ObjectPath::try_from(PHONE).unwrap();
    let face = Some("org.bluez.Agent1");
    let (method, body) = ("RequestConfirmation", (path, code));
    let asked = bluez.call_method(Some(agent), "/albertos/agent", face, method, &body);
    asked.await.is_ok()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "demande dbus-daemon"]
#[expect(clippy::too_many_lines, reason = "une seule histoire, dans l'ordre")]
async fn un_telephone_s_associe_et_joue_ici() {
    let bus = bus();
    let said = Said::default();
    let (agents, mut agent) = watch::channel(None);
    let adapter = Adapter {
        powered: false,
        discoverable: false,
        alias: String::new(),
        said: Arc::clone(&said),
    };
    let phone = Phone {
        paired: false,
        connected: false,
        trusted: false,
    };
    let bluez = connection::Builder::address(bus.1.as_str())
        .unwrap()
        .name("org.bluez")
        .unwrap()
        .serve_at("/", zbus::fdo::ObjectManager)
        .unwrap()
        .serve_at(ADAPTER, adapter)
        .unwrap()
        .serve_at("/org/bluez", Manager(agents))
        .unwrap()
        .serve_at(PHONE, phone)
        .unwrap()
        .build()
        .await
        .unwrap();

    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::new(Database::open(&folder.path().join("history.db")).unwrap());
    let decoder = Decoder::new(folder.path().join("cameras.json"));
    let player = Player::new(decoder, Arc::new(Mute), shelf.clone());
    let catalog = Catalog::new(player.clone(), shelf);
    let bluetooth = Bluetooth::default();
    catalog.add(Arc::new(bluetooth.clone()));
    let mut views = bluetooth.watch();
    let ours = connection::Builder::address(bus.1.as_str()).unwrap();
    let ours = ours.build().await.unwrap();
    tokio::spawn(bluetooth.clone().run(ours, catalog.clone()));

    // Éteint au départ ; allumé, il prend le nom de l'appareil.
    let view = seen(&mut views, |view| view.available).await;
    assert!(!view.powered && view.devices.is_empty(), "{view:?}");
    bluetooth.show().await.unwrap_err();
    bluetooth.set(true, "Cuisine");
    seen(&mut views, |view| view.powered).await;
    let server = bluez.object_server();
    let hci = server.interface::<_, Adapter>(ADAPTER).await.unwrap();
    timeout(Duration::from_secs(5), async {
        while hci.get().await.alias != "Cuisine" {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    // Visible deux minutes, puis un code à confirmer : non, puis oui.
    bluetooth.show().await.unwrap();
    seen(&mut views, |view| view.visible).await;
    assert!(said.lock().unwrap().contains(&"visible 120".to_owned()));
    let agent = agent.wait_for(Option::is_some).await.unwrap().clone();
    let agent = agent.unwrap();
    for (answer, code) in [(false, 42), (true, 123_456)] {
        let ask = confirm(&bluez, &agent, code);
        let reply = async {
            let view = seen(&mut views, |view| view.asked.is_some()).await;
            let expected = ("Pixel".to_owned(), format!("{code:06}"));
            assert_eq!(view.asked.unwrap(), expected);
            bluetooth.answer(answer);
        };
        let (confirmed, ()) = tokio::join!(ask, reply);
        assert_eq!(confirmed, answer);
        seen(&mut views, |view| view.asked.is_none()).await;
    }

    // Associé et relié : il devient une source, et se reliera seul.
    let handset = server.interface::<_, Phone>(PHONE).await.unwrap();
    {
        let mut phone = handset.get_mut().await;
        (phone.paired, phone.connected) = (true, true);
        phone
            .paired_changed(handset.signal_emitter())
            .await
            .unwrap();
    };
    let view = seen(&mut views, |view| !view.devices.is_empty()).await;
    assert!(view.devices[0].connected && view.devices[0].sends);
    assert_eq!(bluetooth.shops()[0].title, "Pixel");
    timeout(Duration::from_secs(5), async {
        while !handset.get().await.trusted {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    // La musique lancée sur le téléphone s'ouvre ici, avec son titre.
    let music = Music {
        title: "So What".to_owned(),
        playing: true,
        said: Arc::clone(&said),
    };
    server.at(PLAYER, music).await.unwrap();
    let mut playing = player.watch();
    let now = heard(&mut playing, |playing| playing.sound.is_some()).await;
    let now = now.sound.unwrap();
    assert_eq!(
        (now.title.as_str(), now.subtitle.as_str()),
        ("So What", "Miles Davis")
    );
    assert!(now.has_next && now.has_previous && now.live);
    let song = server.interface::<_, Music>(PLAYER).await.unwrap();
    {
        let mut music = song.get_mut().await;
        "Blue in Green".clone_into(&mut music.title);
        music.track_changed(song.signal_emitter()).await.unwrap();
    };
    heard(&mut playing, |playing| {
        playing
            .sound
            .as_ref()
            .is_some_and(|now| now.title == "Blue in Green")
    })
    .await;

    // Les commandes vont au téléphone.
    player.order(Order::Next);
    player.order(Order::Pause);
    heard(&mut playing, |playing| {
        playing
            .sound
            .as_ref()
            .is_some_and(|now| now.state == State::Paused)
    })
    .await;
    timeout(Duration::from_secs(5), async {
        loop {
            let said = said.lock().unwrap().clone();
            if said.contains(&"suivant".to_owned()) && said.contains(&"pause".to_owned()) {
                return;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    // Oublié, il s'efface ; parti, sa musique se ferme.
    bluetooth.forget(PHONE).await.unwrap();
    assert!(said.lock().unwrap().contains(&format!("oublie {PHONE}")));
    {
        let mut phone = handset.get_mut().await;
        phone.connected = false;
        phone
            .connected_changed(handset.signal_emitter())
            .await
            .unwrap();
    };
    heard(&mut playing, |playing| playing.sound.is_none()).await;
    assert_eq!(bluetooth.shops().len(), 0);
}
