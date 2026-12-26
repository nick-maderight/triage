//! Usage metrics. The instruments are OpenTelemetry's, and `GET /metrics` serves them in the
//! Prometheus text format. Labels hold kinds and names, never the text of a card.

use crate::cards::{Launch, Start, Task};
use crate::events::{Card, Kind, Swipe};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Gauge, Histogram, MeterProvider as _};
use std::sync::LazyLock;

struct Metrics {
    registry: prometheus::Registry,
    /// Held because dropping the provider shuts its instruments down.
    _provider: opentelemetry_sdk::metrics::SdkMeterProvider,
    cards_created: Counter<u64>,
    cards_resolved: Counter<u64>,
    card_wait: Histogram<f64>,
    queue_cards: Gauge<u64>,
    queue_deferred: Gauge<u64>,
    queue_oldest_age: Gauge<f64>,
    http: Histogram<f64>,
    launches: Counter<u64>,
    ui_events: Counter<u64>,
}

static M: LazyLock<Metrics> = LazyLock::new(|| {
    let registry = prometheus::Registry::new();
    let exporter = opentelemetry_prometheus::exporter()
        .with_registry(registry.clone())
        .without_target_info()
        .scope_info_enabled(false)
        .build()
        .expect("a new registry takes the exporter");
    let provider = opentelemetry_sdk::metrics::SdkMeterProvider::builder().with_reader(exporter).build();
    let meter = provider.meter("triage");
    // Counters restart from zero with the daemon. The start time tells one run from the next.
    meter
        .f64_gauge("process.start.time")
        .with_description("When the daemon started, in seconds since 1970")
        .with_unit("s")
        .build()
        .record(crate::events::now_ms() as f64 / 1000.0, &[]);
    Metrics {
        cards_created: meter.u64_counter("triage.cards.created").with_description("Cards put in the inbox").build(),
        cards_resolved: meter.u64_counter("triage.cards.resolved").with_description("Swipes recorded on cards").build(),
        card_wait: meter
            .f64_histogram("triage.card.wait")
            .with_description("Time from a card's creation to a swipe on it")
            .with_unit("s")
            .with_boundaries(vec![5.0, 15.0, 60.0, 300.0, 900.0, 3600.0, 14400.0, 43200.0, 86400.0, 259200.0, 604800.0])
            .build(),
        queue_cards: meter.u64_gauge("triage.queue.cards").with_description("Cards waiting in the queue").build(),
        queue_deferred: meter.u64_gauge("triage.queue.deferred").with_description("Cards snoozed until later").build(),
        queue_oldest_age: meter
            .f64_gauge("triage.queue.oldest.age")
            .with_description("Age of the oldest card in the queue")
            .with_unit("s")
            .build(),
        http: meter
            .f64_histogram("http.server.request.duration")
            .with_description("Duration of HTTP server requests")
            .with_unit("s")
            .with_boundaries(vec![0.01, 0.05, 0.25, 1.0, 5.0])
            .build(),
        launches: meter.u64_counter("triage.launches").with_description("Sessions triage launched").build(),
        ui_events: meter.u64_counter("triage.ui.events").with_description("Controls used in the clients").build(),
        registry,
        _provider: provider,
    }
});

/// A value's serde name, such as `info` for a kind or `step-open` for a status, and `none`
/// for a missing one.
fn name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "none".to_owned())
}

/// The producer or harness behind a source URI. The pane or session it names does not appear.
/// `tmux://pane/%4` reads `tmux://pane`, and `dagu://rule` stays whole.
fn origin(uri: &str) -> &str {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri;
    };
    match rest.find('/') {
        Some(slash) => &uri[..scheme.len() + 3 + slash],
        None => uri,
    }
}

/// Count a card that entered the inbox.
pub fn card_created(card: &Card) {
    M.cards_created.add(
        1,
        &[
            KeyValue::new("kind", name(&card.kind)),
            KeyValue::new("priority", i64::from(card.priority)),
            KeyValue::new("source", origin(&card.source.uri).to_owned()),
            KeyValue::new("status", name(&card.status)),
            KeyValue::new("level", card.level.clone().unwrap_or_else(|| "none".to_owned())),
        ],
    );
}

