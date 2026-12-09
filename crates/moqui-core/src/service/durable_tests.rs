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

//! DE0 conformance on the fake store (plan 20 §6): DE-CRASH-EVERY, DE-NONDET, DE-RETRY, DE-NONRETRY, DE-TIMEOUTS,
//! DE-TIMER, and the start, fence and digest rules of plan 28 §3.1, §2 and §4 rule 8.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::durable::{
    cancel, signal, start, utc_day, verify_replay, work_once, Coordinator, Ctx, Fence, Flow, Refusal, Registry, Reuse,
    SendError, Settle, SignalAck, SignalRefusal, StartRequest, Status, StepState, Store, StoreError,
    DEFAULT_RETRY_BASE_MS, LEASE_MS, MAX_SIGNALS, NEVER,
};
use super::durable_entity::EntityStore;
use super::durable_sim::{Faults, MemStore, SharedFaults, SimDest, SimStore};

macro_rules! de0_suite {
    () => {
/// 2026-12-01T00:00:00Z.
const T0: i64 = 1_796_083_200_000;
const SERVICE: &str = "example.OrderServices.fulfill#Order";

pub(super) struct World {
    pub(super) faults: SharedFaults,
    pub(super) store: S,
    pub(super) dest: SimDest,
    pub(super) reg: Registry,
}

fn world(coordinator: Coordinator) -> World {
    let faults: SharedFaults = Arc::new(Mutex::new(Faults::default()));
    let mut reg = Registry::default();
    reg.register(SERVICE, "v1", coordinator);
    World {
        store: S::fresh(T0, Arc::clone(&faults)),
        dest: SimDest::new(Arc::clone(&faults), &[("pay", true), ("mail", false), ("svc", true)]),
        faults,
        reg,
    }
}

fn request(business_key: &str, nonce: &str, params: Value) -> StartRequest {
    StartRequest {
        service: SERVICE.into(),
        scope: "project-1".into(),
        business_key: business_key.into(),
        request_key: format!("{}:{nonce}", utc_day(T0)),
        params,
        deadline: None,
        retry_base_ms: None,
        reuse: Reuse::FailedOnly,
    }
}

fn begin(w: &mut World) -> String {
    start(
        &mut w.store,
        &w.reg,
        request("order-1", "n1", json!({"orderId": "order-1"})),
    )
    .unwrap()
    .job_run_id
}

/// Runs passes on fresh members until the run settles in a terminal state or `Stuck`. A pass that loses the run (a
/// stop) leaves its lease to lapse; the next member takes over.
fn drive(w: &mut World, id: &str) -> Status {
    for pass in 0..60 {
        let _ = work_once(&mut w.store, &w.reg, &mut w.dest, &format!("m{pass}"), LEASE_MS);
        let run = w.store.run(id).unwrap();
        match run.status {
            s if s.terminal() || s == Status::Stuck => return s,
            Status::Running => w.store.advance(LEASE_MS + 1),
            _ => {
                let at = w.store.now().max(run.next_due).saturating_add(1);
                w.store.set_clock(at);
            }
        }
    }
    panic!("run {id} did not settle");
}

fn table(w: &World, key: &str) -> i64 {
    w.store.table(key)
}

fn order(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    let reserved = ctx.db_step("reserve", "example.reserve#Stock", p, |w| {
        w.add("stock", 1);
        Ok(json!({"reserved": true}))
    })?;
    let charge = ctx.external("charge", "pay", &json!({"order": p["orderId"]}))?;
    let mail = ctx.external("email", "mail", &json!({"order": p["orderId"]}))?;
    let at = ctx.now("t")?;
    Ok(json!({"reserved": reserved, "charge": charge, "mail": mail, "at": at}))
}

#[test]
fn de_crash_every_keeps_one_run_and_one_result() {
    let mut base = world(order);
    let id = begin(&mut base);
    assert_eq!(drive(&mut base, &id), Status::Done);
    let points = base.faults.lock().unwrap().count;
    let mut want = base.store.run(&id).unwrap().result.unwrap();
    want.as_object_mut().unwrap().remove("at");
    assert!(points >= 10, "too few fault points: {points}");

    let (mut done, mut stuck) = (0, 0);
    for at in 0..points {
        for after in [false, true] {
            let mut w = world(order);
            w.faults.lock().unwrap().stop = Some((at, after));
            let id = begin(&mut w);
            let status = drive(&mut w, &id);
            let run = w.store.run(&id).unwrap();
            let case = format!("stop at {at}, after {after}: {status:?} {:?}", run.reason);
            assert_eq!(w.store.run_count(), 1, "{case}");
            assert!(w.dest.applied("pay") <= 1 && w.dest.applied("mail") <= 1, "{case}");
            assert!(table(&w, "stock") <= 1, "{case}");
            match status {
                Status::Done => {
                    done += 1;
                    let mut got = run.result.unwrap();
                    got.as_object_mut().unwrap().remove("at");
                    assert_eq!(got, want, "{case}");
                    assert_eq!(
                        (table(&w, "stock"), w.dest.applied("pay"), w.dest.applied("mail")),
                        (1, 1, 1),
                        "{case}"
                    );
                }
                Status::Stuck => {
                    // Only the send to the destination that does not deduplicate can be ambiguous
                    stuck += 1;
                    assert!(
                        run.reason
                            .as_deref()
                            .unwrap_or("")
                            .contains("mail does not deduplicate"),
                        "{case}"
                    );
                    assert_eq!((table(&w, "stock"), w.dest.applied("pay")), (1, 1), "{case}");
                }
                other => panic!("{case}: unexpected {other:?}"),
            }
        }
    }
    assert!(done > 0 && stuck > 0, "done {done}, stuck {stuck}");
}

fn v1(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("a", "s#A", &json!(1), |w| {
        w.add("a", 1);
        Ok(json!("a"))
    })?;
    ctx.sleep("nap", 60)?;
    ctx.external("b", "pay", &json!(2))
}

fn inserted(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("a", "s#A", &json!(1), |_| Ok(json!("a")))?;
    ctx.db_step("x", "s#X", &json!(1), |_| Ok(json!("x")))?;
    ctx.sleep("nap", 60)?;
    ctx.external("b", "pay", &json!(2))
}

fn reordered(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.sleep("nap", 60)?;
    ctx.db_step("a", "s#A", &json!(1), |_| Ok(json!("a")))?;
    ctx.external("b", "pay", &json!(2))
}

fn removed(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.sleep("nap", 60)?;
    ctx.external("b", "pay", &json!(2))
}

fn changed(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("a", "s#A", &json!(9), |_| Ok(json!("a")))?;
    ctx.sleep("nap", 60)?;
    ctx.external("b", "pay", &json!(2))
}

fn returns_early(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("a", "s#A", &json!(1), |_| Ok(json!("a")))
}

#[test]
fn de_nondet_marks_the_run_stuck_and_repair_resumes_it() {
    let variants: [(&str, Coordinator); 5] = [
        ("insert", inserted),
        ("reorder", reordered),
        ("remove", removed),
        ("change", changed),
        ("early return", returns_early),
    ];
    for (name, variant) in variants {
        let mut w = world(v1);
        let id = begin(&mut w);
        assert_eq!(
            work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS),
            Some((id.clone(), Status::Waiting))
        );
        // A changed build under the same digest
        let mut changed = Registry::default();
        changed.register(SERVICE, "v1", variant);
        w.store.advance(61_000);
        let out = work_once(&mut w.store, &changed, &mut w.dest, "m1", LEASE_MS);
        assert_eq!(out, Some((id.clone(), Status::Stuck)), "{name}");
        assert_eq!(w.dest.applied("pay"), 0, "{name}: no effect after the mismatch");
        assert_eq!(table(&w, "a"), 1, "{name}");
        // Restore the matching build and resume through repair
        assert!(w.store.repair(&id), "{name}");
        assert_eq!(drive(&mut w, &id), Status::Done, "{name}");
        assert_eq!((table(&w, "a"), w.dest.applied("pay")), (1, 1), "{name}");
    }
}

fn calls_svc(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.external("call", "svc", &json!({"n": 1}))
}

#[test]
fn de_retry_records_three_attempts_bounded_delays_and_one_result() {
    let mut w = world(calls_svc);
    w.dest.script.insert(
        "svc".into(),
        vec![SendError::NotApplied("503".into()), SendError::NotApplied("503".into())],
    );
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Done);
    let run = w.store.run(&id).unwrap();
    assert_eq!(run.attempt, 3);
    assert_eq!(run.delays.len(), 2);
    for (i, delay) in run.delays.iter().enumerate() {
        let ceiling = (DEFAULT_RETRY_BASE_MS << (i + 1)).min(DEFAULT_RETRY_BASE_MS * 100);
        assert!((DEFAULT_RETRY_BASE_MS..=ceiling).contains(delay), "delay {i}: {delay}");
    }
    assert_eq!(w.dest.applied("svc"), 1);
    assert_eq!(w.store.steps(&id).len(), 1);
}

