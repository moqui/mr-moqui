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

//! Claims across cluster members (docs/interfaces/Pipelines.md, "The engine"): two engines (threads on one database,
//! as two members are) racing for one job, and for the last place of a pool; the tokens of ended jobs; the URL a
//! container's runner is given.

use std::sync::{Arc, Barrier};

use moqui_core::entity::EntityValue;
use moqui_lib::object::Value;

use super::runner_http::{self, MemoryResponse, RunnerHttpRequest};
use super::{engine, registered, token, JOB_RUN, PIPELINE_RUN, RUNNER, RUNNER_POOL};
use crate::server::tests::{fixture_with, Fixture};

fn row(fixture: &Fixture, entity: &str, fields: &[(&str, Value)]) {
    let mut row = EntityValue::make(&fixture.entity, entity).unwrap();
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.create(&fixture.entity).unwrap();
}

fn s(text: &str) -> Value {
    Value::string(text)
}

/// A registered pool with room for one job, a trusted run with two queued jobs, and two runners of the pool.
fn claims_fixture(name: &str) -> Fixture {
    let fixture = fixture_with(name, moqui_core::context::framework_dir(), "");
    fill(&fixture);
    fixture
}

fn fill(fixture: &Fixture) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    row(
        fixture,
        RUNNER_POOL,
        &[
            ("runnerPoolId", s("P1")),
            ("poolName", s("mac")),
            ("poolKind", s("registered")),
            ("trusted", s("Y")),
            ("maxConcurrent", Value::I64(1)),
            ("allowedImages", s("*")),
        ],
    );
    row(
        fixture,
        PIPELINE_RUN,
        &[
            ("pipelineRunId", s("R1")),
            ("repositoryId", s("app")),
            ("statusId", s("GciQueued")),
            ("trusted", s("Y")),
            ("commitId", s("0123456789012345678901234567890123456789")),
        ],
    );
    for job in ["J1", "J2"] {
        row(
            fixture,
            JOB_RUN,
            &[
                ("gitJobRunId", s(job)),
                ("pipelineRunId", s("R1")),
                ("repositoryId", s("app")),
                ("jobName", s(job)),
                ("poolName", s("mac")),
                ("image", s("macos")),
                ("statusId", s("GciQueued")),
                ("queuedDate", moqui_core::user::now_value()),
                ("attempt", Value::I64(1)),
            ],
        );
    }
    for runner in ["RA", "RB"] {
        row(
            fixture,
            RUNNER,
            &[
                ("runnerId", s(runner)),
                ("runnerPoolId", s("P1")),
                ("tokenHash", s(&token::hash(&runner_token(runner)))),
                ("statusCode", s("active")),
            ],
        );
    }
}

fn runner_token(runner: &str) -> String {
    format!("{}{}", token::RUNNER_PREFIX, runner.repeat(32).to_lowercase())
}

/// Run `body` on `threads` threads at once, each in a context of its own with authorization off.
fn race<T: Send + 'static>(
    fixture: &Fixture,
    threads: usize,
    body: impl Fn(usize) -> T + Send + Sync + 'static,
) -> Vec<T> {
    let factory = Arc::clone(fixture.context.factory());
    let barrier = Arc::new(Barrier::new(threads));
    let body = Arc::new(body);
    let handles: Vec<_> = (0..threads)
        .map(|index| {
            let (factory, barrier, body) = (Arc::clone(&factory), Arc::clone(&barrier), Arc::clone(&body));
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                barrier.wait();
                body(index)
            })
        })
        .collect();
    handles.into_iter().map(|handle| handle.join().unwrap()).collect()
}

fn status_of(fixture: &Fixture, job: &str) -> String {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    super::one(&fixture.entity, JOB_RUN, "gitJobRunId", job)
        .unwrap()
        .and_then(|row| crate::ci::word_of(&row))
        .unwrap_or_default()
}

#[test]
fn of_engines_racing_for_one_queued_job_exactly_one_starts_it() {
    let fixture = claims_fixture("ci-claim-one");
    let (run, job, pool) = {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        (
            super::one(&fixture.entity, PIPELINE_RUN, "pipelineRunId", "R1")
                .unwrap()
                .unwrap(),
            super::one(&fixture.entity, JOB_RUN, "gitJobRunId", "J1")
                .unwrap()
                .unwrap(),
            super::one(&fixture.entity, RUNNER_POOL, "runnerPoolId", "P1")
                .unwrap()
                .unwrap(),
        )
    };
    // the test facade writes no audit log unless asked
    fixture.entity.set_disable_audit_log(false);
    let entity = fixture.entity.clone();
    let tokens = race(&fixture, 4, move |_| {
        engine::claim_job(&entity, &run, &job, &pool, None).unwrap()
    });
    assert_eq!(tokens.iter().flatten().count(), 1, "{tokens:?}");
    assert_eq!(status_of(&fixture, "J1"), "running");
    // the move is in the status's audit log once
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let audits = fixture
        .entity
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", s(JOB_RUN))
        .eq("pkPrimaryValue", s("J1"))
        .list()
        .unwrap();
    assert_eq!(audits.len(), 1);
    assert_eq!(
        super::field(&audits.iter().next().unwrap().clone(), "newValueText").as_deref(),
        Some("GciRunning")
    );
}

