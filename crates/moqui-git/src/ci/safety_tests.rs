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

//! The engine's rules of who runs what (docs/interfaces/Pipelines.md): the runner pools are an operator's, a pool of
//! registered runners is one owner's with tokens that expire and runners that are revoked, a shared pool takes no job
//! of an owner with its own, a refused or never approved run is not run again, what a repository keeps is capped, and
//! a host's errors do not erase the caller's.

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityValue;
use moqui_lib::object::{to_plain_string, Value};

use super::artifact::{self, Kind, Upload};
use super::{engine, registered, token, JOB_RUN, PIPELINE_RUN, RUNNER, RUNNER_POOL};
use crate::server::hosting_tests::{call, grant_entities, ok};
use crate::server::tests::{create, fixture_with, Fixture, READER, WRITER};

const SERVICES: &str = "org.moqui.git.GitCiServices";

/// The word of a run's, job's, deployment's, step's or runner's status.
fn word(row: &moqui_core::entity::EntityValue) -> String {
    crate::ci::word_of(row).unwrap_or_default()
}

fn s(text: &str) -> Value {
    Value::string(text)
}

fn row(fixture: &Fixture, entity: &str, fields: &[(&str, Value)]) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut row = EntityValue::make(&fixture.entity, entity).unwrap();
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.create(&fixture.entity).unwrap();
}

fn one(fixture: &Fixture, entity: &str, key: &str, id: &str) -> EntityValue {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    super::one(&fixture.entity, entity, key, id).unwrap().unwrap()
}

fn text(row: &EntityValue, name: &str) -> String {
    super::field(row, name).unwrap_or_default()
}

/// The writer as an operator of the pools (`GIT_CI_ADMIN`); the reader not.
fn operator_fixture(name: &str, conf: &str) -> Fixture {
    let fixture = fixture_with(name, moqui_core::context::framework_dir(), conf);
    grant_entities(&fixture);
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    create(
        &fixture.entity,
        "moqui.security.UserPermission",
        &[("userPermissionId", super::service::OPERATOR_PERMISSION)],
    );
    let mut grant = EntityValue::make(&fixture.entity, "moqui.security.UserGroupPermission").unwrap();
    grant.set("userGroupId", s("GIT_WRITERS"));
    grant.set("userPermissionId", s(super::service::OPERATOR_PERMISSION));
    grant.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    grant.create(&fixture.entity).unwrap();
    drop(_authz);
    drop(_entered);
    fixture
}

