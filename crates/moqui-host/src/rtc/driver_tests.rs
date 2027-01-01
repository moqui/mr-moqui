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

//! The driver's follow and stage rules and ICE-TCP told later, on a driver with no media socket: every leg's socket is
//! on this node, and what each would be sent is kept here ([`sent`]) instead of going to a socket, as is what goes to
//! another node ([`sent_node`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_rtc::{LegKey, Proto, Sfu, SfuConfig};
use serde_json::{json, Value as Json};

use super::{Driver, LegRoute, RelayBucket, RoomNotices, Route};
use crate::rtc::media::Media;
use crate::rtc::place_voices::{Frame, OfCalls, PlaceVoices, State, Told};
use crate::rtc::Command;

thread_local! {
    static SENT: RefCell<Vec<(u64, Json)>> = const { RefCell::new(Vec::new()) };
    static SENT_NODES: RefCell<Vec<(String, Json)>> = const { RefCell::new(Vec::new()) };
}

/// What the driver sends a socket on this node, kept for the test running on this thread.
pub(super) fn sent(socket: u64, frame: &Json) {
    SENT.with(|s| s.borrow_mut().push((socket, frame.clone())));
}

fn take_sent() -> Vec<(u64, Json)> {
    SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// What the driver sends another node, kept as [`sent`] keeps a socket's.
pub(super) fn sent_node(node: &str, body: &Json) {
    SENT_NODES.with(|s| s.borrow_mut().push((node.to_string(), body.clone())));
}

fn take_sent_nodes() -> Vec<(String, Json)> {
    SENT_NODES.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

const ROOM: &str = "follow-room";
const OWN: &str = "node-1";

fn driver(factory: &Arc<ExecutionContextFactory>) -> Driver<'_> {
    Driver {
        factory,
        own: OWN.to_string(),
        sfu: Sfu::new(SfuConfig::default()),
        routes: HashMap::new(),
        tcp: None,
        revoke: None,
        media: Media::default(),
        notices: RoomNotices::default(),
        connected: HashMap::new(),
        said: HashMap::new(),
        stages: HashMap::new(),
        follows: HashMap::new(),
        presenter_guests: std::collections::HashSet::new(),
        ink: HashMap::new(),
        origins: HashMap::new(),
        pairing_legs: 0,
        voices: Arc::new(silent_voices()),
        of_calls: OfCalls::default(),
    }
}

/// The voices of places, of which none is there.
fn silent_voices() -> PlaceVoices {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let public = socket.local_addr().unwrap();
    PlaceVoices::new(socket, public, Box::new(|_| true), Arc::default())
}

/// The socket id of each leg: its index, from 1.
fn route(socket: u64) -> Route {
    Route {
        node: OWN.to_string(),
        socket_id: socket,
    }
}

fn add_leg(d: &mut Driver<'_>, leg: &str, socket: u64, member_screen: bool, guest: bool) {
    let now = Instant::now();
    d.routes.insert(
        LegKey::new(ROOM, leg),
        LegRoute {
            host: false,
            guest,
            member_screen,
            generation: 1,
            route: route(socket),
            relayed: RelayBucket::new(now),
            direct: true,
            peer: RelayBucket::for_peer(now),
            noted: false,
        },
    );
}

fn follow_stage(revision: u64, leg: &str) -> Json {
    json!({"rtc":"stage","revision":revision,"stage":{"kind":"follow","callLegId":leg,"followEpoch":7,"requests":[]}})
}

fn navigate(sequence: u64) -> Json {
    json!({"rtc":"follow","action":"navigate","path":"/qapps/BasicComms/Home","params":{},"sequence":sequence})
}

fn to(sent: &[(u64, Json)], socket: u64, rtc: &str) -> Vec<Json> {
    sent.iter()
        .filter(|(s, f)| *s == socket && f["rtc"] == rtc)
        .map(|(_, f)| f.clone())
        .collect()
}

/// Only the page whose screen is shared is asked for a picture of it, and every leg, a guest's too, is told of one taken.
#[test]
fn a_picture_is_asked_of_the_sharers_page_and_told_to_every_leg() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    for (leg, socket, guest) in [("P", 1, false), ("M", 2, false), ("G", 3, true)] {
        add_leg(&mut d, leg, socket, !guest, guest);
    }
    let gets = |action: &str| -> Vec<u64> {
        d.to_room(ROOM, None, json!({"rtc":"assistLook","action":action,"leg":"P"}));
        let mut sockets: Vec<u64> = take_sent().into_iter().map(|(socket, _)| socket).collect();
        sockets.sort_unstable();
        sockets
    };
    assert_eq!(gets("ask"), [1]);
    assert_eq!(gets("looked"), [1, 2, 3]);
}

