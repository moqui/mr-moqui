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

//! People in one place: who is told of whom, what a page may claim, how long an answer holds, and two members of a cluster.
//! The service's answers are the test's own, and so is the time.

use super::*;

#[cfg(feature = "rtc")]
#[path = "room/voice_tests.rs"]
mod voices;

thread_local! {
    /// The system has no random number to give.
    pub(super) static NO_RANDOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A place of two zones, the front that everyone sees in full and may enter and the back of [`staff`], with a wall of half a
/// metre between them that is in no zone, and a cellar nobody is shown in.
fn answer(back: &str, enters: bool) -> Json {
    json!({
        "admitted": true, "shown": true, "figure": { "body": "a" }, "status": "available", "bounds": [0, 0, 20, 20],
        "zones": [
            { "id": "front", "boxes": [[0, 0, 20, 9.75]], "sees": "full", "enters": true },
            { "id": "back", "boxes": [[0, 10.25, 20, 18]], "sees": back, "enters": enters },
            { "id": "cellar", "boxes": [[0, 18.25, 20, 20]], "sees": "none", "enters": enters },
        ],
        "says": { "bell": { "crosses": true, "seconds": 5 }, "note": { "text": true }, "three.lamp": {} },
        "userIds": true,
    })
}

fn guest() -> Json {
    answer("veiled", false)
}

fn staff() -> Json {
    answer("full", true)
}

/// One from outside, as a place answers for them that shows them to those in the back and tells them nothing of it. `outside` is
/// what the framework finds of their account, and no field of an answer.
fn visitor(name: Json) -> Json {
    let mut answer = with(answer("none", false), "outside", json!(true));
    answer["zones"][1]["seen"] = json!(true);
    answer["publicName"] = name;
    answer["saysOnly"] = json!(true);
    answer["says"] = json!({ "wave": { "to": false }, "bell": { "crosses": true, "to": false } });
    answer
}

fn with(mut answer: Json, name: &str, value: Json) -> Json {
    answer[name] = value;
    answer
}

fn rights(answer: &Json) -> Result<Option<Rights>, String> {
    let moqui_lib::object::Value::Map(map) = moqui_lib::json::from_json(answer) else {
        panic!("{answer}")
    };
    Rights::of(&map.into_iter().collect(), answer["outside"] == true)
}

struct World {
    factory: Arc<ExecutionContextFactory>,
    rooms: Rooms,
    limits: Limits,
    reach: cluster::Reach,
    now: Instant,
    asks: Vec<Ask>,
    posts: Vec<cluster::Post>,
    #[cfg(feature = "rtc")]
    voices: voices::Kept,
}

struct Page {
    slot: Arc<Slot>,
    rx: tokio::sync::mpsc::Receiver<super::super::Push>,
}

impl World {
    fn new() -> Self {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let limits = Limits {
            voices: false,
            ..Limits::of(&factory)
        };
        Self {
            factory,
            rooms: Rooms::default(),
            limits,
            reach: cluster::Reach::default(),
            now: Instant::now(),
            asks: Vec::new(),
            posts: Vec::new(),
            #[cfg(feature = "rtc")]
            voices: voices::Kept::default(),
        }
    }

    fn page(user: &str) -> Page {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: user.into(),
            session_id: format!("session-{user}"),
            topics: Mutex::default(),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: Latest::default(),
            voice: super::OfSlot::default(),
        });
        Page { slot, rx }
    }

    fn send(&mut self, page: &Page, message: &Json) {
        page::receive(
            &self.factory,
            &self.rooms.inbox,
            &self.limits,
            &page.slot,
            message,
            self.now,
        );
        self.take();
    }

    fn take(&mut self) {
        let todo = take_words(&self.rooms, &self.limits, self.now);
        self.keep(todo);
    }

    fn keep(&mut self, todo: Todo) {
        self.asks.extend(todo.asks);
        self.posts.extend(todo.posts);
        for one in todo.unnamed {
            let mut held = lock(&self.rooms.held);
            let place = held.places.get_mut(&one.place).unwrap();
            place.at(one.visit).unwrap().name(one.others);
            place.changed = true;
        }
        #[cfg(feature = "rtc")]
        self.keep_voices(todo.voices);
    }

    /// The service answers the oldest ask.
    fn answer(&mut self, right: Result<&Json, &str>) {
        let ask = self.asks.remove(0);
        self.answer_to(ask, right);
    }

    fn answer_to(&mut self, ask: Ask, right: Result<&Json, &str>) {
        let right = right.map_err(str::to_string).and_then(rights);
        let asked = self.now;
        let ask = Arc::new(ask);
        self.rooms.inbox.put(Word::Answer { ask, asked, right });
        self.take();
    }

    /// The service says yes to all it was asked, and is asked next.
    fn answer_all(&mut self, answer: &Json) {
        while !self.asks.is_empty() {
            self.answer(Ok(answer));
        }
    }

    fn turn(&mut self) {
        let todo = turn(&self.rooms, &self.limits, &self.reach, self.now);
        self.keep(todo);
    }

    /// Turns for so many milliseconds.
    fn pass(&mut self, millis: u64) {
        for _ in 0..millis / 200 {
            self.now += TURN;
            self.turn();
        }
    }

    /// `user` in the place at a point, with the answer the service gave.
    fn join(&mut self, user: &str, at: [f64; 2], answer: &Json) -> Page {
        self.join_tab(user, "", at, answer)
    }

    /// [`Self::join`] of a page that says which tab it is, none for "".
    fn join_tab(&mut self, user: &str, tab: &str, at: [f64; 2], answer: &Json) -> Page {
        let page = Self::page(user);
        let mut message = json!({ "room": "join", "place": "test/hall", "at": at, "turn": 0, "no": 7 });
        if !tab.is_empty() {
            message["tab"] = json!(tab);
        }
        self.send(&page, &message);
        self.answer(Ok(answer));
        self.pass(400);
        page
    }

    fn stand(&mut self, page: &Page, at: [f64; 2]) {
        self.send(page, &json!({ "room": "at", "at": at, "turn": 90, "gait": 1 }));
    }

    fn say(&mut self, page: &Page, what: &str, more: &Json) {
        let mut message = json!({ "room": "say", "what": what });
        for (name, value) in more.as_object().into_iter().flatten() {
            message[name] = value.clone();
        }
        self.send(page, &message);
    }

    fn told(&self, page: &Page) -> Vec<Json> {
        #[cfg(feature = "rtc")]
        let read = self.read(page);
        #[cfg(not(feature = "rtc"))]
        let read = Vec::new();
        let frames = read.into_iter().chain(page.slot.latest.take(self.now));
        frames
            .filter_map(|frame| match frame {
                axum::extract::ws::Message::Text(text) => Some(serde_json::from_str(&text).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn member<T>(&self, page: &Page, get: impl FnOnce(&Member) -> T) -> T {
        let mut held = lock(&self.rooms.held);
        let place = held.places.get_mut("test/hall").unwrap();
        get(place.of_socket(page.slot.id).unwrap())
    }

    fn is_in(&self, page: &Page) -> bool {
        lock(&self.rooms.held).at.contains_key(&page.slot.id)
    }
}

fn of<'a>(frames: &'a [Json], kind: &str) -> Vec<&'a Json> {
    frames.iter().filter(|frame| frame["room"] == kind).collect()
}

/// The cards among the frames, in their order.
fn cards(frames: &[Json]) -> Vec<&Json> {
    let lists = frames.iter().flat_map(|frame| [&frame["people"], &frame["in"]]);
    lists.filter_map(Json::as_array).flatten().collect()
}

/// The last snapshot among the frames.
fn snap(frames: &[Json]) -> &Json {
    of(frames, "snap").last().copied().unwrap_or(&Json::Null)
}

fn why(frames: &[Json]) -> Vec<&str> {
    of(frames, "left")
        .iter()
        .filter_map(|frame| frame["why"].as_str())
        .collect()
}

fn len(list: &Json) -> usize {
    list.as_array().map_or(0, Vec::len)
}

/// Two who are shown see each other, each by the name they may be told and, where they may start a chat, the user id; where
/// they are is in whole centimetres and degrees, and nothing is sent while nobody moves.
#[test]
fn two_who_are_shown_see_each_other() {
    let mut world = World::new();
    names::put_person_for_test("two-ada", "two-bob", "Bob Lin", true);
    names::put_person_for_test("two-bob", "two-ada", "", false);
    let ada = world.join("two-ada", [1.0, 2.0], &guest());
    let told = world.told(&ada);
    assert_eq!(told.len(), 1, "{told:?}");
    let me = &told[0]["me"];
    assert_eq!(
        told[0],
        json!({ "room": "joined", "place": "test/hall", "no": 7, "me": me, "full": ["front"], "veiled": ["back"],
            "shown": true, "voice": false, "people": [] })
    );
    let bob = world.join("two-bob", [3.004, 4.0], &with(guest(), "status", json!("busy")));
    let told = world.told(&bob);
    assert_eq!(
        told[0]["people"],
        json!([{ "id": me, "name": null, "figure": { "body": "a" }, "status": "available" }]),
        "no name, and so no user id: they may not chat"
    );
    assert_eq!(snap(&told)["at"], json!([[me, 100, 200, 0, 0]]));
    let his = &told[0]["me"];
    let told = world.told(&ada);
    assert_eq!(
        of(&told, "people")[0]["in"],
        json!([{ "id": his, "name": "Bob Lin", "figure": { "body": "a" }, "status": "busy", "userId": "two-bob" }])
    );
    assert_eq!(snap(&told)["at"], json!([[his, 300, 400, 0, 0]]));
    assert_eq!(snap(&told)["more"], 0);
    world.pass(3000);
    assert!(
        world.told(&ada).is_empty() && world.told(&bob).is_empty(),
        "nobody moved"
    );

    world.send(&bob, &json!({ "room": "at", "at": [3.5, 4], "turn": -90.4, "gait": 2 }));
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!((told.len(), &snap(&told)["at"]), (1, &json!([[his, 350, 400, 270, 2]])));
    world.send(&bob, &json!({ "room": "leave" }));
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(of(&told, "people")[0]["out"], json!([his]));
    assert_eq!(snap(&told)["at"], json!([]));
    assert!(world.told(&bob).is_empty(), "who left by their own word is not told so");
    // back within some seconds, as after a lost connection, he is who he was; another visit is another id
    world.pass(8000);
    let bob = world.join("two-bob", [3.0, 4.0], &guest());
    assert_eq!(&world.told(&bob)[0]["me"], his);
    world.send(&bob, &json!({ "room": "leave" }));
    world.pass(10_000);
    let bob = world.join("two-bob", [3.0, 4.0], &guest());
    assert_ne!(&world.told(&bob)[0]["me"], his);
}

/// A user's own status that changes, as by a call on a phone, makes the answer they stand on old: it is asked again at once,
/// once for each change but no more than once a second, and not for anybody else.
#[test]
fn a_status_that_changes_is_asked_for_at_once() {
    let mut world = World::new();
    let ada = world.join("status-ada", [1.0, 2.0], &guest());
    let _bob = world.join("status-bob", [3.0, 4.0], &guest());
    world.pass(2_000);
    assert!(world.asks.is_empty());
    let said = |world: &World, message: Json| {
        let user = status_of(&json!({ "topic": "userStatus", "message": message }));
        user.is_some_and(|user| world.rooms.inbox.put(Word::Status { user }))
    };
    // what others are told of them says nothing new to a place
    assert!(!said(&world, json!({ "userId": "status-ada", "inCall": true })));
    assert!(said(
        &world,
        json!({ "userId": "status-ada", "inCall": true, "self": true })
    ));
    world.pass(200);
    assert_eq!(world.asks.len(), 1);
    assert_eq!(&*world.asks[0].user, "status-ada");
    // another change while it is asked: the answer on its way may be of before
    said(&world, json!({ "userId": "status-ada", "self": true }));
    world.pass(200);
    assert_eq!(world.asks.len(), 1);
    world.now -= Duration::from_millis(400);
    world.answer(Ok(&with(guest(), "status", json!("call"))));
    world.now += Duration::from_millis(400);
    assert_eq!(world.member(&ada, |member| member.rights.look.status.clone()), "call");
    world.pass(400);
    assert!(world.asks.is_empty(), "within the second");
    world.pass(400);
    assert_eq!(world.asks.len(), 1);
    world.answer(Ok(&guest()));
    world.pass(10_000);
    assert!(world.asks.is_empty(), "the answer is of after it");
    // one who joins meanwhile stands on an answer of before
    let cy = World::page("status-cy");
    world.send(
        &cy,
        &json!({ "room": "join", "place": "test/hall", "at": [1, 2], "turn": 0, "no": 7 }),
    );
    let asked = world.now;
    world.now += TURN;
    said(&world, json!({ "userId": "status-cy", "self": true }));
    world.turn();
    world.now = asked;
    world.answer(Ok(&guest()));
    world.pass(1_200);
    assert_eq!(world.asks.len(), 1);
    assert_eq!(&*world.asks[0].user, "status-cy");
}

/// A page that joins the place it is in is asked for anew, and is there all the while: the others are told what is another
/// of its user and not that they went. A failure puts nobody out and lengthens nothing, and a refusal holds at once.
#[test]
fn who_joins_the_same_place_again_does_not_leave_it() {
    let mut world = World::new();
    let ada = world.join("again-ada", [1.0, 2.0], &guest());
    let bob = world.join("again-bob", [3.0, 4.0], &guest());
    let me = world.told(&bob)[0]["me"].clone();
    let _ = world.told(&ada);
    let again = |world: &mut World, no: u32| {
        world.send(
            &bob,
            &json!({ "room": "join", "place": "test/hall", "at": [3, 4], "turn": 0, "no": no }),
        );
        world.pass(400);
        let told = world.told(&bob);
        assert!(told.is_empty(), "there is no answer yet: {told:?}");
    };
    again(&mut world, 8);
    // he walks on meanwhile
    world.stand(&bob, [3.5, 4.0]);
    world.pass(200);
    assert_eq!(snap(&world.told(&ada))["at"], json!([[me, 350, 400, 90, 1]]));
    world.answer(Ok(&with(guest(), "status", json!("busy"))));
    world.pass(200);
    let told = world.told(&ada);
    let people = of(&told, "people");
    assert_eq!(
        (
            people.len(),
            &people[0]["out"],
            &people[0]["in"][0]["id"],
            &people[0]["in"][0]["status"]
        ),
        (1, &json!([]), &me, &json!("busy"))
    );
    let told = world.told(&bob);
    assert_eq!(
        (&told[0]["no"], &told[0]["me"], len(&told[0]["people"])),
        (&json!(8), &me, 1)
    );
    // no answer: he is there with the one before, and by that no longer than he was
    again(&mut world, 9);
    let _ = world.told(&ada);
    world.answer(Err("no answer"));
    world.pass(200);
    assert_eq!(world.told(&bob)[0]["no"], 9);
    assert!(world.told(&ada).is_empty());
    world.pass(6000);
    assert_eq!(world.asks.iter().filter(|ask| &*ask.user == "again-bob").count(), 1);
    world.answer_all(&with(guest(), "status", json!("away")));
    world.pass(200);
    let _ = world.told(&bob);
    // an answer that was asked for before the last one says nothing new
    world.pass(36_000);
    let old = world.asks.iter().position(|ask| &*ask.user == "again-bob").unwrap();
    let old = world.asks.remove(old);
    let asked = world.now;
    world.answer_all(&guest());
    world.pass(400);
    let _ = world.told(&bob);
    again(&mut world, 10);
    world.answer(Ok(&with(guest(), "status", json!("busy"))));
    let right = rights(&with(guest(), "status", json!("call")));
    world.rooms.inbox.put(Word::Answer {
        ask: Arc::new(old),
        asked,
        right,
    });
    world.take();
    world.pass(200);
    assert_eq!(world.member(&bob, |member| member.person.look.status.clone()), "busy");
    let _ = world.told(&bob);
    // and refused he is out
    again(&mut world, 11);
    world.answer(Ok(&json!({ "admitted": false })));
    assert_eq!(why(&world.told(&bob)), ["refused"]);
    assert!(!world.is_in(&bob));
}

/// Two pages of a user that say no tab, or the same, are one person, as on the page used last, and that person still when one
/// of the two is closed.
#[test]
fn two_pages_of_one_tab_are_one_person() {
    let mut world = World::new();
    let ada = world.join("pages-ada", [1.0, 2.0], &guest());
    let first = world.join("pages-bob", [3.0, 4.0], &staff());
    let me = world.told(&first)[0]["me"].clone();
    let second = world.join("pages-bob", [5.0, 4.0], &staff());
    let told = world.told(&second);
    assert_eq!((&told[0]["me"], len(&told[0]["people"])), (&me, 1));
    let at = |world: &World| {
        let told = world.told(&ada);
        assert!(
            of(&told, "people").iter().all(|frame| len(&frame["out"]) == 0),
            "{told:?}"
        );
        snap(&told)["at"].clone()
    };
    assert_eq!(at(&world), json!([[me, 500, 400, 0, 0]]), "the page that came last");
    world.stand(&first, [3.5, 4.0]);
    world.pass(200);
    assert_eq!(at(&world), json!([[me, 350, 400, 90, 1]]));
    // what is said to them is told on both, and what they say is said where they are
    world.say(&ada, "wave", &json!({ "to": me }));
    let _ = [&first, &second].map(|page| assert_eq!(of(&world.told(page), "say").len(), 1));
    world.pass(200);
    world.say(&second, "wave", &json!({}));
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (&of(&told, "say")[0]["from"], &snap(&told)["at"]),
        (&me, &json!([[me, 500, 400, 0, 0]]))
    );
    // behind the glass on the one page, they are a mark and nobody in front
    world.stand(&first, [3.0, 12.0]);
    world.pass(200);
    assert_eq!(of(&world.told(&ada), "people")[0]["out"], json!([me]));
    world.pass(3000);
    assert_eq!(len(&snap(&world.told(&ada))["veiled"]), 1);
    world.send(&first, &json!({ "room": "leave" }));
    world.pass(200);
    assert_eq!(snap(&world.told(&ada))["veiled"], json!([]));
    world.pass(1200);
    assert_eq!(of(&world.told(&ada), "people")[0]["in"][0]["id"], me);
}

