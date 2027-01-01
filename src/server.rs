//! HTTP server for the decision inbox.
//! Routes are documented in README.md under HTTP routes.
//! Embedded assets use a shared ETag. Accepted requests get gzip responses, except fonts, images and SSE.
//! Every write broadcasts on `bus` after it commits.

use crate::cards::Tracker;
pub(crate) mod audit;
use crate::db::Db;
use axum::{extract::State, response::IntoResponse};
use tower_http::compression::{predicate::NotForContentType, CompressionLayer, DefaultPredicate, Predicate};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

pub struct AppState {
    pub db: Db,
    pub bus: broadcast::Sender<i64>,
    pub tracker: Mutex<Tracker>,
    /// The ompsdk poll's memory, apart from `tracker` so its calls wait without blocking the inbox poll.
    pub ompsdk: Mutex<crate::cards::OmpsdkMemo>,
    /// Where and how triage launches omp sessions, from `triage serve` flags.
    pub launch: crate::cards::Launch,
    /// Host names accepted besides loopback, from `serve --allow-host`.
    pub allowed_hosts: Vec<String>,
    /// Models the sheets show first on their model buttons, in order, from `serve --top-model`.
    pub pinned_models: Vec<String>,
}

#[cfg(test)]
struct PreWriteGate {
    card_id: String,
    arrived: tokio::sync::mpsc::UnboundedSender<()>,
    permits: Arc<(Mutex<usize>, std::sync::Condvar)>,
}

#[cfg(test)]
impl PreWriteGate {
    fn pause(&self, card_id: &str) {
        if self.card_id != card_id {
            return;
        }
        let _ = self.arrived.send(());
        let (permits, ready) = &*self.permits;
        let mut permits = permits.lock().unwrap();
        while *permits == 0 {
            permits = ready.wait(permits).unwrap();
        }
        *permits -= 1;
    }

    fn release(&self, count: usize) {
        let (permits, ready) = &*self.permits;
        *permits.lock().unwrap() += count;
        ready.notify_all();
    }
}


#[derive(Clone)]
struct HostPolicy {
    port: Option<u16>,
    hosts: Arc<[String]>,
}

fn valid_host(authority: &axum::http::uri::Authority, port: Option<u16>, hosts: &[String]) -> bool {
    let host = authority.host().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    let allowed = !authority.as_str().contains('@')
        && (host.eq_ignore_ascii_case("localhost")
            || host.eq_ignore_ascii_case("127.0.0.1")
            || host.eq_ignore_ascii_case("::1")
            || hosts.iter().any(|allowed| host.eq_ignore_ascii_case(allowed.trim_end_matches('.'))));
    allowed && port.is_none_or(|port| authority.port_u16().is_none_or(|authority_port| authority_port == port))
}

fn same_authority(left: &axum::http::uri::Authority, right: &axum::http::uri::Authority) -> bool {
    let left_host = left.host().trim_start_matches('[').trim_end_matches(']');
    let right_host = right.host().trim_start_matches('[').trim_end_matches(']');
    left_host.eq_ignore_ascii_case(right_host) && left.port_u16() == right.port_u16()
}

async fn validate_host_origin(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let policy = request.extensions().get::<HostPolicy>().cloned().expect("host policy layer is required");
    let host = request
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<axum::http::uri::Authority>().ok());
    let Some(host) = host.filter(|host| valid_host(host, policy.port, &policy.hosts)) else {
        return error_response(axum::http::StatusCode::FORBIDDEN, "invalid host");
    };

    let method = request.method();
    if method != axum::http::Method::GET
        && method != axum::http::Method::HEAD
        && method != axum::http::Method::OPTIONS
    {
        if let Some(origin) = request.headers().get(axum::http::header::ORIGIN) {
            let matches_host = origin
                .to_str()
                .ok()
                .and_then(|origin| origin.parse::<axum::http::Uri>().ok())
                .filter(|origin| matches!(origin.scheme_str(), Some("http" | "https")))
                .and_then(|origin| origin.authority().cloned())
                .is_some_and(|origin| same_authority(&origin, &host));
            if !matches_host {
                return error_response(axum::http::StatusCode::FORBIDDEN, "invalid origin");
            }
        }

        let optional_json = method == axum::http::Method::POST
            && ["/dispatch-new", "/close", "/later"].iter().any(|suffix| {
                let path = request.uri().path();
                path.starts_with("/v1/cards/") && path.ends_with(suffix)
            });
        if optional_json {
            let is_json = request
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"));
            if !is_json {
                return error_response(axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected application/json");
            }
        }
    }

    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    // The request runs on a task of its own. A page that closes or reloads right after it sends
    // still gets its action finished, logged and broadcast to every other client.
    tokio::spawn(async move { failure_body(method, path, next.run(request).await).await })
        .await
        .unwrap_or_else(internal_error)
}

/// Logs a failed write and returns its error as JSON. axum's extractor rejections are plain text,
/// which the inbox cannot show. Request bodies are not logged.
async fn failure_body(
    method: axum::http::Method,
    path: String,
    response: axum::response::Response,
) -> axum::response::Response {
    let status = response.status();
    if method == axum::http::Method::GET || method == axum::http::Method::HEAD || status.as_u16() < 400 {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let json = parts
        .headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if json {
        let text = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|body| body["error"].as_str().map(str::to_owned))
            .unwrap_or_default();
        eprintln!("triage: {method} {path} -> {} {text}", status.as_u16());
        return axum::response::Response::from_parts(parts, axum::body::Body::from(bytes));
    }
    let text = String::from_utf8_lossy(&bytes).trim().to_owned();
    eprintln!("triage: {method} {path} -> {} {text}", status.as_u16());
    error_response(status, &text)
}


fn router(state: Arc<AppState>, port: Option<u16>) -> axum::Router {
    let policy = HostPolicy { port, hosts: state.allowed_hosts.clone().into() };
    axum::Router::new()
        .route("/", axum::routing::get(shell_asset))
        .route("/style.css", axum::routing::get(shell_asset))
        .route("/app.js", axum::routing::get(shell_asset))
        .route("/marked.js", axum::routing::get(shell_asset))
        .route("/sw.js", axum::routing::get(shell_asset))
        .route("/manifest.webmanifest", axum::routing::get(shell_asset))
        .route("/apple-touch-icon.png", axum::routing::get(apple_touch_icon))
        .route("/fonts/Geist-Variable.woff2", axum::routing::get(font_sans))
        .route("/fonts/GeistMono-Variable.woff2", axum::routing::get(font_mono))
        .route("/v1/queue", axum::routing::get(queue))
        .route("/v1/stream", axum::routing::get(stream))
        .route("/v1/ingest", axum::routing::post(ingest))
        .route("/v1/cards/{id}", axum::routing::get(read_card))
        .route("/v1/cards/{id}/files/{index}", axum::routing::get(card_file))
        .route("/v1/cards/{id}/context", axum::routing::get(context).post(open_context))
        .route("/v1/cards/{id}/answer", axum::routing::post(answer))
        .route("/v1/cards/{id}/skip", axum::routing::post(skip))
        .route("/v1/cards/{id}/later", axum::routing::post(later))
        .route("/v1/cards/{id}/next-prompt", axum::routing::post(next_prompt))
        .route("/v1/cards/{id}/model", axum::routing::get(card_model))
        .route("/v1/cards/{id}/dispatch-new", axum::routing::post(dispatch_new))
        .route("/v1/cards/{id}/report", axum::routing::post(request_report))
        .route("/v1/cards/{id}/restore", axum::routing::post(restore))
        .route("/v1/cards/{id}/cli", axum::routing::post(open_cli))
        .route("/v1/cards/{id}/close", axum::routing::post(close))
        .route("/v1/cards/{id}/remind", axum::routing::post(remind))
        .route("/v1/cards/{id}/reload", axum::routing::post(reload))
        .route("/v1/sessions", axum::routing::post(start_session))
        .route("/v1/sessions/hand-over", axum::routing::post(hand_over))
        .route("/v1/tmux-sessions", axum::routing::get(tmux_sessions))
        .route("/v1/working", axum::routing::get(working))
        .route("/v1/models", axum::routing::get(models))
        .route("/v1/history", axum::routing::get(history))
        .route("/v1/panes/{pane}/peek", axum::routing::get(peek))
        .route("/v1/panes/{pane}/send", axum::routing::post(send))
        .route("/v1/panes/{pane}/jump", axum::routing::post(jump))
        .route("/v1/usage", axum::routing::post(usage))
        .route("/metrics", axum::routing::get(usage_metrics))
        .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024))
        .with_state(state)
        // The request check runs inside this layer. A request the check refuses is not timed.
        .layer(axum::middleware::from_fn(crate::metrics::http))
        .layer(axum::middleware::from_fn(validate_host_origin))
        .layer(axum::Extension(policy))
        // Fonts are compressed already; DefaultPredicate also skips images, bodies under 32 bytes and SSE.
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(NotForContentType::const_new("font/"))))
}
#[cfg(test)]
fn router_with_prewrite_gate(state: Arc<AppState>, gate: Arc<PreWriteGate>) -> axum::Router {
    let policy = HostPolicy { port: None, hosts: state.allowed_hosts.clone().into() };
    axum::Router::new()
        .route("/v1/cards/{id}/answer", axum::routing::post(answer))
        .route("/v1/cards/{id}/skip", axum::routing::post(skip_with_prewrite_gate))
        .route("/v1/cards/{id}/later", axum::routing::post(later_with_prewrite_gate))
        .layer(axum::Extension(gate))
        .with_state(state)
        .layer(axum::middleware::from_fn(validate_host_origin))
        .layer(axum::Extension(policy))
}

const INDEX_HTML: &str = include_str!("../ui/index.html");
const STYLE_CSS: &str = include_str!("../ui/style.css");
const APP_JS: &str = include_str!("../ui/app.js");
const MARKED_JS: &str = include_str!("../ui/marked.js");
const SW_JS: &str = include_str!("../ui/sw.js");
const MANIFEST: &str = include_str!("../ui/manifest.webmanifest");

