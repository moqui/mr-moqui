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

//! An mr-moqui app's own radio (plans/archive/Chat-Mesh.md §4.7, CM9) from the server's side: Ann's fake radio as an
//! app's, alice's registered address. The app's line (`<room>~<ref> text`) posts as alice with the `clientRef`
//! `mesh.<ref>` and is answered `~<ref> <eventSeq> <tag>`, so the app's later send over IP (`send#Message` with the
//! full `clientRef`) is a duplicate, as is a line for a message the app sent over IP first; and
//! `MeshServices.file#DirectMessages`, the messages two apps carried radio to radio with no server, filed once: the
//! sender's own filing their message, verified, the other member's a report posted as the reporter.

use super::*;

/// The reference an app's line carries for `client_ref`: the first 10 hex digits of its SHA-256.
fn reference(client_ref: &str) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, client_ref.as_bytes());
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        .get(..10)
        .unwrap()
        .to_string()
}

/// The `clientRef` of the room's message `seq`.
fn client_ref_of(bed: &Bed, room: &str, seq: &str) -> String {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", text(room))
        .eq("eventSeq", Value::I64(seq.parse().unwrap()))
        .one()
        .unwrap()
        .and_then(|row| row.get("clientRef").map(to_plain_string))
        .unwrap_or_default()
}

/// The `content.mesh` of the room's message `seq`.
fn mesh_of(bed: &Bed, room: &str, seq: &str) -> serde_json::Value {
    let _authz = bed.ctx.disable_authz();
    let content = bed
        .facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", text(room))
        .eq("eventSeq", Value::I64(seq.parse().unwrap()))
        .one()
        .unwrap()
        .and_then(|row| row.get("contentJson").map(to_plain_string))
        .unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&content).unwrap()["mesh"].clone()
}

#[test]
fn an_apps_line_posts_with_its_short_ref_and_its_send_over_ip_is_a_duplicate() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("follow ops");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    let r = reference("h0123456789abcdef");
    bed.say(&format!("1~{r} running late"));
    let heard = bed.heard();
    assert_eq!(heard.len(), 1, "{heard:?}");
    let (seq, tag) = heard[0]
        .strip_prefix(&format!("~{r} "))
        .and_then(|rest| rest.split_once(' '))
        .unwrap_or_else(|| panic!("an acknowledgement: {heard:?}"));
    let (seq, tag) = (seq.to_string(), tag.to_string());
    assert_eq!(tag, "1");
    assert_eq!(
        bed.messages(&bed.room),
        vec![("alice".to_string(), "running late".to_string())]
    );
    assert_eq!(client_ref_of(&bed, &bed.room, &seq), format!("mesh.{r}"));
    // the same line again (the app's retry): the same message
    bed.say(&format!("1~{r} running late"));
    assert_eq!(bed.heard(), vec![format!("~{r} {seq} 1")]);
    assert_eq!(bed.messages(&bed.room).len(), 1);
    // the app's send over IP once it returns: a duplicate, and the message takes the full clientRef
    login("alice");
    let sent = ok(
        &format!("{CHAT}.send#Message"),
        &[
            ("chatRoomId", text(&bed.room)),
            ("body", text("<p>running late</p>")),
            ("clientRef", text("h0123456789abcdef")),
        ],
    );
    assert_eq!(out_text(&sent, "duplicate"), "true");
    assert_eq!(out_text(&sent, "eventSeq"), seq);
    assert_eq!(bed.messages(&bed.room).len(), 1, "one message");
    assert_eq!(client_ref_of(&bed, &bed.room, &seq), "h0123456789abcdef");
    // another send with that clientRef: still the one message
    let again = ok(
        &format!("{CHAT}.send#Message"),
        &[
            ("chatRoomId", text(&bed.room)),
            ("body", text("<p>running late</p>")),
            ("clientRef", text("h0123456789abcdef")),
        ],
    );
    assert_eq!(out_text(&again, "eventSeq"), seq);
    assert_eq!(bed.messages(&bed.room).len(), 1);
}

