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

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Held;

/// The port is let go once the loop's guard drops, and the stop has finished once its connections' have too; a wait
/// that does not see it by its end says so.
#[test]
fn a_stop_waits_for_the_loop_then_for_its_connections() {
    let held = Arc::new(Held::default());
    assert!(
        held.released(Duration::ZERO) && held.finished(Duration::ZERO),
        "nothing held"
    );
    let looping = held.hold_loop();
    let first = held.hold_connection();
    let second = held.hold_connection();
    assert_eq!(held.connections(), 2);
    assert!(!held.released(Duration::from_millis(10)));
    drop(looping);
    assert!(
        held.released(Duration::ZERO),
        "the port is let go before the connections end"
    );
    assert!(!held.finished(Duration::from_millis(10)));
    drop(first);
    assert_eq!(held.connections(), 1);
    // a connection that ends on another thread wakes the wait
    let waiting = Arc::clone(&held);
    let asked = Instant::now();
    let ended = std::thread::spawn(move || waiting.finished(Duration::from_secs(5)));
    std::thread::sleep(Duration::from_millis(20));
    drop(second);
    assert!(ended.join().unwrap());
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(held.connections(), 0);
}

/// Two accept loops (the XMPP server's client ports): the ports are let go once both have ended.
#[test]
fn the_ports_are_let_go_once_every_loop_has_ended() {
    let held = Arc::new(Held::default());
    let (first, second) = (held.hold_loop(), held.hold_loop());
    drop(first);
    assert!(
        !held.released(Duration::from_millis(10)),
        "one loop still holds its port"
    );
    drop(second);
    assert!(held.released(Duration::ZERO) && held.finished(Duration::ZERO));
}