/// Each tab of a user is a person of its own, to the user's other tabs too. Who is told of two of them is told the first
/// letters of each tab's id, and nobody any more of it: no label is given to who sees one of them alone, or may not know the name,
/// nor for one behind the glass. A tab that loads again is the one it was.
#[test]
fn each_tab_of_a_user_is_a_person() {
    let mut world = World::new();
    let (one, two) = ("a3f20b11c9d8", "9b7e00112233");
    let ada = world.join("tabs-ada", [1.0, 2.0], &guest());
    let first = world.join_tab("tabs-bob", one, [3.0, 4.0], &staff());
    let told = world.told(&first);
    assert_eq!(told[0]["tab"], "a3f2");
    let me = told[0]["me"].clone();
    let alone = world.told(&ada);
    assert_eq!(snap(&alone)["at"], json!([[me, 300, 400, 0, 0]]));
    assert!(
        !json!(alone).to_string().contains("a3f2"),
        "there is one of him: {alone:?}"
    );

    let second = world.join_tab("tabs-bob", two, [5.0, 4.0], &staff());
    let told = world.told(&second);
    let other = told[0]["me"].clone();
    assert_ne!(me, other);
    let mine = told[0]["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|one| one["id"] == me)
        .unwrap();
    assert_eq!(
        (&mine["own"], &mine["tab"], &mine["name"]),
        (&json!(true), &json!("a3f2"), &Json::Null)
    );
    assert!(mine["userId"].is_null());
    let labels = |frames: &[Json]| {
        let mut labels: Vec<(Json, Json, Json)> = of(frames, "people")
            .iter()
            .flat_map(|frame| frame["in"].as_array().unwrap())
            .map(|one| (one["id"].clone(), one["tab"].clone(), one["own"].clone()))
            .collect();
        labels.sort_by_key(|(id, ..)| id.as_u64());
        labels
    };
    // nobody is named to her here, so she is given no label
    let told = world.told(&ada);
    assert_eq!(
        (len(&snap(&told)["at"]), labels(&told)),
        (2, vec![(other.clone(), Json::Null, Json::Null)])
    );
    let named = |world: &mut World, name: &str| {
        let mut held = lock(&world.rooms.held);
        let place = held.places.get_mut("test/hall").unwrap();
        let member = place.of_socket(ada.slot.id).unwrap();
        let known = Known {
            name: name.to_string(),
            ..Known::default()
        };
        member.names.insert(Arc::from("tabs-bob"), known);
        member.named += 1;
        place.touch();
    };
    named(&mut world, "Bob");
    world.pass(200);
    let mut both = vec![
        (me.clone(), json!("a3f2"), Json::Null),
        (other.clone(), json!("9b7e"), Json::Null),
    ];
    both.sort_by_key(|(id, ..)| id.as_u64());
    let told = world.told(&ada);
    assert_eq!(labels(&told), both);
    assert!(!json!(told).to_string().contains(one), "never the whole of it");

    // each walks by itself, and what is said to the one is not said to the other
    world.stand(&first, [3.5, 4.0]);
    world.pass(200);
    assert_eq!(len(&snap(&world.told(&ada))["at"]), 2);
    let _ = [&first, &second].map(|page| world.told(page));
    world.say(&first, "wave", &json!({ "to": other }));
    world.pass(200);
    assert_eq!(of(&world.told(&second), "say")[0]["to"], other);
    assert!(of(&world.told(&first), "say").is_empty(), "what a page said itself");
    // the time between two of a word is the user's, over all their tabs
    world.say(&first, "bell", &json!({}));
    world.say(&second, "bell", &json!({}));
    assert_eq!(of(&world.told(&ada), "say").len(), 2, "the wave and one bell");

    // the one that goes behind the glass is a mark, and nothing says that it is of the one who stays
    world.stand(&second, [5.0, 12.0]);
    world.pass(200);
    assert_eq!(labels(&world.told(&ada)), [(me.clone(), Json::Null, Json::Null)]);
    world.pass(3000);
    let told = world.told(&ada);
    assert_eq!((len(&snap(&told)["veiled"]), labels(&told)), (1, vec![]), "{told:?}");
    world.stand(&second, [5.0, 4.0]);
    world.pass(200);
    let told = world.told(&ada);
    assert!(
        labels(&told).is_empty(),
        "the mark just went, and nothing says yet whose it was: {told:?}"
    );
    world.pass(1200);
    assert_eq!(labels(&world.told(&ada)), both);

    // loaded again, on a socket of its own, while the old one is there still and after it is gone
    let again = world.join_tab("tabs-bob", one, [6.0, 4.0], &staff());
    assert_eq!(world.told(&again)[0]["me"], me);
    assert_eq!(len(&snap(&world.told(&ada))["at"]), 2, "no ghost of it stands there");
    world.send(&first, &json!({ "room": "leave" }));
    world.send(&again, &json!({ "room": "leave" }));
    world.pass(1000);
    let again = world.join_tab("tabs-bob", one, [6.0, 4.0], &staff());
    assert_eq!(world.told(&again)[0]["me"], me);

    // an id that could be a word, or is too short to be random, is none
    for odd in ["Administrator", "a3f2", "a3f20b11c9dg", "<b>a3f20b11"] {
        world.send(&again, &json!({ "room": "leave" }));
        world.pass(200);
        let page = world.join_tab("tabs-odd", odd, [7.0, 4.0], &staff());
        assert!(world.told(&page)[0]["tab"].is_null(), "{odd}");
        world.send(&page, &json!({ "room": "leave" }));
    }
}

/// Nobody watches unseen: one in a zone that somebody is told nothing of is told nothing of them, nor hears them. Who may be
/// there is told of each other, and an answer that says so lets one see all.
#[test]
fn who_stands_where_somebody_may_not_know_sees_nothing_of_them() {
    let mut world = World::new();
    let ada = world.join("bay-ada", [1.0, 2.0], &guest());
    let bob = world.join("bay-bob", [3.0, 12.0], &staff());
    let mut inside = staff();
    inside["zones"][2]["sees"] = json!("full");
    let cy = world.join("bay-cy", [3.0, 19.0], &inside);
    let guard = world.join("bay-guard", [4.0, 19.0], &with(inside.clone(), "sees", json!("all")));
    world.say(&ada, "wave", &json!({}));
    world.say(&bob, "wave", &json!({}));
    world.pass(2000);
    let told = world.told(&cy);
    assert_eq!(
        (len(&snap(&told)["at"]), &snap(&told)["more"]),
        (1, &json!(0)),
        "the guard alone: {told:?}"
    );
    assert!(of(&told, "say").is_empty() && !json!(told).to_string().contains("bay-ada"));
    let told = world.told(&guard);
    assert_eq!((len(&snap(&told)["at"]), of(&told, "say").len()), (3, 2));
    // out of there they see each other
    world.stand(&cy, [5.0, 12.0]);
    world.pass(2000);
    assert_eq!(len(&snap(&world.told(&cy))["at"]), 3);
    assert_eq!(len(&snap(&world.told(&bob))["at"]), 2);
}

/// Two of whom one blocked the other in the chat are not told of each other, and one who is not known yet is not told of
/// before that is.
#[test]
fn two_with_a_block_between_them_are_not_told_of_each_other() {
    let mut world = World::new();
    let pair = [("block-ada", "block-bob"), ("block-bob", "block-ada")];
    for (viewer, other) in pair {
        names::put_person_for_test(viewer, other, "Bo", false);
        names::put_apart_for_test(viewer, other, "bo", true);
    }
    let ada = world.join("block-ada", [1.0, 2.0], &guest());
    let bob = world.join("block-bob", [3.0, 4.0], &guest());
    let cy = world.join("block-cy", [5.0, 4.0], &guest());
    world.say(&bob, "wave", &json!({}));
    world.say(
        &bob,
        "wave",
        &json!({ "to": world.member(&ada, |member| member.person.id) }),
    );
    world.pass(400);
    for (page, says) in [(&ada, 0), (&bob, 0), (&cy, 1)] {
        let told = world.told(page);
        assert_eq!((len(&snap(&told)["at"]), &snap(&told)["more"]), (1 + says, &json!(0)));
        assert_eq!(of(&told, "say").len(), says, "{told:?}");
    }
    for (viewer, other) in pair {
        names::put_apart_for_test(viewer, other, "bo", false);
    }
    // taken with the next answer
    world.pass(36_000);
    let users = ["block-ada", "block-bob", "block-cy"].map(Arc::from);
    for page in [&ada, &bob] {
        let mut held = lock(&world.rooms.held);
        let place = held.places.get_mut("test/hall").unwrap();
        place.of_socket(page.slot.id).unwrap().name(users.clone());
        place.changed = true;
    }
    world.pass(400);
    assert_eq!(len(&snap(&world.told(&ada))["at"]), 2);
    assert_eq!(len(&snap(&world.told(&bob))["at"]), 2);
}

/// A name is whatever its owner typed: it is told with nothing that turns the text around it, and not all of a long one; beside
/// it, for who may start a chat, the username, which is theirs alone.
#[test]
fn a_name_is_told_plain_and_short_with_the_username() {
    let mut world = World::new();
    let typed = format!("John Doe \u{202e}eod\u{7} CEO, {}", "A".repeat(90));
    names::put_person_for_test("name-ada", "name-bob", &typed, true);
    names::put_apart_for_test("name-ada", "name-bob", "bob.lin", false);
    names::put_person_for_test("name-bob", "name-ada", "Ada", false);
    names::put_apart_for_test("name-bob", "name-ada", "ada", false);
    let ada = world.join("name-ada", [1.0, 2.0], &guest());
    let _ = world.told(&ada);
    let bob = world.join("name-bob", [3.0, 4.0], &guest());
    let told = world.told(&ada);
    let person = &of(&told, "people")[0]["in"][0];
    let name = person["name"].as_str().unwrap();
    assert!(
        name.starts_with("John Doe eod CEO, AAA") && name.ends_with("A…"),
        "{name}"
    );
    assert_eq!(
        (name.chars().count(), &person["username"]),
        (NAME + 1, &json!("bob.lin"))
    );
    let ada = &world.told(&bob)[0]["people"][0];
    assert_eq!(
        (&ada["name"], &ada["username"]),
        (&json!("Ada"), &Json::Null),
        "whom he may not write to"
    );
}

/// Without `userIds` in the answer nobody's user id is given, and a page of one's own is not somebody else.
#[test]
fn a_user_id_is_only_given_where_the_service_and_the_chat_allow_it() {
    let mut world = World::new();
    names::put_person_for_test("ids-ada", "ids-bob", "Bob", true);
    let ada = world.join("ids-ada", [1.0, 2.0], &with(guest(), "userIds", json!(false)));
    let _bob = world.join("ids-bob", [3.0, 4.0], &guest());
    let _own = world.join("ids-ada", [5.0, 4.0], &guest());
    let told = world.told(&ada);
    let text = json!(told).to_string();
    assert!(text.contains("\"Bob\"") && !text.contains("ids-bob"), "{text}");
    assert_eq!(len(&snap(&told)["at"]), 1);
}

/// One from outside is told of nobody whether they are away, busy or in a call, as the chat tells them of nobody; and whoever is made one is
/// told so no more by the card that is there.
#[test]
fn one_from_outside_is_told_the_status_of_nobody() {
    let mut world = World::new();
    let ada = world.join("out-ada", [1.0, 2.0], &guest());
    let _bob = world.join("out-bob", [3.0, 4.0], &with(guest(), "status", json!("call")));
    let statuses = |world: &World| {
        let mut all: Vec<Json> = Vec::new();
        for frame in world.told(&ada) {
            let people = frame["people"].as_array().or(frame["in"].as_array());
            all.extend(people.into_iter().flatten().map(|one| one["status"].clone()));
        }
        all
    };
    assert_eq!(statuses(&world), [json!("call")]);
    let _own = world.join_tab("out-ada", "a3f20b11c9d8", [5.0, 4.0], &guest());
    world.told(&ada);
    world.pass(35_000);
    while !world.asks.is_empty() {
        let is_ada = &*world.asks[0].user == "out-ada";
        let answer = with(guest(), "status", json!(if is_ada { "busy" } else { "call" }));
        world.answer(Ok(&with(answer, "outside", json!(is_ada))));
    }
    world.pass(400);
    let mut after = statuses(&world);
    after.sort_by_key(Json::to_string);
    assert_eq!(after, [json!("busy"), Json::Null], "her own other tab's alone");
}

/// Of one from outside everybody is told only that they are and the name they chose, or none, whatever else is known of them: also
/// who knows their full name, may write to them and is told by the service who everybody is. They are told so themselves. Of
/// anybody else a chosen name counts for nothing.
#[test]
fn one_from_outside_is_told_by_the_name_they_chose_or_none() {
    let mut world = World::new();
    for other in ["chose-vic", "chose-bob"] {
        names::put_person_for_test("chose-ada", other, "Full Name", true);
        names::put_apart_for_test("chose-ada", other, "a.username", false);
    }
    let ada = world.join("chose-ada", [1.0, 2.0], &with(guest(), "memberIds", json!(true)));
    let bob = with(guest(), "publicName", json!("Somebody else"));
    let bob = world.join("chose-bob", [2.0, 2.0], &bob);
    let told = world.told(&bob);
    let joined = of(&told, "joined")[0];
    assert_eq!((joined.get("outside"), joined.get("name")), (None, None));
    let told = world.told(&ada);
    let his = cards(&told)[0];
    assert_eq!(
        (&his["name"], &his["username"], his.get("outside")),
        (&json!("Full Name"), &json!("a.username"), None)
    );
    let tabs = ["a3f20b11c9d8", "9b7e0b11c9d8"];
    let chosen = visitor(json!(" Vic\u{202e} \u{a0}\u{a0} Lee "));
    let vic = tabs.map(|tab| world.join_tab("chose-vic", tab, [3.0, 4.0], &chosen));
    let ids = [&vic[0], &vic[1]].map(|page| world.member(page, |member| member.person.id));
    let card = |id: u32, name: Json| json!({ "id": id, "name": name, "figure": { "body": "a" }, "status": "available", "outside": true });
    // of those in one frame the order is that of their ids, which are random
    let both = |frames: &[Json], name: &Json| {
        let theirs = cards(frames).into_iter().filter(|card| card["outside"] == true);
        let theirs: Vec<&Json> = theirs.collect();
        theirs.len() == 2 && ids.iter().all(|id| theirs.contains(&&card(*id, name.clone())))
    };
    let told = world.told(&ada);
    assert!(both(&told, &json!("Vic Lee")), "{told:?}");
    // their own other tab is told apart, and is one from outside as well
    let told = world.told(&vic[1]);
    let joined = of(&told, "joined")[0];
    assert_eq!((&joined["outside"], &joined["name"]), (&json!(true), &json!("Vic Lee")));
    let own = cards(&told).into_iter().find(|card| card["own"] == true).unwrap();
    let mut wanted = card(ids[0], Json::Null);
    (wanted["own"], wanted["tab"]) = (json!(true), json!("a3f2"));
    assert_eq!(own, &wanted);
    let _ = world.told(&vic[0]);
    // the next answer has no name: it goes from everybody's page, and they are told so
    world.pass(35_000);
    while !world.asks.is_empty() {
        let is_vic = &*world.asks[0].user == "chose-vic";
        world.answer(Ok(&if is_vic { visitor(Json::Null) } else { guest() }));
    }
    world.pass(400);
    let told = world.told(&ada);
    assert!(both(&told, &Json::Null), "{told:?}");
    let told = world.told(&vic[0]);
    assert_eq!(of(&told, "joined")[0]["name"], Json::Null);
}

/// One from outside is told the name of one of us only where they may write to each other, as who shares a chat, and never the
/// user id, though the service allowed it.
#[test]
fn one_from_outside_is_told_a_name_only_of_whom_they_may_write_to() {
    let mut world = World::new();
    names::put_person_for_test("write-vic", "write-ada", "ada", true);
    names::put_person_for_test("write-vic", "write-bob", "bob", false);
    let _ada = world.join("write-ada", [1.0, 2.0], &guest());
    let _bob = [
        world.join_tab("write-bob", "a3f20b11c9d8", [2.0, 2.0], &guest()),
        world.join_tab("write-bob", "9b7e0b11c9d8", [2.0, 3.0], &guest()),
    ];
    let vic = world.join("write-vic", [3.0, 4.0], &visitor(json!("Vic")));
    let told = world.told(&vic);
    let mut names: Vec<String> = cards(&told)
        .iter()
        .map(|card| format!("{} {} {}", card["name"], card["status"], card["tab"]))
        .collect();
    names.sort();
    assert_eq!(names, [r#""ada" null null"#, "null null null", "null null null"]);
    let text = json!(told).to_string();
    assert!(!text.contains("bob") && !text.contains("write-ada"), "{text}");
}

/// Who stands behind the glass is told of one at the counter and hears their bell, where the answer for that one says so of the
/// zone; that one is told nothing of the zone, of who is in it or of what is said there. Without it neither is told of the other.
#[test]
fn who_may_not_see_a_zone_can_be_seen_from_it() {
    for seen in [true, false] {
        let mut world = World::new();
        let mut answer = visitor(Json::Null);
        answer["zones"][1]["seen"] = json!(seen);
        let vic = world.join("glass-vic", [3.0, 4.0], &answer);
        let bob = world.join("glass-bob", [3.0, 12.0], &staff());
        world.pass(3000);
        let (his, hers) = [&bob, &vic]
            .map(|page| world.member(page, |member| member.person.id))
            .into();
        world.say(&vic, "bell", &json!({}));
        let told = world.told(&bob);
        assert_eq!(cards(&told).len(), usize::from(seen), "{told:?}");
        assert_eq!(of(&told, "say").len(), usize::from(seen), "{told:?}");
        if seen {
            assert_eq!(
                (&cards(&told)[0]["id"], &of(&told, "say")[0]["from"]),
                (&json!(hers), &json!(hers))
            );
        }
        for what in ["bell", "wave"] {
            world.say(&bob, what, &json!({}));
        }
        world.stand(&bob, [4.0, 12.0]);
        world.pass(3000);
        let told = world.told(&vic);
        let joined = of(&told, "joined")[0];
        assert_eq!((&joined["full"], &joined["veiled"]), (&json!(["front"]), &json!([])));
        let text = json!(told).to_string();
        assert!(!text.contains("back") && !text.contains(&his.to_string()), "{text}");
        assert_eq!(
            (told.len(), snap(&told)),
            (1, &Json::Null),
            "nothing but that they joined: {told:?}"
        );
    }
}

/// With `saysOnly` the words of the answer are all that one says and all they are told; with `to` false a word is not said to
/// one person. Without either the eight words need no entry.
#[test]
fn a_whole_list_of_words_is_all_there_is() {
    let mut world = World::new();
    let vic = world.join("list-vic", [3.0, 4.0], &visitor(Json::Null));
    let ada = world.join("list-ada", [1.0, 2.0], &guest());
    let hers = world.member(&ada, |member| member.person.id);
    let his = world.member(&vic, |member| member.person.id);
    let _ = (world.told(&ada), world.told(&vic));
    let heard = |world: &mut World, from: &Page, to: &Page, says: &[(&str, Json)]| {
        for (what, more) in says {
            world.say(from, what, more);
            world.now += Duration::from_secs(1);
        }
        let told = world.told(to);
        let says = of(&told, "say");
        let words = says
            .iter()
            .map(|say| format!("{} {}", say["what"].as_str().unwrap(), say["to"]));
        words.collect::<Vec<String>>()
    };
    let nothing = json!({});
    let said =
        ["point", "follow", "knock", "nod", "three.lamp", "note", "wave", "bell"].map(|what| (what, nothing.clone()));
    assert_eq!(heard(&mut world, &vic, &ada, &said), ["wave null", "bell null"]);
    let directed = [("wave", json!({ "to": hers })), ("bell", json!({ "to": hers }))];
    assert!(heard(&mut world, &vic, &ada, &directed).is_empty());
    // a place that goes with it counts where they may be themselves, and in the back it is said without one
    for (at, told) in [(json!([3, 4]), json!([300, 400])), (json!([3, 11]), Json::Null)] {
        world.now += Duration::from_secs(1);
        world.say(&vic, "wave", &json!({ "at": at }));
        assert_eq!(of(&world.told(&ada), "say")[0]["at"], told);
    }
    // the others may wave to them, and what is not on their list they are not told
    let mut said = said.to_vec();
    said.push(("wave", json!({ "to": his })));
    assert_eq!(
        heard(&mut world, &ada, &vic, &said),
        ["wave null".to_string(), "bell null".to_string(), format!("wave {his}")]
    );
    // a text only where their own list has it
    for (rule, text) in [(json!({}), None), (json!({ "text": true }), Some("here"))] {
        let mut answer = visitor(Json::Null);
        answer["says"]["note"] = rule;
        let page = world.join("list-wes", [4.0, 4.0], &answer);
        world.say(&ada, "note", &json!({ "text": "here" }));
        let told = world.told(&page);
        assert_eq!(of(&told, "say")[0].get("text").and_then(Json::as_str), text);
        world.send(&page, &json!({ "room": "leave" }));
    }
}

/// Where the service says that they know each other, as those in one call do, each is told who everybody is, also one they
/// may not start a chat with or be told the name of, and which of two tabs; what lets a page offer a chat is as elsewhere,
/// and it ends with the answer.
#[test]
fn who_everybody_is_is_told_where_the_service_says_so_and_offers_no_chat() {
    let mut world = World::new();
    names::put_person_for_test("member-ada", "member-bob", "Bob", true);
    names::put_person_for_test("member-ada", "member-eve", "", false);
    let known = with(guest(), "memberIds", json!(true));
    let ada = world.join("member-ada", [1.0, 2.0], &known);
    let _bob = world.join("member-bob", [3.0, 4.0], &guest());
    let _eve = world.join_tab("member-eve", "a3f20b11c9d8", [4.0, 4.0], &guest());
    let _eve_too = world.join_tab("member-eve", "9b7e0b11c9d8", [5.0, 4.0], &guest());
    let told = |world: &World| {
        let mut all: Vec<String> = Vec::new();
        for frame in world.told(&ada) {
            for person in frame["people"]
                .as_array()
                .or(frame["in"].as_array())
                .into_iter()
                .flatten()
            {
                all.push(format!(
                    "{} {} {} {}",
                    person["name"], person["memberId"], person["userId"], person["tab"]
                ));
            }
        }
        all.sort();
        all
    };
    assert_eq!(
        told(&world),
        [
            r#""Bob" "member-bob" "member-bob" null"#,
            r#"null "member-eve" null "9b7e""#,
            r#"null "member-eve" null "a3f2""#,
        ]
    );
    // the answer says so no more: nobody is told by the card that is there still
    world.pass(35_000);
    world.answer_all(&guest());
    world.pass(400);
    let after = told(&world);
    assert_eq!(after.len(), 3, "{after:?}");
    assert!(!after.concat().contains("member-eve"), "{after:?}");
}

/// One who is not shown is sent to nobody and is sent nobody, nor hears what is said; an answer may let somebody see without
/// being shown, and still they are not shown.
#[test]
fn who_is_not_shown_is_not_sent_and_sees_nobody() {
    let mut world = World::new();
    let ada = world.join("shown-ada", [1.0, 2.0], &guest());
    let hidden = with(staff(), "shown", json!(false));
    let bob = world.join("shown-bob", [3.0, 4.0], &hidden);
    let all = world.join("shown-all", [3.0, 5.0], &with(hidden.clone(), "sees", json!("all")));
    world.stand(&ada, [2.0, 2.0]);
    world.stand(&bob, [4.0, 4.0]);
    world.say(&ada, "wave", &json!({}));
    world.say(&bob, "wave", &json!({}));
    world.pass(2000);
    let told = world.told(&bob);
    assert_eq!(
        (told.len(), &told[0]["shown"], &told[0]["people"]),
        (1, &json!(false), &json!([]))
    );
    let told = world.told(&ada);
    assert_eq!((told.len(), &told[0]["room"]), (1, &json!("joined")), "{told:?}");
    let told = world.told(&all);
    assert_eq!(
        (len(&told[0]["people"]), len(&snap(&told)["at"]), of(&told, "say").len()),
        (1, 1, 1),
        "{told:?}"
    );
    // nor is a word that crosses told of or to one who is not shown
    let back = world.join("shown-back", [3.0, 12.0], &hidden);
    world.say(&back, "bell", &json!({}));
    assert!(of(&world.told(&ada), "say").is_empty(), "said by one who is not shown");
    let eve = world.join("shown-eve", [3.0, 6.0], &with(guest(), "shown", json!(false)));
    let dan = world.join("shown-dan", [4.0, 12.0], &staff());
    world.say(&dan, "bell", &json!({}));
    assert_eq!(of(&world.told(&ada), "say").len(), 1);
    assert!(of(&world.told(&eve), "say").is_empty(), "to one who is not shown");
    for page in [&back, &eve, &dan] {
        world.send(page, &json!({ "room": "leave" }));
    }
    world.pass(400);
    let _ = [&ada, &bob, &all].map(|page| world.told(page));
    // shown again: at the next answer, with no new join
    world.pass(35_000);
    world.answer_all(&guest());
    world.pass(400);
    assert_eq!(len(&snap(&world.told(&ada))["at"]), 2);
    let told = world.told(&bob);
    assert_eq!(
        (&told[0]["room"], &told[0]["shown"], len(&told[0]["people"])),
        (&json!("joined"), &json!(true), 2)
    );
}

/// A position is a claim: outside the bounds, in no zone or in one its user may not enter it is not taken, and the last good
/// one stays. One who never had a good one is not there, and sees nobody.
#[test]
fn a_position_that_may_not_be_is_not_taken() {
    let mut world = World::new();
    let ada = world.join("claim-ada", [1.0, 2.0], &guest());
    let bob = world.join("claim-bob", [3.0, 12.0], &guest());
    let _ = world.told(&ada);
    let told = world.told(&bob);
    assert_eq!(
        (told.len(), &told[0]["people"]),
        (1, &json!([])),
        "in the back, where he may not be: {told:?}"
    );
    world.stand(&bob, [3.0, 4.0]);
    world.pass(400);
    assert_eq!(len(&snap(&world.told(&ada))["at"]), 1);
    assert_eq!(len(&snap(&world.told(&bob))["at"]), 1);
    for at in [[3.0, 12.0], [3.0, 10.0], [-1.0, 4.0], [3.0, 21.0], [99.0, 4.0]] {
        world.stand(&bob, at);
        world.pass(400);
        assert!(world.told(&ada).is_empty(), "{at:?}");
    }
    assert_eq!(world.member(&bob, |member| member.person.spot.unwrap().x), 300);
}

/// Of one seen veiled it is told that somebody is there, once a second, and nothing else: no id of a person, name, look or user.
/// Who walks from the front to the back goes, and a mark comes a second later at the earliest; each crossing has a mark of its
/// own. In a zone one sees nothing of nobody is told, not in the count either.
#[test]
fn who_is_seen_veiled_is_a_mark_and_no_person() {
    let mut world = World::new();
    names::put_person_for_test("veil-ada", "veil-bob", "Bob Lin", true);
    let ada = world.join("veil-ada", [1.0, 2.0], &guest());
    let bob = world.join("veil-bob", [3.0, 9.0], &staff());
    let told = world.told(&ada);
    let his = snap(&told)["at"][0][0].clone();
    assert!(his.is_u64());
    let look = |world: &mut World, name: &str| {
        // each turn apart, so that every frame is seen
        let (mut went, mut mark) = (None, None);
        for turn in 0..15 {
            world.pass(200);
            let told = world.told(&ada);
            let text = json!(told).to_string();
            for frame in &told {
                if frame["room"] == "people" && frame["out"] == json!([his]) {
                    went = Some(turn);
                    continue;
                }
                assert!(!frame.to_string().contains(&his.to_string()), "{name}: {frame}");
            }
            assert!(
                !text.contains("Bob") && !text.contains("veil-bob") && !text.contains("body"),
                "{name}: {text}"
            );
            let veiled = &snap(&told)["veiled"];
            if len(veiled) == 1 && mark.is_none() {
                mark = Some((turn, veiled[0].clone()));
            }
        }
        (went, mark)
    };
    let _ = world.told(&bob);
    world.stand(&bob, [3.0, 11.0]);
    let (went, mark) = look(&mut world, "into the back");
    let (at, mark) = mark.expect("a mark");
    assert_eq!(went, Some(0));
    assert!(at >= 5, "a second later: {at}");
    assert_eq!((&mark[1], &mark[2]), (&json!(300), &json!(1100)));
    assert_ne!(mark[0], his);
    assert_eq!(snap(&world.told(&bob)), &Json::Null, "he saw her before and she stands");

    // moving about in the back he keeps the mark, told once a second
    let mut frames = 0;
    for step in 1..=10 {
        world.stand(&bob, [3.0 + f64::from(step) * 0.1, 11.0]);
        world.pass(200);
        let told = world.told(&ada);
        frames += told.len();
        for frame in &told {
            assert_eq!(
                (&frame["veiled"][0][0], &frame["veiled"][0][3]),
                (&mark[0], &json!(1)),
                "{frame}"
            );
        }
    }
    assert_eq!(frames, 2, "two seconds");

    world.stand(&bob, [3.0, 19.0]);
    let (_, gone) = look(&mut world, "into the cellar");
    assert_eq!(gone, None, "nothing is told of a zone she sees nothing of");
    assert_eq!(world.member(&ada, |member| member.near.len() + member.veils.len()), 0);
    world.stand(&bob, [3.0, 11.0]);
    let (_, again) = look(&mut world, "back again");
    let (at, again) = again.expect("a mark");
    assert_ne!(again[0], mark[0], "another crossing, another mark");
    assert!(at >= 5, "a second later, also of one she was not told of: {at}");
    // coming out the mark goes at once, and he is told of a second later at the earliest
    world.stand(&bob, [3.0, 9.0]);
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (told.len(), &snap(&told)["veiled"], &snap(&told)["at"]),
        (1, &json!([]), &json!([]))
    );
    world.pass(800);
    assert!(world.told(&ada).is_empty());
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (&of(&told, "people")[0]["in"][0]["id"], &snap(&told)["at"][0][0]),
        (&his, &his)
    );
}

/// The marks are told on a beat of their own: when one is told says nothing of somebody who moves where the viewer sees
/// nothing.
#[test]
fn when_a_mark_is_told_says_nothing_of_those_one_does_not_see() {
    let steps = |walks: bool| {
        let mut world = World::new();
        let ada = world.join("beat-ada", [1.0, 2.0], &guest());
        let bob = world.join("beat-bob", [3.0, 11.0], &staff());
        let cy = world.join("beat-cy", [3.0, 19.0], &staff());
        let mut turns = 0_u32;
        let mut turn = |world: &mut World| {
            turns += 1;
            if walks {
                world.stand(&cy, [3.0 + f64::from(turns % 7) * 0.5, 19.0]);
            }
            world.pass(200);
        };
        (0..15).for_each(|_| turn(&mut world));
        let mut told_after = Vec::new();
        for step in 0..8_u32 {
            // long enough that all is told, and at another time within the second each time
            (0..13 + step % 4).for_each(|_| turn(&mut world));
            let _ = world.told(&ada);
            world.stand(&bob, [3.0 + f64::from(step + 1) * 0.5, 11.0]);
            let mut after = 0;
            while world.told(&ada).is_empty() {
                turn(&mut world);
                after += 1;
            }
            told_after.push(after);
        }
        told_after
    };
    let still = steps(false);
    assert!(still.iter().any(|turns| *turns != still[0]), "{still:?}");
    assert_eq!(steps(true), still);
}

/// One who came out of the back and is not told of yet, or went there just now, is not given away by a word either; nor is
/// one the viewer sees nothing of by what is said to them.
#[test]
fn a_word_gives_nobody_away() {
    let mut world = World::new();
    let ada = world.join("word-ada", [1.0, 2.0], &guest());
    let bob = world.join("word-bob", [3.0, 9.0], &staff());
    let dee = world.join("word-dee", [4.0, 9.0], &staff());
    let cy = world.join("word-cy", [3.0, 19.0], &staff());
    // the service gives those who work there the cellar too
    let below = |page: &Page, world: &World| world.member(page, |member| member.person.id);
    let (hers, his) = (below(&cy, &world), below(&bob, &world));
    world.pass(1000);
    let _ = world.told(&ada);
    // he crosses and rings, and she is told of it before the turn, with it, and in the second after it
    world.stand(&bob, [3.0, 11.0]);
    world.say(&bob, "bell", &json!({}));
    assert!(of(&world.told(&ada), "say").is_empty(), "before she knows that he went");
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (of(&told, "people")[0]["out"][0].clone(), of(&told, "say").len()),
        (json!(his), 0)
    );
    world.now += Duration::from_millis(600);
    lock(&world.rooms.held).said.clear();
    world.say(&bob, "bell", &json!({}));
    assert!(of(&world.told(&ada), "say").is_empty(), "within the second");
    world.pass(2000);
    lock(&world.rooms.held).said.clear();
    let _ = world.told(&ada);
    world.say(&bob, "bell", &json!({}));
    assert_eq!(of(&world.told(&ada), "say")[0]["from"], Json::Null);
    // out again: his id is told with himself, not before with a word
    world.stand(&bob, [3.0, 9.0]);
    world.say(&bob, "wave", &json!({}));
    world.pass(200);
    world.say(&dee, "wave", &json!({ "to": his }));
    let told = world.told(&ada);
    assert!(!json!(told).to_string().contains(&his.to_string()), "{told:?}");
    // to somebody in the cellar: she hears nothing of it, and what is said to all she does
    let seen = |world: &mut World| {
        lock(&world.rooms.held).places.values_mut().for_each(|place| {
            place.of_socket(dee.slot.id).unwrap().near.insert(hers);
        })
    };
    seen(&mut world);
    world.say(&dee, "note", &json!({ "text": "down there", "to": hers }));
    world.say(&dee, "note", &json!({ "text": "to all" }));
    let told = world.told(&ada);
    let said = of(&told, "say");
    assert_eq!((said.len(), &said[0]["text"]), (1, &json!("to all")), "{told:?}");
}

