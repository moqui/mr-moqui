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

//! The D77 intake and output gate (plan 32 §5). [`scan`](super::scan) is the first check; this is the full one.
//!
//! - [`Matcher`]: known-value matching in the broker trust zone. It holds the values and every supported encoding
//!   of them: as is, hex in either case, base64 and base64url at each of the three byte alignments (also with line
//!   breaks), and percent encoding. A hit returns only the keyed HMAC and the encoding, never the value.
//! - [`Stream`]: split stream frames. It holds back the last bytes of each frame that could start a match, and
//!   releases them only with the next frame or at the end.
//! - [`Bounds`]: the scan reserves bytes before it reads and bounds depth and time. Input over a bound is withheld,
//!   because an incomplete scan cannot admit it.
//! - [`Gate`]: binds a clean scan to the source, digest, owner epoch, policy revision and sink. Reuse with another
//!   epoch or policy scans again. Missing authority withholds.
//! - [`nightly`]: SEC-08. It scans retained transcripts, inputs and run events, quarantines each late hit in
//!   `AgentSecretExposure` and opens an S0 incident.
//!
//! Patterns detect some unmanaged credentials. They cannot prove that text is safe.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value as Field;
use serde_json::Value;

use crate::ops;
use crate::support::{in_tx, stamp, text_of};

pub(crate) const EXPOSURE: &str = "moqui.agent.code.AgentSecretExposure";

/// Held values shorter than this are not matched: they would match ordinary text.
const MIN_LEN: usize = 8;

/// How a held value appeared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Encoding {
    Raw,
    Hex,
    Base64,
    Base64Url,
    Percent,
    /// A token shape, not a held value.
    Shape,
}

impl Encoding {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Hex => "hex",
            Self::Base64 => "base64",
            Self::Base64Url => "base64url",
            Self::Percent => "percent",
            Self::Shape => "shape",
        }
    }
}

/// A match. It names the value only by its keyed HMAC.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub value_hmac: String,
    pub encoding: Encoding,
}

struct Needle {
    bytes: Vec<u8>,
    value: usize,
    encoding: Encoding,
    /// Compare in ASCII lower case (hex and percent escapes).
    fold: bool,
}

/// The known-value matcher. Build it in the broker; give sandboxes and members only its results.
pub struct Matcher {
    hmacs: Vec<String>,
    needles: Vec<Needle>,
    longest: usize,
}

impl std::fmt::Debug for Matcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matcher")
            .field("values", &self.hmacs.len())
            .finish_non_exhaustive()
    }
}

impl Matcher {
    #[must_use]
    pub fn new(held: &[String]) -> Self {
        let mut hmacs = Vec::new();
        let mut needles = Vec::new();
        for value in held.iter().filter(|v| v.len() >= MIN_LEN) {
            let index = hmacs.len();
            hmacs.push(ops::secret_hmac(value));
            let bytes = value.as_bytes();
            let mut add = |needle: Vec<u8>, encoding: Encoding, fold: bool| {
                if needle.len() >= MIN_LEN && !needles.iter().any(|n: &Needle| n.bytes == needle) {
                    needles.push(Needle {
                        bytes: needle,
                        value: index,
                        encoding,
                        fold,
                    });
                }
            };
            add(bytes.to_vec(), Encoding::Raw, false);
            add(moqui_lib::codec::hex_encode(bytes).into_bytes(), Encoding::Hex, true);
            for (url, encoding) in [(false, Encoding::Base64), (true, Encoding::Base64Url)] {
                for shift in 0..3 {
                    add(base64_core(bytes, shift, url), encoding, false);
                }
            }
            let partial = percent(bytes, false);
            if partial != bytes.to_ascii_lowercase() {
                add(partial, Encoding::Percent, true);
            }
            add(percent(bytes, true), Encoding::Percent, true);
        }
        // a token shape is at most 20 bytes wide (an AWS key ID)
        let longest = needles.iter().map(|n| n.bytes.len()).max().unwrap_or(0).max(20);
        Self {
            hmacs,
            needles,
            longest,
        }
    }

