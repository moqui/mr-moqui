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

use super::*;

#[test]
fn tagged_dispatch_never_falls_back_to_steering() {
    assert!(dispatch_options(&json!({"freshContext":true})).is_err());
    assert!(dispatch_options(&json!({"outputSchema":{"type":"object"}})).is_err());
    assert!(dispatch_options(&json!({"attachments":[{"id":"a"}]})).is_err());
    assert!(
        dispatch_options(&json!({"dispatchMode":{"type":"steer_active","targetRunId":"r"},"explicitQueue":true}))
            .is_err()
    );
    assert_eq!(
        dispatch_options(&json!({"dispatchMode":{"type":"start_immediately"},"explicitQueue":true,"attachments":[]}))
            .unwrap(),
        (Mode::Queue, None)
    );
    assert_eq!(
        dispatch_options(&json!({"dispatchMode":{"type":"start_immediately"},"deliveryIntent":"auto"})).unwrap(),
        (Mode::Queue, None)
    );
    let options = |mode| dispatch_options(&json!({"dispatchMode": mode}));
    assert_eq!(
        options(json!({"type":"queue_after_active"})).unwrap(),
        (Mode::Queue, None)
    );
    assert_eq!(
        options(json!({"type":"restart_active","targetRunId":"r"})).unwrap(),
        (Mode::Restart, Some("r".into()))
    );
    for mode in [
        json!(null),
        json!({}),
        json!({"type":"steer_active"}),
        json!({"type":"queue_after_active","targetRunId":"r"}),
    ] {
        assert!(options(mode).is_err());
    }
}

#[test]
fn dispatch_modes_round_trip() {
    for mode in [Mode::Start, Mode::Queue, Mode::Steer, Mode::Restart, Mode::Defer] {
        assert_eq!(Mode::parse(mode.name()), Some(mode));
    }
    assert_eq!(Mode::parse("later"), None);
}

#[test]
fn a_free_thread_starts_the_run() {
    for mode in [Mode::Start, Mode::Queue, Mode::Steer, Mode::Restart] {
        assert_eq!(plan(mode, None, None, false, false), Plan::Start, "{mode:?}");
    }
    assert_eq!(plan(Mode::Defer, None, None, false, false), Plan::Prepare);
}

#[test]
fn a_busy_thread_follows_the_mode() {
    let active = Some("r1");
    assert_eq!(
        plan(Mode::Start, active, None, false, false),
        Plan::Enqueue { first: true }
    );
    assert_eq!(
        plan(Mode::Queue, active, None, true, false),
        Plan::Enqueue { first: false }
    );
    assert_eq!(plan(Mode::Steer, active, None, false, false), Plan::Steer("r1".into()));
    assert_eq!(
        plan(Mode::Restart, active, None, false, false),
        Plan::Restart("r1".into())
    );
    assert_eq!(plan(Mode::Defer, active, None, false, false), Plan::Prepare);
}

#[test]
fn queue_mode_waits_behind_queued_or_held_runs() {
    assert_eq!(
        plan(Mode::Queue, None, None, true, false),
        Plan::Enqueue { first: false }
    );
    assert_eq!(
        plan(Mode::Queue, None, None, false, true),
        Plan::Enqueue { first: false }
    );
}

#[test]
fn every_run_command_is_a_client_command() {
    for kind in TYPES {
        assert!(!kind.internal && !kind.creates_thread, "{}", kind.name);
    }
}

mod pipeline {
    use std::path::PathBuf;

    use moqui_core::entity::{EntityFacade, EntityValue};
    use moqui_lib::object::Value;
    use serde_json::{json, Value as Json};

    use crate::command::dispatch;
    use crate::run::{effects, APPROVAL, CANCELED, COMPLETED, INPUT, PREPARED, QUEUED, RUN, SUBMITTED, WORKING};
    use crate::support::text_of;

    const USER: &str = "U1";

    fn facade() -> EntityFacade {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
        moqui_core::testing::open_groups_with_components("logging", &[dir])
    }

    fn send(facade: &EntityFacade, id: &str, mut command: Json) -> Result<Json, String> {
        command["commandId"] = json!(id);
        command["threadId"] = json!("C1");
        dispatch(facade, USER, &command, false)
            .map(|receipt| receipt.result)
            .map_err(|err| format!("{}: {}", err.code, err.message))
    }

    fn thread(facade: &EntityFacade) {
        send(
            facade,
            "c-create",
            json!({"type": "thread.create", "title": "t", "modelSelection": {"instanceId": "codex", "model": "m"}}),
        )
        .unwrap();
    }

