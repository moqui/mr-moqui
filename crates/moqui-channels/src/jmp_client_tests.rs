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

//! The JMP client adapter without a server: its config, the gateway's messages as the stream gives them (direct, a
//! carbon, archived), the owner's own (a sent carbon), an error, the catch-up's pages, the trace's redaction, and a send
//! going to the session of the node that holds the account, or tried again elsewhere.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use moqui_core::service::chat_bridge::{BridgeInfo, ChatBridgeAdapter, DeliveryKind, DeliveryOutcome, DeliveryRequest};
use moqui_lib::sync::lock;
use moqui_xmpp::minidom::Element;
use serde_json::json;
use tokio::sync::mpsc;

use super::{
    hand, jingle_of, read, redacted, stanza_of, CatchUp, Cursor, Handed, JmpClientAdapter, Login, Read, Running,
    Written,
};

fn bridge(config: serde_json::Value) -> BridgeInfo {
    BridgeInfo {
        chat_bridge_id: "JMPC1".to_string(),
        type_enum_id: "CbtSms".to_string(),
        adapter_name: super::ADAPTER.to_string(),
        name: "JMP elsewhere".to_string(),
        config,
    }
}

fn config() -> serde_json::Value {
    json!({"number": "+15550100009", "gateway": "cheogram.com", "jid": "Ann@Example.org", "password": "app-pw"})
}

#[test]
fn a_client_bridge_needs_its_number_bare_jid_and_password() {
    let login = Login::of(&bridge(config())).unwrap();
    assert_eq!(login.jid, "ann@example.org");
    assert!(login.place.is_none(), "no host: the domain's SRV records");
    let mut with_host = config();
    with_host["host"] = json!("xmpp.example.org");
    with_host["directTls"] = json!(true);
    let place = Login::of(&bridge(with_host)).unwrap().place.unwrap();
    assert_eq!(
        (place.host.as_str(), place.port, place.direct),
        ("xmpp.example.org", 5223, true)
    );
    for (key, value) in [
        ("jid", json!("ann@example.org/phone")),
        ("jid", json!("ann")),
        ("password", json!("")),
    ] {
        let mut bad = config();
        bad[key] = value;
        assert!(Login::of(&bridge(bad)).is_err(), "{key}");
    }
    assert!(
        Login::of(&bridge(json!({"jid": "ann@example.org", "password": "x"}))).is_err(),
        "no number"
    );
}

/// `allowInternalAddresses` is a test's: a production instance ignores it, so its login and its uploads go to public
/// addresses only.
#[test]
fn a_production_instance_ignores_the_test_switch_for_internal_addresses() {
    let mut fake = config();
    fake["allowInternalAddresses"] = json!(true);
    let allowed = || Login::of(&bridge(fake.clone())).unwrap().allow_internal;
    assert!(allowed());
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(true)));
    let on_production = allowed();
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(None));
    assert!(!on_production);
}

#[test]
fn a_gateway_message_reads_its_text_files_receipt_and_group() {
    let message: Element = "<message xmlns='jabber:client' type='chat' id='m1' from='+15557778888@Cheogram.com/phone' \
        to='ann@example.org/moqui'><body>Hi</body><x xmlns='jabber:x:oob'><url>https://files.example/a.jpg</url></x>\
        <received xmlns='urn:xmpp:receipts' id='moqui-7'/><addresses xmlns='http://jabber.org/protocol/address'>\
        <address type='to' jid='+15556667777@cheogram.com'/></addresses></message>"
        .parse()
        .unwrap();
    let stanza = stanza_of(&message).unwrap();
    assert_eq!(stanza.domain, "cheogram.com");
    assert_eq!(stanza.body, "Hi");
    assert_eq!(stanza.links, ["https://files.example/a.jpg"]);
    assert_eq!(stanza.receipt, "moqui-7");
    assert_eq!(stanza.addresses, ["+15556667777@cheogram.com"]);
}

