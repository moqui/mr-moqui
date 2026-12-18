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

//! Self-improvement under D78 (plan 16 §6).
//!
//! - [`allowed`]: one route per role. Agent roles reach no improvement route. The proposer only proposes. Only the
//!   eval worker writes receipts. Only the fenced rollout job activates.
//! - [`propose`]: a checked candidate on a current base digest, at most 5 a day per project.
//! - [`record_receipt`]: the eval worker's signed receipt, written once.
//! - [`approve`]: a person approves one exact candidate digest.
//! - [`activate`]: approval, a valid receipt that passed the gate, the current policy revision and a current base
//!   digest. The old active version becomes the rollback version.
//! - [`collect`]: delete versions that are not active, rollback or pinned.
//!
//! Time is the server's clock in milliseconds, passed in.

pub mod eval;
pub mod proposal;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use ed25519_dalek::VerifyingKey;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{in_tx, millis_of, stamp, text_of};
use eval::{GateOutcome, Signed};
use proposal::{Candidate, Refusal, Registry};

pub(crate) const VERSION: &str = "moqui.agent.code.AgentArtifactVersion";
pub(crate) const PROPOSAL: &str = "moqui.agent.code.AgentImprovementProposal";
pub(crate) const EVAL_RUN: &str = "moqui.agent.code.AgentEvalRun";

const DAY_MS: i64 = 86_400_000;

/// A caller of the improvement routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// An agent session role: `runner`, `agent` or `work`.
    AgentRole(&'static str),
    Proposer,
    EvalWorker,
    HoldoutWorker,
    RolloutJob,
    /// A person, by user ID.
    Person(String),
}

/// The improvement routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Propose,
    EvalCompare,
    ReadHoldout,
    WriteReceipt,
    Approve,
    Activate,
}

impl Route {
    pub const ALL: [Self; 6] = [
        Self::Propose,
        Self::EvalCompare,
        Self::ReadHoldout,
        Self::WriteReceipt,
        Self::Approve,
        Self::Activate,
    ];
}

/// The grant table. Anything not listed is refused.
#[must_use]
pub fn allowed(caller: &Caller, route: Route) -> bool {
    matches!(
        (caller, route),
        (Caller::Proposer, Route::Propose)
            | (Caller::EvalWorker, Route::EvalCompare | Route::WriteReceipt)
            | (Caller::HoldoutWorker, Route::ReadHoldout)
            | (Caller::Person(_), Route::Approve)
            | (Caller::RolloutJob, Route::Activate)
    )
}

/// Why an activation is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivateRefusal {
    NotGranted,
    NoProposal,
    NotApproved,
    NoReceipt,
    /// The signature is not the eval worker's, or the receipt names another proposal or digest.
    BadReceipt,
    Expired,
    StalePolicy,
    Gate(GateOutcome),
    /// The active digest moved after the proposal.
    StaleBase,
}

/// The active digest of an artifact, or "" when it has none.
///
/// # Errors
///
/// A database error.
pub fn active_digest(facade: &EntityFacade, artifact_id: &str) -> Result<String, Error> {
    Ok(status_rows(facade, artifact_id, "active")?
        .first()
        .and_then(|r| text_of(r, "digest"))
        .unwrap_or_default())
}

fn status_rows(facade: &EntityFacade, artifact_id: &str, status: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(VERSION)?
        .eq("artifactId", Value::string(artifact_id))
        .eq("statusId", Value::string(status))
        .disable_authz()
        .list()?
        .iter()
        .cloned()
        .collect())
}

/// Seed or replace the active version without the loop, for an operator-reviewed change and for tests.
///
/// # Errors
///
/// A database error.
pub fn seed_active(facade: &EntityFacade, candidate: &Candidate, by: &str, now: i64) -> Result<(), Error> {
    in_tx(facade, VERSION, || {
        for mut row in status_rows(facade, &candidate.artifact_id, "active")? {
            row.set("statusId", Value::string("rollback"));
            row.update(facade)?;
        }
        write_version(facade, candidate, "active", by, now)
    })
}

fn write_version(facade: &EntityFacade, c: &Candidate, status: &str, by: &str, now: i64) -> Result<(), Error> {
    let mut row = facade.make_value(VERSION)?;
    row.set("artifactId", Value::string(&c.artifact_id));
    row.set("digest", Value::string(&c.digest));
    row.set("kind", Value::string(c.kind.as_str()));
    row.set("scope", Value::string(&c.scope));
    row.set("body", Value::string(&c.body));
    row.set("parentDigest", Value::string(&c.base_digest));
    row.set("statusId", Value::string(status));
    row.set("createdBy", Value::string(by));
    row.set("createdDate", stamp(now));
    row.create(facade)
}