/// One validator for the whole shell: any change to one file changes every tag, so a deploy
/// revalidates everything while an unchanged load gets 304s. `GET /v1/queue` names it as
/// `shell`, so an open inbox can tell that the daemon now serves another build.
static SHELL_ETAG: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    (INDEX_HTML, STYLE_CSS, APP_JS, MARKED_JS, SW_JS, MANIFEST).hash(&mut hasher);
    format!("W/\"{:016x}\"", hasher.finish())
});

/// Builds the table of Emacs client sources, in `emacs/Makefile` `SRC` order.
macro_rules! emacs_client {
    ($($file:literal),* $(,)?) => {
        &[$(($file, include_str!(concat!("../emacs/", $file)))),*]
    };
}

const EMACS_CLIENT: &[(&str, &str)] = emacs_client!(
    "triage-api.el",
    "triage-card.el",
    "triage-queue.el",
    "triage-render.el",
    "triage-launch.el",
    "triage-peek.el",
    "triage-history.el",
    "triage-inbox.el",
    "triage-context.el",
    "triage-clock.el",
    "triage.el",
);

/// SHA-256 of the Emacs client sources this build carries, in hex. `GET /v1/queue` names it as
/// `emacs`. `triage-api.el` hashes the files it loads the same way, which lets an Emacs that runs
/// other client code warn about it.
static EMACS_SHA: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    for (_, source) in EMACS_CLIENT {
        context.update(source.as_bytes());
    }
    context
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
});

fn shell_file(
    headers: &axum::http::HeaderMap,
    content_type: &'static str,
    body: &'static str,
) -> axum::response::Response {
    use axum::http::header;
    let etag = SHELL_ETAG.as_str();
    let fresh = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|tag| tag.trim() == "*" || tag.trim() == etag);
    let validators = [(header::ETAG, etag), (header::CACHE_CONTROL, "no-cache")];
    if fresh {
        (axum::http::StatusCode::NOT_MODIFIED, validators).into_response()
    } else {
        (validators, [(header::CONTENT_TYPE, content_type)], body).into_response()
    }
}

async fn shell_asset(uri: axum::http::Uri, headers: axum::http::HeaderMap) -> axum::response::Response {
    let (content_type, body) = match uri.path() {
        "/" => ("text/html; charset=utf-8", INDEX_HTML),
        "/style.css" => ("text/css; charset=utf-8", STYLE_CSS),
        "/app.js" => ("text/javascript; charset=utf-8", APP_JS),
        "/marked.js" => ("text/javascript; charset=utf-8", MARKED_JS),
        "/sw.js" => ("text/javascript; charset=utf-8", SW_JS),
        "/manifest.webmanifest" => ("application/manifest+json", MANIFEST),
        _ => return error_response(axum::http::StatusCode::NOT_FOUND, "not found"),
    };
    shell_file(&headers, content_type, body)
}

async fn apple_touch_icon() -> impl axum::response::IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "image/png")],
        &include_bytes!("../ui/icon-180.png")[..],
    )
}

