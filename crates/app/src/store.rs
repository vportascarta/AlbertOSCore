//! Magasin de modules : lit le catalogue du site et télécharge un module.
//!
//! L'empreinte prouve que le fichier est celui du catalogue, pas qui l'a écrit : comme un
//! fichier choisi à la main, un module téléchargé attend l'accord de la personne.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use std::time::Duration;

use albertos_admin::store::Offered;
use albertos_core::Error;
use albertos_host::{Category, Contract, Manifest};
use albertos_i18n::tr;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::shelf::numbers;
use crate::signature::{Proof, Signed, Trust};

/// Tailles maximales du catalogue et d'un module, celle de la page d'administration.
const MAX_CATALOGUE: usize = 4 * 1024 * 1024;
const MAX_MODULE: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 2 * 1024 * 1024;
/// Images et versions montrées pour un module.
const MAX_IMAGES: usize = 4;
const MAX_HISTORY: usize = 5;
/// Attente d'une connexion, puis d'une réponse entière.
const CONNECT: Duration = Duration::from_secs(10);
const WHOLE: Duration = Duration::from_mins(3);

type Texts = BTreeMap<String, String>;

/// Fiche d'un module dans `modules.json`, écrite par `AlbertOSModules` et rangée par
/// identifiant.
#[derive(Debug, Clone, Deserialize)]
struct Sheet {
    id: String,
    #[serde(rename = "nom")]
    name: Texts,
    #[serde(default)]
    description: Texts,
    version: String,
    /// Contrat que suit le module ; absent d'une fiche d'avant la v1.beta1.
    #[serde(default, rename = "contrat")]
    contract: String,
    #[serde(rename = "fichier")]
    file: String,
    #[serde(rename = "octets")]
    size: u64,
    sha256: String,
    /// Preuve qu'AlbertOS l'a signé, voir [`Trust`] ; vide pour un module d'un autre auteur.
    #[serde(default, rename = "certificat")]
    certificate: String,
    #[serde(default)]
    signature: String,
    #[serde(default, rename = "nouveautes")]
    notes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default, rename = "guide")]
    guide: Texts,
    /// Ce que le module dit de lui-même, dans toutes les langues ; absent d'une ancienne fiche.
    #[serde(default, rename = "manifeste")]
    manifest: Value,
}

impl Sheet {
    fn is_signed(&self, trust: &Trust) -> bool {
        let file = Signed {
            id: &self.id,
            version: &self.version,
            contract: &self.contract,
            sha256: &self.sha256,
        };
        let proof = Proof {
            certificate: &self.certificate,
            signature: &self.signature,
        };
        trust.accepts(&file, &proof)
    }
}

/// Modules offerts à l'adresse `base`, textes en `language`.
///
/// # Errors
///
/// Échoue si le site est injoignable ou si son catalogue est illisible.
pub async fn list(base: &str, language: &str) -> Result<Vec<Offered>, Error> {
    let sheets = catalogue(base).await?;
    let trust = Trust::of_device();
    Ok(sheets
        .into_values()
        .map(|sheet| offered(sheet, &trust, language))
        .collect())
}

