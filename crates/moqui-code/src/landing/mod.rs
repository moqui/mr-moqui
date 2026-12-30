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

//! The landing queue (plan 04 §3, §7.2 and §9): verify, approve and publish through one durable queue per target.
//!
//! - [`enqueue`]: one request per caller key. A reused key with other evidence is refused. An empty patch is
//!   refused before a slot is reserved. Operation ids are reserved per target across open requests.
//! - [`begin_attempt`]: the oldest queued request starts a new attempt with a new attempt id and content fence,
//!   within the speculative depth. It builds on its open predecessor.
//! - [`record_candidate`], [`record_check`] and [`record_approval`]: each result names the exact attempt. A result for
//!   an old attempt is refused. A failed check fails the request and requeues every descendant with a new attempt.
//! - [`publish`]: only the queue head publishes, with a passing receipt and a person's approval of the exact candidate
//!   tuple. An unknown outcome holds the publish slot until [`reconcile`] has proof.
//! - [`cancel`]: the requester or an owner, before publish only.
//!
//! Time is the server's clock in milliseconds, passed in.

pub mod proposal;

use std::path::{Path, PathBuf};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use sha2::{Digest, Sha256};

use crate::support::{in_tx, int_of, stamp, text_of};

pub(crate) const REQUEST: &str = "moqui.agent.code.AgentLandingRequest";
pub(crate) const QUEUE: &str = "moqui.agent.code.AgentLandingQueue";
pub(crate) const RESERVATION: &str = "moqui.agent.code.AgentLandingReservation";

/// `landing.speculativeDepth`: active candidates per target, including the head.
pub const SPECULATIVE_DEPTH: usize = 4;
/// Open requests per target.
pub const MAX_OPEN: usize = 64;

/// The `Aglr` states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Queued,
    Building,
    Verifying,
    Publishing,
    Unknown,
    Landed,
    Refused,
    Failed,
    Cancelled,
}

impl Status {
    pub const ALL: [Self; 9] = [
        Self::Queued,
        Self::Building,
        Self::Verifying,
        Self::Publishing,
        Self::Unknown,
        Self::Landed,
        Self::Refused,
        Self::Failed,
        Self::Cancelled,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "AglrQueued",
            Self::Building => "AglrBuilding",
            Self::Verifying => "AglrVerifying",
            Self::Publishing => "AglrPublishing",
            Self::Unknown => "AglrUnknown",
            Self::Landed => "AglrLanded",
            Self::Refused => "AglrRefused",
            Self::Failed => "AglrFailed",
            Self::Cancelled => "AglrCancelled",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == text)
    }

    #[must_use]
    pub const fn terminal(self) -> bool {
        matches!(self, Self::Landed | Self::Refused | Self::Failed | Self::Cancelled)
    }

    /// Whether the request holds the target's one publish slot.
    #[must_use]
    pub const fn holds_slot(self) -> bool {
        matches!(self, Self::Publishing | Self::Unknown)
    }

    /// Whether the request uses a speculative candidate lane.
    #[must_use]
    pub const fn active(self) -> bool {
        matches!(
            self,
            Self::Building | Self::Verifying | Self::Publishing | Self::Unknown
        )
    }
}

/// Whether the state table in plan 04 §3 permits `from` to `to`.
#[must_use]
pub fn may_move(from: Status, to: Status) -> bool {
    use Status::{Building, Cancelled, Failed, Landed, Publishing, Queued, Refused, Unknown, Verifying};
    // Expiry before dispatch can refuse any waiting request.
    if to == Refused && matches!(from, Queued | Building | Verifying) {
        return true;
    }
    matches!(
        (from, to),
        (Queued, Building | Cancelled)
            | (Building, Verifying | Failed | Cancelled | Queued)
            | (Verifying, Publishing | Failed | Cancelled | Queued)
            | (Publishing, Landed | Unknown | Refused | Queued)
            | (Unknown, Landed | Refused | Queued)
    )
}

