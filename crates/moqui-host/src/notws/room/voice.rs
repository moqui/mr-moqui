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

//! The voices of a place (docs/tools/Comms.md, Rooms): a page that wants to hear those around its user, or to be heard by them,
//! says so on the socket (`{"room":"voice"}`), and here it is decided, at each word and each turn, who may.
//!
//! [`Member::may_sound`] is the only place that says yes. Who hears whom is taken from what each page is told of the others
//! ([`Member::pair`]): nobody hears, or is heard by, one they are not told of. The whole of it goes to the thread of the voices
//! ([`crate::rtc::place_voices`]) after each word and at least once a second ([`Held::tell_voices`]), built from the places and
//! the pages as they are then, so nothing that puts somebody out of a place has to think of their voice.
//!
//! A line, a page's connection, is the socket's and not the person's in the place: it lasts over a door. Its name is secret to
//! its page. The page's words on the connection itself go from the socket's task to the thread ([`receive`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_rtc::{VoiceLine, VoiceState};
use serde_json::{json, Value as Json};

use super::super::rtc;
use super::page::{Inbox, Rate};
use super::rights::Sees;
use super::{come, figures, Held, Limits, Member, Person, Place, Rooms, Slot, Spot};
use crate::rtc::place_voices::{Frame, State};

/// The longest frame with an SDP, in bytes.
const LONG: usize = 64 * 1024;
/// The words of a socket in a minute, and those on its line's connection.
const WORDS: f64 = 30.0;
const FRAMES: f64 = 120.0;
/// The lines a user is given in a minute, and those one has at once.
const NEW_LINES: f64 = 10.0;
const LINES: usize = 4;
/// Somebody sounds in a space only after they were in it, seen, for this long.
const SETTLED: Duration = Duration::from_secs(1);
/// Another line is tried after this long, and after a line that was lost.
const LATER: Duration = Duration::from_secs(15);
/// A line whose servers nobody told by then is given up, as one whose servers are not known.
const ICE_WITHIN: Duration = Duration::from_secs(30);
const SOON: Duration = Duration::from_secs(1);
/// How long a line stays that may carry nothing, and how long a microphone is remembered whose line was lost.
const STAYS: Duration = Duration::from_secs(10);
/// How long a wish holds in no place.
const NOWHERE: Duration = Duration::from_secs(60);
/// Voices that are gone, as when the media server starts anew or another member of a cluster shows itself, are waited for so
/// long: until then a wish holds, and pages are not told that there are none.
const GONE: Duration = Duration::from_secs(60);
/// The state is told the thread so often, whatever changed: it lets nobody hear anybody after three seconds without.
const TOLD_EVERY: Duration = Duration::from_secs(1);

/// What a socket's slot has of its voice, for the socket's own task, which waits for no turn.
#[derive(Default)]
pub(crate) struct OfSlot {
    /// The name of its line, set with the line.
    line: Mutex<Option<Arc<str>>>,
    has_line: AtomicBool,
    /// How often where it may sound became another: `in`, which goes on over a wish that ended.
    stays: AtomicU64,
    /// What ends something is taken past the rate too, once each turn ([`Hush`]).
    hush: AtomicU8,
    rates: Mutex<Rates>,
}

#[derive(Default)]
struct Rates {
    words: Option<Rate>,
    frames: Option<Rate>,
    errors: Option<Rate>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Hush {
    Nothing,
    Microphone,
    All,
}

impl OfSlot {
    /// Whether the page has a line, or is given one.
    pub(crate) fn has_line(&self) -> bool {
        self.has_line.load(Ordering::Acquire)
    }

    fn set_line(&self, line: Option<Arc<str>>) {
        self.has_line.store(line.is_some(), Ordering::Release);
        *lock(&self.line) = line;
    }

    pub(super) fn line(&self) -> Option<Arc<str>> {
        lock(&self.line).clone()
    }

    fn take_hush(&self) -> Hush {
        match self.hush.swap(Hush::Nothing as u8, Ordering::AcqRel) {
            1 => Hush::Microphone,
            2 => Hush::All,
            _ => Hush::Nothing,
        }
    }
}

/// A word on a voice, for whoever has the lock next.
pub(super) enum Word {
    Want {
        slot: Arc<Slot>,
        listen: bool,
        no: u64,
    },
    Off {
        slot: Arc<Slot>,
        no: u64,
    },
    Microphone {
        slot: Arc<Slot>,
        on: bool,
        stay: u64,
    },
    /// The page gave its line up.
    Again {
        slot: Arc<Slot>,
        line: Arc<str>,
    },
    /// The answer for a new line; none when it could not be had.
    Ice {
        socket: u64,
        line: Arc<str>,
        ice: Option<Json>,
    },
    /// The thread says that the line's connection is up, or that the line is closed.
    Line {
        line: Arc<str>,
        is_up: bool,
    },
}

/// Why somebody may not sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// There are no voices for this page, whichever the reason.
    Nothing,
    /// There were some until just now ([`GONE`]).
    Gone,
    NotShown,
    Call,
    NoSound,
    Crossing,
}