#[test]
fn a_line_for_a_message_sent_over_ip_first_is_that_message() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("follow ops");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    // the app's send over IP went, and its answer was cut off
    login("alice");
    let sent = ok(
        &format!("{CHAT}.send#Message"),
        &[
            ("chatRoomId", text(&bed.room)),
            ("body", text("<p>at the gate</p>")),
            ("clientRef", text("hIpFirst01")),
        ],
    );
    let seq = out_text(&sent, "eventSeq");
    // so it went again by mesh: answered with the message sent over IP, not posted again
    let r = reference("hIpFirst01");
    bed.say(&format!("1~{r} at the gate"));
    assert_eq!(bed.heard(), vec![format!("~{r} {seq} 1")]);
    assert_eq!(
        bed.messages(&bed.room),
        vec![("alice".to_string(), "at the gate".to_string())]
    );
    // its clientRef stays the app's own
    assert_eq!(client_ref_of(&bed, &bed.room, &seq), "hIpFirst01");
}

#[test]
fn an_apps_line_names_a_room_by_its_id_and_an_encrypted_room_is_not_carried() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let r = reference("c1");
    bed.say(&format!("#{}~{r} on my way", bed.room));
    assert_eq!(bed.heard().len(), 1);
    assert_eq!(
        bed.messages(&bed.room),
        vec![("alice".to_string(), "on my way".to_string())]
    );
    assert_eq!(
        bed.count("moqui.chat.MeshFollow", &[("chatRoomId", text(&bed.room))]),
        1,
        "followed, so its messages come back"
    );
    // the same line heard again: answered as the first was while its room is followed, and followed anew by none
    let sent = u32::try_from(now() / 1000).unwrap() + 5;
    let line = format!("#{}~{r3} and again", bed.room, r3 = reference("c3"));
    let answered = bed.hears_at(sent, &line);
    assert_eq!(answered.len(), 1);
    assert_eq!(bed.hears_at(sent, &line), answered);
    assert_eq!(bed.hears_at(sent + 1, "unfollow 1"), vec!["Unfollowed 1 Ops"]);
    assert_eq!(bed.hears_at(sent, &line), Vec::<String>::new());
    assert_eq!(bed.messages(&bed.room).len(), 2);
    assert_eq!(bed.count("moqui.chat.MeshFollow", &[("thruDate", Value::Null)]), 0);
    // an encrypted room is not carried on the mesh
    login("alice");
    let secret = out_text(
        &ok(
            &format!("{CHAT}.create#Room"),
            &[
                ("roomTypeEnumId", text("private")),
                ("roomName", text("Secret")),
                ("memberUserIdList", Value::List(vec![text("bob")])),
            ],
        ),
        "chatRoomId",
    );
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatRoom")
            .unwrap()
            .eq("chatRoomId", text(&secret))
            .update_all(vec![("encrypted".to_string(), text("Y"))])
            .unwrap();
    }
    let r2 = reference("c2");
    bed.say(&format!("#{secret}~{r2} hush"));
    assert_eq!(bed.heard(), vec![format!("~{r2} no encryptedRoom")]);
    // a tag no follow has, and no text
    bed.say(&format!("7~{r2} anyone?"));
    assert_eq!(bed.heard(), vec![format!("~{r2} no noTag")]);
    bed.say(&format!("1~{r2}"));
    assert_eq!(bed.heard(), vec![format!("~{r2} no empty")]);
    assert!(bed.messages(&secret).is_empty());
}

#[test]
fn an_apps_line_from_a_key_linked_to_no_one_is_refused() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.grant("ChatBridgeAdmin");
    login("alice");
    ok(
        &format!("{MESH}.add#ExternalMember"),
        &[
            ("chatBridgeId", text(BRIDGE)),
            ("externalKey", text(&key_of(&bed.ann).to_hex())),
            ("displayName", text("Ann outside")),
            ("chatRoomId", text(&bed.room)),
        ],
    );
    bed.say(&format!("1~{} hello", reference("x")));
    assert_eq!(bed.heard(), vec![REFUSED]);
    assert!(bed.messages(&bed.room).is_empty());
}

