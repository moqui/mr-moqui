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

//! Who is asked for a recent sign-in, and when. The ways a person has, and what is left undone when they are refused, are the
//! tools component's `SnapshotRecentAuth.spec.js` and the framework's `RecentAuthOperations.spec.js`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};

use super::{
    assert_opened_tool, assert_recent_auth, check_job_start, recently_confirmed, require_opened_tool,
    require_recent_auth, Answered, OpenedTool, SavedSql,
};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::service::ServicePools;
use crate::web::{multipart, WebRequest};

const IMPORT: &str = "org.moqui.impl.EntityServices.import#EntityDataSnapshot";
const WRAP: &str = "moqui.tools.DatabaseLoadServices.run#LoadWrap";

fn create(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(name).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// The schedule's run of an import runs it: nobody is there to ask, though the job names a user of its own.
#[test]
fn a_scheduled_import_is_not_asked() {
    let facade = crate::testing::open();
    let ctx =
        ExecutionContextFactory::test_context_in("", ServicePools::bounded(1, 4), crate::context::framework_dir());
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    create(
        &facade,
        "moqui.service.job.ServiceJob",
        &[
            ("jobName", "NIGHTLY"),
            ("serviceName", IMPORT),
            ("cronExpression", "* * * * * *"),
            ("paused", "N"),
        ],
    );
    create(
        &facade,
        "moqui.service.job.ServiceJobParameter",
        &[
            ("jobName", "NIGHTLY"),
            ("parameterName", "zipFilename"),
            ("parameterValue", "none-such.zip"),
        ],
    );
    assert_eq!(ctx.factory().service_pools().tick().jobs_run, 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    let errors = loop {
        let runs = facade.find("moqui.service.job.ServiceJobRun").unwrap();
        let run = runs.eq("jobName", Value::string("NIGHTLY")).one().unwrap();
        let field = |name: &str| {
            run.as_ref()
                .and_then(|run| run.get(name).map(to_plain_string))
                .unwrap_or_default()
        };
        if !field("endTime").is_empty() {
            break field("errors");
        }
        assert!(Instant::now() < deadline, "the run did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    // it got as far as the file, which is not there
    assert!(errors.contains("none-such.zip"), "{errors}");
}

/// The start of a job asks by the service it runs, however that is written, and only for what imports or exports a snapshot or
/// backs up the database.
#[test]
fn a_person_is_asked_at_the_start_of_the_jobs_that_ask() {
    let ctx = ExecutionContextFactory::test_context_in("", ServicePools::idle(), crate::context::framework_dir());
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let asked = |service: &str, kind: &str| {
        let parameters = BTreeMap::from([("loadKind".to_string(), Value::string(kind))]);
        check_job_start(service, &parameters).is_err()
    };
    assert!(asked(IMPORT, ""));
    assert!(asked(&IMPORT.replace('#', "-"), ""));
    assert!(asked(&IMPORT.replace('#', ""), ""));
    assert!(asked(WRAP, "snapshot"));
    assert!(!asked(WRAP, "data"));
    assert!(asked("org.moqui.impl.EntityServices.export#EntityDataSnapshot", ""));
    assert!(asked("org.moqui.impl.ServerServices.backup#EmbeddedDatabase", ""));
    assert!(!asked("org.moqui.impl.EntityServices.get#Entity", ""));
    let _authz = ctx.disable_authz();
    assert!(!asked(IMPORT, ""), "nobody is signed in");
    let facade = ctx.factory().entity().unwrap();
    create(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", "u"), ("username", "u")],
    );
    crate::user::internal_login_user("u").unwrap();
    assert!(
        asked(IMPORT, "") && asked(WRAP, "snapshot"),
        "a person's script disabled it"
    );
    crate::user::note_recent_auth_at("u", crate::user::now_millis());
    assert!(!asked(IMPORT, ""), "who signed in a moment ago");
}

/// A component's service that asks and runs as a job is named in the conf (`recent-auth-job`): the start of its job asks.
#[test]
fn a_person_is_asked_at_the_start_of_a_job_the_conf_names() {
    let conf = r#"<moqui-conf><user-facade><authz><recent-auth-job name="app.PayServices.process#Pay"/></authz></user-facade>
        </moqui-conf>"#;
    for (conf, expected) in [(conf, true), ("", false)] {
        let ctx = ExecutionContextFactory::test_context_in(conf, ServicePools::idle(), crate::context::framework_dir());
        ctx.factory().set_entity(crate::testing::open());
        let _entered = ctx.enter();
        let asked = |service: &str| check_job_start(service, &BTreeMap::new()).is_err();
        assert_eq!(asked("app.PayServices.process#Pay"), expected);
        assert_eq!(asked("app.PayServices.process-Pay"), expected, "however it is written");
        assert!(!asked("app.PayServices.preview#Pay"));
    }
}

/// A name in the conf that is no service's holds no job, so the start says it (`moqui-host` `register_services`).
#[test]
fn a_job_name_of_the_conf_that_is_no_service_is_told() {
    let conf = r#"<moqui-conf><user-facade><authz>
        <recent-auth-job name="org.moqui.impl.BasicServices.noop"/>
        <recent-auth-job name="org.moqui.impl.BasicServices.no#Such"/>
        <recent-auth-job name="app.PayServices.proces#Pay"/></authz></user-facade></moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_in(conf, ServicePools::idle(), crate::context::framework_dir());
    let _entered = ctx.enter();
    assert_eq!(
        super::undefined_recent_auth_jobs(),
        ["org.moqui.impl.BasicServices.no#Such", "app.PayServices.proces#Pay"]
    );
}

/// A write of a job asks by what the job is and what the write makes it. A queued call's row is the framework's, written and
/// removed as its caller: it asks nobody, or it would stay and run again. (Each way of writing one: the tools component's
/// `SnapshotJobChange.spec.js`.)
#[test]
fn a_person_is_asked_at_a_write_of_a_job_that_imports_a_snapshot() {
    let ctx = ExecutionContextFactory::test_context_in("", ServicePools::idle(), crate::context::framework_dir());
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let job = "moqui.service.job.ServiceJob";
    create(&facade, job, &[("jobName", "NIGHTLY"), ("serviceName", IMPORT)]);
    create(&facade, job, &[("jobName", "WRAP"), ("serviceName", WRAP)]);
    create(&facade, job, &[("jobName", "ASYNC_QUEUE_1"), ("serviceName", IMPORT)]);
    create(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", "u"), ("username", "u")],
    );
    let asked = |job: &str, service: &str, parameter: Option<(&str, &str)>| {
        super::assert_job_change(&facade, job, service, parameter).is_err()
    };
    assert!(!asked("NIGHTLY", "", None), "nobody is signed in");
    crate::user::internal_login_user("u").unwrap();
    assert!(asked("NIGHTLY", "", None), "authorization off is no answer");
    assert!(asked("NEW", IMPORT, None) && asked("NEW", &IMPORT.replace('#', "-"), None));
    assert!(asked("NIGHTLY", "x.y#z", None), "made another service's");
    assert!(!asked("NEW", "x.y#z", None) && !asked("NEW", "", Some(("zipFilename", "a"))));
    assert!(!asked("WRAP", "", None) && !asked("WRAP", "", Some(("zipFilename", "a"))));
    assert!(asked("WRAP", "", Some(("loadKind", " snapshot"))));
    assert!(!asked("ASYNC_QUEUE_1", IMPORT, None));
    crate::user::note_recent_auth_at("u", crate::user::now_millis());
    assert!(!asked("NIGHTLY", "", None), "who signed in a moment ago");
}

/// The sign-in of an upload is as old as it was when the upload was sent, however long its body took to arrive.
#[test]
fn an_upload_is_asked_about_as_of_when_it_was_sent() {
    const MINUTE: i64 = 60_000;
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        create(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", "u"), ("username", "u")],
        );
    }
    let confirmed = |sent: i64, upload: bool, signed_in: i64| {
        let mut request = WebRequest::new("POST", "/upload");
        request.arrived_at = crate::user::now_millis() - sent * MINUTE;
        request.multipart = upload.then(|| Arc::new(multipart::Parsed::default()));
        let _web = crate::web::install(BTreeMap::new());
        crate::web::set_request(Arc::new(request), bytes::Bytes::new());
        crate::user::session::reset_session();
        crate::user::internal_login_user("u").unwrap();
        crate::user::note_recent_auth_at("u", crate::user::now_millis() - signed_in * MINUTE);
        recently_confirmed(false)
    };
    assert!(confirmed(20, true, 24), "four minutes before it was sent");
    assert!(!confirmed(20, true, 26), "six minutes before it was sent");
    assert!(confirmed(20, true, 1), "while it arrived");
    assert!(!confirmed(20, false, 24), "not an upload");
}

/// A signed-in person with a session, for a rule asked in it.
fn signed_in(ctx: &crate::context::ExecutionContext, minutes_ago: i64) {
    {
        let _authz = ctx.disable_authz();
        let facade = ctx.factory().entity().unwrap();
        if facade.find("moqui.security.UserAccount").unwrap().count().unwrap() == 0 {
            create(
                &facade,
                "moqui.security.UserAccount",
                &[("userId", "u"), ("username", "u")],
            );
        }
    }
    crate::user::session::reset_session();
    crate::user::internal_login_user("u").unwrap();
    crate::user::note_recent_auth_at("u", crate::user::now_millis() - minutes_ago * 60_000);
}

/// A tool a person works in asks when it is opened: a run later is not asked while the session lives, a run in a session
/// that never opened it is, and one tool does not open the other. (Its end after an hour with no use is not waited for.)
#[test]
fn a_tool_asks_when_it_is_opened_and_not_at_each_run() {
    let ctx = ExecutionContextFactory::test_context_in("", ServicePools::idle(), crate::context::framework_dir());
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let _web = crate::web::install(BTreeMap::new());
    let sql = OpenedTool::SqlRunner;
    signed_in(&ctx, 10);
    assert!(!require_opened_tool(sql), "a run that opened nothing");
    assert!(!sql.needs_no_sign_in());
    assert!(!sql.is_open(), "a refusal opens nothing");
    signed_in(&ctx, 1);
    assert!(
        sql.needs_no_sign_in() && !sql.is_open(),
        "asked by a page, which opens nothing"
    );
    assert!(require_opened_tool(sql));
    let half_an_hour_ago = format!("{} u", crate::user::now_millis() - 30 * 60_000);
    crate::user::set_session_attribute(crate::user::LAST_AUTH, Some(&half_an_hour_ago));
    assert!(require_opened_tool(sql), "half an hour into the work");
    assert!(!require_opened_tool(OpenedTool::Shell), "the other tool");
    crate::user::logout().unwrap();
    signed_in(&ctx, 10);
    assert!(!require_opened_tool(sql), "another session");
    let _authz = ctx.disable_authz();
    assert!(require_opened_tool(sql), "work that answers for itself");
}

/// The SQL of a saved document is read for a schedule in a sign-in that is nobody's, which is asked nothing; code is, and so is
/// the next run on the thread.
#[test]
fn a_saved_document_s_sql_asks_nobody_where_the_server_signs_in() {
    let ctx = ExecutionContextFactory::test_context_in("", ServicePools::idle(), crate::context::framework_dir());
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let _web = crate::web::install(BTreeMap::new());
    signed_in(&ctx, 10);
    {
        let _saved = SavedSql::enter();
        assert!(require_opened_tool(OpenedTool::SqlRunner));
        assert!(OpenedTool::SqlRunner.needs_no_sign_in());
        assert!(!require_opened_tool(OpenedTool::Shell), "code");
        assert!(!require_recent_auth(), "another operation");
    }
    assert!(!OpenedTool::SqlRunner.is_open(), "it opens nothing");
    assert!(assert_opened_tool(OpenedTool::SqlRunner).is_err(), "after it");
}

/// What a rule gives inside a person's request is not asked about, and only that.
#[test]
fn a_rule_s_grant_is_not_asked() {
    let ctx = ExecutionContextFactory::test_context_in("", ServicePools::idle(), crate::context::framework_dir());
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let _web = crate::web::install(BTreeMap::new());
    signed_in(&ctx, 10);
    assert!(assert_recent_auth().is_err());
    {
        let _rule = Answered::enter();
        assert!(assert_recent_auth().is_ok());
        assert!(!recently_confirmed(false), "what asks by itself still does");
    }
    assert!(assert_recent_auth().is_err(), "after it");
    signed_in(&ctx, 1);
    assert!(assert_recent_auth().is_ok(), "who signed in a moment ago");
}

/// A call the caller waits for on a worker's thread, which has no session, is answered by the caller's sign-in: refused when
/// that is old.
#[test]
fn a_waited_for_call_carries_its_caller_s_answer() {
    let ctx =
        ExecutionContextFactory::test_context_in("", ServicePools::bounded(1, 4), crate::context::framework_dir());
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    let _web = crate::web::install(BTreeMap::new());
    let confirmed_there = || {
        let name = "org.moqui.sso.RecentAuthServices.require#RecentAuth";
        let out = ctx.factory().service_pools().call_future(name, &BTreeMap::new());
        out.unwrap().get("recent").cloned()
    };
    signed_in(&ctx, 10);
    assert_eq!(confirmed_there(), Some(Value::Bool(false)));
    signed_in(&ctx, 1);
    assert_eq!(confirmed_there(), Some(Value::Bool(true)));
}