#[test]
fn the_pools_are_an_operators_and_a_registered_pool_is_one_owners() {
    let fixture = operator_fixture(
        "ci-safety-pools",
        r#"<git-ci run-check-service="org.example.check#Run"/>"#,
    );
    let store = format!("{SERVICES}.store#RunnerPool");
    let registered = |id: &str| {
        vec![
            ("runnerPoolId", s(id)),
            ("poolName", s("mac")),
            ("poolKind", s("registered")),
        ]
    };
    // not an operator: none of the pool services
    for (service, parameters) in [
        ("store#RunnerPool", registered("P1")),
        ("find#RunnerPools", vec![]),
        ("delete#RunnerPool", vec![("runnerPoolId", s("P1"))]),
        ("create#RunnerPoolToken", vec![("runnerPoolId", s("P1"))]),
        ("revoke#Runner", vec![("runnerId", s("R1"))]),
    ] {
        let (_, errors) = call(&fixture, READER, &format!("{SERVICES}.{service}"), &parameters);
        assert!(errors.contains("is an operator's"), "{service}: {errors}");
    }
    // on a server with tenants (a run check) a pool of registered runners has an owner
    let (_, errors) = call(&fixture, WRITER, &store, &registered("P1"));
    assert!(errors.contains("needs an ownerId"), "{errors}");
    let mut owned = registered("P1");
    owned.push(("ownerId", s("acme")));
    ok(&fixture, WRITER, &store, &owned);
    // never the host's network, another container's or a namespace by path
    for rule in ["host", "container:db", "ns:/proc/1/ns/net"] {
        let mut escaping = owned.clone();
        escaping.push(("egressRule", s(rule)));
        let (_, errors) = call(&fixture, WRITER, &store, &escaping);
        assert!(
            errors.contains("is not bridge, none or the name of a network of the host"),
            "{rule}: {errors}"
        );
    }

    // a pool token expires; a new one with revokeRunners revokes the runners the old one registered
    let made = ok(
        &fixture,
        WRITER,
        &format!("{SERVICES}.create#RunnerPoolToken"),
        &[("runnerPoolId", s("P1")), ("validDays", Value::I64(2))],
    );
    let pool_token = to_plain_string(&made["token"]);
    let entity = fixture.entity.clone();
    let registered_runner = {
        let _entered = fixture.context.enter();
        assert_eq!(token::pool_of(&entity, &pool_token).unwrap().as_deref(), Some("P1"));
        // a pool with disabled Y registers nothing; empty again (the default) is enabled
        let _authz = fixture.context.disable_authz();
        let mut pool = super::one(&entity, RUNNER_POOL, "runnerPoolId", "P1").unwrap().unwrap();
        pool.set("disabled", s("Y"));
        pool.update(&entity).unwrap();
        assert_eq!(token::pool_of(&entity, &pool_token).unwrap(), None, "disabled");
        pool.set("disabled", Value::Null);
        pool.update(&entity).unwrap();
        drop(_authz);
        assert_eq!(token::pool_of(&entity, &pool_token).unwrap().as_deref(), Some("P1"));
        registered::register(&entity, &pool_token, "mini", None)
            .unwrap()
            .unwrap()
    };
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut pool = super::one(&entity, RUNNER_POOL, "runnerPoolId", "P1").unwrap().unwrap();
        pool.set(
            "registrationTokenExpireDate",
            moqui_core::user::stamp_value(super::now_millis() - 1),
        );
        pool.update(&entity).unwrap();
        assert_eq!(token::pool_of(&entity, &pool_token).unwrap(), None, "expired");
        assert!(token::runner_of(&entity, &registered_runner.1).unwrap().is_some());
    }
    ok(
        &fixture,
        WRITER,
        &format!("{SERVICES}.create#RunnerPoolToken"),
        &[("runnerPoolId", s("P1")), ("revokeRunners", Value::Bool(true))],
    );
    let _entered = fixture.context.enter();
    assert_eq!(
        token::runner_of(&entity, &registered_runner.1).unwrap(),
        None,
        "revoked"
    );
    assert_eq!(
        word(&one(&fixture, RUNNER, "runnerId", &registered_runner.0)),
        "revoked"
    );
}

/// A run with one queued job `J1` in pool name `mac`, owned by `owner`.
fn queued_run(fixture: &Fixture, owner: Option<&str>) {
    let mut run = vec![
        ("pipelineRunId", s("R1")),
        ("repositoryId", s("app")),
        ("statusId", s("GciQueued")),
        ("trusted", s("Y")),
        ("commitId", s("0123456789012345678901234567890123456789")),
    ];
    if let Some(owner) = owner {
        run.push(("ownerId", s(owner)));
    }
    row(fixture, PIPELINE_RUN, &run);
    row(
        fixture,
        JOB_RUN,
        &[
            ("gitJobRunId", s("J1")),
            ("pipelineRunId", s("R1")),
            ("repositoryId", s("app")),
            ("jobName", s("build")),
            ("poolName", s("mac")),
            ("image", s("macos")),
            ("statusId", s("GciQueued")),
            ("queuedDate", moqui_core::user::now_value()),
            ("attempt", Value::I64(1)),
        ],
    );
}

fn runner(fixture: &Fixture, runner_id: &str, pool: &str) -> String {
    let runner_token = format!("{}{}", token::RUNNER_PREFIX, runner_id.to_lowercase().repeat(32));
    row(
        fixture,
        RUNNER,
        &[
            ("runnerId", s(runner_id)),
            ("runnerPoolId", s(pool)),
            ("tokenHash", s(&token::hash(&runner_token))),
            ("statusCode", s("active")),
        ],
    );
    runner_token
}