/// The presenter's screen goes to the other member pages only; anyone else's navigate is refused, a guest's page
/// may not even catch up, and a presenter past its frame budget gets its own code.
#[test]
fn only_the_presenter_navigates_and_only_member_pages_get_it() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "P", 1, true, false);
    add_leg(&mut d, "M", 2, true, false);
    add_leg(&mut d, "G", 3, false, true);
    d.stage(ROOM, &follow_stage(2, "P"));
    take_sent();

    d.frame(route(1), ROOM, "P", 1, "", &navigate(1));
    let sent = take_sent();
    let followed = to(&sent, 2, "follow");
    assert_eq!(followed.len(), 1, "the member page follows");
    assert_eq!(followed[0]["from"], "P");
    assert_eq!(followed[0]["followEpoch"], 7);
    assert!(
        to(&sent, 3, "follow").is_empty(),
        "a guest's page gets no screen location"
    );
    assert!(to(&sent, 1, "follow").is_empty(), "nor the presenter itself");

    d.frame(route(2), ROOM, "M", 1, "", &navigate(2));
    let sent = take_sent();
    let refused = to(&sent, 2, "error");
    assert_eq!(refused.len(), 1);
    assert_eq!(
        (refused[0]["code"].as_str(), refused[0]["follow"].as_bool()),
        (Some("notAllowed"), Some(true))
    );
    assert!(
        to(&sent, 1, "follow").is_empty(),
        "a member who does not present moves no one"
    );

    d.frame(route(3), ROOM, "G", 1, "", &json!({"rtc":"follow","action":"catchUp"}));
    assert_eq!(to(&take_sent(), 3, "error")[0]["code"], "notAllowed");

    let mut codes = Vec::new();
    for sequence in 3..80 {
        d.frame(route(1), ROOM, "P", 1, "", &navigate(sequence));
        codes.extend(to(&take_sent(), 1, "error").into_iter().map(|f| f["code"].clone()));
    }
    assert_eq!(
        codes.first(),
        Some(&json!("followRate")),
        "the frame budget has its own code"
    );

    d.stage(
        ROOM,
        &json!({"rtc":"stage","revision":3,"stage":{"kind":null,"callLegId":null,"requests":[]}}),
    );
    take_sent();
    add_leg(&mut d, "P", 1, true, false);
    d.frame(route(1), ROOM, "P", 1, "", &navigate(100));
    assert_eq!(to(&take_sent(), 1, "error")[0]["code"], "stageUnavailable");
}

/// A leg that joins with a stage newer than the room's gets it once, with the rest of the room.
#[test]
fn a_joining_leg_gets_the_stage_once() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "A", 1, true, false);
    d.stage(ROOM, &follow_stage(2, "A"));
    take_sent();
    let join = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false,
        "boundStage":follow_stage(3, "A")});
    d.frame(route(2), ROOM, "B", 1, "", &join);
    let sent = take_sent();
    assert_eq!(to(&sent, 2, "stage").len(), 1, "the joiner's stage, once");
    assert_eq!(to(&sent, 1, "stage").len(), 1, "the room hears the newer stage");
    // the same stage again is not news: the joiner still gets it, once
    let again = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false,
        "boundStage":follow_stage(3, "A")});
    d.frame(route(3), ROOM, "C", 1, "", &again);
    let sent = take_sent();
    assert_eq!(to(&sent, 3, "stage").len(), 1);
    assert!(to(&sent, 1, "stage").is_empty());
}

/// A leg that joins after another's media connected is told of it, on this node and, on a leg node, by the call's
/// media node's answer; a leg that left is not told of.
#[test]
fn a_leg_that_joins_later_is_told_who_is_connected() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "A", 1, true, false);
    add_leg(&mut d, "L", 9, true, false);
    d.event(moqui_rtc::SfuEvent::Connected {
        key: LegKey::new(ROOM, "A"),
        generation: 1,
    });
    d.command(Command::CloseLeg {
        room: ROOM.to_string(),
        leg: "L".to_string(),
    });
    take_sent();
    let join = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false});
    d.frame(route(2), ROOM, "B", 1, "", &join);
    let told = to(&take_sent(), 2, "participant");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(
        (&told[0]["callLegId"], &told[0]["connected"], &told[0]["to"]),
        (&json!("A"), &json!(true), &json!("B"))
    );

    // on a leg node, the media node answers with the legs connected there (C, on another leg node), and the joiner
    // hears of each it was not told of yet
    d.command(Command::RoomFrame {
        room: ROOM.to_string(),
        from: "node-0".to_string(),
        except: None,
        frame: json!({"rtc":"participantState","leg":"B","connected":["A","B","C"]}),
        notice: None,
    });
    let mut told: Vec<Json> = to(&take_sent(), 2, "participant")
        .into_iter()
        .map(|f| f["callLegId"].clone())
        .collect();
    told.sort_by_key(ToString::to_string);
    assert_eq!(told, [json!("A"), json!("C")], "not its own leg");
    // and a later joiner here is told of C too, with no answer needed
    d.frame(route(3), ROOM, "D", 1, "", &join);
    assert_eq!(to(&take_sent(), 3, "participant").len(), 3, "A, B and C");
}

/// Connects the media of `leg`, on this node.
fn connect(d: &mut Driver<'_>, leg: &str) {
    d.event(moqui_rtc::SfuEvent::Connected {
        key: LegKey::new(ROOM, leg),
        generation: 1,
    });
}

/// The hands a socket was told of: whose (its own as `me`), and the number, or `None` for one that went down.
fn hands(sent: &[(u64, Json)], socket: u64) -> Vec<(String, Option<u64>)> {
    to(sent, socket, "hand")
        .iter()
        .map(|f| {
            assert_eq!(f["raised"] == true, f["handOrder"].is_u64(), "{f}");
            (f["from"].as_str().unwrap_or("me").to_string(), f["handOrder"].as_u64())
        })
        .collect()
}

