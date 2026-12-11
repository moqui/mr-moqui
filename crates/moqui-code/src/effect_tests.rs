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

use super::backoff_millis;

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
    super::enqueue(
        &f,
        &super::EffectSpec {
            effect_type: "test.noop".into(),
            conversation_id: None,
            payload: json!({}),
        },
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
