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

//! What other servers may send (plans/archive/JMP-Chat.md §4.2): a rate and a burst of stanzas a second for one remote domain
//! across all of its inbound streams, [`SHARED`] times it for the domains of one parent and for those of one source
//! address, and [`TOTAL`] times it for all of them, a stanza past any of them waiting with its stream; and the domains
//! an administrator blocked ([`Blocks`]), for every domain served here or for one. The stanza size and depth limits are
//! the framing's ([`crate::framing::StreamReader`]).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::source_guard::source_key;
use moqui_lib::sync::lock;
use tokio::sync::watch;

/// The allowances kept; past this the full ones are let go, then the one used longest ago.
const KEPT: usize = 10_000;
/// The domains of one parent (a server's own, its rooms' and services'), and those at one source address (a host of
/// many domains), may together send this many times one domain's rate.
const SHARED: f64 = 4.0;
/// Every domain together may send this many times one domain's rate.
const TOTAL: f64 = 20.0;
/// The most streams the domains of one parent are authenticated on at once through load balancers, as many as one source
/// may have open.
const BALANCED: usize = 20;

/// Where a stream another server opened is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// An address: it is one source's, whose streams share limits.
    Of(IpAddr),
    /// A trusted load balancer, which stands for all of the servers behind it: no limit of one source holds.
    Many,
}

impl From<IpAddr> for Source {
    fn from(address: IpAddr) -> Self {
        Self::Of(address)
    }
}

impl Source {
    /// The source its streams are counted for ([`source_key`]).
    pub(super) fn key(self) -> Self {
        match self {
            Self::Of(address) => Self::Of(source_key(address)),
            Self::Many => Self::Many,
        }
    }
}

/// Whose allowance.
#[derive(PartialEq, Eq, Hash, Clone)]
enum Whose {
    All,
    Source(IpAddr),
    Parent(String),
    Domain(String),
}

struct Buckets {
    rate: f64,
    burst: f64,
    /// (stanzas left, when last counted, the times one domain's rate it has)
    left: HashMap<Whose, (f64, Instant, f64)>,
}

impl Buckets {
    /// How long until `whose` allowance, `times` one domain's rate, has a stanza at `now`: none when it has one. A new
    /// `whose` has its whole burst, and nothing is kept for it until it takes from it ([`Buckets::take`]).
    fn wait(&self, whose: &Whose, times: f64, now: Instant) -> Option<Duration> {
        let rate = self.rate * times;
        let left = self.left.get(whose).map_or(self.burst * times, |(count, at, _)| {
            (*count + now.saturating_duration_since(*at).as_secs_f64() * rate).min(self.burst * times)
        });
        (left < 1.0).then(|| Duration::try_from_secs_f64((1.0 - left) / rate).unwrap_or(Duration::MAX))
    }

    /// Take one stanza from `whose` allowance at `now`.
    fn take(&mut self, whose: Whose, times: f64, now: Instant) {
        let (rate, burst) = (self.rate, self.burst);
        let left = &mut self.left;
        if left.len() >= KEPT && !left.contains_key(&whose) {
            left.retain(|_, (count, at, times)| {
                *count + now.saturating_duration_since(*at).as_secs_f64() * rate * *times < burst * *times
            });
            while left.len() >= KEPT {
                let Some(oldest) = left
                    .iter()
                    .min_by_key(|(_, (_, at, _))| *at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                left.remove(&oldest);
            }
        }
        let (count, at, _) = left.entry(whose).or_insert((burst * times, now, times));
        *count = (*count + now.saturating_duration_since(*at).as_secs_f64() * rate * times).min(burst * times) - 1.0;
        *at = now;
    }
}

/// The blocked domains now.
#[derive(Default)]
pub(crate) struct Lists {
    /// For every domain served here.
    all: HashSet<String>,
    /// For one domain served here, by it.
    of: HashMap<String, HashSet<String>>,
}

/// The remote domains an administrator blocked, with their subdomains: no stream of theirs opens and none stays open.
/// The list is the node's, for every domain it serves; an edge node also has one for each domain of a paired node
/// ([`Blocks::set_each`]), which holds for that domain alone.
#[derive(Default)]
pub struct Blocks {
    lists: watch::Sender<Lists>,
}

impl Blocks {
    /// Block `domains` and no other from now on, for every domain served; true when that changed what is blocked. The
    /// streams of a domain just blocked close.
    pub fn set(&self, domains: impl IntoIterator<Item = String>) -> bool {
        let domains = normalized(domains);
        self.lists.send_if_modified(|now| {
            let changed = now.all != domains;
            if changed {
                now.all = domains;
            }
            changed
        })
    }

    /// Block what `lists` has for each domain served here, by it, and nothing else for one domain alone from now on;
    /// true when that changed what is blocked. A stream used only for domains that block its server closes.
    pub fn set_each(&self, lists: impl IntoIterator<Item = (String, Vec<String>)>) -> bool {
        let lists: HashMap<String, HashSet<String>> = lists
            .into_iter()
            .map(|(ours, domains)| (normalize(&ours), normalized(domains)))
            .filter(|(_, domains)| !domains.is_empty())
            .collect();
        self.lists.send_if_modified(|now| {
            let changed = now.of != lists;
            if changed {
                now.of = lists;
            }
            changed
        })
    }

    /// The domains blocked for every domain served, sorted.
    pub fn list(&self) -> Vec<String> {
        let mut domains: Vec<String> = self.lists.borrow().all.iter().cloned().collect();
        domains.sort();
        domains
    }

    /// Whether `domain`, or a domain it is a subdomain of, is blocked for every domain served.
    pub fn is_blocked(&self, domain: &str) -> bool {
        holds(&self.lists.borrow().all, domain)
    }