#[test]
fn retries_end_after_five_attempts() {
    let mut w = world(calls_svc);
    w.dest
        .script
        .insert("svc".into(), vec![SendError::NotApplied("503".into()); 9]);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Failed);
    let run = w.store.run(&id).unwrap();
    assert_eq!(run.attempt, 5);
    assert!(run.reason.unwrap().contains("retry exhausted"));
    assert_eq!(w.dest.applied("svc"), 0);
}

#[test]
fn a_retry_after_the_deadline_settles_the_run() {
    let mut w = world(calls_svc);
    w.dest
        .script
        .insert("svc".into(), vec![SendError::NotApplied("503".into())]);
    let mut req = request("order-1", "n1", json!({}));
    req.deadline = Some(T0 + 60_000);
    let id = start(&mut w.store, &w.reg, req).unwrap().job_run_id;
    assert_eq!(drive(&mut w, &id), Status::Failed);
    assert_eq!(w.store.run(&id).unwrap().attempt, 1);
}

fn refuses(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("validate", "s#Validate", &json!({}), |w| {
        w.add("touched", 1);
        Err(Flow::Refused("orderId is required".into()))
    })
}

fn refused_send(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.external("call", "svc", &json!({}))
}

#[test]
fn de_nonretry_fails_once_without_retry() {
    let mut w = world(refuses);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Failed);
    let run = w.store.run(&id).unwrap();
    assert_eq!((run.attempt, run.delays.len(), run.claims), (1, 0, 1));
    assert_eq!(table(&w, "touched"), 0, "a refused step commits no writes");

    let mut w = world(refused_send);
    w.dest
        .script
        .insert("svc".into(), vec![SendError::Refused("422".into())]);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Failed);
    assert_eq!(w.store.run(&id).unwrap().attempt, 1);
}

