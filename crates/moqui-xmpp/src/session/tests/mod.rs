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

//! Sessions driven with recorded stanzas (the shapes Conversations, Monal, Dino and Gajim send, from their XEPs'
//! examples), against the in-memory backend of `fake.rs`.

pub(crate) mod fake;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use minidom::Element;
use serde_json::json;
use tokio::sync::mpsc;

use super::{Out, Session, Transport};
use crate::framing::Frame;
use crate::registry::Inbound;
use crate::scram::ClientExchange;
use crate::{fast, ns, Config, Server};
use fake::{Fake, FULL_JID, FULL_NODE, JANE_PASSWORD, JOHN_PASSWORD, SERVICE_REFUSED_NODE};

const EXPORTER: [u8; 32] = [9; 32];

fn server() -> (Arc<Server>, Arc<Fake>) {
    let mut config = Config::for_domain("moqui.local");
    config.software_version = "test".to_string();
    server_with(config)
}

fn server_with(config: Config) -> (Arc<Server>, Arc<Fake>) {
    let fake = Fake::new();
    let server = Server::new(config, Arc::clone(&fake) as Arc<dyn crate::backend::Backend>);
    let _ = fake.server.set(Arc::downgrade(&server));
    (server, fake)
}

/// A stanza as a client writes it in its stream (default namespace jabber:client).
fn stanza(xml: &str) -> Element {
    let wrapped: Element = format!("<s xmlns='jabber:client'>{xml}</s>").parse().expect("test XML");
    wrapped.children().next().cloned().expect("one element")
}

fn peer() -> IpAddr {
    "192.0.2.10".parse().unwrap()
}

struct Client {
    session: Session,
    rx: Option<mpsc::Receiver<Inbound>>,
}

impl Client {
    fn new(server: &Arc<Server>, transport: Transport, binding: Option<Vec<u8>>) -> Client {
        Client {
            session: Session::new(Arc::clone(server), peer(), transport, binding),
            rx: None,
        }
    }

    async fn open(&mut self) -> Vec<Element> {
        let header = BTreeMap::from([("to".to_string(), "moqui.local".to_string())]);
        self.session.on_frame(Frame::Open(header)).await;
        self.out()
    }

    async fn send(&mut self, xml: &str) -> Vec<Element> {
        self.session.on_frame(Frame::Element(stanza(xml))).await;
        self.out()
    }

    /// What the session wrote; its pushes taken first.
    fn out(&mut self) -> Vec<Element> {
        if self.rx.is_none() {
            self.rx = self.session.take_receiver();
        }
        self.session
            .take_out()
            .into_iter()
            .filter_map(|out| match out {
                Out::Element(element) => Some(element),
                _ => None,
            })
            .collect()
    }

    /// Handle the pushes waiting for the session, and return what it wrote.
    async fn pump(&mut self) -> Vec<Element> {
        let mut out = self.out();
        while let Some(inbound) = self.rx.as_mut().and_then(|rx| rx.try_recv().ok()) {
            self.session.on_inbound(inbound).await;
            out.extend(self.out());
        }
        out
    }
}

fn find<'a>(elements: &'a [Element], name: &str, namespace: &str) -> Option<&'a Element> {
    elements.iter().find(|element| element.is(name, namespace))
}

fn text_of(elements: &[Element]) -> String {
    elements
        .iter()
        .map(crate::framing::write)
        .collect::<Vec<_>>()
        .join("\n")
}

/// SASL2 with SCRAM (PLUS when the client has the exporter), Bind 2 with carbons and resumable stream management, and a
/// FAST token asked for. Returns the client and its token.
async fn sign_in(server: &Arc<Server>, username: &str, password: &str, tag: &str) -> (Client, String) {
    let mut client = Client::new(server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    let features = client.open().await;
    let auth = find(&features, "features", ns::STREAM).expect("features");
    assert!(
        crate::framing::write(auth).contains("SCRAM-SHA-256-PLUS"),
        "{}",
        text_of(&features)
    );
    let (mut scram, first) = ClientExchange::new(username, password, Some(EXPORTER.to_vec()));
    let challenge = client
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='SCRAM-SHA-256-PLUS'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'><software>Conversations</software></user-agent>\
             <bind xmlns='urn:xmpp:bind:0'><tag>{tag}</tag><enable xmlns='urn:xmpp:carbons:2'/>\
             <enable xmlns='urn:xmpp:sm:3' resume='true'/></bind>\
             <request-token xmlns='urn:xmpp:fast:0' mechanism='HT-SHA-256-EXPR'/></authenticate>",
            STANDARD.encode(first)
        ))
        .await;
    let challenge = find(&challenge, "challenge", ns::SASL2).expect("a challenge");
    let last = scram.respond(&STANDARD.decode(challenge.text()).unwrap()).unwrap();
    let out = client
        .send(&format!(
            "<response xmlns='urn:xmpp:sasl:2'>{}</response>",
            STANDARD.encode(last)
        ))
        .await;
    let success = find(&out, "success", ns::SASL2).unwrap_or_else(|| panic!("success: {}", text_of(&out)));
    let additional = STANDARD
        .decode(success.get_child("additional-data", ns::SASL2).unwrap().text())
        .unwrap();
    assert!(scram.verify(&additional), "the server proved it has the verifier");
    let bound = success.get_child("bound", ns::BIND2).expect("bound");
    assert!(bound.has_child("enabled", ns::SM));
    let token = success
        .get_child("token", ns::FAST)
        .expect("a FAST token")
        .attr("token")
        .unwrap()
        .to_string();
    (client, token)
}

#[tokio::test]
async fn starttls_comes_first_on_the_plain_port() {
    let (server, _) = server();
    let mut client = Client::new(&server, Transport::Tcp { tls: false }, None);
    let features = client.open().await;
    let features = find(&features, "features", ns::STREAM).expect("features");
    assert!(features
        .get_child("starttls", ns::TLS)
        .unwrap()
        .has_child("required", ns::TLS));
    assert!(!features.has_child("mechanisms", ns::SASL), "no mechanism before TLS");
    let refused = client
        .send("<iq type='get' id='1'><ping xmlns='urn:xmpp:ping'/></iq>")
        .await;
    assert!(
        find(&refused, "error", ns::STREAM).is_some(),
        "a stanza before TLS ends the stream"
    );

    let mut client = Client::new(&server, Transport::Tcp { tls: false }, None);
    client.open().await;
    client
        .session
        .on_frame(Frame::Element(
            "<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>".parse().unwrap(),
        ))
        .await;
    let outs = client.session.take_out();
    assert!(matches!(&outs[0], Out::Element(proceed) if proceed.is("proceed", ns::TLS)));
    assert!(matches!(outs[1], Out::StartTls));
    client.session.tls_started(Some(EXPORTER.to_vec()));
    let features = client.open().await;
    let text = text_of(&features);
    assert!(
        text.contains("SCRAM-SHA-256-PLUS") && text.contains("tls-exporter") && text.contains("PLAIN"),
        "{text}"
    );
    assert!(
        text.contains("HT-SHA-256-EXPR") && text.contains("urn:xmpp:bind:0"),
        "{text}"
    );
}

#[tokio::test]
async fn scram_plus_with_bind_2_then_fast_with_its_binding() {
    let (server, fake) = server();
    let (client, token) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Conversations").await;
    assert!(client
        .session
        .my_full()
        .starts_with("john.doe@moqui.local/Conversations."));

    // FAST: one round trip, bound to the TLS session; the server proves it had the token
    let mut again = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    again.open().await;
    let initial = fast::initial_response("john.doe", &token, &EXPORTER);
    let out = again
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-EXPR'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'/><fast xmlns='urn:xmpp:fast:0' count='1'/>\
             <bind xmlns='urn:xmpp:bind:0'><tag>Conversations</tag></bind></authenticate>",
            STANDARD.encode(initial)
        ))
        .await;
    let success = find(&out, "success", ns::SASL2).unwrap_or_else(|| panic!("{}", text_of(&out)));
    let additional = STANDARD
        .decode(success.get_child("additional-data", ns::SASL2).unwrap().text())
        .unwrap();
    assert_eq!(additional, fast::responder(&token, &EXPORTER));

    // the same token from another TLS session (no matching exporter) is refused, and counted against the source
    let mut stolen = Client::new(&server, Transport::Tcp { tls: true }, Some(vec![1; 32]));
    stolen.open().await;
    let out = stolen
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-EXPR'><initial-response>{}</initial-response>\
             <user-agent id='x'/></authenticate>",
            STANDARD.encode(fast::initial_response("john.doe", &token, &EXPORTER))
        ))
        .await;
    assert!(find(&out, "failure", ns::SASL2).is_some(), "{}", text_of(&out));
    assert_eq!(
        fake.state.lock().unwrap().fast.len(),
        1,
        "the account's token stays; nothing is locked"
    );
}

/// SEC-COM-101: a FAST token signs in only by the mechanism it was issued for: one asked for with channel binding is
/// refused without it, whatever count it names.
#[tokio::test]
async fn a_fast_token_is_taken_only_by_its_own_mechanism() {
    let (server, _fake) = server();
    let (_client, token) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Conversations").await;
    let mut unbound = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    unbound.open().await;
    let out = unbound
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-NONE'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'/><fast xmlns='urn:xmpp:fast:0' count='9'/></authenticate>",
            STANDARD.encode(fast::initial_response("john.doe", &token, &[]))
        ))
        .await;
    assert!(find(&out, "failure", ns::SASL2).is_some(), "{}", text_of(&out));
    assert!(find(&out, "success", ns::SASL2).is_none(), "{}", text_of(&out));
}

