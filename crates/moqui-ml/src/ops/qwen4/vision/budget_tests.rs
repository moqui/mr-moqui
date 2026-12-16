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

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

#[test]
fn a_permit_waits_for_room_and_not_for_ever() {
    let budget = Budget::new(10);
    let soon = Duration::from_millis(20);
    let first = budget.take(7, soon).unwrap();
    assert!(budget.take(4, soon).is_none());
    assert!(
        budget.take(11, Duration::from_secs(60)).is_none(),
        "more than there is: at once"
    );
    let second = budget.take(3, soon).unwrap();
    std::thread::scope(|s| {
        let waits = s.spawn(|| budget.take(10, Duration::from_secs(20)).is_some());
        drop(first);
        drop(second);
        assert!(waits.join().unwrap());
    });
}

#[test]
fn many_at_once_stay_within_it() {
    let budget = Budget::new(10);
    let (now, most) = (AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|s| {
        for _ in 0..16 {
            s.spawn(|| {
                let _permit = budget.take(4, Duration::from_secs(20)).unwrap();
                most.fetch_max(now.fetch_add(4, Ordering::SeqCst) + 4, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(1));
                now.fetch_sub(4, Ordering::SeqCst);
            });
        }
    });
    assert_eq!(most.into_inner(), 8);
}