// Geist is licensed under the SIL Open Font License (ui/fonts/OFL.txt). The files never change in place,
// so browsers may keep them for a year.
fn font(bytes: &'static [u8]) -> impl axum::response::IntoResponse {
    (
        [
            (axum::http::header::CONTENT_TYPE, "font/woff2"),
            (axum::http::header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
}

async fn font_sans() -> impl axum::response::IntoResponse {
    font(include_bytes!("../ui/fonts/Geist-Variable.woff2"))
}

async fn font_mono() -> impl axum::response::IntoResponse {
    font(include_bytes!("../ui/fonts/GeistMono-Variable.woff2"))
}

#[derive(serde::Deserialize)]
struct HistoryQuery {
    #[serde(default = "default_history_limit")]
    limit: usize,
    #[serde(default)]
    today_start_ms: Option<i64>,
    #[serde(default)]
    today_end_ms: Option<i64>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    before: Option<i64>,
}

const MAX_HISTORY_LIMIT: usize = 500;

fn default_history_limit() -> usize {
    50
}

#[derive(serde::Deserialize)]
struct ModelsQuery {
    #[serde(default)]
    engine: Option<String>,
}

async fn queue(State(state): State<Arc<AppState>>) -> axum::response::Response {
    let now = crate::events::now_ms();
    let result = tokio::task::spawn_blocking(move || {
        Ok::<_, rusqlite::Error>((state.db.queue(now)?, state.db.deferred(now)?, state.db.version()?))
    })
    .await;
    match result {
        Ok(Ok((cards, deferred, version))) => {
            let mut counts = serde_json::Map::new();
            counts.insert("ask".into(), serde_json::json!(cards.iter().filter(|card| card.kind == crate::events::Kind::Ask).count()));
            counts.insert("finding".into(), serde_json::json!(cards.iter().filter(|card| card.kind == crate::events::Kind::Finding).count()));
            counts.insert("info".into(), serde_json::json!(cards.iter().filter(|card| card.kind == crate::events::Kind::Info).count()));
            counts.insert("plan".into(), serde_json::json!(cards.iter().filter(|card| card.kind == crate::events::Kind::Plan).count()));
            let deferred: Vec<_> = deferred
                .into_iter()
                .map(|(id, until_ms)| serde_json::json!({"id": id, "until_ms": until_ms}))
                .collect();
            axum::Json(serde_json::json!({"cards": cards, "deferred": deferred, "counts": counts, "version": version, "shell": SHELL_ETAG.as_str(), "emacs": EMACS_SHA.as_str()})).into_response()
        }
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

async fn stream(State(state): State<Arc<AppState>>) -> impl axum::response::IntoResponse {
    use tokio_stream::StreamExt;
    use tokio_stream::wrappers::BroadcastStream;

    let events = BroadcastStream::new(state.bus.subscribe()).filter_map(|message| {
        message.ok().map(|version| {
            Ok::<_, std::convert::Infallible>(axum::response::sse::Event::default()
                .event("queue")
                .data(serde_json::json!({"version": version}).to_string()))
        })
    });
    axum::response::sse::Sse::new(events).keep_alive(axum::response::sse::KeepAlive::default())
}

async fn ingest(
    State(state): State<Arc<AppState>>,
    axum::Json(event): axum::Json<crate::events::CloudEvent>,
) -> axum::response::Response {
    let card = card_from_event(&event);
    let card_id = card.as_ref().map(|card| card.id.clone());
    // Malformed questions leave a finding without a card. A record-only finding with any is malformed.
    if card.is_none() && event.r#type == crate::events::T_FINDING {
        return error_response(axum::http::StatusCode::BAD_REQUEST, "invalid finding questions");
    }
    let db = Arc::clone(&state);
    let stored = tokio::task::spawn_blocking(move || {
        let fold_lock = db.db.answer_lock(&format!("fold:{}", event.source));
        let _fold_guard = fold_lock.lock().unwrap();
        // Record-only findings are never folded; the producer dedupes them through its event ids.
        let fold_target = card.as_ref().filter(|card| card.kind == crate::events::Kind::Finding && !card.record_only)
            .and_then(|card| db.db.queue(crate::events::now_ms()).ok()?.into_iter().find(|queued| {
                    queued.kind == crate::events::Kind::Finding && !queued.record_only
                    && queued.source.uri == card.source.uri
                    && queued.title == card.title
                    && queued.star == card.star
                    && queued.options == card.options
                    && queued.refs == card.refs
                    && queued.questions == card.questions
                    && queued.files == card.files
            }));
        let stored = db.db.insert_event(&event, card.as_ref())?;
        if stored && let Some(target) = &fold_target {
            let card_id = card.as_ref().expect("fold target requires card").id.clone();
            db.db.swipe(&crate::events::Swipe {
                card: card_id,
                action: "done".to_owned(),
                option: None,
                text: None,
                note: None,
                draft: None,
                until_ms: None,
                reason: Some(format!("duplicate of {}", target.id)),
                at_ms: crate::events::now_ms(),
            }).map_err(crate::db::InsertEventError::Database)?;
        }
        Ok::<_, crate::db::InsertEventError>(stored)
    }).await;
    match stored {
        Ok(Ok(stored)) => {
            if stored {
                broadcast(&state).await;
            }
            let mut response = serde_json::json!({"ok": true, "stored": stored});
            if let Some(card) = card_id {
                response["card"] = card.into();
            }
            (axum::http::StatusCode::ACCEPTED, axum::Json(response)).into_response()
        }
        Ok(Err(crate::db::InsertEventError::EmptyId)) => {
            error_response(axum::http::StatusCode::BAD_REQUEST, "event ID must not be empty")
        }
        Ok(Err(crate::db::InsertEventError::Database(error))) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

async fn answer(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(request): axum::Json<AnswerRequest>,
) -> axum::response::Response {
    let answer = request.answer;
    if answer.task.as_deref().is_some_and(|task| crate::cards::Task::parse(task).is_none()) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, "unknown task");
    }
    let mut launch = state.launch.clone();
    if let Err(error) = apply_launch_choices(
        &mut launch,
        answer.engine.as_deref(),
        answer.model.as_deref(),
        answer.thinking.as_deref(),
    ) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    let checked = crate::cards::Start::parse(
        answer.mode.as_deref(),
        &launch,
        answer.executor.as_deref(),
        answer.executor_thinking.as_deref(),
    )
    .and_then(|start| check_start(&launch, start));
    if let Err(error) = checked {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    let image = request.image;
    card_action(state, id, move |db, card| {
        let image = if card.record_only {
            None
        } else {
            match image {
                Some(image) => match crate::uploads::store(db.path(), &image.media_type, &image.data) {
                    Ok(image) => Some(image),
                    Err(error) => return Err(CardActionError::BadRequest(error)),
                },
                None => None,
            }
        };
        let mut image_may_be_handed_off = false;
        let result = crate::cards::answer_with_image_handoff(
            db,
            &card,
            &answer,
            &launch,
            image.as_ref(),
            &mut image_may_be_handed_off,
        )
        .map_err(CardActionError::Action);
        if !image_may_be_handed_off
            && let Some(image) = &image
        {
            let _ = std::fs::remove_file(&image.path);
        }
        result
    })
    .await
}

/// omp and ompsdk share selectors, so a switch between them keeps the daemon's model and
/// thinking level. dsh names its own routes and efforts, so a switch to or from it drops both.
fn apply_launch_choices(
    launch: &mut crate::cards::Launch,
    engine: Option<&str>,
    model: Option<&str>,
    thinking: Option<&str>,
) -> Result<(), String> {
    if let Some(engine) = engine.map(str::trim).filter(|engine| !engine.is_empty()) {
        let engine = crate::cards::Engine::parse(engine).ok_or_else(|| format!("unknown engine {engine}"))?;
        if !engine.shares_selectors(launch.engine) {
            launch.model = None;
            launch.thinking = None;
            launch.executor = None;
        }
        launch.engine = engine;
    }
    let model = crate::cards::model_selector(model)?;
    if let Some(model) = model {
        launch.model = Some(model.to_owned());
    }
    if let Some(thinking) = thinking.map(str::trim).filter(|thinking| !thinking.is_empty()) {
        if !crate::cards::THINKING_LEVELS.contains(&thinking) {
            return Err(format!("unknown thinking level {thinking}"));
        }
        launch.thinking = Some(thinking.to_owned());
    }
    Ok(())
}

/// Check a parsed start against the engine that runs it. dsh pins its own routes and efforts,
/// and its choices are checked here for every caller, clients and direct API alike.
fn check_start(launch: &crate::cards::Launch, start: crate::cards::Start<'_>) -> Result<(), String> {
    // dsh resolves its phases from its own catalog, and the start carries each phase's choice.
    if launch.engine == crate::cards::Engine::Dsh {
        crate::cards::dsh_launch_choices(launch, start)?;
        return Ok(());
    }
    if let crate::cards::Start::PlanInto(executor, effort) = start {
        crate::cards::plan_into_choices(executor, effort)?;
    }
    Ok(())
}

async fn card_action<F, E>(state: Arc<AppState>, id: String, action: F) -> axum::response::Response
where
    F: FnOnce(&Db, crate::events::Card) -> Result<(), E> + Send + 'static,
    E: Into<CardActionError> + Send + 'static,
{
    let lookup_state = Arc::clone(&state);
    let found = tokio::task::spawn_blocking(move || lookup_state.db.card(&id)).await;
    let (card, swipe) = match found {
        Ok(Ok(Some((card, swipe)))) => (card, swipe),
        Ok(Ok(None)) => return error_response(axum::http::StatusCode::NOT_FOUND, "card not found"),
        Ok(Err(error)) => return internal_error(error),
        Err(error) => return internal_error(error),
    };
    if !crate::cards::queued_for_answer(swipe.as_ref()) {
        return error_response(axum::http::StatusCode::CONFLICT, "card is not queued");
    }
    let action_state = Arc::clone(&state);
    match tokio::task::spawn_blocking(move || action(&action_state.db, card)).await {
        Ok(Ok(())) => {
            broadcast(&state).await;
            axum::Json(serde_json::json!({"ok": true})).into_response()
        }
        Ok(Err(error)) => card_action_error_response(error.into()),
        Err(error) => internal_error(error),
    }
}

enum CardActionError {
    BadRequest(String),
    Action(String),
}

impl From<String> for CardActionError {
    fn from(error: String) -> Self {
        Self::Action(error)
    }
}


fn card_action_error_response(error: CardActionError) -> axum::response::Response {
    match error {
        CardActionError::BadRequest(error) => {
            error_response(axum::http::StatusCode::BAD_REQUEST, &error)
        }
        CardActionError::Action(error) => action_error_response(&error),
    }
}

/// 409 means the card is already handled, and the inbox says so. A swipe the store refused is
/// 500. Any other failure, such as a tmux launch error or a closed dialog, is 422 with the
/// reason. The inbox shows the reason for both.
fn action_error_response(error: &str) -> axum::response::Response {
    let status = if error == "card is not queued" {
        axum::http::StatusCode::CONFLICT
    } else if error == "could not record swipe" {
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    } else {
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
    };
    error_response(status, error)
}

#[derive(Debug, Default, serde::Deserialize)]
struct CardNoteRequest {
    #[serde(default)]
    note: Option<String>,
}

/// An image a prompt carries, encoded as the inbox holds it. The daemon saves one copy under
/// `uploads/` and hands the engines that copy. Omp takes an `@` reference and ompsdk takes the
/// same bytes. Other fields, such as the file `name` both clients send, are ignored. This lets a
/// client from another checkout launch with its image.
#[derive(Debug, Clone, serde::Deserialize)]
struct ImageRequest {
    media_type: String,
    data: String,
}

#[derive(Debug, serde::Deserialize)]
struct AnswerRequest {
    #[serde(flatten)]
    answer: crate::events::AnswerReq,
    #[serde(default)]
    image: Option<ImageRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct DispatchRequest {
    #[serde(default)]
    mode: Option<String>,
    /// The task preset, `investigate` when unset.
    #[serde(default)]
    task: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    /// Execution model for a plan-into dispatch, and the effort it takes.
    #[serde(default)]
    executor: Option<String>,
    #[serde(default)]
    executor_thinking: Option<String>,
    #[serde(default)]
    image: Option<ImageRequest>,
    /// Open an omp window for the brief instead of typing it into the card's waiting pane.
    #[serde(default)]
    new_window: bool,
}

/// Launch the card's brief from a parsed dispatch request.
async fn dispatch_with(
    state: Arc<AppState>,
    id: String,
    request: DispatchRequest,
) -> axum::response::Response {
    let task = match request.task.as_deref() {
        None => crate::cards::Task::Investigate,
        Some(task) => match crate::cards::Task::parse(task) {
            Some(task) => task,
            None => return error_response(axum::http::StatusCode::BAD_REQUEST, "unknown task"),
        },
    };
    let mut launch = state.launch.clone();
    if let Err(error) = apply_launch_choices(
        &mut launch,
        request.engine.as_deref(),
        request.model.as_deref(),
        request.thinking.as_deref(),
    ) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    let checked = crate::cards::Start::parse(
        request.mode.as_deref(),
        &launch,
        request.executor.as_deref(),
        request.executor_thinking.as_deref(),
    )
    .and_then(|start| check_start(&launch, start));
    if let Err(error) = checked {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    let note = request.note.filter(|note| !note.trim().is_empty());
    let new_window = request.new_window;
    let mode = request.mode;
    let executor = request.executor;
    let model = request.model;
    let executor_thinking = request.executor_thinking;
    let image = match store_image(state.db.path(), request.image).await {
        Ok(image) => image,
        Err(response) => return *response,
    };
    card_action(state, id, move |db, card| {
        note_model_use(db, &launch, model.as_deref());
        // `Start` borrows its fields, so the closure parses the owned values again.
        let start = crate::cards::Start::parse(
            mode.as_deref(),
            &launch,
            executor.as_deref(),
            executor_thinking.as_deref(),
        )?;
        crate::cards::dispatch(
            db,
            &card,
            start,
            task,
            note.as_deref(),
            &launch,
            image.as_ref(),
            new_window,
        )
    })
    .await
}

#[derive(Debug, serde::Deserialize)]
struct NextPromptRequest {
    text: String,
    /// The model the session moves to before it takes the text. Unset keeps its model.
    #[serde(default)]
    model: Option<String>,
}

/// Send the submitted text to the card's own session. The server picks the destination from the
/// card, and the request names none.
async fn next_prompt(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(request): axum::Json<NextPromptRequest>,
) -> axum::response::Response {
    let launch = state.launch.clone();
    card_action(state, id, move |db, card| {
        let model = crate::cards::model_selector(request.model.as_deref()).map_err(CardActionError::BadRequest)?;
        crate::cards::next_prompt(db, &card, &launch, &request.text, model).map_err(CardActionError::from)
    })
    .await
}

/// The model the card's session runs on now. The next prompt sheet names it before a send.
async fn card_model(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || {
        state
            .db
            .card(&id)
            .map(|found| found.map(|(card, _)| crate::cards::session_model(&state.db, &card)))
    })
    .await
    {
        Ok(Ok(Some(model))) => axum::Json(serde_json::json!({"model": model})).into_response(),
        Ok(Ok(None)) => error_response(axum::http::StatusCode::NOT_FOUND, "card not found"),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

/// Start a fresh session for the card. It never resumes the card's own session.
async fn dispatch_new(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    request: Option<axum::Json<DispatchRequest>>,
) -> axum::response::Response {
    let mut request = request.map(|request| request.0).unwrap_or_default();
    request.new_window = true;
    dispatch_with(state, id, request).await
}

/// Save a request's image under the daemon's `uploads/`, or the 400 to answer with.
async fn store_image(
    db_file: &std::path::Path,
    image: Option<ImageRequest>,
) -> Result<Option<crate::uploads::Upload>, Box<axum::response::Response>> {
    let Some(image) = image else {
        return Ok(None);
    };
    let db_file = db_file.to_path_buf();
    match tokio::task::spawn_blocking(move || {
        crate::uploads::store(&db_file, &image.media_type, &image.data)
    })
    .await
    {
        Ok(Ok(upload)) => Ok(Some(upload)),
        Ok(Err(error)) => Err(Box::new(error_response(axum::http::StatusCode::BAD_REQUEST, &error))),
        Err(error) => Err(Box::new(internal_error(error))),
    }
}

async fn close(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    request: Option<axum::Json<CardNoteRequest>>,
) -> axum::response::Response {
    let note = request.and_then(|request| request.0.note).filter(|note| !note.trim().is_empty());
    let launch = state.launch.clone();
    card_action(state, id, move |db, card| {
        crate::cards::close(db, &card, note.as_deref()).inspect(|()| crate::cards::end_gate(&card, &launch))
    })
    .await
}
async fn request_report(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    let launch = state.launch.clone();
    card_action(state, id, move |db, card| crate::cards::request_report(db, &card, &launch)).await
}

async fn restore(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    let launch = state.launch.clone();
    card_action(state, id, move |db, card| crate::cards::restore(db, &card, &launch)).await
}

async fn open_cli(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    let launch = state.launch.clone();
    card_action(state, id, move |db, card| crate::cards::open_cli(db, &card, &launch)).await
}
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HandOverRequest {
    session_id: String,
    cwd: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    planning: bool,
    #[serde(default)]
    prompt: Option<String>,
}

/// Hands a live CLI session to the ompsdk pool. The CLI calls this before it exits.
async fn hand_over(
    State(state): State<Arc<AppState>>,
    axum::Json(request): axum::Json<HandOverRequest>,
) -> axum::response::Response {
    let valid = !request.session_id.is_empty()
        && request.session_id.len() <= 128
        && request.session_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !valid {
        return error_response(axum::http::StatusCode::BAD_REQUEST, "invalid session_id");
    }
    let launch = state.launch.clone();
    let work_state = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let lock = work_state.db.answer_lock(&format!("ompsdk:{}", request.session_id));
        let _guard = lock.lock().unwrap();
        let title = request.title.filter(|title| !title.trim().is_empty()).unwrap_or_else(|| request.session_id.clone());
        let prompt = request.prompt.filter(|prompt| !prompt.trim().is_empty());
        crate::cards::hand_over(&work_state.db, &launch, &request.session_id, &request.cwd, &title, request.planning, prompt)
    })
    .await;
    match result {
        Ok(Ok(())) => {
            broadcast(&state).await;
            axum::Json(serde_json::json!({"ok": true})).into_response()
        }
        Ok(Err(error)) => error_response(axum::http::StatusCode::UNPROCESSABLE_ENTITY, &error),
        Err(error) => internal_error(error),
    }
}

/// Puts a fresh copy of a handled card back in the queue. The original and its swipes stay as they are.
async fn reload(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    let work_state = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let lock = work_state.db.answer_lock(&id);
        let _guard = lock.lock().unwrap();
        let Some((original, swipe)) = work_state.db.card(&id)? else {
            return Ok::<_, rusqlite::Error>(Err((axum::http::StatusCode::NOT_FOUND, "card not found")));
        };
        if swipe.as_ref().is_none_or(|swipe| swipe.action == "later") {
            return Ok(Err((axum::http::StatusCode::CONFLICT, "card is already queued")));
        }
        if original.record_only {
            return Ok(Err((axum::http::StatusCode::CONFLICT, "record-only requests are re-raised by their producer")));
        }
        let copy_prefix = format!("reload:{}:", original.id);
        let now_ms = crate::events::now_ms();
        let copy_queued = work_state
            .db
            .queue(now_ms)?
            .iter()
            .any(|card| card.id == original.id || card.id.starts_with(&copy_prefix));
        if copy_queued {
            return Ok(Err((axum::http::StatusCode::CONFLICT, "card is already queued")));
        }
        let mut copy = original;
        copy.id = format!("{copy_prefix}{}", uuid::Uuid::new_v4());
        copy.created_ms = now_ms;
        work_state.db.insert_card(&copy)?;
        Ok(Ok(copy.id))
    })
    .await;
    match result {
        Ok(Ok(Ok(card))) => {
            broadcast(&state).await;
            axum::Json(serde_json::json!({"ok": true, "card": card})).into_response()
        }
        Ok(Ok(Err((status, message)))) => error_response(status, message),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRequest {
    prompt: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    /// The task preset, `fix` for a plain session and `investigate` for a context launch when
    /// unset.
    #[serde(default)]
    task: Option<String>,
    /// The direction from the user. A request that names one dispatches its prompt as context.
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    executor: Option<String>,
    /// Effort the Plan into execution model takes.
    #[serde(default)]
    executor_thinking: Option<String>,
    #[serde(default)]
    image: Option<ImageRequest>,
    #[serde(default)]
    request_id: Option<String>,
}
/// A model entry for the shared pickers, named by its omp selector. A role whose model names a
/// thinking level carries it as `level`, so a sheet can name the level a launch runs at.
#[derive(Clone, serde::Serialize)]
struct Model {
    selector: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    efforts: Option<Vec<String>>,
}

#[derive(Clone, Default)]
struct ModelCatalog {
    models: Vec<Model>,
    execution_models: Vec<Model>,
}

/// One nonblocking snapshot holds omp's general and Plan Review model choices.
static MODELS: std::sync::RwLock<ModelCatalog> = std::sync::RwLock::new(ModelCatalog {
    models: Vec::new(),
    execution_models: Vec::new(),
});

/// The files in omp's agent directory that hold its roles, enabledModels whitelist and custom models.
const OMP_CONFIG_FILES: [&str; 2] = ["config.yml", "models.yml"];

/// How often the catalog thread checks omp's config files for a change.
const MODELS_CHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// The modification times of [`OMP_CONFIG_FILES`] in order; a missing file reads as `None`.
type ConfigStamp = Vec<Option<std::time::SystemTime>>;

fn omp_agent_dir() -> Option<std::path::PathBuf> {
    let output = match std::process::Command::new("omp")
        .args(["config", "path"])
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".omp/agent"));
        }
        Err(_) => return None,
    };
    let dir = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !dir.is_empty()).then(|| dir.into())
}

pub(crate) fn transcript_agent_dir() -> Option<&'static std::path::Path> {
    static AGENT_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    if let Some(dir) = AGENT_DIR.get() {
        return Some(dir.as_path());
    }
    let dir = omp_agent_dir()?;
    let _ = AGENT_DIR.set(dir);
    AGENT_DIR.get().map(std::path::PathBuf::as_path)
}

