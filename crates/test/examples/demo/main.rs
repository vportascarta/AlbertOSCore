//! Maison imaginaire : chaque outil montre un widget ou une issue possible.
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
use bindings::albertos::module::notifications;
use bindings::exports::albertos::module::guest::{Guest, Reply};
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
        "Allume le salon et montre les commandes des lampes.",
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
    static LAMP: Cell<bool> = const { Cell::new(false) };
    /// Intensité des lampes du salon et de la cuisine, en pour cent.
    static LIGHT: Cell<[u32; 2]> = const { Cell::new([60, 0]) };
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
                ("Le salon est allumé.", vec![lamps()])
            }
            "ambiance" => (
                "La musique joue à 35 %, le salon est à 60 % et la cuisine est éteinte.",
                vec![living(), kitchen()],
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
                    lamps(),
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
        })
    }

    fn refresh() -> Result<String, String> {
        let mut tile = vec![weather(), hours(), lamps(), week(), rooms(), day()];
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
}

bindings::export!(Demo with_types_in bindings);

fn weather() -> Value {
    json!({ "type": "kpi", "title": "Québec", "value": "−3", "unit": "°C",
            "detail": "Peu nuageux, ressenti −9 °C" })
}

fn hours() -> Value {
    json!({ "type": "chart", "title": "Prochaines heures", "unit": "°C",
            "labels": ["9 h", "12 h", "15 h", "18 h", "21 h", "0 h", "3 h"],
            "values": [-3, 0.5, 2, -1, -4, -6, -7] })
}

fn usage() -> Value {
    json!({ "type": "kpi", "title": "Cette semaine", "value": "101", "unit": "kWh",
            "detail": "8 % de moins que la précédente", "tone": "good" })
}

fn peak() -> Value {
    json!({ "type": "kpi", "title": "Pointe hivernale", "value": "17 h", "detail": "Reporte le lave-vaisselle",
            "tone": "warning" })
}

fn outage() -> Value {
    json!({ "type": "kpi", "title": "Batterie de secours", "value": "12", "unit": "%",
            "detail": "À recharger", "tone": "danger" })
}

fn week() -> Value {
    json!({ "type": "chart", "title": "Consommation", "unit": "kWh", "kind": "bar",
            "labels": ["L", "M", "M", "J", "V", "S", "D"],
            "values": [12, 14, 9, 11, 16, 21, 18] })
}

fn rooms() -> Value {
    json!({ "type": "table", "title": "Pièces", "columns": ["Pièce", "Temp.", "Humidité"],
            "rows": [["Salon", "21,5 °C", "41 %"], ["Cuisine", "22 °C", "44 %"],
                     ["Chambre", "19 °C", "39 %"], ["Sous-sol", "17 °C", "63 %"]] })
}

fn day() -> Value {
    json!({ "type": "timeline", "title": "Aujourd’hui", "items": [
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

fn lamps() -> Value {
    let (lamp, lamp_tone) = if LAMP.get() {
        ("Salon : allumé", "good")
    } else {
        ("Salon : éteint", "neutral")
    };
    let (lock, lock_tone) = if LOCKED.get() {
        ("Porte : verrouillée", "neutral")
    } else {
        ("Porte : déverrouillée", "danger")
    };
    json!({ "type": "actions", "title": "Commandes", "actions": [
        { "id": "lamp", "label": lamp, "tone": lamp_tone },
        { "id": "lock", "label": lock, "tone": lock_tone },
        { "id": "vacuum", "label": "Lancer l’aspirateur" }] })
}

fn set(id: &str, value: u32) -> Result<(), String> {
    match id {
        "volume" => VOLUME.set(value),
        "salon-hue" => HUE.set(value),
        "salon-white" => WHITE.set(value),
        "salon-level" => LIGHT.set([value, LIGHT.get()[1]]),
        "cuisine-level" => LIGHT.set([LIGHT.get()[0], value]),
        _ => return Err(format!("curseur inconnu : {id}")),
    }
    Ok(())
}

fn living() -> Value {
    let (icon, label) = if PLAYING.get() {
        ("pause", "Mettre en pause")
    } else {
        ("play", "Lire")
    };
    json!({ "type": "controls", "title": "Salon", "groups": [
        { "sliders": ceiling() },
        { "title": "Musique", "detail": "Gymnopédie nº 1, Erik Satie",
          "icon": "speaker", "on": PLAYING.get(),
          "buttons": [
              { "id": "previous", "icon": "skip-back", "label": "Précédent" },
              { "id": "play", "icon": icon, "label": label, "on": PLAYING.get() },
              { "id": "stop", "icon": "square", "label": "Arrêter" },
              { "id": "next", "icon": "skip-forward", "label": "Suivant" },
              { "id": "mute", "icon": "volume-x", "label": "Couper le son", "on": MUTED.get() }],
          "sliders": [
              { "id": "volume", "label": "Volume", "value": VOLUME.get(), "unit": "%", "icon": "volume-2" }] }] })
}

fn kitchen() -> Value {
    json!({ "type": "controls", "title": "Cuisine", "groups": [
        { "sliders": [dimmer("cuisine", "Îlot", LIGHT.get()[1])] },
        { "title": "Température", "icon": "thermometer", "value": "22", "unit": "°C" }] })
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
        assert_eq!(living()["groups"][1]["buttons"][1]["icon"], "play");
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