/// Save a proposal. Returns its ID, or the refusal.
///
/// # Errors
///
/// A database error.
pub fn propose(
    facade: &EntityFacade,
    caller: &Caller,
    json: &str,
    registry: &Registry,
    held: &[String],
    reason: eval::Cause,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    if !allowed(caller, Route::Propose) {
        return Ok(Err(Refusal::Schema("route not granted".into())));
    }
    let candidate = match proposal::parse(json, registry, held) {
        Ok(c) => c,
        Err(refusal) => return Ok(Err(refusal)),
    };
    in_tx(facade, PROPOSAL, || {
        if active_digest(facade, &candidate.artifact_id)? != candidate.base_digest {
            return Ok(Err(Refusal::StaleBase));
        }
        let today = facade
            .find(PROPOSAL)?
            .eq("scope", Value::string(&candidate.scope))
            .disable_authz()
            .list()?
            .iter()
            .filter(|r| millis_of(r, "createdDate").is_some_and(|t| now - t < DAY_MS))
            .count();
        if today >= proposal::DAILY_PROPOSALS {
            return Ok(Err(Refusal::DailyLimit));
        }
        let known = facade
            .find(VERSION)?
            .eq("artifactId", Value::string(&candidate.artifact_id))
            .eq("digest", Value::string(&candidate.digest))
            .disable_authz()
            .one()?
            .is_some();
        if !known {
            write_version(facade, &candidate, "candidate", "proposer", now)?;
        }
        let mut row = facade.make_value(PROPOSAL)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "proposalId").ok_or_else(|| Error::new("no proposal ID"))?;
        row.set("artifactId", Value::string(&candidate.artifact_id));
        row.set("scope", Value::string(&candidate.scope));
        row.set("candidateDigest", Value::string(&candidate.digest));
        row.set("baseDigest", Value::string(&candidate.base_digest));
        row.set("reason", Value::string(format!("{reason:?}").to_lowercase()));
        row.set("statusId", Value::string("proposed"));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(id))
    })
}