/// SEC-COM-11, SEC-COM-22: a SCRAM or FAST sign-in is put to the backend with the session's peer (which checks the
/// account's ipAllowed and records the sign-in), and each service call carries the peer; a refused sign-in fails.
#[tokio::test]
async fn a_verified_sign_in_is_checked_and_recorded_for_the_sessions_peer() {
    let (server, fake) = server();
    let (_client, token) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Conversations").await;
    {
        let state = fake.state.lock().unwrap();
        assert_eq!(
            state.sign_ins,
            vec![("john.doe".to_string(), peer(), Some("AP-U1".to_string()))]
        );
        assert!(!state.call_clients.is_empty() && state.call_clients.iter().all(|client| *client == peer()));
    }
    fake.state.lock().unwrap().refused_from.push(peer());

    let mut fast_client = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    fast_client.open().await;
    let out = fast_client
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-EXPR'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'/><fast xmlns='urn:xmpp:fast:0' count='5'/></authenticate>",
            STANDARD.encode(fast::initial_response("john.doe", &token, &EXPORTER))
        ))
        .await;
    assert!(find(&out, "failure", ns::SASL2).is_some(), "{}", text_of(&out));
    assert!(find(&out, "success", ns::SASL2).is_none(), "{}", text_of(&out));

    let mut scram_client = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    scram_client.open().await;
    let (mut scram, first) = ClientExchange::new("john.doe", JOHN_PASSWORD, Some(EXPORTER.to_vec()));
    let challenge = scram_client
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='SCRAM-SHA-256-PLUS'><initial-response>{}</initial-response>\
             </authenticate>",
            STANDARD.encode(first)
        ))
        .await;
    let challenge = find(&challenge, "challenge", ns::SASL2).expect("a challenge");
    let last = scram.respond(&STANDARD.decode(challenge.text()).unwrap()).unwrap();
    let out = scram_client
        .send(&format!(
            "<response xmlns='urn:xmpp:sasl:2'>{}</response>",
            STANDARD.encode(last)
        ))
        .await;
    assert!(find(&out, "failure", ns::SASL2).is_some(), "{}", text_of(&out));
    assert_eq!(
        fake.state.lock().unwrap().sign_ins.len(),
        1,
        "no refused sign-in is recorded"
    );
}

#[tokio::test]
async fn sasl_before_starttls_is_refused_on_the_plain_port() {
    let (server, _) = server();
    // a client whose STARTTLS offer was stripped on the way tries SCRAM in the clear
    let mut client = Client::new(&server, Transport::Tcp { tls: false }, None);
    client.open().await;
    let (_, first) = ClientExchange::new("john.doe", JOHN_PASSWORD, None);
    let out = client
        .send(&format!(
            "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='SCRAM-SHA-256'>{}</auth>",
            STANDARD.encode(first)
        ))
        .await;
    assert!(find(&out, "error", ns::STREAM).is_some(), "{}", text_of(&out));
    assert!(find(&out, "challenge", ns::SASL).is_none(), "{}", text_of(&out));
    assert!(client.session.is_closed());
}

#[tokio::test]
async fn revoking_the_app_password_ends_the_session_and_its_fast_token() {
    let (server, fake) = server();
    let (mut client, token) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Conversations").await;
    assert_eq!(client.session.credential.as_deref(), Some("AP-U1"));
    assert_eq!(
        fake.state.lock().unwrap().fast[0].4,
        "AP-U1",
        "the token goes with the app password"
    );
    client.session.tick().await;
    assert!(!client.session.is_closed(), "a valid sign-in goes on");

    fake.state.lock().unwrap().revoked.push("AP-U1".to_string());
    client.session.last_check = None;
    client.session.tick().await;
    let out = client.out();
    assert!(client.session.is_closed(), "{}", text_of(&out));
    assert!(text_of(&out).contains("not-authorized"), "{}", text_of(&out));

    // the token issued under it is refused, with the same parameters that worked before
    let mut again = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    again.open().await;
    let out = again
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-EXPR'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'/><fast xmlns='urn:xmpp:fast:0' count='1'/>\
             <bind xmlns='urn:xmpp:bind:0'><tag>Conversations</tag></bind></authenticate>",
            STANDARD.encode(fast::initial_response("john.doe", &token, &EXPORTER))
        ))
        .await;
    assert!(find(&out, "failure", ns::SASL2).is_some(), "{}", text_of(&out));
}

/// A client that starts one mechanism and goes on with another signs in, on this connection and the next ones.
#[tokio::test]
async fn a_client_may_change_its_mechanism_in_the_middle_of_a_sign_in() {
    let (server, _) = server();
    for _ in 0..8 {
        let mut client = Client::new(&server, Transport::Tcp { tls: true }, None);
        client.open().await;
        let (_, first) = ClientExchange::new("john.doe", JOHN_PASSWORD, None);
        let out = client
            .send(&format!(
                "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='SCRAM-SHA-256'>{}</auth>",
                STANDARD.encode(first)
            ))
            .await;
        assert!(find(&out, "challenge", ns::SASL).is_some(), "{}", text_of(&out));
        let plain = STANDARD.encode(format!("\0john.doe\0{JOHN_PASSWORD}"));
        let out = client
            .send(&format!(
                "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>"
            ))
            .await;
        assert!(find(&out, "success", ns::SASL).is_some(), "{}", text_of(&out));
        assert!(!client.session.auth.under_way());
    }
}

#[tokio::test]
async fn failed_sign_ins_block_the_source_not_the_account() {
    let (server, _) = server();
    for attempt in 0..6 {
        let mut client = Client::new(&server, Transport::Tcp { tls: true }, None);
        let features = client.open().await;
        if attempt == 5 {
            assert!(
                find(&features, "error", ns::STREAM).is_some(),
                "blocked: {}",
                text_of(&features)
            );
            break;
        }
        let plain = STANDARD.encode(b"\0john.doe\0wrong-password");
        let out = client
            .send(&format!(
                "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>"
            ))
            .await;
        assert!(find(&out, "failure", ns::SASL).is_some());
    }
    // the account still signs in from another address
    let mut other = Client::new(&server, Transport::Tcp { tls: true }, None);
    other.session.peer = "198.51.100.7".parse().unwrap();
    other.open().await;
    let plain = STANDARD.encode(format!("\0john.doe\0{JOHN_PASSWORD}"));
    let out = other
        .send(&format!(
            "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>"
        ))
        .await;
    assert!(find(&out, "success", ns::SASL).is_some(), "{}", text_of(&out));
    // RFC 6120: a new stream, then resource binding
    other.open().await;
    let out = other
        .send("<iq type='set' id='b1'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>gajim</resource></bind></iq>")
        .await;
    assert!(
        text_of(&out).contains("john.doe@moqui.local/gajim"),
        "{}",
        text_of(&out)
    );
}

#[tokio::test]
async fn a_room_message_reaches_the_other_member_and_reflects_with_its_id() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    for (client, nick) in [(&mut john, "john"), (&mut jane, "jane")] {
        let out = client
            .send(&format!(
                "<presence to='r1@rooms.moqui.local/{nick}'><x xmlns='http://jabber.org/protocol/muc'><history maxstanzas='0'/></x></presence>"
            ))
            .await;
        let text = text_of(&out);
        assert!(text.contains("code='110'"), "self-presence: {text}");
        assert!(
            text.contains("code='210'") == (nick == "john"),
            "john's nick is his username: {text}"
        );
        assert!(text.contains("<subject"), "{text}");
    }
    let out = john
        .send(
            "<message type='groupchat' to='r1@rooms.moqui.local' id='msg-1'><body>Hello &amp; welcome</body>\
               <origin-id xmlns='urn:xmpp:sid:0' id='msg-1'/></message>",
        )
        .await;
    assert!(out.is_empty(), "{}", text_of(&out));
    let reflected = john.pump().await;
    let reflected = find(&reflected, "message", ns::CLIENT).expect("the reflection");
    assert_eq!(reflected.attr("id"), Some("msg-1"));
    assert_eq!(reflected.attr("from"), Some("r1@rooms.moqui.local/john.doe"));
    let got = jane.pump().await;
    let got = find(&got, "message", ns::CLIENT).expect("jane gets it");
    assert_eq!(got.get_child("body", ns::CLIENT).unwrap().text(), "Hello & welcome");
    assert_eq!(got.get_child("stanza-id", ns::SID).unwrap().attr("id"), Some("1"));

    // a correction, a reaction and a reply, by stanza-id
    john.send(
        "<message type='groupchat' to='r1@rooms.moqui.local' id='msg-2'><body>Hello all</body>\
               <replace xmlns='urn:xmpp:message-correct:0' id='msg-1'/></message>",
    )
    .await;
    jane.send(
        "<message type='groupchat' to='r1@rooms.moqui.local' id='r-1'><reactions xmlns='urn:xmpp:reactions:0' id='1'>\
               <reaction>👍</reaction></reactions><store xmlns='urn:xmpp:hints'/></message>",
    )
    .await;
    let changes = text_of(&jane.pump().await);
    assert!(
        changes.contains("message-correct:0") && changes.contains("Hello all"),
        "{changes}"
    );
    assert!(changes.contains("<reaction>👍</reaction>"), "{changes}");

    // MAM over the room: two messages, paged one at a time from the end
    let out = jane
        .send(
            "<iq type='set' id='q1' to='r1@rooms.moqui.local'><query xmlns='urn:xmpp:mam:2' queryid='f27'>\
               <set xmlns='http://jabber.org/protocol/rsm'><max>1</max><before/></set></query></iq>",
        )
        .await;
    let results: Vec<&Element> = out.iter().filter(|el| el.is("message", ns::CLIENT)).collect();
    assert_eq!(results.len(), 1, "{}", text_of(&out));
    let fin = text_of(&out);
    assert!(
        fin.contains("<first>1</first>") || fin.contains("<first>2</first>"),
        "{fin}"
    );
}

