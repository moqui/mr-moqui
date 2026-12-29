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

//! The bodies one answer of a vault's items carries.

use moqui_lib::object::Value;

use super::bodies_carried;

/// The first bodies up to the limit go, one always, and one whose size is not known counts as the largest.
#[test]
fn an_answer_carries_the_first_bodies_up_to_its_limit() {
    let facade = moqui_core::testing::open();
    let row = |id: &str, bytes: Option<i64>| {
        let mut row = facade.make_value(super::ITEM).unwrap();
        row.set("vaultItemId", Value::string(id));
        row.set("bodyBytes", bytes.map_or(Value::Null, Value::I64));
        row
    };
    let rows = [row("a", Some(500)), row("b", Some(500)), row("c", Some(1))];
    assert_eq!(bodies_carried(&rows, 2000), ["a", "b"]);
    assert_eq!(bodies_carried(&rows, 2002), ["a", "b", "c"]);
    assert_eq!(bodies_carried(&rows, 10), ["a"]);
    assert_eq!(bodies_carried(&[row("a", Some(1)), row("b", None)], 1000), ["a"]);
}
