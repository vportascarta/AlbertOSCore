//! Bluetooth : un téléphone joue sur l'appareil, ou l'appareil sur une enceinte.
//!
//! `BlueZ` tient les appareils, `BlueALSA` en fait des périphériques ALSA. On leur parle par
//! D-Bus : à chaque nouvelle, tout est relu, car l'arbre est petit et c'est plus sûr que d'en
//! suivre chaque changement.
//!
//! Rien n'est associé sans un toucher : l'appareil n'est visible que deux minutes, et le code
//! se confirme à l'écran.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::media::{Genre, Order, Origin};
use albertos_i18n::tr;
use albertos_media::capture::Input;
use albertos_media::catalog::{Catalog, Listing, Provider, Queue, Shop};
use albertos_media::player::{About, Item, Player, Remote};
use albertos_media::source::Source;
use albertos_ui::{BluetoothAction, BluetoothDevice, Logic, MainWindow, State};
use async_trait::async_trait;
use futures_util::StreamExt;
use slint::{ComponentHandle, ModelRc, VecModel, Weak};
use tokio::runtime::Handle;
use tokio::sync::{Notify, oneshot, watch};
use tokio::time::{sleep, timeout};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, interface};

use crate::audio;
use crate::control::Control;

/// Identifiant de la source.
pub const ID: &str = "bluetooth";
const BLUEZ: &str = "org.bluez";
/// Où `BlueZ` nous demande de confirmer un code.
const AGENT: &str = "/albertos/agent";
/// Service offert par un téléphone qui peut envoyer sa musique.
const SENDS: &str = "0000110a-0000-1000-8000-00805f9b34fb";
/// Service offert par une enceinte.
const PLAYS: &str = "0000110b-0000-1000-8000-00805f9b34fb";
/// Temps où l'appareil reste visible.
const VISIBLE: Duration = Duration::from_mins(2);
/// Durée d'une recherche d'enceinte.
const SEARCH: Duration = Duration::from_secs(30);
/// Temps laissé pour confirmer un code ; `BlueZ` abandonne de lui-même après une minute.
const CONFIRM: Duration = Duration::from_secs(50);
/// Attente avant de rappeler un service absent.
const RETRY: Duration = Duration::from_secs(10);

/// Un téléphone ou une enceinte.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "des faits indépendants, montrés tels quels"
)]
pub struct Device {
    /// Chemin D-Bus.
    pub path: String,
    /// Nom qu'il se donne.
    pub name: String,
    /// Adresse, comme `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    /// Déjà associé.
    pub paired: bool,
    /// Relié en ce moment.
    pub connected: bool,
    /// Peut envoyer sa musique.
    pub sends: bool,
    /// Peut jouer la nôtre.
    pub plays: bool,
}

/// Situation du Bluetooth, à montrer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "des faits indépendants, montrés tels quels"
)]
pub struct View {
    /// Vrai s'il y a une puce et un service.
    pub available: bool,
    /// Vrai s'il est allumé.
    pub powered: bool,
    /// Vrai si les autres appareils voient celui-ci.
    pub visible: bool,
    /// Vrai pendant une recherche.
    pub searching: bool,
    /// Appareils connus, et ceux que l'on vient de trouver.
    pub devices: Vec<Device>,
    /// Code à confirmer, et le nom de celui qui demande.
    pub asked: Option<(String, String)>,
}

/// Ce que joue le téléphone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Song {
    /// Chemin du lecteur, pour le commander.
    player: String,
    device: String,
    title: String,
    artist: String,
    playing: bool,
}

type Properties = HashMap<String, OwnedValue>;
type Tree = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

struct Inner {
    view: watch::Sender<View>,
    song: Mutex<Song>,
    /// Chemin de la puce ; vide tant qu'elle n'est pas là.
    adapter: Mutex<String>,
    connection: Mutex<Option<Connection>>,
    /// Réponse attendue par l'agent.
    answer: Mutex<Option<oneshot::Sender<bool>>>,
    /// Allumé, et le nom à montrer : un changement réveille la boucle.
    wanted: Mutex<(bool, String)>,
    changed: Notify,
}

