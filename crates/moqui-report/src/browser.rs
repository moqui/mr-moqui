//! Browser RUM and session replay (plans/archive/Monitoring.md, Later: Browser RUM). A signed-in page posts OTLP/JSON
//! spans and logs, and with `replay-enabled` masked rrweb event chunks, to `/rum/traces`, `/rum/logs` and `/rum/replay`
//! (the webroot's `rum.xml`), whose transitions have checked its session and CSRF token. Here each is held to `<telemetry><browser>`:
//! on, within its body limit and its session's rate; the page's identity is replaced with the session's
//! (`moqui_core::telemetry::browser::scrub`); a token route's token is left out of every string, records and replay
//! events alike (`token_route::redact_json`); what names a private path is dropped, records and replay chunks alike
//! (`telemetry::private_path`); and a replay is held to its time and byte caps. Replays are read back only by a user with
//! `MONITOR_REPLAY`, and each read is logged. A user who turned collection off (`telemetry.client.level` `off`, which
//! `set#ClientTelemetryLevel` sets) sends nothing: their posts are answered with that, so an open page stops, and only a
//! deletion request is taken.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Mutex;

use base64::Engine;
use moqui_core::context::ExecutionContext;
use moqui_core::entity::document::Document;
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_core::search::{self, telemetry::REPLAYS, Query, SearchRequest, SortField, Target};
use moqui_core::telemetry::browser::{drop_private, scrub, BrowserIdentity, SOURCE};
use moqui_core::telemetry::client::{note_private, Level, Origin, ATTEMPT, DELETION_REQUEST, PREFERENCE};
use moqui_core::telemetry::ingest::{Decoder, Signal};
use moqui_core::telemetry::private_path::{private_paths, PrivatePaths};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

const BROWSER: &str = "telemetry/browser";
/// Spans or log records one post may carry.
const MAX_RECORDS: usize = 512;
/// Replays whose budget is held; more evict the oldest.
const MAX_REPLAYS: usize = 4096;
const DEFAULT_BODY_LIMIT: usize = 262_144;
const DEFAULT_REPLAY_BODY_LIMIT: usize = 1_048_576;

/// A separate replay cap admits an inline-CSS snapshot. An explicit legacy cap remains the fallback.
fn replay_body_limit(common: &str, replay: &str) -> usize {
    replay
        .trim()
        .parse()
        .ok()
        .or_else(|| common.trim().parse().ok())
        .unwrap_or(DEFAULT_REPLAY_BODY_LIMIT)
}

pub fn register(registry: &mut NativeRegistry) -> Result<(), moqui_core::context::Error> {
    for (name, function) in [
        ("receive_browser", receive_browser as moqui_core::native::NativeService),
        ("receive_replay", receive_replay),
        ("list_replays", list_replays),
        ("get_replay", get_replay),
        ("browser_settings", browser_settings),
        ("client_choice", client_choice),
        ("set_client_level", set_client_level),
    ] {
        registry.service_function(&format!("moqui_core::monitor::{name}"), function)?;
    }
    Ok(())
}

/// A whole-number parameter, as a number or its text.
fn whole(value: &Value) -> Option<i64> {
    moqui_lib::object::to_plain_string(value).parse().ok()
}

fn text<'a>(p: &'a Parameters, key: &str) -> &'a str {
    p.get(key).and_then(Value::as_str).unwrap_or("")
}

fn setting(ec: &ExecutionContext, name: &str) -> String {
    ec.factory().conf_setting(BROWSER, name)
}

/// The settings a page reads to decide what to send: none unless RUM is on for the user who is signed in.
pub fn page_settings(ec: &ExecutionContext) -> Option<Json> {
    if !rum_on(ec) || signed_in().is_err() {
        return None;
    }
    let ratio = |name: &str, default: f64| {
        setting(ec, name)
            .parse::<f64>()
            .ok()
            .filter(|ratio| (0.0..=1.0).contains(ratio))
            .unwrap_or(default)
    };
    let replay = setting(ec, "replay-enabled") == "true";
    Some(serde_json::json!({
        "sampleRatio": ratio("sample-ratio", 1.0),
        "errorSampleRatio": ratio("error-sample-ratio", 1.0),
        "replay": replay,
        "replaySampleRatio": if replay { ratio("replay-sample-ratio", 0.1) } else { 0.0 },
        "replayMaxMinutes": ec.factory().conf_number(BROWSER, "replay-max-minutes", 30_u64),
        "replayMaxBytes": ec.factory().conf_number(BROWSER, "replay-max-bytes", 5_242_880_u64),
        "replayBodyLimit": replay_body_limit(&setting(ec, "body-limit"), &setting(ec, "replay-body-limit")),
        "replayBlockSelector": setting(ec, "replay-block-selector"),
        "replayUnmaskSelector": setting(ec, "replay-unmask-selector"),
    }))
}