/// Where somebody is and the zone they are found in are of the same rounded place, so a renewed answer moves nobody over a
/// border they stand at; and a crossing is taken whole or not at all.
#[test]
fn a_zone_goes_with_the_place_it_was_found_for() {
    let mut world = World::new();
    let meet = |back: &str, enters: bool| {
        let mut answer = answer(back, enters);
        answer["zones"][0]["boxes"] = json!([[0, 0, 20, 10]]);
        answer["zones"][1]["boxes"] = json!([[0, 10, 20, 18]]);
        answer
    };
    let ada = world.join("border-ada", [1.0, 2.0], &meet("veiled", false));
    let bob = world.join("border-bob", [3.0, 10.004], &meet("full", true));
    let zone = |world: &World| {
        world.member(&bob, |member| {
            (member.person.zone.to_string(), member.person.spot.unwrap().z)
        })
    };
    let before = zone(&world);
    world.pass(35_000);
    while let Some(ask) = world.asks.first() {
        let answer = match &*ask.user {
            "border-ada" => meet("veiled", false),
            _ => with(meet("full", true), "status", json!("busy")),
        };
        world.answer(Ok(&answer));
    }
    world.pass(400);
    assert_eq!(zone(&world), before);

    world.stand(&bob, [3.0, 9.0]);
    world.pass(1600);
    let _ = world.told(&ada);
    NO_RANDOM.set(true);
    world.stand(&bob, [3.0, 12.0]);
    world.pass(400);
    NO_RANDOM.set(false);
    assert_eq!(zone(&world), ("front".to_string(), 900), "no mark, so no crossing");
    assert!(world.told(&ada).is_empty());
}