fn hand(d: &mut Driver<'_>, leg: &str, socket: u64, raised: bool) -> Vec<(u64, Json)> {
    take_sent();
    d.frame(route(socket), ROOM, leg, 1, "", &json!({"rtc":"hand","raised":raised}));
    take_sent()
}

/// A leg that joins later is told who is muted and whose hand is up, with the number everyone has; of one that left the
/// call nothing, and of one whose connection is gone only once it is back.
#[test]
fn a_leg_that_joins_later_is_told_who_is_muted_and_whose_hand_is_up() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    for (leg, socket) in [("A", 1), ("B", 2), ("L", 9)] {
        add_leg(&mut d, leg, socket, true, false);
        d.routes.get_mut(&LegKey::new(ROOM, leg)).expect("the leg").direct = false;
        connect(&mut d, leg);
        d.routes.get_mut(&LegKey::new(ROOM, leg)).expect("the leg").direct = true;
    }
    d.frame(
        route(1),
        ROOM,
        "A",
        1,
        "",
        &json!({"rtc":"mute","audioMuted":true,"cameraOff":true}),
    );
    hand(&mut d, "L", 9, true);
    hand(&mut d, "B", 2, true);
    let join = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false});
    let mut joiner = 10;
    let mut told = |d: &mut Driver<'_>| {
        joiner += 1;
        take_sent();
        d.frame(route(joiner), ROOM, &format!("J{joiner}"), 1, "", &join);
        let sent = take_sent();
        let muted: Vec<Json> = to(&sent, joiner, "mute").iter().map(|f| f["from"].clone()).collect();
        let mut hands = hands(&sent, joiner);
        hands.sort();
        hands.dedup();
        (muted.first().cloned(), hands)
    };
    let up = |leg: &str, order: u64| (leg.to_string(), Some(order));
    assert_eq!(told(&mut d), (Some(json!("A")), vec![up("B", 2), up("L", 1)]));

    d.command(Command::CloseLeg {
        room: ROOM.to_string(),
        leg: "L".to_string(),
    });
    assert_eq!(told(&mut d).1, [up("B", 2)], "who left has no hand up");

    // B's connection is lost, and comes back: everyone hears its hand again, as their pages forgot it
    d.routes.get_mut(&LegKey::new(ROOM, "B")).expect("the leg").direct = false;
    d.event(moqui_rtc::SfuEvent::Disconnected {
        key: LegKey::new(ROOM, "B"),
        generation: 1,
    });
    assert!(told(&mut d).1.is_empty(), "nothing of a leg no page shows");
    take_sent();
    connect(&mut d, "B");
    assert_eq!(hands(&take_sent(), 1), [up("B", 2)]);

    d.command(Command::CloseRoom { room: ROOM.to_string() });
    assert!(d.said.is_empty());
}

/// The hands are numbered in the order they went up: the same on every page and on the raiser's own, the same while a
/// hand stays up, and never given again.
#[test]
fn hands_are_numbered_in_the_order_they_went_up() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    for (leg, socket) in [("A", 1), ("B", 2), ("C", 3)] {
        add_leg(&mut d, leg, socket, true, false);
    }
    let up = |leg: &str, order: u64| vec![(leg.to_string(), Some(order))];
    for (leg, socket, order) in [("B", 2, 1), ("A", 1, 2), ("B", 2, 1)] {
        let sent = hand(&mut d, leg, socket, true);
        for page in 1..=3 {
            let from = if page == socket { "me" } else { leg };
            assert_eq!(hands(&sent, page), up(from, order), "{leg} on page {page}");
        }
    }
    let sent = hand(&mut d, "B", 2, false);
    assert_eq!(hands(&sent, 3), [("B".to_string(), None)]);
    assert_eq!(hands(&sent, 2), [("me".to_string(), None)]);
    assert_eq!(
        hands(&hand(&mut d, "B", 2, true), 3),
        up("B", 3),
        "last in the order now"
    );
}

/// A leg node numbers no hand: it asks the call's media node, tells its legs what that node answers, and learns the
/// hands up there with the legs connected. The call's node numbers it and answers the leg node too.
#[test]
fn a_leg_node_has_the_calls_media_node_number_its_hands() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    d.origins.insert(ROOM.to_string(), "node-0".to_string());
    add_leg(&mut d, "A", 1, true, false);
    add_leg(&mut d, "B", 2, true, false);
    take_sent_nodes();
    let sent = hand(&mut d, "A", 1, true);
    assert!(hands(&sent, 1).is_empty() && hands(&sent, 2).is_empty(), "{sent:?}");
    let asked = take_sent_nodes();
    assert_eq!(asked.len(), 1, "{asked:?}");
    let (node, body) = &asked[0];
    assert_eq!((node.as_str(), &body["frame"]["from"]), ("node-0", &json!("A")));

    let from_origin = |frame: Json| Command::RoomFrame {
        room: ROOM.to_string(),
        from: "node-0".to_string(),
        except: None,
        frame,
        notice: None,
    };
    // the call's node takes the ask and numbers it, after one of its own
    let mut origin = driver(ctx.factory());
    add_leg(&mut origin, "O", 7, true, false);
    hand(&mut origin, "O", 7, true);
    origin.command(Command::RoomFrame {
        room: ROOM.to_string(),
        from: OWN.to_string(),
        except: None,
        frame: body["frame"].clone(),
        notice: None,
    });
    let numbered = to(&take_sent(), 7, "hand").pop().expect("told at the call's node");
    assert_eq!(numbered["handOrder"], 2);

    d.command(from_origin(
        json!({"rtc":"hand","from":"A","callLegId":"A","raised":true,"handOrder":2}),
    ));
    let sent = take_sent();
    assert_eq!(hands(&sent, 1), [("me".to_string(), Some(2))]);
    assert_eq!(hands(&sent, 2), [("A".to_string(), Some(2))]);

    d.command(from_origin(
        json!({"rtc":"participantState","leg":"B","connected":["O"],"said":[
            {"rtc":"hand","from":"O","callLegId":"O","raised":true,"handOrder":1},
            {"rtc":"mute","from":"O","callLegId":"O","audioMuted":true,"cameraOff":false}]}),
    ));
    let sent = take_sent();
    assert!(hands(&sent, 2).contains(&("O".to_string(), Some(1))), "{sent:?}");
    assert_eq!(to(&sent, 2, "mute")[0]["from"], "O");
}

