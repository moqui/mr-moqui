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

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::GraceStop;

/// A stop's finish runs once, after the grace; "end connections now" ends the grace at once, and a second begin adds
/// nothing.
#[test]
fn a_grace_stop_finishes_once_after_its_grace_or_when_ended_now() {
    let ran = Arc::new(AtomicUsize::new(0));
    let mut stop = GraceStop::default();
    let counted = Arc::clone(&ran);
    let begun = Instant::now();
    stop.begin("test-stop", Some(Duration::from_secs(30)), move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    assert!(stop.begun());
    assert!(!stop.finished(Duration::from_millis(50)), "within the grace");
    let again = Arc::clone(&ran);
    stop.begin("test-stop", Some(Duration::from_secs(30)), move || {
        again.fetch_add(10, Ordering::SeqCst);
    });
    assert!(
        !stop.finished(Duration::from_millis(20)),
        "a second begin with a grace ends nothing"
    );
    (stop.end_now_handle())();
    assert!(stop.finished(Duration::from_secs(2)));
    assert!(begun.elapsed() < Duration::from_secs(5));
    stop.end(|| panic!("begun already"));
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

/// A stop never begun runs its finish where it is ended, as a drop does.
#[test]
fn a_stop_ended_before_it_began_finishes_there() {
    let ran = Arc::new(AtomicUsize::new(0));
    let mut stop = GraceStop::default();
    let counted = Arc::clone(&ran);
    stop.end(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert!(stop.finished(Duration::ZERO));
}
