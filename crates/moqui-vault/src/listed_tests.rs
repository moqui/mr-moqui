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

use serde_json::json;

/// The bodies an answer left out are asked for by id until none is; one the server no longer gives ends it.
#[test]
fn the_bodies_left_out_of_a_list_are_asked_for_by_id() {
    let row = |id: &str, whole: bool| match whole {
        true => json!({ "vaultItemId": id, "bodyCipher": "aa" }),
        false => json!({ "vaultItemId": id, "bodyLeftOut": true }),
    };
    let mut asked = Vec::new();
    let mut first = json!({ "itemList": [row("a", true), row("b", false), row("c", false), row("gone", false)] });
    let rows = super::whole_items(&mut first, |ids| {
        asked.push(ids.to_string());
        // each answer carries one body
        let answered = ids
            .split(',')
            .filter(|id| *id != "gone")
            .enumerate()
            .map(|(at, id)| row(id, at == 0))
            .collect::<Vec<_>>();
        Ok::<_, String>(json!({ "itemList": answered }))
    })
    .unwrap();
    assert_eq!(asked, ["b,c,gone", "c,gone", "gone"]);
    assert_eq!(
        rows,
        [row("a", true), row("b", true), row("c", true), row("gone", false)]
    );
}
