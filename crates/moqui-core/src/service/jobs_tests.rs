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

//! Unit tests of the job run's lock and end (jobs.rs); the scheduler pass's tests are in schedule_tests.rs.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::{to_plain_string, Value};

use super::{abandon, timestamp_value, JobRun, RunEnd, JOB_LOCK, JOB_RUN};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityValue};

const PREVIOUS: i64 = 1_700_000_000_000;

/// A run whose lock row is claimed, as the pass leaves it before a worker takes the run.
fn claimed(ctx: &ExecutionContext, facade: &EntityFacade, job: &str, run_id: &str) -> JobRun {
    let mut run = facade.make_value(JOB_RUN).unwrap();
    run.set("jobRunId", Value::string(run_id));
    run.set("jobName", Value::string(job));
    run.create(facade).unwrap();
    let mut lock = facade.make_value(JOB_LOCK).unwrap();
    lock.set("jobName", Value::string(job));
    lock.set("jobRunId", Value::string(run_id));
    lock.set("lastRunTime", super::now_stamp());
    lock.create(facade).unwrap();
    JobRun {
        job_name: job.to_string(),
        service_name: "never#Called".to_string(),
        parameters: BTreeMap::new(),
        timeout: Duration::from_secs(60),
        script_limit: None,
        job_run_id: run_id.to_string(),
        last_run_time: timestamp_value(PREVIOUS),
        delete_when_done: false,
        caller: super::Caller::default(),
        topic: None,
        description: None,
        error_history_only: false,
        retries: false,
        rules: None,
        confirmed: false,
        claim: None,
        factory: Arc::clone(ctx.factory()),
    }
}

/// A run that waited for a worker while another instance took its lock over does not call its service (an unknown
/// one here). The worker must leave the takeover record and the new owner's lock intact.
#[test]
fn a_parked_run_whose_lock_was_taken_over_does_not_call_its_service() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut run = claimed(&ctx, &facade, "ParkedJob", "R-PARKED");
    run.claim = Some(super::LocalClaim::new(ctx.factory(), "R-PARKED"));
    let mut lock = one(&facade, JOB_LOCK, "jobName", "ParkedJob");
    lock.set("jobRunId", Value::string("ELSEWHERE"));
    lock.update(&facade).unwrap();
    super::end_taken_over(&facade, "R-PARKED", &super::now_stamp());
    super::run_job(run);
    assert_eq!(
        text(&one(&facade, JOB_LOCK, "jobName", "ParkedJob"), "jobRunId"),
        "ELSEWHERE"
    );
    let left = one(&facade, JOB_RUN, "jobRunId", "R-PARKED");
    assert!(
        left.get("startTime").is_none_or(Value::is_null),
        "the run did not start"
    );
    assert_eq!(text(&left, "hasError"), "Y");
    assert!(text(&left, "errors").contains("lock was taken over"));
}

/// An expired claim can still reference the original run. Only the next claimant can settle it.
#[test]
fn a_parked_run_with_an_expired_lease_preserves_history_for_takeover() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut run = claimed(&ctx, &facade, "ExpiredJob", "R-EXPIRED");
    run.claim = Some(super::LocalClaim::new(ctx.factory(), "R-EXPIRED"));
    let mut lock = one(&facade, JOB_LOCK, "jobName", "ExpiredJob");
    lock.set("leaseExpireDate", timestamp_value(PREVIOUS));
    lock.update(&facade).unwrap();
    super::run_job(run);
    let left = one(&facade, JOB_RUN, "jobRunId", "R-EXPIRED");
    assert!(left.get("startTime").is_none_or(Value::is_null));
    assert!(left.get("endTime").is_none_or(Value::is_null));
    assert_eq!(
        text(&one(&facade, JOB_LOCK, "jobName", "ExpiredJob"), "jobRunId"),
        "R-EXPIRED"
    );
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> EntityValue {
    facade
        .find(entity)
        .unwrap()
        .eq(field, Value::string(id))
        .one()
        .unwrap()
        .unwrap_or_else(|| panic!("no {entity} {id}"))
}