    /// The bytes a stream must hold back: a match can start in them.
    #[must_use]
    pub const fn overlap(&self) -> usize {
        self.longest.saturating_sub(1)
    }

    /// Every hit in `bytes`, sorted and without repeats. Shapes count too.
    #[must_use]
    pub fn hits(&self, bytes: &[u8]) -> Vec<Hit> {
        let mut out = Vec::new();
        let lower = bytes.to_ascii_lowercase();
        // base64 can be wrapped at any width: also look in the text without whitespace
        let packed: Vec<u8> = bytes.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
        for needle in &self.needles {
            let found = if needle.fold {
                contains(&lower, &needle.bytes)
            } else {
                contains(bytes, &needle.bytes)
                    || (matches!(needle.encoding, Encoding::Base64 | Encoding::Base64Url)
                        && contains(&packed, &needle.bytes))
            };
            if found {
                out.push(Hit {
                    value_hmac: self.hmacs[needle.value].clone(),
                    encoding: needle.encoding,
                });
            }
        }
        if super::scan::holds(&String::from_utf8_lossy(bytes), &[]) {
            out.push(Hit {
                value_hmac: String::new(),
                encoding: Encoding::Shape,
            });
        }
        out.sort();
        out.dedup_by(|a, b| {
            !a.value_hmac.is_empty()
                && moqui_lib::codec::constant_time_eq(a.value_hmac.as_bytes(), b.value_hmac.as_bytes())
        });
        out
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The base64 characters of `bytes` that do not depend on the bytes around them, when `shift` bytes come before.
fn base64_core(bytes: &[u8], shift: usize, url: bool) -> Vec<u8> {
    let table: &[u8; 64] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut padded = vec![0_u8; shift];
    padded.extend_from_slice(bytes);
    let mut out = Vec::with_capacity(padded.len().div_ceil(3) * 4);
    for chunk in padded.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |acc, (i, &b)| acc | (u32::from(b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(table[((n >> (18 - 6 * i)) & 63) as usize]);
        }
    }
    // the first characters mix in the prefix bytes; the last one can mix in the next byte
    let head = match shift {
        0 => 0,
        1 => 2,
        _ => 3,
    };
    let tail_bits = (shift + bytes.len()) % 3;
    let tail = usize::from(tail_bits != 0);
    if out.len() <= head + tail {
        return Vec::new();
    }
    out[head..out.len() - tail].to_vec()
}

fn percent(bytes: &[u8], all: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for &b in bytes {
        if !all && (b.is_ascii_alphanumeric() || b"-._~".contains(&b)) {
            out.push(b.to_ascii_lowercase());
        } else {
            out.extend_from_slice(format!("%{b:02x}").as_bytes());
        }
    }
    out
}

/// The scan bounds of plan 34 §1 (`intake.scan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_time: Duration,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            max_bytes: 16 << 20,
            max_depth: 32,
            max_time: Duration::from_secs(2),
        }
    }
}

/// Why input is withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Withheld {
    /// A held value or a token shape.
    Secret(Vec<Hit>),
    /// More bytes than the reservation.
    Oversize,
    /// Nested deeper than the bound.
    TooDeep,
    /// The scan ran out of time.
    Timeout,
    /// The source ACL or the recipient check failed.
    NoAuthority,
}

impl Withheld {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Secret(_) => "SecretMatch",
            Self::Oversize => "ScanOversize",
            Self::TooDeep => "ScanTooDeep",
            Self::Timeout => "ScanTimeout",
            Self::NoAuthority => "NoAuthority",
        }
    }
}

struct Budget<'b> {
    bounds: &'b Bounds,
    deadline: Instant,
    used: usize,
}

impl Budget<'_> {
    fn reserve(&mut self, n: usize) -> Result<(), Withheld> {
        self.used = self.used.saturating_add(n);
        if self.used > self.bounds.max_bytes {
            return Err(Withheld::Oversize);
        }
        if Instant::now() > self.deadline {
            return Err(Withheld::Timeout);
        }
        Ok(())
    }
}