/// The client telemetry level of this session (telemetry/client.rs): the conf's ceiling, lowered by the signed-in
/// user's `telemetry.client.level` preference; `off` with no one signed in. Nothing a page sends raises it.
pub fn client_level(ec: &ExecutionContext) -> &'static str {
    if signed_in().is_err() {
        return moqui_core::telemetry::client::Level::Off.as_str();
    }
    moqui_core::telemetry::client::user_level(ec.factory()).as_str()
}

/// [`page_settings`] as a service, for the qvt shell: `settings` is empty when the page sends nothing. `level` is the
/// session's client telemetry level ([`client_level`]), which the page and the app shells collect at, and `privatePaths`
/// where they collect nothing whatever these say, none with no one signed in; `optedOut` that the user chose `off`
/// themselves, on which an app has its earlier records deleted; `offered` that they have a choice, for the shell's link to it.
fn browser_settings(ec: &ExecutionContext, _: &ServiceInfo<'_>, _: &Parameters) -> Result<Parameters, Error> {
    let settings = page_settings(ec).map_or(Value::Null, |json| moqui_lib::json::from_json(&json));
    let paths: Vec<Value> = if signed_in().is_ok() {
        private_paths(ec.factory()).list().map(Value::String).collect()
    } else {
        Vec::new()
    };
    Ok(Parameters::from_iter([
        ("settings".to_string(), settings),
        ("level".to_string(), Value::string(client_level(ec))),
        ("privatePaths".to_string(), Value::List(paths)),
        (
            "optedOut".to_string(),
            Value::Bool(signed_in().is_ok() && moqui_core::telemetry::client::chose_off(ec.factory())),
        ),
        (
            "offered".to_string(),
            Value::Bool(signed_in().is_ok() && !offered(ec).is_empty()),
        ),
    ]))
}

/// The levels a user may choose, the ceiling first and `off` last, each with its sentence, where `{0}` is for the days
/// the groups of errors are kept; none where they may not. A server that traces browsers (`rum`) with the ceiling `off`
/// has the tracing or nothing.
fn choices(ceiling: Level, may_lower: bool, rum: bool) -> Vec<(Level, &'static str)> {
    if !may_lower || (ceiling == Level::Off && !rum) {
        return Vec::new();
    }
    if ceiling == Level::Off {
        return vec![
            (TRACING_ALONE, "What this server records of your pages."),
            (Level::Off, NOTHING),
        ];
    }
    [
        (
            Level::Interaction,
            "Errors, and how screens, forms and searches are used. Never what you type.",
        ),
        (Level::Error, "Errors, crashes and tasks that failed."),
        (Level::Crash, "Crashes of the mobile app."),
        (Level::Off, NOTHING),
    ]
    .into_iter()
    .filter(|(level, _)| *level <= ceiling)
    .collect()
}

/// The sentence of `off`.
const NOTHING: &str =
    "Nothing, and what was sent before is deleted. Groups of errors (up to {0} days) and totals stay; they do not say who.";
/// The choice of who is traced on a server whose ceiling is `off`: as much as the server collects.
const TRACING_ALONE: Level = Level::Interaction;

/// [`choices`] of the running conf.
fn offered(ec: &ExecutionContext) -> Vec<(Level, &'static str)> {
    use moqui_core::telemetry::client;
    choices(
        client::ceiling(ec.factory()),
        client::user_may_lower(ec.factory()),
        rum_enabled(ec),
    )
}

