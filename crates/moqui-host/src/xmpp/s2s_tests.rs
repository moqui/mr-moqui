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

use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use moqui_xmpp::backend::{Backend, BoxFuture, CallError, Caller};
use moqui_xmpp::{Place, Router};

use super::{DialbackSecret, HostRouter, S2sBind};

fn bind_of(given: &[(&str, &str)]) -> (Option<S2sBind>, Vec<String>) {
    bind_with(given, "")
}

fn bind_with(given: &[(&str, &str)], dialback_secret: &str) -> (Option<S2sBind>, Vec<String>) {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| (format!("xmpp-server@{name}"), (*value).to_string()))
        .collect();
    let mut problems = Vec::new();
    let bind = S2sBind::of(
        &|selector: &str| conf.get(selector).cloned().unwrap_or_default(),
        "127.0.0.1",
        dialback_secret,
        &mut problems,
    );
    (bind, problems)
}

/// Off unless its switch is on; on, the s2s port binds its own host, else the client ports' shared one, and a secret
/// left as the conf ships it counts as none (S2s::new makes one for the process).
#[test]
fn federation_is_on_by_its_switch_with_its_port_and_secret() {
    assert_eq!(bind_of(&[("s2s-port", "5269")]).0, None);
    let (bind, problems) = bind_with(&[("s2s-enabled", "true"), ("s2s-port", "5269")], "CHANGEME");
    let bind = bind.expect("on");
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(bind.listen, Some(("127.0.0.1".to_string(), 5269)));
    assert_eq!(bind.dialback_secret, DialbackSecret::default());
    assert_eq!(
        (bind.rate, bind.burst, bind.max_domains, bind.idle_seconds),
        (50, 500, 1000, 600)
    );
    assert!(!bind.allow_internal && !bind.require_valid_certs);
    let (bind, _) = bind_with(
        &[
            ("s2s-enabled", "true"),
            ("s2s-port", "15269"),
            ("s2s-host", "::1"),
            ("s2s-require-valid-certs", "true"),
        ],
        "a secret",
    );
    let bind = bind.expect("on");
    assert_eq!(bind.listen, Some(("::1".to_string(), 15269)));
    assert_eq!(bind.dialback_secret, DialbackSecret(b"a secret".to_vec()));
    assert!(bind.require_valid_certs);
    assert_eq!(
        format!("{:?}", bind.dialback_secret),
        "DialbackSecret(set)",
        "never printed"
    );
}

/// An empty port federates outbound only; one that is not a port, or a number that is not one, is named and the
/// rest goes on (failure tolerance).
#[test]
fn a_setting_that_is_not_what_it_should_be_is_named() {
    let (bind, problems) = bind_of(&[("s2s-enabled", "true"), ("s2s-port", "")]);
    assert_eq!(bind.expect("on").listen, None);
    assert!(problems.is_empty());
    let (bind, problems) = bind_of(&[("s2s-enabled", "true"), ("s2s-port", "lots"), ("s2s-rate", "fast")]);
    let bind = bind.expect("on");
    assert_eq!(bind.listen, None);
    assert_eq!(bind.rate, 50);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].starts_with("xmpp-server@s2s-port lots is not a port"),
        "{problems:?}"
    );
}

/// The answer to an iq this node asked goes to the request that waits for it, once, by whom it was sent to and its
/// id; another server's answer with the same id does not.
#[test]
fn an_answer_goes_to_the_request_that_asked() {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let domains = ["chat.example".to_string(), "rooms.chat.example".to_string()];
    let router = HostRouter::new(&domains, runtime.handle().clone(), 2);
    let (answer, answered) = mpsc::channel();
    router
        .pending
        .lock()
        .unwrap()
        .insert(("cheogram.com".to_string(), "c1".to_string()), answer);
    let from_other: moqui_xmpp::minidom::Element =
        "<iq xmlns='jabber:client' type='result' id='c1' from='other.example' to='+15550100001@chat.example'/>"
            .parse()
            .unwrap();
    router.route("other.example", from_other, Place::default());
    assert!(answered.recv_timeout(Duration::from_millis(20)).is_err());
    let from_gateway: moqui_xmpp::minidom::Element =
        "<iq xmlns='jabber:client' type='result' id='c1' from='Cheogram.com' to='+15550100001@chat.example'/>"
            .parse()
            .unwrap();
    router.route("cheogram.com", from_gateway, Place::default());
    let xml = answered.recv_timeout(Duration::from_millis(20)).expect("the answer");
    assert!(xml.contains("c1") && xml.contains("result"), "{xml}");
    assert!(router.pending.lock().unwrap().is_empty());
}

