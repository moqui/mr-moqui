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

fn with(mut answer: Json, name: &str, value: Json) -> Json {
    answer[name] = value;
    answer
}

fn rights(answer: &Json) -> Result<Option<Rights>, String> {
    let Value::Map(map) = moqui_lib::json::from_json(answer) else {
        panic!("{answer}")
    };
    Rights::of(&map.into_iter().collect())
}

struct World {
    factory: Arc<ExecutionContextFactory>,
    rooms: Rooms,
    limits: Limits,
    reach: cluster::Reach,
    now: Instant,
    asks: Vec<Ask>,
    posts: Vec<cluster::Post>,
}

struct Page {
    slot: Arc<Slot>,
    rx: tokio::sync::mpsc::Receiver<super::super::Push>,
}

impl World {
    fn new() -> Self {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let limits = Limits::of(&factory);
        Self {
            factory,
            rooms: Rooms::default(),
            limits,
            reach: cluster::Reach::default(),
            now: Instant::now(),
            asks: Vec::new(),
            posts: Vec::new(),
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
        });
        Page { slot, rx }
    }

    fn send(&mut self, page: &Page, message: &Json) {
        let todo = take_message(&self.factory, &self.rooms, &self.limits, &page.slot, message, self.now);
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
    }

    /// The service answers the oldest ask.
    fn answer(&mut self, right: Result<&Json, &str>) {
        let ask = self.asks.remove(0);
        let right = right.map_err(str::to_string).and_then(rights);
        lock(&self.rooms.held).answered(&self.limits, &ask, self.now, right, self.now);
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
        let page = Self::page(user);
        self.send(
            &page,
            &json!({ "room": "join", "place": "test/hall", "at": at, "turn": 0, "no": 7 }),
        );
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
        let frames = page.slot.latest.take(self.now).into_iter();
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
            "shown": true, "people": [] })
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
    // another visit is another id
    let bob = world.join("two-bob", [3.0, 4.0], &guest());
    assert_ne!(&world.told(&bob)[0]["me"], his);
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
    for _ in 0..world.asks.len() {
        world.answer(Ok(&guest()));
    }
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
    for step in 0..10 {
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
    world.stand(&bob, [3.0, 9.0]);
    world.pass(200);
    let told = world.told(&ada);
    assert_eq!(
        (&of(&told, "people")[0]["in"][0]["id"], &snap(&told)["veiled"]),
        (&his, &json!([]))
    );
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
        for _ in 0..world.asks.len() {
            world.answer(Ok(&guest()));
        }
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
    let first = world.asks.remove(0);
    world.answer(Ok(&json!({ "admitted": false })));
    assert!(
        !world.is_in(&ada) && world.told(&ada).is_empty(),
        "an answer to a join before the last one"
    );
    world.answer(Ok(&guest()));
    world.asks.push(first);
    world.answer(Ok(&json!({ "admitted": false })));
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
    lock(&world.rooms.held).leave(bob.slot.id, None);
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

/// A place, a server and a person each hold so many pages; one more is told so, or takes the place of the person's oldest.
#[test]
fn a_full_place_takes_no_more() {
    let mut world = World::new();
    world.limits.people = 6;
    world.limits.open = 1;
    let mine: Vec<Page> = (0..5).map(|_| world.join("full-ada", [1.0, 2.0], &guest())).collect();
    assert_eq!(why(&world.told(&mine[0])), ["elsewhere"]);
    assert!(!world.is_in(&mine[0]) && world.is_in(&mine[4]));
    let _others: Vec<Page> = ["full-bob", "full-cy"]
        .map(|user| world.join(user, [1.0, 2.0], &guest()))
        .into();
    let dee = world.join("full-dee", [1.0, 2.0], &guest());
    assert_eq!(why(&world.told(&dee)), ["full"]);
    world.send(&dee, &json!({ "room": "join", "place": "test/other" }));
    world.answer(Ok(&guest()));
    assert_eq!(why(&world.told(&dee)), ["full"]);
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
        for _ in 0..world.asks.len() {
            world.answer(Ok(&guest()));
        }
    }
    assert_eq!(why(&world.told(&bob)), ["gone"]);
    world.pass(200);
    assert!(!lock(&world.rooms.held).running, "nobody is anywhere, so the turns end");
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
    let told = world.told(&ada);
    let snap = snap(&told);
    assert_eq!((len(&snap["at"]), &snap["more"]), (NEAREST, &json!(10)));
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
    assert!(!least.shown && !least.user_ids && !least.sees_unshown);
    assert_eq!(
        (least.sees("a"), least.zone_at(1.0, 1.0).unwrap().enters),
        (Sees::Nothing, false)
    );
}