fn text(row: &EntityValue, field: &str) -> String {
    row.get(field).map(to_plain_string).unwrap_or_default()
}

/// The lock is free with the run time from before, and the run ended with an error.
fn assert_released_and_failed(facade: &EntityFacade, job: &str, run_id: &str) {
    let lock = one(facade, JOB_LOCK, "jobName", job);
    assert_eq!(text(&lock, "jobRunId"), "");
    assert_eq!(
        super::millis_of(lock.get("lastRunTime").unwrap_or(&Value::Null)),
        Some(PREVIOUS)
    );
    let run = one(facade, JOB_RUN, "jobRunId", run_id);
    assert_eq!(text(&run, "hasError"), "Y");
    assert!(!text(&run, "endTime").is_empty());
}

#[test]
fn a_run_that_unwinds_releases_its_lock_and_records_an_error() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let run = claimed(&ctx, &facade, "PanicJob", "R1");
    let telemetry = crate::telemetry::for_factory(ctx.factory());
    #[cfg(feature = "telemetry")]
    let runs = {
        #[derive(Default)]
        struct Runs(std::sync::Mutex<Vec<String>>);
        impl crate::telemetry::Exporter for Runs {
            fn export(
                &self,
                index: &str,
                documents: Vec<crate::entity::document::Document>,
            ) -> Result<usize, moqui_lib::error::Error> {
                let count = documents.len();
                for document in documents.iter().filter(|_| index == "otel_metrics") {
                    if document.get("name").and_then(Value::as_str) == Some("moqui.job.runs") {
                        self.0.lock().unwrap().push(text_of(document.get("outcome")));
                    }
                }
                Ok(count)
            }
        }
        fn text_of(value: Option<&Value>) -> String {
            value.map(to_plain_string).unwrap_or_default()
        }
        let runs = std::sync::Arc::new(Runs::default());
        telemetry.set_exporter(runs.clone());
        runs
    };
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        let _end = RunEnd {
            facade: &facade,
            job: &run,
            telemetry: &telemetry,
            done: false,
        };
        // A frame the service began and never ended: the records must not join it.
        assert!(facade.begin("moqui.test.TestEntity", None).unwrap());
        let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
        row.set("testId", Value::string("from-panicked-job"));
        row.create(&facade).unwrap();
        panic!("stand-in service panic");
    }));
    assert!(unwound.is_err());
    assert!(!crate::transaction::thread_in_transaction());
    assert_released_and_failed(&facade, "PanicJob", "R1");
    assert!(text(&one(&facade, JOB_RUN, "jobRunId", "R1"), "errors").contains("panicked"));
    let kept = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("from-panicked-job"))
        .one()
        .unwrap();
    assert!(kept.is_none(), "the panicked job's frame was committed");
    #[cfg(feature = "telemetry")]
    {
        telemetry.flush();
        assert_eq!(
            *runs.0.lock().unwrap(),
            ["panic"],
            "a panicked run counts in moqui.job.runs"
        );
        telemetry.shutdown();
    }
}

/// As Java's `filterByDate` and its paused check: both date ends are inclusive, and a `paused` that is not null or
/// `N`, an empty one too, pauses the job.
#[test]
fn job_dates_are_inclusive_and_an_empty_paused_pauses() {
    let facade = crate::testing::open();
    let mut job = facade.make_value(super::SERVICE_JOB).unwrap();
    assert!(super::paused_ok(&job));
    job.set("paused", Value::string("N"));
    assert!(super::paused_ok(&job));
    for paused in ["", "Y", "T"] {
        job.set("paused", Value::string(paused));
        assert!(!super::paused_ok(&job), "paused {paused:?}");
    }
    job.set("fromDate", timestamp_value(PREVIOUS));
    job.set("thruDate", timestamp_value(PREVIOUS + 1_000));
    assert!(super::within_dates(&job, PREVIOUS));
    assert!(super::within_dates(&job, PREVIOUS + 1_000));
    assert!(!super::within_dates(&job, PREVIOUS - 1));
    assert!(!super::within_dates(&job, PREVIOUS + 1_001));
}

