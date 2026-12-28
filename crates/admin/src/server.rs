use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use albertos_core::Error;
use albertos_core::config::{Secret, Slot};
use albertos_core::database::Search;
use albertos_core::icon;
use albertos_core::journal::Journal;
use albertos_core::menu::MENU;
use albertos_core::reminder::Action;
use albertos_core::vault::Content;
use albertos_host::{Asking, Gesture, Permission};
use albertos_i18n::{Language, tr};
use albertos_local::WORD_MOST;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::{Instant, sleep};

use crate::pass::{Refusal, token as new_token};
use crate::secure::{Identity, Peer, SecureListener};
use crate::{Backend, Supply, device, secrets};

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
const FILES: [(&str, &str, &str); 19] = [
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
    /// Code en vigueur à l'ouverture : le changer ferme toutes les sessions.
    code: Secret,
    opened: Instant,
    seen: Instant,
}

/// Échecs d'un appareil. Chacun a les siens : un autre ne peut pas te bloquer.
#[derive(Clone, Copy)]
struct Failures {
    count: u32,
    until: Instant,
}

impl Admin {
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
    let private = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/menu", get(menu))
        .route("/api/config", get(read).put(write))
        .route("/api/device", get(read_device))
        .route("/api/device/{request}", post(ask))
        .route("/api/hardware", get(hardware))
        .route("/api/hardware/load", get(load))
        .route("/api/modules", get(modules))
        .route(
            "/api/modules/{id}",
            put(install)
                .delete(uninstall)
                .layer(DefaultBodyLimit::max(MAX_MODULE)),
        )
        .route("/api/modules/{id}/data", delete(erase))
        .route("/api/modules/{id}/lists/{list}", get(list))
        .route("/api/modules/{id}/lists/{list}/{gesture}", post(edit))
        .route("/api/store", get(store))
        .route("/api/store/images/{file}", get(store_image))
        .route("/api/store/{id}", post(install_from_store))
        .route("/api/permissions", get(permissions))
        .route("/api/credentials", get(credentials))
        .route(
            "/api/credentials/{id}",
            put(replace_credential).delete(remove_credential),
        )
        .route(
            "/api/credentials/{module}/{need}",
            post(supply).delete(refuse),
        )
        .route("/api/accounts", post(begin))
        .route("/api/places", post(places))
        .route("/api/voice", get(voices))
        .route("/api/voice/{id}", post(install_voice).delete(remove_voice))
        .route(
            "/api/voice/words/{text}",
            put(add_word).layer(DefaultBodyLimit::max(WORD_MOST)),
        )
        .route("/api/reads", get(reads))
        .route("/api/reads/{slot}", post(try_model))
        .route("/api/works", get(works))
        .route("/api/works/{id}", delete(stop_work))
        .route("/api/reminders", get(reminders))
        .route("/api/reminders/{id}", delete(cancel).post(run_now))
        .route("/api/journal", get(journal).delete(clear_journal))
        .route("/api/journal/search", get(search_journal))
        .route("/api/conversations", get(conversations))
        .route("/api/conversations/{id}", get(conversation))
        .route("/api/conversations/{id}/sound", get(sound))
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
         export const languages = {};\nexport const texts = {};\n",
        language.code(),
        language.locale(),
        json!(names),
        language.page()
    );
    let kind = "text/javascript; charset=utf-8";
    ([(header::CONTENT_TYPE, kind)], script)
}

