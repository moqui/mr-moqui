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

use super::DraftCount;

/// The counts of `steps` steps of which the main model keeps at most `keeps` drafts each.
fn counts(count: &mut DraftCount, most: usize, steps: usize, keeps: usize) -> Vec<usize> {
    (0..steps)
        .map(|_| {
            let n = count.next(most);
            count.saw(n, n.min(keeps));
            n
        })
        .collect()
}

#[test]
fn drafts_follow_what_is_kept() {
    let mut count = DraftCount::default();
    assert_eq!((count.next(3), count.next(1), count.next(0)), (1, 1, 0));
    // all kept: it grows to the most, and stays
    let grown = counts(&mut count, 3, 20, 3);
    assert_eq!(grown[8..], [3; 12], "{grown:?}");
    // none kept any more: it falls to none, tried again now and then
    let fallen = counts(&mut count, 3, 100, 0);
    let tried: usize = fallen[20..].iter().sum();
    assert!((1..=12).contains(&tried), "{fallen:?}");
    // and back
    let back = counts(&mut count, 3, 100, 3);
    assert_eq!(back[60..], [3; 40], "{back:?}");
}

#[test]
fn a_refused_draft_ends_what_was_tried() {
    let (mut a, mut b) = (DraftCount::default(), DraftCount::default());
    a.saw(3, 1);
    b.saw(2, 1);
    assert_eq!(a, b);
}
