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

//! The job lease's renewal (job_lease.rs); the scheduler's takeover of a lapsed lease is in schedule_tests.rs.

use std::sync::atomic::Ordering;
use std::time::Duration;

use moqui_lib::object::{to_plain_string, Value};

use super::{renew, stamp, LeaseTiming, LocalRuns};
use crate::context::ExecutionContextFactory;

/// plans/archive/High-Level-Review.md HL-026: one renewal extends the leases of this process's runs, a parked one too, but not
/// that of a run past its job timeout and the grace, whose scripts end; a started run whose lock another run holds now
/// is lost, and its scripts end too.
#[test]
fn a_renewal_skips_a_run_past_its_timeout_and_ends_a_run_that_lost_its_lock() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    ctx.factory().extension(|_| LeaseTiming {
        renew_every: Duration::from_secs(60),
        lease: Duration::from_secs(60),
        grace: Duration::ZERO,
    });
    let instance = super::super::jobs::own_instance(ctx.factory());
    let now = crate::cluster::db_now(&facade);
    let old_lease = now + 30_000;
    for (job, holder) in [
        ("OVERDUE", "R-OVERDUE"),
        ("ONTIME", "R-ONTIME"),
        ("UNLIMITED", "R-UNLIMITED"),
        ("PARKED", "R-PARKED"),
        ("LOST", "R-ELSEWHERE"),
        ("EXPIRED", "R-EXPIRED"),
    ] {
        let mut lock = facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
        lock.set("jobName", Value::string(job));
        lock.set("jobRunId", Value::string(holder));
        lock.set("leaseOwner", Value::string(&instance));
        lock.set(
            "leaseExpireDate",
            stamp(if job == "EXPIRED" { now - 1 } else { old_lease }),
        );
        lock.create(&facade).unwrap();
    }
    let runs = ctx.factory().extension(|_| LocalRuns::default());
    let ten = Duration::from_secs(10);
    let five = Some(Duration::from_secs(5));
    let overdue = runs.insert_started("R-OVERDUE", "OVERDUE", ten, five);
    let on_time = runs.insert_started("R-ONTIME", "ONTIME", Duration::ZERO, five);
    let unlimited = runs.insert_started("R-UNLIMITED", "UNLIMITED", ten, None);
    let lost = runs.insert_started("R-LOST", "LOST", Duration::ZERO, five);
    let expired = runs.insert_started("R-EXPIRED", "EXPIRED", Duration::ZERO, five);
    let _parked = super::LocalClaim::new(ctx.factory(), "R-PARKED");
    let mut renewal = renew(ctx.factory()).unwrap();
    assert_eq!(renewal.overdue, ["R-OVERDUE"]);
    renewal.lost.sort();
    assert_eq!(renewal.lost, ["R-EXPIRED", "R-LOST"]);
    assert!(expired.load(Ordering::SeqCst));
    assert_eq!(renewal.renewed, 3, "on time, unlimited and parked: {renewal:?}");
    assert!(overdue.load(Ordering::SeqCst), "the overdue run's scripts end");
    assert!(lost.load(Ordering::SeqCst), "the lost run's scripts end");
    assert!(!on_time.load(Ordering::SeqCst) && !unlimited.load(Ordering::SeqCst));
    let lease_of = |job: &str| -> i64 {
        let row = facade
            .find("moqui.service.job.ServiceJobRunLock")
            .unwrap()
            .eq("jobName", Value::string(job))
            .one()
            .unwrap()
            .unwrap();
        match row.get("leaseExpireDate") {
            Some(Value::Timestamp(at)) => at.as_millisecond(),
            other => panic!("{job} lease {:?}", other.map(to_plain_string)),
        }
    };
    assert_eq!(lease_of("OVERDUE"), old_lease, "not renewed");
    assert_eq!(lease_of("LOST"), old_lease, "another run's lock is not renewed");
    assert_eq!(lease_of("EXPIRED"), now - 1, "a heartbeat cannot revive a lapsed lease");
    for job in ["ONTIME", "UNLIMITED", "PARKED"] {
        assert!(lease_of(job) > old_lease, "{job} renewed a lease's time from now");
    }
}

/// HL-026: a run whose scripts the keeper ended calls no more services, so Rust code it runs stops at its next call
/// rather than going on beside the run that took its lock over; once the run's guard clears the flag, calls go on.
#[test]
fn a_thread_whose_run_was_ended_calls_no_more_services() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::script::interrupt_thread_on(Some(std::sync::Arc::clone(&ended)));
    let call = || crate::service::call::sync("spec.NoSuch.call#Service", &std::collections::BTreeMap::new());
    let running = call().expect_err("no such service");
    assert!(!running.to_string().contains("run was ended"), "{running}");
    ended.store(true, Ordering::SeqCst);
    let refused = call().expect_err("the ended run's call");
    assert!(refused.to_string().contains("run was ended"), "{refused}");
    crate::script::interrupt_thread_on(None);
    let after = call().expect_err("no such service");
    assert!(!after.to_string().contains("run was ended"), "{after}");
}

/// Lease.tla parity: verify_lease requires matching owner, run, unexpired lease, and exact leaseGeneration;
/// renew detects a generation takeover even when leaseOwner and jobRunId match.
#[test]
fn stale_lease_generation_is_refused_and_detected_on_renewal() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let instance = super::super::jobs::own_instance(ctx.factory());
    let now = crate::cluster::db_now(&facade);

    let mut lock = facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
    lock.set("jobName", Value::string("GEN_JOB"));
    lock.set("jobRunId", Value::string("R-GEN"));
    lock.set("leaseOwner", Value::string(&instance));
    lock.set("leaseExpireDate", stamp(now + 60_000));
    lock.set("leaseGeneration", Value::I64(2));
    lock.create(&facade).unwrap();

    assert!(super::verify_lease(&facade, "GEN_JOB", "R-GEN", Some(&instance), 2).unwrap());
    assert!(
        !super::verify_lease(&facade, "GEN_JOB", "R-GEN", Some(&instance), 1).unwrap(),
        "stale generation must be refused"
    );
    assert!(
        !super::verify_lease(&facade, "GEN_JOB", "R-GEN", Some("other-node"), 2).unwrap(),
        "wrong owner must be refused"
    );

    let runs = ctx.factory().extension(|_| LocalRuns::default());
    let stale_interrupt = runs.insert_started_with_generation("R-GEN", "GEN_JOB", Duration::ZERO, None, 1);
    let renewal = renew(ctx.factory()).unwrap();
    assert_eq!(renewal.lost, ["R-GEN"]);
    assert!(
        stale_interrupt.load(Ordering::SeqCst),
        "stale generation must be interrupted on renewal"
    );
}
