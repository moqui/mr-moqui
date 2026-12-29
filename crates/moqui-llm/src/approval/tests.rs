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

//! The approval matrix of plans/archive/LLM-A2A-Assist.md 13.4 against the scripted fake provider on the in-memory database,
//! with the test tools of `tools/tests.rs` (`test_approve`, a write that asks for its approval as a service tool does,
//! and `test_held`, a read tool that holds its writes as `screen` does): approve and execute, another user's approval
//! not found, decisions refused for header auth, agent and agent-apps origins and internal code, expiry, a hash
//! mismatch, a double approve, a conflict, reject with feedback, a hand-off saved (after a refused try) and abandoned,
//! policy approval for a background agent, a READ-capped agent, and a run that ends with its approval open. The screen
//! writes themselves are checked on embedded Postgres (`crates/moqui-host/tests/it/agent_screens.rs`).

use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::*;
use crate::provider::fake::{self, Step};
use crate::run::{self, RunState, StartRequest};
use crate::tools::tests::{calls, TEST_CAP, TEST_HANDOFF_SCREEN};
use moqui_core::context::{AgentOrigin, ExecutionContext, ExecutionContextFactory};
use moqui_core::screen::{RenderOrigin, TransitionOutcome};

const USER: &str = "approval.tester";
const OTHER: &str = "approval.other";
const WAIT: Duration = Duration::from_secs(15);

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn bed(name: &str) -> Bed {
    let endpoint = format!("approval-{name}");
    // entity authorization on where a test checks a user's permission for an entity (the test conf has it off)
    let authz = if name == "decider" {
        r#"<artifact-execution-facade><artifact-execution type="AT_ENTITY" authz-enabled="true"/></artifact-execution-facade>"#
    } else if name == "mesh" {
        // admin commands over a mesh (plans/archive/Chat-Mesh.md §4.6), which a mesh decider needs
        r#"<chat><mesh admin-commands="admin"/></chat>"#
    } else {
        ""
    };
    let conf = format!(
        r#"<moqui-conf>{authz}<llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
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
    for (id, name) in [(USER, "Approval Tester"), (OTHER, "Approval Other")] {
        row(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", id), ("username", id), ("userFullName", name)],
        );
        crate::run::grant_agent_use(&facade, id);
    }
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer,chat,job,tui"),
        ],
    );
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

