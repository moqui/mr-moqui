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

//! The voices of a place: who may sound where, and that nothing which puts somebody out of a space leaves them a voice in it.
//! What the thread is told is looked at as it would work it ([`World::hears`]).

use std::cell::RefCell;

use axum::extract::ws::Message;

use super::*;
use crate::rtc::place_voices::State;
use voice::{line_told, takes_long, Due, Word as Said};

/// What the thread of the voices was told.
#[derive(Default)]
pub(super) struct Kept {
    state: State,
    ended: Vec<Arc<str>>,
    /// The lines whose servers were asked and are not answered.
    asks: Vec<(u64, Arc<str>)>,
    no_answers: bool,
    /// The pages read what they are sent as it comes, but for this one; and what they read, by their sockets.
    reads: bool,
    stalled: Option<u64>,
    read: RefCell<HashMap<u64, Vec<Message>>>,
    /// Who goes on saying where they are ([`World::stand_others`]).
    others: Option<Arc<Slot>>,
}

/// The place of the other tests, whose front and back are spaces of their own.
fn hall(mut answer: Json) -> Json {
    answer["zones"][0]["sound"] = json!("hall");
    answer["zones"][1]["sound"] = json!("office");
    answer
}

fn boss() -> Json {
    hall(staff())
}

/// All these are named to each other, with no block between any two.
fn meet(users: &[&str]) {
    for one in users {
        for other in users.iter().filter(|other| *other != one) {
            names::put_person_for_test(one, other, other, true);
        }
    }
}

impl World {
    fn with_voices(users: &[&str]) -> Self {
        meet(users);
        let mut world = Self::new();
        world.limits.voices = true;
        world.voices.reads = true;
        world
    }

    /// The page reads what it is sent now, and says so.
    fn reads(&self, slot: &Slot) {
        if !self.voices.reads || self.voices.stalled == Some(slot.id) {
            return;
        }
        let frames = slot.latest.take(self.now);
        for frame in &frames {
            if let Message::Ping(ping) = frame {
                slot.latest.heard(ping);
            }
        }
        self.voices.read.borrow_mut().entry(slot.id).or_default().extend(frames);
    }

    /// What the page read since the last look.
    pub(super) fn read(&self, page: &Page) -> Vec<Message> {
        self.reads(&page.slot);
        self.voices.read.borrow_mut().remove(&page.slot.id).unwrap_or_default()
    }

    /// As [`voice::go`], with the test for the thread and the TURN servers.
    pub(super) fn keep_voices(&mut self, due: Due) {
        if let Some(state) = due.state {
            assert!(state.voices.n > self.voices.state.voices.n);
            self.voices.state = state;
        }
        for (slot, n, frame) in due.tells {
            slot.latest.voice(n, &frame);
        }
        let there: Vec<Arc<Slot>> = {
            let held = lock(&self.rooms.held);
            let members = held.places.values().flat_map(|place| &place.members);
            members.map(|member| Arc::clone(&member.slot)).collect()
        };
        there.iter().for_each(|slot| self.reads(slot));
        self.voices.ended.extend(due.ended);
        self.voices.asks.extend(due.asks);
        if !self.voices.no_answers && !self.voices.asks.is_empty() {
            for (socket, line) in std::mem::take(&mut self.voices.asks) {
                self.answer_ice(socket, line, Some(json!([])));
            }
            self.take();
        }
    }

    fn answer_ice(&self, socket: u64, line: Arc<str>, ice: Option<Json>) {
        self.rooms.inbox.put(Word::Voice(Said::Ice { socket, line, ice }));
    }

    fn voice(&mut self, page: &Page, message: &Json) {
        let mut said = json!({ "room": "voice" });
        for (name, value) in message.as_object().unwrap() {
            said[name] = value.clone();
        }
        voice::receive(&self.factory, &self.rooms.inbox, &page.slot, &said, false, self.now);
        self.take();
    }

    fn want(&mut self, page: &Page, listen: bool) {
        self.voice(page, &json!({ "do": "want", "listen": listen, "no": 1 }));
    }

    /// What the page was told last of its voice, null when that was told before.
    fn told_voice(&self, page: &Page) -> Json {
        let told = self.told(page);
        of(&told, "voice").last().map_or(Json::Null, |frame| (*frame).clone())
    }

    /// The state of the page's voice, as it would be told now.
    fn holds(&mut self, page: &Page) -> Json {
        let no = 7;
        let before = self.told_voice(page);
        let listen = before["listen"].as_bool().unwrap_or(true);
        self.voice(page, &json!({ "do": "want", "listen": listen, "no": no }));
        let told = self.told_voice(page);
        assert_eq!(told["no"], no, "{told}");
        told
    }

    /// The page's line is connected, and its microphone is turned on.
    fn speak(&mut self, page: &Page) {
        let line = page.slot.voice.line().expect("a line");
        line_told(&self.rooms, line, true);
        let stay = self.holds(page)["in"].clone();
        self.voice(page, &json!({ "do": "mic", "on": true, "in": stay }));
        assert_eq!(self.holds(page)["mic"], true);
        self.pass(200);
    }

    /// `user` in the place, listening and speaking.
    fn sounds(&mut self, user: &str, at: [f64; 2], answer: &Json) -> Page {
        let page = self.join(user, at, answer);
        self.want(&page, true);
        self.pass(1_000);
        self.speak(&page);
        page
    }

    /// Whether `listener` would be sent the voice of `speaker`, by what the thread was told last.
    fn hears(&self, listener: &Page, speaker: &Page) -> bool {
        let lines = &self.voices.state.voices.lines;
        let of = |page: &Page| {
            let line = page.slot.voice.line()?;
            lines.iter().find(|one| one.line == line)
        };
        let (Some(listener), Some(speaker)) = (of(listener), of(speaker)) else {
            return false;
        };
        speaker.speaks && listener.hears.contains(&speaker.line) && speaker.lets.contains(&listener.line)
    }

    fn both_hear(&self, one: &Page, other: &Page) -> [bool; 2] {
        [self.hears(one, other), self.hears(other, one)]
    }