/// A disappearing message (plans/archive/Comms-Messaging.md §18.3 phase 16) is in no XMPP history, though its room is served
/// now (its timer turned off), and a room with a timer has no history at all.
#[tokio::test]
async fn history_leaves_out_disappearing_messages_and_rooms_with_a_timer() {
    let (server, fake) = server();
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    {
        let mut state = fake.state.lock().unwrap();
        for room_id in ["r1", "TIMED"] {
            let room = state.rooms.iter_mut().find(|room| room.id == room_id).unwrap();
            for (seq, body, expires) in [(1_i64, "kept", None), (2, "gone soon", Some(1_800_000_000_000_i64))] {
                room.events.push(json!({"chatRoomId": room_id, "eventSeq": seq, "type": "message", "senderUserId": "U1",
                    "sentDate": 1_700_000_000_000_i64 + seq * 1000, "content": {}, "bodyText": body, "expireDate": expires}));
            }
        }
    }
    let out = jane
        .send("<iq type='set' id='q1' to='r1@rooms.moqui.local'><query xmlns='urn:xmpp:mam:2' queryid='a1'/></iq>")
        .await;
    let text = text_of(&out);
    assert!(text.contains("kept"), "{text}");
    assert!(!text.contains("gone soon"), "{text}");
    let out = jane
        .send("<iq type='set' id='q2' to='x-54494d4544@rooms.moqui.local'><query xmlns='urn:xmpp:mam:2' queryid='a2'/></iq>")
        .await;
    let text = text_of(&out);
    assert!(text.contains("item-not-found") && !text.contains("kept"), "{text}");
}

#[tokio::test]
async fn a_direct_message_goes_to_the_other_user_and_to_my_other_session_as_a_carbon() {
    let (server, _) = server();
    let (mut phone, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut laptop, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "laptop").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    for client in [&mut phone, &mut laptop, &mut jane] {
        client.send("<presence/>").await;
    }
    phone
        .send("<message type='chat' to='jane@moqui.local' id='d-1'><body>Lunch?</body><active xmlns='http://jabber.org/protocol/chatstates'/></message>")
        .await;
    let got = jane.pump().await;
    let got = find(&got, "message", ns::CLIENT).expect("jane gets it");
    assert_eq!(got.attr("from"), Some("john.doe@moqui.local"));
    assert_eq!(got.attr("id"), Some("d-1"));
    assert!(got.has_child("markable", ns::MARKERS));
    assert!(phone.pump().await.is_empty(), "not back to the session that sent it");
    let carbon = laptop.pump().await;
    let carbon = find(&carbon, "message", ns::CLIENT).expect("a carbon");
    assert!(carbon.has_child("sent", ns::CARBONS));

    // the roster now has the direct room's person
    let roster = text_of(
        &jane
            .send("<iq type='get' id='r'><query xmlns='jabber:iq:roster'/></iq>")
            .await,
    );
    assert!(roster.contains("john.doe@moqui.local"), "{roster}");
}

#[tokio::test]
async fn omemo_is_kept_as_it_came_and_moqui_s_encrypted_rooms_are_refused() {
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    jane.send("<presence/>").await;
    let omemo = "<encrypted xmlns='eu.siacs.conversations.axolotl'><header sid='27183'><key rid='31415'>BASE64</key>\
                 <iv>BASE64IV</iv></header><payload>CIPHERTEXT</payload></encrypted>";
    john.send(&format!(
        "<message type='chat' to='jane@moqui.local' id='o-1'>{omemo}\
                        <body>I sent you an OMEMO encrypted message</body></message>"
    ))
    .await;
    let got = jane.pump().await;
    let got = find(&got, "message", ns::CLIENT).expect("delivered");
    let payload = got
        .get_child("encrypted", ns::OMEMO_LEGACY)
        .expect("the ciphertext as it came");
    assert_eq!(
        payload.get_child("payload", ns::OMEMO_LEGACY).unwrap().text(),
        "CIPHERTEXT"
    );
    assert!(got.has_child("encryption", ns::EME));
    assert!(fake
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|call| call.ends_with("store#EncryptedMessage")));
    assert!(
        !fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|call| call.ends_with("send#Message")),
        "no plaintext path"
    );

    // a room with a bridge does not take it
    john.send("<presence to='bridged@rooms.moqui.local/john'><x xmlns='http://jabber.org/protocol/muc'/></presence>")
        .await;
    let out = john
        .send(&format!(
            "<message type='groupchat' to='bridged@rooms.moqui.local' id='o-2'>{omemo}</message>"
        ))
        .await;
    assert!(text_of(&out).contains("not-acceptable"), "{}", text_of(&out));

    // an end-to-end encrypted Moqui room is refused with its reason
    let out = john
        .send("<presence to='x-534543524554@rooms.moqui.local/john'><x xmlns='http://jabber.org/protocol/muc'/></presence>")
        .await;
    let text = text_of(&out);
    assert!(
        text.contains("not-acceptable") && text.contains("end-to-end encrypted"),
        "{text}"
    );

    // so is a room with disappearing messages (plans/archive/Comms-Messaging.md §18.3 phase 16): an XMPP client keeps what it gets
    let out = john
        .send(
            "<presence to='x-54494d4544@rooms.moqui.local/john'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
        )
        .await;
    let text = text_of(&out);
    assert!(
        text.contains("not-acceptable") && text.contains("disappearing messages"),
        "{text}"
    );
}

#[tokio::test]
async fn pep_keeps_omemo_device_lists_in_both_namespaces_and_notifies_who_asked() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    // jane's client says it wants device list notifications (XEP-0115, resolved by asking her client)
    let asked = jane
        .send("<presence><c xmlns='http://jabber.org/protocol/caps' hash='sha-1' node='https://dino.im' ver='abc='/></presence>")
        .await;
    let query = find(&asked, "iq", ns::CLIENT).expect("the server asks what the hash means");
    let id = query.attr("id").unwrap().to_string();
    jane.send(&format!(
        "<iq type='result' id='{id}' to='jane@moqui.local'><query xmlns='http://jabber.org/protocol/disco#info'>\
         <feature var='eu.siacs.conversations.axolotl.devicelist+notify'/><feature var='urn:xmpp:omemo:2:devices+notify'/></query></iq>"
    ))
    .await;
    for (node, payload) in [
        (
            "eu.siacs.conversations.axolotl.devicelist",
            "<list xmlns='eu.siacs.conversations.axolotl'><device id='27183'/></list>",
        ),
        (
            "urn:xmpp:omemo:2:devices",
            "<devices xmlns='urn:xmpp:omemo:2'><device id='27183'/></devices>",
        ),
    ] {
        let out = john
            .send(&format!(
                "<iq type='set' id='p-{node}'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='{node}'>\
                 <item id='current'>{payload}</item></publish><publish-options><x xmlns='jabber:x:data' type='submit'>\
                 <field var='FORM_TYPE' type='hidden'><value>http://jabber.org/protocol/pubsub#publish-options</value></field>\
                 <field var='pubsub#access_model'><value>open</value></field></x></publish-options></pubsub></iq>"
            ))
            .await;
        assert!(text_of(&out).contains("type='result'"), "{}", text_of(&out));
        let event = text_of(&jane.pump().await);
        assert!(
            event.contains("pubsub#event") && event.contains("27183"),
            "{node}: {event}"
        );
        let fetched = jane
            .send(&format!(
                "<iq type='get' id='g' to='john.doe@moqui.local'><pubsub xmlns='http://jabber.org/protocol/pubsub'>\
                 <items node='{node}'/></pubsub></iq>"
            ))
            .await;
        assert!(text_of(&fetched).contains("device id='27183'"), "{}", text_of(&fetched));
    }
    // a publish whose options differ from the node's is refused
    let out = john
        .send("<iq type='set' id='p2'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='urn:xmpp:omemo:2:devices'>\
               <item id='current'><devices xmlns='urn:xmpp:omemo:2'/></item></publish><publish-options>\
               <x xmlns='jabber:x:data' type='submit'><field var='FORM_TYPE' type='hidden'>\
               <value>http://jabber.org/protocol/pubsub#publish-options</value></field>\
               <field var='pubsub#access_model'><value>whitelist</value></field></x></publish-options></pubsub></iq>")
        .await;
    assert!(text_of(&out).contains("precondition-not-met"), "{}", text_of(&out));
}