/// `get#ClientTelemetryChoice`: the signed-in user's level and the levels they may choose, for a preferences page. An
/// empty `levelList` says to leave the setting out: this server collects nothing and traces no browser, or lets nobody
/// lower it. `tracing` and `replay` say what every choice but `off` has beside its own.
fn client_choice(ec: &ExecutionContext, _: &ServiceInfo<'_>, _: &Parameters) -> Result<Parameters, Error> {
    use moqui_core::telemetry::client;
    let levels = signed_in().map(|_| offered(ec)).unwrap_or_default();
    let level = match client::ceiling(ec.factory()) {
        Level::Off if rum_on(ec) => TRACING_ALONE.as_str(),
        _ => client_level(ec),
    };
    let days = ec.factory().conf_setting("telemetry", "error-retention-days");
    let levels = levels
        .into_iter()
        .map(|(level, sentence)| {
            let description = moqui_core::l10n::localize(sentence)
                .unwrap_or_else(|_| sentence.to_string())
                .replace("{0}", &days);
            Value::Map(moqui_lib::object::ValueMap::from_iter([
                ("level".to_string(), Value::string(level.as_str())),
                ("description".to_string(), Value::String(description)),
            ]))
        })
        .collect();
    let tracing = rum_enabled(ec);
    Ok(Parameters::from_iter([
        ("level".to_string(), Value::string(level)),
        ("levelList".to_string(), Value::List(levels)),
        ("tracing".to_string(), Value::Bool(tracing)),
        (
            "replay".to_string(),
            Value::Bool(tracing && setting(ec, "replay-enabled") == "true"),
        ),
    ]))
}

/// `set#ClientTelemetryLevel`: the signed-in user's own `level`, one that is [`offered`]. `off` also deletes what their pages
/// sent, in every browser, once the choice holds for each request ([`moqui_core::telemetry::client::delete_person_now`]).
/// Only the user sets it (`own-preference` of the conf): no agent of theirs, and nobody in their name.
fn set_client_level(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    use moqui_core::telemetry::client;
    let user = signed_in()?;
    let level = Level::parse(text(p, "level"))
        .filter(|level| offered(ec).iter().any(|(offered, _)| offered == level))
        .ok_or_else(|| Error::new("This server does not offer that choice."))?;
    let facade = ec
        .factory()
        .entity()
        .ok_or_else(|| Error::new("entity facade is unavailable"))?;
    // in a transaction of its own: a page's post after the deletion has to find the choice made
    let transactions = facade.transactions_for("moqui.security.UserPreference")?;
    transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        moqui_core::user::set_preference(PREFERENCE, Some(level.as_str()))
            .map_err(|error| Error::new(error.to_string()))
    })?;
    // a preference that was not written is only logged there
    if moqui_core::user::get_own_preference(PREFERENCE)?.as_deref() != Some(level.as_str()) {
        return Err(Error::new("The choice could not be saved."));
    }
    let mut deleted = 0;
    if level == Level::Off {
        deleted = client::delete_person_now(ec.factory(), &user).map_err(|error| {
            tracing::error!(
                user,
                "client telemetry of a user who turned it off was not all deleted: {error}"
            );
            Error::new(
                "Reporting is off, but what was sent before could not all be deleted. Save it again to try once more.",
            )
        })?;
    }
    Ok(Parameters::from_iter([(
        "deletedCount".to_string(),
        Value::I64(i64::try_from(deleted).unwrap_or(i64::MAX)),
    )]))
}

fn signed_in() -> Result<String, Error> {
    moqui_core::user::current_user_id()?
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Error::new("browser telemetry requires a signed-in session"))
}

