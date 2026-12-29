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

use std::sync::{Condvar, Mutex, RwLock};
use std::time::Duration;

use crate::sync::{lock, read, try_lock, wait_timeout, write};

/// The message of the panic of `work`, run on a thread of its own as another request is.
fn refused(work: impl FnOnce() + Send) -> Option<String> {
    std::thread::scope(|scope| {
        scope
            .spawn(work)
            .join()
            .err()
            .map(|panic| panic.downcast_ref::<String>().cloned().unwrap_or_default())
    })
}

/// OWASP ASVS v5.0.0-15.4.3: two locks taken in both orders, at different moments and so with no deadlock, stop the second.
#[test]
fn two_locks_taken_in_both_orders_are_refused() {
    struct First(u8);
    struct Second(u8);
    let (first, second) = (Mutex::new(First(1)), RwLock::new(Second(2)));
    let one_way = || {
        let held = lock(&first);
        assert_eq!(held.0 + read(&second).0, 3);
    };
    // the control: one order, as often as one likes, and each alone
    assert_eq!(refused(one_way), None);
    assert_eq!(refused(one_way), None);
    assert_eq!(refused(|| drop((write(&second), 0))), None);
    let message = refused(|| {
        let _held = write(&second);
        let _taken = lock(&first);
    })
    .unwrap();
    assert!(message.starts_with("lock order: "), "{message}");
    assert!(
        message.contains("::First") && message.contains("::Second") && message.contains("order_tests.rs"),
        "{message}"
    );
}

/// Three locks of which each two were taken in one order alone, but the three in a circle, stop the last.
#[test]
fn locks_taken_in_a_circle_are_refused() {
    struct One;
    struct Two;
    struct Three;
    let (one, two, three) = (Mutex::new(One), Mutex::new(Two), Mutex::new(Three));
    assert_eq!(refused(|| drop((lock(&one), lock(&two)))), None);
    assert_eq!(refused(|| drop((lock(&two), lock(&three)))), None);
    // the control: the first and the last in the same order
    assert_eq!(refused(|| drop((lock(&one), lock(&three)))), None);
    for _ in 0..2 {
        let message = refused(|| drop((lock(&three), lock(&one)))).unwrap();
        assert!(message.contains("::One is taken at"), "{message}");
    }
    // by way of the second alone
    struct Four;
    let four = Mutex::new(Four);
    assert_eq!(refused(|| drop((lock(&three), lock(&four)))), None);
    let message = refused(|| drop((lock(&four), lock(&two)))).unwrap();
    assert!(
        message.contains("::Three while") && message.contains("::Four while"),
        "{message}"
    );
}

/// One let go before the other is taken gives no order, and neither does a wait, a try, two locks of one type, or a type that
/// guards many things.
#[test]
fn locks_that_are_not_held_together_have_no_order() {
    struct Queue;
    struct Table;
    let (queue, table) = (Mutex::new(Queue), Mutex::new(Table));
    let (one, other) = (Mutex::new(1_u8), Mutex::new(String::new()));
    let changed = Condvar::new();
    assert_eq!(
        refused(|| {
            let _held = lock(&queue);
            let _taken = lock(&table);
        }),
        None
    );
    assert_eq!(
        refused(|| {
            drop(lock(&table));
            drop(lock(&queue));
            let _held = lock(&table);
            assert!(try_lock(&queue).is_some());
        }),
        None
    );
    assert_eq!(
        refused(|| {
            let (held, _) = wait_timeout(&changed, lock(&table), Duration::from_millis(1));
            drop(held);
            let _taken = lock(&queue);
        }),
        None
    );
    for _ in 0..2 {
        assert_eq!(refused(|| drop((lock(&one), lock(&other)))), None);
        assert_eq!(refused(|| drop((lock(&other), lock(&one)))), None);
    }
}