/// Count a swipe and time how long its card waited for it. `kind`, `priority`, `created_ms`,
/// `source` and `status` come from the card's stored row.
pub fn card_resolved(swipe: &Swipe, kind: &str, priority: i64, created_ms: i64, source: &str, status: Option<String>) {
    // The first word of a reason says what happened. The rest names a pane or another card.
    let reason = swipe
        .reason
        .as_deref()
        .and_then(|reason| reason.split_whitespace().next())
        .unwrap_or("none")
        .to_owned();
    M.cards_resolved.add(
        1,
        &[
            KeyValue::new("kind", kind.to_owned()),
            KeyValue::new("priority", priority),
            KeyValue::new("source", origin(source).to_owned()),
            KeyValue::new("status", status.unwrap_or_else(|| "none".to_owned())),
            KeyValue::new("action", swipe.action.clone()),
            KeyValue::new("reason", reason.clone()),
        ],
    );
    M.card_wait.record(
        (swipe.at_ms - created_ms).max(0) as f64 / 1000.0,
        &[
            KeyValue::new("kind", kind.to_owned()),
            KeyValue::new("action", swipe.action.clone()),
            KeyValue::new("reason", reason),
        ],
    );
}

/// Set the queue gauges from the queue as it stands. Every kind and priority gets a value,
/// so a count that falls to zero reads zero.
pub fn queue(cards: &[Card], deferred: usize, now_ms: i64) {
    for kind in [Kind::Ask, Kind::Finding, Kind::Info, Kind::Plan] {
        for priority in 1..=5u8 {
            let count = cards.iter().filter(|card| card.kind == kind && card.priority == priority).count();
            M.queue_cards.record(
                count as u64,
                &[KeyValue::new("kind", name(&kind)), KeyValue::new("priority", i64::from(priority))],
            );
        }
    }
    M.queue_deferred.record(deferred as u64, &[]);
    let oldest = cards.iter().map(|card| card.created_ms).min().map_or(0, |created| (now_ms - created).max(0));
    M.queue_oldest_age.record(oldest as f64 / 1000.0, &[]);
}

/// The client behind a request. The Emacs client names itself, and a browser is the web inbox.
fn client(headers: &axum::http::HeaderMap) -> &'static str {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
    if header("x-triage-client") == "emacs" {
        "emacs"
    } else if header("user-agent").starts_with("Mozilla/") {
        "web"
    } else {
        "other"
    }
}

/// Time every request by route, method, status and client.
pub async fn http(request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let started = std::time::Instant::now();
    let method = request.method().as_str().to_owned();
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or("unmatched", |path| path.as_str())
        .to_owned();
    let client = client(request.headers());
    let response = next.run(request).await;
    M.http.record(
        started.elapsed().as_secs_f64(),
        &[
            KeyValue::new("http.request.method", method),
            KeyValue::new("http.route", route),
            KeyValue::new("http.response.status_code", i64::from(response.status().as_u16())),
            KeyValue::new("client", client),
        ],
    );
    response
}

/// Count a launch by engine, mode, task and model, then hand its result back.
pub fn launched<T>(launch: &Launch, start: Start, task: Task, result: Result<T, String>) -> Result<T, String> {
    let mode = match start {
        Start::Goal => "goal",
        Start::Plan => "plan",
        Start::PlanInto(..) => "plan-into",
    };
    M.launches.add(
        1,
        &[
            KeyValue::new("engine", launch.engine.name()),
            KeyValue::new("mode", mode),
            KeyValue::new("task", task.label()),
            KeyValue::new("model", launch.model.clone().unwrap_or_else(|| "default".to_owned())),
            KeyValue::new("result", if result.is_ok() { "ok" } else { "error" }),
        ],
    );
    result
}

/// Count one use of a client control. False when a field is not one the clients send, which
/// keeps free text out of the labels.
pub fn ui_event(client: &str, device: &str, input: &str, name: &str) -> bool {
    let valid = ["web", "emacs"].contains(&client)
        && ["phone", "tablet", "desktop"].contains(&device)
        && ["key", "pointer"].contains(&input)
        && (1..=40).contains(&name.len())
        && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        M.ui_events.add(
            1,
            &[
                KeyValue::new("client", client.to_owned()),
                KeyValue::new("device", device.to_owned()),
                KeyValue::new("input", input.to_owned()),
                KeyValue::new("name", name.to_owned()),
            ],
        );
    }
    valid
}

/// Every metric in the Prometheus text format.
pub fn render() -> String {
    prometheus::TextEncoder::new().encode_to_string(&M.registry.gather()).unwrap_or_default()
}
