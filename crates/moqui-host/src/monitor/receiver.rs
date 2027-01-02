//! The OTLP/HTTP receiver (plans/archive/Monitoring.md, Ingest), and the steps it shares with the gRPC receiver
//! (`grpc.rs`): the concurrency budget, ingest-key authentication with its rate limit, targeted per-key load shedding
//! (plans/proposals/Load-Shedding.md), and the decode and enqueue as the key's owner. A refusal carries an HTTP status,
//! a message, and optional retry hints; gRPC maps it to a `tonic::Status`.
// hemp: framework:interface/TelemetryIngest
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::telemetry::ingest::{Decoded, Decoder, Signal};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use sha2::{Digest as _, Sha256};

use crate::shed::{Decision, LoadShedder, ShedConfig, ShedMode, OVERLOAD_HEADER, OVERLOAD_VALUE};

/// A refused request: the HTTP status, the message the sender sees, an optional `Retry-After` seconds hint, and whether
/// targeted load shedding caused the refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) status: u16,
    pub(crate) message: String,
    pub(crate) retry_after: Option<u64>,
    pub(crate) load_shed: bool,
}

impl Refusal {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: None,
            load_shed: false,
        }
    }

    pub(crate) fn retryable(status: u16, message: impl Into<String>, retry_after: u64) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: Some(retry_after.max(1)),
            load_shed: false,
        }
    }

    pub(crate) fn shed(retry_after: u64) -> Self {
        Self {
            status: 503,
            message: "telemetry receiver is overloaded; try again".into(),
            retry_after: Some(retry_after.max(1)),
            load_shed: true,
        }
    }
}

/// Refusal counts of the OTLP receiver, for `/metrics` and OTel gauges.
#[derive(Default)]
struct ReceiverCounts {
    refused_busy: AtomicU64,
    refused_rate: AtomicU64,
    refused_queue_full: AtomicU64,
}

/// How long a `sha256(token) -> keyId` hint stays valid for pre-auth/pre-permit fast shedding. Hints are only ever
/// used to reject an already-shed key without spending a permit or DB connection; admission always authenticates.
const HINT_TTL: Duration = Duration::from_secs(30);
const MAX_HINTS: usize = 4_096;

struct ReceiverShed {
    shedder: LoadShedder<String>,
    hints: Mutex<HashMap<[u8; 32], (String, Instant)>>,
}

impl ReceiverShed {
    fn new(config: ShedConfig) -> Self {
        Self {
            shedder: LoadShedder::new("receiver", config),
            hints: Mutex::new(HashMap::new()),
        }
    }

    fn remember_hint(&self, token_hash: [u8; 32], key_id: &str) {
        let now = Instant::now();
        let mut hints = moqui_lib::sync::lock(&self.hints);
        if hints.len() >= MAX_HINTS && !hints.contains_key(&token_hash) {
            hints.retain(|_, (_, expires)| *expires > now);
            if hints.len() >= MAX_HINTS {
                return;
            }
        }
        hints.insert(token_hash, (key_id.to_string(), now + HINT_TTL));
    }

    fn lookup_hint(&self, token_hash: &[u8; 32]) -> Option<String> {
        let now = Instant::now();
        let hints = moqui_lib::sync::lock(&self.hints);
        hints
            .get(token_hash)
            .filter(|(_, expires)| *expires > now)
            .map(|(key_id, _)| key_id.clone())
    }
}

fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn shed_config(factory: &ExecutionContextFactory) -> ShedConfig {
    let mut cfg = ShedConfig::receiver_default();
    let setting = |name: &str| factory.conf_setting("telemetry/receiver", name);
    let mode_text = setting("shed-mode");
    match ShedMode::parse(&mode_text) {
        Some(mode) => cfg.mode = mode,
        None => tracing::error!("telemetry/receiver shed-mode '{mode_text}' is not off, shadow or enforce; using off"),
    }
    let float = |name: &str, default: f64| {
        let text = setting(name);
        if text.is_empty() {
            return default;
        }
        text.parse::<f64>().unwrap_or_else(|_| {
            tracing::error!("telemetry/receiver {name} '{text}' is not a number; using {default}");
            default
        })
    };
    cfg.cpu_trip = float("shed-cpu-trip", cfg.cpu_trip);
    cfg.cpu_release = float("shed-cpu-release", cfg.cpu_release);
    cfg.secondary_trip = float("shed-queue-trip", cfg.secondary_trip);
    cfg.secondary_release = float("shed-queue-release", cfg.secondary_release);
    cfg.step_seconds = factory.conf_number("telemetry/receiver", "shed-step-seconds", cfg.step_seconds);
    cfg.retry_after = factory.conf_number("telemetry/receiver", "shed-retry-after", cfg.retry_after);
    cfg.normalized()
}

fn receiver_shed(factory: &ExecutionContextFactory) -> Arc<ReceiverShed> {
    factory.extension(|factory| ReceiverShed::new(shed_config(factory)))
}

fn receiver_counts(factory: &ExecutionContextFactory) -> Arc<ReceiverCounts> {
    factory.extension(|_| ReceiverCounts::default())
}

fn receiver_retry_after(factory: &ExecutionContextFactory) -> u64 {
    factory
        .conf_number::<u64>("telemetry/receiver", "shed-retry-after", 5)
        .max(1)
}

/// Advance the receiver's load shedder with the latest CPU reading and the larger of telemetry queue fill and
/// `concurrent-requests` permit saturation.
/// Whether the receiver's shedder needs its tick: `shed-mode` is on, or it was on and is not yet turned off.
pub(crate) fn shedding_on(factory: &ExecutionContextFactory) -> bool {
    ShedMode::parse(&factory.conf_setting("telemetry/receiver", "shed-mode")).is_some_and(|mode| mode != ShedMode::Off)
        || factory
            .extension_if_present::<ReceiverShed>()
            .is_some_and(|shed| shed.shedder.mode() != ShedMode::Off)
}

pub(crate) fn tick(factory: &ExecutionContextFactory, now: Instant, cpu_sample: Option<f64>) {
    let shed = receiver_shed(factory);
    let config = shed_config(factory);
    shed.shedder.replace_config(config);
    let queue_load = moqui_core::telemetry::for_factory(factory).queue_load();
    let max_permits = factory
        .conf_number::<usize>("telemetry/receiver", "concurrent-requests", 8)
        .clamp(1, 4096);
    let permit_load = factory
        .extension_if_present::<tokio::sync::Semaphore>()
        .map_or(0.0, |sem| {
            let used = max_permits.saturating_sub(sem.available_permits());
            (used as f64 / max_permits as f64).clamp(0.0, 1.0)
        });
    shed.shedder.tick(now, cpu_sample, Some(queue_load.max(permit_load)));
}

/// Record additional payload bytes (e.g., after gzip decompression) for an authorized key.
pub(crate) fn record_bytes(factory: &ExecutionContextFactory, key: &str, bytes: u64) {
    if let Some(shed) = factory.extension_if_present::<ReceiverShed>() {
        shed.shedder.record_bytes(&key.to_string(), bytes);
    }
}

