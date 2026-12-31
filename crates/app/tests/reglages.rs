//! Réglages à l'écran, sur une vraie configuration : le menu, puis chaque page.
//!
//! `ALBERTOS_APERCUS=dossier cargo test -p albertos --test reglages` enregistre les images.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use albertos::control::Control;
use albertos::menu;
use albertos::settings;
use albertos::view::{View, glyph};
use albertos::zoom;
use albertos_admin::Backend;
use albertos_core::Event;
use albertos_core::clock;
use albertos_core::config::{Consent, LlmKind, Secret};
use albertos_core::reminder::Repeat;
use albertos_core::tool::ToolProvider;
use albertos_core::work::{Outcome, Work};
use albertos_ui::{FormKind, Logic, MainWindow, MediaRow, Page, Section, State};
use jiff::ToSpan;
use serde_json::{Value, json};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel,
    SharedPixelBuffer,
};
use tokio::sync::mpsc;

/// Pages dessinées par l'écran ; les conversations ont la leur, à côté du visage.
const SECTIONS: [Section; 27] = [
    Section::Start,
    Section::Model,
    Section::Voice,
    Section::Talk,
    Section::Widgets,
    Section::Themes,
    Section::Screen,
    Section::Language,
    Section::Sound,
    Section::Bluetooth,
    Section::Files,
    Section::Online,
    Section::Modules,
    Section::Permissions,
    Section::Credentials,
    Section::Store,
    Section::Notices,
    Section::Tasks,
    Section::Journal,
    Section::Profiles,
    Section::Place,
    Section::Time,
    Section::Network,
    Section::Update,
    Section::Access,
    Section::Hardware,
    Section::About,
];

struct Offscreen(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(Rc::<MinimalSoftwareWindow>::clone(&self.0))
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<Duration>>,
    ui: MainWindow,
    view: Rc<RefCell<View>>,
    control: Control,
    events: RefCell<mpsc::UnboundedReceiver<Event>>,
}

impl Bench {
    fn new(folder: &Path) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let clock = Rc::new(Cell::new(Duration::from_secs(1)));
        let platform = Offscreen(Rc::clone(&window), Rc::clone(&clock));
        slint::platform::set_platform(Box::new(platform)).unwrap();
        let ui = MainWindow::new().unwrap();
        albertos_ui::connect(&ui);
        albertos::entry::connect(&ui);
        let view = Rc::new(RefCell::new(View::with_clock(&ui, {
            let clock = Rc::clone(&clock);
            move || clock.get()
        })));
        let (events, received) = mpsc::unbounded_channel();
        let control = Control::new(folder, events).unwrap();
        control.change(|config| config.welcomed = true).unwrap();
        zoom::connect(&ui);
        settings::connect(&ui, &control);
        // Montre un appareil complet, quel que soit l'ordinateur.
        ui.global::<State>().set_os(true);
        ui.global::<State>().set_keyboard(true);
        menu::show(&ui, &albertos_core::people::Who::Anyone);
        ui.show().unwrap();
        let bench = Self {
            window,
            clock,
            ui,
            view,
            control,
            events: RefCell::new(received),
        };
        bench.size(800, 480);
        bench
    }

    fn pass(&self, millis: u64) {
        for _ in 0..millis.div_ceil(8) {
            while let Ok(event) = self.events.borrow_mut().try_recv() {
                self.view.borrow_mut().apply(&self.ui, event);
            }
            self.clock.set(self.clock.get() + Duration::from_millis(8));
            slint::platform::update_timers_and_animations();
        }
    }

    fn size(&self, width: u32, height: u32) {
        self.window.set_size(PhysicalSize::new(width, height));
        self.pass(50);
    }

    fn open(&self, section: Section) {
        let state = self.ui.global::<State>();
        state.set_menu_open(false);
        state.set_section(section);
        state.set_page(Page::Settings);
        self.ui.global::<Logic>().invoke_opened(section);
        self.pass(50);
    }

    fn draw(&self, name: &str) -> Vec<u8> {
        self.pass(300);
        let size = self.window.size();
        let (width, height) = (size.width, size.height);
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
        self.window.request_redraw();
        self.window.draw_if_needed(|renderer| {
            renderer.render(pixels.make_mut_slice(), width as usize);
        });
        if let Some(folder) = std::env::var_os("ALBERTOS_APERCUS").map(PathBuf::from) {
            let path = folder.join(format!("reglages-{height}-{name}.png"));
            let color = image::ColorType::Rgb8;
            image::save_buffer(path, pixels.as_bytes(), width, height, color).unwrap();
        }
        pixels.as_bytes().to_vec()
    }

    fn tap(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        // La page qui défile garde le doigt un instant avant de le laisser au bouton.
        self.pass(200);
        self.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        self.window.dispatch_event(WindowEvent::PointerExited);
        self.pass(100);
    }

    /// Rang d'une ligne : son groupe, puis sa place, d'après son nom.
    fn find(&self, label: &str) -> (i32, i32) {
        let form = self.ui.global::<State>().get_form();
        for (group, content) in form.iter().enumerate() {
            if let Some(row) = content.rows.iter().position(|row| row.label == label) {
                return (i32::try_from(group).unwrap(), i32::try_from(row).unwrap());
            }
        }
        panic!("aucune ligne « {label} »");
    }

    fn act(&self, label: &str, text: &str, value: i32) {
        let (group, row) = self.find(label);
        let logic = self.ui.global::<Logic>();
        logic.invoke_form(group, row, text.into(), value);
        self.pass(50);
    }

    fn message(&self) -> String {
        self.ui.global::<State>().get_form_message().into()
    }
}