impl Why {
    fn code(self) -> &'static str {
        match self {
            Self::Nothing => "none",
            Self::Gone => "later",
            Self::NotShown => "notShown",
            Self::Call => "call",
            Self::NoSound => "noSound",
            Self::Crossing => "crossing",
        }
    }
}

/// Where somebody may sound, and since when they are there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Space {
    place: Arc<str>,
    sound: Arc<str>,
    visit: u64,
    since: Instant,
    /// Who they are to the others.
    id: u32,
}

impl Space {
    fn is_with(&self, other: &Self) -> bool {
        self.place == other.place && self.sound == other.sound
    }
}

/// What the others are told of somebody who has a line in their space, and whom the line's voice is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Talk {
    sound: Arc<str>,
    line: Arc<str>,
    listens: bool,
    speaks: bool,
}

/// What a member of a place has for its voice, wanted or not.
pub(super) struct Part {
    /// The sound of the zone it is in, where that counts for it, and since when.
    sound: Option<Arc<str>>,
    since: Instant,
    /// Since when it is the one its tab is shown as.
    figure: Option<Instant>,
    /// The lines it may hear, the nearest first, and those that may hear it.
    hears: Vec<Arc<str>>,
    lets: Vec<Arc<str>>,
    /// The page is told that there may be voices.
    pub(super) offered: bool,
}

impl Part {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            sound: None,
            since: now,
            figure: None,
            hears: Vec::new(),
            lets: Vec::new(),
            offered: false,
        }
    }
}

/// A login key opens the socket of a program, which has no voice.
fn is_program(slot: &Slot) -> bool {
    slot.session_id == super::super::LOGIN_KEY
}

impl Member {
    /// See which space they are in, after their zone or the answer changed.
    pub(super) fn settle(&mut self, now: Instant) {
        let sound = self.rights.sound(&self.person.zone);
        if self.voice.sound != sound {
            self.voice.sound = sound;
            self.voice.since = now;
        }
        if !self.person.is_there() {
            self.voice.figure = None;
        }
    }

    /// Whether, and where, they may sound now.
    fn may_sound(&self, place: &Arc<str>, limits: &Limits, now: Instant) -> Result<Space, Why> {
        if !limits.voices || is_program(&self.slot) {
            return Err(Why::Nothing);
        }
        if self.rights.sees_unshown || !self.person.is_there() {
            return Err(Why::NotShown);
        }
        let Some(figure) = self.voice.figure else {
            return Err(Why::NotShown);
        };
        let in_call = || rtc::in_call(self.socket) || rtc::user_in_call(&self.person.user);
        if self.rights.look.status == "call" || in_call() {
            return Err(Why::Call);
        }
        let Some(sound) = self.rights.sound(&self.person.zone) else {
            return Err(Why::NoSound);
        };
        let since = self.voice.since.max(figure);
        if now.saturating_duration_since(since) < SETTLED {
            return Err(Why::Crossing);
        }
        Ok(Space {
            place: Arc::clone(place),
            sound,
            visit: self.visit,
            since,
            id: self.person.id,
        })
    }

    /// Whether the page is told of `person`, whom it sees, that they listen and that they speak.
    pub(super) fn hears_of(&self, person: &Person) -> (bool, bool) {
        let talk = person.voice.as_ref().filter(|talk| {
            self.person.is_there()
                && self.voice.sound.as_ref() == Some(&talk.sound)
                && self.rights.sees(&person.zone) == Sees::Full
        });
        talk.map_or((false, false), |talk| (talk.listens, talk.speaks))
    }

    /// Take from those the page is told of now whom they hear and who hears them. True when a word on a block is so old that
    /// it is to be asked again.
    pub(super) fn pair<'a>(&mut self, near: impl Iterator<Item = (&'a Person, Spot)>, now: Instant) -> Vec<Arc<str>> {
        self.voice.hears.clear();
        self.voice.lets.clear();
        let mut old = Vec::new();
        let (Some(own), Some(from)) = (&self.person.voice, self.person.spot) else {
            return old;
        };
        let mut hears: Vec<(f64, &Arc<str>)> = Vec::new();
        for (person, spot) in near {
            let Some(talk) = person.voice.as_ref().filter(|talk| talk.sound == own.sound) else {
                continue;
            };
            // never one's own other tab
            if person.user == self.person.user || self.rights.sees(&person.zone) != Sees::Full {
                continue;
            }
            let Some(known) = self.names.get(&person.user).filter(|known| !known.apart) else {
                continue;
            };
            if !known.holds(now) {
                old.push(Arc::clone(&person.user));
                continue;
            }
            if talk.speaks {
                let far = f64::from(spot.x - from.x).hypot(f64::from(spot.z - from.z));
                hears.push((far, &talk.line));
            }
            if talk.listens {
                self.voice.lets.push(Arc::clone(&talk.line));
            }
        }
        hears.sort_by(|one, other| one.0.total_cmp(&other.0));
        self.voice.hears = hears.into_iter().map(|(_, line)| Arc::clone(line)).collect();
        old
    }
}

