//! Recherche d'une adresse ou d'une ville, pour indiquer où est la maison sans recopier de
//! coordonnées.
//!
//! Rien ne part avant que la personne demande cette recherche : `OpenStreetMap` (Nominatim)
//! reçoit alors les mots saisis, puis le nom de la ville trouvée, et rien d'autre.

use std::time::Duration;

use albertos_admin::Place;
use albertos_core::Error;
use albertos_core::config::{Degrees, Position};
use albertos_i18n::tr;
use reqwest::Client;
use serde::Deserialize;

const SERVICE: &str = "https://nominatim.openstreetmap.org/search";
const WAIT: Duration = Duration::from_secs(10);
/// Le service demande de ne pas l'interroger plus d'une fois par seconde.
const POLITE: Duration = Duration::from_millis(1_100);
const MOST: &str = "8";
/// Pays où le numéro précède la rue.
const NUMBER_FIRST: [&str; 9] = ["AU", "CA", "FR", "GB", "IE", "LU", "MC", "NZ", "US"];

#[derive(Debug, Deserialize)]
struct Found {
    lat: String,
    lon: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: Address,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Address {
    house_number: String,
    road: String,
    city: String,
    town: String,
    village: String,
    municipality: String,
    hamlet: String,
    state: String,
    postcode: String,
    country: String,
    country_code: String,
}

impl Address {
    /// Ville, quel que soit le mot du pays pour elle.
    fn city(&self) -> &str {
        let names = [
            &self.city,
            &self.town,
            &self.village,
            &self.municipality,
            &self.hamlet,
        ];
        names
            .into_iter()
            .find(|name| !name.is_empty())
            .map_or("", String::as_str)
    }
}

/// Assemble ce qui n'est pas vide.
fn joined(parts: &[&str], between: &str) -> String {
    let parts = parts.iter().copied().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(between)
}

impl Found {
    fn point(&self) -> Option<[Degrees; 2]> {
        let read = |text: &str| text.parse::<f64>().ok().filter(|one| one.is_finite());
        Some([read(&self.lat)?.into(), read(&self.lon)?.into()])
    }

