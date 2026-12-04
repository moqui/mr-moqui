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

//! A share kept for the shell: clean and clipped, at most a few, told again while fresh, each with an id the shell
//! takes once (plans/Autofill-Tools.md §3.12).

use super::{told, Kept, KEEP_MS, KEPT_MAX, TEXT_MAX};

#[test]
fn a_share_is_kept_clean_and_told_while_fresh() {
    let mut kept = Kept::default();
    assert_eq!(kept.add("  \u{7} ", "", 0), None, "nothing to share");
    let first = kept
        .add("Look at this\u{0}\nhttps://example.com/a", " A\u{1b}page ", 0)
        .unwrap();
    assert_eq!(first.text, "Look at this\nhttps://example.com/a");
    assert_eq!(first.subject, "Apage");
    let long = kept.add(&"x".repeat(TEXT_MAX + 50), "", 10).unwrap();
    assert_eq!(long.text.chars().count(), TEXT_MAX);
    assert!(long.id > first.id);
    let shown = told(&first);
    assert_eq!(shown["id"], first.id);
    assert_eq!(shown["text"], "Look at this\nhttps://example.com/a");
    for at in 0..10 {
        kept.add("more", "", 20 + at);
    }
    assert_eq!(kept.fresh(30).len(), KEPT_MAX);
    assert!(
        kept.fresh(KEEP_MS + 100).is_empty(),
        "a share is told again only for a while"
    );
}
