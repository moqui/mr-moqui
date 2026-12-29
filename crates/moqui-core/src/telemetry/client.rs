//! Client telemetry collection (docs/tools/Monitoring.md, Client events): the registry of the events a client may
//! send (`<telemetry><client><event>`), the consent level that bounds them, and the intake rule that holds every
//! received client record to both. A browser's `/rum/logs` and an ingest key's `/v1/logs` and `/v1/traces` pass their
//! decoded records through [`admit`]: an event that is not declared, or whose level is above the sender's, is refused;
//! an attribute that is not declared for its event, or whose value is not one of its declared values or looks like a
//! person's data ([`super::rejected_value`]), is dropped; attempt spans (`moqui.attempt`) keep only their declared
//! attributes and no span event. A form, a field, a control and a task are coded names ([`coded_name`]). A
//! `moqui.telemetry.deletion_request` event deletes the records that carry its token and refuses later records that
//! carry it for seven days; [`delete_person`] deletes what the pages of one user sent. A record that names a private path
//! ([`super::private_path`]) is refused, and so is a browser's attempt or abandoned form that does not say on which page it
//! was, as nobody can tell then. The refusals are counted for
//! `/metrics` ([`metrics_text`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::private_path::PrivatePaths;
use crate::context::ExecutionContextFactory;
use crate::entity::document::Document;
use crate::search::query::Query;

/// The conf element of the client settings.
pub const CONF: &str = "telemetry/client";
/// The user preference that lowers a user's level below the conf's ceiling.
pub const PREFERENCE: &str = "telemetry.client.level";
/// The event that asks for the records of a deletion token to be deleted.
pub const DELETION_REQUEST: &str = "moqui.telemetry.deletion_request";
/// The attribute a client sends with each record while it collects, and in its deletion request.
pub const DELETION_ID: &str = "moqui.deletion.id";
/// The span name of a client's attempt at a task (C3.3).
pub const ATTEMPT: &str = "moqui.attempt";
/// The event of a form left with input and not sent.
const ABANDON: &str = "moqui.form.abandon";
/// The page of a record. An attempt and an abandoned form are sent with it to be held to the private paths, and stored
/// without it.
const SCREEN_PATH: &str = "moqui.screen.path";
/// How long a deletion token is refused after its request.
const TOKEN_DAYS: i64 = 7;
const DAY: i64 = 86_400_000;
/// The senders and events whose minute counts are held at once.
const MAX_RATES: usize = 4096;
/// The deletion requests a minute of one browser session, and of an ingest key, which all of an app's clients share.
const SESSION_DELETIONS: u64 = 4;
const KEY_DELETIONS: u64 = 60;
/// The attributes that name a part of an app: a form, a field, a screen or a task, never what a person wrote.
const CODED: &[&str] = &[
    "moqui.ui.control",
    "moqui.attempt.task",
    "moqui.form.name",
    "moqui.form.field",
];
/// The deletion tokens held at once.
const MAX_TOKENS: usize = 100_000;
/// The records one statement of a deletion deletes, and how long a deletion takes for one index.
const DELETE_BATCH: usize = 5_000;
const DELETE_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);

/// What a client collects, lowest first: each level adds to the one below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Nothing.
    Off,
    /// Crashes and hangs.
    Crash,
    /// Errors and failed attempts too.
    Error,
    /// Attempts, form events, frustration, search and the rest of what a user does.
    Interaction,
}

impl Level {
    /// The level a word names (`off`, `crash`, `error`, `interaction`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.trim() {
            "off" => Self::Off,
            "crash" => Self::Crash,
            "error" => Self::Error,
            "interaction" => Self::Interaction,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Crash => "crash",
            Self::Error => "error",
            Self::Interaction => "interaction",
        }
    }
}

/// One declared event: its level, the attributes it may carry and the values an enum attribute may take.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub level: Level,
    pub attributes: HashSet<String>,
    pub enums: HashMap<String, HashSet<String>>,
    pub max_per_minute: Option<u64>,
}

/// The attributes of an attempt span (C3.3), each with whether it is a number.
const ATTEMPT_ATTRIBUTES: &[(&str, bool)] = &[
    ("moqui.attempt.task", false),
    ("moqui.attempt.outcome", false),
    ("moqui.attempt.reason", false),
    ("moqui.attempt.steps", true),
    ("moqui.attempt.backtracks", true),
    ("moqui.input.count", true),
    ("moqui.input.keys", true),
    ("moqui.input.pointer", true),
    ("moqui.wait.ms", true),
    ("moqui.active.ms", true),
    ("moqui.attempt.revision", false),
];
/// The values of `moqui.attempt.outcome`.
const OUTCOMES: &[&str] = &["ok", "failed", "cancelled", "abandoned", "timeout", "unknown"];