/// Assist is on the call's media node: a leg node sends it the picture its leg's page was asked for, and nobody else in the
/// call gets one.
#[test]
fn a_picture_for_assist_goes_to_the_calls_media_node_alone() {
    let ctx = ExecutionContextFactory::test_context();
    let picture = json!({"rtc":"assistPicture","what":"camera","jpeg":"/9j/","more":"x"});
    let mut d = driver(ctx.factory());
    d.origins.insert(ROOM.to_string(), "node-0".to_string());
    add_leg(&mut d, "A", 1, true, false);
    add_leg(&mut d, "B", 2, true, false);
    take_sent_nodes();
    take_sent();
    d.frame(route(1), ROOM, "A", 1, "", &picture);
    let sent = take_sent_nodes();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let relay = json!({"rtc":"assistPicture","from":"A","what":"camera","jpeg":"/9j/"});
    assert_eq!((sent[0].0.as_str(), &sent[0].1["frame"]), ("node-0", &relay));

    let mut origin = driver(ctx.factory());
    add_leg(&mut origin, "O", 7, true, false);
    take_sent_nodes();
    take_sent();
    origin.command(Command::RoomFrame {
        room: ROOM.to_string(),
        from: OWN.to_string(),
        except: None,
        frame: relay,
        notice: None,
    });
    assert!(take_sent().is_empty() && take_sent_nodes().is_empty());
}

/// A leg node keeps what another node's leg said only while it hears of that leg: a hand that goes down while its link is
/// down, or while that leg's connection is gone, is not told to one who joins later. What it knows of its own leg stands
/// against an older word of the call's node.
#[test]
fn a_leg_node_forgets_what_was_said_as_it_hears_no_more_of_the_leg() {
    let ctx = ExecutionContextFactory::test_context();
    let from_origin = |frame: Json| Command::RoomFrame {
        room: ROOM.to_string(),
        from: "node-0".to_string(),
        except: None,
        frame,
        notice: None,
    };
    let connected = |on: bool| from_origin(json!({"rtc":"participant","callLegId":"O","connected":on}));
    let state = |said: Json| from_origin(json!({"rtc":"participantState","leg":"C","connected":["A","O"],"said":said}));
    let hand_of_o = json!({"rtc":"hand","from":"O","callLegId":"O","raised":true,"handOrder":1});
    let down = |reason: &str| moqui_rtc::SfuEvent::RelayDown {
        room: ROOM.into(),
        node: "node-0".into(),
        reason: reason.to_string(),
    };
    for gone in ["empty", "lost", "a lost connection"] {
        let mut d = driver(ctx.factory());
        d.origins.insert(ROOM.to_string(), "node-0".to_string());
        d.command(connected(true));
        d.command(from_origin(hand_of_o.clone()));
        d.command(from_origin(
            json!({"rtc":"mute","from":"O","callLegId":"O","audioMuted":true}),
        ));
        match gone {
            "a lost connection" => d.command(connected(false)),
            reason => d.event(down(reason)),
        }
        // O lowers it meanwhile, and C joins here
        add_leg(&mut d, "C", 3, true, false);
        take_sent();
        d.command(state(json!([])));
        let sent = take_sent();
        assert_eq!(to(&sent, 3, "participant").len(), 2, "{gone}: {sent:?}");
        assert!(
            hands(&sent, 3).is_empty() && to(&sent, 3, "mute").is_empty(),
            "{gone}: {sent:?}"
        );
    }

    let mut d = driver(ctx.factory());
    d.origins.insert(ROOM.to_string(), "node-0".to_string());
    add_leg(&mut d, "A", 1, true, false);
    connect(&mut d, "A");
    add_leg(&mut d, "C", 3, true, false);
    d.frame(route(1), ROOM, "A", 1, "", &json!({"rtc":"mute","audioMuted":false}));
    take_sent();
    d.command(state(
        json!([{"rtc":"mute","from":"A","callLegId":"A","audioMuted":true}, hand_of_o]),
    ));
    let sent = take_sent();
    assert_eq!(to(&sent, 3, "mute")[0]["audioMuted"], false, "{sent:?}");
    assert_eq!(hands(&sent, 3), [("O".to_string(), Some(1))]);
}