/// The frozen source evidence of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub checkpoint_id: String,
    pub tree_hash: String,
    pub ownership_digest: String,
    pub operation_ids: Vec<String>,
    /// The size of the accepted patch, in bytes.
    pub patch_bytes: u64,
}

impl Evidence {
    fn ops_text(&self) -> String {
        self.operation_ids.join("\n")
    }
}

/// A new landing request. The server fills every field from its snapshot.
#[derive(Debug, Clone)]
pub struct EnqueueSpec<'a> {
    pub project_id: &'a str,
    pub conversation_id: &'a str,
    pub work_root_id: &'a str,
    pub user_id: &'a str,
    pub repository_id: &'a str,
    pub target_ref: &'a str,
    pub request_key: &'a str,
    pub policy_source: &'a str,
    pub evidence: Evidence,
    pub expire_ms: i64,
}

/// Why an enqueue was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnqueueRefusal {
    EmptyPatch,
    /// The request key is in use with other evidence.
    KeyReused,
    /// An open request on this target holds the operation id.
    OperationReserved(String),
    QueueFull,
}

/// The result of an enqueue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enqueued {
    New(String),
    /// An exact idempotency match: the existing request.
    Existing(String),
}

fn ensure_queue(facade: &EntityFacade, repository: &str, target: &str, now: i64) -> Result<(), Error> {
    if facade
        .find(QUEUE)?
        .eq("repositoryId", Value::string(repository))
        .eq("targetRef", Value::string(target))
        .disable_authz()
        .one()?
        .is_some()
    {
        return Ok(());
    }
    let tx = facade.transactions_for(QUEUE)?;
    let _ = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut row = facade.make_value(QUEUE)?;
        row.set("repositoryId", Value::string(repository));
        row.set("targetRef", Value::string(target));
        row.set("nextSeq", Value::I64(1));
        row.set("publishFence", Value::I64(0));
        row.set("lastUpdated", stamp(now));
        row.create(facade)
    });
    Ok(())
}

fn queue_row(facade: &EntityFacade, repository: &str, target: &str, now: i64) -> Result<EntityValue, Error> {
    if let Some(row) = facade
        .find(QUEUE)?
        .eq("repositoryId", Value::string(repository))
        .eq("targetRef", Value::string(target))
        .for_update(true)
        .disable_authz()
        .one()?
    {
        return Ok(row);
    }
    ensure_queue(facade, repository, target, now)?;
    facade
        .find(QUEUE)?
        .eq("repositoryId", Value::string(repository))
        .eq("targetRef", Value::string(target))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new("no landing queue row"))
}

fn target_rows(facade: &EntityFacade, repository: &str, target: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(REQUEST)?
        .eq("repositoryId", Value::string(repository))
        .eq("targetRef", Value::string(target))
        .order_by("queueSeq", false)
        .disable_authz()
        .list()?
        .iter()
        .cloned()
        .collect())
}

fn status_of(row: &EntityValue) -> Status {
    text_of(row, "statusId")
        .and_then(|s| Status::parse(&s))
        .unwrap_or(Status::Refused)
}

fn open(row: &EntityValue) -> bool {
    !status_of(row).terminal()
}