/// A claim whose later writes fail gives the job back to the queue, its token never handed out; a give-back is this
/// claim's only, so an old claim's (a rollback that comes late) does not undo a newer claim of the job.
#[test]
fn a_claim_whose_later_writes_fail_is_queued_again_and_an_old_one_undoes_no_new_one() {
    let fixture = claims_fixture("ci-claim-after");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let one = |entity: &str, key: &str, id: &str| super::one(&fixture.entity, entity, key, id).unwrap().unwrap();
    let (run, pool) = (
        one(PIPELINE_RUN, "pipelineRunId", "R1"),
        one(RUNNER_POOL, "runnerPoolId", "P1"),
    );
    let hash_of = || super::field(&one(JOB_RUN, "gitJobRunId", "J1"), "tokenHash").unwrap_or_default();
    let status = || crate::ci::word_of(&one(JOB_RUN, "gitJobRunId", "J1")).unwrap_or_default();

    engine::FAIL_AFTER_CLAIM.with(|fail| fail.set(true));
    let failed = engine::claim_job(&fixture.entity, &run, &one(JOB_RUN, "gitJobRunId", "J1"), &pool, None);
    engine::FAIL_AFTER_CLAIM.with(|fail| fail.set(false));
    assert!(failed.is_err());
    assert_eq!(status(), "queued", "given back to the queue");
    let old = hash_of();
    assert!(!old.is_empty());

    let token = engine::claim_job(&fixture.entity, &run, &one(JOB_RUN, "gitJobRunId", "J1"), &pool, None).unwrap();
    assert!(token.is_some());
    assert_eq!(status(), "running");
    let new = hash_of();
    assert_ne!(old, new);
    engine::unclaim_for_test(&fixture.entity, "J1", &old);
    assert_eq!(status(), "running", "the old claim's give-back leaves the new claim");
    engine::unclaim_for_test(&fixture.entity, "J1", &new);
    assert_eq!(status(), "queued");
}

/// A new registration token of the pool P1.
fn pool_token(fixture: &Fixture) -> String {
    let _entered = fixture.context.enter();
    registered::new_pool_token(&fixture.entity, "P1", &registered::TokenOptions::default())
        .unwrap()
        .0
}

/// Registrations racing for the last places of a pool (two runners, a cap of four) on any member get those places and
/// no more; a cap of 0 is none.
#[test]
fn registrations_at_once_do_not_pass_the_pools_runner_cap() {
    let fixture = fixture_with(
        "ci-register-race",
        moqui_core::context::framework_dir(),
        r#"<git-ci max-runners-per-pool="4"/>"#,
    );
    fill(&fixture);
    let entity = fixture.entity.clone();
    let token = pool_token(&fixture);
    let registered = race(&fixture, 6, move |index| {
        registered::register(&entity, &token, &format!("runner {index}"), None).unwrap()
    });
    assert_eq!(registered.iter().flatten().count(), 2, "{registered:?}");

    let unlimited = fixture_with(
        "ci-register-nocap",
        moqui_core::context::framework_dir(),
        r#"<git-ci max-runners-per-pool="0"/>"#,
    );
    fill(&unlimited);
    let token = pool_token(&unlimited);
    let _entered = unlimited.context.enter();
    for index in 0..60 {
        assert!(
            registered::register(&unlimited.entity, &token, &format!("runner {index}"), None)
                .unwrap()
                .is_some(),
            "registration {index}"
        );
    }
}