impl Place {
    /// See which of the pages here are the ones their tabs are shown as, over all people of the place.
    fn find_figures(&mut self, now: Instant) {
        let shown: HashSet<*const Person> = figures(self.people()).into_iter().map(std::ptr::from_ref).collect();
        for member in &mut self.members {
            if shown.contains(&std::ptr::from_ref(&member.person)) {
                member.voice.figure.get_or_insert(now);
            } else {
                member.voice.figure = None;
            }
        }
    }

    /// Whether anybody here has a line.
    pub(super) fn has_voices(&self) -> bool {
        self.members.iter().any(|member| member.person.voice.is_some())
    }
}

/// A page's connection.
struct Line {
    name: Arc<str>,
    /// Told the page with the line; none while it is asked for.
    ice: Option<Json>,
    asked: Instant,
    is_up: bool,
}

/// A page that wants a voice.
struct Page {
    slot: Arc<Slot>,
    no: u64,
    listen: bool,
    space: Option<Space>,
    state: &'static str,
    why: &'static str,
    microphone: bool,
    microphone_why: &'static str,
    line: Option<Line>,
    /// No line is tried before.
    retry: Option<Instant>,
    /// Since when its line may carry nothing.
    idle: Option<Instant>,
    /// Since when it is in no place.
    nowhere: Option<Instant>,
    /// The microphone was on when the line was lost: where it was, and until when it may be on again.
    back: Option<(u64, Instant)>,
    told: Option<Json>,
    /// It is told what holds, also when that is what it was told last.
    is_due: bool,
}

impl Page {
    fn new(slot: Arc<Slot>) -> Self {
        Self {
            slot,
            no: 0,
            listen: false,
            space: None,
            state: "wait",
            why: Why::NoSound.code(),
            microphone: false,
            microphone_why: "",
            line: None,
            retry: None,
            idle: None,
            nowhere: None,
            back: None,
            told: None,
            is_due: true,
        }
    }

    fn stay(&self) -> u64 {
        self.slot.voice.stays.load(Ordering::Acquire)
    }

    /// Where they may sound is another space, or none any more.
    fn cross(&mut self) {
        self.slot.voice.stays.fetch_add(1, Ordering::AcqRel);
        if self.microphone {
            self.microphone_off("door");
        }
        self.back = None;
    }

    fn microphone_off(&mut self, why: &'static str) {
        self.microphone = false;
        self.microphone_why = why;
        self.back = None;
    }

    fn end_line(&mut self, due: &mut Due) {
        if let Some(line) = self.line.take() {
            self.slot.voice.set_line(None);
            due.ended.push(line.name);
        }
    }

    /// The line is gone without anybody's wish: another one soon, and the microphone as it was.
    fn lose_line(&mut self, now: Instant, due: &mut Due) {
        self.end_line(due);
        self.retry = Some(now + SOON);
        if self.microphone {
            self.microphone_off("lost");
            self.back = Some((self.stay(), now + STAYS));
        }
    }

    fn is_on(&self) -> bool {
        self.state == "on" && self.space.is_some() && self.line.as_ref().is_some_and(|line| line.ice.is_some())
    }

    /// A new line is on its way, and what the page is to know of it is not known yet.
    fn is_pending(&self) -> bool {
        self.space.is_some() && self.line.as_ref().is_some_and(|line| line.ice.is_none())
    }

    fn frame(&self) -> Json {
        let mut frame = json!({
            "room": "voice", "no": self.no, "state": self.state, "why": self.why, "in": self.stay(),
            "listen": self.listen, "mic": self.microphone, "micWhy": self.microphone_why,
        });
        if let Some(line) = &self.line {
            if let Some(ice) = &line.ice {
                frame["line"] = json!(&*line.name);
                frame["ice"] = ice.clone();
            }
        }
        frame
    }
}

/// What a page without a wish is told.
fn off_frame(slot: &Slot, no: u64, why: &str) -> Json {
    json!({
        "room": "voice", "no": no, "state": "off", "why": why, "in": slot.voice.stays.load(Ordering::Acquire),
        "listen": false, "mic": false, "micWhy": "",
    })
}