/// The holder a locked run read can end and let the lock go before the claim: the claim over it then updates nothing,
/// and is tried again as a free lock, rather than refused naming no run. The run time to give back is then the one the
/// holder's release set, not the older one read first.
#[test]
fn a_claim_over_a_holder_that_let_go_is_taken_as_free() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    // read as held by R-ENDED with the run time before it; released since, with its own
    let released = PREVIOUS + 60_000;
    let mut lock = facade.make_value(JOB_LOCK).unwrap();
    lock.set("jobName", Value::string("RaceJob"));
    lock.set("lastRunTime", timestamp_value(released));
    lock.create(&facade).unwrap();
    let plan = super::LockPlan::new(&facade).unwrap();
    let (now, lease) = (super::now_stamp(), timestamp_value(PREVIOUS));
    let held = super::Expect::Run("R-ENDED".to_string());
    let mut last_run = timestamp_value(PREVIOUS);
    let mut generation = 1;
    let how = super::claim_or_free(
        &plan,
        &facade,
        "RaceJob",
        "R-NEXT",
        &now,
        &lease,
        &mut generation,
        &held,
        "here",
        &mut last_run,
    )
    .unwrap();
    assert_eq!(how, super::NowClaim::Freed);
    assert_eq!(generation, 1);
    assert_eq!(super::millis_of(&last_run), Some(released));
    assert_eq!(
        text(&one(&facade, JOB_LOCK, "jobName", "RaceJob"), "jobRunId"),
        "R-NEXT"
    );
    // held by another run now: refused
    let mut late_generation = 2;
    let how = super::claim_or_free(
        &plan,
        &facade,
        "RaceJob",
        "R-LATE",
        &now,
        &lease,
        &mut late_generation,
        &held,
        "here",
        &mut last_run,
    )
    .unwrap();
    assert_eq!(how, super::NowClaim::Held);
    assert_eq!(
        text(&one(&facade, JOB_LOCK, "jobName", "RaceJob"), "jobRunId"),
        "R-NEXT"
    );
}

/// A run asked for with the job's lock takes it before it is queued, as a scheduled run does: a second one is refused
/// while the first holds it, and leaves no run row. When the first ends its lock is free again. Two backups beside each
/// other removed each other's unfinished archive.
#[test]
fn a_second_locked_run_is_refused_while_the_first_holds_the_lock() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::pool::ServicePools::inline(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut job = facade.make_value("moqui.service.job.ServiceJob").unwrap();
    job.set("jobName", Value::string("LockedJob"));
    job.set("serviceName", Value::string("no.such#Service"));
    job.create(&facade).unwrap();
    let runs = || {
        facade
            .find(JOB_RUN)
            .unwrap()
            .eq("jobName", Value::string("LockedJob"))
            .count()
            .unwrap()
    };

    let first = crate::service::run_job_now_locked("LockedJob", &BTreeMap::new()).unwrap();
    assert_eq!(text(&one(&facade, JOB_LOCK, "jobName", "LockedJob"), "jobRunId"), first);
    let refused = crate::service::run_job_now_locked("LockedJob", &BTreeMap::new()).unwrap_err();
    assert!(refused.to_string().contains("is running"), "{refused}");
    assert_eq!(runs(), 1, "the refused run left a row");

    // the first runs (its service is not one, so it ends with an error) and gives the lock back
    ctx.factory().run_pending();
    assert!(!text(&one(&facade, JOB_RUN, "jobRunId", &first), "endTime").is_empty());
    assert_eq!(text(&one(&facade, JOB_LOCK, "jobName", "LockedJob"), "jobRunId"), "");
    let second = crate::service::run_job_now_locked("LockedJob", &BTreeMap::new()).unwrap();
    assert_eq!(
        text(&one(&facade, JOB_LOCK, "jobName", "LockedJob"), "jobRunId"),
        second
    );
    ctx.factory().run_pending();
}

