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

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::object::Value;

use super::super::pool::ServicePools;
use super::parse_cron;
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// As Java's `scheduleAtFixedRate(jobRunner, 120, rate)`, the first job pass waits 120 seconds; the hooks do not.
#[test]
fn the_first_job_pass_waits_the_initial_delay_and_none_runs_without_a_runner() {
    let start = Instant::now();
    let minute = Duration::from_secs(60);
    let mut clock = super::Clock::new(start, true, minute);
    assert_eq!(clock.due(start + Duration::from_secs(30)), (false, false));
    assert_eq!(clock.due(start + Duration::from_secs(61)), (false, true));
    assert_eq!(clock.due(start + Duration::from_secs(120)), (true, false));
    assert_eq!(clock.due(start + Duration::from_secs(150)), (false, true));
    assert_eq!(clock.due(start + Duration::from_secs(170)), (false, false));
    assert_eq!(clock.due(start + Duration::from_secs(181)), (true, false));
    let mut off = super::Clock::new(start, false, minute);
    assert_eq!(off.due(start + Duration::from_secs(61)), (false, true));
    assert_eq!(off.due(start + Duration::from_secs(600)), (false, true));
}

/// The parser itself is tested in moqui-lib (`cron/tests.rs`); this is the framework's use of it.
#[test]
fn quartz_patterns_parse_and_describe() {
    parse_cron("0 0/15 * * * ?").unwrap();
    assert_eq!(parse_cron("0 0 2 * * ?").unwrap().describe(), "At 02:00.");
    let every = parse_cron("* * * * * *").unwrap();
    let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system());
    let next = every.next_after(&now).unwrap();
    let wait = next.timestamp().as_second() - now.timestamp().as_second();
    assert!((0..=1).contains(&wait), "{wait}");
    // Sunday is day 1 and Monday day 2, as in Quartz.
    parse_cron("0 0 8 ? * 2").unwrap();
    assert!(parse_cron("*/5 * * * *")
        .unwrap_err()
        .to_string()
        .contains("6 or 7 fields"));
}

#[test]
fn call_future_returns_the_out_parameter() {
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    register_echo();
    let pools = ServicePools::bounded(2, 8);
    let mut params = BTreeMap::new();
    params.insert("note".into(), Value::string("hello"));
    let out = pools.call_future("echo#Note", &params).unwrap();
    assert_eq!(out.get("note").and_then(Value::as_str), Some("hello"));
}

#[test]
fn full_queue_call_future_returns_immediately() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    register_echo();
    let pools = ServicePools::bounded(1, 1);
    let hold = Hold::new();
    fill_queue(&pools, &hold);
    let started = Instant::now();
    let err = pools.call_future("echo#Note", &BTreeMap::new()).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1), "call_future blocked");
    assert!(err.to_string().contains("queue"), "{err}");
}

#[test]
fn one_worker_call_future_uses_a_reserved_thread() {
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    register_echo();
    let factory = Arc::clone(ctx.factory());
    let pools = ServicePools::bounded(1, 1);
    let shared = pools.shared_handle();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    pools
        .submit_task(move || {
            let worker_ctx = factory.new_context();
            let _entered = worker_ctx.enter();
            let mut params = BTreeMap::new();
            params.insert("note".into(), Value::string("nested"));
            let out = shared.call_future("echo#Note", &params).unwrap();
            done_tx.send(out).unwrap();
        })
        .unwrap();
    let out = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("reserved call finished");
    assert_eq!(out.get("note").and_then(Value::as_str), Some("nested"));
}

#[test]
fn dropping_idle_does_not_stop_another_pool() {
    let pools = ServicePools::bounded(1, 4);
    drop(ServicePools::idle());
    let (tx, rx) = std::sync::mpsc::channel();
    pools.submit_task(move || tx.send(()).unwrap()).unwrap();
    rx.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn call_future_without_a_context_names_it() {
    let pools = ServicePools::bounded(1, 1);
    let err = pools.call_future("echo#Note", &BTreeMap::new()).unwrap_err();
    assert!(err.to_string().contains("execution context"), "{err}");
}

#[test]
fn default_conf_sizes_and_drop_joins() {
    let text = std::fs::read_to_string(framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
    // `worker-pool-max` 22, less the 2 job workers of `job-pool-core`.
    let pools = super::super::start_pools(&text).unwrap();
    assert_eq!(pools.sizes(), (20, 65_535));
    drop(pools);
    // With no `worker-queue`, Java's code default.
    let missing = super::super::start_pools("<moqui-conf/>").unwrap();
    assert_eq!(missing.sizes(), (20, 65_536));
    drop(missing);
    let junk =
        super::super::start_pools(r#"<moqui-conf><tools worker-pool-max="nope" worker-queue="nope"/></moqui-conf>"#)
            .unwrap();
    assert_eq!(junk.sizes(), (20, 65_536));
    drop(junk);
    let none = super::super::start_pools(r#"<moqui-conf><tools worker-pool-max="0"/></moqui-conf>"#);
    assert!(none.is_err(), "a pool with no workers can never run anything");
}

/// As Java, `scheduled-job-check-time="0"` starts no job runner; the tick hooks keep the default interval.
#[test]
fn a_check_time_of_zero_runs_no_job_passes() {
    let off = super::super::start_pools(r#"<moqui-conf><service-facade scheduled-job-check-time="0"/></moqui-conf>"#)
        .unwrap();
    assert_eq!(off.runner_stats(), None, "no job runner");
    assert_eq!(off.check_interval(), Duration::from_secs(60));
    assert_eq!(off.tick().jobs_run, 0);
    assert_eq!(off.runner_stats(), None, "a tick runs no job pass");
    drop(off);
    let on = super::super::start_pools(r#"<moqui-conf><service-facade scheduled-job-check-time="5"/></moqui-conf>"#)
        .unwrap();
    assert!(on.runner_stats().is_some());
    assert_eq!(on.check_interval(), Duration::from_secs(5));
}

// ---- scheduled jobs ----------------------------------------------------------------------

const SERVICES: &str = r#"<services>
        <service verb="echo" noun="Note" authenticate="false" transaction="ignore">
            <in-parameters><parameter name="note"/></in-parameters>
            <out-parameters><parameter name="note"/></out-parameters>
        </service>
        <service verb="mark" noun="Row">
            <in-parameters><parameter name="note"/></in-parameters>
            <actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                <script>made.set("testId", note); made.set("testMedium", "from-job");</script>
                <entity-create value-field="made"/>
            </actions>
        </service>
        <service verb="markOpen" noun="Row" authenticate="false">
            <in-parameters><parameter name="note"/></in-parameters>
            <actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                <script>made.set("testId", note); made.set("testMedium", "open");</script>
                <entity-create value-field="made"/>
            </actions>
        </service>
        <service verb="fail" noun="Always">
            <actions><message error="true">job failed</message></actions>
        </service>
    </services>"#;

struct Jobs {
    ctx: ExecutionContext,
    facade: EntityFacade,
}

fn jobs_world(workers: usize, queue: usize) -> Jobs {
    jobs_world_with(workers, queue, None, |_| {})
}

/// [`jobs_world`], with the `extra` services file and `register` run on the factory before any service definition is
/// read (for rust services).
fn jobs_world_with(
    workers: usize,
    queue: usize,
    extra: Option<&str>,
    register: impl FnOnce(&ExecutionContextFactory),
) -> Jobs {
    jobs_world_on(workers, queue, extra, register, crate::testing::open())
}

/// [`jobs_world_with`] over `facade` (one whose statements go on a tape, say).
fn jobs_world_on(
    workers: usize,
    queue: usize,
    extra: Option<&str>,
    register: impl FnOnce(&ExecutionContextFactory),
    facade: EntityFacade,
) -> Jobs {
    // a file for each harness: tests in parallel would otherwise write and lint one shared file
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("moqui-jobs-{}-{seq}.xml", std::process::id()));
    std::fs::write(&path, SERVICES).unwrap();
    let pools = ServicePools::bounded(workers, queue);
    let ctx = ExecutionContextFactory::test_context_with("", pools);
    register(ctx.factory());
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let mut paths = vec![path.clone()];
        if let Some(extra) = extra {
            let extra_path = path.with_extension("extra.xml");
            std::fs::write(&extra_path, extra).unwrap();
            paths.push(extra_path);
        }
        let failures = crate::service::lint(&paths).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    Jobs { ctx, facade }
}

fn create(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(name).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

fn add_job(world: &Jobs, name: &str, service: &str, cron: &str, extra: &[(&str, &str)]) {
    let mut fields = vec![
        ("jobName", name),
        ("serviceName", service),
        ("cronExpression", cron),
        ("paused", "N"),
    ];
    fields.extend_from_slice(extra);
    create(&world.facade, "moqui.service.job.ServiceJob", &fields);
}

fn runs(world: &Jobs, name: &str) -> Vec<crate::entity::EntityValue> {
    world
        .facade
        .find("moqui.service.job.ServiceJobRun")
        .unwrap()
        .eq("jobName", Value::string(name))
        .list()
        .unwrap()
        .values()
        .to_vec()
}

fn text(row: &crate::entity::EntityValue, field: &str) -> String {
    row.get(field)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_due_job_runs_once_and_leaves_its_history() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "J1", "mark#Row", "* * * * * *", &[]);
    create(
        &world.facade,
        "moqui.service.job.ServiceJobParameter",
        &[
            ("jobName", "J1"),
            ("parameterName", "note"),
            ("parameterValue", "ran-once"),
        ],
    );
    let pools = world.ctx.factory().service_pools();
    let report = pools.tick();
    assert_eq!(report.jobs_run, 1, "{report:?}");
    wait_for("the run to finish", || {
        runs(&world, "J1").iter().any(|run| text(run, "hasError") == "N")
    });
    let row = world
        .facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("ran-once"))
        .one()
        .unwrap()
        .expect("the job's service ran with its stored parameter");
    assert_eq!(text(&row, "testMedium"), "from-job");
    let lock = world
        .facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string("J1"))
        .one()
        .unwrap()
        .expect("the lock row");
    assert_eq!(text(&lock, "jobRunId"), "", "the lock is cleared after the run");
    assert!(!text(&lock, "lastRunTime").is_empty());
    let history = runs(&world, "J1");
    assert_eq!(history.len(), 1);
    // As Java's `ServiceCallJobImpl`, the run records the host it ran on.
    assert!(!text(&history[0], "hostAddress").is_empty());
    assert!(!text(&history[0], "hostName").is_empty());
    assert!(!text(&history[0], "runThread").is_empty());
}

/// Stop before a claim. The next scheduler must still see a due job.
#[test]
fn a_stopped_pool_does_not_claim_a_due_job() {
    let world = jobs_world(1, 4);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "NOSTART", "echo#Note", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    // A stopped pool takes no job run.
    pools.shutdown();
    let report = pools.tick();
    assert_eq!(report.jobs_run, 0, "{report:?}");
    assert!(runs(&world, "NOSTART").is_empty());
    assert!(lock_row(&world, "NOSTART").is_none());
}

/// As Java's `ScheduledJobRunner`, the runner's counters are updated after a pass that failed.
#[test]
fn a_failed_pass_is_still_counted() {
    let world = jobs_world(1, 4);
    // A database with no service job entities: the pass fails before it looks at a job.
    let dir = std::env::temp_dir().join(format!("moqui-no-job-entities-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("entity")).unwrap();
    std::fs::create_dir_all(dir.join("conf")).unwrap();
    std::fs::copy(
        framework_dir().join("conf/MoquiDefaultConf.xml"),
        dir.join("conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    world.ctx.factory().set_entity(crate::testing::open_at(&dir));
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick(), super::super::jobs::PassReport::default());
    let stats = pools.runner_stats().expect("a job runner");
    assert_eq!(stats.execute_count, 1);
    assert!(stats.last_execute_millis > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// As Java's `ScheduledJobRunner`, a job whose cron pattern does not parse is logged and skipped, and the jobs
/// after it in the pass still run.
#[test]
fn a_job_with_a_bad_cron_is_skipped_and_the_next_job_runs() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "A0", "mark#Row", "not a cron", &[]);
    add_job(&world, "J1", "mark#Row", "* * * * * *", &[]);
    create(
        &world.facade,
        "moqui.service.job.ServiceJobParameter",
        &[
            ("jobName", "J1"),
            ("parameterName", "note"),
            ("parameterValue", "after-bad"),
        ],
    );
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_failed, 1, "{report:?}");
    assert_eq!(report.jobs_run, 1, "{report:?}");
    wait_for("the good job to finish", || {
        runs(&world, "J1").iter().any(|run| text(run, "hasError") == "N")
    });
    assert!(runs(&world, "A0").is_empty());
}

/// With every execution slot taken, a pass reads no job's lock or history: the bad cron, which fails only once its
/// readiness is checked, is not reached. With a slot free again the same pass checks and runs them.
#[test]
fn a_pass_with_no_free_slot_checks_no_job() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "A0", "echo#Note", "not a cron", &[]);
    add_job(&world, "J1", "echo#Note", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    let shared = pools.shared_handle();
    let busy = usize::try_from(shared.job_slots()).unwrap();
    moqui_lib::sync::lock(&shared.state).jobs_active += busy;
    let report = pools.tick();
    moqui_lib::sync::lock(&shared.state).jobs_active -= busy;
    assert_eq!(
        report,
        super::super::jobs::PassReport {
            jobs_not_checked: 2,
            ..Default::default()
        }
    );
    assert!(runs(&world, "J1").is_empty());
    let report = pools.tick();
    assert_eq!(
        (report.jobs_failed, report.jobs_run, report.jobs_not_checked),
        (1, 1, 0),
        "{report:?}"
    );
}

/// With fewer job workers than jobs due as often, a pass gives its slots to the jobs that ran least recently: the job
/// last in the name order runs on the third pass, where name order alone gave every pass's slots to the first jobs;
/// and a pass that left due jobs without a slot asks for a catch-up pass.
#[test]
fn a_job_later_in_the_name_order_is_not_starved_by_jobs_due_as_often() {
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let pools = world.ctx.factory().service_pools();
    let shared = pools.shared_handle();
    let slots = usize::try_from(shared.job_slots()).unwrap();
    assert!(slots > 0);
    // two passes' worth of jobs before the last one by name, each due every second
    let mut names: Vec<String> = (0..2 * slots).map(|index| format!("A{index}")).collect();
    names.push("Z9".to_string());
    for name in &names {
        add_job(&world, name, "echo#Note", "* * * * * *", &[]);
    }
    let ran = |name: &str| !runs(&world, name).is_empty();
    for pass in 0..3 {
        wait_for("the job workers to be free", || {
            usize::try_from(shared.job_slots()).unwrap() == slots
        });
        // past the next second, so each job run before is due again
        std::thread::sleep(Duration::from_millis(1_050));
        let report = pools.tick();
        assert_eq!(report.jobs_run, slots, "pass {pass}: {report:?}");
        assert!(super::catches_up(&report), "pass {pass} left due jobs: {report:?}");
        let count = names.iter().filter(|name| ran(name)).count();
        assert_eq!(
            count,
            ((pass + 1) * slots).min(names.len()),
            "pass {pass} ran jobs not run before"
        );
    }
    assert!(ran("Z9"), "the last job by name ran on the third pass");
    assert!(!super::catches_up(&super::super::jobs::PassReport::default()));
}

#[test]
fn paused_and_future_jobs_do_not_run_and_a_held_lock_blocks_a_job() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "PAUSED", "echo#Note", "* * * * * *", &[("paused", "Y")]);
    // Every first of January: nothing before now has been missed yet this year only if it ran.
    add_job(&world, "HELD", "echo#Note", "* * * * * *", &[]);
    create(
        &world.facade,
        "moqui.service.job.ServiceJobRunLock",
        &[("jobName", "HELD"), ("jobRunId", "OTHER-INSTANCE")],
    );
    let mut lock = world
        .facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string("HELD"))
        .one()
        .unwrap()
        .unwrap();
    lock.set(
        "lastRunTime",
        moqui_lib::object::basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond()), "Timestamp").value,
    );
    lock.update(&world.facade).unwrap();
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 0, "{report:?}");
    assert_eq!(report.jobs_paused, 1);
    assert!(runs(&world, "HELD").is_empty());
    assert!(runs(&world, "PAUSED").is_empty());
}