/// The marks of several are in an order that is random, not in that in which they came.
#[test]
fn the_order_of_the_veiled_says_nothing() {
    let mut world = World::new();
    let ada = world.join("order-ada", [1.0, 9.0], &guest());
    let others: Vec<Page> = (0..12)
        .map(|at| world.join(&format!("order-{at}"), [1.0 + f64::from(at), 11.0], &staff()))
        .collect();
    world.pass(2000);
    let told = world.told(&ada);
    let marks: Vec<u64> = snap(&told)["veiled"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|one| one[0].as_u64())
        .collect();
    assert_eq!((marks.len(), &snap(&told)["more"]), (others.len(), &json!(0)));
    assert!(marks.is_sorted(), "by the random mark alone: {marks:?}");
}

/// A client that takes nothing for a while gets the newest and no more, with everyone who came and went meanwhile, and its
/// queue is not touched; one who went into the back in that time is a mark only a second after the client was told they went.
#[test]
fn a_slow_client_gets_the_newest_and_its_queue_stays_free() {
    let mut world = World::new();
    let mut ada = world.join("slow-ada", [1.0, 2.0], &guest());
    let bob = world.join("slow-bob", [3.0, 9.0], &staff());
    let his = snap(&world.told(&ada))["at"][0][0].clone();
    for step in 0..50 {
        world.stand(&bob, [3.0 + f64::from(step) * 0.1, 9.0]);
        world.pass(200);
    }
    let cy = world.join("slow-cy", [5.0, 5.0], &guest());
    world.stand(&bob, [3.0, 11.0]);
    world.pass(3000);
    let told = world.told(&ada);
    assert_eq!(told.len(), 2, "who came and went, and where they are: {told:?}");
    assert_eq!((len(&told[0]["in"]), &told[0]["out"]), (1, &json!([his])));
    assert_eq!((len(&told[1]["at"]), &told[1]["veiled"]), (1, &json!([])));
    world.pass(800);
    assert!(world.told(&ada).is_empty());
    world.pass(400);
    assert_eq!(len(&snap(&world.told(&ada))["veiled"]), 1, "with no other change");
    assert!(ada.rx.try_recv().is_err(), "nothing of it is in the queue");
    assert_eq!(ada.slot.tx.capacity(), 4);
    drop(cy);
}

