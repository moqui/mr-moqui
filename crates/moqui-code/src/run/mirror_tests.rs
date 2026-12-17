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

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use super::*;
use crate::driver::TurnEnd;
use crate::run::{APPROVAL, COMPLETED, INPUT_REQUIRED, MESSAGE, PART, RUN, RUN_EVENT, SUBMITTED, TOOL_CALL, WORKING};

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn create(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let mut row = facade.make_value(entity).unwrap();
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.create(facade).unwrap();
}

fn setup(facade: &EntityFacade, max_tokens: Option<i64>) -> RunTarget {
    create(
        facade,
        CONVERSATION,
        &[
            ("conversationId", Value::string("C1")),
            ("statusId", Value::string("AgcActive")),
            ("lastMessageSeq", Value::I64(0)),
        ],
    );
    let mut run = vec![
        ("agentRunId", Value::string("R1")),
        ("conversationId", Value::string("C1")),
        ("statusId", Value::string(SUBMITTED)),
        ("cancelRequested", Value::string("N")),
        ("lastEventSeq", Value::I64(0)),
    ];
    if let Some(max) = max_tokens {
        run.push(("maxTokens", Value::I64(max)));
    }
    create(facade, RUN, &run);
    RunTarget {
        run_id: "R1".into(),
        conversation_id: "C1".into(),
        user_id: "U1".into(),
        harness_session_id: "S1".into(),
        harness_thread_id: "T1".into(),
        attempt_seq: 1,
        lease: None,
    }
}