    /// Nobody hears the page, nor it anybody, nor has it a microphone.
    fn is_silent(&self, page: &Page) -> bool {
        let Some(line) = page.slot.voice.line() else {
            return true;
        };
        self.voices.state.voices.lines.iter().all(|one| {
            if one.line == line {
                !one.speaks && one.hears.is_empty() && one.lets.is_empty()
            } else {
                !one.hears.contains(&line) && !one.lets.contains(&line)
            }
        })
    }
}

/// Two in one space hear each other, once both were there for a second; with the line the page is told of it and of its
/// servers, and the others' cards say who listens and who speaks.
#[test]
fn two_in_one_space_hear_each_other() {
    let mut world = World::with_voices(&["v-ada", "v-bob"]);
    let ada = world.join("v-ada", [1.0, 2.0], &boss());
    assert_eq!(of(&world.told(&ada), "joined")[0]["voice"], true);
    world.voices.no_answers = true;
    world.want(&ada, true);
    assert_eq!(
        world.told_voice(&ada),
        json!({ "room": "voice", "no": 1, "state": "wait", "why": "crossing", "in": 0, "listen": true, "mic": false,
            "micWhy": "" })
    );
    world.pass(400);
    assert!(world.voices.asks.is_empty(), "less than a second");
    world.pass(200);
    let (socket, line) = world.voices.asks.pop().unwrap();
    assert!(
        world.voices.state.voices.lines.iter().any(|one| one.line == line),
        "the thread knows of it first"
    );
    assert_eq!(
        world.told_voice(&ada),
        Json::Null,
        "the page only once its servers are known"
    );
    let ice = json!([{ "urls": ["turn:t"] }]);
    world.answer_ice(socket, Arc::clone(&line), Some(ice.clone()));
    world.take();
    assert_eq!(
        world.told_voice(&ada),
        json!({ "room": "voice", "no": 1, "state": "on", "why": "", "in": 1, "listen": true, "mic": false, "micWhy": "",
            "line": &*line, "ice": ice })
    );
    world.voices.no_answers = false;

    let bob = world.join("v-bob", [15.0, 9.0], &boss());
    world.told(&ada);
    world.want(&bob, true);
    world.pass(1_000);
    let told = world.told(&ada);
    let card = &of(&told, "people").last().unwrap()["in"][0];
    assert_eq!((&card["hears"], &card["speaks"]), (&json!(true), &Json::Null));
    world.voice(&bob, &json!({ "do": "mic", "on": true, "in": 1 }));
    assert_eq!(world.told_voice(&bob)["mic"], false, "his line is not connected");
    world.speak(&bob);
    assert_eq!(world.both_hear(&ada, &bob), [true, false], "only he speaks");
    assert_eq!(of(&world.told(&ada), "people").last().unwrap()["in"][0]["speaks"], true);
    world.speak(&ada);
    assert_eq!(world.both_hear(&ada, &bob), [true, true]);
    // told again each second, whatever is new
    let n = world.voices.state.voices.n;
    world.pass(1_000);
    assert!(world.voices.state.voices.n > n);
    // who only speaks hears nobody
    world.want(&ada, false);
    world.pass(200);
    assert_eq!(world.both_hear(&ada, &bob), [false, true]);
    world.voice(&ada, &json!({ "do": "off", "no": 9 }));
    assert!(ada.slot.voice.line().is_none() && world.is_silent(&bob) || !world.hears(&bob, &ada));
    assert_eq!(
        world.told_voice(&ada),
        json!({ "room": "voice", "no": 9, "state": "off", "why": "asked", "in": 1, "listen": false, "mic": false,
            "micWhy": "" })
    );
    assert_eq!(world.voices.ended, [line]);
    world.pass(200);
    let told = world.told(&bob);
    assert_eq!(of(&told, "people").last().unwrap()["in"][0]["hears"], Json::Null);
}

/// Each reason that somebody has no voice, and that the line ends with it: at once, or after ten seconds at a door.
#[test]
fn each_reason_is_told_and_ends_the_line() {
    let front = |name: &str, value: Json| {
        let mut answer = boss();
        answer["zones"][0][name] = value;
        answer
    };
    for (n, (answer, state, why, stays)) in [
        (with(boss(), "shown", json!(false)), "wait", "notShown", false),
        (with(boss(), "sees", json!("all")), "wait", "notShown", false),
        (with(boss(), "status", json!("call")), "wait", "call", false),
        (front("sound", Json::Null), "wait", "noSound", true),
        (front("sound", json!("")), "wait", "noSound", true),
        (front("sound", json!("x".repeat(101))), "wait", "noSound", true),
        (front("sound", json!(["hall"])), "wait", "noSound", true),
        (front("sees", json!("veiled")), "wait", "noSound", true),
        // they are in no zone they may be in, so nowhere
        (front("enters", json!(false)), "wait", "notShown", false),
        (front("sound", json!("another")), "wait", "crossing", true),
    ]
    .into_iter()
    .enumerate()
    {
        let (user, other) = (format!("why-{n}"), format!("why-other-{n}"));
        let mut world = World::with_voices(&[&user, &other]);
        let page = world.sounds(&user, [1.0, 2.0], &boss());
        let there = world.sounds(&other, [2.0, 2.0], &boss());
        assert_eq!(world.both_hear(&page, &there), [true, true]);
        world.now += ASK_AFTER;
        world.turn();
        let asks = std::mem::take(&mut world.asks);
        let (mine, others): (Vec<_>, Vec<_>) = asks.into_iter().partition(|ask| *ask.user == *user);
        for ask in others {
            world.answer_to(ask, Ok(&boss()));
        }
        for ask in mine {
            world.answer_to(ask, Ok(&answer));
        }
        let told = world.told_voice(&page);
        assert_eq!((&told["state"], &told["why"]), (&json!(state), &json!(why)), "{answer}");
        assert_eq!((&told["mic"], &told["micWhy"]), (&json!(false), &json!("door")));
        assert!(world.is_silent(&page), "{why}: with the answer itself");
        assert_eq!(page.slot.voice.has_line(), stays, "{why}");
        assert_eq!(told.get("line").is_some(), stays);
    }

    let mut world = World::with_voices(&["why-c", "why-d"]);
    let page = world.sounds("why-c", [1.0, 2.0], &boss());
    let there = world.sounds("why-d", [2.0, 2.0], &boss());
    // in a call by this very socket
    super::super::super::rtc::put_in_call_for_test(page.slot.id);
    world.pass(200);
    assert_eq!(world.told_voice(&page)["why"], "call");
    assert!(world.is_silent(&page) && !page.slot.voice.has_line());
    // between two zones, where nobody may be, they are where they were
    world.stand(&there, [2.0, 10.0]);
    world.pass(200);
    assert!(there.slot.voice.has_line());
    // in no place the line stays for ten seconds and the wish for a minute
    world.send(&there, &json!({ "room": "leave" }));
    assert_eq!(world.told_voice(&there)["why"], "noSound");
    assert!(world.is_silent(&there) && there.slot.voice.has_line());
    world.pass(10_200);
    assert!(!there.slot.voice.has_line());
    world.pass(51_000);
    let told = world.told_voice(&there);
    assert_eq!((&told["state"], &told["why"]), (&json!("off"), &json!("asked")));
}