/// Accès au Bluetooth ; les clones désignent le même.
#[derive(Clone)]
pub struct Bluetooth(Arc<Inner>);

impl std::fmt::Debug for Bluetooth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bluetooth").finish_non_exhaustive()
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for Bluetooth {
    fn default() -> Self {
        Self(Arc::new(Inner {
            view: watch::Sender::new(View::default()),
            song: Mutex::default(),
            adapter: Mutex::default(),
            connection: Mutex::default(),
            answer: Mutex::default(),
            wanted: Mutex::default(),
            changed: Notify::new(),
        }))
    }
}

impl Bluetooth {
    /// Allume ou éteint, sous le nom `name`.
    pub fn set(&self, enabled: bool, name: &str) {
        *lock(&self.0.wanted) = (enabled, name.to_owned());
        self.0.changed.notify_one();
    }

    /// Suit la situation.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<View> {
        self.0.view.subscribe()
    }

    /// Répond au code montré.
    pub fn answer(&self, yes: bool) {
        if let Some(answer) = lock(&self.0.answer).take() {
            // Celui qui demandait a pu se lasser.
            answer.send(yes).unwrap_or_default();
        }
    }

    /// Suit `BlueZ` tant que le programme tourne, et ouvre la musique du téléphone dans
    /// `catalog` quand il se met à jouer.
    pub async fn run(self, bus: Connection, catalog: Catalog) {
        *lock(&self.0.connection) = Some(bus.clone());
        let agent = Agent {
            bluetooth: self.clone(),
            runtime: Handle::current(),
        };
        if let Err(error) = bus.object_server().at(AGENT, agent).await {
            tracing::warn!(%error, "{}", tr!("Bluetooth indisponible"));
            return;
        }
        loop {
            if let Err(error) = self.follow(&bus, &catalog).await {
                tracing::debug!(%error, "{}", tr!("Bluetooth indisponible"));
            }
            self.0.view.send_replace(View::default());
            sleep(RETRY).await;
        }
    }

    async fn follow(&self, bus: &Connection, catalog: &Catalog) -> zbus::Result<()> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(BLUEZ)?
            .build();
        let mut news = MessageStream::for_match_rule(rule, bus, None).await?;
        self.read(bus, catalog).await?;
        // Un code se confirme à l'écran, par oui ou non.
        let path = ObjectPath::try_from(AGENT)?;
        self.manage(bus, "RegisterAgent", &(&path, "DisplayYesNo"))
            .await?;
        self.manage(bus, "RequestDefaultAgent", &(&path,)).await?;
        loop {
            self.obey(bus).await?;
            self.read(bus, catalog).await?;
            tokio::select! {
                message = news.next() => {
                    if message.is_none() {
                        return Ok(());
                    }
                    // Les nouvelles viennent par rafales : les lire ensemble.
                    while timeout(Duration::from_millis(80), news.next()).await.is_ok_and(|one| one.is_some()) {}
                }
                () = self.0.changed.notified() => {}
            }
        }
    }

    async fn manage<B: serde::Serialize + zbus::zvariant::DynamicType + Sync>(
        &self,
        bus: &Connection,
        method: &str,
        body: &B,
    ) -> zbus::Result<()> {
        let manager = Some("org.bluez.AgentManager1");
        bus.call_method(Some(BLUEZ), "/org/bluez", manager, method, body)
            .await
            .map(drop)
    }

    /// Met la puce dans l'état voulu.
    async fn obey(&self, bus: &Connection) -> zbus::Result<()> {
        let adapter = lock(&self.0.adapter).clone();
        let (enabled, name) = lock(&self.0.wanted).clone();
        if adapter.is_empty() {
            return Ok(());
        }
        if self.0.view.borrow().powered != enabled {
            set(
                bus,
                &adapter,
                "org.bluez.Adapter1",
                "Powered",
                enabled.into(),
            )
            .await?;
        }
        if enabled {
            let alias = Value::from(name.as_str());
            set(bus, &adapter, "org.bluez.Adapter1", "Alias", alias).await?;
        }
        Ok(())
    }

    /// Relit tout l'arbre de `BlueZ`.
    async fn read(&self, bus: &Connection, catalog: &Catalog) -> zbus::Result<()> {
        let manager = Some("org.freedesktop.DBus.ObjectManager");
        let answer = bus
            .call_method(Some(BLUEZ), "/", manager, "GetManagedObjects", &())
            .await?;
        let tree: Tree = answer.body().deserialize()?;
        let (adapter, view, song) = understand(&tree);
        let reaches = |view: &View, wanted: fn(&Device) -> bool| {
            let mut devices = view.devices.iter();
            devices.any(|device| device.connected && wanted(device))
        };
        // Parti, le téléphone n'enverra plus rien : ne pas l'attendre.
        let sends: fn(&Device) -> bool = |device| device.sends;
        if reaches(&self.0.view.borrow(), sends) && !reaches(&view, sends) {
            catalog.player().leave(ID);
        }
        for device in view.devices.iter().filter(|device| device.paired) {
            // Associé d'un toucher, il se reliera ensuite de lui-même.
            let trusted = tree
                .iter()
                .find(|(path, _)| path.as_str() == device.path)
                .and_then(|(_, faces)| flag(faces.get("org.bluez.Device1")?, "Trusted"));
            if trusted == Some(false) {
                set(
                    bus,
                    &device.path,
                    "org.bluez.Device1",
                    "Trusted",
                    true.into(),
                )
                .await?;
            }
        }
        *lock(&self.0.adapter) = adapter;
        self.0.view.send_if_modified(|current| {
            let next = View {
                asked: current.asked.clone(),
                ..view
            };
            let changed = *current != next;
            *current = next;
            changed
        });
        self.hear(song, catalog);
        Ok(())
    }

    /// Répercute ce que joue le téléphone.
    fn hear(&self, song: Song, catalog: &Catalog) {
        let before = std::mem::replace(&mut *lock(&self.0.song), song.clone());
        if before == song {
            return;
        }
        let player = catalog.player();
        let open = |player: &Player| {
            let now = player.now().sound?;
            let mine = now
                .origin
                .as_ref()
                .is_some_and(|origin| origin.source == ID);
            mine.then_some(now)
        };
        match open(player) {
            Some(now) => {
                if (&before.title, &before.artist) != (&song.title, &song.artist) {
                    let about = about(&song, &now.source);
                    // Fermé entre-temps : il n'y a plus rien à écrire.
                    drop(player.update(ID, now.id, about));
                }
                if before.playing != song.playing {
                    player.order_sound(if song.playing {
                        Order::Resume
                    } else {
                        Order::Pause
                    });
                }
            }
            // Lancer la musique sur son téléphone, c'est demander à l'entendre ici.
            None if song.playing && !before.playing => {
                let (catalog, item) = (catalog.clone(), song.device);
                tokio::spawn(async move {
                    let origin = Origin {
                        source: ID.to_owned(),
                        item,
                    };
                    if let Err(error) = catalog.open(&origin).await {
                        tracing::warn!(%error, "{}", tr!("Bluetooth indisponible"));
                    }
                });
            }
            None => {}
        }
    }

    /// Rend l'appareil visible, pour deux minutes.
    ///
    /// # Errors
    ///
    /// Échoue si le Bluetooth est éteint ou absent.
    pub async fn show(&self) -> Result<(), Error> {
        let (bus, adapter) = self.ready()?;
        let face = "org.bluez.Adapter1";
        let seconds = u32::try_from(VISIBLE.as_secs()).unwrap_or(120);
        for (name, value) in [
            ("DiscoverableTimeout", Value::from(seconds)),
            ("PairableTimeout", Value::from(seconds)),
            ("Pairable", Value::from(true)),
            ("Discoverable", Value::from(true)),
        ] {
            set(&bus, &adapter, face, name, value).await.map_err(said)?;
        }
        Ok(())
    }

    /// Cherche une enceinte, pendant une demi-minute.
    ///
    /// # Errors
    ///
    /// Échoue si le Bluetooth est éteint ou absent.
    pub async fn search(&self) -> Result<(), Error> {
        let (bus, adapter) = self.ready()?;
        call(&bus, &adapter, "org.bluez.Adapter1", "StartDiscovery")
            .await
            .map_err(said)?;
        tokio::spawn(async move {
            sleep(SEARCH).await;
            // Déjà finie, ou la puce est partie.
            drop(call(&bus, &adapter, "org.bluez.Adapter1", "StopDiscovery").await);
        });
        Ok(())
    }

    /// Relie l'appareil `path`, et l'associe d'abord au besoin.
    ///
    /// # Errors
    ///
    /// Échoue s'il refuse ou s'il est trop loin.
    pub async fn join(&self, path: &str) -> Result<(), Error> {
        let (bus, _) = self.ready()?;
        let face = "org.bluez.Device1";
        let known = self
            .0
            .view
            .borrow()
            .devices
            .iter()
            .any(|one| one.path == path && one.paired);
        if !known {
            call(&bus, path, face, "Pair").await.map_err(said)?;
        }
        call(&bus, path, face, "Connect").await.map_err(said)
    }

    /// Coupe la liaison, sans oublier l'appareil.
    ///
    /// # Errors
    ///
    /// Échoue si le Bluetooth est éteint ou absent.
    pub async fn part(&self, path: &str) -> Result<(), Error> {
        let (bus, _) = self.ready()?;
        call(&bus, path, "org.bluez.Device1", "Disconnect")
            .await
            .map_err(said)
    }

    /// Oublie l'appareil `path` : il devra s'associer de nouveau.
    ///
    /// # Errors
    ///
    /// Échoue si le Bluetooth est éteint ou absent.
    pub async fn forget(&self, path: &str) -> Result<(), Error> {
        let (bus, adapter) = self.ready()?;
        let device = ObjectPath::try_from(path).map_err(|error| said(error.into()))?;
        let face = Some("org.bluez.Adapter1");
        bus.call_method(
            Some(BLUEZ),
            adapter.as_str(),
            face,
            "RemoveDevice",
            &(device,),
        )
        .await
        .map(drop)
        .map_err(said)
    }

    fn ready(&self) -> Result<(Connection, String), Error> {
        let missing = || Error::config(tr!("Le Bluetooth est éteint ou absent"));
        let bus = lock(&self.0.connection).clone().ok_or_else(missing)?;
        let adapter = lock(&self.0.adapter).clone();
        if adapter.is_empty() || !self.0.view.borrow().powered {
            return Err(missing());
        }
        Ok((bus, adapter))
    }

    /// Commande le lecteur du téléphone.
    fn command(&self, order: &Order) {
        let method = match order {
            Order::Resume => "Play",
            Order::Pause => "Pause",
            Order::Next => "Next",
            Order::Previous => "Previous",
            _ => return,
        };
        let player = lock(&self.0.song).player.clone();
        let Some(bus) = lock(&self.0.connection)
            .clone()
            .filter(|_| !player.is_empty())
        else {
            return;
        };
        tokio::spawn(async move {
            if let Err(error) = call(&bus, &player, "org.bluez.MediaPlayer1", method).await {
                tracing::debug!(%error, method, "{}", tr!("le téléphone n'a pas obéi"));
            }
        });
    }
}