/// Starts the catalog thread when first forced; forcing only spawns, it never waits. The thread
/// loads at once, then retries after a failed catalog query.
static MODELS_LOAD: std::sync::LazyLock<()> = std::sync::LazyLock::new(|| {
    let _ = std::thread::Builder::new()
        .name("triage-models".to_owned())
        .spawn(|| {
            let mut loaded = None;
            loop {
                let dir = omp_agent_dir();
                refresh_models(dir.as_deref(), &mut loaded);
                std::thread::sleep(MODELS_CHECK);
            }
        });
});



fn config_stamp(dir: &std::path::Path) -> ConfigStamp {
    OMP_CONFIG_FILES
        .iter()
        .map(|file| std::fs::metadata(dir.join(file)).and_then(|meta| meta.modified()).ok())
        .collect()
}

/// Loads the catalog when no successful snapshot exists or omp's config changes. Failed queries leave the stamp unset, so the next 30-second check retries. Successful empty lists are cached.
fn refresh_models(dir: Option<&std::path::Path>, loaded: &mut Option<ConfigStamp>) -> bool {
    let stamp = dir.map(config_stamp).unwrap_or_default();
    if loaded.as_ref() == Some(&stamp) {
        return false;
    }
    let (models, models_ok) = load_models();
    let (execution_models, execution_models_ok) = load_execution_models(&models);
    if let Ok(mut slot) = MODELS.write() {
        *slot = ModelCatalog { models, execution_models };
    }
    if models_ok && execution_models_ok {
        *loaded = Some(stamp);
    }
    true
}

/// Parses `omp config get modelRoles --json` output into `@role` picker entries; a missing or
/// null `value`, or invalid JSON, yields none. The entry name carries the role's model so the
/// picker can tell roles apart: `smol role (bedrock-mantle/openai.gpt-6-luna:medium)`. Given the
/// chat catalog, a role whose model is outside it is left out, such as `web` on `web/searxng`,
/// which `omp --model @web` rejects.
fn roles_from_config(stdout: &str, chat: Option<&[Model]>) -> Vec<Model> {
    let parsed: serde_json::Value = serde_json::from_str(stdout).unwrap_or_default();
    let mut roles: Vec<(String, String, Option<String>)> = parsed["value"]
        .as_object()
        .map(|roles| {
            roles
                .iter()
                .filter(|(_, model)| {
                    chat.zip(model.as_str()).is_none_or(|(chat, model)| in_catalog(chat, model))
                })
                .map(|(role, model)| {
                    let model = model.as_str().unwrap_or_default();
                    let level = crate::ompsdk::split_level(model).1.map(str::to_owned);
                    (role.clone(), format!("{role} role ({model})"), level)
                })
                .collect()
        })
        .unwrap_or_default();
    roles.sort();
    roles
        .into_iter()
        .map(|(role, name, level)| Model { selector: format!("@{role}"), name, level, efforts: None })
        .collect()
}

/// Whether `model`, whole or without a trailing `:<thinking level>`, is a selector in `chat`.
fn in_catalog(chat: &[Model], model: &str) -> bool {
    let base = model
        .rsplit_once(':')
        .filter(|(_, level)| crate::cards::THINKING_LEVELS.contains(level))
        .map_or(model, |(base, _)| base);
    chat.iter().any(|entry| entry.selector == model || entry.selector == base)
}

/// The configured omp model roles, checked against `chat` when the catalog loaded; a failed query
/// contributes nothing and the picker keeps the models.
fn load_roles(chat: Option<&[Model]>) -> Vec<Model> {
    let output = std::process::Command::new("omp").args(["config", "get", "modelRoles", "--json"]).output();
    let Some(output) = output.ok().filter(|o| o.status.success()) else { return Vec::new() };
    roles_from_config(&String::from_utf8_lossy(&output.stdout), chat)
}


/// Parses string-array values printed by `omp config get`; invalid JSON is `None`.
fn string_list_from_config(stdout: &str) -> Option<Vec<String>> {
    let parsed: serde_json::Value = serde_json::from_str(stdout).ok()?;
    Some(
        parsed["value"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect(),
    )
}

/// The configured enabledModels whitelist; a failed query yields an empty list, which filters nothing.
fn load_enabled() -> Vec<String> {
    let output = std::process::Command::new("omp").args(["config", "get", "enabledModels", "--json"]).output();
    let Some(output) = output.ok().filter(|o| o.status.success()) else { return Vec::new() };
    string_list_from_config(&String::from_utf8_lossy(&output.stdout)).unwrap_or_default()
}

/// Builds role selectors in Plan Review's configured order.
fn execution_models(models: &[Model], cycle: &[String]) -> Vec<Model> {
    cycle
        .iter()
        .map(|role| {
            let selector = format!("@{role}");
            models
                .iter()
                .find(|model| model.selector == selector)
                .cloned()
                .unwrap_or_else(|| Model { selector, name: format!("{role} role"), level: None, efforts: None })
        })
        .collect()
}

/// Loads model roles in the configured Plan Review order.
fn load_execution_models(models: &[Model]) -> (Vec<Model>, bool) {
    let output = std::process::Command::new("omp").args(["config", "get", "cycleOrder", "--json"]).output();
    let Some(output) = output.ok().filter(|o| o.status.success()) else { return (Vec::new(), false) };
    let Some(cycle) = string_list_from_config(&String::from_utf8_lossy(&output.stdout)) else {
        return (Vec::new(), false);
    };
    (execution_models(models, &cycle), true)
}

/// Matches omp's case-insensitive `enabledModels` globs. A single `*` stops at `/`.
/// A double `**` can span `/`.
const ENABLED_GLOB: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: false,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// Filters catalog rows using exact selectors or `enabledModels` glob patterns.
// shortcut: brace expansion is not parsed. Add it if `enabledModels` starts using brace patterns.
fn enabled_filter(enabled: &[String]) -> impl Fn(&str, &str) -> bool + '_ {
    let (patterns, exact): (Vec<&str>, Vec<&str>) = enabled
        .iter()
        .map(|entry| crate::ompsdk::split_level(entry).0)
        .partition(|entry| entry.contains(['*', '?', '[']));
    let patterns: Vec<glob::Pattern> = patterns
        .into_iter()
        .filter_map(|pattern| glob::Pattern::new(pattern).ok())
        .collect();
    move |selector, id| {
        enabled.is_empty()
            || exact.iter().any(|entry| entry.eq_ignore_ascii_case(selector))
            || patterns
                .iter()
                .any(|pattern| pattern.matches_with(selector, ENABLED_GLOB) || pattern.matches_with(id, ENABLED_GLOB))
    }
}

