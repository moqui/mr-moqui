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

//! Entity Watch at the tab's header; what a request registers is in `screen/tests/watch.rs`.

use super::*;

#[test]
fn a_tab_header_is_read_in_the_form_the_client_writes() {
    let full = Tab::parse("t-1a2b;10.0.0.5_a;apps/marble/Order/EditOrder;12").unwrap();
    assert_eq!((full.tab, full.member), ("t-1a2b", "10.0.0.5_a"));
    assert_eq!(full.part, Some(("apps/marble/Order/EditOrder", 12)));
    // a request that loads no part of the page: the tab alone
    for text in ["t-1a2b", "t-1a2b;", "t-1a2b;;", "t-1a2b;;;"] {
        assert_eq!(Tab::parse(text).unwrap().part, None, "{text}");
    }
    for text in [
        "",
        ";;s;1",
        "a b;;s;1",
        "t;m m;s;1",
        "t;;s",
        "t;;s;x",
        "t;;s;-1",
        "t;;s p;1",
        "t;;s;1;2",
        "t\n;;s;1",
    ] {
        assert_eq!(Tab::parse(text), None, "{text:?}");
    }
    assert!(!valid_tab(&"a".repeat(65)) && valid_tab(&"a".repeat(64)));
    assert!(!valid_scope(&"a".repeat(201)) && valid_scope(&"a".repeat(200)));
}