#[test]
fn a_failed_run_is_recorded_and_not_retried_before_the_minimum_retry_time() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "BAD", "fail#Always", "* * * * * *", &[("minRetryTime", "60")]);
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the failed run", || {
        runs(&world, "BAD").iter().any(|run| text(run, "hasError") == "Y")
    });
    let run = runs(&world, "BAD").remove(0);
    assert!(text(&run, "errors").contains("job failed"), "{}", text(&run, "errors"));
    std::thread::sleep(Duration::from_millis(1100));
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 0, "{report:?}");
    assert_eq!(runs(&world, "BAD").len(), 1);
}

#[test]
fn a_repeat_count_pauses_the_job_after_that_many_runs() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "ONCE", "echo#Note", "* * * * * *", &[("repeatCount", "1")]);
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the run", || {
        runs(&world, "ONCE").iter().any(|run| !text(run, "endTime").is_empty())
    });
    std::thread::sleep(Duration::from_millis(1100));
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 0, "{report:?}");
    let job = world
        .facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .eq("jobName", Value::string("ONCE"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text(&job, "paused"), "Y");
}

fn lock_row(world: &Jobs, name: &str) -> Option<crate::entity::EntityValue> {
    world
        .facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string(name))
        .one()
        .unwrap()
}

/// `errorHistoryOnly` Y: a success removes its run row. The lock still records that the job ran.
#[test]
fn a_success_with_error_history_only_leaves_no_run_row() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(
        &world,
        "QUIET",
        "echo#Note",
        "* * * * * *",
        &[("errorHistoryOnly", "Y")],
    );
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the success to be removed", || {
        runs(&world, "QUIET").is_empty()
            && lock_row(&world, "QUIET").is_some_and(|lock| text(&lock, "jobRunId").is_empty())
    });
    let lock = lock_row(&world, "QUIET").expect("the lock row");
    assert!(!text(&lock, "lastRunTime").is_empty(), "last run still updates");
}

/// `errorHistoryOnly` Y: a run that errors keeps its row.
#[test]
fn an_error_with_error_history_only_keeps_the_run() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(
        &world,
        "LOUD",
        "fail#Always",
        "* * * * * *",
        &[("errorHistoryOnly", "Y")],
    );
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the failed run", || {
        runs(&world, "LOUD").iter().any(|run| text(run, "hasError") == "Y")
    });
    let history = runs(&world, "LOUD");
    assert_eq!(history.len(), 1);
    assert!(
        text(&history[0], "errors").contains("job failed"),
        "{}",
        text(&history[0], "errors")
    );
}

/// A later success starts after the error, and so is `lastRunTime`: the old error row does not hold the job for
/// `minRetryTime`.
#[test]
fn a_success_after_an_error_does_not_keep_the_retry_delay() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(
        &world,
        "RETRY",
        "fail#Always",
        "* * * * * *",
        &[("minRetryTime", "60"), ("errorHistoryOnly", "Y")],
    );
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the failed run", || {
        runs(&world, "RETRY").iter().any(|run| text(run, "hasError") == "Y")
    });
    std::thread::sleep(Duration::from_millis(1100));
    let held = world.ctx.factory().service_pools().tick();
    assert_eq!(held.jobs_run, 0, "{held:?}");
    // What a success started now records: lastRunTime past the error, and the success row is gone.
    let mut lock = lock_row(&world, "RETRY").expect("the lock row");
    lock.set(
        "lastRunTime",
        moqui_lib::object::basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond()), "Timestamp").value,
    );
    lock.update(&world.facade).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let again = world.ctx.factory().service_pools().tick();
    assert_eq!(again.jobs_run, 1, "{again:?}");
}

/// `repeatCount` still pauses a job that does not keep its success rows. The count is on the lock.
#[test]
fn a_repeat_count_with_error_history_only_pauses_after_that_many_runs() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(
        &world,
        "ONCEH",
        "echo#Note",
        "* * * * * *",
        &[("repeatCount", "1"), ("errorHistoryOnly", "Y")],
    );
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the success to be removed", || {
        runs(&world, "ONCEH").is_empty()
            && lock_row(&world, "ONCEH").is_some_and(|lock| text(&lock, "jobRunId").is_empty())
    });
    std::thread::sleep(Duration::from_millis(1100));
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 0, "{report:?}");
    let job = world
        .facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .eq("jobName", Value::string("ONCEH"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text(&job, "paused"), "Y");
    let lock = lock_row(&world, "ONCEH").expect("the lock row");
    assert_eq!(text(&lock, "runCount"), "1");
    assert!(runs(&world, "ONCEH").is_empty());
}