/// `/metrics` names and values for the OTLP receiver's refusals and load shedding.
pub(crate) fn metrics_values(factory: &ExecutionContextFactory) -> [(&'static str, u64); 7] {
    let counts = factory.extension_if_present::<ReceiverCounts>();
    let snap = factory
        .extension_if_present::<ReceiverShed>()
        .map_or_else(Default::default, |shed| shed.shedder.snapshot());
    let get = |picker: fn(&ReceiverCounts) -> &AtomicU64| {
        counts
            .as_ref()
            .map_or(0, |counts| picker(counts).load(Ordering::Relaxed))
    };
    [
        ("receiver_shed", snap.shed_requests),
        ("receiver_shed_shadow", snap.shadow_shed_requests),
        ("receiver_shed_bytes", snap.shed_bytes),
        ("receiver_shed_active_actors", snap.active_actors),
        ("receiver_refused_busy", get(|c| &c.refused_busy)),
        ("receiver_refused_rate", get(|c| &c.refused_rate)),
        ("receiver_refused_queue_full", get(|c| &c.refused_queue_full)),
    ]
}

/// The refusal while no exporter is installed.
const NO_STORE: &str = "telemetry has no store on this server (search is not installed), so records are not taken";

pub(crate) fn routes(app: axum::Router<Arc<crate::http::HttpState>>) -> axum::Router<Arc<crate::http::HttpState>> {
    app.route("/v1/traces", axum::routing::post(ingest))
        .route("/v1/logs", axum::routing::post(ingest))
        .route("/v1/metrics", axum::routing::post(ingest))
        .route("/v1/annotations", axum::routing::post(ingest))
        .route("/v1/recovery", axum::routing::post(ingest))
}

/// An authenticated ingest request: it holds one of the receiver's concurrent-request permits until it is done.
pub(crate) struct Authorized {
    _permit: tokio::sync::OwnedSemaphorePermit,
    pub(crate) key: String,
    pub(crate) source: String,
    pub(crate) username: String,
    /// The key sends client events and attempts, and nothing else.
    pub(crate) client_only: bool,
    /// The size the request named, already counted for the key's share of the load ([`record_bytes`] adds the rest).
    pub(crate) declared_bytes: u64,
}

pub(crate) fn receiver_enabled(factory: &ExecutionContextFactory) -> bool {
    factory.conf_setting("telemetry/receiver", "enabled") != "false"
}

pub(crate) fn body_limit(factory: &ExecutionContextFactory) -> usize {
    factory.conf_number("telemetry/receiver", "body-limit", 4 * 1024 * 1024_usize)
}

/// One of the `concurrent-requests` permits, shared by both transports. A refused request is the sender's to retry,
/// so it is not counted as dropped records: the decoded records that are rejected or do not fit the queue are, one
/// by one.
pub(crate) fn admit(factory: &ExecutionContextFactory) -> Result<tokio::sync::OwnedSemaphorePermit, Refusal> {
    let maximum = factory
        .conf_number::<usize>("telemetry/receiver", "concurrent-requests", 8)
        .clamp(1, 4096);
    let budget = factory.extension(|_| tokio::sync::Semaphore::new(maximum));
    budget.try_acquire_owned().map_err(|_| {
        receiver_counts(factory).refused_busy.fetch_add(1, Ordering::Relaxed);
        Refusal::retryable(503, "telemetry receiver is busy", receiver_retry_after(factory))
    })
}

/// Fast-shed an already-shed key before taking a concurrency permit or reading the body, then admit, authenticate
/// `token`, check load shedding and per-key rate limits. A request with no key, or one not known to be good yet, first
/// counts against its client, `from`, in the web's load shedding, and is shed with it: the web leaves these paths to
/// the receiver, which knows no actor for it.
pub(crate) async fn authorize(
    factory: &Arc<ExecutionContextFactory>,
    token: String,
    declared_bytes: u64,
    from: Option<(&crate::guard::Guard, std::net::IpAddr)>,
) -> Result<Authorized, Refusal> {
    let hash = token_hash(&token);
    let shed = receiver_shed(factory);
    let hint = shed.lookup_hint(&hash);
    if let (None, Some((guard, client))) = (&hint, from) {
        if let Decision::Shed { retry_after, .. } = guard.client_load(client, declared_bytes) {
            return Err(Refusal::shed(retry_after));
        }
    }
    if token.is_empty() {
        return Err(Refusal::new(401, "an ingest key is required"));
    }
    if let Some(hint_key) = hint {
        if let Some(Decision::Shed { retry_after, .. }) = shed.shedder.pre_check_shed(&hint_key, declared_bytes) {
            tracing::debug!(key = %hint_key, "telemetry receiver shed an ingest request before authentication");
            return Err(Refusal::shed(retry_after));
        }
    }
    let permit = admit(factory)?;
    let factory = Arc::clone(factory);
    tokio::task::spawn_blocking(move || {
        let _suppressed = moqui_core::telemetry::suppress();
        let ec = factory.new_context();
        let _entered = ec.enter();
        let moqui_report::monitor::IngestKey {
            id: key,
            source,
            client_only,
        } = moqui_report::monitor::authenticate(&ec, &token).map_err(authentication_error)?;
        shed.remember_hint(hash, &key);
        match shed.shedder.check(&key, declared_bytes) {
            Decision::Allow => {}
            Decision::ShadowShed { cpu_ewma, secondary } => {
                tracing::debug!(
                    key = %key,
                    cpu_ewma = format_args!("{cpu_ewma:.2}"),
                    queue_load = format_args!("{secondary:.2}"),
                    "telemetry receiver shadow load shed"
                );
            }
            Decision::Shed { retry_after, .. } => {
                tracing::debug!(key = %key, "telemetry receiver shed an ingest request");
                return Err(Refusal::shed(retry_after));
            }
        }
        let max = factory.conf_number("telemetry/receiver", "requests-per-minute", 600_usize);
        if !factory.extension(|_| RateLimit::default()).allow(&key, max) {
            receiver_counts(&factory).refused_rate.fetch_add(1, Ordering::Relaxed);
            return Err(Refusal::retryable(
                429,
                "ingest key rate limit exceeded",
                receiver_retry_after(&factory),
            ));
        }
        let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
        Ok(Authorized {
            _permit: permit,
            key,
            source,
            username,
            client_only,
            declared_bytes,
        })
    })
    .await
    .unwrap_or_else(|_| Err(Refusal::retryable(503, "ingest authentication worker stopped", 5)))
}

/// Tell web protection of a refused ingest key as a failed sign-in of `client`, so a flood of made-up keys, each a
/// permit and a database read, bans its client as wrong passwords do (SEC-TLS-17). A request with no key, a busy
/// receiver, load shedding and a rate limit are not failed sign-ins.
pub(crate) fn note_refusal(
    guard: &crate::guard::Guard,
    client: std::net::IpAddr,
    token_given: bool,
    refusal: &Refusal,
) {
    if token_given && refusal.status == 401 {
        guard.record(client, crate::guard::Event::AuthFailure);
    }
}

/// Run `work` on a blocking thread in a context logged in as `username`, with telemetry of its own suppressed.
pub(crate) async fn run_as<T: Send + 'static>(
    factory: &Arc<ExecutionContextFactory>,
    username: String,
    work: impl FnOnce(&Arc<ExecutionContextFactory>, &ExecutionContext) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    let factory = Arc::clone(factory);
    tokio::task::spawn_blocking(move || {
        let _suppressed = moqui_core::telemetry::suppress();
        let ec = factory.new_context();
        let _entered = ec.enter();
        // The owner, whom authentication logged in and checked, writes what the request carries.
        moqui_core::user::internal_login_user(&username).map_err(|error| {
            tracing::warn!(%error, "ingest owner could not be logged in");
            Refusal::retryable(503, "ingest authorization is unavailable", 5)
        })?;
        work(&factory, &ec)
    })
    .await
    .unwrap_or_else(|_| Err(Refusal::new(500, "ingest worker stopped")))
}