#[test]
fn a_run_dropped_at_shutdown_releases_its_lock() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let run = {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        claimed(&ctx, &facade, "DroppedJob", "R2")
    };
    abandon(run);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    assert_released_and_failed(&facade, "DroppedJob", "R2");
}

/// A job row's own run is a generic call, so its entity-auto write of an entity no generic write takes is refused; a
/// call the service queue spilled into a row (`persist_queued`, `QUEUE_PREFIX`) is the framework's own and writes it
/// (plans/archive/Security-Review-Medium.md SEC-TLS-85).
#[test]
fn a_job_rows_entity_auto_run_is_generic_and_a_spilled_queued_call_is_not() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let keys = |key: &str| {
        facade
            .find("moqui.monitor.IngestKey")
            .unwrap()
            .eq("ingestKeyId", Value::string(key))
            .list()
            .unwrap()
            .len()
    };
    let queued = format!("{}SPEC", super::QUEUE_PREFIX);
    for (job, run_id, key) in [
        ("SpecIngestJob", "R-ROW", "SPEC_ROW_KEY"),
        (queued.as_str(), "R-QUEUED", "SPEC_QUEUED_KEY"),
    ] {
        let mut run = claimed(&ctx, &facade, job, run_id);
        run.service_name = "create#moqui.monitor.IngestKey".to_string();
        run.parameters = BTreeMap::from([("ingestKeyId".to_string(), Value::string(key))]);
        super::run_job(run);
    }
    assert_eq!(keys("SPEC_ROW_KEY"), 0);
    let row_run = one(&facade, JOB_RUN, "jobRunId", "R-ROW");
    assert!(
        text(&row_run, "errors").contains("written only by its own services"),
        "{row_run:?}"
    );
    assert_eq!(keys("SPEC_QUEUED_KEY"), 1);
}

