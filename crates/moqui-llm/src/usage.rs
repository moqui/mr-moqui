/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! Usage and cost (plan 4.2, 4.19): one `LlmCall` row per provider request ([`record_call`]), with its content only
//! when `content-log` is on and redacted ([`redact`]); the daily rollup into `LlmUsageDaily` ([`rollup_day`]); the
//! clearing of old content ([`clean_call_content`]); and the quota check before a run and each step ([`check_quota`]).
//!
//! Days are in the server's time zone. A quota counts today's calls from `LlmCall` itself, so it does not wait for the
//! rollup; a monthly quota adds the earlier days of the month from `LlmUsageDaily`. One check reads each distinct
//! scope's calls once, as one row of totals the database sums (the `LlmCallSummary` view; plans/archive/High-Level-Review.md
//! HL-012), and so the reservations and the month's earlier days.
//!
//! A call is admitted ([`admit`]) under a lock row per user and per API client (`NamedLock`, scope `LlmQuota`), which
//! checks the quotas with what the call may use at most and writes that as an `LlmQuotaReservation` in the same short
//! transaction: a total is the finished calls plus the open reservations, so concurrent calls of one user, on any
//! node, cannot all pass against the same total (plans/archive/High-Level-Review.md HL-012, HL-030). The reservation goes when
//! the call's row is written ([`Reservation`] dropped), or stops counting at its `expireDate` when a node stopped
//! mid-call. No transaction is open across the call itself.
//!
//! Requests per minute (an `LlmQuota`'s or an `LlmApiClient`'s `requestsPerMinute`) are counted per node in memory, in a
//! sliding minute ([`take_request`]): a cluster of `n` nodes lets up to `n` times the limit through. So are the calls
//! in flight against an endpoint's `max-concurrent` and a model's `max-concurrency` (`provider::Slot`): each node
//! allows that many, so `n` nodes give a one-slot server up to `n` calls at once.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use rust_decimal::Decimal;

use super::conf::{ContentLogConf, LimitsConf, Prices};
use super::registry::Target;
use super::{decimal_of, int_of, text_of};
use moqui_core::entity::EntityFacade;

pub(crate) const LLM_CALL: &str = "moqui.llm.LlmCall";
const LLM_USAGE_DAILY: &str = "moqui.llm.LlmUsageDaily";
const LLM_QUOTA: &str = "moqui.llm.LlmQuota";
pub(crate) const LLM_QUOTA_RESERVATION: &str = "moqui.llm.LlmQuotaReservation";
/// The `moqui.server.NamedLock` scope of the admission lock rows (`user:<userId>`, `client:<clientId>`), the one scope the
/// read fence and a sim allow (`fence::ALLOWED_LOCK_SCOPES`, `cache::SIM_PRODUCTION_LOCK_SCOPES`).
const LLM_QUOTA_SCOPE: &str = "LlmQuota";
/// `LlmCall` summed: a find of only its totals reads one row (plans/archive/High-Level-Review.md HL-012).
const LLM_CALL_SUMMARY: &str = "moqui.llm.LlmCallSummary";
/// `LlmUsageDaily` summed.
const LLM_USAGE_SUMMARY: &str = "moqui.llm.LlmUsageSummary";
/// `LlmQuotaReservation` summed.
const LLM_QUOTA_RESERVATION_SUMMARY: &str = "moqui.llm.LlmQuotaReservationSummary";
/// The totals `LlmCallSummary` and `LlmUsageSummary` both give, by the same names. On `LlmUsageSummary`
/// `currencyUomId` is grouped by, so its read gives a row for each currency (in practice one).
const SUMMARY_FIELDS: [&str; 9] = [
    "callCount",
    "errorCount",
    "inputTokens",
    "cachedInputTokens",
    "cacheWriteTokens",
    "outputTokens",
    "reasoningTokens",
    "cost",
    "currencyUomId",
];

/// The user of a call that has none, in `LlmUsageDaily`.
pub const NO_USER: &str = "_NA_";

/// The tokens of one provider call, normalized across the protocols: `input` is the whole prompt, of which
/// `cached_input` was read from the provider's cache and `cache_write` written to it, of which `cache_write_1h` was
/// written to be kept an hour (Anthropic's 1-hour cache) and `cache_write_12h` twelve hours (OpenAI's); `reasoning` is
/// the part of `output` spent reasoning.
/// (Anthropic reports cache reads and writes beside its input tokens; its decoder adds them in.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Usage {
    pub input: u64,
    pub cached_input: u64,
    pub cache_write: u64,
    pub cache_write_1h: u64,
    pub cache_write_12h: u64,
    pub output: u64,
    pub reasoning: u64,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }

    /// The tokens a token quota counts: the prompt read from the provider's cache as a tenth (as its price is, about),
    /// the rest of the prompt and the output whole. A conversation's prefix is read from the cache on every step, so
    /// counting it whole would spend a day's quota on what costs little.
    pub fn quota_tokens(&self) -> u64 {
        let cached = self.cached_input.min(self.input);
        (self.input - cached)
            .saturating_add(cached.div_ceil(10))
            .saturating_add(self.output)
    }

    pub fn is_zero(&self) -> bool {
        *self == Usage::default()
    }

    pub fn add(&mut self, other: &Usage) {
        self.input = self.input.saturating_add(other.input);
        self.cached_input = self.cached_input.saturating_add(other.cached_input);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.cache_write_1h = self.cache_write_1h.saturating_add(other.cache_write_1h);
        self.cache_write_12h = self.cache_write_12h.saturating_add(other.cache_write_12h);
        self.output = self.output.saturating_add(other.output);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
    }
}

/// The cost of `usage` at `prices` (per million tokens): the input that was neither read from nor written to the cache
/// at the input price, cache reads and writes at theirs (the input price when they have none), except that a write kept
/// an hour costs twice the input price (Anthropic's) and one kept twelve hours 2.5 times (OpenAI's), and the output at
/// the output price. `None` when the model has no prices.
pub fn cost(prices: &Prices, usage: &Usage) -> Option<Decimal> {
    if prices.is_unknown() {
        return None;
    }
    let input = prices.input.unwrap_or_default();
    let cached = prices.cached_input.unwrap_or(input);
    let write = prices.cache_write.unwrap_or(input);
    let output = prices.output.unwrap_or_default();
    let plain = usage
        .input
        .saturating_sub(usage.cached_input)
        .saturating_sub(usage.cache_write);
    let write_1h = usage.cache_write_1h.min(usage.cache_write);
    let write_12h = usage.cache_write_12h.min(usage.cache_write - write_1h);
    let tokens = |count: u64, price: Decimal| Decimal::from(count).checked_mul(price).unwrap_or_default();
    let total = tokens(plain, input)
        + tokens(usage.cached_input, cached)
        + tokens(usage.cache_write - write_1h - write_12h, write)
        + tokens(write_1h, input.saturating_mul(Decimal::TWO))
        + tokens(write_12h, input.saturating_mul(Decimal::new(25, 1)))
        + tokens(usage.output, output);
    Some((total / Decimal::from(1_000_000)).round_dp(8).normalize())
}

