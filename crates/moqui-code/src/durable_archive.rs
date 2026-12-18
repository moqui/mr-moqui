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

//! DE2 archive of closed durable journals (plan 20 §3.8, plan 28 §6).
//!
//! 1. [`archive`] copies a closed run, its journal, its signals and its child IDs into one JSON body with a hash.
//! 2. The caller stores the archive (blob storage, outside this module).
//! 3. [`prune`] checks the hold, checks the hash, rebuilds the archive from the live rows, and deletes the journal
//!    only when the two match.
//! 4. [`read`] returns the body only to the run's original scope, and only when the hash still matches.

use serde_json::{json, Value};

use super::durable::{canonical_hash, StepState, Store};

/// One archived run.
#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    pub job_run_id: String,
    /// The access scope of the run at start. A read from another scope is refused.
    pub scope: String,
    pub body: Value,
    /// [`canonical_hash`] of `body`.
    pub hash: String,
}

/// Why an archive step is refused. Nothing is deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveRefusal {
    NoRun,
    /// The run is not closed, or a child is open.
    Open,
    /// The archive hash, or the archive against the live rows, does not match.
    Mismatch,
    /// A legal hold keeps the journal.
    Held,
    /// The reader is not in the run's scope.
    Forbidden,
    /// The store refused the delete.
    Unavailable,
}

fn state_json(state: &StepState) -> Value {
    match state {
        StepState::Pending { deadline } => json!({ "pending": deadline }),
        StepState::Prepared => json!("prepared"),
        StepState::Dispatching => json!("dispatching"),
        StepState::Resolved(value) => json!({ "resolved": value }),
    }
}

/// Build the archive of a closed run from the store.
///
/// # Errors
///
/// The run is missing or open, or has an open child.
pub fn archive(store: &dyn Store, job_run_id: &str) -> Result<Archive, ArchiveRefusal> {
    let run = store.run(job_run_id).ok_or(ArchiveRefusal::NoRun)?;
    let children = store.children(job_run_id);
    if !run.status.terminal() || children.iter().any(|c| !c.status.terminal()) {
        return Err(ArchiveRefusal::Open);
    }
    let steps = store.steps(job_run_id);
    let mut child_ids: Vec<String> = children.into_iter().map(|c| c.job_run_id).collect();
    child_ids.sort();
    let body = json!({
        "run": {
            "jobRunId": run.job_run_id,
            "service": run.service,
            "digest": run.digest,
            "scope": run.scope,
            "businessKey": run.business_key,
            "requestKey": run.request_key,
            "inputHash": run.input_hash,
            "params": run.params,
            "origin": run.origin,
            "status": format!("{:?}", run.status),
            "attempt": run.attempt,
            "result": run.result,
            "reason": run.reason,
            "parent": run.parent,
            "continuedFrom": run.continued_from,
        },
        "steps": steps.iter().map(|s| json!({
            "seq": s.seq,
            "stepId": s.step_id,
            "kind": format!("{:?}", s.kind),
            "argsHash": s.args_hash,
            "opKey": s.op_key,
            "state": state_json(&s.state),
        })).collect::<Vec<_>>(),
        "signals": store.signals(job_run_id).iter().map(|s| json!({
            "seq": s.seq,
            "key": s.key,
            "name": s.name,
            "payload": s.payload,
        })).collect::<Vec<_>>(),
        "children": child_ids,
    });
    Ok(Archive {
        job_run_id: run.job_run_id,
        scope: run.scope,
        hash: canonical_hash(&body),
        body,
    })
}

/// Whether the stored hash still matches the body.
#[must_use]
pub fn verify(archive: &Archive) -> bool {
    canonical_hash(&archive.body) == archive.hash
}

/// Delete the live journal of an archived run. The run row stays. `held` is the legal hold state of the run.
///
/// # Errors
///
/// A hold, a mismatch between the archive and the live rows, or a refused delete. Nothing is deleted.
pub fn prune(store: &mut dyn Store, archive: &Archive, held: bool) -> Result<(), ArchiveRefusal> {
    if held {
        return Err(ArchiveRefusal::Held);
    }
    if !verify(archive) {
        return Err(ArchiveRefusal::Mismatch);
    }
    let live = self::archive(store, &archive.job_run_id)?;
    if live.hash != archive.hash || live.scope != archive.scope {
        return Err(ArchiveRefusal::Mismatch);
    }
    if store.prune(&archive.job_run_id) {
        Ok(())
    } else {
        Err(ArchiveRefusal::Unavailable)
    }
}

/// The archived body, for a reader in the run's original scope.
///
/// # Errors
///
/// The reader is in another scope, or the hash does not match.
pub fn read<'a>(archive: &'a Archive, reader_scope: &str) -> Result<&'a Value, ArchiveRefusal> {
    if reader_scope != archive.scope {
        return Err(ArchiveRefusal::Forbidden);
    }
    if !verify(archive) {
        return Err(ArchiveRefusal::Mismatch);
    }
    Ok(&archive.body)
}
