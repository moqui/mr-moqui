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

//! The outbound policy and the airtime budget against the fake radios (plans/archive/Chat-Mesh.md §4.4, CM4): a flood
//! of a room's messages stays within the radio's budget and the rest comes as a digest once the budget has room; a
//! command's answer goes while the room's messages wait; over the queue cap the oldest are dropped and counted; a burst
//! of commands stops at the answers' limit with one busy line.
//!
//! The budget is made small: 0.25% of 10 minutes, 1.5 s, of which the rest may use 75% (1.125 s). At the fake radio's
//! preset (SF8, 62.5 kHz, 4/5) a short direct message (`1 Bob Brown: flood 1`, a 40-byte packet) is 341 ms on air, so
//! three of them go and the fourth does not. The meter's clock is moved on to empty the window.

use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};

use super::{login, ok, out_text, text, Bed, BRIDGE, MESH, RADIO_ID};
use crate::mesh::budget::{Meter, ANSWERS_AN_HOUR, BUSY_LINE};
use crate::mesh::policy::{send_digests, BUSY, DROPPED};
use crate::mesh::radio::RADIO_STATE;

const WINDOW_MS: i64 = 10 * 60_000;

/// alice's radio follows Ops (tag 1).
fn follow_ops(bed: &Bed) {
    bed.link();
    bed.say("follow ops");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
}

/// The radio's budget set by an administrator (alice, made one) through the service and taken by its session, and its
/// window emptied.
fn small_budget(bed: &Bed, queue_cap: &str) -> Arc<Meter> {
    bed.grant("ChatBridgeAdmin");
    login("alice");
    ok(
        &format!("{MESH}.store#Radio"),
        &[
            ("meshRadioId", text(RADIO_ID)),
            ("airtimeBudgetPct", text("0.25")),
            ("airtimeWindowMinutes", text("10")),
            ("queueCap", text(queue_cap)),
        ],
    );
    {
        let _authz = bed.ctx.disable_authz();
        let mut session = bed.session.borrow_mut();
        session.as_mut().expect("an open session").refresh(&bed.facade);
    }
    let meter = Arc::clone(&bed.session.borrow().as_ref().expect("an open session").radio.meter);
    assert_eq!(meter.budget().airtime_ms(), 1_500);
    // the link's and the follow's answers leave the window
    meter.advance(WINDOW_MS + 1);
    assert_eq!(meter.used(meter.now()), 0);
    meter
}

/// alice's room with the node, followed as 0.
fn node_room(bed: &Bed) -> String {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.MeshFollow")
        .unwrap()
        .eq("tagNum", Value::I64(0))
        .one()
        .unwrap()
        .and_then(|row| row.get("chatRoomId").map(to_plain_string))
        .expect("the room with the node, followed as 0")
}

/// The mapping of alice's follow with tag `tag`.
fn follow_mapping(bed: &Bed, tag: i64) -> String {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.MeshFollow")
        .unwrap()
        .eq("tagNum", Value::I64(tag))
        .one()
        .unwrap()
        .and_then(|row| row.get("chatRoomBridgeId").map(to_plain_string))
        .expect("the follow's mapping")
}

/// The Ops deliveries to the radio, by message: (state, reason code, attempts).
fn deliveries(bed: &Bed) -> Vec<(String, String, String)> {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.ChatBridgeDelivery")
        .unwrap()
        .eq("chatRoomId", text(&bed.room))
        .eq("chatBridgeId", text(BRIDGE))
        .order_by("eventSeq", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            let get = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
            (get("statusEnumId"), get("reasonCode"), get("attemptCount"))
        })
        .collect()
}

#[test]
fn a_flood_stays_within_the_radios_budget_and_arrives_as_a_digest() {
    let bed = super::bed();
    let _entered = bed.ctx.enter();
    follow_ops(&bed);
    // alice's own follow: a digest every minute of what the budget holds back (the follower sets it)
    login("alice");
    let policy = ok(
        "org.moqui.chat.ChatBridgeServices.store#RoomBridgePolicy",
        &[
            ("chatRoomBridgeId", text(&follow_mapping(&bed, 1))),
            ("digestMinutes", Value::I64(1)),
        ],
    );
    assert_eq!(out_text(&policy, "reasonCode"), "");
    // ... but not its priority, which takes airtime from everyone else
    let refused = super::call(
        "org.moqui.chat.ChatBridgeServices.store#RoomBridgePolicy",
        &[
            ("chatRoomBridgeId", text(&follow_mapping(&bed, 1))),
            ("priorityEnumId", text("CrpDirect")),
        ],
    );
    assert_eq!(out_text(&refused, "reasonCode"), "priorityAdmin");
    super::errors();
    let meter = small_budget(&bed, "");
    for n in 1..=10 {
        bed.bob_says(&format!("flood {n}"));
    }
    bed.round(0);
    let heard = bed.heard();
    assert_eq!(
        heard,
        vec!["1 Bob Brown: flood 1", "1 Bob Brown: flood 2", "1 Bob Brown: flood 3"],
        "as many as the rest's share of the budget takes"
    );
    let used = meter.used(meter.now());
    assert!(
        used <= meter.budget().airtime_ms() * 3 / 4,
        "{used} ms within the rest's share"
    );
    // the other seven are taken into the digest, none left waiting
    let states = deliveries(&bed);
    assert!(states.iter().all(|(state, _, _)| state == "CdsAccepted"), "{states:?}");
    let mapping = follow_mapping(&bed, 1);
    assert_eq!(
        bed.field("moqui.chat.ChatRoomBridge", "chatRoomBridgeId", &mapping, "digestCount"),
        "7"
    );
    let session = bed.session.borrow();
    let session = session.as_ref().expect("an open session");
    let digests = || {
        let _authz = bed.ctx.disable_authz();
        send_digests(session, &bed.facade)
    };
    // its minute passed, but the budget has no room for it yet
    meter.advance(61_000);
    assert_eq!(digests(), 0);
    assert!(bed.heard().is_empty());
    // the window moved on: the digest goes, once
    meter.advance(WINDOW_MS);
    assert_eq!(digests(), 1);
    assert_eq!(bed.heard(), vec!["1 7 new in Ops"]);
    assert_eq!(
        bed.field("moqui.chat.ChatRoomBridge", "chatRoomBridgeId", &mapping, "digestCount"),
        "0"
    );
    assert_eq!(digests(), 0);
    assert!(meter.used(meter.now()) <= meter.budget().airtime_ms());
}

