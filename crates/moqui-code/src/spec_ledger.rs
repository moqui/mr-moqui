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

//! The spec ledger (plan 06 §8.1): immutable rule, decision and constraint entries per scope. A new entry for a
//! logical spec names the head it replaces; a stale head is refused with `SpecConflict`, so two concurrent
//! supersessions give one success. Each write holds the scope's fencing lease ([`crate::state_lease`]) and checks it
//! in the same transaction.
//!
//! Each entry stores `envelopeHash`: SHA-256 of `moqui.code.spec.v1` LF RFC 8785 JSON of its immutable fields, and
//! `bodyHash` of its body. The room and spec signer (`record_sign`, plan 07 §6.1) signs the envelope hash. [`verify`]
//! recomputes both hashes and checks the signature on read.
//!
//! Reads apply the source ACL rule (plan 06 §7): a viewer sees an entry only when it holds every ACL of the entry;
//! otherwise the delta gives an ID-only placeholder.

use std::collections::BTreeSet;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};
use sha2::Digest as _;

use crate::state_lease::{self, Lease};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub(crate) const ENTRY: &str = "moqui.agent.code.AgentSpecEntry";
const HEAD: &str = "moqui.agent.code.AgentSpecHead";
const SCOPE: &str = "moqui.agent.code.AgentSpecScope";

/// The lease resource kind of a spec ledger scope.
pub const LEASE_KIND: &str = "spec-scope";
/// The signing domain.
pub const DOMAIN: &str = "moqui.code.spec.v1";
/// The body cap.
pub const BODY_MAX: usize = 32 * 1024;
/// The short text cap, in UTF-8 bytes.
pub const SHORT_MAX: usize = 240;
/// The delta page cap.
pub const PAGE_MAX: i64 = 100;
const KINDS: [&str; 3] = ["rule", "decision", "constraint"];
const ACTIVE: &str = "AgseActive";
const RETRACTED: &str = "AgseRetracted";

/// The lease resource id of a scope.
#[must_use]
pub fn lease_id(scope_kind: &str, scope_id: &str) -> String {
    format!("{scope_kind}:{scope_id}")
}

/// One append.
#[derive(Debug, Clone)]
pub struct Append {
    pub kind: String,
    pub scope_kind: String,
    pub scope_id: String,
    /// The logical spec to replace; `None` starts a new one.
    pub spec_id: Option<String>,
    /// The head the writer read; must be the current head of `spec_id`.
    pub expected_head: Option<String>,
    pub body: String,
    pub short_text: String,
    pub pinned: bool,
    pub author_user_id: String,
    pub author_run_id: Option<String>,
    pub source_acl_ids: BTreeSet<String>,
    pub request_key: String,
}

/// Why an append or retraction is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecRefusal {
    /// The expected head is not the current head; `head` is the current one.
    Conflict { head: Option<String> },
    /// The lease is not the live lease of the scope.
    StaleLease,
    /// The kind is not rule, decision or constraint, or a supersession changes the kind.
    BadKind,
    /// The body or short text is over its cap.
    TooLarge,
    /// The spec is retracted, or a request key is reused with other content.
    Closed,
}

impl SpecRefusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Conflict { .. } => "SpecConflict",
            Self::StaleLease => "StaleLease",
            Self::BadKind => "SpecBadKind",
            Self::TooLarge => "SpecTooLarge",
            Self::Closed => "SpecClosed",
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(bytes))
}

fn acl_text(acls: &BTreeSet<String>) -> String {
    acls.iter().map(String::as_str).collect::<Vec<_>>().join(",")
}