/// The stored call runs as its caller, the user and the agent run it was made in (the origin of its writes), as a
/// call the queue had room for does; what keeps them is not a parameter of the service.
#[test]
fn a_call_that_finds_the_queue_full_is_stored_as_a_job_and_run_later() {
    type Seen = (Option<String>, Option<crate::context::AgentOrigin>, Vec<String>);
    let seen: Arc<Mutex<Option<Seen>>> = Arc::new(Mutex::new(None));
    let heard = Arc::clone(&seen);
    let caller_service = r#"<services>
                <service verb="see" noun="Caller" type="rust" location="test::queued_caller">
                    <in-parameters><parameter name="note"/></in-parameters>
                </service>
            </services>"#;
    let world = jobs_world_with(1, 1, Some(caller_service), move |factory| {
        factory
            .register_service("test::queued_caller", move |ec, _info, parameters| {
                assert!(!ec.authz_disabled(), "the job worker must check delegated service work");
                let user = crate::user::current_username().ok().flatten();
                let names = parameters.keys().cloned().collect();
                *heard.lock().unwrap() = Some((user, ec.agent_origin(), names));
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let mut user = world.facade.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string("QUEUED_CALLER"));
    user.set("username", Value::string("queued-caller"));
    user.create(&world.facade).unwrap();
    crate::user::internal_login_user("queued-caller").unwrap();
    let origin = crate::context::AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "queue-agent".to_string(),
        run_id: Some("QUEUE_RUN_1".to_string()),
        withheld: None,
    };
    world.ctx.set_agent_origin(Some(origin.clone()));
    // the run's narrowing (user/withhold.rs) is kept with the stored call and set again where it runs
    let withheld = Arc::new(crate::user::withhold::Withheld {
        permissions: ["QUEUED_PERM".to_string()].into(),
        ..Default::default()
    });
    crate::user::withhold::set_withheld(Some(Arc::clone(&withheld)));
    let pools = world.ctx.factory().service_pools();
    pools.call_future("see#Caller", &BTreeMap::new()).unwrap();
    assert_eq!(seen.lock().unwrap().take().unwrap().0.as_deref(), Some("queued-caller"));
    let hold = Hold::new();
    fill_queue(pools, &hold);
    let mut params = BTreeMap::new();
    params.insert("note".into(), Value::string("queued-call"));
    pools.submit("mark#Row", &params).expect("stored, not lost");
    pools.submit("see#Caller", &params).expect("stored, not lost");
    world.ctx.set_agent_origin(None);
    crate::user::withhold::set_withheld(None);
    let stored: Vec<_> = world
        .facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .list()
        .unwrap()
        .values()
        .iter()
        .filter(|job| text(job, "jobName").starts_with(super::super::jobs::QUEUE_PREFIX))
        .cloned()
        .collect();
    assert_eq!(stored.len(), 2);
    let services: Vec<String> = stored.iter().map(|job| text(job, "serviceName")).collect();
    assert!(services.contains(&"mark#Row".to_string()), "{services:?}");
    let envelope: serde_json::Value = serde_json::from_str(&text(&stored[0], "queuedCall")).unwrap();
    let call: serde_json::Value = serde_json::from_str(envelope["body"].as_str().unwrap()).unwrap();
    assert_eq!(call["userName"], "queued-caller");
    assert_eq!(call["authority"]["userId"], "QUEUED_CALLER");
    assert_eq!(call["agentId"], "queue-agent");
    assert_eq!(call["agentRunId"], "QUEUE_RUN_1");
    assert_eq!(call["agentWithheld"]["permissions"], serde_json::json!(["QUEUED_PERM"]));
    assert_eq!(call["parameters"]["note"], "queued-call");
    // Jobs run on their own workers, as Java's `jobWorkerPool`, so the stored call runs while the service queue
    // is still full.
    let mut submitted = 0;
    wait_for("the queued calls to run", || {
        if submitted < 2 {
            submitted += pools.tick().jobs_run;
        }
        seen.lock().unwrap().is_some()
            && world
                .facade
                .find("moqui.test.TestEntity")
                .unwrap()
                .eq("testId", Value::string("queued-call"))
                .one()
                .unwrap()
                .is_some()
    });
    wait_for("the stored call to be removed", || {
        world
            .facade
            .find("moqui.service.job.ServiceJob")
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .all(|job| !text(job, "jobName").starts_with(super::super::jobs::QUEUE_PREFIX))
    });
    let (user, run_origin, names) = seen.lock().unwrap().take().unwrap();
    assert_eq!(user.as_deref(), Some("queued-caller"), "runs as the caller");
    let narrowed = crate::context::AgentOrigin {
        withheld: Some(withheld),
        ..origin
    };
    assert_eq!(
        run_origin,
        Some(narrowed),
        "works for the caller's agent run, narrowed as it is"
    );
    assert!(
        names
            .iter()
            .all(|name| !name.starts_with("_moqui") && !name.starts_with("_origin")),
        "{names:?}"
    );
    assert!(names.contains(&"note".to_string()), "{names:?}");
    hold.open();
}

/// A username that was reused after submission cannot impersonate the original actor on a job worker.
#[test]
fn a_stored_call_refuses_a_reassigned_username() {
    let world = jobs_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let mut account = world.facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("ORIGINAL"));
    account.set("username", Value::string("caller"));
    account.create(&world.facade).unwrap();
    crate::user::internal_login_user("caller").unwrap();
    let pools = world.ctx.factory().service_pools();
    let hold = Hold::new();
    fill_queue(pools, &hold);
    pools
        .submit("mark#Row", &BTreeMap::from([("note".into(), Value::string("REUSED"))]))
        .unwrap();
    crate::user::logout().unwrap();
    account.set("username", Value::string("old"));
    account.set("canonicalUsername", Value::string("old"));
    account.update(&world.facade).unwrap();
    create(
        &world.facade,
        "moqui.security.UserAccount",
        &[
            ("userId", "NEW"),
            ("username", "caller"),
            ("canonicalUsername", "caller"),
        ],
    );
    assert_eq!(queued_jobs(&world.facade).len(), 1);
    pools.tick();
    // a failed queued call is paused and kept, so its refusal stays readable
    wait_for("the queued call to be refused", || {
        queued_jobs(&world.facade).iter().all(|job| text(job, "paused") == "Y")
    });
    hold.open();
    let kept = queued_jobs(&world.facade);
    assert_eq!(kept.len(), 1);
    let history = runs(&world, &text(&kept[0], "jobName"));
    assert_eq!(history.len(), 1);
    assert_eq!(text(&history[0], "hasError"), "Y");
    let row = world
        .facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("REUSED"))
        .one()
        .unwrap();
    assert!(row.is_none());
}

/// A stored call whose narrowing does not read is refused (user/withhold.rs: never run with more than its caller had),
/// and its job paused so the pass does not try it again.
#[test]
fn a_stored_call_that_does_not_read_is_refused_and_paused() {
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let job_name = format!("{}UNREADABLE", super::super::jobs::QUEUE_PREFIX);
    create(
        &world.facade,
        "moqui.service.job.ServiceJob",
        &[
            ("jobName", &job_name),
            ("serviceName", "mark#Row"),
            ("paused", "N"),
            (
                "queuedCall",
                r#"{"parameters":{"note":"never"},"agentId":"assist","agentWithheld":"G1"}"#,
            ),
        ],
    );
    let pools = world.ctx.factory().service_pools();
    pools.tick();
    let job = world
        .facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .eq("jobName", Value::string(&job_name))
        .one()
        .unwrap()
        .expect("kept to look at");
    assert_eq!(text(&job, "paused"), "Y");
    assert_eq!(pools.tick().jobs_run, 0, "not tried again");
    let never = world
        .facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("never"))
        .one()
        .unwrap();
    assert!(never.is_none(), "the call did not run");
}

