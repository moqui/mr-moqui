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

//! Anchors of the run event chains (plan 07 §6.1 and §6.2). [`seal`] takes the head of each run's chain at a cutoff,
//! builds a Merkle root over them and stores a manifest linked to the anchor before by its hash. [`verify_all`] is
//! the core of `moqui code audit-verify`: it checks the anchor order and links, recomputes each root, and checks that
//! every covered head still matches its run chain. A rewrite of an anchored event fails it.
//!
//! Merkle rules: leaves sorted by `runId` bytes; a leaf is SHA-256 of `0x00` and the RFC 8785 JSON of `{runId,
//! eventSeq, eventHash, terminal}`; a node is SHA-256 of `0x01` and its two child hashes; an unpaired node is paired
//! with itself; the empty root is SHA-256 of `0x02`.
//!
//! Audit streams ([`crate::audit`]) are covered too: each stream head is a leaf with `runId` `audit:<streamId>`.
//!
//! Signature: when the `AgskAnchor` role has a key, [`seal`] signs the manifest hash with it (domain
//! `moqui.code.anchor.v1`, record `<environmentId>/<anchorSeq>`), and the manifest names the key. [`verify_all`]
//! checks it with [`crate::record_sign::check`], so an unsigned anchor fails while `signedRecordsRequired` is on.
//!
//! Not here yet: the create-only object store copy (S3 Object Lock). Until then an anchor is `AgeaSealed`: a signed
//! anchor proves its manifest against the key registry, but the registry itself still lives in the database.

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::json::FIRST_EVENT_HASH;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};
use sha2::Digest as _;

use super::{RUN, RUN_EVENT, TERMINAL};
use crate::record_sign;
use crate::support::{in_tx, int_of, json_of, stamp, text_of};

const ANCHOR: &str = "moqui.agent.code.AgentEventAnchor";
const SEALED: &str = "AgeaSealed";
/// The manifest schema version.
pub const SCHEMA: i64 = 1;

/// One covered run head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaf {
    pub run_id: String,
    pub event_seq: i64,
    pub event_hash: String,
    pub terminal: bool,
}

impl Leaf {
    fn to_json(&self) -> Json {
        json!({"runId": self.run_id, "eventSeq": self.event_seq, "eventHash": self.event_hash, "terminal": self.terminal})
    }

    fn from_json(value: &Json) -> Option<Self> {
        Some(Self {
            run_id: value.get("runId")?.as_str()?.to_string(),
            event_seq: value.get("eventSeq")?.as_i64()?,
            event_hash: value.get("eventHash")?.as_str()?.to_string(),
            terminal: value.get("terminal")?.as_bool()?,
        })
    }
}

fn digest(prefix: u8, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = sha2::Sha256::new();
    hasher.update([prefix]);
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// The Merkle root of `leaves` (sorted here by `runId` bytes), in lowercase hex.
#[must_use]
pub fn merkle_root(leaves: &[Leaf]) -> String {
    let mut sorted: Vec<&Leaf> = leaves.iter().collect();
    sorted.sort_by(|a, b| a.run_id.as_bytes().cmp(b.run_id.as_bytes()));
    let mut level: Vec<[u8; 32]> = sorted
        .iter()
        .map(|leaf| digest(0x00, &[moqui_lib::json::canonical(&leaf.to_json()).as_bytes()]))
        .collect();
    if level.is_empty() {
        return moqui_lib::codec::hex_encode(&digest(0x02, &[]));
    }
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|pair| digest(0x01, &[&pair[0], pair.get(1).unwrap_or(&pair[0])]))
            .collect();
    }
    moqui_lib::codec::hex_encode(&level[0])
}

fn sha256_hex(text: &str) -> String {
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(text.as_bytes()))
}

/// The head of each run's chain at `cutoff_ms`: its last event dated at or before the cutoff.
fn heads(facade: &EntityFacade, cutoff_ms: i64) -> Result<Vec<Leaf>, Error> {
    let runs = facade.find(RUN)?.order_by("agentRunId", false).disable_authz().list()?;
    let mut out = Vec::new();
    for run in runs.iter() {
        let run_id = text_of(run, "agentRunId").unwrap_or_default();
        let head = facade
            .find(RUN_EVENT)?
            .eq("agentRunId", Value::string(&run_id))
            .condition(Condition::less_equal("eventDate", stamp(cutoff_ms)))
            .order_by("eventSeq", true)
            .limit(1)
            .disable_authz()
            .list()?;
        let Some(event) = head.iter().next() else {
            continue;
        };
        let Some(event_hash) = text_of(event, "eventHash") else {
            continue;
        };
        let status = text_of(run, "statusId").unwrap_or_default();
        let last = int_of(run, "lastEventSeq").unwrap_or_default();
        let event_seq = int_of(event, "eventSeq").unwrap_or_default();
        out.push(Leaf {
            run_id,
            event_seq,
            event_hash,
            terminal: TERMINAL.contains(&status.as_str()) && event_seq == last,
        });
    }
    let streams = facade
        .find(crate::audit::STREAM)?
        .order_by("streamId", false)
        .disable_authz()
        .list()?;
    for stream in streams.iter() {
        let stream_id = text_of(stream, "streamId").unwrap_or_default();
        let head = facade
            .find(crate::audit::EVENT)?
            .eq("streamId", Value::string(&stream_id))
            .condition(Condition::less_equal("eventDate", stamp(cutoff_ms)))
            .order_by("auditSeq", true)
            .limit(1)
            .disable_authz()
            .list()?;
        let Some(event) = head.iter().next() else {
            continue;
        };
        out.push(Leaf {
            run_id: format!("{AUDIT_PREFIX}{stream_id}"),
            event_seq: int_of(event, "auditSeq").unwrap_or_default(),
            event_hash: text_of(event, "eventHash").unwrap_or_default(),
            terminal: false,
        });
    }
    Ok(out)
}