fn bot_request() -> DeliveryRequest {
    DeliveryRequest {
        chat_bridge_delivery_id: "D1".to_string(),
        idempotency_key: "K1".to_string(),
        chat_room_id: "R1".to_string(),
        event_seq: 1,
        external_room_id: crate::jmp::BOT_ROOM.to_string(),
        external_thread_id: None,
        kind: DeliveryKind::Message,
        text: Some("balance".to_string()),
        html: None,
        sender_name: None,
        sender_user_id: None,
        origin_network: None,
        relay_mark: None,
        attachments: Vec::new(),
        target_remote_id: None,
        reply_to_remote_id: None,
        reaction_key: None,
        rich: None,
        location: None,
        text_form: None,
        poll: None,
        rcs_only: None,
        attempt: 1,
    }
}

#[test]
fn a_send_goes_to_the_holders_session_and_is_tried_again_where_none_runs() {
    let adapter = JmpClientAdapter::default();
    let bridge = bridge(config());
    // no session on this node: not connected here, tried again
    assert!(matches!(
        adapter.deliver(&bridge, &bot_request()),
        DeliveryOutcome::Retry {
            not_connected: true,
            ..
        }
    ));
    // this node holds it: signed in, the message goes to the session's outbox, to the gateway, from the account
    let (outbox, mut inbox) = mpsc::unbounded_channel();
    let connected = Arc::new(AtomicBool::new(false));
    lock(&adapter.inner.sessions).insert(
        "JMPC1".to_string(),
        Running {
            outbox,
            stop: Arc::new(AtomicBool::new(false)),
            connected: Arc::clone(&connected),
            bridge: bridge.clone(),
            thread: None,
        },
    );
    assert!(matches!(
        adapter.deliver(&bridge, &bot_request()),
        DeliveryOutcome::Retry {
            not_connected: true,
            ..
        }
    ));
    connected.store(true, Ordering::SeqCst);
    let session = std::thread::spawn(move || {
        let text = inbox.blocking_recv().expect("the session's outbox has it");
        assert!(hand(&text.handed, Handed::Writing));
        text.written.send(Written::Whole).unwrap();
        (inbox, text.stanzas)
    });
    let outcome = adapter.deliver(&bridge, &bot_request());
    assert!(matches!(outcome, DeliveryOutcome::Accepted { .. }), "{outcome:?}");
    let (mut inbox, stanzas) = session.join().unwrap();
    let sent = &stanzas[0];
    assert_eq!(sent.attr("to"), Some("cheogram.com"));
    assert_eq!(sent.attr("from"), Some("ann@example.org"));
    assert_eq!(
        sent.get_child("body", moqui_xmpp::ns::CLIENT)
            .map(Element::text)
            .as_deref(),
        Some("balance")
    );
    assert_eq!(sent.attr("id"), Some("moqui-D1"));
    // a session that ends with the text in its outbox, or as it begins to write it: tried again; once some of it went,
    // whether it all did is not known
    for (written, uncertain) in [(None, false), (Some(Written::Not), false), (Some(Written::Part), true)] {
        let session = std::thread::spawn(move || {
            let text = inbox.blocking_recv().unwrap();
            if let Some(written) = written {
                assert!(hand(&text.handed, Handed::Writing));
                text.written.send(written).unwrap();
            }
            inbox
        });
        let outcome = adapter.deliver(&bridge, &bot_request());
        inbox = session.join().unwrap();
        assert_eq!(
            matches!(outcome, DeliveryOutcome::Uncertain { .. }),
            uncertain,
            "{outcome:?}"
        );
        assert_eq!(
            matches!(outcome, DeliveryOutcome::Retry { .. }),
            !uncertain,
            "{outcome:?}"
        );
    }
    // a direct send has no delivery: its idempotency key names it
    let direct = DeliveryRequest {
        chat_bridge_delivery_id: String::new(),
        ..bot_request()
    };
    let session = std::thread::spawn(move || inbox.blocking_recv().unwrap().stanzas);
    adapter.deliver(&bridge, &direct);
    assert_eq!(session.join().unwrap()[0].attr("id"), Some("K1"));
}