fn acls_of(row: &EntityValue, field: &str) -> BTreeSet<String> {
    text_of(row, field)
        .map(|t| t.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The envelope of a stored entry: every immutable field but the signature, time as epoch milliseconds.
fn envelope(row: &EntityValue) -> Json {
    json!({
        "specEntryId": text_of(row, "specEntryId"),
        "specId": text_of(row, "specId"),
        "kind": text_of(row, "kind"),
        "scopeKind": text_of(row, "scopeKind"),
        "scopeId": text_of(row, "scopeId"),
        "sequenceNum": int_of(row, "sequenceNum"),
        "supersedesSpecEntryId": text_of(row, "supersedesSpecEntryId"),
        "statusId": text_of(row, "statusId"),
        "bodyHash": text_of(row, "bodyHash"),
        "shortText": text_of(row, "shortText"),
        "pinned": text_of(row, "pinned").as_deref() == Some("Y"),
        "authorUserId": text_of(row, "authorUserId"),
        "authorRunId": text_of(row, "authorRunId"),
        "sourceAclIds": acls_of(row, "sourceAclIds").into_iter().collect::<Vec<_>>(),
        "createdDate": millis_of(row, "createdDate"),
    })
}

fn envelope_hash(row: &EntityValue) -> String {
    sha256_hex(format!("{DOMAIN}\n{}", moqui_lib::json::canonical(&envelope(row))).as_bytes())
}

/// Check a stored entry: its body against `bodyHash`, its fields against `envelopeHash`, and its signature with the
/// registered key list.
///
/// # Errors
///
/// A database error.
pub fn verify(facade: &EntityFacade, row: &EntityValue) -> Result<bool, Error> {
    let body = text_of(row, "bodyText").unwrap_or_default();
    let hash = envelope_hash(row);
    if text_of(row, "bodyHash").as_deref() != Some(sha256_hex(body.as_bytes()).as_str())
        || text_of(row, "envelopeHash").as_deref() != Some(hash.as_str())
    {
        return Ok(false);
    }
    crate::record_sign::check(
        facade,
        DOMAIN,
        &text_of(row, "specEntryId").unwrap_or_default(),
        &hash,
        text_of(row, "signingKeyId").as_deref(),
        text_of(row, "signature").as_deref(),
    )
}

fn head_of(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    spec_id: &str,
) -> Result<Option<EntityValue>, Error> {
    facade
        .find(HEAD)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .eq("specId", Value::string(spec_id))
        .for_update(true)
        .disable_authz()
        .one()
}

fn entry(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(ENTRY)?
        .eq("specEntryId", Value::string(id))
        .disable_authz()
        .one()
}

fn ensure_scope(facade: &EntityFacade, scope_kind: &str, scope_id: &str) -> Result<(), Error> {
    if facade
        .find(SCOPE)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .disable_authz()
        .one()?
        .is_some()
    {
        return Ok(());
    }
    let tx = facade.transactions_for(SCOPE)?;
    let _ = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut row = facade.make_value(SCOPE)?;
        row.set("scopeKind", Value::string(scope_kind));
        row.set("scopeId", Value::string(scope_id));
        row.set("lastSequence", Value::I64(0));
        row.create(facade)
    });
    Ok(())
}

/// The next sequence of a scope, under the scope row lock.
fn next_sequence(facade: &EntityFacade, scope_kind: &str, scope_id: &str) -> Result<i64, Error> {
    let mut row = match facade
        .find(SCOPE)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .for_update(true)
        .disable_authz()
        .one()?
    {
        Some(row) => row,
        None => {
            ensure_scope(facade, scope_kind, scope_id)?;
            facade
                .find(SCOPE)?
                .eq("scopeKind", Value::string(scope_kind))
                .eq("scopeId", Value::string(scope_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new(format!("spec scope {scope_kind}/{scope_id} was not created")))?
        }
    };
    let next = int_of(&row, "lastSequence").unwrap_or_default() + 1;
    row.set("lastSequence", Value::I64(next));
    row.update(facade)?;
    Ok(next)
}

struct Write<'a> {
    /// `None` starts a logical spec: its id is the kind and the first entry id.
    spec_id: Option<String>,
    kind: &'a str,
    supersedes: Option<String>,
    status: &'a str,
    body: &'a str,
    short_text: &'a str,
    pinned: bool,
    author_user_id: &'a str,
    author_run_id: Option<&'a str>,
    acls: &'a BTreeSet<String>,
    request_key: &'a str,
}

fn insert(facade: &EntityFacade, scope_kind: &str, scope_id: &str, w: &Write<'_>, now: i64) -> Result<Appended, Error> {
    let seq = next_sequence(facade, scope_kind, scope_id)?;
    let mut row = facade.make_value(ENTRY)?;
    row.set_sequenced_id_primary(facade)?;
    let id = text_of(&row, "specEntryId").unwrap_or_default();
    let spec_id = w.spec_id.clone().unwrap_or_else(|| format!("{}-{id}", w.kind));
    row.set("specId", Value::string(&spec_id));
    row.set("kind", Value::string(w.kind));
    row.set("scopeKind", Value::string(scope_kind));
    row.set("scopeId", Value::string(scope_id));
    row.set("sequenceNum", Value::I64(seq));
    if let Some(prior) = &w.supersedes {
        row.set("supersedesSpecEntryId", Value::string(prior));
    }
    row.set("statusId", Value::string(w.status));
    row.set("bodyText", Value::string(w.body));
    row.set("bodyHash", Value::string(sha256_hex(w.body.as_bytes())));
    row.set("shortText", Value::string(w.short_text));
    row.set("pinned", Value::string(if w.pinned { "Y" } else { "N" }));
    row.set("authorUserId", Value::string(w.author_user_id));
    if let Some(run) = w.author_run_id {
        row.set("authorRunId", Value::string(run));
    }
    row.set("requestKey", Value::string(w.request_key));
    row.set("sourceAclIds", Value::string(acl_text(w.acls)));
    row.set("createdDate", stamp(now));
    let hash = envelope_hash(&row);
    if let Some((key_id, signature)) =
        crate::record_sign::sign(facade, crate::record_sign::ROOM_SPEC, DOMAIN, &id, &hash)?
    {
        row.set("signingKeyId", Value::string(key_id));
        row.set("signature", Value::string(signature));
    }
    row.set("envelopeHash", Value::string(hash));
    row.create(facade)?;

    let head = head_of(facade, scope_kind, scope_id, &spec_id)?;
    let mut head = match head {
        Some(head) => head,
        None => {
            let mut head = facade.make_value(HEAD)?;
            head.set("scopeKind", Value::string(scope_kind));
            head.set("scopeId", Value::string(scope_id));
            head.set("specId", Value::string(&spec_id));
            head
        }
    };
    let exists = head.get("specEntryId").is_some_and(|v| !v.is_null());
    head.set("specEntryId", Value::string(&id));
    head.set("sourceAclIds", Value::string(acl_text(w.acls)));
    if exists {
        head.update(facade)?;
    } else {
        head.create(facade)?;
    }
    Ok(Appended { entry_id: id, spec_id })
}