/// The longest a request's body takes to arrive, over HTTP and gRPC: its request holds one of the receiver's permits.
pub(crate) const BODY_WAIT: Duration = Duration::from_secs(30);

/// The ingest source of a managed instance's key, `instance:<AppInstance id>` (moqui-instance `monitor::ingest_source`).
const INSTANCE_SOURCE: &str = "instance:";
/// The metrics a manager records of its managed instances itself, which the shipped instance alert rules read: never
/// taken from a sender (plans/archive/Vault-Instances.md §4.8).
const INSTANCE_METRICS: &str = "moqui.instance.";
/// How long the managed instances' ids are kept before they are read again.
const MANAGED_TTL: Duration = Duration::from_secs(30);

/// The ids of the instances this server manages (`AppInstance`), read at most every [`MANAGED_TTL`]; empty when they
/// cannot be read, which is logged.
fn managed_instances(factory: &ExecutionContextFactory) -> Arc<std::collections::HashSet<String>> {
    type Cached = std::sync::Mutex<Option<(std::time::Instant, Arc<std::collections::HashSet<String>>)>>;
    let cache = factory.extension(|_| Cached::default());
    let mut cached = moqui_lib::sync::lock(&cache);
    if let Some((at, ids)) = cached.as_ref() {
        if at.elapsed() < MANAGED_TTL {
            return Arc::clone(ids);
        }
    }
    let ids: std::collections::HashSet<String> = factory
        .entity()
        .and_then(|facade| {
            facade
                .find("moqui.server.instance.AppInstance")
                .and_then(|find| find.disable_authz().list())
                .map_err(|error| tracing::error!(%error, "the managed instances were not read for the receiver"))
                .ok()
        })
        .map(|rows| {
            rows.values()
                .iter()
                .filter_map(|row| row.get("appInstanceId").map(moqui_lib::object::to_plain_string))
                .collect()
        })
        .unwrap_or_default();
    let ids = Arc::new(ids);
    *cached = Some((std::time::Instant::now(), Arc::clone(&ids)));
    ids
}