/// Menu des réglages, avec le dessin de ses icônes : le même qu'à l'écran.
async fn menu() -> Json<Value> {
    let drawn = |name: &str| {
        icon::find(name).map(|icon| json!({ "stroke": icon.stroke, "fill": icon.fill }))
    };
    let sections = MENU.iter().map(|section| {
        let pages = section.pages.iter().map(|page| {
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
    Json(sections.collect())
}

/// Permissions qu'un module peut demander, avec leur explication : la même qu'à l'écran.
async fn permissions() -> Json<Value> {
    let known = Permission::ALL.into_iter();
    let known =
        known.map(|one| json!({ "name": one.name(), "title": one.title(), "about": one.about() }));
    Json(known.collect())
}

async fn credentials(State(admin): Shared) -> Response {
    let (kept, wanting) = (admin.backend.credentials(), admin.backend.wanting());
    Json(json!({ "kept": kept, "wanting": wanting })).into_response()
}

fn told(result: Result<(), Error>) -> Response {
    match result {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

async fn supply(
    State(admin): Shared,
    Path((module, need)): Path<(String, String)>,
    Json(given): Json<Supply>,
) -> Response {
    told(admin.backend.supply(&module, &need, given))
}

async fn refuse(State(admin): Shared, Path((module, need)): Path<(String, String)>) -> Response {
    told(admin.backend.refuse(&module, &need))
}

async fn replace_credential(
    State(admin): Shared,
    Path(id): Path<String>,
    Json(content): Json<Content>,
) -> Response {
    told(admin.backend.replace_credential(&id, &content))
}

async fn remove_credential(State(admin): Shared, Path(id): Path<String>) -> Response {
    told(admin.backend.remove_credential(&id))
}

#[derive(Deserialize)]
struct Lookup {
    text: String,
}

async fn places(State(admin): Shared, Json(lookup): Json<Lookup>) -> Response {
    match admin.backend.places(&lookup.text).await {
        Ok(found) => Json(found).into_response(),
        Err(error) => refused(&error),
    }
}

async fn harden(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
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
fn session<'a>(admin: &Admin, headers: &'a HeaderMap) -> Option<&'a str> {
    let token = cookie(headers, COOKIE)?;
    let code = admin.backend.config().admin.code;
    let mut sessions = admin.sessions();
    let mut sessions = sessions.iter_mut();
    let session = sessions.find(|session| session.token == token && session.code == code)?;
    session.seen = Instant::now();
    Some(token)
}

/// `SameSite=Strict` empêche un autre site d'agir avec ce cookie.
async fn check(State(admin): Shared, headers: HeaderMap, request: Request, next: Next) -> Response {
    if session(&admin, &headers).is_some() {
        next.run(request).await
    } else {
        failure(
            StatusCode::UNAUTHORIZED,
            tr!("Entre le code affiché à l'écran"),
        )
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies
        .split(';')
        .find_map(|cookie| cookie.trim().strip_prefix(name)?.strip_prefix('='))
}

#[derive(Deserialize)]
struct Login {
    code: String,
}

async fn login(
    State(admin): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Json(login): Json<Login>,
) -> Response {
    if let Err(wait) = admin.try_from(peer) {
        let message = tr!(
            "Trop d'essais. Attends {seconds} s.",
            seconds = wait.as_secs() + 1
        );
        return failure(StatusCode::TOO_MANY_REQUESTS, &message);
    }
    sleep(LOGIN_DELAY).await;
    let expected = admin.backend.config().admin.code;
    let given = login.code.trim().to_ascii_uppercase();
    if expected.is_empty() || given != expected.reveal().to_ascii_uppercase() {
        tracing::warn!(%peer, "{}", tr!("administration : code refusé"));
        return failure(StatusCode::FORBIDDEN, tr!("Ce code n'est pas le bon"));
    }
    admin
        .failures
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&peer);
    let token = new_token::<32>();
    let cookie = format!("{COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/");
    let mut sessions = admin.sessions();
    if sessions.len() >= MAX_SESSIONS {
        sessions.remove(0);
    }
    sessions.push(Session {
        token,
        code: expected,
        opened: Instant::now(),
        seen: Instant::now(),
    });
    ([(header::SET_COOKIE, cookie)], Json(json!({}))).into_response()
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

async fn open_account(admin: &Admin, headers: &HeaderMap, asking: Asking, owner: &str) -> Response {
    let Some(base) = base(headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match admin.backend.begin_account(asking, &base, owner).await {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(error) => refused(&error),
    }
}

async fn begin(State(admin): Shared, headers: HeaderMap, Json(asking): Json<Asking>) -> Response {
    let owner = cookie(&headers, COOKIE).unwrap_or_default();
    open_account(&admin, &headers, asking, owner).await
}

/// Le téléphone n'ouvre que le compte pour lequel l'écran a montré un code.
async fn begin_by_phone(State(admin): Shared, headers: HeaderMap) -> Response {
    let found = cookie(&headers, PASS).and_then(|cookie| {
        let task = admin.backend.passes().task(cookie)?;
        Some((cookie, task.connect?.asking))
    });
    match found {
        Some((owner, asking)) => open_account(&admin, &headers, asking, owner).await,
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
    let session = session(&admin, &headers);
    let mut last = None;
    // Un même navigateur peut avoir les deux : la connexion dit lequel l'a commencée.
    for (owner, by_phone) in [(phone, true), (session, false)] {
        let Some(owner) = owner else { continue };
        match admin.backend.finish_account(state, code, owner).await {
            Ok(()) => {
                if by_phone {
                    passes.complete(owner);
                }
                return Json(json!({ "phone": by_phone })).into_response();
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

async fn read(State(admin): Shared) -> Response {
    match secrets::hide(&admin.backend.config(), &admin.backend.modules()) {
        Ok(config) => Json(config).into_response(),
        Err(error) => refused(&error),
    }
}

async fn write(State(admin): Shared, Json(value): Json<Value>) -> Response {
    let config = secrets::restore(value, &admin.backend.config(), &admin.backend.modules());
    match config.and_then(|config| admin.backend.save(config)) {
        Ok(()) => read(State(admin)).await,
        Err(error) => refused(&error),
    }
}

async fn read_device(State(admin): Shared) -> Response {
    Json(admin.backend.device()).into_response()
}

async fn ask(State(admin): Shared, Path(request): Path<device::Request>) -> Response {
    match admin.backend.request(request) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}

/// Interroge des programmes du système : sur un autre fil, pour ne pas figer la page.
async fn hardware(State(admin): Shared) -> Response {
    match tokio::task::spawn_blocking(move || admin.backend.hardware()).await {
        Ok(found) => Json(found).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn load(State(admin): Shared) -> Response {
    Json(admin.backend.load()).into_response()
}

async fn modules(State(admin): Shared) -> Response {
    let all = admin.backend.modules();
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

async fn journal(State(admin): Shared, Query(since): Query<Since>) -> Response {
    Json(admin.backend.journal().since(since.after)).into_response()
}

/// Lit la base hors des fils de tokio : une carte mémoire peut être lente.
async fn look<T: Default + Send + 'static>(
    admin: Arc<Admin>,
    work: impl FnOnce(&Journal) -> T + Send + 'static,
) -> T {
    let task = tokio::task::spawn_blocking(move || work(admin.backend.journal()));
    task.await.unwrap_or_default()
}

async fn search_journal(State(admin): Shared, Query(search): Query<Search>) -> Response {
    Json(look(admin, move |journal| journal.search(&search)).await).into_response()
}

async fn conversations(State(admin): Shared, Query(search): Query<Search>) -> Response {
    let found = look(admin, move |journal| {
        journal.conversations().search(&search)
    });
    Json(found.await).into_response()
}

async fn conversation(State(admin): Shared, Path(id): Path<u64>) -> Response {
    match look(admin, move |journal| journal.conversations().get(id)).await {
        Some(conversation) => Json(conversation).into_response(),
        None => gone(),
    }
}

async fn sound(State(admin): Shared, Path(id): Path<u64>) -> Response {
    match admin.backend.journal().conversations().sound(id) {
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

async fn reminders(State(admin): Shared) -> Response {
    Json(admin.backend.reminders()).into_response()
}

async fn reads(State(admin): Shared) -> Response {
    Json(admin.backend.reads()).into_response()
}

async fn try_model(State(admin): Shared, Path(slot): Path<Slot>) -> Response {
    match admin.backend.try_model(slot).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(error) => refused(&error),
    }
}

async fn works(State(admin): Shared) -> Response {
    Json(admin.backend.works()).into_response()
}

async fn stop_work(State(admin): Shared, Path(id): Path<u64>) -> Response {
    answer(admin.backend.stop_work(id))
}

async fn cancel(State(admin): Shared, Path(id): Path<u64>) -> Response {
    remind(admin, id, Action::Dismiss).await
}

async fn run_now(State(admin): Shared, Path(id): Path<u64>) -> Response {
    remind(admin, id, Action::RunNow).await
}

async fn remind(admin: Arc<Admin>, id: u64, action: Action) -> Response {
    // L'écriture va jusqu'au disque : hors des fils de tokio.
    let done = tokio::task::spawn_blocking(move || admin.backend.remind(id, action));
    match done.await {
        Ok(Ok(())) => Json(json!({})).into_response(),
        Ok(Err(error)) => refused(&error),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

/// Efface aussi les conversations : tout l'historique disparaît d'un geste.
async fn clear_journal(State(admin): Shared) -> Response {
    admin.backend.journal().clear();
    admin.backend.forget();
    Json(json!({})).into_response()
}

async fn install(State(admin): Shared, Path(name): Path<String>, content: Bytes) -> Response {
    match admin.backend.install(&name, &content).await {
        Ok(installed) => Json(installed).into_response(),
        Err(error) => refused(&error),
    }
}

/// Vérifier les modèles lit le disque : hors des fils de tokio.
async fn voices(State(admin): Shared) -> Response {
    match tokio::task::spawn_blocking(move || admin.backend.voices()).await {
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

async fn install_voice(State(admin): Shared, Path(id): Path<String>) -> Response {
    answer(admin.backend.install_voice(&id))
}

async fn remove_voice(State(admin): Shared, Path(id): Path<String>) -> Response {
    answer(admin.backend.remove_voice(&id))
}

async fn add_word(State(admin): Shared, Path(text): Path<String>, content: Bytes) -> Response {
    match admin.backend.add_word(&text, &content).await {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(error) => refused(&error),
    }
}

/// Attend la fin de ce que le module écrit : hors des fils de tokio.
async fn erase(State(admin): Shared, Path(id): Path<String>) -> Response {
    let done = tokio::task::spawn_blocking(move || admin.backend.erase(&id));
    match done.await {
        Ok(Ok(())) => Json(json!({})).into_response(),
        Ok(Err(error)) => refused(&error),
        Err(error) => failure(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

async fn list(State(admin): Shared, Path((id, list)): Path<(String, String)>) -> Response {
    touch(&admin, &id, &list, Gesture::List, &json!({})).await
}

async fn edit(
    State(admin): Shared,
    Path((id, list, gesture)): Path<(String, String, String)>,
    Json(arguments): Json<Value>,
) -> Response {
    match Gesture::parse(&gesture) {
        Some(gesture) => touch(&admin, &id, &list, gesture, &arguments).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn touch(
    admin: &Admin,
    id: &str,
    list: &str,
    gesture: Gesture,
    arguments: &Value,
) -> Response {
    match admin.backend.edit(id, list, gesture, arguments).await {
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

async fn store(State(admin): Shared) -> Response {
    match admin.backend.store().await {
        Ok(offered) => {
            let offered = offered.iter().map(|offer| drawn(offer, &offer.icon));
            Json(offered.collect::<Vec<_>>()).into_response()
        }
        Err(error) => refused(&error),
    }
}

async fn store_image(State(admin): Shared, Path(file): Path<String>) -> Response {
    match admin.backend.store_image(&file).await {
        Ok(content) => ([(header::CONTENT_TYPE, "image/png")], content).into_response(),
        Err(error) => refused(&error),
    }
}

async fn install_from_store(State(admin): Shared, Path(id): Path<String>) -> Response {
    match admin.backend.install_from_store(&id).await {
        Ok(installed) => Json(installed).into_response(),
        Err(error) => refused(&error),
    }
}

async fn uninstall(State(admin): Shared, Path(id): Path<String>) -> Response {
    match admin.backend.uninstall(&id) {
        Ok(()) => Json(json!({})).into_response(),
        Err(error) => refused(&error),
    }
}