/// User location (XEP-0080) is no PEP node (plans/archive/Location-Sharing.md §3.6): a publish is a location share's report,
/// refused with no share, nothing is stored or pushed as a PEP item, a location kept earlier is not served, and the
/// other PEP nodes work as before.
#[tokio::test]
async fn pep_refuses_the_user_location_node_and_keeps_the_others() {
    const GEOLOC: &str = "http://jabber.org/protocol/geoloc";
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    // jane's client asks for location and device list notifications
    let asked = jane
        .send("<presence><c xmlns='http://jabber.org/protocol/caps' hash='sha-1' node='https://dino.im' ver='abc='/></presence>")
        .await;
    let id = find(&asked, "iq", ns::CLIENT).unwrap().attr("id").unwrap().to_string();
    jane.send(&format!(
        "<iq type='result' id='{id}' to='jane@moqui.local'><query xmlns='http://jabber.org/protocol/disco#info'>\
         <feature var='{GEOLOC}+notify'/><feature var='urn:xmpp:omemo:2:devices+notify'/></query></iq>"
    ))
    .await;
    let mut wanted: Vec<String> = server
        .registry
        .sessions_of("U2")
        .iter()
        .flat_map(|entry| moqui_lib::sync::lock(&entry.notify).iter().cloned().collect::<Vec<_>>())
        .collect();
    wanted.sort();
    assert_eq!(
        wanted,
        [GEOLOC, "urn:xmpp:omemo:2:devices"],
        "the location interest is kept, for the location shares' notifications alone"
    );
    let calls = fake.state.lock().unwrap().calls.len();
    let out = text_of(
        &john
            .send(&format!(
                "<iq type='set' id='loc'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='{GEOLOC}'>\
                 <item id='current'><geoloc xmlns='{GEOLOC}'><lat>48.85</lat><lon>2.35</lon></geoloc></item>\
                 </publish></pubsub></iq>"
            ))
            .await,
    );
    // john has no location share with XMPP contacts: a client's setting alone starts nothing
    assert!(
        out.contains("type='error'") && out.contains("<not-allowed") && out.contains("type='cancel'"),
        "{out}"
    );
    assert_eq!(
        fake.state.lock().unwrap().calls[calls..],
        [crate::backend::services::LOCATION_REPORT],
        "only the location share's report is asked for, no PEP service"
    );
    assert!(!fake.state.lock().unwrap().pep.keys().any(|(_, node)| node == GEOLOC));
    assert!(!text_of(&jane.pump().await).contains("geoloc"), "nothing is pushed");
    // a location kept before the rule is not served, to its owner or to anyone else
    fake.state.lock().unwrap().pep.insert(
        ("U1".into(), GEOLOC.into()),
        (
            "open".into(),
            vec![(
                "current".into(),
                format!("<geoloc xmlns='{GEOLOC}'><lat>1</lat></geoloc>"),
            )],
        ),
    );
    // in any spelling: a case-insensitive collation would find the row by a variant of the name
    for (owner, node) in [
        (false, GEOLOC),
        (true, GEOLOC),
        (false, " HTTP://Jabber.org/protocol/GEOLOC "),
    ] {
        let (who, to) = if owner {
            (&mut john, "")
        } else {
            (&mut jane, " to='john.doe@moqui.local'")
        };
        let out = text_of(
            &who.send(&format!(
                "<iq type='get' id='g'{to}><pubsub xmlns='http://jabber.org/protocol/pubsub'><items node='{node}'/></pubsub></iq>"
            ))
            .await,
        );
        assert!(out.contains("<forbidden") && !out.contains("<lat>"), "{node}: {out}");
    }
    assert!(super::pep::refused_node("\tHttp://JABBER.org/protocol/geoloc\n"));
    assert!(super::pep::geoloc_node(" HTTP://jabber.org/protocol/GEOLOC"));
    assert!(!super::pep::refused_node("http://jabber.org/protocol/geoloc+notify"));
    // ASCII whitespace alone is trimmed, as the services trim it: U+FEFF is part of the name on both sides
    assert!(!super::pep::refused_node("\u{feff}http://jabber.org/protocol/geoloc"));
    // a node the services refuse is forbidden too, a publish, a fetch and its configuration, not an internal error or
    // item-not-found
    for request in [
        format!(
            "<iq type='get' id='r'><pubsub xmlns='http://jabber.org/protocol/pubsub#owner'><configure node='{SERVICE_REFUSED_NODE}'/></pubsub></iq>"
        ),
        format!(
            "<iq type='set' id='r'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='{SERVICE_REFUSED_NODE}'>\
             <item id='current'><data xmlns='urn:xmpp:test'/></item></publish></pubsub></iq>"
        ),
        format!(
            "<iq type='get' id='r'><pubsub xmlns='http://jabber.org/protocol/pubsub'><items node='{SERVICE_REFUSED_NODE}'/></pubsub></iq>"
        ),
    ] {
        let out = text_of(&john.send(&request).await);
        assert!(
            out.contains("<forbidden")
                && out.contains("type='auth'")
                && !out.contains("internal-server-error")
                && !out.contains("item-not-found"),
            "{request}: {out}"
        );
    }
    // an ordinary node is stored and pushed as before
    let out = text_of(
        &john
            .send(
                "<iq type='set' id='dev'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='urn:xmpp:omemo:2:devices'>\
                 <item id='current'><devices xmlns='urn:xmpp:omemo:2'><device id='31415'/></devices></item></publish></pubsub></iq>",
            )
            .await,
    );
    assert!(out.contains("type='result'"), "{out}");
    assert!(text_of(&jane.pump().await).contains("31415"));
}

/// jane's client asks for user location notifications (XEP-0115, resolved by asking it).
async fn wants_geoloc(client: &mut Client, ver: &str) {
    let asked = client
        .send(&format!(
            "<presence><c xmlns='http://jabber.org/protocol/caps' hash='sha-1' node='https://dino.im' ver='{ver}'/></presence>"
        ))
        .await;
    let id = find(&asked, "iq", ns::CLIENT).unwrap().attr("id").unwrap().to_string();
    client
        .send(&format!(
            "<iq type='result' id='{id}'><query xmlns='http://jabber.org/protocol/disco#info'>\
             <feature var='http://jabber.org/protocol/geoloc+notify'/></query></iq>"
        ))
        .await;
}

/// A session that first asks for user location notifications is sent each share's last stored position
/// (get#XmppLastPositions), as that share's push is, so a client that connects after a share's last report shows it; a
/// later caps answer that still asks for it is not sent them again (plans/archive/Location-Sharing.md §3.6).
#[tokio::test]
async fn a_session_that_first_asks_for_user_location_is_sent_each_shares_last_position() {
    let (server, fake) = server();
    fake.state.lock().unwrap().location_last.insert(
        "U2".to_string(),
        vec![
            json!({"shareId": "S9", "ownerUserId": "U1", "event": "position", "latitude": 48.8584,
            "longitude": 2.2945, "accuracy": 12, "observedDate": 1_795_774_530_000_i64,
            "thruDate": 1_900_000_000_000_i64}),
        ],
    );
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    // wants_geoloc's steps, keeping what the caps answer brings back
    let asked = jane
        .send("<presence><c xmlns='http://jabber.org/protocol/caps' hash='sha-1' node='https://dino.im' ver='last1='/></presence>")
        .await;
    let id = find(&asked, "iq", ns::CLIENT).unwrap().attr("id").unwrap().to_string();
    let mut got = jane
        .send(&format!(
            "<iq type='result' id='{id}'><query xmlns='http://jabber.org/protocol/disco#info'>\
             <feature var='http://jabber.org/protocol/geoloc+notify'/></query></iq>"
        ))
        .await;
    if find(&got, "message", ns::CLIENT).is_none() {
        got = jane.pump().await;
    }
    let event = find(&got, "message", ns::CLIENT).unwrap_or_else(|| panic!("an event: {}", text_of(&got)));
    assert_eq!(event.attr("from"), Some("john.doe@moqui.local"));
    let item = event
        .get_child("event", ns::PUBSUB_EVENT)
        .and_then(|event| event.get_child("items", ns::PUBSUB_EVENT))
        .filter(|items| items.attr("node") == Some(ns::GEOLOC))
        .and_then(|items| items.get_child("item", ns::PUBSUB_EVENT))
        .unwrap_or_else(|| panic!("a geoloc item: {}", text_of(&got)));
    assert_eq!(item.attr("id"), Some("share-S9"));
    let geoloc = item.get_child("geoloc", ns::GEOLOC).expect("its geoloc");
    let field = |name: &str| geoloc.get_child(name, ns::GEOLOC).map(Element::text);
    assert_eq!(field("lat").as_deref(), Some("48.8584"));
    assert_eq!(field("lon").as_deref(), Some("2.2945"));
    assert_eq!(fake.state.lock().unwrap().location_last_asked, ["U2"]);
    // asked again with user location still among the client's interests: nothing asked or sent again
    wants_geoloc(&mut jane, "last2=").await;
    assert!(!text_of(&jane.pump().await).contains("geoloc"));
    assert_eq!(fake.state.lock().unwrap().location_last_asked, ["U2"]);
}

fn geoloc_publish(id: &str, payload: &str) -> String {
    format!(
        "<iq type='set' id='{id}'><pubsub xmlns='http://jabber.org/protocol/pubsub'>\
         <publish node='http://jabber.org/protocol/geoloc'><item id='current'>{payload}</item></publish></pubsub></iq>"
    )
}