/// The client settings and the declared events, from the merged conf.
#[derive(Clone, Debug)]
pub struct Registry {
    /// The instance's ceiling.
    pub level: Level,
    pub user_may_lower: bool,
    pub session_id: bool,
    pub attempt_timeout_seconds: u64,
    pub small_group: u64,
    pub max_string: usize,
    pub semconv_version: String,
    events: HashMap<String, Event>,
    /// The first name segment of each declared event (`moqui`, `app`, `browser`): an event of an ingest key in one of
    /// them must be declared.
    namespaces: HashSet<String>,
    /// The parts of the site that no client record may name.
    pub private: PrivatePaths,
    /// Configuration problems, logged when the registry is built.
    pub warnings: Vec<String>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            level: Level::Off,
            user_may_lower: true,
            session_id: false,
            attempt_timeout_seconds: 600,
            small_group: 5,
            max_string: 64,
            semconv_version: String::new(),
            events: HashMap::new(),
            namespaces: HashSet::new(),
            private: PrivatePaths::default(),
            warnings: Vec::new(),
        }
    }
}

fn list(text: &str, separator: char) -> impl Iterator<Item = &str> {
    text.split(separator).map(str::trim).filter(|item| !item.is_empty())
}

impl Registry {
    /// The registry of a merged conf's text; with no `telemetry/client` element, the defaults (level `off`).
    #[must_use]
    pub fn from_conf(text: &str) -> Self {
        let mut registry = Self::default();
        let Ok(root) = MNode::parse_shared("telemetry-conf", text) else {
            return registry;
        };
        registry.private = PrivatePaths::of(&root);
        let Some(client) = root
            .first_named("telemetry")
            .and_then(|telemetry| telemetry.first_named("client"))
        else {
            return registry;
        };
        let attribute = |name: &str| client.attribute(name).map(|value| value.trim().to_string());
        if let Some(text) = attribute("level").filter(|text| !text.is_empty()) {
            match Level::parse(&text) {
                Some(level) => registry.level = level,
                None => registry.warnings.push(format!(
                    "telemetry client level [{text}] is not off, crash, error or interaction; using off"
                )),
            }
        }
        registry.user_may_lower = attribute("user-may-lower").as_deref() != Some("false");
        registry.session_id = attribute("session-id").as_deref() == Some("true");
        for (name, slot) in [
            ("attempt-timeout-seconds", &mut registry.attempt_timeout_seconds),
            ("small-group", &mut registry.small_group),
        ] {
            if let Some(value) = attribute(name).and_then(|text| text.parse().ok()) {
                *slot = value;
            }
        }
        if let Some(value) = attribute("max-string").and_then(|text| text.parse::<usize>().ok()) {
            registry.max_string = value.max(1);
        }
        registry.semconv_version = attribute("semconv-version").unwrap_or_default();
        for item in client.named_iter("event") {
            let Some(name) = item
                .attribute("name")
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
            else {
                registry
                    .warnings
                    .push("telemetry client event without a name is ignored".into());
                continue;
            };
            let level_text = item.attribute("level").unwrap_or_default();
            let level = match Level::parse(&level_text) {
                Some(Level::Off) | None => {
                    registry.warnings.push(format!(
                        "telemetry client event {name} level [{level_text}] is not crash, error or interaction; the event is ignored"
                    ));
                    continue;
                }
                Some(level) => level,
            };
            let attributes: HashSet<String> = list(&item.attribute("attributes").unwrap_or_default(), ',')
                .map(str::to_string)
                .collect();
            let mut enums = HashMap::new();
            for entry in list(&item.attribute("enums").unwrap_or_default(), ';') {
                let Some((key, values)) = entry.split_once('=') else {
                    registry.warnings.push(format!(
                        "telemetry client event {name} enum [{entry}] is not name=value|value; it is ignored"
                    ));
                    continue;
                };
                let key = key.trim().to_string();
                if !attributes.contains(&key) {
                    registry.warnings.push(format!(
                        "telemetry client event {name} enum {key} is not one of its attributes"
                    ));
                }
                enums.insert(key, list(values, '|').map(str::to_string).collect());
            }
            let max_per_minute = item
                .attribute("max-per-minute")
                .and_then(|text| text.trim().parse::<u64>().ok())
                .filter(|max| *max > 0);
            if let Some(namespace) = name.split('.').next().filter(|first| *first != name) {
                registry.namespaces.insert(namespace.to_string());
            }
            registry.events.insert(
                name.clone(),
                Event {
                    name,
                    level,
                    attributes,
                    enums,
                    max_per_minute,
                },
            );
        }
        registry
    }

    /// The declared event `name`.
    #[must_use]
    pub fn event(&self, name: &str) -> Option<&Event> {
        self.events.get(name)
    }

    /// Whether `name` is in the namespace of a declared event, so a sender's record of it must be declared.
    #[must_use]
    pub fn in_namespace(&self, name: &str) -> bool {
        name.split('.')
            .next()
            .is_some_and(|first| first != name && self.namespaces.contains(first))
    }
}

/// The registry of the running conf, built again after a conf reload. Its `level` is the conf's as written; what a
/// sender may send now is [`ceiling`], which a live override changes.
pub fn registry(factory: &ExecutionContextFactory) -> Arc<Registry> {
    factory.conf_derived(|factory| {
        let registry = Registry::from_conf(&factory.conf_text());
        for warning in &registry.warnings {
            tracing::warn!("{warning}");
        }
        registry
    })
}

/// The instance's ceiling now: `telemetry/client@level`, `off` when it is not a level.
pub fn ceiling(factory: &ExecutionContextFactory) -> Level {
    Level::parse(&factory.conf_setting(CONF, "level")).unwrap_or(Level::Off)
}

