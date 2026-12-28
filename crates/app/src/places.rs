//! Recherche d'une ville, pour indiquer où est la maison sans recopier de coordonnées.
//!
//! Rien ne part avant que la personne demande cette recherche : Open-Meteo reçoit alors les
//! mots saisis, et rien d'autre.

use std::time::Duration;

use albertos_admin::Place;
use albertos_core::Error;
use albertos_core::config::Position;
use albertos_i18n::tr;
use reqwest::Client;
use serde::Deserialize;

const SERVICE: &str = "https://geocoding-api.open-meteo.com/v1/search";
const WAIT: Duration = Duration::from_secs(10);
const MOST: &str = "8";

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    results: Vec<Found>,
}

#[derive(Debug, Deserialize)]
struct Found {
    name: String,
    latitude: f64,
    longitude: f64,
    #[serde(default)]
    country_code: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    admin1: String,
}

impl From<Found> for Place {
    fn from(found: Found) -> Self {
        let parts = [&found.admin1, &found.country];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        Self {
            about: parts.cloned().collect::<Vec<_>>().join(", "),
            position: Position {
                place: found.name,
                country: found.country_code,
                latitude: found.latitude.into(),
                longitude: found.longitude.into(),
            },
        }
    }
}

/// Villes dont le nom ressemble à `text`.
///
/// # Errors
///
/// Échoue si le service ne répond pas.
pub async fn search(text: &str, language: &str) -> Result<Vec<Place>, Error> {
    let text = text.trim();
    if text.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let unreachable = |error: reqwest::Error| {
        Error::tool(tr!("La recherche de ville ne répond pas")).with_source(error.without_url())
    };
    let client = Client::builder()
        .user_agent(albertos_core::USER_AGENT)
        .timeout(WAIT)
        .build()
        .map_err(unreachable)?;
    let question = [
        ("name", text),
        ("count", MOST),
        ("language", language),
        ("format", "json"),
    ];
    let mut url = url::Url::parse(SERVICE).map_err(|error| {
        Error::tool(tr!("La recherche de ville ne répond pas")).with_source(error)
    })?;
    url.query_pairs_mut().extend_pairs(question);
    let answer = client.get(url).send().await.map_err(unreachable)?;
    let answer = answer.error_for_status().map_err(unreachable)?;
    let answer: Answer = answer.json().await.map_err(unreachable)?;
    Ok(answer.results.into_iter().map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_une_reponse_du_service() {
        let answer = r#"{"results":[{"id":6077243,"name":"Montréal","latitude":45.50884,"longitude":-73.58781,
            "country_code":"CA","country":"Canada","admin1":"Québec"},
            {"name":"Montréal","latitude":43.2,"longitude":2.13}],"generationtime_ms":0.5}"#;
        let answer: Answer = serde_json::from_str(answer).unwrap();
        let found: Vec<Place> = answer.results.into_iter().map(Into::into).collect();
        assert_eq!(found[0].about, "Québec, Canada");
        assert_eq!(found[0].position.country, "CA");
        assert_eq!(found[1].about, "");
        // Rien trouvé, le service n'écrit pas la liste.
        let none: Answer = serde_json::from_str(r#"{"generationtime_ms":0.5}"#).unwrap();
        assert_eq!(none.results.len(), 0);
    }
}