/// An async call of a narrowed run (user/withhold.rs) on a pool worker thread runs narrowed: the permission the user
/// turned off is not held there either.
#[test]
fn an_async_call_on_a_worker_thread_keeps_the_narrowing() {
    let seen: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
    let heard = Arc::clone(&seen);
    let probe_service = r#"<services>
                <service verb="probe" noun="Permission" type="rust" location="test::probe_permission"/>
            </services>"#;
    let world = jobs_world_with(1, 8, Some(probe_service), move |factory| {
        factory
            .register_service("test::probe_permission", move |_ec, _info, _parameters| {
                *heard.lock().unwrap() = Some(crate::user::has_permission("WORKER_PERM").unwrap_or(true));
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    {
        let _authz = world.ctx.disable_authz();
        let stamp = moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value;
        let mut user = world.facade.make_value("moqui.security.UserAccount").unwrap();
        user.set("userId", Value::string("WORKER_USER"));
        user.set("username", Value::string("worker-user"));
        user.create(&world.facade).unwrap();
        let mut member = world.facade.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userId", Value::string("WORKER_USER"));
        member.set("userGroupId", Value::string("WORKERS"));
        member.set("fromDate", stamp.clone());
        member.create(&world.facade).unwrap();
        let mut grant = world.facade.make_value("moqui.security.UserGroupPermission").unwrap();
        grant.set("userGroupId", Value::string("WORKERS"));
        grant.set("userPermissionId", Value::string("WORKER_PERM"));
        grant.set("fromDate", stamp);
        grant.create(&world.facade).unwrap();
    }
    crate::user::internal_login_user("worker-user").unwrap();
    assert!(crate::user::has_permission("WORKER_PERM").unwrap());
    world.ctx.set_agent_origin(Some(crate::context::AgentOrigin {
        mesh_session: None,
        agent_id: "assist".to_string(),
        run_id: Some("WORKER_RUN".to_string()),
        floor_scope: None,
        withheld: Some(Arc::new(crate::user::withhold::Withheld {
            permissions: ["WORKER_PERM".to_string()].into(),
            ..Default::default()
        })),
    }));
    crate::service::call::async_call("probe#Permission", &BTreeMap::new()).unwrap();
    wait_for("the call to run on its worker", || seen.lock().unwrap().is_some());
    assert_eq!(*seen.lock().unwrap(), Some(false), "narrowed on the worker");
    world.ctx.set_agent_origin(None);
    crate::user::logout().unwrap();
}

#[test]
fn a_failed_async_call_is_not_silent() {
    // The worker logs the failure; the caller of a fire-and-forget call gets nothing back, so
    // the observable part is that the pool survives and runs the next call.
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let pools = world.ctx.factory().service_pools();
    // An unknown service is an error at once, as Java's `validateCall`; one that fails as it runs is logged.
    assert!(pools.submit("nothing#Registered", &BTreeMap::new()).is_err());
    pools.submit("fail#Always", &BTreeMap::new()).unwrap();
    let mut params = BTreeMap::new();
    params.insert("note".into(), Value::string("after-failure"));
    pools.submit("markOpen#Row", &params).unwrap();
    wait_for("the second call", || {
        world
            .facade
            .find("moqui.test.TestEntity")
            .unwrap()
            .eq("testId", Value::string("after-failure"))
            .one()
            .unwrap()
            .is_some()
    });
}

fn fill_queue(pools: &ServicePools, hold: &Hold) {
    let task_hold = hold.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    pools
        .submit_task(move || {
            started_tx.send(()).unwrap();
            task_hold.wait();
        })
        .unwrap();
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    pools.submit_task(|| {}).unwrap();
}

fn register_echo() {
    let path = std::env::temp_dir().join(format!("moqui-svc-echo-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<services>
                <service verb="echo" noun="Note" authenticate="false" transaction="ignore">
                    <in-parameters><parameter name="note"/></in-parameters>
                    <out-parameters><parameter name="note"/></out-parameters>
                </service>
            </services>"#,
    )
    .unwrap();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

#[derive(Clone)]
struct Hold {
    pair: Arc<(Mutex<bool>, Condvar)>,
}

impl Hold {
    fn new() -> Self {
        Self {
            pair: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    fn wait(&self) {
        let (lock, cv) = &*self.pair;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
    }

    fn open(&self) {
        let (lock, cv) = &*self.pair;
        let mut open = lock.lock().unwrap();
        *open = true;
        cv.notify_all();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.open();
    }
}

fn framework_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework")
}

// ---- queued tx rules and job locks (HL-025, HL-026) ---------------------------------------

const MAP_SERVICE: &str = r#"<services>
        <service verb="commit" noun="Map">
            <in-parameters>
                <parameter name="items" type="Map"/>
                <parameter name="tags" type="List"/>
            </in-parameters>
            <out-parameters><parameter name="note"/></out-parameters>
            <actions><set field="note" value="done"/></actions>
        </service>
    </services>"#;

/// The tx-commit rule of `commit#Map` writes a row from a map entry, a list item and a result.
const MAP_RULE: &str = r#"<secas>
        <seca service="commit#Map" when="tx-commit">
            <actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                <script>if (ec.entity.find("moqui.test.TestEntity").condition("testId", "BLOCK_RULE").one() != null) throw new Error("the rule is blocked"); made.set("testId", "MAP_RULE"); made.set("testMedium", parameters.items.color + "-" + parameters.tags[1] + "-" + results.note)</script>
                <entity-create value-field="made"/>
            </actions>
        </seca>
    </secas>"#;

fn map_rule_world(workers: usize, queue: usize) -> Jobs {
    jobs_world_with(workers, queue, Some(MAP_SERVICE), |factory| {
        crate::service::eca_rules::install(factory, crate::service::eca_rules::from_xml(MAP_RULE, ""));
    })
}

fn commit_map() {
    let mut items = indexmap::IndexMap::default();
    items.insert("color".to_string(), Value::string("blue"));
    let mut params = BTreeMap::new();
    params.insert("items".to_string(), Value::Map(items));
    params.insert(
        "tags".to_string(),
        Value::List(vec![Value::string("a"), Value::string("b")]),
    );
    crate::service::call::sync("commit#Map", &params).unwrap();
}

fn queued_jobs(facade: &EntityFacade) -> Vec<crate::entity::EntityValue> {
    facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .list()
        .unwrap()
        .values()
        .iter()
        .filter(|job| text(job, "jobName").starts_with(super::super::jobs::QUEUE_PREFIX))
        .cloned()
        .collect()
}

fn rule_row(facade: &EntityFacade) -> Option<String> {
    facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("MAP_RULE"))
        .one()
        .unwrap()
        .map(|row| text(&row, "testMedium"))
}

fn outbox_rows(facade: &EntityFacade) -> Vec<crate::entity::EntityValue> {
    super::super::outbox::rows(facade)
}

/// What a minute after the commit looks like to the scheduler: every outbox row is available.
fn make_outbox_available(facade: &EntityFacade) {
    facade
        .find(super::super::outbox::OUTBOX)
        .unwrap()
        .disable_authz()
        .update_all([("nextAttemptDate".to_string(), stamp_ago(1_000))])
        .unwrap();
}

/// The rules of a call that is not stored run where the queue has no room for them, and where the pool stops with them
/// in it.
#[test]
fn the_rules_of_a_call_with_a_secret_run_when_the_queue_is_full_or_stops() {
    for stops in [false, true] {
        let world = map_rule_world(1, 1);
        let _entered = world.ctx.enter();
        let _authz = world.ctx.disable_authz();
        let factory = world.ctx.factory();
        let pools = factory.service_pools();
        let hold = Hold::new();
        let task_hold = hold.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        pools
            .submit_task(move || {
                started_tx.send(()).unwrap();
                task_hold.wait();
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        if !stops {
            pools.submit_task(|| {}).unwrap();
        }
        let items = indexmap::IndexMap::from_iter([("color".to_string(), Value::string("blue"))]);
        let rules = super::super::pool::TxRules {
            caller: Default::default(),
            service: "commit#Map".to_string(),
            when: "tx-commit".to_string(),
            parameters: BTreeMap::from([
                ("items".to_string(), Value::Map(items)),
                (
                    "tags".to_string(),
                    Value::List(vec![Value::string("a"), Value::string("b")]),
                ),
            ]),
            results: Some(BTreeMap::from([
                ("note".to_string(), Value::string("done")),
                ("apiKey".to_string(), Value::string("a value")),
            ])),
            authz: world.ctx.registered_authz(),
            only: None,
        };
        pools.spawn_rules(factory, rules, None);
        if stops {
            assert!(rule_row(&world.facade).is_none(), "the queue had room");
            let stopping = {
                let factory = Arc::clone(factory);
                std::thread::spawn(move || factory.service_pools().shutdown_now())
            };
            wait_for("the rules to run", || rule_row(&world.facade).is_some());
            hold.open();
            stopping.join().unwrap();
        } else {
            hold.open();
        }
        assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
        assert!(queued_jobs(&world.facade).is_empty() && outbox_rows(&world.facade).is_empty());
    }
}

/// plans/archive/High-Level-Review.md HL-025: tx-commit rules that ran after their commit leave no outbox row: the row was
/// written in the committing transaction and the run deleted it in its own.
#[test]
fn tx_commit_rules_that_ran_leave_no_outbox_row() {
    let world = map_rule_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    commit_map();
    wait_for("the rules to run", || rule_row(&world.facade).is_some());
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    wait_for("the outbox row to be deleted", || outbox_rows(&world.facade).is_empty());
    assert!(queued_jobs(&world.facade).is_empty(), "nothing stored as a job");
}

/// HL-025: a call whose transaction rolls back leaves no outbox row, and its tx-commit rules do not run.
#[test]
fn a_rolled_back_call_leaves_no_outbox_row() {
    let world = map_rule_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let tx = world.facade.default_transactions().unwrap();
    let outcome: Result<(), _> = tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        commit_map();
        assert_eq!(outbox_rows(&world.facade).len(), 1, "written in the transaction");
        Err(moqui_lib::error::Error::new("stand-in failure after the call"))
    });
    assert!(outcome.is_err());
    assert!(outbox_rows(&world.facade).is_empty(), "rolled back with the call");
    world.ctx.factory().service_pools().tick();
    assert!(rule_row(&world.facade).is_none());
}

/// HL-025: the rules of a call that committed are run from the outbox row when their commit hook never ran (the process
/// stopped first), by the scheduler once the row is available, on a job worker, with the phase, the results and the
/// map and list parameters as they were.
#[test]
fn tx_commit_rules_whose_hook_never_ran_run_from_the_outbox_with_their_maps() {
    let world = map_rule_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    // What register_tx_rules writes, committed, with no hook to run it: as after a crash.
    let mut items = indexmap::IndexMap::default();
    items.insert("color".to_string(), Value::string("blue"));
    let mut results = BTreeMap::new();
    results.insert("note".to_string(), Value::string("done"));
    let rules = super::super::pool::TxRules {
        caller: Default::default(),
        service: "commit#Map".to_string(),
        when: "tx-commit".to_string(),
        parameters: BTreeMap::from([
            ("items".to_string(), Value::Map(items)),
            (
                "tags".to_string(),
                Value::List(vec![Value::string("a"), Value::string("b")]),
            ),
        ]),
        results: Some(results),
        authz: world.ctx.registered_authz(),
        only: None,
    };
    let tx = world.facade.default_transactions().unwrap();
    tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        super::super::outbox::write(&world.facade, &tx, &rules).map_err(Into::into)
    })
    .unwrap()
    .expect("the default group's transaction keeps an outbox row");
    let stored = outbox_rows(&world.facade);
    assert_eq!(stored.len(), 1);
    let envelope: serde_json::Value = serde_json::from_str(&text(&stored[0], "queuedCall")).unwrap();
    let call: serde_json::Value = serde_json::from_str(envelope["body"].as_str().unwrap()).unwrap();
    assert_eq!(call["when"], "tx-commit");
    assert_eq!(call["parameters"]["items"]["color"], "blue");
    assert_eq!(call["results"]["note"], "done");
    assert_eq!(call["system"], true);
    assert_eq!(text(&stored[0], "phase"), "tx-commit");
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().outbox_runs, 0, "not before its grace");
    make_outbox_available(&world.facade);
    assert_eq!(pools.tick().outbox_runs, 1);
    wait_for("the rules to run from the outbox", || rule_row(&world.facade).is_some());
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    wait_for("the outbox row to be deleted", || outbox_rows(&world.facade).is_empty());
}

/// Stop the workers and drive each delivery synchronously, including the gap between submission and execution.
fn replay_map(world: &Jobs, refused: bool) -> Option<Box<super::super::pool::RulesJob>> {
    let factory = world.ctx.factory();
    let shared = factory.service_pools().shared_handle();
    let mut state = moqui_lib::sync::lock(&shared.state);
    state.stop = refused;
    drop(state);
    let count = super::super::outbox::replay(&shared, factory, &world.facade, 1).unwrap();
    let mut state = moqui_lib::sync::lock(&shared.state);
    state.stop = true;
    assert_eq!(state.jobs.len(), count);
    match state.jobs.pop_front()? {
        super::super::pool::JobWork::Rules(job) => Some(job),
        _ => panic!("only the outbox has work"),
    }
}

#[test]
fn six_refused_submissions_leave_the_outbox_due_without_charging_attempts() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    world.ctx.factory().service_pools().shutdown();
    commit_map();
    make_outbox_available(&world.facade);
    for _ in 0..6 {
        assert!(replay_map(&world, true).is_none());
        let row = outbox_rows(&world.facade).remove(0);
        assert_eq!(text(&row, "attemptCount"), "0");
        assert!(text(&row, "lastAttemptDate").is_empty());
        assert!(rule_row(&world.facade).is_none());
    }
    let job = replay_map(&world, false).unwrap();
    super::super::pool::run_rules(*job, false);
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    assert!(outbox_rows(&world.facade).is_empty());
    assert!(replay_map(&world, false).is_none());
}

#[test]
fn abandoned_outbox_workers_cannot_write_after_takeover() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    world.ctx.factory().service_pools().shutdown();
    commit_map();
    make_outbox_available(&world.facade);
    let stale = replay_map(&world, false).unwrap();
    assert!(replay_map(&world, false).is_none());
    make_outbox_available(&world.facade);
    let current = replay_map(&world, false).unwrap();
    super::super::pool::run_rules(*stale, false);
    assert!(rule_row(&world.facade).is_none());
    assert_eq!(text(&outbox_rows(&world.facade)[0], "attemptCount"), "0");
    super::super::pool::run_rules(*current, false);
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    assert!(outbox_rows(&world.facade).is_empty());
}

#[test]
fn five_failed_executions_exhaust_the_outbox() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    world.ctx.factory().service_pools().shutdown();
    create(&world.facade, "moqui.test.TestEntity", &[("testId", "BLOCK_RULE")]);
    commit_map();
    for attempt in 1..=5 {
        make_outbox_available(&world.facade);
        super::super::pool::run_rules(*replay_map(&world, false).unwrap(), false);
        let row = outbox_rows(&world.facade).remove(0);
        assert_eq!(text(&row, "attemptCount"), attempt.to_string());
        assert!(!text(&row, "lastError").is_empty());
        assert!(rule_row(&world.facade).is_none());
    }
    make_outbox_available(&world.facade);
    assert!(replay_map(&world, false).is_none());
}

#[test]
fn one_slot_rotates_among_cron_recovery_and_queued_calls() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let pools = world.ctx.factory().service_pools();
    pools.shutdown();
    commit_map();
    make_outbox_available(&world.facade);
    for job in ["CRON_A", "CRON_B", "CRON_C"] {
        add_job(&world, job, "echo#Note", "* * * * * *", &[("priority", "1")]);
    }
    let proof = r#"{"userId":null,"service":"echo#Note","grants":[null,null],"parent":null,"scope":null}"#;
    let body = format!(r#"{{"userName":"a","authority":{proof},"parameters":{{}}}}"#);
    let call = super::super::queued_authz::sign("ASYNC_QUEUE_NEXT", "echo#Note", body).unwrap();
    add_job(
        &world,
        "ASYNC_QUEUE_NEXT",
        "echo#Note",
        "",
        &[("priority", "9"), ("queuedCall", &call)],
    );
    let shared = pools.shared_handle();
    {
        let mut state = moqui_lib::sync::lock(&shared.state);
        state.stop = false;
        state.jobs_active = shared.job_workers - 1;
    }
    let mut parked = Vec::new();
    for expected in [(1, 0), (0, 1), (1, 0)] {
        let report = pools.tick();
        assert_eq!((report.jobs_run, report.outbox_runs), expected, "{report:?}");
        let mut state = moqui_lib::sync::lock(&shared.state);
        assert_eq!(state.jobs.len(), 1);
        parked.push(state.jobs.pop_front().unwrap());
    }
    assert_eq!(runs(&world, "CRON_A").len(), 1);
    assert_eq!(runs(&world, "ASYNC_QUEUE_NEXT").len(), 1);
    assert!(runs(&world, "CRON_B").is_empty());
    let mut state = moqui_lib::sync::lock(&shared.state);
    state.stop = true;
    state.jobs_active = 0;
}