/// A text its sender waits for no more is not written.
#[test]
fn a_text_given_up_is_not_written() {
    let handed = Mutex::new(Handed::Waiting);
    assert!(hand(&handed, Handed::GivenUp));
    assert!(!hand(&handed, Handed::Writing));
}

fn parse(xml: &str) -> Element {
    xml.parse().unwrap()
}

const BOUND: &str = "ann@example.org/moqui";

#[test]
fn a_sent_carbon_is_the_owners_own_text_and_an_archived_copy_of_ours_is_nothing() {
    // a text from the person's phone: the outside number it went to stands as its from, the owner's
    let sent = parse(
        "<message xmlns='jabber:client' from='ann@example.org' to='ann@example.org/moqui'>\
         <sent xmlns='urn:xmpp:carbons:2'><forwarded xmlns='urn:xmpp:forward:0'>\
         <message xmlns='jabber:client' type='chat' id='p1' from='ann@example.org/phone' to='+15557778888@cheogram.com'>\
         <body>On my way</body><stanza-id xmlns='urn:xmpp:sid:0' by='ann@example.org' id='A-1'/></message>\
         </forwarded></sent></message>",
    );
    let Read::Message(stanza, cursor) = read("ann@example.org", BOUND, &sent, "") else {
        panic!("a sent carbon is a message")
    };
    assert!(stanza.owner_echo);
    assert_eq!(
        (stanza.from.as_str(), stanza.domain.as_str(), stanza.body.as_str()),
        ("+15557778888@cheogram.com", "cheogram.com", "On my way")
    );
    assert_eq!(cursor.as_deref(), Some("A-1"));
    // a chat state alone (no words, no file) is nothing
    let typing = parse(
        "<message xmlns='jabber:client' from='ann@example.org' to='ann@example.org/moqui'>\
         <sent xmlns='urn:xmpp:carbons:2'><forwarded xmlns='urn:xmpp:forward:0'>\
         <message xmlns='jabber:client' type='chat' from='ann@example.org/phone' to='+15557778888@cheogram.com'>\
         <composing xmlns='http://jabber.org/protocol/chatstates'/></message></forwarded></sent></message>",
    );
    assert!(matches!(read("ann@example.org", BOUND, &typing, ""), Read::Other));
    // archived: what this session sent is its delivery's; what the phone sent is the owner's
    let archived = |from: &str| {
        parse(&format!(
            "<message xmlns='jabber:client' to='ann@example.org/moqui'><result xmlns='urn:xmpp:mam:2' queryid='q1' id='A-2'>\
             <forwarded xmlns='urn:xmpp:forward:0'><message xmlns='jabber:client' type='chat' id='x' from='{from}' \
             to='+15557778888@cheogram.com'><body>Hi</body></message></forwarded></result></message>"
        ))
    };
    assert!(matches!(
        read("ann@example.org", BOUND, &archived(BOUND), "q1"),
        Read::Other
    ));
    let Read::Message(stanza, cursor) = read("ann@example.org", BOUND, &archived("ann@example.org/phone"), "q1") else {
        panic!("the phone's archived text is a message")
    };
    assert!(stanza.owner_echo);
    assert_eq!(cursor.as_deref(), Some("A-2"));
    // another query's result is not this catch-up's
    assert!(matches!(
        read("ann@example.org", BOUND, &archived("ann@example.org/phone"), "q2"),
        Read::Message(_, None)
    ));
}