/// A job run now inside a transaction (a transition's, a service's) is handed to a worker only once that transaction
/// commits: a worker that took it before would write the run's start to a row it could not yet see, and the run would
/// end with no start, which the run lists leave out. Here no worker touches the row while the transaction is open, and
/// after the commit the run ends with its start and its end (an error, as its service is not one).
#[test]
fn a_run_started_inside_a_transaction_waits_for_its_commit() {
    use crate::transaction::TransactionAttribute;

    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::pool::ServicePools::bounded(1, 4),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut job = facade.make_value("moqui.service.job.ServiceJob").unwrap();
    job.set("jobName", Value::string("AT_COMMIT"));
    job.set("serviceName", Value::string("no.such#Service"));
    job.create(&facade).unwrap();

    let tx = facade.transactions_for(JOB_RUN).unwrap();
    let run_id = tx
        .run(TransactionAttribute::UseOrBegin, None, || {
            let run_id = crate::service::run_job_now("AT_COMMIT", &BTreeMap::new())?;
            // long enough for an idle job worker to have taken a run handed over at once
            std::thread::sleep(Duration::from_millis(300));
            let row = one(&facade, JOB_RUN, "jobRunId", &run_id);
            assert_eq!(
                text(&row, "startTime"),
                "",
                "a worker started the run before its row was committed"
            );
            Ok(run_id)
        })
        .unwrap();

    let started = std::time::Instant::now();
    let row = loop {
        let row = one(&facade, JOB_RUN, "jobRunId", &run_id);
        if !text(&row, "endTime").is_empty() {
            break row;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the run did not end after its commit"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!text(&row, "startTime").is_empty(), "the run ended with no start");
}

/// A queued or scheduled call's parameters are stored in the database in clear, so a parameter under a secret's name
/// with a value is refused (plans/archive/Sealed-Secrets.md §3.10); an empty one, and names that only contain such a word, are
/// not.
#[test]
fn a_stored_call_refuses_a_parameter_that_holds_a_secret() {
    for name in [
        "password",
        "newPassword",
        "clientSecret",
        "privateKey",
        "apiKey",
        "smtp_password",
        "passphrase",
    ] {
        assert!(super::secret_parameter_name(name), "{name}");
    }
    for name in [
        "requirePasswordChange",
        "passwordHint",
        "secretName",
        "keyword",
        "orderId",
    ] {
        assert!(!super::secret_parameter_name(name), "{name}");
    }
    let mut parameters = std::collections::BTreeMap::new();
    parameters.insert("orderId".to_string(), moqui_lib::object::Value::string("O1"));
    parameters.insert("newPassword".to_string(), moqui_lib::object::Value::string(""));
    assert!(super::refuse_secret_named("job x", &parameters).is_ok());
    parameters.insert("newPassword".to_string(), moqui_lib::object::Value::string("hunter2"));
    let err = super::refuse_secret_named("job x", &parameters).unwrap_err();
    assert!(err.message().contains("newPassword"), "{err}");
}

#[test]
fn an_install_continuation_survives_storage_and_never_accepts_a_delegated_user() {
    let call = super::QueuedCall {
        service: String::new(),
        parameters: BTreeMap::new(),
        caller: super::Caller {
            install: true,
            ..Default::default()
        },
        rules: None,
    };
    let text = call.to_json();
    let signed = super::super::queued_authz::sign("ASYNC_QUEUE_1", "task", text.clone()).unwrap();
    let read = super::QueuedCall::read;
    assert!(read("ASYNC_QUEUE_1", "task", &signed).unwrap().caller.install);
    assert!(read("ASYNC_QUEUE_1", "task", &text).is_err());
    assert!(read("ASYNC_QUEUE_2", "task", &signed).is_err());
    assert!(read("ASYNC_QUEUE_1", "other", &signed).is_err());
    assert!(read("ASYNC_QUEUE_1", "task", &signed.replace("install", "forged")).is_err());
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["userName"] = "plain".into();
    assert!(super::QueuedCall::parse(&json.to_string()).is_err());
    json.as_object_mut().unwrap().remove("userName");
    json["agentId"] = "agent".into();
    assert!(super::QueuedCall::parse(&json.to_string()).is_err());
}

/// A queued call keeps what narrowed the users its context worked for before its caller (user/withhold.rs); one that does
/// not read refuses the call.
#[test]
fn a_queued_call_keeps_the_narrowed_users_before_its_caller() {
    use crate::user::session::Narrowing;
    let withheld = Arc::new(crate::user::withhold::Withheld {
        permissions: ["P1".to_string()].into(),
        ..Default::default()
    });
    let narrowed = vec![
        ("ada".to_string(), Narrowing::of(Some(Arc::clone(&withheld)), None)),
        (
            "bob".to_string(),
            Narrowing::of(Some(Arc::clone(&withheld)), Some("git".to_string())),
        ),
    ];
    let call = super::QueuedCall {
        service: String::new(),
        parameters: BTreeMap::new(),
        caller: super::Caller {
            narrowed,
            ..Default::default()
        },
        rules: None,
    };
    let back = super::QueuedCall::parse(&call.to_json()).unwrap().caller.narrowed;
    let carried: Vec<_> = back.iter().map(|(user, one)| (user.as_str(), one.carried())).collect();
    assert_eq!(
        carried,
        [
            ("ada", (Some(&withheld), None)),
            ("bob", (Some(&withheld), Some("git")))
        ]
    );
    for malformed in [
        r#"{"system":true,"parameters":{},"narrowedCallers":{"userId":"ada"}}"#,
        r#"{"system":true,"parameters":{},"narrowedCallers":[{"withheld":{"permissions":["P1"]}}]}"#,
        r#"{"system":true,"parameters":{},"narrowedCallers":[{"userId":"ada","withheld":{"permissions":[1]}}]}"#,
        r#"{"system":true,"parameters":{},"narrowedCallers":[{"userId":"ada","floorScope":7}]}"#,
        r#"{"system":"install","parameters":{},"narrowedCallers":[{"userId":"ada"}]}"#,
    ] {
        assert!(super::QueuedCall::parse(malformed).is_err(), "{malformed}");
    }
}

/// A queued call keeps its caller's narrowing (user/withhold.rs) with its agent origin, or in an origin of its own when
/// the caller worked for no agent run; one that does not read refuses the call, and none is no narrowing.
#[test]
fn a_queued_call_keeps_its_narrowing_and_refuses_one_that_does_not_read() {
    let withheld = Arc::new(crate::user::withhold::Withheld {
        permissions: ["P1".to_string()].into(),
        artifact_groups: ["G1".to_string()].into(),
        tools: ["remember".to_string()].into(),
    });
    for origin in [
        crate::context::AgentOrigin {
            mesh_session: None,
            floor_scope: None,
            agent_id: "assist".to_string(),
            run_id: Some("R1".to_string()),
            withheld: Some(Arc::clone(&withheld)),
        },
        crate::context::AgentOrigin::narrowing_only(Arc::clone(&withheld)),
    ] {
        let call = super::QueuedCall {
            service: String::new(),
            parameters: BTreeMap::new(),
            caller: super::Caller {
                origin: Some(origin.clone()),
                ..Default::default()
            },
            rules: None,
        };
        let text = call.to_json();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["agentWithheld"]["permissions"], serde_json::json!(["P1"]));
        assert_eq!(json["agentWithheld"]["artifactGroups"], serde_json::json!(["G1"]));
        assert_eq!(json["agentWithheld"]["tools"], serde_json::json!(["remember"]));
        let back = super::QueuedCall::parse(&text).unwrap();
        assert_eq!(back.caller.origin, Some(origin));
    }
    let none = super::QueuedCall::parse(r#"{"system":true,"parameters":{},"agentId":"assist"}"#).unwrap();
    assert_eq!(
        none.caller.origin.unwrap().withheld,
        None,
        "no narrowing stored is none"
    );
    for malformed in [
        r#"{"system":true,"parameters":{},"agentId":"assist","agentWithheld":"G1"}"#,
        r#"{"system":true,"parameters":{},"agentWithheld":{"artifactGroups":"G1"}}"#,
        r#"{"system":true,"parameters":{},"agentWithheld":{"permissions":[1]}}"#,
    ] {
        assert!(super::QueuedCall::parse(malformed).is_err(), "{malformed}");
    }
}

/// A job run's script heap peak: `moqui.script.heap_peak` by the job's name (a queued call by its prefix alone), and the
/// run's JSON line for `MOQUI_SCRIPT_STATS_FILE`.
#[test]
fn a_job_run_records_its_script_heap_peak() {
    let path = std::env::temp_dir().join(format!("moqui-svc-heap-peak-{}.xml", std::process::id()));
    std::fs::write(
        &path,
        r#"<services><service verb="hold" noun="Values"><actions><script><![CDATA[
            const held = []; for (let i = 0; i < 20000; i++) held.push({ i, text: 'x' + i })
        ]]></script></actions></service></services>"#,
    )
    .unwrap();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    #[cfg(feature = "telemetry")]
    let (telemetry, peaks) = {
        type Peaks = std::sync::Mutex<Vec<(String, f64)>>;
        #[derive(Default)]
        struct Seen(Peaks);
        impl crate::telemetry::Exporter for Seen {
            fn export(
                &self,
                index: &str,
                documents: Vec<crate::entity::document::Document>,
            ) -> Result<usize, moqui_lib::error::Error> {
                for document in documents.iter().filter(|_| index == "otel_metrics") {
                    if document.get("name").and_then(Value::as_str) == Some("moqui.script.heap_peak") {
                        let job = match document.get("attributes") {
                            Some(Value::Map(attributes)) => attributes.get("moqui.job.name").map(to_plain_string),
                            _ => None,
                        };
                        let job = job.unwrap_or_default();
                        let max = document
                            .get("max")
                            .map(to_plain_string)
                            .and_then(|max| max.parse().ok())
                            .unwrap_or(0.0);
                        self.0.lock().unwrap().push((job, max));
                    }
                }
                Ok(documents.len())
            }
        }
        let telemetry = crate::telemetry::for_factory(ctx.factory());
        let peaks = Arc::new(Seen::default());
        telemetry.set_exporter(peaks.clone());
        (telemetry, peaks)
    };
    let queued = format!("{}HEAP", super::QUEUE_PREFIX);
    for (job, run_id) in [("HeapPeakJob", "R-HEAP"), (queued.as_str(), "R-HEAP-QUEUED")] {
        let mut run = claimed(&ctx, &facade, job, run_id);
        run.service_name = "hold#Values".to_string();
        super::run_job(run);
        assert_eq!(text(&one(&facade, JOB_RUN, "jobRunId", run_id), "hasError"), "N");
    }
    #[cfg(feature = "telemetry")]
    {
        telemetry.flush();
        let mut seen = peaks.0.lock().unwrap().clone();
        seen.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            seen.iter().map(|(job, _)| job.as_str()).collect::<Vec<_>>(),
            ["ASYNC_QUEUE", "HeapPeakJob"],
            "{seen:?}"
        );
        assert!(seen.iter().all(|(_, max)| *max > 1024.0 * 1024.0), "{seen:?}");
        telemetry.shutdown();
    }
    let line = super::heap_peak_line(
        "HeapPeakJob",
        "R-HEAP",
        "success",
        Duration::from_millis(1250),
        Some(4096),
    );
    let lines = std::env::temp_dir().join(format!("moqui-heap-peak-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&lines);
    super::append_stats_line(&lines, &line);
    super::append_stats_line(
        &lines,
        &super::heap_peak_line("Other", "R-2", "error", Duration::ZERO, None),
    );
    let written = std::fs::read_to_string(&lines).unwrap();
    let _ = std::fs::remove_file(&lines);
    let parsed: Vec<serde_json::Value> = written
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        parsed[0],
        serde_json::json!({"job": "HeapPeakJob", "runId": "R-HEAP", "outcome": "success", "ms": 1250, "heapPeak": 4096})
    );
    assert_eq!(parsed[1]["heapPeak"], serde_json::Value::Null);
}