#[test]
fn chaque_page_de_reglages() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let bench = Bench::new(folder.path());
    menu_a_l_ecran(&bench);
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for (width, height) in [(1920, 1080), (1280, 720), (800, 480)] {
        bench.size(width, height);
        seen.clear();
        for section in SECTIONS {
            bench.open(section);
            let picture = bench.draw(&format!("{section:?}").to_lowercase());
            assert!(
                !seen.contains(&picture),
                "{section:?} ressemble à une autre"
            );
            seen.push(picture);
        }
    }
    modele(&bench);
    telephone(&bench);
    acces(&bench);
    position(&bench);
    taches(&bench);
    pieces(&bench, folder.path());
    tailles(&bench);
}

/// Le menu en pavés, sa recherche, et le retour d'une page vers lui.
fn menu_a_l_ecran(bench: &Bench) {
    let state = bench.ui.global::<State>();
    state.set_menu_open(true);
    state.set_page(Page::Settings);
    bench.draw("menu");
    // Le deuxième pavé d'Albert, sous l'accueil : « Voix et réveil ».
    bench.tap(400.0, 212.0);
    assert_eq!(
        (state.get_section(), state.get_menu_open()),
        (Section::Voice, false)
    );
    assert_eq!(state.get_section_group(), "Albert");
    bench.draw("page");
    bench.tap(60.0, 42.0);
    assert!(state.get_menu_open());
    state.set_menu_query("luminosité".into());
    bench
        .ui
        .global::<Logic>()
        .invoke_search_settings("luminosité".into());
    assert_eq!(state.get_menu_found().row_count(), 1);
    bench.draw("recherche");
    bench.tap(120.0, 120.0);
    assert_eq!(state.get_section(), Section::Screen);
    assert_eq!(state.get_menu_query(), "");
}

/// Un fournisseur sans modèle attend le reste ; sa clé ne part jamais chez un autre.
fn modele(bench: &Bench) {
    bench.open(Section::Model);
    let llm = || bench.control.config().llm;
    let before = llm();
    // OpenAI : le modèle manque encore, rien n'est enregistré.
    bench.act("Fournisseur", "", 2);
    assert_ne!(bench.message(), "");
    assert_eq!(llm(), before);
    bench.draw("incomplet");
    bench.act("Modèle", " gpt-6 ", 0);
    // Puis la clé.
    assert_ne!(bench.message(), "");
    assert_eq!(llm(), before);
    bench.act("Clé d’API", "sk-1234", 0);
    assert_eq!(bench.message(), "");
    assert_eq!(
        (llm().url.as_str(), llm().model.as_str()),
        ("https://api.openai.com/v1", "gpt-6")
    );
    assert_eq!(llm().api_key, Secret::new("sk-1234"));
    // Enregistrée, elle ne se relit pas.
    let (group, row) = bench.find("Clé d’API");
    let form = bench.ui.global::<State>().get_form();
    let group = form.row_data(usize::try_from(group).unwrap()).unwrap();
    let shown = group.rows.row_data(usize::try_from(row).unwrap()).unwrap();
    assert!(shown.on && shown.value.is_empty() && shown.kind == FormKind::Secret);
    // Chez un autre, elle est redemandée.
    bench.act("Fournisseur", "", 1);
    assert_ne!(bench.message(), "");
    assert_eq!(llm().kind, LlmKind::OpenAi);
    bench.act("Clé d’API", "sk-ant-5678", 0);
    assert_eq!(llm().kind, LlmKind::Claude);
    assert_eq!(llm().api_key, Secret::new("sk-ant-5678"));
    // Abandonné en changeant de page, un choix incomplet ne revient pas.
    bench.act("Fournisseur", "", 3);
    assert_ne!(bench.message(), "");
    bench.open(Section::Online);
    assert_eq!(bench.message(), "");
    bench.act("Chercher les pochettes manquantes", "", 1);
    assert!(bench.control.config().online.covers);
    assert_eq!(llm().kind, LlmKind::Claude);
}