/// A backend that keeps what it is asked and takes everything.
struct Asked(std::sync::Mutex<mpsc::Sender<serde_json::Value>>);

impl Backend for Asked {
    fn call(
        &self,
        _caller: Caller,
        _client: std::net::IpAddr,
        _service: &str,
        parameters: serde_json::Value,
    ) -> BoxFuture<'_, Result<serde_json::Value, CallError>> {
        self.0.lock().unwrap().send(parameters).unwrap();
        Box::pin(async { Ok(serde_json::json!({"outcome": "accepted"})) })
    }

    fn sign_in(
        &self,
        _username: &str,
        _client: std::net::IpAddr,
        _credential: Option<&str>,
    ) -> BoxFuture<'_, Result<(), CallError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Which message a correction or a retraction is about goes with it to the service that decides.
#[test]
fn a_change_names_its_message() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let domains = ["chat.example".to_string(), "rooms.chat.example".to_string()];
    let router = HostRouter::new(&domains, runtime.handle().clone(), 2);
    let (asked, calls) = mpsc::channel();
    assert!(router.backend.set(Arc::new(Asked(asked.into()))).is_ok());
    let about = |to: &str, kind: &str, change: &str| {
        let stanza = format!(
            "<message xmlns='jabber:client' type='{kind}' id='c2' from='bob@b.example/phone' to='{to}'><body>Now</body>{change}</message>"
        );
        router.route("b.example", stanza.parse().unwrap(), Place::default());
        let call = calls.recv_timeout(Duration::from_secs(5)).expect("a call");
        ["replaceId", "retractId"].map(|name| call[name].as_str().unwrap_or_default().to_string())
    };
    let corrects = "<replace xmlns='urn:xmpp:message-correct:0' id='m1'/>";
    let retracts = "<retract xmlns='urn:xmpp:message-retract:1' id='m1'/>";
    assert_eq!(about("ann@chat.example", "chat", corrects), ["m1", ""]);
    assert_eq!(about("ann@chat.example", "chat", retracts), ["", "m1"]);
    assert_eq!(about("ann@chat.example", "chat", ""), ["", ""]);
}

/// What a room tells someone on another server (XEP-0045): they were taken out (an outcast, status 301), the room no
/// longer takes other servers (322), or a moderator invites them.
#[test]
fn a_room_tells_a_remote_member_of_their_removal_its_closing_and_an_invitation() {
    let (room, person) = ("family@rooms.a.example", "bob@b.example/phone");
    let notice = |kind: &str| super::room_notice(kind, room, person, "Bob", "ann@a.example").expect(kind);
    for (kind, affiliation, status) in [("removed", "outcast", "301"), ("closed", "none", "322")] {
        let presence = notice(kind);
        assert_eq!(presence.attr("type"), Some("unavailable"));
        assert_eq!(presence.attr("from"), Some("family@rooms.a.example/Bob"));
        assert_eq!(presence.attr("to"), Some(person));
        let x = presence.get_child("x", moqui_xmpp::ns::MUC_USER).unwrap();
        let item = x.get_child("item", moqui_xmpp::ns::MUC_USER).unwrap();
        assert_eq!(item.attr("affiliation"), Some(affiliation));
        assert!(x.children().any(|child| child.attr("code") == Some(status)));
    }
    let invite = notice("invite");
    assert_eq!((invite.name(), invite.attr("from")), ("message", Some(room)));
    let x = invite.get_child("x", moqui_xmpp::ns::MUC_USER).unwrap();
    let from = x.get_child("invite", moqui_xmpp::ns::MUC_USER).unwrap().attr("from");
    assert_eq!(from, Some("ann@a.example"));
}