#[test]
fn a_busy_callers_backlog_keeps_its_order_and_yields_to_other_callers() {
    let world = jobs_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    for (id, owner) in [
        ("01", "a"),
        ("02", "a"),
        ("03", "a"),
        ("04", "b"),
        ("05", "b"),
        ("06", "c"),
    ] {
        let name = format!("ASYNC_QUEUE_{id}");
        let proof = r#"{"userId":null,"service":"echo#Note","grants":[null,null],"parent":null,"scope":null}"#;
        let body = format!(r#"{{"userName":"{owner}","authority":{proof},"parameters":{{}}}}"#);
        let call = super::super::queued_authz::sign(&name, "echo#Note", body).unwrap();
        add_job(&world, &name, "echo#Note", "", &[("queuedCall", &call)]);
    }
    let order = |round| {
        let rows = super::super::jobs::discover(&world.facade, 9).unwrap();
        super::super::jobs::by_caller(rows, round)
            .iter()
            .map(|row| text(row, "jobName").trim_start_matches("ASYNC_QUEUE_").to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(0), ["01", "04", "06", "02", "05", "03"]);
    assert_eq!(order(1), ["04", "06", "01", "05", "02", "03"]);
    assert_eq!(order(2)[0], "06");
}

#[test]
fn immediate_workflow_delivery_respects_a_reserved_job_slot_and_a_deferred_entry_stays_ineligible() {
    let world = jobs_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let factory = world.ctx.factory();
    let pools = factory.service_pools();
    pools.shutdown();
    let shared = pools.shared_handle();
    moqui_lib::sync::lock(&shared.state).stop = false;
    let tx = world.facade.default_transactions().unwrap();
    let mut rules = super::super::pool::TxRules {
        caller: Default::default(),
        service: super::super::outbox::START_WORKFLOW.to_string(),
        when: "tx-commit".to_string(),
        parameters: BTreeMap::new(),
        results: None,
        authz: world.ctx.registered_authz(),
        only: None,
    };
    let write = |rules: &super::super::pool::TxRules| {
        tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
            super::super::outbox::write(&world.facade, &tx, rules).map_err(Into::into)
        })
        .unwrap()
        .unwrap()
    };
    let reserved: Vec<_> = (0..shared.job_workers)
        .map(|_| shared.reserve_job_slot().unwrap())
        .collect();
    let entry = write(&rules);
    assert_eq!(entry.generation, 0);
    pools.spawn_rules(factory, rules.clone(), Some(entry));
    {
        let state = moqui_lib::sync::lock(&shared.state);
        assert!(state.queue.is_empty() && state.jobs.is_empty());
    }
    drop(reserved);
    rules.parameters.insert("notBefore".to_string(), stamp_ago(-3_600_000));
    let deferred = write(&rules);
    assert_ne!(deferred.generation, 0);
    assert!(replay_map(&world, false).is_none());
    let rows = outbox_rows(&world.facade);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| text(row, "attemptCount") == "0"));
}

#[test]
fn exhausted_workflows_report_a_redacted_failure_and_preserve_cancellation() {
    let world = jobs_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let facade = &world.facade;
    let factory = world.ctx.factory();
    let service = "org.moqui.workflow.WorkflowServices.start#Workflow";
    let run = "moqui.service.job.ServiceJobRun";
    add_job(&world, "WF_Test", "echo#Note", "", &[]);
    for (id, initial, expected) in [
        ("W1", "SjdrQueued", "SjdrFailed"),
        ("W2", "SjdrCanceled", "SjdrCanceled"),
    ] {
        create(
            facade,
            run,
            &[("jobRunId", id), ("jobName", "WF_Test"), ("durableStatusId", initial)],
        );
        let rules = super::super::pool::TxRules {
            caller: Default::default(),
            service: service.to_string(),
            when: "tx-commit".to_string(),
            parameters: BTreeMap::new(),
            results: Some(BTreeMap::from([
                ("jobRunId".to_string(), Value::string(id)),
                ("repeated".to_string(), Value::Bool(false)),
            ])),
            authz: world.ctx.registered_authz(),
            only: None,
        };
        let tx = facade.default_transactions().unwrap();
        let key = tx
            .run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
                super::super::outbox::write(facade, &tx, &rules).map_err(Into::into)
            })
            .unwrap()
            .unwrap();
        for generation in 0..5 {
            let entry = super::super::outbox::OutboxEntry {
                id: key.id.clone(),
                generation,
            };
            super::super::outbox::record_failure(factory, &entry, service, "internal diagnostic");
            let row = facade
                .find(run)
                .unwrap()
                .eq("jobRunId", Value::string(id))
                .one()
                .unwrap()
                .unwrap();
            if initial == "SjdrQueued" && generation < 4 {
                assert_eq!(text(&row, "durableStatusId"), initial);
                assert!(!text(&row, "nextDueMs").is_empty());
                assert_eq!(text(&row, "attemptCount"), (generation + 1).to_string());
            } else {
                assert_eq!(text(&row, "durableStatusId"), expected);
                if expected == "SjdrFailed" {
                    assert_eq!(text(&row, "results"), r#"{"reasonCode":"RETRY_EXHAUSTED"}"#);
                }
            }
        }
    }
}

/// The rules of a call with a value under a secret's name are not kept in the outbox, and the call goes on; an empty one
/// is no secret.
#[test]
fn a_call_with_a_secret_keeps_no_outbox_row() {
    let world = map_rule_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let tx = world.facade.default_transactions().unwrap();
    let written = |parameters: &[(&str, &str)], results: &[(&str, &str)]| {
        let map = |entries: &[(&str, &str)]| {
            entries
                .iter()
                .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
                .collect::<BTreeMap<_, _>>()
        };
        let rules = super::super::pool::TxRules {
            caller: Default::default(),
            service: "commit#Map".to_string(),
            when: "tx-commit".to_string(),
            parameters: map(parameters),
            results: Some(map(results)),
            authz: world.ctx.registered_authz(),
            only: None,
        };
        tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
            super::super::outbox::write(&world.facade, &tx, &rules).map_err(Into::into)
        })
        .unwrap()
        .is_some()
    };
    assert!(!written(&[("newPassword", "a value")], &[]));
    assert!(!written(&[], &[("apiKey", "a value")]));
    assert!(outbox_rows(&world.facade).is_empty());
    assert!(written(&[("newPassword", ""), ("note", "x")], &[]));
}

/// HL-025: tx-commit rules that find the service queue full stay in their outbox row (no job is stored), and the
/// scheduler runs them on a job worker while the service queue is still full.
#[test]
fn tx_commit_rules_that_find_the_queue_full_stay_in_the_outbox_and_run_later() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let pools = world.ctx.factory().service_pools();
    let hold = Hold::new();
    fill_queue(pools, &hold);
    commit_map();
    assert!(queued_jobs(&world.facade).is_empty(), "no job is stored");
    let stored = outbox_rows(&world.facade);
    assert_eq!(stored.len(), 1);
    assert_eq!(text(&stored[0], "serviceName"), "commit#Map");
    let envelope: serde_json::Value = serde_json::from_str(&text(&stored[0], "queuedCall")).unwrap();
    let call: serde_json::Value = serde_json::from_str(envelope["body"].as_str().unwrap()).unwrap();
    assert_eq!(call["parameters"]["tags"][1], "b");
    // Registered with authorization disabled, the rules run so.
    assert_eq!(call["authz"]["disabled"], true);
    assert!(rule_row(&world.facade).is_none());
    make_outbox_available(&world.facade);
    wait_for("the rules to run from the outbox", || {
        pools.tick();
        rule_row(&world.facade).is_some()
    });
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    wait_for("the outbox row to be deleted", || outbox_rows(&world.facade).is_empty());
    hold.open();
}

/// With the schedules held, as a spec run boots ([`crate::context::BootOptions::hold_schedules`]), a pass starts no job
/// that is due, and still runs a stored call and the rules in the outbox; the job runs when it is asked for.
#[test]
fn held_schedules_start_no_due_job_and_keep_the_queued_calls_and_the_outbox() {
    let world = map_rule_world(1, 1);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "J1", "echo#Note", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    pools.hold_schedules();
    let hold = Hold::new();
    fill_queue(pools, &hold);
    let params = BTreeMap::from([("note".to_string(), Value::string("held"))]);
    pools.submit("mark#Row", &params).expect("stored, not lost");
    commit_map();
    assert_eq!(queued_jobs(&world.facade).len(), 1);
    make_outbox_available(&world.facade);
    wait_for("the stored call and the outbox's rules to run", || {
        pools.tick();
        queued_jobs(&world.facade).is_empty() && outbox_rows(&world.facade).is_empty()
    });
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
    assert_eq!(pools.tick(), super::super::jobs::PassReport::default());
    assert!(runs(&world, "J1").is_empty(), "due every second, never started");
    super::super::jobs::run_job_now("J1", &BTreeMap::new()).expect("asked for by name");
    wait_for("the job asked for to run", || {
        runs(&world, "J1").iter().any(|run| text(run, "hasError") == "N")
    });
    hold.open();
}

/// HL-025: rules still in the service queue when the pool stops with no wait stay in the outbox, which a later pool's
/// scheduler runs.
#[test]
fn tx_commit_rules_queued_at_a_zero_wait_stop_stay_in_the_outbox() {
    let world = map_rule_world(1, 4);
    {
        let _entered = world.ctx.enter();
        let _authz = world.ctx.disable_authz();
        let pools = world.ctx.factory().service_pools();
        let shared = pools.shared_handle();
        let hold = Hold::new();
        let task_hold = hold.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        pools
            .submit_task(move || {
                started_tx.send(()).unwrap();
                task_hold.wait();
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        commit_map();
        assert_eq!(
            moqui_lib::sync::lock(&shared.state).queue.len(),
            1,
            "the queue had room"
        );
        let stopping = {
            let factory = Arc::clone(world.ctx.factory());
            std::thread::spawn(move || factory.service_pools().shutdown_now())
        };
        wait_for("the stop to take the queue", || {
            moqui_lib::sync::lock(&shared.state).queue.is_empty()
        });
        hold.open();
        stopping.join().unwrap();
    }
    assert!(rule_row(&world.facade).is_none());
    assert_eq!(outbox_rows(&world.facade).len(), 1, "kept in the outbox");
    assert!(queued_jobs(&world.facade).is_empty(), "no job is stored");
    let later = map_rule_world(1, 4);
    later.ctx.factory().set_entity(world.facade.clone());
    let _entered = later.ctx.enter();
    make_outbox_available(&world.facade);
    let pools = later.ctx.factory().service_pools();
    wait_for("the kept rules to run", || {
        pools.tick();
        rule_row(&world.facade).is_some()
    });
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
}

/// HL-025: a run of the rules that fails rolls back with its outbox row's delete; the row counts the attempt, keeps the
/// error and waits, and a later run from the outbox that succeeds removes it.
#[test]
fn a_failed_tx_rules_run_is_counted_in_the_outbox_and_tried_again() {
    let world = map_rule_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    // A BLOCK_RULE row makes the rule fail.
    create(&world.facade, "moqui.test.TestEntity", &[("testId", "BLOCK_RULE")]);
    commit_map();
    wait_for("the failure to be recorded", || {
        outbox_rows(&world.facade)
            .first()
            .is_some_and(|row| text(row, "attemptCount") == "1")
    });
    let row = outbox_rows(&world.facade).remove(0);
    assert!(!text(&row, "lastError").is_empty());
    assert!(!text(&row, "lastAttemptDate").is_empty());
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().outbox_runs, 0, "it waits after the failure");
    let mut blocking = world.facade.make_value("moqui.test.TestEntity").unwrap();
    blocking.set("testId", Value::string("BLOCK_RULE"));
    blocking.delete(&world.facade).unwrap();
    make_outbox_available(&world.facade);
    assert_eq!(pools.tick().outbox_runs, 1);
    wait_for("the second run to commit", || outbox_rows(&world.facade).is_empty());
    assert_eq!(rule_row(&world.facade).as_deref(), Some("blue-b-done"));
}

/// Two tx-commit rules of `commit#Map`: FIRST fails while a BLOCK_RULE row is there, SECOND makes its row (a second run of
/// it would fail on the row's key).
const TWO_RULES: &str = r#"<secas>
        <seca id="FIRST" service="commit#Map" when="tx-commit">
            <actions>
                <script>if (ec.entity.find("moqui.test.TestEntity").condition("testId", "BLOCK_RULE").one() != null) throw new Error("the rule is blocked")</script>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                <script>made.set("testId", "FIRST_RULE")</script>
                <entity-create value-field="made"/>
            </actions>
        </seca>
        <seca id="SECOND" service="commit#Map" when="tx-commit">
            <actions>
                <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                <script>made.set("testId", "SECOND_RULE")</script>
                <entity-create value-field="made"/>
            </actions>
        </seca>
    </secas>"#;

fn has_row(facade: &EntityFacade, id: &str) -> bool {
    facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string(id))
        .one()
        .unwrap()
        .is_some()
}

