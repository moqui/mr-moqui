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

//! Who is asked for a recent sign-in where a snapshot's import starts. The ways a person has, and what is left undone when
//! they are refused, are the tools component's `SnapshotRecentAuth.spec.js`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};

use super::{check_job_start, recently_confirmed};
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

/// The start of a job asks by the service it runs, however that is written, and only for what imports a snapshot.
#[test]
fn a_person_is_asked_at_the_start_of_the_jobs_that_import_a_snapshot() {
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
    assert!(!asked("org.moqui.impl.EntityServices.export#EntityDataSnapshot", ""));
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
