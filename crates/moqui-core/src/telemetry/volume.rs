//! The volume rules of the export's tail decision (docs/tools/Monitoring.md, Volume): which spans of an unsampled
//! trace are stored when its root ends.
//!
//! The tail rule alone keeps every span of each failed or slow trace. A job that fails or is slow on each pass, every
//! few seconds, so stored its whole trace each time, hundreds of statement spans a run, and a request or job root was
//! stored for each fast, successful run. These rules bound that:
//!
//! - **Full traces** (`kept-trace-interval-seconds`): a failed or slow trace keeps its child spans only when no other
//!   trace of the same root (its kind, name and route, digits ignored, and why it was kept) kept them within the
//!   interval, and fewer than `kept-traces-per-hour` traces did in the last hour. A later one keeps its root and its
//!   failed or slow spans, with their parents. A kept trace stores at most `kept-trace-spans` child spans: the failed
//!   ones first, then the slowest, each with its parents.
//! - **Statements** (`slow-statement-ms`): in a kept trace that was not head-sampled, a statement span that succeeded
//!   faster than this is left out.
//! - **Roots** (`root-sample-ratio`, `visit-root-sample-ratio`): a fast, successful request or job root, or a slow one
//!   past its full trace, is stored at this ratio, decided from the trace id. A failed root is always stored. A request
//!   root of a visit uses the visit ratio, as the Visit screens list a visit's requests. A request root that joins a
//!   caller's trace (it has a parent span) is stored, as it links that trace across services.
//!
//! What a kept root's trace left out is counted on it as `moqui.trace.omitted_spans`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use moqui_lib::object::Value;

use crate::entity::document::Document;

/// The span attribute of a kept root that counts the spans of its trace the volume rules left out.
pub(super) const OMITTED_SPANS: &str = "moqui.trace.omitted_spans";

/// The most root keys [`FullTraces`] remembers; past them a new key keeps no full trace until one expires.
const MAX_KEYS: usize = 4096;

/// Why a trace that was not head-sampled is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    Error,
    Slow,
}

/// The key a root's full traces are counted by: why it was kept, its kind, its name and its route, each digit run
/// written `#` so a name made from an id (a queued call's job name) counts as one.
pub(super) fn root_key(document: &Document, reason: Reason) -> String {
    let field = |key: &str| document.get(key).and_then(Value::as_str).unwrap_or("");
    format!(
        "{}|{}|{}|{}",
        match reason {
            Reason::Error => "error",
            Reason::Slow => "slow",
        },
        field("kind"),
        without_digits(field("name")),
        without_digits(field("http.route")),
    )
}

fn without_digits(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_digits = false;
    for character in text.chars() {
        if character.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            out.push(character);
            in_digits = false;
        }
    }
    out
}

/// When each root key last kept a full trace, and the full traces of the last hour.
#[derive(Default)]
pub(super) struct FullTraces {
    last: HashMap<String, Instant>,
    hour: VecDeque<Instant>,
}

const HOUR: Duration = Duration::from_secs(3600);

impl FullTraces {
    /// Whether a trace of `key` keeps its child spans now: none of its key did within `interval` (zero: always), and
    /// fewer than `per_hour` traces did in the last hour (zero: no bound). A yes is remembered. Full, the map forgets
    /// the keys past the interval; still full, a new key answers no.
    pub(super) fn due(&mut self, key: &str, now: Instant, interval: Duration, per_hour: usize) -> bool {
        if per_hour > 0 {
            while self.hour.front().is_some_and(|at| now.duration_since(*at) >= HOUR) {
                self.hour.pop_front();
            }
            if self.hour.len() >= per_hour {
                return false;
            }
        }
        if !interval.is_zero() {
            if let Some(at) = self.last.get(key) {
                if now.duration_since(*at) < interval {
                    return false;
                }
            } else if self.last.len() >= MAX_KEYS {
                self.expire(now, interval);
                if self.last.len() >= MAX_KEYS {
                    return false;
                }
            }
            self.last.insert(key.to_string(), now);
        }
        if per_hour > 0 {
            self.hour.push_back(now);
        }
        true
    }