/// Takes out of `documents` what a sender may not claim, and answers how many: a record naming a managed instance's
/// `service.instance.id` (on the record or its resource) that did not come under that instance's own key (source
/// `instance:<id>`), since Monitor's incidents and its `instance` recovery adapter act on that id; and a metric named
/// like the manager's own instance metrics (`moqui.instance.*`), which its alert rules read.
pub(crate) fn refuse_claims(
    index: &str,
    documents: &mut Vec<moqui_core::entity::document::Document>,
    managed: &std::collections::HashSet<String>,
    source: &str,
) -> u64 {
    let own = source.strip_prefix(INSTANCE_SOURCE);
    let before = documents.len();
    documents.retain(|document| {
        let text = |value: Option<&Value>| value.map(moqui_lib::object::to_plain_string).unwrap_or_default();
        let resource = match document.get("resource") {
            Some(Value::Map(resource)) => text(resource.get("service.instance.id")),
            _ => String::new(),
        };
        let claimed = [text(document.get("service.instance.id")), resource]
            .into_iter()
            .filter(|id| !id.is_empty())
            .any(|id| managed.contains(&id) && own != Some(id.as_str()));
        let manager_metric = index == "otel_metrics" && text(document.get("name")).starts_with(INSTANCE_METRICS);
        !claimed && !manager_metric
    });
    (before - documents.len()) as u64
}