/// What a call was made for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallSource {
    #[default]
    Agent,
    Gateway,
    /// `ec.llm` and the AI tasks of app code.
    Api,
    Probe,
    Embed,
    /// `test#Endpoint`.
    Test,
}

impl CallSource {
    pub const ALL: [CallSource; 6] = [
        CallSource::Agent,
        CallSource::Gateway,
        CallSource::Api,
        CallSource::Probe,
        CallSource::Embed,
        CallSource::Test,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.as_str() == text)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CallSource::Agent => "agent",
            CallSource::Gateway => "gateway",
            CallSource::Api => "api",
            CallSource::Probe => "probe",
            CallSource::Embed => "embed",
            CallSource::Test => "test",
        }
    }
}

/// One provider request (one attempt) and how it went, for [`record_call`]. [`CallRecord::new`] fills in the target;
/// the provider code sets the timing, the status, the finish, the usage and, for the content log, the bodies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallRecord {
    pub helper_id: Option<String>,
    pub helper_queue: Option<u32>,
    pub run_id: Option<String>,
    pub step_seq: Option<i64>,
    pub user_id: Option<String>,
    pub feature: Option<String>,
    pub model_id: String,
    pub endpoint_id: String,
    /// The model's name at its provider; on the built-in engine, the model the call opened (a family's variant,
    /// plans/archive/ML-Helper.md H-6: [`CallRecord::opened`]).
    pub provider_model: String,
    pub protocol: String,
    pub source: CallSource,
    pub client_id: Option<String>,
    /// Milliseconds since the epoch.
    pub start_millis: i64,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub http_status: Option<u16>,
    /// The finish as the provider module names it (stop, tool_calls, length, content_filter, ...).
    pub finish: Option<String>,
    /// The error class (rate_limited, overloaded, server, timeout, network, auth, bad_request, quota, ...).
    pub error_class: Option<String>,
    pub error_text: Option<String>,
    /// 1 for the first try.
    pub attempt: u32,
    pub usage: Usage,
    /// The request body sent; kept only with content logging, redacted.
    pub request_json: Option<String>,
    /// The response (or the decoded events), kept only with content logging, redacted.
    pub response_json: Option<String>,
    /// The usage is the gateway's estimate (a stream cut before its usage came), not the provider's count.
    pub usage_estimated: bool,
    /// The paired node whose item the call was made for (`moqui_core::edge::owner`); none for this server's own.
    pub paired_node_id: Option<String>,
}

impl CallRecord {
    /// A call to `target` starting now.
    pub fn new(source: CallSource, target: &Target) -> Self {
        Self {
            feature: target.feature.clone(),
            model_id: target.model.id.clone(),
            endpoint_id: target.endpoint.id.clone(),
            helper_id: target.endpoint.helper_id.clone(),
            helper_queue: target.endpoint.helper_queue,
            provider_model: target.model.name.clone(),
            protocol: target.endpoint.protocol.as_str().to_string(),
            source,
            start_millis: jiff::Timestamp::now().as_millisecond(),
            attempt: 1,
            paired_node_id: moqui_core::edge::owner::scoped().and_then(|owner| owner.node().map(str::to_string)),
            ..Self::default()
        }
    }

    /// The call opened `opened` (a family's variant on the built-in engine, [`crate::local::Opened`]): the row names it.
    pub fn opened(&mut self, opened: &crate::local::Opened) {
        if let Some(model) = opened.model() {
            self.provider_model = model;
        }
    }
}

/// Write `call` as an `LlmCall` row, with its cost from `prices`, in a transaction of its own, so the caller's
/// rolling back does not lose what a call used. The content goes in only when `content_log` is enabled, redacted
/// unless it says not to. Out: the `callId`.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn record_call(
    facade: &EntityFacade,
    content_log: &ContentLogConf,
    prices: &Prices,
    call: &CallRecord,
) -> Result<String, Error> {
    // the framework's own bookkeeping: written for any user, not by the user's entity permissions
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    facade
        .transactions_for(LLM_CALL)?
        .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            write_call(facade, content_log, prices, call)
        })
}