/// A tx-commit rule that fails is logged and the rules after it run: their writes commit, and the outbox keeps a row
/// naming only the failed rule, which a later run tries alone, so the rule that ran is not run again.
#[test]
fn a_failed_tx_rule_is_kept_alone_and_the_others_run() {
    let world = jobs_world_with(2, 8, Some(MAP_SERVICE), |factory| {
        crate::service::eca_rules::install(factory, crate::service::eca_rules::from_xml(TWO_RULES, ""));
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    create(&world.facade, "moqui.test.TestEntity", &[("testId", "BLOCK_RULE")]);
    commit_map();
    wait_for("the failure to be kept", || {
        outbox_rows(&world.facade)
            .first()
            .is_some_and(|row| text(row, "pendingRules") == "FIRST")
    });
    assert!(
        has_row(&world.facade, "SECOND_RULE"),
        "the rule after the failed one ran"
    );
    assert!(!has_row(&world.facade, "FIRST_RULE"));
    let row = outbox_rows(&world.facade).remove(0);
    assert_eq!(text(&row, "attemptCount"), "1");
    assert!(text(&row, "lastError").contains("FIRST"), "{}", text(&row, "lastError"));
    let mut blocking = world.facade.make_value("moqui.test.TestEntity").unwrap();
    blocking.set("testId", Value::string("BLOCK_RULE"));
    blocking.delete(&world.facade).unwrap();
    make_outbox_available(&world.facade);
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().outbox_runs, 1);
    wait_for("the kept rule to run", || outbox_rows(&world.facade).is_empty());
    assert!(has_row(&world.facade, "FIRST_RULE"));
}

fn lock_row_of(facade: &EntityFacade, name: &str) -> Option<crate::entity::EntityValue> {
    facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string(name))
        .one()
        .unwrap()
}