/// A user location publish (XEP-0080) is a report of the user's location share with XMPP contacts
/// (plans/archive/Location-Sharing.md §3.6): refused with no share, taken with one (its fields read and checked, the rest left
/// out), sent out to that share's contacts' sessions that asked for it, not to the owner's or another session; a stop
/// is no report; a value out of range, a payload that is not one and a report too soon are refused before or by the
/// service.
#[tokio::test]
async fn user_location_reports_the_share_with_xmpp_contacts_and_reaches_them_alone() {
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut john_desk, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "desk").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    // jane's tablet asked for no location notifications
    let (mut jane_tablet, _) = sign_in(&server, "jane", JANE_PASSWORD, "tablet").await;
    wants_geoloc(&mut jane, "loc1=").await;
    wants_geoloc(&mut john_desk, "loc2=").await;
    let fix = "<geoloc xmlns='http://jabber.org/protocol/geoloc'><accuracy>12</accuracy><alt>1609</alt>\
               <lat>48.8584</lat><lon>2.2945</lon><street>Champ de Mars</street>\
               <timestamp>2026-11-27T10:15:30Z</timestamp></geoloc>";

    // no share: refused, and nothing reaches anyone
    let out = text_of(&john.send(&geoloc_publish("l1", fix)).await);
    assert!(out.contains("<not-allowed") && out.contains("type='cancel'"), "{out}");
    assert!(!text_of(&jane.pump().await).contains("geoloc"));

    // with john's share to jane over XMPP: taken, with lat, lon, accuracy and the time only, and pushed to jane
    fake.state.lock().unwrap().location_share = Some(fake::LocationShare {
        audience: vec!["U2".to_string()],
        approximate: false,
    });
    let out = text_of(&john.send(&geoloc_publish("l2", fix)).await);
    assert!(out.contains("type='result'") && out.contains("id='current'"), "{out}");
    let report = fake.state.lock().unwrap().location_reports.last().cloned().unwrap();
    assert_eq!(
        report,
        json!({"latitude": "48.8584", "longitude": "2.2945", "accuracy": "12", "observedMillis": 1_795_774_530_000_i64}),
        "the fields XEP-0080 gives that a share takes, no street or altitude"
    );
    let got = jane.pump().await;
    let event = find(&got, "message", ns::CLIENT).unwrap_or_else(|| panic!("an event: {}", text_of(&got)));
    assert_eq!(event.attr("from"), Some("john.doe@moqui.local"));
    assert_eq!(event.attr("type"), Some("headline"));
    let geoloc = event
        .get_child("event", ns::PUBSUB_EVENT)
        .and_then(|event| event.get_child("items", ns::PUBSUB_EVENT))
        .filter(|items| items.attr("node") == Some(ns::GEOLOC))
        .and_then(|items| items.get_child("item", ns::PUBSUB_EVENT))
        .and_then(|item| item.get_child("geoloc", ns::GEOLOC))
        .unwrap_or_else(|| panic!("a geoloc item: {}", text_of(&got)));
    let field = |name: &str| geoloc.get_child(name, ns::GEOLOC).map(Element::text);
    assert_eq!(field("lat").as_deref(), Some("48.8584"));
    assert_eq!(field("lon").as_deref(), Some("2.2945"));
    assert_eq!(field("accuracy").as_deref(), Some("12"));
    assert_eq!(field("timestamp").as_deref(), Some("2026-11-27T10:15:30.000Z"));
    assert!(field("street").is_none() && field("alt").is_none());
    // the audience's sessions that asked alone: not jane's tablet, not john's own other session
    assert!(!text_of(&jane_tablet.pump().await).contains("geoloc"));
    assert!(!text_of(&john_desk.pump().await).contains("geoloc"));
    assert!(!text_of(&john.pump().await).contains("pubsub#event"));

    // the XEP's "stopped": answered, no report and nothing ended or pushed
    let calls = fake.state.lock().unwrap().location_reports.len();
    let out = text_of(
        &john
            .send(&geoloc_publish(
                "l3",
                "<geoloc xmlns='http://jabber.org/protocol/geoloc'/>",
            ))
            .await,
    );
    assert!(out.contains("type='result'"), "{out}");
    assert_eq!(fake.state.lock().unwrap().location_reports.len(), calls);
    assert!(!text_of(&jane.pump().await).contains("geoloc"));

    // checked before the service: out of range, no longitude, not a time, not a number, not a geoloc
    for payload in [
        "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>91</lat><lon>2</lon></geoloc>",
        "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>48</lat></geoloc>",
        "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>48</lat><lon>2</lon><timestamp>soon</timestamp></geoloc>",
        "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>NaN</lat><lon>2</lon></geoloc>",
        "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>48</lat><lon>2</lon><accuracy>-1</accuracy></geoloc>",
        "<place xmlns='urn:xmpp:test'><lat>48</lat><lon>2</lon></place>",
    ] {
        let out = text_of(&john.send(&geoloc_publish("bad", payload)).await);
        assert!(out.contains("<bad-request") && out.contains("invalid-payload"), "{payload}: {out}");
    }
    assert_eq!(
        fake.state.lock().unwrap().location_reports.len(),
        calls,
        "none reached the service"
    );

    // the service's own answers: too soon (its rate) and older than the last are answered as taken, so a client that
    // publishes on every move sees no error; a value it refuses is bad-request; a share that ended or went meanwhile,
    // or one another device sends, not-allowed
    for (answer, condition) in [
        (
            json!({"statusCode": 429, "reasonCode": "RATE_LIMITED", "retryAfterSeconds": 4}),
            "type='result'",
        ),
        (
            json!({"statusCode": 400, "reasonCode": "BEFORE_SHARE"}),
            "invalid-payload",
        ),
        (json!({"statusCode": 409, "reasonCode": "STALE"}), "type='result'"),
        (json!({"statusCode": 410, "reasonCode": "SHARE_ENDED"}), "<not-allowed"),
        (
            json!({"statusCode": 404, "reasonCode": "SHARE_NOT_FOUND"}),
            "<not-allowed",
        ),
        (json!({"statusCode": 409, "reasonCode": "OTHER_DEVICE"}), "<not-allowed"),
    ] {
        fake.state.lock().unwrap().location_answer = Some(answer);
        let out = text_of(&john.send(&geoloc_publish("l4", fix)).await);
        assert!(out.contains(condition), "{condition}: {out}");
    }
    assert!(
        !text_of(&jane.pump().await).contains("geoloc"),
        "nothing taken, nothing pushed"
    );
}

/// What goes out is what the share's audience may see (plans/archive/Location-Sharing.md §3.6): an approximate share's cell,
/// never the fix; a share that ends sends an empty item; a contact who blocked the owner gets nothing; and every other
/// request of the location node, generic PEP, stays refused without a service call.
#[tokio::test]
async fn user_location_goes_out_rounded_a_stop_is_an_empty_item_and_generic_pep_is_refused() {
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    wants_geoloc(&mut jane, "loc1=").await;
    fake.state.lock().unwrap().location_share = Some(fake::LocationShare {
        audience: vec!["U2".to_string()],
        approximate: true,
    });
    let out = text_of(
        &john
            .send(&geoloc_publish(
                "l1",
                "<geoloc xmlns='http://jabber.org/protocol/geoloc'><lat>48.85837</lat><lon>2.29448</lon>\
                 <accuracy>8</accuracy></geoloc>",
            ))
            .await,
    );
    assert!(out.contains("type='result'"), "{out}");
    let got = text_of(&jane.pump().await);
    assert!(
        got.contains("<lat>48.86</lat>")
            && got.contains("<lon>2.29</lon>")
            && got.contains("<accuracy>1000</accuracy>"),
        "{got}"
    );
    assert!(
        !got.contains("48.85837") && !got.contains("2.29448") && !got.contains("<accuracy>8<"),
        "{got}"
    );

    // the share ended (stopped, revoked or past its end): an empty item to its contacts
    let ended = |event: &str| {
        json!({"topic": format!("{}S1", crate::registry::LOCATION_TOPIC), "userIds": ["U2"],
            "message": {"shareId": "S1", "ownerUserId": "U1", "event": event}})
    };
    for event in ["ended", "revoked"] {
        server.registry.deliver_notice(&ended(event));
        let got = jane.pump().await;
        let item = find(&got, "message", ns::CLIENT)
            .and_then(|message| message.get_child("event", ns::PUBSUB_EVENT))
            .and_then(|event| event.get_child("items", ns::PUBSUB_EVENT))
            .and_then(|items| items.get_child("item", ns::PUBSUB_EVENT))
            .unwrap_or_else(|| panic!("{event}: {}", text_of(&got)));
        assert_eq!(item.attr("id"), Some("share-S1"));
        let geoloc = item.get_child("geoloc", ns::GEOLOC).expect("a geoloc");
        assert!(geoloc.children().next().is_none(), "{event}: an empty geoloc");
    }
    // a push of another kind, or with no owner, is not sent
    server
        .registry
        .deliver_notice(&json!({"topic": format!("{}S1", crate::registry::LOCATION_TOPIC),
        "userIds": ["U2"], "message": {"shareId": "S1", "ownerUserId": "U1", "event": "changed"}}));
    assert!(!text_of(&jane.pump().await).contains("geoloc"));

    // generic PEP on the location node: an items fetch, a retract, its configuration, a delete and a subscription,
    // each forbidden, no service called
    let calls = fake.state.lock().unwrap().calls.len();
    for request in [
        "<iq type='get' id='g' to='john.doe@moqui.local'><pubsub xmlns='http://jabber.org/protocol/pubsub'>\
         <items node='http://jabber.org/protocol/geoloc'/></pubsub></iq>",
        "<iq type='set' id='r'><pubsub xmlns='http://jabber.org/protocol/pubsub'><retract node='http://jabber.org/protocol/geoloc'>\
         <item id='current'/></retract></pubsub></iq>",
        "<iq type='get' id='c'><pubsub xmlns='http://jabber.org/protocol/pubsub#owner'>\
         <configure node='http://jabber.org/protocol/geoloc'/></pubsub></iq>",
        "<iq type='set' id='d'><pubsub xmlns='http://jabber.org/protocol/pubsub#owner'>\
         <delete node='http://jabber.org/protocol/geoloc'/></pubsub></iq>",
        // (a set to another user's PEP is not served at all)
        "<iq type='set' id='s'><pubsub xmlns='http://jabber.org/protocol/pubsub'>\
         <subscribe node='http://jabber.org/protocol/geoloc' jid='john.doe@moqui.local'/></pubsub></iq>",
    ] {
        let client = if request.contains("to='john.doe") { &mut jane } else { &mut john };
        let out = text_of(&client.send(request).await);
        assert!(out.contains("<forbidden") && out.contains("type='auth'"), "{request}: {out}");
    }
    assert_eq!(fake.state.lock().unwrap().calls.len(), calls, "no service is called");
}

/// A share's end by its time goes out from the session at its tick, not at the services' hourly clean; an extension
/// moves it; a contact who blocked the owner gets nothing; and the owner's own sessions are told by a headline the first
/// time their XMPP app's location feeds a share (plans/archive/Location-Sharing.md §3.6).
#[tokio::test]
async fn user_location_ends_at_its_time_a_blocked_owner_reaches_nothing_and_the_owner_is_told() {
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    wants_geoloc(&mut jane, "loc1=").await;
    let push = |event: &str, thru: i64| {
        json!({"topic": format!("{}S7", crate::registry::LOCATION_TOPIC), "userIds": ["U2", "U1"],
            "message": {"shareId": "S7", "ownerUserId": "U1", "event": event, "thruDate": thru, "latitude": 48.85,
                "longitude": 2.35, "accuracy": 20, "observedDate": 1_800_000_000_000_i64,
                "text": "Your XMPP app's location is shared with jane@moqui.local until 15:30"}})
    };
    let empty_item = |got: &[Element]| {
        got.last()
            .filter(|message| message.is("message", ns::CLIENT))
            .and_then(|message| message.get_child("event", ns::PUBSUB_EVENT))
            .and_then(|event| event.get_child("items", ns::PUBSUB_EVENT))
            .and_then(|items| items.get_child("item", ns::PUBSUB_EVENT))
            .and_then(|item| item.get_child("geoloc", ns::GEOLOC))
            .is_some_and(|geoloc| geoloc.children().next().is_none())
    };
    server.registry.deliver_notice(&push("position", 1_800_000_060_000));
    assert!(text_of(&jane.pump().await).contains("<lat>48.85</lat>"));
    // the owner's own session gets no geoloc of their own share
    assert!(!text_of(&john.pump().await).contains("geoloc"));
    // before its end nothing; an extension moves the end; at the new end the empty item, once
    jane.session.geoloc_expire(1_800_000_059_999).await;
    assert!(jane.out().is_empty());
    server.registry.deliver_notice(&push("changed", 1_800_000_120_000));
    assert!(jane.pump().await.is_empty(), "a change sends nothing");
    jane.session.geoloc_expire(1_800_000_060_000).await;
    assert!(jane.out().is_empty(), "extended");
    jane.session.geoloc_expire(1_800_000_120_000).await;
    let got = jane.out();
    assert!(empty_item(&got), "{}", text_of(&got));
    jane.session.geoloc_expire(1_800_000_180_000).await;
    assert!(jane.out().is_empty(), "sent once");
    // a share stopped before its end is not ended again at its time
    server.registry.deliver_notice(&push("position", 1_800_000_240_000));
    server.registry.deliver_notice(&push("ended", 0));
    assert!(empty_item(&jane.pump().await));
    jane.session.geoloc_expire(1_800_000_240_000).await;
    assert!(jane.out().is_empty());

    // the owner told the first time their XMPP app's location feeds a share; a contact is not
    server.registry.deliver_notice(&push("feeding", 1_800_000_240_000));
    let told = john.pump().await;
    let headline = find(&told, "message", ns::CLIENT).unwrap_or_else(|| panic!("a headline: {}", text_of(&told)));
    assert_eq!(headline.attr("type"), Some("headline"));
    assert_eq!(headline.attr("from"), Some("moqui.local"));
    assert!(headline
        .get_child("body", ns::CLIENT)
        .is_some_and(|body| body.text().contains("shared with jane@moqui.local until 15:30")));
    assert!(jane.pump().await.is_empty());

    // jane blocked john: nothing of his reaches her, not a position, not an end
    fake.state
        .lock()
        .unwrap()
        .blocks
        .insert("U2".to_string(), vec!["john.doe@moqui.local".to_string()]);
    let (mut jane_tablet, _) = sign_in(&server, "jane", JANE_PASSWORD, "tablet").await;
    wants_geoloc(&mut jane_tablet, "loc2=").await;
    server.registry.deliver_notice(&push("position", 1_800_000_300_000));
    assert!(!text_of(&jane_tablet.pump().await).contains("geoloc"));
    jane_tablet.session.geoloc_expire(1_800_000_300_000).await;
    assert!(jane_tablet.out().is_empty());
}

