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

use moqui_lib::object::Value;

use super::{
    backoff_millis, claim, clean_at, enqueue_at, finish_at, EffectSpec, DONE, DONE_KEEP_DAYS, EFFECT, LEASE_MILLIS,
    QUEUED, RUNNING,
};
use crate::support::{int_of, stamp, text_of};

fn facade() -> moqui_core::entity::EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

#[test]
fn backoff_doubles_and_stops_at_ten_minutes() {
    assert_eq!(backoff_millis(0), 5_000);
    assert_eq!(backoff_millis(1), 10_000);
    assert_eq!(backoff_millis(3), 40_000);
    assert_eq!(backoff_millis(7), 600_000);
    assert_eq!(backoff_millis(50), 600_000);
    assert_eq!(backoff_millis(-1), 5_000);
}

#[test]
fn run_due_holds_queued_effects_while_restore_gate_is_closed() {
    use moqui_lib::object::Value;
    use serde_json::json;

    let f = crate::state_lease::tests::facade();
    super::enqueue_at(
        &f,
        &super::EffectSpec {
            effect_type: "test.noop".into(),
            conversation_id: None,
            payload: json!({}),
        },
        1_765_270_800_000,
    )
    .unwrap();

    let mut gate = f.make_value(crate::backup::GATE).unwrap();
    gate.set("restoreId", Value::string("rst-1"));
    gate.set("checkedDate", crate::support::stamp(1_765_270_800_000));
    gate.set("statusId", Value::string("closed"));
    gate.create(&f).unwrap();

    let pass = super::run_due(&f, "worker-1").unwrap();
    assert_eq!(pass, super::Pass::default());
    assert_eq!(super::open_counts(&f).unwrap().get("test.noop"), Some(&1));
}

#[test]
fn stale_finish_cannot_overwrite_reclaimed_attempt_even_on_same_owner() {
    let facade = facade();
    let t0 = 1_800_000_000_000_i64;
    let id = enqueue_at(
        &facade,
        &EffectSpec {
            effect_type: "spec.noop".to_string(),
            conversation_id: Some("thread-1".to_string()),
            payload: serde_json::json!({"ok": true}),
        },
        t0,
    )
    .unwrap();
    let first = claim(&facade, "node-a", t0 + 1).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].attempt, 1);

    // Lease expires and the same node re-claims attempt 2.
    let second = claim(&facade, "node-a", t0 + 1 + LEASE_MILLIS + 1).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].attempt, 2);

    // Stale attempt 1 finishes late with the same leaseOwner: must be fenced off.
    let stale_updated = finish_at(&facade, &first[0], "node-a", t0 + 1 + LEASE_MILLIS + 2, Ok(())).unwrap();
    assert!(!stale_updated, "stale attempt 1 must not update attempt 2's row");
    let row = facade
        .find(EFFECT)
        .unwrap()
        .eq("effectId", Value::string(&id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "statusId").as_deref(), Some(RUNNING));
    assert_eq!(int_of(&row, "attemptCount"), Some(2));

    // Current attempt 2 finishes normally.
    let current_updated = finish_at(&facade, &second[0], "node-a", t0 + 1 + LEASE_MILLIS + 3, Ok(())).unwrap();
    assert!(current_updated);
    let done = facade
        .find(EFFECT)
        .unwrap()
        .eq("effectId", Value::string(&id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&done, "statusId").as_deref(), Some(DONE));
}

#[test]
fn ready_thread_is_not_starved_behind_backed_off_rows_and_fifo_holds() {
    let facade = facade();
    let t0 = 1_800_000_000_000_i64;
    // Insert 250 backed-off rows on Thread A (more than CLAIM_LIMIT * 4 = 200).
    for idx in 0..250_i64 {
        let mut row = facade.make_value(EFFECT).unwrap();
        row.set("effectId", Value::string(format!("EFF-A-{idx:04}")));
        row.set("effectType", Value::string("spec.noop"));
        row.set("conversationId", Value::string("thread-a"));
        row.set("payloadJson", Value::string("{}"));
        row.set("statusId", Value::string(QUEUED));
        row.set("attemptCount", Value::I64(1));
        row.set("createdDate", stamp(t0 + idx));
        row.set("nextAttemptDate", stamp(t0 + 600_000));
        row.create(&facade).unwrap();
    }
    // Thread A has a later ready row: it MUST wait behind Thread A's older backed-off rows.
    let later_a = enqueue_at(
        &facade,
        &EffectSpec {
            effect_type: "spec.noop".to_string(),
            conversation_id: Some("thread-a".to_string()),
            payload: serde_json::json!({}),
        },
        t0 + 300,
    )
    .unwrap();
    // Thread B has a ready row created after all 250 backed-off rows: it MUST claim immediately.
    let ready_b = enqueue_at(
        &facade,
        &EffectSpec {
            effect_type: "spec.noop".to_string(),
            conversation_id: Some("thread-b".to_string()),
            payload: serde_json::json!({}),
        },
        t0 + 301,
    )
    .unwrap();

    let claimed = claim(&facade, "node-a", t0 + 400).unwrap();
    let claimed_ids: Vec<&str> = claimed.iter().map(|effect| effect.effect_id.as_str()).collect();
    assert_eq!(claimed_ids, vec![ready_b.as_str()]);
    assert!(
        !claimed_ids.contains(&later_a.as_str()),
        "thread-a's later ready row must not jump ahead of its backed-off row"
    );
}

#[test]
fn claim_and_clean_respect_explicit_db_clock() {
    let facade = facade();
    let t0 = 1_800_000_000_000_i64;
    let id = enqueue_at(
        &facade,
        &EffectSpec {
            effect_type: "spec.noop".to_string(),
            conversation_id: None,
            payload: serde_json::json!({}),
        },
        t0,
    )
    .unwrap();
    let claimed = claim(&facade, "node-a", t0 + 10).unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].effect_id, id);
    // Before lease expires at t0 + 10 + LEASE_MILLIS, another node cannot steal it.
    assert!(claim(&facade, "node-b", t0 + 10 + LEASE_MILLIS - 1).unwrap().is_empty());
    assert!(finish_at(&facade, &claimed[0], "node-a", t0 + 20, Ok(())).unwrap());
    // Not cleaned before DONE_KEEP_DAYS; cleaned after.
    assert_eq!(clean_at(&facade, t0 + 20 + DONE_KEEP_DAYS * 86_400_000 - 1).unwrap(), 0);
    assert_eq!(clean_at(&facade, t0 + 20 + DONE_KEEP_DAYS * 86_400_000 + 1).unwrap(), 1);
}