fn registered_pool(fixture: &Fixture, id: &str, owner: Option<&str>) {
    let mut pool = vec![
        ("runnerPoolId", s(id)),
        ("poolName", s("mac")),
        ("poolKind", s("registered")),
        ("trusted", s("Y")),
        ("maxConcurrent", Value::I64(2)),
        ("allowedImages", s("*")),
    ];
    if let Some(owner) = owner {
        pool.push(("ownerId", s(owner)));
    }
    row(fixture, RUNNER_POOL, &pool);
}

#[test]
fn a_shared_pool_takes_no_job_of_an_owner_with_its_own_and_a_revoked_runner_loses_its_job() {
    let fixture = operator_fixture("ci-safety-owner", "");
    registered_pool(&fixture, "SHARED", None);
    registered_pool(&fixture, "OWN", Some("acme"));
    queued_run(&fixture, Some("acme"));
    let shared = runner(&fixture, "RS", "SHARED");
    let own = runner(&fixture, "RO", "OWN");
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    assert_eq!(
        registered::claim(&entity, &shared, false).unwrap(),
        None,
        "the owner has its own pool"
    );
    let claimed = registered::claim(&entity, &own, false)
        .unwrap()
        .expect("its own pool's runner");
    assert_eq!(claimed.job_run_id, "J1");
    // revoked: its token is refused and its job ends
    assert!(registered::revoke(&entity, "RO").unwrap());
    assert!(registered::claim(&entity, &own, false).is_err());
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    assert_eq!(
        (word(&job), text(&job, "statusMessage")),
        ("error".into(), "The runner was revoked".into())
    );
}

#[test]
fn a_refused_or_never_approved_run_is_not_run_again() {
    let fixture = operator_fixture("ci-safety-retry", "");
    registered_pool(&fixture, "OWN", None);
    queued_run(&fixture, None);
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    job.set("statusId", s("GciError"));
    job.set("runnerPoolId", s("OWN"));
    job.update(&entity).unwrap();
    for (state, refusal) in [("refused", "was refused"), ("waiting", "never approved")] {
        let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
            .unwrap()
            .unwrap();
        run.set("statusId", s("GciError"));
        run.set("approvalState", s(state));
        run.update(&entity).unwrap();
        let refused = engine::retry_job(&entity, "J1").unwrap_err();
        assert!(refused.message().contains(refusal), "{refused}");
        let run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
            .unwrap()
            .unwrap();
        assert!(super::queue::check_again(&fixture.entity, &run)
            .unwrap_err()
            .contains(refusal));
    }
    // one that was allowed runs again, in the pool the attempt ran in
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("approvalState", s("none"));
    run.update(&entity).unwrap();
    assert!(super::queue::check_again(&fixture.entity, &run).is_ok());
    let next = engine::retry_job(&entity, "J1").unwrap();
    let next = super::one(&entity, JOB_RUN, "gitJobRunId", &next).unwrap().unwrap();
    assert_eq!(
        (word(&next), text(&next, "runnerPoolId")),
        ("queued".into(), "OWN".into())
    );
}

