//! Maison imaginaire : chaque outil montre un widget ou une issue possible.
//!
//! La tuile montre une maison par pièces, comme le module Home Assistant sur une vraie :
//! ses cartes ont les mêmes icônes, couleurs et commandes.
//!
//! Rien n'est réel et aucun hôte n'est joint. Le module sert à voir l'interface, à
//! l'essayer avec un vrai modèle, et à vérifier l'appareil de bout en bout.

#[allow(clippy::pedantic, reason = "code généré")]
mod bindings {
    wit_bindgen::generate!({ path: "../../wit", world: "module" });
}

use std::cell::Cell;
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use bindings::albertos::module::http::Response;
use bindings::albertos::module::notifications;
use bindings::exports::albertos::module::guest::{Guest, Outcome, Reply};
use serde_json::{Value, json};

/// Image de la sonnette, dessinée pour la démonstration.
const PORCH: &[u8] = include_bytes!("porte.jpg");
/// Attente de l'outil lent.
const SLOW: Duration = Duration::from_secs(2);

/// Nom, titre affiché, description donnée au modèle.
const TOOLS: [(&str, &str, &str); 12] = [
    (
        "meteo",
        "Météo",
        "Météo de la maison : température et prochaines heures.",
    ),
    (
        "energie",
        "Énergie",
        "Consommation électrique de la semaine et état du réseau.",
    ),
    (
        "pieces",
        "Pièces",
        "Température et humidité de chaque pièce.",
    ),
    ("agenda", "Agenda", "Programme de la journée."),
    (
        "camera",
        "Caméra de la porte",
        "Montre qui est à la porte d'entrée.",
    ),
    (
        "lumieres",
        "Lumières",
        "Allume le salon et montre ses commandes.",
    ),
    (
        "ambiance",
        "Ambiance",
        "Musique et intensité des lampes, avec leurs commandes.",
    ),
    (
        "porte",
        "Porte d’entrée",
        "Déverrouille la porte d'entrée, après confirmation à l'écran.",
    ),
    (
        "tout",
        "Tous les widgets",
        "Montre tous les widgets à la fois.",
    ),
    (
        "lent",
        "Diagnostic",
        "Diagnostic complet de la maison, qui prend du temps.",
    ),
    ("panne", "Aspirateur", "Lance l'aspirateur."),
    (
        "incoherent",
        "Graphique cassé",
        "Affiche un graphique mal formé, pour vérifier l'appareil.",
    ),
];