/// A user's level: the ceiling, or the user's preference when it is a lower level and `user_may_lower` is on. A
/// preference above the ceiling, or not a level, leaves the ceiling: a user or a page can lower the level, never
/// raise it.
#[must_use]
pub fn lowered(ceiling: Level, preference: Option<&str>, user_may_lower: bool) -> Level {
    if !user_may_lower {
        return ceiling;
    }
    preference
        .and_then(Level::parse)
        .map_or(ceiling, |preferred| preferred.min(ceiling))
}

/// Whether a user's preference lowers their level (`telemetry/client@user-may-lower`).
pub fn user_may_lower(factory: &ExecutionContextFactory) -> bool {
    factory.conf_flag(CONF, "user-may-lower", true)
}

/// The signed-in user's level ([`lowered`] by their `telemetry.client.level` preference); `off` when the preference
/// cannot be read. The preference is read from the entity cache ([`crate::user::get_preference_cached`]), as this is asked
/// on every batch, search and export.
pub fn user_level(factory: &ExecutionContextFactory) -> Level {
    let ceiling = ceiling(factory);
    if ceiling == Level::Off {
        return Level::Off;
    }
    match crate::user::get_preference_cached(PREFERENCE) {
        Ok(preference) => lowered(ceiling, preference.as_deref(), user_may_lower(factory)),
        Err(error) => {
            tracing::warn!("the telemetry client level preference could not be read: {error}");
            Level::Off
        }
    }
}

/// Whether the signed-in user's preference is `off`, whatever the ceiling is: then nothing of their pages is taken,
/// browser tracing included. True when the preference cannot be read, and never with `user-may-lower` off.
pub fn turned_off(factory: &ExecutionContextFactory) -> bool {
    user_may_lower(factory)
        && match crate::user::get_preference_cached(PREFERENCE) {
            Ok(preference) => preference.as_deref().and_then(Level::parse) == Some(Level::Off),
            Err(error) => {
                tracing::warn!("the telemetry client level preference could not be read: {error}");
                true
            }
        }
}

/// Whether the signed-in user turned collection off themselves: their own preference is `off`, not a group's. An app then
/// asks for the records of its deletion token to be deleted; a level that an administrator lowered asks for nothing.
pub fn chose_off(factory: &ExecutionContextFactory) -> bool {
    user_may_lower(factory)
        && match crate::user::get_own_preference(PREFERENCE) {
            Ok(preference) => preference.as_deref().and_then(Level::parse) == Some(Level::Off),
            Err(error) => {
                tracing::warn!("the telemetry client level preference could not be read: {error}");
                false
            }
        }
}

/// The scope of the client events the server writes for a user's work ([`emit`]).
pub const SERVER_SCOPE: &str = "moqui.client.server";

/// The attributes of the server's own event `name` at `level`: the declared ones of `attributes` whose values pass
/// the same rules as a client's ([`admit_documents`]), with `otel.event.name`. `None` when the event is not declared
/// or its level is above `level`, so nothing is written.
#[must_use]
pub fn server_event(registry: &Registry, level: Level, name: &str, attributes: &[(&str, Value)]) -> Option<Document> {
    let event = registry.event(name)?;
    if event.level > level {
        return None;
    }
    let mut kept = Document::default();
    for (key, value) in attributes {
        let passes = event.attributes.contains(*key)
            && match event.enums.get(*key) {
                Some(values) => value.as_str().is_some_and(|value| values.contains(value)),
                None => attribute_passes(key, value, registry.max_string),
            };
        if passes {
            kept.insert((*key).to_string(), value.clone());
        }
    }
    kept.insert("otel.event.name".into(), Value::string(name));
    Some(kept)
}

/// Write the server's client event `name` for the signed-in user's work (docs/tools/Monitoring.md, Client events:
/// `moqui.form.validation`, `moqui.search`, `moqui.export`) as a log record with its event name, held to the
/// registry and to the user's level ([`server_event`]). Nothing is read or written with the ceiling `off`, with no
/// one signed in, for an event that is not declared, or in a request for a private path: what someone does there is no
/// event, whoever would tell of it.
pub fn emit(factory: &ExecutionContextFactory, name: &str, attributes: &[(&str, Value)]) {
    if ceiling(factory) == Level::Off || super::is_suppressed() {
        return;
    }
    if !matches!(crate::user::current_user_id(), Ok(Some(_))) {
        return;
    }
    let registry = registry(factory);
    if registry.event(name).is_none()
        || crate::web::current_request().is_some_and(|request| registry.private.matches(&request.path))
    {
        return;
    }
    let Some(kept) = server_event(&registry, user_level(factory), name, attributes) else {
        return;
    };
    let mut record = super::LogRecord::new(9, "INFO", "");
    record.scope_name = SERVER_SCOPE.into();
    record.attributes = kept;
    super::for_factory(factory).record_log(record);
}

/// The bucket of a search's result count for `moqui.search.results`: `0`, `1`, `2-10`, `11-100` or `>100`.
#[must_use]
pub fn results_bucket(total: u64) -> &'static str {
    match total {
        0 => "0",
        1 => "1",
        2..=10 => "2-10",
        11..=100 => "11-100",
        _ => ">100",
    }
}

