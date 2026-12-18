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

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::object::Value;

use super::*;
use crate::run::{SESSION, WORKING};

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn create(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut row = facade.make_value(entity).unwrap();
    for (name, value) in fields {
        if let Ok(number) = value.parse::<i64>() {
            row.set(*name, Value::I64(number));
        } else {
            row.set(*name, Value::string(*value));
        }
    }
    row.create(facade).unwrap();
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> EntityValue {
    facade
        .find(entity)
        .unwrap()
        .eq(field, Value::string(id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

/// A thread whose session died with a working run: `host` is the session's member, `turn_ref` whether the turn
/// reached the harness, `attempts` how many tries the run had.
fn setup(facade: &EntityFacade, host: &str, turn_ref: bool, attempts: i64) {
    create(
        facade,
        crate::shell::CONVERSATION,
        &[("conversationId", "C1"), ("statusId", "AgcActive")],
    );
    let mut session = vec![("harnessSessionId", "S1"), ("statusId", "AghsRunning")];
    if !host.is_empty() {
        session.push(("hostInstanceId", host));
    }
    create(facade, SESSION, &session);
    create(
        facade,
        HARNESS_THREAD,
        &[
            ("harnessThreadId", "T1"),
            ("conversationId", "C1"),
            ("harnessSessionId", "S1"),
            ("statusId", "AghtActive"),
            ("nativeRef", "native-1"),
        ],
    );
    create(
        facade,
        RUN,
        &[
            ("agentRunId", "R1"),
            ("conversationId", "C1"),
            ("harnessThreadId", "T1"),
            ("statusId", WORKING),
            ("userId", "U1"),
        ],
    );
    for seq in 1..=attempts {
        let seq_text = seq.to_string();
        let mut attempt = vec![
            ("runId", "R1"),
            ("attemptSeq", seq_text.as_str()),
            ("statusId", WORKING),
        ];
        if turn_ref {
            attempt.push(("harnessTurnRef", "turn-1"));
        }
        create(facade, ATTEMPT, &attempt);
    }
    create(
        facade,
        APPROVAL,
        &[
            ("agentApprovalId", "A1"),
            ("agentRunId", "R1"),
            ("statusId", "AgaPending"),
            ("harnessRequestRef", "q1"),
        ],
    );
}

#[test]
fn the_action_follows_the_turn_ref_and_the_tries() {
    assert_eq!(action(false, 1, false), SUBMITTED);
    assert_eq!(action(true, 1, true), SUBMITTED);
    assert_eq!(action(true, 1, false), INTERRUPTED);
    assert_eq!(action(true, 3, true), INTERRUPTED);
    assert_eq!(action(false, 3, true), INTERRUPTED);
}

#[test]
fn a_dead_session_is_stopped_and_its_run_starts_again() {
    let facade = facade();
    setup(&facade, "", true, 1);
    let report = recover(&facade, "node-a", true).unwrap();
    assert_eq!(
        report,
        Report {
            sessions: 1,
            restarted: 1,
            interrupted: 0,
            not_resumable: 1,
            queues: 0
        }
    );
    assert_eq!(
        text_of(&one(&facade, SESSION, "harnessSessionId", "S1"), "statusId").as_deref(),
        Some("AghsStopped")
    );
    let thread = one(&facade, HARNESS_THREAD, "harnessThreadId", "T1");
    assert_eq!(text_of(&thread, "statusId").as_deref(), Some("AghtIdle"));
    assert_eq!(text_of(&thread, "nativeRef").as_deref(), Some("native-1"));
    assert_eq!(
        text_of(&one(&facade, RUN, "agentRunId", "R1"), "statusId").as_deref(),
        Some(SUBMITTED)
    );
    assert_eq!(
        text_of(&one(&facade, APPROVAL, "agentApprovalId", "A1"), "notResumable").as_deref(),
        Some("Y")
    );
    let effects = facade
        .find("moqui.agent.code.AgentCodeEffect")
        .unwrap()
        .disable_authz()
        .list()
        .unwrap();
    assert_eq!(effects.len(), 1);
    // a second pass finds nothing to do
    assert_eq!(recover(&facade, "node-a", true).unwrap(), Report::default());
}

#[test]
fn without_continuation_the_run_is_interrupted() {
    let facade = facade();
    setup(&facade, "node-a", true, 1);
    let report = recover(&facade, "node-a", false).unwrap();
    assert_eq!(report.interrupted, 1);
    let run = one(&facade, RUN, "agentRunId", "R1");
    assert_eq!(text_of(&run, "statusId").as_deref(), Some(INTERRUPTED));
    assert_eq!(text_of(&run, "statusReason").as_deref(), Some("restart"));
}

#[test]
fn a_run_out_of_tries_ends_with_restart_loop() {
    let facade = facade();
    setup(&facade, "node-a", true, 3);
    recover(&facade, "node-a", true).unwrap();
    let run = one(&facade, RUN, "agentRunId", "R1");
    assert_eq!(text_of(&run, "statusId").as_deref(), Some(INTERRUPTED));
    assert_eq!(text_of(&run, "errorCode").as_deref(), Some("restart_loop"));
}

#[test]
fn another_members_session_is_left_alone() {
    let facade = facade();
    setup(&facade, "node-b", true, 1);
    let report = recover(&facade, "node-a", true).unwrap();
    assert_eq!(report.sessions, 0);
    assert_eq!(
        text_of(&one(&facade, SESSION, "harnessSessionId", "S1"), "statusId").as_deref(),
        Some("AghsRunning")
    );
}

/// Plan NC-1 `queued_after_subagent`: a child run never holds the thread queue, so a queued run never waits with no
/// active top-level run, whichever of the parent and the child ends first.
#[test]
fn queued_after_subagent() {
    let facade = facade();
    create(
        &facade,
        crate::shell::CONVERSATION,
        &[("conversationId", "C2"), ("statusId", "AgcActive")],
    );
    let run = |id: &str, status: &str, parent: Option<&str>| {
        let mut fields = vec![("agentRunId", id), ("conversationId", "C2"), ("statusId", status)];
        if let Some(parent) = parent {
            fields.push(("parentRunId", parent));
        }
        create(&facade, RUN, &fields);
    };
    let set = |id: &str, status: &str| {
        let mut row = one(&facade, RUN, "agentRunId", id);
        row.set("statusId", Value::string(status));
        row.update(&facade).unwrap();
    };
    // the parent turn starts a subagent, and a message is queued at once
    run("P", WORKING, None);
    run("K", WORKING, Some("P"));
    run("Q", QUEUED, None);
    assert_eq!(stalled_queues(&facade).unwrap(), Vec::<String>::new());
    // the parent ends while the child runs: the queue must start
    set("P", "AgrCompleted");
    assert_eq!(stalled_queues(&facade).unwrap(), vec!["C2".to_string()]);
    let report = recover(&facade, "node-a", true).unwrap();
    assert_eq!(report.queues, 1);
    let effects = facade
        .find("moqui.agent.code.AgentCodeEffect")
        .unwrap()
        .eq("effectType", Value::string(effects::QUEUE_NEXT))
        .disable_authz()
        .list()
        .unwrap();
    assert_eq!(effects.iter().count(), 1);
    // the child ends last: nothing changes for the queue
    set("K", "AgrCompleted");
    assert_eq!(stalled_queues(&facade).unwrap(), vec!["C2".to_string()]);
    // the child ends first, then the parent
    set("Q", "AgrCompleted");
    run("P2", WORKING, None);
    run("K2", WORKING, Some("P2"));
    run("Q2", QUEUED, None);
    set("K2", "AgrCompleted");
    assert_eq!(stalled_queues(&facade).unwrap(), Vec::<String>::new());
    set("P2", "AgrCompleted");
    assert_eq!(stalled_queues(&facade).unwrap(), vec!["C2".to_string()]);
    // a held queue waits on purpose
    let mut row = one(&facade, RUN, "agentRunId", "Q2");
    row.set("queueHeld", Value::string("Y"));
    row.update(&facade).unwrap();
    assert_eq!(stalled_queues(&facade).unwrap(), Vec::<String>::new());
}

#[test]
fn a_legacy_binding_never_starts_a_second_executor() {
    let facade = facade();
    setup(&facade, "", false, 1);
    let mut row = one(&facade, RUN, "agentRunId", "R1");
    row.set("durableJobRunId", Value::string("legacy"));
    row.update(&facade).unwrap();
    assert_eq!(recover(&facade, "node-a", true).unwrap().restarted, 0);
    assert_eq!(
        text_of(&one(&facade, RUN, "agentRunId", "R1"), "statusId").as_deref(),
        Some(WORKING)
    );
}

#[test]
fn recovery_cannot_settle_after_another_worker_claims() {
    let facade = facade();
    setup(&facade, "", false, 1);
    let stale = one(&facade, RUN, "agentRunId", "R1");
    assert!(crate::run::lease::claim(&facade, "R1", "node-b", 60000, 100)
        .unwrap()
        .is_some());
    let mut report = Report::default();
    recover_run(&facade, &stale, true, 101, &mut report).unwrap();
    assert_eq!(report, Report::default());
    assert_eq!(
        text_of(&one(&facade, RUN, "agentRunId", "R1"), "leaseOwner").as_deref(),
        Some("node-b")
    );
}

#[test]
fn an_expired_snapshot_cannot_take_a_renewed_lease_even_at_the_same_generation() {
    let facade = facade();
    setup(&facade, "node-a", false, 1);
    let generation = super::super::lease::claim(&facade, "R1", "node-a", 60_000, 100)
        .unwrap()
        .unwrap();
    let stale = one(&facade, RUN, "agentRunId", "R1");
    assert!(super::super::lease::renew(&facade, "R1", "node-a", generation, 60_000, 50_000).unwrap());
    let mut report = Report::default();
    recover_run(&facade, &stale, true, 60_100, &mut report).unwrap();
    assert_eq!(report, Report::default());
    assert!(super::super::lease::held(&facade, "R1", "node-a", generation, 60_100).unwrap());
    assert_eq!(recover_expired(&facade, "node-b", true, 110_000).unwrap().restarted, 1);
    // A second worker saw the same stale page. Only the first creates a start effect.
    recover_run(&facade, &stale, true, 110_000, &mut report).unwrap();
    assert_eq!(report, Report::default());
    assert_eq!(
        facade
            .find("moqui.agent.code.AgentCodeEffect")
            .unwrap()
            .disable_authz()
            .count()
            .unwrap(),
        1
    );
}

#[test]
fn a_canceled_expired_harness_run_is_interrupted_without_dispatch() {
    let facade = facade();
    setup(&facade, "node-a", true, 1);
    super::super::lease::claim(&facade, "R1", "node-a", 60_000, 100)
        .unwrap()
        .unwrap();
    let mut row = one(&facade, RUN, "agentRunId", "R1");
    row.set("cancelRequested", Value::string("Y"));
    row.update(&facade).unwrap();
    let report = recover_expired(&facade, "node-b", true, 60_100).unwrap();
    assert_eq!(report.interrupted, 1);
    assert_eq!(report.restarted, 0);
    assert_eq!(
        text_of(&one(&facade, RUN, "agentRunId", "R1"), "statusReason").as_deref(),
        Some("canceled")
    );
    assert_eq!(
        facade
            .find("moqui.agent.code.AgentCodeEffect")
            .unwrap()
            .disable_authz()
            .count()
            .unwrap(),
        0
    );
    assert_eq!(
        recover_expired(&facade, "node-c", true, 60_101).unwrap(),
        Report::default()
    );
}