/// The pages that want a voice, by their sockets.
#[derive(Default)]
pub(super) struct Voices {
    pages: BTreeMap<u64, Page>,
    /// The number of what is told next, the thread and the pages.
    n: u64,
    sent: Vec<VoiceLine>,
    sent_at: Option<Instant>,
    /// How fast each user is given lines.
    lines: HashMap<Arc<str>, Rate>,
    /// When there last were voices on this server.
    open: Option<Instant>,
}

/// What is to be done of voices without the lock.
#[derive(Default)]
pub(super) struct Due {
    pub(super) state: Option<State>,
    pub(super) tells: Vec<(Arc<Slot>, u64, Json)>,
    /// The new lines, whose ICE servers are to be asked.
    pub(super) asks: Vec<(u64, Arc<str>)>,
    pub(super) ended: Vec<Arc<str>>,
    /// The turns are to go on.
    pub(super) wakes: bool,
}

impl Voices {
    /// No page wants a voice, and the thread knows.
    pub(super) fn is_quiet(&self) -> bool {
        self.pages.is_empty() && self.sent.is_empty()
    }

    /// See whether there are voices now.
    pub(super) fn look(&mut self, limits: &Limits, now: Instant) {
        if limits.voices {
            self.open = Some(now);
        }
    }

    /// Whether the page may have a voice here, now or as those that are gone come back.
    pub(super) fn may_offer(&self, slot: &Slot, now: Instant) -> bool {
        !is_program(slot) && self.open.is_some_and(|open| now.saturating_duration_since(open) < GONE)
    }

    fn next(&mut self) -> u64 {
        self.n += 1;
        self.n
    }

    /// The page has no wish any more.
    fn put_out(&mut self, slot: &Arc<Slot>, no: Option<u64>, why: &'static str, due: &mut Due) {
        let page = self.pages.remove(&slot.id);
        let no = no.or(page.as_ref().map(|page| page.no)).unwrap_or_default();
        if let Some(mut page) = page {
            page.end_line(due);
        }
        let n = self.next();
        due.tells.push((Arc::clone(slot), n, off_frame(slot, no, why)));
    }

    /// The page of a socket that closed is gone, and its line at once.
    pub(super) fn closed(&mut self, socket: u64, due: &mut Due) {
        if let Some(mut page) = self.pages.remove(&socket) {
            page.end_line(due);
        }
    }

    fn of_line(&mut self, name: &str) -> Option<&mut Page> {
        self.pages
            .values_mut()
            .find(|page| page.line.as_ref().is_some_and(|line| *line.name == *name))
    }

    /// A line for the page of `socket`, whose user may sound in `space`: none when there is no room for one, whether in the
    /// space, on the server or for the user.
    fn new_line(&mut self, socket: u64, space: &Space, limits: &Limits, now: Instant) -> Option<Arc<str>> {
        let user: Arc<str> = Arc::from(self.pages.get(&socket)?.slot.user_id.as_str());
        let with_lines = || self.pages.values().filter(|page| page.line.is_some());
        let is_full = with_lines().count() >= limits.voice_lines
            || with_lines().filter(|page| *page.slot.user_id == *user).count() >= LINES
            || self.is_full(socket, space, limits);
        if is_full {
            return None;
        }
        let per_second = NEW_LINES / 60.0;
        self.lines.retain(|_, rate| !rate.is_full(now, per_second, NEW_LINES));
        let mut rate = self.lines.remove(&user);
        let may = Rate::take(&mut rate, now, per_second, NEW_LINES);
        if let Some(rate) = rate {
            self.lines.insert(user, rate);
        }
        may.then(moqui_core::entity::uuid_v4)?.ok().map(Arc::from)
    }

    /// Whether so many others have a line in the space that this page may have none there.
    fn is_full(&self, socket: u64, space: &Space, limits: &Limits) -> bool {
        let others = self.pages.iter().filter(|(other, page)| {
            **other != socket && page.line.is_some() && page.space.as_ref().is_some_and(|theirs| theirs.is_with(space))
        });
        others.count() >= limits.voice_people
    }