#[test]
fn a_commands_answer_goes_first_and_the_oldest_over_the_cap_are_dropped_and_counted() {
    let bed = super::bed();
    let _entered = bed.ctx.enter();
    follow_ops(&bed);
    let meter = small_budget(&bed, "3");
    // a command: alice's line in her room with the node, and the node's answer waiting
    bed.grant("CHAT_COMMAND");
    bed.say("!status");
    bed.handle_node_line(&node_room(&bed));
    bed.heard();
    meter.advance(WINDOW_MS + 1);
    for n in 1..=8 {
        bed.bob_says(&format!("flood {n}"));
    }
    bed.round(0);
    let heard = bed.heard();
    assert_eq!(
        &heard[..3],
        ["1 Bob Brown: flood 1", "1 Bob Brown: flood 2", "1 Bob Brown: flood 3"]
    );
    // the answer went though the budget is spent and older messages of the room wait
    assert_eq!(heard.len(), 4, "{heard:?}");
    assert!(heard[3].starts_with("0 "), "{heard:?}");
    assert!(meter.used(meter.now()) > meter.budget().airtime_ms() * 3 / 4);
    // 9 waited with a cap of 3: the three oldest of the room's dropped, the last two held, their attempts not counted
    let states = deliveries(&bed);
    let dropped: Vec<usize> = (0..states.len())
        .filter(|at| states[*at].0 == "CdsFailed" && states[*at].1 == DROPPED)
        .collect();
    assert_eq!(dropped, vec![3, 4, 5], "{states:?}");
    assert_eq!(states[6].0, "CdsPending");
    assert_eq!(states[7], ("CdsPending".to_string(), String::new(), "0".to_string()));
    // the radio's row shows the drops, the queue and that it was held back
    {
        let _authz = bed.ctx.disable_authz();
        let session = bed.session.borrow();
        session.as_ref().expect("an open session").write_airtime(&bed.facade);
    }
    let field = |name: &str| bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, name);
    assert_eq!(
        (field("droppedCount"), field("queueDepth")),
        ("3".to_string(), "2".to_string())
    );
    assert_eq!(field("airtimeAllowedMs"), "1500");
    assert!(!field("limitedDate").is_empty());
}

#[test]
fn a_tagged_filter_sends_only_what_starts_with_the_mark_and_strips_it() {
    let bed = super::bed();
    let _entered = bed.ctx.enter();
    follow_ops(&bed);
    login("alice");
    ok(
        "org.moqui.chat.ChatBridgeServices.store#RoomBridgePolicy",
        &[
            ("chatRoomBridgeId", text(&follow_mapping(&bed, 1))),
            ("filterEnumId", text("CrfTagged")),
        ],
    );
    bed.bob_says("lunch is here");
    bed.bob_says("@mesh the gate is open");
    bed.round(0);
    assert_eq!(bed.heard(), vec!["1 Bob Brown: the gate is open"]);
    // the one kept out is taken, not sent and not waiting
    let states = deliveries(&bed);
    assert!(states.iter().all(|(state, _, _)| state == "CdsAccepted"), "{states:?}");
}

#[test]
fn a_burst_of_commands_stops_at_the_answers_limit_with_one_busy_line() {
    let bed = super::bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.grant("CHAT_COMMAND");
    let limit = ANSWERS_AN_HOUR as usize;
    // each line its own (a line repeated within a second is the same message to the mesh, taken once)
    for n in 0..limit + 3 {
        bed.say(&format!("!status {n}"));
        bed.handle_node_line(&node_room(&bed));
    }
    bed.round(0);
    bed.round(1_000);
    let heard = bed.heard();
    let busy = format!("0 {BUSY_LINE}");
    assert_eq!(heard.iter().filter(|line| **line == busy).count(), 1, "{heard:?}");
    assert_eq!(heard.last(), Some(&busy), "nothing after the busy line: {heard:?}");
    // the link's answer counts too: at most the limit in all
    let answers = heard
        .iter()
        .filter(|line| line.starts_with("0 ") && **line != busy)
        .count();
    assert!((limit - 2..limit).contains(&answers), "{answers} answers: {heard:?}");
    // the answers past it were not sent
    let room = node_room(&bed);
    let not_sent = bed.count(
        "moqui.chat.ChatBridgeDelivery",
        &[("chatRoomId", text(&room)), ("reasonCode", text(BUSY))],
    );
    assert!(not_sent >= 1, "{not_sent}");
}
