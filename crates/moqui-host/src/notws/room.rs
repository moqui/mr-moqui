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

//! People in one place (docs/tools/Comms.md, Rooms): JSON frames with `room` on the notification socket. A page sends `join`,
//! `at`, `say` and `leave`, and gets `joined`, `people` (who came, changed or went), `snap` (where they are, about five times a
//! second), `say` and `left`.
//!
//! Who may be in a place, where in it, how the others see them and what they see is the answer of a component's service
//! ([`moqui_core::screen::shell::ask_room`]), asked as the socket's user when they join and again within each minute. A frame
//! never says who somebody is, only where they are, and that is checked. Whether their account is one from outside the
//! framework finds itself: everybody is told so, and of such a person a name only that they chose ([`Member::name_of`]). One
//! who is not shown is sent to nobody and is sent nobody, and nobody is told of one who may not know that they are there
//! ([`Member::is_told_of`]). In a zone that one sees veiled the others are marks with no name, no look and an id that is no
//! person's ([`Person::veil`]). Each tab of a user is a person of its own, to the others and to the user's other tabs
//! ([`figures`]), and where somebody is told of two of them they are told apart by the first letters of their tabs' ids.
//!
//! What a page is to see is kept beside its socket's queue ([`Latest`]), the newest in place of what was not sent yet, so
//! positions never fill the queue its notifications and calls share. What it says is taken without waiting for the lock of
//! the places ([`page`]), which a turn holds while it decides what everyone sees. All of it is in memory alone, and nothing
//! here writes a person with a place to the log above debug. The members of a cluster with people in the same place tell
//! each other of them on the topic `room-presence` ([`cluster`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::notify;
use moqui_core::user;
use moqui_core::watch::names::{self, Known};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{CoreError, Slot};

mod asking;
mod cluster;
mod latest;
mod page;
mod rights;
#[cfg(feature = "rtc")]
mod voice;
#[cfg(not(feature = "rtc"))]
#[path = "room/voice_off.rs"]
mod voice;

use asking::{Ask, Asking, Right};
pub(super) use latest::Latest;
use latest::{Say, Tab, Veiled, View};
use page::{point, Inbox, Word};
use rights::{Look, Rights, Sees};
pub(super) use voice::OfSlot;

/// How often those in a place are told where the others are.
const TURN: Duration = Duration::from_millis(200);
/// How often those who are veiled are told, and how long one who crossed between a veiled zone and one seen in full is not
/// told at all.
const VEILED_EVERY: Duration = Duration::from_secs(1);
/// An answer of the service is good for 45 seconds, so it is asked again before, and again so soon after it failed.
const ASK_AFTER: Duration = Duration::from_secs(35);
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// What changed on the user's side makes an answer old: it is asked again at once, but no sooner after the last time than so.
const ASK_CHANGED: Duration = Duration::from_secs(1);
/// One without a good answer for this long is out, whatever the reason.
const LEASE: Duration = Duration::from_secs(60);
/// A page says where its user is at least every 20 seconds; one that said nothing for this long is out.
const QUIET: Duration = Duration::from_secs(90);
/// The others one is sent, the nearest first, and as many veiled ones.
const NEAREST: usize = 50;
/// The pages one person may have in one place.
const PAGES: usize = 4;
/// Who is in a place again so soon after they left it, as after a lost connection, is the one they were to the others.
const SAME_AGAIN: Duration = Duration::from_secs(10);
/// A tab in a place: the place, the user and the tab.
type TabAt = (Arc<str>, Arc<str>, Arc<str>);
const TEXT: usize = 80;
/// The letters of a name that are told, and those of a tab's id.
const NAME: usize = 60;
const LABEL: usize = 4;
/// What anyone in a place may say; other words are the service's to allow.
const WORDS: [&str; 8] = ["wave", "nod", "shrug", "point", "follow", "unfollow", "knock", "bell"];

/// Where one is: whole centimetres, whole degrees, and how they move (stands, walks, runs, sits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spot {
    x: i32,
    z: i32,
    turn: i32,
    gait: u8,
}

/// One who is in a place, here or on another member of the cluster.
#[derive(Clone)]
struct Person {
    /// Of this visit of the tab: another one the next time.
    id: u32,
    user: Arc<str>,
    /// The id the page says its tab has, empty for none: random, the page's own, and never told but for its first letters.
    tab: Arc<str>,
    look: Arc<Look>,
    shown: bool,
    /// None until a position was taken, and after the zone it was in was taken away.
    spot: Option<Spot>,
    zone: Arc<str>,
    /// What stands for them to those who see their zone veiled: random, and another one with each change of zone.
    veil: u32,
    crossed: Instant,
    moved: Instant,
    /// When they last did something on this page: came, moved or said a word.
    used: Instant,
    /// The zones whose people may be told of them ([`Rights::seen`]).
    sees: Arc<[Arc<str>]>,
    /// They have a line for their voice; none of those on another member.
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    voice: Option<voice::Talk>,
}

impl Person {
    /// Whether the others there may be told of them, and so whether they are told of the others.
    fn is_there(&self) -> bool {
        self.shown && self.spot.is_some()
    }

    /// Whether both are of one tab: as after a lost connection, whose socket may be there still, here or on another member.
    /// Pages that say no tab are as of one.
    fn is_same(&self, user: &str, tab: &str) -> bool {
        *self.user == *user && *self.tab == *tab
    }

    /// What tells the user's tabs apart to those who see more than one.
    fn label(&self) -> &str {
        self.tab.get(..LABEL).unwrap_or_default()
    }
}

/// Those `people` who are there, each tab once: as on the page of it that was used last.
fn figures<'a>(people: impl Iterator<Item = &'a Person>) -> Vec<&'a Person> {
    let mut last: HashMap<(&str, &str), &Person> = HashMap::new();
    for person in people.filter(|person| person.is_there()) {
        let one = last.entry((&person.user, &person.tab)).or_insert(person);
        if person.used > one.used {
            *one = person;
        }
    }
    last.into_values().collect()
}