fn write_call(
    facade: &EntityFacade,
    content_log: &ContentLogConf,
    prices: &Prices,
    call: &CallRecord,
) -> Result<String, Error> {
    let mut row = facade.make_value(LLM_CALL)?;
    row.set_sequenced_id_primary(facade)?;
    let call_id = text_of(&row, "callId").unwrap_or_default();
    let text = |value: &Option<String>| value.as_ref().map_or(Value::Null, Value::string);
    let count = |value: u64| Value::I64(i64::try_from(value).unwrap_or(i64::MAX));
    row.set("agentRunId", text(&call.run_id));
    row.set("stepSeq", call.step_seq.map_or(Value::Null, Value::I64));
    row.set("userId", text(&call.user_id));
    row.set("featureId", text(&call.feature));
    row.set("modelId", Value::string(&call.model_id));
    row.set("llmEndpointId", Value::string(&call.endpoint_id));
    if call.helper_id.is_some() {
        row.set("helperId", text(&call.helper_id));
        row.set(
            "helperQueue",
            call.helper_queue.map_or(Value::Null, |n| Value::I64(i64::from(n))),
        );
    }
    row.set("providerModel", Value::string(&call.provider_model));
    row.set("protocol", Value::string(&call.protocol));
    row.set("source", Value::string(call.source.as_str()));
    row.set("clientId", text(&call.client_id));
    row.set("pairedNodeId", text(&call.paired_node_id));
    row.set("startDate", moqui_core::user::stamp_value(call.start_millis));
    row.set("firstTokenMs", call.first_token_ms.map_or(Value::Null, Value::I64));
    row.set("durationMs", Value::I64(call.duration_ms));
    row.set(
        "httpStatus",
        call.http_status
            .map_or(Value::Null, |status| Value::I64(i64::from(status))),
    );
    row.set("finishReason", text(&call.finish));
    // Stored null when blank: `LlmCallSummary` counts the calls whose errorClass is not null as errors.
    row.set(
        "errorClass",
        call.error_class
            .as_deref()
            .map(str::trim)
            .filter(|class| !class.is_empty())
            .map_or(Value::Null, Value::string),
    );
    // what a provider says of a call may quote it, so the words of a private conversation are in neither
    let run_id = call.run_id.clone().or_else(crate::run::model::context_run);
    let private = run_id.is_some_and(|run_id| crate::private::run_is_private(facade, &run_id));
    row.set(
        "errorText",
        call.error_text
            .as_ref()
            .filter(|_| !private)
            .map_or(Value::Null, |error| {
                Value::string(redact(error, &content_log.redact_keys))
            }),
    );
    row.set("attempt", Value::I64(i64::from(call.attempt)));
    row.set("inputTokens", count(call.usage.input));
    row.set("cachedInputTokens", count(call.usage.cached_input));
    row.set("cacheWriteTokens", count(call.usage.cache_write));
    row.set("outputTokens", count(call.usage.output));
    row.set("reasoningTokens", count(call.usage.reasoning));
    if call.usage_estimated {
        row.set("usageEstimated", Value::string("Y"));
    }
    if let Some(cost) = cost(prices, &call.usage) {
        row.set("cost", Value::Decimal(cost));
        row.set("currencyUomId", Value::string(&prices.currency));
    }
    if content_log.enabled && !private {
        let keep = |body: &Option<String>| match body {
            None => Value::Null,
            Some(body) if content_log.redact => Value::string(redact(body, &content_log.redact_keys)),
            Some(body) => Value::string(body),
        };
        row.set("requestJson", keep(&call.request_json));
        row.set("responseJson", keep(&call.response_json));
    }
    row.create(facade)?;
    Ok(call_id)
}

/// The JSON keys whose values are always redacted, compared without case, `-` or `_`.
const SECRET_KEYS: [&str; 17] = [
    "apikey",
    "xapikey",
    "authorization",
    "proxyauthorization",
    "password",
    "passwd",
    "secret",
    "clientsecret",
    "token",
    "accesstoken",
    "refreshtoken",
    "idtoken",
    "sessiontoken",
    "bearer",
    "cookie",
    "setcookie",
    "privatekey",
];

pub(crate) const REDACTED: &str = "[redacted]";

fn normalized_key(key: &str) -> String {
    key.chars()
        .filter(|ch| *ch != '-' && *ch != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a word names a secret: one of the keys redacted in JSON, or one that ends with it (`GITHUB_TOKEN`).
pub(crate) fn secret_name(name: &str, extra_keys: &[String]) -> bool {
    let name = normalized_key(name);
    SECRET_KEYS.iter().any(|key| name.ends_with(key)) || extra_keys.iter().any(|key| normalized_key(key) == name)
}

/// `text` with secrets replaced by `[redacted]`: in JSON, the values of secret-looking keys (`api_key`, `authorization`,
/// `password`, `token` and the like, not `max_tokens`) and of `extra_keys`; in every string, token-shaped words (`sk-…`,
/// `Bearer …`, GitHub and Slack tokens, AWS access key ids, JWTs). Text that is not JSON gets the word check only.
pub fn redact(text: &str, extra_keys: &[String]) -> String {
    let extra: Vec<String> = extra_keys.iter().map(|key| normalized_key(key)).collect();
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(mut value @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => {
            // unchanged JSON keeps its own text (and key order)
            if redact_value(&mut value, &extra) {
                value.to_string()
            } else {
                text.to_string()
            }
        }
        _ => redact_words(text),
    }
}

/// Redact in place; true when anything changed.
fn redact_value(value: &mut serde_json::Value, extra: &[String]) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            let mut changed = false;
            for (key, child) in map.iter_mut() {
                let key = normalized_key(key);
                if SECRET_KEYS.contains(&key.as_str()) || extra.contains(&key) {
                    if !child.is_null() {
                        *child = serde_json::Value::String(REDACTED.to_string());
                        changed = true;
                    }
                } else {
                    changed |= redact_value(child, extra);
                }
            }
            changed
        }
        serde_json::Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= redact_value(item, extra);
            }
            changed
        }
        serde_json::Value::String(text) => {
            let redacted = redact_words(text);
            let changed = redacted != *text;
            if changed {
                *text = redacted;
            }
            changed
        }
        _ => false,
    }
}

fn token_shaped(word: &str, after_bearer: bool) -> bool {
    let long = |min: usize| word.len() >= min;
    (after_bearer && long(16))
        || (word.starts_with("sk-") && long(20))
        || (word.starts_with("sk_live_") && long(20))
        || [
            "ghp_",
            "gho_",
            "ghs_",
            "ghu_",
            "github_pat_",
            "xoxb-",
            "xoxp-",
            "xoxa-",
            "glpat-",
        ]
        .iter()
        .any(|prefix| word.starts_with(prefix) && long(prefix.len() + 12))
        || (word.len() == 20
            && word.starts_with("AKIA")
            && word.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit()))
        || (word.starts_with("eyJ") && word.matches('.').count() == 2 && long(30))
}

/// Replace the token-shaped words of `text`; a word is a run of letters, digits and `-_.`.
fn redact_words(text: &str) -> String {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.');
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let mut previous = String::new();
    let flush = |word: &mut String, previous: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        let trimmed = word.trim_end_matches('.');
        if token_shaped(trimmed, previous.eq_ignore_ascii_case("bearer")) {
            out.push_str(REDACTED);
            out.push_str(&word[trimmed.len()..]);
        } else {
            out.push_str(word);
        }
        *previous = std::mem::take(word);
    };
    for ch in text.chars() {
        if is_word(ch) {
            word.push(ch);
        } else {
            flush(&mut word, &mut previous, &mut out);
            out.push(ch);
        }
    }
    flush(&mut word, &mut previous, &mut out);
    out
}

/// A day in the server's time zone (`instance@default-time-zone`) and the milliseconds it starts and ends at.
pub fn day_bounds(date: jiff::civil::Date) -> Result<(i64, i64), Error> {
    let zone = moqui_core::l10n::server_time_zone();
    let start = date
        .to_zoned_datetime(zone.clone())
        .map_err(|error| Error::new(format!("the start of {date}: {error}")))?;
    let end = date
        .tomorrow()
        .and_then(|next| next.to_zoned_datetime(zone))
        .map_err(|error| Error::new(format!("the end of {date}: {error}")))?;
    Ok((start.timestamp().as_millisecond(), end.timestamp().as_millisecond()))
}