/// Add a request to its target's queue.
///
/// # Errors
///
/// A database error.
pub fn enqueue(
    facade: &EntityFacade,
    spec: &EnqueueSpec<'_>,
    now: i64,
) -> Result<Result<Enqueued, EnqueueRefusal>, Error> {
    ensure_queue(facade, spec.repository_id, spec.target_ref, now)?;
    in_tx(facade, REQUEST, || {
        let mut queue = queue_row(facade, spec.repository_id, spec.target_ref, now)?;
        let rows = target_rows(facade, spec.repository_id, spec.target_ref)?;
        if let Some(row) = rows
            .iter()
            .find(|r| text_of(r, "requestKey").as_deref() == Some(spec.request_key))
        {
            let same = text_of(row, "checkpointId").as_deref() == Some(spec.evidence.checkpoint_id.as_str())
                && text_of(row, "sourceWorktreeTreeHash").as_deref() == Some(spec.evidence.tree_hash.as_str())
                && text_of(row, "ownershipDigest").as_deref() == Some(spec.evidence.ownership_digest.as_str())
                && text_of(row, "operationIdsJson").unwrap_or_default() == spec.evidence.ops_text();
            let id = text_of(row, "landingId").unwrap_or_default();
            return Ok(if same {
                Ok(Enqueued::Existing(id))
            } else {
                Err(EnqueueRefusal::KeyReused)
            });
        }
        if spec.evidence.patch_bytes == 0 || spec.evidence.operation_ids.is_empty() {
            return Ok(Err(EnqueueRefusal::EmptyPatch));
        }
        if rows.iter().filter(|r| open(r)).count() >= MAX_OPEN {
            return Ok(Err(EnqueueRefusal::QueueFull));
        }
        for op in &spec.evidence.operation_ids {
            let held = facade
                .find(RESERVATION)?
                .eq("repositoryId", Value::string(spec.repository_id))
                .eq("targetRef", Value::string(spec.target_ref))
                .eq("operationId", Value::string(op))
                .disable_authz()
                .one()?;
            if held.is_some() {
                return Ok(Err(EnqueueRefusal::OperationReserved(op.clone())));
            }
        }
        let seq = int_of(&queue, "nextSeq").unwrap_or(1);
        queue.set("nextSeq", Value::I64(seq + 1));
        queue.set("lastUpdated", stamp(now));
        queue.update(facade)?;
        let mut row = facade.make_value(REQUEST)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "landingId").ok_or_else(|| Error::new("no landing ID"))?;
        for (field, value) in [
            ("projectId", spec.project_id),
            ("conversationId", spec.conversation_id),
            ("workRootId", spec.work_root_id),
            ("requestedByUserId", spec.user_id),
            ("repositoryId", spec.repository_id),
            ("targetRef", spec.target_ref),
            ("requestKey", spec.request_key),
            ("policySourceCommitId", spec.policy_source),
            ("checkpointId", spec.evidence.checkpoint_id.as_str()),
            ("sourceWorktreeTreeHash", spec.evidence.tree_hash.as_str()),
            ("ownershipDigest", spec.evidence.ownership_digest.as_str()),
            ("statusId", Status::Queued.as_str()),
        ] {
            row.set(field, Value::string(value));
        }
        row.set("operationIdsJson", Value::string(spec.evidence.ops_text()));
        row.set("queueSeq", Value::I64(seq));
        row.set("attempt", Value::I64(0));
        row.set("fenceGeneration", Value::I64(0));
        row.set("requestedDate", stamp(now));
        row.set("expireDate", stamp(spec.expire_ms));
        row.create(facade)?;
        for op in &spec.evidence.operation_ids {
            let mut r = facade.make_value(RESERVATION)?;
            r.set("repositoryId", Value::string(spec.repository_id));
            r.set("targetRef", Value::string(spec.target_ref));
            r.set("operationId", Value::string(op));
            r.set("landingId", Value::string(&id));
            r.create(facade)?;
        }
        Ok(Ok(Enqueued::New(id)))
    })
}

fn load_for_update(facade: &EntityFacade, landing_id: &str) -> Result<EntityValue, Error> {
    facade
        .find(REQUEST)?
        .eq("landingId", Value::string(landing_id))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("no landing request {landing_id}")))
}

/// A view of one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landing {
    pub landing_id: String,
    pub status: Status,
    pub queue_seq: i64,
    pub attempt: i64,
    pub attempt_id: Option<String>,
    pub fence_generation: i64,
    pub predecessor: Option<String>,
    pub expected_base: Option<String>,
    pub candidate_commit: Option<String>,
    pub reason: Option<String>,
}

