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
//! What a socket is to be sent of its place, beside the queue of its notifications: the newest of it alone. The socket's loop
//! takes what is there when its queue is empty and the client has read what it was sent before ([`Latest::take`]); a change
//! that comes meanwhile takes the place of the one before, and who came and went is worked out as it is sent, so none of it is
//! lost.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::extract::ws::Message;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{Spot, VEILED_EVERY};

/// The short messages that wait; past it the first goes.
const SAYS: usize = 16;
/// The words of places left that wait, of a client that takes nothing.
const NOTES: usize = 16;
/// The client is asked by a ping whether it has read what it was sent, each time after so many bytes,
const PING_AFTER: u64 = 4 * 1024;
/// and is sent no more of its place while so many are not known to be read. Whatever is sent after them, a call's frame too,
/// waits behind them in the connection, and a client that reads nothing at all is not closed for them.
const UNREAD: u64 = 16 * 1024;
/// What the pings begin with.
const PING: &[u8; 4] = b"room";

/// A person who is seen veiled.
#[derive(Clone, Debug)]
pub(super) struct Veiled {
    pub(super) mark: u32,
    /// Whose mark it is, which is never sent.
    pub(super) of: u32,
    pub(super) at: [i32; 3],
}

/// All a page is to see of its place.
#[derive(Clone, Debug, Default)]
pub(super) struct View {
    pub(super) place: Arc<str>,
    /// Each as the frame has them, by their ids.
    pub(super) people: BTreeMap<u32, Arc<str>>,
    pub(super) at: Vec<(u32, Spot)>,
    pub(super) veiled: Vec<Veiled>,
    pub(super) more: usize,
}

/// A short message as this page is told it.
#[derive(Clone, Debug)]
pub(super) struct Say {
    pub(super) from: Option<u32>,
    pub(super) what: String,
    pub(super) to: Option<u32>,
    pub(super) at: Option<[i32; 2]>,
    pub(super) text: Option<String>,
}

#[derive(Default)]
struct Out {
    notes: VecDeque<String>,
    /// The page joined, or is told anew what it sees; sent with those who are there, once that is known.
    joined: Option<Json>,
    view: Option<View>,
    says: VecDeque<Say>,
    /// What the client was sent: the people, where they are, and when one it was sent went.
    people: HashMap<u32, Arc<str>>,
    snap: String,
    gone: HashMap<u32, Instant>,
    /// Something was held back that is to be sent with no other change.
    held_back: bool,
    sent: u64,
    pinged: u64,
    read: u64,
}

#[derive(Default)]
pub(crate) struct Latest {
    out: Mutex<Out>,
    ready: tokio::sync::Notify,
}

impl Latest {
    /// Wait until there may be something to send.
    pub(crate) async fn ready(&self) {
        self.ready.notified().await;
    }

    pub(super) fn joined(&self, frame: Json) {
        let mut out = lock(&self.out);
        out.view = None;
        out.says.clear();
        out.joined = Some(frame);
    }

    /// The page is out of its place, and told so.
    pub(super) fn left(&self, place: &str, why: &str) {
        let mut out = lock(&self.out);
        out.empty();
        if out.notes.len() >= NOTES {
            out.notes.pop_front();
        }
        out.notes
            .push_back(json!({ "room": "left", "place": place, "why": why }).to_string());
        self.ready.notify_one();
    }

    /// The page is out of its place by its own word.
    pub(super) fn clear(&self) {
        lock(&self.out).empty();
    }

    pub(super) fn show(&self, view: View) {
        lock(&self.out).view = Some(view);
        self.ready.notify_one();
    }

    /// Send what was held back, when there is some.
    pub(super) fn poke(&self) {
        if lock(&self.out).held_back {
            self.ready.notify_one();
        }
    }

    pub(super) fn say(&self, say: Say) {
        let mut out = lock(&self.out);
        if out.says.len() >= SAYS {
            out.says.pop_front();
        }
        out.says.push_back(say);
        self.ready.notify_one();
    }

    /// The client answered a ping: it has read what it was sent before it.
    pub(crate) fn heard(&self, pong: &[u8]) {
        let Some(read) = pong.strip_prefix(PING).and_then(|count| count.try_into().ok()) else {
            return;
        };
        let mut out = lock(&self.out);
        out.read = out.read.max(u64::from_be_bytes(read).min(out.sent));
        if out.held_back {
            self.ready.notify_one();
        }
    }