    /// Decide of one page: where it may sound, whether it has a line, and what it is to be told.
    fn judge(&mut self, socket: u64, at: Where, limits: &Limits, now: Instant, due: &mut Due) {
        let slot = self.pages.get(&socket).map(|page| Arc::clone(&page.slot));
        let may_offer = slot.is_some_and(|slot| self.may_offer(&slot, now));
        let Some(page) = self.pages.get_mut(&socket) else {
            return;
        };
        // also a wish that came after its socket had closed, which nothing else would let go again
        if page.slot.tx.is_closed() {
            self.closed(socket, due);
            return;
        }
        let slot = Arc::clone(&page.slot);
        match slot.voice.take_hush() {
            Hush::Nothing => {}
            Hush::Microphone => page.microphone_off(""),
            Hush::All => {
                self.put_out(&slot, None, "asked", due);
                return;
            }
        }
        let is_nowhere = matches!(at, Where::Nowhere);
        let verdict = match at {
            _ if !may_offer => Err(Why::Nothing),
            _ if !limits.voices => Err(Why::Gone),
            Where::In(verdict) => verdict,
            Where::Joins | Where::Nowhere => Err(Why::NoSound),
        };
        if is_nowhere {
            let since = *page.nowhere.get_or_insert(now);
            if now.saturating_duration_since(since) >= NOWHERE {
                self.put_out(&slot, None, "asked", due);
                return;
            }
        } else {
            page.nowhere = None;
        }
        match verdict {
            Err(Why::Nothing) => self.put_out(&slot, None, Why::Nothing.code(), due),
            Err(why) => {
                if page.space.take().is_some() {
                    page.cross();
                }
                (page.state, page.why) = ("wait", why.code());
                let since = *page.idle.get_or_insert(now);
                let stays = matches!(why, Why::Crossing | Why::NoSound);
                if !stays || now.saturating_duration_since(since) >= STAYS {
                    page.end_line(due);
                }
            }
            Ok(space) => self.judge_in(socket, space, limits, now, due),
        }
    }

    /// [`Self::judge`] of one who may sound in `space`.
    fn judge_in(&mut self, socket: u64, space: Space, limits: &Limits, now: Instant, due: &mut Due) {
        let is_full = self.is_full(socket, &space, limits);
        let Some(page) = self.pages.get_mut(&socket) else {
            return;
        };
        page.idle = None;
        if page.space.as_ref() != Some(&space) {
            page.cross();
            page.space = Some(space.clone());
            page.retry = None;
            if is_full {
                page.end_line(due);
            }
        }
        let is_late = |line: &Line| line.ice.is_none() && now.saturating_duration_since(line.asked) >= ICE_WITHIN;
        if page.line.as_ref().is_some_and(is_late) {
            page.end_line(due);
            page.retry = Some(now + LATER);
        }
        if page.line.is_none() && page.retry.is_none_or(|at| at <= now) {
            let line = self.new_line(socket, &space, limits, now);
            let Some(page) = self.pages.get_mut(&socket) else {
                return;
            };
            match line {
                Some(name) => {
                    page.slot.voice.set_line(Some(Arc::clone(&name)));
                    due.asks.push((socket, Arc::clone(&name)));
                    page.line = Some(Line {
                        name,
                        ice: None,
                        asked: now,
                        is_up: false,
                    });
                }
                None => page.retry = Some(now + LATER),
            }
        }
        let Some(page) = self.pages.get_mut(&socket) else {
            return;
        };
        match &page.line {
            Some(line) if line.ice.is_some() => (page.state, page.why) = ("on", ""),
            // it is told once its servers are known
            Some(_) => {}
            None => (page.state, page.why) = ("wait", "later"),
        }
    }

    /// Turn the microphone of a page on that may have it: no other page of the user keeps its own.
    fn microphone_on(&mut self, socket: u64) {
        let Some(user) = self.pages.get(&socket).map(|page| page.slot.user_id.clone()) else {
            return;
        };
        for (other, page) in &mut self.pages {
            if *other == socket {
                (page.microphone, page.microphone_why, page.back) = (true, "", None);
            } else if page.slot.user_id == user && (page.microphone || page.back.is_some()) {
                page.microphone_off("elsewhere");
            }
        }
    }

    /// What the others are told of the member at `socket`.
    fn talk_of(&self, socket: u64) -> Option<Talk> {
        let page = self.pages.get(&socket).filter(|page| page.is_on())?;
        Some(Talk {
            sound: Arc::clone(&page.space.as_ref()?.sound),
            line: Arc::clone(&page.line.as_ref()?.name),
            listens: page.listen,
            speaks: page.microphone,
        })
    }
}

/// Where a page's user is.
enum Where {
    In(Result<Space, Why>),
    Joins,
    Nowhere,
}

impl Held {
    fn where_is(&self, socket: u64, limits: &Limits, now: Instant) -> Where {
        let member = self.at.get(&socket).and_then(|name| {
            let members = &self.places.get(name)?.members;
            let member = members.iter().find(|member| member.socket == socket)?;
            Some(member.may_sound(name, limits, now))
        });
        match member {
            Some(verdict) => Where::In(verdict),
            None if self.joining.contains_key(&socket) => Where::Joins,
            None => Where::Nowhere,
        }
    }