thread_local! {
    static SLOW: Cell<u32> = const { Cell::new(0) };
}

fn slow_once(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("write", "s#Write", &json!({}), |w| {
        w.add("stock", 1);
        if SLOW.with(|c| c.replace(c.get() + 1)) == 0 {
            return Err(Flow::Timeout("transactionTimeout".into()));
        }
        Ok(json!("ok"))
    })
}

fn mails(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.external("email", "mail", &json!({}))
}

#[test]
fn de_timeouts_roll_back_and_resolve_unknown_outcomes_first() {
    SLOW.with(|c| c.set(0));
    let mut w = world(slow_once);
    let id = begin(&mut w);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS),
        Some((id.clone(), Status::Queued))
    );
    assert_eq!(table(&w, "stock"), 0, "the timed-out step's writes roll back");
    assert!(w.store.steps(&id).is_empty());
    assert_eq!(drive(&mut w, &id), Status::Done);
    assert_eq!((table(&w, "stock"), w.store.run(&id).unwrap().attempt), (1, 2));

    // A lost reply from a destination that does not deduplicate: park, never send twice
    let mut w = world(mails);
    w.dest.script.insert("mail".into(), vec![SendError::Lost]);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Stuck);
    assert_eq!((w.dest.applied("mail"), w.dest.sends["mail"]), (1, 1));

    // A lost reply from a deduplicating destination: send again under the same key
    let mut w = world(calls_svc);
    w.dest.script.insert("svc".into(), vec![SendError::Lost]);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Done);
    assert_eq!((w.dest.applied("svc"), w.dest.sends["svc"]), (1, 2));
}

fn naps(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.sleep("month", 30 * 24 * 3600)
}

#[test]
fn de_timer_claims_once_when_due_after_all_members_restart() {
    let mut w = world(naps);
    let id = begin(&mut w);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS),
        Some((id.clone(), Status::Waiting))
    );
    let due = T0 + 30 * 24 * 3600 * 1000;
    assert_eq!(w.store.run(&id).unwrap().next_due, due);
    // Restart all members: new workers with a new registry
    let mut reg = Registry::default();
    reg.register(SERVICE, "v1", naps);
    w.store.set_clock(due - 1);
    for m in 1..5 {
        assert_eq!(
            work_once(&mut w.store, &reg, &mut w.dest, &format!("n{m}"), LEASE_MS),
            None
        );
    }
    w.store.set_clock(due);
    assert_eq!(
        work_once(&mut w.store, &reg, &mut w.dest, "n9", LEASE_MS),
        Some((id.clone(), Status::Done))
    );
    let run = w.store.run(&id).unwrap();
    assert_eq!((run.claims, run.attempt), (2, 1), "a wake continues the attempt");
    assert_eq!(run.result, Some(json!({"timeout": true})));
    assert_eq!(
        w.store.steps(&id)[0].state,
        StepState::Resolved(json!({"timeout": true}))
    );
}

#[test]
fn a_stale_generation_cannot_commit_after_takeover() {
    let mut w = world(order);
    let id = begin(&mut w);
    let digests: HashSet<String> = ["v1".to_string()].into();
    let (first, _) = w.store.claim("a", &digests, LEASE_MS).unwrap().unwrap();
    assert_eq!(
        w.store.claim("b", &digests, LEASE_MS).unwrap(),
        None,
        "a live lease is not taken over"
    );
    w.store.advance(LEASE_MS);
    let (second, _) = w.store.claim("b", &digests, LEASE_MS).unwrap().unwrap();
    assert_eq!(
        (second.job_run_id.as_str(), second.generation),
        (id.as_str(), first.generation + 1)
    );
    assert_eq!(second.attempt, 2, "a takeover charges an attempt");
    let stale = Fence {
        job_run_id: id.clone(),
        generation: first.generation,
        member: "a".into(),
    };
    assert_eq!(w.store.settle(&stale, Settle::Done(json!(1))), Err(StoreError::Fenced));
    let live = Fence {
        job_run_id: id.clone(),
        generation: second.generation,
        member: "b".into(),
    };
    w.store.advance(LEASE_MS);
    assert_eq!(
        w.store.settle(&live, Settle::Done(json!(1))),
        Err(StoreError::Fenced),
        "a lapsed lease is stale"
    );
}

