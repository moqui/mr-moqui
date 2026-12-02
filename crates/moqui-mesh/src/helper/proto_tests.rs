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

use std::io::Cursor;

use super::*;

fn request_round_trip(request: Request) {
    let text = request.encode().unwrap();
    assert!(!text.contains('\n'), "{text}");
    assert_eq!(Request::decode(&text).unwrap(), request, "{text}");
}

fn reply_round_trip(line: FromHelper) {
    let text = line.encode().unwrap();
    assert!(!text.contains('\n'), "{text}");
    assert_eq!(FromHelper::decode(&text).unwrap(), line, "{text}");
}

#[test]
fn every_command_round_trips() {
    let commands = vec![
        Command::Hello(ClientHello::new("mr-moqui", "0.0.1")),
        Command::GetIdentity,
        Command::SendDirect(SendDirect {
            to: "!a1b2c3d4".into(),
            text: "héllo".into(),
            want_ack: true,
        }),
        Command::SendChannel(SendChannel {
            channel: ChannelRef::Index(2),
            text: "on 2".into(),
        }),
        Command::SendChannel(SendChannel {
            channel: ChannelRef::Name("Ops".into()),
            text: "on Ops".into(),
        }),
        Command::SetName(SetName {
            name: "HQ radio".into(),
            short_name: Some("HQ".into()),
        }),
        Command::SetPosition(Position {
            lat: 40.5,
            lon: -111.25,
            alt_m: Some(1400),
            precision_m: None,
            at: None,
        }),
        Command::GetStatus,
        Command::ListContacts,
        Command::ListChannels,
        Command::Shutdown,
    ];
    for (id, command) in commands.into_iter().enumerate() {
        request_round_trip(Request::new(id as u64 + 1, command));
    }
}