/// The day of `millis` in the server's time zone.
pub fn day_of(millis: i64) -> Result<jiff::civil::Date, Error> {
    let stamp = jiff::Timestamp::from_millisecond(millis).map_err(|error| Error::new(error.to_string()))?;
    Ok(stamp.to_zoned_datetime(moqui_core::l10n::server_time_zone()).date())
}

/// The totals of a set of calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub calls: u64,
    pub errors: u64,
    pub usage: Usage,
    pub cost: Decimal,
    pub currency: Option<String>,
    /// What the calls in flight may still use (open `LlmQuotaReservation` rows), counted against a quota with the rest.
    pub reserved: Reserve,
}

impl Totals {
    /// The tokens counted against a quota: those used (cache reads as a tenth, [`Usage::quota_tokens`]) and those
    /// reserved.
    pub fn counted_tokens(&self) -> u64 {
        self.usage.quota_tokens().saturating_add(self.reserved.tokens)
    }

    /// The cost counted against a quota: that of the calls made and that reserved.
    pub fn counted_cost(&self) -> Decimal {
        self.cost + self.reserved.cost
    }

    /// Add `other`'s calls, use and cost (not its reservations).
    fn add_totals(&mut self, other: &Totals) {
        self.calls += other.calls;
        self.errors += other.errors;
        self.usage.add(&other.usage);
        self.cost += other.cost;
        if self.currency.is_none() {
            self.currency.clone_from(&other.currency);
        }
    }

    /// Add a row of [`SUMMARY_FIELDS`], of `LlmCallSummary` or `LlmUsageSummary` (or an `LlmUsageDaily` row, which has
    /// the same names). A sum over no rows is null, which adds nothing.
    fn add_summary_row(&mut self, row: &moqui_core::entity::EntityValue) {
        let count = |field: &str| int_of(row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        self.calls += count("callCount");
        self.errors += count("errorCount");
        self.usage.add(&Usage {
            input: count("inputTokens"),
            cached_input: count("cachedInputTokens"),
            cache_write: count("cacheWriteTokens"),
            cache_write_1h: 0,
            cache_write_12h: 0,
            output: count("outputTokens"),
            reasoning: count("reasoningTokens"),
        });
        self.cost += decimal_of(row, "cost").unwrap_or_default();
        if self.currency.is_none() {
            self.currency = text_of(row, "currencyUomId");
        }
    }
}

/// The date and seven dimensions have a fixed order. Lengths count UTF-8 bytes.
/// Missing and empty identify the same bucket. A model name can stand in for an absent model ID.
pub(crate) fn usage_key(date: jiff::civil::Date, dimensions: [&str; 7]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(date.to_string());
    for value in dimensions {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    moqui_lib::codec::hex_encode(&hash.finalize())
}

/// Recompute server rows by user, model and source, retaining their IDs and all native harness rows.
/// The calls are summed by the database. Missing users and models count under [`NO_USER`] and a
/// missing source under `agent`. Returns the number of server rows written.
///
/// # Errors
///
/// Returns an error when the calls cannot be read or the rows written.
pub fn rollup_day(facade: &EntityFacade, date: jiff::civil::Date) -> Result<usize, Error> {
    let (start, end) = day_bounds(date)?;
    let mut groups: BTreeMap<(String, String, String), Totals> = BTreeMap::new();
    let mut find = calls_between(facade, start, end)?;
    for field in ["userId", "modelId", "source"] {
        find = find.select_field(field);
    }
    for field in SUMMARY_FIELDS {
        find = find.select_field(field);
    }
    for row in find.list()?.iter() {
        let key = (
            text_of(row, "userId").unwrap_or_else(|| NO_USER.to_string()),
            text_of(row, "modelId").unwrap_or_else(|| NO_USER.to_string()),
            text_of(row, "source").unwrap_or_else(|| CallSource::Agent.as_str().to_string()),
        );
        groups.entry(key).or_default().add_summary_row(row);
    }
    let mut existing = HashMap::new();
    for row in facade
        .find(LLM_USAGE_DAILY)?
        .eq("usageDate", Value::Date(date))
        .eq("driverEnumId", Value::Null)
        .disable_authz()
        .list()?
        .iter()
    {
        let key = text_of(row, "usageKey").ok_or_else(|| Error::new("Missing daily usage key"))?;
        existing.insert(key, row.clone());
    }
    let now = moqui_core::user::now_value();
    let count = |value: u64| Value::I64(i64::try_from(value).unwrap_or(i64::MAX));
    for ((user_id, model_id, source), totals) in &groups {
        let key = usage_key(date, [user_id, model_id, source, "", "", "", ""]);
        let prior = existing.remove(&key);
        let create = prior.is_none();
        let mut row = if let Some(row) = prior {
            row
        } else {
            let mut row = facade.make_value(LLM_USAGE_DAILY)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("usageKey", Value::string(key));
            row.set("userId", Value::string(user_id));
            row.set("usageDate", Value::Date(date));
            row.set("modelId", Value::string(model_id));
            row.set("callSourceCode", Value::string(source));
            row
        };
        row.set("callCount", count(totals.calls));
        row.set("errorCount", count(totals.errors));
        row.set("inputTokens", count(totals.usage.input));
        row.set("cachedInputTokens", count(totals.usage.cached_input));
        row.set("cacheWriteTokens", count(totals.usage.cache_write));
        row.set("outputTokens", count(totals.usage.output));
        row.set("reasoningTokens", count(totals.usage.reasoning));
        row.set("totalTokens", count(totals.usage.total()));
        row.set("cost", Value::Decimal(totals.cost));
        row.set(
            "currencyUomId",
            totals.currency.as_ref().map_or(Value::Null, Value::string),
        );
        row.set("rolledUpDate", now.clone());
        if create {
            row.create(facade)?;
        } else {
            row.update(facade)?;
        }
    }
    for stale in existing.into_values() {
        stale.delete(facade)?;
    }
    Ok(groups.len())
}

/// The find of `LlmCallSummary` for the calls that started in `[start, end)` (milliseconds).
fn calls_between(facade: &EntityFacade, start: i64, end: i64) -> Result<moqui_core::entity::EntityFind, Error> {
    Ok(facade
        .find(LLM_CALL_SUMMARY)?
        .condition(Condition::greater_equal(
            "startDate",
            moqui_core::user::stamp_value(start),
        ))
        .condition(Condition::less("startDate", moqui_core::user::stamp_value(end)))
        .disable_authz())
}

/// The totals of the rows `find` (of `LlmCallSummary` or `LlmUsageSummary`, with its conditions) reads when it selects
/// only [`SUMMARY_FIELDS`]: one row of totals, which the database sums (plans/archive/High-Level-Review.md HL-012), or for
/// `LlmUsageSummary` one a currency.
fn summed(mut find: moqui_core::entity::EntityFind) -> Result<Totals, Error> {
    for field in SUMMARY_FIELDS {
        find = find.select_field(field);
    }
    let mut totals = Totals::default();
    for row in find.list()?.iter() {
        totals.add_summary_row(row);
    }
    Ok(totals)
}

/// The totals of all calls that started in `[start, end)` (milliseconds), from `LlmCall`, summed by the database.
///
/// # Errors
///
/// Returns an error when the calls cannot be read.
pub fn totals_between(facade: &EntityFacade, start: i64, end: i64) -> Result<Totals, Error> {
    summed(calls_between(facade, start, end)?)
}

/// The totals of server `LlmUsageDaily` rows from `from` up to but not including `to`.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn daily_totals_between(
    facade: &EntityFacade,
    from: jiff::civil::Date,
    to: jiff::civil::Date,
) -> Result<Totals, Error> {
    if from >= to {
        return Ok(Totals::default());
    }
    summed(
        facade
            .find(LLM_USAGE_SUMMARY)?
            .eq("driverEnumId", Value::Null)
            .condition(Condition::greater_equal("usageDate", Value::Date(from)))
            .condition(Condition::less("usageDate", Value::Date(to)))
            .disable_authz(),
    )
}

/// Clear the content of the calls made for a run of `user_id` that went on from `from` to `thru`: its own, and those beside
/// its steps, which name no run, so any other call of the user's in that time that names none loses its content too.
///
/// # Errors
///
/// Returns an error when the update fails.
pub(crate) fn clear_run_content(
    facade: &EntityFacade,
    run_id: &str,
    user_id: &str,
    from: Option<Value>,
    thru: Option<Value>,
) -> Result<(), Error> {
    let mut beside = vec![
        Condition::is_null("agentRunId"),
        Condition::equals("userId", Value::string(user_id)),
    ];
    beside.push(from.map_or_else(
        || Condition::is_null("callId"),
        |from| Condition::greater_equal("startDate", from),
    ));
    if let Some(thru) = thru {
        beside.push(Condition::less_equal("startDate", thru));
    }
    facade
        .find(LLM_CALL)?
        .condition(Condition::or(vec![
            Condition::equals("agentRunId", Value::string(run_id)),
            Condition::and(beside),
        ]))
        .disable_authz()
        .update_all(["requestJson", "responseJson", "errorText"].map(|field| (field.to_string(), Value::Null)))?;
    Ok(())
}

/// Clear the request and response content, and the error text (which may quote them), of the calls that started more than
/// `retention_days` before `now_millis`. The error's class stays.
/// Out: the number of calls cleared.
///
/// # Errors
///
/// Returns an error when the update fails.
pub fn clean_call_content(facade: &EntityFacade, retention_days: u32, now_millis: i64) -> Result<i64, Error> {
    let cutoff = now_millis - i64::from(retention_days) * 86_400_000;
    facade
        .find(LLM_CALL)?
        .condition(Condition::less("startDate", moqui_core::user::stamp_value(cutoff)))
        .condition(Condition::or(vec![
            Condition::is_not_null("requestJson"),
            Condition::is_not_null("responseJson"),
            Condition::is_not_null("errorText"),
        ]))
        .disable_authz()
        .update_all(["requestJson", "responseJson", "errorText"].map(|field| (field.to_string(), Value::Null)))
}

/// The limit that applies to a user for one scope and period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuotaLimit {
    /// `day` or `month`.
    pub period: String,
    /// `None` is no limit.
    pub max_tokens: Option<u64>,
    pub max_cost: Option<Decimal>,
    pub requests_per_minute: Option<u32>,
    /// `conf`, or the `quotaId` of the row.
    pub from: String,
    /// The limit is for all sources together (a row with scope `all` or none, or the conf's), so every source's calls
    /// count against it, not only the scope's being checked.
    pub all_sources: bool,
}