/// A run's messages past the limit end at a whole line, with one that says how many are cut and where they are whole.
#[test]
fn a_long_text_of_a_run_is_cut_at_a_line_and_says_so() {
    let short = "one\ntwo";
    assert_eq!(super::clip(short, true), short);
    let exact = "x".repeat(super::TEXT_LIMIT);
    assert_eq!(super::clip(&exact, true), exact);

    let lines: Vec<String> = (0..200).map(|at| format!("Left out: entity number {at} é")).collect();
    let cut = super::clip(&lines.join("\n"), true);
    assert!(cut.chars().count() <= super::TEXT_LIMIT);
    let kept: Vec<&str> = cut.lines().collect();
    let (last, kept) = kept.split_last().unwrap();
    assert!(kept.len() > 100);
    assert!(kept.iter().zip(&lines).all(|(kept, line)| kept == line));
    let more = lines.len() - kept.len();
    assert_eq!(
        *last,
        format!("(cut here: {more} more lines. The results of this run are not cut)")
    );
    assert!(super::clip(&lines.join("\n"), false).ends_with(&format!("(cut here: {more} more lines)")));

    // one line longer than that ends at a whole word
    let words = "word ".repeat(1_000);
    let cut = super::clip(&words, false);
    assert!(cut.ends_with("word\n(cut here: 1 more line)"), "{cut}");
    assert!(cut.chars().count() <= super::TEXT_LIMIT);
}