/// What a sender is, and so how much of what it sends the registry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A signed-in page: every log record with an event name must be a declared event.
    Browser,
    /// An ingest key: only the events in the namespace of a declared one must be declared.
    Key,
    /// An ingest key marked for client events only: it sends declared events and attempts, and no other log record,
    /// span or metric.
    ClientKey,
}

/// Who sent a batch and what it may send.
pub struct Sender<'a> {
    /// The sender's level: the ceiling for an ingest key, the user's for a browser.
    pub level: Level,
    pub origin: Origin,
    /// The sender's key for the per-minute limits (the ingest key, or the user and visit).
    pub key: &'a str,
}

/// What [`admit_documents`] refused and dropped.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Admission {
    /// Records refused, by reason: `undeclared`, `level`, `rate`, `deleted`, `private`, and `failed` for a deletion request
    /// that was not carried out ([`carry_out`]).
    pub refused: BTreeMap<&'static str, u64>,
    /// Attributes (and event bodies) dropped from the records kept.
    pub attributes_dropped: u64,
    /// The deletion tokens whose deletion the batch asked for.
    pub deletions: Vec<String>,
}

impl Admission {
    /// The records refused, for every reason.
    #[must_use]
    pub fn refused_total(&self) -> u64 {
        self.refused.values().sum()
    }

    fn refuse(&mut self, reason: &'static str) -> bool {
        *self.refused.entry(reason).or_default() += 1;
        false
    }
}

/// Counts per sender, event and minute, for `max-per-minute`.
#[derive(Default)]
pub struct Rates(Mutex<HashMap<String, (i64, u64)>>);

impl Rates {
    /// Count one more of `key` this minute; whether it is within `max`.
    pub fn allow(&self, key: &str, max: u64, now_millis: i64) -> bool {
        let minute = now_millis.div_euclid(60_000);
        let mut entries = lock(&self.0);
        entries.retain(|_, (at, _)| *at == minute);
        if entries.len() >= MAX_RATES && !entries.contains_key(key) {
            return false;
        }
        let entry = entries.entry(key.to_string()).or_insert((minute, 0));
        entry.1 = entry.1.saturating_add(1);
        entry.1 <= max
    }
}

/// The deletion tokens refused, each until its time.
#[derive(Default)]
pub struct DeletionTokens {
    tokens: Mutex<HashMap<String, i64>>,
    loaded: AtomicBool,
}

impl DeletionTokens {
    /// Refuse `token` until `until`.
    pub fn deny(&self, token: &str, until: i64) {
        let mut tokens = lock(&self.tokens);
        if tokens.len() >= MAX_TOKENS && !tokens.contains_key(token) {
            let now = crate::user::now_millis();
            tokens.retain(|_, until| *until > now);
            if tokens.len() >= MAX_TOKENS {
                let oldest = tokens
                    .iter()
                    .min_by_key(|(_, until)| **until)
                    .map(|(key, _)| key.clone());
                if let Some(oldest) = oldest {
                    tokens.remove(&oldest);
                }
            }
        }
        let held = tokens.entry(token.to_string()).or_insert(until);
        *held = (*held).max(until);
    }

    /// Whether `token` is refused at `now`.
    pub fn denied(&self, token: &str, now: i64) -> bool {
        lock(&self.tokens).get(token).is_some_and(|until| *until > now)
    }
}

/// A deletion token's shape: 16 to 64 letters, digits and dashes.
pub(super) fn valid_token(token: &str) -> bool {
    (16..=64).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn text_of<'a>(document: &'a Document, key: &str) -> &'a str {
    document.get(key).and_then(Value::as_str).unwrap_or("")
}

fn attribute_text<'a>(document: &'a Document, key: &str) -> &'a str {
    match document.get("attributes") {
        Some(Value::Map(attributes)) => attributes.get(key).and_then(Value::as_str).unwrap_or(""),
        _ => "",
    }
}

/// The token a record carries, when it has one of the right shape: its own attribute, else its sender's resource
/// attribute, which the decoder copies to the record's root.
fn token_of(document: &Document) -> Option<String> {
    [attribute_text(document, DELETION_ID), text_of(document, DELETION_ID)]
        .into_iter()
        .find(|token| valid_token(token))
        .map(str::to_string)
}

/// Whether a kept attribute's value passes: a scalar, a text that [`super::rejected_value`] does not refuse, a number
/// of fewer than 9 digits.
fn value_passes(value: &Value, max_string: usize) -> bool {
    match value {
        Value::String(text) => super::rejected_value(text, max_string).is_none(),
        Value::Bool(_) => true,
        Value::I32(_) => true,
        Value::I64(number) => number.unsigned_abs() < 100_000_000,
        Value::F64(number) => number.is_finite() && number.abs() < 100_000_000.0,
        _ => false,
    }
}

/// Whether `text` is shaped as the name of a part of an app: letters, digits and `_ $ # . : / -`, from a letter or `_`, with
/// fewer than 5 digits in all, so an id, a random token or words that somebody wrote are none.
fn coded_name(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_$#.:/-".contains(&byte))
        && text.bytes().filter(u8::is_ascii_digit).count() < 5
}