/// Decode with `decode` and hand the documents to the telemetry queue. Answers the rejected count and its message
/// for the partial-success response. What the key's `source` may not claim is rejected ([`refuse_claims`]), and so is what
/// is no client event when the key is for these only (`client_only`).
pub(crate) fn enqueue(
    factory: &ExecutionContextFactory,
    source: &str,
    client_only: bool,
    decode: impl FnOnce(&Decoder) -> Result<Decoded, Error>,
) -> Result<(u64, String), Refusal> {
    let telemetry = moqui_core::telemetry::for_factory(factory);
    if !telemetry.accepting() {
        return Err(Refusal::new(503, "telemetry is disabled"));
    }
    // With no exporter (search is not installed) records would wait in the queue and never be stored: refused, so the
    // sender keeps them and says why, rather than a 200 for data that is lost.
    if !telemetry.has_exporter() {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::warn!(
                "the telemetry receiver refuses records: search is not installed, so nothing would store them"
            );
        }
        return Err(Refusal::new(503, NO_STORE));
    }
    let mut decoded =
        decode(&factory.extension(|factory| {
            Decoder::receiving(moqui_core::telemetry::for_factory(factory).resource().service_name)
        }))
        .map_err(|e| Refusal::new(400, e.to_string()))?;
    let refused = refuse_claims(
        decoded.index,
        &mut decoded.documents,
        &managed_instances(factory),
        source,
    );
    if refused > 0 {
        decoded.rejected += refused;
        let note = format!(
            "{refused} records refused: they name a managed instance this key is not, or a manager's instance metric"
        );
        decoded.message = if decoded.message.is_empty() {
            note
        } else {
            format!("{}; {note}", decoded.message)
        };
    }
    // client events and attempts are held to the registry and the instance's ceiling (telemetry/client.rs)
    let client_refused = moqui_core::telemetry::client::admit(
        factory,
        decoded.index,
        &mut decoded.documents,
        &moqui_core::telemetry::client::Sender {
            level: moqui_core::telemetry::client::ceiling(factory),
            origin: if client_only {
                moqui_core::telemetry::client::Origin::ClientKey
            } else {
                moqui_core::telemetry::client::Origin::Key
            },
            key: source,
        },
    );
    if client_refused > 0 {
        decoded.rejected += client_refused;
        let note = format!(
            "{client_refused} client records refused: not declared, above the client level, over their rate, deleted or of a private path"
        );
        decoded.message = if decoded.message.is_empty() {
            note
        } else {
            format!("{}; {note}", decoded.message)
        };
    }
    telemetry.note_dropped(decoded.rejected);
    // The queue counts each record it cannot take.
    telemetry.try_ingest(decoded.index, decoded.documents).map_err(|_| {
        receiver_counts(factory)
            .refused_queue_full
            .fetch_add(1, Ordering::Relaxed);
        Refusal::retryable(503, "telemetry queue is full", receiver_retry_after(factory))
    })?;
    Ok((decoded.rejected, decoded.message))
}

/// Record that the key sent something, for the Sources screen. A failure is only logged.
pub(crate) fn touch_key(factory: &ExecutionContextFactory, ec: &ExecutionContext, key: &str) {
    if let Some(entity) = factory.entity() {
        let _authz = ec.disable_authz();
        if let Err(error) = entity.find("moqui.monitor.IngestKey").and_then(|find| {
            find.eq("ingestKeyId", Value::string(key))
                .update_all([("lastSeen".into(), Value::I64(crate::logging::now_millis()))])
        }) {
            tracing::warn!(%error, "could not update ingest source last-seen time");
        }
    }
}

/// Undo `gzip`, holding the result to `limit`.
pub(crate) fn gunzip(body: &[u8], limit: usize) -> Result<Vec<u8>, Refusal> {
    use std::io::Read;
    let mut bytes = Vec::new();
    flate2::read::MultiGzDecoder::new(body)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| Refusal::new(400, "invalid gzip OTLP body"))?;
    if bytes.len() > limit {
        return Err(Refusal::new(
            413,
            "decompressed ingest body exceeds the configured limit",
        ));
    }
    Ok(bytes)
}

fn refused(refusal: Refusal) -> axum::response::Response {
    use axum::response::IntoResponse;
    let mut response = (
        axum::http::StatusCode::from_u16(refusal.status).unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR),
        refusal.message,
    )
        .into_response();
    if let Some(seconds) = refusal.retry_after {
        response
            .headers_mut()
            .insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from(seconds));
    }
    if refusal.load_shed {
        response.headers_mut().insert(
            axum::http::header::HeaderName::from_static(OVERLOAD_HEADER),
            axum::http::HeaderValue::from_static(OVERLOAD_VALUE),
        );
    }
    response
}