#[test]
fn a_worker_without_the_pinned_digest_does_not_claim() {
    let mut w = world(order);
    let id = begin(&mut w);
    let mut newer = Registry::default();
    newer.register(SERVICE, "v2", order);
    assert_eq!(work_once(&mut w.store, &newer, &mut w.dest, "m0", LEASE_MS), None);
    assert_eq!(w.store.run(&id).unwrap().status, Status::Queued);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m1", LEASE_MS).map(|o| o.1),
        Some(Status::Done)
    );
}

fn swallows_park(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    let _ = ctx.sleep("nap", 10);
    let after = ctx.db_step("after", "s#After", &json!({}), |w| {
        w.add("after", 1);
        Ok(json!(1))
    });
    assert!(
        matches!(after, Err(Flow::Park { .. })),
        "a step after a park returns the park"
    );
    Ok(json!("ignored"))
}

fn duplicate_ids(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.now("t")?;
    ctx.now("t")
}

#[test]
fn a_swallowed_park_still_parks_and_duplicate_step_ids_are_stuck() {
    let mut w = world(swallows_park);
    let id = begin(&mut w);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS),
        Some((id, Status::Waiting))
    );
    assert_eq!(table(&w, "after"), 0);

    let mut w = world(duplicate_ids);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Stuck);
    assert!(w.store.run(&id).unwrap().reason.unwrap().contains("duplicate step id"));
}

#[test]
fn start_keys_follow_the_receipt_rules() {
    let mut w = world(order);
    let first = start(&mut w.store, &w.reg, request("order-1", "n1", json!({"a": 1}))).unwrap();
    // The same key and input returns the same receipt
    assert_eq!(
        start(&mut w.store, &w.reg, request("order-1", "n1", json!({"a": 1}))),
        Ok(first.clone())
    );
    assert_eq!(first.epoch, utc_day(T0));
    assert_eq!(
        start(&mut w.store, &w.reg, request("order-1", "n1", json!({"a": 2}))),
        Err(Refusal::RequestKeyReused)
    );
    assert_eq!(
        start(&mut w.store, &w.reg, request("order-1", "n2", json!({"a": 1}))),
        Err(Refusal::BusinessKeyOpen)
    );
    let mut old = request("order-2", "n3", json!({}));
    old.request_key = format!("{}:n3", utc_day(T0 - 86_400_000));
    assert_eq!(start(&mut w.store, &w.reg, old), Err(Refusal::HistoryExpired));
    for bad in [
        "no-colon",
        "2026-13-40:x",
        &format!("{}:", utc_day(T0)),
        &format!("{}:{}", utc_day(T0), "n".repeat(130)),
    ] {
        let mut r = request("order-3", "x", json!({}));
        r.request_key = bad.to_string();
        assert_eq!(start(&mut w.store, &w.reg, r), Err(Refusal::BadRequestKey), "{bad}");
    }
    let mut unknown = request("order-4", "n4", json!({}));
    unknown.service = "not.Registered#Service".into();
    assert_eq!(start(&mut w.store, &w.reg, unknown), Err(Refusal::NotRegistered));
    // failedOnly: no new run after a done one
    assert_eq!(drive(&mut w, &first.job_run_id), Status::Done);
    assert_eq!(
        start(&mut w.store, &w.reg, request("order-1", "n5", json!({"a": 1}))),
        Err(Refusal::BusinessKeyClosed)
    );
    let mut f = world(refuses);
    let id = start(&mut f.store, &f.reg, request("order-1", "n1", json!({})))
        .unwrap()
        .job_run_id;
    assert_eq!(drive(&mut f, &id), Status::Failed);
    assert!(start(&mut f.store, &f.reg, request("order-1", "n2", json!({}))).is_ok());
}

// ---- DE1 (IP-2.5) ----

const CHILD: &str = "example.OrderServices.pack#Order";

fn awaits_approval(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    let got = ctx.wait_signal("approve", "approve", Some(3600))?;
    Ok(json!({ "got": got }))
}

fn signal_world() -> World {
    let mut w = world(awaits_approval);
    w.reg.register_signal(SERVICE, "approve");
    w
}

/// Runs passes until every run in `ids` ends. A pass with nothing due lets leases lapse.
fn drive_all(w: &mut World, ids: &[&str]) {
    for pass in 0..200 {
        let worked = work_once(&mut w.store, &w.reg, &mut w.dest, &format!("m{pass}"), LEASE_MS);
        if ids.iter().all(|id| w.store.run(id).unwrap().status.terminal()) {
            return;
        }
        if worked.is_none() {
            w.store.advance(LEASE_MS + 1);
        }
    }
    panic!("runs {ids:?} did not end");
}