#[test]
fn a_gateway_message_has_its_archive_id_and_an_error_its_condition() {
    let live = parse(
        "<message xmlns='jabber:client' type='chat' id='m2' from='+15557778888@cheogram.com/phone' to='ann@example.org/moqui'>\
         <body>Hi</body><stanza-id xmlns='urn:xmpp:sid:0' by='ann@example.org' id='A-3'/></message>",
    );
    let Read::Message(stanza, cursor) = read("ann@example.org", BOUND, &live, "") else {
        panic!("a message")
    };
    assert!(!stanza.owner_echo);
    assert_eq!(cursor.as_deref(), Some("A-3"));
    let refused = parse(
        "<message xmlns='jabber:client' type='error' id='moqui-D7-1' from='+15550000000@cheogram.com'>\
         <error type='cancel'><item-not-found xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></message>",
    );
    let stanza = stanza_of(&refused).unwrap();
    assert_eq!(
        (stanza.kind.as_str(), stanza.error.as_str()),
        ("error", "item-not-found")
    );
    let ping = parse("<iq xmlns='jabber:client' type='get' id='p'><ping xmlns='urn:xmpp:ping'/></iq>");
    assert!(matches!(read("ann@example.org", BOUND, &ping, ""), Read::Ping));
}

#[test]
fn a_catch_up_pages_on_and_falls_back_to_the_time_when_the_cursor_is_unknown() {
    let since = jiff::Timestamp::from_second(1_800_000_000).unwrap();
    let mut catch_up = CatchUp {
        iq: "i1".to_string(),
        query: "q1".to_string(),
        since: Some(since),
        by_cursor: true,
        pages: 1,
        ..CatchUp::default()
    };
    // the archive has more: the next page after the last id
    let more = parse(
        "<iq xmlns='jabber:client' type='result' id='i1'><fin xmlns='urn:xmpp:mam:2'>\
         <set xmlns='http://jabber.org/protocol/rsm'><last>A-9</last></set></fin></iq>",
    );
    let next = catch_up.next(&more, None).expect("a next page");
    let after = next
        .get_child("query", moqui_xmpp::ns::MAM)
        .and_then(|query| query.get_child("set", moqui_xmpp::ns::RSM))
        .and_then(|set| set.get_child("after", moqui_xmpp::ns::RSM))
        .map(Element::text);
    assert_eq!(after.as_deref(), Some("A-9"));
    assert_eq!(catch_up.iq, next.attr("id").unwrap());
    // done
    let done =
        parse("<iq xmlns='jabber:client' type='result' id='i2'><fin xmlns='urn:xmpp:mam:2' complete='true'/></iq>");
    assert!(catch_up.next(&done, None).is_none());
    assert!(catch_up.iq.is_empty());
    // a cursor the archive no longer has: by the time the stream dropped
    let mut stale = CatchUp {
        iq: "i3".to_string(),
        query: "q3".to_string(),
        since: Some(since),
        by_cursor: true,
        pages: 1,
        ..CatchUp::default()
    };
    let refused = parse(
        "<iq xmlns='jabber:client' type='error' id='i3'><error type='cancel'>\
         <item-not-found xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
    );
    let by_time = stale.next(&refused, Some("A-1")).expect("by the time");
    assert!(String::from(&by_time).contains("<field var=\"start\">") || String::from(&by_time).contains("var='start'"));
    assert!(!stale.by_cursor);
    // the id it did not know is not asked for again: a busy archive is asked by the time once more
    let busy = parse(
        "<iq xmlns='jabber:client' type='error' id='i4'><error type='wait'>\
         <resource-constraint xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
    );
    let later = std::time::Instant::now() + super::CATCH_UP_PAUSE * 9;
    assert!(stale.next(&busy, Some("A-1")).is_none());
    let again = String::from(&stale.resume(later).expect("asked again"));
    assert!(!again.contains("A-1") && again.contains("start"), "{again}");
    // from the first it gave, after that one
    stale.has_taken = true;
    assert!(stale.next(&busy, Some("B-1")).is_none());
    assert!(String::from(&stale.resume(later).expect("asked again")).contains("B-1"));
}

