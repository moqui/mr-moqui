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

//! How often an open connection is asked about again: the sign-in it stands on, the address it came from and the
//! permission it was opened by (ASVS 8.3.2, 8.2.4; docs/security/Access-Context.md). `/notws`, `/termws`, `/agentws` and a
//! program `sh` runs at the SSH prompt take it from here.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Once a minute.
static MILLIS: AtomicU64 = AtomicU64::new(60_000);

pub(crate) fn every() -> Duration {
    Duration::from_millis(MILLIS.load(Ordering::Relaxed))
}

/// Ask the connections opened from now on again after each `every`, so a test need not wait a minute.
#[doc(hidden)]
pub fn set_recheck_for_tests(every: Duration) {
    MILLIS.store(u64::try_from(every.as_millis()).unwrap_or(60_000), Ordering::Relaxed);
}