#[test]
fn what_a_repository_keeps_is_capped_and_its_caches_count() {
    let fixture = operator_fixture(
        "ci-safety-quota",
        r#"<git-ci max-repository-upload-bytes="100" max-artifacts="4"/>"#,
    );
    queued_run(&fixture, Some("acme"));
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("protectedRef", s("Y"));
    run.update(&entity).unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = |kind: Kind, name: &str, bytes: &[u8]| {
        let key = format!("key-{name}");
        let upload = Upload {
            kind,
            name,
            path: None,
            cache_key: (kind == Kind::Cache).then_some(key.as_str()),
            retention_days: None,
            size: Some(bytes.len() as u64),
        };
        artifact::store(&entity, &run, &job, &upload, &mut &bytes[..])
    };
    upload(Kind::Artifact, "a", &[1u8; 60]).unwrap();
    upload(Kind::Cache, "c", &[2u8; 30]).unwrap();
    // SEC-GIT-90: a cache is evicted to make room, least recently used first; an artifact never is, so what is left
    // (40 bytes) cuts a larger upload there and it is refused as the quota's
    let refused = upload(Kind::Artifact, "b", &[3u8; 50]).unwrap_err();
    assert!(refused.message().starts_with("GitCiStorageQuota: "), "{refused}");
    let usage = super::artifact::stored_by_kind(&entity, "repositoryId", "app").unwrap();
    assert_eq!(usage, (60, 0), "the cache was evicted");
    assert_eq!(super::artifact::stored_bytes(&entity, "ownerId", "acme").unwrap(), 60);
    upload(Kind::Report, "r", &[4u8; 10]).unwrap();
    let refused = upload(Kind::Report, "r2", &[5u8; 31]).unwrap_err();
    assert!(refused.message().contains("GitCiStorageQuota"), "{refused}");
    // every upload of a job counts toward max-artifacts, its cache too
    for id in ["A-OTHER", "A-OTHER-2"] {
        let mut capped = EntityValue::make(&entity, "moqui.resource.GitRunArtifact").unwrap();
        capped.set("gitRunArtifactId", s(id));
        capped.set("repositoryId", s("elsewhere"));
        capped.set("gitJobRunId", s("J1"));
        capped.set("sizeBytes", Value::I64(0));
        capped.create(&entity).unwrap();
    }
    let refused = upload(Kind::Cache, "c2", &[6u8; 1]).unwrap_err();
    assert!(
        refused.message().contains("at most 4 artifacts, reports and caches"),
        "{refused}"
    );
}

/// An upload body that, as it is read, has another upload of the job stored beside it: what a second upload sent at
/// once does.
struct Beside<'a> {
    entity: &'a moqui_core::entity::EntityFacade,
    body: &'a [u8],
    stored: bool,
}

impl std::io::Read for Beside<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.stored {
            self.stored = true;
            let mut beside = EntityValue::make(self.entity, "moqui.resource.GitRunArtifact").unwrap();
            beside.set("gitRunArtifactId", s("A-BESIDE"));
            beside.set("repositoryId", s("app"));
            beside.set("gitJobRunId", s("J1"));
            beside.set("sizeBytes", Value::I64(0));
            beside.create(self.entity).unwrap();
        }
        std::io::Read::read(&mut self.body, buf)
    }
}

