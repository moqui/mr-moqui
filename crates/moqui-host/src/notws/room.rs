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
//! never says who somebody is, only where they are, and that is checked. One who is not shown is sent to nobody and is sent
//! nobody. In a zone that one sees veiled the others are marks with no name, no look and an id that is no person's
//! ([`Person::veil`]).
//!
//! What a page is to see is kept beside its socket's queue ([`Latest`]), the newest in place of what was not sent yet, so
//! positions never fill the queue its notifications and calls share. What it says is taken without waiting for the lock of
//! the places ([`page`]), which a turn holds while it decides what everyone sees. All of it is in memory alone, and nothing here writes a
//! person with a place to the log above debug. The members of a cluster with people in the same place tell each other of them
//! on the topic `room-presence` ([`cluster`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::notify;
use moqui_core::watch::names::{self, Known};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{CoreError, Slot};

mod asking;
mod cluster;
mod latest;
mod page;
mod rights;

use asking::{Ask, Asking, Right};
pub(super) use latest::Latest;
use latest::{Say, Veiled, View};
use page::{point, Inbox, Word};
use rights::{Look, Rights, Sees};

/// How often those in a place are told where the others are.
const TURN: Duration = Duration::from_millis(200);
/// How often those who are veiled are told, and how long one who crossed between a veiled zone and one seen in full is not
/// told at all.
const VEILED_EVERY: Duration = Duration::from_secs(1);
/// An answer of the service is good for 45 seconds, so it is asked again before, and again so soon after it failed.
const ASK_AFTER: Duration = Duration::from_secs(35);
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// One without a good answer for this long is out, whatever the reason.
const LEASE: Duration = Duration::from_secs(60);
/// A page says where its user is at least every 20 seconds; one that said nothing for this long is out.
const QUIET: Duration = Duration::from_secs(90);
/// The others one is sent, the nearest first, and as many veiled ones.
const NEAREST: usize = 50;
/// The pages one person may have in one place.
const PAGES: usize = 4;
const TEXT: usize = 80;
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
    /// Of this visit, on this socket: another one the next time.
    id: u32,
    user: Arc<str>,
    look: Arc<Look>,
    shown: bool,
    /// None until a position was taken, and after the zone it was in was taken away.
    spot: Option<Spot>,
    zone: Arc<str>,
    /// What stands for them to those who see their zone veiled: random, and another one with each change of zone.
    veil: u32,
    crossed: Instant,
    moved: Instant,
}

impl Person {
    /// Whether the others there may be told of them, and so whether they are told of the others.
    fn is_there(&self) -> bool {
        self.shown && self.spot.is_some()
    }
}

/// What a viewer was last told of a person, and what it was made of.
struct Card {
    look: Arc<Look>,
    names: u64,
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
    /// What its user is told the others are called, how often that changed, and since when it is being asked.
    names: HashMap<Arc<str>, Known>,
    named: u64,
    naming: Option<Instant>,
    cards: HashMap<u32, Card>,
    /// Those it is told of now.
    near: HashSet<u32>,
    /// The veiled ones it was last told of, by their marks.
    veils: HashMap<u32, [i32; 3]>,
}

impl Member {
    fn sees_anyone(&self) -> bool {
        self.person.is_there() || self.rights.sees_unshown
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
        }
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
        self.slot.latest.joined(json!({
            "room": "joined", "place": place, "no": self.no, "me": self.person.id,
            "full": full, "veiled": veiled, "shown": self.rights.shown,
        }));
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
    no: Json,
}

#[derive(Default)]
struct Held {
    places: HashMap<Arc<str>, Place>,
    /// The place each socket is in.
    at: HashMap<u64, Arc<str>>,
    joining: HashMap<u64, Joining>,
    asking: Asking,
    /// When a person last said a word that has a time of its own (`seconds`).
    said: HashMap<(Arc<str>, String), Instant>,
    others: cluster::Others,
    visits: u64,
}