thread_local! {
    /// Lampe du canapé.
    static LAMP: Cell<bool> = const { Cell::new(false) };
    /// Intensité des lampes du salon et de la cuisine, en pour cent.
    static LIGHT: Cell<[u32; 2]> = const { Cell::new([60, 0]) };
    static BEDSIDE: Cell<u32> = const { Cell::new(0) };
    /// Ouverture des stores du salon, en pour cent.
    static BLINDS: Cell<u32> = const { Cell::new(70) };
    /// Consigne du thermostat, en degrés, et son mode.
    static TARGET: Cell<u32> = const { Cell::new(21) };
    static MODE: Cell<&'static str> = const { Cell::new("heat") };
    /// Recharge de la voiture et chauffe-eau.
    static CAR: Cell<bool> = const { Cell::new(true) };
    static HEATER: Cell<bool> = const { Cell::new(true) };
    static COFFEE: Cell<bool> = const { Cell::new(false) };
    static DRYER: Cell<bool> = const { Cell::new(true) };
    /// Teinte du plafonnier, de 0 à 360, et son blanc en kelvins.
    static HUE: Cell<u32> = const { Cell::new(28) };
    static WHITE: Cell<u32> = const { Cell::new(2700) };
    static VOLUME: Cell<u32> = const { Cell::new(35) };
    static PLAYING: Cell<bool> = const { Cell::new(true) };
    static MUTED: Cell<bool> = const { Cell::new(false) };
    static LOCKED: Cell<bool> = const { Cell::new(true) };
    /// Vrai tant qu'une confirmation attend.
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

struct Demo;

impl Guest for Demo {
    fn describe() -> String {
        let tools = TOOLS.map(|(name, title, description)| {
            json!({
                "name": name, "title": title, "description": description,
                "acts": matches!(name, "lumieres" | "porte"),
                "parameters": { "type": "object", "properties": {} },
            })
        });
        json!({
            "name": "Maison",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Maison imaginaire qui montre chaque widget et chaque réponse.",
            "refresh_seconds": 60,
            "permissions": [{ "name": "notifications", "why": "Montrer chaque sorte de notification" }],
            "channels": [
                { "name": "courriel", "title": "Courriels", "description": "À chaque nouveau message.",
                  "prompt": "Dis-moi en une phrase si je dois répondre ou agir. Ignore les publicités." },
                { "name": "agenda", "title": "Rendez-vous", "description": "Un peu avant chaque rendez-vous." },
                { "name": "entretien", "title": "Entretien", "description": "Piles et filtres à changer.", "mode": "silent" },
            ],
            "tools": tools,
        })
        .to_string()
    }

    fn configure(_config: String) -> Result<(), String> {
        Ok(())
    }

    fn call(tool: String, _args: String) -> Result<Reply, String> {
        let (summary, widgets) = match tool.as_str() {
            "meteo" => (
                "Il fait −3 °C à Québec, peu nuageux. Maximum 2 °C vers 15 h, −7 °C cette nuit.",
                vec![weather(), hours()],
            ),
            "energie" => (
                "101 kWh cette semaine, 8 % de moins que la précédente. Pointe à 17 h.",
                vec![usage(), peak(), outage(), week()],
            ),
            "pieces" => (
                "Salon 21,5 °C, cuisine 22 °C, chambre 19 °C, sous-sol 17 °C et humide.",
                vec![rooms()],
            ),
            "agenda" => (
                "Dentiste à 9 h 30, dîner avec Camille à 12 h, hockey de Léo à 18 h.",
                vec![day()],
            ),
            "camera" => (
                "Une personne en manteau rouge attend à la porte avec un colis.",
                vec![porch()],
            ),
            "lumieres" => {
                LAMP.set(true);
                LIGHT.set([80, LIGHT.get()[1]]);
                ("Le salon est allumé.", vec![lights()])
            }
            "ambiance" => (
                "La musique joue à 35 %, le salon est à 60 % et la cuisine est éteinte.",
                vec![evening()],
            ),
            "porte" => {
                ASKING.set(true);
                (
                    "Une confirmation est demandée à l'écran. La porte n'est pas encore déverrouillée.",
                    vec![confirmation()],
                )
            }
            "tout" => (
                "Huit sortes de widgets sont affichées.",
                vec![
                    weather(),
                    usage(),
                    peak(),
                    outage(),
                    hours(),
                    week(),
                    rooms(),
                    day(),
                    note(),
                    scenes(),
                    living(),
                    kitchen(),
                    porch(),
                ],
            ),
            "lent" => {
                std::thread::sleep(SLOW);
                ("Tout va bien : 14 appareils répondent.", vec![note()])
            }
            "panne" => {
                return Err("l'aspirateur est coincé sous le canapé et ne répond plus".to_owned());
            }
            "incoherent" => (
                "Graphique affiché.",
                vec![
                    json!({ "type": "chart", "title": "Cassé", "labels": ["a"], "values": [1, 2] }),
                ],
            ),
            _ => return Err(format!("outil inconnu : {tool}")),
        };
        Ok(Reply {
            summary: summary.to_owned(),
            widgets: Value::Array(widgets).to_string(),
            images: Vec::new(),
        })
    }

    fn refresh() -> Result<String, String> {
        let mut tile = vec![
            weather(),
            hours(),
            living(),
            kitchen(),
            bedroom(),
            entrance(),
            basement(),
            scenes(),
            usage(),
            peak(),
            week(),
            power(),
            day(),
            family(),
        ];
        if ASKING.get() {
            tile.insert(0, confirmation());
        }
        Ok(Value::Array(tile).to_string())
    }

    fn on_action(id: String) -> Result<(), String> {
        // Un curseur envoie « id=valeur ».
        if let Some((id, value)) = id.split_once('=') {
            let value: u32 = value.parse().map_err(|_| "valeur illisible")?;
            return set(id, value);
        }
        match id.as_str() {
            "salon" => LIGHT.set([if LIGHT.get()[0] > 0 { 0 } else { 60 }, LIGHT.get()[1]]),
            "cuisine" => LIGHT.set([LIGHT.get()[0], if LIGHT.get()[1] > 0 { 0 } else { 60 }]),
            "play" => PLAYING.set(!PLAYING.get()),
            "stop" => PLAYING.set(false),
            "mute" => MUTED.set(!MUTED.get()),
            "previous" | "next" => PLAYING.set(true),
            "lamp" => LAMP.set(!LAMP.get()),
            "chevet" => BEDSIDE.set(if BEDSIDE.get() > 0 { 0 } else { 40 }),
            "coffee" => COFFEE.set(!COFFEE.get()),
            "car" => CAR.set(!CAR.get()),
            "heater" => HEATER.set(!HEATER.get()),
            "dryer" => DRYER.set(!DRYER.get()),
            "blinds-open" => BLINDS.set(100),
            "blinds-stop" => {}
            "blinds-close" => BLINDS.set(0),
            "mode-off" => MODE.set("off"),
            "mode-heat" => MODE.set("heat"),
            "mode-auto" => MODE.set("auto"),
            "scene-cinema" => {
                LAMP.set(false);
                LIGHT.set([15, 0]);
                BLINDS.set(0);
            }
            "scene-night" => {
                LAMP.set(false);
                LIGHT.set([0, 0]);
                BLINDS.set(0);
                PLAYING.set(false);
                LOCKED.set(true);
            }
            "confirm" | "cancel" if ASKING.replace(false) => LOCKED.set(id == "cancel"),
            "confirm" | "cancel" => return Err("cette confirmation a expiré".to_owned()),
            "lock" if LOCKED.get() => ASKING.set(true),
            "lock" => LOCKED.set(true),
            // Ce qu'un vrai module enverrait de lui-même, à la demande de la démonstration.
            "meeting" => {
                notifications::notify(
                    "agenda",
                    "dentiste",
                    "Dentiste dans 30 minutes",
                    "Pars à 9 h 05, la route est enneigée.",
                )?;
            }
            "mail" => {
                notifications::notify(
                    "courriel",
                    "nadia",
                    "Contrat à signer",
                    "Nadia : bonjour, peux-tu signer le contrat ci-joint avant vendredi midi ? Merci !",
                )?;
            }
            "spam" => {
                notifications::notify(
                    "courriel",
                    "soldes",
                    "Soldes de janvier",
                    "Jusqu'à 70 % de rabais sur tout le magasin !",
                )?;
            }
            "filter" => {
                notifications::notify(
                    "entretien",
                    "filtre",
                    "Filtre à changer",
                    "L'échangeur d'air tourne depuis six mois.",
                )?;
            }
            "vacuum" => return Err("l'aspirateur ne répond plus".to_owned()),
            _ => return Err(format!("bouton inconnu : {id}")),
        }
        Ok(())
    }

    fn on_message(_socket: u32, _message: String) -> bool {
        false
    }

    fn on_close(_socket: u32) {}

    fn on_response(_request: u32, _answer: Result<Response, String>) -> bool {
        false
    }

    fn on_permission(_name: String, _granted: bool) -> bool {
        false
    }

    fn on_credential(_need: String, _credential: Option<String>) -> bool {
        false
    }

    fn on_task(_task: u32, _outcome: Outcome, _answer: String) -> bool {
        false
    }

    fn run(_name: String, _args: String) -> Result<String, String> {
        Err("rien à faire".to_owned())
    }
}

bindings::export!(Demo with_types_in bindings);

fn weather() -> Value {
    json!({ "type": "kpi", "id": "meteo", "title": "Québec", "value": "−3", "unit": "°C",
            "detail": "Peu nuageux, ressenti −9 °C" })
}

fn hours() -> Value {
    json!({ "type": "chart", "id": "heures", "title": "Prochaines heures", "unit": "°C",
            "labels": ["9 h", "12 h", "15 h", "18 h", "21 h", "0 h", "3 h"],
            "values": [-3, 0.5, 2, -1, -4, -6, -7] })
}

fn usage() -> Value {
    json!({ "type": "kpi", "id": "semaine", "title": "Cette semaine", "value": "101", "unit": "kWh",
            "detail": "8 % de moins que la précédente", "tone": "good" })
}

fn peak() -> Value {
    json!({ "type": "kpi", "id": "pointe", "title": "Pointe hivernale", "value": "17 h", "detail": "Reporte le lave-vaisselle",
            "tone": "warning" })
}

fn outage() -> Value {
    json!({ "type": "kpi", "title": "Batterie de secours", "value": "12", "unit": "%",
            "detail": "À recharger", "tone": "danger" })
}

fn week() -> Value {
    json!({ "type": "chart", "id": "consommation", "title": "Consommation", "unit": "kWh", "kind": "bar",
            "labels": ["L", "M", "M", "J", "V", "S", "D"],
            "values": [12, 14, 9, 11, 16, 21, 18] })
}

fn rooms() -> Value {
    json!({ "type": "table", "title": "Pièces", "columns": ["Pièce", "Temp.", "Humidité"],
            "rows": [["Salon", "21,5 °C", "41 %"], ["Cuisine", "22 °C", "44 %"],
                     ["Chambre", "19 °C", "39 %"], ["Sous-sol", "17 °C", "63 %"]] })
}

fn day() -> Value {
    json!({ "type": "timeline", "id": "agenda", "title": "Aujourd’hui", "items": [
        { "time": "9 h 30", "label": "Dentiste", "detail": "Pars à 9 h 05" },
        { "time": "12 h", "label": "Dîner avec Camille" },
        { "time": "18 h", "label": "Hockey de Léo", "detail": "Aréna, glace 2" }] })
}

fn note() -> Value {
    json!({ "type": "text", "title": "Maison",
            "body": "14 appareils répondent. Le filtre de la ventilation est à changer dans 12 jours." })
}

fn porch() -> Value {
    json!({ "type": "image", "title": "Porte d’entrée",
            "alt": "Une personne en manteau rouge tient un colis devant la porte",
            "data": BASE64_STANDARD.encode(PORCH) })
}

/// Ce qui change toute la maison d'un toucher, et l'aspirateur, coincé.
fn scenes() -> Value {
    json!({ "type": "actions", "id": "scenes", "title": "Scènes", "actions": [
        { "id": "scene-cinema", "label": "Cinéma" },
        { "id": "scene-night", "label": "Bonne nuit" },
        { "id": "vacuum", "label": "Lancer l’aspirateur" }] })
}

fn set(id: &str, value: u32) -> Result<(), String> {
    match id {
        "volume" => VOLUME.set(value),
        "salon-hue" => HUE.set(value),
        "salon-white" => WHITE.set(value),
        "salon-level" => LIGHT.set([value, LIGHT.get()[1]]),
        "cuisine-level" => LIGHT.set([LIGHT.get()[0], value]),
        "chevet-level" => BEDSIDE.set(value),
        "blinds" => BLINDS.set(value),
        "target" => TARGET.set(value),
        _ => return Err(format!("curseur inconnu : {id}")),
    }
    Ok(())
}

fn living() -> Value {
    room(
        "salon",
        "Salon",
        &[
            json!({ "sliders": ceiling() }),
            switch(
                "lamp",
                "Lampe du canapé",
                ["lightbulb-off", "lightbulb"],
                "light",
                LAMP.get(),
            ),
            thermostat(),
            blinds(),
            player(),
        ],
    )
}

/// Les lampes du salon seulement : ce que l'on vient de demander.
fn lights() -> Value {
    room(
        "salon",
        "Salon",
        &[
            json!({ "sliders": ceiling() }),
            switch(
                "lamp",
                "Lampe du canapé",
                ["lightbulb-off", "lightbulb"],
                "light",
                LAMP.get(),
            ),
        ],
    )
}

fn evening() -> Value {
    room(
        "ambiance",
        "Ambiance",
        &[
            json!({ "sliders": ceiling() }),
            json!({ "sliders": [dimmer("cuisine", "Îlot de la cuisine", LIGHT.get()[1])] }),
            player(),
        ],
    )
}

/// Ce que la maison consomme en ce moment.
fn power() -> Value {
    room(
        "en-direct",
        "En direct",
        &[
            measure("Maison", "zap", "accent", "2,4", "kW"),
            switch(
                "heater",
                "Chauffe-eau",
                ["power", "power"],
                "heat",
                HEATER.get(),
            ),
            switch(
                "car",
                "Borne de recharge",
                ["plug", "plug"],
                "good",
                CAR.get(),
            ),
            level("Voiture", "car", "good", 64),
        ],
    )
}

fn kitchen() -> Value {
    room(
        "cuisine",
        "Cuisine",
        &[
            json!({ "sliders": [dimmer("cuisine", "Îlot", LIGHT.get()[1])] }),
            switch(
                "coffee",
                "Cafetière",
                ["plug", "plug"],
                "accent",
                COFFEE.get(),
            ),
            measure("Température", "thermometer", "accent", "22", "°C"),
            json!({ "title": "Air", "detail": "Bon", "icon": "wind", "tint": "good", "on": true,
                "value": "620", "unit": "ppm" }),
        ],
    )
}

fn bedroom() -> Value {
    room(
        "chambre",
        "Chambre",
        &[
            json!({ "sliders": [dimmer("chevet", "Lampe de chevet", BEDSIDE.get())] }),
            measure("Température", "thermometer", "accent", "19", "°C"),
            level("Humidité", "droplets", "cool", 39),
            state("Fenêtre", "Fermée", "door-closed", "accent", false),
        ],
    )
}

fn entrance() -> Value {
    let (detail, verb, icon, tint) = if LOCKED.get() {
        ("Verrouillée", "Déverrouiller", "lock", "good")
    } else {
        ("Déverrouillée", "Verrouiller", "lock-open", "danger")
    };
    room(
        "entree",
        "Entrée",
        &[
            json!({ "title": "Porte d’entrée", "detail": detail, "buttons": [
            { "id": "lock", "icon": icon, "tint": tint, "on": true,
              "label": format!("{verb} la porte d’entrée") }] }),
            state("Alarme", "Armée, présence", "shield-check", "good", true),
            state(
                "Mouvement",
                "Rien depuis 12 min",
                "footprints",
                "accent",
                false,
            ),
            level("Sonnette", "battery", "good", 84),
        ],
    )
}

fn basement() -> Value {
    room(
        "sous-sol",
        "Sous-sol",
        &[
            level("Humidité", "droplets", "warning", 63),
            switch(
                "dryer",
                "Déshumidificateur",
                ["droplets", "droplets"],
                "cool",
                DRYER.get(),
            ),
            state("Fuite d’eau", "Rien", "droplets", "accent", false),
        ],
    )
}

fn family() -> Value {
    room(
        "famille",
        "Famille",
        &[
            state("Camille", "À la maison", "house", "good", true),
            state("Léo", "École", "map-pin", "accent", false),
            state("Nadia", "Au travail", "map-pin", "accent", false),
        ],
    )
}

fn room(id: &str, title: &str, groups: &[Value]) -> Value {
    json!({ "type": "controls", "id": id, "title": title, "groups": groups })
}

/// Appareil à un seul bouton : l'icône et la couleur disent s'il est allumé.
fn switch(id: &str, title: &str, icons: [&str; 2], tint: &str, on: bool) -> Value {
    let (detail, verb) = if on {
        ("Allumé", "Éteindre")
    } else {
        ("Éteint", "Allumer")
    };
    json!({ "title": title, "detail": detail, "buttons": [
        { "id": id, "icon": icons[usize::from(on)], "tint": tint, "on": on,
          "label": format!("{verb} : {title}") }] })
}

fn state(title: &str, detail: &str, icon: &str, tint: &str, on: bool) -> Value {
    json!({ "title": title, "detail": detail, "icon": icon, "tint": tint, "on": on })
}

fn measure(title: &str, icon: &str, tint: &str, value: &str, unit: &str) -> Value {
    json!({ "title": title, "icon": icon, "tint": tint, "value": value, "unit": unit })
}

/// Mesure en pour cent, avec sa jauge.
fn level(title: &str, icon: &str, tint: &str, value: u32) -> Value {
    json!({ "title": title, "icon": icon, "tint": tint, "on": true,
            "value": value.to_string(), "unit": "%", "level": value })
}

fn thermostat() -> Value {
    let mode = MODE.get();
    let (detail, icon, tint) = match mode {
        "heat" => ("Chauffage", "flame", "heat"),
        "auto" => ("Automatique", "clock", "accent"),
        _ => ("Éteint", "thermometer", "accent"),
    };
    let choice = |name: &str, icon: &str, label: &str, tint: &str| {
        json!({ "id": format!("mode-{name}"), "icon": icon, "label": label, "tint": tint,
                "on": mode == name })
    };
    let target = json!({ "id": "target", "label": "Consigne", "value": TARGET.get(), "min": 15,
        "max": 25, "step": 1, "unit": "°", "icon": "thermometer", "tint": tint });
    // Éteint, il ne vise aucune température.
    let sliders = if mode == "off" {
        json!([])
    } else {
        json!([target])
    };
    json!({ "title": "Thermostat", "detail": detail, "icon": icon, "tint": tint, "on": mode != "off",
            "value": "21,5", "unit": "°", "sliders": sliders, "buttons": [
                choice("off", "power", "Éteindre", "accent"),
                choice("heat", "flame", "Chauffage", "heat"),
                choice("auto", "clock", "Automatique", "accent")] })
}

fn blinds() -> Value {
    let open = BLINDS.get();
    let detail = match open {
        0 => "Fermés",
        100 => "Ouverts",
        _ => "Entrouverts",
    };
    json!({ "title": "Stores", "detail": detail, "icon": "blinds", "tint": "accent", "on": open > 0,
            "buttons": [
                { "id": "blinds-open", "icon": "arrow-up", "label": "Ouvrir" },
                { "id": "blinds-stop", "icon": "square", "label": "Arrêter" },
                { "id": "blinds-close", "icon": "arrow-down", "label": "Fermer" }],
            "sliders": [{ "id": "blinds", "label": "Ouverture", "value": open, "unit": "%",
                          "icon": "blinds" }] })
}

fn player() -> Value {
    let (icon, label) = if PLAYING.get() {
        ("pause", "Mettre en pause")
    } else {
        ("play", "Lire")
    };
    json!({ "title": "Enceinte", "detail": "Gymnopédie nº 1, Erik Satie",
            "icon": "speaker", "on": PLAYING.get(),
            "buttons": [
                { "id": "previous", "icon": "skip-back", "label": "Précédent" },
                { "id": "play", "icon": icon, "label": label, "on": PLAYING.get() },
                { "id": "stop", "icon": "square", "label": "Arrêter" },
                { "id": "next", "icon": "skip-forward", "label": "Suivant" },
                { "id": "mute", "icon": "volume-x", "label": "Couper le son", "on": MUTED.get() }],
            "sliders": [{ "id": "volume", "label": "Volume", "value": VOLUME.get(), "unit": "%",
                          "icon": "volume-2" }] })
}

/// Plafonnier de couleur : un curseur à la fois, comme pour une vraie lampe.
fn ceiling() -> Vec<Value> {
    let dimmer = dimmer("salon", "Plafonnier", LIGHT.get()[0]);
    if LIGHT.get()[0] == 0 {
        return vec![dimmer];
    }
    [
        json!({ "tab": { "icon": "sun", "label": "Intensité" } }),
        json!({ "id": "salon-hue", "value": HUE.get(), "max": 360, "step": 1, "unit": "",
            "colors": ["#ff0000", "#ffff00", "#00ff00", "#00ffff", "#0000ff", "#ff00ff", "#ff0000"],
            "tab": { "icon": "palette", "label": "Couleur" } }),
        json!({ "id": "salon-white", "value": WHITE.get(), "min": 2000, "max": 6500, "step": 50,
            "unit": "K", "colors": ["#ff890e", "#ffd1a3", "#fffefa"],
            "tab": { "icon": "thermometer-sun", "label": "Blanc" } }),
    ]
    .into_iter()
    .map(|own| {
        let mut slider = dimmer.clone();
        slider["color"] = json!(tinted(HUE.get()));
        if let (Some(slider), Value::Object(own)) = (slider.as_object_mut(), own) {
            slider.extend(own);
        }
        slider
    })
    .collect()
}

/// Couleur vive d'une teinte, écrite `#rrggbb`.
fn tinted(hue: u32) -> String {
    let channel = |shift: u32| {
        let place = (hue + shift) % 360;
        let distance = place.min(360 - place);
        120_u32.saturating_sub(distance).min(60) * 255 / 60
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(0),
        channel(240),
        channel(120)
    )
}

fn dimmer(id: &str, label: &str, value: u32) -> Value {
    json!({ "id": format!("{id}-level"), "label": label, "value": value, "step": 5, "unit": "%",
            "icon": if value > 0 { "lightbulb" } else { "lightbulb-off" },
            "toggle": id, "on": value > 0, "tint": "light" })
}

fn confirmation() -> Value {
    json!({ "type": "actions", "title": "Déverrouiller la porte d’entrée ?", "actions": [
        { "id": "confirm", "label": "Déverrouiller", "tone": "danger" },
        { "id": "cancel", "label": "Annuler" }] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_outil_repond() {
        for (name, _, _) in TOOLS {
            let reply = Demo::call(name.to_owned(), "{}".to_owned());
            assert_eq!(reply.is_err(), name == "panne", "{name}");
        }
        Demo::call("inconnu".to_owned(), String::new()).unwrap_err();
    }

    #[test]
    fn boutons_et_curseurs_changent_la_carte() {
        Demo::on_action("salon-level=25".to_owned()).unwrap();
        assert_eq!(living()["groups"][0]["sliders"][0]["value"], 25);
        Demo::on_action("salon-hue=240".to_owned()).unwrap();
        assert_eq!(living()["groups"][0]["sliders"][1]["color"], "#0000ff");
        assert_eq!([tinted(0), tinted(120)], ["#ff0000", "#00ff00"]);
        Demo::on_action("salon".to_owned()).unwrap();
        assert_eq!(living()["groups"][0]["sliders"][0]["on"], false);
        Demo::on_action("play".to_owned()).unwrap();
        assert_eq!(living()["groups"][4]["buttons"][1]["icon"], "play");
        Demo::on_action("blinds=40".to_owned()).unwrap();
        assert_eq!(living()["groups"][3]["sliders"][0]["value"], 40);
        Demo::on_action("mode-off".to_owned()).unwrap();
        assert_eq!(living()["groups"][2]["sliders"], json!([]));
        Demo::on_action("scene-night".to_owned()).unwrap();
        assert_eq!(kitchen()["groups"][0]["sliders"][0]["on"], false);
        Demo::on_action("plafond=3".to_owned()).unwrap_err();
    }

    #[test]
    fn une_confirmation_ne_sert_qu_une_fois() {
        Demo::on_action("confirm".to_owned()).unwrap_err();
        Demo::on_action("lock".to_owned()).unwrap();
        assert!(Demo::refresh().unwrap().contains("cancel"));
        Demo::on_action("confirm".to_owned()).unwrap();
        assert!(!LOCKED.get());
        Demo::on_action("cancel".to_owned()).unwrap_err();
        // Reverrouiller ne demande rien.
        Demo::on_action("lock".to_owned()).unwrap();
        assert!(LOCKED.get());
    }
}