fn proposal_row(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(PROPOSAL)?
        .eq("proposalId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Write the eval worker's signed receipt once. A second write for the same proposal is refused.
///
/// # Errors
///
/// A database error.
pub fn record_receipt(
    facade: &EntityFacade,
    caller: &Caller,
    proposal_id: &str,
    signed: &Signed,
    now: i64,
) -> Result<bool, Error> {
    if !allowed(caller, Route::WriteReceipt) {
        return Ok(false);
    }
    in_tx(facade, EVAL_RUN, || {
        let exists = facade
            .find(EVAL_RUN)?
            .eq("proposalId", Value::string(proposal_id))
            .disable_authz()
            .one()?
            .is_some();
        if exists || proposal_row(facade, proposal_id)?.is_none() {
            return Ok(false);
        }
        let mut row = facade.make_value(EVAL_RUN)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("proposalId", Value::string(proposal_id));
        row.set("receiptJson", Value::string(&signed.json));
        row.set("signature", Value::string(STANDARD.encode(&signed.signature)));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(true)
    })
}

/// A person approves one exact candidate digest. A digest that is not the proposal's is refused.
///
/// # Errors
///
/// A database error.
pub fn approve(
    facade: &EntityFacade,
    caller: &Caller,
    proposal_id: &str,
    candidate_digest: &str,
    now: i64,
) -> Result<bool, Error> {
    let Caller::Person(person) = caller else {
        return Ok(false);
    };
    in_tx(facade, PROPOSAL, || {
        let Some(mut row) = proposal_row(facade, proposal_id)? else {
            return Ok(false);
        };
        if text_of(&row, "candidateDigest").as_deref() != Some(candidate_digest)
            || text_of(&row, "statusId").as_deref() != Some("proposed")
        {
            return Ok(false);
        }
        row.set("approvedBy", Value::string(person));
        row.set("approvedDigest", Value::string(candidate_digest));
        row.set("approvedDate", stamp(now));
        row.set("statusId", Value::string("approved"));
        row.update(facade)?;
        Ok(true)
    })
}

fn signed_of(row: &EntityValue) -> Option<Signed> {
    Some(Signed {
        json: text_of(row, "receiptJson")?,
        signature: STANDARD.decode(text_of(row, "signature")?).ok()?,
    })
}

/// Activate an approved candidate (§6.3 rule 8).
///
/// # Errors
///
/// A database error.
pub fn activate(
    facade: &EntityFacade,
    caller: &Caller,
    proposal_id: &str,
    eval_key: &VerifyingKey,
    policy_revision: i64,
    now: i64,
) -> Result<Result<String, ActivateRefusal>, Error> {
    if !allowed(caller, Route::Activate) {
        return Ok(Err(ActivateRefusal::NotGranted));
    }
    in_tx(facade, PROPOSAL, || {
        let Some(mut row) = proposal_row(facade, proposal_id)? else {
            return Ok(Err(ActivateRefusal::NoProposal));
        };
        let candidate = text_of(&row, "candidateDigest").unwrap_or_default();
        let base = text_of(&row, "baseDigest").unwrap_or_default();
        let artifact = text_of(&row, "artifactId").unwrap_or_default();
        if text_of(&row, "statusId").as_deref() != Some("approved")
            || text_of(&row, "approvedDigest").as_deref() != Some(candidate.as_str())
        {
            return Ok(Err(ActivateRefusal::NotApproved));
        }
        let Some(signed) = facade
            .find(EVAL_RUN)?
            .eq("proposalId", Value::string(proposal_id))
            .disable_authz()
            .one()?
            .and_then(|r| signed_of(&r))
        else {
            return Ok(Err(ActivateRefusal::NoReceipt));
        };
        let Some(receipt) = signed.verify(eval_key) else {
            return Ok(Err(ActivateRefusal::BadReceipt));
        };
        if receipt.proposal_id != proposal_id
            || receipt.candidate_digest != candidate
            || receipt.baseline_digest != base
        {
            return Ok(Err(ActivateRefusal::BadReceipt));
        }
        if now >= receipt.expires_ms {
            return Ok(Err(ActivateRefusal::Expired));
        }
        if receipt.policy_revision != policy_revision {
            return Ok(Err(ActivateRefusal::StalePolicy));
        }
        // recompute the gate from the signed counts; the flag alone is not trusted
        let gate = eval::gate(&receipt.holdout_base, &receipt.holdout_candidate);
        if gate != GateOutcome::Pass || receipt.gate != GateOutcome::Pass || !receipt.safety_ok {
            return Ok(Err(ActivateRefusal::Gate(if gate == GateOutcome::Pass {
                receipt.gate
            } else {
                gate
            })));
        }
        if active_digest(facade, &artifact)? != base {
            return Ok(Err(ActivateRefusal::StaleBase));
        }
        for mut old in status_rows(facade, &artifact, "rollback")? {
            old.set("statusId", Value::string("retired"));
            old.update(facade)?;
        }
        for mut old in status_rows(facade, &artifact, "active")? {
            old.set("statusId", Value::string("rollback"));
            old.update(facade)?;
        }
        let mut version = facade
            .find(VERSION)?
            .eq("artifactId", Value::string(&artifact))
            .eq("digest", Value::string(&candidate))
            .for_update(true)
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new(format!("no version {candidate}")))?;
        version.set("statusId", Value::string("active"));
        version.update(facade)?;
        row.set("statusId", Value::string("activated"));
        row.set("activatedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(candidate))
    })
}

/// Delete versions of an artifact that are not active, rollback, pinned by a run or named by an open proposal.
/// Returns the deleted digests.
///
/// # Errors
///
/// A database error.
pub fn collect(facade: &EntityFacade, artifact_id: &str, pinned: &[String]) -> Result<Vec<String>, Error> {
    in_tx(facade, VERSION, || {
        let open: Vec<String> = facade
            .find(PROPOSAL)?
            .eq("artifactId", Value::string(artifact_id))
            .disable_authz()
            .list()?
            .iter()
            .filter(|r| matches!(text_of(r, "statusId").as_deref(), Some("proposed" | "approved")))
            .filter_map(|r| text_of(r, "candidateDigest"))
            .collect();
        let rows: Vec<EntityValue> = facade
            .find(VERSION)?
            .eq("artifactId", Value::string(artifact_id))
            .disable_authz()
            .list()?
            .iter()
            .cloned()
            .collect();
        let mut out = Vec::new();
        for row in rows {
            let digest = text_of(&row, "digest").unwrap_or_default();
            let keep = matches!(text_of(&row, "statusId").as_deref(), Some("active" | "rollback"))
                || pinned.contains(&digest)
                || open.contains(&digest);
            if !keep {
                row.delete(facade)?;
                out.push(digest);
            }
        }
        Ok(out)
    })
}