/// Load one request.
///
/// # Errors
///
/// A database error, or no such request.
pub fn load(facade: &EntityFacade, landing_id: &str) -> Result<Landing, Error> {
    let row = facade
        .find(REQUEST)?
        .eq("landingId", Value::string(landing_id))
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("no landing request {landing_id}")))?;
    Ok(Landing {
        landing_id: landing_id.to_owned(),
        status: status_of(&row),
        queue_seq: int_of(&row, "queueSeq").unwrap_or(0),
        attempt: int_of(&row, "attempt").unwrap_or(0),
        attempt_id: text_of(&row, "landingAttemptId"),
        fence_generation: int_of(&row, "fenceGeneration").unwrap_or(0),
        predecessor: text_of(&row, "predecessorLandingId"),
        expected_base: text_of(&row, "expectedBaseCommitId"),
        candidate_commit: text_of(&row, "candidateCommitId"),
        reason: text_of(&row, "reasonCode"),
    })
}

fn release(facade: &EntityFacade, row: &EntityValue) -> Result<(), Error> {
    let id = text_of(row, "landingId").unwrap_or_default();
    for r in facade
        .find(RESERVATION)?
        .eq("landingId", Value::string(&id))
        .disable_authz()
        .list()?
        .iter()
    {
        r.clone().delete(facade)?;
    }
    Ok(())
}

fn settle(
    facade: &EntityFacade,
    row: &mut EntityValue,
    to: Status,
    reason: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    let from = status_of(row);
    if !may_move(from, to) {
        return Err(Error::new(format!(
            "landing cannot move from {} to {}",
            from.as_str(),
            to.as_str()
        )));
    }
    row.set("statusId", Value::string(to.as_str()));
    if let Some(reason) = reason {
        row.set("reasonCode", Value::string(reason));
    }
    if to.terminal() {
        row.set("endedDate", stamp(now));
        release(facade, row)?;
    }
    if to == Status::Queued {
        // A rebuild drops the candidate tuple. The next attempt gets a new attempt id and fence.
        for field in [
            "candidateCommitId",
            "candidateTreeHash",
            "receiptId",
            "approvedDigest",
            "landingAttemptId",
        ] {
            row.set(field, Value::Null);
        }
    }
    row.update(facade)
}

fn new_attempt_id() -> Result<String, Error> {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("no random bytes for the attempt id: {err}")))?;
    Ok(moqui_lib::codec::hex_encode(&bytes))
}

/// The attempt that [`begin_attempt`] started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub landing_id: String,
    pub attempt_id: String,
    pub attempt: i64,
    /// The open request this candidate builds on, or `None` for the queue head.
    pub predecessor: Option<String>,
    pub fence_generation: i64,
}

/// Start the next attempt on a target: the oldest queued request, when fewer than [`SPECULATIVE_DEPTH`] requests
/// are active. Expired requests are refused first. Returns `None` when there is no work or no lane.
///
/// # Errors
///
/// A database error.
pub fn begin_attempt(
    facade: &EntityFacade,
    repository: &str,
    target: &str,
    now: i64,
) -> Result<Option<Attempt>, Error> {
    ensure_queue(facade, repository, target, now)?;
    in_tx(facade, REQUEST, || {
        let _queue = queue_row(facade, repository, target, now)?;
        let mut rows = target_rows(facade, repository, target)?;
        for row in rows.iter_mut() {
            let waiting = matches!(status_of(row), Status::Queued);
            if waiting && crate::support::millis_of(row, "expireDate").is_some_and(|e| e <= now) {
                settle(facade, row, Status::Refused, Some("queue-expired"), now)?;
            }
        }
        if rows.iter().filter(|r| status_of(r).active()).count() >= SPECULATIVE_DEPTH {
            return Ok(None);
        }
        let Some(index) = rows.iter().position(|r| status_of(r) == Status::Queued) else {
            return Ok(None);
        };
        let predecessor = rows[..index]
            .iter()
            .rev()
            .find(|r| status_of(r).active())
            .and_then(|r| text_of(r, "landingId"));
        let row = &mut rows[index];
        let attempt = int_of(row, "attempt").unwrap_or(0) + 1;
        let fence = int_of(row, "fenceGeneration").unwrap_or(0) + 1;
        let attempt_id = new_attempt_id()?;
        row.set("attempt", Value::I64(attempt));
        row.set("fenceGeneration", Value::I64(fence));
        row.set("landingAttemptId", Value::string(&attempt_id));
        row.set(
            "predecessorLandingId",
            predecessor.as_deref().map_or(Value::Null, Value::string),
        );
        settle(facade, row, Status::Building, None, now)?;
        Ok(Some(Attempt {
            landing_id: text_of(row, "landingId").unwrap_or_default(),
            attempt_id,
            attempt,
            predecessor,
            fence_generation: fence,
        }))
    })
}

