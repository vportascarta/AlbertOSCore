//! Page Position : où est la maison, saisi à la main ou choisi dans une liste de villes.

use std::sync::{Arc, Mutex, PoisonError};

use albertos_admin::Place;
use albertos_core::config::{Config, Degrees, Position};
use albertos_i18n::tr;

use super::{Context, Group, Input, Row, Tone, save};
use crate::places;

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

/// Recherche d'une ville, et ce qu'elle a trouvé.
fn towns() -> Vec<Row> {
    let search = SEARCH.with(Arc::clone);
    let now = search.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rows = vec![
        Row::text(tr!("Chercher une ville"), now.text.as_str(), |_, _| {})
            .act(|context, input| {
                if let Input::Text(text) = input {
                    look(context, text.trim().to_owned());
                }
            })
            .hint(tr!(
                "Le nom saisi part vers Open-Meteo, seulement quand tu cherches."
            ))
            .example(tr!("Montréal")),
    ];
    if now.busy {
        rows.push(Row::note(tr!("Recherche en cours…"), Tone::Neutral));
    }
    if !now.message.is_empty() {
        rows.push(Row::note(now.message.as_str(), Tone::Danger));
    }
    match &now.found {
        Some(found) if found.is_empty() => {
            rows.push(Row::note(tr!("Aucune ville de ce nom."), Tone::Neutral));
        }
        Some(found) => rows.extend(found.iter().cloned().map(|place| {
            Row::button(
                place.position.place.clone(),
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
        current.push(Row::value(
            tr!("Ville ou lieu"),
            [position.place.as_str(), position.country.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
        ));
        current.push(
            Row::button(tr!("Oublier la position"), tr!("Effacer"), |context| {
                save(context, std::rc::Rc::new(|config| config.position = None));
            })
            .danger(""),
        );
    } else {
        current.push(Row::note(
            tr!("Pas encore indiquée. Les modules qui en ont besoin te demanderont une ville."),
            Tone::Neutral,
        ));
    }
    let position = known.unwrap_or_default();
    let manual = vec![
        Row::text(tr!("Nom du lieu"), position.place, |config, text| {
            put(config, |position| text.clone_into(&mut position.place));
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
                    put(config, |position| position.latitude = value);
                }
            },
        )
        .example("45.50884"),
        Row::text(
            tr!("Longitude"),
            degrees(position.longitude),
            |config, text| {
                if let Some(value) = read(text) {
                    put(config, |position| position.longitude = value);
                }
            },
        )
        .example("-73.58781"),
    ];
    vec![
        Group::new(tr!("Où est la maison"), current).about(tr!(
            "Un module ne la connaît que si tu le lui permets, à dix kilomètres près ou exactement. Voir Modules > Permissions."
        )),
        Group::new(tr!("Choisir une ville"), towns()),
        Group::new(tr!("Saisir les coordonnées"), manual).advanced(),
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