/// [`value_passes`] for the attribute `key`, with [`coded_name`] for one that names a part of an app.
fn attribute_passes(key: &str, value: &Value, max_string: usize) -> bool {
    value_passes(value, max_string) && (!CODED.contains(&key) || value.as_str().is_some_and(coded_name))
}

/// Keep the attributes `keep` admits, and drop the root copies of those dropped (flatten_attributes copies a mapped
/// attribute to the root). Answers the attributes dropped.
fn filter_attributes(document: &mut Document, keep: impl Fn(&str, &Value) -> Option<bool>) -> u64 {
    let Some(Value::Map(attributes)) = document.get_mut("attributes") else {
        return 0;
    };
    let mut removed = Vec::new();
    let mut dropped = 0;
    attributes.retain(|key, value| match keep(key, value) {
        Some(true) => true,
        // a key left out without counting it (the event name's fallback attribute, the page of a record not kept with it)
        None => {
            removed.push((key.clone(), value.clone()));
            false
        }
        Some(false) => {
            dropped += 1;
            removed.push((key.clone(), value.clone()));
            false
        }
    });
    for (key, value) in removed {
        let from_resource = match document.get("resource") {
            Some(Value::Map(resource)) => resource.get(&key) == Some(&value),
            _ => false,
        };
        if !from_resource && document.get(&key) == Some(&value) {
            document.shift_remove(&key);
        }
    }
    dropped
}

/// Hold a decoded batch of `index` (`otel_logs`, `otel_spans`) to the registry for `sender`: refused records are
/// removed from `documents`, and the attributes of those kept are filtered. `denied` answers whether a deletion token
/// is refused now. Pure but for `rates`, so the rules are tested apart from the factory.
pub fn admit_documents(
    registry: &Registry,
    index: &str,
    documents: &mut Vec<Document>,
    sender: &Sender<'_>,
    rates: &Rates,
    denied: &dyn Fn(&str) -> bool,
    now: i64,
) -> Admission {
    let mut admission = Admission::default();
    let denied_token = |document: &Document| token_of(document).as_deref().is_some_and(denied);
    match index {
        crate::search::telemetry::LOGS => {
            // the batch's deletion requests first: those taken refuse its other records with the same token too
            let (mut requests, others): (Vec<_>, Vec<_>) = documents
                .drain(..)
                .partition(|document| text_of(document, "event_name") == DELETION_REQUEST);
            let mut requested = Vec::new();
            requests.retain_mut(|document| {
                let token = token_of(document);
                let taken = admit_log(registry, document, sender, rates, denied, &[], now, &mut admission);
                if let Some(token) = token.filter(|token| taken && !requested.contains(token)) {
                    requested.push(token);
                }
                taken
            });
            admission.deletions.clone_from(&requested);
            let mut kept = requests;
            for mut document in others {
                if admit_log(
                    registry,
                    &mut document,
                    sender,
                    rates,
                    denied,
                    &requested,
                    now,
                    &mut admission,
                ) {
                    kept.push(document);
                }
            }
            *documents = kept;
        }
        crate::search::telemetry::SPANS => {
            let mut kept = Vec::with_capacity(documents.len());
            for mut document in documents.drain(..) {
                let admitted = if denied_token(&document) {
                    admission.refuse("deleted")
                } else if text_of(&document, "name") == ATTEMPT {
                    admit_attempt(registry, &mut document, sender, &mut admission)
                } else {
                    sender.origin != Origin::ClientKey || admission.refuse("undeclared")
                };
                if admitted {
                    kept.push(document);
                }
            }
            *documents = kept;
        }
        // no metric is a client event
        _ if sender.origin == Origin::ClientKey => {
            for _ in documents.drain(..) {
                admission.refuse("undeclared");
            }
        }
        _ => {}
    }
    admission
}

/// Whether an attribute or the body of a record names a private path. Asked before anything is dropped from it.
fn names_private(registry: &Registry, document: &Document) -> bool {
    ["attributes", "body"].iter().any(|part| {
        document
            .get(*part)
            .is_some_and(|value| registry.private.named_in(value))
    })
}