/// Why a result for an attempt was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultRefusal {
    /// The result names an old attempt, or the request is not in the expected state.
    StaleAttempt,
    /// The approval names another candidate tuple.
    WrongDigest,
}

fn current(row: &EntityValue, attempt_id: &str, state: Status) -> bool {
    text_of(row, "landingAttemptId").as_deref() == Some(attempt_id) && status_of(row) == state
}

/// The candidate tuple digest a person approves: repository, target, base, candidate, tree, attempt, receipt and
/// operation ids.
#[must_use]
pub fn tuple_digest(row: &EntityValue) -> String {
    let mut digest = Sha256::new();
    for field in [
        "repositoryId",
        "targetRef",
        "expectedBaseCommitId",
        "candidateCommitId",
        "candidateTreeHash",
        "landingAttemptId",
        "receiptId",
        "operationIdsJson",
        "policySourceCommitId",
    ] {
        digest.update(text_of(row, field).unwrap_or_default().as_bytes());
        digest.update([0]);
    }
    moqui_lib::codec::hex_encode(&digest.finalize())
}

/// Record the built candidate of an attempt: Building to Verifying.
///
/// # Errors
///
/// A database error.
pub fn record_candidate(
    facade: &EntityFacade,
    landing_id: &str,
    attempt_id: &str,
    base: &str,
    commit: &str,
    tree: &str,
    now: i64,
) -> Result<Result<(), ResultRefusal>, Error> {
    in_tx(facade, REQUEST, || {
        let mut row = load_for_update(facade, landing_id)?;
        if !current(&row, attempt_id, Status::Building) {
            return Ok(Err(ResultRefusal::StaleAttempt));
        }
        row.set("expectedBaseCommitId", Value::string(base));
        row.set("candidateCommitId", Value::string(commit));
        row.set("candidateTreeHash", Value::string(tree));
        settle(facade, &mut row, Status::Verifying, None, now)?;
        Ok(Ok(()))
    })
}

/// Requeue every open descendant of `failed` (by predecessor chain) with reason `predecessor-<why>`.
fn requeue_descendants(facade: &EntityFacade, failed: &EntityValue, why: &str, now: i64) -> Result<Vec<String>, Error> {
    let repository = text_of(failed, "repositoryId").unwrap_or_default();
    let target = text_of(failed, "targetRef").unwrap_or_default();
    let seq = int_of(failed, "queueSeq").unwrap_or(0);
    let mut out = Vec::new();
    for mut row in target_rows(facade, &repository, &target)? {
        let later = int_of(&row, "queueSeq").unwrap_or(0) > seq;
        if later && matches!(status_of(&row), Status::Building | Status::Verifying) {
            settle(
                facade,
                &mut row,
                Status::Queued,
                Some(&format!("predecessor-{why}")),
                now,
            )?;
            row.set("predecessorLandingId", Value::Null);
            row.update(facade)?;
            out.push(text_of(&row, "landingId").unwrap_or_default());
        }
    }
    Ok(out)
}

/// Record the verifier receipt of an attempt. A failed check fails the request and requeues its descendants.
/// Returns the requeued request ids.
///
/// # Errors
///
/// A database error.
pub fn record_check(
    facade: &EntityFacade,
    landing_id: &str,
    attempt_id: &str,
    receipt_id: &str,
    passed: bool,
    now: i64,
) -> Result<Result<Vec<String>, ResultRefusal>, Error> {
    in_tx(facade, REQUEST, || {
        let mut row = load_for_update(facade, landing_id)?;
        if !current(&row, attempt_id, Status::Verifying) || text_of(&row, "receiptId").is_some() {
            return Ok(Err(ResultRefusal::StaleAttempt));
        }
        row.set("receiptId", Value::string(receipt_id));
        if passed {
            row.update(facade)?;
            return Ok(Ok(Vec::new()));
        }
        settle(facade, &mut row, Status::Failed, Some("check-failed"), now)?;
        Ok(Ok(requeue_descendants(facade, &row, "failed", now)?))
    })
}

