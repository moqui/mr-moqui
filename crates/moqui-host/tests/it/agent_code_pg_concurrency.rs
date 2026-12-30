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

//! Real PostgreSQL row-lock concurrency proofs for Agent Code (plan 09 §4.1, DECISIONS #320):
//!
//! The in-memory entity driver takes snapshots and has no `SELECT ... FOR UPDATE` row locks. This integration test
//! boots embedded PostgreSQL and races concurrent threads behind a barrier against four lock-guarded invariants:
//!
//! 1. Full DDL verification: `check_all_tables()` creates all framework + all 112 `agent-code` tables, indexes, and
//!    extensions on real PostgreSQL with zero DDL errors.
//! 2. `CO-BUDGET`: 6 threads race to reserve `$0.60` on one `$1.00` budget; exactly 1 wins and 5 get `Exhausted`.
//! 3. `run::lease::claim`: 6 workers race to claim an unleased (and then expired) harness run; exactly 1 wins each
//!    round and `leaseGeneration` advances strictly by 1.
//! 4. `audit::append`: 6 threads append concurrently to a BRAND-NEW uninitialized audit stream without any process
//!    mutex; `ForceNew` head creation + PostgreSQL row locks serialize all 6 appends into a valid hash chain `1..=6`.
//! 5. `ops::set_switch`: 6 threads race on an EMPTY `AgentKillSwitch` table; serializing on `AgentAuditStream("ops")`
//!    produces strictly monotonic global generations `1..=6` and an unbroken `"ops"` audit chain.
//! 6. `landing::enqueue`: 6 threads race to enqueue onto a BRAND-NEW target queue; `ForceNew` queue creation +
//!    PostgreSQL row locks serialize all 6 enqueues with contiguous `queueSeq` `1..=6`.
//! 7. `state_lease::acquire`: 6 holders race to acquire a BRAND-NEW state lease; `ForceNew` seed row + PostgreSQL
//!    row locks produce 1 win at generation 1 and 5 `Busy` refusals.
//! 8. `memory::save`: 6 writers race to create distinct docs in a BRAND-NEW memory scope; `ForceNew` index row +
//!    PostgreSQL row locks produce contiguous `index_revision` `1..=6` with 0 PK conflicts.
//! 9. `device::open`: 6 threads race to claim a brand-new device slot; locking the host row prevents PK conflicts,
//!    exactly 1 wins and 5 get `Busy`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "code"))]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use moqui_code::audit;
use moqui_code::budget::{self, BudgetSpec, Charge, Key, ReserveRefusal};
use moqui_code::device::{self, OpenRefusal, OpenSpec, Platform};
use moqui_code::landing::{self, EnqueueSpec, Enqueued, Evidence};
use moqui_code::memory::{self, Save};
use moqui_code::ops::{self, Actor, SwitchScope};
use moqui_code::run::lease;
use moqui_code::state_lease::{self, LeaseRefusal};
use moqui_core::driver::DbDriver;
use moqui_core::entity::EntityFacade;
use moqui_core::transaction::{PoolConfig, TransactionAttribute};
use moqui_host::db::embedded::EmbeddedCluster;
use moqui_host::db::entity_facade::open_entity_facade_components;
use moqui_lib::object::Value;
use rust_decimal::Decimal;
use serde_json::json;

const CALLERS: usize = 6;
const T0: i64 = 1_765_270_800_000;
const DAY: i64 = 86_400_000;

fn usd(text: &str) -> Decimal {
    text.parse().unwrap()
}

fn component_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base")
        .join(name)
}

fn pool() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: CALLERS as u32 + 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    }
}

fn open_code_facade(dir: &std::path::Path) -> (EmbeddedCluster, EntityFacade) {
    let (cluster, driver) = EmbeddedCluster::start(dir, 24).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let facade = open_entity_facade_components(
        &component_dir("framework"),
        &[component_dir("agent-code").join("entity")],
        Arc::clone(&driver),
        pool(),
        "postgres",
    )
    .unwrap();
    facade.check_all_tables().unwrap();
    let mut st = facade.make_value("moqui.basic.StatusType").unwrap();
    st.set("statusTypeId", Value::string("AgentRun"));
    st.create(&facade).unwrap();
    let mut si = facade.make_value("moqui.basic.StatusItem").unwrap();
    si.set("statusId", Value::string(moqui_code::run::WORKING));
    si.set("statusTypeId", Value::string("AgentRun"));
    si.create(&facade).unwrap();
    (cluster, facade)
}

#[test]
fn agent_code_row_locks_serialize_concurrent_postgres_races() {
    if !crate::common::own_process() {
        return;
    }
    let _serial = crate::common::serial();
    let dir = crate::common::temp_dir("moqui-code-pg-race");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, facade) = open_code_facade(&dir);

    race_co_budget(&facade);
    race_harness_run_lease(&facade);
    race_audit_stream(&facade);
    race_ops_switches(&facade);
    race_landing_queue(&facade);
    race_state_lease(&facade);
    race_memory_scope(&facade);
    race_device_slot(&facade);

    drop(facade);
    drop(cluster);
}