/// So long as the client does not answer that it read what it was sent, it is sent no more positions, so no write of them
/// blocks the socket; it goes on with the newest once it does.
#[test]
fn a_client_that_reads_nothing_is_sent_no_more_positions() {
    let mut world = World::new();
    let ada = world.join("credit-ada", [1.0, 2.0], &guest());
    let bob = world.join("credit-bob", [3.0, 4.0], &guest());
    let (mut bytes, mut ping, mut last) = (0, None, 0);
    for step in 0..2000 {
        world.send(
            &bob,
            &json!({ "room": "at", "at": [f64::from(step) / 200.0, 4.0], "turn": 0, "gait": 1 }),
        );
        world.pass(200);
        if step % 100 == 0 {
            world.send(&ada, &json!({ "room": "at", "at": [1.0, 2.0], "turn": 0, "gait": 0 }));
        }
        world.answer_all(&guest());
        for frame in ada.slot.latest.take(world.now) {
            last = step;
            match frame {
                axum::extract::ws::Message::Text(text) => bytes += text.len(),
                axum::extract::ws::Message::Ping(payload) => ping = Some(payload),
                other => panic!("{other:?}"),
            }
        }
    }
    assert!(bytes < 18 * 1024 && last < 1000, "{bytes} bytes, the last at {last}");
    ada.slot.latest.heard(b"room and something else");
    ada.slot.latest.heard(b"");
    assert!(world.told(&ada).is_empty(), "no answer to a ping of ours");
    ada.slot.latest.heard(&ping.expect("a ping"));
    assert_eq!(snap(&world.told(&ada))["at"][0][1], json!(999), "the newest");
}

/// An answer is asked again before 45 seconds are over. One that fails makes nothing longer: 60 seconds after the last good
/// one was asked the user is out. A refusal puts them out at once.
#[test]
fn a_place_is_left_when_no_good_answer_comes() {
    let mut world = World::new();
    let ada = world.join("lease-ada", [1.0, 2.0], &guest());
    let bob = world.join("lease-bob", [3.0, 4.0], &guest());
    let cy = world.join("lease-cy", [5.0, 4.0], &guest());
    let pages = [&ada, &bob, &cy];
    let _ = pages.map(|page| world.told(page));
    let began = world.now;
    let mut asked_at = HashMap::new();
    while world.now < began + Duration::from_secs(70) {
        world.pass(200);
        if (world.now - began).as_secs().is_multiple_of(20) {
            pages.iter().for_each(|page| world.stand(page, [1.0, 2.0]));
        }
        while let Some(ask) = world.asks.first().cloned() {
            asked_at.entry(ask.user.to_string()).or_insert(world.now - began);
            match &*ask.user {
                "lease-ada" => world.answer(Ok(&guest())),
                "lease-bob" => world.answer(Err("the service is down")),
                _ => world.answer(Ok(&json!({ "admitted": false }))),
            }
        }
        let since = world.now - began;
        assert_eq!(
            world.is_in(&bob),
            since < Duration::from_millis(59_200),
            "{since:?}, of 60 s from its join"
        );
        assert_eq!(world.is_in(&cy), !asked_at.contains_key("lease-cy"), "{since:?}");
    }
    assert_eq!(asked_at.len(), 3);
    assert!(
        asked_at.values().all(|at| *at < Duration::from_secs(44)),
        "{asked_at:?}"
    );
    assert!(world.is_in(&ada));
    assert_eq!(
        (why(&world.told(&bob)), why(&world.told(&cy))),
        (vec!["refused"], vec!["refused"])
    );
}

/// A right that is taken away ends with the answer that lacks it: who stands in the zone is there no more, and what they saw
/// there is gone at once and comes back as marks only.
#[test]
fn a_lost_zone_ends_at_once() {
    let mut world = World::new();
    names::put_person_for_test("lost-ada", "lost-bob", "Bob Lin", true);
    let ada = world.join("lost-ada", [1.0, 11.0], &staff());
    let bob = world.join("lost-bob", [3.0, 12.0], &staff());
    let told = world.told(&ada);
    let his = told[1]["in"][0]["id"].clone();
    let _ = world.told(&bob);
    world.pass(35_000);
    world.answer(Ok(&guest()));
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (&told[0]["room"], &told[0]["full"], &told[0]["people"]),
        (&json!("joined"), &json!(["front"]), &json!([]))
    );
    assert_eq!(told.len(), 1, "{told:?}");
    let told = world.told(&bob);
    assert_eq!(len(&of(&told, "people")[0]["out"]), 1, "she is nowhere she may be");
    world.pass(3000);
    assert!(world.told(&ada).is_empty(), "and so sees nobody");
    world.stand(&ada, [1.0, 9.0]);
    world.pass(1400);
    let text = json!(world.told(&ada)).to_string();
    assert!(text.contains("\"veiled\":[["), "{text}");
    assert!(!text.contains("Bob") && !text.contains(&his.to_string()), "{text}");
}