#[allow(clippy::too_many_arguments)]
fn admit_log(
    registry: &Registry,
    document: &mut Document,
    sender: &Sender<'_>,
    rates: &Rates,
    denied: &dyn Fn(&str) -> bool,
    requested: &[String],
    now: i64,
    admission: &mut Admission,
) -> bool {
    let name = text_of(document, "event_name").to_string();
    let token = token_of(document);
    let deleted = token
        .as_deref()
        .is_some_and(|id| denied(id) || requested.iter().any(|asked| asked == id));
    if deleted && name != DELETION_REQUEST {
        return admission.refuse("deleted");
    }
    if name.is_empty() {
        return sender.origin != Origin::ClientKey || admission.refuse("undeclared");
    }
    let Some(event) = registry.event(&name) else {
        if sender.origin != Origin::Key || registry.in_namespace(&name) {
            return admission.refuse("undeclared");
        }
        return true;
    };
    if name == DELETION_REQUEST {
        // a deletion request is taken at any level: a client sends it as it turns collection off
        if token.is_none() {
            return admission.refuse("undeclared");
        }
        let max = if sender.origin == Origin::Browser {
            SESSION_DELETIONS
        } else {
            KEY_DELETIONS
        };
        if !rates.allow(&format!("{}\n{name}", sender.key), max, now) {
            return admission.refuse("rate");
        }
        admission.attributes_dropped += filter_attributes(document, |name, _| {
            if name == "otel.event.name" {
                None
            } else {
                Some(name == DELETION_ID)
            }
        });
        document.insert("body".into(), Value::Null);
        return true;
    }
    let names_no_page =
        sender.origin == Origin::Browser && name == ABANDON && attribute_text(document, SCREEN_PATH).is_empty();
    if names_no_page || names_private(registry, document) {
        return admission.refuse("private");
    }
    if event.level > sender.level {
        return admission.refuse("level");
    }
    if let Some(max) = event.max_per_minute {
        if !rates.allow(&format!("{}\n{name}", sender.key), max, now) {
            return admission.refuse("rate");
        }
    }
    admission.attributes_dropped += filter_attributes(document, |key, value| {
        if key == "otel.event.name" {
            return None;
        }
        if key == DELETION_ID {
            return Some(value.as_str().is_some_and(valid_token));
        }
        if !event.attributes.contains(key) {
            // the page was sent to be judged by, not to be kept
            return if key == SCREEN_PATH { None } else { Some(false) };
        }
        if let Some(values) = event.enums.get(key) {
            return Some(value.as_str().is_some_and(|value| values.contains(value)));
        }
        Some(attribute_passes(key, value, registry.max_string))
    });
    // an event says what it says in its attributes: it has no body
    let bodiless = match document.get("body") {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(_) => false,
    };
    if !bodiless {
        document.insert("body".into(), Value::Null);
        admission.attributes_dropped += 1;
    }
    true
}

fn admit_attempt(registry: &Registry, document: &mut Document, sender: &Sender<'_>, admission: &mut Admission) -> bool {
    let names_no_page = sender.origin == Origin::Browser && attribute_text(document, SCREEN_PATH).is_empty();
    if names_no_page || names_private(registry, document) {
        return admission.refuse("private");
    }
    // a failed attempt is an error; the others are interactions
    let needs = match attribute_text(document, "moqui.attempt.outcome") {
        "failed" | "timeout" => Level::Error,
        _ => Level::Interaction,
    };
    if needs > sender.level {
        return admission.refuse("level");
    }
    let session_id = registry.session_id;
    admission.attributes_dropped += filter_attributes(document, |key, value| {
        if key == DELETION_ID {
            return Some(value.as_str().is_some_and(valid_token));
        }
        if key == "session.id" {
            return Some(session_id && value.as_str().is_some_and(valid_token));
        }
        if key == SCREEN_PATH {
            return None;
        }
        let Some((_, number)) = ATTEMPT_ATTRIBUTES.iter().find(|(name, _)| *name == key) else {
            return Some(false);
        };
        if key == "moqui.attempt.outcome" {
            return Some(value.as_str().is_some_and(|value| OUTCOMES.contains(&value)));
        }
        let typed = if *number {
            matches!(value, Value::I32(_) | Value::I64(_) | Value::F64(_))
        } else {
            matches!(value, Value::String(_))
        };
        Some(typed && attribute_passes(key, value, registry.max_string))
    });
    // an attempt says what it says in its attributes: no span event, no exception and no status text
    if matches!(document.get("events"), Some(Value::List(events)) if !events.is_empty()) {
        document.insert("events".into(), Value::List(Vec::new()));
        admission.attributes_dropped += 1;
    }
    for key in ["exception.type", "exception.message", "exception.stacktrace"] {
        document.shift_remove(key);
    }
    true
}

/// Refusal counts since start, for `/metrics`.
#[derive(Default)]
pub struct Counters {
    undeclared: AtomicU64,
    level: AtomicU64,
    rate: AtomicU64,
    deleted: AtomicU64,
    private: AtomicU64,
    failed: AtomicU64,
    attributes_dropped: AtomicU64,
    deletions: AtomicU64,
}

impl Counters {
    /// `count` records refused as `undeclared` that no batch carried: what a key for client events sent to another path.
    fn refuse_undeclared(&self, count: u64) {
        self.undeclared.fetch_add(count, Ordering::Relaxed);
    }

    fn add(&self, admission: &Admission) {
        for (reason, count) in &admission.refused {
            let counter = match *reason {
                "undeclared" => &self.undeclared,
                "level" => &self.level,
                "rate" => &self.rate,
                "private" => &self.private,
                "failed" => &self.failed,
                _ => &self.deleted,
            };
            counter.fetch_add(*count, Ordering::Relaxed);
        }
        self.attributes_dropped
            .fetch_add(admission.attributes_dropped, Ordering::Relaxed);
        self.deletions
            .fetch_add(admission.deletions.len() as u64, Ordering::Relaxed);
    }