/// A session keeps its block list; a change of the people blocked, in chat or another session, is pushed as a `blocks`
/// notice and the list is read again (plans/archive/Data-Model-Review.md, fault S9).
#[tokio::test]
async fn a_blocks_notice_makes_a_session_read_its_block_list_again() {
    let (server, fake) = server();
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    let ask = "<iq type='get' id='b'><blocklist xmlns='urn:xmpp:blocking'/></iq>";
    assert!(!text_of(&jane.send(ask).await).contains("john.doe@moqui.local"));
    fake.state
        .lock()
        .unwrap()
        .blocks
        .insert("U2".to_string(), vec!["john.doe@moqui.local".to_string()]);
    // kept until told
    assert!(!text_of(&jane.send(ask).await).contains("john.doe@moqui.local"));
    server
        .registry
        .deliver_notice(&json!({"topic": "chatUser:U2", "userIds": ["U2"], "message": {"kind": "blocks"}}));
    jane.pump().await;
    assert!(text_of(&jane.send(ask).await).contains("john.doe@moqui.local"));
}

/// SEC-COM-20: a publish, a block or a push registration the services refuse past a cap is `resource-constraint`.
#[tokio::test]
async fn a_request_past_a_users_cap_is_a_resource_constraint() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    for request in [
        format!(
            "<iq type='set' id='full'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='{FULL_NODE}'>\
             <item id='current'><data xmlns='urn:xmpp:test'/></item></publish></pubsub></iq>"
        ),
        format!("<iq type='set' id='full'><block xmlns='urn:xmpp:blocking'><item jid='{FULL_JID}'/></block></iq>"),
        format!("<iq type='set' id='full'><enable xmlns='urn:xmpp:push:0' jid='{FULL_JID}' node='n'/></iq>"),
    ] {
        let out = text_of(&john.send(&request).await);
        assert!(
            out.contains("type='error'") && out.contains("resource-constraint") && out.contains("type='wait'"),
            "{request}: {out}"
        );
    }
}

#[tokio::test]
async fn every_advertised_feature_answers() {
    // TURN on for XMPP (xmpp-server@turn-enabled), so external services (XEP-0215) are advertised too
    let mut config = Config::for_domain("moqui.local");
    config.software_version = "test".to_string();
    config.turn_enabled = true;
    let (server, _) = server_with(config);
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    // the probe of each feature the server and the account advertise; none may answer service-unavailable
    let probes: &[(&str, &str)] = &[
        (ns::DISCO_INFO, "<iq type='get' id='a'><query xmlns='http://jabber.org/protocol/disco#info'/></iq>"),
        (ns::DISCO_ITEMS, "<iq type='get' id='a'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>"),
        (ns::PING, "<iq type='get' id='a'><ping xmlns='urn:xmpp:ping'/></iq>"),
        (ns::VERSION, "<iq type='get' id='a'><query xmlns='jabber:iq:version'/></iq>"),
        (ns::CARBONS, "<iq type='set' id='a'><enable xmlns='urn:xmpp:carbons:2'/></iq>"),
        (ns::BLOCKING, "<iq type='get' id='a'><blocklist xmlns='urn:xmpp:blocking'/></iq>"),
        (ns::EXTDISCO, "<iq type='get' id='a'><services xmlns='urn:xmpp:extdisco:2'/></iq>"),
        (ns::PUSH, "<iq type='set' id='a'><enable xmlns='urn:xmpp:push:0' jid='push.example.org' node='n'/></iq>"),
        (ns::ROSTER, "<iq type='get' id='a'><query xmlns='jabber:iq:roster'/></iq>"),
        (ns::VCARD, "<iq type='get' id='a'><vCard xmlns='vcard-temp'/></iq>"),
        (ns::MAM, "<iq type='set' id='a'><query xmlns='urn:xmpp:mam:2'/></iq>"),
        (ns::PUBSUB, "<iq type='set' id='a'><pubsub xmlns='http://jabber.org/protocol/pubsub'><publish node='urn:xmpp:avatar:metadata'>\
            <item id='x'><metadata xmlns='urn:xmpp:avatar:metadata'/></item></publish></pubsub></iq>"),
        (ns::MUC, "<iq type='get' id='a' to='rooms.moqui.local'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>"),
        (ns::UPLOAD, "<iq type='get' id='a' to='upload.moqui.local'><request xmlns='urn:xmpp:http:upload:0' filename='a.jpg' size='1000' content-type='image/jpeg'/></iq>"),
    ];
    let advertised: Vec<&str> = crate::features::SERVER
        .iter()
        .chain(crate::features::ACCOUNT)
        .chain(crate::features::ROOMS)
        .chain(crate::features::UPLOAD)
        .copied()
        .filter(|var| crate::features::offered(&server.config(), var))
        .filter(|var| {
            !var.starts_with("http://jabber.org/protocol/pubsub#") && *var != ns::MAM_EXTENDED && *var != ns::SID
        })
        .collect();
    assert!(advertised.contains(&ns::EXTDISCO));
    for var in advertised {
        let Some((_, probe)) = probes.iter().find(|(probed, _)| *probed == var) else {
            panic!("no probe for the advertised feature {var}");
        };
        let out = john.send(probe).await;
        let text = text_of(&out);
        assert!(text.contains("type='result'"), "{var}: {text}");
    }
    let info = text_of(&john.send("<iq type='get' id='i' to='upload.moqui.local'><query xmlns='http://jabber.org/protocol/disco#info'/></iq>").await);
    assert!(info.contains("max-file-size"), "{info}");
    let ice = text_of(
        &john
            .send("<iq type='get' id='e'><services xmlns='urn:xmpp:extdisco:2'/></iq>")
            .await,
    );
    assert!(
        ice.contains("turn.moqui.local") && ice.contains("restricted='true'"),
        "{ice}"
    );
    let slot = text_of(&john.send("<iq type='get' id='u' to='upload.moqui.local'><request xmlns='urn:xmpp:http:upload:0' filename='a.jpg' size='1000'/></iq>").await);
    assert!(slot.contains("https://moqui.local/xmpp-upload/tok123/a.jpg"), "{slot}");
    let big = text_of(&john.send("<iq type='get' id='u2' to='upload.moqui.local'><request xmlns='urn:xmpp:http:upload:0' filename='a.bin' size='999999999'/></iq>").await);
    assert!(big.contains("file-too-large"), "{big}");
}

/// The features a server's service discovery answers.
async fn disco_features(client: &mut Client) -> Vec<String> {
    let out = client
        .send("<iq type='get' id='d' to='moqui.local'><query xmlns='http://jabber.org/protocol/disco#info'/></iq>")
        .await;
    let query = find(&out, "iq", ns::CLIENT)
        .and_then(|iq| iq.get_child("query", ns::DISCO_INFO))
        .unwrap_or_else(|| panic!("{}", text_of(&out)));
    query
        .children()
        .filter(|child| child.name() == "feature")
        .filter_map(|child| child.attr("var").map(str::to_string))
        .collect()
}

/// ASVS 13.4.6: a server with no version to give, as the host makes it, does not say it answers for one and refuses the
/// query.
#[tokio::test]
async fn with_no_version_to_give_the_version_query_is_refused() {
    let (server, _) = server_with(Config::for_domain("moqui.local"));
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let features = disco_features(&mut john).await;
    assert!(features.iter().any(|var| var == ns::PING), "{features:?}");
    assert!(!features.iter().any(|var| var == ns::VERSION), "{features:?}");
    let answer = john
        .send("<iq type='get' id='a'><query xmlns='jabber:iq:version'/></iq>")
        .await;
    let text = text_of(&answer);
    assert!(
        text.contains("service-unavailable") && !text.contains("Moqui"),
        "{text}"
    );
}