/// Parses omp's model catalog. The catalog contains every bundled model, including rows that
/// cannot run. The `amazon-bedrock` entry lists bare `openai.gpt-6-luna`, which returns HTTP 400
/// because Bedrock requires an inference profile such as `global.` or `us.`. `enabled_filter`
/// applies the configured `enabledModels` whitelist. An empty whitelist leaves all catalog rows.
fn parse_catalog(stdout: &str, enabled: &[String]) -> Option<Vec<Model>> {
    let parsed: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let admits = enabled_filter(enabled);
    Some(
        parsed["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let selector = m["selector"].as_str()?;
                if !admits(selector, m["id"].as_str().unwrap_or(selector)) {
                    return None;
                }
                let name = m["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(selector);
                Some(Model { selector: selector.to_owned(), name: name.to_owned(), level: None, efforts: None })
            })
            .collect(),
    )
}

fn load_models() -> (Vec<Model>, bool) {
    let output = std::process::Command::new("omp").args(["models", "--json"]).output();
    let output = output.ok().filter(|o| o.status.success());
    let stdout = output.as_ref().map(|o| String::from_utf8_lossy(&o.stdout));
    let roles = load_roles(stdout.as_deref().and_then(|s| parse_catalog(s, &[])).as_deref());
    let Some(catalog) = stdout.as_deref().and_then(|s| parse_catalog(s, &load_enabled())) else {
        return (roles, false);
    };
    (roles.into_iter().chain(catalog).collect(), true)
}

/// How many models the sheets put on buttons beside the model search.
const TOP_MODELS: usize = 4;

/// The models for the buttons beside a sheet's model search. The `--top-model` pins come first
/// in flag order. The models launches named most fill the rest. A default that no pin names
/// earns a button by use like any other model. A model the catalog does not list gets no button.
fn top_models(pinned: &[String], used: Vec<String>, listed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut top: Vec<String> = Vec::with_capacity(TOP_MODELS);
    for selector in pinned.iter().cloned().chain(used) {
        if top.len() == TOP_MODELS {
            break;
        }
        if listed(&selector) && !top.contains(&selector) {
            top.push(selector);
        }
    }
    top
}


/// Count the model a launch request names toward those buttons. A failed write loses one count.
fn note_model_use(db: &Db, launch: &crate::cards::Launch, model: Option<&str>) {
    if let Ok(Some(model)) = crate::cards::model_selector(model) {
        let _ = db.record_model_use(launch.engine.selector_space(), model, crate::events::now_ms());
    }
}

async fn models(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(query): axum::extract::Query<ModelsQuery>,
) -> axum::response::Response {
    let engine = match query.engine.as_deref().map(str::trim).filter(|engine| !engine.is_empty()) {
        Some(name) => match crate::cards::Engine::parse(name) {
            Some(engine) => engine,
            None => return error_response(axum::http::StatusCode::BAD_REQUEST, &format!("unknown engine {name}")),
        },
        None => state.launch.engine,
    };
    // The daemon's model and level are selectors of its own engine family. dsh pins its own
    // routes and efforts, and no daemon selector carries over to it.
    let (default, default_thinking) = if engine != crate::cards::Engine::Dsh
        && engine.shares_selectors(state.launch.engine)
    {
        (state.launch.model.as_deref(), state.launch.thinking.as_deref())
    } else {
        (None, None)
    };
    let used = {
        let state = Arc::clone(&state);
        let space = engine.selector_space();
        tokio::task::spawn_blocking(move || state.db.top_models(space, crate::events::now_ms()))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    };
    if engine == crate::cards::Engine::Dsh {
        let rows = match state.launch.dsh_route_dir.as_deref() {
            Some(dir) => crate::cards::dsh_catalog(dir),
            None => Err("dsh needs --dsh-route-dir for its Magpie routes".to_owned()),
        };
        let rows = match rows {
            Ok(rows) => rows,
            Err(error) => return error_response(axum::http::StatusCode::SERVICE_UNAVAILABLE, &error),
        };
        let row = |row: &crate::cards::DshModel| Model {
            selector: row.selector.clone(),
            name: row.name.clone(),
            level: None,
            efforts: Some(row.efforts.clone()),
        };
        // A daemon flag replaces a default only when it names a row of this catalog.
        let listed = |selector: Option<&str>, fallback: &'static str| {
            selector.filter(|selector| rows.iter().any(|row| row.selector == *selector)).unwrap_or(fallback).to_owned()
        };
        let planner = listed(state.launch.model.as_deref(), crate::cards::DSH_ROUTE);
        let executor = listed(state.launch.executor.as_deref(), crate::cards::DSH_ROUTE);
        // The default level is the daemon's flag or the phase constant, and only when the default row lists it.
        let level_of = |selector: &str, flag: Option<&str>, fallback: &str| {
            let efforts = rows.iter().find(|row| row.selector == selector).map(|row| row.efforts.as_slice()).unwrap_or_default();
            flag.filter(|level| efforts.iter().any(|offered| offered == level)).unwrap_or(fallback).to_owned()
        };
        let flag = state.launch.thinking.as_deref();
        let mut thinking: Vec<String> = rows.iter().flat_map(|row| row.efforts.iter().cloned()).collect();
        thinking.sort();
        thinking.dedup();
        let body = serde_json::json!({
            "engine": engine.name(),
            "models": rows.iter().map(row).collect::<Vec<_>>(),
            "execution_models": rows.iter().map(row).collect::<Vec<_>>(),
            "thinking": thinking,
            "default_mode": crate::cards::DEFAULT_MODE,
            "default": planner,
            "default_thinking": level_of(&planner, flag, crate::cards::PLANNER_EFFORT),
            "goal_default": executor,
            "goal_default_thinking": level_of(&executor, flag, crate::cards::EXECUTION_EFFORT),
            "default_executor": executor,
            "default_executor_thinking": level_of(&executor, flag, crate::cards::EXECUTION_EFFORT),
            "top": top_models(&state.pinned_models, used, |selector| rows.iter().any(|row| row.selector == selector)),
        });
        return axum::Json(body).into_response();
    }
    let body = {
        let catalog = MODELS.try_read().map(|slot| slot.clone()).unwrap_or_default();
        serde_json::json!({
            "engine": engine.name(),
            "models": catalog.models,
            "execution_models": catalog.execution_models,
            "thinking": crate::cards::THINKING_LEVELS,
            "default_mode": crate::cards::DEFAULT_MODE,
            "default": default,
            "default_thinking": default_thinking,
            "default_executor": state.launch.omp_executor(),
            "top": top_models(&state.pinned_models, used, |selector| catalog.models.iter().any(|model| model.selector == selector)),
        })
    };
    axum::Json(body).into_response()
}

async fn tmux_sessions(State(state): State<Arc<AppState>>) -> axum::response::Response {
    let listing = tokio::task::spawn_blocking(|| {
        crate::tmux::list_sessions().map(|sessions| {
            // Directories only suggest, so a failed pane listing leaves them empty.
            let directories = crate::tmux::list_panes()
                .map(|panes| pane_directories(panes.iter().map(|pane| pane.cwd.as_str())))
                .unwrap_or_default();
            (sessions, directories)
        })
    });
    match listing.await {
        Ok(Ok((sessions, directories))) => axum::Json(serde_json::json!({
            "sessions": sessions,
            "default": state.launch.session.as_deref().unwrap_or(crate::cards::DEFAULT_SESSION),
            "directories": directories,
        }))
        .into_response(),
        Ok(Err(error)) => error_response(axum::http::StatusCode::BAD_GATEWAY, &error.to_string()),
        Err(error) => internal_error(error),
    }
}
#[derive(serde::Deserialize)]
struct UsageRequest {
    client: String,
    device: String,
    input: String,
    name: String,
}

/// Count one use of a client control.
async fn usage(axum::Json(request): axum::Json<UsageRequest>) -> axum::response::Response {
    if crate::metrics::ui_event(&request.client, &request.device, &request.input, &request.name) {
        axum::Json(serde_json::json!({"ok": true})).into_response()
    } else {
        error_response(axum::http::StatusCode::BAD_REQUEST, "invalid usage event")
    }
}

/// The usage metrics in the Prometheus text format. The queue gauges are read as of now.
async fn usage_metrics(State(state): State<Arc<AppState>>) -> axum::response::Response {
    let now = crate::events::now_ms();
    let read = tokio::task::spawn_blocking(move || {
        Ok::<_, rusqlite::Error>((state.db.queue(now)?, state.db.deferred(now)?.len()))
    })
    .await;
    match read {
        Ok(Ok((cards, deferred))) => {
            crate::metrics::queue(&cards, deferred, now);
            ([(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")], crate::metrics::render()).into_response()
        }
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}


/// The sessions at work, which the In flight view lists.
async fn working(State(state): State<Arc<AppState>>) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || crate::cards::working(&state.db, &state.launch)).await {
        Ok(sessions) => axum::Json(serde_json::json!({"sessions": sessions})).into_response(),
        Err(error) => internal_error(error),
    }
}

/// Distinct pane working directories, those most panes share first and ties in path order,
/// so the New session sheet can offer the places sessions already run.
fn pane_directories<'a>(cwds: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for cwd in cwds.into_iter().filter(|cwd| !cwd.is_empty()) {
        *counts.entry(cwd).or_default() += 1;
    }
    let mut directories: Vec<_> = counts.into_iter().collect();
    directories.sort_by_key(|directory| std::cmp::Reverse(directory.1));
    directories.into_iter().map(|(cwd, _)| cwd.to_owned()).collect()
}

