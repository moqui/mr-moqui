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

//! Retention of conversations and runs (`clean#AgentData`), on the in-memory database.

use std::time::{Duration, Instant};

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use crate::retention::{clean, Cleaned, Retention};

const DAY: i64 = 86_400_000;
const FACET: &str = "moqui.agent.AgentSelfAuditFacet";

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.create(facade).unwrap();
}

fn s(text: &str) -> Value {
    Value::string(text)
}

fn days_ago(days: i64) -> Value {
    moqui_core::user::stamp_value(now() - days * DAY)
}

fn exists(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> bool {
    facade.find(entity).unwrap().eq(field, s(id)).count().unwrap() > 0
}

/// A conversation whose last message was `age` days ago, with one run in `status` and that run's children.
fn conversation(facade: &EntityFacade, id: &str, age: i64, status: &str) {
    let run = format!("{id}_R");
    row(
        facade,
        "moqui.agent.AgentConversation",
        &[
            ("conversationId", s(id)),
            ("statusId", s("AgcActive")),
            ("createdDate", days_ago(age + 1)),
            ("lastMessageDate", days_ago(age)),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentRun",
        &[
            ("agentRunId", s(&run)),
            ("conversationId", s(id)),
            ("statusId", s(status)),
            ("endedDate", days_ago(age)),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentRunStep",
        &[("agentRunId", s(&run)), ("stepSeq", Value::I64(1))],
    );
    row(
        facade,
        "moqui.agent.AgentRunEvent",
        &[("agentRunId", s(&run)), ("eventSeq", Value::I64(1))],
    );
    row(
        facade,
        "moqui.agent.AgentToolCall",
        &[("toolCallId", s(&format!("{id}_T"))), ("agentRunId", s(&run))],
    );
    row(
        facade,
        "moqui.agent.AgentApproval",
        &[("agentApprovalId", s(&format!("{id}_A"))), ("agentRunId", s(&run))],
    );
    row(
        facade,
        "moqui.agent.AgentMessage",
        &[
            ("agentMessageId", s(&format!("{id}_M"))),
            ("conversationId", s(id)),
            ("agentRunId", s(&run)),
            ("messageSeq", Value::I64(1)),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentMessagePart",
        &[("agentMessageId", s(&format!("{id}_M"))), ("partSeq", Value::I64(1))],
    );
    row(
        facade,
        crate::approval::grant::GRANT,
        &[
            ("agentDocumentGrantId", s(&format!("{id}_G"))),
            ("conversationId", s(id)),
        ],
    );
    row(
        facade,
        crate::run::tasks::TASK,
        &[
            ("taskId", s(&format!("{id}_T"))),
            ("parentConversationId", s(id)),
            ("resultSummary", s("What a worker said")),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentArtifact",
        &[("agentArtifactId", s(&format!("{id}_F"))), ("conversationId", s(id))],
    );
    row(
        facade,
        "moqui.agent.AgentArtifactPart",
        &[("agentArtifactId", s(&format!("{id}_F"))), ("partSeq", Value::I64(1))],
    );
    row(
        facade,
        "moqui.agent.AgentAuditLog",
        &[
            ("auditLogId", s(&format!("{id}_L"))),
            ("conversationId", s(id)),
            ("agentRunId", s(&run)),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentLesson",
        &[("lessonId", s(&format!("{id}_N"))), ("conversationId", s(id))],
    );
}

fn lone_run(facade: &EntityFacade, id: &str, age: i64, status: &str) {
    row(
        facade,
        "moqui.agent.AgentRun",
        &[
            ("agentRunId", s(id)),
            ("statusId", s(status)),
            ("endedDate", days_ago(age)),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentRunEvent",
        &[("agentRunId", s(id)), ("eventSeq", Value::I64(1))],
    );
}

fn run_clean(facade: &EntityFacade, retention: Retention) -> Cleaned {
    clean(facade, None, retention, now(), Instant::now() + Duration::from_secs(60)).unwrap()
}

const DEFAULTS: Retention = Retention {
    run_days: 90,
    conversation_days: 365,
    private_days: 7,
};

#[test]
fn an_old_conversation_goes_with_what_it_wrote_and_the_audit_and_lessons_stay() {
    let facade = moqui_core::testing::open();
    conversation(&facade, "RT_OLD", 400, "AgrCompleted");
    conversation(&facade, "RT_NEW", 10, "AgrCompleted");
    for (id, run) in [("RT_LOOK", "RT_OLD_R"), ("RT_LOOK_NEW", "RT_NEW_R")] {
        row(
            &facade,
            "moqui.call.CallAssistLook",
            &[("callAssistLookId", s(id)), ("agentRunId", s(run))],
        );
    }
    let cleaned = run_clean(&facade, DEFAULTS);
    assert_eq!((cleaned.conversations, cleaned.runs, cleaned.failed), (1, 1, 0));
    assert!(exists(&facade, "moqui.call.CallAssistLook", "agentRunId", "RT_NEW_R"));
    assert!(!exists(
        &facade,
        "moqui.agent.AgentConversation",
        "conversationId",
        "RT_OLD"
    ));
    for (entity, field, id) in [
        ("moqui.agent.AgentRun", "agentRunId", "RT_OLD_R"),
        ("moqui.agent.AgentRunStep", "agentRunId", "RT_OLD_R"),
        ("moqui.agent.AgentRunEvent", "agentRunId", "RT_OLD_R"),
        ("moqui.agent.AgentToolCall", "agentRunId", "RT_OLD_R"),
        ("moqui.call.CallAssistLook", "agentRunId", "RT_OLD_R"),
        ("moqui.agent.AgentApproval", "agentRunId", "RT_OLD_R"),
        ("moqui.agent.AgentMessage", "conversationId", "RT_OLD"),
        ("moqui.agent.AgentMessagePart", "agentMessageId", "RT_OLD_M"),
        ("moqui.agent.AgentArtifact", "conversationId", "RT_OLD"),
        (crate::approval::grant::GRANT, "conversationId", "RT_OLD"),
        (crate::run::tasks::TASK, "parentConversationId", "RT_OLD"),
        ("moqui.agent.AgentArtifactPart", "agentArtifactId", "RT_OLD_F"),
    ] {
        assert!(!exists(&facade, entity, field, id), "{entity} of RT_OLD is left");
    }
    assert!(exists(&facade, "moqui.agent.AgentAuditLog", "conversationId", "RT_OLD"));
    assert!(exists(&facade, "moqui.agent.AgentLesson", "conversationId", "RT_OLD"));
    assert!(exists(
        &facade,
        "moqui.agent.AgentConversation",
        "conversationId",
        "RT_NEW"
    ));
    assert!(exists(&facade, "moqui.agent.AgentMessage", "conversationId", "RT_NEW"));
}

#[test]
fn a_conversation_with_a_run_not_ended_or_cited_by_an_evaluation_is_kept() {
    let facade = moqui_core::testing::open();
    conversation(&facade, "RT_WORK", 400, "AgrWorking");
    conversation(&facade, "RT_PAUSE", 400, "AgrInputRequired");
    conversation(&facade, "RT_EVAL", 400, "AgrCompleted");
    row(
        &facade,
        "moqui.agent.AgentScore",
        &[("scoreId", s("RT_SCORE")), ("agentRunId", s("RT_EVAL_R"))],
    );
    let cleaned = run_clean(&facade, DEFAULTS);
    assert_eq!(cleaned.conversations, 0);
    for id in ["RT_WORK", "RT_PAUSE", "RT_EVAL"] {
        assert!(
            exists(&facade, "moqui.agent.AgentConversation", "conversationId", id),
            "{id}"
        );
        assert!(
            exists(&facade, "moqui.agent.AgentRun", "agentRunId", &format!("{id}_R")),
            "{id}"
        );
    }
}

#[test]
fn a_run_with_no_conversation_goes_after_its_days_once_it_ended() {
    let facade = moqui_core::testing::open();
    lone_run(&facade, "RT_LONE_OLD", 100, "AgrFailed");
    lone_run(&facade, "RT_LONE_NEW", 10, "AgrCompleted");
    lone_run(&facade, "RT_LONE_OPEN", 100, "AgrSubmitted");
    let cleaned = run_clean(&facade, DEFAULTS);
    assert_eq!((cleaned.conversations, cleaned.runs), (0, 1));
    assert!(!exists(&facade, "moqui.agent.AgentRun", "agentRunId", "RT_LONE_OLD"));
    assert!(!exists(
        &facade,
        "moqui.agent.AgentRunEvent",
        "agentRunId",
        "RT_LONE_OLD"
    ));
    assert!(exists(&facade, "moqui.agent.AgentRun", "agentRunId", "RT_LONE_NEW"));
    assert!(exists(&facade, "moqui.agent.AgentRun", "agentRunId", "RT_LONE_OPEN"));
}

#[test]
fn zero_days_keep_everything_and_a_passed_deadline_stops_early() {
    let facade = moqui_core::testing::open();
    conversation(&facade, "RT_KEEP", 4000, "AgrCompleted");
    lone_run(&facade, "RT_KEEP_RUN", 4000, "AgrCompleted");
    let kept = run_clean(
        &facade,
        Retention {
            run_days: 0,
            conversation_days: 0,
            private_days: 0,
        },
    );
    assert_eq!(kept, Cleaned::default());
    let stopped = clean(&facade, None, DEFAULTS, now(), Instant::now()).unwrap();
    assert!(stopped.stopped_early);
    assert_eq!(stopped.conversations, 0);
    assert!(exists(
        &facade,
        "moqui.agent.AgentConversation",
        "conversationId",
        "RT_KEEP"
    ));
}

/// Make the conversation private `age` days ago.
fn private(facade: &EntityFacade, id: &str, age: i64) {
    let mut row = facade
        .find("moqui.agent.AgentConversation")
        .unwrap()
        .eq("conversationId", s(id))
        .one()
        .unwrap()
        .unwrap();
    row.set("isPrivate", s("Y"));
    row.set("privateDate", days_ago(age));
    row.update(facade).unwrap();
}

#[test]
fn a_private_conversation_goes_after_its_days_with_its_workers_and_what_cites_it() {
    let facade = moqui_core::testing::open();
    conversation(&facade, "RT_PRIV", 10, "AgrCompleted");
    // what a self audit made of a conversation goes when it becomes private, and with it when it is deleted
    let facet = |id: &str| row(&facade, FACET, &[("conversationId", s(id)), ("wanted", s("a report"))]);
    let has_facet = |id: &str| exists(&facade, FACET, "conversationId", id);
    conversation(&facade, "RT_AUDITED", 1, "AgrCompleted");
    facet("RT_AUDITED");
    crate::retention::forget(&facade, "RT_AUDITED", "RT_USER").unwrap();
    assert!(!has_facet("RT_AUDITED"));
    facet("RT_PRIV");
    private(&facade, "RT_PRIV", 9);
    conversation(&facade, "RT_WORKER", 10, "AgrCompleted");
    let mut worker = facade
        .find("moqui.agent.AgentConversation")
        .unwrap()
        .eq("conversationId", s("RT_WORKER"))
        .one()
        .unwrap()
        .unwrap();
    worker.set("parentRunId", s("RT_PRIV_R"));
    worker.update(&facade).unwrap();
    // its days count from when it was made private, and an open one never waits less
    conversation(&facade, "RT_PRIV_TODAY", 300, "AgrCompleted");
    private(&facade, "RT_PRIV_TODAY", 0);
    conversation(&facade, "RT_PRIV_OPEN", 10, "AgrInputRequired");
    private(&facade, "RT_PRIV_OPEN", 9);
    conversation(&facade, "RT_PLAIN", 10, "AgrCompleted");
    for run in ["RT_PRIV_R", "RT_PLAIN_R"] {
        row(
            &facade,
            "moqui.agent.AgentScore",
            &[("scoreId", s(&format!("{run}_S"))), ("agentRunId", s(run))],
        );
    }
    let cleaned = run_clean(&facade, DEFAULTS);
    assert_eq!((cleaned.conversations, cleaned.runs, cleaned.failed), (2, 2, 0));
    let there = |id: &str| exists(&facade, "moqui.agent.AgentConversation", "conversationId", id);
    assert!(!there("RT_PRIV") && !there("RT_WORKER") && !has_facet("RT_PRIV"));
    assert!(there("RT_PRIV_TODAY") && there("RT_PRIV_OPEN") && there("RT_PLAIN"));
    assert!(!exists(&facade, "moqui.agent.AgentScore", "agentRunId", "RT_PRIV_R"));
    assert!(exists(&facade, "moqui.agent.AgentScore", "agentRunId", "RT_PLAIN_R"));
}

#[test]
fn a_conversation_made_private_keeps_only_the_lessons_an_administrator_approved() {
    let facade = moqui_core::testing::open();
    conversation(&facade, "RT_LESSONS", 1, "AgrCompleted");
    let lesson = |id: &str, conversation: &str, status: &str| {
        row(
            &facade,
            crate::memory::LESSON,
            &[
                ("lessonId", s(id)),
                ("lessonText", s("Use the Find button first")),
                ("skillName", s("data-reads")),
                ("authorUserId", s("RT_USER")),
                ("triggerText", s("What the user said")),
                ("statusId", s(status)),
                ("conversationId", s(conversation)),
            ],
        );
    };
    lesson("RT_L_PROPOSED", "RT_LESSONS", "AglProposed");
    lesson("RT_L_REJECTED", "RT_LESSONS", "AglRejected");
    lesson("RT_L_APPROVED", "RT_LESSONS", "AglApproved");
    lesson("RT_L_OTHER", "RT_OTHER", "AglProposed");
    crate::memory::add(&facade, "RT_USER", None, "Works on Fridays", None, Some("RT_LESSONS")).unwrap();
    crate::retention::forget(&facade, "RT_LESSONS", "RT_USER").unwrap();
    let has = |id: &str| exists(&facade, crate::memory::LESSON, "lessonId", id);
    assert!(!has("RT_L_PROPOSED") && !has("RT_L_REJECTED"));
    assert!(has("RT_L_APPROVED") && has("RT_L_OTHER"));
    let approved = facade
        .find(crate::memory::LESSON)
        .unwrap()
        .eq("lessonId", s("RT_L_APPROVED"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(crate::text_of(&approved, "triggerText"), None);
    assert!(crate::text_of(&approved, "lessonText").is_some());
    let kept = crate::memory::kept_of(&facade, "RT_USER", "RT_LESSONS").unwrap();
    assert_eq!((kept.memories, kept.lessons), (1, 1));
}
