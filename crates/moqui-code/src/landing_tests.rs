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

//! The landing queue (plan 04 §3, §7.2 and §10): idempotent enqueue, speculative attempts, the exact-tuple
//! approval, one publish slot per target, unknown outcomes (FLT-113), cancellation and the proposal schema.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use moqui_core::entity::EntityFacade;

use crate::checkpoint::git;
use crate::landing::proposal::{self, Refusal};
use crate::landing::{
    begin_attempt, cancel, enqueue, load, may_move, publish, reconcile, reconcile_from_ref, record_approval,
    record_candidate, record_check, tuple_digest, CancelRefusal, EnqueueRefusal, EnqueueSpec, Enqueued, Evidence,
    GitRefWriter, Proof, PublishRefusal, Published, RefWriter, ResultRefusal, Status, WriteOutcome, REQUEST,
    SPECULATIVE_DEPTH,
};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

const T0: i64 = 1_765_270_800_000;
const REPO: &str = "repo-1";
const MAIN: &str = "refs/heads/main";

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn evidence(n: u32) -> Evidence {
    Evidence {
        checkpoint_id: format!("ck-{n}"),
        tree_hash: format!("tree-{n}"),
        ownership_digest: format!("own-{n}"),
        operation_ids: vec![format!("op-{n}a"), format!("op-{n}b")],
        patch_bytes: 120,
    }
}

fn spec<'a>(key: &'a str, evidence: Evidence) -> EnqueueSpec<'a> {
    EnqueueSpec {
        project_id: "p1",
        conversation_id: "c1",
        work_root_id: "w1",
        user_id: "alice",
        repository_id: REPO,
        target_ref: MAIN,
        request_key: key,
        policy_source: "policy-1",
        evidence,
        expire_ms: T0 + 3_600_000,
    }
}

fn add(f: &EntityFacade, key: &str, n: u32) -> String {
    match enqueue(f, &spec(key, evidence(n)), T0).unwrap().unwrap() {
        Enqueued::New(id) => id,
        Enqueued::Existing(id) => panic!("expected a new request, got {id}"),
    }
}