fn tool_step(id: &str, name: &str, arguments: Json) -> fake::Reply {
    fake::Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: name.to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

/// A drawer run that calls `tool` with `args` and then answers: paused for the approval, its id.
fn paused_run(bed: &Bed, tool: &str, args: Json) -> (String, String) {
    fake::script(
        &bed.endpoint,
        vec![tool_step("w1", tool, args), fake::Reply::text("Done.")],
    );
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            text: "Write it".to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let paused = run::load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert_eq!(paused.pause_kind, Some(PauseKind::Approval));
    (started.run_id, paused.pause_ref.unwrap())
}

fn view(bed: &Bed, approval_id: &str) -> ApprovalView {
    load(&bed.facade, approval_id).unwrap().unwrap()
}

fn user() -> Decider {
    Decider::scripted(USER, Channel::Drawer)
}

fn events(bed: &Bed, run_id: &str) -> Vec<String> {
    run::events::stored_after(&bed.facade, run_id, 0, 10_000)
        .unwrap()
        .into_iter()
        .map(|event| event.event_type)
        .collect()
}

/// The text the model read for the call after it resumed: the second request's tool result.
fn result_text(bed: &Bed) -> String {
    let sent = fake::requests(&bed.endpoint);
    let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
    messages
        .iter()
        .rev()
        .find(|message| message["role"] == "tool")
        .and_then(|message| message["text"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn approve() -> Decision {
    Decision::Approve { arguments: None }
}

#[test]
fn an_approved_write_runs_once_and_only_for_its_user() {
    let bed = bed("approve");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "approve-1"}));
    let pending = view(&bed, &approval_id);
    assert_eq!(pending.status, ApprovalStatus::Pending);
    assert_eq!(pending.user_id, USER);
    assert_eq!(approval_id.len(), 32, "128 random bits as hex");
    assert_eq!(
        pending.args_hash,
        approval_hash(
            USER,
            "assist",
            "test_approve",
            TargetKind::Tool,
            "test#approve-1",
            &pending.args
        )
    );
    assert_eq!(pending.changes()[0].proposed, "approve-1");
    assert!(calls("approve-1").is_empty(), "nothing runs before the decision");
    assert!(events(&bed, &run_id).contains(&"approval.requested".to_string()));
    // another user's approval is not found, for a decision, a preview or a read
    let other = Decider::scripted(OTHER, Channel::Drawer);
    assert_eq!(
        decide(&bed.factory, &approval_id, &other, &approve()),
        Err(DecideError::NotFound)
    );
    assert_eq!(
        preview::preview_approval(&bed.factory, &approval_id, OTHER),
        Err(DecideError::NotFound)
    );
    assert!(load_for_owner(&bed.facade, &approval_id, OTHER).unwrap().is_none());
    // a decision is not run input
    assert!(run::submit_input(&bed.factory, &run_id, USER, "decision", "approve", None).is_err());
    // a message meanwhile waits: the run stays paused for the decision
    run::submit_input(&bed.factory, &run_id, USER, "message", "and hurry", None).unwrap();
    assert_eq!(
        run::load_run(&bed.facade, &run_id).unwrap().unwrap().state,
        RunState::InputRequired
    );

    let decided = decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    assert_eq!(decided.status, ApprovalStatus::Approved);
    assert!(
        matches!(decide(&bed.factory, &approval_id, &user(), &approve()), Err(DecideError::Refused(text)) if text.contains("decided already")),
        "a double approve is refused"
    );
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(calls("approve-1").len(), 1, "it ran once");
    let done = view(&bed, &approval_id);
    assert_eq!(done.status, ApprovalStatus::Executed);
    assert_eq!(done.decision_channel.as_deref(), Some("drawer"));
    assert_eq!(result_text(&bed), "wrote approve-1");
    let kinds = events(&bed, &run_id);
    assert!(kinds.contains(&"approval.decided".to_string()), "{kinds:?}");
    // the message sent meanwhile was folded in after the call
    assert!(kinds.contains(&"input.folded".to_string()), "{kinds:?}");
    assert!(matches!(
        decide(&bed.factory, &approval_id, &user(), &approve()),
        Err(DecideError::Refused(_))
    ));
}

/// Who approves an agent's doing what asks a person for a recent sign-in is asked for one, wherever they decide; what runs
/// code on the server asks as it is opened. A rejection, an act that asks for none and one who confirmed in the terminal
/// a moment ago are not asked, and a mesh's line never approves it.
#[test]
fn approving_what_asks_a_person_for_a_recent_sign_in_asks_for_one() {
    let bed = bed("signin");
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    let signed_in = |minutes: i64| {
        let at = moqui_core::user::now_millis() - minutes * 60_000;
        moqui_core::user::set_session_attribute(moqui_core::user::LAST_AUTH, Some(&format!("{at} {USER}")));
    };
    let ask = |key: &str, sign_in: &str| paused_run(&bed, "test_approve", json!({"key": key, "signIn": sign_in}));
    let decided = |id: &str, channel: Channel, decision: &Decision| {
        decide(&bed.factory, id, &Decider::person(USER, channel), decision)
    };
    let done = |run_id: &str| assert_eq!(run::wait_for(&bed.factory, run_id, WAIT).unwrap(), RunState::Completed);

    signed_in(6);
    let (run_id, plain) = ask("signin-none", "");
    decided(&plain, Channel::Drawer, &approve()).unwrap();
    done(&run_id);

    let (run_id, conf) = ask("signin-recent", "recent");
    for channel in [Channel::Drawer, Channel::Chat, Channel::Tui, Channel::Link] {
        let refused = decided(&conf, channel, &approve());
        assert!(
            matches!(refused, Err(DecideError::SignIn(_))),
            "{channel:?}: {refused:?}"
        );
    }
    assert!(matches!(
        decided(&conf, Channel::Mesh, &approve()),
        Err(DecideError::Refused(_))
    ));
    assert_eq!(view(&bed, &conf).status, ApprovalStatus::Pending);
    assert!(calls("signin-recent").is_empty());
    signed_in(1);
    assert!(
        decided(&conf, Channel::Mesh, &approve()).is_err(),
        "never by a mesh's line"
    );
    decided(&conf, Channel::Drawer, &approve()).unwrap();
    done(&run_id);
    assert_eq!(calls("signin-recent").len(), 1);

    signed_in(6);
    let no = Decision::Reject {
        feedback: String::new(),
        pasted: Vec::new(),
    };
    let (run_id, rejected) = ask("signin-reject", "recent");
    decided(&rejected, Channel::Drawer, &no).unwrap();
    done(&run_id);
    let (run_id, ticket) = ask("signin-ticket", "recent");
    let confirmed = Decider {
        confirmed: true,
        ..Decider::person(USER, Channel::Tui)
    };
    decide(&bed.factory, &ticket, &confirmed, &approve()).unwrap();
    done(&run_id);

    let (run_id, shell) = ask("signin-shell", "shell");
    assert!(matches!(
        decided(&shell, Channel::Drawer, &approve()),
        Err(DecideError::SignIn(_))
    ));
    signed_in(1);
    decided(&shell, Channel::Drawer, &approve()).unwrap();
    done(&run_id);
    signed_in(6);
    let (run_id, open) = ask("signin-open", "shell");
    decided(&open, Channel::Drawer, &approve()).unwrap();
    done(&run_id);
}

#[test]
fn only_an_interactive_request_of_the_user_decides() {
    let bed = bed("origins");
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    // internal code: a job, a service called from Rust
    assert!(Decider::from_request(None).is_err());
    let from = |origin: RenderOrigin, header: bool, token: bool| {
        moqui_core::screen::gate::with_request_frame(origin, header, token, || {
            Decider::from_request(Some(Channel::Chat))
        })
    };
    assert!(
        from(RenderOrigin::Browser, true, true).is_err(),
        "header authentication"
    );
    assert!(from(RenderOrigin::Browser, false, false).is_err(), "no session token");
    let agent = RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    assert!(from(agent, false, true).is_err(), "the agent's own screen session");
    assert!(from(RenderOrigin::AgentApps, false, true).is_err(), "agent-apps");
    assert!(from(RenderOrigin::Internal, false, true).is_err(), "an internal render");
    let browser = from(RenderOrigin::Browser, false, true).unwrap();
    assert_eq!((browser.user_id(), browser.channel()), (USER, Channel::Chat));
    let terminal = from(RenderOrigin::Terminal, true, false).unwrap();
    assert_eq!(terminal.channel(), Channel::Tui);
    // a render inside an agent's render is the agent's
    let nested = moqui_core::screen::gate::with_request_frame(
        RenderOrigin::Agent {
            agent_id: "assist".to_string(),
            run_id: None,
        },
        false,
        true,
        || {
            moqui_core::screen::gate::with_request_frame(RenderOrigin::Browser, false, true, || {
                Decider::from_request(None)
            })
        },
    );
    assert!(nested.is_err());
    // a context an agent's run works in never decides, whatever the render
    bed.ctx.set_agent_origin(Some(AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: Some("R1".to_string()),
        withheld: None,
    }));
    assert!(
        from(RenderOrigin::Browser, false, true).is_err(),
        "the agent's own context"
    );
    bed.ctx.set_agent_origin(None);
}

