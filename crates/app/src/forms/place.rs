//! Page Position : où est la maison, saisi à la main ou choisi parmi des adresses trouvées.

use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Place;
use albertos_core::config::{Config, Degrees, Position};
use albertos_host::Digits;
use albertos_i18n::tr;

use super::{Context, Group, Input, Nature, Row, Tone, save};
use crate::places;

/// Une latitude ou une longitude.
const DEGREES: Nature = Nature::Number(Digits {
    decimal: true,
    negative: true,
});

/// Recherche en cours, ou ce qu'elle a trouvé.
#[derive(Default)]
struct Search {
    text: String,
    busy: bool,
    found: Option<Vec<Place>>,
    message: String,
}

type Shared = Arc<Mutex<Search>>;

thread_local! {
    static SEARCH: Shared = Shared::default();
}

fn look(context: &Context, text: String) {
    let search = SEARCH.with(Arc::clone);
    let mut now = search.lock().unwrap_or_else(PoisonError::into_inner);
    *now = Search {
        busy: !text.is_empty(),
        text: text.clone(),
        ..Search::default()
    };
    drop(now);
    if text.is_empty() {
        return context.redraw();
    }
    let language = albertos_admin::Backend::config(&context.control).language;
    // L'interface tourne dans le contexte de tokio ; la page se relit chaque seconde.
    tokio::spawn(async move {
        let found = places::search(&text, &language).await;
        let mut now = search.lock().unwrap_or_else(PoisonError::into_inner);
        // La personne a pu chercher autre chose entre-temps.
        if now.text == text {
            now.busy = false;
            match found {
                Ok(found) => now.found = Some(found),
                Err(error) => error.message().clone_into(&mut now.message),
            }
        }
    });
    context.redraw();
}

/// La rue d'une adresse, ou le nom d'une ville ; le reste se lit dessous.
fn first_line(position: &Position) -> String {
    let street = position
        .address
        .split(&format!(", {}", position.place))
        .next();
    let street = street.filter(|street| !street.is_empty());
    street.unwrap_or(&position.place).to_owned()
}

fn put(config: &mut Config, change: impl FnOnce(&mut Position)) {
    change(config.position.get_or_insert_default());
}

fn degrees(value: Degrees) -> String {
    albertos_i18n::decimal(&f64::from(value).to_string())
}

/// Lit « 45,5 » comme « 45.5 ».
fn read(text: &str) -> Option<Degrees> {
    let number: f64 = text.replace(',', ".").trim().parse().ok()?;
    number.is_finite().then(|| number.into())
}

/// Recherche d'une adresse ou d'une ville, et ce qu'elle a trouvé.
fn found() -> Vec<Row> {
    let search = SEARCH.with(Arc::clone);
    let now = search.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rows = vec![
        Row::text(tr!("Adresse ou ville"), now.text.as_str(), |_, _| {})
            .act(|context, input| {
                if let Input::Text(text) = input {
                    look(context, text.trim().to_owned());
                }
            })
            .hint(tr!(
                "Avec l’adresse complète, un trajet part de chez toi ; une ville suffit pour la météo. Ce que tu écris part vers OpenStreetMap, seulement quand tu cherches."
            ))
            .example(tr!("275, rue Notre-Dame Est, Montréal")),
    ];
    if now.busy {
        rows.push(Row::note(tr!("Recherche en cours…"), Tone::Neutral));
    }
    if !now.message.is_empty() {
        rows.push(Row::note(now.message.as_str(), Tone::Danger));
    }
    match &now.found {
        Some(found) if found.is_empty() => {
            rows.push(Row::note(
                tr!("Rien trouvé. Essaie avec le numéro, la rue et la ville, ou la ville seule."),
                Tone::Neutral,
            ));
        }
        Some(found) => rows.extend(found.iter().cloned().map(|place| {
            Row::button(
                first_line(&place.position),
                tr!("Choisir"),
                move |context| {
                    SEARCH.with(|search| {
                        *search.lock().unwrap_or_else(PoisonError::into_inner) = Search::default();
                    });
                    let position = place.position.clone();
                    save(
                        context,
                        std::rc::Rc::new(move |config| config.position = Some(position.clone())),
                    );
                },
            )
            .hint(place.about)
        })),
        None => {}
    }
    rows
}

pub(super) fn page(config: &Config) -> Vec<Group> {
    let known = config.position.clone();
    let mut current = Vec::new();
    if let Some(position) = &known {
        let label = if position.address.is_empty() {
            tr!("Ville ou lieu")
        } else {
            tr!("Adresse")
        };
        current.push(Row::value(label, position.line()));
        current.push(
            Row::button(tr!("Oublier la position"), tr!("Effacer"), |context| {
                save(context, std::rc::Rc::new(|config| config.position = None));
            })
            .danger(""),
        );
    } else {
        current.push(Row::note(
            tr!(
                "Pas encore indiquée. Les applications qui en ont besoin te demanderont une ville."
            ),
            Tone::Neutral,
        ));
    }
    let position = known.unwrap_or_default();
    let manual = vec![
        Row::text(
            tr!("Adresse complète"),
            position.address,
            |config, text| {
                put(config, |position| text.clone_into(&mut position.address));
            },
        ),
        Row::text(tr!("Nom du lieu"), position.place, |config, text| {
            put(config, |position| {
                text.clone_into(&mut position.place);
                position.centre = None;
            });
        }),
        Row::text(
            tr!("Pays, en deux lettres"),
            position.country,
            |config, text| {
                let code: String = text.chars().take(2).collect();
                put(config, |position| position.country = code.to_uppercase());
            },
        )
        .example("CA"),
        Row::text(
            tr!("Latitude"),
            degrees(position.latitude),
            |config, text| {
                if let Some(value) = read(text) {
                    put(config, |position| {
                        position.latitude = value;
                        position.centre = None;
                    });
                }
            },
        )
        .typed(DEGREES)
        .example("45.50884"),
        Row::text(
            tr!("Longitude"),
            degrees(position.longitude),
            |config, text| {
                if let Some(value) = read(text) {
                    put(config, |position| {
                        position.longitude = value;
                        position.centre = None;
                    });
                }
            },
        )
        .typed(DEGREES)
        .example("-73.58781"),
    ];
    vec![
        Group::new(tr!("Où est la maison"), current).about(tr!(
            "Elle reste ici. Une application ne la reçoit que si tu le lui permets : l’adresse, la ville, ou à dix kilomètres près. Voir Applications > Permissions."
        )),
        Group::new(tr!("Chercher"), found()),
        Group::new(tr!("Saisir à la main"), manual).advanced(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_des_degres_avec_une_virgule() {
        assert_eq!(read("45,5"), Some(45.5.into()));
        assert_eq!(read(" -73.58781 "), Some((-73.587_81).into()));
        assert_eq!(read("nord"), None);
        assert_eq!(read("inf"), None);
    }
}