/// What another node says of a call that ended here is late, and nothing of the call is kept again.
#[test]
fn a_frame_on_its_way_as_the_call_ends_keeps_nothing() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "A", 1, true, false);
    d.command(Command::CloseRoom { room: ROOM.to_string() });
    for frame in [
        json!({"rtc":"mute","from":"B","callLegId":"B","audioMuted":true}),
        json!({"rtc":"hand","from":"B","callLegId":"B","raised":true}),
        json!({"rtc":"participant","callLegId":"B","connected":true}),
    ] {
        d.command(Command::RoomFrame {
            room: ROOM.to_string(),
            from: "node-2".to_string(),
            except: None,
            frame,
            notice: None,
        });
    }
    assert!(d.said.is_empty() && d.connected.is_empty());
}

/// The legs heard of over a node's link are no longer connected as that link goes: those in the call are told, and a leg
/// that joins later is not told of them. This node's own leg and one of another node stay.
#[test]
fn a_leg_leaves_the_connected_when_its_nodes_link_goes_down() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "A", 1, true, false);
    d.event(moqui_rtc::SfuEvent::Connected {
        key: LegKey::new(ROOM, "A"),
        generation: 1,
    });
    for (node, leg) in [("node-2", "B"), ("node-3", "C")] {
        d.command(Command::RoomFrame {
            room: ROOM.to_string(),
            from: node.to_string(),
            except: None,
            frame: json!({"rtc":"participant","callLegId":leg,"connected":true}),
            notice: None,
        });
    }
    let join = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false});
    let mut joiner = 1;
    let mut told_to_joiner = |d: &mut Driver<'_>| {
        joiner += 1;
        take_sent();
        d.frame(route(joiner), ROOM, &format!("J{joiner}"), 1, "", &join);
        let mut legs: Vec<String> = to(&take_sent(), joiner, "participant")
            .iter()
            .map(|f| f["callLegId"].as_str().unwrap_or_default().to_string())
            .collect();
        legs.sort();
        legs
    };
    assert_eq!(told_to_joiner(&mut d), ["A", "B", "C"]);

    let down = |room: &str, node: &str, reason: &str| moqui_rtc::SfuEvent::RelayDown {
        room: room.into(),
        node: node.into(),
        reason: reason.to_string(),
    };
    d.event(down(ROOM, "node-2", "lost"));
    let told: Vec<Json> = to(&take_sent(), 1, "participant");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(
        (&told[0]["callLegId"], &told[0]["connected"]),
        (&json!("B"), &json!(false))
    );
    assert_eq!(told_to_joiner(&mut d), ["A", "C"]);

    // on a leg node, the legs its call's media node told of go with the link to that node
    d.origins.insert(ROOM.to_string(), "node-3".to_string());
    d.command(Command::RoomFrame {
        room: ROOM.to_string(),
        from: "node-3".to_string(),
        except: None,
        frame: json!({"rtc":"participantState","leg":"A","connected":["A","C","E"]}),
        notice: None,
    });
    assert_eq!(told_to_joiner(&mut d), ["A", "C", "E"]);
    d.event(down(ROOM, "node-3", "lost"));
    assert_eq!(told_to_joiner(&mut d), ["A"], "its own leg stays");
}

/// A link in the place of one the call's media node still held loses no leg there: that node forgets the leg node's legs
/// with the old link, and is told of them again as the new one is up. Only the leg node tells, and only its own legs.
#[test]
fn a_leg_nodes_legs_are_connected_again_as_its_new_link_is_up() {
    const LEG_NODE: &str = "node-2";
    let ctx = ExecutionContextFactory::test_context();
    let up = |node: &str| moqui_rtc::SfuEvent::RelayUp {
        room: ROOM.into(),
        node: node.into(),
    };
    let room_frame = |from: &str, frame: Json| Command::RoomFrame {
        room: ROOM.to_string(),
        from: from.to_string(),
        except: None,
        frame,
        notice: None,
    };
    let join = json!({"rtc":"join","direct":true,"boundMemberScreen":true,"boundGuest":false});

    // the media node, with its own leg O and B of the leg node
    let mut origin = driver(ctx.factory());
    add_leg(&mut origin, "O", 1, true, false);
    origin.event(moqui_rtc::SfuEvent::Connected {
        key: LegKey::new(ROOM, "O"),
        generation: 1,
    });
    origin.command(room_frame(
        LEG_NODE,
        json!({"rtc":"participant","callLegId":"B","connected":true}),
    ));
    // the leg node, with its own leg B, and O heard of from the media node
    let mut leg_node = driver(ctx.factory());
    leg_node.own = LEG_NODE.to_string();
    leg_node.origins.insert(ROOM.to_string(), OWN.to_string());
    add_leg(&mut leg_node, "B", 2, true, false);
    leg_node.event(moqui_rtc::SfuEvent::Connected {
        key: LegKey::new(ROOM, "B"),
        generation: 1,
    });
    leg_node.command(room_frame(
        OWN,
        json!({"rtc":"participant","callLegId":"O","connected":true}),
    ));

    origin.event(moqui_rtc::SfuEvent::RelayDown {
        room: ROOM.into(),
        node: LEG_NODE.into(),
        reason: "replaced".to_string(),
    });
    take_sent();
    take_sent_nodes();
    origin.event(up(LEG_NODE));
    leg_node.event(up("node-3"));
    assert!(
        take_sent_nodes().is_empty(),
        "nothing from or to a node that is not the media node"
    );
    leg_node.event(up(OWN));
    let told = take_sent_nodes();
    assert_eq!(told.len(), 1, "its own leg alone: {told:?}");
    let (node, body) = &told[0];
    assert_eq!(
        (node.as_str(), &body["kind"], &body["frame"]),
        (
            OWN,
            &json!("roomFrame"),
            &json!({"rtc":"participant","callLegId":"B","connected":true})
        )
    );

    // the frame as the media node takes it: the legs there and one that joins later are told of B
    origin.command(room_frame(LEG_NODE, body["frame"].clone()));
    let told = to(&take_sent(), 1, "participant");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(
        (&told[0]["callLegId"], &told[0]["connected"]),
        (&json!("B"), &json!(true))
    );
    origin.frame(route(3), ROOM, "J", 1, "", &join);
    let mut told: Vec<Json> = to(&take_sent(), 3, "participant")
        .into_iter()
        .map(|f| f["callLegId"].clone())
        .collect();
    told.sort_by_key(ToString::to_string);
    assert_eq!(told, [json!("B"), json!("O")]);
}

