use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::{Secret, Slot};
use albertos_core::database::Search;
use albertos_core::discover::{self, Sort};
use albertos_core::icon;
use albertos_core::journal::Journal;
use albertos_core::memory::Edit;
use albertos_core::menu::MENU;
use albertos_core::people::{Place as Where, Who, owner_of};
use albertos_core::reminder::Action;
use albertos_core::vault::Content;
use albertos_host::{Asking, Gesture, Permission};
use albertos_i18n::{Language, tr};
use albertos_local::WORD_MOST;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::{Instant, sleep};

use crate::pass::{Refusal, token as new_token};
use crate::secure::{Identity, Peer, SecureListener};
use crate::{Backend, Change, Supply, device, secrets};

/// Durée d'une tentative d'entrée : rend les essais en série inutiles.
const LOGIN_DELAY: Duration = Duration::from_secs(1);
/// Échecs permis avant de faire patienter, puis durée de l'attente : elle double à
/// chaque échec suivant.
const FREE_TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(30);
const MAX_WAIT: Duration = Duration::from_mins(15);
/// Appareils dont les échecs sont retenus.
const MAX_WATCHED: usize = 256;
/// Une session s'arrête après ce temps sans visite, et de toute façon après ce total.
const SESSION_IDLE: Duration = Duration::from_hours(1);
const SESSION_LIFE: Duration = Duration::from_hours(12);
/// Navigateurs connectés en même temps ; le plus ancien cède sa place.
const MAX_SESSIONS: usize = 8;
/// Taille maximale d'un module envoyé.
const MAX_MODULE: usize = 64 * 1024 * 1024;
const COOKIE: &str = "albertos";
/// Cookie du téléphone relié par un code QR : il n'ouvre pas l'administration.
const PASS: &str = "albertos-pass";

/// Fichiers de la page ; ils ne contiennent aucune donnée de l'appareil.
const FILES: [(&str, &str, &str); 22] = [
    ("/", "text/html", include_str!("../web/index.html")),
    ("/pass", "text/html", include_str!("../web/pass.html")),
    ("/compte", "text/html", include_str!("../web/account.html")),
    (
        "/account.js",
        "text/javascript",
        include_str!("../web/account.js"),
    ),
    (
        "/pass.js",
        "text/javascript",
        include_str!("../web/pass.js"),
    ),
    ("/style.css", "text/css", include_str!("../web/style.css")),
    (
        "/theme.js",
        "text/javascript",
        include_str!("../web/theme.js"),
    ),
    ("/app.js", "text/javascript", include_str!("../web/app.js")),
    ("/ui.js", "text/javascript", include_str!("../web/ui.js")),
    (
        "/home.js",
        "text/javascript",
        include_str!("../web/home.js"),
    ),
    (
        "/settings.js",
        "text/javascript",
        include_str!("../web/settings.js"),
    ),
    (
        "/lists.js",
        "text/javascript",
        include_str!("../web/lists.js"),
    ),
    (
        "/conversations.js",
        "text/javascript",
        include_str!("../web/conversations.js"),
    ),
    (
        "/memory.js",
        "text/javascript",
        include_str!("../web/memory.js"),
    ),
    (
        "/people.js",
        "text/javascript",
        include_str!("../web/people.js"),
    ),
    (
        "/credentials.js",
        "text/javascript",
        include_str!("../web/credentials.js"),
    ),
    (
        "/tasks.js",
        "text/javascript",
        include_str!("../web/tasks.js"),
    ),
    (
        "/hardware.js",
        "text/javascript",
        include_str!("../web/hardware.js"),
    ),
    (
        "/journal.js",
        "text/javascript",
        include_str!("../web/journal.js"),
    ),
    (
        "/webawesome.js",
        "text/javascript",
        include_str!("../web/vendor/webawesome.js"),
    ),
    (
        "/webawesome.css",
        "text/css",
        include_str!("../web/vendor/webawesome.css"),
    ),
    (
        "/icons.svg",
        "image/svg+xml",
        include_str!("../web/vendor/icons.svg"),
    ),
];

struct Admin {
    backend: Arc<dyn Backend>,
    sessions: Mutex<Vec<Session>>,
    failures: Mutex<HashMap<IpAddr, Failures>>,
}

struct Session {
    token: String,
    key: Key,
    opened: Instant,
    seen: Instant,
}

/// Ce qui a ouvert une session. Le changer la ferme.
#[derive(Clone, PartialEq)]
enum Key {
    /// Le code de l'appareil, tant qu'aucun profil n'existe.
    Code(Secret),
    /// Une personne, et la marque de son NIP et de ses droits.
    Person(String, u64),
}

impl Key {
    /// Pour qui elle vaut encore.
    fn who(&self, backend: &dyn Backend) -> Option<Who> {
        let people = backend.people();
        match self {
            Self::Code(code) => {
                let good = people.is_empty() && *code == backend.config().admin.code;
                good.then_some(Who::Anyone)
            }
            Self::Person(id, stamp) => {
                let person = people.find(id)?;
                (person.stamp == *stamp).then(|| person.who())
            }
        }
    }
}