/// The use against the limits, and whether one is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaStatus {
    /// The limit that is over, else the first checked.
    pub limit: QuotaLimit,
    /// The use counted against [`Self::limit`].
    pub used: Totals,
    /// Why the user is over a limit; `None` while within all of them.
    pub exceeded: Option<String>,
}

impl QuotaStatus {
    pub fn is_within(&self) -> bool {
        self.exceeded.is_none()
    }
}

fn period_of(row: &moqui_core::entity::EntityValue) -> String {
    text_of(row, "period").unwrap_or_else(|| "day".to_string())
}

fn limit_of(row: &moqui_core::entity::EntityValue) -> QuotaLimit {
    QuotaLimit {
        period: period_of(row),
        max_tokens: int_of(row, "maxTokens")
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0),
        max_cost: decimal_of(row, "maxCost").filter(|cost| !cost.is_zero()),
        requests_per_minute: int_of(row, "requestsPerMinute")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0),
        from: text_of(row, "quotaId").unwrap_or_default(),
        all_sources: text_of(row, "scope").is_none_or(|scope| scope == "all"),
    }
}

/// Per period, the rows for `scope` itself if there are any, else the `all` ones.
fn by_period(rows: &[moqui_core::entity::EntityValue], scope: &str) -> BTreeMap<String, Vec<QuotaLimit>> {
    let mut out: BTreeMap<String, Vec<QuotaLimit>> = BTreeMap::new();
    let mut periods: Vec<String> = rows.iter().map(period_of).collect();
    periods.sort();
    periods.dedup();
    for period in periods {
        let in_period: Vec<&moqui_core::entity::EntityValue> =
            rows.iter().filter(|row| period_of(row) == period).collect();
        let own_scope: Vec<QuotaLimit> = in_period
            .iter()
            .filter(|row| text_of(row, "scope").as_deref() == Some(scope) && scope != "all")
            .map(|row| limit_of(row))
            .collect();
        let chosen = if own_scope.is_empty() {
            in_period.iter().map(|row| limit_of(row)).collect()
        } else {
            own_scope
        };
        out.insert(period, chosen);
    }
    out
}