/// Relie la page des réglages et la demande d'association.
pub fn connect(window: &MainWindow, control: &Control) {
    let bluetooth = control.bluetooth().clone();
    let logic = window.global::<Logic>();
    logic.on_bluetooth_answer({
        let bluetooth = bluetooth.clone();
        move |yes| bluetooth.answer(yes)
    });
    logic.on_bluetooth({
        let (window, control, bluetooth) = (window.as_weak(), control.clone(), bluetooth.clone());
        move |action, path| {
            if action == BluetoothAction::Power {
                if let Err(error) = control.change(|config| config.bluetooth = !config.bluetooth) {
                    control.report(&error);
                }
                return;
            }
            let tell = |window: &Weak<MainWindow>, busy: bool, message: String| {
                drop(window.upgrade_in_event_loop(move |window| {
                    let state = window.global::<State>();
                    state.set_bluetooth_busy(busy);
                    state.set_bluetooth_message(message.into());
                }));
            };
            tell(&window, true, String::new());
            let (window, bluetooth, path) = (window.clone(), bluetooth.clone(), path.to_string());
            tokio::spawn(async move {
                let done = match action {
                    BluetoothAction::Show => bluetooth.show().await,
                    BluetoothAction::Search => bluetooth.search().await,
                    BluetoothAction::Join => bluetooth.join(&path).await,
                    BluetoothAction::Part => bluetooth.part(&path).await,
                    BluetoothAction::Forget => bluetooth.forget(&path).await,
                    BluetoothAction::Power => Ok(()),
                };
                let message = done.err().map(|error| error.message().to_owned());
                tell(&window, false, message.unwrap_or_default());
            });
        }
    });
    let (mut views, window) = (bluetooth.watch(), window.as_weak());
    tokio::spawn(async move {
        loop {
            let view = views.borrow_and_update().clone();
            // La sortie « Enceinte Bluetooth » n'est proposée que si elle existe.
            let mut devices = view.devices.iter();
            let speaker = devices.find(|device| device.connected && device.plays);
            audio::set_wireless(speaker.map(|speaker| speaker.name.clone()));
            drop(window.upgrade_in_event_loop(move |window| fill(&window, view)));
            if views.changed().await.is_err() {
                return;
            }
        }
    });
}