/// Échecs d'un appareil. Chacun a les siens : un autre ne peut pas te bloquer.
#[derive(Clone, Copy)]
struct Failures {
    count: u32,
    until: Instant,
}

impl Admin {
    /// Oublie les échecs d'un appareil qui vient de donner le bon secret.
    fn forgive(&self, peer: IpAddr) {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures.remove(&peer);
    }

    /// Compte un essai avant de le juger : en envoyer cent à la fois n'aide pas.
    fn try_from(&self, peer: IpAddr) -> Result<(), Duration> {
        let now = Instant::now();
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        if !failures.contains_key(&peer) && failures.len() >= MAX_WATCHED {
            // Oublie celui dont l'attente finit la première.
            let oldest = failures.iter().min_by_key(|(_, known)| known.until);
            if let Some(oldest) = oldest.map(|(peer, _)| *peer) {
                failures.remove(&oldest);
            }
        }
        let known = failures.entry(peer).or_insert(Failures {
            count: 0,
            until: now,
        });
        if known.until > now {
            return Err(known.until - now);
        }
        if now - known.until > MAX_WAIT {
            known.count = 0;
        }
        known.count += 1;
        let doubled = known.count.checked_sub(FREE_TRIES);
        known.until = now
            + doubled.map_or(LOGIN_DELAY, |times| {
                (WAIT * 2_u32.pow(times.min(10))).min(MAX_WAIT)
            });
        Ok(())
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Vec<Session>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|session| {
            session.seen.elapsed() < SESSION_IDLE && session.opened.elapsed() < SESSION_LIFE
        });
        sessions
    }
}

type Shared = State<Arc<Admin>>;
/// L'appareil, vu et réglé par la personne qui a ouvert la session.
type Seen = Extension<Arc<dyn Backend>>;

/// Sert la page sur `listener` jusqu'à une erreur du réseau.
///
/// # Errors
///
/// Échoue si le port ne peut plus accepter de connexion.
pub async fn serve(
    listener: TcpListener,
    backend: Arc<dyn Backend>,
    identity: Identity,
) -> std::io::Result<()> {
    let admin = Arc::new(Admin {
        backend,
        sessions: Mutex::default(),
        failures: Mutex::default(),
    });
    // Chacun n'y voit et n'y change que ce qui est à lui.
    let personal = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/menu", get(menu))
        .route("/api/people", get(people).post(alter))
        .route("/api/find", post(find))
        .route("/api/memory", get(memory).post(retain))
        .route("/api/config", get(read).put(write))
        .route("/api/device", get(read_device))
        .route("/api/modules", get(modules))
        .route("/api/modules/{id}/data", delete(erase))
        .route("/api/modules/{id}/lists/{list}", get(list))
        .route("/api/modules/{id}/lists/{list}/{gesture}", post(edit))
        .route("/api/permissions", get(permissions))
        .route("/api/credentials", get(credentials))
        .route(
            "/api/credentials/{id}",
            put(replace_credential)
                .delete(remove_credential)
                .patch(give_credential),
        )
        .route(
            "/api/credentials/{module}/{need}",
            post(supply).delete(refuse),
        )
        .route("/api/accounts", post(begin))
        .route("/api/home", get(todo))
        .route("/api/modules/{id}/restart", post(restart))
        .route("/api/works", get(works))
        .route("/api/works/{id}", delete(stop_work))
        .route("/api/reminders", get(reminders))
        .route("/api/reminders/{id}", delete(cancel).post(run_now))
        .route("/api/conversations", get(conversations).delete(forget))
        .route("/api/conversations/{id}", get(conversation))
        .route("/api/conversations/{id}/sound", get(sound));
    let reserved = Router::new()
        .route("/api/device/{request}", post(ask))
        .route("/api/hardware", get(hardware))
        .route("/api/hardware/load", get(load))
        .route(
            "/api/modules/{id}",
            put(install)
                .delete(uninstall)
                .layer(DefaultBodyLimit::max(MAX_MODULE)),
        )
        .route("/api/modules/{id}/agree", post(agree))
        .route("/api/store", get(store))
        .route("/api/store/images/{file}", get(store_image))
        .route("/api/store/{id}", post(install_from_store))
        .route("/api/places", post(places))
        .route("/api/voice", get(voices))
        .route("/api/voice/{id}", post(install_voice).delete(remove_voice))
        .route(
            "/api/voice/words/{text}",
            put(add_word).layer(DefaultBodyLimit::max(WORD_MOST)),
        )
        .route("/api/reads", get(reads))
        .route("/api/reads/{slot}", post(try_model))
        .route("/api/journal", get(journal).delete(clear_journal))
        .route("/api/journal/search", get(search_journal))
        .layer(from_fn(only_admin));
    let private = personal
        .merge(reserved)
        .layer(from_fn_with_state(Arc::clone(&admin), check));
    // Le téléphone relié par un code QR n'a que ces adresses, et `/api/account` au retour d'un
    // service, qui lit aussi la session d'un navigateur entré avec le code.
    let mut app = Router::new()
        .route("/api/login", post(login))
        .route("/api/pass", post(redeem).get(task))
        .route("/api/pass/answer", post(fill))
        .route("/api/pass/account", post(begin_by_phone))
        .route("/api/account", post(finish));
    for (path, kind, content) in FILES {
        app = app.route(path, get(move || file(kind, content)));
    }
    let app = app.route("/lang.js", get(texts));
    let app = app.merge(private).layer(from_fn(harden)).with_state(admin);
    let listener = SecureListener::new(listener, identity)?;
    axum::serve(listener, app.into_make_service_with_connect_info::<Peer>()).await
}