#[test]
fn the_wire_form_is_one_flat_object() {
    let request = Request::new(
        7,
        Command::SendDirect(SendDirect {
            to: "!0000002a".into(),
            text: "hi".into(),
            want_ack: false,
        }),
    );
    let value: Value = serde_json::from_str(&request.encode().unwrap()).unwrap();
    let expected: Value =
        serde_json::from_str(r#"{"type":"send_direct","id":7,"to":"!0000002a","text":"hi","want_ack":false}"#).unwrap();
    assert_eq!(value, expected);
    let channel = Request::new(
        8,
        Command::SendChannel(SendChannel {
            channel: ChannelRef::Index(0),
            text: "x".into(),
        }),
    );
    let value: Value = serde_json::from_str(&channel.encode().unwrap()).unwrap();
    assert_eq!(value.get("channel").and_then(Value::as_u64), Some(0));
    let named = Request::new(
        9,
        Command::SendChannel(SendChannel {
            channel: ChannelRef::Name("Ops".into()),
            text: "x".into(),
        }),
    );
    let value: Value = serde_json::from_str(&named.encode().unwrap()).unwrap();
    assert_eq!(value.get("channel").and_then(Value::as_str), Some("Ops"));
}

#[test]
fn every_helper_line_round_trips() {
    let identity = Identity {
        address: "!a1b2c3d4".into(),
        name: "Base".into(),
        short_name: Some("BASE".into()),
        public_key: Some("ab".repeat(32)),
    };
    let contact = Contact {
        address: "!00000001".into(),
        name: "Rover".into(),
        short_name: None,
        public_key: None,
        role: Some("client".into()),
        last_heard: Some(1_764_633_600),
        hops: Some(2),
        snr: Some(-7.5),
        position: Some(Position {
            lat: 1.5,
            lon: 2.25,
            alt_m: None,
            precision_m: Some(150),
            at: Some(1_764_633_000),
        }),
    };
    let metrics = Metrics {
        from: None,
        battery_level: Some(101),
        voltage: Some(4.125),
        channel_utilization: Some(12.5),
        air_util_tx: Some(0.75),
        uptime_secs: Some(3600),
    };
    let lines = vec![
        FromHelper::Hello(HelperHello {
            id: 1,
            protocol: 1,
            helper: "mr-gpl-helper meshtastic".into(),
            helper_version: "0.1.0".into(),
            network: "meshtastic".into(),
            identity: Some(identity.clone()),
            limits: Some(Limits {
                direct_text_max: Some(200),
                channel_text_max: Some(200),
                in_flight: Some(1),
            }),
        }),
        FromHelper::Identity(IdentityReply {
            id: 2,
            identity: identity.clone(),
        }),
        FromHelper::Accepted(Accepted {
            id: 3,
            packet_id: Some(0xdead_beef),
        }),
        FromHelper::Status(Status {
            id: 4,
            connected: true,
            metrics: Some(metrics.clone()),
            firmware: Some("2.6.11".into()),
            region: Some("US".into()),
            preset: Some("LONG_FAST".into()),
        }),
        FromHelper::Contacts(Contacts {
            id: 5,
            contacts: vec![contact.clone()],
            more: false,
        }),
        FromHelper::Channels(Channels {
            id: 6,
            channels: vec![Channel {
                index: 0,
                name: "LongFast".into(),
                role: Some("primary".into()),
            }],
        }),
        FromHelper::Message(Message {
            from: "!00000001".into(),
            channel: None,
            text: "direct".into(),
            pkc: true,
            public_key: Some("ef".repeat(32)),
            sent_at: Some(1_764_633_600),
            received_at: Some(1_764_633_601),
            hops: Some(1),
            snr: Some(5.25),
            rssi: Some(-90),
            packet_id: Some(42),
        }),
        FromHelper::Message(Message {
            from: "!00000001".into(),
            channel: Some(ChannelRef::Index(0)),
            text: "on the channel".into(),
            ..Message::default()
        }),
        FromHelper::Delivery(Delivery {
            id: 3,
            outcome: Outcome::Delivered,
            reason: None,
        }),
        FromHelper::Delivery(Delivery {
            id: 9,
            outcome: Outcome::Failed,
            reason: Some("MAX_RETRANSMIT".into()),
        }),
        FromHelper::Node(contact),
        FromHelper::Position(PositionReport {
            from: "!00000001".into(),
            position: Position {
                lat: -33.75,
                lon: 151.0,
                alt_m: Some(-5),
                precision_m: None,
                at: None,
            },
        }),
        FromHelper::Metrics(metrics),
        FromHelper::Metrics(Metrics {
            from: Some("!00000001".into()),
            battery_level: Some(40),
            ..Metrics::default()
        }),
        FromHelper::Link(LinkState {
            up: true,
            reason: None,
            identity: Some(identity),
        }),
        FromHelper::Link(LinkState {
            up: false,
            reason: Some("unplugged".into()),
            identity: None,
        }),
        FromHelper::error(Some(3), ErrorCode::Busy, "the queue is full"),
        FromHelper::error(None, ErrorCode::Internal, "the radio's config could not be read"),
    ];
    for line in lines {
        reply_round_trip(line);
    }
}

#[test]
fn answers_name_their_command() {
    let accepted = FromHelper::decode(r#"{"type":"accepted","id":12}"#).unwrap();
    assert_eq!(accepted.request_id(), Some(12));
    let message = FromHelper::decode(r#"{"type":"message","from":"!1","text":"x"}"#).unwrap();
    assert_eq!(message.request_id(), None);
    let fault = FromHelper::decode(r#"{"type":"error","code":"internal","message":"x"}"#).unwrap();
    assert_eq!(fault.request_id(), None);
}

#[test]
fn unknown_fields_are_passed_over() {
    let line =
        r#"{"type":"message","from":"!1","text":"hi","pkc":true,"public_key":"ab","emoji":7,"via_mqtt":{"x":[1,2]}}"#;
    let FromHelper::Message(message) = FromHelper::decode(line).unwrap() else {
        panic!("not a message")
    };
    assert_eq!(
        (message.from.as_str(), message.text.as_str(), message.pkc),
        ("!1", "hi", true)
    );
    let request = Request::decode(r#"{"type":"list_channels","id":4,"with_keys":true}"#).unwrap();
    assert_eq!(request, Request::new(4, Command::ListChannels));
}

#[test]
fn unknown_types_and_values_are_kept_not_refused() {
    let line = FromHelper::decode(r#"{"type":"traceroute","id":3,"route":["!1","!2"]}"#).unwrap();
    let FromHelper::Unknown { type_name, fields } = &line else {
        panic!("{line:?}")
    };
    assert_eq!(type_name, "traceroute");
    assert_eq!(fields.get("route").and_then(Value::as_array).map(Vec::len), Some(2));
    assert_eq!(line.request_id(), Some(3));
    // Written again as it came.
    assert_eq!(FromHelper::decode(&line.encode().unwrap()).unwrap(), line);

    let request = Request::decode(r#"{"type":"reboot","id":9,"secs":5}"#).unwrap();
    assert_eq!(request.id, 9);
    assert_eq!(request.command.type_name(), "reboot");

    let delivery = FromHelper::decode(r#"{"type":"delivery","id":1,"outcome":"queued_on_router"}"#).unwrap();
    assert_eq!(
        delivery,
        FromHelper::Delivery(Delivery {
            id: 1,
            outcome: Outcome::Other("queued_on_router".into()),
            reason: None
        })
    );
    let error = FromHelper::decode(r#"{"type":"error","id":2,"code":"duty_cycle","message":"wait"}"#).unwrap();
    assert_eq!(
        error,
        FromHelper::error(Some(2), ErrorCode::Other("duty_cycle".into()), "wait")
    );
}

#[test]
fn bad_lines_are_errors_not_panics() {
    assert!(matches!(FromHelper::decode("not json"), Err(ProtoError::Json(_))));
    assert_eq!(FromHelper::decode("[1,2]"), Err(ProtoError::NotObject));
    assert_eq!(FromHelper::decode(r#"{"id":1}"#), Err(ProtoError::NoType));
    assert_eq!(FromHelper::decode(r#"{"type":7}"#), Err(ProtoError::NoType));
    assert!(matches!(FromHelper::decode(""), Err(ProtoError::Json(_))));
    // A known type with a field of the wrong kind: the id comes back so the helper can answer it.
    let err = Request::decode(r#"{"type":"send_direct","id":5,"to":7,"text":"x"}"#).unwrap_err();
    assert_eq!(err.request_id(), Some(5));
    assert!(
        matches!(&err, ProtoError::Field { type_name, .. } if type_name == "send_direct"),
        "{err}"
    );
    let err = Request::decode(r#"{"type":"send_channel","id":6,"channel":-1,"text":"x"}"#).unwrap_err();
    assert_eq!(err.request_id(), Some(6));
    let err = Request::decode(r#"{"type":"send_channel","id":6,"channel":true,"text":"x"}"#).unwrap_err();
    assert_eq!(err.request_id(), Some(6));
    // A command without an id cannot be answered.
    assert!(matches!(
        Request::decode(r#"{"type":"get_status"}"#),
        Err(ProtoError::Field { id: None, .. })
    ));
    // A delivery without its outcome.
    assert!(matches!(
        FromHelper::decode(r#"{"type":"delivery","id":1}"#),
        Err(ProtoError::Field { .. })
    ));
}

#[test]
fn lines_are_bounded() {
    let long = SendDirect {
        to: "!1".into(),
        text: "x".repeat(MAX_LINE),
        want_ack: false,
    };
    assert!(matches!(
        Request::new(1, Command::SendDirect(long)).encode(),
        Err(ProtoError::TooLong { .. })
    ));
    let text = format!(r#"{{"type":"message","from":"!1","text":"{}"}}"#, "y".repeat(MAX_LINE));
    assert!(matches!(FromHelper::decode(&text), Err(ProtoError::TooLong { .. })));
}

#[test]
fn read_line_drops_a_long_line_and_goes_on() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"type\":\"accepted\",\"id\":1}\r\n");
    input.extend(std::iter::repeat_n(b'z', MAX_LINE + 10));
    input.extend_from_slice(b"\n");
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(&vec![b'a'; MAX_LINE]);
    input.extend_from_slice(b"\n{\"type\":\"accepted\",\"id\":2}");
    // A small buffer, so lines arrive in many pieces.
    let mut reader = std::io::BufReader::with_capacity(7, Cursor::new(input));
    assert_eq!(
        read_line(&mut reader).unwrap(),
        ReadLine::Line(r#"{"type":"accepted","id":1}"#.into())
    );
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::TooLong(MAX_LINE + 10));
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::NotUtf8);
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::Line("a".repeat(MAX_LINE)));
    assert_eq!(
        read_line(&mut reader).unwrap(),
        ReadLine::Line(r#"{"type":"accepted","id":2}"#.into())
    );
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::Eof);
}

#[test]
fn write_line_ends_each_line() {
    let mut out = Vec::new();
    write_line(&mut out, &Request::new(1, Command::GetStatus).encode().unwrap()).unwrap();
    write_line(&mut out, &Request::new(2, Command::Shutdown).encode().unwrap()).unwrap();
    let mut reader = Cursor::new(out);
    let ReadLine::Line(first) = read_line(&mut reader).unwrap() else {
        panic!()
    };
    assert_eq!(Request::decode(&first).unwrap(), Request::new(1, Command::GetStatus));
    let ReadLine::Line(second) = read_line(&mut reader).unwrap() else {
        panic!()
    };
    assert_eq!(Request::decode(&second).unwrap(), Request::new(2, Command::Shutdown));
}

#[test]
fn versions_meet_at_the_highest_both_speak() {
    assert_eq!(negotiate((1, 1), (1, 1)), Some(1));
    assert_eq!(negotiate((1, 3), (2, 5)), Some(3));
    assert_eq!(negotiate((1, 1), (2, 2)), None);
    let hello = ClientHello::new("mr-moqui", "x");
    assert_eq!(
        (hello.min_protocol, hello.protocol),
        (MIN_PROTOCOL_VERSION, PROTOCOL_VERSION)
    );
}

#[test]
fn a_long_contact_list_is_split_within_the_limit() {
    let contacts: Vec<Contact> = (0..2000)
        .map(|n| Contact {
            address: format!("!{n:08x}"),
            name: format!("Node with a long enough name {n}"),
            public_key: Some("cd".repeat(32)),
            ..Contact::default()
        })
        .collect();
    let lines = contacts_lines(11, contacts);
    assert!(lines.len() > 1);
    let mut total = 0;
    for (n, line) in lines.iter().enumerate() {
        let text = line.encode().unwrap();
        assert!(text.len() <= MAX_LINE);
        let FromHelper::Contacts(part) = FromHelper::decode(&text).unwrap() else {
            panic!()
        };
        assert_eq!(part.id, 11);
        assert_eq!(part.more, n + 1 < lines.len());
        total += part.contacts.len();
    }
    // at most MAX_CONTACTS in all
    assert_eq!(total, MAX_CONTACTS);
    assert_eq!(
        contacts_lines(3, Vec::new()),
        vec![FromHelper::Contacts(Contacts {
            id: 3,
            contacts: Vec::new(),
            more: false
        })]
    );
}

#[test]
fn channels_never_carry_keys() {
    let text = FromHelper::Channels(Channels {
        id: 1,
        channels: vec![Channel {
            index: 1,
            name: "Ops".into(),
            role: Some("secondary".into()),
        }],
    })
    .encode()
    .unwrap();
    assert!(
        !text.contains("psk") && !text.contains("key") && !text.contains("secret"),
        "{text}"
    );
    // A helper that sent one anyway: it is not kept.
    let line = r#"{"type":"channels","id":1,"channels":[{"index":1,"name":"Ops","psk":"AQ=="}]}"#;
    let FromHelper::Channels(channels) = FromHelper::decode(line).unwrap() else {
        panic!()
    };
    assert_eq!(
        channels.channels,
        vec![Channel {
            index: 1,
            name: "Ops".into(),
            role: None
        }]
    );
}

#[test]
fn an_answer_without_its_id_or_a_message_without_its_text_is_refused() {
    for line in [
        r#"{"type":"accepted"}"#,
        r#"{"type":"identity","identity":{"address":"!1"}}"#,
        r#"{"type":"status","connected":true}"#,
        r#"{"type":"contacts","contacts":[]}"#,
        r#"{"type":"channels","channels":[]}"#,
        r#"{"type":"hello","id":1,"network":"meshtastic"}"#,
        r#"{"type":"message"}"#,
        r#"{"type":"message","from":"!1"}"#,
        r#"{"type":"message","text":"hi"}"#,
        r#"{"type":"position","from":"!1","position":{"lat":1.0}}"#,
        r#"{"type":"link"}"#,
    ] {
        assert!(
            matches!(FromHelper::decode(line), Err(ProtoError::Field { .. })),
            "{line}"
        );
    }
    // what may be left out is
    assert!(FromHelper::decode(r#"{"type":"accepted","id":1}"#).is_ok());
    assert!(FromHelper::decode(r#"{"type":"message","from":"!1","text":""}"#).is_ok());
    assert!(FromHelper::decode(r#"{"type":"hello","id":1,"protocol":1,"network":"meshtastic"}"#).is_ok());
}

#[test]
fn a_pkc_message_carries_the_key_it_came_from() {
    let key = "ab".repeat(32);
    let line = format!(r#"{{"type":"message","from":"!1","text":"x","pkc":true,"public_key":"{key}"}}"#);
    let FromHelper::Message(message) = FromHelper::decode(&line).unwrap() else {
        panic!()
    };
    assert_eq!(message.public_key.as_deref(), Some(key.as_str()));
    for bad in [
        r#"{"type":"message","from":"!1","text":"x","pkc":true}"#.to_string(),
        r#"{"type":"message","from":"!1","text":"x","pkc":true,"public_key":"zz"}"#.to_string(),
        format!(r#"{{"type":"message","from":"!1","text":"x","pkc":true,"public_key":"{key}","channel":0}}"#),
    ] {
        assert!(
            matches!(FromHelper::decode(&bad), Err(ProtoError::Field { .. })),
            "{bad}"
        );
    }
}

#[test]
fn numbers_and_names_are_checked() {
    for line in [
        r#"{"type":"position","from":"!1","position":{"lat":90.5,"lon":0}}"#.to_string(),
        r#"{"type":"position","from":"!1","position":{"lat":0,"lon":-180.5}}"#.to_string(),
        r#"{"type":"metrics","battery_level":102}"#.to_string(),
        r#"{"type":"metrics","channel_utilization":100.5}"#.to_string(),
        r#"{"type":"metrics","air_util_tx":-1}"#.to_string(),
        r#"{"type":"metrics","voltage":1e39}"#.to_string(),
        r#"{"type":"message","from":"!1","text":"x","snr":1e39}"#.to_string(),
        r#"{"type":"node","address":"!1","short_name":"ABCDE"}"#.to_string(),
        r#"{"type":"node","address":""}"#.to_string(),
        format!(
            r#"{{"type":"node","address":"!1","name":"{}"}}"#,
            "n".repeat(MAX_NAME + 1)
        ),
        format!(
            r#"{{"type":"message","from":"!1","text":"{}"}}"#,
            "t".repeat(MAX_TEXT + 1)
        ),
        format!(
            r#"{{"type":"channels","id":1,"channels":[{}]}}"#,
            vec![r#"{"index":0}"#; MAX_CHANNELS + 1].join(",")
        ),
    ] {
        assert!(
            matches!(FromHelper::decode(&line), Err(ProtoError::Field { .. })),
            "{line}"
        );
    }
    // on outside power, Meshtastic says 101
    assert!(FromHelper::decode(r#"{"type":"metrics","battery_level":101,"channel_utilization":100}"#).is_ok());
    // a short name of four characters, each of several bytes
    assert!(FromHelper::decode(r#"{"type":"node","address":"!1","short_name":"ÅÅÅÅ"}"#).is_ok());
    // commands too
    let request = r#"{"type":"set_position","id":3,"lat":91,"lon":0}"#;
    assert_eq!(Request::decode(request).unwrap_err().request_id(), Some(3));
    let request = format!(
        r#"{{"type":"send_direct","id":4,"to":"!1","text":"{}"}}"#,
        "t".repeat(MAX_TEXT + 1)
    );
    assert_eq!(Request::decode(&request).unwrap_err().request_id(), Some(4));
    assert!(
        Request::decode(r#"{"type":"hello","id":1,"protocol":1}"#).is_err(),
        "no lowest protocol"
    );
    assert!(Request::decode(r#"{"type":"hello","id":1,"protocol":1,"min_protocol":2}"#).is_err());
}

#[test]
fn an_error_never_echoes_what_the_line_carried() {
    let err = Request::decode(r#"{"type":"send_direct","id":5,"to":"!1","text":{"secret":"hunter"}}"#).unwrap_err();
    let shown = err.to_string();
    assert!(!shown.contains("secret") && !shown.contains("hunter"), "{shown}");
    let err = FromHelper::decode(r#"{"type":"accepted","id":"private-value"}"#).unwrap_err();
    assert!(!err.to_string().contains("private-value"), "{err}");
    // a missing field is named
    let err = FromHelper::decode(r#"{"type":"accepted"}"#).unwrap_err();
    assert!(err.to_string().contains("missing field"), "{err}");
    // an unknown type is kept, and its error-free decode does not grow a log line past the bound
    let long = format!(r#"{{"type":"{}","id":"x"}}"#, "t".repeat(1000));
    let err = Request::decode(&long).unwrap_err();
    assert!(err.to_string().len() < 200, "{err}");
}

#[test]
fn the_agreed_version_must_be_ours() {
    let hello = |protocol| HelperHello {
        id: 1,
        protocol,
        network: "meshtastic".into(),
        ..HelperHello::default()
    };
    assert_eq!(hello(PROTOCOL_VERSION).agreed(), Some(PROTOCOL_VERSION));
    assert_eq!(hello(PROTOCOL_VERSION + 1).agreed(), None);
    assert_eq!(hello(0).agreed(), None);
}

#[test]
fn the_splitter_bounds_lines_fed_in_any_pieces() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"type\":\"accepted\",\"id\":1}\r\n");
    input.extend(std::iter::repeat_n(b'z', MAX_LINE + 10));
    input.extend_from_slice(b"\n");
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(&vec![b'a'; MAX_LINE]);
    input.extend_from_slice(b"\n{\"type\":\"accepted\",\"id\":2}");
    for piece in [1, 7, 4096, input.len()] {
        let mut splitter = LineSplitter::new();
        let mut lines = Vec::new();
        for chunk in input.chunks(piece) {
            lines.extend(splitter.feed(chunk));
        }
        lines.extend(splitter.finish());
        assert_eq!(
            lines,
            vec![
                ReadLine::Line(r#"{"type":"accepted","id":1}"#.into()),
                ReadLine::TooLong(MAX_LINE + 10),
                ReadLine::NotUtf8,
                ReadLine::Line("a".repeat(MAX_LINE)),
                ReadLine::Line(r#"{"type":"accepted","id":2}"#.into()),
            ],
            "pieces of {piece}"
        );
        assert_eq!(splitter.finish(), None);
    }
}

#[test]
fn one_bad_contact_does_not_cost_its_line() {
    let good = |n: u32| Contact {
        address: format!("!{n:08x}"),
        name: format!("Node {n}"),
        ..Contact::default()
    };
    let bad = Contact {
        position: Some(Position {
            lat: 95.0,
            lon: 0.0,
            ..Position::default()
        }),
        ..good(9)
    };
    let lines = contacts_lines(2, vec![good(1), bad, good(3)]);
    assert_eq!(lines.len(), 1);
    let text = lines[0].encode().unwrap();
    let FromHelper::Contacts(part) = FromHelper::decode(&text).unwrap() else {
        panic!()
    };
    assert_eq!(part.contacts, vec![good(1), good(3)]);
}

#[test]
fn the_collector_holds_the_total_to_the_cap() {
    let contacts = |count: usize| {
        (0..count)
            .map(|n| Contact {
                address: format!("!{n:08x}"),
                ..Contact::default()
            })
            .collect::<Vec<_>>()
    };
    let part = |id, count, more| Contacts {
        id,
        contacts: contacts(count),
        more,
    };
    let mut collector = ContactsCollector::new(4);
    assert_eq!(collector.add(part(5, 1, false)), Collected::OtherId);
    assert_eq!(collector.add(part(4, 600, true)), Collected::More);
    let Collected::Done(all) = collector.add(part(4, MAX_CONTACTS - 600, false)) else {
        panic!()
    };
    assert_eq!(all.len(), MAX_CONTACTS);
    // nothing after the last part
    assert_eq!(collector.add(part(4, 1, false)), Collected::Ended);
    let mut collector = ContactsCollector::new(4);
    assert_eq!(collector.add(part(4, 600, true)), Collected::More);
    assert_eq!(collector.add(part(4, 600, true)), Collected::TooMany);
    assert_eq!(
        collector.add(part(4, 1, false)),
        Collected::TooMany,
        "given up for good"
    );
}

#[test]
fn keys_are_lowercase_and_open_values_bounded() {
    let upper = format!(r#"{{"type":"node","address":"!1","public_key":"{}"}}"#, "AB".repeat(32));
    assert!(matches!(FromHelper::decode(&upper), Err(ProtoError::Field { .. })));
    let lower = format!(r#"{{"type":"node","address":"!1","public_key":"{}"}}"#, "ab".repeat(32));
    assert!(FromHelper::decode(&lower).is_ok());
    let long = "x".repeat(MAX_NAME + 1);
    let outcome = format!(r#"{{"type":"delivery","id":1,"outcome":"{long}"}}"#);
    assert!(matches!(FromHelper::decode(&outcome), Err(ProtoError::Field { .. })));
    let code = format!(r#"{{"type":"error","code":"{long}"}}"#);
    assert!(matches!(FromHelper::decode(&code), Err(ProtoError::Field { .. })));
    assert!(matches!(
        FromHelper::decode(r#"{"type":"delivery","id":1,"outcome":""}"#),
        Err(ProtoError::Field { .. })
    ));
    assert!(matches!(
        FromHelper::decode(r#"{"type":"hello","id":1,"protocol":1,"network":""}"#),
        Err(ProtoError::Field { .. })
    ));
}

#[test]
fn an_unknown_type_is_kept_bounded() {
    let long = "t".repeat(1000);
    let line = FromHelper::decode(&format!(r#"{{"type":"{long}","x":1}}"#)).unwrap();
    assert_eq!(line.type_name().len(), 64);
    let request = Request::decode(&format!(r#"{{"type":"{long}","id":2}}"#)).unwrap();
    assert_eq!(request.command.type_name().len(), 64);
    let err = Request::decode(&format!(r#"{{"type":"{long}"}}"#)).unwrap_err();
    assert!(matches!(err, ProtoError::Field { ref type_name, .. } if type_name.len() == 64));
    assert_eq!(logged("ééé"), "ééé");
    assert_eq!(logged(&"é".repeat(40)).len(), 64);
}