async fn start_session(
    State(state): State<Arc<AppState>>,
    axum::Json(request): axum::Json<SessionRequest>,
) -> axum::response::Response {
    let cwd = match crate::cards::workdir(request.cwd.as_deref().unwrap_or_default()) {
        Ok(cwd) => cwd,
        Err(error) => return error_response(axum::http::StatusCode::BAD_REQUEST, &error),
    };
    let mut launch = state.launch.clone();
    if let Some(session) = request.session.filter(|session| !session.trim().is_empty()) {
        launch.session = Some(session);
    }
    if let Err(error) = apply_launch_choices(
        &mut launch,
        request.engine.as_deref(),
        request.model.as_deref(),
        request.thinking.as_deref(),
    ) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    // Reject a bad mode or task now; the worker parses the mode again, because `Start` borrows
    // the request.
    let checked = crate::cards::Start::parse(
        request.mode.as_deref(),
        &launch,
        request.executor.as_deref(),
        request.executor_thinking.as_deref(),
    )
    .and_then(|start| check_start(&launch, start));
    if let Err(error) = checked {
        return error_response(axum::http::StatusCode::BAD_REQUEST, &error);
    }
    let task = match request.task.as_deref() {
        None if request.note.is_some() => crate::cards::Task::Investigate,
        None => crate::cards::Task::Fix,
        Some(task) => match crate::cards::Task::parse(task) {
            Some(task) => task,
            None => return error_response(axum::http::StatusCode::BAD_REQUEST, "unknown task"),
        },
    };
    // A slow session start must not hold the response. A worker sends its outcome once; the
    // handler waits LAUNCH_GRACE for it, and a watcher turns a later failure into a card.
    // shortcut: a restart forgets the ids, so a retry after a restart launches again.
    let (tx, mut rx) = tokio::sync::watch::channel::<LaunchOutcome>(None);
    if let Some(id) = request.request_id.clone() {
        let known = {
            let mut starts = STARTS.lock().unwrap();
            match starts.get(&id).cloned() {
                Some(existing) => Some(existing),
                None => {
                    starts.insert(id, rx.clone());
                    None
                }
            }
        };
        if let Some(mut existing) = known {
            if tokio::time::timeout(LAUNCH_GRACE, existing.wait_for(Option::is_some)).await.is_ok() {
                let outcome = existing.borrow().clone();
                return match outcome {
                    Some(Ok(pane)) => axum::Json(serde_json::json!({"ok": true, "pane": pane})).into_response(),
                    Some(Err(error)) => error_response(axum::http::StatusCode::BAD_REQUEST, &error),
                    None => internal_error("launch answered nothing"),
                };
            }
            return (axum::http::StatusCode::ACCEPTED, axum::Json(serde_json::json!({"ok": true, "starting": true}))).into_response();
        }
    }
    let request_id = request.request_id.clone();
    let action_state = Arc::clone(&state);
    let prompt = request.prompt.clone();
    tokio::task::spawn_blocking(move || {
        note_model_use(&action_state.db, &launch, request.model.as_deref());
        let outcome = (|| {
            let start = crate::cards::Start::parse(
                request.mode.as_deref(),
                &launch,
                request.executor.as_deref(),
                request.executor_thinking.as_deref(),
            )?;
            let image = match request.image.as_ref() {
                Some(image) => Some(crate::uploads::store(
                    action_state.db.path(),
                    &image.media_type,
                    &image.data,
                )?),
                None => None,
            };
            match request.note.as_deref() {
                None => crate::cards::start_session(
                    &action_state.db,
                    &request.prompt,
                    &cwd,
                    &launch,
                    start,
                    task,
                    image.as_ref(),
                ),
                Some(note) => crate::cards::dispatch_context(
                    &action_state.db,
                    &request.prompt,
                    task,
                    note,
                    &cwd,
                    &launch,
                    start,
                    image.as_ref(),
                ),
            }
        })();
        if let (Err(_), Some(id)) = (&outcome, &request_id) {
            STARTS.lock().unwrap().remove(id);
        }
        let _ = tx.send(Some(outcome));
    });
    if tokio::time::timeout(LAUNCH_GRACE, rx.changed()).await.is_ok() {
        return match rx.borrow_and_update().clone() {
            Some(Ok(pane)) => axum::Json(serde_json::json!({"ok": true, "pane": pane})).into_response(),
            Some(Err(error)) => error_response(axum::http::StatusCode::BAD_REQUEST, &error),
            None => internal_error("launch answered nothing"),
        };
    }
    let watcher = Arc::clone(&state);
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let outcome = { rx.borrow_and_update().clone() };
            if let Some(Err(error)) = outcome {
                report_failed_launch(&watcher, &prompt, &error).await;
                break;
            }
        }
    });
    (axum::http::StatusCode::ACCEPTED, axum::Json(serde_json::json!({"ok": true, "starting": true}))).into_response()
}

/// How long Start waits for the engine before it answers "still starting". Shorter than a slow
/// launch, longer than a healthy one, which answers in well under a second.
const LAUNCH_GRACE: std::time::Duration = std::time::Duration::from_millis(2000);

type LaunchOutcome = Option<Result<String, String>>;

// Start ids in flight or answered this run. A failed launch removes its id so a retry launches again.
static STARTS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, tokio::sync::watch::Receiver<LaunchOutcome>>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Tell the inbox a launch it had already accepted failed, so a background failure is never
/// silent. The card carries the engine's error and the prompt that was not started.
async fn report_failed_launch(state: &Arc<AppState>, prompt: &str, error: &str) {
    eprintln!("triage: launch failed: {error}");
    let event = crate::events::CloudEvent {
        specversion: "1.0".to_owned(),
        id: format!("launch-failed:{}", uuid::Uuid::new_v4()),
        source: "triage://launch".to_owned(),
        r#type: crate::events::T_INFO.to_owned(),
        subject: Some("Could not start the session".to_owned()),
        time: None,
        priority: Some(2),
        data: serde_json::json!({
            "title": "Could not start the session",
            "body": format!("{error}\n\n{prompt}"),
            "level": "warn",
        }),
    };
    let card = card_from_event(&event);
    let stored_card = card.clone();
    let db = Arc::clone(state);
    let stored = tokio::task::spawn_blocking(move || db.db.insert_event(&event, stored_card.as_ref())).await;
    if !matches!(stored, Ok(Ok(true))) {
        return;
    }
    broadcast(state).await;
}

async fn skip(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    #[cfg(test)]
    let result = write_swipe(&state, id, "skipped", None, None).await;
    #[cfg(not(test))]
    let result = write_swipe(&state, id, "skipped", None).await;
    swipe_response(result)
}

#[cfg(test)]
async fn skip_with_prewrite_gate(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Extension(gate): axum::Extension<Arc<PreWriteGate>>,
) -> axum::response::Response {
    let result = write_swipe(&state, id, "skipped", None, Some(gate)).await;
    swipe_response(result)
}
#[derive(serde::Deserialize)]
struct LaterRequest {
    #[serde(default)]
    minutes: Option<i64>,
}

fn later_until(request: Option<axum::Json<LaterRequest>>) -> Result<i64, Box<axum::response::Response>> {
    let minutes = request.and_then(|request| request.0.minutes).unwrap_or(25);
    if minutes < 0 {
        return Err(Box::new(error_response(axum::http::StatusCode::BAD_REQUEST, "invalid minutes")));
    }
    minutes
        .checked_mul(60_000)
        .and_then(|delay| crate::events::now_ms().checked_add(delay))
        .ok_or_else(|| Box::new(error_response(axum::http::StatusCode::BAD_REQUEST, "invalid minutes")))
}

async fn later(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    request: Option<axum::Json<LaterRequest>>,
) -> axum::response::Response {
    let until_ms = match later_until(request) {
        Ok(until_ms) => until_ms,
        Err(error) => return *error,
    };
    #[cfg(test)]
    let result = write_swipe(&state, id, "later", Some(until_ms), None).await;
    #[cfg(not(test))]
    let result = write_swipe(&state, id, "later", Some(until_ms)).await;
    swipe_response(result)
}

#[cfg(test)]
async fn later_with_prewrite_gate(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Extension(gate): axum::Extension<Arc<PreWriteGate>>,
    request: Option<axum::Json<LaterRequest>>,
) -> axum::response::Response {
    let until_ms = match later_until(request) {
        Ok(until_ms) => until_ms,
        Err(error) => return *error,
    };
    let result = write_swipe(&state, id, "later", Some(until_ms), Some(gate)).await;
    swipe_response(result)
}

fn swipe_response(result: Result<(), Box<axum::response::Response>>) -> axum::response::Response {
    result.map_or_else(|error| *error, |_| axum::Json(serde_json::json!({"ok": true})).into_response())
}

