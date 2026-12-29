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

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::extract::ws::Message;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::page::Claims;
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

/// What tells a tab apart from the others of its user.
#[derive(Clone, Debug)]
pub(super) struct Tab {
    pub(super) id: u32,
    /// Whose it is, which is never sent.
    pub(super) user: Arc<str>,
    pub(super) label: String,
}

/// All a page is to see of its place.
#[derive(Clone, Debug, Default)]
pub(super) struct View {
    pub(super) place: Arc<str>,
    /// The page's own user.
    pub(super) me: u32,
    pub(super) user: Arc<str>,
    /// Each as the frame has them, by their ids.
    pub(super) people: BTreeMap<u32, Arc<str>>,
    /// Those of them that may be told apart by their tabs.
    pub(super) tabs: Vec<Tab>,
    /// Those of them whose cards say that they listen.
    pub(super) listeners: HashSet<u32>,
    pub(super) at: Vec<(u32, Spot)>,
    pub(super) veiled: Vec<Veiled>,
    pub(super) more: usize,
}

/// A short message as this page is told it.
#[derive(Clone, Debug)]
pub(super) struct Say {
    pub(super) from: Option<u32>,
    /// Who said it, which is never sent where `from` is not.
    pub(super) of: u32,
    pub(super) what: String,
    pub(super) to: Option<u32>,
    pub(super) at: Option<[i32; 2]>,
    pub(super) text: Option<String>,
}

impl View {
    /// Say which tab each of `people` is whose user the client is told of twice, itself counted. Only those it is told of now
    /// count: a label that came before the other tab did would say who the mark was that went just now.
    fn label(&self, people: &mut BTreeMap<u32, Arc<str>>) {
        let mut count: HashMap<&str, usize> = HashMap::from([(&*self.user, 1)]);
        for tab in self.tabs.iter().filter(|tab| people.contains_key(&tab.id)) {
            *count.entry(&tab.user).or_default() += 1;
        }
        for tab in self
            .tabs
            .iter()
            .filter(|tab| count.get(&*tab.user).is_some_and(|count| *count > 1))
        {
            if let Some(person) = people.get_mut(&tab.id) {
                if let Some(mut card) = parsed(person) {
                    card["tab"] = Json::String(tab.label.clone());
                    *person = Arc::from(card.to_string());
                }
            }
        }
    }
}