/// Jobs of runs without an owner leave a pool's other places to the owners' runs, also when more of them are queued
/// than a claim reads.
#[test]
fn runs_without_an_owner_take_a_pools_places_up_to_their_limit() {
    let fixture = fixture_with(
        "ci-claim-unowned",
        moqui_core::context::framework_dir(),
        r#"<git-ci max-unowned-jobs-per-pool="1"/>"#,
    );
    fill(&fixture);
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut pool = super::one(&fixture.entity, RUNNER_POOL, "runnerPoolId", "P1")
        .unwrap()
        .unwrap();
    pool.set("maxConcurrent", Value::I64(3));
    pool.update(&fixture.entity).unwrap();
    let claim = |runner: &str| {
        registered::claim(&fixture.entity, &runner_token(runner), false)
            .unwrap()
            .map(|claimed| claimed.job_run_id)
    };
    assert_eq!(claim("RA").as_deref(), Some("J1"));
    assert_eq!(claim("RB"), None, "its second job waits");

    row(
        &fixture,
        PIPELINE_RUN,
        &[
            ("pipelineRunId", s("R2")),
            ("repositoryId", s("app")),
            ("statusId", s("GciQueued")),
            ("trusted", s("Y")),
            ("ownerId", s("team")),
        ],
    );
    row(
        &fixture,
        JOB_RUN,
        &[
            ("gitJobRunId", s("J3")),
            ("pipelineRunId", s("R2")),
            ("repositoryId", s("app")),
            ("jobName", s("J3")),
            ("poolName", s("mac")),
            ("image", s("macos")),
            ("statusId", s("GciQueued")),
            ("queuedDate", moqui_core::user::now_value()),
        ],
    );
    let listed: Vec<String> = engine::queued_jobs(&fixture.entity, 1)
        .unwrap()
        .iter()
        .filter_map(|job| super::field(job, "gitJobRunId"))
        .collect();
    assert_eq!(listed, ["J2", "J3"]);
    assert_eq!(claim("RB").as_deref(), Some("J3"), "an owner's run has a place");
}

#[test]
fn two_runners_of_a_pool_with_room_for_one_job_get_one_between_them() {
    let fixture = claims_fixture("ci-claim-pool");
    let entity = fixture.entity.clone();
    let claimed = race(&fixture, 2, move |index| {
        registered::claim(&entity, &runner_token(["RA", "RB"][index]), false).unwrap()
    });
    assert_eq!(claimed.iter().flatten().count(), 1, "{claimed:?}");
    let running: Vec<String> = ["J1", "J2"]
        .iter()
        .filter(|job| status_of(&fixture, job) == "running")
        .map(|job| (*job).to_string())
        .collect();
    assert_eq!(running.len(), 1, "{running:?}");
}

#[test]
fn the_token_of_an_ended_job_is_gone_and_an_unknown_one_is_not_valid() {
    let fixture = claims_fixture("ci-claim-gone");
    let ended = format!("{}{}", token::JOB_PREFIX, "ab".repeat(32));
    let overdue = format!("{}{}", token::JOB_PREFIX, "cd".repeat(32));
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        for (job, status, token, expires) in [
            ("J1", "cancelled", &ended, crate::ci::now_millis() + 60_000),
            ("J2", "running", &overdue, crate::ci::now_millis() - 1_000),
        ] {
            let mut row = super::one(&fixture.entity, JOB_RUN, "gitJobRunId", job)
                .unwrap()
                .unwrap();
            row.set("statusId", super::status_value(JOB_RUN, status));
            row.set("tokenHash", s(&token::hash(token)));
            row.set("tokenExpireDate", moqui_core::user::stamp_value(expires));
            row.update(&fixture.entity).unwrap();
        }
    }
    let get = |job: &str, bearer: &str| -> u16 {
        let request = RunnerHttpRequest {
            method: "GET".into(),
            path: format!("jobs/{job}/job"),
            query: String::new(),
            authorization: Some(format!("Bearer {bearer}")),
            content_length: None,
            secure: true,
            client_ip: "10.0.0.9".into(),
        };
        let _entered = fixture.context.enter();
        let mut response = MemoryResponse::default();
        runner_http::serve(&request, &mut std::io::empty(), &mut response);
        response.status
    };
    assert_eq!(get("J1", &ended), 410, "cancelled");
    assert_eq!(get("J2", &overdue), 410, "past its time");
    assert_eq!(
        get("J1", &format!("{}{}", token::JOB_PREFIX, "ef".repeat(32))),
        401,
        "not this server's"
    );
    assert_eq!(get("J1", "mqcj_short"), 401, "malformed");
    assert!(!token::well_formed("mqcj_short", token::JOB_PREFIX));
    assert!(!token::well_formed(
        &format!("{}{}", token::JOB_PREFIX, "AB".repeat(32)),
        token::JOB_PREFIX
    ));
}