fn screen_stage(revision: u64, leg: &str, ink_mode: &str) -> Json {
    json!({"rtc":"stage","revision":revision,"stage":{"kind":"screen","callLegId":leg,"inkMode":ink_mode,
        "inkEmbedded":true,"inkEpoch":4,"requests":[]}})
}

/// A snapshot puts a board on the stage in place of the share, so it is asked only by one who may draw on the share:
/// the presenter whatever the ink mode, a host under Hosts, anyone under Everyone, never a guest. It goes to the
/// presenter's page alone, which asks its user when another asked.
#[test]
fn a_snapshot_is_asked_only_by_one_who_may_draw_and_goes_to_the_presenter() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "P", 1, true, false);
    add_leg(&mut d, "M", 2, true, false);
    add_leg(&mut d, "H", 3, true, false);
    add_leg(&mut d, "G", 4, false, true);
    d.routes.get_mut(&LegKey::new(ROOM, "H")).expect("the host's leg").host = true;
    let snapshot = json!({"rtc":"ink","action":"snapshot","id":1});
    let asked = |d: &mut Driver<'_>, socket: u64, leg: &str| {
        d.frame(route(socket), ROOM, leg, 1, "", &snapshot);
        let sent = take_sent();
        let to_presenter = to(&sent, 1, "ink");
        let refused = to(&sent, socket, "error").first().map(|f| f["code"].clone());
        (to_presenter.first().map(|f| f["from"].clone()), refused)
    };

    d.stage(ROOM, &screen_stage(2, "P", "off"));
    take_sent();
    assert_eq!(
        asked(&mut d, 2, "M"),
        (None, Some(json!("notAllowed"))),
        "a member, annotation off"
    );
    assert_eq!(
        asked(&mut d, 3, "H"),
        (None, Some(json!("notAllowed"))),
        "a host, annotation off"
    );
    assert_eq!(asked(&mut d, 4, "G"), (None, Some(json!("notAllowed"))), "a guest");
    let (from, refused) = asked(&mut d, 1, "P");
    assert_eq!(
        (from, refused),
        (Some(json!("P")), None),
        "the presenter, whatever the mode"
    );

    d.stage(ROOM, &screen_stage(3, "P", "hosts"));
    take_sent();
    assert_eq!(asked(&mut d, 2, "M").1, Some(json!("notAllowed")));
    assert_eq!(asked(&mut d, 3, "H"), (Some(json!("H")), None));

    d.stage(ROOM, &screen_stage(4, "P", "everyone"));
    take_sent();
    d.frame(route(2), ROOM, "M", 1, "", &snapshot);
    let sent = take_sent();
    assert_eq!(to(&sent, 1, "ink").len(), 1, "the presenter's page is asked");
    assert_eq!(to(&sent, 1, "ink")[0]["inkEpoch"], 4);
    assert_eq!(asked(&mut d, 4, "G").1, Some(json!("notAllowed")), "never a guest");
}

/// A browser's offer: audio to send, from a str0m peer (the call tests' stand-in).
fn browser_offer() -> String {
    use str0m::media::{Direction, MediaKind};
    let mut rtc = str0m::Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .build(Instant::now());
    let candidate = str0m::Candidate::host("127.0.0.1:5000".parse().unwrap(), "udp").unwrap();
    rtc.add_local_candidate(candidate);
    let mut change = rtc.sdp_api();
    change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let (offer, _pending) = change.apply().expect("an offer");
    offer.to_sdp_string()
}

/// The first check that a page at `from` sends, with the answer that `join` has to its offer of a microphone and `slots` lines to
/// receive on.
fn first_check(from: SocketAddr, slots: usize, join: impl FnOnce(String) -> String) -> Vec<u8> {
    use str0m::media::{Direction, MediaKind};
    let mut rtc = str0m::Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .build(Instant::now());
    rtc.add_local_candidate(str0m::Candidate::host(from, "udp").unwrap());
    let mut change = rtc.sdp_api();
    change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    for _ in 0..slots {
        change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
    }
    let (offer, pending) = change.apply().expect("an offer");
    let answer = str0m::change::SdpAnswer::from_sdp_string(&join(offer.to_sdp_string())).unwrap();
    rtc.sdp_api().accept_answer(pending, answer).unwrap();
    loop {
        match rtc.poll_output().unwrap() {
            str0m::Output::Transmit(sent) => return sent.contents.to_vec(),
            str0m::Output::Timeout(at) => rtc.handle_input(str0m::Input::Timeout(at)).unwrap(),
            str0m::Output::Event(_) => {}
        }
    }
}