#[test]
fn de_signal_wakes_the_run_once_and_refuses_a_changed_payload() {
    let mut w = signal_world();
    let id = begin(&mut w);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS),
        Some((id.clone(), Status::Waiting))
    );
    let send = |w: &mut World, name: &str, key: &str, payload: Value| {
        signal(&mut w.store, &w.reg, &id, name, key, &payload)
    };
    assert_eq!(send(&mut w, "other", "k0", json!(1)), Err(SignalRefusal::NotRegistered));
    assert_eq!(send(&mut w, "approve", "", json!(1)), Err(SignalRefusal::BadKey));
    assert_eq!(send(&mut w, "approve", "k1", json!({"ok": true})), Ok(SignalAck::Accepted));
    assert_eq!(send(&mut w, "approve", "k1", json!({"ok": true})), Ok(SignalAck::Duplicate));
    assert_eq!(send(&mut w, "approve", "k1", json!({"ok": false})), Err(SignalRefusal::ChangedPayload));
    // the signal made the waiting run due at once
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m1", LEASE_MS),
        Some((id.clone(), Status::Done))
    );
    let run = w.store.run(&id).unwrap();
    assert_eq!(run.result.unwrap()["got"], json!({"name": "approve", "key": "k1", "payload": {"ok": true}}));
    assert_eq!(send(&mut w, "approve", "k2", json!(1)), Err(SignalRefusal::Closed));
    assert_eq!(
        signal(&mut w.store, &w.reg, "R-none", "approve", "k", &json!(1)),
        Err(SignalRefusal::NoRun)
    );
}

#[test]
fn de_signal_a_signal_during_work_is_not_lost_and_a_wait_times_out() {
    let mut w = signal_world();
    let id = begin(&mut w);
    let digests: HashSet<String> = ["v1".to_string()].into();
    let (run, _) = w.store.claim("a", &digests, LEASE_MS).unwrap().unwrap();
    signal(&mut w.store, &w.reg, &id, "approve", "k1", &json!(1)).unwrap();
    let fence = Fence {
        job_run_id: id.clone(),
        generation: run.generation,
        member: "a".into(),
    };
    // the worker read no signal and parks; the wake it did not see makes the run due now
    w.store
        .settle(&fence, Settle::Wait { due: NEVER, wakes: run.wakes })
        .unwrap();
    let parked = w.store.run(&id).unwrap();
    assert_eq!((parked.status, parked.next_due <= w.store.now()), (Status::Waiting, true));
    assert_eq!(drive(&mut w, &id), Status::Done);

    let mut t = signal_world();
    let id = begin(&mut t);
    assert_eq!(drive(&mut t, &id), Status::Done);
    assert_eq!(t.store.run(&id).unwrap().result.unwrap()["got"], json!({"timeout": true}));
}

#[test]
fn de_limits_refuse_excess_signals_without_writes() {
    let mut w = signal_world();
    let id = begin(&mut w);
    let big = json!("x".repeat(crate::service::durable::MAX_PAYLOAD + 1));
    assert_eq!(signal(&mut w.store, &w.reg, &id, "approve", "big", &big), Err(SignalRefusal::TooLarge));
    for n in 0..MAX_SIGNALS {
        signal(&mut w.store, &w.reg, &id, "approve", &format!("k{n}"), &json!(n)).unwrap();
    }
    assert_eq!(
        signal(&mut w.store, &w.reg, &id, "approve", "one-more", &json!(0)),
        Err(SignalRefusal::Full)
    );
    assert_eq!(w.store.signals(&id).len(), MAX_SIGNALS);
}

fn packs(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    ctx.db_step("pack", "s#Pack", p, |w| {
        w.add("packed", 1);
        Ok(json!({"packed": p["orderId"]}))
    })
}

fn parent(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    let child = ctx.start_child("pack", CHILD, p)?;
    let id = child["jobRunId"].as_str().unwrap_or_default().to_string();
    let joined = ctx.join_child("joined", &id)?;
    Ok(json!({ "child": joined["result"], "status": joined["status"] }))
}

fn parent_world() -> World {
    let mut w = world(parent);
    w.reg.register(CHILD, "c1", packs);
    w
}

#[test]
fn de_child_starts_once_through_every_crash_point() {
    let mut base = parent_world();
    let id = begin(&mut base);
    drive_all(&mut base, &[&id]);
    let points = base.faults.lock().unwrap().count;
    let want = base.store.run(&id).unwrap().result.unwrap();
    assert_eq!(want, json!({"child": {"packed": "order-1"}, "status": "Done"}));
    for at in 0..points {
        for after in [false, true] {
            let mut w = parent_world();
            w.faults.lock().unwrap().stop = Some((at, after));
            let id = begin(&mut w);
            drive_all(&mut w, &[&id]);
            let case = format!("stop at {at}, after {after}");
            let run = w.store.run(&id).unwrap();
            assert_eq!((run.status, run.result.clone()), (Status::Done, Some(want.clone())), "{case}");
            assert_eq!((w.store.run_count(), table(&w, "packed")), (2, 1), "{case}: one child, one write");
        }
    }
}