    fn refused(&self) -> [(&'static str, u64); 6] {
        [
            ("undeclared", self.undeclared.load(Ordering::Relaxed)),
            ("level", self.level.load(Ordering::Relaxed)),
            ("rate", self.rate.load(Ordering::Relaxed)),
            ("deleted", self.deleted.load(Ordering::Relaxed)),
            ("private", self.private.load(Ordering::Relaxed)),
            ("failed", self.failed.load(Ordering::Relaxed)),
        ]
    }
}

/// Count what was refused of a browser for a private path before [`admit`] saw it: other spans and logs, and replay chunks.
pub fn note_private(factory: &ExecutionContextFactory, count: u64) {
    if count > 0 {
        factory
            .extension(|_| Counters::default())
            .private
            .fetch_add(count, Ordering::Relaxed);
    }
}

/// Count an annotation or a report that an ingest key for client events only sent, as `undeclared`.
pub fn note_undeclared(factory: &ExecutionContextFactory) {
    factory.extension(|_| Counters::default()).refuse_undeclared(1);
}

/// The client refusal counts as `/metrics` lines: `client_events_refused{reason="..."}`, `client_attributes_dropped`
/// and `client_deletion_requests`, or in the Prometheus form `moqui_client_events_refused_total{reason="..."}` and
/// the others with `moqui_` and `_total`.
pub fn metrics_text(factory: &ExecutionContextFactory, prometheus: bool) -> String {
    use std::fmt::Write as _;
    let counters = factory.extension(|_| Counters::default());
    let (prefix, suffix) = if prometheus { ("moqui_", "_total") } else { ("", "") };
    let mut text = String::new();
    if prometheus {
        let _ = writeln!(text, "# TYPE {prefix}client_events_refused{suffix} counter");
    }
    for (reason, count) in counters.refused() {
        let _ = writeln!(
            text,
            "{prefix}client_events_refused{suffix}{{reason=\"{reason}\"}} {count}"
        );
    }
    for (name, count) in [
        (
            "client_attributes_dropped",
            counters.attributes_dropped.load(Ordering::Relaxed),
        ),
        ("client_deletion_requests", counters.deletions.load(Ordering::Relaxed)),
    ] {
        if prometheus {
            let _ = writeln!(text, "# TYPE {prefix}{name}{suffix} counter");
        }
        let _ = writeln!(text, "{prefix}{name}{suffix} {count}");
    }
    text
}

/// Where deleted records are deleted from and deletion requests are read back: the search facade, or a test's store.
pub trait Store {
    /// Delete the records of `index` that match `filter`; answers how many.
    fn delete(&self, index: &str, filter: &Query) -> Result<u64, Error>;
    /// The deletion requests stored since `since`, for the tokens a restarted server still refuses.
    fn deletion_requests(&self, since: i64) -> Result<Vec<Document>, Error>;
}

struct Search(Arc<crate::search::SearchFacade>);

impl Store for Search {
    fn delete(&self, index: &str, filter: &Query) -> Result<u64, Error> {
        let started = std::time::Instant::now();
        // what was written last is found too, where the store shows a write only after a while
        self.0.refresh(index)?;
        let deleted = self.0.delete_matching_in_batches(
            &crate::search::Target::Index(index.to_string()),
            filter,
            DELETE_BATCH,
            DELETE_BUDGET,
        )?;
        if started.elapsed() >= DELETE_BUDGET {
            return Err(Error::new(format!(
                "{deleted} records were deleted in the time a deletion has, and others may be left"
            )));
        }
        Ok(deleted)
    }