/// The limits for `user_id` in `scope` (all, agent, gateway, api), one per period (`day`, `month`), each checked on
/// its own: the user's own `LlmQuota` rows (per period, the row for the scope, else the one for all scopes), else the
/// largest of the rows of the user's groups in each period, else the conf's daily limits for all sources.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn quota_limits(
    facade: &EntityFacade,
    limits: &LimitsConf,
    user_id: &str,
    scope: &str,
) -> Result<Vec<QuotaLimit>, Error> {
    let applies = |row: &moqui_core::entity::EntityValue| {
        crate::flag_of(row, "disabled") != Some(true)
            && text_of(row, "scope").is_none_or(|known| known == "all" || known == scope)
    };
    let own: Vec<moqui_core::entity::EntityValue> = facade
        .find(LLM_QUOTA)?
        .eq("userId", Value::string(user_id))
        .use_cache(true)
        .disable_authz()
        .list()?
        .iter()
        .filter(|row| applies(row))
        .cloned()
        .collect();
    if !own.is_empty() {
        return Ok(by_period(&own, scope)
            .into_values()
            .filter_map(|limits| limits.into_iter().next())
            .collect());
    }
    let now = moqui_core::user::now_value();
    let mut groups: Vec<Value> = facade
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .list()?
        .iter()
        .filter(|row| moqui_core::user::membership_open(row, &now))
        .filter_map(|row| row.get("userGroupId").cloned())
        .collect();
    groups.push(Value::string("ALL_USERS"));
    let group_rows: Vec<moqui_core::entity::EntityValue> = facade
        .find(LLM_QUOTA)?
        .condition(Condition::is_in("userGroupId", groups))
        .use_cache(true)
        .disable_authz()
        .list()?
        .iter()
        .filter(|row| applies(row))
        .cloned()
        .collect();
    if !group_rows.is_empty() {
        return Ok(by_period(&group_rows, scope)
            .into_values()
            .filter_map(|limits| limits.into_iter().reduce(larger))
            .collect());
    }
    Ok(vec![QuotaLimit {
        period: "day".to_string(),
        max_tokens: Some(limits.user_daily_tokens).filter(|n| *n > 0),
        max_cost: limits.user_daily_cost,
        requests_per_minute: None,
        from: "conf".to_string(),
        all_sources: true,
    }])
}

/// The more generous of two group limits of the same period and kind, field by field (no limit is the largest).
fn larger(left: QuotaLimit, right: QuotaLimit) -> QuotaLimit {
    fn max_of<T: Ord>(left: Option<T>, right: Option<T>) -> Option<T> {
        match (left, right) {
            (Some(left), Some(right)) => Some(left.max(right)),
            _ => None,
        }
    }
    QuotaLimit {
        period: left.period,
        max_tokens: max_of(left.max_tokens, right.max_tokens),
        max_cost: max_of(left.max_cost, right.max_cost),
        requests_per_minute: max_of(left.requests_per_minute, right.requests_per_minute),
        from: format!("{}, {}", left.from, right.from),
        all_sources: left.all_sources && right.all_sources,
    }
}

/// The calls of `user_id` in `scope` (all for every source) from `start` until now, from `LlmCall`, summed by the
/// database.
fn calls_since(facade: &EntityFacade, user_id: &str, scope: &str, start: i64) -> Result<Totals, Error> {
    let mut find = facade
        .find(LLM_CALL_SUMMARY)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::greater_equal(
            "startDate",
            moqui_core::user::stamp_value(start),
        ))
        .disable_authz();
    if scope != "all" {
        find = find.eq("source", Value::string(scope));
    }
    summed(find)
}

/// The open reservations (not expired at `now`) of `field` (`userId` or `clientId`) `id`, of `scope` unless `all`,
/// summed by the database. Every reservation is written with tokens and a cost of zero or more.
fn reserved(facade: &EntityFacade, field: &str, id: &str, scope: &str, now: i64) -> Result<Reserve, Error> {
    let mut find = facade
        .find(LLM_QUOTA_RESERVATION_SUMMARY)?
        .eq(field, Value::string(id))
        .condition(Condition::greater("expireDate", moqui_core::user::stamp_value(now)))
        .select_field("tokens")
        .select_field("cost")
        .disable_authz();
    if scope != "all" {
        find = find.eq("source", Value::string(scope));
    }
    let mut total = Reserve::default();
    for row in find.list()?.iter() {
        total.tokens = total
            .tokens
            .saturating_add(int_of(row, "tokens").and_then(|n| u64::try_from(n).ok()).unwrap_or(0));
        total.cost += decimal_of(row, "cost").unwrap_or_default();
    }
    Ok(total)
}

/// Whether `user_id` may make more calls in `scope` (all, agent, gateway, api) at `now_millis`: each limit of
/// [`quota_limits`] against today's calls (for a monthly limit with the month's earlier days, from `LlmUsageDaily`), of
/// every source for a limit for all sources, else of the scope's.
///
/// # Errors
///
/// Returns an error when the usage or the limits cannot be read.
pub fn check_quota(
    facade: &EntityFacade,
    limits: &LimitsConf,
    user_id: &str,
    scope: &str,
    now_millis: i64,
) -> Result<QuotaStatus, Error> {
    check_quota_reserving(facade, limits, user_id, scope, now_millis, &Reserve::default())
}

/// What a call may use at most, counted against the quotas before it is made ([`check_quota_reserving`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reserve {
    pub tokens: u64,
    pub cost: Decimal,
}

impl Reserve {
    /// Whether `used` and this reserve go over `max_tokens` or `max_cost`: what is used reaching the limit, or with the
    /// reserve going past it.
    pub fn exceeds(&self, used: &Totals, max_tokens: Option<u64>, max_cost: Option<Decimal>) -> Option<String> {
        let tokens = used.counted_tokens();
        let used_cost = used.counted_cost();
        match (max_tokens, max_cost) {
            (Some(max), _) if tokens >= max || (self.tokens > 0 && tokens.saturating_add(self.tokens) > max) => {
                Some(if tokens >= max {
                    format!("the token quota of {max} is used up ({tokens} used)")
                } else {
                    format!(
                        "the token quota of {max} has {} left, and this call may use {}",
                        max - tokens,
                        self.tokens
                    )
                })
            }
            (_, Some(max)) if used_cost >= max || (!self.cost.is_zero() && used_cost + self.cost > max) => {
                Some(if used_cost >= max {
                    format!("the cost quota of {max} is used up ({} used)", used_cost.normalize())
                } else {
                    format!(
                        "the cost quota of {max} has {} left, and this call may cost {}",
                        (max - used_cost).normalize(),
                        self.cost.normalize()
                    )
                })
            }
            _ => None,
        }
    }
}

