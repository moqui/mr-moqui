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

//! Tests of the trace buffer's rule when full (tail.rs).

use super::{Added, TraceBuffer, Waiting};

struct Span {
    id: u32,
    parent: Option<u32>,
    important: bool,
}

impl Waiting for Span {
    type Id = u32;
    fn important(&self) -> bool {
        self.important
    }
    fn span_id(&self) -> u32 {
        self.id
    }
    fn parent_id(&self) -> Option<u32> {
        self.parent
    }
}

fn span(id: u32, parent: Option<u32>) -> Span {
    Span {
        id,
        parent,
        important: false,
    }
}

fn failed(id: u32, parent: Option<u32>) -> Span {
    Span {
        id,
        parent,
        important: true,
    }
}

/// Adds as a thread's tail does: room while fewer than `limit` are held, and one leaf makes room.
fn add(buffer: &mut TraceBuffer<Span>, limit: usize, span: Span) -> Added<Span> {
    let room = buffer.len() < limit;
    buffer.add(span, room, |_| true)
}

fn ids(buffer: &TraceBuffer<Span>) -> Vec<u32> {
    buffer.spans().map(|span| span.id).collect()
}

/// Every held span's parent is held too, or is the trace's root (`root`, which the buffer never holds).
fn assert_no_orphan(buffer: &TraceBuffer<Span>, root: u32) {
    let held = ids(buffer);
    for span in buffer.spans() {
        let parent = span.parent.expect("a held span names its parent");
        assert!(
            parent == root || held.contains(&parent),
            "span {} is an orphan in {held:?}",
            span.id
        );
    }
}

/// A long run: its leaves end first and fill the buffer, then their parent and its parent end. Both are admitted in
/// place of the oldest leaves, so the exported set has no orphan, and the leaves past the limit are counted.
#[test]
fn a_full_buffer_of_leaves_admits_their_parent_and_its_parent() {
    let mut buffer = TraceBuffer::default();
    // root 1 > service frame 2 > transaction 3 > leaves 10..
    for leaf in 10..20 {
        assert!(matches!(
            add(&mut buffer, 4, span(leaf, Some(3))),
            Added::Held | Added::Dropped
        ));
    }
    assert_eq!(ids(&buffer), [10, 11, 12, 13]);
    assert_eq!(buffer.dropped(), 6);
    match add(&mut buffer, 4, span(3, Some(2))) {
        Added::Replaced(gone) => assert_eq!(gone.iter().map(|span| span.id).collect::<Vec<_>>(), [10]),
        _ => panic!("the transaction was not admitted"),
    }
    assert!(matches!(add(&mut buffer, 4, span(2, Some(1))), Added::Replaced(_)));
    assert_eq!(ids(&buffer), [12, 13, 3, 2]);
    assert_no_orphan(&buffer, 1);
    assert_eq!(buffer.dropped(), 8);
    // a later ordinary leaf, the parent of nothing held, is dropped
    assert!(matches!(add(&mut buffer, 4, span(30, Some(2))), Added::Dropped));
    assert_eq!(buffer.dropped(), 9);
}

/// An important span takes an ordinary leaf's place and never an important one's unless it is a parent. A parent of
/// held spans takes an important leaf's place when every leaf is important, since keeping the tree beats a leaf.
#[test]
fn important_spans_outrank_ordinary_ones() {
    let mut buffer = TraceBuffer::default();
    add(&mut buffer, 3, span(10, Some(5)));
    add(&mut buffer, 3, span(11, Some(6)));
    add(&mut buffer, 3, failed(12, Some(5)));
    // an important leaf takes the oldest ordinary leaf's place
    match add(&mut buffer, 3, failed(13, Some(6))) {
        Added::Replaced(gone) => assert_eq!(gone[0].id, 10),
        _ => panic!("the failure was not admitted"),
    }
    assert!(buffer.has_important());
    // another important leaf: the one ordinary leaf left goes
    assert!(matches!(add(&mut buffer, 3, failed(14, Some(6))), Added::Replaced(_)));
    assert_eq!(ids(&buffer), [12, 13, 14]);
    // all important now: an important leaf is dropped
    assert!(matches!(add(&mut buffer, 3, failed(15, Some(7))), Added::Dropped));
    // an ordinary parent of 13 and 14 takes the place of 12, not one of its children
    match add(&mut buffer, 3, span(6, Some(1))) {
        Added::Replaced(gone) => assert_eq!(gone[0].id, 12),
        _ => panic!("the parent of held failures was not admitted"),
    }
    assert_eq!(ids(&buffer), [13, 14, 6]);
    assert_no_orphan(&buffer, 1);
    assert_eq!(buffer.dropped(), 4);
}