#[test]
fn a_rejection_is_the_feedback_and_runs_nothing() {
    let bed = bed("reject");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "reject-1"}));
    let decided = decide(
        &bed.factory,
        &approval_id,
        &user(),
        &Decision::Reject {
            pasted: Vec::new(),
            feedback: "Use reject-2 instead".to_string(),
        },
    )
    .unwrap();
    assert_eq!(decided.status, ApprovalStatus::Rejected);
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(calls("reject-1").is_empty());
    assert_eq!(
        view(&bed, &approval_id).feedback.as_deref(),
        Some("Use reject-2 instead")
    );
    let text = result_text(&bed);
    assert!(
        text.contains("rejected") && text.contains("only task: Use reject-2 instead"),
        "{text}"
    );
}

/// Phase 13.14 (plan 7.5): the requester's feedback on a rejected service write becomes their proposed lesson on that
/// service; a tool call has no anchor, so its rejection makes none.
#[test]
fn a_rejection_with_feedback_on_a_service_is_a_proposed_lesson_of_the_requester() {
    let bed = bed("reject-lesson");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "lesson-1"}));
    bed.facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentApprovalId", Value::string(&approval_id))
        .update_all([
            ("targetKind".to_string(), Value::string("service")),
            (
                "targetName".to_string(),
                Value::string("org.example.Things.update#Thing"),
            ),
        ])
        .unwrap();
    decide(
        &bed.factory,
        &approval_id,
        &user(),
        &Decision::Reject {
            pasted: Vec::new(),
            feedback: "Close the thing instead of changing it".to_string(),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let anchor = crate::memory::Anchor::Service("org.example.Things.update#Thing".to_string());
    assert_eq!(
        crate::memory::active_lessons(&bed.facade, USER, &anchor, 3),
        ["Close the thing instead of changing it"]
    );
    let lessons = crate::memory::own_lessons(&bed.facade, USER).unwrap();
    assert_eq!(lessons.len(), 1);
    assert_eq!(crate::text_of(&lessons[0], "statusId").as_deref(), Some("AglProposed"));
    assert!(crate::text_of(&lessons[0], "triggerText")
        .unwrap()
        .starts_with("Rejected: "));
    assert!(crate::memory::active_lessons(&bed.facade, "someone.else", &anchor, 3).is_empty());

    // with the requester's memory turned off, a rejection's feedback is kept as no lesson
    let mut off = bed.facade.make_value("moqui.security.UserPreference").unwrap();
    off.set("userId", Value::string(USER));
    off.set("preferenceKey", Value::string(crate::memory::PREFERENCE));
    off.set("preferenceValue", Value::string("false"));
    off.create(&bed.facade).unwrap();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "lesson-2"}));
    bed.facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentApprovalId", Value::string(&approval_id))
        .update_all([
            ("targetKind".to_string(), Value::string("service")),
            (
                "targetName".to_string(),
                Value::string("org.example.Things.update#Thing"),
            ),
        ])
        .unwrap();
    decide(
        &bed.factory,
        &approval_id,
        &user(),
        &Decision::Reject {
            pasted: Vec::new(),
            feedback: "Never touch it".to_string(),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(
        crate::memory::own_lessons(&bed.facade, USER).unwrap().len(),
        1,
        "no lesson with memory off"
    );
}

#[test]
fn arguments_that_do_not_hash_to_the_approved_ones_run_nothing() {
    let bed = bed("mismatch");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "mismatch-1"}));
    // what is stored to run is changed after the hash was made
    bed.facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentApprovalId", Value::string(&approval_id))
        .update_all([(
            "argumentsJson".to_string(),
            Value::string(json!({"key": "mismatch-2"}).to_string()),
        )])
        .unwrap();
    decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(calls("mismatch-1").is_empty() && calls("mismatch-2").is_empty());
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Failed);
    assert!(
        result_text(&bed).contains("not the arguments the user approved"),
        "{}",
        result_text(&bed)
    );
}

#[test]
fn edited_arguments_are_what_runs_and_what_the_hash_binds() {
    let bed = bed("edited");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "edited-1"}));
    decide(
        &bed.factory,
        &approval_id,
        &user(),
        &Decision::Approve {
            arguments: Some(json!({"key": "edited-2"})),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(calls("edited-1").is_empty());
    assert_eq!(calls("edited-2").len(), 1);
    let done = view(&bed, &approval_id);
    assert_eq!(done.status, ApprovalStatus::Executed);
    assert_eq!(done.snapshot["proposedArgs"]["key"], "edited-1");
}

#[test]
fn a_conflict_found_before_the_run_runs_nothing() {
    let bed = bed("conflict");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "conflict-1", "conflict": true}));
    decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(calls("conflict-1").is_empty());
    let done = view(&bed, &approval_id);
    assert_eq!(done.status, ApprovalStatus::Conflict);
    assert_eq!(done.result.unwrap()["conflicts"][0]["current"], "changed");
}

#[test]
fn an_approval_expires_and_its_run_fails() {
    let bed = bed("expire");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "expire-1"}));
    let past = run::stamp(run::now_millis() - 60_000);
    bed.facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentApprovalId", Value::string(&approval_id))
        .update_all([("expireDate".to_string(), past.clone())])
        .unwrap();
    // a decision after the expiry is refused and expires it
    assert!(
        matches!(decide(&bed.factory, &approval_id, &user(), &approve()), Err(DecideError::Refused(text)) if text.contains("expired"))
    );
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Expired);
    // the sweep fails the paused run at its pause's expiry
    bed.facade
        .find(crate::run::RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .update_all([("pauseExpireDate".to_string(), past)])
        .unwrap();
    assert_eq!(run::lease::expire_pauses(&bed.factory).unwrap(), 1);
    let ended = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(ended.state, RunState::Failed);
    assert!(calls("expire-1").is_empty());
}