#[test]
fn a_line_is_read_as_an_apps_only_with_its_exact_first_word() {
    use super::super::line::AppRoom;
    assert_eq!(
        parse("12~0123456789 hi there"),
        Line::AppPost {
            room: AppRoom::Tag(12),
            reference: "0123456789".to_string(),
            text: "hi there".to_string(),
        }
    );
    assert_eq!(
        parse("#100234~abcdef0123 hi"),
        Line::AppPost {
            room: AppRoom::Id("100234".to_string()),
            reference: "abcdef0123".to_string(),
            text: "hi".to_string(),
        }
    );
    assert_eq!(
        parse("0~abcdef0123"),
        Line::AppPost {
            room: AppRoom::Tag(0),
            reference: "abcdef0123".to_string(),
            text: String::new(),
        }
    );
    // a person's line: no reference, a short or upper-case one, a long tag, nothing before the ~
    for line in [
        "1 hi ~abc",
        "1~abcdef012 hi",
        "1~ABCDEF0123 hi",
        "1234~abcdef0123 hi",
        "~abcdef0123 hi",
        "#~abcdef0123 hi",
    ] {
        assert!(
            !matches!(parse(line), Line::AppPost { .. }),
            "{line:?} is not an app's line"
        );
    }
}

/// A registered address of `user`, key `key`, with no radio behind it (what filing reads).
fn address(bed: &Bed, id: &str, user: &str, key: &str) {
    row(
        &bed.facade,
        "moqui.chat.ChatAddress",
        &[
            ("chatAddressId", text(id)),
            ("userId", text(user)),
            ("networkEnumId", text("MnMeshCore")),
            ("externalKey", text(key)),
            ("linkedDate", Value::I64(now())),
        ],
    );
}

fn filed(
    bed: &Bed,
    user: &str,
    room: &str,
    key: &str,
    stamp: i64,
    said: &str,
    client_ref: Option<&str>,
) -> serde_json::Value {
    filed_with(bed, user, room, key, stamp, said, client_ref, None)
}

#[allow(clippy::too_many_arguments)]
fn filed_with(
    bed: &Bed,
    user: &str,
    room: &str,
    key: &str,
    stamp: i64,
    said: &str,
    client_ref: Option<&str>,
    reference: Option<&str>,
) -> serde_json::Value {
    login(user);
    let mut item = serde_json::json!({"chatRoomId": room, "senderKey": key, "senderStamp": stamp, "text": said});
    if let Some(client_ref) = client_ref {
        item["clientRef"] = serde_json::json!(client_ref);
    }
    if let Some(reference) = reference {
        item["reference"] = serde_json::json!(reference);
    }
    let out = ok(
        &format!("{MESH}.file#DirectMessages"),
        &[("messageList", moqui_lib::json::from_json(&serde_json::json!([item])))],
    );
    let list = moqui_lib::json::to_json(out.get("resultList").expect("a result list"));
    let _ = bed;
    list[0].clone()
}

const ALICE_KEY: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const BOB_KEY: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const CAROL_KEY: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";

/// carol, the three addresses, and alice's direct room with bob.
fn direct_room(bed: &Bed) -> String {
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[
            ("userId", text("carol")),
            ("username", text("carol")),
            ("userFullName", text("Carol Cole")),
        ],
    );
    address(bed, "CA1", "alice", ALICE_KEY);
    address(bed, "CA2", "bob", BOB_KEY);
    address(bed, "CA3", "carol", CAROL_KEY);
    login("alice");
    out_text(
        &ok(
            &format!("{CHAT}.create#Room"),
            &[
                ("roomTypeEnumId", text("direct")),
                ("memberUserIdList", Value::List(vec![text("bob")])),
            ],
        ),
        "chatRoomId",
    )
}