/// Scan one whole text before release.
///
/// # Errors
///
/// Why the text is withheld.
pub fn scan_text(matcher: &Matcher, text: &str, bounds: &Bounds) -> Result<(), Withheld> {
    let mut budget = Budget {
        bounds,
        deadline: Instant::now() + bounds.max_time,
        used: 0,
    };
    budget.reserve(text.len())?;
    found(matcher.hits(text.as_bytes()))
}

fn found(hits: Vec<Hit>) -> Result<(), Withheld> {
    if hits.is_empty() {
        Ok(())
    } else {
        Err(Withheld::Secret(hits))
    }
}

/// Scan a JSON value: keys, strings and numbers. A string that holds JSON is scanned as JSON one level deeper.
///
/// # Errors
///
/// Why the value is withheld.
pub fn scan_json(matcher: &Matcher, value: &Value, bounds: &Bounds) -> Result<(), Withheld> {
    let mut budget = Budget {
        bounds,
        deadline: Instant::now() + bounds.max_time,
        used: 0,
    };
    let mut hits = Vec::new();
    walk(matcher, value, 0, &mut budget, &mut hits)?;
    hits.sort();
    hits.dedup();
    found(hits)
}

fn scan_str(matcher: &Matcher, s: &str, budget: &mut Budget, hits: &mut Vec<Hit>) -> Result<(), Withheld> {
    budget.reserve(s.len())?;
    hits.extend(matcher.hits(s.as_bytes()));
    Ok(())
}

fn walk(
    matcher: &Matcher,
    value: &Value,
    depth: usize,
    budget: &mut Budget,
    hits: &mut Vec<Hit>,
) -> Result<(), Withheld> {
    if depth > budget.bounds.max_depth {
        return Err(Withheld::TooDeep);
    }
    match value {
        Value::String(s) => {
            scan_str(matcher, s, budget, hits)?;
            let t = s.trim_start();
            if t.starts_with('{') || t.starts_with('[') {
                if let Ok(inner) = serde_json::from_str::<Value>(s) {
                    walk(matcher, &inner, depth + 1, budget, hits)?;
                }
            }
        }
        Value::Number(n) => scan_str(matcher, &n.to_string(), budget, hits)?,
        Value::Array(items) => {
            for item in items {
                walk(matcher, item, depth + 1, budget, hits)?;
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                scan_str(matcher, k, budget, hits)?;
                walk(matcher, v, depth + 1, budget, hits)?;
            }
        }
        Value::Bool(_) | Value::Null => {}
    }
    Ok(())
}

/// A stream gate. Push frames as they come; release only what [`Stream::push`] returns.
pub struct Stream<'m> {
    matcher: &'m Matcher,
    budget: usize,
    max_bytes: usize,
    /// Bytes not yet released. It never holds more than the overlap after a push.
    pending: Vec<u8>,
    /// Released bytes kept for the scan window.
    window: Vec<u8>,
    stopped: Option<Withheld>,
}

impl<'m> Stream<'m> {
    #[must_use]
    pub const fn new(matcher: &'m Matcher, bounds: &Bounds) -> Self {
        Self {
            matcher,
            budget: 0,
            max_bytes: bounds.max_bytes,
            pending: Vec::new(),
            window: Vec::new(),
            stopped: None,
        }
    }

    /// Reserve `frame.len()` bytes, scan, and return the bytes that are safe to release. After a hit, the stream
    /// stays stopped.
    ///
    /// # Errors
    ///
    /// Why the stream is withheld.
    pub fn push(&mut self, frame: &[u8]) -> Result<Vec<u8>, Withheld> {
        if let Some(stop) = &self.stopped {
            return Err(stop.clone());
        }
        self.budget = self.budget.saturating_add(frame.len());
        if self.budget > self.max_bytes {
            return Err(self.stop(Withheld::Oversize));
        }
        self.pending.extend_from_slice(frame);
        let keep = self.matcher.overlap();
        let mut view = self.window.clone();
        view.extend_from_slice(&self.pending);
        let hits = self.matcher.hits(&view);
        if !hits.is_empty() {
            self.pending.clear();
            return Err(self.stop(Withheld::Secret(hits)));
        }
        let cut = self.pending.len().saturating_sub(keep);
        let out: Vec<u8> = self.pending.drain(..cut).collect();
        self.window.extend_from_slice(&out);
        let excess = self.window.len().saturating_sub(keep);
        self.window.drain(..excess);
        Ok(out)
    }