async fn ingest(
    axum::extract::State(state): axum::extract::State<Arc<crate::http::HttpState>>,
    request: axum::extract::Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !receiver_enabled(&state.factory) {
        return refused(Refusal::new(404, "not found"));
    }
    // An owned copy: a borrow of the request (whose body is not Sync) must not live across an await.
    let headers = request.headers().clone();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let encoding = header("content-encoding").unwrap_or_else(|| "identity".into());
    if !matches!(encoding.as_str(), "identity" | "gzip") {
        return refused(Refusal::new(415, "unsupported OTLP content encoding"));
    }
    let is_annotation = request.uri().path() == "/v1/annotations";
    // A deployment controller's report on a recovery action (plans/archive/Monitoring.md, Later: Recovery): the ingest
    // key and the action's callback token both have to match.
    let is_recovery = request.uri().path() == "/v1/recovery";
    let signal = match request.uri().path() {
        "/v1/traces" => Signal::Traces,
        "/v1/logs" => Signal::Logs,
        _ => Signal::Metrics,
    };
    let content_type = header("content-type").unwrap_or_default();
    if !matches!(
        content_type.split(';').next().unwrap_or("").trim(),
        "application/json" | "application/x-protobuf"
    ) {
        return refused(Refusal::new(
            415,
            "OTLP requires application/json or application/x-protobuf",
        ));
    }
    let declared_bytes = header("content-length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let token = header("api_key")
        .or_else(|| header("authorization").and_then(|v| v.strip_prefix("Bearer ").map(str::to_owned)))
        .unwrap_or_default();
    let client = request
        .extensions()
        .get::<crate::http::ClientAddr>()
        .map(|client| client.0)
        .or_else(|| {
            request
                .extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|peer| peer.0.ip())
        });
    let token_given = !token.is_empty();
    let from = client.map(|client| (&*state.guard, client));
    let authorized = match authorize(&state.factory, token, declared_bytes, from).await {
        Ok(authorized) => authorized,
        Err(refusal) => {
            if let Some(client) = client {
                note_refusal(&state.guard, client, token_given, &refusal);
            }
            return refused(refusal);
        }
    };
    let limit = body_limit(&state.factory);
    let body = match tokio::time::timeout(BODY_WAIT, axum::body::to_bytes(request.into_body(), limit)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return refused(Refusal::new(413, "ingest body exceeds the configured limit")),
        Err(_) => return refused(Refusal::new(408, "ingest body timed out")),
    };
    let protobuf = content_type.starts_with("application/x-protobuf");
    let username = authorized.username.clone();
    let result = run_as(&state.factory, username, move |factory, ec| {
        let authorized = authorized;
        let body = if encoding == "gzip" {
            gunzip(&body, limit)?
        } else {
            body.to_vec()
        };
        let extra_bytes = (body.len() as u64).saturating_sub(declared_bytes);
        if extra_bytes > 0 {
            record_bytes(factory, &authorized.key, extra_bytes);
        }
        if authorized.client_only && (is_recovery || is_annotation) {
            moqui_core::telemetry::client::note_undeclared(factory);
            return Err(Refusal::new(403, "this ingest key is for client events only"));
        }
        if is_recovery {
            if !content_type.starts_with("application/json") {
                return Err(Refusal::new(415, "recovery reports require JSON"));
            }
            let json: serde_json::Value =
                serde_json::from_slice(&body).map_err(|_| Refusal::new(400, "invalid recovery report JSON"))?;
            moqui_report::recovery::callback(ec, &json).map_err(|error| Refusal::new(400, error.to_string()))?;
            return Ok((0, String::new()));
        }
        if is_annotation {
            if !content_type.starts_with("application/json") {
                return Err(Refusal::new(415, "annotations require JSON"));
            }
            let json: serde_json::Value =
                serde_json::from_slice(&body).map_err(|_| Refusal::new(400, "invalid annotation JSON"))?;
            let Value::Map(parameters) = moqui_lib::json::parameters_from_json(&json) else {
                return Err(Refusal::new(400, "annotation requires an object"));
            };
            ec.shared_map()
                .insert("monitor.ingest.source".into(), Value::string(&authorized.source));
            let service = moqui_core::native::ServiceInfo {
                name: "org.moqui.report.ReportServices.create#Annotation",
                service_type: "rust",
                location: "moqui_core::report::create_annotation",
                method: "",
            };
            moqui_report::create_annotation(ec, &service, &parameters.into_iter().collect())
                .map_err(|error| Refusal::new(400, error.to_string()))?;
            return Ok((0, String::new()));
        }
        let answer = enqueue(factory, &authorized.source, authorized.client_only, |decoder| {
            decoder.decode_scoped(signal, &content_type, &body, &authorized.key, &authorized.source)
        })?;
        touch_key(factory, ec, &authorized.key);
        Ok(answer)
    })
    .await;
    match result {
        Ok((rejected, message)) => {
            if protobuf {
                (
                    [(axum::http::header::CONTENT_TYPE, "application/x-protobuf")],
                    partial_response(rejected, &message),
                )
                    .into_response()
            } else {
                axum::Json(partial_json(signal, rejected, &message)).into_response()
            }
        }
        Err(refusal) => refused(refusal),
    }
}