/// A field of a room's event.
fn event_field(bed: &Bed, room: &str, seq: &str, field: &str) -> String {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", text(room))
        .eq("eventSeq", Value::I64(seq.parse().unwrap()))
        .one()
        .unwrap()
        .and_then(|row| row.get(field).map(to_plain_string))
        .unwrap_or_default()
}

/// The room's messages that stand (not redacted): sender and text.
fn standing(bed: &Bed, room: &str) -> Vec<(String, String)> {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", text(room))
        .eq("eventTypeEnumId", text("CetMessage"))
        .order_by("eventSeq", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .filter(|row| {
            row.get("redactedDate")
                .is_none_or(|value| to_plain_string(value).is_empty())
        })
        .map(|row| {
            let get = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
            (get("senderUserId"), get("bodyText"))
        })
        .collect()
}

#[test]
fn a_report_is_posted_as_its_reporter_until_the_sender_files_the_message() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let direct = direct_room(&bed);
    let stamp = now() / 1000 - 600;

    // not a member of the room: refused
    let out = filed(&bed, "carol", &direct, CAROL_KEY, stamp, "let me in", None);
    assert_eq!(out["outcome"], "rejected");
    // a third person's key, filed by a member: refused
    let out = filed(&bed, "alice", &direct, CAROL_KEY, stamp, "carol said so", None);
    assert_eq!(
        (out["outcome"].as_str(), out["reasonCode"].as_str()),
        (Some("rejected"), Some("notMemberKey"))
    );
    // a time far ahead; more than a radio carries
    let out = filed(&bed, "alice", &direct, ALICE_KEY, stamp + 3600 * 2, "later", None);
    assert_eq!(out["reasonCode"], "badTime");
    let out = filed(&bed, "alice", &direct, ALICE_KEY, stamp, &"x".repeat(161), None);
    assert_eq!(out["reasonCode"], "badText");
    // 160 bytes, not characters: 54 three-byte characters are 162
    let out = filed(&bed, "alice", &direct, ALICE_KEY, stamp, &"\u{20ac}".repeat(54), None);
    assert_eq!(out["reasonCode"], "badText");
    assert!(bed.messages(&direct).is_empty());

    // bob's app reports what alice's radio sent his: posted as bob, saying whose message it reports (quoted, on one
    // line), never as alice
    let out = filed(&bed, "bob", &direct, ALICE_KEY, stamp, "the gate\n  is open", None);
    assert_eq!(out["outcome"], "filed");
    assert_eq!(out["verified"], false);
    let report = out["eventSeq"].to_string();
    assert_eq!(
        standing(&bed, &direct),
        vec![(
            "bob".to_string(),
            "Reports Alice Adams's mesh message: \u{201c}the gate is open\u{201d}".to_string()
        )]
    );
    let mesh = mesh_of(&bed, &direct, &report);
    assert_eq!(mesh["verified"], false);
    assert_eq!(mesh["reportedFrom"], "alice");
    assert_eq!(mesh["reportedFromName"], "Alice Adams");
    assert_eq!(mesh["senderKey"], ALICE_KEY);
    assert_eq!(mesh["sentDate"], stamp * 1000);
    // bob again: the one report
    assert_eq!(
        filed(&bed, "bob", &direct, ALICE_KEY, stamp, "the gate is open", None)["outcome"],
        "duplicate"
    );
    // alice's own app files it: her message, verified, with her clientRef; the report redacted
    let out = filed(
        &bed,
        "alice",
        &direct,
        ALICE_KEY,
        stamp,
        "the gate is open",
        Some("hA1"),
    );
    assert_eq!(out["outcome"], "confirmed");
    let seq = out["eventSeq"].to_string();
    assert_ne!(seq, report);
    assert_eq!(
        standing(&bed, &direct),
        vec![("alice".to_string(), "the gate is open".to_string())]
    );
    let mesh = mesh_of(&bed, &direct, &seq);
    assert_eq!(mesh["verified"], true);
    assert!(mesh["reportedFrom"].is_null());
    assert_eq!(client_ref_of(&bed, &direct, &seq), "hA1");
    // withdrawn as bob's report, by alice's confirmation
    assert_eq!(event_field(&bed, &direct, &report, "redactedByUserId"), "alice");

    // the other order: bob files his own first (verified), alice's report of it is a duplicate
    let out = filed(&bed, "bob", &direct, BOB_KEY, stamp + 5, "on my way", Some("hB1"));
    assert_eq!(
        (out["outcome"].as_str(), out["verified"].as_bool()),
        (Some("filed"), Some(true))
    );
    let out = filed(&bed, "alice", &direct, BOB_KEY, stamp + 5, "on my way", None);
    assert_eq!(out["outcome"], "duplicate");
    assert_eq!(
        standing(&bed, &direct),
        vec![
            ("alice".to_string(), "the gate is open".to_string()),
            ("bob".to_string(), "on my way".to_string()),
        ]
    );
    // a room that is not a direct one: refused
    let out = filed(&bed, "alice", &bed.room, ALICE_KEY, stamp, "ops", None);
    assert_eq!(out["outcome"], "rejected");
}