#[test]
fn an_approval_whose_run_ended_expires() {
    let bed = bed("canceled");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "canceled-1"}));
    run::cancel_run(&bed.factory, &run_id, Some(USER)).unwrap();
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Expired);
    assert!(events(&bed, &run_id).contains(&"approval.decided".to_string()));
    assert!(matches!(
        decide(&bed.factory, &approval_id, &user(), &approve()),
        Err(DecideError::Refused(_))
    ));
}

fn outcome(user_id: &str, origin: RenderOrigin, value: &str, validation: &[&str]) -> TransitionOutcome {
    let mut parameters = Map::new();
    parameters.insert("value".to_string(), json!(value));
    TransitionOutcome {
        origin,
        user_id: Some(user_id.to_string()),
        screen_location: TEST_HANDOFF_SCREEN.to_string(),
        transition: "saveTest".to_string(),
        method: "POST".to_string(),
        parameters,
        extra_path: Vec::new(),
        inline_parameters: Map::new(),
        held: false,
        header_authenticated: false,
        status: 200,
        location: None,
        error: None,
        errors: Vec::new(),
        validation_errors: validation.iter().map(|text| (*text).to_string()).collect(),
        messages: vec!["Saved".to_string()],
    }
}

#[test]
fn a_hand_off_watches_for_the_users_own_save() {
    let bed = bed("handoff");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "handoff-1", "handoff": true}));
    let decided = decide(&bed.factory, &approval_id, &user(), &Decision::Edit).unwrap();
    assert_eq!(decided.status, ApprovalStatus::HandedOff);
    let handoff_id = decided.handoff_id.unwrap();
    let paused = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(
        (paused.state, paused.pause_kind, paused.pause_ref.as_deref()),
        (
            RunState::InputRequired,
            Some(PauseKind::Handoff),
            Some(handoff_id.as_str())
        )
    );
    let kinds = events(&bed, &run_id);
    for kind in ["handoff.started", "ui.navigate", "ui.fill"] {
        assert!(kinds.contains(&kind.to_string()), "{kind} in {kinds:?}");
    }
    // the agent's own render, another user's save and another transition are not the user's save
    let agent = RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    assert_eq!(
        handoff::observe(&bed.factory, &outcome(USER, agent, "x", &[])).unwrap(),
        None
    );
    assert_eq!(
        handoff::observe(&bed.factory, &outcome(OTHER, RenderOrigin::Browser, "x", &[])).unwrap(),
        None
    );
    let mut keyed = outcome(USER, RenderOrigin::Browser, "by a program", &[]);
    keyed.header_authenticated = true;
    assert_eq!(
        handoff::observe(&bed.factory, &keyed).unwrap(),
        None,
        "a header login is not the user's save"
    );
    // a refused save keeps the watch for the next try
    let refused = outcome(USER, RenderOrigin::Browser, "", &["value: required"]);
    assert_eq!(
        handoff::observe(&bed.factory, &refused).unwrap().as_deref(),
        Some(handoff_id.as_str())
    );
    assert_eq!(
        handoff::of_approval(&bed.facade, &approval_id).unwrap().unwrap().status,
        handoff::HandoffStatus::Failed
    );
    assert_eq!(
        run::load_run(&bed.facade, &run_id).unwrap().unwrap().state,
        RunState::InputRequired
    );
    let saved = outcome(USER, RenderOrigin::Browser, "handoff-edited", &[]);
    assert_eq!(
        handoff::observe(&bed.factory, &saved).unwrap().as_deref(),
        Some(handoff_id.as_str())
    );
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(
        calls("handoff-1").is_empty(),
        "the agent ran nothing: the user saved it"
    );
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Executed);
    let text = result_text(&bed);
    assert!(
        text.contains("saved this write themselves")
            && text.contains(
                "Value: \"handoff-edited\" (you proposed \"handoff-1\"). Tell the user the values they saved"
            ),
        "{text}"
    );
    assert!(events(&bed, &run_id).contains(&"handoff.done".to_string()));
}

/// AS17 "Let Assist save it": the user's open watch goes back to its approval and the run saves what the agent proposed,
/// once; another user, an ended watch and an expired one are refused, and the user's own save after it is not observed.
#[test]
fn a_hand_off_returned_to_assist_saves_what_it_proposed() {
    let bed = bed("handoff-return");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "return-1", "handoff": true}));
    let handoff_id = decide(&bed.factory, &approval_id, &user(), &Decision::Edit)
        .unwrap()
        .handoff_id
        .unwrap();
    let other = Decider::scripted(OTHER, Channel::Drawer);
    assert!(matches!(
        handoff::return_handoff(&bed.factory, &handoff_id, &other),
        Err(DecideError::NotFound)
    ));
    // a refused save of the user's own keeps the watch open, and it can still be returned
    let refused = outcome(USER, RenderOrigin::Browser, "", &["value: required"]);
    handoff::observe(&bed.factory, &refused).unwrap();
    handoff::return_handoff(&bed.factory, &handoff_id, &user()).unwrap();
    assert_eq!(
        handoff::of_approval(&bed.facade, &approval_id).unwrap().unwrap().status,
        handoff::HandoffStatus::Returned
    );
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(calls("return-1").len(), 1, "the agent's proposed write ran once");
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Executed);
    assert!(events(&bed, &run_id).contains(&"handoff.done".to_string()));
    // ended: a second return, and the user's own save afterwards, change nothing
    assert!(matches!(
        handoff::return_handoff(&bed.factory, &handoff_id, &user()),
        Err(DecideError::Refused(_))
    ));
    let late = outcome(USER, RenderOrigin::Browser, "late", &[]);
    assert_eq!(handoff::observe(&bed.factory, &late).unwrap(), None);
    assert_eq!(calls("return-1").len(), 1);

    // an expired watch is refused
    let (_, expiring) = paused_run(&bed, "test_approve", json!({"key": "return-2", "handoff": true}));
    let expiring_id = decide(&bed.factory, &expiring, &user(), &Decision::Edit)
        .unwrap()
        .handoff_id
        .unwrap();
    bed.facade
        .find(HANDOFF)
        .unwrap()
        .eq("agentHandoffId", Value::string(&expiring_id))
        .update_all([("expireDate".to_string(), run::stamp(run::now_millis() - 1000))])
        .unwrap();
    assert!(matches!(
        handoff::return_handoff(&bed.factory, &expiring_id, &user()),
        Err(DecideError::Refused(text)) if text.contains("expired")
    ));
    assert!(calls("return-2").is_empty());
}