    /// The frames to send now.
    pub(crate) fn take(&self, now: Instant) -> Vec<Message> {
        let mut out = lock(&self.out);
        if out.sent - out.read >= UNREAD {
            out.held_back = true;
            return Vec::new();
        }
        let frames = out.frames(now);
        let bytes: usize = frames.iter().map(String::len).sum();
        out.sent += u64::try_from(bytes).unwrap_or_default();
        let mut messages: Vec<Message> = frames.into_iter().map(|frame| Message::Text(frame.into())).collect();
        if out.sent - out.pinged >= PING_AFTER {
            out.pinged = out.sent;
            messages.push(Message::Ping([&PING[..], &out.sent.to_be_bytes()].concat().into()));
        }
        messages
    }
}

impl Out {
    /// Nothing of a place is left to send.
    fn empty(&mut self) {
        self.joined = None;
        self.view = None;
        self.says.clear();
        self.people.clear();
        self.snap.clear();
        self.gone.clear();
        self.held_back = false;
    }

    fn frames(&mut self, now: Instant) -> Vec<String> {
        self.held_back = false;
        let mut frames: Vec<String> = self.notes.drain(..).collect();
        let Some(view) = &self.view else {
            return frames;
        };
        if let Some(mut frame) = self.joined.take() {
            self.gone.clear();
            // whom it was sent before and is not any more it is not told of by a mark at once either
            let went = self.people.keys().filter(|id| !view.people.contains_key(id));
            self.gone.extend(went.map(|id| (*id, now)));
            frame["people"] = view.people.values().filter_map(|person| parsed(person)).collect();
            frames.push(frame.to_string());
            self.people = view
                .people
                .iter()
                .map(|(id, person)| (*id, Arc::clone(person)))
                .collect();
            self.snap.clear();
        } else {
            let came = view
                .people
                .iter()
                .filter(|(id, person)| self.people.get(id) != Some(person));
            let came: Vec<(u32, Arc<str>)> = came.map(|(id, person)| (*id, Arc::clone(person))).collect();
            let mut went: Vec<u32> = self
                .people
                .keys()
                .filter(|id| !view.people.contains_key(id))
                .copied()
                .collect();
            went.sort_unstable();
            if !came.is_empty() || !went.is_empty() {
                let list: Vec<Json> = came.iter().filter_map(|(_, person)| parsed(person)).collect();
                frames.push(json!({ "room": "people", "place": &*view.place, "in": list, "out": went }).to_string());
            }
            for id in went {
                self.people.remove(&id);
                self.gone.insert(id, now);
            }
            self.people.extend(came);
        }
        let place = &*view.place;
        for say in self.says.drain(..) {
            // of one who went meanwhile, or is not among the nearest, there is nobody to show it at
            if say.from.is_some_and(|from| !self.people.contains_key(&from)) {
                continue;
            }
            let mut frame = json!({ "room": "say", "place": place, "from": say.from, "what": say.what, "to": say.to, "at": say.at });
            if let Some(text) = say.text {
                frame["text"] = Json::String(text);
            }
            frames.push(frame.to_string());
        }
        let late = |went: &Instant| now.saturating_duration_since(*went) < VEILED_EVERY;
        self.gone.retain(|_, went| late(went));
        let mut veiled: Vec<[i64; 4]> = Vec::new();
        for one in &view.veiled {
            if self.people.contains_key(&one.of) || self.gone.contains_key(&one.of) {
                self.held_back = true;
                continue;
            }
            let [x, z, moving] = one.at.map(i64::from);
            veiled.push([i64::from(one.mark), x, z, moving]);
        }
        let at: Vec<[i64; 5]> = view
            .at
            .iter()
            .map(|(id, spot)| {
                [
                    i64::from(*id),
                    i64::from(spot.x),
                    i64::from(spot.z),
                    i64::from(spot.turn),
                    i64::from(spot.gait),
                ]
            })
            .collect();
        let snap = json!({ "room": "snap", "place": place, "at": at, "veiled": veiled, "more": view.more }).to_string();
        // of a place with nobody else in it there is nothing to say
        let nothing = self.snap.is_empty() && at.is_empty() && veiled.is_empty() && view.more == 0;
        if snap != self.snap && !nothing {
            frames.push(snap.clone());
            self.snap = snap;
        }
        frames
    }
}

fn parsed(person: &str) -> Option<Json> {
    serde_json::from_str(person).ok()
}