/// The OTLP/JSON partial-success body; empty when nothing was rejected.
pub(crate) fn partial_json(signal: Signal, rejected: u64, message: &str) -> serde_json::Value {
    let field = match signal {
        Signal::Traces => "rejectedSpans",
        Signal::Logs => "rejectedLogRecords",
        Signal::Metrics => "rejectedDataPoints",
    };
    if rejected == 0 {
        serde_json::json!({})
    } else {
        serde_json::json!({"partialSuccess":{field:rejected.to_string(),"errorMessage":message}})
    }
}

fn authentication_error(error: Error) -> Refusal {
    if moqui_core::context::ErrorKind::of(&error) == moqui_core::context::ErrorKind::Unavailable {
        tracing::warn!(%error, "ingest authorization is unavailable");
        Refusal::retryable(503, "ingest authorization is unavailable", 5)
    } else {
        Refusal::new(401, "ingest key is invalid, expired, revoked or unauthorized")
    }
}

/// Requests per minute per key (or per session, for RUM), for at most 4096 keys a minute.
#[derive(Default)]
pub(crate) struct RateLimit(std::sync::Mutex<std::collections::HashMap<String, (i64, usize)>>);

impl RateLimit {
    pub(crate) fn allow(&self, key: &str, max: usize) -> bool {
        let minute = crate::logging::now_millis() / 60000;
        let mut entries = moqui_lib::sync::lock(&self.0);
        entries.retain(|_, (at, _)| *at == minute);
        if entries.len() >= 4096 && !entries.contains_key(key) {
            return false;
        }
        let entry = entries.entry(key.into()).or_insert((minute, 0));
        entry.1 = entry.1.saturating_add(1);
        entry.1 <= max
    }
}

/// OTLP Export*ServiceResponse has one nested partial_success message: count=1, error_message=2.
fn partial_response(rejected: u64, message: &str) -> Vec<u8> {
    fn varint(mut value: u64, out: &mut Vec<u8>) {
        while value >= 128 {
            out.push((value as u8) | 128);
            value >>= 7;
        }
        out.push(value as u8);
    }
    if rejected == 0 {
        return Vec::new();
    }
    let mut partial = vec![8];
    varint(rejected, &mut partial);
    partial.push(18);
    varint(message.len() as u64, &mut partial);
    partial.extend_from_slice(message.as_bytes());
    let mut response = vec![10];
    varint(partial.len() as u64, &mut response);
    response.extend(partial);
    response
}

#[cfg(test)]
#[path = "receiver_tests.rs"]
mod tests;