/// No voices here: they are off, no media runs or another member lives, which the turn finds out ([`voice::is_open`]); and a
/// login key, which is no page, is told the same.
#[test]
fn where_there_are_no_voices_a_page_is_told_so() {
    let mut world = World::with_voices(&["none-ada", "none-key"]);
    let page = world.sounds("none-ada", [1.0, 2.0], &boss());
    world.told(&page);
    // for as long as it takes to start the media anew it is silent, and hears again by itself with the microphone off
    world.limits.voices = false;
    world.pass(200);
    let told = world.told(&page);
    let voice = of(&told, "voice")[0];
    assert_eq!((&voice["state"], &voice["why"]), (&json!("wait"), &json!("later")));
    assert!(of(&told, "joined").is_empty());
    assert!(!page.slot.voice.has_line() && world.voices.state.voices.lines.is_empty());
    let stay_there = |world: &mut World, seconds: u64| {
        for n in 0..seconds {
            world.pass(1_000);
            world.answer_all(&boss());
            if n % 30 == 0 {
                world.stand(&page, [1.0, 2.0 + n as f64 / 100.0]);
            }
        }
    };
    stay_there(&mut world, 58);
    world.limits.voices = true;
    world.pass(200);
    let told = world.told(&page);
    let voice = *of(&told, "voice").last().unwrap();
    assert_eq!(
        (&voice["state"], &voice["listen"], &voice["mic"]),
        (&json!("on"), &json!(true), &json!(false))
    );
    assert!(page.slot.voice.has_line());
    // gone for longer there are none, which each page is told, as it is told when there are some again
    world.limits.voices = false;
    stay_there(&mut world, 61);
    let told = world.told(&page);
    let voice = *of(&told, "voice").last().unwrap();
    assert_eq!((&voice["state"], &voice["why"]), (&json!("off"), &json!("none")));
    let joined = of(&told, "joined");
    assert_eq!((joined.len(), &joined[0]["voice"]), (1, &json!(false)));
    for message in [
        json!({ "do": "want", "listen": true, "no": 3 }),
        json!({ "do": "mic", "on": true, "in": 1 }),
    ] {
        world.voice(&page, &message);
        assert_eq!(world.told_voice(&page)["why"], "none");
    }
    assert!(!voice::is_open(&world.factory), "no call media runs in this test");

    world.limits.voices = true;
    world.pass(200);
    let told = world.told(&page);
    assert_eq!(of(&told, "joined")[0]["voice"], true);
    let mut page = World::page("none-key");
    Arc::get_mut(&mut page.slot).unwrap().session_id = super::super::super::LOGIN_KEY.to_string();
    world.send(
        &page,
        &json!({ "room": "join", "place": "test/hall", "at": [1, 2], "turn": 0, "no": 7 }),
    );
    world.answer(Ok(&boss()));
    world.want(&page, true);
    world.pass(1_400);
    let told = world.told(&page);
    assert_eq!(of(&told, "joined")[0]["voice"], false);
    assert_eq!(of(&told, "voice")[0]["why"], "none");
    assert!(!page.slot.voice.has_line());
}

/// One tab on two sockets, one in each of two zones, is one person: the page used last is the one that is seen, and the other
/// has no voice from the very turn in which that one moves.
#[test]
fn of_one_tab_on_two_sockets_only_the_one_that_is_seen_sounds() {
    let mut world = World::with_voices(&["tab-ada", "tab-bob"]);
    let tab = "00000000000000aa";
    let bob = world.sounds("tab-bob", [3.0, 2.0], &boss());
    let old = world.join_tab("tab-ada", tab, [1.0, 2.0], &boss());
    world.want(&old, true);
    world.pass(1_000);
    world.speak(&old);
    assert_eq!(world.both_hear(&old, &bob), [true, true]);
    let new = world.join_tab("tab-ada", tab, [1.0, 12.0], &boss());
    assert_eq!(
        world.told_voice(&old)["why"],
        "notShown",
        "the one that came last is the one that is seen"
    );
    assert!(world.is_silent(&old) && !old.slot.voice.has_line());
    world.want(&new, true);
    world.want(&old, true);
    world.stand(&old, [1.5, 2.0]);
    world.pass(1_400);
    world.speak(&old);
    world.told(&old);
    assert_eq!(world.holds(&new)["why"], "notShown");
    // the newer one moves: in this turn the older has nothing
    world.stand(&new, [1.5, 12.0]);
    world.now += TURN;
    world.turn();
    assert!(world.is_silent(&old) && !world.hears(&bob, &old));
    assert_eq!(world.holds(&new)["why"], "crossing", "and the newer waits its second");
    assert!(world.is_silent(&new));
}