/// A name as others are told it: its first letters, one space for each gap, and nothing that turns the text around it or
/// cannot be seen.
fn plain(name: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let words: String = name
        .chars()
        .filter(|c| !odd(*c) || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut letters = words.chars();
    let mut plain: String = letters.by_ref().take(NAME).collect();
    if letters.next().is_some() {
        plain.push('…');
    }
    plain
}

/// A name as it is in a frame: null for none.
fn told(name: &str) -> Option<&str> {
    Some(name).filter(|name| !name.is_empty())
}

/// What a viewer was last told of a person, and what it was made of.
struct Card {
    look: Arc<Look>,
    names: u64,
    /// They listen, and speak.
    voice: (bool, bool),
    text: Arc<str>,
}

/// A page in a place.
struct Member {
    visit: u64,
    socket: u64,
    slot: Arc<Slot>,
    /// Which of the page's joins it is ([`page::Claims`]).
    join: u64,
    person: Person,
    rights: Rights,
    /// The number of its join, which the answer names.
    no: Json,
    heard: Instant,
    /// When the answer it stands on was asked, when one was last asked, and whether one is on its way.
    good: Instant,
    tried: Instant,
    asking: bool,
    /// When the user's status changed last: an answer asked before that is old.
    changed: Option<Instant>,
    /// What its user is told the others are called, how often that changed, and since when it is being asked.
    names: HashMap<Arc<str>, Known>,
    named: u64,
    naming: Option<Instant>,
    cards: HashMap<u32, Card>,
    /// Those it is told of now.
    near: HashSet<u32>,
    /// The veiled ones it was last told of, by their marks.
    veils: HashMap<u32, [i32; 3]>,
    voice: voice::Part,
}

impl Member {
    /// Whether the service is to be asked of them again.
    fn is_to_be_asked(&self, now: Instant) -> bool {
        let past = |since: Instant| now.saturating_duration_since(since);
        let changed_since = |asked: Instant| self.changed.is_some_and(|changed| changed > asked);
        let wait = if changed_since(self.tried) {
            ASK_CHANGED
        } else {
            ASK_AGAIN
        };
        (past(self.good) >= ASK_AFTER || changed_since(self.good)) && !self.asking && past(self.tried) >= wait
    }

    fn sees_anyone(&self) -> bool {
        self.person.is_there() || self.rights.sees_unshown
    }

    /// Whether they may be told of somebody at all: only of one who sees the zone they are in, if only veiled, so that nobody
    /// watches unseen; or of one whose answer says that those in it see them, which the service has to tell them.
    fn is_told_of(&self, person: &Person) -> bool {
        self.rights.sees_unshown || person.sees.contains(&self.person.zone)
    }

    /// Stand at the claimed place, when it is one its user may be in. False leaves the last good one.
    fn stand(&mut self, spot: Spot, now: Instant) -> bool {
        let zone = self.rights.zone_at(metres(spot.x), metres(spot.z));
        let Some(zone) = zone.filter(|zone| zone.enters) else {
            return false;
        };
        // all of a crossing or nothing of it: the place, the zone it is in and the mark that stands for them there
        if self.person.zone != zone.id {
            let Some(veil) = random() else { return false };
            self.person.zone = Arc::clone(&zone.id);
            self.person.veil = veil;
            self.person.crossed = now;
        }
        if self.person.spot != Some(spot) {
            self.person.spot = Some(spot);
            self.person.moved = now;
            self.person.used = now;
        }
        self.settle(now);
        true
    }

    /// Take where the page said last that its user is. True when that is another place than before.
    fn follow(&mut self, now: Instant) -> bool {
        let (spot, heard) = lock(&self.slot.latest.claims).of(self.join);
        if let Some(heard) = heard {
            self.heard = self.heard.max(heard);
        }
        let Some(spot) = spot.filter(|spot| self.person.spot != Some(*spot)) else {
            return false;
        };
        let before = (self.person.spot, self.person.veil);
        self.stand(spot, now);
        before != (self.person.spot, self.person.veil)
    }

    /// Tell the page what it may see here, and all who are there anew.
    fn tell_joined(&mut self, place: &str) {
        let (full, veiled) = (self.rights.zones(Sees::Full), self.rights.zones(Sees::Veiled));
        self.cards.clear();
        self.veils.clear();
        let mut frame = json!({
            "room": "joined", "place": place, "no": self.no, "me": self.person.id,
            "full": full, "veiled": veiled, "shown": self.rights.shown, "voice": self.voice.offered,
        });
        if !self.person.label().is_empty() {
            frame["tab"] = json!(self.person.label());
        }
        if self.rights.outside {
            frame["outside"] = json!(true);
            frame["name"] = json!(told(&self.rights.look.public_name));
        }
        self.slot.latest.joined(frame);
    }
}

struct Place {
    members: Vec<Member>,
    /// Those on the other members of the cluster.
    elsewhere: HashMap<String, cluster::Elsewhere>,
    /// Which opening of the place this is, for the other members.
    born: u64,
    /// The members that were told who is here.
    told: HashSet<String>,
    /// Something changed since the last turn, for those here and for the other members.
    changed: bool,
    changed_here: bool,
    /// The beat on which the veiled ones are told, the same whoever moves, and whether there is something to tell on it.
    veiled_at: Instant,
    veiled_due: bool,
}

impl Place {
    fn new(born: u64, now: Instant) -> Self {
        Self {
            members: Vec::new(),
            elsewhere: HashMap::new(),
            born,
            told: HashSet::new(),
            changed: true,
            changed_here: true,
            veiled_at: now,
            veiled_due: true,
        }
    }

    fn touch(&mut self) {
        self.changed = true;
        self.changed_here = true;
    }

    fn people(&self) -> impl Iterator<Item = &Person> {
        let there = self.elsewhere.values().flat_map(|there| there.people.iter());
        self.members.iter().map(|member| &member.person).chain(there)
    }

    fn count(&self) -> usize {
        self.members.len() + self.elsewhere.values().map(|there| there.people.len()).sum::<usize>()
    }

    /// An id that nobody there has, neither as a person nor as a mark.
    fn free_id(&self) -> Option<u32> {
        (0..10)
            .filter_map(|_| random())
            .find(|id| self.people().all(|person| person.id != *id && person.veil != *id))
    }

    fn at(&mut self, visit: u64) -> Option<&mut Member> {
        self.members.iter_mut().find(|member| member.visit == visit)
    }

    fn of_socket(&mut self, socket: u64) -> Option<&mut Member> {
        self.members.iter_mut().find(|member| member.socket == socket)
    }
}

/// A join with no answer yet.
struct Joining {
    visit: u64,
    slot: Arc<Slot>,
    join: u64,
    place: Arc<str>,
    tab: Arc<str>,
    no: Json,
    /// As a [`Member`]'s.
    changed: Option<Instant>,
}

#[derive(Default)]
struct Held {
    places: HashMap<Arc<str>, Place>,
    /// The place each socket is in.
    at: HashMap<u64, Arc<str>>,
    joining: HashMap<u64, Joining>,
    /// Who left a place just now, by the place, the user and the tab, with the id they had there and when: for [`SAME_AGAIN`].
    lately: HashMap<TabAt, (u32, Instant)>,
    asking: Asking,
    /// When a person last said a word that has a time of its own (`seconds`).
    said: HashMap<(Arc<str>, String), Instant>,
    others: cluster::Others,
    visits: u64,
    voices: voice::Voices,
    /// How often names were forgotten when they were last looked at ([`names::times_forgotten`]).
    forgotten: u64,
}

/// The rooms of a factory.
#[derive(Default)]
struct Rooms {
    held: Mutex<Held>,
    inbox: Inbox,
    /// The turns go on: set by who finds them stopped, and unset with the lock when nobody is anywhere.
    running: AtomicBool,
    /// The server's, on which the sockets are. What is told of a topic comes on the thread that tells it, a request worker's
    /// as a rule, which has none.
    runtime: OnceLock<tokio::runtime::Handle>,
    subscriptions: Mutex<Vec<notify::Subscription>>,
    /// In a test, what is to be asked, which it answers itself.
    #[cfg(test)]
    by_hand: Mutex<Option<Vec<Ask>>>,
}

impl Rooms {
    /// What the work off this thread runs on; none before the first frame of a page.
    fn runtime(&self) -> Option<tokio::runtime::Handle> {
        let kept = self.runtime.get().cloned();
        kept.or_else(|| tokio::runtime::Handle::try_current().ok())
    }
}

fn rooms(factory: &ExecutionContextFactory) -> Arc<Rooms> {
    factory.extension(|_| Rooms::default())
}

/// The switch and the limits, of the `webroot` webapp's `/notws` `endpoint`.
#[derive(Clone, Copy)]
struct Limits {
    on: bool,
    open: usize,
    people: usize,
    frame: usize,
    moves: f64,
    /// The people with a line in one space, and the lines of this server.
    voices: bool,
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    voice_people: usize,
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    voice_lines: usize,
}

impl Limits {
    fn of(factory: &ExecutionContextFactory) -> Self {
        let setting = |name: &str| factory.webapp_child_setting("webroot", "endpoint /notws", name);
        let number = |name: &str, default: u32| {
            let given = setting(name).parse::<u32>().ok();
            given.filter(|number| *number > 0).unwrap_or(default)
        };
        let count = |name: &str, default: u32| usize::try_from(number(name, default)).unwrap_or(usize::MAX);
        Self {
            on: matches!(setting("rooms").as_str(), "" | "true"),
            open: count("rooms-open", 200),
            people: count("room-people", 200),
            frame: count("room-frame-bytes", 512),
            moves: f64::from(number("room-moves-per-second", 10)),
            voices: matches!(setting("room-voices").as_str(), "" | "true"),
            voice_people: count("room-voice-people", 50),
            voice_lines: count("room-voice-lines", 100),
        }
    }

    /// Those of a turn, for which it counts whether this server can have voices now.
    fn now(factory: &ExecutionContextFactory) -> Self {
        let limits = Self::of(factory);
        Self {
            voices: limits.on && limits.voices && voice::is_open(factory),
            ..limits
        }
    }
}

/// Whose names a viewer lacks.
struct Unnamed {
    visit: u64,
    place: Arc<str>,
    viewer: Arc<str>,
    others: Vec<Arc<str>>,
}

/// What is to be done without the lock.
#[derive(Default)]
struct Todo {
    asks: Vec<Ask>,
    unnamed: Vec<Unnamed>,
    posts: Vec<cluster::Post>,
    voices: voice::Due,
    /// Someone joins and is not let in yet.
    waits: bool,
    /// Nobody is anywhere, so the turns end.
    idle: bool,
}

impl Todo {
    /// Whether there is to be a turn. One who waits behind another ask of theirs needs it too, as that may be lost.
    fn wakes(&self) -> bool {
        !self.asks.is_empty() || self.waits || self.voices.wakes
    }
}

/// Further than any place reaches, so that whole centimetres always fit.
const FAR: f64 = 1_000_000.0;

#[allow(clippy::cast_possible_truncation)] // within FAR
fn centimetres(metres: f64) -> i32 {
    (metres * 100.0).round() as i32
}

fn metres(centimetres: i32) -> f64 {
    f64::from(centimetres) / 100.0
}

/// A number no one can guess; none when the system has none to give.
fn random() -> Option<u32> {
    #[cfg(test)]
    if tests::NO_RANDOM.get() {
        return None;
    }
    let text = moqui_core::entity::uuid_v4().ok()?;
    // the first eight digits of a random UUID are random all of them
    u32::from_str_radix(text.get(..8)?, 16).ok()
}

/// `<provider>/<name>`.
fn valid_place(place: &str) -> Option<(&str, &str)> {
    let good = |text: &str, more: &str| {
        !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    let (provider, name) = place.split_once('/')?;
    (place.len() <= 120 && good(provider, "._-") && good(name, "._-:/")).then_some((provider, name))
}

/// Take the text frame `text` when it is a page's word on where its user is.
pub(super) fn handle(factory: &Arc<ExecutionContextFactory>, slot: &Arc<Slot>, text: &str) -> bool {
    if !text.starts_with("{\"room\":") {
        return false;
    }
    let (limits, now) = (Limits::of(factory), Instant::now());
    let long = text.len() > limits.frame;
    if long && !voice::takes_long(slot, text, now) {
        return true;
    }
    if let Ok(message) = serde_json::from_str::<Json>(text) {
        let rooms = rooms(factory);
        if let (None, Ok(runtime)) = (rooms.runtime.get(), tokio::runtime::Handle::try_current()) {
            let _ = rooms.runtime.set(runtime);
        }
        let comes = if message["room"] == "voice" {
            voice::receive(factory, &rooms.inbox, slot, &message, long, now)
        } else {
            !long && page::receive(factory, &rooms.inbox, &limits, slot, &message, now)
        };
        if comes {
            come(factory, &rooms);
        }
    }
    true
}

/// Come for the words that wait, off this thread, a socket's task or one that tells of a topic: it does not wait for the lock.
fn come(factory: &Arc<ExecutionContextFactory>, rooms: &Arc<Rooms>) {
    let runtime = rooms.runtime();
    let (with, rooms) = (Arc::clone(factory), Arc::clone(rooms));
    let take = move || {
        rooms.inbox.came();
        let limits = Limits::now(&with);
        let todo = take_words(&rooms, &limits, Instant::now());
        go(&with, &rooms, todo);
    };
    match runtime {
        Some(runtime) => drop(runtime.spawn_blocking(take)),
        None => take(),
    }
}

fn take_words(rooms: &Rooms, limits: &Limits, now: Instant) -> Todo {
    let mut todo = Todo::default();
    let mut held = lock(&rooms.held);
    held.voices.look(limits, now);
    // with the lock, so that they are taken in the order they came
    for word in rooms.inbox.take() {
        held.take(limits, word, now, &mut todo);
    }
    held.judge_voices(limits, now, &mut todo.voices);
    held.tell_voices(now, &mut todo.voices);
    held.ask_next(&mut todo);
    todo
}

impl Held {
    /// Let go of what members keep of names that were forgotten: they are asked anew, or were meanwhile, and then the new
    /// word counts.
    fn forget_names(&mut self) {
        let times = names::times_forgotten();
        if std::mem::replace(&mut self.forgotten, times) == times {
            return;
        }
        for place in self.places.values_mut() {
            for member in &mut place.members {
                let user = &member.person.user;
                let before = member.names.len();
                let mut changed = false;
                member.names.retain(|other, known| {
                    if known.asked.is_none() {
                        return true;
                    }
                    let Some(now) = names::known(user, other).filter(|now| now.asked.is_some()) else {
                        return false;
                    };
                    if now.asked != known.asked {
                        changed |= now != *known;
                        *known = now;
                    }
                    true
                });
                if member.names.len() != before {
                    (member.naming, place.changed) = (None, true);
                }
                if changed {
                    member.named += 1;
                    place.changed = true;
                }
            }
        }
    }

    fn take(&mut self, limits: &Limits, word: Word, now: Instant, todo: &mut Todo) {
        match word {
            Word::Join {
                slot,
                join,
                place,
                tab,
                no,
            } => {
                let socket = slot.id;
                let at = self.at.get(&socket).cloned();
                if at.as_ref() == Some(&place) {
                    // asked anew, as what the service says of them may be another: they stay, as they are, until it answers
                    if let Some(member) = self.places.get_mut(&place).and_then(|at| at.of_socket(socket)) {
                        (member.join, member.no) = (join, no.clone());
                    }
                } else {
                    self.leave(socket, at.is_some().then_some("elsewhere"), now);
                }
                self.visits += 1;
                let joining = Joining {
                    visit: self.visits,
                    slot,
                    join,
                    place,
                    tab,
                    no,
                    changed: None,
                };
                self.joining.insert(socket, joining);
                self.asking.join(socket);
            }
            Word::Say { socket, message } => self.say(socket, &message, now, todo),
            Word::Leave { socket } => self.leave(socket, None, now),
            Word::Closed { socket } => {
                self.leave(socket, None, now);
                self.voices.closed(socket, &mut todo.voices);
            }
            Word::Status { user } => {
                let members = self.places.values_mut().flat_map(|place| &mut place.members);
                let of_user = members.filter(|member| member.person.user == user);
                of_user.for_each(|member| member.changed = Some(now));
                let joining = self.joining.values_mut();
                let of_user = joining.filter(|joining| *joining.slot.user_id == *user);
                of_user.for_each(|joining| joining.changed = Some(now));
            }
            Word::Ended { visits } => {
                let members = self.places.values().flat_map(|place| &place.members);
                let ended = members.filter(|member| visits.contains(&member.visit));
                let sockets: Vec<u64> = ended.map(|member| member.socket).collect();
                for socket in sockets {
                    self.leave(socket, Some("refused"), now);
                }
            }
            Word::Voice(word) => self.take_voice(limits, word, now, &mut todo.voices),
            Word::Answer { ask, asked, right } => self.answered(limits, &ask, asked, right, now),
        }
    }

    fn ask_next(&mut self, todo: &mut Todo) {
        self.asking.next(&self.joining, &mut self.places, todo);
        todo.waits = !self.joining.is_empty();
    }

    /// The socket is in no place any more and joins none, told `why` when it does not know.
    fn leave(&mut self, socket: u64, why: Option<&str>, now: Instant) {
        self.joining.remove(&socket);
        let Some(name) = self.at.remove(&socket) else {
            return;
        };
        let Some(place) = self.places.get_mut(&name) else {
            return;
        };
        if let Some(at) = place.members.iter().position(|member| member.socket == socket) {
            let member = place.members.remove(at);
            match why {
                Some(why) => member.slot.latest.left(&name, why),
                None => member.slot.latest.clear(),
            }
            let Person { id, user, tab, .. } = member.person;
            if place.members.iter().all(|other| !other.person.is_same(&user, &tab)) {
                self.lately.insert((name, user, tab), (id, now));
            }
            place.touch();
        }
    }

    fn say(&mut self, socket: u64, message: &Json, now: Instant, todo: &mut Todo) {
        let Some(name) = self.at.get(&socket).cloned() else {
            return;
        };
        let Some(place) = self.places.get_mut(&name) else {
            return;
        };
        // it is said where they are now, and that is the page they are at
        if let Some(member) = place.of_socket(socket) {
            member.follow(now);
            member.person.used = now;
            place.touch();
        }
        let Some(member) = place.of_socket(socket).filter(|member| member.person.is_there()) else {
            return;
        };
        let what = message.get("what").and_then(Json::as_str).unwrap_or_default();
        let Some(rule) = member.rights.rule(what) else {
            return;
        };
        let given = |name: &str| message.get(name).filter(|value| !value.is_null());
        // only to one they are told of
        if rule.undirected && given("to").is_some() {
            return;
        }
        let to = given("to").map(|to| to.as_u64().and_then(|to| u32::try_from(to).ok()));
        let to = match to {
            Some(Some(id)) if member.near.contains(&id) => Some(id),
            Some(_) => return,
            None => None,
        };
        let at = match given("at").map(point) {
            Some(Some((x, z))) if member.rights.holds(x, z) => Some([centimetres(x), centimetres(z)]),
            Some(_) => return,
            None => None,
        };
        // of a word at nobody in particular a place counts only where they may be themselves
        let at = at.filter(|_| {
            !rule.undirected
                || given("at")
                    .and_then(point)
                    .and_then(|(x, z)| member.rights.zone_at(x, z))
                    .is_some_and(|zone| zone.enters)
        });
        let text = match given("text").map(Json::as_str) {
            Some(Some(text)) if text.chars().count() <= TEXT => {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                Some(text.trim().to_string()).filter(|text| rule.text && !text.is_empty())
            }
            Some(_) => return,
            None => None,
        };
        if let Some(every) = rule.every {
            let key = (Arc::clone(&member.person.user), what.to_string());
            if self.said.contains_key(&key) {
                return;
            }
            self.said.insert(key, now + every);
        }
        let said = Said {
            id: member.person.id,
            user: Arc::clone(&member.person.user),
            zone: Arc::clone(&member.person.zone),
            what: what.to_string(),
            to,
            at,
            text,
            crosses: rule.crosses,
        };
        place.hear_say(&said);
        self.others.post_say(&name, &said, todo);
    }

    /// Take the service's answer `right` for `ask`, asked at `asked`: none for one it refused.
    fn answered(&mut self, limits: &Limits, ask: &Ask, asked: Instant, right: Right, now: Instant) {
        self.asking.done(ask);
        if self
            .joining
            .get(&ask.socket)
            .is_some_and(|joining| joining.visit == ask.visit)
        {
            if let Some(joining) = self.joining.remove(&ask.socket) {
                if self.at.get(&ask.socket) == Some(&joining.place) {
                    self.answered_again(limits, &joining, asked, right, now);
                    return;
                }
                match right {
                    Ok(Some(rights)) if limits.on => self.admit(limits, joining, rights, asked, now),
                    Ok(Some(_)) => joining.slot.latest.left(&joining.place, "off"),
                    _ => joining.slot.latest.left(&joining.place, "refused"),
                }
            }
            return;
        }
        let Some(place) = self.places.get_mut(&ask.place) else {
            return;
        };
        let Some(member) = place.at(ask.visit) else {
            return;
        };
        member.asking = false;
        match right {
            // one that was asked before the answer they stand on says nothing new
            Ok(Some(_)) if asked < member.good => {}
            Ok(Some(rights)) => {
                member.good = asked;
                if member.take_rights(&ask.place, rights, now) {
                    place.touch();
                }
            }
            Ok(None) => self.leave(ask.socket, Some("refused"), now),
            // the answer before it stands for as long as it would have
            Err(_) => {}
        }
    }

    /// Take the answer for a page that asked to join the place it is in.
    fn answered_again(&mut self, limits: &Limits, joining: &Joining, asked: Instant, right: Right, now: Instant) {
        let socket = joining.slot.id;
        let Some(place) = self.places.get_mut(&joining.place) else {
            return;
        };
        let Some(member) = place.of_socket(socket) else {
            return;
        };
        match right {
            Ok(Some(rights)) if limits.on => {
                member.good = asked;
                member.take_rights(&joining.place, rights, now);
            }
            Ok(answer) => {
                self.leave(socket, Some(if answer.is_some() { "off" } else { "refused" }), now);
                return;
            }
            // the answer before it stands no longer than it would have, and another is asked for soon
            Err(_) => {
                let due = now.checked_sub(ASK_AFTER).unwrap_or(member.good);
                member.good = member.good.min(due);
                member.tried = now;
            }
        }
        member.tell_joined(&joining.place);
        place.touch();
    }

    /// The id of the tab `tab` of `user` in the place: that of its page there, or the one it had until just now.
    fn id_of(&self, name: &Arc<str>, place: &Place, user: &Arc<str>, tab: &Arc<str>, now: Instant) -> Option<u32> {
        let mine = place.members.iter().find(|member| member.person.is_same(user, tab));
        mine.map(|member| member.person.id).or_else(|| {
            let key = (Arc::clone(name), Arc::clone(user), Arc::clone(tab));
            let (id, left) = self.lately.get(&key)?;
            let is_free = place.people().all(|person| person.id != *id && person.veil != *id);
            (is_free && now.saturating_duration_since(*left) < SAME_AGAIN).then_some(*id)
        })
    }

    /// The id for a tab that joins. A user has no more ids within [`SAME_AGAIN`] than twice their pages, so many as leave and come
    /// in that time in ordinary use; another tab has that of theirs which left longest ago. By a new one with each join a page
    /// could be somebody new to the others each time.
    fn id_for(&mut self, name: &Arc<str>, user: &Arc<str>, tab: &Arc<str>, now: Instant) -> Option<u32> {
        let place = self.places.get(name)?;
        if let Some(id) = self.id_of(name, place, user, tab, now) {
            return Some(id);
        }
        let of_user = place.members.iter().filter(|member| member.person.user == *user);
        let there: HashSet<u32> = of_user.map(|member| member.person.id).collect();
        let left: Vec<_> = self
            .lately
            .keys()
            .filter(|(at, whose, _)| at == name && whose == user)
            .filter_map(|key| {
                let id = self.id_of(name, place, user, &key.2, now)?;
                Some((self.lately.get(key)?.1, id, key.clone()))
            })
            .filter(|(_, id, _)| !there.contains(id))
            .collect();
        if there.len() + left.len() < PAGES * 2 {
            return place.free_id();
        }
        let Some((_, id, key)) = left.into_iter().min_by_key(|(since, ..)| *since) else {
            return place.free_id();
        };
        self.lately.remove(&key);
        Some(id)
    }

    fn admit(&mut self, limits: &Limits, joining: Joining, rights: Rights, asked: Instant, now: Instant) {
        let Joining {
            visit,
            slot,
            join,
            place: name,
            tab,
            no,
            changed,
        } = joining;
        // its socket closed meanwhile: nothing would let it go again
        if slot.tx.is_closed() {
            return;
        }
        let user: Arc<str> = Arc::from(slot.user_id.as_str());
        let members = self.places.get(&name).map_or(&[][..], |place| &place.members);
        let mine: Vec<&Member> = members.iter().filter(|member| member.person.user == user).collect();
        if mine.len() >= PAGES {
            // a lost connection before a tab that is there: of the tab that joins, or of one that is back already
            let is_back = |at: usize| {
                mine[at + 1..]
                    .iter()
                    .any(|later| later.person.tab == mine[at].person.tab)
            };
            let mut all = 0..mine.len();
            let lost = all
                .clone()
                .find(|at| mine[*at].person.tab == tab)
                .or_else(|| all.find(|at| is_back(*at)));
            let socket = mine[lost.unwrap_or(0)].socket;
            self.leave(socket, Some("elsewhere"), now);
        }
        let open = self.places.len();
        let full = |place: &Place| place.count() >= limits.people;
        if self.places.get(&name).map_or(open >= limits.open, full) {
            slot.latest.left(&name, "full");
            return;
        }
        self.places
            .entry(Arc::clone(&name))
            .or_insert_with(|| Place::new(cluster::number(), now));
        let id = self.id_for(&name, &user, &tab, now);
        let ids = id.zip(self.places.get(&name).and_then(Place::free_id));
        let (Some((id, veil)), Some(place)) = (ids, self.places.get_mut(&name)) else {
            slot.latest.left(&name, "refused");
            return;
        };
        let socket = slot.id;
        let mut member = Member {
            visit,
            socket,
            slot,
            join,
            person: Person {
                id,
                user,
                tab,
                look: Arc::clone(&rights.look),
                shown: rights.shown,
                spot: None,
                zone: Arc::from(""),
                veil,
                crossed: now,
                moved: now,
                used: now,
                sees: rights.seen(),
                voice: None,
            },
            rights,
            no,
            heard: now,
            good: asked,
            tried: now,
            asking: false,
            changed,
            names: HashMap::new(),
            named: 0,
            naming: None,
            cards: HashMap::new(),
            near: HashSet::new(),
            veils: HashMap::new(),
            voice: voice::Part::new(now),
        };
        member.voice.offered = self.voices.may_offer(&member.slot, now);
        member.follow(now);
        // whom it was asked about already, with the answer
        for person in place.people() {
            if let Some(known) = names::known(&member.person.user, &person.user) {
                member.names.insert(Arc::clone(&person.user), known);
            }
        }
        member.tell_joined(&name);
        place.members.push(member);
        place.touch();
        self.at.insert(socket, name);
    }
}

impl Member {
    /// Stand on a new answer. True when anything of it is another than before.
    fn take_rights(&mut self, place: &str, rights: Rights, now: Instant) -> bool {
        if self.rights == rights {
            return false;
        }
        let seen = |rights: &Rights| {
            let (full, veiled) = (rights.zones(Sees::Full), rights.zones(Sees::Veiled));
            let Look {
                outside, public_name, ..
            } = &*rights.look;
            json!([full, veiled, rights.shown, rights.sees_unshown, outside, public_name])
        };
        let sees = seen(&self.rights) != seen(&rights);
        let told = |rights: &Rights| (rights.user_ids, rights.member_ids, rights.outside);
        if told(&self.rights) != told(&rights) {
            self.cards.clear();
        }
        self.person.look = Arc::clone(&rights.look);
        self.person.shown = rights.shown;
        self.person.sees = rights.seen();
        self.rights = rights;
        // where they are has to be a place they may still be in
        if let Some(spot) = self.person.spot {
            if !self.stand(spot, now) {
                self.person.spot = None;
                self.person.zone = Arc::from("");
            }
        }
        self.settle(now);
        if sees {
            self.tell_joined(place);
        }
        true
    }
}

/// A short message, as it is told to the places of the other members too.
#[derive(Clone, Debug)]
struct Said {
    id: u32,
    user: Arc<str>,
    zone: Arc<str>,
    what: String,
    to: Option<u32>,
    at: Option<[i32; 2]>,
    text: Option<String>,
    crosses: bool,
}

impl Place {
    /// Tell those here who may hear it. It goes as a position does: with who said it to those who see their zone in full; of one
    /// that crosses, those who see it veiled are told that it was said. A page is sent it only as it knows, or does not know,
    /// those whom it is of ([`Latest`]). One whose words are a whole list is told no other.
    fn hear_say(&self, said: &Said) {
        let Some(speaker) = self.people().find(|person| person.id == said.id) else {
            return;
        };
        for viewer in &self.members {
            let is_own = speaker.is_same(&viewer.person.user, &viewer.person.tab);
            if !viewer.sees_anyone() || is_own || !viewer.is_told_of(speaker) {
                continue;
            }
            let (hears, with_text) = viewer.rights.hears(&said.what);
            if !hears {
                continue;
            }
            let say = match viewer.rights.sees(&said.zone) {
                Sees::Full => Say {
                    from: Some(said.id),
                    of: said.id,
                    what: said.what.clone(),
                    to: said.to,
                    at: said.at,
                    // what is said to one person is theirs
                    text: said
                        .text
                        .clone()
                        .filter(|_| with_text && said.to.is_none_or(|to| to == viewer.person.id)),
                },
                Sees::Veiled if said.crosses => Say {
                    from: None,
                    of: said.id,
                    what: said.what.clone(),
                    to: None,
                    at: said.at,
                    text: None,
                },
                _ => continue,
            };
            viewer.slot.latest.say(say);
        }
    }

    /// Tell each page here what it is to see now.
    fn show(&mut self, name: &Arc<str>, now: Instant, todo: &mut Todo) {
        // the beat goes on whoever moves, so that when a mark is told says nothing of those one does not see
        let mut beat = false;
        while now.saturating_duration_since(self.veiled_at) >= VEILED_EVERY {
            self.veiled_at += VEILED_EVERY;
            beat = true;
        }
        let veiled_now = beat && (self.veiled_due || self.changed);
        // who hears whom stands on words that grow old
        let voices_due = beat && self.has_voices();
        if !self.changed && !veiled_now && !voices_due {
            self.members.iter().for_each(|member| member.slot.latest.poke());
            return;
        }
        let lately = |since: Instant| now.saturating_duration_since(since) < VEILED_EVERY * 2;
        // one who crossed or moved lately is told again, that they are there or stand
        let restless = self
            .people()
            .any(|person| lately(person.crossed) || lately(person.moved));
        self.veiled_due = restless || (self.changed && !veiled_now);
        self.changed = false;
        let mut members = std::mem::take(&mut self.members);
        let seen: Vec<Person> = members.iter().map(|member| member.person.clone()).collect();
        let there = self.elsewhere.values().flat_map(|there| there.people.iter());
        let seen = figures(seen.iter().chain(there));
        for member in &mut members {
            let view = member.view(name, &seen, veiled_now, now, todo);
            member.slot.latest.show(view);
        }
        self.members = members;
    }
}

impl Member {
    /// What the page is to see: decided for it and each of the others from the zone they are in now.
    fn view(&mut self, place: &Arc<str>, seen: &[&Person], veiled_now: bool, now: Instant, todo: &mut Todo) -> View {
        let mut near: Vec<(f64, &Person, Spot)> = Vec::new();
        let mut veiled: Vec<(f64, &Person, Spot)> = Vec::new();
        let mut lacking: Vec<Arc<str>> = Vec::new();
        let from = self
            .person
            .spot
            .map_or((0.0, 0.0), |spot| (f64::from(spot.x), f64::from(spot.z)));
        if self.sees_anyone() {
            // not by the id: that of the tab's lost connection on another member is another
            let is_other = |person: &&Person| !person.is_same(&self.person.user, &self.person.tab);
            let others = seen.iter().copied().filter(is_other);
            for person in others.filter(|person| self.is_told_of(person)) {
                let Some(spot) = person.spot else { continue };
                let sees = self.rights.sees(&person.zone);
                // the user's own other tabs need no name
                if sees == Sees::Full && person.user != self.person.user {
                    match self.names.get(&person.user) {
                        // told as soon as it is known what they are called, and whether they are told of each other at all
                        None => {
                            lacking.push(Arc::clone(&person.user));
                            continue;
                        }
                        Some(known) if known.apart => continue,
                        Some(_) => {}
                    }
                }
                let far = (f64::from(spot.x) - from.0).hypot(f64::from(spot.z) - from.1);
                match sees {
                    // one who is told of stays before one a little nearer, so that two do not take turns
                    Sees::Full if self.near.contains(&person.id) => near.push((far * 0.8, person, spot)),
                    Sees::Full => near.push((far, person, spot)),
                    Sees::Veiled if now.saturating_duration_since(person.crossed) >= VEILED_EVERY => {
                        veiled.push((far, person, spot));
                    }
                    _ => {}
                }
            }
        }
        for list in [&mut near, &mut veiled] {
            list.sort_by(|one, other| one.0.total_cmp(&other.0));
        }
        // the user's own other tabs are no more people
        let is_other = |person: &Person| person.user != self.person.user;
        let more = near
            .iter()
            .skip(NEAREST)
            .filter(|(_, person, _)| is_other(person))
            .count();
        near.truncate(NEAREST);
        veiled.truncate(NEAREST);
        near.sort_by_key(|(_, person, _)| person.id);
        // in the order of what is random, which says nothing of who came or who is near
        veiled.sort_by_key(|(_, person, _)| person.veil);

        self.near = near.iter().map(|(_, person, _)| person.id).collect();
        lacking.extend(self.pair(near.iter().map(|(_, person, spot)| (*person, *spot)), now));
        let waits = self
            .naming
            .is_some_and(|since| now.saturating_duration_since(since) < ASK_AGAIN);
        if !lacking.is_empty() && !waits {
            self.naming = Some(now);
            todo.unnamed.push(Unnamed {
                visit: self.visit,
                place: Arc::clone(place),
                viewer: Arc::clone(&self.person.user),
                others: lacking,
            });
        }
        let mut before = std::mem::take(&mut self.cards);
        for (_, person, _) in &near {
            let voice = self.hears_of(person);
            let is_same =
                |card: &Card| Arc::ptr_eq(&card.look, &person.look) && card.names == self.named && card.voice == voice;
            let card = match before.remove(&person.id) {
                Some(card) if is_same(&card) => card,
                _ => Card {
                    look: Arc::clone(&person.look),
                    names: self.named,
                    voice,
                    text: self.card(person),
                },
            };
            self.cards.insert(person.id, card);
        }
        // where the veiled ones are is told once a second; one who is no longer, or is another mark, is not told meanwhile
        let earlier = std::mem::take(&mut self.veils);
        for (_, person, spot) in &veiled {
            let moving = i32::from(spot.gait != 0 && now.saturating_duration_since(person.moved) < VEILED_EVERY);
            let told = if veiled_now {
                Some([spot.x, spot.z, moving])
            } else {
                earlier.get(&person.veil).copied()
            };
            if let Some(told) = told {
                self.veils.insert(person.veil, told);
            }
        }
        View {
            place: Arc::clone(place),
            me: self.person.id,
            user: Arc::clone(&self.person.user),
            people: self.near_cards(&near),
            tabs: self.near_tabs(&near),
            listeners: self
                .cards
                .iter()
                .filter(|(_, card)| card.voice.0)
                .map(|(id, _)| *id)
                .collect(),
            at: near.iter().map(|(_, person, spot)| (person.id, *spot)).collect(),
            veiled: veiled
                .iter()
                .filter_map(|(_, person, _)| {
                    let [x, z, moving] = *self.veils.get(&person.veil)?;
                    Some(Veiled {
                        mark: person.veil,
                        of: person.id,
                        at: [x, z, moving],
                    })
                })
                .collect(),
            more,
        }
    }

    fn near_cards(&self, near: &[(f64, &Person, Spot)]) -> BTreeMap<u32, Arc<str>> {
        near.iter()
            .filter_map(|(_, person, _)| Some((person.id, Arc::clone(&self.cards.get(&person.id)?.text))))
            .collect()
    }

    /// What this viewer is told that `person` is called, empty for nothing. One from outside is called what they chose, by
    /// everybody, whoever else knows them; and is told only the names of those they may write to, as who shares a chat with them.
    fn name_of(&self, person: &Person) -> String {
        if person.user == self.person.user {
            return String::new();
        }
        if person.look.outside {
            return person.look.public_name.clone();
        }
        let known = self.names.get(&person.user);
        let known = known.filter(|known| !self.rights.outside || known.may_chat);
        known.map(|known| plain(&known.name)).unwrap_or_default()
    }

    /// Of whom the viewer may be told which tab it is, should it be told of more than one of that user's: their own other
    /// tabs, and those of a user they are told the name of, or who each is; never those of somebody else from outside.
    fn near_tabs(&self, near: &[(f64, &Person, Spot)]) -> Vec<Tab> {
        let is_known =
            |person: &Person| !person.look.outside && (self.rights.member_ids || !self.name_of(person).is_empty());
        near.iter()
            .map(|(_, person, _)| *person)
            .filter(|person| !person.label().is_empty())
            .filter(|person| person.user == self.person.user || is_known(person))
            .map(|person| Tab {
                id: person.id,
                user: Arc::clone(&person.user),
                label: person.label().to_string(),
            })
            .collect()
    }

    /// A person as this viewer is told of them.
    fn card(&self, person: &Person) -> Arc<str> {
        let known = self.names.get(&person.user).cloned().unwrap_or_default();
        let is_own = person.user == self.person.user;
        let mut card = json!({
            "id": person.id, "name": told(&self.name_of(person)),
            "figure": person.look.figure, "status": (is_own || !self.rights.outside).then_some(&person.look.status),
        });
        if is_own {
            card["own"] = json!(true);
        }
        let (hears, speaks) = self.hears_of(person);
        for (name, _) in [("hears", hears), ("speaks", speaks)].into_iter().filter(|(_, is)| *is) {
            card[name] = json!(true);
        }
        // and nothing more, whatever the viewer knows of them elsewhere and whatever the service says
        if person.look.outside {
            card["outside"] = json!(true);
            return Arc::from(card.to_string());
        }
        // only where they may start a chat with them, whose people search gives it to them as well
        if self.rights.user_ids && known.may_chat {
            card["userId"] = json!(&*person.user);
            // a full name is whatever its owner typed; this one is theirs alone
            if !known.username.is_empty() && known.username != known.name {
                card["username"] = json!(plain(&known.username));
            }
        }
        // to find them in a list the page has: it offers nothing of the chat, whose id is the one above
        if self.rights.member_ids {
            card["memberId"] = json!(&*person.user);
        }
        Arc::from(card.to_string())
    }
}

/// One turn: who is past their time is out, who is to be asked of is named, and each page is told what it is to see.
fn turn(rooms: &Rooms, limits: &Limits, reach: &cluster::Reach, now: Instant) -> Todo {
    let mut todo = Todo::default();
    let mut held = lock(&rooms.held);
    held.voices.look(limits, now);
    for word in rooms.inbox.take() {
        held.take(limits, word, now, &mut todo);
    }
    held.forget_names();
    held.said.retain(|_, until| *until > now);
    held.lately
        .retain(|_, (_, left)| now.saturating_duration_since(*left) < SAME_AGAIN);
    let mut out: Vec<(u64, Option<&str>)> = Vec::new();
    let Held {
        places, asking, voices, ..
    } = &mut *held;
    for (name, place) in places {
        let mut moved = false;
        for member in &mut place.members {
            moved |= member.follow(now);
            let is_offered = voices.may_offer(&member.slot, now);
            if member.voice.offered != is_offered {
                member.voice.offered = is_offered;
                member.tell_joined(name);
                moved = true;
            }
            let past = |since: Instant| now.saturating_duration_since(since);
            let why = if member.slot.tx.is_closed() {
                Some(None)
            } else if !limits.on {
                Some(Some("off"))
            } else if past(member.good) >= LEASE {
                Some(Some("refused"))
            } else if past(member.heard) >= QUIET {
                Some(Some("gone"))
            } else {
                None
            };
            if let Some(why) = why {
                out.push((member.socket, why));
            } else if member.is_to_be_asked(now) {
                member.asking = true;
                member.tried = now;
                asking.again(name, member.visit);
            }
            // names that were asked for and did not come are asked for anew
            if member.naming.is_some_and(|since| past(since) >= ASK_AGAIN) {
                member.naming = None;
                place.changed = true;
            }
        }
        if moved {
            place.touch();
        }
    }
    for (socket, why) in out {
        held.leave(socket, why, now);
    }
    held.judge_voices(limits, now, &mut todo.voices);
    held.ask_next(&mut todo);
    let Held { places, others, .. } = &mut *held;
    others.forget(places, now);
    for (name, place) in places.iter_mut() {
        place.show(name, now, &mut todo);
    }
    others.share(places, reach, now, &mut todo);
    places.retain(|_, place| !place.members.is_empty());
    held.tell_voices(now, &mut todo.voices);
    let is_empty = held.places.is_empty() && held.joining.is_empty() && held.lately.is_empty();
    if is_empty && held.others.is_quiet() && held.voices.is_quiet() {
        rooms.running.store(false, Ordering::Release);
        todo.idle = true;
    }
    todo
}

/// Do what a frame or a turn left to do. An ask that is not made here gives its place back ([`Ask`]).
fn go(factory: &Arc<ExecutionContextFactory>, rooms: &Arc<Rooms>, todo: Todo) {
    #[cfg(test)]
    if let Some(asks) = lock(&rooms.by_hand).as_mut() {
        asks.extend(todo.asks);
        return;
    }
    let wakes = todo.wakes();
    cluster::post(factory, todo.posts);
    voice::go(factory, rooms, todo.voices);
    let Some(runtime) = rooms.runtime() else {
        return;
    };
    if wakes && !rooms.running.swap(true, Ordering::AcqRel) {
        runtime.spawn(run(Arc::downgrade(factory)));
    }
    for ask in todo.asks {
        runtime.spawn(asking::ask_service(Arc::clone(factory), Arc::clone(rooms), ask));
    }
    if !todo.unnamed.is_empty() {
        runtime.spawn(asking::ask_names(Arc::clone(factory), Arc::clone(rooms), todo.unnamed));
    }
}

async fn run(factory: std::sync::Weak<ExecutionContextFactory>) {
    let mut every = tokio::time::interval(TURN);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let Some(factory) = factory.upgrade() else {
            return;
        };
        let turned = tokio::task::spawn_blocking(move || {
            let rooms = rooms(&factory);
            let reach = cluster::Reach::of(&factory);
            let todo = turn(&rooms, &Limits::now(&factory), &reach, Instant::now());
            let idle = todo.idle;
            go(&factory, &rooms, todo);
            idle
        });
        match turned.await {
            Ok(true) => return,
            Ok(false) => {}
            Err(err) => tracing::error!("Rooms: a turn failed: {err}"),
        }
    }
}

impl Member {
    /// Take what its user was told others are called.
    fn name(&mut self, others: impl IntoIterator<Item = Arc<str>>) {
        let mut changed = false;
        for other in others {
            let known = names::known(&self.person.user, &other).unwrap_or_default();
            changed |= self.names.insert(other, known.clone()) != Some(known);
        }
        self.named += u64::from(changed);
        self.naming = None;
    }
}

/// The socket `id` closed: its user is out of the place it was in, and a join on its way is not taken any more.
pub(super) fn socket_closed(factory: &Arc<ExecutionContextFactory>, id: u64) {
    if let Some(rooms) = factory.extension_if_present::<Rooms>() {
        if rooms.inbox.put(Word::Closed { socket: id }) {
            come(factory, &rooms);
        }
    }
}

/// What the thread of the voices says of a line: its connection is up, or it is closed.
#[cfg(feature = "rtc")]
pub(crate) fn voice_line(factory: &ExecutionContextFactory, line: Arc<str>, is_up: bool) {
    if let Some(rooms) = factory.extension_if_present::<Rooms>() {
        voice::line_told(&rooms, line, is_up);
    }
}

/// The user whose own status the notification `body` tells their pages, if it is one: `publish#UserStatus` says it as their
/// status, or whether they are in a call, is another.
fn status_of(body: &Json) -> Option<Arc<str>> {
    let message = body.get("message").filter(|_| body["topic"] == "userStatus")?;
    let user = message["userId"].as_str().filter(|_| message["self"] == true)?;
    Some(Arc::from(user))
}

/// Some web session ended: whoever is in a place on one that is no more is out of it at once.
fn sessions_ended(factory: &Arc<ExecutionContextFactory>) {
    let Some(rooms) = factory.extension_if_present::<Rooms>() else {
        return;
    };
    let there: Vec<(u64, Arc<Slot>)> = {
        let held = lock(&rooms.held);
        let members = held.places.values().flat_map(|place| &place.members);
        members.map(|member| (member.visit, Arc::clone(&member.slot))).collect()
    };
    let is_ended = |slot: &Slot| {
        let id = user::session::current_id(factory, &slot.session_id);
        // one that this server does not hold is asked for with the service's answer
        slot.session_id != super::LOGIN_KEY && user::session::live_session_user_id(factory, &id) == Some(None)
    };
    let ended = there.iter().filter(|(_, slot)| is_ended(slot));
    let visits: Vec<u64> = ended.map(|(visit, _)| *visit).collect();
    if !visits.is_empty() && rooms.inbox.put(Word::Ended { visits }) {
        come(factory, &rooms);
    }
}

/// Hear, for as long as the factory is, of the people on the other members of the cluster, and of what ends or changes an
/// answer the people here stand on.
pub(super) fn start(factory: &Arc<ExecutionContextFactory>) {
    let hear = |topic: &'static str, listen: fn(&Arc<ExecutionContextFactory>, &notify::TopicMessage)| {
        let weak = Arc::downgrade(factory);
        let listener: notify::Listener = Arc::new(move |message| {
            if let Some(factory) = weak.upgrade() {
                listen(&factory, message);
            }
        });
        match notify::subscribe(topic, listener) {
            Ok(subscription) => lock(&rooms(factory).subscriptions).push(subscription),
            Err(err) => tracing::error!("Rooms do not hear of {topic}: {}", err.message()),
        }
    };
    hear(notify::ROOM_PRESENCE, |factory, message| {
        if message.origin_id == notify::origin_id() || !cluster::is_shared() {
            return;
        }
        if moqui_core::cluster::for_this_member(factory, message) {
            let rooms = rooms(factory);
            let limits = Limits::of(factory);
            lock(&rooms.held).hear(&limits, &message.body, Instant::now());
        }
    });
    hear(notify::NOTIFICATION_MESSAGE, |factory, message| {
        let Some(user) = status_of(&message.body) else { return };
        let rooms = rooms(factory);
        // with nobody anywhere there is no answer that could be old
        if rooms.running.load(Ordering::Acquire) && rooms.inbox.put(Word::Status { user }) {
            come(factory, &rooms);
        }
    });
    hear(notify::SESSION_END, |factory, _| {
        // not on the thread that ended it, which may not wait for a turn
        let with = Arc::clone(factory);
        match rooms(factory).runtime() {
            Some(runtime) => drop(runtime.spawn_blocking(move || sessions_ended(&with))),
            None => sessions_ended(&with),
        }
    });
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;