/// A room passes an occupant's message to each of the others with the text and links it took, the marks that go with
/// them (a reply, a correction, a retraction) and nothing else; one who joins gets the occupants, their own presence and the subject.
#[test]
fn a_room_passes_on_a_message_and_answers_a_join() {
    let room = "family@rooms.a.example";
    let answer = |stanza: &str, answer: serde_json::Value| {
        let stanza: moqui_xmpp::minidom::Element = stanza.parse().unwrap();
        let mut sent = Vec::new();
        super::room_answer(&stanza, room, &answer, &mut |out| sent.push(out));
        sent
    };
    let occupants = serde_json::json!([{"jid": "bob@b.example/phone", "nick": "Bob"}, {"jid": "cat@c.example/desk", "nick": "Cat"}]);
    let sent = answer(
        "<message xmlns='jabber:client' type='groupchat' id='m1' from='bob@b.example/phone' to='family@rooms.a.example'>\
            <body>as I wrote</body><subject>no</subject><reply xmlns='urn:xmpp:reply:0' id='r1' to='family@rooms.a.example/Cat'/>\
            <replace xmlns='urn:xmpp:message-correct:0' id='m0'/><retract xmlns='urn:xmpp:message-retract:1' id='m0'/><other xmlns='urn:example:other'/></message>",
        serde_json::json!({"outcome": "reflect", "nick": "Bob", "occupantList": occupants, "body": "as I wrote",
            "oobList": ["https://b.example/f.png"]}),
    );
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].attr("to"), Some("cat@c.example/desk"));
    for copy in &sent {
        assert_eq!(
            (copy.attr("from"), copy.attr("id")),
            (Some("family@rooms.a.example/Bob"), Some("m1"))
        );
        assert_eq!(
            copy.get_child("body", moqui_xmpp::ns::CLIENT).unwrap().text(),
            "as I wrote"
        );
        assert!(copy.has_child("reply", moqui_xmpp::ns::REPLY) && copy.has_child("replace", moqui_xmpp::ns::CORRECT));
        assert!(copy.has_child("retract", moqui_xmpp::ns::RETRACT) && copy.has_child("x", moqui_xmpp::ns::OOB));
        assert_eq!(copy.children().count(), 5);
    }
    // the changes that waited for a message go after it, from who made them
    let sent = answer(
        "<message xmlns='jabber:client' type='groupchat' id='m2' from='bob@b.example/phone' to='family@rooms.a.example'><body>hi</body></message>",
        serde_json::json!({"outcome": "reflect", "nick": "Bob", "occupantList": occupants, "body": "hi", "changeList": [
            {"nick": "Bobby", "id": "m3", "body": "hello", "replaceId": "m2"}, {"nick": "Bob", "id": "m4", "body": "gone", "retractId": "m2"}]}),
    );
    let ids: Vec<Option<&str>> = sent.iter().map(|copy| copy.attr("id")).collect();
    assert_eq!(ids, ["m2", "m2", "m3", "m3", "m4", "m4"].map(Some));
    let named = |copy: &moqui_xmpp::minidom::Element, name: &str, namespace: &str| {
        copy.get_child(name, namespace)
            .and_then(|child| child.attr("id"))
            .map(str::to_string)
    };
    assert_eq!(sent[2].attr("from"), Some("family@rooms.a.example/Bobby"));
    assert_eq!(sent[3].attr("to"), Some("cat@c.example/desk"));
    assert_eq!(
        named(&sent[2], "replace", moqui_xmpp::ns::CORRECT).as_deref(),
        Some("m2")
    );
    assert_eq!(
        named(&sent[4], "retract", moqui_xmpp::ns::RETRACT).as_deref(),
        Some("m2")
    );
    let joined = answer(
        "<presence xmlns='jabber:client' from='cat@c.example/desk' to='family@rooms.a.example/Cat'/>",
        serde_json::json!({"outcome": "joined", "occupantList": occupants, "subject": "Us"}),
    );
    let from: Vec<Option<&str>> = joined.iter().map(|stanza| stanza.attr("from")).collect();
    assert_eq!(
        from,
        [
            Some("family@rooms.a.example/Bob"),
            Some("family@rooms.a.example/Cat"),
            Some(room)
        ]
    );
}

/// Behind an edge node a stanza is taken from the domain its stream was for, unless an administrator blocked it, and
/// nothing goes to a blocked domain.
#[test]
fn a_queued_stanza_is_taken_from_its_streams_domain_unless_that_is_blocked() {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let out = crate::xmpp::wire::EdgeOut::start(context.factory());
    let wire = crate::xmpp::wire::Wire::Edge(std::sync::Arc::clone(&out));
    let router = HostRouter::new(&["chat.example".to_string()], runtime.handle().clone(), 1);
    router.attach(wire.clone());
    let message: moqui_xmpp::minidom::Element =
        "<message xmlns='jabber:client' from='Ann@Other.example/phone' to='bob@chat.example'><body>hi</body></message>"
            .parse()
            .unwrap();
    assert_eq!(router.takes_from("other.example", &message), Ok(()));
    assert!(!wire.is_blocked("other.example"));
    out.blocks.set(["other.example".to_string()]);
    assert!(router.takes_from("other.example", &message).is_err());
    assert!(wire.is_blocked("rooms.other.example"));
    out.blocks.set([]);
    assert_eq!(router.takes_from("other.example", &message), Ok(()));
}