/// Who goes to another space is silent with the word that says so: a position, a short message that comes before the turn, or
/// an answer in which the zone is of another sound or is gone. The microphone is off there, and a word that turned it on for
/// the space before turns nothing on.
#[test]
fn who_crosses_is_silent_at_once() {
    let mut world = World::with_voices(&["cross-ada", "cross-bob", "cross-cy"]);
    let bob = world.sounds("cross-bob", [3.0, 2.0], &boss());
    let cy = world.sounds("cross-cy", [3.0, 12.0], &boss());
    let ada = world.sounds("cross-ada", [1.0, 2.0], &boss());
    assert_eq!(
        (world.both_hear(&ada, &bob), world.both_hear(&ada, &cy)),
        ([true; 2], [false; 2])
    );
    let stay = world.holds(&ada)["in"].as_u64().unwrap();
    world.stand(&ada, [1.0, 12.0]);
    world.now += TURN;
    world.turn();
    assert!(world.is_silent(&ada));
    let told = world.told_voice(&ada);
    assert_eq!(
        (
            &told["why"],
            &told["mic"],
            &told["micWhy"],
            told["in"].as_u64() > Some(stay)
        ),
        (&json!("crossing"), &json!(false), &json!("door"), true)
    );
    // the page did not know it yet
    world.voice(&ada, &json!({ "do": "mic", "on": true, "in": stay }));
    world.pass(1_200);
    let told = world.told_voice(&ada);
    assert_eq!((&told["state"], &told["mic"]), (&json!("on"), &json!(false)));
    assert_eq!(
        (world.both_hear(&ada, &bob), world.both_hear(&ada, &cy)),
        ([false; 2], [true, false])
    );
    world.voice(&ada, &json!({ "do": "mic", "on": true, "in": stay }));
    let told = world.told_voice(&ada);
    assert_eq!(
        (&told["mic"], &told["micWhy"]),
        (&json!(false), &json!("door")),
        "of an older place"
    );

    // with a word, before any turn
    world.speak(&ada);
    assert!(world.hears(&cy, &ada));
    world.stand(&ada, [1.0, 2.0]);
    world.say(&ada, "wave", &json!({}));
    assert!(world.is_silent(&ada));
    // with the very word that turns the microphone on, for the space the page left
    world.pass(1_000);
    let stay = world.holds(&ada)["in"].clone();
    world.stand(&ada, [1.0, 12.0]);
    world.voice(&ada, &json!({ "do": "mic", "on": true, "in": stay }));
    assert!(world.is_silent(&ada) && world.holds(&ada)["mic"] == false);

    // two zones of one sound are one space
    let mut one = boss();
    one["zones"][1]["sound"] = json!("hall");
    let mut world = World::with_voices(&["same-ada", "same-bob"]);
    let ada = world.sounds("same-ada", [1.0, 2.0], &one);
    let bob = world.sounds("same-bob", [3.0, 12.0], &one);
    assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
    world.stand(&ada, [1.0, 12.0]);
    world.pass(200);
    assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
}

/// Ten times over a door in five seconds is ten times in no space.
#[test]
fn who_goes_to_and_fro_has_no_voice() {
    let mut world = World::with_voices(&["fro-ada", "fro-bob", "fro-cy"]);
    let others = [
        world.sounds("fro-bob", [3.0, 2.0], &boss()),
        world.sounds("fro-cy", [3.0, 12.0], &boss()),
    ];
    let ada = world.sounds("fro-ada", [1.0, 2.0], &boss());
    for n in 0..10 {
        world.stand(&ada, [1.0, if n % 2 == 0 { 12.0 } else { 2.0 }]);
        for _ in 0..500 / 200 + 1 {
            world.now += TURN;
            world.turn();
            assert!(world.is_silent(&ada), "crossing {n}");
            assert!(others.iter().all(|other| world.both_hear(&ada, other) == [false; 2]));
        }
    }
}

/// Where there is no room, or the servers of a line could not be had, it is tried again later, and the page is told only that.
/// A microphone is not on when it ends.
#[test]
fn later_ends_and_turns_no_microphone_on() {
    let mut world = World::with_voices(&["late-ada", "late-bob"]);
    world.limits.voice_people = 1;
    let ada = world.sounds("late-ada", [1.0, 2.0], &boss());
    let bob = world.sounds("late-bob", [3.0, 12.0], &boss());
    world.stand(&bob, [3.0, 2.0]);
    world.pass(1_200);
    let told = world.told_voice(&bob);
    assert_eq!((&told["state"], &told["why"]), (&json!("wait"), &json!("later")));
    assert!(!bob.slot.voice.has_line() && !told.to_string().contains("line"));
    world.voice(&bob, &json!({ "do": "mic", "on": true, "in": told["in"] }));
    assert_eq!(world.told_voice(&bob)["mic"], false);
    world.voice(&ada, &json!({ "do": "off", "no": 2 }));
    world.pass(15_000);
    let told = world.told_voice(&bob);
    assert_eq!((&told["state"], &told["mic"]), (&json!("on"), &json!(false)));
    line_told(&world.rooms, bob.slot.voice.line().unwrap(), true);
    world.pass(400);
    assert!(
        world.is_silent(&bob) && world.told_voice(&bob) == Json::Null,
        "also once it is connected"
    );

    // the server is full for all of its spaces together
    let mut world = World::with_voices(&["late-cy", "late-dee"]);
    world.limits.voice_lines = 1;
    let _cy = world.sounds("late-cy", [1.0, 2.0], &boss());
    let dee = world.join("late-dee", [3.0, 12.0], &boss());
    world.want(&dee, true);
    world.pass(1_000);
    assert_eq!(world.told_voice(&dee)["why"], "later");
    // no servers
    world.limits.voice_lines = 9;
    world.voices.no_answers = true;
    world.pass(15_000);
    let (socket, line) = world.voices.asks.pop().unwrap();
    world.answer_ice(socket, Arc::clone(&line), None);
    world.take();
    assert_eq!((dee.slot.voice.line(), world.voices.ended.last()), (None, Some(&line)));
    world.pass(1_200);
    assert_eq!(world.holds(&dee)["why"], "later");
    // nor any word on them: another line is asked for, as after none
    world.pass(15_000);
    let (_, line) = world.voices.asks.pop().unwrap();
    for _ in 0..30 {
        world.stand(&dee, [3.0, 12.0]);
        world.pass(1_000);
        world.answer_all(&boss());
    }
    assert_eq!(world.voices.ended.last(), Some(&line));
    world.pass(15_000);
    assert_ne!(world.voices.asks.pop().unwrap().1, line);
}