    fn run(facade: &EntityFacade, run_id: &str) -> EntityValue {
        facade
            .find(RUN)
            .unwrap()
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap()
    }

    fn status(facade: &EntityFacade, run_id: &str) -> String {
        text_of(&run(facade, run_id), "statusId").unwrap_or_default()
    }

    fn set_status(facade: &EntityFacade, run_id: &str, status: &str) {
        let mut row = run(facade, run_id);
        row.set("statusId", Value::string(status));
        row.update(facade).unwrap();
    }

    fn effect_types(facade: &EntityFacade) -> Vec<String> {
        let rows = facade
            .find("moqui.agent.code.AgentCodeEffect")
            .unwrap()
            .order_by("effectId", false)
            .disable_authz()
            .list()
            .unwrap();
        rows.iter().filter_map(|row| text_of(row, "effectType")).collect()
    }

    fn id(result: &Json, field: &str) -> String {
        result[field].as_str().unwrap_or_default().to_string()
    }

    #[test]
    fn a_message_on_a_free_thread_starts_a_run() {
        let facade = facade();
        thread(&facade);
        let result = send(&facade, "c-1", json!({"type": "message.dispatch", "text": "hello"})).unwrap();
        let run_id = id(&result, "runId");
        assert_eq!(result["dispatchMode"], json!("steer_active"));
        assert_eq!(status(&facade, &run_id), SUBMITTED);
        let row = run(&facade, &run_id);
        assert_eq!(text_of(&row, "providerInstanceId").as_deref(), Some("codex"));
        assert_eq!(text_of(&row, "harnessModel").as_deref(), Some("m"));
        assert_eq!(text_of(&row, "externalHarnessId").as_deref(), Some("codex"));
        assert_eq!(effect_types(&facade), vec![effects::START.to_string()]);
        // the same command id answers its receipt and writes no second run
        let again = send(&facade, "c-1", json!({"type": "message.dispatch", "text": "hello"})).unwrap();
        assert_eq!(id(&again, "runId"), run_id);
        assert_eq!(facade.find(RUN).unwrap().disable_authz().list().unwrap().len(), 1);
    }

    #[test]
    fn a_busy_thread_steers_queues_or_restarts() {
        let facade = facade();
        thread(&facade);
        let first = id(
            &send(&facade, "c-1", json!({"type": "message.dispatch", "text": "one"})).unwrap(),
            "runId",
        );
        set_status(&facade, &first, WORKING);

        let steer = send(
            &facade,
            "c-2",
            json!({"type": "message.dispatch", "messageId":"wire-steer", "text": "  more \n"}),
        )
        .unwrap();
        assert_eq!(id(&steer, "runId"), first);
        let input = facade
            .find(INPUT)
            .unwrap()
            .eq("inputId", Value::string(id(&steer, "inputId")))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(text_of(&input, "inputKindEnumId").as_deref(), Some("AgikSteer"));
        assert_eq!(
            crate::support::body_of(&input, "messageText").as_deref(),
            Some("  more \n")
        );

        let queued = send(
            &facade,
            "c-3",
            json!({"type": "message.dispatch", "text": "later", "dispatchMode": {"type":"queue_after_active"}}),
        )
        .unwrap();
        let second = id(&queued, "runId");
        assert_eq!(status(&facade, &second), QUEUED);

        let stale = send(
            &facade,
            "c-stale",
            json!({"type": "message.dispatch", "text": "stale",
            "dispatchMode": {"type": "steer_active", "targetRunId": "missing"}}),
        );
        assert!(stale.is_err());

        let restart = send(
            &facade,
            "c-4",
            json!({"type": "message.dispatch", "text": "now", "dispatchMode": {"type":"restart_active", "targetRunId":first}}),
        )
        .unwrap();
        let third = id(&restart, "runId");
        assert_eq!(status(&facade, &third), QUEUED);
        assert_eq!(text_of(&run(&facade, &first), "cancelRequested").as_deref(), Some("Y"));
        // the restart's run is first in the queue
        let key = |run_id: &str| text_of(&run(&facade, run_id), "queueOrderKey").unwrap();
        assert!(key(&third) < key(&second));

        let types = effect_types(&facade);
        assert_eq!(
            types,
            [effects::START, effects::STEER, effects::INTERRUPT]
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );

        let deferred = send(
            &facade,
            "c-5",
            json!({"type": "message.dispatch", "text": "x", "dispatchMode": "defer_start"}),
        )
        .unwrap();
        assert_eq!(status(&facade, &id(&deferred, "runId")), PREPARED);
    }