fn offered(sheet: Sheet, trust: &Trust, language: &str) -> Offered {
    let text = |texts: &Texts| choose(texts, language).cloned();
    let mut history: Vec<(String, Vec<String>)> = sheet
        .notes
        .iter()
        .filter_map(|(version, notes)| Some((version.clone(), choose(notes, language)?.clone())))
        .collect();
    history.sort_by_key(|(version, _)| Reverse(numbers(version)));
    history.truncate(MAX_HISTORY);
    let latest = history
        .iter()
        .find(|(version, _)| *version == sheet.version);
    // Une fiche mal décrite n'empêche pas d'installer : elle en dit seulement moins.
    let manifest = Manifest::parse(&sheet.manifest.to_string(), language).ok();
    let manifest = manifest.filter(|manifest| manifest.id == sheet.id);
    let images = sheet.images.iter().filter(|file| is_image(file));
    let shown = manifest.as_ref();
    Offered {
        name: text(&sheet.name).unwrap_or_else(|| sheet.id.clone()),
        description: text(&sheet.description).unwrap_or_default(),
        notes: latest.map_or_else(Vec::new, |(_, notes)| notes.clone()),
        contract: Contract::new(&sheet.contract),
        signed: sheet.is_signed(trust),
        author: shown.map_or_else(String::new, |it| it.author.clone()),
        category: shown.map_or(Category::Other, |it| it.category),
        icon: shown.map_or_else(String::new, |it| it.icon.clone()),
        images: images.take(MAX_IMAGES).cloned().collect(),
        // Ouverte par un lien : rien d'autre qu'une page Web.
        guide: text(&sheet.guide)
            .filter(|address| address.starts_with("https://"))
            .unwrap_or_default(),
        id: sheet.id,
        version: sheet.version,
        size: sheet.size,
        history,
        manifest,
    }
}

/// Image du magasin nommée `file`, en PNG.
///
/// # Errors
///
/// Échoue si le nom n'est pas celui d'une image, ou si elle n'arrive pas.
pub async fn image(base: &str, file: &str) -> Result<Vec<u8>, Error> {
    if !is_image(file) {
        return Err(unreadable());
    }
    let content = download(base, file, MAX_IMAGE).await?;
    if !content.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(unreadable());
    }
    Ok(content)
}

/// Liste `file` des applications signalées, à contrôler.
pub(crate) async fn reported(base: &str, file: &str) -> Result<Vec<u8>, Error> {
    download(base, file, crate::reported::MOST).await
}

/// Un nom, jamais un chemin ni une autre adresse.
fn is_plain(file: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_".contains(&byte);
    file.bytes().all(plain) && !file.starts_with('.')
}

fn is_image(file: &str) -> bool {
    is_plain(file) && Path::new(file).extension().is_some_and(|end| end == "png")
}

/// Télécharge le module d'identifiant `id` ; rend le contenu dont l'empreinte est celle du catalogue.
///
/// # Errors
///
/// Échoue si le module n'est plus offert ou si le fichier n'est pas celui annoncé.
pub async fn fetch(base: &str, id: &str) -> Result<Vec<u8>, Error> {
    let mut sheets = catalogue(base).await?;
    let sheet = sheets.remove(id).ok_or_else(gone)?;
    get(base, &sheet).await
}

/// Télécharge la version `version` du module `id`, seulement si AlbertOS l'a signée.
///
/// # Errors
///
/// Échoue comme [`fetch`], ou si cette version signée n'est plus offerte : le magasin a pu
/// changer depuis qu'il a été lu.
pub async fn fetch_signed(base: &str, id: &str, version: &str) -> Result<Vec<u8>, Error> {
    let mut sheets = catalogue(base).await?;
    let trust = Trust::of_device();
    let sheet = sheets.remove(id);
    let sheet = sheet.filter(|sheet| sheet.version == version && sheet.is_signed(&trust));
    get(base, &sheet.ok_or_else(gone)?).await
}

fn gone() -> Error {
    Error::config(tr!("Cette application n’est plus dans le magasin"))
}

async fn get(base: &str, sheet: &Sheet) -> Result<Vec<u8>, Error> {
    if !is_plain(&sheet.file) {
        return Err(unreadable());
    }
    let content = download(base, &sheet.file, MAX_MODULE).await?;
    let digest = Sha256::digest(&content);
    let mut found = String::new();
    for byte in digest {
        write!(found, "{byte:02x}").expect("écrire dans une chaîne n'échoue pas");
    }
    if !found.eq_ignore_ascii_case(&sheet.sha256) {
        return Err(Error::config(tr!(
            "Le fichier reçu n’est pas celui que le magasin annonce"
        )));
    }
    Ok(content)
}