/// A written entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appended {
    pub entry_id: String,
    pub spec_id: String,
}

/// The entry an earlier call with `request_key` wrote in the scope, for a lost reply.
fn replay(facade: &EntityFacade, scope_kind: &str, scope_id: &str, key: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(ENTRY)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .eq("requestKey", Value::string(key))
        .disable_authz()
        .one()
}

/// Append an entry under `lease` at server time `now`. Returns the new entry id, or the id an earlier call with the
/// same request key and body wrote.
///
/// # Errors
///
/// A database error.
pub fn append(
    facade: &EntityFacade,
    req: &Append,
    lease: &Lease,
    now: i64,
) -> Result<Result<Appended, SpecRefusal>, Error> {
    if !KINDS.contains(&req.kind.as_str()) {
        return Ok(Err(SpecRefusal::BadKind));
    }
    if req.body.len() > BODY_MAX || req.short_text.len() > SHORT_MAX || req.short_text.contains('\n') {
        return Ok(Err(SpecRefusal::TooLarge));
    }
    ensure_scope(facade, &req.scope_kind, &req.scope_id)?;
    in_tx(facade, ENTRY, || {
        if !fenced(facade, req, lease, now)? {
            return Ok(Err(SpecRefusal::StaleLease));
        }
        if let Some(prior) = replay(facade, &req.scope_kind, &req.scope_id, &req.request_key)? {
            let same = text_of(&prior, "bodyHash").as_deref() == Some(sha256_hex(req.body.as_bytes()).as_str());
            return Ok(if same {
                Ok(Appended {
                    entry_id: text_of(&prior, "specEntryId").unwrap_or_default(),
                    spec_id: text_of(&prior, "specId").unwrap_or_default(),
                })
            } else {
                Err(SpecRefusal::Closed)
            });
        }
        let (spec_id, supersedes) = match &req.spec_id {
            None => {
                if req.expected_head.is_some() {
                    return Ok(Err(SpecRefusal::Conflict { head: None }));
                }
                (None, None)
            }
            Some(spec_id) => {
                let head = head_of(facade, &req.scope_kind, &req.scope_id, spec_id)?;
                let current = head.as_ref().and_then(|h| text_of(h, "specEntryId"));
                if current.is_none() || current != req.expected_head {
                    return Ok(Err(SpecRefusal::Conflict { head: current }));
                }
                let prior = entry(facade, current.as_deref().unwrap_or_default())?
                    .ok_or_else(|| Error::new("a spec head names a missing entry"))?;
                if text_of(&prior, "kind").as_deref() != Some(req.kind.as_str()) {
                    return Ok(Err(SpecRefusal::BadKind));
                }
                if text_of(&prior, "statusId").as_deref() == Some(RETRACTED) {
                    return Ok(Err(SpecRefusal::Closed));
                }
                (Some(spec_id.clone()), current)
            }
        };
        let id = insert(
            facade,
            &req.scope_kind,
            &req.scope_id,
            &Write {
                spec_id,
                kind: &req.kind,
                supersedes,
                status: ACTIVE,
                body: &req.body,
                short_text: &req.short_text,
                pinned: req.pinned,
                author_user_id: &req.author_user_id,
                author_run_id: req.author_run_id.as_deref(),
                acls: &req.source_acl_ids,
                request_key: &req.request_key,
            },
            now,
        )?;
        Ok(Ok(id))
    })
}

fn fenced(facade: &EntityFacade, req: &Append, lease: &Lease, now: i64) -> Result<bool, Error> {
    if lease.resource_kind != LEASE_KIND || lease.resource_id != lease_id(&req.scope_kind, &req.scope_id) {
        return Ok(false);
    }
    Ok(state_lease::check(facade, lease, now)?.is_ok())
}