    #[test]
    fn a_child_cannot_receive_a_top_level_steer() {
        let facade = facade();
        thread(&facade);
        let dispatch = |id| {
            send(
                &facade,
                id,
                json!({"type":"message.dispatch","text":"run","dispatchMode":{"type":"queue_after_active"}}),
            )
            .unwrap()
        };
        let parent = id(&dispatch("parent"), "runId");
        set_status(&facade, &parent, WORKING);
        let child = id(&dispatch("child"), "runId");
        let mut row = run(&facade, &child);
        row.set("parentRunId", Value::string(&parent));
        row.set("statusId", Value::string(WORKING));
        row.update(&facade).unwrap();
        let outcome = send(
            &facade,
            "bad-target",
            json!({"type":"message.dispatch","text":"no","dispatchMode":{"type":"steer_active","targetRunId":child}}),
        );
        assert!(outcome.is_err());
        assert_eq!(facade.find(INPUT).unwrap().disable_authz().count().unwrap(), 0);
    }

    #[test]
    fn a_steer_after_the_turn_ended_becomes_one_follow_up_run() {
        let facade = facade();
        thread(&facade);
        let first = id(
            &send(&facade, "c-1", json!({"type": "message.dispatch", "text": "one"})).unwrap(),
            "runId",
        );
        set_status(&facade, &first, WORKING);
        let steer = send(
            &facade,
            "c-2",
            json!({"type": "message.dispatch", "messageId":"wire-steer", "text": "  more \n"}),
        )
        .unwrap();
        let effect = crate::effect::Effect {
            effect_id: "E9".to_string(),
            effect_type: effects::STEER.to_string(),
            conversation_id: Some("C1".to_string()),
            payload: json!({"runId": first, "inputId": id(&steer, "inputId"), "messageId": id(&steer, "messageId")}),
            attempt: 1,
        };
        // while the run is active the outbox tries again
        assert!(!effects::late_steer(&facade, &effect, &first, &id(&steer, "inputId")).unwrap());
        set_status(&facade, &first, COMPLETED);
        for _ in 0..2 {
            assert!(effects::late_steer(&facade, &effect, &first, &id(&steer, "inputId")).unwrap());
        }
        let runs = facade
            .find(RUN)
            .unwrap()
            .order_by("agentRunId", false)
            .disable_authz()
            .list()
            .unwrap();
        assert_eq!(runs.len(), 2, "one follow-up run, also on a retry");
        let follow_up = runs
            .iter()
            .filter_map(|row| text_of(row, "agentRunId"))
            .find(|run_id| *run_id != first)
            .unwrap();
        assert_eq!(status(&facade, &follow_up), SUBMITTED);
        let snapshot = crate::thread::snapshot(&facade, USER, "C1").unwrap().unwrap();
        assert_eq!(snapshot["messages"][1]["clientMessageId"], "wire-steer");
        assert_eq!(snapshot["messages"][1]["parts"][0]["text"], "  more \n");
        let messages = |run_id: &str| {
            facade
                .find(crate::run::MESSAGE)
                .unwrap()
                .eq("agentRunId", Value::string(run_id))
                .disable_authz()
                .list()
                .unwrap()
                .len()
        };
        assert_eq!(messages(&first), 1, "the steer's message left the ended run");
        assert_eq!(messages(&follow_up), 1);
    }