/// Record a person's landing approval of one exact candidate tuple digest.
///
/// # Errors
///
/// A database error.
pub fn record_approval(
    facade: &EntityFacade,
    landing_id: &str,
    attempt_id: &str,
    approver: &str,
    digest: &str,
    now: i64,
) -> Result<Result<(), ResultRefusal>, Error> {
    in_tx(facade, REQUEST, || {
        let mut row = load_for_update(facade, landing_id)?;
        if !current(&row, attempt_id, Status::Verifying) || text_of(&row, "receiptId").is_none() {
            return Ok(Err(ResultRefusal::StaleAttempt));
        }
        if !moqui_lib::codec::constant_time_eq(tuple_digest(&row).as_bytes(), digest.as_bytes()) {
            return Ok(Err(ResultRefusal::WrongDigest));
        }
        row.set("approvedDigest", Value::string(digest));
        row.set("approvedBy", Value::string(approver));
        row.set("approvedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(()))
    })
}

/// The outcome of one fenced ref update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The target now holds the candidate.
    Landed,
    /// The target was not at the expected base; it holds this commit.
    StaleBase(String),
    /// No proof either way (a lost reply or a stopped writer).
    Unknown,
}

/// The protected-ref writer. It advances `target` from `expected` to `candidate` only if the target is still at
/// `expected`.
pub trait RefWriter {
    /// Advance the ref.
    fn advance(&self, target: &str, expected: &str, candidate: &str) -> WriteOutcome;
    /// Read the ref, for reconciliation.
    ///
    /// # Errors
    ///
    /// The ref cannot be read.
    fn tip(&self, target: &str) -> Result<String, Error>;
}

/// A [`RefWriter`] on a local Git repository: `git update-ref <ref> <new> <old>` is a compare-and-swap.
#[derive(Debug, Clone)]
pub struct GitRefWriter {
    pub root: PathBuf,
}

impl GitRefWriter {
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }
}

impl RefWriter for GitRefWriter {
    fn advance(&self, target: &str, expected: &str, candidate: &str) -> WriteOutcome {
        match crate::checkpoint::git(&self.root, None, &["update-ref", target, candidate, expected]) {
            Ok(_) => WriteOutcome::Landed,
            Err(_) => match self.tip(target) {
                Ok(tip) if tip == candidate => WriteOutcome::Landed,
                Ok(tip) if tip != expected => WriteOutcome::StaleBase(tip),
                _ => WriteOutcome::Unknown,
            },
        }
    }

    fn tip(&self, target: &str) -> Result<String, Error> {
        crate::checkpoint::git(&self.root, None, &["rev-parse", "--verify", target])
    }
}

/// Why a publish did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishRefusal {
    /// Another request on the target holds the publish slot.
    SlotHeld,
    /// An older open request is ahead in the queue.
    NotHead,
    NotVerified,
    NoReceipt,
    /// No approval, or an approval of another tuple.
    NotApproved,
    /// The latest restore gate is closed (plan 23 §7.4 rule 12).
    RestoreClosed,
    /// An active kill switch blocks publication (plan 16 §1.3).
    KillSwitch(crate::ops::Denied),
}

/// The result of a publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Published {
    Landed,
    /// The base moved: the request and its descendants are queued again.
    Requeued(Vec<String>),
    /// The request is `AglrUnknown` and holds the slot.
    Unknown,
}