fn fill(window: &MainWindow, view: View) {
    let state = window.global::<State>();
    state.set_bluetooth_available(view.available);
    state.set_bluetooth_on(view.powered);
    state.set_bluetooth_visible(view.visible);
    state.set_bluetooth_searching(view.searching);
    let devices = view.devices.into_iter().map(|device| BluetoothDevice {
        path: device.path.into(),
        name: device.name.into(),
        plays: device.plays,
        paired: device.paired,
        connected: device.connected,
    });
    state.set_bluetooth_devices(ModelRc::new(devices.collect::<VecModel<_>>()));
    state.set_bluetooth_asking(view.asked.is_some());
    let (guest, code) = view.asked.unwrap_or_default();
    state.set_bluetooth_guest(guest.into());
    state.set_bluetooth_code(code.into());
    if state.get_bluetooth_asking() {
        window.global::<Logic>().invoke_wake();
    }
}

fn said(error: zbus::Error) -> Error {
    let text = error.to_string();
    let reason = if text.contains("ConnectionAttemptFailed") || text.contains("page-timeout") {
        tr!("Cet appareil ne répond pas. Est-il allumé et tout près ?")
    } else if text.contains("Authentication") {
        tr!("L’association a été refusée")
    } else {
        tr!("Le Bluetooth a refusé la demande")
    };
    Error::config(reason).with_source(error)
}