#[expect(clippy::unused_async, reason = "axum attend une fonction asynchrone")]
async fn file(kind: &'static str, content: &'static str) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, format!("{kind}; charset=utf-8"))],
        content,
    )
}

/// Langue et textes de la page, donnés aussi avant l'entrée : ils ne disent rien d'autre
/// de l'appareil.
async fn texts(State(admin): Shared) -> impl IntoResponse {
    let language = Language::from_code(&admin.backend.config().language);
    let names: Vec<_> = Language::all()
        .map(|known| (known.code(), known.name()))
        .collect();
    let script = format!(
        "export const language = {:?};\nexport const locale = {:?};\n\
         export const languages = {};\nexport const profiles = {};\nexport const texts = {};\n",
        language.code(),
        language.locale(),
        json!(names),
        // Dit seulement s'il faut un prénom et un NIP, ou le code de l'écran.
        !admin.backend.people().is_empty(),
        language.page()
    );
    let kind = "text/javascript; charset=utf-8";
    ([(header::CONTENT_TYPE, kind)], script)
}

/// Menu des réglages, avec le dessin de ses icônes : le même qu'à l'écran pour la même
/// personne.
async fn menu(Extension(backend): Seen) -> Json<Value> {
    let who = backend.who();
    let drawn = |name: &str| {
        icon::find(name).map(|icon| json!({ "stroke": icon.stroke, "fill": icon.fill }))
    };
    let sections = MENU.iter().map(|section| {
        // La page elle-même laisse de côté celles du système, sur un ordinateur.
        // Sa taille, son volume et le Bluetooth se règlent devant lui, ou par un administrateur.
        let pages = section
            .shown(true, &who)
            .filter(|page| who.is_admin() || !page.admits(&Who::Guest));
        let pages = pages.map(|page| {
            json!({
                "id": page.id,
                "title": page.title(),
                "words": page.words(),
                "system": page.system,
                "icon": drawn(page.icon),
            })
        });
        json!({
            "id": section.id,
            "title": section.title(),
            "icon": drawn(section.icon),
            "pages": pages.collect::<Vec<_>>(),
        })
    });
    // Une section vide n'a rien à ouvrir.
    let sections = sections.filter(|section| section["pages"] != json!([]));
    Json(sections.collect())
}

/// Permissions qu'un module peut demander, avec leur explication : la même qu'à l'écran.
async fn permissions() -> Json<Value> {
    let known = Permission::ALL.into_iter();
    let known =
        known.map(|one| json!({ "name": one.name(), "title": one.title(), "about": one.about() }));
    Json(known.collect())
}

async fn credentials(Extension(backend): Seen) -> Response {
    let (kept, wanting) = (backend.credentials(), backend.wanting());
    Json(json!({ "kept": kept, "wanting": wanting })).into_response()
}