/// A pass claims a lock only for a job worker that is idle: with both busy, the third due job's lock is left for
/// another member.
#[test]
fn with_both_job_workers_busy_a_third_due_job_is_not_claimed() {
    let hold = Hold::new();
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let blocking = r#"<services>
            <service verb="block" noun="Job" type="rust" location="test::blocking_job"/>
        </services>"#;
    let (job_hold, job_started) = (hold.clone(), Arc::clone(&started));
    let world = jobs_world_with(1, 8, Some(blocking), move |factory| {
        factory
            .register_service("test::blocking_job", move |_ec, _info, _parameters| {
                job_started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                job_hold.wait();
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "B1", "block#Job", "* * * * * *", &[]);
    add_job(&world, "B2", "block#Job", "* * * * * *", &[]);
    add_job(&world, "C3", "echo#Note", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().jobs_run, 2);
    wait_for("both job workers to be busy", || {
        started.load(std::sync::atomic::Ordering::SeqCst) == 2
    });
    let report = pools.tick();
    assert_eq!((report.jobs_run, report.jobs_not_checked), (0, 3), "{report:?}");
    assert!(
        lock_row_of(&world.facade, "C3").is_none(),
        "the third job's lock is not claimed"
    );
    hold.open();
    wait_for("a worker to be free and the third job to run", || {
        pools.tick();
        runs(&world, "C3").iter().any(|run| text(run, "hasError") == "N")
    });
}

/// A job several people start leaves a job worker for the others: its second run waits while another job's runs, and
/// goes when the first ends. As many wait as the queue has places, and they take none of another job's: a due job runs
/// beside them.
#[test]
fn the_runs_of_one_job_leave_a_worker_for_the_others() {
    let hold = Hold::new();
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let blocking = r#"<services>
            <service verb="block" noun="Job" type="rust" location="test::blocking_job"/>
        </services>"#;
    let (job_hold, job_started) = (hold.clone(), Arc::clone(&started));
    let world = jobs_world_with(1, 8, Some(blocking), move |factory| {
        factory
            .register_service("test::blocking_job", move |_ec, _info, _parameters| {
                job_started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                job_hold.wait();
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "ASKED", "block#Job", "", &[("errorHistoryOnly", "Y")]);
    add_job(&world, "DUE", "echo#Note", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    let shared = pools.shared_handle();
    let asked = 1 + shared.job_queue_max.max(shared.job_pool_max);
    let ask = || super::super::jobs::run_job_now("ASKED", &BTreeMap::new());
    ask().expect("asked for by name");
    wait_for("the first run to start", || {
        started.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
    for _ in 1..asked {
        ask().expect("asked for by name");
    }
    let counted = || lock_row(&world, "ASKED").map(|lock| text(&lock, "runCount"));
    assert_eq!(counted(), Some(asked.to_string()));
    assert!(ask().is_err(), "every place of the runs held back is taken");
    assert_eq!(
        counted(),
        Some(asked.to_string()),
        "a run that does not start does not count"
    );
    assert_eq!(runs(&world, "ASKED").len(), asked);
    let count = |job: &str| {
        let found = runs(&world, job);
        found.iter().filter(|run| text(run, "hasError") == "N").count()
    };
    wait_for("the due job to run beside the one asked for", || {
        pools.tick();
        count("DUE") > 0
    });
    assert_eq!(
        started.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the second run waits"
    );
    hold.open();
    wait_for("the runs asked for to end", || {
        started.load(std::sync::atomic::Ordering::SeqCst) == asked && runs(&world, "ASKED").is_empty()
    });
}

/// A due job whose own runs, started by hand, are all the workers take of one job stays due: a pass does not claim its
/// lock, and a later one runs it.
#[test]
fn a_due_job_waits_unclaimed_for_its_own_runs() {
    let hold = Hold::new();
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let blocking = r#"<services>
            <service verb="block" noun="Job" type="rust" location="test::blocking_job"/>
        </services>"#;
    let (job_hold, job_started) = (hold.clone(), Arc::clone(&started));
    let world = jobs_world_with(1, 8, Some(blocking), move |factory| {
        factory
            .register_service("test::blocking_job", move |_ec, _info, _parameters| {
                job_started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                job_hold.wait();
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "BOTH", "block#Job", "* * * * * *", &[]);
    super::super::jobs::run_job_now("BOTH", &BTreeMap::new()).expect("asked for by name");
    wait_for("the run asked for to start", || {
        started.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().jobs_run, 0);
    assert!(lock_row_of(&world.facade, "BOTH").is_none(), "its lock is not claimed");
    assert_eq!(runs(&world, "BOTH").len(), 1);
    hold.open();
    wait_for("a later pass to run it", || {
        pools.tick();
        let found = runs(&world, "BOTH");
        found.iter().filter(|run| text(run, "hasError") == "N").count() > 1
    });
}

/// A lock held by a member that is not live is taken over before `expireLockTime`, and the run it named is ended as
/// failed; a lock held by a live member is not.
#[test]
fn a_lock_held_by_a_gone_member_is_taken_over_before_it_expires() {
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let stamp = |ago: i64| {
        moqui_lib::object::basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond() - ago), "Timestamp").value
    };
    let now = stamp(0);
    // Ten seconds ago: far from expiring, and the every-second schedule is due again.
    let started = stamp(10_000);
    for (job, run, instance) in [("GONE", "GONE-RUN", "gone-member"), ("LIVE", "LIVE-RUN", "live-member")] {
        add_job(&world, job, "echo#Note", "* * * * * *", &[]);
        create(
            &world.facade,
            "moqui.service.job.ServiceJobRun",
            &[("jobRunId", run), ("jobName", job)],
        );
        let mut lock = world.facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
        lock.set("jobName", Value::string(job));
        lock.set("jobRunId", Value::string(run));
        lock.set("leaseOwner", Value::string(instance));
        lock.set("lastRunTime", started.clone());
        lock.create(&world.facade).unwrap();
    }
    let mut member = world.facade.make_value("moqui.server.ClusterMember").unwrap();
    member.set("instanceId", Value::string("live-member"));
    member.set("heartbeat", now.clone());
    member.create(&world.facade).unwrap();
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 1, "{report:?}");
    let gone = lock_row_of(&world.facade, "GONE").unwrap();
    assert_ne!(text(&gone, "jobRunId"), "GONE-RUN", "taken over");
    let old = runs(&world, "GONE")
        .into_iter()
        .find(|run| text(run, "jobRunId") == "GONE-RUN")
        .unwrap();
    assert_eq!(text(&old, "hasError"), "Y");
    let live = lock_row_of(&world.facade, "LIVE").unwrap();
    assert_eq!(text(&live, "jobRunId"), "LIVE-RUN", "a live member keeps its lock");
    wait_for("the taken-over job to run", || {
        runs(&world, "GONE").iter().any(|run| text(run, "hasError") == "N")
    });
}

/// plans/archive/High-Level-Review.md HL-035: a job's `transactionTimeout` bounds its scripts though the service begins no
/// transaction: a looping script ends interrupted, and the job's lock is released, within seconds.
#[test]
fn a_looping_job_script_ends_at_the_jobs_timeout_and_releases_its_lock() {
    let world = jobs_world_with(
        2,
        8,
        Some(
            r#"<services>
            <service verb="loop" noun="Forever" authenticate="false" transaction="ignore">
                <actions><script>while (true) {}</script></actions>
            </service>
            <service verb="loop" noun="Declared" authenticate="false" transaction="ignore" transaction-timeout="1">
                <actions><script>while (true) {}</script></actions>
            </service>
        </services>"#,
        ),
        |_| {},
    );
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(
        &world,
        "LOOPS",
        "loop#Forever",
        "* * * * * *",
        &[("transactionTimeout", "1")],
    );
    let started = Instant::now();
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 1, "{report:?}");
    wait_for("the run to end", || {
        runs(&world, "LOOPS").iter().any(|run| !text(run, "endTime").is_empty())
    });
    let run = &runs(&world, "LOOPS")[0];
    assert_eq!(text(run, "hasError"), "Y");
    assert!(text(run, "errors").contains("interrupted"), "{}", text(run, "errors"));
    let lock = world
        .facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string("LOOPS"))
        .one()
        .unwrap()
        .expect("the lock row");
    assert_eq!(text(&lock, "jobRunId"), "", "the lock is released");
    assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
    // Called directly, as an async call's worker calls it, a service that begins no transaction is bounded by the
    // transaction-timeout it declares.
    let started = Instant::now();
    // The script's error is the call's message, as a service's error is.
    let _ = super::super::call::sync("loop#Declared", &BTreeMap::new());
    let errors = world.ctx.message().errors().join("\n");
    assert!(errors.contains("interrupted"), "{errors}");
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}

/// A long batch job opts out of the job's time limit with `noTimeLimit`; otherwise the limit is `transactionTimeout`,
/// 1800 seconds when it is empty.
#[test]
fn a_job_says_no_time_limit_to_run_its_scripts_without_one() {
    let facade = crate::testing::open();
    let job = |fields: &[(&str, &str)]| {
        let mut row = facade.make_value("moqui.service.job.ServiceJob").unwrap();
        for (name, text) in fields {
            row.set(*name, Value::string(*text));
        }
        row
    };
    let limit = super::super::jobs::script_limit;
    assert_eq!(limit(&job(&[])), Some(Duration::from_secs(1800)));
    assert_eq!(
        limit(&job(&[("transactionTimeout", "5")])),
        Some(Duration::from_secs(5))
    );
    assert_eq!(limit(&job(&[("transactionTimeout", "5"), ("noTimeLimit", "Y")])), None);
}

/// plans/archive/High-Level-Review.md HL-026: a pass reads every scheduled job but only as many queued calls as it has free
/// slots, in priority order; a job with no priority comes after every job with one, on every database.
#[test]
fn a_pass_reads_only_the_queued_calls_its_free_slots_can_take() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    let job = |name: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value("moqui.service.job.ServiceJob").unwrap();
        row.set("jobName", Value::string(name));
        row.set("serviceName", Value::string("echo#Note"));
        for (field, text) in fields {
            row.set(*field, Value::string(*text));
        }
        row.create(&facade).unwrap();
    };
    job("S_NONE", &[("cronExpression", "* * * * * *")]);
    job("S_FIRST", &[("cronExpression", "* * * * * *"), ("priority", "1")]);
    job("ADHOC", &[]);
    for index in 0..40 {
        job(&format!("ASYNC_QUEUE_{index:03}"), &[("priority", "9")]);
    }
    job("ASYNC_QUEUE_NULL", &[]);
    // a paused queued call (priority 1, first if it counted) takes no slot
    job("ASYNC_QUEUE_PAUSED", &[("priority", "1"), ("paused", "Y")]);
    let names = |slots: i64| -> Vec<String> {
        super::super::jobs::discover(&facade, slots)
            .unwrap()
            .iter()
            .map(|job| text(job, "jobName"))
            .collect()
    };
    let before = tape.lock().unwrap().len();
    assert_eq!(
        names(3),
        [
            "S_FIRST",
            "ASYNC_QUEUE_000",
            "ASYNC_QUEUE_001",
            "ASYNC_QUEUE_002",
            "S_NONE"
        ]
    );
    let reads: Vec<String> = tape.lock().unwrap()[before..]
        .iter()
        .filter(|sql| sql.starts_with("SELECT") && sql.contains("\"service_job\""))
        .cloned()
        .collect();
    assert_eq!(reads.len(), 2, "the scheduled jobs, then three queued calls: {reads:?}");
    assert!(reads[1].contains("LIMIT"), "{reads:?}");
    assert_eq!(names(0), ["S_FIRST", "S_NONE"], "no free slot reads no queued call");
    let all = names(100);
    assert_eq!(all.len(), 43);
    assert_eq!(all[..2], ["S_FIRST".to_string(), "ASYNC_QUEUE_000".to_string()]);
    assert_eq!(all[41..], ["ASYNC_QUEUE_NULL".to_string(), "S_NONE".to_string()]);
}

#[test]
fn a_queued_call_with_a_kept_run_row_is_removed_with_its_runs() {
    let facade = crate::testing::open();
    let mut row = facade.make_value("moqui.service.job.ServiceJob").unwrap();
    row.set("jobName", Value::string("ASYNC_QUEUE_KEPT"));
    row.set("serviceName", Value::string("echo#Note"));
    row.create(&facade).unwrap();
    let mut run = facade.make_value("moqui.service.job.ServiceJobRun").unwrap();
    run.set("jobRunId", Value::string("KEPT_RUN_1"));
    run.set("jobName", Value::string("ASYNC_QUEUE_KEPT"));
    run.set("hasError", Value::string("Y"));
    run.create(&facade).unwrap();
    // the lock row of the run that ran it: it refers to the run and the job, so it must go first
    let mut lock = facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
    lock.set("jobName", Value::string("ASYNC_QUEUE_KEPT"));
    lock.set("jobRunId", Value::string("KEPT_RUN_1"));
    lock.create(&facade).unwrap();
    super::super::jobs::delete_queued(&facade, "ASYNC_QUEUE_KEPT").unwrap();
    let job = facade
        .find("moqui.service.job.ServiceJob")
        .unwrap()
        .eq("jobName", Value::string("ASYNC_QUEUE_KEPT"))
        .one()
        .unwrap();
    assert!(
        job.is_none(),
        "the queued call is gone, so it does not run again on every pass"
    );
    let runs = facade
        .find("moqui.service.job.ServiceJobRun")
        .unwrap()
        .eq("jobName", Value::string("ASYNC_QUEUE_KEPT"))
        .count()
        .unwrap();
    assert_eq!(runs, 0);
    let locks = facade
        .find("moqui.service.job.ServiceJobRunLock")
        .unwrap()
        .eq("jobName", Value::string("ASYNC_QUEUE_KEPT"))
        .count()
        .unwrap();
    assert_eq!(locks, 0, "the lock row goes with the queued call");
}

/// A successful one-shot is removed. A failed one keeps its error and cannot run again automatically.
#[test]
fn a_failed_queued_call_retains_terminal_history_without_running_again() {
    let world = jobs_world(2, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    for service in ["echo#Note", "fail#Always"] {
        let call = super::super::jobs::QueuedCall {
            service: service.to_string(),
            parameters: BTreeMap::new(),
            caller: Default::default(),
            rules: None,
        };
        super::super::jobs::persist_queued(world.ctx.factory(), &call).unwrap();
    }
    assert_eq!(queued_jobs(&world.facade).len(), 2);
    let pools = world.ctx.factory().service_pools();
    pools.shutdown();
    let shared = pools.shared_handle();
    moqui_lib::sync::lock(&shared.state).stop = false;
    assert_eq!(pools.tick().jobs_run, 2);
    let jobs = std::mem::take(&mut moqui_lib::sync::lock(&shared.state).jobs);
    for work in jobs {
        let super::super::pool::JobWork::Run(job) = work else {
            panic!("expected a job");
        };
        super::super::jobs::run_job(*job);
    }
    let remaining = queued_jobs(&world.facade);
    assert_eq!(remaining.len(), 1);
    assert_eq!(text(&remaining[0], "paused"), "Y");
    let history = runs(&world, &text(&remaining[0], "jobName"));
    assert_eq!(history.len(), 1);
    assert_eq!(text(&history[0], "hasError"), "Y");
    assert!(!text(&history[0], "errors").is_empty());
    assert_eq!(pools.tick().jobs_run, 0);
    moqui_lib::sync::lock(&shared.state).stop = true;
}

/// The statements on `tape` from `from` on that read `table` (its quoted name).
fn reads_of(tape: &Mutex<Vec<String>>, from: usize, table: &str) -> Vec<String> {
    let quoted = format!("\"{table}\"");
    tape.lock().unwrap()[from..]
        .iter()
        .filter(|sql| sql.starts_with("SELECT") && sql.contains(&quoted))
        .cloned()
        .collect()
}

/// plans/archive/High-Level-Review.md HL-020: a pass reads the lock rows of the jobs it may start in one query. A job that is
/// not due (it ran after its schedule's last occurrence), one whose lock a live run holds, and one whose schedule names
/// nothing before now cost no query of their own: no run history, no repeat count, no member liveness.
#[test]
fn a_pass_reads_locks_in_one_query_and_a_job_not_due_costs_none_of_its_own() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    let world = jobs_world_on(2, 8, None, |_| {}, facade);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    let now = moqui_lib::object::basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond()), "Timestamp").value;
    // Every first of January: each ran just now, after that occurrence.
    let yearly = "0 0 0 1 1 ?";
    add_job(&world, "RAN", "echo#Note", yearly, &[]);
    add_job(&world, "RAN_COUNTED", "echo#Note", yearly, &[("repeatCount", "5")]);
    add_job(&world, "RUNNING", "echo#Note", yearly, &[]);
    add_job(&world, "LATER", "echo#Note", "0 0 0 1 1 ? 2099", &[]);
    for job in ["RAN", "RAN_COUNTED", "RUNNING"] {
        let mut lock = world.facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
        lock.set("jobName", Value::string(job));
        lock.set("lastRunTime", now.clone());
        if job == "RUNNING" {
            lock.set("jobRunId", Value::string("RUNNING_RUN"));
            lock.set("leaseOwner", Value::string("another-member"));
        }
        lock.create(&world.facade).unwrap();
    }
    let before = tape.lock().unwrap().len();
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(
        (report.jobs_run, report.jobs_active, report.jobs_failed),
        (0, 4, 0),
        "{report:?}"
    );
    let locks = reads_of(&tape, before, "service_job_run_lock");
    assert_eq!(locks.len(), 1, "one read of the lock rows: {locks:?}");
    assert!(locks[0].contains(" IN "), "{locks:?}");
    assert_eq!(
        reads_of(&tape, before, "service_job_run"),
        Vec::<String>::new(),
        "no run history or count"
    );
    assert_eq!(
        reads_of(&tape, before, "cluster_member"),
        Vec::<String>::new(),
        "no liveness read"
    );
}

// ---- the job lease (HL-026) ---------------------------------------------------------------

/// A timestamp `ago` milliseconds before now (after it, for a negative `ago`).
fn stamp_ago(ago: i64) -> Value {
    moqui_lib::object::basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond() - ago), "Timestamp").value
}

fn lease_millis_of(facade: &EntityFacade, job: &str) -> Option<i64> {
    match lock_row_of(facade, job)?.get("leaseExpireDate") {
        Some(Value::Timestamp(at)) => Some(at.as_millisecond()),
        _ => None,
    }
}

/// plans/archive/High-Level-Review.md HL-026: a lock whose lease lapsed is taken over though its holder is a live member, and
/// the run it named is ended as failed; a live member's lock whose lease has not lapsed is kept. The new run's claim
/// gives it a lease, and its end clears it.
#[test]
fn a_lock_whose_lease_lapsed_on_a_live_member_is_taken_over() {
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    // Ten seconds ago: far from expiring, and the every-second schedule is due again.
    let started = stamp_ago(10_000);
    for (job, run, lease) in [
        ("LAPSED", "LAPSED-RUN", stamp_ago(60_000)),
        ("LEASED", "LEASED-RUN", stamp_ago(-60_000)),
    ] {
        add_job(&world, job, "echo#Note", "* * * * * *", &[]);
        create(
            &world.facade,
            "moqui.service.job.ServiceJobRun",
            &[("jobRunId", run), ("jobName", job)],
        );
        let mut lock = world.facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
        lock.set("jobName", Value::string(job));
        lock.set("jobRunId", Value::string(run));
        lock.set("leaseOwner", Value::string("live-member"));
        lock.set("lastRunTime", started.clone());
        lock.set("leaseExpireDate", lease);
        lock.create(&world.facade).unwrap();
    }
    let mut member = world.facade.make_value("moqui.server.ClusterMember").unwrap();
    member.set("instanceId", Value::string("live-member"));
    member.set("heartbeat", stamp_ago(0));
    member.create(&world.facade).unwrap();
    let report = world.ctx.factory().service_pools().tick();
    assert_eq!(report.jobs_run, 1, "{report:?}");
    let lapsed = lock_row_of(&world.facade, "LAPSED").unwrap();
    assert_ne!(text(&lapsed, "jobRunId"), "LAPSED-RUN", "taken over");
    let old = runs(&world, "LAPSED")
        .into_iter()
        .find(|run| text(run, "jobRunId") == "LAPSED-RUN")
        .unwrap();
    assert_eq!(text(&old, "hasError"), "Y");
    assert_eq!(
        text(&lock_row_of(&world.facade, "LEASED").unwrap(), "jobRunId"),
        "LEASED-RUN",
        "a lease that has not lapsed keeps its lock"
    );
    wait_for("the taken-over job to run and release its lock", || {
        runs(&world, "LAPSED").iter().any(|run| text(run, "hasError") == "N")
            && lock_row_of(&world.facade, "LAPSED").is_some_and(|lock| text(&lock, "jobRunId").is_empty())
    });
    assert_eq!(
        lease_millis_of(&world.facade, "LAPSED"),
        None,
        "the release clears the lease"
    );
}

/// A world with `block#Job`, a rust service that waits on `hold`, counting its starts in `started`.
fn blocking_world(hold: &Hold, started: &Arc<std::sync::atomic::AtomicUsize>) -> Jobs {
    let blocking = r#"<services>
            <service verb="block" noun="Job" type="rust" location="test::blocking_job"/>
        </services>"#;
    let (job_hold, job_started) = (hold.clone(), Arc::clone(started));
    jobs_world_with(1, 8, Some(blocking), move |factory| {
        factory
            .register_service("test::blocking_job", move |_ec, _info, _parameters| {
                job_started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                job_hold.wait();
                Ok(BTreeMap::new())
            })
            .unwrap();
    })
}

/// A time of the schedule that comes while the job runs is not lost: the lock keeps when the run started, so the next pass
/// after it ends starts the job once more, late, and gives it that time as what it has seen up to.
#[test]
fn a_time_that_comes_while_a_job_runs_starts_it_again_when_it_ends() {
    let hold = Hold::new();
    let seen: Arc<Mutex<Vec<Option<i64>>>> = Arc::default();
    let services = r#"<services>
            <service verb="block" noun="Seen" type="rust" location="test::blocking_seen">
                <in-parameters><parameter name="lastRunTime" type="Timestamp"/></in-parameters>
            </service>
        </services>"#;
    let (job_hold, job_seen) = (hold.clone(), Arc::clone(&seen));
    let world = jobs_world_with(1, 8, Some(services), move |factory| {
        factory
            .register_service("test::blocking_seen", move |_ec, _info, parameters| {
                job_seen
                    .lock()
                    .unwrap()
                    .push(parameters.get("lastRunTime").and_then(crate::user::value_millis));
                job_hold.wait();
                Ok(BTreeMap::new())
            })
            .unwrap();
    });
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "LONG", "block#Seen", "* * * * * *", &[]);
    let last_run =
        || lock_row(&world, "LONG").and_then(|lock| lock.get("lastRunTime").and_then(crate::user::value_millis));
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().jobs_run, 1);
    wait_for("the job to start", || seen.lock().unwrap().len() == 1);
    let started = last_run().expect("the claim's time");
    // at least one whole second comes while it runs, whose pass leaves it alone
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(pools.tick().jobs_run, 0, "it runs still");
    hold.open();
    wait_for("the run to end", || {
        lock_row(&world, "LONG").is_some_and(|lock| text(&lock, "jobRunId").is_empty())
    });
    assert_eq!(last_run(), Some(started), "when it started, not when it ended");
    assert_eq!(pools.tick().jobs_run, 1, "the time that came while it ran");
    wait_for("the second run", || seen.lock().unwrap().len() == 2);
    assert_eq!(*seen.lock().unwrap(), [None, Some(started)]);
}