/// The race of leaving and joining: of several joins only the last one counts, whenever the answers come; one who left, or
/// whose socket closed, meanwhile is not let in; and a closed socket's user is out of the place for the others.
#[test]
fn the_last_join_counts_and_a_closed_socket_is_out() {
    let mut world = World::new();
    let join = |place: &str| json!({ "room": "join", "place": place, "at": [1, 2], "turn": 0, "no": 1 });
    let ada = World::page("race-ada");
    for place in ["test/hall", "test/other", "test/hall"] {
        world.send(&ada, &join(place));
    }
    let first = world.asks[0].clone();
    assert_eq!(world.asks.len(), 1, "one at a time");
    world.answer(Ok(&json!({ "admitted": false })));
    assert!(
        !world.is_in(&ada) && world.told(&ada).is_empty(),
        "an answer to a join before the last one"
    );
    assert_eq!(
        (world.asks.len(), &*world.asks[0].place),
        (1, "test/hall"),
        "then the last one"
    );
    world.answer(Ok(&guest()));
    world.answer_to(first, Ok(&json!({ "admitted": false })));
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!((told.len(), &told[0]["place"]), (1, &json!("test/hall")), "{told:?}");
    assert_eq!(lock(&world.rooms.held).places.len(), 1);

    // to another place: out of the first at once, before the answer
    world.send(&ada, &join("test/other"));
    assert_eq!(why(&world.told(&ada)), ["elsewhere"]);
    world.send(&ada, &json!({ "room": "leave" }));
    world.answer(Ok(&guest()));
    world.pass(200);
    assert!(!world.is_in(&ada) && world.told(&ada).is_empty());

    let ada = world.join("race-ada", [1.0, 2.0], &guest());
    let bob = world.join("race-bob", [3.0, 4.0], &guest());
    let _ = world.told(&ada);
    // his session ended, so the socket's loop did: what it does then
    world.rooms.inbox.put(Word::Leave { socket: bob.slot.id });
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(len(&of(&told, "people")[0]["out"]), 1);
    // and one whose loop ended with a join on its way
    let cy = World::page("race-cy");
    world.send(&cy, &join("test/hall"));
    let Page { slot, rx } = cy;
    drop(rx);
    world.answer(Ok(&guest()));
    assert!(!lock(&world.rooms.held).at.contains_key(&slot.id));
}

/// A crowd of joins asks for one at a time a person, only for what still stands, and holds up nobody who is in a place.
#[test]
fn a_flood_of_joins_holds_up_nobody() {
    let mut world = World::new();
    let join = |place: &str| json!({ "room": "join", "place": place, "at": [1, 2], "turn": 0, "no": 1 });
    let ada = world.join("flood-ada", [1.0, 2.0], &guest());
    world.pass(34_400);
    assert!(world.asks.is_empty());
    let pages: Vec<Page> = (0..12).map(|at| World::page(&format!("flood-{}", at / 2))).collect();
    for _ in 0..20 {
        for page in &pages {
            world.send(page, &join("test/slow"));
        }
    }
    let asked: Vec<String> = world.asks.iter().map(|ask| ask.user.to_string()).collect();
    assert_eq!(
        asked,
        ["flood-0", "flood-1", "flood-2", "flood-3"],
        "four at once, each of another"
    );
    // none of them is answered, and she is asked for as if there were none
    world.pass(1000);
    let hers = world.asks.iter().position(|ask| ask.again).expect("asked again");
    let hers = world.asks.remove(hers);
    assert_eq!(&*hers.user, "flood-ada");
    world.answer_to(hers, Ok(&guest()));
    world.pass(30_000);
    assert!(world.is_in(&ada));
    // of those that wait half left or closed: nobody asks for them
    for (at, page) in pages.iter().enumerate().skip(4) {
        if at % 4 == 0 {
            world.send(page, &json!({ "room": "leave" }));
        } else if at % 4 == 1 {
            world.rooms.inbox.put(Word::Leave { socket: page.slot.id });
        }
    }
    let mut asks = 0;
    while !world.asks.is_empty() {
        asks += 1;
        world.answer(Ok(&json!({ "admitted": false })));
    }
    // each page once, and once more those that joined again while the first of theirs was asked
    assert!(asks <= 4 + 8, "{asks} for {} joins", 20 * pages.len());
}

/// An ask that is lost on its way, whatever took it, keeps nobody out: neither who it was for nor those who wait behind it.
#[test]
fn a_lost_ask_gives_its_place_back() {
    let mut world = World::new();
    let ada = world.join("lost-ada", [1.0, 2.0], &guest());
    let pages: Vec<Page> = (0..6).map(|at| World::page(&format!("lost-{at}"))).collect();
    for page in &pages {
        world.send(
            page,
            &json!({ "room": "join", "place": "test/hall", "at": [1, 2], "turn": 0, "no": 1 }),
        );
    }
    let users = |world: &World| -> Vec<String> { world.asks.iter().map(|ask| ask.user.to_string()).collect() };
    for _ in 0..3 {
        let asked = users(&world);
        assert_eq!(asked.len(), 4);
        world.asks.clear();
        world.pass(200);
        let mut again = users(&world);
        again.sort();
        assert_eq!(again, asked, "asked for anew, before those who wait");
    }
    // one of whom the ask is lost as they leave is asked for no more
    world.asks.retain(|ask| &*ask.user != "lost-0");
    world.send(&pages[0], &json!({ "room": "leave" }));
    world.answer_all(&guest());
    assert!(!world.is_in(&pages[0]) && pages[1..].iter().all(|page| world.is_in(page)));

    // who is there is asked for again as after an answer that was none, and is not put out for it
    let mut lost = 0;
    for _ in 0..60 {
        world.pass(1000);
        [&ada]
            .into_iter()
            .chain(&pages[1..])
            .for_each(|page| world.stand(page, [1.0, 2.0]));
        if lost < 12 {
            lost += world.asks.len();
            world.asks.clear();
        }
        world.answer_all(&guest());
    }
    assert!(lost >= 12 && world.is_in(&ada) && pages[1..].iter().all(|page| world.is_in(page)));
}

/// Who left before their ask was answered, so that the turns ended, and joins again waits behind that ask: the turns begin
/// anew, or nobody would find that it was lost.
#[test]
fn who_waits_behind_a_lost_ask_is_asked_for_after_the_turns_ended() {
    let mut world = World::new();
    let page = World::page("idle-ada");
    let join = json!({ "room": "join", "place": "test/hall", "at": [1, 2], "turn": 0, "no": 1 });
    world.send(&page, &join);
    world.send(&page, &json!({ "room": "leave" }));
    let ended = (0..200).any(|_| {
        world.now += TURN;
        turn(&world.rooms, &world.limits, &world.reach, world.now).idle
    });
    assert!(ended && world.asks.len() == 1);
    page::receive(
        &world.factory,
        &world.rooms.inbox,
        &world.limits,
        &page.slot,
        &join,
        world.now,
    );
    let todo = take_words(&world.rooms, &world.limits, world.now);
    assert!(todo.asks.is_empty() && todo.wakes(), "behind the first ask, with turns");
    world.asks.clear();
    world.turn();
    world.answer_all(&guest());
    assert!(world.is_in(&page));
}

/// What a topic tells comes on a thread that has no runtime, as a request worker: whoever joins meanwhile is asked for all the
/// same.
#[test]
fn a_join_taken_on_a_thread_without_a_runtime_is_answered() {
    let context = ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let _ = factory.request_pool().start(1, 4);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let page = World::page("worker-ada");
    runtime.block_on(async { handle(&factory, &page.slot, "{\"room\":\"leave\"}") });
    let rooms = rooms(&factory);
    let message = json!({ "room": "join", "place": "test/hall" });
    let limits = Limits::of(&factory);
    page::receive(&factory, &rooms.inbox, &limits, &page.slot, &message, Instant::now());
    come(&factory, &rooms);
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        // no provider of the test's answers, which is an answer too
        if !page.slot.latest.take(Instant::now()).is_empty() {
            break;
        }
        assert!(Instant::now() < until, "nobody asked for them");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Names that were asked for and never came are asked for anew, though nobody moves.
#[test]
fn lost_names_are_asked_for_anew() {
    let mut world = World::new();
    let ada = world.join("names-ada", [1.0, 2.0], &guest());
    let _bob = world.join("names-bob", [3.0, 4.0], &guest());
    let mut held = lock(&world.rooms.held);
    let place = held.places.get_mut("test/hall").unwrap();
    let member = place.of_socket(ada.slot.id).unwrap();
    member.names.clear();
    member.naming = Some(world.now);
    drop(held);
    world.pass(4000);
    assert!(world.member(&ada, |member| member.names.is_empty()), "on their way");
    world.pass(1400);
    assert!(world.member(&ada, |member| !member.names.is_empty() && member.naming.is_none()));
}

/// While a turn decides what everyone sees, nothing a page sends waits for it.
#[test]
fn no_frame_waits_for_a_turn() {
    let mut world = World::new();
    let ada = world.join("wait-ada", [1.0, 2.0], &guest());
    let rooms = rooms(&world.factory);
    let turning = lock(&rooms.held);
    let (done, finished) = std::sync::mpsc::channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _entered = runtime.enter();
            for frame in [
                "{\"room\":\"join\",\"place\":\"test/hall\",\"at\":[1,2]}",
                "{\"room\":\"at\",\"at\":[2,2]}",
                "{\"room\":\"say\",\"what\":\"wave\"}",
                "{\"room\":\"leave\"}",
            ] {
                assert!(handle(&world.factory, &ada.slot, frame));
            }
            socket_closed(&world.factory, ada.slot.id);
            done.send(()).unwrap();
        });
        let waited = finished.recv_timeout(Duration::from_secs(10));
        drop(turning);
        assert!(waited.is_ok(), "a socket's task waited for the lock of the places");
    });
}

/// A join that is not taken changes nothing: the page is told so, stays where it was, and is told of who goes there and
/// where the others are as before.
#[test]
fn a_join_that_is_not_taken_changes_nothing() {
    let mut world = World::new();
    let ada = world.join("not-ada", [1.0, 2.0], &guest());
    let bob = world.join("not-bob", [3.0, 9.0], &staff());
    let his = snap(&world.told(&ada))["at"][0][0].clone();
    world.stand(&bob, [3.0, 11.0]);
    world.pass(200);
    let mut limits = world.limits;
    limits.on = false;
    let other = json!({ "room": "join", "place": "test/other", "at": [7, 2], "no": 9 });
    page::receive(
        &world.factory,
        &world.rooms.inbox,
        &limits,
        &ada.slot,
        &other,
        world.now,
    );
    world.take();
    assert!(world.is_in(&ada) && world.asks.is_empty());
    let told = world.told(&ada);
    assert_eq!(
        (&of(&told, "left")[0]["place"], why(&told)),
        (&json!("test/other"), vec!["off"])
    );
    assert_eq!(of(&told, "people")[0]["out"], json!([his]), "{told:?}");
    world.pass(800);
    assert!(
        world.told(&ada).is_empty(),
        "the second she waits is counted from there"
    );
    world.pass(1200);
    assert_eq!(len(&snap(&world.told(&ada))["veiled"]), 1);
    // and where she is in the place she asks for is not taken for where she is in this one
    page::receive(
        &world.factory,
        &world.rooms.inbox,
        &world.limits,
        &ada.slot,
        &other,
        world.now,
    );
    let waits = world.rooms.inbox.take();
    world.turn();
    assert_eq!(
        (waits.len(), world.member(&ada, |member| member.person.spot.unwrap().x)),
        (1, 100)
    );
}

/// What the client was told of somebody counts through a new answer and a new join of the page: who went is no mark, and
/// whose mark went is no person, within the second.
#[test]
fn a_second_between_a_person_and_a_mark_holds_whatever_comes_between() {
    for again in ["answer", "join"] {
        let mut world = World::new();
        let ada = world.join(&format!("between-ada-{again}"), [1.0, 2.0], &guest());
        let bob = world.join(&format!("between-bob-{again}"), [3.0, 9.0], &staff());
        world.pass(1000);
        let _ = world.told(&ada);
        let anew = |world: &mut World| match again {
            "join" => {
                world.send(
                    &ada,
                    &json!({ "room": "join", "place": "test/hall", "at": [1, 2], "no": 8 }),
                );
                world.answer(Ok(&guest()));
            }
            _ => {
                let mut held = lock(&world.rooms.held);
                let place = held.places.get_mut("test/hall").unwrap();
                place.of_socket(ada.slot.id).unwrap().tell_joined("test/hall");
                place.touch();
            }
        };
        let seconds = |world: &mut World, kind: &str| {
            let mut turns = 0;
            loop {
                let told = world.told(&ada);
                if len(&snap(&told)[kind]) == 1 {
                    return turns;
                }
                turns += 1;
                assert!(turns < 20, "{again} {kind}");
                world.pass(200);
            }
        };
        // he went long ago, and she reads it only now
        world.stand(&bob, [3.0, 11.0]);
        world.pass(3000);
        assert_eq!(of(&world.told(&ada), "people").len(), 1);
        anew(&mut world);
        world.pass(200);
        assert!(seconds(&mut world, "veiled") >= 4, "{again}: a mark");
        world.stand(&bob, [3.0, 9.0]);
        world.pass(200);
        assert_eq!(snap(&world.told(&ada))["veiled"], json!([]));
        anew(&mut world);
        world.pass(200);
        assert!(seconds(&mut world, "at") >= 4, "{again}: a person");
    }
}