/// The leaf `runId` prefix of an audit stream head.
pub const AUDIT_PREFIX: &str = "audit:";

/// The stored hash of the event a leaf covers.
fn stored_hash(facade: &EntityFacade, leaf: &Leaf) -> Result<Option<String>, Error> {
    let stored = if let Some(stream) = leaf.run_id.strip_prefix(AUDIT_PREFIX) {
        facade
            .find(crate::audit::EVENT)?
            .eq("streamId", Value::string(stream))
            .eq("auditSeq", Value::I64(leaf.event_seq))
            .disable_authz()
            .one()?
    } else {
        facade
            .find(RUN_EVENT)?
            .eq("agentRunId", Value::string(&leaf.run_id))
            .eq("eventSeq", Value::I64(leaf.event_seq))
            .disable_authz()
            .one()?
    };
    Ok(stored.and_then(|event| text_of(&event, "eventHash")))
}

/// The first broken sequence of the chain a leaf covers.
fn chain_break(facade: &EntityFacade, leaf: &Leaf) -> Result<Option<i64>, Error> {
    match leaf.run_id.strip_prefix(AUDIT_PREFIX) {
        Some(stream) => crate::audit::verify(facade, stream),
        None => super::chain::verify(facade, &leaf.run_id),
    }
}

/// Seal the next anchor of `environment_id` over the run heads at `cutoff_ms`. Returns the anchor sequence. An
/// interval with no runs still gets an anchor, to show continuity.
///
/// # Errors
///
/// A database error, or a cutoff before the last anchor's.
pub fn seal(facade: &EntityFacade, environment_id: &str, cutoff_ms: i64, now: i64) -> Result<i64, Error> {
    in_tx(facade, ANCHOR, || {
        let last = facade
            .find(ANCHOR)?
            .eq("environmentId", Value::string(environment_id))
            .order_by("anchorSeq", true)
            .limit(1)
            .for_update(true)
            .disable_authz()
            .list()?;
        let last = last.iter().next();
        if let Some(prior) = last {
            let prior_cutoff = json_of(prior, "manifestJson")["cutoffMs"].as_i64().unwrap_or_default();
            if cutoff_ms < prior_cutoff {
                return Err(Error::new("an anchor cutoff cannot go back"));
            }
        }
        let seq = last.and_then(|row| int_of(row, "anchorSeq")).unwrap_or_default() + 1;
        let previous = last
            .and_then(|row| text_of(row, "manifestHash"))
            .unwrap_or_else(|| FIRST_EVENT_HASH.to_string());
        let leaves = heads(facade, cutoff_ms)?;
        let root = merkle_root(&leaves);
        let key_id = record_sign::active_key_id(facade, record_sign::ANCHOR)?;
        let manifest = json!({
            "schemaVersion": SCHEMA,
            "environmentId": environment_id,
            "anchorSeq": seq,
            "previousAnchorHash": previous,
            "cutoffMs": cutoff_ms,
            "leafCount": leaves.len(),
            "rootHash": root,
            "keyId": key_id,
            "leaves": leaves.iter().map(Leaf::to_json).collect::<Vec<_>>(),
        });
        let text = moqui_lib::json::canonical(&manifest);
        let mut row = facade.make_value(ANCHOR)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("environmentId", Value::string(environment_id));
        row.set("anchorSeq", Value::I64(seq));
        row.set("previousAnchorHash", Value::string(&previous));
        row.set("cutoffDate", stamp(cutoff_ms));
        row.set("leafCount", Value::I64(i64::try_from(leaves.len()).unwrap_or(i64::MAX)));
        row.set("rootHash", Value::string(&root));
        let manifest_hash = sha256_hex(&text);
        let record_id = format!("{environment_id}/{seq}");
        let signed = record_sign::sign(
            facade,
            record_sign::ANCHOR,
            record_sign::ANCHOR_DOMAIN,
            &record_id,
            &manifest_hash,
        )?;
        if signed.as_ref().map(|(id, _)| id) != key_id.as_ref() {
            return Err(Error::new("the anchor key changed while sealing"));
        }
        if let Some((id, signature)) = signed {
            row.set("keyId", Value::string(id));
            row.set("signature", Value::string(signature));
        }
        row.set("manifestHash", Value::string(manifest_hash));
        row.set("manifestJson", Value::string(text));
        row.set("statusId", Value::string(SEALED));
        row.set("publishedDate", stamp(now));
        row.create(facade)?;
        Ok(seq)
    })
}

