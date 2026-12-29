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

//! The outbound streams, one per remote domain (plans/archive/JMP-Chat.md §4.2). The first stanza for a domain starts its
//! stream ([`super::stream::outbound`]); stanzas queue in its channel while it connects and authenticates, and are
//! returned `remote-server-timeout` past the timeout or `remote-server-not-found` when it cannot be reached. A stream
//! closes when idle.
//!
//! At most `max_domains` domains have a stream at once, shared out so that no other server uses them up:
//!
//! - One started to verify a dialback key, before anything is proved, and never used for a stanza closes soon after
//!   the answer. Such streams have a quarter of the places, and one source address or parent domain a small share of
//!   those; past either, the key is not verified.
//! - A stanza always gets a stream. The domains of one parent have at most a quarter of the places, and when those or
//!   all places are taken the stream unused the longest is let go: with all taken, one of those the stanza's sender had
//!   started while it has a quarter or more of them, so nobody who writes to many servers takes the others' streams. A
//!   stream in use, by our users above all, is used lately, so it stays; one let go is opened again when it is needed.
//!
//! What waits is bounded by its memory as well as its count ([`QUEUE_BYTES`], [`ALL_BYTES`]), so a server that takes
//! nothing costs this one a known amount.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use minidom::Element;
use moqui_lib::sync::lock;
use tokio::sync::{mpsc, oneshot};

use super::limits::{parent, Source};
use super::S2s;
use crate::session::xml::attr;
use crate::{framing, jids};

/// How many stanzas may wait for one remote domain's stream; past this a stanza is refused. A room's answer to a join has
/// one for each occupant (`XmppFederation.js` holds them to 2000).
pub const QUEUE: usize = 2048;
/// About how much memory the stanzas waiting for one remote domain may take ([`framing::weight`]).
const QUEUE_BYTES: usize = 16 * 1024 * 1024;
/// The same for every remote domain together; once half of it is taken, the domains of one parent have a quarter.
const ALL_BYTES: usize = 128 * 1024 * 1024;
/// What of [`ALL_BYTES`] only a domain with at most [`LITTLE_BYTES`] waiting may take, so that servers that take nothing
/// leave room for the others.
const KEPT_BYTES: usize = ALL_BYTES / 8;
const LITTLE_BYTES: usize = 512 * 1024;

/// The memory of the stanzas that wait, for one domain or for all.
type Waiting = Arc<AtomicUsize>;

/// A stanza for a stream, in the client namespace, and when it was queued.
pub(crate) struct Queued {
    pub(crate) stanza: Element,
    pub(crate) at: Instant,
    /// Its memory, counted until it is sent or returned.
    pub(super) held: Option<Held>,
}

impl Queued {
    pub(crate) fn new(stanza: Element) -> Queued {
        Queued {
            stanza,
            at: Instant::now(),
            held: None,
        }
    }
}

/// A waiting stanza's memory, counted for its domain and for all.
pub(super) struct Held {
    bytes: usize,
    counted: [Waiting; 2],
}