async fn set(
    bus: &Connection,
    path: &str,
    face: &str,
    name: &str,
    value: Value<'_>,
) -> zbus::Result<()> {
    let properties = Some("org.freedesktop.DBus.Properties");
    bus.call_method(Some(BLUEZ), path, properties, "Set", &(face, name, value))
        .await
        .map(drop)
}

/// Nom que se donne un appareil.
async fn alias(bus: &Connection, device: &ObjectPath<'_>) -> zbus::Result<String> {
    let properties = Some("org.freedesktop.DBus.Properties");
    let body = ("org.bluez.Device1", "Alias");
    let answer = bus
        .call_method(Some(BLUEZ), device, properties, "Get", &body)
        .await?;
    let name: OwnedValue = answer.body().deserialize()?;
    Ok(String::try_from(name)?)
}

async fn call(bus: &Connection, path: &str, face: &str, method: &str) -> zbus::Result<()> {
    bus.call_method(Some(BLUEZ), path, Some(face), method, &())
        .await
        .map(drop)
}

fn flag(from: &Properties, name: &str) -> Option<bool> {
    bool::try_from(from.get(name)?).ok()
}

fn text(from: &Properties, name: &str) -> String {
    let value = from.get(name).map(|value| &**value);
    match value {
        Some(Value::Str(text)) => text.to_string(),
        Some(Value::ObjectPath(path)) => path.to_string(),
        _ => String::new(),
    }
}