fn joins_a_stranger(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.join_child("j", "R-stranger")
}

#[test]
fn de_child_cancel_and_kill_reach_the_children() {
    let mut w = parent_world();
    w.reg.register(CHILD, "c1", awaits_approval);
    let id = begin(&mut w);
    let _ = work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS);
    let child = w.store.children(&id)[0].job_run_id.clone();
    let _ = work_once(&mut w.store, &w.reg, &mut w.dest, "m1", LEASE_MS);
    assert_eq!(w.store.run(&child).unwrap().status, Status::Waiting);
    assert!(cancel(&mut w.store, &id, false));
    assert!(w.store.run(&child).unwrap().cancel_requested, "the cancel passes to the child");
    drive_all(&mut w, &[&id, &child]);
    assert_eq!(
        (w.store.run(&id).unwrap().status, w.store.run(&child).unwrap().status),
        (Status::Canceled, Status::Canceled)
    );
    assert!(!cancel(&mut w.store, &id, false), "an ended run");

    let mut k = parent_world();
    k.reg.register(CHILD, "c1", awaits_approval);
    let id = begin(&mut k);
    let digests: HashSet<String> = ["v1".to_string(), "c1".to_string()].into();
    let _ = work_once(&mut k.store, &k.reg, &mut k.dest, "m0", LEASE_MS);
    let child = k.store.children(&id)[0].job_run_id.clone();
    let (held, _) = k.store.claim("b", &digests, LEASE_MS).unwrap().unwrap();
    assert_eq!(held.job_run_id, child);
    assert!(cancel(&mut k.store, &id, true));
    let fence = Fence {
        job_run_id: child.clone(),
        generation: held.generation,
        member: "b".into(),
    };
    assert_eq!(
        k.store.settle(&fence, Settle::Done(json!(1))),
        Err(StoreError::Fenced),
        "a kill fences the child's worker"
    );
    let killed = k.store.run(&child).unwrap();
    assert_eq!((killed.status, killed.reason.as_deref()), (Status::Canceled, Some("killed")));

    let mut s = world(joins_a_stranger);
    let id = begin(&mut s);
    assert_eq!(drive(&mut s, &id), Status::Failed);
}

fn naps_then_undoes(ctx: &mut Ctx<'_>, _: &Value) -> Result<Value, Flow> {
    ctx.db_step("work", "s#Work", &json!({}), |w| {
        w.add("work", 1);
        Ok(json!(1))
    })?;
    match ctx.sleep("nap", 100) {
        Err(Flow::Canceled) => {
            ctx.cleanup();
            ctx.db_step("undo", "s#Undo", &json!({}), |w| {
                w.add("work", -1);
                Ok(json!(1))
            })?;
            Err(Flow::Canceled)
        }
        other => other,
    }
}

#[test]
fn de_cancel_runs_a_bounded_cleanup_and_ends_canceled() {
    let mut w = world(naps_then_undoes);
    let id = begin(&mut w);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS).map(|o| o.1),
        Some(Status::Waiting)
    );
    assert!(cancel(&mut w.store, &id, false));
    assert_eq!(drive(&mut w, &id), Status::Canceled);
    assert_eq!(table(&w, "work"), 0, "the cleanup step ran");
}

fn counts_up(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    let n = p["n"].as_i64().unwrap_or(0);
    ctx.db_step("count", "s#Count", p, |w| {
        w.add("count", 1);
        Ok(json!(n))
    })?;
    if n < 3 {
        return ctx.continue_as_new(json!({ "n": n + 1 }));
    }
    Ok(json!({ "n": n }))
}

/// The last run of the chain that starts at `id`.
fn chain(w: &World, id: &str) -> Vec<String> {
    let mut out = vec![id.to_string()];
    while let Some(next) = w
        .store
        .run(out.last().unwrap())
        .and_then(|r| r.result)
        .and_then(|r| r.get("continuedAs").and_then(Value::as_str).map(str::to_string))
    {
        out.push(next);
    }
    out
}

#[test]
fn de_can_keeps_one_chain_through_every_crash_point() {
    let run_chain = |w: &mut World| {
        let id = start(&mut w.store, &w.reg, request("order-1", "n1", json!({"n": 1})))
            .unwrap()
            .job_run_id;
        for _ in 0..10 {
            let ids = chain(w, &id);
            let last = ids.last().unwrap().clone();
            if w.store.run(&last).unwrap().status.terminal() {
                return ids;
            }
            drive_all(w, &[&last]);
        }
        panic!("chain did not end");
    };
    let mut base = world(counts_up);
    let ids = run_chain(&mut base);
    assert_eq!(ids.len(), 3);
    let last = base.store.run(&ids[2]).unwrap();
    assert_eq!((last.result.clone(), last.continued_from.as_deref()), (Some(json!({"n": 3})), Some(ids[1].as_str())));
    assert_eq!(last.business_key, "order-1");
    assert_eq!(table(&base, "count"), 3);
    let points = base.faults.lock().unwrap().count;
    for at in 0..points {
        for after in [false, true] {
            let mut w = world(counts_up);
            w.faults.lock().unwrap().stop = Some((at, after));
            let ids = run_chain(&mut w);
            let case = format!("stop at {at}, after {after}");
            assert_eq!((ids.len(), w.store.run_count(), table(&w, "count")), (3, 3, 3), "{case}");
        }
    }
}