/// Two members of a cluster tell each other of those in a place both have people in, and of no other place; each decides by
/// its own answers what its pages see, so what is veiled here is veiled wherever it comes from.
#[test]
fn members_of_a_cluster_share_a_place() {
    let (mut one, mut two) = (World::new(), World::new());
    one.reach.own = Some("one".to_string());
    two.reach.own = Some("two".to_string());
    // what waits goes to the other, as from its process
    let pass = |from: &mut World, to: &mut World, late: bool| {
        let mut bodies: Vec<Json> = from.posts.drain(..).map(|post| post.body).collect();
        if late {
            bodies.reverse();
        }
        for body in &bodies {
            lock(&to.rooms.held).hear(&to.limits, body, to.now);
        }
        bodies
    };
    let both = |one: &mut World, two: &mut World, turns: usize| {
        for _ in 0..turns {
            one.pass(200);
            two.pass(200);
            pass(one, two, false);
            pass(two, one, false);
        }
    };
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
    both(&mut one, &mut two, 3);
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

    // of two messages the later counts, whichever comes first
    two.stand(&bob, [4.0, 4.0]);
    two.pass(200);
    two.stand(&bob, [5.0, 4.0]);
    two.pass(200);
    pass(&mut two, &mut one, true);
    one.pass(200);
    assert_eq!(snap(&one.told(&ada))["at"][0][1], json!(500));

    // the last one there goes, and the other member is told of nobody any more
    two.send(&bob, &json!({ "room": "leave" }));
    two.send(&hidden, &json!({ "room": "leave" }));
    both(&mut one, &mut two, 2);
    let told = one.told(&ada);
    assert_eq!(len(&of(&told, "people")[0]["out"]), 1, "{told:?}");
    one.stand(&ada, [2.0, 2.0]);
    one.pass(200);
    assert!(one.posts.is_empty(), "nobody is there to be told");
    // back again, he sees her without her moving
    let bob = two.join("cluster-bob", [3.0, 4.0], &staff());
    both(&mut one, &mut two, 3);
    assert_eq!(len(&snap(&two.told(&bob))["at"]), 1);
    // a member that says nothing any more has nobody there
    for _ in 0..one.asks.len() {
        one.answer(Ok(&guest()));
    }
    let _ = one.told(&ada);
    one.pass(31_000);
    assert_eq!(len(&of(&one.told(&ada), "people")[0]["out"]), 1);
}

/// By hand (`cargo test -p moqui-host --lib -- room::tests::fifty --ignored --nocapture`): fifty who walk in one place, ten
/// positions a second each; what a minute of it takes of a processor, and the bytes sent. The numbers are in
/// docs/tools/Comms.md.
#[test]
#[ignore = "a measurement: fifty people walking for a minute"]
fn fifty_who_walk_in_one_place() {
    let mut world = World::new();
    let pages: Vec<Page> = (0..50)
        .map(|at| world.join(&format!("walk-{at}"), [f64::from(at) * 0.3, 1.0], &guest()))
        .collect();
    for page in &pages {
        let _ = page.slot.latest.take(world.now);
    }
    let (mut bytes, mut frames) = (0, 0);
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
        world.turn();
        for _ in 0..world.asks.len() {
            world.answer(Ok(&guest()));
        }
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
    println!(
        "fifty walk for 60 s: {took:.2} s of one processor ({:.1}%), {:.0} kB/s in all, {:.1} kB/s and {:.1} frames/s a page",
        took / 60.0 * 100.0,
        f64::from(u32::try_from(bytes).unwrap()) / 60.0 / 1000.0,
        f64::from(u32::try_from(bytes).unwrap()) / 60.0 / 1000.0 / 50.0,
        f64::from(frames) / 60.0 / 50.0,
    );
}
