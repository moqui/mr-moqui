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

//! What one leg may send in a second. A call's media goes through one thread, so without a limit a participant that floods
//! takes the turns, and a recording's queue, of all the others (OWASP ASVS 17.2.5, 17.2.7). A leg's packets are counted by
//! their source address, before they are authenticated: that is the decryption, the work the allowance spares.

use std::time::Instant;

/// A leg's allowance: `per_second` packets or frames, as many of them at once after a second with none.
#[derive(Debug, Default)]
pub(crate) struct Allowance {
    /// What is left, and when it was last counted; none before the first.
    left: Option<(f64, Instant)>,
}

impl Allowance {
    /// Whether one more, at `now`, is within `per_second` (0: no limit).
    pub(crate) fn take(&mut self, per_second: u32, now: Instant) -> bool {
        if per_second == 0 {
            return true;
        }
        let most = f64::from(per_second);
        let left = match self.left {
            Some((left, at)) => (left + now.saturating_duration_since(at).as_secs_f64() * most).min(most),
            None => most,
        };
        let within = left >= 1.0;
        self.left = Some((if within { left - 1.0 } else { left }, now));
        within
    }
}
