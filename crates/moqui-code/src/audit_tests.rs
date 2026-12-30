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

//! The audit chain of switch changes (plan 16 §1.3 step 5, plan 07 §6).

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use crate::audit::{events, verify, EVENT, OPS, STREAM};
use crate::ops::{clear_switch, on_secret_match, set_switch, Actor, OpsRefusal, SwitchScope};

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn op() -> Actor {
    Actor::Operator("ops-1".to_owned())
}

fn event_row(f: &EntityFacade, seq: i64) -> moqui_core::entity::EntityValue {
    f.find(EVENT)
        .unwrap()
        .eq("streamId", Value::string(OPS))
        .eq("auditSeq", Value::I64(seq))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

#[test]
fn audit_switch_changes_are_chained_with_actor_reason_and_generation() {
    let f = facade();
    assert_eq!(verify(&f, OPS).unwrap(), None, "an empty stream verifies");
    let g1 = set_switch(&f, &op(), SwitchScope::Model, "m-1", "bad output", 1_000)
        .unwrap()
        .unwrap();
    let g2 = clear_switch(&f, &op(), SwitchScope::Model, "m-1", 2_000)
        .unwrap()
        .unwrap();
    let freeze = on_secret_match(&f, "p1", "run-1", "sk-live-value", 3_000).unwrap();

    let list = events(&f, OPS).unwrap();
    let types: Vec<&str> = list.iter().map(|e| e.event_type.as_str()).collect();
    assert_eq!(
        types,
        [
            "ops.switch.set",
            "ops.switch.clear",
            "ops.switch.set",
            "ops.switch.set",
            "ops.switch.set"
        ]
    );
    assert_eq!(list.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    assert_eq!(list[0].payload["actor"], "operator:ops-1");
    assert_eq!(list[0].payload["reason"], "bad output");
    assert_eq!(list[0].payload["generation"], g1);
    assert_eq!(list[0].payload["scopeKind"], SwitchScope::Model.as_str());
    assert_eq!(list[1].payload["generation"], g2);
    assert_eq!(list[1].payload["actor"], "operator:ops-1");
    assert_eq!(list[4].payload["actor"], "incident-service");
    assert_eq!(list[4].payload["incidentId"], freeze.incident_id.as_str());
    assert_eq!(list[4].payload["generation"], freeze.generation);
    for event in &list {
        let text = event.payload.to_string();
        assert!(!text.contains("sk-live-value"), "no secret value in the audit chain");
    }
    assert_eq!(verify(&f, OPS).unwrap(), None);

    // A changed payload breaks the chain at that row.
    let mut row = event_row(&f, 2);
    row.set("payloadJson", Value::string(r#"{"actor":"operator:someone-else"}"#));
    row.update(&f).unwrap();
    assert_eq!(verify(&f, OPS).unwrap(), Some(2));
}

#[test]
fn audit_refused_changes_write_nothing_and_a_cut_tail_is_found() {
    let f = facade();
    let agent = Actor::Agent("run-1".to_owned());
    assert_eq!(
        set_switch(&f, &agent, SwitchScope::Fleet, "*", "x", 0).unwrap(),
        Err(OpsRefusal::NotAuthorized)
    );
    assert_eq!(
        clear_switch(&f, &op(), SwitchScope::Tool, "none", 0).unwrap(),
        Err(OpsRefusal::Missing)
    );
    assert!(events(&f, OPS).unwrap().is_empty(), "a refused change is not audited");

    set_switch(&f, &op(), SwitchScope::Tool, "bash", "abuse", 10)
        .unwrap()
        .unwrap();
    set_switch(&f, &op(), SwitchScope::Driver, "d-1", "crash loop", 20)
        .unwrap()
        .unwrap();
    assert_eq!(verify(&f, OPS).unwrap(), None);

    // Removing the last row leaves the head ahead of the rows.
    event_row(&f, 2).delete(&f).unwrap();
    assert_eq!(verify(&f, OPS).unwrap(), Some(2));
    let head = f
        .find(STREAM)
        .unwrap()
        .eq("streamId", Value::string(OPS))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(crate::support::int_of(&head, "lastSeq"), Some(2));
}
