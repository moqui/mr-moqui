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
//! carbon, archived), and a send going to the session of the node that holds the account, or tried again elsewhere.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use moqui_core::service::chat_bridge::{BridgeInfo, ChatBridgeAdapter, DeliveryKind, DeliveryOutcome, DeliveryRequest};
use moqui_lib::sync::lock;
use moqui_xmpp::minidom::Element;
use serde_json::json;
use tokio::sync::mpsc;

use super::{stanza_of, JmpClientAdapter, Login, Running};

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
        reaction_key: None,
        rich: None,
        location: None,
        text_form: None,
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
    // this node holds it: the message goes to the session's outbox, to the gateway, from the account
    let (outbox, mut inbox) = mpsc::unbounded_channel();
    lock(&adapter.inner.sessions).insert(
        "JMPC1".to_string(),
        Running {
            outbox,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        },
    );
    let outcome = adapter.deliver(&bridge, &bot_request());
    assert!(matches!(outcome, DeliveryOutcome::Accepted { .. }), "{outcome:?}");
    let sent = inbox.try_recv().expect("the session's outbox has it");
    assert_eq!(sent.attr("to"), Some("cheogram.com"));
    assert_eq!(sent.attr("from"), Some("ann@example.org"));
    assert_eq!(
        sent.get_child("body", moqui_xmpp::ns::CLIENT)
            .map(Element::text)
            .as_deref(),
        Some("balance")
    );
}