/// The read fence (an admin's READ override of a write service included) and the sim preview's fence stop a resource
/// write and the publish of a notification, so neither happens for real.
#[test]
fn the_fences_stop_resource_writes_and_notifications() {
    let bed = bed("effects");
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let dir = std::env::temp_dir().join(format!("approval-effects-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let kept = dir.join("keep.txt");
    std::fs::write(&kept, "keep").unwrap();
    let location = format!("file://{}", kept.display());
    let resources = bed.factory.resource();
    for sim in [false, true] {
        let fence = if sim {
            moqui_core::entity::fence::enter_sim("a preview")
        } else {
            moqui_core::entity::fence::enter("tool a_read_service")
        };
        let refused = resources.delete(&location).unwrap_err();
        assert!(
            refused.message().contains(moqui_core::entity::fence::FENCE_ERROR),
            "{refused}"
        );
        assert!(resources.write_bytes(&location, b"changed").is_err());
        let sent = moqui_core::notify::NotificationMessage::new()
            .topic("ApprovalTest")
            .user_id(USER)
            .send();
        assert!(sent.is_err_and(|error| error.message().contains("a notification (ApprovalTest)")));
        assert_eq!(fence.violations().len(), 3, "{:?}", fence.violations());
    }
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "keep");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_hand_off_that_expires_is_abandoned_and_the_run_goes_on() {
    let bed = bed("abandon");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "abandon-1", "handoff": true}));
    decide(&bed.factory, &approval_id, &user(), &Decision::Edit).unwrap();
    bed.facade
        .find(crate::run::RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .update_all([("pauseExpireDate".to_string(), run::stamp(run::now_millis() - 1000))])
        .unwrap();
    assert_eq!(run::lease::expire_pauses(&bed.factory).unwrap(), 1);
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Expired);
    assert_eq!(
        handoff::of_approval(&bed.facade, &approval_id).unwrap().unwrap().status,
        handoff::HandoffStatus::Abandoned
    );
    let text = result_text(&bed);
    assert!(text.contains("did not save it (expired)"), "{text}");
    // a write with no form to fill has no Edit in screen
    let (_, plain) = paused_run(&bed, "test_approve", json!({"key": "abandon-2"}));
    assert!(matches!(
        decide(&bed.factory, &plain, &user(), &Decision::Edit),
        Err(DecideError::Refused(_))
    ));
}

#[test]
fn a_background_agent_writes_by_policy_and_a_read_capped_one_gets_no_approval() {
    let bed = bed("policy");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "jobber"),
            ("agentName", "Jobber"),
            ("featureId", "assist"),
            ("surfaces", "job"),
        ],
    );
    row(
        &bed.facade,
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "JOBBER_1"),
            ("agentId", "jobber"),
            ("sequenceNum", "1"),
            ("toolPattern", "test_*"),
            ("approvalModeEnumId", "AgamPolicy"),
        ],
    );
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("p1", "test_approve", json!({"key": "policy-1"})),
            fake::Reply::text("Done."),
        ],
    );
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            agent_id: "jobber".to_string(),
            surface: crate::prompt::Surface::Job,
            text: "Write it".to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(calls("policy-1").len(), 1, "policy approved it without asking");
    let decided = bed
        .facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentRunId", Value::string(&started.run_id))
        .one()
        .unwrap()
        .map(|row| ApprovalView::of(&row))
        .unwrap();
    assert_eq!(decided.status, ApprovalStatus::Executed);
    assert_eq!(decided.decision_channel.as_deref(), Some("policy"));
    assert_eq!(decided.policy.as_deref(), Some("AgentToolPolicy jobber#1"));
    // it asked for no card, so its event says what was approved
    let event = run::events::stored_after(&bed.facade, &started.run_id, 0, 10_000)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "approval.decided")
        .unwrap();
    assert_eq!(event.payload["targetName"], decided.target_name.as_str());

    // an agent capped at READ: its held write is no approval, and the model reads why
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[("agentId", "reader"), ("agentName", "Reader"), ("featureId", "assist")],
    );
    row(
        &bed.facade,
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "READER_1"),
            ("agentId", "reader"),
            ("sequenceNum", "1"),
            ("toolPattern", "*"),
            ("classificationEnumId", "AgclRead"),
        ],
    );
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("r1", "test_held", json!({"key": "read-1"})),
            fake::Reply::text("Cannot."),
        ],
    );
    let reader = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            agent_id: "reader".to_string(),
            text: "Write it".to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(&bed.factory, &reader.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(
        result_text(&bed).contains("may not make write calls with test_held"),
        "{}",
        result_text(&bed)
    );
    let none = bed
        .facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentRunId", Value::string(&reader.run_id))
        .list()
        .unwrap();
    assert!(none.is_empty());
    // a job with an ask-mode policy has nobody to ask
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("j1", "test_approve", json!({"key": "job-1"})),
            fake::Reply::text("Cannot."),
        ],
    );
    let job = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            surface: crate::prompt::Surface::Job,
            text: "Write it".to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(&bed.factory, &job.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(calls("job-1").is_empty());
    assert!(
        result_text(&bed).contains("nobody can give it here"),
        "{}",
        result_text(&bed)
    );
}