#[test]
fn a_container_runner_is_given_an_https_url_or_a_loopback_one() {
    let fixture = claims_fixture("ci-claim-url");
    let _entered = fixture.context.enter();
    let pool = |url: &str| {
        let mut pool = EntityValue::make(&fixture.entity, RUNNER_POOL).unwrap();
        pool.set("poolName", s("linux"));
        pool.set("serverUrl", s(url));
        pool
    };
    assert_eq!(
        engine::runner_server_url(&pool("https://moqui.example.com/")).unwrap(),
        "https://moqui.example.com"
    );
    assert!(engine::runner_server_url(&pool("http://127.0.0.1:8080")).is_ok());
    assert!(engine::runner_server_url(&pool("http://[::1]:8080")).is_ok());
    assert!(engine::runner_server_url(&pool("http://localhost")).is_ok());
    let refused = engine::runner_server_url(&pool("http://moqui.example.com:8080")).unwrap_err();
    assert!(
        refused.contains("git-ci server-url") && refused.contains("git-server public-url") && refused.contains("linux"),
        "{refused}"
    );
}

/// A fault while a runner is answered goes to the server's log; the runner is told that there is one.
#[test]
fn a_fault_is_answered_without_its_text() {
    let fixture = claims_fixture("ci-runner-fault");
    let job_token = format!("{}{}", token::JOB_PREFIX, "cd".repeat(32));
    let _entered = fixture.context.enter();
    {
        let _authz = fixture.context.disable_authz();
        let mut job = super::one(&fixture.entity, JOB_RUN, "gitJobRunId", "J1")
            .unwrap()
            .unwrap();
        job.set("statusId", super::status_value(JOB_RUN, "running"));
        job.set("tokenHash", s(&token::hash(&job_token)));
        job.set(
            "tokenExpireDate",
            moqui_core::user::stamp_value(crate::ci::now_millis() + 60_000),
        );
        job.set("jobSpecJson", s("no plan"));
        job.update(&fixture.entity).unwrap();
    }
    let request = RunnerHttpRequest {
        method: "GET".into(),
        path: "jobs/J1/job".into(),
        query: String::new(),
        authorization: Some(format!("Bearer {job_token}")),
        content_length: None,
        secure: true,
        client_ip: "127.0.0.1".into(),
    };
    let mut response = MemoryResponse::default();
    runner_http::serve(&request, &mut std::io::empty(), &mut response);
    assert_eq!(response.status, 500);
    let answer: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(answer["error"], "the server could not do this; its log says why");
}

/// SEC-GIT-19: a pool of registered runners that takes untrusted runs gives a job only to a runner that runs its steps
/// as another user (`ci-run poll --step-user`, `stepUser` in the claim); another is given none, told why, and the run
/// stays queued for such a runner.
#[test]
fn an_untrusted_run_goes_only_to_a_runner_that_runs_its_steps_as_another_user() {
    let fixture = claims_fixture("ci-claim-step-user");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        for (entity, key, id) in [
            (RUNNER_POOL, "runnerPoolId", "P1"),
            (PIPELINE_RUN, "pipelineRunId", "R1"),
        ] {
            let mut row = super::one(&fixture.entity, entity, key, id).unwrap().unwrap();
            row.set("trusted", s("N"));
            row.update(&fixture.entity).unwrap();
        }
    }
    let claim = |runner: &str, body: &str| -> (u16, serde_json::Value) {
        let request = RunnerHttpRequest {
            method: "POST".into(),
            path: "claim".into(),
            query: String::new(),
            authorization: Some(format!("Bearer {}", runner_token(runner))),
            content_length: Some(body.len() as u64),
            secure: true,
            client_ip: "127.0.0.1".into(),
        };
        let _entered = fixture.context.enter();
        let mut response = MemoryResponse::default();
        runner_http::serve(&request, &mut body.as_bytes(), &mut response);
        (response.status, serde_json::from_slice(&response.body).unwrap())
    };
    let (status, none) = claim("RA", "{}");
    assert_eq!(status, 200, "{none}");
    assert!(none.get("jobRunId").is_none(), "{none}");
    assert!(
        none["notice"].as_str().unwrap_or_default().contains("--step-user"),
        "{none}"
    );
    assert_eq!(
        (status_of(&fixture, "J1"), status_of(&fixture, "J2")),
        ("queued".into(), "queued".into())
    );
    let (status, given) = claim("RB", r#"{"stepUser":true}"#);
    assert_eq!(status, 200, "{given}");
    assert_eq!(given["jobRunId"], "J1", "{given}");
    assert!(given.get("notice").is_none(), "{given}");
    // a trusted pool needs no step user
    let _entered = fixture.context.enter();
    assert!(registered::needs_step_user(&fixture.entity, "P1").unwrap());
    let _authz = fixture.context.disable_authz();
    let mut pool = super::one(&fixture.entity, RUNNER_POOL, "runnerPoolId", "P1")
        .unwrap()
        .unwrap();
    pool.set("trusted", s("Y"));
    pool.update(&fixture.entity).unwrap();
    assert!(!registered::needs_step_user(&fixture.entity, "P1").unwrap());
}