#[test]
fn a_catch_up_pauses_after_its_pages_and_when_the_archive_asks_and_goes_on() {
    let more = |id: &str, last: &str| {
        parse(&format!(
            "<iq xmlns='jabber:client' type='result' id='{id}'><fin xmlns='urn:xmpp:mam:2'>\
             <set xmlns='http://jabber.org/protocol/rsm'><last>{last}</last></set></fin></iq>"
        ))
    };
    let mut catch_up = CatchUp {
        iq: "i1".to_string(),
        query: "q1".to_string(),
        since: None,
        by_cursor: true,
        pages: super::CATCH_UP_PAGES,
        ..CatchUp::default()
    };
    assert!(catch_up.next(&more("i1", "A-9"), None).is_none(), "a pause");
    let now = std::time::Instant::now();
    assert!(catch_up.resume(now).is_none());
    let next = catch_up.resume(now + super::CATCH_UP_PAUSE * 2).expect("the next page");
    assert!(String::from(&next).contains("A-9"));
    assert_eq!(catch_up.iq, next.attr("id").unwrap());
    assert!(catch_up.resume(now + super::CATCH_UP_PAUSE * 9).is_none(), "once");
    // an archive that is busy is asked the same again later
    let busy = parse(
        "<iq xmlns='jabber:client' type='error' id='i3'><error type='wait'>\
         <resource-constraint xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
    );
    assert!(catch_up.next(&busy, Some("A-12")).is_none());
    let again = catch_up.resume(now + super::CATCH_UP_PAUSE * 9).expect("asked again");
    assert!(String::from(&again).contains("A-12"));
}

/// While the archive gives what came meanwhile, a live message does not move the kept id past it.
#[test]
fn the_kept_id_moves_with_the_archive_until_it_has_no_more_and_then_with_what_comes() {
    let kept = |id: &str| Some(id.to_string());
    let mut cursor = Cursor::of(kept("A-1"));
    cursor.catching_up = true;
    assert_eq!(cursor.took("A-9".to_string(), false), None, "live");
    assert_eq!(cursor.took("A-2".to_string(), true), kept("A-2"));
    assert_eq!(cursor.kept, kept("A-2"));
    assert_eq!(cursor.caught_up(), kept("A-9"));
    assert_eq!(cursor.took("A-10".to_string(), false), kept("A-10"));
    assert_eq!(cursor.took("A-10".to_string(), false), None, "the same again");
}

#[test]
fn an_archived_message_has_the_archives_time_and_one_with_no_id_its_archive_id() {
    let archived = parse(
        "<message xmlns='jabber:client' to='ann@example.org/moqui'><result xmlns='urn:xmpp:mam:2' queryid='q1' id='A-5'>\
         <forwarded xmlns='urn:xmpp:forward:0'><delay xmlns='urn:xmpp:delay' stamp='2026-01-02T03:04:05Z'/>\
         <message xmlns='jabber:client' type='chat' from='+15557778888@cheogram.com' to='ann@example.org'>\
         <body>Hi</body></message></forwarded></result></message>",
    );
    let Read::Message(stanza, cursor) = read("ann@example.org", BOUND, &archived, "q1") else {
        panic!("a message")
    };
    let at: jiff::Timestamp = "2026-01-02T03:04:05Z".parse().unwrap();
    assert_eq!(stanza.origin_millis, Some(at.as_millisecond()));
    assert_eq!((stanza.id.as_str(), cursor.as_deref()), ("A-5", Some("A-5")));
}

#[test]
fn the_trace_leaves_out_a_forms_passwords() {
    let result = parse(
        "<iq xmlns='jabber:client' type='result' id='x'><command xmlns='http://jabber.org/protocol/commands' status='completed'>\
         <x xmlns='jabber:x:data' type='result'><field var='username'><value>15550100002</value></field>\
         <field var='secret' type='text-private'><value>apple</value></field>\
         <field var='b' label='SIP Password'><value>banana</value></field></x></command></iq>",
    );
    let shown = String::from(&redacted(&result));
    assert!(!shown.contains("apple") && !shown.contains("banana"), "{shown}");
    assert!(shown.contains("15550100002"));
    assert!(
        String::from(&result).contains("apple"),
        "the stanza itself is unchanged"
    );
}