/// The session's user and visit and what is taken of the post, for a body within the limit and a request within the
/// session's rate.
fn admit(ec: &ExecutionContext, body: &str, replay: bool) -> Result<(String, String, Taken), Error> {
    let taken = taken(
        rum_enabled(ec),
        moqui_core::telemetry::client::turned_off(ec.factory()),
        moqui_core::telemetry::client::user_level(ec.factory()),
        moqui_core::telemetry::client::ceiling(ec.factory()),
    );
    if taken == Taken::Nothing || (replay && taken != Taken::All) {
        return Err(Error::new("browser telemetry is off"));
    }
    let user = signed_in()?;
    let visit = moqui_core::user::visit_id()?.unwrap_or_default();
    let limit = if replay {
        replay_body_limit(&setting(ec, "body-limit"), &setting(ec, "replay-body-limit"))
    } else {
        ec.factory().conf_number(BROWSER, "body-limit", DEFAULT_BODY_LIMIT)
    };
    if body.len() > limit {
        return Err(Error::new("browser telemetry body exceeds the configured limit"));
    }
    let max = ec.factory().conf_number(BROWSER, "requests-per-minute", 120_usize);
    if !ec
        .factory()
        .extension(|_| SessionRate::default())
        .allow(&format!("{user}/{visit}"), max)
    {
        return Err(Error::new("browser telemetry rate limit exceeded"));
    }
    Ok((user, visit, taken))
}

/// Whether this server traces browsers (RUM).
fn rum_enabled(ec: &ExecutionContext) -> bool {
    setting(ec, "enabled") == "true"
}

/// [`rum_enabled`] for the signed-in user: not for one who turned collection off.
fn rum_on(ec: &ExecutionContext) -> bool {
    rum_enabled(ec) && !moqui_core::telemetry::client::turned_off(ec.factory())
}

/// What is taken of a page's post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    /// RUM: every span, log record and replay, and the client events of the user's level.
    All,
    /// The errors, client events and attempts of the user's level.
    Events,
    /// The requests to delete what a token was sent with, of a user whose pages send nothing else any more.
    Deletions,
    /// This server collects nothing.
    Nothing,
}

/// With RUM on for the user all is taken, and else the errors and client events of one whose client level has a page
/// send them (`error` and above, telemetry/client.rs).
fn taken(rum: bool, turned_off: bool, level: Level, ceiling: Level) -> Taken {
    if rum && !turned_off {
        Taken::All
    } else if level >= Level::Error {
        Taken::Events
    } else if rum || ceiling != Level::Off {
        Taken::Deletions
    } else {
        Taken::Nothing
    }
}

/// Take out of `documents` what [`Taken`] does not have: with RUM off the attempts are the only spans a page sends, and
/// a user whose pages send nothing asks for deletions alone. Answers how many.
fn keep_taken(taken: Taken, index: &str, documents: &mut Vec<Document>) -> u64 {
    let spans = index == moqui_core::search::telemetry::SPANS;
    let is = |document: &Document, key: &str, value: &str| document.get(key).and_then(Value::as_str) == Some(value);
    let before = documents.len();
    documents.retain(|document| match taken {
        Taken::All => true,
        Taken::Events => !spans || is(document, "name", ATTEMPT),
        Taken::Deletions => !spans && is(document, "event_name", DELETION_REQUEST),
        Taken::Nothing => false,
    });
    (before - documents.len()) as u64
}

/// Posts per minute per user and visit, for at most 4096 a minute.
#[derive(Default)]
struct SessionRate(Mutex<HashMap<String, (i64, usize)>>);