    /// Forget the keys whose last full trace is `interval` old.
    pub(super) fn expire(&mut self, now: Instant, interval: Duration) {
        self.last.retain(|_, at| now.duration_since(*at) < interval);
    }
}

/// A statement span that succeeded faster than `slow` (zero: none is fast).
pub(super) fn fast_statement(document: &Document, slow: Duration) -> bool {
    let field = |key: &str| document.get(key).and_then(Value::as_str).unwrap_or("");
    !slow.is_zero()
        && field("name") == "sql"
        && field("kind") == "CLIENT"
        && !super::has_exception(document)
        && super::number(document, "duration_nano") < slow.as_nanos() as f64
}

/// At most `limit` of the spans `wanted` asks for (zero: no bound), each with every parent of theirs among `spans`, in
/// their order; and how many were left out. The important ones (failed, or a slow artifact hit) come first, then the
/// slowest; a span whose parents would pass the bound is skipped for a later one that fits. So a span kept is never an
/// orphan these rules made, and a long trace keeps where its time went.
pub(super) fn keep_with_parents(
    spans: Vec<Document>,
    wanted: impl Fn(&Document) -> bool,
    limit: usize,
) -> (Vec<Document>, u64) {
    let text = |document: &Document, key: &str| document.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let parents: HashMap<String, String> = spans
        .iter()
        .map(|span| (text(span, "span_id"), text(span, "parent_span_id")))
        .collect();
    let mut candidates: Vec<&Document> = spans.iter().filter(|span| wanted(span)).collect();
    // stable: the important first, then by duration, longest first
    candidates.sort_by(|a, b| {
        let important = |span: &Document| super::tail::Waiting::important(span);
        important(b).cmp(&important(a)).then_with(|| {
            super::number(b, "duration_nano")
                .partial_cmp(&super::number(a, "duration_nano"))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let mut keep = HashSet::new();
    for span in candidates {
        // the span and those of its parents not kept yet
        let mut chain = Vec::new();
        let mut id = text(span, "span_id");
        while !id.is_empty() && !keep.contains(&id) && parents.contains_key(&id) && !chain.contains(&id) {
            chain.push(id.clone());
            id = parents.get(&id).cloned().unwrap_or_default();
        }
        if limit > 0 && keep.len() + chain.len() > limit {
            continue;
        }
        keep.extend(chain);
    }
    let total = spans.len();
    let kept: Vec<Document> = spans
        .into_iter()
        .filter(|span| keep.contains(&text(span, "span_id")))
        .collect();
    let omitted = (total - kept.len()) as u64;
    (kept, omitted)
}

/// Whether `ratio` samples the trace of hex id `trace`, decided from the id as head sampling is, so every service with
/// the same ratio keeps the same roots. A ratio of 1 keeps all, 0 none; an id that does not read is kept.
pub(super) fn trace_sampled(trace: &str, ratio: f64) -> bool {
    if ratio >= 1.0 {
        return true;
    }
    if ratio <= 0.0 {
        return false;
    }
    let Some(id) = super::HexId::<16>::from_hex(trace) else {
        return true;
    };
    let mut high = [0u8; 8];
    high.copy_from_slice(&id.0[..8]);
    (u64::from_be_bytes(high) as f64 / u64::MAX as f64) < ratio
}

/// Add `count` to the whole-number attribute `key` of a span document.
pub(super) fn add_count(document: &mut Document, key: &str, count: u64) {
    if count == 0 {
        return;
    }
    let entry = document
        .entry("attributes".to_string())
        .or_insert_with(|| Value::Map(Document::default()));
    if let Value::Map(attributes) = entry {
        let total = (super::number(attributes, key) as u64).saturating_add(count);
        attributes.insert(key.into(), Value::I64(i64::try_from(total).unwrap_or(i64::MAX)));
    }
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
