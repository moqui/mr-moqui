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

//! The places of the trunks' calls: a paired node whose calls wait on its link keeps none of the others from theirs.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use moqui_core::edge::owner::Owner;

use super::{Placed, Places};

/// The place of `owner`'s next call, when it need not wait.
fn at_once(places: &Places, owner: &Owner) -> Option<Placed> {
    match pin!(places.of(owner)).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(placed) => Some(placed),
        Poll::Pending => None,
    }
}

#[test]
fn one_paired_node_holds_half_the_places_and_all_of_them_leave_one() {
    let places = Places::new(4);
    let (slow, other) = (Owner::paired("node-a"), Owner::paired("node-b"));
    let mut held: Vec<Placed> = (0..2).filter_map(|_| at_once(&places, &slow)).collect();
    assert_eq!(held.len(), 2);
    assert!(at_once(&places, &slow).is_none(), "its third waits for one of its own");
    held.extend(at_once(&places, &other));
    assert_eq!(held.len(), 3);
    assert!(
        at_once(&places, &other).is_none(),
        "the last place is not for a paired node"
    );
    let own = at_once(&places, &Owner::Own);
    assert!(own.is_some());
    // a call that ends gives its place to the next, of the same node too
    held.remove(0);
    assert!(at_once(&places, &slow).is_some());
}

#[test]
fn the_fewest_places_still_take_a_call_of_each_side() {
    let places = Places::new(1);
    let paired = at_once(&places, &Owner::paired("node-a"));
    let own = at_once(&places, &Owner::Own);
    assert!(paired.is_some() && own.is_some());
}