async fn write_swipe(
    state: &Arc<AppState>,
    id: String,
    action: &str,
    until_ms: Option<i64>,
    #[cfg(test)] prewrite_gate: Option<Arc<PreWriteGate>>,
) -> Result<(), Box<axum::response::Response>> {
    let write_state = Arc::clone(state);
    let action = action.to_owned();
    let result = tokio::task::spawn_blocking(move || {
        let lock = write_state.db.answer_lock(&id);
        let _guard = lock.lock().unwrap();
        let Some((card, swipe)) = write_state.db.card(&id)? else {
            return Ok::<_, rusqlite::Error>(Err((axum::http::StatusCode::NOT_FOUND, "card not found")));
        };
        let queued = crate::cards::queued_for_answer(swipe.as_ref());
        if !queued {
            return Ok(Err((axum::http::StatusCode::CONFLICT, "card is not queued")));
        }
        #[cfg(test)]
        if let Some(gate) = &prewrite_gate {
            gate.pause(&id);
        }
        let skipped = action == "skipped";
        let swipe = crate::events::Swipe {
            card: id,
            action,
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms,
            reason: None,
            at_ms: crate::events::now_ms(),
        };
        write_state.db.swipe(&swipe)?;
        if skipped {
            crate::cards::end_gate(&card, &write_state.launch);
        }
        Ok(Ok(()))
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => {
            broadcast(state).await;
            Ok(())
        }
        Ok(Ok(Err((status, message)))) => Err(Box::new(error_response(status, message))),
        Ok(Err(error)) => Err(Box::new(internal_error(error))),
        Err(error) => Err(Box::new(internal_error(error))),
    }
}

#[derive(serde::Deserialize)]
struct RemindRequest {
    check: Option<usize>,
    minutes: i64,
}

/// Bring pending checks back as cards of their own after `minutes`. The report card stays
/// queued, because a reminder answers nothing. A reminder's id names the report and the
/// check's index, so setting a check again moves its time.
async fn remind(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(request): axum::Json<RemindRequest>,
) -> axum::response::Response {
    if !(1..=525_600).contains(&request.minutes) {
        return error_response(axum::http::StatusCode::BAD_REQUEST, "invalid minutes");
    }
    let write_state = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let lock = write_state.db.answer_lock(&id);
        let _guard = lock.lock().unwrap();
        let Some((report, swipe)) = write_state.db.card(&id)? else {
            return Ok::<_, rusqlite::Error>(Err((axum::http::StatusCode::NOT_FOUND, "card not found")));
        };
        if !crate::cards::queued_for_answer(swipe.as_ref()) {
            return Ok(Err((axum::http::StatusCode::CONFLICT, "card is not queued")));
        }
        if report.checks.is_empty() {
            return Ok(Err((axum::http::StatusCode::BAD_REQUEST, "card has no pending check")));
        }
        let chosen: Vec<usize> = match request.check {
            None => (0..report.checks.len()).collect(),
            Some(index) if index < report.checks.len() => vec![index],
            _ => return Ok(Err((axum::http::StatusCode::BAD_REQUEST, "invalid check"))),
        };
        let now = crate::events::now_ms();
        for index in chosen {
            let check = report.checks[index].clone();
            let reminder = crate::events::Card {
                id: format!("reminder:{}:{}", report.id, index),
                kind: crate::events::Kind::Info,
                priority: 3,
                created_ms: now,
                source: crate::events::Source {
                    uri: "triage://reminder".to_owned(),
                    label: report.source.label.clone(),
                    cwd: report.source.cwd.clone(),
                    ..crate::events::Source::default()
                },
                title: format!("Check: {}", check),
                star: crate::events::Star::default(),
                options: vec![crate::events::CardOption {
                    label: "Acknowledge".to_owned(),
                    recommended: true,
                    ..crate::events::CardOption::default()
                }],
                allow_other: false,
                questions: Vec::new(),
                body: Some(format!("From: {}\n\n{}", report.title, check)),
                refs: Vec::new(),
                level: Some("info".to_owned()),
                tool_call_id: None,
                record_only: false,
                gate: None,
                report_due: false,
                engine: None,
                status: Some(crate::events::CardStatus::Notice),
                checks: Vec::new(),
                files: Vec::new(),
            };
            write_state.db.insert_card(&reminder)?;
            write_state.db.swipe(&crate::events::Swipe {
                card: reminder.id.clone(),
                action: "later".to_owned(),
                option: None,
                text: None,
                note: None,
                draft: None,
                until_ms: Some(now + request.minutes * 60_000),
                reason: Some("reminder".to_owned()),
                at_ms: now,
            })?;
        }
        Ok(Ok(()))
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => {
            broadcast(&state).await;
            axum::Json(serde_json::json!({"ok": true})).into_response()
        }
        Ok(Ok(Err((status, message)))) => error_response(status, message),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

async fn history(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(query): axum::extract::Query<HistoryQuery>,
) -> axum::response::Response {
    let result = tokio::task::spawn_blocking(move || {
        state.db.history_with_count_between(
            query.limit.min(MAX_HISTORY_LIMIT),
            query.source.as_deref().filter(|source| !source.is_empty()),
            query.before,
            query.today_start_ms.zip(query.today_end_ms),
        )
    })
    .await;
    match result {
        Ok(Ok((cards, today_count, next_before))) => {
            let cards: Vec<_> = cards
                .into_iter()
                // The history list shows a title, a source and an option label; bodies stay here.
                .map(|(card, swipe)| {
                    let options: Vec<_> =
                        card.options.iter().map(|option| serde_json::json!({"label": option.label})).collect();
                    serde_json::json!({
                        "card": {"id": card.id, "kind": card.kind, "title": card.title, "source": card.source, "options": options, "status": card.status, "refs": card.refs, "record_only": card.record_only},
                        "swipe": swipe,
                    })
                })
                .collect();
            let mut response = serde_json::Map::new();
            response.insert("cards".into(), serde_json::json!(cards));
            if let Some(today_count) = today_count {
                response.insert("today_count".into(), serde_json::json!(today_count));
            }
            if let Some(next_before) = next_before {
                response.insert("next_before".into(), serde_json::json!(next_before));
            } else {
                response.insert("next_before".into(), serde_json::Value::Null);
            }
            axum::Json(response).into_response()
        }
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

/// One stored card in full, queued or handled. autorules Leadflow reads it by id.
async fn read_card(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || state.db.card(&id)).await {
        Ok(Ok(Some((card, _)))) => axum::Json(serde_json::json!({"card": card})).into_response(),
        Ok(Ok(None)) => error_response(axum::http::StatusCode::NOT_FOUND, "card not found"),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

/// One file a card hands over, read as it stands on disk now. The response can only be a PDF,
/// a raster image or text, and its headers stop a browser from treating it as anything else.
async fn card_file(
    State(state): State<Arc<AppState>>,
    axum::extract::Path((id, index)): axum::extract::Path<(String, usize)>,
) -> axum::response::Response {
    use crate::files::{Preview, Refusal};
    match tokio::task::spawn_blocking(move || -> Result<Result<(Preview, String), Refusal>, String> {
        let card = state.db.card(&id).map_err(|error| error.to_string())?;
        let Some(path) = card.and_then(|(card, _)| card.files.get(index).map(std::path::PathBuf::from)) else {
            return Ok(Err(Refusal::Missing));
        };
        Ok(match crate::files::read(&path) {
            Ok(preview) => {
                let name: String = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("file")
                    .chars()
                    .map(|ch| {
                        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ') {
                            ch
                        } else {
                            '_'
                        }
                    })
                    .collect();
                Ok((preview, name))
            }
            Err(refusal) => Err(refusal),
        })
    })
    .await
    {
        Ok(Ok(Ok((preview, name)))) => {
            let mut response = axum::http::Response::builder()
                .status(axum::http::StatusCode::OK)
                .header(axum::http::header::CONTENT_TYPE, preview.content_type)
                .header(axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(axum::http::header::CACHE_CONTROL, "no-store")
                .header("cross-origin-resource-policy", "same-origin")
                .header(axum::http::header::REFERRER_POLICY, "no-referrer")
                .header(axum::http::header::X_FRAME_OPTIONS, "SAMEORIGIN")
                .header(
                    axum::http::header::CONTENT_DISPOSITION,
                    format!("inline; filename=\"{name}\""),
                );
            if let Some(modified_ms) = preview.modified_ms {
                response = response.header("x-triage-modified", modified_ms.to_string());
            }
            if preview.content_type != "application/pdf" {
                response = response.header(
                    axum::http::header::CONTENT_SECURITY_POLICY,
                    "default-src 'none'; sandbox",
                );
            }
            response.body(axum::body::Body::from(preview.body)).unwrap_or_else(|_| {
                error_response(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "file response failed")
            })
        }
        Ok(Ok(Err(refusal))) => error_response(refusal.status(), refusal.message()),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}

/// Start a card's Context, or hand back the recap that still covers its session.
async fn open_context(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    context_view(state, id, crate::cards::recap::open).await
}

/// A card's Context as it stands.
async fn context(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> axum::response::Response {
    context_view(state, id, |_, path| {
        crate::cards::recap::view(&path).ok_or_else(|| "no recap was started".to_owned())
    })
    .await
}

async fn context_view(
    state: Arc<AppState>,
    id: String,
    view: fn(&crate::db::Db, std::path::PathBuf) -> Result<crate::cards::recap::View, String>,
) -> axum::response::Response {
    let db_state = Arc::clone(&state);
    let card = match tokio::task::spawn_blocking(move || db_state.db.card(&id)).await {
        Ok(Ok(Some((card, _)))) => card,
        Ok(Ok(None)) => return error_response(axum::http::StatusCode::NOT_FOUND, "card not found"),
        Ok(Err(error)) => return internal_error(error),
        Err(error) => return internal_error(error),
    };
    let Some(path) = crate::cards::recap::transcript(&card) else {
        return error_response(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "this card names no session with a transcript",
        );
    };
    match view(&state.db, path) {
        Ok(view) => axum::Json(view).into_response(),
        Err(error) => error_response(axum::http::StatusCode::NOT_FOUND, error.as_str()),
    }
}

fn pane_error_response(
    error: &str,
    fallback: axum::http::StatusCode,
) -> axum::response::Response {
    let status = if error == "pane not found" || error == "session not found" {
        axum::http::StatusCode::NOT_FOUND
    } else {
        fallback
    };
    error_response(status, error)
}

async fn peek(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(pane): axum::extract::Path<String>,
) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || crate::cards::peek(&state.db, &state.launch, &pane)).await {
        Ok(Ok(peek)) => axum::Json(serde_json::json!({
            "text": peek.text,
            "state": pane_state_name(peek.state),
            "width": peek.width,
            "height": peek.height,
        }))
        .into_response(),
        Ok(Err(error)) => pane_error_response(&error, axum::http::StatusCode::BAD_REQUEST),
        Err(error) => internal_error(error),
    }
}

#[derive(serde::Deserialize)]
struct SendRequest {
    text: String,
}

async fn send(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(pane): axum::extract::Path<String>,
    axum::Json(request): axum::Json<SendRequest>,
) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || crate::cards::peek_send(&state.db, &state.launch, &pane, &request.text)).await {
        Ok(Ok(())) => axum::Json(serde_json::json!({"ok": true})).into_response(),
        Ok(Err(error)) => pane_error_response(&error, axum::http::StatusCode::CONFLICT),
        Err(error) => internal_error(error),
    }
}

async fn jump(
    axum::extract::Path(pane): axum::extract::Path<String>,
) -> axum::response::Response {
    let lookup_pane = pane.clone();
    match tokio::task::spawn_blocking(move || {
        crate::tmux::list_panes()
            .map(|panes| panes.iter().any(|candidate| candidate.id == lookup_pane))
    })
    .await
    {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => {
            return error_response(axum::http::StatusCode::NOT_FOUND, "pane not found");
        }
        Ok(Err(error)) => {
            return internal_error(error);
        }
        Err(error) => return internal_error(error),
    }
    match tokio::task::spawn_blocking(move || crate::tmux::jump(&pane)).await {
        Ok(Ok(())) => axum::Json(serde_json::json!({"ok": true})).into_response(),
        Ok(Err(error)) => {
            let message = error.to_string();
            if message.starts_with("can't find pane:") {
                error_response(axum::http::StatusCode::NOT_FOUND, "pane not found")
            } else {
                error_response(axum::http::StatusCode::BAD_REQUEST, &message)
            }
        }
        Err(error) => internal_error(error),
    }
}

fn pane_state_name(state: crate::omp::PaneState) -> &'static str {
    match state {
        crate::omp::PaneState::Asking => "asking",
        crate::omp::PaneState::Waiting => "waiting",
        crate::omp::PaneState::Working => "working",
        crate::omp::PaneState::Other => "other",
    }
}

async fn broadcast(state: &Arc<AppState>) {
    let version_state = Arc::clone(state);
    if let Ok(Ok(version)) = tokio::task::spawn_blocking(move || version_state.db.version()).await {
        let _ = state.bus.send(version);
    }
}

fn internal_error(error: impl std::fmt::Display) -> axum::response::Response {
    error_response(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error.to_string())
}

fn error_response(status: axum::http::StatusCode, error: &str) -> axum::response::Response {
    (status, axum::Json(serde_json::json!({"error": error}))).into_response()
}

fn string_field(data: &serde_json::Value, key: &str) -> Option<String> {
    data.get(key).and_then(serde_json::Value::as_str).map(str::to_owned)
}

fn source_for_event(ev: &crate::events::CloudEvent) -> crate::events::Source {
    let label = string_field(&ev.data, "label").unwrap_or_else(|| {
        ev.source
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&ev.source)
            .to_owned()
    });
    crate::events::Source {
        uri: ev.source.clone(),
        label,
        cwd: string_field(&ev.data, "cwd").filter(|cwd| !cwd.is_empty()).unwrap_or_else(|| std::env::var("HOME").unwrap_or_default()),
        pane: None,
        target: None,
    }
}

/// Reads a Dagu gate off a record-only finding. Absent is `None`, and any other kind of event
/// ignores the field. A gate that fails its checks rejects the event, the same as a malformed question.
fn parse_gate(data: &serde_json::Value, record_only: bool, finding: bool) -> Option<Option<crate::events::Gate>> {
    let Some(value) = data.get("gate").filter(|_| finding) else {
        return Some(None);
    };
    if !record_only {
        return None;
    }
    let gate: crate::events::Gate = serde_json::from_value(value.clone()).ok()?;
    let safe = |text: &str| {
        let mut chars = text.chars();
        chars.next().is_some_and(|first| first.is_ascii_alphanumeric() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    if !safe(&gate.dag) || !safe(&gate.run) || !safe(&gate.step) || !gate.decisions.iter().all(|decision| safe(decision)) {
        return None;
    }
    let options = data.get("options").and_then(serde_json::Value::as_array).map_or(0, Vec::len);
    if gate.decisions.len() != options {
        return None;
    }
    Some(Some(gate))
}

fn card_from_event(ev: &crate::events::CloudEvent) -> Option<crate::events::Card> {
    use crate::events::{Card, CardOption, Kind, Star};

    let source = source_for_event(ev);
    let data = &ev.data;
    let record_only = if ev.r#type == crate::events::T_FINDING {
        match data.get("record_only") {
            Some(value) => value.as_bool()?,
            None => false,
        }
    } else {
        false
    };
    let gate = parse_gate(data, record_only, ev.r#type == crate::events::T_FINDING)?;
    // Malformed finding questions reject the event. A finding decision takes one option, and a
    // multi-select question is malformed. A record-only finding answers with an option, text or
    // note. Questions on one are malformed too.
    let questions = match data.get("questions") {
        Some(value) if ev.r#type == crate::events::T_FINDING => {
            serde_json::from_value::<Vec<crate::events::CardQuestion>>(value.clone())
                .ok()
                .filter(|questions| {
                    questions.iter().all(|question| {
                        !question.multi && (question.allow_other || !question.options.is_empty())
                    })
                })?
        }
        _ => Vec::new(),
    };
    if record_only && !questions.is_empty() {
        return None;
    }
    let files = crate::files::resolve(
        &data
            .get("files")
            .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
            .unwrap_or_default(),
        &source.cwd,
    );
    let (kind, priority, title, star, options, allow_other, body, refs, level) =
        if ev.r#type == crate::events::T_FINDING {
            let mut options = data
                .get("options")
                .and_then(|value| serde_json::from_value::<Vec<CardOption>>(value.clone()).ok())
                .filter(|options| !options.is_empty())
                .unwrap_or_else(|| {
                    // A record-only finding without options takes text only, so it gets no default option.
                    if record_only {
                        Vec::new()
                    } else {
                        vec![CardOption {
                            label: "Do as recommended".into(),
                            recommended: true,
                            ..CardOption::default()
                        }]
                    }
                });
            if !options.iter().any(|option| option.recommended)
                && let Some(first) = options.first_mut()
            {
                first.recommended = true;
            }
            (
                Kind::Finding,
                ev.priority.unwrap_or(2),
                string_field(data, "title").unwrap_or_else(|| ev.subject.clone().unwrap_or_default()),
                data.get("star")
                    .and_then(|value| serde_json::from_value::<Star>(value.clone()).ok())
                    .unwrap_or_default(),
                options,
                true,
                None,
                data.get("refs")
                    .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
                    .unwrap_or_default(),
                None,
            )
        } else if ev.r#type == crate::events::T_INFO {
            let body = data.get("body").map(|value| {
                value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string())
            });
            let (body, action) = match body {
                Some(body) => match crate::omp::recommended_action(&body) {
                    Some((rest, action)) => (Some(rest), action),
                    None => (Some(body), String::new()),
                },
                None => (None, String::new()),
            };
            (
                Kind::Info,
                ev.priority.unwrap_or(3),
                string_field(data, "title").unwrap_or_else(|| source.label.clone()),
                Star { action, ..Star::default() },
                vec![CardOption { label: "Acknowledge".into(), recommended: true, ..CardOption::default() }],
                false,
                body,
                Vec::new(),
                string_field(data, "level"),
            )
        } else {
            return None;
        };

    Some(Card {
        id: crate::db::cloud_event_key(&ev.source, &ev.id),
        kind,
        priority,
        created_ms: crate::events::now_ms(),
        source,
        title,
        star,
        options,
        allow_other,
        questions,
        body,
        refs,
        level,
        tool_call_id: None,
        record_only,
        gate,
        report_due: false,
        engine: None,
        // A producer sends its own result, which reports no run of its own. A finding card
        // waits on the user's decision.
        status: Some(match kind {
            Kind::Finding => crate::events::CardStatus::Waiting,
            _ => crate::events::CardStatus::Notice,
        }),
        files,
        checks: Vec::new(),
    })
}