fn has(from: &Properties, service: &str) -> bool {
    match from.get("UUIDs").map(|value| &**value) {
        Some(Value::Array(all)) => all
            .iter()
            .any(|one| matches!(one, Value::Str(one) if one.as_str() == service)),
        _ => false,
    }
}

/// Lit la puce, les appareils et la chanson en cours.
fn understand(tree: &Tree) -> (String, View, Song) {
    let mut view = View::default();
    let (mut chosen, mut song) = (String::new(), Song::default());
    for (path, faces) in tree {
        if let Some(adapter) = faces.get("org.bluez.Adapter1") {
            // La première puce, toujours la même s'il y en a deux.
            if chosen.is_empty() || path.as_str() < chosen.as_str() {
                path.as_str().clone_into(&mut chosen);
                view.available = true;
                view.powered = flag(adapter, "Powered") == Some(true);
                view.visible = flag(adapter, "Discoverable") == Some(true);
                view.searching = flag(adapter, "Discovering") == Some(true);
            }
        }
        if let Some(device) = faces.get("org.bluez.Device1") {
            let one = Device {
                path: path.to_string(),
                name: text(device, "Alias"),
                address: text(device, "Address"),
                paired: flag(device, "Paired") == Some(true),
                connected: flag(device, "Connected") == Some(true),
                sends: has(device, SENDS),
                plays: has(device, PLAYS),
            };
            // Un inconnu sans nom ne s'appelle que par son adresse : il n'aide personne.
            let named = one.name.replace('-', ":") != one.address;
            if one.paired || one.plays && named {
                view.devices.push(one);
            }
        }
        if let Some(player) = faces.get("org.bluez.MediaPlayer1") {
            let track = player.get("Track").and_then(|value| {
                HashMap::<String, OwnedValue>::try_from(value.try_clone().ok()?).ok()
            });
            let track = track.unwrap_or_default();
            let one = Song {
                player: path.to_string(),
                device: text(player, "Device"),
                title: text(&track, "Title"),
                artist: text(&track, "Artist"),
                playing: text(player, "Status") == "playing",
            };
            if song.player.is_empty() || one.playing {
                song = one;
            }
        }
    }
    // Reliés d'abord, puis par nom.
    view.devices.sort_by(|one, other| {
        let rank = |device: &Device| (!device.connected, !device.paired, device.name.clone());
        rank(one).cmp(&rank(other))
    });
    (chosen, view, song)
}

fn about(song: &Song, phone: &str) -> About {
    About {
        title: if song.title.is_empty() {
            phone.to_owned()
        } else {
            song.title.clone()
        },
        subtitle: song.artist.clone(),
        cover: None,
    }
}

#[async_trait]
impl Provider for Bluetooth {
    fn shops(&self) -> Vec<Shop> {
        let view = self.0.view.borrow();
        let phone = view
            .devices
            .iter()
            .find(|device| device.connected && device.sends);
        let shop = phone.map(|phone| Shop {
            id: ID.to_owned(),
            title: phone.name.clone(),
            icon: "bluetooth".to_owned(),
            search: false,
            browse: false,
        });
        shop.into_iter().collect()
    }