    #[test]
    fn the_queue_commands_hold_cancel_and_reorder() {
        let facade = facade();
        thread(&facade);
        let first = id(
            &send(&facade, "c-1", json!({"type": "message.dispatch", "text": "one"})).unwrap(),
            "runId",
        );
        set_status(&facade, &first, WORKING);
        let mode = json!("queue_after_active");
        let a = id(
            &send(
                &facade,
                "c-2",
                json!({"type": "message.dispatch", "text": "a", "dispatchMode": mode}),
            )
            .unwrap(),
            "runId",
        );
        let b = id(
            &send(
                &facade,
                "c-3",
                json!({"type": "message.dispatch", "text": "b", "dispatchMode": mode}),
            )
            .unwrap(),
            "runId",
        );

        send(
            &facade,
            "c-4",
            json!({"type": "queued-run.reorder", "runId": b, "beforeRunId": a}),
        )
        .unwrap();
        let key = |run_id: &str| text_of(&run(&facade, run_id), "queueOrderKey").unwrap();
        assert!(key(&b) < key(&a));

        send(
            &facade,
            "c-5",
            json!({"type": "run.interrupt", "runId": first, "holdQueue": true}),
        )
        .unwrap();
        assert_eq!(text_of(&run(&facade, &a), "queueHeld").as_deref(), Some("Y"));
        assert_eq!(text_of(&run(&facade, &first), "cancelRequested").as_deref(), Some("Y"));

        send(&facade, "c-6", json!({"type": "queue.resume"})).unwrap();
        assert_eq!(text_of(&run(&facade, &a), "queueHeld").as_deref(), Some("N"));

        send(&facade, "c-7", json!({"type": "queued-run.cancel", "runId": a})).unwrap();
        assert_eq!(status(&facade, &a), CANCELED);
        let err = send(&facade, "c-8", json!({"type": "queued-run.cancel", "runId": a})).unwrap_err();
        assert!(err.starts_with("conflict"), "{err}");

        let busy = send(&facade, "c-9", json!({"type": "provider-session.detach"})).unwrap_err();
        assert!(busy.starts_with("conflict"), "{busy}");
    }

    #[test]
    fn an_answer_is_written_once_and_sent_by_an_effect() {
        let facade = facade();
        thread(&facade);
        let run_id = id(
            &send(&facade, "c-1", json!({"type": "message.dispatch", "text": "one"})).unwrap(),
            "runId",
        );
        let mut approval = facade.make_value(APPROVAL).unwrap();
        approval.set("agentApprovalId", Value::string("A1"));
        approval.set("agentRunId", Value::string(&run_id));
        approval.set("statusId", Value::string("AgaPending"));
        approval.set("harnessRequestRef", Value::string("q1"));
        approval.create(&facade).unwrap();

        let bad = send(
            &facade,
            "c-2",
            json!({"type": "runtime-request.respond", "requestId": "A1", "decision": "maybe"}),
        )
        .unwrap_err();
        assert!(bad.starts_with("invalid"), "{bad}");
        send(
            &facade,
            "c-3",
            json!({"type": "runtime-request.respond", "requestId": "A1", "decision": "deny", "feedback": "no"}),
        )
        .unwrap();
        let row = facade
            .find(APPROVAL)
            .unwrap()
            .eq("agentApprovalId", Value::string("A1"))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(text_of(&row, "statusId").as_deref(), Some("AgaRejected"));
        assert_eq!(text_of(&row, "feedback").as_deref(), Some("no"));
        assert_eq!(effect_types(&facade).last().map(String::as_str), Some(effects::RESPOND));
        let twice = send(
            &facade,
            "c-4",
            json!({"type": "runtime-request.respond", "requestId": "A1", "decision": "allow"}),
        )
        .unwrap_err();
        assert!(twice.starts_with("conflict"), "{twice}");
    }

    #[test]
    fn a_native_thread_takes_no_harness_dispatch() {
        let facade = facade();
        send(
            &facade,
            "c-create",
            json!({"type": "thread.create", "title": "t", "modelSelection": {"instanceId": "native", "model": "gpt"}}),
        )
        .unwrap();
        let err = send(&facade, "c-1", json!({"type": "message.dispatch", "text": "hello"})).unwrap_err();
        assert!(err.starts_with("invalid"), "{err}");
    }

    #[test]
    fn a_thread_starts_only_in_a_project_the_user_works_in() {
        let facade = facade();
        let mut project = facade.make_value("moqui.agent.code.AgentProject").unwrap();
        project.set("projectId", Value::string("PR1"));
        project.create(&facade).unwrap();
        let create = |id: &str| {
            dispatch(
                &facade,
                USER,
                &json!({"type": "thread.create", "commandId": id, "threadId": id, "projectId": "PR1"}),
                false,
            )
            .map_err(|err| err.code)
        };
        // no member row: the project is not there for the user
        assert_eq!(create("c-none").unwrap_err(), "not_found");
        let mut member = facade.make_value("moqui.agent.code.AgentProjectMember").unwrap();
        member.set("projectId", Value::string("PR1"));
        member.set("userId", Value::string(USER));
        member.set("roleEnumId", Value::string("AgpmViewer"));
        member.create(&facade).unwrap();
        assert_eq!(create("c-viewer").unwrap_err(), "not_found");
        member.set("roleEnumId", Value::string("AgpmMember"));
        member.update(&facade).unwrap();
        assert!(create("c-member").is_ok());
    }
}