#[tokio::test]
async fn turn_for_xmpp_is_off_by_default_and_then_neither_advertised_nor_issued() {
    // off (xmpp-server@turn-enabled false, the default): the server's features have no XEP-0215, and a client that asks
    // anyway gets an empty list, without the TURN service being asked
    let (server, fake) = server();
    assert!(!server.config().turn_enabled);
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let features = disco_features(&mut john).await;
    assert!(features.iter().any(|var| var == ns::DISCO_INFO), "{features:?}");
    assert!(!features.iter().any(|var| var == ns::EXTDISCO), "{features:?}");
    // what is advertised is what `features::offered` lets through, so the advertise check covers it
    let offered: Vec<&str> = crate::features::SERVER
        .iter()
        .copied()
        .filter(|var| crate::features::offered(&server.config(), var))
        .collect();
    assert_eq!(features, offered);
    let ice = text_of(
        &john
            .send("<iq type='get' id='e'><services xmlns='urn:xmpp:extdisco:2'/></iq>")
            .await,
    );
    assert!(ice.contains("type='result'") && !ice.contains("<service "), "{ice}");
    assert!(!fake
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|call| call == crate::backend::services::ICE_SERVERS));

    // on: advertised, and the service's list handed on (the service itself refuses external users and a user past
    // the hour's rate, with an empty list: XmppServices.spec.js)
    let mut config = Config::for_domain("moqui.local");
    config.turn_enabled = true;
    let (server, _) = server_with(config);
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    assert!(disco_features(&mut john).await.iter().any(|var| var == ns::EXTDISCO));
    let ice = text_of(
        &john
            .send("<iq type='get' id='e'><services xmlns='urn:xmpp:extdisco:2'/></iq>")
            .await,
    );
    assert!(ice.contains("turn.moqui.local"), "{ice}");
}

/// Settings the server takes while it runs (plans/archive/Runtime-Config.md RC8) reach the next session, while an open one
/// keeps what it started with; the domain and the rooms' and uploads' domains stay the server's own.
#[tokio::test]
async fn settings_taken_while_running_reach_the_next_session_and_the_domain_stays() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let mut changed = Config::for_domain("other.local");
    changed.turn_enabled = true;
    changed.resume_timeout = std::time::Duration::from_secs(60);
    server.apply(changed);
    let config = server.config();
    assert!(config.turn_enabled);
    assert_eq!(config.resume_timeout, std::time::Duration::from_secs(60));
    assert_eq!(
        (
            config.domain.as_str(),
            config.rooms_domain.as_str(),
            config.upload_domain.as_str()
        ),
        ("moqui.local", "rooms.moqui.local", "upload.moqui.local")
    );
    assert!(
        !disco_features(&mut john).await.iter().any(|var| var == ns::EXTDISCO),
        "the open session keeps its own settings"
    );
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    assert!(disco_features(&mut jane).await.iter().any(|var| var == ns::EXTDISCO));
}

/// The salt the server gives an unknown user in the SCRAM challenge.
async fn decoy_salt(server: &Arc<Server>, username: &str) -> String {
    let mut client = Client::new(server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    client.open().await;
    let (_, first) = ClientExchange::new(username, "not-a-password", Some(EXPORTER.to_vec()));
    let out = client
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='SCRAM-SHA-256-PLUS'><initial-response>{}</initial-response></authenticate>",
            STANDARD.encode(first)
        ))
        .await;
    let challenge = find(&out, "challenge", ns::SASL2).unwrap_or_else(|| panic!("{}", text_of(&out)));
    let text = String::from_utf8(STANDARD.decode(challenge.text()).unwrap()).unwrap();
    text.split(',')
        .find_map(|part| part.strip_prefix("s="))
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn an_unknown_users_salt_is_the_same_from_a_restarted_server_with_the_same_key() {
    // xmpp-server@scram-decoy-key: two servers (a restart, or two nodes) with the same key give an unknown name the same salt;
    // another key gives another
    let config = |key: &[u8]| {
        let mut config = Config::for_domain("moqui.local");
        config.decoy_key = key.to_vec();
        config
    };
    let (first, _) = server_with(config(b"the deployment's decoy key"));
    let (restarted, _) = server_with(config(b"the deployment's decoy key"));
    let (other, _) = server_with(config(b"another deployment's key"));
    let salt = decoy_salt(&first, "nobody").await;
    assert_eq!(salt, decoy_salt(&restarted, "nobody").await);
    assert_ne!(salt, decoy_salt(&other, "nobody").await);
    assert_ne!(salt, decoy_salt(&first, "somebody.else").await);
    // the account lookup takes a name without case and XEP-0106 escaped, so an unknown name's salt does too (else the
    // spellings of a name would tell an unknown one from a real one, whose salt is the same for every spelling)
    assert_eq!(salt, decoy_salt(&first, "NoBody").await);
    assert_eq!(
        decoy_salt(&first, "no body").await,
        decoy_salt(&first, "No\\20Body").await
    );
}

/// Stanzas for other servers, kept.
struct Recorder(Arc<std::sync::Mutex<Vec<Element>>>);

impl crate::Outbound for Recorder {
    fn send(&self, stanza: Element) -> Result<(), String> {
        self.0.lock().unwrap().push(stanza);
        Ok(())
    }
}

#[tokio::test]
async fn a_detached_session_pushes_a_text_free_notice_to_the_app_server() {
    let fake = Fake::new();
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let server = Server::with_outbound(
        Config::for_domain("moqui.local"),
        Arc::clone(&fake) as Arc<dyn crate::backend::Backend>,
        Box::new(Recorder(Arc::clone(&sent))),
    );
    let _ = fake.server.set(Arc::downgrade(&server));
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    john.send("<presence/>").await;
    let enabled = john
        .send("<iq type='set' id='push1'><enable xmlns='urn:xmpp:push:0' jid='p2.siacs.eu' node='eeaeb5b1'>\
               <x xmlns='jabber:x:data' type='submit'><field var='FORM_TYPE'><value>http://jabber.org/protocol/pubsub#publish-options</value></field>\
               <field var='secret'><value>s3cr3t</value></field></x></enable></iq>")
        .await;
    assert!(text_of(&enabled).contains("type='result'"), "{}", text_of(&enabled));
    assert!(john.session.detach(), "resumable, so it waits");
    jane.send("<message type='chat' to='john.doe@moqui.local' id='p-1'><body>The secret plan</body></message>")
        .await;
    jane.send("<message type='chat' to='john.doe@moqui.local' id='p-2'><body>Another</body></message>")
        .await;
    john.pump().await;
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "one notice a minute");
    let notice = crate::framing::write(&sent[0]);
    assert!(
        notice.contains("to='p2.siacs.eu'") && notice.contains("node='eeaeb5b1'") && notice.contains("s3cr3t"),
        "{notice}"
    );
    assert!(
        notice.contains("urn:xmpp:push:summary") && !notice.contains("secret plan") && !notice.contains("jane"),
        "{notice}"
    );
}

#[tokio::test]
async fn stream_management_counts_and_resumes_inside_sasl2() {
    let (server, _) = server();
    let (mut john, token) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    john.send("<presence/>").await;
    jane.send("<presence/>").await;
    let ack = text_of(&john.send("<r xmlns='urn:xmpp:sm:3'/>").await);
    assert!(ack.contains("h='1'"), "one stanza handled: {ack}");
    let id = john.session.resumable().expect("resumable");
    // the connection drops; the session waits, detached, taking its pushes as unacknowledged stanzas
    assert!(john.session.detach());
    let old = std::mem::replace(
        &mut john.session,
        Session::new(Arc::clone(&server), peer(), Transport::Tcp { tls: true }, None),
    );
    let mut old = old;
    if let Some(rx) = john.rx.take() {
        old.give_receiver(rx);
    }
    let (handover_tx, handover_rx) = tokio::sync::oneshot::channel();
    assert!(server.registry.detach(&id, "U1", handover_tx));
    jane.send("<message type='chat' to='john.doe@moqui.local' id='while-away'><body>Still there?</body></message>")
        .await;
    let waiter = tokio::spawn(async move {
        let mut old = old;
        let mut rx = old.take_receiver().unwrap();
        let inbound = rx.recv().await.unwrap();
        old.on_inbound(inbound).await;
        old.take_out();
        old.give_receiver(rx);
        let reply: tokio::sync::oneshot::Sender<Box<Session>> = handover_rx.await.unwrap();
        let _ = reply.send(Box::new(old));
    });
    // a new connection: FAST, and resume in the same round trip
    let mut again = Client::new(&server, Transport::Tcp { tls: true }, Some(EXPORTER.to_vec()));
    again.open().await;
    let initial = fast::initial_response("john.doe", &token, &EXPORTER);
    let out = again
        .send(&format!(
            "<authenticate xmlns='urn:xmpp:sasl:2' mechanism='HT-SHA-256-EXPR'><initial-response>{}</initial-response>\
             <user-agent id='d4565fa7-4d72-4749-b3d3-740edbf87770'/><resume xmlns='urn:xmpp:sm:3' previd='{id}' h='0'/></authenticate>",
            STANDARD.encode(initial)
        ))
        .await;
    assert!(out.is_empty(), "the resumed session answers");
    waiter.await.unwrap();
    let resumed = again.session.auth.swap.take().expect("the detached session");
    let mut resumed = *resumed;
    let out: Vec<Element> = resumed
        .take_out()
        .into_iter()
        .filter_map(|out| match out {
            Out::Element(element) => Some(element),
            _ => None,
        })
        .collect();
    let text = text_of(&out);
    assert!(text.contains("resumed") && text.contains("Still there?"), "{text}");
}

#[tokio::test]
async fn resumption_is_bounded_per_user_and_by_what_was_kept() {
    let (server, _) = server();
    for n in 0..crate::registry::DETACHED_PER_USER {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        assert!(server.registry.detach(&format!("sm{n}"), "U1", tx));
    }
    let (tx, _rx) = tokio::sync::oneshot::channel();
    assert!(
        !server.registry.detach("one-more", "U1", tx),
        "past the limit a dropped session ends"
    );
    let (tx, _rx) = tokio::sync::oneshot::channel();
    assert!(server.registry.detach("jane", "U2", tx), "another user's is kept");

    // a client that never acknowledges: once stanzas are let go, the session cannot be resumed
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Monal").await;
    assert!(john.session.resumable().is_some());
    for n in 0..1001 {
        john.session
            .send(stanza(&format!("<message to='john.doe@moqui.local' id='m{n}'/>")));
    }
    assert!(john.session.resumable().is_none());
    assert!(!john.session.detach(), "not kept to resume with stanzas missing");
}