fn continues_too_early(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    if p["n"].as_i64() == Some(1) {
        return Ok(json!("done"));
    }
    ctx.sleep("nap", 10)?;
    ctx.continue_as_new(json!({ "n": 1 }))
}

#[test]
fn de_can_refuses_while_a_signal_is_unconsumed() {
    let mut w = world(continues_too_early);
    w.reg.register_signal(SERVICE, "approve");
    let id = begin(&mut w);
    let _ = work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS);
    signal(&mut w.store, &w.reg, &id, "approve", "k1", &json!(1)).unwrap();
    assert_eq!(drive(&mut w, &id), Status::Failed);
    assert!(w.store.run(&id).unwrap().reason.unwrap().contains("continue_unsettled"));
    assert_eq!(w.store.run_count(), 1);
}

#[test]
fn de_idpolicy_applies_each_reuse_policy() {
    let mut w = world(order);
    let mut always = request("order-1", "n1", json!({}));
    always.reuse = Reuse::Always;
    let id = start(&mut w.store, &w.reg, always).unwrap().job_run_id;
    assert_eq!(drive(&mut w, &id), Status::Done);
    let mut again = request("order-1", "n2", json!({}));
    again.reuse = Reuse::Always;
    let second = start(&mut w.store, &w.reg, again).unwrap().job_run_id;
    assert_ne!(second, id, "always: a new run after a done one");
    let mut open = request("order-1", "n3", json!({}));
    open.reuse = Reuse::Always;
    assert_eq!(start(&mut w.store, &w.reg, open), Err(Refusal::BusinessKeyOpen), "never two open runs");

    let mut f = world(refuses);
    let id = start(&mut f.store, &f.reg, request("order-1", "n1", json!({}))).unwrap().job_run_id;
    assert_eq!(drive(&mut f, &id), Status::Failed);
    let mut never = request("order-1", "n2", json!({}));
    never.reuse = Reuse::Never;
    assert_eq!(start(&mut f.store, &f.reg, never), Err(Refusal::BusinessKeyClosed));
}

#[test]
fn de_pinned_a_new_build_skips_the_old_digest_and_an_old_member_recovers() {
    let mut w = world(order);
    let id = begin(&mut w);
    let mut newer = Registry::default();
    newer.register(SERVICE, "v2", order);
    let digests: HashSet<String> = ["v1".to_string()].into();
    // an old member takes the run and dies
    w.store.claim("old-a", &digests, LEASE_MS).unwrap().unwrap();
    w.store.advance(LEASE_MS + 1);
    assert_eq!(work_once(&mut w.store, &newer, &mut w.dest, "new-a", LEASE_MS), None);
    assert_eq!(
        work_once(&mut w.store, &w.reg, &mut w.dest, "old-b", LEASE_MS).map(|o| o.1),
        Some(Status::Done)
    );
    assert_eq!(w.store.run(&id).unwrap().digest, "v1");
}

fn order_changed(ctx: &mut Ctx<'_>, p: &Value) -> Result<Value, Flow> {
    ctx.external("charge-first", "pay", &json!({"order": p["orderId"]}))
}

#[test]
fn de_replay_ci_matches_open_and_closed_journals_without_writes() {
    let mut w = world(order);
    let id = begin(&mut w);
    assert_eq!(drive(&mut w, &id), Status::Done);
    let (stock, sends) = (table(&w, "stock"), w.dest.sends.clone());
    let stored = w.store.steps(&id).len();
    assert_eq!(verify_replay(&w.store, &w.reg, &id), Ok(stored));
    assert_eq!((table(&w, "stock"), w.dest.sends.clone()), (stock, sends), "no writes, no sends");
    let mut changed = Registry::default();
    changed.register(SERVICE, "v1", order_changed);
    assert!(verify_replay(&w.store, &changed, &id).unwrap_err().contains("replay mismatch"));

    let mut open = signal_world();
    let id = begin(&mut open);
    let _ = work_once(&mut open.store, &open.reg, &mut open.dest, "m0", LEASE_MS);
    assert_eq!(verify_replay(&open.store, &open.reg, &id), Ok(1), "an open prefix passes");
    assert_eq!(open.store.steps(&id).len(), 1);
}

