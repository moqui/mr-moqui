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
//! closes when idle. At most `max_domains` domains have one at once.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use minidom::Element;
use moqui_lib::sync::lock;
use tokio::sync::{mpsc, oneshot};

use super::S2s;

/// How many stanzas may wait for one remote domain's stream; past this a stanza is refused.
pub const QUEUE: usize = 1024;

/// What an outbound stream is asked to do.
pub(crate) enum Cmd {
    /// Send a stanza in the client namespace; when it was queued.
    Stanza(Element, Instant),
    /// Ask whether `key` is the dialback key of the remote domain for our `from` and the stream `id`.
    Verify {
        from: String,
        id: String,
        key: String,
        reply: oneshot::Sender<bool>,
    },
}

struct Handle {
    id: u64,
    tx: mpsc::Sender<Cmd>,
}

/// The outbound streams by remote domain.
#[derive(Default)]
pub(crate) struct Pool {
    streams: Mutex<HashMap<String, Handle>>,
    next_id: AtomicU64,
}

impl Pool {
    /// Give `cmd` to `domain`'s stream, starting one when there is none.
    pub(crate) fn submit(&self, s2s: &Arc<S2s>, domain: &str, cmd: Cmd) -> Result<(), String> {
        let mut streams = lock(&self.streams);
        let cmd = match streams.get(domain) {
            Some(handle) => match handle.tx.try_send(cmd) {
                Ok(()) => return Ok(()),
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
        if streams.len() >= s2s.config.max_domains {
            return Err(format!(
                "{domain} not reached: streams to {} domains are open",
                streams.len()
            ));
        }
        let (tx, rx) = mpsc::channel(QUEUE);
        if tx.try_send(cmd).is_err() {
            return Err(format!("{domain} not reached"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        streams.insert(domain.to_string(), Handle { id, tx });
        s2s.runtime
            .spawn(super::stream::outbound(Arc::clone(s2s), domain.to_string(), id, rx));
        Ok(())
    }

    /// Take out `domain`'s stream `id` as it ends; a newer stream of the domain stays.
    pub(crate) fn remove(&self, domain: &str, id: u64) {
        let mut streams = lock(&self.streams);
        if streams.get(domain).is_some_and(|handle| handle.id == id) {
            streams.remove(domain);
        }
    }

    pub(crate) fn domains(&self) -> Vec<String> {
        let mut domains: Vec<String> = lock(&self.streams).keys().cloned().collect();
        domains.sort();
        domains
    }
}