/// A user has one open microphone, on the page where it was turned on last, and no more than four lines.
#[test]
fn a_user_has_one_microphone_and_four_lines() {
    let mut world = World::with_voices(&["many-ada", "many-bob"]);
    let bob = world.sounds("many-bob", [9.0, 2.0], &boss());
    let mut pages: Vec<Page> = Vec::new();
    for n in 0_u8..4 {
        let page = world.join_tab("many-ada", &format!("0000000{n}"), [1.0 + f64::from(n), 2.0], &boss());
        world.want(&page, true);
        world.pass(1_000);
        pages.push(page);
    }
    world.speak(&pages[0]);
    world.speak(&pages[1]);
    let told = world.told(&pages[0]);
    let told = of(&told, "voice");
    assert_eq!(
        (&told[0]["mic"], &told[0]["micWhy"]),
        (&json!(false), &json!("elsewhere"))
    );
    assert_eq!(
        (world.hears(&bob, &pages[0]), world.hears(&bob, &pages[1])),
        (false, true)
    );
    assert!(!world.hears(&pages[2], &pages[1]), "nor does one hear oneself");
    assert!(pages.iter().all(|page| page.slot.voice.has_line()));

    let elsewhere = World::page("many-ada");
    world.send(
        &elsewhere,
        &json!({ "room": "join", "place": "test/yard", "at": [1, 2], "turn": 0, "no": 7 }),
    );
    world.answer(Ok(&boss()));
    world.want(&elsewhere, true);
    world.pass(1_400);
    assert_eq!(world.told_voice(&elsewhere)["why"], "later");
    assert!(!elsewhere.slot.voice.has_line());
}

/// Each thing that keeps two apart who are in one place.
#[test]
fn nobody_hears_one_they_are_not_told_of() {
    let users = ["apart-ada", "apart-bob"];
    // one word of the two is enough, whoever's it is
    for (viewer, other) in [(users[0], users[1]), (users[1], users[0])] {
        let mut world = World::with_voices(&users);
        let ada = world.sounds(users[0], [1.0, 2.0], &boss());
        let bob = world.sounds(users[1], [3.0, 2.0], &boss());
        assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
        names::put_apart_for_test(viewer, other, "", true);
        // the answer that says so came with the user's own
        world.member(if viewer == users[0] { &ada } else { &bob }, |_| {});
        {
            let mut held = lock(&world.rooms.held);
            let place = held.places.get_mut("test/hall").unwrap();
            let member = place
                .of_socket(if viewer == users[0] { ada.slot.id } else { bob.slot.id })
                .unwrap();
            member.name([Arc::from(other)]);
            place.changed = true;
        }
        world.pass(200);
        assert_eq!(
            world.both_hear(&ada, &bob),
            [false; 2],
            "{viewer} is told that they are apart"
        );
    }

    // what is known of a block is two minutes old
    let mut world = World::with_voices(&users);
    let ada = world.sounds(users[0], [1.0, 2.0], &boss());
    let bob = world.sounds(users[1], [3.0, 2.0], &boss());
    for _ in 0..3 {
        world.now += Duration::from_secs(37);
        for page in [&ada, &bob] {
            world.stand(page, [2.0, 2.0]);
        }
        world.turn();
        world.answer_all(&boss());
        world.pass(200);
    }
    assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
    world.pass(6_000);
    assert_eq!(world.both_hear(&ada, &bob), [false; 2]);
    // asked again, they hear each other again
    meet(&users);
    world.now = Instant::now();

    // one whose name was not asked yet is not told of, and not heard
    let mut world = World::with_voices(&["apart-cy"]);
    let cy = world.sounds("apart-cy", [1.0, 2.0], &boss());
    let dee = world.sounds("apart-dee", [3.0, 2.0], &boss());
    assert_eq!(world.both_hear(&cy, &dee), [false; 2]);
}

/// Who has fifty others nearer is not told of the one behind them, and does not hear them nor is heard by them.
#[test]
fn of_a_crowd_only_those_one_is_told_of_are_heard() {
    let names: Vec<String> = (0..52).map(|n| format!("crowd-{n}")).collect();
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut world = World::with_voices(&all);
    world.limits.voice_people = 100;
    let pages: Vec<Page> = all
        .iter()
        .enumerate()
        .map(|(n, user)| {
            let page = world.join(user, [0.2 + 0.3 * n as f64, 2.0], &boss());
            world.want(&page, true);
            world.answer_all(&boss());
            page
        })
        .collect();
    world.pass(1_000);
    world.speak(&pages[0]);
    world.speak(&pages[51]);
    world.speak(&pages[1]);
    assert_eq!(world.both_hear(&pages[0], &pages[51]), [false; 2]);
    assert_eq!(world.both_hear(&pages[0], &pages[1]), [true; 2]);
    // the nearest comes first
    let line = |page: &Page| page.slot.voice.line().unwrap();
    let of_two = world
        .voices
        .state
        .voices
        .lines
        .iter()
        .find(|one| one.line == line(&pages[2]));
    assert_eq!(of_two.unwrap().hears, [&pages[1], &pages[0]].map(line));
}

/// A block written in the chat, and one lifted, is known in the next turn, and what was asked before it says nothing.
#[test]
fn a_block_ends_it_in_the_next_turn() {
    let users = ["forget-ada", "forget-bob"];
    let mut world = World::with_voices(&users);
    let ada = world.sounds(users[0], [1.0, 2.0], &boss());
    let bob = world.sounds(users[1], [3.0, 2.0], &boss());
    world.told(&ada);
    names::forget(users[1], users[0]);
    let todo = {
        world.now += TURN;
        turn(&world.rooms, &world.limits, &world.reach, world.now)
    };
    assert_eq!(todo.unnamed.len(), 2, "both are asked anew");
    world.keep_voices(todo.voices);
    assert_eq!(world.both_hear(&ada, &bob), [false; 2]);
    let out = |page: &Page| of(&world.told(page), "people").last().map(|frame| len(&frame["out"]));
    assert_eq!(
        (out(&ada), out(&bob)),
        (Some(1), Some(1)),
        "nor are they told of each other meanwhile"
    );
}