async fn catalogue(base: &str) -> Result<BTreeMap<String, Sheet>, Error> {
    let content = download(base, "modules.json", MAX_CATALOGUE).await?;
    let mut sheets: BTreeMap<String, Sheet> =
        serde_json::from_slice(&content).map_err(|error| unreadable().with_source(error))?;
    // Rangé sous un autre identifiant que le sien, un module passerait pour un autre.
    sheets.retain(|id, sheet| *id == sheet.id);
    Ok(sheets)
}

async fn download(base: &str, file: &str, most: usize) -> Result<Vec<u8>, Error> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return Err(Error::config(tr!(
            "Aucune adresse n’est réglée pour les versions et les applications"
        )));
    }
    let lost = |error| Error::config(tr!("Magasin injoignable")).with_source(error);
    let client = Client::builder()
        // Sans nom, un pare-feu nous prend pour un robot et bannit l'adresse de la maison.
        .user_agent(albertos_core::USER_AGENT)
        .connect_timeout(CONNECT)
        .timeout(WHOLE)
        .build()
        .map_err(lost)?;
    let request = client.get(format!("{base}/{file}")).send();
    let mut response = request.await.map_err(lost)?;
    if response.status() == StatusCode::NOT_FOUND {
        return Err(Error::config(tr!(
            "Il n’y a pas de magasin à cette adresse"
        )));
    }
    if response.status() == StatusCode::FORBIDDEN {
        return Err(Error::config(tr!(
            "Le serveur du magasin refuse l’accès (403) : son pare-feu bloque peut-être cette adresse"
        )));
    }
    if let Err(error) = response.error_for_status_ref() {
        return Err(lost(error));
    }
    let mut content = Vec::new();
    // Par morceaux : la taille annoncée peut mentir.
    while let Some(part) = response.chunk().await.map_err(lost)? {
        if content.len() + part.len() > most {
            return Err(Error::config(tr!("Le fichier du magasin est trop gros")));
        }
        content.extend_from_slice(&part);
    }
    Ok(content)
}

fn unreadable() -> Error {
    Error::config(tr!("Catalogue du magasin illisible"))
}