/// Une clé saisie sur un téléphone, par le code QR de l'écran, puis un code abandonné.
fn telephone(bench: &Bench) {
    // Un port libre, le temps de l'essai.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free.local_addr().unwrap().to_string();
    drop(free);
    let changed = bench.control.change(|config| config.admin.listen = listen);
    changed.unwrap();
    let served = bench.control.clone();
    let running = tokio::spawn(async move { served.serve_admin().await });
    let http = reqwest::Client::builder()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let send = |url: String, cookie: &str, body: Value| {
        let request = http
            .post(url)
            .header("cookie", cookie)
            .header("content-type", "application/json")
            .body(body.to_string());
        let reply = async {
            for _ in 0..50 {
                match request.try_clone().unwrap().send().await {
                    Err(error) if error.is_connect() => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    reply => return reply.unwrap(),
                }
            }
            panic!("l'administration ne répond pas");
        };
        tokio::runtime::Handle::current().block_on(reply)
    };
    // Ce que porte le code : l'adresse de l'appareil, puis un ticket.
    let code = || {
        let form = bench.ui.global::<State>().get_form();
        let mut rows = form
            .iter()
            .flat_map(|group| group.rows.iter().collect::<Vec<_>>());
        let row = rows.find(|row| row.kind == FormKind::Code).unwrap();
        let (base, ticket) = row.value.split_once("/pass#").unwrap();
        (base.to_owned(), ticket.to_owned())
    };
    let look = || settings::refresh(&bench.ui, &bench.control);

    bench.open(Section::Model);
    bench.act("Clé d’API", "", -2);
    bench.draw("telephone-code");
    let (base, ticket) = code();
    let open = |ticket: &str| send(format!("{base}/api/pass"), "", json!({ "ticket": ticket }));
    let reply = open(&ticket);
    assert_eq!(reply.status(), 200);
    let cookie = reply.headers()["set-cookie"].to_str().unwrap().to_owned();
    look();
    bench.draw("telephone-relie");
    let answer = json!({ "answers": ["sk-ant-telephone"] });
    let reply = send(format!("{base}/api/pass/answer"), &cookie, answer.clone());
    assert_eq!(reply.status(), 200);
    look();
    let kept = bench.control.config().llm.api_key;
    assert_eq!(kept, Secret::new("sk-ant-telephone"));
    // La page d'avant est revenue ; un code abandonné ne sert plus.
    bench.act("Clé d’API", "", -2);
    let (_, ticket) = code();
    bench.ui.global::<Logic>().invoke_leave_form();
    bench.find("Clé d’API");
    assert_eq!(open(&ticket).status(), 401);
    running.abort();
}

/// Un code trop faible est refusé, et effacer le champ garde celui qui sert.
fn acces(bench: &Bench) {
    bench.open(Section::Access);
    let code = || bench.control.config().admin.code;
    let before = code();
    bench.act("Nouveau code", "abc", 0);
    assert_ne!(bench.message(), "");
    assert_eq!(code(), before);
    bench.open(Section::Access);
    bench.act("Nouveau code", "maison27", 0);
    assert_eq!(code(), Secret::new("MAISON27"));
    bench.act("Nouveau code", "", -1);
    assert_eq!(code(), Secret::new("MAISON27"));
}