/// The names of both were asked again before the turn looked, as another page of theirs or another place asks: the new word
/// counts, for the voices and for who is told of whom.
#[test]
fn a_block_holds_though_the_names_were_asked_again_meanwhile() {
    let users = ["anew-ada", "anew-bob"];
    let mut world = World::with_voices(&users);
    let ada = world.sounds(users[0], [1.0, 2.0], &boss());
    let bob = world.sounds(users[1], [3.0, 2.0], &boss());
    assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
    world.told(&ada);
    names::forget(users[1], users[0]);
    meet(&users);
    names::put_apart_for_test(users[0], users[1], "", true);
    names::put_apart_for_test(users[1], users[0], "", true);
    world.pass(200);
    assert_eq!(world.both_hear(&ada, &bob), [false; 2]);
    let told = world.told(&ada);
    assert_eq!(len(&of(&told, "people").last().unwrap()["out"]), 1);
}

/// A call on another device or in another window of theirs ends it as one of this page's does, and it comes back after it.
#[test]
fn a_call_of_the_user_on_another_socket_ends_it() {
    use super::super::super::{register, rtc, unregister};
    let mut world = World::with_voices(&["far-ada", "far-bob"]);
    let ada = world.sounds("far-ada", [1.0, 2.0], &boss());
    let bob = world.sounds("far-bob", [3.0, 2.0], &boss());
    let phone = World::page("far-ada");
    register(&phone.slot);
    world.pass(200);
    assert_eq!(
        world.both_hear(&ada, &bob),
        [true; 2],
        "a socket of theirs with no call"
    );
    rtc::put_in_call_for_test(phone.slot.id);
    world.pass(200);
    assert_eq!(world.told_voice(&ada)["why"], "call");
    assert!(world.is_silent(&ada) && !ada.slot.voice.has_line());
    assert!(bob.slot.voice.has_line(), "it is nobody else's");
    unregister(phone.slot.id);
    world.pass(200);
    let told = world.told_voice(&ada);
    assert_eq!((&told["state"], &told["mic"]), (&json!("on"), &json!(false)));
}

/// Of who is in another space nothing is said of a voice: neither by a card, nor by a mark, nor by where they are.
#[test]
fn nothing_tells_of_a_voice_in_another_space() {
    let mut world = World::with_voices(&["other-ada", "other-guest", "other-boss"]);
    let guest_page = world.sounds("other-guest", [3.0, 2.0], &hall(guest()));
    let boss_page = world.sounds("other-boss", [3.0, 4.0], &boss());
    let ada = world.sounds("other-ada", [1.0, 12.0], &boss());
    world.pass(2_400);
    assert_eq!(
        [world.both_hear(&ada, &guest_page), world.both_hear(&ada, &boss_page)],
        [[false; 2]; 2]
    );
    let of_ada = |frames: &[Json]| -> Vec<Json> {
        let people = of(frames, "people").into_iter().chain(of(frames, "joined"));
        let cards = people.flat_map(|frame| {
            let list = if frame["in"].is_null() {
                &frame["people"]
            } else {
                &frame["in"]
            };
            list.as_array().cloned().unwrap_or_default()
        });
        cards.filter(|card| card["name"] == "other-ada").collect()
    };
    let told = world.told(&boss_page);
    let cards = of_ada(&told);
    assert!(
        !cards.is_empty()
            && cards
                .iter()
                .all(|card| card["hears"].is_null() && card["speaks"].is_null())
    );
    let told = world.told(&guest_page);
    assert!(of_ada(&told).is_empty());
    let mark = &snap(&told)["veiled"];
    assert_eq!(
        (len(mark), len(&mark[0])),
        (1, 4),
        "a mark is where it is and nothing else"
    );
    assert!(!json!(told).to_string().contains(&*ada.slot.voice.line().unwrap()));
}

/// Whoever or whatever puts somebody out of a place, the state after it has nothing of them.
#[test]
fn whatever_puts_somebody_out_leaves_them_no_voice() {
    type Out = fn(&mut World, &Page);
    let ways: [(&str, Out, bool); 9] = [
        (
            "leaves",
            |world, page| world.send(page, &json!({ "room": "leave" })),
            true,
        ),
        (
            "joins another",
            |world, page| {
                world.send(
                    page,
                    &json!({ "room": "join", "place": "test/yard", "at": [1, 2], "turn": 0, "no": 8 }),
                );
            },
            true,
        ),
        (
            "closes its socket",
            |world, page| {
                world.rooms.inbox.put(Word::Closed { socket: page.slot.id });
                world.take();
            },
            false,
        ),
        (
            "is refused",
            |world, page| again(world, page, &json!({ "admitted": false })),
            true,
        ),
        (
            "is refused as it joins again",
            |world, page| {
                world.send(
                    page,
                    &json!({ "room": "join", "place": "test/hall", "at": [1, 2], "turn": 0, "no": 8 }),
                );
                world.answer(Ok(&json!({ "admitted": false })));
            },
            true,
        ),
        (
            "has no good answer",
            |world, _| {
                world.asks.clear();
                world.now += LEASE;
                world.turn();
            },
            true,
        ),
        (
            "says nothing",
            |world, page| {
                for _ in 0..3 {
                    world.now += Duration::from_secs(36);
                    world.stand_others(page);
                    world.turn();
                    world.answer_all(&boss());
                }
                world.turn();
            },
            true,
        ),
        (
            "has too many pages",
            |world, _| {
                let join = |n: u8| world.join_tab("out-ada", &format!("0000000{n}"), [1.0, 2.0], &boss());
                let _pages: Vec<Page> = (0..4).map(join).collect();
            },
            true,
        ),
        (
            "is where rooms are off",
            |world, _| {
                world.limits.on = false;
                world.turn();
            },
            true,
        ),
    ];
    for (what, out, stays) in ways {
        let mut world = World::with_voices(&["out-ada", "out-bob"]);
        let ada = world.sounds("out-ada", [1.0, 2.0], &boss());
        let bob = world.sounds("out-bob", [3.0, 2.0], &boss());
        world.voices.others = Some(Arc::clone(&bob.slot));
        assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
        let line = ada.slot.voice.line().unwrap();
        out(&mut world, &ada);
        assert!(!world.is_in(&ada) || what == "joins another", "{what}");
        assert!(world.is_silent(&ada), "{what}");
        let lines = &world.voices.state.voices.lines;
        assert!(
            lines
                .iter()
                .all(|one| !one.hears.contains(&line) && !one.lets.contains(&line)),
            "{what}"
        );
        assert_eq!(lines.iter().any(|one| one.line == line), stays, "{what}: its line");
    }
}

