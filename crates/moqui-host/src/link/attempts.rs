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

//! What the accepting ends count by source before a caller is known: Pair calls ([`SourceAttempts`]) and up connections
//! refused ([`UpRefusals`]).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

/// The sources counted at once; a new source past it is refused until a sweep frees room.
const MAX_SOURCES: usize = 10_000;

/// The paired keys kept in memory to tell them from strangers' (SEC-CLU-84): far more than a node's pairings.
const MAX_KNOWN_KEYS: usize = 10_000;

/// The refused up connections of one source in a window that are logged at info; the rest at debug (SEC-CLU-84).
const LOGGED_REFUSALS: u32 = 3;

/// Calls by source (an IPv6 /64 is one, an IPv4-mapped address its IPv4 one): when its window began, and how
/// many since. Bounded at [`MAX_SOURCES`]; the sources whose window ended are swept at most once a window, not
/// on every call (plans/archive/High-Level-Review.md HL-032).
#[derive(Default)]
pub(crate) struct SourceAttempts {
    by_source: HashMap<IpAddr, (Instant, u32)>,
    next_sweep: Option<Instant>,
}

impl SourceAttempts {
    /// Count a call from `ip` at `now`: false when its source made more than `limit` in `window`, or when the table
    /// is full of sources still in their window.
    pub(crate) fn allowed(&mut self, ip: IpAddr, now: Instant, window: Duration, limit: u32) -> bool {
        self.charge(ip, now, window) <= limit
    }

    /// Whether `ip`'s source made `limit` or more in `window` by `now`, without counting this one.
    pub(crate) fn reached(&self, ip: IpAddr, now: Instant, window: Duration, limit: u32) -> bool {
        let key = moqui_lib::source_guard::source_key(ip);
        self.by_source
            .get(&key)
            .is_some_and(|(started, count)| now.duration_since(*started) < window && *count >= limit)
    }

    /// Count a call from `ip` at `now`: how many its source made in its window, this one with them; `u32::MAX` when
    /// the table is full of sources still in their window.
    pub(crate) fn charge(&mut self, ip: IpAddr, now: Instant, window: Duration) -> u32 {
        let key = moqui_lib::source_guard::source_key(ip);
        if self.next_sweep.is_none_or(|at| now >= at) {
            self.by_source
                .retain(|_, (started, _)| now.duration_since(*started) < window);
            self.next_sweep = Some(now + window);
        }
        if self.by_source.len() >= MAX_SOURCES && !self.by_source.contains_key(&key) {
            return u32::MAX;
        }
        let (started, count) = self.by_source.entry(key).or_insert((now, 0));
        if now.duration_since(*started) >= window {
            (*started, *count) = (now, 0);
        }
        *count = count.saturating_add(1);
        *count
    }

    #[cfg(test)]
    pub(super) fn sources(&self) -> usize {
        self.by_source.len()
    }
}

/// Up connections refused (a key not paired or revoked) by source, so an anonymous client with any certificate stops
/// costing a look-up and a log line past a limit in the window (SEC-CLU-84), and the keys this process paired or took
/// an up connection of: a source past the limit is refused before the look-up only for a key not among them, so a busy
/// address (a NAT, a shared host) never blocks a paired node's links.
#[derive(Default)]
pub(crate) struct UpRefusals {
    by_source: Mutex<SourceAttempts>,
    known_keys: Mutex<HashSet<String>>,
}

impl UpRefusals {
    /// Whether an up connection of `fingerprint` from `ip` is refused with no look-up: its source was refused `limit`
    /// times or more in `window`, and the key is not one paired here.
    pub(crate) fn refuses(&self, fingerprint: &str, ip: IpAddr, window: Duration, limit: u32) -> bool {
        !lock(&self.known_keys).contains(fingerprint)
            && lock(&self.by_source).reached(ip, Instant::now(), window, limit)
    }

    /// Count a refused up connection from `ip`: whether it is one of the first of its source, to log at info.
    pub(crate) fn count(&self, ip: IpAddr, window: Duration) -> bool {
        lock(&self.by_source).charge(ip, Instant::now(), window) <= LOGGED_REFUSALS
    }

    /// Keep `fingerprint` as a key this process paired or linked; past [`MAX_KNOWN_KEYS`] the set starts again.
    pub(crate) fn note_known(&self, fingerprint: &str) {
        let mut keys = lock(&self.known_keys);
        if keys.len() >= MAX_KNOWN_KEYS && !keys.contains(fingerprint) {
            keys.clear();
        }
        keys.insert(fingerprint.to_string());
    }
}