/// Texte de `language`, sinon le français, sinon l'anglais.
fn choose<'a, T>(texts: &'a BTreeMap<String, T>, language: &str) -> Option<&'a T> {
    let base = language.split(['-', '_']).next().unwrap_or_default();
    [base, "fr", "en"].iter().find_map(|code| texts.get(*code))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use albertos_host::Support;

    use super::*;

    /// Sert ces fichiers et rend leur adresse.
    async fn site(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0; 2048];
                let length = stream.read(&mut request).await.unwrap();
                let line = String::from_utf8_lossy(&request[..length]).into_owned();
                let path = line.split(' ').nth(1).unwrap_or_default();
                let found = files.iter().find(|(name, _)| path == format!("/{name}"));
                let named = line.contains(albertos_core::USER_AGENT);
                let (status, body) = match found {
                    _ if !named => ("403 Forbidden", &b""[..]),
                    Some((_, body)) if body == b"interdit" => ("403 Forbidden", &b""[..]),
                    Some((_, body)) => ("200 OK", body.as_slice()),
                    None => ("404 Not Found", &b""[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).await.unwrap();
                stream.write_all(body).await.unwrap();
            }
        });
        format!("http://{address}/")
    }

    fn sheet(id: &str, file: &str, sha256: &str, contract: &str) -> String {
        format!(
            r#""{id}":{{"id":"{id}","nom":{{"fr":"Météo","en":"Weather"}},"description":{{"fr":"Le temps"}},
                "version":"0.2.0","contrat":"{contract}","fichier":"{file}","octets":3,"sha256":"{sha256}",
                "images":["meteo-1.png","../x.png","a.svg"],"guide":{{"fr":"https://a.ca/fr","en":"javascript:x"}},
                "manifeste":{{"id":"{id}","name":{{"fr":"Météo","en":"Weather"}},"author":"Albert","category":"info","icon":"sun"}},
                "nouveautes":{{"0.2.0":{{"fr":["Neige"],"en":["Snow"]}},"0.1.0":{{"fr":["Début"]}}}}}}"#
        )
    }

    // printf abc | sha256sum
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[tokio::test]
    async fn lit_le_magasin_et_verifie_le_fichier() {
        let current = Contract::current().version;
        // La fiche d'un module, rangée sous un nom emprunté.
        let borrowed = sheet("a.meteo", "meteo-0.2.0.wasm", ABC, "");
        let sheets = [
            sheet("a.meteo", "meteo-0.2.0.wasm", ABC, &current),
            sheet("a.abime", "abime.wasm", ABC, ""),
            sheet("a.futur", "meteo-0.2.0.wasm", ABC, "999.0.0"),
            sheet("a.ailleurs", "../secret", ABC, ""),
            borrowed.replacen("a.meteo", "a.faux", 1),
        ];
        let catalogue = format!("{{{}}}", sheets.join(","));
        let base = site(vec![
            ("modules.json", catalogue.into_bytes()),
            ("meteo-0.2.0.wasm", b"abc".to_vec()),
            ("abime.wasm", b"abd".to_vec()),
            ("meteo-1.png", b"<svg>".to_vec()),
            ("bon.png", b"\x89PNG\r\n\x1a\nsuite".to_vec()),
        ])
        .await;
        let offered = list(&base, "en-US").await.unwrap();
        let find = |id: &str| offered.iter().find(|module| module.id == id).unwrap();
        let meteo = find("a.meteo");
        // Sans traduction, le français.
        assert_eq!(
            (meteo.name.as_str(), meteo.description.as_str()),
            ("Weather", "Le temps")
        );
        assert_eq!(meteo.notes, ["Snow"]);
        // La plus récente d'abord ; sans traduction, le français.
        let versions: Vec<_> = meteo.history.iter().map(|(version, _)| version).collect();
        assert_eq!(versions, ["0.2.0", "0.1.0"]);
        assert_eq!(
            (meteo.category, meteo.icon.as_str()),
            (Category::Info, "sun")
        );
        assert_eq!(meteo.manifest.as_ref().unwrap().name, "Weather");
        // Ni un chemin, ni une autre sorte de fichier, ni un lien piégé.
        assert_eq!(
            (meteo.images.as_slice(), meteo.guide.as_str()),
            (&["meteo-1.png".to_owned()][..], "")
        );
        image(&base, "meteo-1.png").await.unwrap_err();
        assert!(image(&base, "bon.png").await.unwrap().ends_with(b"suite"));
        assert_eq!(meteo.contract, Contract::current());
        assert_eq!(find("a.futur").contract.support, Support::TooNew);
        // Une fiche d'avant les contrats en a un trop ancien.
        assert_eq!(find("a.abime").contract.support, Support::Outdated);
        assert_eq!(fetch(&base, "a.meteo").await.unwrap(), b"abc");
        // Sans signature, rien ne s'installe tout seul.
        assert!(!meteo.signed);
        fetch_signed(&base, "a.meteo", "0.2.0").await.unwrap_err();
        for refused in ["a.abime", "a.ailleurs", "a.absent", "a.faux"] {
            fetch(&base, refused).await.unwrap_err();
        }
    }

    #[tokio::test]
    async fn dit_pourquoi_le_magasin_manque() {
        list("", "fr").await.unwrap_err();
        let empty = site(vec![]).await;
        list(&empty, "fr").await.unwrap_err();
        let broken = site(vec![("modules.json", b"{".to_vec())]).await;
        list(&broken, "fr").await.unwrap_err();
        let closed = site(vec![("modules.json", b"interdit".to_vec())]).await;
        let refused = list(&closed, "fr").await.unwrap_err();
        assert!(refused.message().contains("403"), "{refused}");
    }
}
