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

use moqui_lib::json::FIRST_EVENT_HASH;
use moqui_lib::object::Value;
use serde_json::json;

use super::{fill, verify};
use crate::run::RUN_EVENT;
use crate::support::text_of;

fn facade() -> moqui_core::entity::EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

#[test]
fn the_chain_links_and_a_changed_row_fails() {
    let facade = facade();
    for seq in 1..=3 {
        let mut row = facade.make_value(RUN_EVENT).unwrap();
        fill(
            &facade,
            &mut row,
            "R1",
            seq,
            "run.state",
            &json!({"n": seq}),
            1_700_000_000_000 + seq,
        )
        .unwrap();
        row.create(&facade).unwrap();
    }
    assert_eq!(verify(&facade, "R1").unwrap(), None);
    let find = |seq: i64| {
        facade
            .find(RUN_EVENT)
            .unwrap()
            .eq("agentRunId", Value::string("R1"))
            .eq("eventSeq", Value::I64(seq))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap()
    };
    assert_eq!(text_of(&find(1), "prevHash").as_deref(), Some(FIRST_EVENT_HASH));
    assert_eq!(text_of(&find(2), "prevHash"), text_of(&find(1), "eventHash"));
    let mut changed = find(2);
    changed.set("payloadJson", Value::string(r#"{"n":9}"#));
    changed.update(&facade).unwrap();
    assert_eq!(verify(&facade, "R1").unwrap(), Some(2));
}