/// Whose check comes from an address first has what comes from there: neither the owner of a line nor one who is in a call
/// takes anything of the other's by a check of their own that is said to come from the other's address.
#[test]
fn a_check_from_anothers_address_takes_nothing_of_theirs() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let public = socket.local_addr().unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    let tell = Box::new(move |one| tell.send(one).is_ok());
    d.voices = Arc::new(PlaceVoices::new(socket, public, tell, Arc::default()));
    d.sfu = Sfu::new(SfuConfig {
        udp_candidates: vec![public],
        ..SfuConfig::default()
    });
    let (caller, page): (SocketAddr, SocketAddr) =
        ("127.0.0.1:5000".parse().unwrap(), "127.0.0.1:5002".parse().unwrap());
    let calls = first_check(caller, 0, |offer| {
        d.frame(route(1), ROOM, "A", 1, "", &json!({"rtc":"join","sdp": offer}));
        to(&take_sent(), 1, "joined")[0]["sdp"].as_str().unwrap().to_string()
    });
    let line: Arc<str> = Arc::from("a-line");
    let mut state = State::default();
    state.voices.n = 1;
    state.voices.lines = vec![moqui_rtc::VoiceLine {
        line: Arc::clone(&line),
        ..Default::default()
    }];
    state.sockets.insert(Arc::clone(&line), 9);
    d.voices.set(state);
    let lines = first_check(page, 8, |offer| {
        d.voices.frame(&line, Frame::Begin(offer)).unwrap();
        let frame = told.recv_timeout(Duration::from_secs(5)).expect("an answer");
        let Told::Page { frame, .. } = frame else {
            panic!("{frame:?}")
        };
        frame["answer"].as_str().unwrap().to_string()
    });

    let sound = vec![0x80; 100];
    // of twenty from there, those the calls took, once the voices' thread has done what waits
    let took = |d: &mut Driver<'_>, from: SocketAddr| {
        std::thread::sleep(Duration::from_millis(50));
        let before = d.sfu.stats().accepted;
        (0..20).for_each(|_| d.udp_datagram(from, public, &sound));
        d.sfu.stats().accepted - before
    };
    d.udp_datagram(caller, public, &calls);
    d.udp_datagram(page, public, &lines);
    let until = Instant::now() + Duration::from_secs(5);
    while !d.voices.knows(Proto::Udp, page, &sound) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!((took(&mut d, caller), took(&mut d, page)), (20, 0));
    d.udp_datagram(caller, public, &lines);
    assert_eq!(took(&mut d, caller), 20, "a line's check from the caller's address");
    d.udp_datagram(page, public, &calls);
    assert_eq!(took(&mut d, page), 0, "a caller's check from the page's address");
    let before = d.sfu.stats().received;
    d.udp_datagram(page, public, &lines);
    assert_eq!(
        d.sfu.stats().received,
        before,
        "nor is the page's own check the caller's"
    );
    d.voices.stop();
}

/// The addresses of calls are kept for a while after the last check, and those there stay however many are made up.
#[test]
fn the_calls_keep_their_addresses() {
    let at = |n: u32| SocketAddr::from((std::net::Ipv4Addr::from(n), 1));
    let (mut of_calls, start) = (OfCalls::default(), Instant::now());
    of_calls.took(at(0), &[0x80], start);
    assert!(!of_calls.has(at(0), start), "by a check alone");
    for n in 0..20_000 {
        of_calls.took(at(n), &[0], start);
    }
    let later = start + Duration::from_secs(29);
    of_calls.took(at(0), &[0], later);
    assert!(of_calls.has(at(0), later) && of_calls.has(at(9), later));
    assert!(!of_calls.has(at(19_999), later), "there was no room");
    let later = later + Duration::from_secs(2);
    assert!(of_calls.has(at(0), later) && !of_calls.has(at(9), later));
    of_calls.took(at(19_999), &[0], later);
    assert!(of_calls.has(at(19_999), later), "there is again");
}