    /// Whether `domain`, or a domain it is a subdomain of, is blocked for `ours`, a domain served here.
    pub fn is_blocked_for(&self, ours: &str, domain: &str) -> bool {
        let lists = self.lists.borrow();
        holds(&lists.all, domain)
            || (!lists.of.is_empty() && lists.of.get(&normalize(ours)).is_some_and(|list| holds(list, domain)))
    }

    /// Tells of each change from now on.
    pub(crate) fn changes(&self) -> watch::Receiver<Lists> {
        self.lists.subscribe()
    }
}

/// Whether `blocked` has `domain` or a domain it is a subdomain of.
fn holds(blocked: &HashSet<String>, domain: &str) -> bool {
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

fn normalized(domains: impl IntoIterator<Item = String>) -> HashSet<String> {
    domains
        .into_iter()
        .map(|domain| normalize(&domain))
        .filter(|domain| !domain.is_empty())
        .collect()
}

/// A stream's place among those the domains of a parent are authenticated on through load balancers, given back by its
/// drop.
pub(super) struct Place {
    parent: String,
    held: Arc<Mutex<HashMap<String, usize>>>,
}

impl Place {
    /// Whether it is that of `domain`'s parent.
    pub(super) fn is_of(&self, domain: &str) -> bool {
        self.parent == parent(domain)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut held = lock(&self.held);
        if let Some(count) = held.get_mut(&self.parent) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.parent);
            }
        }
    }
}

/// The rates and block list, shared by every s2s stream of a node.
pub struct Limits {
    buckets: Mutex<Buckets>,
    /// The streams through load balancers by the parent of the domains authenticated on them.
    balanced: Arc<Mutex<HashMap<String, usize>>>,
    /// The blocked domains, which whoever reads the administrator's list sets.
    pub blocks: Arc<Blocks>,
}

impl Limits {
    pub fn new(rate: f64, burst: f64) -> Limits {
        Limits {
            buckets: Mutex::new(Buckets {
                rate,
                burst,
                left: HashMap::new(),
            }),
            balanced: Arc::default(),
            blocks: Arc::default(),
        }
    }

    /// A place for one more stream through a load balancer that `domain` is authenticated on; none when the domains of
    /// its parent have [`BALANCED`].
    pub(super) fn place(&self, domain: &str) -> Option<Place> {
        let parent = parent(domain).to_string();
        let mut held = lock(&self.balanced);
        let count = held.entry(parent.clone()).or_default();
        if *count >= BALANCED {
            return None;
        }
        *count += 1;
        Some(Place {
            parent,
            held: Arc::clone(&self.balanced),
        })
    }

    /// Take new limits; each allowance carries on under them.
    pub fn set_limits(&self, rate: f64, burst: f64) {
        let mut buckets = lock(&self.buckets);
        buckets.rate = rate;
        buckets.burst = burst;
    }

    /// Whether `domain`, on a stream from `source`, may send one more stanza at `now`, which takes it from their
    /// allowances: its own, its parent's, the source's and all domains'.
    pub fn allow(&self, domain: &str, source: impl Into<Source>, now: Instant) -> bool {
        self.wait(domain, source, now).is_none()
    }

    /// Take a stanza of `domain`, on a stream from `source`, from their allowances at `now`: none when it was taken, else
    /// how long until they may have one. All of them are asked before any is taken from, so a server past its own rate
    /// takes nothing of what the others share.
    pub fn wait(&self, domain: &str, source: impl Into<Source>, now: Instant) -> Option<Duration> {
        let source = match source.into() {
            Source::Of(address) => Some((Whose::Source(source_key(address)), SHARED)),
            Source::Many => None,
        };
        let mut buckets = lock(&self.buckets);
        let whose: Vec<_> = [
            (Whose::Domain(domain.to_string()), 1.0),
            (Whose::Parent(parent(domain).to_string()), SHARED),
            (Whose::All, TOTAL),
        ]
        .into_iter()
        .chain(source)
        .collect();
        let wait = whose
            .iter()
            .filter_map(|(whose, times)| buckets.wait(whose, *times, now))
            .max();
        if wait.is_none() {
            for (whose, times) in whose {
                buckets.take(whose, times, now);
            }
        }
        wait
    }

    /// Whether `domain`, or a domain it is a subdomain of, is blocked for every domain served.
    pub fn is_blocked(&self, domain: &str) -> bool {
        self.blocks.is_blocked(domain)
    }

    /// Whether `domain`, or a domain it is a subdomain of, is blocked for `ours`, a domain served here.
    pub fn is_blocked_for(&self, ours: &str, domain: &str) -> bool {
        self.blocks.is_blocked_for(ours, domain)
    }
}

/// The labels country registries register names under.
const REGISTRY_LABELS: [&str; 10] = ["ac", "co", "com", "edu", "go", "gov", "ne", "net", "or", "org"];

/// The domain one party likely holds `domain` under: its last two labels, or three where the last two look like a
/// registry's (`co.uk`, `com.au`). Unrelated domains of a longer public suffix share one, which only makes them share
/// limits meant for many domains.
pub(crate) fn parent(domain: &str) -> &str {
    let mut dots = domain.rmatch_indices('.').map(|(at, _)| at);
    let (Some(last), Some(second)) = (dots.next(), dots.next()) else {
        return domain;
    };
    let registry = domain.len() - last - 1 == 2 && REGISTRY_LABELS.contains(&&domain[second + 1..last]);
    match (registry, dots.next()) {
        (true, Some(third)) => &domain[third + 1..],
        (true, None) => domain,
        (false, _) => &domain[second + 1..],
    }
}

fn normalize(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_lowercase()
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