fn race_co_budget(facade: &EntityFacade) {
    let budget_id = budget::create_budget(
        facade,
        &BudgetSpec {
            scope_type: "project",
            scope_id: "pg-p1",
            currency: "USD",
            limit: usd("1.00"),
            period_start: T0 - DAY,
            period_end: T0 + DAY,
        },
    )
    .unwrap();

    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let b = budget_id.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let key = Key {
                    origin: "cell-pg".into(),
                    effect: format!("eff-{i}"),
                    attempt: 1,
                    charge: Charge::Tokens,
                    currency: "USD".into(),
                };
                bar.wait();
                budget::reserve(&f, &key, &[b.as_str()], Some(usd("0.60")), &format!("run-{i}"), 1, T0).unwrap()
            })
        })
        .collect();

    let mut won = 0usize;
    let mut exhausted = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(_) => won += 1,
            Err(ReserveRefusal::Exhausted(id)) if id == budget_id => exhausted += 1,
            other => panic!("unexpected CO-BUDGET outcome: {other:?}"),
        }
    }
    assert_eq!(won, 1, "exactly one caller may hold $0.60 of a $1.00 budget");
    assert_eq!(exhausted, CALLERS - 1);
    assert_eq!(budget::totals(facade, &budget_id).unwrap().held, usd("0.60"));
}

fn race_harness_run_lease(facade: &EntityFacade) {
    let mut conv = facade.make_value("moqui.agent.AgentConversation").unwrap();
    conv.set("conversationId", Value::string("pg-c1"));
    conv.create(facade).unwrap();
    let mut run = facade.make_value("moqui.agent.AgentRun").unwrap();
    run.set("agentRunId", Value::string("pg-r1"));
    run.set("conversationId", Value::string("pg-c1"));
    run.set("harnessThreadId", Value::string("pg-ht1"));
    run.set("statusId", Value::string(moqui_code::run::WORKING));
    run.create(facade).unwrap();

    // Round 1: 6 workers race for the unleased run -> exactly 1 wins at generation 1.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                bar.wait();
                lease::claim(&f, "pg-r1", &format!("worker-{i}"), lease::DEFAULT_LEASE_MS, T0).unwrap()
            })
        })
        .collect();
    let wins: Vec<i64> = handles.into_iter().filter_map(|h| h.join().unwrap()).collect();
    assert_eq!(wins, vec![1], "exactly one worker may claim the initial lease at gen 1");

    // Round 2: after expiry, 6 workers race for takeover -> exactly 1 wins at generation 2.
    let after = T0 + lease::DEFAULT_LEASE_MS;
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                bar.wait();
                lease::claim(&f, "pg-r1", &format!("takeover-{i}"), lease::DEFAULT_LEASE_MS, after).unwrap()
            })
        })
        .collect();
    let wins: Vec<i64> = handles.into_iter().filter_map(|h| h.join().unwrap()).collect();
    assert_eq!(
        wins,
        vec![2],
        "exactly one worker may take over an expired lease at gen 2"
    );
    for i in 0..CALLERS {
        let owner = format!("worker-{i}");
        assert!(!lease::renew(facade, "pg-r1", &owner, 1, lease::DEFAULT_LEASE_MS, after).unwrap());
        assert!(!lease::release(facade, "pg-r1", &owner, 1).unwrap());
    }
}

fn race_audit_stream(facade: &EntityFacade) {
    // Race CALLERS threads on a BRAND-NEW uninitialized stream WITHOUT stream_lock() to prove ForceNew head creation
    // + PostgreSQL SELECT ... FOR UPDATE serialize all concurrent appends from sequence 1 into an unbroken chain.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let tx = f.transactions_for("moqui.agent.code.AgentAuditStream").unwrap();
                bar.wait();
                tx.run(TransactionAttribute::ForceNew, None, || {
                    audit::append(&f, "pg-race", "concurrent", &json!({"caller": i}), T0 + i as i64)
                })
                .unwrap()
            })
        })
        .collect();

    let mut seqs: Vec<i64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    seqs.sort_unstable();
    let expected: Vec<i64> = (1..=(CALLERS as i64)).collect();
    assert_eq!(
        seqs, expected,
        "all concurrent appends must receive contiguous sequences 1..=N"
    );
    assert_eq!(
        audit::verify(facade, "pg-race").unwrap(),
        None,
        "hash chain must verify unbroken after concurrent Postgres appends"
    );
}

fn race_ops_switches(facade: &EntityFacade) {
    // Race CALLERS threads setting distinct kill switches on an initially EMPTY AgentKillSwitch table.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let actor = Actor::Operator(format!("ops-{i}"));
                let scope_id = format!("model-{i}");
                bar.wait();
                ops::set_switch(&f, &actor, SwitchScope::Model, &scope_id, "pg race", T0 + i as i64)
                    .unwrap()
                    .unwrap()
            })
        })
        .collect();

    let mut gens: Vec<i64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    gens.sort_unstable();
    let expected: Vec<i64> = (1..=(CALLERS as i64)).collect();
    assert_eq!(
        gens, expected,
        "global switch generations must be strictly contiguous 1..=N"
    );
    assert_eq!(
        audit::verify(facade, audit::OPS).unwrap(),
        None,
        "ops audit chain must verify unbroken after concurrent switch updates"
    );
}