    /// The end of the stream: release the held-back bytes.
    ///
    /// # Errors
    ///
    /// The stream was stopped.
    pub fn finish(mut self) -> Result<Vec<u8>, Withheld> {
        if let Some(stop) = self.stopped {
            return Err(stop);
        }
        Ok(std::mem::take(&mut self.pending))
    }

    fn stop(&mut self, why: Withheld) -> Withheld {
        self.stopped = Some(why.clone());
        why
    }
}

/// What one admission is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub source: String,
    pub digest: String,
    pub owner_epoch: i64,
    pub policy_revision: i64,
    pub sink: String,
    /// The live source ACL and recipient check passed.
    pub authorized: bool,
}

/// How a gate call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// A new clean scan.
    Scanned,
    /// Clean evidence for the same epoch and policy.
    Reused,
}

/// The intake gate with its scan evidence.
#[derive(Debug)]
pub struct Gate {
    matcher: Matcher,
    bounds: Bounds,
    evidence: BTreeMap<(String, String, String), (i64, i64)>,
}

impl Gate {
    #[must_use]
    pub const fn new(matcher: Matcher, bounds: Bounds) -> Self {
        Self {
            matcher,
            bounds,
            evidence: BTreeMap::new(),
        }
    }

    /// Admit `content` for `subject`. The live authority is checked on each call, even with clean evidence.
    ///
    /// # Errors
    ///
    /// Why the content is withheld.
    pub fn admit(&mut self, subject: &Subject, content: &str) -> Result<Admission, Withheld> {
        if !subject.authorized {
            return Err(Withheld::NoAuthority);
        }
        let key = (subject.source.clone(), subject.digest.clone(), subject.sink.clone());
        if self.evidence.get(&key) == Some(&(subject.owner_epoch, subject.policy_revision)) {
            return Ok(Admission::Reused);
        }
        self.evidence.remove(&key);
        scan_text(&self.matcher, content, &self.bounds)?;
        self.evidence
            .insert(key, (subject.owner_epoch, subject.policy_revision));
        Ok(Admission::Scanned)
    }

    /// Forget all evidence, for example after the held values change.
    pub fn reset(&mut self) {
        self.evidence.clear();
    }
}

/// The retained fields that SEC-08 scans: entity, primary key fields, text fields.
pub const RETAINED: &[(&str, &[&str], &[&str])] = &[
    (
        "moqui.agent.AgentMessage",
        &["agentMessageId"],
        &["replayJson", "metadataJson"],
    ),
    ("moqui.agent.AgentInput", &["inputId"], &["messageText", "dataJson"]),
    (
        "moqui.agent.AgentRunEvent",
        &["agentRunId", "eventSeq"],
        &["payloadJson"],
    ),
];

/// One nightly result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nightly {
    pub rows: usize,
    /// New late hits, each quarantined with an S0 incident.
    pub quarantined: Vec<String>,
    /// Rows the bounds stopped: they are quarantined too, as an incomplete scan.
    pub incomplete: usize,
}