/// La position se saisit à la main, une valeur illisible ne change rien, et elle s'oublie.
fn position(bench: &Bench) {
    bench.open(Section::Place);
    let known = || bench.control.config().position;
    assert_eq!(known(), None);
    bench.act("Latitude", "45,50884", 0);
    bench.act("Longitude", "nord", 0);
    bench.act("Longitude", "-73.58781", 0);
    bench.act("Pays, en deux lettres", "ca", 0);
    bench.act("Nom du lieu", "Montréal", 0);
    let found = known().unwrap();
    assert_eq!(
        (found.place.as_str(), found.country.as_str()),
        ("Montréal", "CA")
    );
    assert_eq!(f64::from(found.latitude).to_string(), "45.50884");
    assert_eq!(f64::from(found.longitude).to_string(), "-73.58781");
    bench.draw("place-montreal");
    bench.act("Oublier la position", "", 1);
    assert_eq!(known(), None);
}

/// Un module installé à l'écran : son accord, ses réglages, puis une de ses listes.
#[test]
#[ignore = "demande les modules compilés"]
fn un_module_se_regle_a_l_ecran() {
    let folder = tempfile::tempdir().unwrap();
    let modules = folder.path().join("modules");
    std::fs::create_dir(&modules).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _context = runtime.enter();
    let bench = Bench::new(folder.path());
    let site = shop();
    let change = bench.control.change(|config| {
        config.update.url = site;
        config.admin.code = Secret::new("ABCD2345");
    });
    change.unwrap();
    let watched = bench.control.modules().clone();
    tokio::spawn(async move { watched.watch().await });
    let state = bench.ui.global::<State>();
    let logic = bench.ui.global::<Logic>();
    // La page se relit chaque seconde ; ici, tant qu'il le faut.
    let until = |what: &str, ready: &dyn Fn() -> bool| {
        for _ in 0..400 {
            if ready() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
            settings::refresh(&bench.ui, &bench.control);
            bench.pass(8);
        }
        panic!("{what} ne vient pas");
    };
    let shows = |label: &str| {
        let form = state.get_form();
        form.iter()
            .any(|group| group.rows.iter().any(|row| row.label == label))
    };
    magasin(&bench, &until);
    bench.open(Section::Modules);
    let status = || {
        let first = state.get_modules().row_data(0);
        first.map_or_else(String::new, |module| module.status.into())
    };
    until("le module", &|| status() == "À autoriser");
    logic.invoke_open_module(0);
    bench.draw("module-accord");
    let id: String = state.get_modules().row_data(0).unwrap().id.into();
    let own = || bench.control.config().modules.get(&id).cloned();
    assert!(own().is_none_or(|own| !own.enabled));
    // Le bouton de l'accord est la seconde ligne du premier groupe.
    logic.invoke_form(0, 1, "".into(), 1);
    assert!(own().is_none_or(|own| !own.enabled), "sans le code");
    bench.act("Code d’administration", "abcd2345", 0);
    assert_eq!(bench.message(), "");
    assert!(own().unwrap().enabled);
    until("sa marche", &|| status() == "En marche" && shows("Un"));
    bench.act("Mot", "bonjour", 0);
    assert_eq!(own().unwrap().settings["mot"], Secret::new("bonjour"));
    until("sa relance", &|| status() == "En marche" && shows("Un"));
    for (width, height) in [(1920, 1080), (800, 480)] {
        bench.size(width, height);
        bench.draw("module");
    }
    demandes(&bench, &id, &until);
    bench.open(Section::Modules);
    logic.invoke_open_module(0);
    until("son retour", &|| shows("Un"));
    // Changer un élément : le module vérifie, puis refuse, et la page dit pourquoi.
    bench.act("Un", "", 2);
    assert!(shows("Mot") && !shows("Ses échanges"));
    bench.act("Mot", "trois", 0);
    bench.act("", "", 1);
    until("la vérification", &|| shows("Tout est bon."));
    bench.draw("module-liste");
    bench.act("", "", 1);
    until("le refus", &|| shows("mot refusé"));
    logic.invoke_leave_form();
    bench.pass(50);
    // Retiré, il ne laisse ni réglage ni fichier.
    bench.act("Retirer cette application", "", 1);
    if own().is_some() {
        bench.act("Code d’administration", "ABCD2345", 0);
    }
    assert!(own().is_none());
    until("son départ", &|| state.get_modules().row_count() == 0);
}