/// An arriving parent does not take the place of its only held child: another leaf goes.
#[test]
fn a_parent_never_takes_its_only_childs_place() {
    let mut buffer = TraceBuffer::default();
    add(&mut buffer, 2, span(10, Some(3)));
    add(&mut buffer, 2, span(20, Some(1)));
    match add(&mut buffer, 2, span(3, Some(1))) {
        Added::Replaced(gone) => assert_eq!(gone[0].id, 20),
        _ => panic!("the parent was not admitted"),
    }
    assert_eq!(ids(&buffer), [10, 3]);
    // with its only child and nothing else to give up, a parent is dropped
    let mut alone = TraceBuffer::default();
    add(&mut alone, 1, span(10, Some(3)));
    assert!(matches!(add(&mut alone, 1, span(3, Some(1))), Added::Dropped));
    assert_eq!(ids(&alone), [10]);
}

/// An ordinary parent never takes the place of the last important span held, which is what keeps the trace.
#[test]
fn an_ordinary_parent_leaves_the_last_important_span() {
    let mut buffer = TraceBuffer::default();
    add(&mut buffer, 2, failed(12, Some(5)));
    add(&mut buffer, 2, span(10, Some(3)));
    assert!(matches!(add(&mut buffer, 2, span(3, Some(1))), Added::Dropped));
    assert_eq!(ids(&buffer), [12, 10]);
    assert!(buffer.has_important());
    // an important parent may: the trace is kept by it then
    assert!(matches!(add(&mut buffer, 2, failed(3, Some(1))), Added::Replaced(_)));
    assert_eq!(ids(&buffer), [10, 3]);
    assert!(buffer.has_important());
}

/// With a byte budget, leaves go until the newcomer fits; when no set of leaves makes room, nothing held goes.
#[test]
fn leaves_go_until_the_newcomer_fits_or_none_is_dropped() {
    let mut buffer = TraceBuffer::default();
    for leaf in 10..14 {
        add(&mut buffer, 4, span(leaf, Some(3)));
    }
    let mut freed = 0;
    // each leaf frees one unit; the parent needs two
    match buffer.add(span(3, Some(1)), false, |_| {
        freed += 1;
        freed >= 2
    }) {
        Added::Replaced(gone) => assert_eq!(gone.iter().map(|span| span.id).collect::<Vec<_>>(), [10, 11]),
        _ => panic!("the parent was not admitted"),
    }
    assert_eq!(ids(&buffer), [12, 13, 3]);
    assert_eq!(buffer.dropped(), 2);
    // a parent too big for every leaf there is
    assert!(matches!(buffer.add(span(1, None), false, |_| false), Added::Dropped));
    assert_eq!(ids(&buffer), [12, 13, 3]);
    assert_eq!(buffer.dropped(), 3);
}

/// Leaves picked in two passes come in walk order, not index order (here the last index, then the first): exactly
/// those go, whatever their places, and the bytes held stay within the budget.
#[test]
fn leaves_picked_across_passes_are_the_ones_that_go() {
    let size = |span: &Span| if span.id == 3 { 8 } else { 5 };
    let budget = 15;
    let mut buffer = TraceBuffer::default();
    // two children of 3, then a leaf of another parent at the last index
    for leaf in [span(10, Some(3)), span(11, Some(3)), span(20, Some(1))] {
        add(&mut buffer, 3, leaf);
    }
    let held_bytes = |buffer: &TraceBuffer<Span>| buffer.spans().map(size).sum::<usize>();
    assert_eq!(held_bytes(&buffer), budget);
    // 3 needs 8: the first pass gives 20 (the last index), the second its child 10 (the first), keeping 11
    let parent = span(3, Some(1));
    let need = size(&parent);
    let before = held_bytes(&buffer);
    let mut freed = 0;
    match buffer.add(parent, false, |gone| {
        freed += size(gone);
        before - freed + need <= budget
    }) {
        Added::Replaced(gone) => assert_eq!(gone.iter().map(|span| span.id).collect::<Vec<_>>(), [10, 20]),
        _ => panic!("the parent was not admitted"),
    }
    assert_eq!(ids(&buffer), [11, 3]);
    assert!(held_bytes(&buffer) <= budget, "{} bytes held", held_bytes(&buffer));
    assert_no_orphan(&buffer, 1);
}