#[test]
fn filings_of_one_reference_are_one_message_and_reports_are_capped_a_day() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let direct = direct_room(&bed);
    let stamp = now() / 1000 - 600;
    let r = reference("hRef0001");
    // bob's report and alice's own filing of one message, their radios' timestamps apart (a resend): one message
    let out = filed_with(
        &bed,
        "bob",
        &direct,
        ALICE_KEY,
        stamp,
        "see you at noon",
        None,
        Some(&r),
    );
    assert_eq!(out["outcome"], "filed");
    let out = filed_with(
        &bed,
        "alice",
        &direct,
        ALICE_KEY,
        stamp + 40,
        "see you at noon",
        Some("hRef0001"),
        None,
    );
    assert_eq!(out["outcome"], "confirmed", "{out}");
    let out = filed_with(
        &bed,
        "bob",
        &direct,
        ALICE_KEY,
        stamp + 80,
        "see you at noon",
        None,
        Some(&r),
    );
    assert_eq!(out["outcome"], "duplicate");
    assert_eq!(
        standing(&bed, &direct),
        vec![("alice".to_string(), "see you at noon".to_string())]
    );

    // fifty reports from bob in the room today: the next is refused
    for index in 0..50 {
        row(
            &bed.facade,
            "moqui.chat.MeshDirectFiled",
            &[
                ("meshDirectFiledId", text(&format!("CAP{index}"))),
                ("chatRoomId", text(&direct)),
                ("senderKey", text(ALICE_KEY)),
                ("senderStamp", Value::I64(stamp - 1000 - index)),
                ("textHash", text(&format!("hash{index}"))),
                ("reportEventSeq", Value::I64(1)),
                ("filedByUserId", text("bob")),
                ("verified", text("N")),
                ("filedDate", Value::I64(now())),
            ],
        );
    }
    let out = filed(&bed, "bob", &direct, ALICE_KEY, stamp + 100, "one more", None);
    assert_eq!(
        (out["outcome"].as_str(), out["reasonCode"].as_str()),
        (Some("rejected"), Some("tooMany"))
    );
    // alice's own messages are not reports: no cap on them
    assert_eq!(
        filed(&bed, "alice", &direct, ALICE_KEY, stamp + 100, "one more", None)["outcome"],
        "filed"
    );
}