/// Sert un magasin d'un seul module, et rend son adresse.
fn shop() -> String {
    let wasm = std::fs::read(albertos_test::module("essai")).unwrap();
    let mut picture = std::io::Cursor::new(Vec::new());
    let drawn = image::RgbImage::from_pixel(400, 240, image::Rgb([98, 168, 255]));
    drawn
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
    let sheet = |id: &str, name: &str, category: &str| {
        json!({
            "id": id, "nom": { "fr": name }, "description": { "fr": "Un module d’essai" },
            "version": "0.1.0", "contrat": albertos_host::Contract::current().version,
            "fichier": "essai.wasm", "octets": wasm.len(), "sha256": albertos_host::digest(&wasm),
            "nouveautes": { "0.1.0": { "fr": ["Premier essai"] } }, "images": ["essai-1.png"],
            "manifeste": { "id": id, "name": name, "category": category, "icon": "flask-conical",
                "author": "Albert", "permissions": [
                    { "name": "http", "hosts": [{ "host": "api.exemple.ca", "why": "Lire" }] }] },
        })
    };
    let catalogue = json!({
        "albertos.essai": sheet("albertos.essai", "Essai", "info"),
        "albertos.lampes": sheet("albertos.lampes", "Lampes", "home"),
    });
    let files = [
        ("/modules.json", catalogue.to_string().into_bytes()),
        ("/essai.wasm", wasm),
        ("/essai-1.png", picture.into_inner()),
    ];
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 2_048];
            let length = stream.read(&mut request).unwrap();
            let line = String::from_utf8_lossy(&request[..length]).into_owned();
            let path = line.split(' ').nth(1).unwrap_or_default();
            let found = files.iter().find(|(name, _)| *name == path);
            let body = found.map_or(&b""[..], |(_, body)| body);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            drop(stream.write_all(body));
        }
    });
    format!("http://{address}")
}

/// Chercher un module, lire ce qu'il demande, et l'installer avec le code.
fn magasin(bench: &Bench, until: &dyn Fn(&str, &dyn Fn() -> bool)) {
    let state = bench.ui.global::<State>();
    let shows = |label: &str| {
        let form = state.get_form();
        form.iter()
            .any(|group| group.rows.iter().any(|row| row.label.contains(label)))
    };
    bench.open(Section::Store);
    until("le magasin", &|| shows("Essai") && shows("Lampes"));
    bench.draw("magasin-plein");
    bench.act("Chercher", "lampe", 0);
    assert!(shows("Lampes") && !shows("Essai"));
    bench.act("Chercher", "", 0);
    bench.act("Catégorie", "", 2);
    assert!(shows("Essai") && !shows("Lampes"));
    bench.act("Catégorie", "", 0);
    bench.act("Essai", "", 0);
    assert_eq!(state.get_form_inside(), "Essai");
    assert!(shows("api.exemple.ca (lire)") && shows("Premier essai"));
    until("son image", &|| {
        let form = state.get_form();
        let mut rows = form
            .iter()
            .flat_map(|group| group.rows.iter().collect::<Vec<_>>());
        rows.any(|row| row.kind == FormKind::Picture && row.on)
    });
    for (width, height) in [(1920, 1080), (800, 480)] {
        bench.size(width, height);
        bench.draw("magasin-fiche");
    }
    // Sans le code, rien ne se télécharge.
    bench.act("Version 0.1.0", "", 1);
    bench.act("Code d’administration", "mauvais", 0);
    assert!(shows("Ce n’est pas le bon code."));
    bench.draw("magasin-code");
    bench.ui.global::<Logic>().invoke_leave_form();
    bench.pass(50);
    assert!(shows("Premier essai"));
    assert_eq!(bench.control.modules().status().len(), 0);
    bench.act("Version 0.1.0", "", 1);
    bench.act("Code d’administration", "abcd2345", 0);
    // La même page montre ensuite ce que le fichier reçu demande.
    until("son installation", &|| shows("joindre"));
    until("sa lecture", &|| {
        let all = bench.control.modules().status();
        all.iter()
            .any(|one| one.identity == "albertos.essai" && one.manifest.is_some())
    });
    settings::refresh(&bench.ui, &bench.control);
    // Le module d'essai ne dit pas sa version : celle du magasin est proposée, avec ses nouveautés.
    let news = state.get_form().iter().any(|group| {
        let mut rows = group.rows.iter();
        rows.any(|row| row.hint.contains("Premier essai"))
    });
    assert!(shows("Retirer cette application") && news);
    bench.draw("magasin-installe");
}