/// A place, a server and a person each hold so many pages; one more is told so, or takes the place of the person's oldest.
#[test]
fn a_full_place_takes_no_more() {
    let mut world = World::new();
    world.limits.people = 6;
    world.limits.open = 1;
    let tab = |n: usize| format!("a3f20b11c9d{n}");
    let mine: Vec<Page> = (0..5)
        .map(|n| world.join_tab("full-ada", &tab(n), [1.0, 2.0], &guest()))
        .collect();
    assert_eq!(why(&world.told(&mine[0])), ["elsewhere"]);
    assert!(!world.is_in(&mine[0]) && world.is_in(&mine[4]));
    // one of the four is back while its lost connection is there still: that one goes, and no other tab
    let again = world.join_tab("full-ada", &tab(3), [1.0, 2.0], &guest());
    let is_in = [&mine[1], &mine[2], &mine[3], &mine[4], &again].map(|page| world.is_in(page));
    assert_eq!(is_in, [true, true, false, true, true]);
    // and so does one of a tab that was back before another tab came, whose id is a new one
    world.send(&mine[1], &json!({ "room": "leave" }));
    let back = world.join_tab("full-ada", &tab(4), [1.0, 2.0], &guest());
    let ids: Vec<u32> = [&mine[2], &again, &back]
        .map(|page| world.member(page, |member| member.person.id))
        .into();
    let more = world.join_tab("full-ada", &tab(6), [1.0, 2.0], &guest());
    let is_in = [&mine[2], &mine[4], &again, &back, &more].map(|page| world.is_in(page));
    assert_eq!(is_in, [true, false, true, true, true]);
    assert!(!ids.contains(&world.member(&more, |member| member.person.id)));
    let out = world.member(&mine[2], |member| member.person.id);
    let fifth = world.join_tab("full-ada", &tab(7), [1.0, 2.0], &guest());
    assert!(!world.is_in(&mine[2]), "the oldest");
    assert_ne!(world.member(&fifth, |member| member.person.id), out);
    let _others: Vec<Page> = ["full-bob", "full-cy"]
        .map(|user| world.join(user, [1.0, 2.0], &guest()))
        .into();
    let dee = world.join("full-dee", [1.0, 2.0], &guest());
    assert_eq!(why(&world.told(&dee)), ["full"]);
    world.send(&dee, &json!({ "room": "join", "place": "test/other" }));
    world.answer(Ok(&guest()));
    assert_eq!(why(&world.told(&dee)), ["full"]);
}

/// A page that says another tab with each join is nobody new each time: within ten seconds a user has so many ids and no more.
#[test]
fn a_user_has_only_so_many_ids() {
    let mut world = World::new();
    let mut ids = HashSet::new();
    for n in 10..30 {
        let page = world.join_tab("ids-ada", &format!("a3f20b11c9{n}"), [1.0, 2.0], &guest());
        ids.insert(world.member(&page, |member| member.person.id));
        world.send(&page, &json!({ "room": "leave" }));
        world.pass(200);
    }
    assert_eq!(ids.len(), PAGES * 2);
}

/// With the switch off nobody is let in, and those who are in are out at the next turn; one whose page is silent is out too.
#[test]
fn everyone_is_out_when_it_is_switched_off_and_who_is_silent_goes() {
    let mut world = World::new();
    let ada = world.join("off-ada", [1.0, 2.0], &guest());
    let _ = world.told(&ada);
    world.limits.on = false;
    world.pass(200);
    assert_eq!(why(&world.told(&ada)), ["off"]);
    world.send(&ada, &json!({ "room": "join", "place": "test/hall" }));
    assert!(world.asks.is_empty());
    assert_eq!(why(&world.told(&ada)), ["off"]);
    world.limits.on = true;
    let bob = world.join("off-bob", [1.0, 2.0], &guest());
    for _ in 0..91 {
        world.pass(1000);
        world.answer_all(&guest());
    }
    assert_eq!(why(&world.told(&bob)), ["gone"]);
    world.pass(200);
    let idle = |world: &World| turn(&world.rooms, &world.limits, &world.reach, world.now).idle;
    assert!(!idle(&world), "who left just now is kept in mind for some seconds");
    world.pass(10_000);
    assert!(idle(&world), "nobody is anywhere, so the turns end");
    assert!(lock(&world.rooms.held).lately.is_empty());
}

/// A short message goes where the sender's position goes. One that crosses says that it was said and by nobody; what
/// is said to one person is theirs; only the service's own words may have a text, and each has its time.
#[test]
fn a_word_is_told_by_the_zone_it_is_said_in() {
    let mut world = World::new();
    let ada = world.join("say-ada", [1.0, 2.0], &guest());
    let bob = world.join("say-bob", [3.0, 12.0], &staff());
    let cy = world.join("say-cy", [5.0, 12.0], &staff());
    world.pass(2000);
    let mut ids = HashMap::new();
    for (name, page) in [("ada", &ada), ("bob", &bob), ("cy", &cy)] {
        ids.insert(name, world.member(page, |member| member.person.id));
        let _ = world.told(page);
    }
    let heard = |world: &World| {
        [&ada, &bob, &cy].map(|page| {
            let told = world.told(page);
            of(&told, "say").into_iter().cloned().collect::<Vec<Json>>()
        })
    };
    let say = |from: Json, what: &str, to: Json, at: Json| json!({ "room": "say", "place": "test/hall", "from": from, "what": what, "to": to, "at": at });
    let nobody = Json::Null;
    let silence: [Vec<Json>; 3] = Default::default();
    world.say(&bob, "wave", &json!({ "to": ids["cy"] }));
    assert_eq!(
        heard(&world),
        [
            vec![],
            vec![],
            vec![say(json!(ids["bob"]), "wave", json!(ids["cy"]), nobody.clone())]
        ]
    );
    world.say(&bob, "bell", &json!({ "to": ids["cy"], "at": [2.5, 9] }));
    let at = json!([250, 900]);
    assert_eq!(
        heard(&world),
        [
            vec![say(nobody.clone(), "bell", nobody.clone(), at.clone())],
            vec![],
            vec![say(json!(ids["bob"]), "bell", json!(ids["cy"]), at)]
        ]
    );
    world.now += Duration::from_secs(4);
    world.say(&bob, "bell", &json!({}));
    assert_eq!(heard(&world), silence, "not five seconds later");
    world.say(&ada, "note", &json!({ "text": " here\u{7} " }));
    world.say(&ada, "knock", &json!({ "text": "a word" }));
    let [_, his, hers] = heard(&world);
    assert_eq!(
        (his.len(), &his[0]["text"], &his[1].get("text")),
        (2, &json!("here"), &None),
        "{his:?}"
    );
    assert_eq!(his, hers);
    let dee = world.join("say-dee", [6.0, 12.0], &staff());
    world.say(&bob, "note", &json!({ "text": "for you", "to": ids["cy"] }));
    let [_, _, hers] = heard(&world);
    let told = world.told(&dee);
    let beside = of(&told, "say");
    assert_eq!(
        (&hers[0]["text"], beside.len(), beside[0].get("text")),
        (&json!("for you"), 1, None)
    );
    world.now += Duration::from_secs(10);
    // what may not be: a word nobody allowed, to one she is not told of, a place out of bounds, a text too long
    for (what, more) in [
        ("shout", json!({})),
        ("wave", json!({ "to": 1 })),
        ("wave", json!({ "to": ids["bob"] })),
        ("wave", json!({ "at": [99, 1] })),
        ("note", json!({ "text": "x".repeat(81) })),
        ("wave", json!({ "at": "there" })),
    ] {
        world.say(&ada, what, &more);
    }
    assert_eq!(heard(&world), silence);
    world.now += Duration::from_secs(10);
    (0..20).for_each(|_| world.say(&ada, "three.lamp", &json!({})));
    let [_, his, _] = heard(&world);
    assert_eq!(his.len(), 5, "five at once");
}

/// Of a crowd the nearest fifty are told, the others counted.
#[test]
fn of_a_crowd_the_nearest_are_told() {
    let mut world = World::new();
    let ada = world.join("crowd-ada", [0.0, 0.0], &guest());
    let _crowd: Vec<Page> = (1..=60)
        .map(|at| world.join(&format!("crowd-{at}"), [f64::from(at) * 0.3, 0.0], &guest()))
        .collect();
    let _hers = world.join_tab("crowd-ada", "a3f20b11c9d8", [19.0, 0.0], &guest());
    let told = world.told(&ada);
    let snap = snap(&told);
    assert_eq!(
        (len(&snap["at"]), &snap["more"]),
        (NEAREST, &json!(10)),
        "her own other tab is not counted"
    );
    let farthest = snap["at"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|one| one[1].as_i64())
        .max();
    assert_eq!(farthest, Some(1500));
    let people: usize = of(&told, "joined")
        .iter()
        .map(|frame| len(&frame["people"]))
        .sum::<usize>()
        + of(&told, "people")
            .iter()
            .map(|frame| len(&frame["in"]) - len(&frame["out"]))
            .sum::<usize>();
    assert_eq!(people, NEAREST, "and no more are named");
}

/// Ten positions a second are taken, and a frame of a wrong shape changes nothing.
#[test]
fn frames_of_every_wrong_shape_are_not_taken() {
    let mut world = World::new();
    let ada = world.join("wrong-ada", [1.0, 2.0], &guest());
    let bob = world.join("wrong-bob", [3.0, 4.0], &guest());
    let _ = (world.told(&ada), world.told(&bob));
    for message in [
        json!({ "room": "at" }),
        json!({ "room": "at", "at": null }),
        json!({ "room": "at", "at": [1] }),
        json!({ "room": "at", "at": [1, 2, 3] }),
        json!({ "room": "at", "at": ["1", "2"] }),
        json!({ "room": "at", "at": [1e300, 2] }),
        json!({ "room": "at", "at": { "x": 1 } }),
        json!({ "room": "at", "at": [2, 2], "turn": "north" }),
        json!({ "room": "at", "at": [2, 2], "gait": 4 }),
        json!({ "room": "at", "at": [2, 2], "gait": -1 }),
        json!({ "room": "join" }),
        json!({ "room": "join", "place": 7 }),
        json!({ "room": "join", "place": "house" }),
        json!({ "room": "join", "place": "test/" }),
        json!({ "room": "join", "place": "/house" }),
        json!({ "room": "join", "place": "test/a b" }),
        json!({ "room": "join", "place": format!("test/{}", "x".repeat(200)) }),
        json!({ "room": "say" }),
        json!({ "room": "say", "what": 7 }),
        json!({ "room": "say", "what": "wave", "to": "her" }),
        json!({ "room": "dance" }),
        json!({ "room": 7 }),
        json!({ "room": null }),
    ] {
        world.send(&bob, &message);
        assert!(world.is_in(&bob) && world.asks.is_empty(), "{message}");
        world.pass(1000);
        assert!(world.told(&ada).is_empty() && world.told(&bob).is_empty(), "{message}");
    }
    for step in 0..30 {
        world.stand(&bob, [3.0 + f64::from(step) * 0.1, 4.0]);
    }
    world.turn();
    assert_eq!(world.member(&bob, |member| member.person.spot.unwrap().x), 390);

    // as text: one that is too long, and one that is no JSON, are taken for nothing; another family's is not taken
    *lock(&rooms(&world.factory).by_hand) = Some(Vec::new());
    let taken = |text: &str| handle(&world.factory, &bob.slot, text);
    assert!(taken(&format!(
        "{{\"room\":\"join\",\"place\":\"test/hall\",\"no\":1,\"x\":\"{}\"}}",
        "x".repeat(500)
    )));
    assert!(taken("{\"room\":"));
    assert!(lock(&rooms(&world.factory).by_hand).as_ref().unwrap().is_empty());
    assert!(!taken("{\"form\":\"join\"}") && !taken("subscribe:ALL"));
    assert!(taken("{\"room\":\"join\",\"place\":\"test/hall\"}"));
    assert_eq!(lock(&rooms(&world.factory).by_hand).as_ref().unwrap().len(), 1);
}