fn again(world: &mut World, page: &Page, answer: &Json) {
    let good = boss();
    world.now += ASK_AFTER;
    world.turn();
    for ask in std::mem::take(&mut world.asks) {
        let is_theirs = ask.socket == page.slot.id;
        world.answer_to(ask, Ok(if is_theirs { answer } else { &good }));
    }
}

impl World {
    /// The other page goes on saying where it is.
    fn stand_others(&mut self, _page: &Page) {
        if let Some(slot) = self.voices.others.clone() {
            let (_, rx) = tokio::sync::mpsc::channel(1);
            self.send(
                &Page { slot, rx },
                &json!({ "room": "at", "at": [3, 2.5], "turn": 0, "gait": 0 }),
            );
        }
    }
}

/// A line that is lost is followed by another within some seconds; the microphone is on again only when that connects within
/// ten seconds in the same place, and not when it was turned on elsewhere, or off, meanwhile.
#[test]
fn a_lost_line_is_followed_by_another() {
    let mut world = World::with_voices(&["lost-ada", "lost-bob"]);
    let bob = world.sounds("lost-bob", [3.0, 2.0], &boss());
    let ada = world.sounds("lost-ada", [1.0, 2.0], &boss());
    let lose = |world: &mut World| -> Arc<str> {
        let line = ada.slot.voice.line().unwrap();
        line_told(&world.rooms, Arc::clone(&line), false);
        world.pass(200);
        let told = world.told_voice(&ada);
        assert_eq!(
            (&told["why"], &told["mic"], &told["micWhy"]),
            (&json!("later"), &json!(false), &json!("lost"))
        );
        assert!(world.is_silent(&ada));
        line
    };
    let connect = |world: &mut World| {
        line_told(&world.rooms, ada.slot.voice.line().unwrap(), true);
        world.pass(400);
        world.hears(&bob, &ada)
    };
    let first = lose(&mut world);
    world.pass(1_000);
    assert_ne!(ada.slot.voice.line().unwrap(), first);
    assert!(connect(&mut world), "it is on again");

    lose(&mut world);
    world.pass(10_000);
    assert!(!connect(&mut world), "it took too long");
    world.speak(&ada);
    lose(&mut world);
    world.stand(&ada, [1.0, 12.0]);
    world.pass(1_400);
    world.stand(&ada, [1.0, 2.0]);
    world.pass(1_400);
    assert!(!connect(&mut world), "over two doors");
    world.speak(&ada);
    lose(&mut world);
    world.voice(&ada, &json!({ "do": "mic", "on": false, "in": 0 }));
    world.pass(1_000);
    assert!(!connect(&mut world), "turned off meanwhile");
    // the page gives it up itself
    let line = ada.slot.voice.line().unwrap();
    world.voice(&ada, &json!({ "do": "again", "line": &*line }));
    assert!(ada.slot.voice.line().is_none());
    world.pass(1_200);
    assert_ne!(ada.slot.voice.line().unwrap(), line);
    // no more than ten in a minute, whatever becomes of them
    for _ in 0..12 {
        if let Some(line) = ada.slot.voice.line() {
            world.voice(&ada, &json!({ "do": "again", "line": &*line }));
        }
        world.pass(1_200);
    }
    assert!(ada.slot.voice.line().is_none() && world.holds(&ada)["why"] == "later");
}

