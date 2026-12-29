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

//! The new requests of sources this side does not know, all of them together ([`Strangers`]): a rate per source
//! ([`crate::guard::RequestGate`]) does not bound what many sources send, and rsipstack keeps the answer of each
//! request for 32 seconds after its transaction ends, and for an INVITE not yet acknowledged an entry its clean-up looks
//! through. A trunk's address, a bound phone and an authenticated connection are known: what they send goes on when
//! strangers have used up their share.

use std::time::Instant;

/// Requests a second, and at once: what rsipstack keeps for them stays within `burst + 32 * rate`.
const REQUEST_RATE: f64 = 200.0;
const REQUEST_BURST: f64 = 2_000.0;
/// INVITEs among them, whose unacknowledged entries (at most 2,100 so) each clean-up looks through.
const INVITE_RATE: f64 = 50.0;
const INVITE_BURST: f64 = 500.0;

struct Bucket {
    rate: f64,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl Bucket {
    fn new(rate: f64, burst: f64, now: Instant) -> Self {
        Bucket {
            rate,
            burst,
            tokens: burst,
            last: now,
        }
    }

    fn refill(&mut self, now: Instant) {
        let passed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + passed * self.rate).min(self.burst);
        self.last = now;
    }
}

/// The share of strangers in the new requests.
pub(crate) struct Strangers {
    requests: Bucket,
    invites: Bucket,
}

impl Strangers {
    pub(crate) fn new(now: Instant) -> Self {
        Strangers {
            requests: Bucket::new(REQUEST_RATE, REQUEST_BURST, now),
            invites: Bucket::new(INVITE_RATE, INVITE_BURST, now),
        }
    }

    /// Count a stranger's new request (`invite`: an INVITE) at `now`: false when there is no room for it.
    pub(crate) fn admit(&mut self, invite: bool, now: Instant) -> bool {
        self.requests.refill(now);
        self.invites.refill(now);
        if self.requests.tokens < 1.0 || (invite && self.invites.tokens < 1.0) {
            return false;
        }
        self.requests.tokens -= 1.0;
        if invite {
            self.invites.tokens -= 1.0;
        }
        true
    }
}

/// Whether strangers are still taken while `running` transactions of at most `most` (0 for no limit) run: the last
/// quarter is kept for known sources.
pub(crate) fn room_for_strangers(running: usize, most: usize) -> bool {
    most == 0 || running < most - most / 4
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{room_for_strangers, Strangers};

    #[test]
    fn strangers_have_a_burst_and_a_rate_together_and_invites_a_smaller_one() {
        let start = Instant::now();
        let mut strangers = Strangers::new(start);
        let invites = (0..1_000).filter(|_| strangers.admit(true, start)).count();
        assert_eq!(invites, 500);
        // other requests have what is left
        let others = (0..3_000).filter(|_| strangers.admit(false, start)).count();
        assert_eq!(others, 1_500);
        let later = start + Duration::from_secs(1);
        assert_eq!((0..1_000).filter(|_| strangers.admit(true, later)).count(), 50);
        assert_eq!((0..1_000).filter(|_| strangers.admit(false, later)).count(), 150);
    }

    #[test]
    fn the_last_quarter_of_the_transactions_is_kept_for_known_sources() {
        assert!(room_for_strangers(1_499, 2_000));
        assert!(!room_for_strangers(1_500, 2_000));
        assert!(room_for_strangers(1_000_000, 0));
    }
}