impl SessionRate {
    fn allow(&self, key: &str, max: usize) -> bool {
        let minute = moqui_core::user::now_millis() / 60_000;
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

/// The replay bytes each user sent this hour, for at most 4096 users an hour: one session cannot fill the replay index
/// under fresh replay ids (SEC-TLS-110).
#[derive(Default)]
struct UserReplayBytes(Mutex<HashMap<String, Spending>>);

/// A user's replay bytes in one hour, and when they last sent some.
struct Spending {
    hour: i64,
    bytes: u64,
    last: i64,
}

impl UserReplayBytes {
    /// Charge `bytes` to `user` for this hour. Past 4,096 users in an hour the one who sent least recently is let go,
    /// so a new user is never refused for the others' number.
    fn charge(&self, user: &str, bytes: u64, max: u64) -> Result<(), Error> {
        let now = moqui_core::user::now_millis();
        let hour = now / 3_600_000;
        let mut entries = moqui_lib::sync::lock(&self.0);
        entries.retain(|_, spending| spending.hour == hour);
        if entries.len() >= 4096 && !entries.contains_key(user) {
            let oldest = entries
                .iter()
                .min_by_key(|(_, spending)| spending.last)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                entries.remove(&oldest);
            }
        }
        let entry = entries.entry(user.into()).or_insert(Spending {
            hour,
            bytes: 0,
            last: now,
        });
        if entry.bytes.saturating_add(bytes) > max {
            return Err(Error::new("this user's replays reached their size limit for the hour"));
        }
        entry.bytes += bytes;
        entry.last = now;
        Ok(())
    }
}

/// The part of a replay chunk's document id that names its session: a chunk another session sends under the same
/// replay id and seq is a document of its own, never one that replaces the owner's (SEC-TLS-110).
fn owner_tag(owner: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(owner.as_bytes())
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Of seq-0 chunks, the first received of each replay id, in the order given.
fn first_chunks(hits: &[moqui_core::search::SearchHit]) -> Vec<&moqui_core::search::SearchHit> {
    let received = |hit: &moqui_core::search::SearchHit| match hit.body.get("received") {
        Some(Value::I64(number)) => *number,
        Some(Value::I32(number)) => i64::from(*number),
        _ => 0,
    };
    let mut first: HashMap<String, (i64, usize)> = HashMap::new();
    for (index, hit) in hits.iter().enumerate() {
        let id = hit
            .body
            .get("replay_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let at = received(hit);
        first
            .entry(id)
            .and_modify(|best| {
                if at < best.0 {
                    *best = (at, index);
                }
            })
            .or_insert((at, index));
    }
    let kept: std::collections::HashSet<usize> = first.values().map(|(_, index)| *index).collect();
    hits.iter()
        .enumerate()
        .filter(|(index, _)| kept.contains(index))
        .map(|(_, hit)| hit)
        .collect()
}

/// The chunks of one replay that are its owner's: the session (user and visit) of its first chunk, by seq and then by
/// when the server received it. A chunk another session sent under the same id is left out (SEC-TLS-110).
fn owners_chunks(hits: &[moqui_core::search::SearchHit]) -> Vec<&moqui_core::search::SearchHit> {
    let session = |hit: &moqui_core::search::SearchHit| {
        (
            hit.body.get("user.id").cloned().unwrap_or(Value::Null),
            hit.body.get("moqui.visit.id").cloned().unwrap_or(Value::Null),
        )
    };
    let number = |hit: &moqui_core::search::SearchHit, name: &str| match hit.body.get(name) {
        Some(Value::I64(number)) => *number,
        Some(Value::I32(number)) => i64::from(*number),
        _ => 0,
    };
    let Some(first) = hits
        .iter()
        .min_by_key(|hit| (number(hit, "seq"), number(hit, "received")))
    else {
        return Vec::new();
    };
    let owner = session(first);
    hits.iter().filter(|hit| session(hit) == owner).collect()
}

fn service_name(ec: &ExecutionContext) -> String {
    match setting(ec, "service-name") {
        name if !name.is_empty() => name,
        _ => format!(
            "{}-browser",
            moqui_core::telemetry::for_factory(ec.factory()).resource().service_name
        ),
    }
}

/// `signal` (traces or logs) and the page's OTLP/JSON `bodyText`. Answers the records refused, and the `level` and
/// `tracing` that hold for the user now, by which an open page collects from then on, and `optedOut` when the user chose
/// `off` themselves: then the page asks for the records of its browser's token to be deleted.
fn receive_browser(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let body = text(p, "bodyText");
    let (user, visit, taken) = admit(ec, body, false)?;
    let signal = match text(p, "signal") {
        "traces" => Signal::Traces,
        "logs" => Signal::Logs,
        other => {
            return Err(Error::new(format!(
                "browser telemetry takes traces or logs, not {other}"
            )))
        }
    };
    let mut json: Json =
        serde_json::from_str(body).map_err(|error| Error::new(format!("invalid OTLP JSON: {error}")))?;
    let service = service_name(ec);
    let version = moqui_core::telemetry::for_factory(ec.factory())
        .resource()
        .version
        .clone();
    let identity = BrowserIdentity {
        service_name: &service,
        service_version: &version,
        user_id: &user,
        visit_id: &visit,
    };
    let refused = scrub(signal, &mut json, &identity, MAX_RECORDS);
    // a token route's or token path's token is its credential: a page URL, span name or log body has `:token` instead
    moqui_core::screen::token_route::redact_json(&moqui_core::screen::token_route::redaction(ec.factory()), &mut json);
    let telemetry = moqui_core::telemetry::for_factory(ec.factory());
    if !telemetry.accepting() {
        return Err(Error::new("telemetry is disabled"));
    }
    let mut decoded = ec
        .factory()
        .extension(|_| Decoder::default())
        .decode_value(signal, &json, SOURCE, SOURCE);
    // before the refusals of a user who turned it off, so that a private record is counted as one
    let private = drop_private(decoded.index, &mut decoded.documents, &private_paths(ec.factory()));
    note_private(ec.factory(), private);
    let not_taken = keep_taken(taken, decoded.index, &mut decoded.documents);
    // client events and attempts are held to the registry and to this user's level (telemetry/client.rs)
    let sender_key = format!("{user}/{visit}");
    let client_refused = moqui_core::telemetry::client::admit(
        ec.factory(),
        decoded.index,
        &mut decoded.documents,
        &moqui_core::telemetry::client::Sender {
            level: moqui_core::telemetry::client::user_level(ec.factory()),
            origin: Origin::Browser,
            key: &sender_key,
        },
    );
    for document in &mut decoded.documents {
        document.insert("user.id".into(), Value::string(&user));
        if !visit.is_empty() {
            document.insert("moqui.visit.id".into(), Value::string(&visit));
        }
    }
    let rejected = decoded.rejected + refused + private + not_taken + client_refused;
    telemetry.note_dropped(rejected);
    telemetry.try_ingest(decoded.index, decoded.documents)?;
    Ok(Parameters::from_iter([
        (
            "rejected".to_string(),
            Value::I64(i64::try_from(rejected).unwrap_or(i64::MAX)),
        ),
        ("level".to_string(), Value::string(client_level(ec))),
        ("tracing".to_string(), Value::Bool(taken == Taken::All)),
        (
            "optedOut".to_string(),
            Value::Bool(moqui_core::telemetry::client::chose_off(ec.factory())),
        ),
    ]))
}

/// The time and bytes each replay has used, and whose it is.
#[derive(Default)]
struct ReplayBudget(Mutex<HashMap<String, Spent>>);

struct Spent {
    owner: String,
    first: i64,
    bytes: u64,
}

impl ReplayBudget {
    /// Charge `bytes` to `replay` for `owner`: refused for another owner, past `max_minutes` since its first chunk,
    /// or past `max_bytes` in all.
    fn charge(&self, replay: &str, owner: &str, bytes: u64, max_minutes: i64, max_bytes: u64) -> Result<(), Error> {
        let now = moqui_core::user::now_millis();
        let mut spent = moqui_lib::sync::lock(&self.0);
        if spent.len() >= MAX_REPLAYS && !spent.contains_key(replay) {
            let oldest = spent
                .iter()
                .min_by_key(|(_, item)| item.first)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                spent.remove(&oldest);
            }
        }
        let item = spent.entry(replay.to_string()).or_insert_with(|| Spent {
            owner: owner.to_string(),
            first: now,
            bytes: 0,
        });
        if item.owner != owner {
            return Err(Error::new("this replay belongs to another session"));
        }
        if now - item.first > max_minutes.saturating_mul(60_000) {
            return Err(Error::new("the replay reached its time limit"));
        }
        if item.bytes.saturating_add(bytes) > max_bytes {
            return Err(Error::new("the replay reached its size limit"));
        }
        item.bytes += bytes;
        Ok(())
    }
}

fn valid_replay_id(id: &str) -> bool {
    (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The page's address without its query or fragment, which can carry what the page was given.
fn page_path(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or("").chars().take(2048).collect()
}

/// Whether a replay chunk is of a private page: the address it was recorded at, or one that an event of it says the page
/// had. The links that its snapshot shows (a menu's) are no page anybody was on.
fn of_private_page(chunk: &Json, private: &PrivatePaths) -> bool {
    let is_private = |address: &Json| address.as_str().is_some_and(|address| private.matches(address));
    is_private(&chunk["url"])
        || chunk["events"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|event| is_private(&event["data"]["href"]))
}

/// One chunk of a replay: `bodyText` is `{replayId, seq, start, end, url, traceIds, events}`, `events` the rrweb
/// events the page recorded, already masked there.
fn receive_replay(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let body = text(p, "bodyText");
    let (user, visit, _) = admit(ec, body, true)?;
    if setting(ec, "replay-enabled") != "true" {
        return Err(Error::new("session replay is off"));
    }
    let mut chunk: Json =
        serde_json::from_str(body).map_err(|error| Error::new(format!("invalid replay chunk: {error}")))?;
    let replay = chunk["replayId"].as_str().unwrap_or("").to_string();
    if !valid_replay_id(&replay) {
        return Err(Error::new(
            "a replay chunk needs a replayId of 16 to 64 letters, digits and dashes",
        ));
    }
    let seq = chunk["seq"]
        .as_u64()
        .filter(|seq| *seq < 1_000_000)
        .ok_or_else(|| Error::new("a replay chunk needs its seq"))?;
    if !chunk["events"].is_array() {
        return Err(Error::new("a replay chunk needs its events"));
    }
    if of_private_page(&chunk, &private_paths(ec.factory())) {
        note_private(ec.factory(), 1);
        return Err(Error::new("nothing is recorded of a private page"));
    }
    // a token route's token is its credential: the page's URL and the links its snapshot holds have `/<name>/:token`
    let token_routes = moqui_core::screen::token_route::redaction(ec.factory());
    moqui_core::screen::token_route::redact_json(&token_routes, &mut chunk["events"]);
    moqui_core::screen::token_route::redact_json(&token_routes, &mut chunk["url"]);
    let events = serde_json::to_vec(&chunk["events"]).map_err(|error| Error::new(error.to_string()))?;
    ec.factory().extension(|_| UserReplayBytes::default()).charge(
        &user,
        events.len() as u64,
        ec.factory()
            .conf_number(BROWSER, "replay-user-bytes-per-hour", 52_428_800_u64),
    )?;
    ec.factory().extension(|_| ReplayBudget::default()).charge(
        &replay,
        &format!("{user}/{visit}"),
        events.len() as u64,
        ec.factory().conf_number(BROWSER, "replay-max-minutes", 30_i64),
        ec.factory().conf_number(BROWSER, "replay-max-bytes", 5_242_880_u64),
    )?;
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&events).map_err(|error| Error::new(error.to_string()))?;
    let packed = gzip.finish().map_err(|error| Error::new(error.to_string()))?;
    let now = moqui_core::user::now_millis();
    let start = chunk["start"].as_i64().unwrap_or(now);
    let traces: Vec<Value> = chunk["traceIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .take(200)
        .map(Value::string)
        .collect();
    let mut document = Document::from_iter([
        (
            "_id".into(),
            Value::String(format!("{replay}-{}-{seq:06}", owner_tag(&format!("{user}/{visit}")))),
        ),
        ("received".into(), Value::I64(now)),
        ("replay_id".into(), Value::string(&replay)),
        ("seq".into(), Value::I64(seq as i64)),
        ("start".into(), Value::I64(start)),
        ("end".into(), Value::I64(chunk["end"].as_i64().unwrap_or(now))),
        ("user.id".into(), Value::string(&user)),
        (
            "url".into(),
            Value::String(page_path(chunk["url"].as_str().unwrap_or(""))),
        ),
        ("trace_ids".into(), Value::List(traces)),
        ("bytes".into(), Value::I64(events.len() as i64)),
        (
            "events".into(),
            Value::String(base64::engine::general_purpose::STANDARD.encode(packed)),
        ),
        ("service.name".into(), Value::String(service_name(ec))),
    ]);
    if !visit.is_empty() {
        document.insert("moqui.visit.id".into(), Value::string(&visit));
    }
    let telemetry = moqui_core::telemetry::for_factory(ec.factory());
    telemetry.try_ingest(REPLAYS, vec![document])?;
    Ok(Parameters::new())
}

fn require_replay() -> Result<String, Error> {
    let user = signed_in()?;
    if moqui_core::user::has_permission("MONITOR_REPLAY")? {
        Ok(user)
    } else {
        Err(Error::new(
            "MONITOR_REPLAY permission is required to see session replays",
        ))
    }
}

/// The replays (their first chunks), newest first, optionally of one user or visit and since `fromMillis`.
fn list_replays(_ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    require_replay()?;
    let mut filters = vec![Query::eq("seq", Value::I64(0))];
    for (parameter, field) in [("userId", "user.id"), ("visitId", "moqui.visit.id")] {
        if !text(p, parameter).is_empty() {
            filters.push(Query::eq(field, Value::string(text(p, parameter))));
        }
    }
    if let Some(from) = p.get("fromMillis").and_then(whole) {
        filters.push(Query::range("start", Some(Value::I64(from)), None));
    }
    let mut request = SearchRequest::new(Query::all(filters));
    request.sort = vec![SortField {
        field: "start".into(),
        descending: true,
    }];
    request.limit = p
        .get("limit")
        .and_then(whole)
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(100)
        .clamp(1, 500);
    let page = search::current()?.search(&Target::Index(REPLAYS.into()), &request)?;
    // a replay is listed once, as its owner's first chunk (the one first received): a seq-0 chunk another session sent
    // under the same id is no second replay (SEC-TLS-110)
    let firsts = first_chunks(&page.hits);
    let replays = firsts
        .iter()
        .map(|hit| {
            let field = |name: &str| hit.body.get(name).cloned().unwrap_or(Value::Null);
            Value::Map(
                [
                    ("replayId", field("replay_id")),
                    ("userId", field("user.id")),
                    ("visitId", field("moqui.visit.id")),
                    ("url", field("url")),
                    ("start", field("start")),
                    ("traceIds", field("trace_ids")),
                ]
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
            )
        })
        .collect();
    Ok(Parameters::from_iter([("replays".to_string(), Value::List(replays))]))
}

/// A replay's events in order, its page, user, visit, start and end, and the traces its page touched.
fn get_replay(_ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let viewer = require_replay()?;
    let replay = text(p, "replayId");
    if !valid_replay_id(replay) {
        return Err(Error::new("replayId is not a replay"));
    }
    let mut request = SearchRequest::new(Query::eq("replay_id", Value::string(replay)));
    request.sort = vec![SortField {
        field: "seq".into(),
        descending: false,
    }];
    request.limit = 2000;
    let page = search::current()?.search(&Target::Index(REPLAYS.into()), &request)?;
    let hits = owners_chunks(&page.hits);
    tracing::info!(replay, viewer, chunks = hits.len(), "session replay viewed");
    let mut events = Vec::new();
    let mut traces = Vec::new();
    for hit in &hits {
        let packed = hit.body.get("events").and_then(Value::as_str).unwrap_or("");
        let unpacked = base64::engine::general_purpose::STANDARD
            .decode(packed)
            .ok()
            .and_then(|bytes| {
                let mut text = Vec::new();
                flate2::read::GzDecoder::new(bytes.as_slice())
                    .read_to_end(&mut text)
                    .ok()
                    .map(|_| text)
            })
            .and_then(|text| serde_json::from_slice::<Vec<Json>>(&text).ok());
        match unpacked {
            Some(chunk) => events.extend(chunk.iter().map(moqui_lib::json::from_json)),
            None => tracing::warn!(
                replay,
                id = hit.id,
                "a session replay chunk could not be read; it is skipped"
            ),
        }
        if let Some(Value::List(ids)) = hit.body.get("trace_ids") {
            traces.extend(ids.iter().cloned());
        }
    }
    let first = hits.first().map(|hit| &hit.body);
    let field = |name: &str| first.and_then(|body| body.get(name)).cloned().unwrap_or(Value::Null);
    let end = hits
        .last()
        .and_then(|hit| hit.body.get("end"))
        .cloned()
        .unwrap_or(Value::Null);
    traces.dedup();
    Ok(Parameters::from_iter([
        ("events".to_string(), Value::List(events)),
        ("userId".to_string(), field("user.id")),
        ("visitId".to_string(), field("moqui.visit.id")),
        ("url".to_string(), field("url")),
        ("start".to_string(), field("start")),
        ("end".to_string(), end),
        ("traceIds".to_string(), Value::List(traces)),
    ]))
}

#[cfg(test)]
#[path = "browser_tests.rs"]
mod tests;