    /// Take a word on a voice.
    pub(super) fn take_voice(&mut self, limits: &Limits, word: Word, now: Instant, due: &mut Due) {
        match word {
            Word::Want { slot, listen, no } => {
                let page = self.voices.pages.entry(slot.id).or_insert_with(|| Page::new(slot));
                (page.listen, page.no, page.is_due) = (listen, no, true);
            }
            Word::Off { slot, no } => self.voices.put_out(&slot, Some(no), "asked", due),
            Word::Microphone { slot, on, stay } => self.take_microphone(limits, &slot, on, stay, now, due),
            Word::Again { slot, line } => {
                let page = self.voices.pages.get_mut(&slot.id);
                let has = |page: &&mut Page| page.line.as_ref().is_some_and(|own| own.name == line);
                if let Some(page) = page.filter(has) {
                    page.lose_line(now, due);
                }
            }
            Word::Ice { socket, line, ice } => {
                let page = self.voices.pages.get_mut(&socket);
                let page = page.and_then(|page| {
                    let has = page.line.as_ref().is_some_and(|own| own.name == line);
                    has.then_some(page)
                });
                let Some(page) = page else {
                    // it ended meanwhile, and what was made for it since is to end too
                    due.ended.push(line);
                    return;
                };
                match (&mut page.line, ice) {
                    (Some(line), Some(ice)) => line.ice = Some(ice),
                    _ => {
                        page.end_line(due);
                        page.retry = Some(now + LATER);
                    }
                }
            }
            Word::Line { line, is_up: false } => {
                if let Some(page) = self.voices.of_line(&line) {
                    page.lose_line(now, due);
                }
            }
            Word::Line { line, is_up: true } => {
                let Some(page) = self.voices.of_line(&line) else { return };
                if let Some(line) = &mut page.line {
                    line.is_up = true;
                }
                let (socket, stay) = (page.slot.id, page.stay());
                if page.back.take().is_some_and(|(at, until)| at == stay && now < until) {
                    self.voices.microphone_on(socket);
                }
            }
        }
    }

    /// The page turns its user's microphone on or off: on only where they are now by the page's last word on that.
    fn take_microphone(&mut self, limits: &Limits, slot: &Arc<Slot>, on: bool, stay: u64, now: Instant, due: &mut Due) {
        let socket = slot.id;
        if !self.voices.pages.contains_key(&socket) {
            let why = if self.voices.may_offer(slot, now) {
                "asked"
            } else {
                "none"
            };
            self.voices.put_out(slot, None, why, due);
            return;
        }
        if on {
            if let Some(place) = self.at.get(&socket).and_then(|name| self.places.get_mut(name)) {
                if place.of_socket(socket).is_some_and(|member| member.follow(now)) {
                    place.touch();
                }
                if place.changed {
                    place.find_figures(now);
                }
            }
            let at = self.where_is(socket, limits, now);
            self.voices.judge(socket, at, limits, now, due);
        }
        let Some(page) = self.voices.pages.get_mut(&socket) else {
            return;
        };
        page.is_due = true;
        if !on {
            page.microphone_off("");
        } else if page.stay() != stay {
            if !page.microphone {
                page.microphone_why = "door";
            }
        } else if page.is_on() && page.line.as_ref().is_some_and(|line| line.is_up) {
            self.voices.microphone_on(socket);
        }
    }

    /// Decide of all pages that want a voice, after what was said and who went. It comes before the pages are told of each
    /// other.
    pub(super) fn judge_voices(&mut self, limits: &Limits, now: Instant, due: &mut Due) {
        if limits.voices {
            let changed = self.places.values_mut().filter(|place| place.changed);
            changed.for_each(|place| place.find_figures(now));
        }
        if self.voices.is_quiet() {
            return;
        }
        let sockets: Vec<u64> = self.voices.pages.keys().copied().collect();
        for socket in sockets {
            let at = self.where_is(socket, limits, now);
            self.voices.judge(socket, at, limits, now, due);
        }
        for place in self.places.values_mut() {
            for member in &mut place.members {
                let talk = self.voices.talk_of(member.socket);
                if member.person.voice != talk {
                    member.person.voice = talk;
                    place.changed = true;
                }
            }
        }
    }

    /// Say who hears whom, all of it, and to each page what holds.
    pub(super) fn tell_voices(&mut self, now: Instant, due: &mut Due) {
        if self.voices.is_quiet() {
            return;
        }
        due.wakes = true;
        let lines = self.voice_lines();
        let voices = &mut self.voices;
        let is_late = voices
            .sent_at
            .is_none_or(|at| now.saturating_duration_since(at) >= TOLD_EVERY);
        if voices.sent != lines || (is_late && !lines.is_empty()) {
            let with_lines = voices
                .pages
                .values()
                .filter_map(|page| Some((page.line.as_ref()?, page)));
            let sockets = with_lines
                .map(|(line, page)| (Arc::clone(&line.name), page.slot.id))
                .collect();
            voices.sent.clone_from(&lines);
            voices.sent_at = Some(now);
            let voices = VoiceState {
                n: voices.next(),
                lines,
            };
            due.state = Some(State { voices, sockets });
        }
        for page in voices.pages.values_mut().filter(|page| !page.is_pending()) {
            let frame = page.frame();
            if page.is_due || page.told.as_ref() != Some(&frame) {
                page.is_due = false;
                page.told = Some(frame.clone());
                voices.n += 1;
                due.tells.push((Arc::clone(&page.slot), voices.n, frame));
            }
        }
    }