impl Held {
    fn new(bytes: usize, counted: [Waiting; 2]) -> Held {
        for waiting in &counted {
            waiting.fetch_add(bytes, Ordering::Relaxed);
        }
        Held { bytes, counted }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for waiting in &self.counted {
            waiting.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

/// What an outbound stream is asked to do.
pub(crate) enum Cmd {
    /// Send a stanza.
    Stanza(Queued),
    /// Ask whether `key` is the dialback key of the remote domain for our `from` and the stream `id`, which `source`
    /// opened.
    Verify {
        from: String,
        id: String,
        key: String,
        source: Source,
        reply: oneshot::Sender<bool>,
    },
}

struct Handle {
    id: u64,
    tx: mpsc::Sender<Cmd>,
    /// Dropped with the handle: a stream still connecting ends then.
    _kept: oneshot::Sender<()>,
    /// When it was last given something to do.
    used: Instant,
    /// The source that had it started to verify a key, until it carries a stanza.
    verifying: Option<Source>,
    /// The bare JID of ours whose stanza started it; none for one started to verify a key.
    starter: Option<String>,
    /// The memory of the stanzas waiting for it.
    waiting: Waiting,
}

/// The outbound streams by remote domain.
#[derive(Default)]
pub(crate) struct Pool {
    streams: Mutex<HashMap<String, Handle>>,
    next_id: AtomicU64,
    /// The memory of the stanzas waiting for any of them.
    waiting: Waiting,
}

/// The places of `max_domains` that the domains of one parent, and the streams that only verify, may have.
fn share(max_domains: usize) -> usize {
    (max_domains / 4).max(1)
}

/// The streams one source address, and the domains of one parent, may have started only to verify.
fn verify_share(max_domains: usize) -> usize {
    (share(max_domains) / 8).max(1)
}

/// The streams that all the servers behind a trusted load balancer may have started only to verify: most of the share of
/// those that verify, so a server that comes to this one itself has a place too.
fn balancer_share(max_domains: usize) -> usize {
    (share(max_domains) * 3 / 4).max(1)
}

/// The bare JID of ours a stanza is from.
fn starter(cmd: &Cmd) -> Option<String> {
    match cmd {
        Cmd::Stanza(queued) => jids::parse(&attr(&queued.stanza, "from")).map(|from| from.bare()),
        Cmd::Verify { .. } => None,
    }
}

/// Whether `bytes` more may wait for a domain that has `theirs` waiting while all have `all`.
fn has_room(theirs: usize, all: usize, bytes: usize) -> bool {
    // one stanza always fits a queue with nothing in it
    let fits = theirs == 0 || theirs + bytes <= QUEUE_BYTES;
    let most = if theirs + bytes <= LITTLE_BYTES {
        ALL_BYTES
    } else {
        ALL_BYTES - KEPT_BYTES
    };
    fits && all + bytes <= most
}

/// Whether the domains of `domain`'s parent have room for `bytes` more waiting for their `streams`, while all have
/// `all` waiting ([`ALL_BYTES`]).
fn family_has_room(streams: &HashMap<String, Handle>, domain: &str, bytes: usize, all: usize) -> bool {
    if all <= ALL_BYTES / 2 {
        return true;
    }
    let family = parent(domain);
    let theirs: usize = streams
        .iter()
        .filter(|(other, _)| parent(other) == family)
        .map(|(_, handle)| handle.waiting.load(Ordering::Relaxed))
        .sum();
    theirs + bytes <= ALL_BYTES / 4
}

/// Make room among `streams` for a stream to `domain` to carry `cmd`: none for a verification past its shares, and
/// for a stanza the streams let go, unused the longest.
fn make_room(streams: &mut HashMap<String, Handle>, domain: &str, cmd: &Cmd, max_domains: usize) -> Result<(), String> {
    let family = parent(domain);
    if let Cmd::Verify { source, .. } = cmd {
        let source = source.key();
        let (mut all, mut from_source, mut of_family) = (0, 0, 0);
        for (other, handle) in streams.iter() {
            let Some(asked_by) = handle.verifying else {
                continue;
            };
            all += 1;
            from_source += usize::from(asked_by == source);
            of_family += usize::from(parent(other) == family);
        }
        let most = verify_share(max_domains);
        let of_source = match source {
            Source::Of(_) => most,
            Source::Many => balancer_share(max_domains),
        };
        if all >= share(max_domains) || from_source >= of_source || of_family >= most {
            return Err(format!(
                "{domain} not asked: {all} streams verify other domains ({from_source} for the same source, \
                 {of_family} of the same parent domain)"
            ));
        }
    }
    let longest_unused = |streams: &HashMap<String, Handle>, among: &dyn Fn(&str, &Handle) -> bool| {
        streams
            .iter()
            .filter(|(other, handle)| among(other, handle))
            .min_by_key(|(_, handle)| handle.used)
            .map(|(other, _)| other.clone())
    };
    let of_family = streams.keys().filter(|other| parent(other) == family).count();
    let gone = if of_family >= share(max_domains) {
        longest_unused(streams, &|other, _| parent(other) == family)
    } else if streams.len() >= max_domains {
        let starter = starter(cmd);
        let theirs = |handle: &Handle| starter.is_some() && handle.starter == starter;
        let many = streams.values().filter(|handle| theirs(handle)).count() >= share(max_domains);
        longest_unused(streams, &|_, handle| !many || theirs(handle))
    } else {
        None
    };
    if let Some(gone) = gone {
        tracing::debug!("XMPP s2s: the stream to {gone} let go for one to {domain}");
        streams.remove(&gone);
    }
    Ok(())
}

impl Pool {
    /// Give `cmd` to `domain`'s stream, starting one when there is none ([`make_room`]).
    pub(crate) fn submit(&self, s2s: &Arc<S2s>, domain: &str, mut cmd: Cmd) -> Result<(), String> {
        let mut streams = lock(&self.streams);
        let carries = matches!(cmd, Cmd::Stanza(..));
        let waiting = streams
            .get(domain)
            .map_or_else(Waiting::default, |handle| Arc::clone(&handle.waiting));
        if let Cmd::Stanza(queued) = &mut cmd {
            queued.held = None;
            let bytes = framing::weight(&queued.stanza);
            let (theirs, all) = (waiting.load(Ordering::Relaxed), self.waiting.load(Ordering::Relaxed));
            if !has_room(theirs, all, bytes) || !family_has_room(&streams, domain, bytes, all) {
                return Err(format!("too much waits for {domain}"));
            }
            queued.held = Some(Held::new(bytes, [Arc::clone(&waiting), Arc::clone(&self.waiting)]));
        }
        let cmd = match streams.get_mut(domain) {
            Some(handle) => match handle.tx.try_send(cmd) {
                Ok(()) => {
                    handle.used = Instant::now();
                    if carries {
                        handle.verifying = None;
                    }
                    return Ok(());
                }
                Err(mpsc::error::TrySendError::Full(_)) => {
                    return Err(format!("too many stanzas wait for {domain}"));
                }
                // the stream ended and has not taken itself out yet
                Err(mpsc::error::TrySendError::Closed(cmd)) => {
                    streams.remove(domain);
                    cmd
                }
            },
            None => cmd,
        };
        make_room(&mut streams, domain, &cmd, s2s.config.max_domains)?;
        let verifying = match &cmd {
            Cmd::Verify { source, .. } => Some(source.key()),
            Cmd::Stanza(..) => None,
        };
        let starter = starter(&cmd);
        let (tx, rx) = mpsc::channel(QUEUE);
        if tx.try_send(cmd).is_err() {
            return Err(format!("{domain} not reached"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (kept, let_go) = oneshot::channel();
        let handle = Handle {
            id,
            tx,
            _kept: kept,
            used: Instant::now(),
            verifying,
            starter,
            waiting,
        };
        streams.insert(domain.to_string(), handle);
        s2s.runtime.spawn(super::stream::outbound(
            Arc::clone(s2s),
            domain.to_string(),
            id,
            rx,
            let_go,
        ));
        Ok(())
    }

    /// Take out `domain`'s stream `id` as it ends; a newer stream of the domain stays.
    pub(crate) fn remove(&self, domain: &str, id: u64) {
        let mut streams = lock(&self.streams);
        if streams.get(domain).is_some_and(|handle| handle.id == id) {
            streams.remove(domain);
        }
    }

    /// Whether `domain` has a stream, open or opening.
    pub(crate) fn has(&self, domain: &str) -> bool {
        lock(&self.streams).contains_key(domain)
    }

    pub(crate) fn domains(&self) -> Vec<String> {
        let mut domains: Vec<String> = lock(&self.streams).keys().cloned().collect();
        domains.sort();
        domains
    }
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;