fn race_landing_queue(facade: &EntityFacade) {
    // Race CALLERS threads enqueueing onto a BRAND-NEW (repository, targetRef) landing queue.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let key = format!("pg-land-key-{i}");
                let spec = EnqueueSpec {
                    project_id: "pg-p1",
                    conversation_id: "pg-c1",
                    work_root_id: "pg-wr1",
                    user_id: "u1",
                    repository_id: "pg-repo-new",
                    target_ref: "refs/heads/main",
                    request_key: &key,
                    policy_source: "protected",
                    evidence: Evidence {
                        checkpoint_id: format!("ck-{i}"),
                        tree_hash: format!("tree-{i}"),
                        ownership_digest: format!("own-{i}"),
                        operation_ids: vec![format!("op-{i}")],
                        patch_bytes: 128,
                    },
                    expire_ms: T0 + DAY,
                };
                bar.wait();
                match landing::enqueue(&f, &spec, T0 + i as i64).unwrap().unwrap() {
                    Enqueued::New(id) => id,
                    other => panic!("expected new landing request, got {other:?}"),
                }
            })
        })
        .collect();

    let mut seqs: Vec<i64> = handles
        .into_iter()
        .map(|h| {
            let id = h.join().unwrap();
            landing::load(facade, &id).unwrap().queue_seq
        })
        .collect();
    seqs.sort_unstable();
    let expected: Vec<i64> = (1..=(CALLERS as i64)).collect();
    assert_eq!(
        seqs, expected,
        "concurrent brand-new landing enqueues must receive contiguous queue_seq 1..=N"
    );
}

fn race_state_lease(facade: &EntityFacade) {
    // Race CALLERS holders to acquire a BRAND-NEW state lease -> exactly 1 wins at generation 1, rest get Busy.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                bar.wait();
                state_lease::acquire(&f, "spec-scope", "pg-scope-new", &format!("run:{i}"), T0).unwrap()
            })
        })
        .collect();

    let mut won = 0usize;
    let mut busy = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(token) => {
                assert_eq!(token.generation, 1);
                won += 1;
            }
            Err(LeaseRefusal::Busy { .. }) => busy += 1,
            other => panic!("unexpected state_lease outcome: {other:?}"),
        }
    }
    assert_eq!(won, 1, "exactly one holder may win a brand-new state lease");
    assert_eq!(busy, CALLERS - 1);
}

fn race_memory_scope(facade: &EntityFacade) {
    // Race CALLERS writers creating distinct docs in a BRAND-NEW memory scope -> contiguous index revisions 1..=N.
    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let text =
                    format!("---\nslug: doc-{i}\ntitle: Doc {i}\nsummary: Summary for doc {i}\n---\n\nBody {i}.\n");
                let acls = BTreeSet::new();
                let req = Save {
                    scope_kind: "root",
                    scope_id: "pg-mem-new",
                    doc_id: None,
                    expected: 0,
                    text: &text,
                    user_id: "u1",
                    source_acl_ids: &acls,
                };
                bar.wait();
                memory::save(&f, &req, T0 + i as i64).unwrap().unwrap().index_revision
            })
        })
        .collect();

    let mut revs: Vec<i64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    revs.sort_unstable();
    let expected: Vec<i64> = (1..=(CALLERS as i64)).collect();
    assert_eq!(
        revs, expected,
        "concurrent saves into a brand-new memory scope must receive contiguous index revisions 1..=N"
    );
}

fn race_device_slot(facade: &EntityFacade) {
    let mut host = facade.make_value("moqui.agent.code.AgentDeviceHost").unwrap();
    host.set("deviceHostId", Value::string("pg-host-1"));
    host.set("statusId", Value::string("active"));
    host.set("enabled", Value::string("Y"));
    host.create(facade).unwrap();

    let barrier = Arc::new(Barrier::new(CALLERS));
    let handles: Vec<_> = (0..CALLERS)
        .map(|i| {
            let f = facade.clone();
            let bar = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let spec = OpenSpec {
                    host_id: "pg-host-1".into(),
                    platform: Platform::Android,
                    device_ref: "emu-5554".into(),
                    user_id: format!("u-{i}"),
                    run_id: format!("r-{i}"),
                    request_id: format!("req-{i}"),
                };
                bar.wait();
                device::open(&f, &spec, T0).unwrap()
            })
        })
        .collect();

    let mut won = 0usize;
    let mut busy = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(_) => won += 1,
            Err(OpenRefusal::Busy(_)) => busy += 1,
            other => panic!("unexpected device::open outcome: {other:?}"),
        }
    }
    assert_eq!(won, 1, "exactly one caller may claim a new device slot");
    assert_eq!(busy, CALLERS - 1);
}