fn run(facade: &EntityFacade) -> moqui_core::entity::EntityValue {
    facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("R1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

fn count(facade: &EntityFacade, entity: &str) -> usize {
    facade.find(entity).unwrap().disable_authz().list().unwrap().len()
}

#[test]
fn a_delta_is_live_and_writes_nothing() {
    let facade = facade();
    let target = setup(&facade, None);
    let applied = apply(
        &facade,
        &target,
        &HarnessEvent::MessageDelta {
            item_ref: "m1".into(),
            text: "he".into(),
        },
    )
    .unwrap();
    assert_eq!(
        applied.live.as_ref().and_then(|live| live.get("type")),
        Some(&json!("text.delta"))
    );
    assert_eq!(applied.event_seq, None);
    assert_eq!(count(&facade, RUN_EVENT), 0);
    assert_eq!(text_of(&run(&facade), "statusId").as_deref(), Some(SUBMITTED));
}

#[test]
fn a_turn_writes_messages_tools_and_its_end() {
    let facade = facade();
    let target = setup(&facade, None);
    let done = HarnessEvent::MessageDone {
        item_ref: "m1".into(),
        text: "hello".into(),
    };
    apply(&facade, &target, &done).unwrap();
    assert_eq!(text_of(&run(&facade), "statusId").as_deref(), Some(WORKING));
    // the same item again is one part
    apply(&facade, &target, &done).unwrap();
    assert_eq!(count(&facade, PART), 1);
    assert_eq!(count(&facade, MESSAGE), 1);

    let call = HarnessEvent::ToolCall {
        item_ref: "t1".into(),
        name: "Bash".into(),
        input: json!({"command": "ls"}),
    };
    apply(&facade, &target, &call).unwrap();
    apply(&facade, &target, &call).unwrap();
    assert_eq!(count(&facade, TOOL_CALL), 1);
    let result = HarnessEvent::ToolResult {
        item_ref: "t1".into(),
        output: json!("a\nb"),
        is_error: false,
    };
    apply(&facade, &target, &result).unwrap();
    let tool = facade
        .find(TOOL_CALL)
        .unwrap()
        .eq("agentRunId", Value::string("R1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&tool, "statusId").as_deref(), Some("AgtcDone"));

    // a result whose call was not seen still gets a row
    apply(
        &facade,
        &target,
        &HarnessEvent::ToolResult {
            item_ref: "t2".into(),
            output: json!("x"),
            is_error: true,
        },
    )
    .unwrap();
    assert_eq!(count(&facade, TOOL_CALL), 2);

    apply(
        &facade,
        &target,
        &HarnessEvent::Usage {
            input_tokens: 10,
            output_tokens: 5,
            cost_usd: None,
        },
    )
    .unwrap();
    apply(
        &facade,
        &target,
        &HarnessEvent::Usage {
            input_tokens: 1,
            output_tokens: 2,
            cost_usd: Some(0.1),
        },
    )
    .unwrap();
    let row = run(&facade);
    assert_eq!(int_of(&row, "inputTokens"), Some(11));
    assert_eq!(int_of(&row, "outputTokens"), Some(7));

    let applied = apply(
        &facade,
        &target,
        &HarnessEvent::TurnDone {
            reason: TurnEnd::Completed,
            detail: None,
        },
    )
    .unwrap();
    assert_eq!(applied.ended, Some(COMPLETED));
    let row = run(&facade);
    assert_eq!(text_of(&row, "statusId").as_deref(), Some(COMPLETED));
    // every applied event but the deltas has its sequence number
    assert_eq!(int_of(&row, "lastEventSeq"), Some(9));
    assert_eq!(count(&facade, RUN_EVENT), 9);

    // a late end does not move an ended run
    let late = apply(
        &facade,
        &target,
        &HarnessEvent::TurnDone {
            reason: TurnEnd::Failed,
            detail: None,
        },
    )
    .unwrap();
    assert_eq!(late.ended, None);
    assert_eq!(text_of(&run(&facade), "statusId").as_deref(), Some(COMPLETED));
}

#[test]
fn an_approval_waits_and_expires_at_the_end() {
    let facade = facade();
    let target = setup(&facade, None);
    let ask = HarnessEvent::Approval {
        request_ref: "q1".into(),
        tool: "Bash".into(),
        input: json!({"command": "rm x"}),
    };
    apply(&facade, &target, &ask).unwrap();
    apply(&facade, &target, &ask).unwrap();
    assert_eq!(count(&facade, APPROVAL), 1);
    assert_eq!(text_of(&run(&facade), "statusId").as_deref(), Some(INPUT_REQUIRED));
    let applied = apply(
        &facade,
        &target,
        &HarnessEvent::TurnDone {
            reason: TurnEnd::Interrupted,
            detail: None,
        },
    )
    .unwrap();
    assert_eq!(applied.ended, Some(crate::run::INTERRUPTED));
    let approval = facade
        .find(APPROVAL)
        .unwrap()
        .eq("agentRunId", Value::string("R1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&approval, "statusId").as_deref(), Some("AgaExpired"));
}

#[test]
fn usage_over_the_budget_asks_for_an_interrupt() {
    let facade = facade();
    let target = setup(&facade, Some(100));
    let under = apply(
        &facade,
        &target,
        &HarnessEvent::Usage {
            input_tokens: 40,
            output_tokens: 10,
            cost_usd: None,
        },
    )
    .unwrap();
    assert!(!under.interrupt);
    let over = apply(
        &facade,
        &target,
        &HarnessEvent::Usage {
            input_tokens: 40,
            output_tokens: 20,
            cost_usd: None,
        },
    )
    .unwrap();
    assert!(over.interrupt);
}

#[test]
fn cut_keeps_whole_characters() {
    assert_eq!(cut("abc", 5), "abc");
    assert_eq!(cut("aé", 2), "a");
}

#[test]
fn takeover_fences_the_old_supervisors_deltas_and_terminal_writes() {
    let facade = facade();
    let mut target = setup(&facade, None);
    let now = moqui_core::cluster::db_now(&facade);
    let first = crate::run::lease::claim(&facade, "R1", "worker", 60000, now)
        .unwrap()
        .unwrap();
    target.lease = Some(("worker".to_string(), first));
    let delta = HarnessEvent::MessageDelta {
        item_ref: "m".into(),
        text: "late".into(),
    };
    assert!(apply(&facade, &target, &delta).unwrap().live.is_some());
    let next = crate::run::lease::claim(&facade, "R1", "worker", 60000, now + 60000)
        .unwrap()
        .unwrap();
    assert_ne!(next, first);
    let done = HarnessEvent::TurnDone {
        reason: TurnEnd::Completed,
        detail: None,
    };
    for event in [delta, done] {
        assert!(apply(&facade, &target, &event)
            .unwrap_err()
            .to_string()
            .contains("STALE_LEASE"));
    }
    assert_eq!(count(&facade, RUN_EVENT), 0);
    assert_eq!(text_of(&run(&facade), "statusId").as_deref(), Some(SUBMITTED));
}