/// DE2 archive (plan 20 §3.8, 28 §6): archive only closed runs, verify before pruning, keep the original scope and
/// legal holds, and keep the run row so the start rules still hold.
#[test]
fn de2_archive_verifies_before_prune_and_keeps_scope_and_holds() {
    use crate::service::durable::canonical_hash;
    use crate::service::durable_archive::{archive, prune, read, verify, ArchiveRefusal};
    let mut w = signal_world();
    let id = begin(&mut w);
    let _ = work_once(&mut w.store, &w.reg, &mut w.dest, "m0", LEASE_MS);
    assert_eq!(archive(&w.store, &id).unwrap_err(), ArchiveRefusal::Open, "an open run");
    assert_eq!(archive(&w.store, "R-none").unwrap_err(), ArchiveRefusal::NoRun);
    signal(&mut w.store, &w.reg, &id, "approve", "k1", &json!({"ok": true})).unwrap();
    drive_all(&mut w, &[id.as_str()]);
    let a = archive(&w.store, &id).unwrap();
    assert!(verify(&a));
    assert_eq!(a.body["steps"].as_array().unwrap().len(), w.store.steps(&id).len());
    assert_eq!(a.body["signals"][0]["key"], "k1");
    assert_eq!(archive(&w.store, &id).unwrap().hash, a.hash, "the same rows give the same hash");
    assert_eq!(read(&a, "project-2").unwrap_err(), ArchiveRefusal::Forbidden);
    assert_eq!(read(&a, "project-1").unwrap()["run"]["status"], "Done");

    // a legal hold keeps the journal
    assert_eq!(prune(&mut w.store, &a, true), Err(ArchiveRefusal::Held));
    // a changed body fails its hash; a forged hash fails the live compare
    let mut changed = a.clone();
    changed.body["run"]["result"] = json!("other");
    assert_eq!(prune(&mut w.store, &changed, false), Err(ArchiveRefusal::Mismatch));
    assert_eq!(read(&changed, "project-1").unwrap_err(), ArchiveRefusal::Mismatch);
    let mut forged = a.clone();
    forged.body["steps"] = json!([]);
    forged.hash = canonical_hash(&forged.body);
    assert_eq!(prune(&mut w.store, &forged, false), Err(ArchiveRefusal::Mismatch));
    assert!(!w.store.steps(&id).is_empty(), "nothing deleted yet");

    prune(&mut w.store, &a, false).unwrap();
    assert!(w.store.steps(&id).is_empty() && w.store.signals(&id).is_empty());
    let run = w.store.run(&id).unwrap();
    assert_eq!((run.status, run.result.is_some()), (Status::Done, true));
    // the receipt stays: the same request gets the same run
    let again = start(&mut w.store, &w.reg, request("order-1", "n1", json!({"orderId": "order-1"}))).unwrap();
    assert_eq!(again.job_run_id, id);
    // the archive no longer matches the pruned rows, so a second prune is refused
    assert_eq!(prune(&mut w.store, &a, false), Err(ArchiveRefusal::Mismatch));
    assert_eq!(read(&a, "project-1").unwrap()["signals"][0]["key"], "k1");
}

    };
}

mod mem {
    use super::*;
    type S = MemStore;
    de0_suite!();
}

mod entity {
    use super::*;
    type S = EntityStore;
    de0_suite!();

    pub(super) fn world_for_tests() -> World {
        world(order)
    }

    pub(super) fn request_for_tests(params: Value) -> StartRequest {
        request("order-1", "n1", params)
    }
}

/// A failed write rolls back the journal row of its step: the two commit in one transaction.
#[test]
fn entity_step_writes_and_journal_commit_together() {
    use super::durable::{StepKind, Writes};
    let mut w = entity::world_for_tests();
    let id = start(
        &mut w.store,
        &w.reg,
        entity::request_for_tests(json!({"orderId": "order-1"})),
    )
    .unwrap()
    .job_run_id;
    let digests: HashSet<String> = ["v1".to_string()].into();
    let (run, _) = w.store.claim("a", &digests, LEASE_MS).unwrap().unwrap();
    let fence = Fence {
        job_run_id: id.clone(),
        generation: run.generation,
        member: "a".into(),
    };
    let step = |seq: usize| super::durable::StepRecord {
        seq,
        step_id: format!("s{seq}"),
        kind: StepKind::Db,
        args_hash: "h".into(),
        op_key: format!("k{seq}"),
        state: StepState::Resolved(json!(seq)),
    };
    let mut fails = EntityStore::new(w.store.facade().clone(), "cell-a");
    fails.set_clock(w.store.now());
    assert_eq!(
        fails.put_step(&fence, step(0), Writes(vec![("stock".into(), 1)])),
        Err(StoreError::Unavailable),
        "no write mapping"
    );
    assert!(w.store.steps(&id).is_empty(), "the journal row rolled back");
    w.store
        .put_step(&fence, step(0), Writes(vec![("stock".into(), 1)]))
        .unwrap();
    assert_eq!((w.store.steps(&id).len(), w.store.table("stock")), (1, 1));
    assert_eq!(
        w.store.put_step(&fence, step(2), Writes::default()),
        Err(StoreError::Fenced),
        "a gap in the journal"
    );
}