/// [`check_quota`] with what the call may use at most: a limit is over when the use reaches it, or when the use and
/// `reserve` go past it. The reason names where the limit is set: the conf attribute or the `LlmQuota` row.
///
/// # Errors
///
/// Returns an error when the usage or the limits cannot be read.
pub fn check_quota_reserving(
    facade: &EntityFacade,
    limits: &LimitsConf,
    user_id: &str,
    scope: &str,
    now_millis: i64,
    reserve: &Reserve,
) -> Result<QuotaStatus, Error> {
    let today = day_of(now_millis)?;
    let (today_start, _) = day_bounds(today)?;
    let mut first: Option<QuotaStatus> = None;
    // each distinct scope's calls of today, and its earlier days of the month, read once in a check
    let mut today_by_scope: HashMap<&str, Totals> = HashMap::new();
    let mut month_by_scope: HashMap<&str, Totals> = HashMap::new();
    for limit in quota_limits(facade, limits, user_id, scope)? {
        let counted = if limit.all_sources { "all" } else { scope };
        let mut used = match today_by_scope.get(counted) {
            Some(used) => used.clone(),
            None => {
                let mut used = calls_since(facade, user_id, counted, today_start)?;
                used.reserved = reserved(facade, "userId", user_id, counted, now_millis)?;
                today_by_scope.insert(counted, used.clone());
                used
            }
        };
        if limit.period == "month" && today.day() > 1 {
            let earlier = match month_by_scope.get(counted) {
                Some(earlier) => earlier.clone(),
                None => {
                    let earlier = month_before(facade, user_id, counted, today)?;
                    month_by_scope.insert(counted, earlier.clone());
                    earlier
                }
            };
            used.add_totals(&earlier);
        }
        let period = if limit.period == "month" { "this month" } else { "today" };
        let exceeded = reserve.exceeds(&used, limit.max_tokens, limit.max_cost).map(|reason| {
            // where the limit is set, so whoever reads the reason can find it
            let set_by = match limit.from.as_str() {
                "conf" if reason.starts_with("the cost quota") => "conf llm-facade/limits@user-daily-cost".to_string(),
                "conf" => "conf llm-facade/limits@user-daily-tokens".to_string(),
                rows => format!("LlmQuota {rows}"),
            };
            let reason = reason
                .replacen(" is used up", &format!(" {period} is used up"), 1)
                .replacen(" has ", &format!(" {period} has "), 1);
            format!("{reason} ({set_by})")
        });
        let status = QuotaStatus { limit, used, exceeded };
        if !status.is_within() {
            return Ok(status);
        }
        first.get_or_insert(status);
    }
    Ok(first.unwrap_or_else(|| QuotaStatus {
        limit: QuotaLimit::default(),
        used: Totals::default(),
        exceeded: None,
    }))
}

/// The `LlmUsageDaily` totals of `user_id` in `counted` from the first of `today`'s month up to `today`, summed by the
/// database.
fn month_before(
    facade: &EntityFacade,
    user_id: &str,
    counted: &str,
    today: jiff::civil::Date,
) -> Result<Totals, Error> {
    let mut find = facade
        .find(LLM_USAGE_SUMMARY)?
        .eq("driverEnumId", Value::Null)
        .eq("userId", Value::string(user_id))
        .condition(Condition::greater_equal(
            "usageDate",
            Value::Date(today.first_of_month()),
        ))
        .condition(Condition::less("usageDate", Value::Date(today)))
        .disable_authz();
    if counted != "all" {
        find = find.eq("callSourceCode", Value::string(counted));
    }
    summed(find)
}

/// An API client's daily limits, checked with the user's at [`admit`].
#[derive(Clone, Debug, Default)]
pub struct ClientLimit {
    pub client_id: String,
    pub daily_tokens: Option<u64>,
    pub daily_cost: Option<Decimal>,
}

/// What [`admit`] checks and reserves: a call of `user_id` (none for a call with no user) in `scope`, through
/// `client`, which may use at most `reserve`, and whose reservation stops counting after `ttl`.
#[derive(Clone, Debug)]
pub struct Admission<'a> {
    pub user_id: Option<&'a str>,
    pub scope: &'a str,
    pub client: Option<&'a ClientLimit>,
    pub reserve: Reserve,
    pub ttl: Duration,
}

/// Why [`admit`] refused a call: the reason, the limit over (the user's), or the client's daily limit.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub reason: String,
    pub limit: QuotaLimit,
    pub client: bool,
}

/// What a call admitted against the quotas holds: its `LlmQuotaReservation`, deleted (in a transaction of its own)
/// when this is dropped, after the call's `LlmCall` row is written.
pub struct Reservation {
    facade: EntityFacade,
    id: Option<String>,
}

impl Reservation {
    /// A reservation of nothing, for a call no quota applies to.
    pub fn none(facade: &EntityFacade) -> Self {
        Self {
            facade: facade.clone(),
            id: None,
        }
    }

    /// The `llmQuotaReservationId`, when one was written.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
}

impl std::fmt::Debug for Reservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reservation").field("id", &self.id).finish()
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let Some(id) = self.id.take() else {
            return;
        };
        let deleted = self
            .facade
            .transactions_for(LLM_QUOTA_RESERVATION)
            .and_then(|transactions| {
                transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                    self.facade
                        .find(LLM_QUOTA_RESERVATION)?
                        .eq("llmQuotaReservationId", Value::string(&id))
                        .disable_authz()
                        .delete_all()
                        .map(|_| ())
                })
            });
        if let Err(error) = deleted {
            tracing::warn!("the LLM quota reservation {id} stays until it expires: {error}");
        }
    }
}

/// Admissions on this node take the stripe of each key they lock, so they wait for each other here rather than on the
/// database's row lock, and a database without row locks (the tests' in-memory one) still admits one at a time.
static STRIPES: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];

fn stripe_of(key: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    usize::try_from(hasher.finish() % STRIPES.len() as u64).unwrap_or(0)
}