#[test]
fn an_upload_is_logged_by_its_file_name_not_its_token() {
    let url = "https://chat.example.com/xmpp-upload/S3cr3tT0ken/photo.jpg";
    let logged = super::chat::upload_file_name(url);
    assert_eq!(logged, "photo.jpg");
    assert!(!logged.contains("S3cr3tT0ken"));
}

/// SEC-COM-24: a name that is no account's asks for SCRAM verifiers as a user's does (it gets none), so the decoy's
/// challenge takes the same service calls.
#[tokio::test]
async fn an_unknown_name_asks_for_verifiers_as_a_user_does() {
    let (server, fake) = server();
    decoy_salt(&server, "nobody").await;
    let calls = fake.state.lock().unwrap().calls.clone();
    assert!(
        calls.iter().any(|call| call == crate::backend::services::SCRAM),
        "{calls:?}"
    );
}

/// SEC-COM-19, SEC-COM-93: another user's routed stanzas are not queued for a detached session at all: a sender sees
/// it offline (an iq to its full JID is answered service-unavailable), and one queued before it detached is dropped, so no flood fills
/// its unacknowledged stanzas; a chat notice afterwards is still kept for the resumption.
#[tokio::test]
async fn another_users_flood_does_not_end_a_detached_sessions_resumption() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "Monal").await;
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    john.send("<presence/>").await;
    jane.send("<presence/>").await;
    john.pump().await;
    let full = john.session.my_full();
    assert!(john.session.detach());
    let before = john.session.unacked();
    let body = "x".repeat(250 * 1024);
    let answer = jane
        .send(&format!(
            "<iq to='{full}' type='get' id='f-sent'><query xmlns='jabber:iq:version'/></iq>"
        ))
        .await;
    assert!(
        text_of(&answer).contains("service-unavailable"),
        "{full}: {}",
        text_of(&answer)
    );
    for n in 0..40 {
        // queued before the session detached
        john.session
            .on_routed(stanza(&format!(
                "<message from='jane@moqui.local/laptop' type='headline' id='f{n}'><body>{body}</body></message>"
            )))
            .await;
    }
    john.pump().await;
    assert_eq!(john.session.unacked(), before, "nothing of the flood is kept");
    jane.send("<message type='chat' to='john.doe@moqui.local' id='legit'><body>Lunch?</body></message>")
        .await;
    john.pump().await;
    assert!(
        john.session.unacked() > before,
        "the chat notice is kept for the resumption"
    );
    assert!(john.session.resumable().is_some(), "still resumable");
}

/// SEC-COM-19, SEC-COM-93: a detached session is not kept another user's location positions, which no archive holds,
/// so a share's reports cannot fill its unacknowledged stanzas; the end of a share whose position it was sent still is.
#[tokio::test]
async fn a_detached_session_keeps_no_location_positions_but_a_shown_shares_end() {
    let (server, _) = server();
    let (mut jane, _) = sign_in(&server, "jane", JANE_PASSWORD, "laptop").await;
    wants_geoloc(&mut jane, "loc1=").await;
    let push = |share: &str, event: &str| {
        json!({"topic": format!("{}{share}", crate::registry::LOCATION_TOPIC), "userIds": ["U2"],
            "message": {"shareId": share, "ownerUserId": "U1", "event": event, "thruDate": 1_900_000_000_000_i64,
                "latitude": 48.85, "longitude": 2.35, "observedDate": 1_800_000_000_000_i64}})
    };
    server.registry.deliver_notice(&push("S1", "position"));
    assert!(text_of(&jane.pump().await).contains("<lat>48.85</lat>"));
    assert!(jane.session.detach());
    let before = jane.session.unacked();
    for _ in 0..50 {
        server.registry.deliver_notice(&push("S1", "position"));
    }
    server.registry.deliver_notice(&push("S2", "position"));
    server.registry.deliver_notice(&push("S2", "ended"));
    jane.pump().await;
    assert_eq!(
        jane.session.unacked(),
        before,
        "no position, nor the end of a share never shown"
    );
    server.registry.deliver_notice(&push("S1", "ended"));
    jane.pump().await;
    assert_eq!(jane.session.unacked(), before + 1, "the shown share's end");
    assert!(jane.session.resumable().is_some());
}

/// A server that federates, its stanzas for other servers kept.
fn federated() -> (Arc<Server>, Arc<Fake>, Arc<std::sync::Mutex<Vec<Element>>>) {
    let fake = Fake::new();
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut config = Config::for_domain("moqui.local");
    config.federation = true;
    let server = Server::with_outbound(
        config,
        Arc::clone(&fake) as Arc<dyn crate::backend::Backend>,
        Box::new(Recorder(Arc::clone(&sent))),
    );
    let _ = fake.server.set(Arc::downgrade(&server));
    (server, fake, sent)
}

fn sent_text(sent: &std::sync::Mutex<Vec<Element>>) -> Vec<String> {
    sent.lock().unwrap().iter().map(crate::framing::write).collect()
}

#[tokio::test]
async fn a_message_to_a_remote_jid_goes_into_its_conversation_and_its_answer_comes_from_that_jid() {
    let (server, fake, sent) = federated();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    john.send("<presence/>").await;
    john.send("<message type='chat' to='Friend@Remote.test/phone' id='r-1'><body>Hi there</body></message>")
        .await;
    let room = {
        let state = fake.state.lock().unwrap();
        let (id, jid) = state
            .remote_rooms
            .iter()
            .next()
            .map(|(id, jid)| (id.clone(), jid.clone()))
            .expect("a conversation");
        assert_eq!(jid, "friend@remote.test");
        let room = state.rooms.iter().find(|room| room.id == id).unwrap();
        assert_eq!(room.events.len(), 1, "kept, to go out through federation's bridge");
        id
    };
    assert!(
        sent.lock().unwrap().is_empty(),
        "a kept message leaves through the bridge, not as it came"
    );

    // a chat state is not kept: it goes to the other server as it is, from the session's full JID
    john.send("<message type='chat' to='friend@remote.test/phone'><composing xmlns='http://jabber.org/protocol/chatstates'/></message>")
        .await;
    let out = sent_text(&sent);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("from='john.doe@moqui.local/phone") && out[0].contains("composing"),
        "{out:?}"
    );

    // the remote's answer, stored as an external actor's, comes from its JID
    fake.message_from_remote(&room, "Hello back");
    let got = john.pump().await;
    let got = find(&got, "message", ns::CLIENT).expect("the answer");
    assert_eq!(got.attr("from"), Some("friend@remote.test"));
    assert_eq!(got.attr("type"), Some("chat"));
    assert_eq!(
        got.get_child("body", ns::CLIENT).map(Element::text).as_deref(),
        Some("Hello back")
    );
}

#[tokio::test]
async fn without_federation_a_remote_jid_is_refused() {
    let (server, _) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let refused = text_of(
        &john
            .send("<message type='chat' to='friend@remote.test' id='r-2'><body>Hi</body></message>")
            .await,
    );
    assert!(refused.contains("remote-server-not-found"), "{refused}");
}

#[tokio::test]
async fn the_roster_keeps_remote_jids_their_subscriptions_go_out_and_presence_goes_to_subscribers() {
    let (server, fake, sent) = federated();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    john.send("<presence/>").await;
    let set = text_of(
        &john
            .send("<iq type='set' id='rs1'><query xmlns='jabber:iq:roster'><item jid='friend@remote.test' name='Friend'/></query></iq>")
            .await,
    );
    assert!(
        set.contains("jid='friend@remote.test'") && set.contains("type='result'"),
        "pushed and answered: {set}"
    );
    john.send("<presence type='subscribe' to='friend@remote.test'/>").await;
    let out = sent_text(&sent);
    assert!(
        out.iter().any(|s| s.contains("type='subscribe'")
            && s.contains("from='john.doe@moqui.local'")
            && !s.contains("/phone")),
        "a subscription goes from the bare JID: {out:?}"
    );
    assert!(fake
        .state
        .lock()
        .unwrap()
        .subscriptions
        .iter()
        .any(|(_, jid, kind)| jid == "friend@remote.test" && kind == "subscribe"));

    // once the contact may see the user's presence, it goes to them
    for item in fake.state.lock().unwrap().remote_roster.iter_mut() {
        item.2 = "from".to_string();
    }
    let roster = text_of(
        &john
            .send("<iq type='get' id='rg'><query xmlns='jabber:iq:roster'/></iq>")
            .await,
    );
    assert!(
        roster.contains("friend@remote.test") && roster.contains("subscription='from'"),
        "{roster}"
    );
    sent.lock().unwrap().clear();
    john.send("<presence><show>away</show></presence>").await;
    let out = sent_text(&sent);
    assert!(
        out.iter()
            .any(|s| s.contains("to='friend@remote.test'") && s.contains("<show>away</show>")),
        "{out:?}"
    );

    // an iq to another server goes as it is
    sent.lock().unwrap().clear();
    john.send("<iq type='get' to='friend@remote.test/phone' id='q1'><query xmlns='http://jabber.org/protocol/disco#info'/></iq>")
        .await;
    let out = sent_text(&sent);
    assert!(
        out.len() == 1 && out[0].contains("from='john.doe@moqui.local/phone"),
        "{out:?}"
    );
}

#[tokio::test]
async fn a_localpart_beginning_with_plus_is_a_numbers_never_a_users() {
    let (server, fake) = server();
    let (mut john, _) = sign_in(&server, "john.doe", JOHN_PASSWORD, "phone").await;
    let calls_before = fake.state.lock().unwrap().calls.len();
    let refused = text_of(
        &john
            .send("<message type='chat' to='+15550100001@moqui.local' id='n-1'><body>Hi</body></message>")
            .await,
    );
    assert!(refused.contains("item-not-found"), "{refused}");
    let users_asked = fake.state.lock().unwrap().calls[calls_before..]
        .iter()
        .any(|call| call.contains("get#Users"));
    assert!(!users_asked, "a number's JID is never looked up as a user");
}