    /// Each line with whom it hears and who hears it: of the page's member as it is in its space now, and only those whose
    /// pages are in that space now too.
    fn voice_lines(&self) -> Vec<VoiceLine> {
        let on = self.voices.pages.values().filter(|page| page.is_on());
        let on: HashMap<&Arc<str>, &Space> = on
            .filter_map(|page| Some((&page.line.as_ref()?.name, page.space.as_ref()?)))
            .collect();
        let with_lines = self.voices.pages.iter();
        with_lines
            .filter_map(|(socket, page)| {
                let name = &page.line.as_ref()?.name;
                let mut line = VoiceLine {
                    line: Arc::clone(name),
                    ..VoiceLine::default()
                };
                let space = on.get(name).copied();
                let member = space.and_then(|space| {
                    let members = &self.places.get(&space.place)?.members;
                    members.iter().find(|member| member.socket == *socket)
                });
                if let (Some(space), Some(member)) = (space, member) {
                    let of_space = |lines: &[Arc<str>]| -> Vec<Arc<str>> {
                        let there = lines
                            .iter()
                            .filter(|line| on.get(line).is_some_and(|at| at.is_with(space)));
                        there.cloned().collect()
                    };
                    line.id = space.id;
                    line.speaks = page.microphone;
                    // who listens is let in once the page has read that they do, and not while its connection stands still
                    let read = member.slot.latest.listeners();
                    line.lets = of_space(&member.voice.lets);
                    line.lets
                        .retain(|line| on.get(line).is_some_and(|at| read.contains(&at.id)));
                    if page.listen {
                        line.hears = of_space(&member.voice.hears);
                    }
                }
                Some(line)
            })
            .collect()
    }
}

// ---- the socket's own task ----

/// The page is told what was wrong, at most once a second.
fn refuse(slot: &Slot, line: Option<&str>, code: &str, now: Instant) {
    if Rate::take(&mut lock(&slot.voice.rates).errors, now, 1.0, 5.0) {
        let frame = json!({ "room": "voice", "line": line, "error": code });
        let _ = slot.tx.try_send(super::super::Push {
            text: frame.to_string(),
            message_id: String::new(),
        });
    }
}

fn may_say_more(slot: &Slot, now: Instant) -> bool {
    Rate::take(&mut lock(&slot.voice.rates).frames, now, FRAMES / 60.0, FRAMES)
}

/// Whether a frame longer than others may be is to be read: an SDP of a page that has a line. It counts for the page's rate.
pub(super) fn takes_long(slot: &Slot, text: &str, now: Instant) -> bool {
    if !text.starts_with("{\"room\":\"voice\"") {
        return false;
    }
    let Some(line) = slot.voice.line() else { return false };
    let code = if text.len() > LONG {
        "tooLarge"
    } else if !may_say_more(slot, now) {
        "rate"
    } else {
        return true;
    };
    refuse(slot, Some(&line), code, now);
    false
}

/// Take a page's word on its voice, one that is `long` when [`takes_long`] let it. True when somebody has to come for the
/// [`Inbox`].
pub(super) fn receive(
    factory: &ExecutionContextFactory,
    inbox: &Inbox,
    slot: &Arc<Slot>,
    message: &Json,
    long: bool,
    now: Instant,
) -> bool {
    let text = |name: &str| message.get(name).and_then(Json::as_str);
    let what = text("do").unwrap_or_default();
    if matches!(what, "want" | "off" | "mic") {
        return !long && receive_wish(inbox, slot, message, what, now);
    }
    let Some(asked) = text("line") else { return false };
    if !long && !may_say_more(slot, now) {
        refuse(slot, Some(asked).filter(|line| line.len() <= 100), "rate", now);
        return false;
    }
    let Some(line) = slot.voice.line().filter(|line| **line == *asked) else {
        refuse(slot, Some(asked).filter(|line| line.len() <= 100), "unknown", now);
        return false;
    };
    let frame = match (what, text("sdp"), text("candidate")) {
        ("begin", Some(sdp), _) => Frame::Begin(sdp.to_string()),
        ("restart", Some(sdp), _) => Frame::Restart(sdp.to_string()),
        _ if long => {
            refuse(slot, Some(&line), "tooLarge", now);
            return false;
        }
        ("candidate", _, Some(candidate)) => Frame::Candidate(candidate.to_string()),
        ("again", ..) => {
            let slot = Arc::clone(slot);
            return inbox.put(super::Word::Voice(Word::Again { slot, line }));
        }
        _ => return false,
    };
    let taken = crate::rtc::voices(factory).map_or(Err("unknown"), |voices| voices.frame(&line, frame));
    if let Err(code) = taken {
        refuse(slot, Some(&line), code, now);
    }
    false
}