/// SEC-AI-96: a job run whose starter lowered `approval.policy` away (an eval experiment's, whose text may be another
/// user's) gets no write approved by the agent's policy: with nobody to ask it is refused.
#[test]
fn a_job_run_without_the_policy_capability_gets_no_write_approved_by_policy() {
    let bed = bed("nopolicy");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "jobber"),
            ("agentName", "Jobber"),
            ("featureId", "assist"),
            ("surfaces", "job"),
        ],
    );
    row(
        &bed.facade,
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "JOBBER_1"),
            ("agentId", "jobber"),
            ("sequenceNum", "1"),
            ("toolPattern", "test_*"),
            ("approvalModeEnumId", "AgamPolicy"),
        ],
    );
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("e1", "test_approve", json!({"key": "experiment-1"})),
            fake::Reply::text("Cannot."),
        ],
    );
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            agent_id: "jobber".to_string(),
            surface: crate::prompt::Surface::Job,
            text: "Write it".to_string(),
            client_caps: Some(vec!["screen".to_string()]),
            extra_caps: vec![TEST_CAP.to_string()],
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(calls("experiment-1").is_empty(), "policy approved nothing");
    assert!(
        result_text(&bed).contains("nobody can give it here"),
        "{}",
        result_text(&bed)
    );
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn call_status(bed: &Bed, run_id: &str) -> String {
    let rows = bed
        .facade
        .find(run::TOOL_CALL)
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .list()
        .unwrap();
    text_of(&rows.values()[0], "statusId").unwrap()
}

fn open_messages(bed: &Bed, run_id: &str) -> Vec<String> {
    run::step::open_inputs(&bed.facade, run_id)
        .unwrap()
        .into_iter()
        .filter(|input| input.kind == "message")
        .map(|input| input.text)
        .collect()
}

/// HL-040: an approved write resumes and begins (the approval is Executing, the call Running from the transaction
/// that took the decision), a message is queued, and the node stops inside the write: its lease goes to `gone-node`
/// (the renewal finds it held elsewhere) and lapses, with the run's `attempt` and `cancelRequested` as given. The
/// blocked write is then let go, and its result and the approval's are refused, as a stopped node's would never come.
/// Out: the run and its approval.
fn stopped_mid_write(bed: &Bed, key: &str, attempt: i64, cancel: bool) -> (String, String) {
    let (run_id, approval_id) = paused_run(bed, "test_approve", json!({"key": key, "hold": true}));
    decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    wait_until("the write to begin", || calls(key).len() == 1);
    assert_eq!(view(bed, &approval_id).status, ApprovalStatus::Executing);
    assert_eq!(
        call_status(bed, &run_id),
        "AgtcRunning",
        "running from the decision's own transaction"
    );
    run::submit_input(&bed.factory, &run_id, USER, "message", "and one more thing", None).unwrap();

    let mut row = bed
        .facade
        .find(run::RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .one()
        .unwrap()
        .unwrap();
    let generation = crate::int_of(&row, "leaseGeneration").unwrap_or(0);
    row.set("leaseOwner", Value::string("gone-node"));
    row.set("leaseExpireDate", run::stamp(run::now_millis() - 1_000));
    row.set("leaseGeneration", Value::I64(generation + 1));
    row.set("attempt", Value::I64(attempt));
    row.set("cancelRequested", Value::string(if cancel { "Y" } else { "N" }));
    row.update(&bed.facade).unwrap();
    let renewal = run::lease::renew(&bed.factory).unwrap();
    assert_eq!(renewal.lost, std::slice::from_ref(&run_id));
    crate::tools::tests::release(key);
    wait_until("the stopped step to let go", || {
        !run::engine(&bed.factory).is_local(&run_id)
    });
    assert_eq!(
        view(bed, &approval_id).status,
        ApprovalStatus::Executing,
        "the stopped node recorded nothing"
    );
    assert_eq!(call_status(bed, &run_id), "AgtcRunning");
    (run_id, approval_id)
}

/// After the takeover the write is an unknown outcome, never run again or reported as not run, and its approval is no
/// longer Executing.
fn assert_unknown_outcome(bed: &Bed, run_id: &str, approval_id: &str, key: &str) {
    assert_eq!(calls(key).len(), 1, "the write never runs again");
    assert_eq!(call_status(bed, run_id), "AgtcUnknownOutcome");
    assert_eq!(view(bed, approval_id).status, ApprovalStatus::UnknownOutcome);
    let conversation_id = run::load_run(&bed.facade, run_id).unwrap().unwrap().conversation_id;
    let (history, _) = run::step::load_history(&bed.facade, &conversation_id).unwrap();
    let results: Vec<&str> = history
        .iter()
        .filter(|message| message.role == crate::provider::Role::Tool)
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].contains("outcome of this test_approve call is unknown"),
        "{results:?}"
    );
}

#[test]
fn a_resumed_write_whose_node_stopped_is_an_unknown_outcome_and_the_queued_message_is_folded_in() {
    let bed = bed("stopped-write");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = stopped_mid_write(&bed, "stopped-1", 1, false);
    assert_eq!(run::lease::sweep(&bed.factory).unwrap(), 1);
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_unknown_outcome(&bed, &run_id, &approval_id, "stopped-1");
    // the message queued while the write ran reached the conversation, after the write's result
    assert!(open_messages(&bed, &run_id).is_empty());
    assert!(events(&bed, &run_id).contains(&"input.folded".to_string()));
    let sent = fake::requests(&bed.endpoint);
    assert!(sent.last().unwrap().to_string().contains("and one more thing"));
}

