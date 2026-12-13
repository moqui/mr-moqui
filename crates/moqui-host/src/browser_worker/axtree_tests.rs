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

use super::render;

fn fixture() -> serde_json::Value {
    serde_json::from_str(include_str!("testdata/axtree_form.json")).unwrap()
}

#[test]
fn a_tree_reads_as_elements_with_refs_and_text_with_containers_lifted() {
    let read = render(&fixture(), "https://moqui.example.com/qapps/orders", "Orders", 12_000);
    assert_eq!(
        read.text,
        "url: https://moqui.example.com/qapps/orders\ntitle: Orders\n\
         [e8] heading \"Find Orders\" level=1\n\
         [e12] textbox \"Region\" value=\"west\" focused\n\
         [e14] checkbox \"Open only\" checked\n\
         [e16] button \"Find \\\"now\\\"\" collapsed\n\
         [e19] link \"Order 1001\"\n\
         text \"Total 42 items\"\n\
         [e22] textbox \"Password\" disabled\n"
    );
    let mut refs: Vec<i64> = read.refs.into_iter().collect();
    refs.sort_unstable();
    assert_eq!(refs, [8, 12, 14, 16, 19, 22]);
}

#[test]
fn a_read_over_its_budget_is_cut_and_shows_only_the_refs_it_kept() {
    let read = render(&fixture(), "https://moqui.example.com/qapps/orders", "Orders", 140);
    assert!(
        read.text
            .ends_with("…cut (5 more lines; use find or scroll, then read again)\n"),
        "{}",
        read.text
    );
    assert!(read.text.contains("[e8] heading"));
    assert!(!read.text.contains("e19"));
    assert!(read.refs.contains(&8));
    assert!(!read.refs.contains(&19));
}
