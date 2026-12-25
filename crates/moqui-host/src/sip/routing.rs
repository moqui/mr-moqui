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

//! The calls on their way into the engine: those whose route the voice services are deciding, and the outbound Jingle
//! calls whose media address a STUN server is asked for. Both waits are off the engine's loop, so one server's calls,
//! or a slow database, never keep it from hanging up, dialing or placing an emergency call; each comes back as a
//! command ([`super::Command::IncomingRouted`], [`super::Command::JingleRouted`], [`super::Command::JingleDialed`]).
//!
//! What comes for such a call meanwhile is kept and worked once it is here: the Jingle stanzas of its session, and a
//! control that names a leg the engine does not know yet (its user answered or hung up before the engine had it).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use moqui_core::edge::owner::Owner;
use moqui_lib::sync::lock;
use moqui_xmpp::framing;
use moqui_xmpp::jingle::Jingle;
use moqui_xmpp::minidom::Element;
use serde_json::Value as Json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::jingle::Via;
use super::text;

/// The Jingle calls routed at once, from everywhere, from one server and on one bridge's session, which has one number.
const SESSIONS: usize = 32;
const SERVER_SESSIONS: usize = 8;
const BRIDGE_SESSIONS: usize = 2;
/// The stanzas kept for one session, and about how much memory they may take: its candidates, or its end.
const LATER: usize = 32;
const LATER_BYTES: usize = 256 * 1024;
/// The controls kept.
const CONTROLS: usize = 256;

/// The places of the trunks' calls whose route is asked at once ([`moqui_core::comms::work_at_once`]); the others wait,
/// as long as their callers do. A paired node's calls are asked down its link, and one that answers slowly holds each
/// place longer: the calls of all paired nodes leave one to the server's own, and those of one node have at most half of
/// them while there are others.
pub(super) struct Places {
    all: Arc<Semaphore>,
    paired: Arc<Semaphore>,
    of_node: usize,
    nodes: Mutex<HashMap<String, Arc<Semaphore>>>,
}

/// A call's place, until it is dropped.
pub(super) struct Placed {
    _permits: Vec<OwnedSemaphorePermit>,
}

impl Places {
    /// `most` places, at least 2.
    fn new(most: usize) -> Places {
        let most = most.max(2);
        Places {
            all: Arc::new(Semaphore::new(most)),
            paired: Arc::new(Semaphore::new(most - 1)),
            of_node: most / 2,
            nodes: Mutex::new(HashMap::new()),
        }
    }

    /// A place to ask whose a call is, which this server answers itself.
    pub(super) async fn to_ask(&self) -> Placed {
        Placed {
            _permits: permit(&self.all).await.into_iter().collect(),
        }
    }

    /// A place for a call of `owner`, once there is one: its node's share first, unless that node is `alone` paired, so a
    /// call that waits for that holds nothing others wait for.
    pub(super) async fn of(&self, owner: &Owner, alone: bool) -> Placed {
        let mut permits = Vec::with_capacity(3);
        if let Some(node) = owner.node() {
            if !alone {
                let node = Arc::clone(
                    lock(&self.nodes)
                        .entry(node.to_string())
                        .or_insert_with(|| Arc::new(Semaphore::new(self.of_node))),
                );
                permits.extend(permit(&node).await);
            }
            permits.extend(permit(&self.paired).await);
        }
        permits.extend(permit(&self.all).await);
        Placed { _permits: permits }
    }
}

/// The next permit of `places`, which are never closed.
async fn permit(places: &Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
    Arc::clone(places).acquire_owned().await.ok()
}

/// A Jingle session: its id, which is its peer's own, the peer's bare JID, and the way its stanzas go.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct SessionKey {
    pub(super) sid: String,
    pub(super) peer: String,
    pub(super) via: Via,
}

/// What came for a session while its call is routed.
#[derive(Default)]
struct Later {
    /// The peer's server, for a session by federation.
    domain: String,
    stanzas: Vec<Element>,
    bytes: usize,
    /// The administrator blocked its server meanwhile.
    blocked: bool,
    /// Its end is among the stanzas: nothing after it matters.
    ended: bool,
}

/// What waited for a session ([`Routing::end_session`]).
#[derive(Default)]
pub(super) struct Waited {
    pub(super) stanzas: Vec<Element>,
    pub(super) blocked: bool,
}