fn receive_wish(inbox: &Inbox, slot: &Arc<Slot>, message: &Json, what: &str, now: Instant) -> bool {
    let number = |name: &str| message.get(name).and_then(Json::as_u64);
    let flag = |name: &str| message.get(name).and_then(Json::as_bool);
    let word = match what {
        "want" => flag("listen").zip(number("no")).map(|(listen, no)| Word::Want {
            slot: Arc::clone(slot),
            listen,
            no,
        }),
        "off" => Some(Word::Off {
            slot: Arc::clone(slot),
            no: number("no").unwrap_or_default(),
        }),
        _ => flag("on").map(|on| Word::Microphone {
            slot: Arc::clone(slot),
            on,
            stay: number("in").unwrap_or(u64::MAX),
        }),
    };
    let Some(word) = word else { return false };
    if Rate::take(&mut lock(&slot.voice.rates).words, now, WORDS / 60.0, WORDS) {
        if matches!(word, Word::Want { .. }) {
            // an off that was refused is of the wish before this one: of that only the microphone is off
            let (hush, was, is) = (&slot.voice.hush, Hush::All as u8, Hush::Microphone as u8);
            let _ = hush.compare_exchange(was, is, Ordering::AcqRel, Ordering::Acquire);
        }
        return inbox.put(super::Word::Voice(word));
    }
    // what makes silence is not refused: the next turn takes it
    let hush = match word {
        Word::Off { .. } => Hush::All,
        Word::Microphone { on: false, .. } => Hush::Microphone,
        _ => Hush::Nothing,
    };
    slot.voice.hush.fetch_max(hush as u8, Ordering::AcqRel);
    refuse(slot, None, "rate", now);
    false
}

// ---- without the lock ----

/// Whether this server has voices: they are on, call media runs here, and no other member of a cluster lives, whose people
/// would be seen in the space and not heard.
pub(super) fn is_open(factory: &ExecutionContextFactory) -> bool {
    crate::rtc::voices(factory).is_some() && !moqui_core::cluster::has_live_peers(factory)
}

/// Do what words and turns left to do: the thread knows of a line before its page does.
pub(super) fn go(factory: &Arc<ExecutionContextFactory>, rooms: &Arc<Rooms>, due: Due) {
    if let Some(state) = due.state {
        if let Some(voices) = crate::rtc::voices(factory) {
            voices.set(state);
        }
    }
    for (slot, n, frame) in due.tells {
        slot.latest.voice(n, &frame);
    }
    for line in due.ended {
        crate::rtc::revoke_turn(factory, &line);
    }
    if let Some(runtime) = rooms.runtime() {
        for (socket, line) in due.asks {
            runtime.spawn(ask_ice(Arc::clone(factory), Arc::clone(rooms), socket, line));
        }
    }
}

/// Ask for the ICE servers of a new line, as those of a call's leg are: a credential of its own for the TURN servers.
async fn ask_ice(factory: Arc<ExecutionContextFactory>, rooms: Arc<Rooms>, socket: u64, line: Arc<str>) {
    let (of, leg) = (Arc::clone(&factory), Arc::clone(&line));
    let answer = super::super::on_pool(&factory, move || Ok(ice_of(&of, &leg))).await;
    let ice = answer.ok().flatten();
    if ice.is_none() {
        tracing::error!("the voices of a place failed: iceServers");
    }
    if rooms.inbox.put(super::Word::Voice(Word::Ice { socket, line, ice })) {
        come(&factory, &rooms);
    }
    drop(rooms);
    crate::worker::release(factory);
}

fn ice_of(factory: &ExecutionContextFactory, line: &str) -> Option<Json> {
    // who has a line, and when, is kept nowhere
    let _unrecorded = moqui_core::telemetry::unrecorded();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let urls = crate::rtc::turn_urls(factory).into_iter().map(Value::string);
    let parameters = BTreeMap::from([
        ("callLegId".to_string(), Value::string(line)),
        ("turnUrls".to_string(), Value::List(urls.collect())),
    ]);
    let options = moqui_core::service::call::CallOptions::default();
    let answer =
        moqui_core::service::call::sync_checked("org.moqui.call.CallServices.make#IceServers", &parameters, &options);
    match answer.ok()?.get("iceServers") {
        Some(servers @ Value::List(_)) => Some(moqui_lib::json::to_json(servers)),
        _ => Some(json!([])),
    }
}

/// What the thread says of a line. The next turn takes it, as the thread waits for no lock of the places; while there is a
/// line there is one.
pub(super) fn line_told(rooms: &Rooms, line: Arc<str>, is_up: bool) {
    rooms.inbox.leave(super::Word::Voice(Word::Line { line, is_up }));
}
