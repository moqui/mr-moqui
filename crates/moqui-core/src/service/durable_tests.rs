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

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::{json, Value};

use super::durable::{
    start, utc_day, work_once, Ctx, Fence, Flow, Refusal, Registry, SendError, Settle, StartRequest, Status, StepState,
    Store, StoreError, DEFAULT_RETRY_BASE_MS, LEASE_MS,
};
use super::durable_sim::{Faults, MemStore, SharedFaults, SimDest};

/// 2026-12-01T00:00:00Z.
const T0: i64 = 1_796_083_200_000;
const SERVICE: &str = "example.OrderServices.fulfill#Order";

struct World {
    faults: SharedFaults,
    store: MemStore,
    dest: SimDest,
    reg: Registry,
}

fn world(coordinator: super::durable::Coordinator) -> World {
    let faults: SharedFaults = Rc::new(RefCell::new(Faults::default()));
    let mut reg = Registry::default();
    reg.register(SERVICE, "v1", coordinator);
    World {
        store: MemStore::new(T0, Rc::clone(&faults)),
        dest: SimDest::new(Rc::clone(&faults), &[("pay", true), ("mail", false), ("svc", true)]),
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
            Status::Running => w.store.clock += LEASE_MS + 1,
            _ => w.store.clock = w.store.clock.max(run.next_due) + 1,
        }
    }
    panic!("run {id} did not settle");
}

fn table(w: &World, key: &str) -> i64 {
    w.store.table.get(key).copied().unwrap_or(0)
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
    let points = base.faults.borrow().count;
    let mut want = base.store.run(&id).unwrap().result.unwrap();
    want.as_object_mut().unwrap().remove("at");
    assert!(points >= 10, "too few fault points: {points}");

    let (mut done, mut stuck) = (0, 0);
    for at in 0..points {
        for after in [false, true] {
            let mut w = world(order);
            w.faults.borrow_mut().stop = Some((at, after));
            let id = begin(&mut w);
            let status = drive(&mut w, &id);
            let run = w.store.run(&id).unwrap();
            let case = format!("stop at {at}, after {after}: {status:?} {:?}", run.reason);
            assert_eq!(w.store.runs.len(), 1, "{case}");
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
    let variants: [(&str, super::durable::Coordinator); 5] = [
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
        w.store.clock += 61_000;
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
    w.store.clock = due - 1;
    for m in 1..5 {
        assert_eq!(
            work_once(&mut w.store, &reg, &mut w.dest, &format!("n{m}"), LEASE_MS),
            None
        );
    }
    w.store.clock = due;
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
    w.store.clock += LEASE_MS;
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
    w.store.clock += LEASE_MS;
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
