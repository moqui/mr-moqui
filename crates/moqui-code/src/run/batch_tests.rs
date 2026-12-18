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

//! Runner event batch receipts: commit, replay, conflict, cursor mismatch, stale generation and gaps.

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::*;
use crate::driver::TurnEnd;
use crate::run::SUBMITTED;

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

fn setup(facade: &EntityFacade, generation: i64) -> RunTarget {
    create(
        facade,
        CONVERSATION,
        &[
            ("conversationId", Value::string("C1")),
            ("statusId", Value::string("AgcActive")),
            ("lastMessageSeq", Value::I64(0)),
        ],
    );
    create(
        facade,
        RUN,
        &[
            ("agentRunId", Value::string("R1")),
            ("conversationId", Value::string("C1")),
            ("statusId", Value::string(SUBMITTED)),
            ("cancelRequested", Value::string("N")),
            ("lastEventSeq", Value::I64(0)),
            ("leaseGeneration", Value::I64(generation)),
        ],
    );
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

fn events(facade: &EntityFacade) -> Vec<(i64, String)> {
    facade
        .find(RUN_EVENT)
        .unwrap()
        .eq("agentRunId", Value::string("R1"))
        .order_by("eventSeq", false)
        .disable_authz()
        .list()
        .unwrap()
        .iter()
        .map(|row| (int_of(row, "eventSeq").unwrap(), text_of(row, "eventType").unwrap()))
        .collect()
}

fn first() -> Vec<HarnessEvent> {
    vec![
        HarnessEvent::MessageDelta {
            item_ref: "m1".into(),
            text: "Hel".into(),
        },
        HarnessEvent::MessageDone {
            item_ref: "m1".into(),
            text: "Hello".into(),
        },
        HarnessEvent::Usage {
            input_tokens: 10,
            output_tokens: 5,
            cost_usd: None,
        },
    ]
}

#[test]
fn batch_commit_returns_the_prior_ack_on_a_retry_and_refuses_another_digest() {
    let f = facade();
    let target = setup(&f, 4);
    let frames = first();
    let batch = Batch {
        runner_generation: 4,
        first_frame: FIRST_FRAME,
        frames: &frames,
    };
    let Outcome::Committed(ack) = commit(&f, &target, &batch).unwrap() else {
        panic!("the first batch commits")
    };
    assert_eq!((ack.first_frame, ack.last_frame), (1, 3));
    assert_eq!(
        (ack.first_seq, ack.last_seq),
        (Some(1), Some(2)),
        "the delta is live only"
    );
    assert_eq!(ack.live.len(), 1);
    assert_eq!(ack.digest, digest(1, &frames));

    // A lost reply: the same frames again get the same ack and write nothing.
    let Outcome::Replayed(again) = commit(&f, &target, &batch).unwrap() else {
        panic!("a retry is a replay")
    };
    assert_eq!(
        (again.first_seq, again.last_seq, again.digest.clone()),
        (ack.first_seq, ack.last_seq, ack.digest)
    );
    assert_eq!(events(&f).len(), 2);

    // The same frame identity with other bytes is a conflict.
    let other = vec![HarnessEvent::Protocol {
        message: "other".into(),
    }];
    assert_eq!(
        commit(
            &f,
            &target,
            &Batch {
                runner_generation: 4,
                first_frame: FIRST_FRAME,
                frames: &other,
            }
        )
        .unwrap(),
        Outcome::Conflict { cursor: 4 }
    );

    // The next batch starts at the cursor.
    let next = vec![HarnessEvent::TurnDone {
        reason: TurnEnd::Completed,
        detail: None,
    }];
    let Outcome::Committed(ack) = commit(
        &f,
        &target,
        &Batch {
            runner_generation: 4,
            first_frame: 4,
            frames: &next,
        },
    )
    .unwrap() else {
        panic!("the next batch commits")
    };
    assert_eq!(ack.first_seq, Some(3));
    assert_eq!(crate::run::chain::verify(&f, "R1").unwrap(), None);
}

#[test]
fn batch_off_cursor_and_stale_generation_get_the_cursor_and_a_gap_moves_it() {
    let f = facade();
    let target = setup(&f, 2);
    let frames = first();
    assert_eq!(
        commit(
            &f,
            &target,
            &Batch {
                runner_generation: 1,
                first_frame: FIRST_FRAME,
                frames: &frames,
            }
        )
        .unwrap(),
        Outcome::StaleGeneration { current: 2 }
    );
    assert_eq!(
        commit(
            &f,
            &target,
            &Batch {
                runner_generation: 2,
                first_frame: 5,
                frames: &frames,
            }
        )
        .unwrap(),
        Outcome::Mismatch { cursor: 1 },
        "a batch past the cursor gets the cursor"
    );
    assert!(events(&f).is_empty(), "a refused batch writes nothing");

    // The runner cannot supply frames 1 to 4.
    assert_eq!(
        record_gap(&f, &target, 2, 2, 4).unwrap(),
        Err(1),
        "a gap starts at the cursor"
    );
    let seq = record_gap(&f, &target, 2, 1, 4).unwrap().unwrap();
    assert_eq!(events(&f), [(seq, "stream.gap".to_owned())]);
    let Outcome::Committed(ack) = commit(
        &f,
        &target,
        &Batch {
            runner_generation: 2,
            first_frame: 5,
            frames: &frames,
        },
    )
    .unwrap() else {
        panic!("the batch after the gap commits")
    };
    assert_eq!(ack.first_seq, Some(seq + 1));
    assert_eq!(
        commit(
            &f,
            &target,
            &Batch {
                runner_generation: 2,
                first_frame: 6,
                frames: &frames,
            }
        )
        .unwrap(),
        Outcome::Mismatch { cursor: 8 },
        "an overlap with another first frame is refused"
    );
    assert_eq!(crate::run::chain::verify(&f, "R1").unwrap(), None);
}