/// What [`verify_all`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The anchors checked.
    pub anchors: usize,
    /// The highest anchor sequence that verified with every one before it.
    pub last_verified: i64,
    /// The covered heads per run: the highest anchored event sequence.
    pub coverage: BTreeMap<String, i64>,
    /// One line per failure; empty when all verified.
    pub failures: Vec<String>,
}

/// Verify every anchor of `environment_id` in order, and every covered head against its run chain.
///
/// # Errors
///
/// A database error.
pub fn verify_all(facade: &EntityFacade, environment_id: &str) -> Result<Report, Error> {
    let rows = facade
        .find(ANCHOR)?
        .eq("environmentId", Value::string(environment_id))
        .order_by("anchorSeq", false)
        .disable_authz()
        .list()?;
    let mut report = Report::default();
    let mut previous = FIRST_EVENT_HASH.to_string();
    let mut chains: BTreeMap<String, Option<i64>> = BTreeMap::new();
    for (n, row) in rows.iter().enumerate() {
        report.anchors += 1;
        let seq = int_of(row, "anchorSeq").unwrap_or_default();
        let mut fail = |what: String| report.failures.push(format!("anchor {seq}: {what}"));
        let text = text_of(row, "manifestJson").unwrap_or_default();
        let manifest: Json = serde_json::from_str(&text).unwrap_or(Json::Null);
        let expected_seq = i64::try_from(n).unwrap_or(i64::MAX) + 1;
        if seq != expected_seq {
            fail(format!("sequence gap, expected {expected_seq}"));
        }
        if text_of(row, "manifestHash").as_deref() != Some(sha256_hex(&text).as_str())
            || moqui_lib::json::canonical(&manifest) != text
        {
            fail("the manifest does not match its hash".into());
        }
        if manifest["previousAnchorHash"].as_str() != Some(previous.as_str())
            || text_of(row, "previousAnchorHash").as_deref() != Some(previous.as_str())
        {
            fail("the link to the anchor before is broken".into());
        }
        let key_id = text_of(row, "keyId");
        if manifest["keyId"].as_str() != key_id.as_deref() {
            fail("the manifest names another key".into());
        }
        let signed = record_sign::check(
            facade,
            record_sign::ANCHOR_DOMAIN,
            &format!("{environment_id}/{seq}"),
            &text_of(row, "manifestHash").unwrap_or_default(),
            key_id.as_deref(),
            text_of(row, "signature").as_deref(),
        )?;
        if !signed {
            fail("the signature does not verify".into());
        }
        let leaves: Vec<Leaf> = manifest["leaves"]
            .as_array()
            .map(|a| a.iter().filter_map(Leaf::from_json).collect())
            .unwrap_or_default();
        let root = merkle_root(&leaves);
        if manifest["rootHash"].as_str() != Some(root.as_str())
            || text_of(row, "rootHash").as_deref() != Some(root.as_str())
        {
            fail("the Merkle root does not match the leaves".into());
        }
        for leaf in &leaves {
            match stored_hash(facade, leaf)? {
                Some(hash) if hash == leaf.event_hash => {}
                Some(_) => fail(format!("run {} event {} changed", leaf.run_id, leaf.event_seq)),
                None => fail(format!("run {} event {} is missing", leaf.run_id, leaf.event_seq)),
            }
            let broken = match chains.get(&leaf.run_id) {
                Some(broken) => *broken,
                None => {
                    let broken = chain_break(facade, leaf)?;
                    chains.insert(leaf.run_id.clone(), broken);
                    broken
                }
            };
            if let Some(at) = broken.filter(|at| *at <= leaf.event_seq) {
                fail(format!("run {} chain breaks at event {at}", leaf.run_id));
            }
            let covered = report.coverage.entry(leaf.run_id.clone()).or_default();
            *covered = (*covered).max(leaf.event_seq);
        }
        if report.failures.is_empty() {
            report.last_verified = seq;
        }
        previous = text_of(row, "manifestHash").unwrap_or_default();
    }
    Ok(report)
}

#[cfg(test)]
#[path = "anchor_tests.rs"]
mod tests;