/// Publish the queue head. The intent commits first under a new publish fence. The ref update runs outside the
/// transaction. The outcome settles in a second transaction.
///
/// # Errors
///
/// A database error.
pub fn publish(
    facade: &EntityFacade,
    landing_id: &str,
    writer: &dyn RefWriter,
    now: i64,
) -> Result<Result<Published, PublishRefusal>, Error> {
    let intent = in_tx(facade, REQUEST, || {
        if !crate::backup::effects_open(facade)? {
            return Ok(Err(PublishRefusal::RestoreClosed));
        }
        let mut row = load_for_update(facade, landing_id)?;
        let project = text_of(&row, "projectId").unwrap_or_default();
        if let Err(denied) = crate::ops::admit(
            facade,
            crate::ops::Effect::Publish,
            &crate::ops::Target {
                project,
                ..Default::default()
            },
            landing_id,
            now,
        )? {
            return Ok(Err(PublishRefusal::KillSwitch(denied)));
        }
        let repository = text_of(&row, "repositoryId").unwrap_or_default();
        let target = text_of(&row, "targetRef").unwrap_or_default();
        let mut queue = queue_row(facade, &repository, &target, now)?;
        let rows = target_rows(facade, &repository, &target)?;
        if rows.iter().any(|r| status_of(r).holds_slot()) {
            return Ok(Err(PublishRefusal::SlotHeld));
        }
        let head = rows.iter().find(|r| open(r)).and_then(|r| text_of(r, "landingId"));
        if head.as_deref() != Some(landing_id) {
            return Ok(Err(PublishRefusal::NotHead));
        }
        if status_of(&row) != Status::Verifying {
            return Ok(Err(PublishRefusal::NotVerified));
        }
        if text_of(&row, "receiptId").is_none() {
            return Ok(Err(PublishRefusal::NoReceipt));
        }
        if text_of(&row, "approvedDigest").as_deref() != Some(tuple_digest(&row).as_str()) {
            return Ok(Err(PublishRefusal::NotApproved));
        }
        let fence = int_of(&queue, "publishFence").unwrap_or(0) + 1;
        queue.set("publishFence", Value::I64(fence));
        queue.set("lastUpdated", stamp(now));
        queue.update(facade)?;
        row.set("publishFence", Value::I64(fence));
        settle(facade, &mut row, Status::Publishing, None, now)?;
        Ok(Ok((
            target,
            text_of(&row, "expectedBaseCommitId").unwrap_or_default(),
            text_of(&row, "candidateCommitId").unwrap_or_default(),
            fence,
        )))
    })?;
    let (target, base, candidate, fence) = match intent {
        Ok(intent) => intent,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let outcome = writer.advance(&target, &base, &candidate);
    settle_publish(facade, landing_id, fence, &outcome, now).map(Ok)
}

fn settle_publish(
    facade: &EntityFacade,
    landing_id: &str,
    fence: i64,
    outcome: &WriteOutcome,
    now: i64,
) -> Result<Published, Error> {
    in_tx(facade, REQUEST, || {
        let mut row = load_for_update(facade, landing_id)?;
        if int_of(&row, "publishFence") != Some(fence) || !status_of(&row).holds_slot() {
            return Err(Error::new(format!("landing {landing_id}: stale publish fence {fence}")));
        }
        match outcome {
            WriteOutcome::Landed => {
                let repository = text_of(&row, "repositoryId").unwrap_or_default();
                let target = text_of(&row, "targetRef").unwrap_or_default();
                let mut queue = queue_row(facade, &repository, &target, now)?;
                queue.set(
                    "tipCommitId",
                    text_of(&row, "candidateCommitId").map_or(Value::Null, Value::string),
                );
                queue.update(facade)?;
                settle(facade, &mut row, Status::Landed, None, now)?;
                Ok(Published::Landed)
            }
            WriteOutcome::StaleBase(tip) => {
                row.set("reasonJson", Value::string(format!("{{\"observedTip\":\"{tip}\"}}")));
                settle(facade, &mut row, Status::Queued, Some("stale-base"), now)?;
                let mut out = vec![landing_id.to_owned()];
                out.extend(requeue_descendants(facade, &row, "requeued", now)?);
                Ok(Published::Requeued(out))
            }
            WriteOutcome::Unknown => {
                if status_of(&row) == Status::Publishing {
                    settle(facade, &mut row, Status::Unknown, Some("publish-unknown"), now)?;
                }
                Ok(Published::Unknown)
            }
        }
    })
}

/// Proof about an `AglrUnknown` publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    /// The authoritative target holds the candidate.
    Published,
    /// The old write cannot take effect: its fence is advanced and the target does not hold the candidate.
    Fenced,
}