/// Une permission demandée au premier besoin, puis un identifiant : la personne répond, et la
/// page dit ce qu'il en est.
fn demandes(bench: &Bench, id: &str, until: &dyn Fn(&str, &dyn Fn() -> bool)) {
    let modules = bench.control.modules();
    let call = |tool: &str, args: Value| {
        let name = format!("{}__{tool}", id.replace('.', "_"));
        let done = tokio::runtime::Handle::current().block_on(modules.call(
            &albertos_core::people::Who::Anyone,
            &name,
            &args,
        ));
        done.map(|done| done.summary)
    };
    let press = |label: &str| {
        let find = || {
            let all = bench.control.alarms().list().into_iter();
            let mut buttons = all.flat_map(|item| item.buttons);
            buttons.find(|button| button.label == label)
        };
        until(label, &|| find().is_some());
        let button = find().unwrap();
        modules.action("albertos", &button.id);
        bench.pass(50);
        // Répondue, elle s'en va d'elle-même ; « Choisir » la laisse jusqu'à la réponse.
        if label == "Autoriser" {
            until("son retrait", &|| {
                find().is_none_or(|other| other.id != button.id)
            });
        }
    };
    let state = bench.ui.global::<State>();
    call("lieu", json!({})).unwrap_err();
    press("Autoriser");
    let own = || bench.control.config().modules[id].clone();
    assert_eq!(own().permissions["location"], Consent::Granted);
    bench.open(Section::Permissions);
    bench.draw("permissions-module");

    call("demande", json!("api.exemple")).unwrap_err();
    press("Autoriser");
    assert_eq!(own().permissions["credentials"], Consent::Granted);
    call("demande", json!("api.exemple")).unwrap_err();
    // Rien ne convient encore : la notification mène à la page.
    press("Choisir ou ajouter");
    assert_eq!(state.get_section(), Section::Credentials);
    bench.draw("identifiants-demande");
    bench.act("Essai : Essai", "", 1);
    bench.act("Mot de passe", "secret-1", 0);
    bench.act("", "", 1);
    assert_eq!(bench.control.credentials().len(), 0, "sans compte");
    bench.act("Compte", "léa", 0);
    bench.draw("identifiants-saisie");
    bench.act("", "", 1);
    let kept = bench.control.credentials();
    assert_eq!(kept[0].modules, [id]);
    assert_eq!(kept[0].label, "léa");
    until("le prêt", &|| {
        call("demande", json!("api.exemple")).is_ok_and(|lent| lent == kept[0].id)
    });
    assert_eq!(bench.control.wanting().len(), 0);
    bench.act("léa", "", 1);
    bench.draw("identifiants-un");
    bench.act("Supprimer ce compte", "", 1);
    assert_eq!(bench.control.credentials().len(), 1, "le code d'abord");
    bench.act("Code d’administration", "abcd2345", 0);
    assert_eq!(bench.control.credentials().len(), 0);
}