#[test]
fn a_peers_radio_is_given_only_when_its_owner_allows_radio_to_radio() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let direct = direct_room(&bed);
    let peers = || {
        login("alice");
        let out = ok(&format!("{MESH}.get#ClientMesh"), &[]);
        moqui_lib::json::to_json(out.get("mesh").expect("the mesh"))["peers"].clone()
    };
    assert_eq!(peers(), serde_json::json!([]), "off by default");
    // only its own user turns it on
    login("alice");
    call(
        &format!("{MESH}.store#AddressPeer"),
        &[("chatAddressId", text("CA2")), ("allowPeer", Value::Bool(true))],
    );
    let _ = errors();
    assert_eq!(peers(), serde_json::json!([]));
    login("bob");
    ok(
        &format!("{MESH}.store#AddressPeer"),
        &[("chatAddressId", text("CA2")), ("allowPeer", Value::Bool(true))],
    );
    let listed = peers();
    assert_eq!(listed[0]["chatRoomId"], direct.as_str());
    assert_eq!(listed[0]["keys"], serde_json::json!([BOB_KEY]));
    // not while the room's messages disappear
    let set_timer = |seconds: i64| {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatRoom")
            .unwrap()
            .eq("chatRoomId", text(&direct))
            .update_all(vec![("messageTimerSeconds".to_string(), Value::I64(seconds))])
            .unwrap();
    };
    set_timer(3600);
    assert_eq!(peers(), serde_json::json!([]));
    set_timer(0);
    assert_eq!(peers(), listed);
    login("bob");
    ok(
        &format!("{MESH}.store#AddressPeer"),
        &[("chatAddressId", text("CA2")), ("allowPeer", Value::Bool(false))],
    );
    assert_eq!(peers(), serde_json::json!([]));
}

#[test]
fn a_sender_s_filing_confirms_only_a_report_of_its_own_text() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let direct = direct_room(&bed);
    let stamp = now() / 1000 - 600;
    // bob reports a message under the reference of alice's clientRef hRef0002, with another text than hers
    let r = reference("hRef0002");
    let out = filed_with(&bed, "bob", &direct, ALICE_KEY, stamp, "pay bob", None, Some(&r));
    assert_eq!(out["outcome"], "filed");
    let report = out["eventSeq"].to_string();
    // alice files her own message of that clientRef: hers is posted, and the report of another text stays
    let out = filed(
        &bed,
        "alice",
        &direct,
        ALICE_KEY,
        stamp,
        "see you at noon",
        Some("hRef0002"),
    );
    assert_eq!(out["outcome"], "filed", "{out}");
    assert_eq!(out["verified"], true);
    assert!(
        event_field(&bed, &direct, &report, "redactedDate").is_empty(),
        "the report stands"
    );
    assert_eq!(
        standing(&bed, &direct),
        vec![
            (
                "bob".to_string(),
                "Reports Alice Adams's mesh message: \u{201c}pay bob\u{201d}".to_string()
            ),
            ("alice".to_string(), "see you at noon".to_string()),
        ]
    );
}

#[test]
fn a_report_that_cannot_be_withdrawn_leaves_the_sender_s_filing_kept() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let direct = direct_room(&bed);
    let stamp = now() / 1000 - 600;
    let out = filed(&bed, "bob", &direct, ALICE_KEY, stamp, "the gate is open", None);
    let report = out["eventSeq"].to_string();
    // the report is gone before alice confirms it: its redaction is refused (message not found)
    {
        let _authz = bed.ctx.disable_authz();
        let removed = bed
            .facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(&direct))
            .eq("eventSeq", Value::I64(report.parse().unwrap()))
            .one()
            .unwrap()
            .unwrap();
        removed.delete(&bed.facade).unwrap();
    }
    let out = filed(
        &bed,
        "alice",
        &direct,
        ALICE_KEY,
        stamp,
        "the gate is open",
        Some("hA9"),
    );
    assert_eq!(out["outcome"], "confirmed", "{out}");
    let seq = out["eventSeq"].to_string();
    assert_eq!(client_ref_of(&bed, &direct, &seq), "hA9");
    assert_eq!(
        standing(&bed, &direct),
        vec![("alice".to_string(), "the gate is open".to_string())]
    );
    let _authz = bed.ctx.disable_authz();
    let verified = bed
        .facade
        .find("moqui.chat.MeshDirectFiled")
        .unwrap()
        .eq("chatRoomId", text(&direct))
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| row.get("verified").map(to_plain_string).unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(verified, vec!["Y".to_string()], "the filing kept, verified");
}