#[derive(Default)]
struct Out {
    notes: VecDeque<String>,
    /// The page joined, or is told anew what it sees; sent with those who are there, once that is known.
    joined: Option<Json>,
    view: Option<View>,
    says: VecDeque<Say>,
    /// What the client was sent: the people, where they are, whose marks, and when a person or a mark it was sent went. The
    /// first and the last two stay when the page leaves: it still knows of them when it joins again.
    people: HashMap<u32, Arc<str>>,
    snap: String,
    marks: HashSet<u32>,
    gone: HashMap<u32, Instant>,
    unmarked: HashMap<u32, Instant>,
    /// Those the client was sent last as people who listen; what of that it has not read yet, each with how much was sent
    /// then; and those it is known to have read of.
    listeners: HashSet<u32>,
    unread: VecDeque<(u64, HashSet<u32>)>,
    known: HashSet<u32>,
    /// What holds of the page's voice, and the number of the newest: it is of the page and not of its place.
    voice: Option<String>,
    voice_no: u64,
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
    /// The other way: where the page says its user is.
    pub(super) claims: Mutex<Claims>,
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
        out.note_left(place, why);
        self.ready.notify_one();
    }

    /// A join was not taken: the page is told so, and is still in the place it was in, with all it is to be told of that.
    pub(super) fn not_joined(&self, place: &str, why: &str) {
        lock(&self.out).note_left(place, why);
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

    /// What holds of the page's voice now, unless one with a greater number was told already.
    pub(super) fn voice(&self, no: u64, frame: &Json) {
        let mut out = lock(&self.out);
        if no > out.voice_no {
            out.voice_no = no;
            out.voice = Some(frame.to_string());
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
        while out.unread.front().is_some_and(|(sent, _)| *sent <= out.read) {
            out.known = out
                .unread
                .pop_front()
                .map(|(_, listeners)| listeners)
                .unwrap_or_default();
        }
        if out.held_back {
            self.ready.notify_one();
        }
    }

    /// Those the client is known to have read of that they listen to the voices of their place.
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    pub(super) fn listeners(&self) -> HashSet<u32> {
        lock(&self.out).known.clone()
    }

    /// The frames to send now.
    pub(crate) fn take(&self, now: Instant) -> Vec<Message> {
        let mut out = lock(&self.out);
        if out.sent - out.read >= UNREAD {
            out.held_back = true;
            return Vec::new();
        }
        let before = out.listeners.clone();
        let frames = out.frames(now);
        let bytes: usize = frames.iter().map(String::len).sum();
        out.sent += u64::try_from(bytes).unwrap_or_default();
        let mut messages: Vec<Message> = frames.into_iter().map(|frame| Message::Text(frame.into())).collect();
        // who listens is asked after at once: a voice waits for it
        let is_new = out.listeners != before;
        if is_new {
            let told = (out.sent, out.listeners.clone());
            out.unread.push_back(told);
        }
        if is_new || out.sent - out.pinged >= PING_AFTER {
            out.pinged = out.sent;
            messages.push(Message::Ping([&PING[..], &out.sent.to_be_bytes()].concat().into()));
        }
        messages
    }
}

impl Out {
    fn note_left(&mut self, place: &str, why: &str) {
        if self.notes.len() >= NOTES {
            self.notes.pop_front();
        }
        self.notes
            .push_back(json!({ "room": "left", "place": place, "why": why }).to_string());
    }

    /// Nothing of a place is left to send.
    fn empty(&mut self) {
        self.joined = None;
        self.view = None;
        self.says.clear();
        self.snap.clear();
        self.listeners.clear();
        self.unread.clear();
        self.known.clear();
        self.held_back = false;
    }

    /// What to send of the view. Nobody is a person and a mark within one second of each other, by what the client was
    /// sent and when: neither one who walked from a zone it sees in full into a veiled one, nor one who came out.
    fn frames(&mut self, now: Instant) -> Vec<String> {
        self.held_back = false;
        let mut frames: Vec<String> = self.notes.drain(..).chain(self.voice.take()).collect();
        let Some(view) = self.view.take() else {
            return frames;
        };
        let late = |went: &mut Instant| now.saturating_duration_since(*went) < VEILED_EVERY;
        self.gone.retain(|_, went| late(went));
        self.unmarked.retain(|_, went| late(went));
        let (waits, people): (Vec<_>, Vec<_>) = view
            .people
            .iter()
            .map(|(id, person)| (*id, Arc::clone(person)))
            .partition(|(id, _)| self.marks.contains(id) || self.unmarked.contains_key(id));
        self.held_back |= !waits.is_empty();
        let mut people: BTreeMap<u32, Arc<str>> = people.into_iter().collect();
        view.label(&mut people);
        let went: Vec<u32> = {
            let went = self.people.keys().filter(|id| !people.contains_key(id));
            let mut went: Vec<u32> = went.copied().collect();
            went.sort_unstable();
            went
        };
        self.gone.extend(went.iter().map(|id| (*id, now)));
        if let Some(mut frame) = self.joined.take() {
            frame["people"] = people.values().filter_map(|person| parsed(person)).collect();
            frames.push(frame.to_string());
            self.snap.clear();
        } else {
            let came = people.iter().filter(|(id, person)| self.people.get(id) != Some(person));
            let came: Vec<Json> = came.filter_map(|(_, person)| parsed(person)).collect();
            if !came.is_empty() || !went.is_empty() {
                frames.push(json!({ "room": "people", "place": &*view.place, "in": came, "out": went }).to_string());
            }
        }
        self.people = people.into_iter().collect();
        let listeners = view.listeners.iter().filter(|id| self.people.contains_key(id));
        self.listeners = listeners.copied().collect();
        let place = &*view.place;
        for say in std::mem::take(&mut self.says) {
            if !self.may_hear(&say, view.me) {
                continue;
            }
            let mut frame = json!({ "room": "say", "place": place, "from": say.from, "what": say.what, "to": say.to, "at": say.at });
            if let Some(text) = say.text {
                frame["text"] = Json::String(text);
            }
            frames.push(frame.to_string());
        }
        let mut marks = HashSet::new();
        let mut veiled: Vec<[i64; 4]> = Vec::new();
        for one in &view.veiled {
            if self.gone.contains_key(&one.of) {
                self.held_back = true;
                continue;
            }
            let [x, z, moving] = one.at.map(i64::from);
            veiled.push([i64::from(one.mark), x, z, moving]);
            marks.insert(one.of);
        }
        let unmarked = self.marks.difference(&marks).map(|of| (*of, now));
        self.unmarked.extend(unmarked);
        self.marks = marks;
        let at = view.at.iter().filter(|(id, _)| self.people.contains_key(id));
        let at: Vec<[i64; 5]> = at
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
        self.view = Some(view);
        frames
    }

    /// Whether the client may be told a short message now: of one who said it, or to whom, only when it knows them as a
    /// person. One said by nobody not when it knows, or knew just now, who that is.
    fn may_hear(&self, say: &Say, me: u32) -> bool {
        let known = |id: u32| self.people.contains_key(&id);
        match say.from {
            Some(from) => known(from) && say.to.is_none_or(|to| to == me || known(to)),
            None => !known(say.of) && !self.gone.contains_key(&say.of),
        }
    }
}

fn parsed(person: &str) -> Option<Json> {
    serde_json::from_str(person).ok()
}