/// Settle an `AglrUnknown` request from proof. Without proof, the request keeps the slot.
///
/// # Errors
///
/// A database error, or a request that is not `AglrUnknown`.
pub fn reconcile(facade: &EntityFacade, landing_id: &str, proof: &Proof, now: i64) -> Result<Published, Error> {
    let fence = {
        let row = load(facade, landing_id)?;
        if row.status != Status::Unknown {
            return Err(Error::new(format!("landing {landing_id} is not unknown")));
        }
        facade
            .find(REQUEST)?
            .eq("landingId", Value::string(landing_id))
            .disable_authz()
            .one()?
            .and_then(|r| int_of(&r, "publishFence"))
            .unwrap_or(0)
    };
    let outcome = match proof {
        Proof::Published => WriteOutcome::Landed,
        Proof::Fenced => {
            let base = load(facade, landing_id)?.expected_base.unwrap_or_default();
            WriteOutcome::StaleBase(base)
        }
    };
    settle_publish(facade, landing_id, fence, &outcome, now)
}

/// Settle an `AglrUnknown` request by reading the ref. A tip at the candidate is proof of publication. A tip at
/// neither the base nor the candidate proves the old write cannot apply (the compare-and-swap fails). A tip still at
/// the base proves nothing: the old write may still arrive, so the request keeps the slot.
///
/// # Errors
///
/// A database error, or the ref cannot be read.
pub fn reconcile_from_ref(
    facade: &EntityFacade,
    landing_id: &str,
    writer: &dyn RefWriter,
    now: i64,
) -> Result<Published, Error> {
    let landing = load(facade, landing_id)?;
    let row = facade
        .find(REQUEST)?
        .eq("landingId", Value::string(landing_id))
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new("no landing request"))?;
    let target = text_of(&row, "targetRef").unwrap_or_default();
    let tip = writer.tip(&target)?;
    if Some(&tip) == landing.candidate_commit.as_ref() {
        reconcile(facade, landing_id, &Proof::Published, now)
    } else if Some(&tip) != landing.expected_base.as_ref() {
        reconcile(facade, landing_id, &Proof::Fenced, now)
    } else {
        Ok(Published::Unknown)
    }
}

/// Why a cancel was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelRefusal {
    /// Only the requester or a project owner may cancel.
    NotPermitted,
    /// Publish began, or the request ended.
    TooLate,
}

/// Cancel a request before publish. Returns the requeued descendants.
///
/// # Errors
///
/// A database error.
pub fn cancel(
    facade: &EntityFacade,
    landing_id: &str,
    user_id: &str,
    is_owner: bool,
    now: i64,
) -> Result<Result<Vec<String>, CancelRefusal>, Error> {
    in_tx(facade, REQUEST, || {
        let mut row = load_for_update(facade, landing_id)?;
        if !is_owner && text_of(&row, "requestedByUserId").as_deref() != Some(user_id) {
            return Ok(Err(CancelRefusal::NotPermitted));
        }
        if !matches!(status_of(&row), Status::Queued | Status::Building | Status::Verifying) {
            return Ok(Err(CancelRefusal::TooLate));
        }
        // Advance the content fence before the state change, so a late build result cannot apply.
        let fence = int_of(&row, "fenceGeneration").unwrap_or(0) + 1;
        row.set("fenceGeneration", Value::I64(fence));
        let was_active = status_of(&row).active();
        settle(facade, &mut row, Status::Cancelled, Some("cancelled"), now)?;
        if was_active {
            return Ok(Ok(requeue_descendants(facade, &row, "cancelled", now)?));
        }
        Ok(Ok(Vec::new()))
    })
}