    async fn browse(&self, _: &str, _: &str, _: u32) -> Result<Listing, Error> {
        Ok(Listing::default())
    }

    async fn search(&self, _: &str, _: &str, _: u32) -> Result<Listing, Error> {
        Ok(Listing::default())
    }

    async fn resolve(&self, _: &str, _: &str) -> Result<Queue, Error> {
        let view = self.0.view.borrow().clone();
        let mut phones = view.devices.into_iter();
        let phone = phones.find(|device| device.connected && device.sends);
        let phone = phone.ok_or_else(|| Error::tool(tr!("aucun téléphone n’est relié")))?;
        let song = lock(&self.0.song).clone();
        let About {
            title, subtitle, ..
        } = about(&song, &phone.name);
        if !song.playing {
            self.command(&Order::Resume);
        }
        let bluetooth = self.clone();
        Ok(Queue {
            items: vec![Item {
                source: Source::Input(Input {
                    // Défini dans /etc/asound.conf : BlueALSA, converti au besoin.
                    device: format!("telephone:DEV={}", phone.address),
                    volume: 50,
                }),
                title,
                subtitle,
                fallback: phone.name,
                cover: None,
                cover_url: String::new(),
                live: true,
                genre: Some(Genre::Song),
                chapters: Vec::new(),
                remote: Some(Remote(Arc::new(move |order| bluetooth.command(&order)))),
                origin: Some(Origin {
                    source: ID.to_owned(),
                    item: String::new(),
                }),
            }],
            start: 0,
        })
    }
}

/// Répond à `BlueZ` pendant une association.
///
/// D-Bus l'appelle depuis son propre fil : attendre se fait dans `tokio`, par `runtime`.
struct Agent {
    bluetooth: Bluetooth,
    runtime: Handle,
}

impl Agent {
    async fn ask(&self, device: &ObjectPath<'_>, code: String) -> zbus::fdo::Result<()> {
        let refused = || zbus::fdo::Error::AccessDenied("refusé".to_owned());
        let (sender, answer) = oneshot::channel();
        let inner = &self.bluetooth.0;
        *lock(&inner.answer) = Some(sender);
        // Pas encore associé, il n'est pas dans la liste : son nom se demande.
        let bus = lock(&inner.connection).clone();
        let name = match &bus {
            Some(bus) => alias(bus, device).await.unwrap_or_default(),
            None => String::new(),
        };
        self.bluetooth
            .0
            .view
            .send_modify(|view| view.asked = Some((name, code)));
        let waiting = self
            .runtime
            .spawn(async move { matches!(timeout(CONFIRM, answer).await, Ok(Ok(true))) });
        let yes = waiting.await.unwrap_or(false);
        self.bluetooth.0.view.send_modify(|view| view.asked = None);
        if yes { Ok(()) } else { Err(refused()) }
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    /// `BlueZ` n'a plus besoin de nous ; il redemandera.
    #[expect(clippy::unused_self, reason = "la signature de D-Bus")]
    fn release(&self) {}

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> zbus::fdo::Result<()> {
        self.ask(&device, format!("{passkey:06}")).await
    }

    /// Un appareil sans écran ne montre pas de code : la personne dit quand même oui.
    async fn request_authorization(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        self.ask(&device, String::new()).await
    }

    /// Un service d'un appareil déjà associé.
    #[expect(clippy::needless_pass_by_value, reason = "la signature de D-Bus")]
    fn authorize_service(&self, device: ObjectPath<'_>, uuid: &str) -> zbus::fdo::Result<()> {
        let view = self.bluetooth.0.view.borrow();
        let known = view
            .devices
            .iter()
            .any(|one| one.path == device.as_str() && one.paired);
        tracing::debug!(uuid, known, "{}", tr!("service Bluetooth demandé"));
        if known {
            Ok(())
        } else {
            Err(zbus::fdo::Error::AccessDenied("inconnu".to_owned()))
        }
    }

    fn cancel(&self) {
        self.bluetooth.answer(false);
    }
}