/// However many voices of places come, those of a call are taken as ever: a line's datagrams are not looked for among the calls'
/// legs, what waits for the voices' thread is bounded, and a check that is a leg's is the leg's from whatever address, as a link's
/// datagrams are the calls'.
#[test]
fn a_flood_of_voices_leaves_a_calls_datagrams_alone() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    let public: SocketAddr = "127.0.0.1:10000".parse().unwrap();
    d.sfu = Sfu::new(SfuConfig {
        udp_candidates: vec![public],
        ..SfuConfig::default()
    });
    let (caller, page): (SocketAddr, SocketAddr) =
        ("127.0.0.1:5000".parse().unwrap(), "127.0.0.1:5002".parse().unwrap());
    d.voices.stand_still_for_test(page);

    let check = first_check(caller, 0, |offer| {
        d.frame(route(1), ROOM, "A", 1, "", &json!({"rtc":"join","sdp": offer}));
        to(&take_sent(), 1, "joined")[0]["sdp"].as_str().unwrap().to_string()
    });

    let sound = vec![0x80; 100];
    for _ in 0..5_000 {
        d.udp_datagram(page, public, &sound);
    }
    assert_eq!(d.sfu.stats().received, 0, "the calls are not asked of a line's");
    assert_eq!(d.voices.counts_for_test(), (2_048, 2_952));
    // there is room for what connections stand on, and it is bounded too
    for _ in 0..600 {
        d.udp_datagram(page, public, &[22; 60]);
    }
    assert_eq!(d.voices.counts_for_test(), (2_560, 3_040));

    let taken = |d: &Driver<'_>| d.sfu.stats().received;
    d.udp_datagram(caller, public, &check);
    assert_eq!((taken(&d), d.voices.counts_for_test().1), (1, 3_040), "the leg's own");
    d.udp_datagram(page, public, &check);
    assert_eq!(
        (taken(&d), d.voices.counts_for_test().1),
        (2, 3_040),
        "its check from a line's address"
    );
    d.udp_datagram(page, public, &[0xf0; 60]);
    assert_eq!(
        (taken(&d), d.voices.counts_for_test().1),
        (3, 3_040),
        "nor is what a link to another node carries a line's"
    );
}

/// The candidate lines of the answer the leg on `socket` was sent when it joined.
fn answered_candidates(sent: &[(u64, Json)], socket: u64) -> Vec<String> {
    let joined = to(sent, socket, "joined");
    let sdp = joined
        .first()
        .and_then(|frame| frame["sdp"].as_str())
        .expect("the leg's answer");
    sdp.lines()
        .filter(|line| line.starts_with("a=candidate"))
        .map(ToString::to_string)
        .collect()
}

/// ICE-TCP opened after the driver started (plans/archive/Runtime-Config.md RC11-c): before it, a datagram from an ICE-TCP
/// connection is not handed to the SFU and a leg's answer offers no TCP candidate; once [`Command::Tcp`] tells the
/// driver, the datagrams go to the SFU and a leg that joins is offered the address.
#[test]
fn a_tcp_command_told_later_takes_tcp_in_and_offers_the_candidate() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    // as the driver starts: its media socket's candidate alone
    d.sfu = Sfu::new(SfuConfig {
        udp_candidates: vec!["127.0.0.1:10000".parse().unwrap()],
        ..SfuConfig::default()
    });
    let browser: SocketAddr = "127.0.0.1:5001".parse().unwrap();
    let ice_tcp: SocketAddr = "127.0.0.1:10001".parse().unwrap();
    // a DTLS record by its first byte, which the SFU counts as received whichever peer takes it
    let datagram = vec![22; 20];

    assert!(!d.tcp_frames(), "no ICE-TCP yet");
    d.frame(route(1), ROOM, "A", 1, "", &json!({"rtc":"join","sdp":browser_offer()}));
    let early = answered_candidates(&take_sent(), 1);
    assert!(
        !early.is_empty() && early.iter().all(|line| !line.contains("tcp")),
        "{early:?}"
    );

    let (send, frames) = std::sync::mpsc::sync_channel(4);
    d.command(Command::Tcp {
        addr: ice_tcp,
        streams: Arc::default(),
        frames,
    });
    assert_eq!(d.tcp.as_ref().map(|(addr, ..)| *addr), Some(ice_tcp));
    send.send(super::tcp::Frame::for_test(browser, datagram)).unwrap();
    d.tcp_frames();
    assert_eq!(d.sfu.stats().received, 1, "the ICE-TCP datagram reaches the SFU");
    d.frame(route(2), ROOM, "B", 1, "", &json!({"rtc":"join","sdp":browser_offer()}));
    let late = answered_candidates(&take_sent(), 2);
    assert!(
        late.iter()
            .any(|line| line.contains("127.0.0.1 10001 typ host") && line.contains("tcptype passive")),
        "{late:?}"
    );
}

/// The Assist presenter's stage (kind `browser`, plans/archive/Assist-Presenter.md §2.4): its leg's call tab sends
/// follow frames for the content tab's screens, which member pages get and a guest's does not; a `screen` stage takes
/// none.
#[test]
fn a_browser_stage_takes_follow_frames_from_its_leg_and_a_screen_stage_none() {
    let ctx = ExecutionContextFactory::test_context();
    let mut d = driver(ctx.factory());
    add_leg(&mut d, "P", 1, true, false);
    add_leg(&mut d, "M", 2, true, false);
    add_leg(&mut d, "G", 3, false, true);
    let stage = |revision: u64, kind: &str| json!({"rtc":"stage","revision":revision,"stage":{"kind":kind,"callLegId":"P","followEpoch":7,"requests":[]}});
    d.stage(ROOM, &stage(2, "browser"));
    take_sent();
    d.frame(route(1), ROOM, "P", 1, "", &navigate(1));
    let sent = take_sent();
    assert_eq!(
        to(&sent, 2, "follow").len(),
        1,
        "the member page gets the presenter's screen"
    );
    assert!(to(&sent, 3, "follow").is_empty(), "a guest's page does not");
    d.stage(ROOM, &stage(3, "screen"));
    take_sent();
    d.frame(route(1), ROOM, "P", 1, "", &navigate(2));
    let sent = take_sent();
    assert_eq!(to(&sent, 1, "error")[0]["code"], "stageUnavailable");
    assert!(to(&sent, 2, "follow").is_empty());
}