    fn deletion_requests(&self, since: i64) -> Result<Vec<Document>, Error> {
        let mut request = crate::search::SearchRequest::new(Query::all(vec![
            Query::eq("event_name", Value::string(DELETION_REQUEST)),
            Query::range("timestamp", Some(Value::I64(since)), None),
        ]));
        request.limit = 10_000;
        Ok(self
            .0
            .search(
                &crate::search::Target::Index(crate::search::telemetry::LOGS.to_string()),
                &request,
            )?
            .hits
            .into_iter()
            .map(|hit| hit.body)
            .collect())
    }
}

/// Delete what the `asked` tokens were sent with in the retention window: their log records but the deletion requests
/// themselves, and their spans. Each index is tried; answers the records deleted.
///
/// # Errors
///
/// Returns the last failure of an index.
pub fn delete_tokens(store: &dyn Store, asked: &[String], now: i64) -> Result<u64, Error> {
    let since = now.saturating_sub(TOKEN_DAYS.saturating_mul(DAY));
    let mut deleted = 0;
    let mut failed = None;
    for (index, time, filters) in [
        (
            crate::search::telemetry::LOGS,
            "timestamp",
            vec![Query::exclude(Query::eq("event_name", Value::string(DELETION_REQUEST)))],
        ),
        (crate::search::telemetry::SPANS, "start", Vec::new()),
    ] {
        let mut all = vec![
            Query::is_in(DELETION_ID, asked.iter().map(Value::string).collect()),
            Query::range(time, Some(Value::I64(since)), None),
        ];
        all.extend(filters);
        match store.delete(index, &Query::all(all)) {
            Ok(count) => deleted += count,
            Err(error) => {
                tracing::error!(index, "client telemetry deletion failed: {error}");
                failed = Some(error);
            }
        }
    }
    failed.map_or(Ok(deleted), Err)
}

/// Delete what the pages of `user_id` sent, with the events the server wrote of their work, in whatever browser that was:
/// the log records and spans under [`super::browser::SOURCE`], the server's client events ([`SERVER_SCOPE`]) and the
/// session replays. The server's own logs and spans of their requests stay, and so does what an app sent with an ingest
/// key, which carries no user (its deletion token deletes it). Each index is tried, in batches; answers the records
/// deleted.
///
/// # Errors
///
/// Returns the last failure of an index.
pub fn delete_person(store: &dyn Store, user_id: &str) -> Result<u64, Error> {
    if user_id.is_empty() {
        return Err(Error::new("a deletion of client telemetry names a user"));
    }
    let from_page = || Query::eq("source.id", Value::string(super::browser::SOURCE));
    let mut deleted = 0;
    let mut failed = None;
    for (index, filter) in [
        (
            crate::search::telemetry::LOGS,
            Some(Query::all(vec![
                Query::any(vec![from_page(), Query::eq("scope_name", Value::string(SERVER_SCOPE))]),
                // a request of a token's stays, so that a server started again still refuses the token
                Query::exclude(Query::eq("event_name", Value::string(DELETION_REQUEST))),
            ])),
        ),
        (crate::search::telemetry::SPANS, Some(from_page())),
        (crate::search::telemetry::REPLAYS, None),
    ] {
        let mut all = vec![Query::eq("user.id", Value::string(user_id))];
        all.extend(filter);
        match store.delete(index, &Query::all(all)) {
            Ok(count) => deleted += count,
            Err(error) => {
                tracing::error!(index, "deletion of a user's client telemetry failed: {error}");
                failed = Some(error);
            }
        }
    }
    failed.map_or(Ok(deleted), Err)
}

/// [`delete_person`] in the installed search, after the records already taken are written; nothing with no search.
///
/// # Errors
///
/// Returns an error when the records waiting could not be written first, or an index was not deleted from.
pub fn delete_person_now(factory: &ExecutionContextFactory, user_id: &str) -> Result<u64, Error> {
    let Some(store) = crate::search::installed(factory).map(Search) else {
        return Ok(0);
    };
    let written = super::for_factory(factory).flush_complete();
    let _suppressed = super::suppress();
    let deleted = delete_person(&store, user_id)?;
    if !written {
        return Err(Error::new("the records waiting to be written were not all written"));
    }
    Ok(deleted)
}

/// Delete what the tokens of `admission` were sent with. When not all of it could be deleted, the requests are taken out of
/// `documents` and refused (reason `failed`), so the answer to the batch has the sender ask again: a phone's records can be
/// deleted by nothing but their token.
fn carry_out(store: Option<&dyn Store>, documents: &mut Vec<Document>, admission: &mut Admission, now: i64) {
    let done = store
        .ok_or_else(|| Error::new("no search is installed"))
        .and_then(|store| delete_tokens(store, &admission.deletions, now));
    if let Err(error) = done {
        tracing::error!("client telemetry deletion request not carried out: {error}");
        documents.retain(|document| text_of(document, "event_name") != DELETION_REQUEST || admission.refuse("failed"));
    }
}

/// Refuse again the tokens of the deletion requests a store holds from the last seven days, once per process.
fn load_tokens(tokens: &DeletionTokens, store: &dyn Store, now: i64) {
    if tokens.loaded.swap(true, Ordering::AcqRel) {
        return;
    }
    match store.deletion_requests(now.saturating_sub(TOKEN_DAYS * DAY)) {
        Ok(requests) => {
            for request in requests {
                let at = match request.get("timestamp") {
                    Some(Value::I64(at)) => *at,
                    Some(Value::I32(at)) => i64::from(*at),
                    _ => now,
                };
                if let Some(token) = token_of(&request) {
                    tokens.deny(&token, at.saturating_add(TOKEN_DAYS * DAY));
                }
            }
        }
        Err(error) => {
            tokens.loaded.store(false, Ordering::Release);
            tracing::warn!("the client telemetry deletion requests could not be read: {error}");
        }
    }
}

/// [`admit_documents`] for a received batch, with the factory's registry, limits and deletion tokens: carries out the
/// batch's deletion requests and counts what was refused and dropped. Answers the records refused.
pub fn admit(
    factory: &ExecutionContextFactory,
    index: &str,
    documents: &mut Vec<Document>,
    sender: &Sender<'_>,
) -> u64 {
    let held = matches!(index, crate::search::telemetry::LOGS | crate::search::telemetry::SPANS)
        || sender.origin == Origin::ClientKey;
    if !held || documents.is_empty() {
        return 0;
    }
    let registry = registry(factory);
    let tokens = factory.extension(|_| DeletionTokens::default());
    let store = crate::search::installed(factory).map(Search);
    let now = crate::user::now_millis();
    if let Some(store) = &store {
        load_tokens(&tokens, store, now);
    }
    let rates = factory.extension(|_| Rates::default());
    let mut admission = admit_documents(
        &registry,
        index,
        documents,
        sender,
        &rates,
        &|token| tokens.denied(token, now),
        now,
    );
    for token in &admission.deletions {
        tokens.deny(token, now.saturating_add(TOKEN_DAYS * DAY));
    }
    if !admission.deletions.is_empty() {
        let _suppressed = super::suppress();
        let store = store.as_ref().map(|store| store as &dyn Store);
        carry_out(store, documents, &mut admission, now);
    }
    factory.extension(|_| Counters::default()).add(&admission);
    admission.refused_total()
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