/// Admit a call: under the lock rows of its user and its client, check the user's quotas (scope `admission.scope`)
/// and the client's daily limits with what the call may use at most, counting the finished calls and the open
/// reservations, and when it is within them write its reservation, all in one short transaction of its own. Expired
/// reservations of the user and the client are deleted on the way.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub fn admit(
    facade: &EntityFacade,
    limits: &LimitsConf,
    admission: &Admission<'_>,
    now_millis: i64,
) -> Result<Result<Reservation, Box<Refusal>>, Error> {
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let mut keys: Vec<(String, &str, &str)> = Vec::new();
    if let Some(user_id) = admission.user_id {
        keys.push((format!("user:{user_id}"), "userId", user_id));
    }
    if let Some(client) = admission.client {
        keys.push((
            format!("client:{}", client.client_id),
            "clientId",
            client.client_id.as_str(),
        ));
    }
    let mut stripes: Vec<usize> = keys.iter().map(|(key, _, _)| stripe_of(key)).collect();
    stripes.sort_unstable();
    stripes.dedup();
    let _held: Vec<_> = stripes.iter().map(|stripe| lock(&STRIPES[*stripe])).collect();
    let transactions = facade.transactions_for(LLM_QUOTA_RESERVATION)?;
    transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let now = moqui_core::user::stamp_value(now_millis);
        for (key, field, id) in &keys {
            facade.lock_named_row(LLM_QUOTA_SCOPE, key)?;
            facade
                .find(LLM_QUOTA_RESERVATION)?
                .eq(field, Value::string(*id))
                .condition(Condition::less_equal("expireDate", now.clone()))
                .disable_authz()
                .delete_all()?;
        }
        if let Some(user_id) = admission.user_id {
            let status =
                check_quota_reserving(facade, limits, user_id, admission.scope, now_millis, &admission.reserve)?;
            if let Some(reason) = status.exceeded {
                return Ok(Err(Box::new(Refusal {
                    reason,
                    limit: status.limit,
                    client: false,
                })));
            }
        }
        if let Some(client) = admission.client {
            if client.daily_tokens.is_some() || client.daily_cost.is_some() {
                let (start, _) = day_of(now_millis).and_then(day_bounds)?;
                let mut used = client_calls_since(facade, &client.client_id, start)?;
                used.reserved = reserved(facade, "clientId", &client.client_id, "all", now_millis)?;
                if let Some(reason) = admission.reserve.exceeds(&used, client.daily_tokens, client.daily_cost) {
                    return Ok(Err(Box::new(Refusal {
                        reason,
                        limit: QuotaLimit {
                            period: "day".to_string(),
                            max_tokens: client.daily_tokens,
                            max_cost: client.daily_cost,
                            from: client.client_id.clone(),
                            ..QuotaLimit::default()
                        },
                        client: true,
                    })));
                }
            }
        }
        if keys.is_empty() {
            return Ok(Ok(Reservation::none(facade)));
        }
        let mut row = facade.make_value(LLM_QUOTA_RESERVATION)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "llmQuotaReservationId").unwrap_or_default();
        let ttl = i64::try_from(admission.ttl.as_millis()).unwrap_or(i64::MAX);
        row.set("userId", admission.user_id.map_or(Value::Null, Value::string));
        row.set(
            "clientId",
            admission
                .client
                .map_or(Value::Null, |client| Value::string(&client.client_id)),
        );
        row.set("source", Value::string(admission.scope));
        row.set(
            "tokens",
            Value::I64(i64::try_from(admission.reserve.tokens).unwrap_or(i64::MAX)),
        );
        row.set("cost", Value::Decimal(admission.reserve.cost));
        row.set("createdDate", now);
        row.set(
            "expireDate",
            moqui_core::user::stamp_value(now_millis.saturating_add(ttl)),
        );
        row.create(facade)?;
        Ok(Ok(Reservation {
            facade: facade.clone(),
            id: Some(id),
        }))
    })
}

/// The smallest requests-per-minute limit of `limits`, if any sets one.
pub fn requests_per_minute(limits: &[QuotaLimit]) -> Option<u32> {
    limits.iter().filter_map(|limit| limit.requests_per_minute).min()
}

/// The requests of the last minute per key, on this node.
static REQUESTS: Mutex<Option<HashMap<String, VecDeque<i64>>>> = Mutex::new(None);

/// Count one request of `key` (`user:<id>`, `client:<id>`) at `now_millis` against `per_minute` in the minute before
/// it. Out: `Err(seconds)` to wait when the minute already holds `per_minute` requests (this one is not counted).
///
/// # Errors
///
/// Returns the whole seconds until a request of the minute ages out.
pub fn take_request(key: &str, per_minute: u32, now_millis: i64) -> Result<(), u64> {
    let mut all = lock(&REQUESTS);
    let all = all.get_or_insert_with(HashMap::new);
    if all.len() > 10_000 {
        all.retain(|_, times| times.back().is_some_and(|last| now_millis - last < 60_000));
    }
    let times = all.entry(key.to_string()).or_default();
    while times.front().is_some_and(|first| now_millis - first >= 60_000) {
        times.pop_front();
    }
    if times.len() >= per_minute.max(1) as usize {
        let oldest = times.front().copied().unwrap_or(now_millis);
        let wait = (oldest + 60_000 - now_millis).max(1);
        return Err(u64::try_from(wait).unwrap_or(1).div_ceil(1000));
    }
    times.push_back(now_millis);
    Ok(())
}

/// The calls made through the `LlmApiClient` `client_id` from `start` until now, summed by the database.
///
/// # Errors
///
/// Returns an error when the calls cannot be read.
pub fn client_calls_since(facade: &EntityFacade, client_id: &str, start: i64) -> Result<Totals, Error> {
    summed(
        facade
            .find(LLM_CALL_SUMMARY)?
            .eq("clientId", Value::string(client_id))
            .condition(Condition::greater_equal(
                "startDate",
                moqui_core::user::stamp_value(start),
            ))
            .disable_authz(),
    )
}

/// The seconds from `now_millis` until the period of `limit` (`day` or `month`) ends and its use starts again from 0.
///
/// # Errors
///
/// Returns an error when the server's calendar cannot place `now_millis`.
pub fn seconds_until_reset(limit: &QuotaLimit, now_millis: i64) -> Result<u64, Error> {
    let today = day_of(now_millis)?;
    let last_day = if limit.period == "month" {
        today.last_of_month()
    } else {
        today
    };
    let (_, end) = day_bounds(last_day)?;
    Ok(u64::try_from((end - now_millis).max(1_000))
        .unwrap_or(1_000)
        .div_ceil(1000))
}