/// A run claimed at the very time the schedule names is that time's run: it is not due again for it.
#[test]
fn a_run_started_at_the_scheduled_time_itself_is_that_times_run() {
    let world = jobs_world(1, 8);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    // once a year, so no other time comes during the test
    let yearly = "0 0 3 1 1 ?";
    let due = super::super::jobs::last_occurrence(yearly, jiff::Timestamp::now())
        .unwrap()
        .unwrap();
    add_job(&world, "EXACT", "mark#Row", yearly, &[]);
    let mut lock = world.facade.make_value("moqui.service.job.ServiceJobRunLock").unwrap();
    lock.set("jobName", Value::string("EXACT"));
    let at = |millis: i64| moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value;
    lock.set("lastRunTime", at(due));
    lock.create(&world.facade).unwrap();
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().jobs_run, 0);
    let mut lock = lock_row(&world, "EXACT").unwrap();
    lock.set("lastRunTime", at(due - 1));
    lock.update(&world.facade).unwrap();
    assert_eq!(pools.tick().jobs_run, 1);
}

/// HL-026: the claim gives a running job's lock a lease, and a renewal moves it on while the job runs.
#[test]
fn a_running_job_renews_its_lease() {
    let hold = Hold::new();
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let world = blocking_world(&hold, &started);
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    add_job(&world, "LEASE1", "block#Job", "* * * * * *", &[]);
    let pools = world.ctx.factory().service_pools();
    assert_eq!(pools.tick().jobs_run, 1);
    wait_for("the job to start", || {
        started.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
    let claimed = lease_millis_of(&world.facade, "LEASE1").expect("the claim's lease");
    assert!(
        claimed > jiff::Timestamp::now().as_millisecond(),
        "a lease ahead of now"
    );
    std::thread::sleep(Duration::from_millis(5));
    let renewal = super::super::job_lease::renew(world.ctx.factory()).unwrap();
    assert_eq!(
        (renewal.renewed, renewal.lost.len(), renewal.overdue.len()),
        (1, 0, 0),
        "{renewal:?}"
    );
    let renewed = lease_millis_of(&world.facade, "LEASE1").unwrap();
    assert!(renewed > claimed, "{renewed} after {claimed}");
    hold.open();
    wait_for("the run to end", || {
        runs(&world, "LEASE1").iter().any(|run| text(run, "hasError") == "N")
    });
}

/// HL-026: a run whose lock another run took over has its scripts ended at the next renewal, rather than going on beside
/// the run that holds the lock now, which keeps it.
#[test]
fn a_run_that_lost_its_lock_is_cut_short() {
    let looping = r#"<services>
            <service verb="loop" noun="Long" authenticate="false" transaction="ignore">
                <actions><script>while (true) {}</script></actions>
            </service>
        </services>"#;
    let world = jobs_world_with(1, 8, Some(looping), |_| {});
    let _entered = world.ctx.enter();
    let _authz = world.ctx.disable_authz();
    // A timeout far off, so only the lost lock ends it.
    add_job(
        &world,
        "LOSER",
        "loop#Long",
        "* * * * * *",
        &[("transactionTimeout", "600")],
    );
    let started = Instant::now();
    assert_eq!(world.ctx.factory().service_pools().tick().jobs_run, 1);
    wait_for("the run to start", || {
        runs(&world, "LOSER")
            .iter()
            .any(|run| !text(run, "startTime").is_empty())
    });
    let run_id = text(&runs(&world, "LOSER")[0], "jobRunId");
    let mut lock = lock_row_of(&world.facade, "LOSER").unwrap();
    lock.set("jobRunId", Value::string("ELSEWHERE"));
    lock.update(&world.facade).unwrap();
    let renewal = super::super::job_lease::renew(world.ctx.factory()).unwrap();
    assert_eq!(renewal.lost, [run_id], "{renewal:?}");
    wait_for("the run to end", || {
        runs(&world, "LOSER").iter().any(|run| !text(run, "endTime").is_empty())
    });
    let run = runs(&world, "LOSER").remove(0);
    assert_eq!(text(&run, "hasError"), "Y");
    assert!(text(&run, "errors").contains("interrupted"), "{}", text(&run, "errors"));
    assert_eq!(
        text(&lock_row_of(&world.facade, "LOSER").unwrap(), "jobRunId"),
        "ELSEWHERE",
        "the other run keeps the lock"
    );
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn workflow_recovery_reserves_capacity_and_runs_once_off_the_scheduler() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    let world = jobs_world(1, 1);
    let pools = world.ctx.factory().service_pools();
    let shared = pools.shared_handle();
    let slots: Vec<_> = (0..shared.job_workers)
        .map(|_| shared.reserve_job_slot().unwrap())
        .collect();
    let starts = Arc::new(AtomicUsize::new(0));
    let hits = Arc::clone(&starts);
    let (began, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    pools.add_workflow_recovery("a", move |_| {
        hits.fetch_add(1, Ordering::SeqCst);
        began.send(std::thread::current().id()).unwrap();
        moqui_lib::sync::lock(&wait)
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
    });
    pools.add_workflow_recovery("a", |_| panic!("duplicate replaced the original source"));
    pools.add_workflow_recovery("b", |_| panic!("a broken source"));
    let (finish, done) = mpsc::channel();
    pools.add_workflow_recovery("c", move |factory| {
        let entered = ExecutionContext::with_current(|ctx| Arc::ptr_eq(ctx.factory(), factory));
        finish.send(entered).unwrap();
    });

    pools.tick();
    assert!(moqui_lib::sync::lock(&shared.recovery).deferred);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    drop(slots);
    // A catch-up job pass cannot start recovery. A regular hook can, even with cron disabled.
    super::pass(&shared, true, false);
    assert!(moqui_lib::sync::lock(&shared.recovery).deferred);
    super::pass(&shared, false, true);
    let worker = started.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(worker, std::thread::current().id());
    assert_eq!(shared.job_slots(), 1);
    pools.tick();
    assert_eq!(shared.job_slots(), 1, "a second sweep did not take the remaining slot");
    release.send(()).unwrap();
    assert_eq!(done.recv_timeout(Duration::from_secs(5)).unwrap(), Some(true));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[test]
fn workflow_wakes_use_the_same_slots_as_scheduled_jobs() {
    use std::sync::mpsc;
    let world = jobs_world(1, 1);
    let pools = world.ctx.factory().service_pools();
    let shared = pools.shared_handle();
    let slots: Vec<_> = (0..shared.job_workers)
        .map(|_| shared.reserve_job_slot().unwrap())
        .collect();
    let (sent, received) = mpsc::channel();
    let refused = sent.clone();
    assert!(!pools.wake_workflow(move || refused.send(None).unwrap()));
    drop(slots);
    assert!(pools.wake_workflow(move || sent.send(Some(std::thread::current().id())).unwrap()));
    let worker = received.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert_ne!(worker, std::thread::current().id());
}