/// On choisit un fichier du dossier partagé, il se rappelle au-dessus de la saisie, et la
/// conversation dit où il part.
fn pieces(bench: &Bench, folder: &Path) {
    let shared = folder.join("media/fichiers/Factures");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("Hydro.pdf"), b"%PDF").unwrap();
    std::fs::write(shared.join("notes.txt"), b"Bonjour").unwrap();
    std::fs::write(shared.join("virus.exe"), b"MZ").unwrap();
    let state = bench.ui.global::<State>();
    let names = |folder: &str| -> Vec<String> {
        let list = bench.control.pieces().list(folder);
        let found = tokio::runtime::Handle::current().block_on(list).unwrap();
        found.into_iter().map(|entry| entry.title).collect()
    };
    assert_eq!(names("Factures"), ["Hydro.pdf", "notes.txt"]);
    let row = |title: &str, folder| MediaRow {
        title: title.into(),
        folder,
        available: true,
        glyph: glyph(if folder { "folder" } else { "file" }),
        ..MediaRow::default()
    };
    bench.open(Section::Model);
    bench.draw("modele");
    state.set_page(Page::Talk);
    state.set_picking(true);
    let rows = vec![row("Factures", true), row("bail.pdf", false)];
    state.set_pieces(ModelRc::from(Rc::new(slint::VecModel::from(rows))));
    // La page naît au premier dessin, puis apparaît en fondu.
    bench.draw("piece-choix");
    bench.draw("piece-choix");
    state.set_picking(false);
    state.set_typing(true);
    state.set_attached("bail.pdf".into());
    let sent = Event::Attached {
        names: vec!["cour.jpg".to_owned()],
        online: Some("openrouter.ai".to_owned()),
    };
    for event in [
        Event::Request {
            text: "Il y a une auto ?".to_owned(),
            trace: 1,
        },
        Event::Turn,
        sent,
        Event::Reply("Oui, une bleue.".to_owned()),
    ] {
        bench.view.borrow_mut().apply(&bench.ui, event);
    }
    bench.draw("piece-jointe");
    state.set_attached("".into());
    state.set_typing(false);
    state.set_page(Page::Home);
}

/// Une tâche passe d'« à venir » à « en cours », puis à « terminées », sur la même page.
fn taches(bench: &Bench) {
    let alarms = bench.control.alarms().clone();
    let due = clock::now().checked_add(1.hours()).unwrap();
    let task = alarms
        .schedule("Vérifier la maison", "Les fenêtres", &due, Repeat::Daily)
        .unwrap();
    let state = bench.ui.global::<State>();
    let place = |label: &str| {
        let form = state.get_form();
        let found = form
            .iter()
            .find(|group| group.rows.iter().any(|row| row.label == label));
        found.map_or_else(String::new, |group| group.title.to_string())
    };
    bench.open(Section::Tasks);
    assert_eq!(place("Vérifier la maison"), "À venir : tâches");
    let running = alarms.works().begin(Work {
        name: "Assistant".to_owned(),
        title: task.title.clone(),
        reminder: task.id,
        limit: 300_000,
        ..Work::default()
    });
    assert!(!running.progress(Some(0.42), "Regarde les fenêtres"));
    bench.open(Section::Tasks);
    assert_eq!(place("Vérifier la maison"), "En cours");
    bench.draw("tache-en-cours");
    // Après un instant, la pastille de l'accueil le dit, et mène à cette page.
    assert_eq!(state.get_work_text(), "");
    std::thread::sleep(Duration::from_millis(3_100));
    state.set_page(Page::Home);
    bench.pass(1_100);
    bench.view.borrow_mut().tick(&bench.ui);
    assert_eq!(state.get_work_text(), "42 %");
    bench.draw("tache-pastille");
    bench.open(Section::Tasks);
    bench.act("Vérifier la maison", "", 1);
    assert!(running.is_stopped());
    running.finish(Outcome::Stopped, "", true);
    bench.open(Section::Tasks);
    let form = state.get_form();
    let groups: Vec<String> = form.iter().map(|group| group.title.to_string()).collect();
    assert_eq!(groups, ["À venir : tâches", "Terminées", "Page de repos"]);
    let failed = alarms.works().begin(Work {
        name: "Caméras".to_owned(),
        title: "Analyser la nuit".to_owned(),
        ..Work::default()
    });
    failed.finish(Outcome::Failed, "la caméra ne répond pas", true);
    bench.open(Section::Tasks);
    bench.draw("tache-finie");
}

/// Les réglages ont leur propre taille, et la page de repos retrouve la sienne.
fn tailles(bench: &Bench) {
    let state = bench.ui.global::<State>();
    bench.size(1920, 1080);
    let scale = || (bench.ui.window().scale_factor() * 100.0).round();
    let expect = |found: f32, wanted: f32| assert!((found - wanted).abs() < 1.0, "{found}");
    state.set_page(Page::Home);
    bench.pass(50);
    expect(scale(), 150.0);
    bench.open(Section::Screen);
    expect(scale(), 125.0);
    bench.act("Taille des réglages", "", 1);
    expect(scale(), 100.0);
    assert_eq!(bench.control.config().display.settings_scale, 100);
    state.set_page(Page::Home);
    bench.pass(50);
    expect(scale(), 150.0);
}