/// SEC-08: scan retained records, at most `max_rows` per entity. A late hit is quarantined once per source and
/// value, with an S0 incident. Returns the new exposure IDs.
///
/// # Errors
///
/// A database error.
pub fn nightly(
    facade: &EntityFacade,
    matcher: &Matcher,
    bounds: &Bounds,
    max_rows: i64,
    now: i64,
) -> Result<Nightly, Error> {
    let mut report = Nightly::default();
    for (entity, keys, fields) in RETAINED {
        let mut find = facade.find(entity)?.disable_authz().limit(max_rows);
        for key in *keys {
            find = find.order_by(key, false);
        }
        for row in find.list()?.into_values() {
            report.rows += 1;
            let pk = keys
                .iter()
                .map(|k| text_of(&row, k).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("/");
            for field in *fields {
                let Some(text) = text_of(&row, field) else { continue };
                let verdict = match serde_json::from_str::<Value>(&text) {
                    Ok(value) => scan_json(matcher, &value, bounds),
                    Err(_) => scan_text(matcher, &text, bounds),
                };
                let hits = match verdict {
                    Ok(()) => continue,
                    Err(Withheld::Secret(hits)) => hits,
                    Err(_) => {
                        report.incomplete += 1;
                        vec![Hit {
                            value_hmac: String::new(),
                            encoding: Encoding::Shape,
                        }]
                    }
                };
                for hit in hits {
                    if let Some(id) = quarantine(facade, entity, &pk, field, &hit, now)? {
                        report.quarantined.push(id);
                    }
                }
            }
        }
    }
    Ok(report)
}

fn quarantine(
    facade: &EntityFacade,
    entity: &str,
    pk: &str,
    field: &str,
    hit: &Hit,
    now: i64,
) -> Result<Option<String>, Error> {
    in_tx(facade, EXPOSURE, || {
        let seen = facade
            .find(EXPOSURE)?
            .eq("sourceEntity", Field::string(entity))
            .eq("sourcePk", Field::string(pk))
            .eq("sourceField", Field::string(field))
            .eq("valueHmac", Field::string(&hit.value_hmac))
            .disable_authz()
            .one()?;
        if seen.is_some() {
            return Ok(None);
        }
        let resources = format!("{entity}:{pk}:{field}");
        let incident = ops::open_incident(
            facade,
            &ops::IncidentFields {
                severity: ops::Severity::S0,
                class: ops::ErrorClass::SecretExposed,
                scope: ops::ErrorScope::Run,
                evidence_hmac: &hit.value_hmac,
                resource_ids: &resources,
            },
            now,
        )?;
        let mut row = facade.make_value(EXPOSURE)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("sourceEntity", Field::string(entity));
        row.set("sourcePk", Field::string(pk));
        row.set("sourceField", Field::string(field));
        row.set("valueHmac", Field::string(&hit.value_hmac));
        row.set("encoding", Field::string(hit.encoding.as_str()));
        row.set("state", Field::string("quarantined"));
        row.set("incidentId", Field::string(&incident));
        row.set("detectedDate", stamp(now));
        row.create(facade)?;
        Ok(text_of(&row, "exposureId"))
    })
}

/// Is this retained row quarantined? A reader withholds it while any exposure on it is open.
///
/// # Errors
///
/// A database error.
pub fn quarantined(facade: &EntityFacade, entity: &str, pk: &str) -> Result<bool, Error> {
    Ok(!facade
        .find(EXPOSURE)?
        .eq("sourceEntity", Field::string(entity))
        .eq("sourcePk", Field::string(pk))
        .eq("state", Field::string("quarantined"))
        .disable_authz()
        .list()?
        .is_empty())
}

/// Resolve an exposure after its incident records recovery: rotation confirmed and the content corrected.
///
/// # Errors
///
/// A database error.
pub fn resolve(
    facade: &EntityFacade,
    actor: &ops::Actor,
    exposure_id: &str,
    now: i64,
) -> Result<Result<(), ops::OpsRefusal>, Error> {
    if !matches!(actor, ops::Actor::Operator(_)) {
        return Ok(Err(ops::OpsRefusal::NotAuthorized));
    }
    in_tx(facade, EXPOSURE, || {
        let Some(mut row) = facade
            .find(EXPOSURE)?
            .eq("exposureId", Field::string(exposure_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(ops::OpsRefusal::Missing));
        };
        let incident = text_of(&row, "incidentId").unwrap_or_default();
        if !ops::recovered(facade, &incident)? {
            return Ok(Err(ops::OpsRefusal::RecoveryUnchecked { incident_id: incident }));
        }
        row.set("state", Field::string("resolved"));
        row.set("resolvedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(()))
    })
}