/// Append a retraction of `spec_id`, bound to `expected_head` and carrying its ACLs. The owner route calls it.
///
/// # Errors
///
/// A database error.
pub fn retract(
    facade: &EntityFacade,
    req: &Append,
    lease: &Lease,
    now: i64,
) -> Result<Result<Appended, SpecRefusal>, Error> {
    let Some(spec_id) = req.spec_id.clone() else {
        return Ok(Err(SpecRefusal::Conflict { head: None }));
    };
    ensure_scope(facade, &req.scope_kind, &req.scope_id)?;
    in_tx(facade, ENTRY, || {
        if !fenced(facade, req, lease, now)? {
            return Ok(Err(SpecRefusal::StaleLease));
        }
        let head = head_of(facade, &req.scope_kind, &req.scope_id, &spec_id)?;
        let current = head.as_ref().and_then(|h| text_of(h, "specEntryId"));
        if current.is_none() || current != req.expected_head {
            return Ok(Err(SpecRefusal::Conflict { head: current }));
        }
        let prior = entry(facade, current.as_deref().unwrap_or_default())?
            .ok_or_else(|| Error::new("a spec head names a missing entry"))?;
        if text_of(&prior, "statusId").as_deref() == Some(RETRACTED) {
            return Ok(Err(SpecRefusal::Closed));
        }
        let mut acls = acls_of(&prior, "sourceAclIds");
        acls.extend(req.source_acl_ids.iter().cloned());
        let kind = text_of(&prior, "kind").unwrap_or_default();
        let id = insert(
            facade,
            &req.scope_kind,
            &req.scope_id,
            &Write {
                spec_id: Some(spec_id),
                kind: &kind,
                supersedes: current,
                status: RETRACTED,
                body: &req.body,
                short_text: &req.short_text,
                pinned: false,
                author_user_id: &req.author_user_id,
                author_run_id: req.author_run_id.as_deref(),
                acls: &acls,
                request_key: &req.request_key,
            },
            now,
        )?;
        Ok(Ok(id))
    })
}

/// One delta page.
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    /// Verified entries, or `{"specEntryId", "sequenceNum", "restricted": true}` placeholders, ascending.
    pub entries: Vec<Json>,
    /// The cursor of the next page.
    pub next: i64,
    /// The high-water mark captured on the first page; later pages keep it.
    pub high_water: i64,
}

/// The entries of a scope after `after`, up to `limit` (at most [`PAGE_MAX`]) and not past `high_water` (captured
/// now when `None`). A corrupt entry is an error.
///
/// # Errors
///
/// A database error, or an entry that fails [`verify`].
pub fn delta(
    facade: &EntityFacade,
    scope_kind: &str,
    scope_id: &str,
    viewer_acls: &BTreeSet<String>,
    after: i64,
    limit: i64,
    high_water: Option<i64>,
) -> Result<Delta, Error> {
    let high_water = match high_water {
        Some(mark) => mark,
        None => facade
            .find(SCOPE)?
            .eq("scopeKind", Value::string(scope_kind))
            .eq("scopeId", Value::string(scope_id))
            .disable_authz()
            .one()?
            .and_then(|row| int_of(&row, "lastSequence"))
            .unwrap_or_default(),
    };
    let rows = facade
        .find(ENTRY)?
        .eq("scopeKind", Value::string(scope_kind))
        .eq("scopeId", Value::string(scope_id))
        .condition(Condition::greater("sequenceNum", Value::I64(after)))
        .condition(Condition::less_equal("sequenceNum", Value::I64(high_water)))
        .order_by("sequenceNum", false)
        .limit(limit.clamp(1, PAGE_MAX))
        .disable_authz()
        .list()?;
    let mut entries = Vec::new();
    let mut next = after;
    for row in rows.iter() {
        let id = text_of(row, "specEntryId").unwrap_or_default();
        if !verify(facade, row)? {
            crate::record_sign::corrupt(facade, DOMAIN, &id)?;
            return Err(Error::new(format!("spec entry {id} fails verification")));
        }
        let seq = int_of(row, "sequenceNum").unwrap_or_default();
        next = seq;
        if acls_of(row, "sourceAclIds").is_subset(viewer_acls) {
            let mut view = envelope(row);
            view["body"] = json!(text_of(row, "bodyText").unwrap_or_default());
            entries.push(view);
        } else {
            entries.push(json!({"specEntryId": id, "sequenceNum": seq, "restricted": true}));
        }
    }
    Ok(Delta {
        entries,
        next,
        high_water,
    })
}

#[cfg(test)]
#[path = "spec_ledger_tests.rs"]
mod tests;