fn digest_of(f: &EntityFacade, id: &str) -> String {
    let row = f
        .find(REQUEST)
        .unwrap()
        .eq("landingId", Value::string(id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    tuple_digest(&row)
}

/// Build, verify and approve the next attempt on `base`. Returns (landing id, attempt id).
fn ready(f: &EntityFacade, base: &str, commit: &str) -> (String, String) {
    let n = u32::try_from(commit.len()).unwrap_or(0) + 100;
    add(f, &format!("ready-{commit}"), n);
    let a = begin_attempt(f, REPO, MAIN, T0).unwrap().unwrap();
    record_candidate(f, &a.landing_id, &a.attempt_id, base, commit, "tree", T0)
        .unwrap()
        .unwrap();
    record_check(f, &a.landing_id, &a.attempt_id, "receipt", true, T0)
        .unwrap()
        .unwrap();
    let digest = digest_of(f, &a.landing_id);
    record_approval(f, &a.landing_id, &a.attempt_id, "bob", &digest, T0)
        .unwrap()
        .unwrap();
    (a.landing_id, a.attempt_id)
}

/// A writer with a fixed outcome that counts its calls.
struct Fixed(WriteOutcome, Cell<u32>, String);

impl RefWriter for Fixed {
    fn advance(&self, _target: &str, _expected: &str, _candidate: &str) -> WriteOutcome {
        self.1.set(self.1.get() + 1);
        self.0.clone()
    }

    fn tip(&self, _target: &str) -> Result<String, Error> {
        Ok(self.2.clone())
    }
}

#[test]
fn landing_state_table_matches_the_plan() {
    use Status::*;
    for s in Status::ALL {
        assert_eq!(Status::parse(s.as_str()), Some(s));
        if s.terminal() {
            assert!(Status::ALL.iter().all(|t| !may_move(s, *t)), "{s:?} is terminal");
        }
    }
    assert!(may_move(Queued, Building));
    assert!(!may_move(Queued, Publishing));
    assert!(!may_move(Publishing, Cancelled), "no cancel after publish began");
    assert!(!may_move(Unknown, Cancelled));
    assert!(may_move(Unknown, Landed));
    assert!(may_move(Verifying, Refused), "expiry before dispatch");
    assert!(!may_move(Publishing, Failed));
}

#[test]
fn landing_enqueue_is_idempotent_fifo_and_reserves_operations() {
    let f = facade();
    let first = add(&f, "k1", 1);
    // An exact match returns the same request.
    assert_eq!(
        enqueue(&f, &spec("k1", evidence(1)), T0).unwrap().unwrap(),
        Enqueued::Existing(first.clone())
    );
    // The same key with other evidence is refused.
    assert_eq!(
        enqueue(&f, &spec("k1", evidence(2)), T0).unwrap(),
        Err(EnqueueRefusal::KeyReused)
    );
    // An empty patch is refused before a slot is reserved.
    let mut empty = evidence(3);
    empty.patch_bytes = 0;
    assert_eq!(
        enqueue(&f, &spec("k3", empty), T0).unwrap(),
        Err(EnqueueRefusal::EmptyPatch)
    );
    // An operation id held by an open request is refused.
    let mut overlap = evidence(4);
    overlap.operation_ids.push("op-1b".into());
    assert_eq!(
        enqueue(&f, &spec("k4", overlap), T0).unwrap(),
        Err(EnqueueRefusal::OperationReserved("op-1b".into()))
    );
    let second = add(&f, "k5", 5);
    assert_eq!(load(&f, &first).unwrap().queue_seq, 1);
    assert_eq!(
        load(&f, &second).unwrap().queue_seq,
        2,
        "no sequence was spent on a refusal"
    );
    // Cancel releases the reservation: the operation id is free again.
    assert_eq!(
        cancel(&f, &first, "mallory", false, T0).unwrap(),
        Err(CancelRefusal::NotPermitted)
    );
    assert!(cancel(&f, &first, "alice", false, T0).unwrap().is_ok());
    let mut reuse = evidence(6);
    reuse.operation_ids = vec!["op-1b".into()];
    assert!(matches!(
        enqueue(&f, &spec("k6", reuse), T0).unwrap(),
        Ok(Enqueued::New(_))
    ));
}

#[test]
fn landing_speculative_attempts_requeue_descendants_on_failure() {
    let f = facade();
    let ids: Vec<String> = (1..=6).map(|n| add(&f, &format!("k{n}"), n)).collect();
    let mut attempts = Vec::new();
    while let Some(a) = begin_attempt(&f, REPO, MAIN, T0).unwrap() {
        attempts.push(a);
    }
    assert_eq!(attempts.len(), SPECULATIVE_DEPTH, "the depth limits active candidates");
    assert_eq!(attempts[0].predecessor, None);
    assert_eq!(attempts[1].predecessor.as_deref(), Some(ids[0].as_str()));
    assert_eq!(attempts[3].predecessor.as_deref(), Some(ids[2].as_str()));
    for a in &attempts {
        record_candidate(
            &f,
            &a.landing_id,
            &a.attempt_id,
            "base",
            &format!("c-{}", a.landing_id),
            "t",
            T0,
        )
        .unwrap()
        .unwrap();
    }
    // The second request fails its check: the third and fourth are queued again.
    let failed = &attempts[1];
    let requeued = record_check(&f, &failed.landing_id, &failed.attempt_id, "r", false, T0)
        .unwrap()
        .unwrap();
    assert_eq!(requeued, vec![ids[2].clone(), ids[3].clone()]);
    assert_eq!(load(&f, &ids[1]).unwrap().status, Status::Failed);
    let third = load(&f, &ids[2]).unwrap();
    assert_eq!(third.status, Status::Queued);
    assert_eq!(third.reason.as_deref(), Some("predecessor-failed"));
    // A late result for the old attempt is refused.
    assert_eq!(
        record_check(&f, &ids[2], &attempts[2].attempt_id, "r", true, T0).unwrap(),
        Err(ResultRefusal::StaleAttempt)
    );
    // The rebuild has a new attempt number, attempt id and fence.
    let rebuilt = begin_attempt(&f, REPO, MAIN, T0).unwrap().unwrap();
    assert_eq!(rebuilt.landing_id, ids[2]);
    assert_eq!(rebuilt.attempt, 2);
    assert_ne!(rebuilt.attempt_id, attempts[2].attempt_id);
    assert_eq!(rebuilt.fence_generation, 2);
    assert_eq!(
        rebuilt.predecessor.as_deref(),
        Some(ids[0].as_str()),
        "it skips the failed request"
    );
}

#[test]
fn landing_publish_needs_the_head_a_receipt_and_the_exact_approval() {
    let f = facade();
    let a = add(&f, "k1", 1);
    let b = add(&f, "k2", 2);
    let at_a = begin_attempt(&f, REPO, MAIN, T0).unwrap().unwrap();
    let at_b = begin_attempt(&f, REPO, MAIN, T0).unwrap().unwrap();
    record_candidate(&f, &a, &at_a.attempt_id, "base0", "c1", "t1", T0)
        .unwrap()
        .unwrap();
    record_candidate(&f, &b, &at_b.attempt_id, "c1", "c2", "t2", T0)
        .unwrap()
        .unwrap();
    let writer = Fixed(WriteOutcome::Landed, Cell::new(0), String::new());
    assert_eq!(publish(&f, &b, &writer, T0).unwrap(), Err(PublishRefusal::NotHead));
    assert_eq!(publish(&f, &a, &writer, T0).unwrap(), Err(PublishRefusal::NoReceipt));
    // No approval before the receipt.
    let early = digest_of(&f, &a);
    assert_eq!(
        record_approval(&f, &a, &at_a.attempt_id, "bob", &early, T0).unwrap(),
        Err(ResultRefusal::StaleAttempt)
    );
    record_check(&f, &a, &at_a.attempt_id, "rcpt-1", true, T0)
        .unwrap()
        .unwrap();
    assert_eq!(publish(&f, &a, &writer, T0).unwrap(), Err(PublishRefusal::NotApproved));
    // An approval of another tuple is refused.
    assert_eq!(
        record_approval(&f, &a, &at_a.attempt_id, "bob", &early, T0).unwrap(),
        Err(ResultRefusal::WrongDigest)
    );
    let digest = digest_of(&f, &a);
    record_approval(&f, &a, &at_a.attempt_id, "bob", &digest, T0)
        .unwrap()
        .unwrap();
    assert_eq!(publish(&f, &a, &writer, T0).unwrap(), Ok(Published::Landed));
    assert_eq!(writer.1.get(), 1);
    assert_eq!(load(&f, &a).unwrap().status, Status::Landed);
    // The landed request's operation ids are free; its record keeps them.
    let mut reuse = evidence(9);
    reuse.operation_ids = vec!["op-1a".into()];
    assert!(matches!(
        enqueue(&f, &spec("k9", reuse), T0).unwrap(),
        Ok(Enqueued::New(_))
    ));
    // The next request is now the head.
    record_check(&f, &b, &at_b.attempt_id, "rcpt-2", true, T0)
        .unwrap()
        .unwrap();
    let digest = digest_of(&f, &b);
    record_approval(&f, &b, &at_b.attempt_id, "bob", &digest, T0)
        .unwrap()
        .unwrap();
    assert_eq!(publish(&f, &b, &writer, T0).unwrap(), Ok(Published::Landed));
    // A terminal request cannot be cancelled.
    assert_eq!(cancel(&f, &b, "alice", true, T0).unwrap(), Err(CancelRefusal::TooLate));
}

/// FLT-113: an unknown publish keeps the slot. Only proof settles it, once.
#[test]
fn landing_flt_113_unknown_publish_holds_the_slot_until_proof() {
    let f = facade();
    let (a, _) = ready(&f, "base0", "c1");
    let b = add(&f, "k2", 2);
    let lost = Fixed(WriteOutcome::Unknown, Cell::new(0), "base0".into());
    assert_eq!(publish(&f, &a, &lost, T0).unwrap(), Ok(Published::Unknown));
    assert_eq!(load(&f, &a).unwrap().status, Status::Unknown);
    // The slot is held. A cancel after publish began is refused.
    assert_eq!(publish(&f, &b, &lost, T0).unwrap(), Err(PublishRefusal::SlotHeld));
    assert_eq!(cancel(&f, &a, "alice", true, T0).unwrap(), Err(CancelRefusal::TooLate));
    // A tip still at the base proves nothing: the old write may still arrive.
    assert_eq!(reconcile_from_ref(&f, &a, &lost, T0).unwrap(), Published::Unknown);
    assert_eq!(load(&f, &a).unwrap().status, Status::Unknown);
    // The reply was lost after the commit: the tip holds the candidate.
    let committed = Fixed(WriteOutcome::Unknown, Cell::new(0), "c1".into());
    assert_eq!(reconcile_from_ref(&f, &a, &committed, T0).unwrap(), Published::Landed);
    assert_eq!(load(&f, &a).unwrap().status, Status::Landed);
    assert!(reconcile(&f, &a, &Proof::Published, T0).is_err(), "it settles once");
    assert_eq!(lost.1.get(), 1, "no replacement update was sent");
}

#[test]
fn landing_fenced_unknown_requeues_with_a_new_attempt() {
    let f = facade();
    let (a, old) = ready(&f, "base0", "c1");
    let lost = Fixed(WriteOutcome::Unknown, Cell::new(0), "base0".into());
    assert_eq!(publish(&f, &a, &lost, T0).unwrap(), Ok(Published::Unknown));
    assert_eq!(
        reconcile(&f, &a, &Proof::Fenced, T0).unwrap(),
        Published::Requeued(vec![a.clone()])
    );
    let row = load(&f, &a).unwrap();
    assert_eq!(row.status, Status::Queued);
    assert_eq!(row.candidate_commit, None);
    let next = begin_attempt(&f, REPO, MAIN, T0).unwrap().unwrap();
    assert_eq!(next.landing_id, a);
    assert_ne!(next.attempt_id, old);
}

fn git_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-landing-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, None, &["init", "-q", "-b", "main"]).unwrap();
    dir
}