    fn place(self) -> Option<Place> {
        let [latitude, longitude] = self.point()?;
        let address = &self.address;
        let country = address.country_code.to_uppercase();
        let city = match address.city() {
            "" => self.name.as_str(),
            city => city,
        };
        if city.is_empty() {
            return None;
        }
        let street = if NUMBER_FIRST.contains(&country.as_str()) {
            joined(&[&address.house_number, &address.road], " ")
        } else {
            joined(&[&address.road, &address.house_number], " ")
        };
        let region = joined(&[&address.state, &address.postcode], " ");
        let full = if street.is_empty() {
            String::new()
        } else {
            joined(&[&street, city, &region, &address.country], ", ")
        };
        let about = if street.is_empty() {
            joined(&[&address.state, &address.country], ", ")
        } else {
            joined(&[city, &region, &address.country], ", ")
        };
        Some(Place {
            about,
            position: Position {
                place: city.to_owned(),
                country,
                latitude,
                longitude,
                // Une ville est son propre centre ; celui d'une adresse se cherche ensuite.
                centre: street.is_empty().then_some([latitude, longitude]),
                address: full,
            },
        })
    }
}

fn unreachable(error: reqwest::Error) -> Error {
    Error::tool(tr!("La recherche d’adresse ne répond pas")).with_source(error.without_url())
}

async fn ask(client: &Client, question: &[(&str, &str)]) -> Result<Vec<Found>, Error> {
    let mut url = url::Url::parse(SERVICE).map_err(|error| {
        Error::tool(tr!("La recherche d’adresse ne répond pas")).with_source(error)
    })?;
    url.query_pairs_mut()
        .extend_pairs(question)
        .extend_pairs([("format", "jsonv2"), ("addressdetails", "1")]);
    let answer = client.get(url).send().await.map_err(unreachable)?;
    let answer = answer.error_for_status().map_err(unreachable)?;
    answer.json().await.map_err(unreachable)
}

/// Adresses et villes qui répondent à `text`.
///
/// # Errors
///
/// Échoue si le service ne répond pas.
pub async fn search(text: &str, language: &str) -> Result<Vec<Place>, Error> {
    let text = text.trim();
    if text.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let client = Client::builder()
        .user_agent(albertos_core::USER_AGENT)
        .timeout(WAIT)
        .build()
        .map_err(unreachable)?;
    let question = [("q", text), ("limit", MOST), ("accept-language", language)];
    let found = ask(&client, &question).await?;
    let mut places = choose(found);
    // Le centre de la ville, pour un module à qui l'on ne donne qu'elle. Sans lui, la position
    // est seulement arrondie.
    let wanted = places.iter().find(|place| place.position.centre.is_none());
    if let Some(Position { place, country, .. }) = wanted.map(|place| place.position.clone()) {
        tokio::time::sleep(POLITE).await;
        let question = [
            ("city", place.as_str()),
            ("countrycodes", &country.to_lowercase()),
            ("limit", "1"),
        ];
        let centre = ask(&client, &question).await.ok();
        let centre = centre.and_then(|found| found.first()?.point());
        for one in &mut places {
            let same = one.position.place == place && one.position.country == country;
            if same && one.position.centre.is_none() {
                one.position.centre = centre.filter(|centre| near(*centre, &one.position));
            }
        }
    }
    Ok(places)
}

/// Une ville du même nom peut être à l'autre bout du pays : à un degré près.
fn near([north, east]: [Degrees; 2], position: &Position) -> bool {
    let far = |a: Degrees, b: Degrees| (f64::from(a) - f64::from(b)).abs() > 1.0;
    !far(north, position.latitude) && !far(east, position.longitude)
}

/// Lieux lisibles, chacun une fois.
fn choose(found: Vec<Found>) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for place in found.into_iter().filter_map(Found::place) {
        let same = |known: &Place| {
            (&known.position.address, &known.position.place, &known.about)
                == (&place.position.address, &place.position.place, &place.about)
        };
        if !places.iter().any(same) {
            places.push(place);
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_une_adresse_et_une_ville() {
        let answer = r#"[
            {"lat":"45.5088382","lon":"-73.5541420","name":"Hôtel de Ville","address":{"house_number":"275",
             "road":"Rue Notre-Dame Est","city":"Montréal","state":"Québec","postcode":"H2Y 1G8",
             "country":"Canada","country_code":"ca"}},
            {"lat":"45.5088","lon":"-73.5541","address":{"house_number":"275","road":"Rue Notre-Dame Est",
             "city":"Montréal","state":"Québec","postcode":"H2Y 1G8","country":"Canada","country_code":"ca"}},
            {"lat":"41.9","lon":"12.5","address":{"road":"Via Nazionale","house_number":"7","city":"Roma",
             "country":"Italia","country_code":"it"}},
            {"lat":"46.11","lon":"-74.59","name":"Mont-Tremblant","address":{"town":"Mont-Tremblant",
             "state":"Québec","country":"Canada","country_code":"ca"}},
            {"lat":"rien","lon":"0"}]"#;
        let places = choose(serde_json::from_str(answer).unwrap());
        assert_eq!(places.len(), 3);
        let house = &places[0].position;
        assert_eq!(
            house.address,
            "275 Rue Notre-Dame Est, Montréal, Québec H2Y 1G8, Canada"
        );
        assert_eq!((house.place.as_str(), house.centre), ("Montréal", None));
        assert_eq!(places[0].about, "Montréal, Québec H2Y 1G8, Canada");
        assert!(
            places[1]
                .position
                .address
                .starts_with("Via Nazionale 7, Roma")
        );
        let town = &places[2];
        assert_eq!(town.about, "Québec, Canada");
        assert_eq!(town.position.address, "");
        assert_eq!(
            town.position.centre,
            Some([town.position.latitude, town.position.longitude])
        );
        assert!(near([45.5.into(), (-73.6).into()], house));
        assert!(!near([49.0.into(), (-73.6).into()], house));
    }

    #[tokio::test]
    #[ignore = "interroge OpenStreetMap"]
    async fn trouve_une_vraie_adresse() {
        let found = search("275 rue Notre-Dame Est, Montréal", "fr")
            .await
            .unwrap();
        assert_eq!(found[0].position.place, "Montréal");
        assert!(found[0].position.centre.is_some());
    }
}