/// What the test's Jingle sink was handed: (bridge, number, domain, stanza's name).
static HANDED: std::sync::Mutex<Vec<(String, String, String, String)>> = std::sync::Mutex::new(Vec::new());

fn sink(from: &moqui_core::comms::JingleFrom, xml: &str) -> bool {
    let moqui_core::comms::JingleFrom::Bridge {
        bridge_id,
        number,
        domain,
    } = from
    else {
        return false;
    };
    let name = xml.parse::<Element>().map(|e| e.name().to_string()).unwrap_or_default();
    lock(&HANDED).push((bridge_id.clone(), number.clone(), domain.clone(), name));
    true
}

#[test]
fn a_calls_stanzas_from_the_gateway_go_to_the_sip_engine_and_anyone_elses_are_left() {
    let account = crate::jmp::Account::of(&bridge(config())).unwrap();
    let propose = "<message xmlns='jabber:client' from='+15557778888@cheogram.com/phone' to='ann@example.org'>\
        <propose xmlns='urn:xmpp:jingle-message:0' id='c1'><description xmlns='urn:xmpp:jingle:apps:rtp:1' media='audio'/>\
        </propose></message>";
    let carbon = |kind: &str, inner: &str| {
        parse(&format!(
            "<message xmlns='jabber:client' from='ann@example.org' to='ann@example.org/moqui'><{kind} xmlns='urn:xmpp:carbons:2'>\
             <forwarded xmlns='urn:xmpp:forward:0'>{inner}</forwarded></{kind}></message>"
        ))
    };
    let initiate = parse(
        "<iq xmlns='jabber:client' type='set' id='i1' from='+15557778888@cheogram.com/phone' to='ann@example.org/moqui'>\
         <jingle xmlns='urn:xmpp:jingle:1' action='session-initiate' sid='c1'/></iq>",
    );
    // no SIP engine here: a message is dropped, an iq refused
    assert_eq!(
        jingle_of("JMPC1", "ann@example.org", &account, &carbon("received", propose)),
        Some(None)
    );
    let refused = jingle_of("JMPC1", "ann@example.org", &account, &initiate)
        .unwrap()
        .expect("an error for the iq");
    assert_eq!(refused.attr("type"), Some("error"));
    // with one: handed over for the bridge's number, from the gateway's domain
    moqui_core::comms::install_jingle_sink(sink);
    assert_eq!(
        jingle_of("JMPC1", "ann@example.org", &account, &carbon("received", propose)),
        Some(None)
    );
    assert_eq!(jingle_of("JMPC1", "ann@example.org", &account, &initiate), Some(None));
    let handed = lock(&HANDED).clone();
    assert_eq!(
        handed,
        [
            (
                "JMPC1".to_string(),
                "+15550100009".to_string(),
                "cheogram.com".to_string(),
                "message".to_string()
            ),
            (
                "JMPC1".to_string(),
                "+15550100009".to_string(),
                "cheogram.com".to_string(),
                "iq".to_string()
            ),
        ]
    );
    // another's call is the person's other apps', a sent carbon of a call theirs too, and a text no call's
    let friend = propose.replace("+15557778888@cheogram.com/phone", "friend@example.net/app");
    assert_eq!(
        jingle_of("JMPC1", "ann@example.org", &account, &carbon("received", &friend)),
        Some(None)
    );
    assert_eq!(
        jingle_of("JMPC1", "ann@example.org", &account, &carbon("sent", propose)),
        Some(None)
    );
    assert_eq!(lock(&HANDED).len(), 2);
    let text =
        parse("<message xmlns='jabber:client' from='+15557778888@cheogram.com' type='chat'><body>hi</body></message>");
    assert_eq!(jingle_of("JMPC1", "ann@example.org", &account, &text), None);
}