/// SEC-GIT-90: a job's uploads are counted again once one is stored, so of two sent at once with room for one, the one
/// that went past `max-artifacts` is taken back.
#[test]
fn a_jobs_uploads_are_counted_again_once_one_is_stored() {
    let fixture = operator_fixture("ci-safety-recount", r#"<git-ci max-artifacts="1"/>"#);
    queued_run(&fixture, Some("acme"));
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = Upload {
        kind: Kind::Artifact,
        name: "a",
        path: None,
        cache_key: None,
        retention_days: None,
        size: None,
    };
    let mut body = Beside {
        entity: &entity,
        body: b"the artifact",
        stored: false,
    };
    let refused = artifact::store(&entity, &run, &job, &upload, &mut body).unwrap_err();
    assert!(refused.message().contains("at most 1 artifacts"), "{refused}");
    let kept: Vec<String> = entity
        .find("moqui.resource.GitRunArtifact")
        .unwrap()
        .eq("gitJobRunId", s("J1"))
        .list()
        .unwrap()
        .iter()
        .map(|row| text(row, "gitRunArtifactId"))
        .collect();
    assert_eq!(kept, ["A-BESIDE"], "the one past the count was taken back");
}

/// SEC-GIT-90: an untrusted run's upload evicts no trusted cache, and a trusted upload of no said size evicts caches
/// for the bytes it stored, not for its kind's whole limit.
#[test]
fn only_a_trusted_upload_evicts_caches_and_by_what_it_stored() {
    let fixture = operator_fixture(
        "ci-safety-evict",
        r#"<git-ci max-repository-upload-bytes="100" max-untrusted-run-upload-bytes="0"/>"#,
    );
    queued_run(&fixture, Some("acme"));
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("trusted", s("Y"));
    run.update(&entity).unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = |run: &EntityValue, kind: Kind, name: &str, bytes: &[u8], size: Option<u64>| {
        let key = format!("key-{name}");
        let upload = Upload {
            kind,
            name,
            path: None,
            cache_key: (kind == Kind::Cache).then_some(key.as_str()),
            retention_days: None,
            size,
        };
        artifact::store(&entity, run, &job, &upload, &mut &bytes[..])
    };
    upload(&run, Kind::Cache, "c", &[1u8; 30], None).unwrap();
    upload(&run, Kind::Cache, "d", &[2u8; 30], None).unwrap();
    let usage = || super::artifact::stored_by_kind(&entity, "repositoryId", "app").unwrap();
    assert_eq!(usage(), (0, 60));
    // an untrusted run's upload: the trusted caches stay, and what is left cuts it
    let mut untrusted = run.clone();
    untrusted.set("trusted", s("N"));
    let refused = upload(&untrusted, Kind::Artifact, "u", &[3u8; 50], Some(50)).unwrap_err();
    assert!(refused.message().starts_with("GitCiStorageQuota: "), "{refused}");
    assert_eq!(usage(), (0, 60), "no cache evicted for an untrusted upload");
    // a trusted upload of no said size: stored, then one cache (the least recently used) evicted for its 50 bytes
    upload(&run, Kind::Artifact, "a", &[4u8; 50], None).unwrap();
    assert_eq!(usage(), (50, 30), "one cache, not every one");
}

/// SEC-GIT-90: an untrusted run keeps at most `git-ci` `max-untrusted-run-upload-bytes` over all its jobs, below the
/// repository's cap, which has a default now.
#[test]
fn an_untrusted_run_keeps_less_than_the_repository_may() {
    let fixture = operator_fixture(
        "ci-safety-untrusted-quota",
        r#"<git-ci max-untrusted-run-upload-bytes="50"/>"#,
    );
    queued_run(&fixture, Some("acme"));
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("trusted", s("N"));
    run.update(&entity).unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = |run: &EntityValue, name: &str, bytes: &[u8]| {
        let upload = Upload {
            kind: Kind::Artifact,
            name,
            path: None,
            cache_key: None,
            retention_days: None,
            size: None,
        };
        artifact::store(&entity, run, &job, &upload, &mut &bytes[..])
    };
    upload(&run, "a", &[1u8; 40]).unwrap();
    let refused = upload(&run, "b", &[2u8; 20]).unwrap_err();
    assert!(
        refused
            .message()
            .starts_with("GitCiStorageQuota: the untrusted run keeps"),
        "{refused}"
    );
    assert_eq!(
        super::artifact::stored_bytes(&entity, "pipelineRunId", "R1").unwrap(),
        40
    );
    // a trusted run of the repository is held only to the repository's cap
    run.set("trusted", s("Y"));
    run.update(&entity).unwrap();
    upload(&run, "c", &[3u8; 20]).unwrap();
}

#[test]
fn a_hosts_errors_are_its_answer_and_the_callers_earlier_ones_stay() {
    let fixture = operator_fixture("ci-safety-errors", "");
    let _entered = fixture.context.enter();
    ExecutionContext::with_current(|ec| ec.message().add_error("the caller's own".to_string()));
    let answered: Result<(), moqui_core::context::Error> = super::with_errors_taken(|| {
        ExecutionContext::with_current(|ec| ec.message().add_error("the host's".to_string()));
        Ok(())
    });
    assert_eq!(answered.unwrap_err().message(), "the host's");
    let left = ExecutionContext::with_current(|ec| ec.message().errors_text()).unwrap();
    assert_eq!(left, ["the caller's own"]);
}

#[test]
fn a_schedule_runs_at_most_once_in_its_minimum_interval() {
    let fixture = operator_fixture(
        "ci-safety-schedule",
        r#"<git-ci enabled="true" schedule-min-minutes="15"/>"#,
    );
    let now = super::now_millis();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let checked = |minutes_ago: i64| -> bool {
        let entity = fixture.entity.clone();
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        entity.find(super::queue::SCHEDULE).unwrap().delete_all().unwrap();
        let last = now - minutes_ago * 60_000;
        let mut schedule = EntityValue::make(&entity, super::queue::SCHEDULE).unwrap();
        schedule.set("repositoryId", s("nosuch"));
        schedule.set("pipelineName", s("nightly"));
        // a cron of every second: due at once, by the cron alone
        schedule.set("cron", s("* * * * * ?"));
        schedule.set("refName", s("refs/heads/main"));
        schedule.set("lastCheckDate", moqui_core::user::stamp_value(last));
        schedule.create(&entity).unwrap();
        super::queue::queue_due(&provider, &entity, now).unwrap();
        let schedule = super::one(&entity, super::queue::SCHEDULE, "repositoryId", "nosuch")
            .unwrap()
            .unwrap();
        super::millis(&schedule, "lastCheckDate") != Some(last)
    };
    assert!(!checked(5), "five minutes after its last run: not yet");
    assert!(checked(16), "past its fifteen minutes: due");
}

/// A pool token with no expiry (made before tokens expired) registers nothing; a runner in a pool with no owner on a
/// server with a run check gets no job; a retry twice makes one attempt; a runner left reserved for a job it is not
/// running (a claim that failed between the reservation and the job's claim) is freed at its next claim; and a job of
/// a run that ended is given to no runner.
#[test]
fn old_tokens_ownerless_pools_double_retries_and_ended_runs_get_nothing() {
    let fixture = operator_fixture(
        "ci-safety-claims",
        r#"<git-ci run-check-service="org.example.check#Run"/>"#,
    );
    registered_pool(&fixture, "SHARED", None);
    registered_pool(&fixture, "OWN", Some("acme"));
    queued_run(&fixture, Some("acme"));
    let shared = runner(&fixture, "RS", "SHARED");
    let own = runner(&fixture, "RO", "OWN");
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    // a token with no expiry date
    let pool_token = format!("{}{}", token::POOL_PREFIX, "ab".repeat(32));
    let mut pool = super::one(&entity, RUNNER_POOL, "runnerPoolId", "OWN")
        .unwrap()
        .unwrap();
    pool.set("registrationTokenHash", s(&token::hash(&pool_token)));
    pool.update(&entity).unwrap();
    assert_eq!(
        token::pool_of(&entity, &pool_token).unwrap(),
        None,
        "no expiry is expired"
    );
    // an ownerless pool of registered runners on a server with tenants
    let refused = registered::claim(&entity, &shared, false).unwrap_err();
    assert!(refused.message().contains("has no ownerId"), "{refused}");
    // the run ended (cancelled as the claim read its jobs): its job goes to no runner
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("statusId", s("GciCancelled"));
    run.update(&entity).unwrap();
    assert_eq!(registered::claim(&entity, &own, false).unwrap(), None);
    run.set("statusId", s("GciQueued"));
    run.update(&entity).unwrap();
    // a runner left reserved for a job it never ran (still queued: the claim failed after the reservation) is freed
    // under the pool's lease, where no claim of it is in progress, and gets a job
    let mut taken = super::one(&entity, RUNNER, "runnerId", "RO").unwrap().unwrap();
    taken.set("currentJobRunId", s("J-ELSEWHERE"));
    taken.update(&entity).unwrap();
    row(
        &fixture,
        JOB_RUN,
        &[
            ("gitJobRunId", s("J-ELSEWHERE")),
            ("pipelineRunId", s("R-OTHER")),
            ("statusId", s("GciQueued")),
        ],
    );
    let claimed = registered::claim(&entity, &own, false)
        .unwrap()
        .expect("freed and given a job");
    assert_eq!(claimed.job_run_id, "J1");
    assert_eq!(text(&one(&fixture, RUNNER, "runnerId", "RO"), "currentJobRunId"), "J1");

    // a retry twice: one attempt
    assert!(engine::finish_job(&entity, "J1", &engine::Outcome::error("failed".to_string())).unwrap());
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("statusId", s("GciError"));
    run.update(&entity).unwrap();
    engine::retry_job(&entity, "J1").unwrap();
    let again = engine::retry_job(&entity, "J1").unwrap_err();
    assert!(again.message().contains("was already run again"), "{again}");
    let attempts = entity
        .find(JOB_RUN)
        .unwrap()
        .eq("pipelineRunId", s("R1"))
        .count()
        .unwrap();
    assert_eq!(attempts, 2, "the first and one retry");
}

/// A cache written by a job that was given secrets (an environment whose allowedRefs names an unprotected branch) is of
/// the protected class, which no untrusted run reads.
#[test]
fn a_cache_of_a_job_given_secrets_is_protected() {
    let fixture = operator_fixture("ci-safety-cache-class", "");
    queued_run(&fixture, None);
    row(
        &fixture,
        super::CI_ENVIRONMENT,
        &[
            ("gitCiEnvironmentId", s("E1")),
            ("repositoryId", s("app")),
            ("name", s("staging")),
            ("allowedRefs", s("feature-*")),
        ],
    );
    row(
        &fixture,
        super::CI_SECRET,
        &[
            ("secretId", s("S1")),
            ("repositoryId", s("app")),
            ("name", s("DEPLOY_KEY")),
            ("secretValue", s("k")),
            ("scope", s("environment")),
            ("gitCiEnvironmentId", s("E1")),
        ],
    );
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("refName", s("refs/heads/feature-x"));
    run.set("event", s("push"));
    run.update(&entity).unwrap();
    let mut job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    job.set(
        "jobSpecJson",
        s(r#"{"environment":"staging","secrets":[{"name":"DEPLOY_KEY","env":"DEPLOY_KEY"}]}"#),
    );
    job.update(&entity).unwrap();
    let upload = Upload {
        kind: Kind::Cache,
        name: "deps",
        path: None,
        cache_key: Some("deps-1"),
        retention_days: None,
        size: None,
    };
    let id = artifact::store(&entity, &run, &job, &upload, &mut &b"cached"[..])
        .unwrap()
        .expect("stored");
    let stored = super::one(&entity, super::RUN_ARTIFACT, "gitRunArtifactId", &id)
        .unwrap()
        .unwrap();
    // it may hold secrets, and no protected run wrote it: the branch's own runs read it
    assert_eq!(
        (text(&stored, "protectedRef"), text(&stored, "mayHoldSecrets")),
        ("N".into(), "Y".into())
    );
    let found = |run: &EntityValue| {
        artifact::find_cache(&entity, run, "deps-1")
            .unwrap()
            .map(|row| text(&row, "gitRunArtifactId"))
    };
    assert_eq!(found(&run), Some(id));
    let mut untrusted = run.clone();
    untrusted.set("trusted", s("N"));
    assert_eq!(found(&untrusted), None);
    // a protected run writes one of its own under the key, and reads that
    let mut protected = run.clone();
    protected.set("protectedRef", s("Y"));
    protected.set("refName", s("refs/heads/main"));
    let own = artifact::store(&entity, &protected, &job, &upload, &mut &b"its own"[..])
        .unwrap()
        .expect("stored beside the branch's");
    assert_eq!(found(&protected), Some(own));
}

/// A cache stored before there were two marks is read by no run, and the next one under the key is stored beside it. A
/// job noted to have had secrets, its own or those of a cache it restored, stores its caches marked so, and a branch's run
/// takes one marked to hold none first.
#[test]
fn a_cache_is_read_by_its_marks_and_marked_by_what_its_job_had() {
    let fixture = operator_fixture("ci-cache-unmarked", "");
    queued_run(&fixture, None);
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let mut run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    run.set("refName", s("refs/heads/feature-x"));
    run.set("event", s("push"));
    run.update(&entity).unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = Upload {
        kind: Kind::Cache,
        name: "deps",
        path: None,
        cache_key: Some("deps-1"),
        retention_days: None,
        size: None,
    };
    let store = |run: &EntityValue| {
        artifact::store(&entity, run, &job, &upload, &mut &b"cached"[..])
            .unwrap()
            .expect("stored")
    };
    let mut protected = run.clone();
    protected.set("protectedRef", s("Y"));
    let mut untrusted = run.clone();
    untrusted.set("trusted", s("N"));
    let found = |run: &EntityValue| {
        artifact::find_cache(&entity, run, "deps-1")
            .unwrap()
            .map(|row| text(&row, "gitRunArtifactId"))
    };
    let earlier = store(&protected);
    let mut row = super::one(&entity, super::RUN_ARTIFACT, "gitRunArtifactId", &earlier)
        .unwrap()
        .unwrap();
    row.set("mayHoldSecrets", Value::Null);
    row.update(&entity).unwrap();
    assert_eq!(found(&run), None);
    assert_eq!(found(&untrusted), None);
    assert_eq!(found(&protected), None);
    let own = store(&protected);
    assert_eq!(found(&protected), Some(own));
    let branch = store(&run);
    assert_eq!(found(&untrusted), Some(branch.clone()));
    assert_eq!(found(&run), Some(branch.clone()));
    artifact::note_secrets(&entity, &job).unwrap();
    let marked = store(&run);
    let row = super::one(&entity, super::RUN_ARTIFACT, "gitRunArtifactId", &marked)
        .unwrap()
        .unwrap();
    assert_eq!(
        (text(&row, "protectedRef"), text(&row, "mayHoldSecrets")),
        ("N".into(), "Y".into())
    );
    assert_eq!(found(&run), Some(branch));
}

/// A job's artifact, which people download, is scanned for malware before a row names it; a cache, which goes back only to
/// jobs, is not.
#[test]
fn an_artifact_the_malware_scan_refuses_is_not_kept() {
    let scanner = moqui_core::resource::malware::stand_in::StandIn::start().unwrap();
    let fixture = operator_fixture(
        "ci-safety-scan",
        &format!(
            r#"<resource-facade><malware-scan address="{}"/></resource-facade>"#,
            scanner.address()
        ),
    );
    queued_run(&fixture, Some("acme"));
    let entity = fixture.entity.clone();
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let run = super::one(&entity, PIPELINE_RUN, "pipelineRunId", "R1")
        .unwrap()
        .unwrap();
    let job = super::one(&entity, JOB_RUN, "gitJobRunId", "J1").unwrap().unwrap();
    let upload = |kind: Kind, name: &str, content: &str| {
        let upload = Upload {
            kind,
            name,
            path: None,
            cache_key: None,
            retention_days: None,
            size: None,
        };
        artifact::store(&entity, &run, &job, &upload, &mut content.as_bytes())
    };
    let bad = moqui_core::resource::malware::stand_in::eicar();
    for kind in [Kind::Artifact, Kind::Report] {
        let refused = upload(kind, "bad", &bad).unwrap_err();
        assert!(refused.message().contains("the check for malware"), "{refused}");
    }
    assert_eq!(
        super::artifact::stored_bytes(&entity, "repositoryId", "app").unwrap(),
        0
    );
    scanner.stop(true);
    let refused = upload(Kind::Artifact, "good", "good").unwrap_err();
    assert!(refused.retry_after().is_some(), "{refused}");
    scanner.stop(false);
    upload(Kind::Artifact, "good", "good").unwrap();
    assert_eq!(
        super::artifact::stored_bytes(&entity, "repositoryId", "app").unwrap(),
        4
    );
}