/// Bind and serve forever. Also spawns the pane tracker loop.
pub async fn serve(
    state: Arc<AppState>,
    addr: std::net::SocketAddr,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("triage: listening on {}", listener.local_addr()?);
    if let Err(error) = crate::cards::write_report_format(&state.db) {
        eprintln!("triage: {error}");
    }

    if let Err(error) = audit::start(Arc::clone(&state)).await {
        eprintln!("triage: audit endpoint unavailable: {error}");
    }

    std::sync::LazyLock::force(&MODELS_LOAD);
    let poll_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        // A slow machine must coalesce missed polls, not burst catch-up tmux forks once it catches up.
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_poll_ms = crate::events::now_ms();
        // A write on another connection, such as a dsh run's card, reaches the stream here.
        let mut last_version = poll_state.db.version().unwrap_or_default();
        loop {
            interval.tick().await;
            let now_ms = crate::events::now_ms();
            let state = Arc::clone(&poll_state);
            let result = tokio::task::spawn_blocking(move || {
                let before = state.db.queue(last_poll_ms)?;
                let mut tracker = state.tracker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let written = tracker.tick(&state.db).written;
                drop(tracker);
                let after = state.db.queue(now_ms)?;
                let previous: std::collections::HashSet<_> = before.iter().map(|card| card.id.as_str()).collect();
                let added = after.iter().any(|card| !previous.contains(card.id.as_str()));
                Ok::<_, rusqlite::Error>((state.db.version()?, written > 0 || added))
            })
            .await;
            if let Ok(Ok((version, changed))) = result {
                last_poll_ms = now_ms;
                if changed || version != last_version {
                    let _ = poll_state.bus.send(version);
                }
                last_version = version;
            }
        }
    });
    let ompsdk_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let state = Arc::clone(&ompsdk_state);
            let result = tokio::task::spawn_blocking(move || {
                let mut memo = state.ompsdk.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let written = memo.tick(&state.db, &state.launch).written;
                drop(memo);
                if written > 0 { state.db.version().map(Some) } else { Ok(None) }
            })
            .await;
            if let Ok(Ok(Some(version))) = result {
                let _ = ompsdk_state.bus.send(version);
            }
        }
    });
    let port = listener.local_addr()?.port();
    axum::serve(listener, router(state, Some(port))).await
}

#[cfg(test)]
mod tests;