pub(super) struct Routing {
    pub(super) places: Arc<Places>,
    /// The trunks' calls on their way.
    calls: usize,
    sessions: HashMap<SessionKey, Later>,
    /// The legs of the outbound Jingle calls on their way.
    dials: HashSet<String>,
    controls: Vec<Json>,
}

impl Default for Routing {
    fn default() -> Routing {
        Routing {
            places: Arc::new(Places::new(moqui_core::comms::work_at_once())),
            calls: 0,
            sessions: HashMap::new(),
            dials: HashSet::new(),
            controls: Vec::new(),
        }
    }
}

impl Routing {
    pub(super) fn begin_call(&mut self) {
        self.calls += 1;
    }

    pub(super) fn end_call(&mut self) {
        self.calls = self.calls.saturating_sub(1);
    }

    pub(super) fn begin_dial(&mut self, leg: &str) {
        self.dials.insert(leg.to_string());
    }

    pub(super) fn end_dial(&mut self, leg: &str) {
        self.dials.remove(leg);
    }

    /// The outbound Jingle calls on their way.
    pub(super) fn dials(&self) -> usize {
        self.dials.len()
    }

    /// Whether the calls with a leg (`legs`) and those being dialed are `most` or more; 0 is no limit.
    pub(super) fn is_full(&self, legs: usize, most: usize) -> bool {
        most > 0 && legs + self.dials() >= most
    }

    /// The call of session `key` is being routed, its peer on `domain`; false when as many as may are already.
    pub(super) fn begin_session(&mut self, key: &SessionKey, domain: &str) -> bool {
        let most = match key.via {
            Via::Federation => SERVER_SESSIONS,
            Via::Bridge(_) => BRIDGE_SESSIONS,
        };
        let of_source = self
            .sessions
            .iter()
            .filter(|(other, later)| other.via == key.via && later.domain == domain)
            .count();
        if self.sessions.len() >= SESSIONS || of_source >= most {
            return false;
        }
        let later = Later {
            domain: domain.to_string(),
            ..Later::default()
        };
        self.sessions.insert(key.clone(), later);
        true
    }

    /// The call of session `key` is routed: what came for it meanwhile.
    pub(super) fn end_session(&mut self, key: &SessionKey) -> Waited {
        self.sessions.remove(key).map_or_else(Waited::default, |later| Waited {
            stanzas: later.stanzas,
            blocked: later.blocked,
        })
    }

    pub(super) fn is_routing(&self, key: &SessionKey) -> bool {
        self.sessions.contains_key(key)
    }

    /// Keep `stanza` for session `key` while its call is routed; false when it is not, or as much as may is kept. The
    /// session's end is kept always.
    pub(super) fn keep_stanza(&mut self, key: &SessionKey, stanza: &Element) -> bool {
        let Some(later) = self.sessions.get_mut(key) else {
            return false;
        };
        if later.ended {
            return true;
        }
        let bytes = framing::weight(stanza);
        later.ended = Jingle::of_iq(stanza).is_some_and(|jingle| jingle.action == "session-terminate");
        if !later.ended && (later.stanzas.len() >= LATER || later.bytes + bytes > LATER_BYTES) {
            return false;
        }
        later.bytes += bytes;
        later.stanzas.push(stanza.clone());
        true
    }

    /// The administrator blocked the domains of `blocks`: a call of one that is being routed ends once it is here.
    pub(super) fn block(&mut self, blocks: &moqui_xmpp::s2s::limits::Blocks) {
        for (key, later) in &mut self.sessions {
            later.blocked |= key.via == Via::Federation && blocks.is_blocked(&later.domain);
        }
    }

    /// Keep `control`, whose leg the engine does not know, while a call it may be for is on its way; false when none
    /// is, or the control makes its leg itself.
    pub(super) fn keep_control(&mut self, control: &Json) -> bool {
        let leg = text(control, "callLegId");
        let makes = matches!(text(control, "action").as_str(), "dial" | "ringDevice" | "reload" | "");
        let coming = self.calls > 0 || !self.sessions.is_empty() || self.dials.contains(&leg);
        if leg.is_empty() || makes || !coming || self.controls.len() >= CONTROLS {
            return false;
        }
        self.controls.push(control.clone());
        true
    }

    /// The controls kept, to be worked again now that a call is here.
    pub(super) fn take_controls(&mut self) -> Vec<Json> {
        std::mem::take(&mut self.controls)
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