fn told(result: Result<(), Error>) -> Response {
    match result {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

async fn supply(
    Extension(backend): Seen,
    Path((module, need)): Path<(String, String)>,
    Json(given): Json<Supply>,
) -> Response {
    told(backend.supply(&module, &need, given))
}

async fn refuse(
    Extension(backend): Seen,
    Path((module, need)): Path<(String, String)>,
) -> Response {
    told(backend.refuse(&module, &need))
}

async fn replace_credential(
    Extension(backend): Seen,
    Path(id): Path<String>,
    Json(content): Json<Content>,
) -> Response {
    told(backend.replace_credential(&id, &content))
}

#[derive(Deserialize)]
struct Owner {
    owner: String,
}

async fn give_credential(
    Extension(backend): Seen,
    Path(id): Path<String>,
    Json(given): Json<Owner>,
) -> Response {
    told(backend.give_credential(&id, &given.owner))
}

async fn remove_credential(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    told(backend.remove_credential(&id))
}

#[derive(Deserialize)]
struct Lookup {
    text: String,
}

async fn places(Extension(backend): Seen, Json(lookup): Json<Lookup>) -> Response {
    match backend.places(&lookup.text).await {
        Ok(found) => Json(found).into_response(),
        Err(error) => refused(&error),
    }
}

/// Vrai si la page d'un autre site tente un changement. Le cookie ne la suit déjà pas ; ceci
/// l'arrête avant toute lecture. Un programme sans navigateur n'envoie aucun de ces en-têtes.
fn is_foreign(request: &Request) -> bool {
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        return false;
    }
    let read = |name: &str| request.headers().get(name)?.to_str().ok();
    if let Some(site) = read("sec-fetch-site") {
        return !matches!(site, "same-origin" | "none");
    }
    let host = request.uri().authority().map(Authority::as_str);
    let host = host.or_else(|| read("host"));
    read("origin").is_some_and(|origin| origin.strip_prefix("https://") != host)
}

async fn harden(request: Request, next: Next) -> Response {
    let mut response = if is_foreign(&request) {
        failure(
            StatusCode::FORBIDDEN,
            tr!("Cette demande vient d’un autre site"),
        )
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    for (name, value) in [
        // Web Awesome insère ses styles et lit ses icônes internes en `data:`. Les
        // scripts, eux, ne viennent que de l'appareil.
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; img-src 'self' data:; connect-src 'self' data:; \
             style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; form-action 'self'; \
             base-uri 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn failure(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn refused(error: &Error) -> Response {
    tracing::warn!(%error, "{}", tr!("administration : demande refusée"));
    failure(StatusCode::BAD_REQUEST, error.message())
}

/// Session ouverte de ce navigateur, s'il en a une.
fn session<'a>(admin: &Admin, headers: &'a HeaderMap) -> Option<(&'a str, Who)> {
    let token = cookie(headers, COOKIE)?;
    let mut sessions = admin.sessions();
    let mut sessions = sessions.iter_mut();
    let session = sessions.find(|session| session.token == token)?;
    let who = session.key.who(&*admin.backend)?;
    session.seen = Instant::now();
    Some((token, who))
}

/// `SameSite=Strict` empêche un autre site d'agir avec ce cookie.
async fn check(
    State(admin): Shared,
    headers: HeaderMap,
    mut request: Request,
    next: Next,
) -> Response {
    let who = session(&admin, &headers).map(|(_, who)| who);
    let Some(who) = who else {
        let message = if admin.backend.people().is_empty() {
            tr!("Entre le code affiché à l'écran")
        } else {
            tr!("Entre ton prénom et ton NIP")
        };
        return failure(StatusCode::UNAUTHORIZED, message);
    };
    request.extensions_mut().insert(admin.backend.seen_by(who));
    next.run(request).await
}

/// Ferme la route à qui ne règle pas l'appareil.
async fn only_admin(Extension(backend): Seen, request: Request, next: Next) -> Response {
    if backend.who().is_admin() {
        next.run(request).await
    } else {
        failure(StatusCode::FORBIDDEN, tr!("Réservé à un administrateur"))
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies
        .split(';')
        .find_map(|cookie| cookie.trim().strip_prefix(name)?.strip_prefix('='))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Login {
    /// Code de secours d'un administrateur, et son nouveau mot de passe.
    Rescue {
        name: String,
        rescue: Secret,
        secret: Secret,
    },
    /// Mot de passe d'un administrateur, ou NIP d'un membre.
    Person {
        name: String,
        secret: Secret,
    },
    Code {
        code: String,
    },
}

/// Ouvre une session à la personne, et rend son nouveau code de secours si l'ancien a servi.
fn enter(backend: &dyn Backend, login: &Login) -> Result<(Key, Option<String>), Response> {
    let forbidden = |message: &str| failure(StatusCode::FORBIDDEN, message);
    let people = backend.people();
    let (name, secret, rescue) = match login {
        Login::Code { code } => {
            let expected = backend.config().admin.code;
            let given = code.trim().to_ascii_uppercase();
            let good = people.is_empty()
                && !expected.is_empty()
                && given == expected.reveal().to_ascii_uppercase();
            if good {
                return Ok((Key::Code(expected), None));
            }
            return Err(forbidden(tr!("Ce code n'est pas le bon")));
        }
        Login::Person { name, secret } => (name, secret, None),
        Login::Rescue {
            name,
            rescue,
            secret,
        } => (name, secret, Some(rescue)),
    };
    // Ne dit pas lequel des deux est faux.
    let wrong = tr!("Ce prénom et ce mot de passe ne vont pas ensemble");
    let person = people.named(name).ok_or_else(|| {
        people.pretend();
        forbidden(wrong)
    })?;
    let code = match rescue {
        Some(code) => {
            let new = people.rescue(&person.id, code.reveal(), secret.reveal(), Where::Network);
            Some(new.map_err(|error| forbidden(error.message()))?)
        }
        None => match people.verify_remote(&person.id, secret.reveal()) {
            Ok(_) => None,
            Err(error) if error.message() == tr!("Ce n’est pas le bon NIP.") => {
                return Err(forbidden(wrong));
            }
            // Combien de temps attendre.
            Err(error) => return Err(forbidden(error.message())),
        },
    };
    let person = people.find(&person.id).ok_or_else(|| forbidden(wrong))?;
    Ok((Key::Person(person.id, person.stamp), code))
}

fn too_many(wait: Duration) -> Response {
    let message = tr!(
        "Trop d'essais. Attends {seconds} s.",
        seconds = wait.as_secs() + 1
    );
    failure(StatusCode::TOO_MANY_REQUESTS, &message)
}

async fn login(
    State(admin): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Json(login): Json<Login>,
) -> Response {
    if let Err(wait) = admin.try_from(peer) {
        return too_many(wait);
    }
    sleep(LOGIN_DELAY).await;
    // Vérifier un NIP est lent exprès : hors des fils de tokio.
    let backend = Arc::clone(&admin.backend);
    let entered = tokio::task::spawn_blocking(move || enter(&*backend, &login)).await;
    let (key, rescue) = match entered {
        Ok(Ok(entered)) => entered,
        Ok(Err(refused)) => {
            tracing::warn!(%peer, "{}", tr!("administration : entrée refusée"));
            return refused;
        }
        Err(error) => return failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };
    admin.forgive(peer);
    let token = new_token::<32>();
    let cookie = format!("{COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/");
    let mut sessions = admin.sessions();
    if sessions.len() >= MAX_SESSIONS {
        sessions.remove(0);
    }
    sessions.push(Session {
        token,
        key,
        opened: Instant::now(),
        seen: Instant::now(),
    });
    (
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "rescue": rescue })),
    )
        .into_response()
}

/// Personnes de la maison : toutes pour un administrateur, elle seule pour un membre.
async fn people(Extension(backend): Seen) -> Response {
    let who = backend.who();
    let mut all = backend.people().list();
    all.retain(|person| who.is_admin() || person.id == who.id());
    Json(json!({ "me": who.id(), "admin": who.is_admin(), "people": all })).into_response()
}

async fn memory(Extension(backend): Seen) -> Response {
    match backend.memory() {
        Ok(known) => Json(known).into_response(),
        Err(error) => refused(&error),
    }
}

/// Appareils cherchés, comme les nomme un champ.
#[derive(Deserialize)]
struct Searched {
    find: String,
    /// Adresse IP d'un seul appareil, qui ne s'annonce pas ou vit sur un autre réseau.
    at: Option<String>,
}

async fn find(Extension(backend): Seen, Json(given): Json<Searched>) -> Response {
    let Some(sort) = Sort::parse(&given.find) else {
        return failure(StatusCode::BAD_REQUEST, tr!("Recherche inconnue."));
    };
    let at = match given.at.as_deref().map(discover::at).transpose() {
        Ok(at) => at,
        Err(error) => return failure(StatusCode::BAD_REQUEST, error.message()),
    };
    match backend.find(&sort, at).await {
        Ok(found) => Json(found).into_response(),
        Err(error) => refused(&error),
    }
}

/// Changement de la mémoire de la maison, ou de celle de la personne.
#[derive(Deserialize)]
struct Retained {
    home: bool,
    #[serde(flatten)]
    edit: Edit,
}

async fn retain(Extension(backend): Seen, Json(given): Json<Retained>) -> Response {
    let done = move || backend.edit_memory(given.home, given.edit);
    match tokio::task::spawn_blocking(done).await {
        Ok(done) => answer(done),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

/// Changement d'un profil, et le mot de passe de qui le demande.
#[derive(Deserialize)]
struct Altered {
    #[serde(default)]
    current: Secret,
    #[serde(flatten)]
    change: Change,
}

impl Change {
    /// Vrai pour ce qui donnerait l'appareil à qui n'a qu'une session volée. Un prénom et une
    /// couleur n'ouvrent rien.
    fn is_grave(&self, backend: &dyn Backend) -> bool {
        match self {
            Self::Edit { id, admin, .. } => {
                let known = backend.people().find(id);
                known.is_none_or(|known| known.admin != *admin)
            }
            _ => true,
        }
    }
}

/// Redemande son secret à la personne : mot de passe, NIP d'un membre, ou code de l'appareil
/// tant qu'aucun profil n'existe.
fn confirm(backend: &dyn Backend, current: &Secret) -> Result<(), Response> {
    let refuse = |message: &str| Err(failure(StatusCode::FORBIDDEN, message));
    let people = backend.people();
    if people.is_empty() {
        let expected = backend.config().admin.code;
        let good = !expected.is_empty()
            && current
                .reveal()
                .trim()
                .eq_ignore_ascii_case(expected.reveal());
        return if good {
            Ok(())
        } else {
            refuse(tr!("Ce code n'est pas le bon"))
        };
    }
    match people.verify_remote(backend.who().id(), current.reveal()) {
        Ok(_) => Ok(()),
        Err(error) if error.message() == tr!("Ce n’est pas le bon NIP.") => {
            refuse(tr!("Ce n’est pas ton mot de passe actuel."))
        }
        // Combien de temps attendre.
        Err(error) => refuse(error.message()),
    }
}

/// Comme `confirm`, avec les mêmes attentes qu'à l'entrée : une session volée ne devine pas plus
/// vite.
async fn prove(
    admin: &Admin,
    peer: IpAddr,
    backend: &Arc<dyn Backend>,
    current: Secret,
) -> Result<(), Response> {
    // Oublier de le taper n'est pas un essai.
    if current.is_empty() {
        let message = tr!("Tape d’abord ton mot de passe actuel.");
        return Err(failure(StatusCode::FORBIDDEN, message));
    }
    admin.try_from(peer).map_err(too_many)?;
    let asked = Arc::clone(backend);
    // Vérifier un mot de passe est lent exprès : hors des fils de tokio.
    let checked = tokio::task::spawn_blocking(move || confirm(&*asked, &current)).await;
    match checked {
        Ok(checked) => checked?,
        Err(error) => {
            return Err(failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.to_string(),
            ));
        }
    }
    admin.forgive(peer);
    Ok(())
}

async fn alter(
    State(admin): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    headers: HeaderMap,
    Extension(backend): Seen,
    Json(Altered { current, change }): Json<Altered>,
) -> Response {
    if change.is_grave(&*backend)
        && let Err(refused) = prove(&admin, peer, &backend, current).await
    {
        return refused;
    }
    let me = backend.who().id().to_owned();
    // Le NIP d'une session volée ne doit pas suffire à en ouvrir une autre : seule celle-ci
    // continue, les autres se ferment avec l'ancienne marque.
    let done = tokio::task::spawn_blocking(move || {
        let done = backend.alter_people(change);
        (done, backend.people().clone())
    });
    let (done, people) = match done.await {
        Ok(done) => done,
        Err(error) => return failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };
    let rescue = match done {
        Ok(rescue) => rescue,
        Err(error) => return refused(&error),
    };
    // Qui avait le code de l'appareil devient le premier administrateur.
    let person = if me.is_empty() {
        people.list().into_iter().next()
    } else {
        people.find(&me)
    };
    if let (Some(person), Some(token)) = (person, cookie(&headers, COOKIE)) {
        let mut sessions = admin.sessions();
        if let Some(session) = sessions.iter_mut().find(|session| session.token == token) {
            session.key = Key::Person(person.id, person.stamp);
        }
    }
    Json(json!({ "rescue": rescue })).into_response()
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

/// Le code QR a trop servi, trop vieilli, ou l'écran l'a retiré.
fn closed() -> Response {
    failure(StatusCode::UNAUTHORIZED, tr!("Ce code ne sert plus"))
}

async fn redeem(State(admin): Shared, Json(given): Json<Ticket>) -> Response {
    let passes = admin.backend.passes();
    let opened = passes
        .redeem(&given.ticket)
        .and_then(|cookie| Some((passes.task(&cookie)?, cookie)));
    let Some((task, cookie)) = opened else {
        return closed();
    };
    let cookie = format!("{PASS}={cookie}; HttpOnly; Secure; SameSite=Strict; Path=/api/pass");
    ([(header::SET_COOKIE, cookie)], Json(task)).into_response()
}

async fn task(State(admin): Shared, headers: HeaderMap) -> Response {
    let task = cookie(&headers, PASS).and_then(|cookie| admin.backend.passes().task(cookie));
    task.map_or_else(closed, |task| Json(task).into_response())
}

#[derive(Deserialize)]
struct Answers {
    answers: Vec<Secret>,
}

async fn fill(State(admin): Shared, headers: HeaderMap, Json(given): Json<Answers>) -> Response {
    let Some(cookie) = cookie(&headers, PASS) else {
        return closed();
    };
    match admin.backend.passes().finish(cookie, &given.answers) {
        Ok(()) => Json(json!({})).into_response(),
        Err(Refusal::Closed) => closed(),
        Err(Refusal::Incomplete) => failure(
            StatusCode::BAD_REQUEST,
            tr!("Il manque quelque chose, ou un texte est trop long"),
        ),
    }
}

/// Adresse de l'appareil telle que ce navigateur l'a ouverte : il y reviendra.
fn base(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let plain = |letter: char| letter.is_ascii_alphanumeric() || ".-:[]".contains(letter);
    (!host.is_empty() && host.chars().all(plain)).then(|| format!("https://{host}"))
}

async fn open_account(
    backend: &dyn Backend,
    headers: &HeaderMap,
    asking: Asking,
    owner: &str,
) -> Response {
    let Some(base) = base(headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match backend.begin_account(asking, &base, owner).await {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(error) => refused(&error),
    }
}

async fn begin(
    Extension(backend): Seen,
    headers: HeaderMap,
    Json(asking): Json<Asking>,
) -> Response {
    let owner = cookie(&headers, COOKIE).unwrap_or_default();
    open_account(&*backend, &headers, asking, owner).await
}

/// Le téléphone n'ouvre que le compte pour lequel l'écran a montré un code.
async fn begin_by_phone(State(admin): Shared, headers: HeaderMap) -> Response {
    let found = cookie(&headers, PASS).and_then(|cookie| {
        let task = admin.backend.passes().task(cookie)?;
        Some((cookie, task.connect?.asking))
    });
    match found {
        Some((owner, asking)) => open_account(&*admin.backend, &headers, asking, owner).await,
        None => closed(),
    }
}

#[derive(Deserialize)]
struct Returned {
    state: String,
    code: String,
}

/// Retour du service, au navigateur qui a commencé.
async fn finish(
    State(admin): Shared,
    headers: HeaderMap,
    Json(returned): Json<Returned>,
) -> Response {
    let (state, code) = (&returned.state, &returned.code);
    let passes = admin.backend.passes();
    let phone = cookie(&headers, PASS).filter(|cookie| passes.task(cookie).is_some());
    let session = session(&admin, &headers).map(|(token, _)| token);
    let mut last = None;
    // Un même navigateur peut avoir les deux : la connexion dit lequel l'a commencée.
    for (owner, by_phone) in [(phone, true), (session, false)] {
        let Some(owner) = owner else { continue };
        match admin.backend.finish_account(state, code, owner).await {
            Ok(model) => {
                if by_phone {
                    passes.complete(owner);
                }
                return Json(json!({ "phone": by_phone, "model": model })).into_response();
            }
            Err(error) => last = Some(error),
        }
    }
    last.map_or_else(closed, |error| refused(&error))
}

async fn logout(State(admin): Shared, headers: HeaderMap) -> Response {
    if let Some(token) = cookie(&headers, COOKIE) {
        admin.sessions().retain(|session| session.token != token);
    }
    Json(json!({})).into_response()
}

async fn read(Extension(backend): Seen) -> Response {
    let config = secrets::seen(&backend.config(), &backend.who());
    match secrets::hide(&config, &backend.modules()) {
        Ok(config) => Json(config).into_response(),
        Err(error) => refused(&error),
    }
}

async fn write(
    State(admin): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Extension(backend): Seen,
    Json(mut value): Json<Value>,
) -> Response {
    let given = value
        .as_object_mut()
        .and_then(|sent| sent.remove("current"));
    let given = Secret::new(given.as_ref().and_then(Value::as_str).unwrap_or_default());
    let current = backend.config();
    let config = secrets::restore(value, &current, &backend.modules());
    let config = config.map(|sent| secrets::merge(&sent, &current, &backend.who()));
    let config = match config {
        Ok(config) => config,
        Err(error) => return refused(&error),
    };
    if config.admin.code != current.admin.code
        && let Err(refused) = prove(&admin, peer, &backend, given).await
    {
        return refused;
    }
    match backend.save(config) {
        Ok(()) => read(Extension(backend)).await,
        Err(error) => refused(&error),
    }
}

async fn read_device(Extension(backend): Seen) -> Response {
    Json(backend.device()).into_response()
}

async fn ask(Extension(backend): Seen, Path(request): Path<device::Request>) -> Response {
    match backend.request(request) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

/// Interroge des programmes du système : sur un autre fil, pour ne pas figer la page.
async fn hardware(Extension(backend): Seen) -> Response {
    match tokio::task::spawn_blocking(move || backend.hardware()).await {
        Ok(found) => Json(found).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn load(Extension(backend): Seen) -> Response {
    Json(backend.load()).into_response()
}

async fn modules(Extension(backend): Seen) -> Response {
    let all = backend.modules();
    let all = all.iter().map(|status| {
        let icon = status.manifest.as_ref().map_or("", |found| &found.icon);
        drawn(status, icon)
    });
    Json(all.collect::<Vec<_>>()).into_response()
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    after: u64,
}

async fn journal(Extension(backend): Seen, Query(since): Query<Since>) -> Response {
    let who = backend.who();
    let mut entries = backend.journal().since(since.after);
    entries.retain(|entry| who.reads().contains(&owner_of(&entry.source)));
    Json(entries).into_response()
}

/// Lit la base hors des fils de tokio : une carte mémoire peut être lente.
async fn look<T: Default + Send + 'static>(
    backend: Arc<dyn Backend>,
    work: impl FnOnce(&Journal) -> T + Send + 'static,
) -> T {
    let task = tokio::task::spawn_blocking(move || work(backend.journal()));
    task.await.unwrap_or_default()
}

async fn search_journal(Extension(backend): Seen, Query(mut search): Query<Search>) -> Response {
    search.who = backend.who();
    Json(look(backend, move |journal| journal.search(&search)).await).into_response()
}

async fn conversations(Extension(backend): Seen, Query(mut search): Query<Search>) -> Response {
    search.who = backend.who();
    let found = look(backend, move |journal| {
        journal.conversations().search(&search)
    });
    Json(found.await).into_response()
}

async fn conversation(Extension(backend): Seen, Path(id): Path<u64>) -> Response {
    let who = backend.who();
    let found = look(backend, move |journal| journal.conversations().get(id));
    match found
        .await
        .filter(|talk| who.hears().contains(&talk.owner.as_str()))
    {
        Some(conversation) => Json(conversation).into_response(),
        None => gone(),
    }
}

async fn sound(Extension(backend): Seen, Path(id): Path<u64>) -> Response {
    let (who, talks) = (backend.who(), backend.journal().conversations());
    let own = talks.get(id);
    let own = own.filter(|talk| who.hears().contains(&talk.owner.as_str()));
    match own.and_then(|_| talks.sound(id)) {
        Some(wav) => ([(header::CONTENT_TYPE, "audio/wav")], wav).into_response(),
        None => gone(),
    }
}

fn gone() -> Response {
    failure(
        StatusCode::NOT_FOUND,
        tr!("Cette conversation n’est plus gardée"),
    )
}

async fn reminders(Extension(backend): Seen) -> Response {
    Json(backend.reminders()).into_response()
}

async fn reads(Extension(backend): Seen) -> Response {
    Json(backend.reads()).into_response()
}

async fn try_model(Extension(backend): Seen, Path(slot): Path<Slot>) -> Response {
    match backend.try_model(slot).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(error) => refused(&error),
    }
}

async fn works(Extension(backend): Seen) -> Response {
    Json(backend.works()).into_response()
}

async fn stop_work(Extension(backend): Seen, Path(id): Path<u64>) -> Response {
    answer(backend.stop_work(id))
}

async fn cancel(Extension(backend): Seen, Path(id): Path<u64>) -> Response {
    remind(backend, id, Action::Dismiss).await
}

async fn run_now(Extension(backend): Seen, Path(id): Path<u64>) -> Response {
    remind(backend, id, Action::RunNow).await
}

async fn remind(backend: Arc<dyn Backend>, id: u64, action: Action) -> Response {
    // L'écriture va jusqu'au disque : hors des fils de tokio.
    let done = tokio::task::spawn_blocking(move || backend.remind(id, action));
    match done.await {
        Ok(Ok(())) => Json(json!({})).into_response(),
        Ok(Err(error)) => refused(&error),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

/// Efface les conversations de la personne.
async fn forget(Extension(backend): Seen) -> Response {
    backend.forget();
    Json(json!({})).into_response()
}

/// Efface aussi les conversations : tout l'historique disparaît d'un geste.
async fn clear_journal(Extension(backend): Seen) -> Response {
    backend.journal().clear();
    backend.forget();
    Json(json!({})).into_response()
}

async fn install(Extension(backend): Seen, Path(name): Path<String>, content: Bytes) -> Response {
    match backend.install(&name, &content).await {
        Ok(installed) => Json(installed).into_response(),
        Err(error) => refused(&error),
    }
}

/// Vérifier les modèles lit le disque : hors des fils de tokio.
async fn voices(Extension(backend): Seen) -> Response {
    match tokio::task::spawn_blocking(move || backend.voices()).await {
        Ok(voices) => Json(voices).into_response(),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

fn answer(result: Result<(), Error>) -> Response {
    match result {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

async fn install_voice(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    answer(backend.install_voice(&id))
}

async fn remove_voice(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    answer(backend.remove_voice(&id))
}

async fn add_word(Extension(backend): Seen, Path(text): Path<String>, content: Bytes) -> Response {
    match backend.add_word(&text, &content).await {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(error) => refused(&error),
    }
}

/// Attend la fin de ce que le module écrit : hors des fils de tokio.
async fn erase(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    let done = tokio::task::spawn_blocking(move || backend.erase(&id));
    match done.await {
        Ok(Ok(())) => Json(json!({})).into_response(),
        Ok(Err(error)) => refused(&error),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

async fn list(Extension(backend): Seen, Path((id, list)): Path<(String, String)>) -> Response {
    touch(&*backend, &id, &list, Gesture::List, &json!({})).await
}

async fn edit(
    Extension(backend): Seen,
    Path((id, list, gesture)): Path<(String, String, String)>,
    Json(arguments): Json<Value>,
) -> Response {
    match Gesture::parse(&gesture) {
        Some(gesture) => touch(&*backend, &id, &list, gesture, &arguments).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn touch(
    backend: &dyn Backend,
    id: &str,
    list: &str,
    gesture: Gesture,
    arguments: &Value,
) -> Response {
    match backend.edit(id, list, gesture, arguments).await {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => refused(&error),
    }
}

/// Ajoute à `item` le dessin de son icône : la page n'a pas la liste entière.
fn drawn(item: impl Serialize, name: &str) -> Value {
    let mut item = serde_json::to_value(item).unwrap_or_default();
    let shape = icon::find(name);
    item["drawing"] = shape.map_or(
        Value::Null,
        |icon| json!({ "stroke": icon.stroke, "fill": icon.fill }),
    );
    item
}

async fn store(Extension(backend): Seen) -> Response {
    match backend.store().await {
        Ok(offered) => {
            let offered = offered.iter().map(|offer| drawn(offer, &offer.icon));
            Json(offered.collect::<Vec<_>>()).into_response()
        }
        Err(error) => refused(&error),
    }
}

async fn store_image(Extension(backend): Seen, Path(file): Path<String>) -> Response {
    match backend.store_image(&file).await {
        Ok(content) => ([(header::CONTENT_TYPE, "image/png")], content).into_response(),
        Err(error) => refused(&error),
    }
}

/// Accord donné en même temps que l'installation, ou à une empreinte précise.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Agreement {
    agreed: bool,
    digest: String,
}

async fn todo(Extension(backend): Seen) -> Response {
    Json(backend.todo()).into_response()
}

async fn agree(
    Extension(backend): Seen,
    Path(id): Path<String>,
    Json(given): Json<Agreement>,
) -> Response {
    match backend.agree(&id, &given.digest) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

async fn restart(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    match backend.restart(&id) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

async fn install_from_store(
    Extension(backend): Seen,
    Path(id): Path<String>,
    given: Option<Json<Agreement>>,
) -> Response {
    let agreed = given.is_some_and(|Json(given)| given.agreed);
    match backend.install_from_store(&id, agreed).await {
        Ok(installed) => Json(installed).into_response(),
        Err(error) => refused(&error),
    }
}

async fn uninstall(Extension(backend): Seen, Path(id): Path<String>) -> Response {
    match backend.uninstall(&id) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}