fn commit(dir: &Path, file: &str) -> String {
    std::fs::write(dir.join(file), file).unwrap();
    git(dir, None, &["add", file]).unwrap();
    git(dir, None, &["commit", "-q", "-m", file]).unwrap();
    git(dir, None, &["rev-parse", "HEAD"]).unwrap()
}

/// The fenced ref advance on a real Git repository: compare-and-swap, a moved base and a lost reply.
#[test]
fn landing_git_ref_advance_is_a_compare_and_swap() {
    let dir = git_repo("cas");
    let base = commit(&dir, "a");
    let candidate = commit(&dir, "b");
    let other = commit(&dir, "c");
    git(&dir, None, &["update-ref", MAIN, &base]).unwrap();
    let writer = GitRefWriter::new(&dir);
    assert_eq!(writer.advance(MAIN, &base, &candidate), WriteOutcome::Landed);
    assert_eq!(writer.tip(MAIN).unwrap(), candidate);
    // A retry of the same update after a lost reply proves the landing from the tip.
    assert_eq!(writer.advance(MAIN, &base, &candidate), WriteOutcome::Landed);
    // A stale base does not move the ref.
    assert_eq!(
        writer.advance(MAIN, &base, &other),
        WriteOutcome::StaleBase(candidate.clone())
    );
    assert_eq!(writer.tip(MAIN).unwrap(), candidate);

    // Through the queue: the base moved after the build, so the request is queued again.
    let f = facade();
    let (a, _) = ready(&f, &base, &other);
    assert_eq!(
        publish(&f, &a, &writer, T0).unwrap(),
        Ok(Published::Requeued(vec![a.clone()]))
    );
    assert_eq!(load(&f, &a).unwrap().reason.as_deref(), Some("stale-base"));
    // The rebuild on the current tip lands.
    let rebuilt = begin_attempt(&f, REPO, MAIN, T0).unwrap().unwrap();
    record_candidate(&f, &a, &rebuilt.attempt_id, &candidate, &other, "t", T0)
        .unwrap()
        .unwrap();
    record_check(&f, &a, &rebuilt.attempt_id, "r2", true, T0)
        .unwrap()
        .unwrap();
    let digest = digest_of(&f, &a);
    record_approval(&f, &a, &rebuilt.attempt_id, "bob", &digest, T0)
        .unwrap()
        .unwrap();
    assert_eq!(publish(&f, &a, &writer, T0).unwrap(), Ok(Published::Landed));
    assert_eq!(writer.tip(MAIN).unwrap(), other);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn landing_expired_requests_are_refused_before_dispatch() {
    let f = facade();
    let mut s = spec("k1", evidence(1));
    s.expire_ms = T0 + 10;
    let Enqueued::New(id) = enqueue(&f, &s, T0).unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(begin_attempt(&f, REPO, MAIN, T0 + 11).unwrap(), None);
    let row = load(&f, &id).unwrap();
    assert_eq!(row.status, Status::Refused);
    assert_eq!(row.reason.as_deref(), Some("queue-expired"));
}

#[test]
fn landing_proposal_v1_is_small_closed_and_hashed() {
    let good = r#"{"schema":"LandingProposalV1","commandId":"cmd-1","workRootId":"w1","checkpointId":"ck-1"}"#;
    let (p, hash) = proposal::parse(good).unwrap();
    assert_eq!(p.checkpoint_id, "ck-1");
    assert!(hash.starts_with("LandingProposalV1:"));
    // Key order does not change the hash.
    let reordered = r#"{"checkpointId":"ck-1","workRootId":"w1","commandId":"cmd-1","schema":"LandingProposalV1"}"#;
    assert_eq!(proposal::parse(reordered).unwrap().1, hash);
    // The caller cannot name the target, the project or the operations.
    let extra = r#"{"schema":"LandingProposalV1","commandId":"c","workRootId":"w","checkpointId":"k","targetRef":"x"}"#;
    assert!(matches!(proposal::parse(extra), Err(Refusal::Shape(_))));
    let v2 = r#"{"schema":"LandingProposalV2","commandId":"c","workRootId":"w","checkpointId":"k"}"#;
    assert_eq!(proposal::parse(v2), Err(Refusal::Schema("LandingProposalV2".into())));
    let blank = r#"{"schema":"LandingProposalV1","commandId":" ","workRootId":"w","checkpointId":"k"}"#;
    assert_eq!(proposal::parse(blank), Err(Refusal::Empty("commandId")));
    let big = format!(
        r#"{{"schema":"LandingProposalV1","commandId":"{}","workRootId":"w","checkpointId":"k"}}"#,
        "x".repeat(proposal::MAX_BYTES)
    );
    assert_eq!(proposal::parse(&big), Err(Refusal::TooLarge));
}

#[test]
fn landing_publish_refuses_when_restore_closed_or_kill_switch_active() {
    let f = facade();
    let (a, _) = ready(&f, "base0", "c1");
    let writer = Fixed(WriteOutcome::Landed, Cell::new(0), String::new());
    // Closed restore gate blocks publication before the writer runs.
    let mut gate = f.make_value(crate::backup::GATE).unwrap();
    gate.set("restoreId", moqui_lib::object::Value::string("rst-1"));
    gate.set("checkedDate", crate::support::stamp(T0));
    gate.set("statusId", moqui_lib::object::Value::string("closed"));
    gate.create(&f).unwrap();
    assert_eq!(
        publish(&f, &a, &writer, T0).unwrap(),
        Err(PublishRefusal::RestoreClosed)
    );
    assert_eq!(writer.1.get(), 0);
    // Open the restore gate, then trigger an S0 secret freeze on the project.
    let mut open = f.make_value(crate::backup::GATE).unwrap();
    open.set("restoreId", moqui_lib::object::Value::string("rst-2"));
    open.set("checkedDate", crate::support::stamp(T0 + 1));
    open.set("statusId", moqui_lib::object::Value::string("open"));
    open.create(&f).unwrap();
    crate::ops::on_secret_match(&f, "p1", "tok-secret-123", "run-1", T0 + 2).unwrap();
    assert!(matches!(
        publish(&f, &a, &writer, T0 + 3).unwrap(),
        Err(PublishRefusal::KillSwitch(_))
    ));
    assert_eq!(writer.1.get(), 0);
}