/// The rooms of a factory.
struct Rooms {
    held: Mutex<Held>,
    inbox: Inbox,
    /// The turns go on: set by who finds them stopped, and unset with the lock when nobody is anywhere.
    running: AtomicBool,
    subscription: OnceLock<notify::Subscription>,
    /// In a test, what is to be asked, which it answers itself.
    #[cfg(test)]
    by_hand: Mutex<Option<Vec<Ask>>>,
}

impl Default for Rooms {
    fn default() -> Self {
        Self {
            held: Mutex::default(),
            inbox: Inbox::default(),
            running: AtomicBool::default(),
            subscription: OnceLock::new(),
            #[cfg(test)]
            by_hand: Mutex::default(),
        }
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
    /// Nobody is anywhere, so the turns end.
    idle: bool,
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
    let limits = Limits::of(factory);
    if text.len() > limits.frame {
        return true;
    }
    if let Ok(message) = serde_json::from_str::<Json>(text) {
        let rooms = rooms(factory);
        if page::receive(factory, &rooms.inbox, &limits, slot, &message, Instant::now()) {
            come(factory, &rooms);
        }
    }
    true
}

/// Come for the words that wait, off the socket's task: it does not wait for the lock.
fn come(factory: &Arc<ExecutionContextFactory>, rooms: &Arc<Rooms>) {
    let (with, rooms) = (Arc::clone(factory), Arc::clone(rooms));
    let take = move || {
        let limits = Limits::of(&with);
        let todo = take_words(&rooms, &limits, Instant::now());
        go(&with, &rooms, todo);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => drop(runtime.spawn_blocking(take)),
        Err(_) => take(),
    }
}

fn take_words(rooms: &Rooms, limits: &Limits, now: Instant) -> Todo {
    let mut todo = Todo::default();
    let mut held = lock(&rooms.held);
    // with the lock, so that they are taken in the order they came
    for word in rooms.inbox.take() {
        held.take(limits, word, now, &mut todo);
    }
    held.ask_next(&mut todo);
    todo
}

impl Held {
    fn take(&mut self, limits: &Limits, word: Word, now: Instant, todo: &mut Todo) {
        match word {
            Word::Join { slot, join, place, no } => {
                let socket = slot.id;
                let elsewhere = self.at.get(&socket).is_some_and(|at| *at != place);
                self.leave(socket, elsewhere.then_some("elsewhere"));
                self.visits += 1;
                let joining = Joining {
                    visit: self.visits,
                    slot,
                    join,
                    place,
                    no,
                };
                self.joining.insert(socket, joining);
                self.asking.join(socket);
            }
            Word::Say { socket, message } => self.say(socket, &message, now, todo),
            Word::Leave { socket } => self.leave(socket, None),
            Word::Answer { ask, asked, right } => self.answered(limits, &ask, asked, right, now),
        }
    }

    fn ask_next(&mut self, todo: &mut Todo) {
        self.asking.next(&self.joining, &mut self.places, todo);
    }

    /// The socket is in no place any more and joins none, told `why` when it does not know.
    fn leave(&mut self, socket: u64, why: Option<&str>) {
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
        // it is said where they are now
        if place.of_socket(socket).is_some_and(|member| member.follow(now)) {
            place.touch();
        }
        let Some(member) = place.of_socket(socket).filter(|member| member.person.is_there()) else {
            return;
        };
        let what = message.get("what").and_then(Json::as_str).unwrap_or_default();
        let rule = member.rights.says.get(what);
        if rule.is_none() && !WORDS.contains(&what) {
            return;
        }
        let rule = rule.cloned().unwrap_or_default();
        let given = |name: &str| message.get(name).filter(|value| !value.is_null());
        // only to one they are told of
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
            Ok(Some(rights)) => {
                member.good = asked;
                if member.take_rights(&ask.place, rights, now) {
                    place.touch();
                }
            }
            Ok(None) => self.leave(ask.socket, Some("refused")),
            // the answer before it stands for as long as it would have
            Err(_) => {}
        }
    }

