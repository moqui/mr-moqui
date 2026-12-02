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

//! What one remote domain may send (plans/archive/JMP-Chat.md §4.2): a rate and a burst of stanzas a second across all of its
//! inbound streams, and a block list an admin keeps. The stanza size and depth limits are the framing's
//! ([`crate::framing::StreamReader`]).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use moqui_lib::sync::lock;

/// The domains whose allowance is kept; past this the full ones are let go, then the one used longest ago.
const KEPT: usize = 10_000;

struct Buckets {
    rate: f64,
    burst: f64,
    /// domain → (stanzas left, when last counted)
    left: HashMap<String, (f64, Instant)>,
}

/// The per-domain rate and block list, shared by every s2s stream of a node.
pub struct Limits {
    buckets: Mutex<Buckets>,
    blocked: Mutex<HashSet<String>>,
}

impl Limits {
    pub fn new(rate: f64, burst: f64) -> Limits {
        Limits {
            buckets: Mutex::new(Buckets {
                rate,
                burst,
                left: HashMap::new(),
            }),
            blocked: Mutex::new(HashSet::new()),
        }
    }

    /// Take new limits; each domain's allowance carries on under them.
    pub fn set_limits(&self, rate: f64, burst: f64) {
        let mut buckets = lock(&self.buckets);
        buckets.rate = rate;
        buckets.burst = burst;
    }

    /// Whether `domain` may send one more stanza at `now`, which takes it from its allowance.
    pub fn allow(&self, domain: &str, now: Instant) -> bool {
        let mut buckets = lock(&self.buckets);
        let (rate, burst) = (buckets.rate, buckets.burst);
        let left = &mut buckets.left;
        if left.len() >= KEPT && !left.contains_key(domain) {
            left.retain(|_, (count, at)| *count + now.saturating_duration_since(*at).as_secs_f64() * rate < burst);
            while left.len() >= KEPT {
                let Some(oldest) = left.iter().min_by_key(|(_, (_, at))| *at).map(|(key, _)| key.clone()) else {
                    break;
                };
                left.remove(&oldest);
            }
        }
        let (count, at) = left.entry(domain.to_string()).or_insert((burst, now));
        *count = (*count + now.saturating_duration_since(*at).as_secs_f64() * rate).min(burst);
        *at = now;
        if *count < 1.0 {
            return false;
        }
        *count -= 1.0;
        true
    }

    /// Block `domain` and its subdomains: their streams are refused, and an open one is closed at its next stanza.
    pub fn block(&self, domain: &str) {
        lock(&self.blocked).insert(normalize(domain));
    }

    pub fn unblock(&self, domain: &str) {
        lock(&self.blocked).remove(&normalize(domain));
    }

    /// The blocked domains, sorted.
    pub fn blocked(&self) -> Vec<String> {
        let mut domains: Vec<String> = lock(&self.blocked).iter().cloned().collect();
        domains.sort();
        domains
    }

    /// Whether `domain`, or a domain it is a subdomain of, is blocked.
    pub fn is_blocked(&self, domain: &str) -> bool {
        let blocked = lock(&self.blocked);
        if blocked.is_empty() {
            return false;
        }
        let domain = normalize(domain);
        let mut rest = domain.as_str();
        loop {
            if blocked.contains(rest) {
                return true;
            }
            match rest.split_once('.') {
                Some((_, parent)) => rest = parent,
                None => return false,
            }
        }
    }
}

fn normalize(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_lowercase()
}