/// What a socket may say of its own line, how long and how often: another's line is unknown to it, a long frame is one with
/// an SDP of a page that has a line, and past the rate only what makes silence is taken.
#[test]
fn a_socket_has_a_word_only_on_its_own_line() {
    let mut world = World::with_voices(&["sock-ada", "sock-bob"]);
    let mut ada = world.sounds("sock-ada", [1.0, 2.0], &boss());
    let bob = world.sounds("sock-bob", [3.0, 2.0], &boss());
    let errors = |page: &mut Page| -> Vec<Json> {
        let pushed = std::iter::from_fn(|| page.rx.try_recv().ok());
        pushed.map(|push| serde_json::from_str(&push.text).unwrap()).collect()
    };
    let his = bob.slot.voice.line().unwrap();
    for what in ["begin", "restart", "candidate", "again"] {
        let message = json!({ "do": what, "line": &*his, "sdp": "v=0", "candidate": "candidate:1" });
        world.voice(&ada, &message);
        assert_eq!(
            errors(&mut ada),
            [json!({ "room": "voice", "line": &*his, "error": "unknown" })],
            "{what}"
        );
        world.pass(1_000);
    }
    assert_eq!(bob.slot.voice.line(), Some(Arc::clone(&his)));

    let long = |bytes: usize| {
        format!(
            "{{\"room\":\"voice\",\"do\":\"begin\",\"sdp\":\"{}\"}}",
            "x".repeat(bytes)
        )
    };
    assert!(takes_long(&ada.slot, &long(1_000), world.now));
    assert!(!takes_long(&ada.slot, &long(64 * 1024), world.now));
    assert_eq!(errors(&mut ada)[0]["error"], "tooLarge");
    assert!(
        !takes_long(&ada.slot, &long(1_000).replace("voice", "at"), world.now),
        "of another kind"
    );
    let mine = ada.slot.voice.line().unwrap();
    let message = json!({ "room": "voice", "do": "candidate", "line": &*mine, "candidate": "x" });
    voice::receive(&world.factory, &world.rooms.inbox, &ada.slot, &message, true, world.now);
    assert_eq!(errors(&mut ada)[0]["error"], "tooLarge", "only an SDP is long");
    let stranger = World::page("sock-cy");
    assert!(!takes_long(&stranger.slot, &long(1_000), world.now), "it has no line");
    for _ in 0..200 {
        takes_long(&ada.slot, &long(1_000), world.now);
    }
    assert!(!takes_long(&ada.slot, &long(1_000), world.now));
    assert!(errors(&mut ada).iter().any(|error| error["error"] == "rate"));

    // thirty words in a minute; silence is not refused
    world.pass(2_000);
    for _ in 0..40 {
        world.want(&ada, true);
    }
    world.pass(1_000);
    assert!(errors(&mut ada)
        .iter()
        .any(|error| error["error"] == "rate" && error["line"].is_null()));
    assert!(world.hears(&bob, &ada));
    let stay = world.told_voice(&ada)["in"].clone();
    let microphone = |on: bool| json!({ "room": "voice", "do": "mic", "on": on, "in": stay });
    world.now += Duration::from_millis(1);
    lock(&world.rooms.held).said.clear();
    for on in [false, true] {
        voice::receive(
            &world.factory,
            &world.rooms.inbox,
            &ada.slot,
            &microphone(on),
            false,
            world.now,
        );
    }
    world.turn();
    assert!(!world.hears(&bob, &ada));
    voice::receive(
        &world.factory,
        &world.rooms.inbox,
        &ada.slot,
        &json!({ "room": "voice", "do": "off" }),
        false,
        world.now,
    );
    world.turn();
    assert!(!ada.slot.voice.has_line());

    // an off that was refused with no wish there says nothing of a later one
    let say = |world: &mut World, page: &Page, message: &Json| {
        voice::receive(
            &world.factory,
            &world.rooms.inbox,
            &page.slot,
            message,
            false,
            world.now,
        );
    };
    let off = json!({ "room": "voice", "do": "off", "no": 3 });
    let want = json!({ "room": "voice", "do": "want", "listen": true, "no": 4 });
    let refused = |page: &mut Page| errors(page).iter().any(|error| error["error"] == "rate");
    let mut bob = bob;
    for _ in 0..40 {
        say(&mut world, &bob, &off);
    }
    world.turn();
    assert!(refused(&mut bob) && world.told_voice(&bob)["why"] == "asked");
    world.pass(2_000);
    say(&mut world, &bob, &want);
    world.pass(400);
    assert_eq!(world.told_voice(&bob)["state"], "on");
    // of the wish before the one that comes with it only the microphone is off, and one turned on after that is on
    world.pass(2_000);
    let on = json!({ "room": "voice", "do": "mic", "on": true, "in": world.holds(&bob)["in"] });
    for (off, on, is_on) in [(off, want.clone(), false), (microphone(false), on, true)] {
        world.pass(20_000);
        world.speak(&bob);
        while !refused(&mut bob) {
            say(&mut world, &bob, &want);
        }
        world.take();
        say(&mut world, &bob, &off);
        world.now += Duration::from_secs(3);
        say(&mut world, &bob, &on);
        world.turn();
        let told = world.told_voice(&bob);
        assert_eq!((&told["state"], &told["mic"]), (&json!("on"), &json!(is_on)));
    }
}

/// Who listens is heard of by the page first: a voice goes to nobody while its page's connection stands still and has not said
/// that it read of them, however little waits there. Whom it read of before go on listening.
#[test]
fn nobody_listens_whom_the_speakers_page_did_not_read_of() {
    let mut world = World::with_voices(&["still-ada", "still-bob", "still-cy"]);
    let ada = world.sounds("still-ada", [1.0, 2.0], &boss());
    let bob = world.sounds("still-bob", [3.0, 2.0], &boss());
    world.pass(200);
    assert_eq!(world.both_hear(&ada, &bob), [true; 2]);
    world.voices.stalled = Some(ada.slot.id);
    let cy = world.sounds("still-cy", [5.0, 2.0], &boss());
    world.pass(2_000);
    assert_eq!(world.both_hear(&ada, &cy), [true, false], "she is not told of him");
    assert_eq!((world.hears(&bob, &ada), world.hears(&cy, &bob)), (true, true));
    // sent, and not known to be read
    let sent = ada.slot.latest.take(world.now);
    world.pass(1_000);
    assert!(!world.hears(&cy, &ada));
    world.voices.stalled = None;
    for frame in sent {
        if let Message::Ping(ping) = frame {
            ada.slot.latest.heard(&ping);
        }
    }
    world.pass(200);
    assert!(world.hears(&cy, &ada));
    // and nothing it read in a place holds in the next
    world.voices.stalled = Some(ada.slot.id);
    world.send(&ada, &json!({ "room": "leave" }));
    assert!(ada.slot.latest.listeners().is_empty());
}

/// A page that went leaves nothing: neither the wish that came after it closed, nor its line when nobody said that it did, nor
/// the credential of a line that had ended before the answer came.
#[test]
fn a_page_that_went_leaves_no_line() {
    let mut world = World::with_voices(&["went-ada", "went-bob", "went-cy"]);
    let Page { slot, rx } = world.sounds("went-ada", [1.0, 2.0], &boss());
    let line = slot.voice.line().unwrap();
    drop(rx);
    world.now += TURN;
    world.turn();
    assert_eq!((&world.voices.ended, slot.voice.line()), (&vec![line], None));
    world.rooms.inbox.put(Word::Voice(Said::Want {
        slot,
        listen: true,
        no: 2,
    }));
    world.take();
    assert!(lock(&world.rooms.held).voices.is_quiet());

    let bob = world.join("went-bob", [1.0, 2.0], &boss());
    world.voices.no_answers = true;
    world.want(&bob, true);
    world.pass(1_000);
    let (socket, line) = world.voices.asks.pop().unwrap();
    world.voice(&bob, &json!({ "do": "off", "no": 2 }));
    world.voices.ended.clear();
    world.answer_ice(socket, Arc::clone(&line), Some(json!([])));
    world.take();
    assert_eq!((&world.voices.ended, bob.slot.voice.line()), (&vec![line], None));
}
