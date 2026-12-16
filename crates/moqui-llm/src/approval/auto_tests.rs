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
//! Auto-approve ([`super::auto`], docs/ai/Assist.md) against the scripted fake provider on the in-memory database: who
//! may work in it, what the classifier is shown, what each answer of it comes to, and when it ends.

use std::sync::Arc;

use moqui_lib::object::Value;

use super::mode::{self, Mode};
use super::plan_tests::{USER, WAIT};
use super::*;
use crate::provider::fake;
use crate::run::{StartRequest, CONVERSATION, RUN};
use crate::tools::tests::TEST_CAP;

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    /// The endpoint of the agent's model, and that of the classifier's.
    endpoint: String,
    judge: String,
}

/// A server with Auto-approve as `setting` has it: `assist` has the mode, `helper` has Plan alone.
fn bed(name: &str, setting: &str) -> Bed {
    let endpoint = format!("auto-{name}");
    let judge = format!("auto-{name}-judge");
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/><endpoint id="{judge}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <model id="{judge}" endpoint="{judge}" name="fake-judge" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
            <bind feature="auto-approve" model="{judge}" reasoning="low"/>
            <auto-approve {setting}/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    fake::clear(&judge);
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER), ("userFullName", "Auto Tester")],
    );
    crate::run::grant_agent_use(&facade, USER);
    for (id, modes) in [("assist", "manual,plan,auto"), ("helper", "manual,plan")] {
        row(
            &facade,
            "moqui.agent.AgentDefinition",
            &[
                ("agentId", id),
                ("agentName", id),
                ("featureId", "assist"),
                ("surfaces", "drawer,chat"),
                ("modes", modes),
            ],
        );
    }
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
        judge,
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

fn message(conversation: Option<&str>, text: &str, mode: Option<Mode>) -> StartRequest {
    StartRequest {
        user_id: USER.to_string(),
        conversation_id: conversation.map(str::to_string),
        text: text.to_string(),
        extra_caps: vec![TEST_CAP.to_string()],
        mode,
        ..StartRequest::default()
    }
}

/// A drawer message in Auto, or in the conversation's mode, answered by `replies`: its run settled.
fn say(
    bed: &Bed,
    conversation: Option<&str>,
    text: &str,
    mode: Option<Mode>,
    replies: Vec<fake::Reply>,
) -> run::RunRow {
    fake::script(&bed.endpoint, replies);
    let started = run::start_run(&bed.factory, &message(conversation, text, mode)).unwrap();
    run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    run::load_run(&bed.facade, &started.run_id).unwrap().unwrap()
}

fn set(bed: &Bed, entity: &str, key: (&str, &str), field: &str, value: &str) {
    bed.facade
        .find(entity)
        .unwrap()
        .eq(key.0, Value::string(key.1))
        .disable_authz()
        .update_all([(field.to_string(), Value::string(value))])
        .unwrap();
}

/// Auto works only on a row whose own surface is the drawer's or the terminal's, for an agent that has it now, on a
/// server that has it on: a mode written on any other row, as an Agent Code thread's is, works in Manual.
#[test]
fn a_stored_auto_works_only_where_it_is_allowed() {
    let bed = bed("where", r#"enabled="true""#);
    let _entered = bed.ctx.enter();
    let run = say(&bed, None, "Hello", Some(Mode::Auto), vec![fake::Reply::text("Hi.")]);
    let now = || mode::of_run(&bed.facade, &run::load_run(&bed.facade, &run.run_id).unwrap().unwrap()).unwrap();
    assert_eq!((run.mode, now()), (Mode::Auto, Mode::Auto));
    let conversation = ("conversationId", run.conversation_id.as_str());
    for (surface, expected) in [
        ("AgsfTui", Mode::Auto),
        ("AgsfCode", Mode::Manual),
        ("AgsfChat", Mode::Manual),
        ("AgsfJob", Mode::Manual),
        ("", Mode::Manual),
        ("AgsfDrawer", Mode::Auto),
    ] {
        set(&bed, CONVERSATION, conversation, "surfaceEnumId", surface);
        assert_eq!(now(), expected, "{surface:?}");
    }
    set(&bed, CONVERSATION, conversation, "agentId", "helper");
    assert_eq!(now(), Mode::Manual, "its agent has no such mode");
    set(&bed, CONVERSATION, conversation, "agentId", "assist");
    // a worker's run is no wider than its manager's, nor than its own
    set(&bed, RUN, ("runId", &run.run_id), "parentRunId", "gone");
    set(&bed, RUN, ("runId", &run.run_id), "runtimeModeEnumId", "AgrmApproval");
    assert_eq!(now(), Mode::Manual);

    let off = self::bed("off", r#"enabled="false""#);
    let _entered = off.ctx.enter();
    let run = say(&off, None, "Hello", Some(Mode::Auto), vec![fake::Reply::text("Hi.")]);
    assert_eq!(run.mode, Mode::Manual, "the server has it off");
}

/// A message from a page that shows another mode than the conversation's is not taken, either way round.
#[test]
fn a_page_that_shows_another_mode_sends_nothing() {
    let bed = bed("stale", r#"enabled="true""#);
    let _entered = bed.ctx.enter();
    let run = say(&bed, None, "Hello", Some(Mode::Auto), vec![fake::Reply::text("Hi.")]);
    let shows = |mode: Mode| {
        let request = StartRequest {
            shown_mode: Some(mode),
            ..message(Some(&run.conversation_id), "Again", None)
        };
        run::start_run(&bed.factory, &request)
    };
    let refused = shows(Mode::Manual).unwrap_err().to_string();
    assert!(refused.contains("is in auto mode now"), "{refused}");
    run::in_tx(&bed.facade, || {
        mode::choose(&bed.facade, &run.conversation_id, Mode::Manual)
    })
    .unwrap();
    assert!(shows(Mode::Auto).is_err(), "nor one that thinks it is in Auto");
    fake::script(&bed.endpoint, vec![fake::Reply::text("Yes.")]);
    let started = shows(Mode::Manual).unwrap();
    run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
}