#[test]
fn a_takeover_that_cancels_or_runs_out_of_attempts_closes_a_begun_write_as_unknown_outcome() {
    let bed = bed("stopped-end");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = stopped_mid_write(&bed, "stopped-cancel", 1, true);
    assert_eq!(run::lease::sweep(&bed.factory).unwrap(), 1);
    assert_eq!(
        run::load_run(&bed.facade, &run_id).unwrap().unwrap().state,
        RunState::Canceled
    );
    assert_unknown_outcome(&bed, &run_id, &approval_id, "stopped-cancel");
    assert_eq!(
        open_messages(&bed, &run_id),
        ["and one more thing"],
        "not used up as the write's input"
    );

    // the canceled run left its answer unread
    fake::clear(&bed.endpoint);
    let (run_id, approval_id) = stopped_mid_write(&bed, "stopped-attempts", run::MAX_ATTEMPTS, false);
    assert_eq!(run::lease::sweep(&bed.factory).unwrap(), 1);
    let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(run.state, RunState::Failed);
    assert_unknown_outcome(&bed, &run_id, &approval_id, "stopped-attempts");
    assert_eq!(open_messages(&bed, &run_id), ["and one more thing"]);
}

#[test]
fn a_resumed_write_that_panics_after_it_began_is_an_unknown_outcome() {
    let bed = bed("panicked-write");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "panicked-1", "panic": true}));
    decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    // the panic is caught at the tool: the run goes on, told the write may have taken effect
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_unknown_outcome(&bed, &run_id, &approval_id, "panicked-1");
    assert!(
        result_text(&bed).contains("the tool failed before it finished"),
        "{}",
        result_text(&bed)
    );
}

/// SEC-AI-01 (the user's decision on question 12): a room member who is not the requester approves a write only when
/// they may make it themselves, checked as that member: a service write by their own permission (one member may update
/// enumerations, the other may not); a tool's write, with no check of the decider's, by no member.
#[test]
fn a_member_approves_only_a_write_they_may_make_themselves() {
    let bed = bed("decider");
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        row(
            &bed.facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "DECIDE_ENUM"),
                ("artifactName", "moqui.basic.Enumeration"),
                ("artifactTypeEnumId", "AT_ENTITY"),
            ],
        );
        for (group, user, kind) in [
            ("DECIDE_YES", USER, "AUTHZT_ALLOW"),
            ("DECIDE_NO", OTHER, "AUTHZT_DENY"),
        ] {
            row(&bed.facade, "moqui.security.UserGroup", &[("userGroupId", group)]);
            let mut member = bed.facade.make_value("moqui.security.UserGroupMember").unwrap();
            member.set("userGroupId", Value::string(group));
            member.set("userId", Value::string(user));
            member.set("fromDate", Value::I64(0));
            member.create(&bed.facade).unwrap();
            row(
                &bed.facade,
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", group),
                    ("userGroupId", group),
                    ("artifactGroupId", "DECIDE_ENUM"),
                    ("authzTypeEnumId", kind),
                    ("authzActionEnumId", "AUTHZA_ALL"),
                ],
            );
        }
    }
    let may = |user: &str, kind: TargetKind, name: &str| {
        moqui_core::user::as_user(user, || decider_may_write(&bed.factory, kind, name, &json!({})))
            .expect("the user")
            .is_ok()
    };
    assert!(may(USER, TargetKind::Service, "update#moqui.basic.Enumeration"));
    assert!(!may(OTHER, TargetKind::Service, "update#moqui.basic.Enumeration"));
    assert!(!may(USER, TargetKind::Tool, "test#key"));
    assert!(!may(USER, TargetKind::Service, "no.such.Services.do#Nothing"));
}

/// A mesh admin session of `USER`'s registered address A1, open until `expire` (epoch millis).
fn mesh_session(bed: &Bed, session_id: &str, expire: i64) {
    let mut session = bed.facade.make_value("moqui.chat.MeshAdminSession").unwrap();
    session.set("meshAdminSessionId", Value::string(session_id));
    session.set("chatAddressId", Value::string("A1"));
    session.set("userId", Value::string(USER));
    session.set("openedDate", moqui_core::user::stamp_value(expire - 600_000));
    session.set("expireDate", moqui_core::user::stamp_value(expire));
    session.create(&bed.facade).unwrap();
}

fn set_address_admin(bed: &Bed, on: bool) {
    bed.facade
        .find("moqui.chat.ChatAddress")
        .unwrap()
        .eq("chatAddressId", Value::string("A1"))
        .update_all(vec![(
            "adminEnabled".to_string(),
            Value::string(if on { "Y" } else { "N" }),
        )])
        .unwrap();
}