/// An answer that is not in its form is no answer, and what one leaves out is not allowed.
#[test]
fn an_answer_in_a_wrong_form_is_no_answer() {
    assert_eq!(rights(&json!({})), Ok(None));
    assert_eq!(rights(&with(guest(), "admitted", json!("yes"))), Ok(None));
    for (name, value) in [
        ("bounds", json!([0, 0, 1])),
        ("bounds", json!(["a", 0, 1, 1])),
        ("bounds", Json::Null),
        ("zones", Json::Null),
        ("zones", json!([{ "id": "front" }])),
        ("zones", json!([{ "boxes": [[0, 0, 1, 1]] }])),
        ("zones", json!([{ "id": "front", "boxes": [[0, 0, 1]] }])),
        ("figure", json!({ "body": "x".repeat(2000) })),
        ("says", json!([1])),
    ] {
        assert!(rights(&with(guest(), name, value.clone())).is_err(), "{name} {value}");
    }
    let least = json!({ "admitted": true, "bounds": [0, 0, 9, 9], "zones": [{ "id": "a", "boxes": [[0, 0, 9, 9]] }] });
    let least = rights(&least).unwrap().unwrap();
    assert!(!least.shown && !least.user_ids && !least.member_ids && !least.sees_unshown);
    assert_eq!(
        (least.sees("a"), least.zone_at(1.0, 1.0).unwrap().enters),
        (Sees::Nothing, false)
    );
}

/// What waits goes to the other, as from its process.
fn pass(from: &mut World, to: &mut World, late: bool) -> Vec<Json> {
    let mut bodies: Vec<Json> = from.posts.drain(..).map(|post| post.body).collect();
    if late {
        bodies.reverse();
    }
    for body in &bodies {
        lock(&to.rooms.held).hear(&to.limits, body, to.now);
    }
    bodies
}
fn both(one: &mut World, two: &mut World, turns: usize) {
    for _ in 0..turns {
        one.pass(200);
        two.pass(200);
        pass(one, two, false);
        pass(two, one, false);
    }
}

/// A tab whose connection was lost comes back at another member, where nobody is, while its old socket is there still. It is
/// not told of itself as of another tab of the user, nor of what it said there; and pages that say no tab are as of one.
#[test]
fn a_tab_that_is_back_at_another_member_is_not_told_of_itself() {
    for (tab, place) in [("a3f20b11c9d8", "back-tab"), ("", "back-none")] {
        let (mut one, mut two) = (World::new(), World::new());
        one.reach.own = Some("one".to_string());
        two.reach.own = Some("two".to_string());
        let old = two.join_tab(place, tab, [3.0, 4.0], &guest());
        both(&mut one, &mut two, 2);
        let new = one.join_tab(place, tab, [8.0, 4.0], &guest());
        let _ada = two.join("back-ada", [1.0, 2.0], &guest());
        both(&mut one, &mut two, 20);
        two.say(&old, "wave", &json!({}));
        both(&mut one, &mut two, 6);
        let told = one.told(&new);
        assert_eq!(len(&snap(&told)["at"]), 1, "{told:?}");
        assert!(
            !json!(told).to_string().contains("\"own\"") && of(&told, "say").is_empty(),
            "{told:?}"
        );
    }
}

/// Two members of a cluster tell each other of those in a place both have people in, and of no other place; each decides by
/// its own answers what its pages see, so what is veiled here is veiled wherever it comes from.
#[test]
fn members_of_a_cluster_share_a_place() {
    let (mut one, mut two) = (World::new(), World::new());
    one.reach.own = Some("one".to_string());
    two.reach.own = Some("two".to_string());
    let ada = one.join("cluster-ada", [1.0, 2.0], &guest());
    let bodies = pass(&mut one, &mut two, false);
    assert_eq!(
        bodies.len(),
        1,
        "only where there are people, to one that has none there: {bodies:?}"
    );
    assert!(bodies[0]["places"].is_object() && !bodies[0].to_string().contains("ada"));
    let bob = two.join("cluster-bob", [3.0, 4.0], &staff());
    let hidden = two.join("cluster-hidden", [3.0, 5.0], &with(staff(), "shown", json!(false)));
    let said = json!(two.posts.iter().map(|post| &post.body).collect::<Vec<_>>()).to_string();
    assert!(
        said.contains("cluster-bob") && !said.contains("cluster-hidden"),
        "{said}"
    );
    both(&mut one, &mut two, 4);
    let told = one.told(&ada);
    assert_eq!(
        (len(&told[0]["people"]), &snap(&told)["at"][0][1]),
        (1, &json!(300)),
        "{told:?}"
    );
    let hers = snap(&two.told(&bob))["at"][0][0].clone();
    assert_eq!(hers, json!(one.member(&ada, |member| member.person.id)));

    one.say(&ada, "wave", &json!({}));
    pass(&mut one, &mut two, false);
    assert_eq!(of(&two.told(&bob), "say")[0]["from"], hers);
    let his = two.member(&bob, |member| member.person.id).to_string();
    two.stand(&bob, [3.0, 12.0]);
    both(&mut one, &mut two, 12);
    let told = one.told(&ada);
    assert_eq!(len(&snap(&told)["veiled"]), 0, "she was told only now that he went");
    both(&mut one, &mut two, 6);
    let told = one.told(&ada);
    assert_eq!(len(&snap(&told)["veiled"]), 1);
    assert!(!json!(told).to_string().contains(&his), "{told:?}");
    two.say(&bob, "wave", &json!({}));
    two.say(&bob, "bell", &json!({}));
    pass(&mut two, &mut one, false);
    let told = one.told(&ada);
    assert_eq!((of(&told, "say").len(), &of(&told, "say")[0]["from"]), (1, &Json::Null));

    // a tab whose connection was lost is back at the other member, while its old socket is there still: it is one person
    let tab = "a3f20b11c9d8";
    let old = two.join_tab("cluster-cid", tab, [7.0, 4.0], &guest());
    both(&mut one, &mut two, 4);
    assert_eq!(len(&snap(&one.told(&ada))["at"]), 1, "{tab}");
    let new = one.join_tab("cluster-cid", tab, [8.0, 4.0], &guest());
    both(&mut one, &mut two, 4);
    let told = one.told(&ada);
    let at = snap(&told)["at"].as_array().unwrap();
    assert_eq!((at.len(), &at[0][1]), (1, &json!(800)), "{told:?}");
    two.send(&old, &json!({ "room": "leave" }));
    one.send(&new, &json!({ "room": "leave" }));
    both(&mut one, &mut two, 6);
    let _ = (one.told(&ada), two.told(&bob));

    // of two messages the later counts, whichever comes first
    two.stand(&bob, [4.0, 4.0]);
    for _ in 0..2 {
        both(&mut one, &mut two, 6);
        let _ = one.told(&ada);
    }
    two.stand(&bob, [4.5, 4.0]);
    two.pass(200);
    two.stand(&bob, [5.0, 4.0]);
    two.pass(200);
    pass(&mut two, &mut one, true);
    one.pass(200);
    assert_eq!(snap(&one.told(&ada))["at"][0][1], json!(500));

    // nor does one that comes late, or twice, bring back who is gone
    two.stand(&bob, [6.0, 4.0]);
    two.pass(200);
    let born = lock(&two.rooms.held).places["test/hall"].born;
    let mut late = vec![json!({ "from": "two", "n": born + 1, "places": { "test/hall": born } })];
    late.extend(two.posts.iter().map(|post| post.body.clone()));
    assert!(late.iter().any(|body| len(&body["people"]) == 1), "{late:?}");
    pass(&mut two, &mut one, false);
    one.pass(200);
    let _ = one.told(&ada);

    // the last one there goes, and the other member is told of nobody any more
    two.send(&bob, &json!({ "room": "leave" }));
    two.send(&hidden, &json!({ "room": "leave" }));
    both(&mut one, &mut two, 2);
    let told = one.told(&ada);
    assert_eq!(len(&of(&told, "people")[0]["out"]), 1, "{told:?}");

    // one from outside is one there too, by the name they chose
    let vic = two.join("cluster-vic", [3.0, 4.0], &visitor(json!("Vic")));
    both(&mut one, &mut two, 4);
    let told = one.told(&ada);
    assert_eq!(
        (&cards(&told)[0]["name"], &cards(&told)[0]["outside"]),
        (&json!("Vic"), &json!(true))
    );
    // and one of whom it is not said whether they are is nobody
    two.stand(&vic, [3.5, 4.0]);
    two.pass(200);
    let mut unsaid: Vec<Json> = two
        .posts
        .drain(..)
        .map(|post| post.body)
        .filter(|body| len(&body["people"]) == 1)
        .collect();
    assert_eq!(unsaid.len(), 1);
    unsaid[0]["people"][0].as_object_mut().unwrap().remove("outside");
    lock(&one.rooms.held).hear(&one.limits, &unsaid[0], one.now);
    one.pass(200);
    let told = one.told(&ada);
    assert_eq!(
        (cards(&told).len(), len(&of(&told, "people")[0]["out"])),
        (0, 1),
        "{told:?}"
    );
    two.send(&vic, &json!({ "room": "leave" }));
    both(&mut one, &mut two, 2);
    let _ = one.told(&ada);
    two.posts.clear();
    // it says so once more, and then comes what it said before
    late.insert(0, json!({ "from": "two", "n": cluster::number(), "places": {} }));
    for body in &late {
        lock(&one.rooms.held).hear(&one.limits, body, one.now);
    }
    one.pass(200);
    assert!(one.told(&ada).is_empty(), "he is gone");
    one.stand(&ada, [2.0, 2.0]);
    one.pass(200);
    assert!(one.posts.is_empty(), "nobody is there to be told");
    // back again, he sees her without her moving
    let bob = two.join("cluster-bob", [3.0, 4.0], &staff());
    both(&mut one, &mut two, 4);
    assert_eq!(len(&snap(&two.told(&bob))["at"]), 1);
    // a member that says nothing any more has nobody there
    one.answer_all(&guest());
    let _ = one.told(&ada);
    one.pass(31_000);
    assert_eq!(len(&of(&one.told(&ada), "people")[0]["out"]), 1);
}

/// By hand (`cargo test -p moqui-host --lib -- room::tests::a_crowd --ignored --nocapture`): fifty and two hundred who walk in
/// one place, ten positions a second each; what a minute of it takes of a processor, how long a turn is, and the bytes sent. The
/// numbers are in docs/tools/Comms.md.
#[test]
#[ignore = "a measurement: people walking for a minute"]
fn a_crowd_that_walks_in_one_place() {
    walk(50);
    walk(200);
}

fn walk(people: i32) {
    let mut world = World::new();
    let pages: Vec<Page> = (0..people)
        .map(|at| {
            let page = World::page(&format!("walk-{at}"));
            let at = [f64::from(at % 60) * 0.3, 1.0];
            world.send(
                &page,
                &json!({ "room": "join", "place": "test/hall", "at": at, "no": 1 }),
            );
            world.answer(Ok(&guest()));
            page
        })
        .collect();
    world.pass(400);
    for page in &pages {
        let _ = page.slot.latest.take(world.now);
    }
    let (mut bytes, mut frames, mut turns) = (0, 0, Vec::new());
    let began = Instant::now();
    for step in 0..300_i32 {
        for _ in 0..2 {
            world.now += TURN / 2;
            for (at, page) in (0_i32..).zip(&pages) {
                let x = f64::from((step + at) % 100) * 0.2;
                let text = json!({ "room": "at", "at": [x, 1.0 + f64::from(at % 8)], "turn": step % 360, "gait": 1 })
                    .to_string();
                let message = serde_json::from_str(&text).unwrap();
                world.send(page, &message);
            }
        }
        let turn = Instant::now();
        world.turn();
        turns.push(turn.elapsed());
        world.answer_all(&guest());
        for page in &pages {
            for frame in page.slot.latest.take(world.now) {
                match frame {
                    axum::extract::ws::Message::Text(text) => {
                        bytes += text.len();
                        frames += 1;
                    }
                    axum::extract::ws::Message::Ping(payload) => page.slot.latest.heard(&payload),
                    _ => {}
                }
            }
        }
    }
    let took = began.elapsed().as_secs_f64();
    let kilobytes = f64::from(u32::try_from(bytes).unwrap()) / 60.0 / 1000.0;
    turns.sort_unstable();
    println!(
        "{people} walk for 60 s: {took:.2} s of one processor ({:.1}%), a turn {:.1} ms and {:.1} ms at most, {kilobytes:.0} kB/s \
         in all, {:.1} kB/s and {:.1} frames/s a page",
        took / 60.0 * 100.0,
        turns[turns.len() / 2].as_secs_f64() * 1000.0,
        turns[turns.len() - 1].as_secs_f64() * 1000.0,
        kilobytes / f64::from(people),
        f64::from(frames) / 60.0 / f64::from(people),
    );
}