    fn admit(&mut self, limits: &Limits, joining: Joining, rights: Rights, asked: Instant, now: Instant) {
        let Joining {
            visit,
            slot,
            join,
            place: name,
            no,
        } = joining;
        // its socket closed meanwhile: nothing would let it go again
        if slot.tx.is_closed() {
            return;
        }
        let user: Arc<str> = Arc::from(slot.user_id.as_str());
        let mine: Vec<u64> = self
            .places
            .get(&name)
            .into_iter()
            .flat_map(|place| place.members.iter())
            .filter(|member| member.person.user == user)
            .map(|member| member.socket)
            .collect();
        if mine.len() >= PAGES {
            self.leave(mine[0], Some("elsewhere"));
        }
        let open = self.places.len();
        let full = |place: &Place| place.count() >= limits.people;
        if self.places.get(&name).map_or(open >= limits.open, full) {
            slot.latest.left(&name, "full");
            return;
        }
        let place = self
            .places
            .entry(Arc::clone(&name))
            .or_insert_with(|| Place::new(cluster::number(), now));
        let (Some(id), Some(veil)) = (place.free_id(), place.free_id()) else {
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
                look: Arc::clone(&rights.look),
                shown: rights.shown,
                spot: None,
                zone: Arc::from(""),
                veil,
                crossed: now,
                moved: now,
            },
            rights,
            no,
            heard: now,
            good: asked,
            tried: now,
            asking: false,
            names: HashMap::new(),
            named: 0,
            naming: None,
            cards: HashMap::new(),
            near: HashSet::new(),
            veils: HashMap::new(),
        };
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
            json!([full, veiled, rights.shown, rights.sees_unshown])
        };
        let sees = seen(&self.rights) != seen(&rights);
        self.person.look = Arc::clone(&rights.look);
        self.person.shown = rights.shown;
        self.rights = rights;
        // where they are has to be a place they may still be in
        if let Some(spot) = self.person.spot {
            if !self.stand(spot, now) {
                self.person.spot = None;
                self.person.zone = Arc::from("");
            }
        }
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
    /// those whom it is of ([`Latest`]).
    fn hear_say(&self, said: &Said) {
        for viewer in &self.members {
            if !viewer.sees_anyone() || viewer.person.user == said.user {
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
                        .filter(|_| said.to.is_none_or(|to| to == viewer.person.id)),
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
        if !self.changed && !veiled_now {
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
        let seen: Vec<&Person> = seen.iter().chain(there).filter(|person| person.is_there()).collect();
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
        let from = self
            .person
            .spot
            .map_or((0.0, 0.0), |spot| (f64::from(spot.x), f64::from(spot.z)));
        if self.sees_anyone() {
            for person in seen.iter().copied().filter(|person| person.user != self.person.user) {
                let Some(spot) = person.spot else { continue };
                let far = (f64::from(spot.x) - from.0).hypot(f64::from(spot.z) - from.1);
                match self.rights.sees(&person.zone) {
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
        let more = near.len().saturating_sub(NEAREST);
        near.truncate(NEAREST);
        veiled.truncate(NEAREST);
        near.sort_by_key(|(_, person, _)| person.id);
        // in the order of what is random, which says nothing of who came or who is near
        veiled.sort_by_key(|(_, person, _)| person.veil);

        self.near = near.iter().map(|(_, person, _)| person.id).collect();
        let lacking: Vec<Arc<str>> = near
            .iter()
            .filter(|(_, person, _)| !self.names.contains_key(&person.user))
            .map(|(_, person, _)| Arc::clone(&person.user))
            .collect();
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
            let card = match before.remove(&person.id) {
                Some(card) if Arc::ptr_eq(&card.look, &person.look) && card.names == self.named => card,
                _ => Card {
                    look: Arc::clone(&person.look),
                    names: self.named,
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
            people: self.near_cards(&near),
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

    /// A person as this viewer is told of them.
    fn card(&self, person: &Person) -> Arc<str> {
        let known = self.names.get(&person.user).cloned().unwrap_or_default();
        let mut card = json!({
            "id": person.id, "name": Some(known.name).filter(|name| !name.is_empty()),
            "figure": person.look.figure, "status": person.look.status,
        });
        // only where they may start a chat with them, whose people search gives it to them as well
        if self.rights.user_ids && known.may_chat {
            card["userId"] = json!(&*person.user);
        }
        Arc::from(card.to_string())
    }
}

/// One turn: who is past their time is out, who is to be asked of is named, and each page is told what it is to see.
fn turn(rooms: &Rooms, limits: &Limits, reach: &cluster::Reach, now: Instant) -> Todo {
    let mut todo = Todo::default();
    let mut held = lock(&rooms.held);
    for word in rooms.inbox.take() {
        held.take(limits, word, now, &mut todo);
    }
    held.said.retain(|_, until| *until > now);
    let mut out: Vec<(u64, Option<&str>)> = Vec::new();
    let Held { places, asking, .. } = &mut *held;
    for (name, place) in places {
        let mut moved = false;
        for member in &mut place.members {
            moved |= member.follow(now);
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
            } else if past(member.good) >= ASK_AFTER && !member.asking && past(member.tried) >= ASK_AGAIN {
                member.asking = true;
                member.tried = now;
                asking.again(Ask {
                    visit: member.visit,
                    socket: member.socket,
                    place: Arc::clone(name),
                    user: Arc::clone(&member.person.user),
                    session: member.slot.session_id.clone(),
                    again: true,
                });
            }
        }
        if moved {
            place.touch();
        }
    }
    for (socket, why) in out {
        held.leave(socket, why);
    }
    held.ask_next(&mut todo);
    let Held { places, others, .. } = &mut *held;
    others.forget(places, now);
    for (name, place) in places.iter_mut() {
        place.show(name, now, &mut todo);
    }
    others.share(places, reach, now, &mut todo);
    places.retain(|_, place| !place.members.is_empty());
    if places.is_empty() && held.joining.is_empty() && held.others.is_quiet() {
        rooms.running.store(false, Ordering::Release);
        todo.idle = true;
    }
    todo
}

/// Do what a frame or a turn left to do.
fn go(factory: &Arc<ExecutionContextFactory>, rooms: &Arc<Rooms>, todo: Todo) {
    #[cfg(test)]
    if let Some(asks) = lock(&rooms.by_hand).as_mut() {
        asks.extend(todo.asks);
        return;
    }
    cluster::post(factory, todo.posts);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if !todo.asks.is_empty() && !rooms.running.swap(true, Ordering::AcqRel) {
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
            let todo = turn(&rooms, &Limits::of(&factory), &reach, Instant::now());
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
        if rooms.inbox.put(Word::Leave { socket: id }) {
            come(factory, &rooms);
        }
    }
}

/// Hear of the people on the other members of the cluster for as long as the factory is.
pub(super) fn start(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    let listener: notify::Listener = Arc::new(move |message| {
        if message.origin_id == notify::origin_id() {
            return;
        }
        if let Some(factory) = weak.upgrade() {
            if cluster::is_shared() && moqui_core::cluster::for_this_member(&factory, message) {
                let rooms = rooms(&factory);
                let limits = Limits::of(&factory);
                lock(&rooms.held).hear(&limits, &message.body, Instant::now());
            }
        }
    });
    match notify::subscribe(notify::ROOM_PRESENCE, listener) {
        Ok(subscription) => {
            let _ = rooms(factory).subscription.set(subscription);
        }
        Err(err) => tracing::error!("Rooms are not shared across the cluster: {}", err.message()),
    }
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;