#[test]
fn a_mesh_decider_decides_only_inside_an_unlocked_admin_session() {
    let bed = bed("mesh");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "mesh-1"}));
    let now = jiff::Timestamp::now().as_millisecond();
    let _authz = bed.ctx.disable_authz();
    let mut address = bed.facade.make_value("moqui.chat.ChatAddress").unwrap();
    for (field, text) in [("chatAddressId", "A1"), ("userId", USER), ("adminEnabled", "Y")] {
        address.set(field, Value::string(text));
    }
    address.create(&bed.facade).unwrap();
    // the run this session's address started, whose approval it decides
    let mut line = bed.facade.make_value("moqui.chat.MeshAdminLine").unwrap();
    for (field, text) in [
        ("lineHash", "H1"),
        ("chatAddressId", "A1"),
        ("agentRunId", run_id.as_str()),
    ] {
        line.set(field, Value::string(text));
    }
    line.create(&bed.facade).unwrap();
    assert!(moqui_core::service::mesh_admin::run_noted(&bed.facade, &run_id, "A1").unwrap());
    assert!(!moqui_core::service::mesh_admin::run_noted(&bed.facade, &run_id, "A2").unwrap());
    // no session, or one past its time: no decider
    assert!(Decider::mesh(&bed.facade, "S0").is_err());
    mesh_session(&bed, "S_OLD", now - 1_000);
    assert!(Decider::mesh(&bed.facade, "S_OLD").is_err(), "past its time");
    mesh_session(&bed, "S1", now + 600_000);
    // the gate again: a user without MESH_ADMIN does not decide
    assert!(Decider::mesh(&bed.facade, "S1").is_err(), "no MESH_ADMIN");
    for (entity, fields) in [
        ("moqui.security.UserGroup", vec![("userGroupId", "MESH_SPEC")]),
        (
            "moqui.security.UserPermission",
            vec![("userPermissionId", "MESH_ADMIN")],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", "MESH_SPEC"),
                ("userPermissionId", "MESH_ADMIN"),
                ("fromDate", "0"),
            ],
        ),
        (
            "moqui.security.UserGroupMember",
            vec![("userGroupId", "MESH_SPEC"), ("userId", USER), ("fromDate", "0")],
        ),
    ] {
        let mut value = bed.facade.make_value(entity).unwrap();
        for (field, text) in fields {
            value.set(
                field,
                if field == "fromDate" {
                    Value::I64(0)
                } else {
                    Value::string(text)
                },
            );
        }
        value.create(&bed.facade).unwrap();
    }
    // a context an agent's run works in never decides
    bed.ctx.set_agent_origin(Some(AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: Some(run_id.clone()),
        withheld: None,
    }));
    assert!(Decider::mesh(&bed.facade, "S1").is_err(), "the agent's own context");
    bed.ctx.set_agent_origin(None);
    let decider = Decider::mesh(&bed.facade, "S1").unwrap();
    assert_eq!((decider.user_id(), decider.channel()), (USER, Channel::Mesh));
    // a landing is approved by neither a line of a mesh nor a room's card, which do not show it whole
    let kind = |kind: &str| {
        let row = bed
            .facade
            .find(APPROVAL)
            .unwrap()
            .eq("agentApprovalId", Value::string(&approval_id));
        row.update_all(vec![("targetKind".to_string(), Value::string(kind))])
            .unwrap();
    };
    let was = view(&bed, &approval_id).target_kind.as_str();
    kind("landing");
    let in_room = Decider {
        channel: Channel::Chat,
        ..decider.clone()
    };
    for decider in [&decider, &in_room] {
        let refused = decide(&bed.factory, &approval_id, decider, &approve()).unwrap_err();
        assert!(refused.to_string().contains("where the whole of it shows"), "{refused}");
    }
    assert_eq!(view(&bed, &approval_id).status, ApprovalStatus::Pending);
    kind(was);
    let decided = decide(&bed.factory, &approval_id, &decider, &approve()).unwrap();
    assert_eq!(decided.status, ApprovalStatus::Approved);
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(view(&bed, &approval_id).decision_channel.as_deref(), Some("mesh"));
    // it lapses with admin turned off for the address, and with the session
    set_address_admin(&bed, false);
    assert!(Decider::mesh(&bed.facade, "S1").is_err(), "admin off for the address");
    set_address_admin(&bed, true);
    bed.facade
        .find("moqui.chat.MeshAdminSession")
        .unwrap()
        .eq("meshAdminSessionId", Value::string("S1"))
        .update_all(vec![("endedDate".to_string(), moqui_core::user::stamp_value(now))])
        .unwrap();
    assert!(Decider::mesh(&bed.facade, "S1").is_err(), "the session ended");
    // never a channel a request may name
    assert_eq!(Channel::parse("mesh"), None);
    // nor a context a command over a mesh runs in, whose mark nothing clears
    bed.facade
        .find("moqui.chat.MeshAdminSession")
        .unwrap()
        .eq("meshAdminSessionId", Value::string("S1"))
        .update_all(vec![("endedDate".to_string(), Value::Null)])
        .unwrap();
    assert!(Decider::mesh(&bed.facade, "S1").is_ok());
    bed.ctx.set_mesh_origin("S1");
    assert!(Decider::mesh(&bed.facade, "S1").is_err(), "a command over a mesh");
    bed.ctx.set_agent_origin(None);
    assert_eq!(
        bed.ctx.mesh_origin().as_deref(),
        Some("S1"),
        "nothing clears the mesh mark"
    );
}

#[test]
fn a_run_a_line_over_a_mesh_started_writes_under_the_mesh_mark() {
    let bed = bed("mesh-run");
    let _entered = bed.ctx.enter();
    // `add me to ADMIN_ADV` from a run started under the mark (a command over a mesh, `ec.llm.startRun` there, or a
    // child run): start_run keeps the mark on the run for its whole life, its resume after the approval included
    bed.ctx.set_mesh_origin("S9");
    let (run_id, approval_id) = paused_run(&bed, "test_approve", json!({"key": "mesh-run-1", "member": true}));
    assert_eq!(
        moqui_core::service::mesh_admin::run_mark(&bed.facade, &run_id).as_deref(),
        Some("S9")
    );
    let decided = decide(&bed.factory, &approval_id, &user(), &approve()).unwrap();
    assert_eq!(decided.status, ApprovalStatus::Approved);
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(calls("mesh-run-1").len(), 1, "the approved write ran");
    assert_eq!(
        calls("mesh-run-1:member-refused").len(),
        1,
        "the membership write was refused"
    );
    assert!(calls("mesh-run-1:member-written").is_empty());
}

/// A card's arguments reach the drawer for a change set and for a card whose Approve acts in the page first
/// (`pageAction`: the terminal open, which approves with them and the new session's id), as stored; another tool's
/// stay out, and the marker is the card's, not its record.
#[test]
fn a_page_action_card_carries_its_arguments() {
    {
        let bed = bed("page-action-plain");
        let _entered = bed.ctx.enter();
        let (_, plain) = paused_run(&bed, "test_approve", json!({"key": "plain-1"}));
        assert_eq!(view(&bed, &plain).to_json()["arguments"], Json::Null);
    }
    let bed = bed("page-action");
    let _entered = bed.ctx.enter();
    let (_, acting) = paused_run(&bed, "test_approve", json!({"key": "page-1", "pageAction": true}));
    let card = view(&bed, &acting).to_json();
    assert_eq!(card["arguments"], json!({"key": "page-1", "pageAction": true}));
    assert_eq!(card["record"], Json::Null);
}
