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

//! The codec against the hand-written fixtures (fixtures.rs), the framing on split and joined reads, and the
//! session's matching of replies, errors, pushes and timeouts.

use std::time::{Duration, Instant};

use super::consts::PUBLIC_CHANNEL_SECRET;
use super::fixtures::{self, doc};
use super::session::{CONTACTS_WITHIN, MAX_CONTACTS};
use super::*;

fn rover() -> PublicKey {
    PublicKey(fixtures::ROVER_KEY)
}

#[test]
fn self_info_and_device_info() {
    let Event::SelfInfo(info) = Event::decode(&fixtures::SELF_INFO) else {
        panic!("not self info")
    };
    assert_eq!(info.kind, AdvertType::Chat);
    assert_eq!((info.tx_power_dbm, info.max_tx_power_dbm), (22, 22));
    assert_eq!(info.key.0[0], 0x10);
    assert_eq!((info.lat_e6, info.lon_e6), (47_606_200, -122_332_100));
    assert_eq!(info.advert_location_policy, 1);
    assert_eq!((info.frequency_khz, info.bandwidth_hz), (910_525, 62_500));
    assert_eq!((info.spreading_factor, info.coding_rate), (7, 5));
    assert_eq!(info.name, "Base");

    let Event::DeviceInfo(device) = Event::decode(&fixtures::DEVICE_INFO) else {
        panic!("not device info")
    };
    assert_eq!(device.firmware_code, 14);
    assert_eq!(device.max_contacts, Some(350));
    assert_eq!(device.max_channels, Some(40));
    assert_eq!(device.ble_pin, Some(123_456));
    assert_eq!(
        (device.build_date.as_str(), device.model.as_str()),
        ("15 Oct 2026", "Heltec V3")
    );
    assert_eq!(device.version, "v1.18.0");
    assert_eq!((device.client_repeat, device.path_hash_mode), (Some(false), Some(0)));

    // A level-2 radio sends only its level.
    let Event::DeviceInfo(old) = Event::decode(&[0x0d, 0x02]) else {
        panic!("not device info")
    };
    assert_eq!((old.firmware_code, old.max_channels), (2, None));
}

#[test]
fn contact_frames() {
    let Event::Contact(contact) = Event::decode(&fixtures::CONTACT) else {
        panic!("not a contact")
    };
    assert_eq!(contact.key, rover());
    assert_eq!(contact.key.prefix(), [0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6]);
    assert_eq!((contact.kind, contact.flags), (AdvertType::Chat, 1));
    assert_eq!(
        (contact.out_path_len, contact.out_path.as_slice()),
        (2, &[0x3c, 0x7f][..])
    );
    assert_eq!(contact.hops(), Some(2));
    assert_eq!(contact.name, "Rover");
    assert_eq!(contact.last_advert, 1_764_590_000);
    assert_eq!(contact.position(), Some((47.61, -122.34)));
    assert_eq!(contact.last_modified, 1_764_590_100);
    // The fake radio writes contacts with the same layout.
    assert_eq!([vec![0x03], contact.encode_body()].concat(), fixtures::CONTACT.to_vec());

    let mut new_advert = fixtures::CONTACT;
    new_advert[0] = 0x8a;
    let event = Event::decode(&new_advert);
    assert!(event.is_push());
    assert_eq!(event, Event::NewAdvert(contact));

    assert_eq!(
        Event::decode(&fixtures::CONTACTS_START),
        Event::ContactsStart { total: 2 }
    );
    assert_eq!(
        Event::decode(&fixtures::END_OF_CONTACTS),
        Event::EndOfContacts { newest: 1_764_590_100 }
    );
}

#[test]
fn messages() {
    let Event::ContactMessage(m) = Event::decode(&fixtures::CONTACT_MSG_V3) else {
        panic!("not a message")
    };
    assert_eq!(m.from, rover().prefix());
    assert_eq!((m.path_len, path_hops(m.path_len)), (2, Some(2)));
    assert_eq!((m.kind, m.sender_timestamp), (TextType::Plain, 1_764_590_000));
    assert_eq!(
        (m.text.as_str(), m.snr, m.author_prefix),
        ("running late", Some(7.0), None)
    );

    let Event::ContactMessage(m) = Event::decode(&fixtures::CONTACT_MSG_V2) else {
        panic!("not a message")
    };
    assert_eq!((m.path_len, path_hops(m.path_len)), (0xff, None));
    assert_eq!(
        (m.sender_timestamp, m.text.as_str(), m.snr),
        (1_234_567_890, "hi", None)
    );

    let Event::ContactMessage(m) = Event::decode(&fixtures::CONTACT_MSG_SIGNED) else {
        panic!("not a message")
    };
    assert_eq!(m.kind, TextType::SignedPlain);
    assert_eq!(m.author_prefix, Some([0xa1, 0xb2, 0xc3, 0xd4]));
    assert_eq!((m.text.as_str(), m.snr), ("ok", Some(-2.5)));

    let Event::ChannelMessage(m) = Event::decode(&fixtures::CHANNEL_MSG_V3) else {
        panic!("not a channel message")
    };
    assert_eq!((m.channel, m.path_len, m.snr), (1, 3, Some(-2.0)));
    assert_eq!(m.sender_and_text(), Some(("Rover", "on my way")));

    let Event::ChannelMessage(m) = Event::decode(&fixtures::CHANNEL_MSG_V2) else {
        panic!("not a channel message")
    };
    assert_eq!((m.channel, m.text.as_str(), m.snr), (0, "A: b", None));

    let Event::ChannelData(d) = Event::decode(&fixtures::CHANNEL_DATA) else {
        panic!("not channel data")
    };
    assert_eq!((d.channel, d.path_len, d.data_type, d.snr), (1, 0xff, 0xffff, 5.0));
    assert_eq!(d.payload, vec![0xa1, 0xb2, 0xc3]);

    // Text the radio cut inside a character decodes with a replacement, not an error.
    let mut cut = fixtures::CONTACT_MSG_V2.to_vec();
    cut.truncate(13);
    cut.extend_from_slice(&[0x68, 0xc3]);
    let Event::ContactMessage(m) = Event::decode(&cut) else {
        panic!("not a message")
    };
    assert_eq!(m.text, "h\u{fffd}");
}

#[test]
fn replies_and_pushes() {
    assert_eq!(
        Event::decode(&fixtures::SENT),
        Event::Sent {
            flood: true,
            expected_ack: 0x1a2b_3c4d,
            timeout_ms: 6800
        }
    );
    assert_eq!(
        Event::decode(&fixtures::SEND_CONFIRMED),
        Event::SendConfirmed {
            ack: 0x1a2b_3c4d,
            round_trip_ms: 2500
        }
    );
    assert_eq!(
        Event::decode(&fixtures::CHANNEL_INFO),
        Event::ChannelInfo {
            index: 0,
            name: "Public".to_string(),
            secret: PUBLIC_CHANNEL_SECRET
        }
    );
    assert_eq!(
        Event::decode(&fixtures::BATTERY),
        Event::Battery {
            millivolts: 3987,
            used_kb: Some(120),
            total_kb: Some(1536)
        }
    );
    assert_eq!(
        Event::decode(&fixtures::CURRENT_TIME),
        Event::CurrentTime(1_764_590_000)
    );
    assert_eq!(Event::decode(&fixtures::NO_MORE_MESSAGES), Event::NoMoreMessages);
    assert_eq!(Event::decode(&fixtures::OK), Event::Ok(None));
    assert_eq!(Event::decode(&fixtures::DISABLED), Event::Disabled);
    let Event::PrivateKey(key) = Event::decode(&fixtures::PRIVATE_KEY) else {
        panic!("not a key")
    };
    assert_eq!((key.expose()[0], key.expose()[63]), (0x03, 0xbc));
    assert_eq!(format!("{key:?}"), "SecretKey(<redacted>)");
    let Event::DeviceInfo(device) = Event::decode(&fixtures::DEVICE_INFO) else {
        panic!("not device info")
    };
    assert!(!format!("{device:?}").contains("123456"), "the PIN is not printed");
    assert_eq!(
        Event::decode(&fixtures::STATS_RADIO),
        Event::Stats(Stats::Radio {
            noise_floor: -112,
            last_rssi: -60,
            last_snr: 8.0,
            tx_air_secs: 1234,
            rx_air_secs: 4321
        })
    );
    assert_eq!(Event::decode(&fixtures::MSG_WAITING), Event::MessagesWaiting);
    assert_eq!(
        Event::decode(&fixtures::LOG_RX_DATA),
        Event::LogRxData {
            snr: 6.0,
            rssi: -90,
            raw: vec![0x11, 0x22, 0x33]
        }
    );
    assert_eq!(Event::decode(&fixtures::CONTACTS_FULL), Event::ContactsFull);
    let mut advert = vec![0x80];
    advert.extend_from_slice(&fixtures::ROVER_KEY);
    assert_eq!(Event::decode(&advert), Event::Advert(rover()));
    advert[0] = 0x81;
    assert_eq!(Event::decode(&advert), Event::PathUpdated(rover()));
}

#[test]
fn error_codes() {
    assert_eq!(Event::decode(&fixtures::ERR_NOT_FOUND), Event::Err(ErrorCode::NotFound));
    let codes = [
        (1, ErrorCode::UnsupportedCommand),
        (2, ErrorCode::NotFound),
        (3, ErrorCode::TableFull),
        (4, ErrorCode::BadState),
        (5, ErrorCode::FileIo),
        (6, ErrorCode::IllegalArgument),
        (99, ErrorCode::Other(99)),
    ];
    for (byte, code) in codes {
        assert_eq!(Event::decode(&[0x01, byte]), Event::Err(code));
        assert_eq!(code.code(), Some(byte));
    }
    assert_eq!(Event::decode(&[0x01]), Event::Err(ErrorCode::Unspecified));
}

#[test]
fn unknown_and_short_frames_never_panic() {
    let unknown = Event::decode(&fixtures::PATH_DISCOVERY_RESPONSE);
    assert!(matches!(&unknown, Event::Unknown { code: 0x8d, body } if body.len() == 10));
    assert!(unknown.is_push());
    let reply = Event::decode(&[0x7e, 1, 2]);
    assert_eq!(
        reply,
        Event::Unknown {
            code: 0x7e,
            body: vec![1, 2]
        }
    );
    assert!(!reply.is_push());
    assert_eq!(
        Event::decode(&[0x06, 0x01, 0x02]),
        Event::Malformed {
            code: 0x06,
            body: vec![0x01, 0x02]
        }
    );
    assert_eq!(Event::decode(&[]), Event::Malformed { code: 0, body: vec![] });
    // Every code with every length up to a frame: decoding never panics.
    let filler: Vec<u8> = (0..=255u8).cycle().take(200).collect();
    for code in 0..=255u8 {
        for len in 0..180 {
            let frame = [&[code][..], &filler[..len]].concat();
            let _ = Event::decode(&frame);
        }
    }
}

#[test]
fn commands_match_the_document() {
    assert_eq!(
        Command::AppStart {
            app_name: "mccli".to_string()
        }
        .encode(),
        doc::APP_START.to_vec()
    );
    assert_eq!(Command::device_query().encode(), doc::DEVICE_QUERY.to_vec());
    assert_eq!(Command::GetChannel(1).encode(), doc::GET_CHANNEL_1.to_vec());
    let hello = Command::SendChannelText {
        channel: 1,
        timestamp: 1_234_567_890,
        text: "Hello".to_string(),
    };
    assert_eq!(hello.encode(), doc::SEND_CHANNEL_HELLO.to_vec());
    let data = Command::SendChannelData {
        channel: 1,
        route: DataRoute::Flood,
        data_type: 0xffff,
        payload: vec![0xa1, 0xb2, 0xc3],
    };
    assert_eq!(data.encode(), doc::SEND_CHANNEL_DATA.to_vec());
    assert_eq!(Command::SyncNextMessage.encode(), doc::SYNC_NEXT.to_vec());
    assert_eq!(Command::GetBattery.encode(), doc::GET_BATTERY.to_vec());
    assert_eq!(hashtag_secret("#test"), doc::HASHTAG_TEST_SECRET);
    assert_eq!(hashtag_secret("test"), doc::HASHTAG_TEST_SECRET);
}

#[test]
fn commands_match_the_firmware() {
    // MyMesh.cpp 1132-1145: code, text type, attempt, timestamp, 6-byte prefix, text.
    let text = Command::SendText {
        kind: TextType::Plain,
        attempt: 1,
        timestamp: 1_234_567_890,
        to: rover().prefix(),
        text: "hi".to_string(),
    };
    assert_eq!(
        text.encode(),
        vec![0x02, 0x00, 0x01, 0xd2, 0x02, 0x96, 0x49, 0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6, 0x68, 0x69]
    );
    // MyMesh.cpp 1769-1777: index, name in 32 bytes, 16-byte secret; 50 bytes in all.
    let set = Command::SetChannel {
        index: 0,
        name: "Public".to_string(),
        secret: PUBLIC_CHANNEL_SECRET,
    };
    assert_eq!(
        set.encode(),
        fixtures::CHANNEL_INFO
            .iter()
            .enumerate()
            .map(|(i, b)| if i == 0 { 0x20 } else { *b })
            .collect::<Vec<u8>>()
    );
    assert_eq!(
        Command::SetDeviceTime(1_764_590_000).encode(),
        vec![0x06, 0xb0, 0x81, 0x2d, 0x69]
    );
    assert_eq!(Command::GetContacts { since: None }.encode(), vec![0x04]);
    assert_eq!(Command::GetContacts { since: Some(1) }.encode(), vec![0x04, 1, 0, 0, 0]);
    assert_eq!(Command::SendSelfAdvert { flood: true }.encode(), vec![0x07, 0x01]);
    assert_eq!(
        Command::SetAdvertPosition {
            lat_e6: 47_606_200,
            lon_e6: -122_332_100
        }
        .encode()[1..],
        fixtures::SELF_INFO[36..44]
    );
    assert_eq!(
        Command::ResetPath(rover()).encode(),
        [&[0x0d][..], &fixtures::ROVER_KEY].concat()
    );
    assert_eq!(Command::ExportPrivateKey.encode(), vec![0x17]);
    let import = Command::ImportPrivateKey(SecretKey::new([7; 64]));
    assert_eq!(import.encode().len(), 65);
    assert!(!format!("{import:?}").contains('7'), "the key is not printed");
    assert_eq!(Command::GetStats(StatsKind::Radio).encode(), vec![0x38, 0x01]);
    // A long name is cut to 31 bytes on a character boundary.
    let long = "é".repeat(20);
    assert_eq!(Command::SetAdvertName(long).encode().len(), 1 + 30);
}

#[test]
fn commands_decode_as_they_encode() {
    let commands = vec![
        Command::AppStart {
            app_name: "moqui".to_string(),
        },
        Command::device_query(),
        Command::GetContacts { since: Some(42) },
        Command::GetContactByKey(rover()),
        Command::SendText {
            kind: TextType::Plain,
            attempt: 2,
            timestamp: 9,
            to: rover().prefix(),
            text: "x".into(),
        },
        Command::SendChannelText {
            channel: 3,
            timestamp: 9,
            text: "y".into(),
        },
        Command::SendChannelData {
            channel: 1,
            route: DataRoute::Flood,
            data_type: 0x100,
            payload: vec![1, 2],
        },
        Command::SendChannelData {
            channel: 1,
            route: DataRoute::Direct {
                path_len: 2,
                path: vec![9, 8],
            },
            data_type: 0x100,
            payload: vec![1],
        },
        Command::SyncNextMessage,
        Command::GetDeviceTime,
        Command::SetDeviceTime(5),
        Command::GetBattery,
        Command::GetChannel(2),
        Command::SetChannel {
            index: 2,
            name: "#ops".to_string(),
            secret: hashtag_secret("#ops"),
        },
        Command::SetAdvertName("Base".to_string()),
        Command::SetAdvertPosition { lat_e6: -1, lon_e6: 2 },
        Command::SendSelfAdvert { flood: false },
        Command::ResetPath(rover()),
        Command::RemoveContact(rover()),
        Command::ExportPrivateKey,
        Command::ImportPrivateKey(SecretKey::new([3; 64])),
        Command::GetStats(StatsKind::Packets),
        Command::GetTuningParams,
    ];
    for command in commands {
        assert_eq!(Command::decode(&command.encode()), Some(command.clone()), "{command:?}");
    }
    assert_eq!(Command::decode(&[0x02, 0x00]), Some(Command::raw(0x02, vec![0x00])));
    assert_eq!(Command::decode(&[]), None);
}

#[test]
fn framing_split_and_joined_reads() {
    let frames = [
        fixtures::SELF_INFO.to_vec(),
        fixtures::MSG_WAITING.to_vec(),
        fixtures::CONTACT.to_vec(),
    ];
    let mut stream = Vec::new();
    for frame in &frames {
        stream.extend(encode_frame(Direction::FromRadio, frame).unwrap());
    }
    // Joined: all in one read.
    let mut decoder = FrameDecoder::new(Direction::FromRadio);
    assert_eq!(decoder.push(&stream), frames.to_vec());
    // Split: one byte at a time.
    let mut decoder = FrameDecoder::new(Direction::FromRadio);
    let mut out = Vec::new();
    for byte in &stream {
        out.extend(decoder.push(std::slice::from_ref(byte)));
    }
    assert_eq!(out, frames.to_vec());
    // Split at every point into two reads.
    for at in 0..stream.len() {
        let mut decoder = FrameDecoder::new(Direction::FromRadio);
        let mut out = decoder.push(&stream[..at]);
        out.extend(decoder.push(&stream[at..]));
        assert_eq!(out, frames.to_vec(), "split at {at}");
    }
}

#[test]
fn framing_header_and_resync() {
    // The firmware writes '>' then the length LSB first (ArduinoSerialInterface.cpp writeFrame).
    assert_eq!(
        encode_frame(Direction::FromRadio, &[0x83]).unwrap(),
        vec![b'>', 1, 0, 0x83]
    );
    assert_eq!(
        encode_frame(Direction::ToRadio, &[0x0a]).unwrap(),
        vec![b'<', 1, 0, 0x0a]
    );
    let long = vec![0u8; 300];
    assert_eq!(encode_frame(Direction::ToRadio, &long), Err(FrameTooLong(300)));
    assert!(encode_frame(Direction::ToRadio, &long[..176]).is_ok());

    let mut decoder = FrameDecoder::new(Direction::FromRadio);
    // Boot text before the first frame, an empty frame, a false marker with a huge length, then a real frame.
    let mut stream = b"MeshCore v1.18 boot\r\n".to_vec();
    stream.extend([b'>', 0, 0]);
    stream.extend([b'>', 0xff, 0xff]);
    stream.extend(encode_frame(Direction::FromRadio, &[0x83]).unwrap());
    assert_eq!(decoder.push(&stream), vec![vec![0x83]]);
    assert_eq!(decoder.skipped(), 21 + 3);
    // A frame from the other direction ('<', an echo) is not taken for one of ours.
    let echo = encode_frame(Direction::ToRadio, &[0x0a]).unwrap();
    assert!(decoder.push(&echo).is_empty());
}

#[test]
fn codec_stream_and_datagram() {
    let mut codec = Codec::new(Framing::Stream);
    let bytes = codec.encode(&Command::SyncNextMessage).unwrap();
    assert_eq!(bytes, vec![b'<', 1, 0, 0x0a]);
    let mut stream = encode_frame(Direction::FromRadio, &fixtures::CONTACT_MSG_V3).unwrap();
    stream.extend(encode_frame(Direction::FromRadio, &fixtures::MSG_WAITING).unwrap());
    let (first, second) = stream.split_at(7);
    assert!(codec.feed(first).is_empty());
    let events = codec.feed(second);
    assert_eq!(events.len(), 2);
    assert!(matches!(events[0], Event::ContactMessage(_)));
    assert_eq!(events[1], Event::MessagesWaiting);

    // Bluetooth: one notification is one frame, no header.
    let ble = Codec::new(Framing::Datagram);
    assert_eq!(ble.encode(&Command::SyncNextMessage).unwrap(), vec![0x0a]);
    assert_eq!(ble.decode_frame(&fixtures::MSG_WAITING), Event::MessagesWaiting);
}

fn frame(payload: &[u8]) -> Vec<u8> {
    encode_frame(Direction::FromRadio, payload).unwrap()
}

#[test]
fn session_on_bluetooth_takes_the_largest_frame_whole() {
    // A v3 direct message with 160 bytes of text is 16 + 160 = 176 bytes, the largest frame (CM0): on Bluetooth one
    // notification, which a 179-byte MTU carries whole.
    let mut message = fixtures::CONTACT_MSG_V3[..16].to_vec();
    message.extend(std::iter::repeat_n(b'x', 160));
    assert_eq!(message.len(), consts::MAX_FRAME_SIZE);
    let t0 = Instant::now();
    let mut session: Session<u32> = Session::new(Framing::Datagram);
    session.submit(Command::SyncNextMessage, 1, t0);
    assert_eq!(
        session.poll_transmit(),
        Some(vec![0x0a]),
        "a Bluetooth write has no stream header"
    );
    session.handle_frame(&message, t0);
    match session.poll_output() {
        Some(Output::Reply {
            tag: 1,
            result: Ok(Reply::Frame(Event::ContactMessage(got))),
        }) => assert_eq!(got.text, "x".repeat(160)),
        other => panic!("unexpected {other:?}"),
    }
    // and a send of 160 bytes of text is written as one frame
    session.submit(
        Command::SendText {
            kind: TextType::Plain,
            attempt: 0,
            timestamp: 1,
            to: [0; 6],
            text: "y".repeat(160),
        },
        2,
        t0,
    );
    let written = session.poll_transmit().unwrap();
    assert!(written.len() <= consts::MAX_FRAME_SIZE);
    assert_eq!(written.first(), Some(&consts::cmd::SEND_TXT_MSG));
}

#[test]
fn session_one_command_at_a_time_with_pushes_apart() {
    let t0 = Instant::now();
    let mut session: Session<u32> = Session::new(Framing::Stream);
    session.submit(Command::GetBattery, 1, t0);
    session.submit(Command::SyncNextMessage, 2, t0);
    assert_eq!(session.poll_transmit(), Some(vec![b'<', 1, 0, 0x14]));
    assert_eq!(session.poll_transmit(), None, "the second waits for the first's answer");

    // A push in between goes out as an event and does not answer the command.
    session.handle_bytes(&frame(&fixtures::MSG_WAITING), t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Event(Event::MessagesWaiting))
    ));
    assert!(session.poll_output().is_none());

    session.handle_bytes(&frame(&fixtures::BATTERY), t0);
    match session.poll_output() {
        Some(Output::Reply {
            tag: 1,
            result: Ok(Reply::Frame(Event::Battery { millivolts: 3987, .. })),
        }) => {}
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(session.poll_transmit(), Some(vec![b'<', 1, 0, 0x0a]));
    session.handle_bytes(&frame(&fixtures::CONTACT_MSG_V3), t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: 2,
            result: Ok(Reply::Frame(Event::ContactMessage(_)))
        })
    ));
    assert!(!session.is_busy());
    // A reply nobody waits for is an event.
    session.handle_bytes(&frame(&fixtures::OK), t0);
    assert!(matches!(session.poll_output(), Some(Output::Event(Event::Ok(None)))));
}

#[test]
fn session_contacts_errors_and_timeouts() {
    let t0 = Instant::now();
    let mut session: Session<&str> = Session::with_timeout(Framing::Datagram, Duration::from_secs(5));
    session.submit(Command::GetContacts { since: None }, "contacts", t0);
    assert_eq!(session.poll_transmit(), Some(vec![0x04]));
    session.handle_frame(&fixtures::CONTACTS_START, t0);
    session.handle_frame(&fixtures::CONTACT, t0 + Duration::from_secs(4));
    session.handle_frame(&fixtures::MSG_WAITING, t0 + Duration::from_secs(4));
    // Each contact frame restarts the timeout.
    session.handle_timeout(t0 + Duration::from_secs(8));
    session.handle_frame(&fixtures::CONTACT, t0 + Duration::from_secs(8));
    session.handle_frame(&fixtures::END_OF_CONTACTS, t0 + Duration::from_secs(8));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Event(Event::MessagesWaiting))
    ));
    match session.poll_output() {
        Some(Output::Reply {
            tag: "contacts",
            result: Ok(Reply::Contacts { contacts, newest }),
        }) => {
            assert_eq!((contacts.len(), newest), (2, 1_764_590_100));
        }
        other => panic!("unexpected {other:?}"),
    }

    // More contacts than a radio holds: refused once the list ends, and the rest of it is no event.
    session.submit(Command::GetContacts { since: None }, "contacts", t0);
    session.handle_frame(&fixtures::CONTACTS_START, t0);
    for _ in 0..=MAX_CONTACTS {
        session.handle_frame(&fixtures::CONTACT, t0);
    }
    session.handle_frame(&fixtures::END_OF_CONTACTS, t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "contacts",
            result: Err(ExchangeError::TooManyContacts)
        })
    ));
    assert!(session.poll_output().is_none());
    // A list that never ends has its time, however steadily contacts come.
    let mut endless: Session<&str> = Session::with_timeout(Framing::Datagram, Duration::from_secs(5));
    endless.submit(Command::GetContacts { since: None }, "contacts", t0);
    endless.handle_frame(&fixtures::CONTACTS_START, t0);
    for second in 0..CONTACTS_WITHIN.as_secs() {
        endless.handle_frame(&fixtures::CONTACT, t0 + Duration::from_secs(second));
    }
    assert_eq!(endless.poll_timeout(), Some(t0 + CONTACTS_WITHIN));

    // An error answers the command in flight.
    session.submit(Command::GetChannel(9), "channel", t0);
    session.handle_frame(&fixtures::ERR_NOT_FOUND, t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "channel",
            result: Err(ExchangeError::Radio(ErrorCode::NotFound))
        })
    ));
    session.submit(Command::ExportPrivateKey, "key", t0);
    session.handle_frame(&fixtures::DISABLED, t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "key",
            result: Err(ExchangeError::Disabled)
        })
    ));

    // No answer: a timeout, and the next command goes.
    while session.poll_transmit().is_some() {}
    session.submit(Command::GetDeviceTime, "time", t0);
    session.submit(Command::GetBattery, "battery", t0);
    assert_eq!(session.poll_transmit(), Some(vec![0x05]));
    assert_eq!(session.poll_transmit(), None);
    assert_eq!(session.poll_timeout(), Some(t0 + Duration::from_secs(5)));
    session.handle_timeout(t0 + Duration::from_secs(4));
    assert!(session.poll_output().is_none());
    session.handle_timeout(t0 + Duration::from_secs(5));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "time",
            result: Err(ExchangeError::Timeout)
        })
    ));
    // A probe of another kind (battery, as the late command was a time query) goes before the queued battery.
    assert_eq!(session.poll_transmit(), Some(vec![0x14]));
    assert_eq!(session.poll_transmit(), None);
    assert_eq!(session.timeouts_in_a_row(), 1);
    // The late answer to the timed-out command is an event; the probe's answer goes to no one.
    session.handle_frame(&fixtures::CURRENT_TIME, t0 + Duration::from_secs(6));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Event(Event::CurrentTime(_)))
    ));
    session.handle_frame(&fixtures::BATTERY, t0 + Duration::from_secs(6));
    assert!(session.poll_output().is_none());
    assert_eq!(session.timeouts_in_a_row(), 0);
    assert_eq!(
        session.poll_transmit(),
        Some(vec![0x14]),
        "now the queued battery query"
    );

    // The link drops: what is in flight and queued fails.
    session.submit(Command::SyncNextMessage, "sync", t0);
    session.disconnect();
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "battery",
            result: Err(ExchangeError::NotConnected)
        })
    ));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "sync",
            result: Err(ExchangeError::NotConnected)
        })
    ));
    assert!(!session.is_busy());

    // A channel text is answered by Ok in the firmware and by Sent in the document; both answer it.
    session.submit(
        Command::SendChannelText {
            channel: 0,
            timestamp: 1,
            text: "x".into(),
        },
        "text",
        t0,
    );
    session.handle_frame(&fixtures::SENT, t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "text",
            result: Ok(_)
        })
    ));

    // A command too long for a frame fails at once.
    let long = Command::SendChannelText {
        channel: 0,
        timestamp: 1,
        text: "x".repeat(200),
    };
    session.submit(long, "long", t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: "long",
            result: Err(ExchangeError::TooLong(_))
        })
    ));
}

#[test]
fn prefixes_resolve_to_one_or_are_refused() {
    let key = |first: u8| {
        let mut k = fixtures::ROVER_KEY;
        k[31] = first;
        PublicKey(k)
    };
    assert_eq!(key(1).prefix(), key(2).prefix());
    assert_eq!(PublicKey::from_hex(&rover().to_hex()), Some(rover()));
    assert_eq!(unhex("0aFf"), Some(vec![0x0a, 0xff]));
    assert_eq!(unhex("abc"), None);
    assert_eq!(path_byte_len(0x42), 4, "2 hops of 2-byte hashes");
}

#[test]
fn a_room_post_is_never_a_direct_message_from_its_author() {
    use crate::{MeshEvent, NodeKey};
    // A plain direct message names its sender.
    let plain = mesh_event(LinkEvent::Event(Event::decode(&fixtures::CONTACT_MSG_V3)));
    assert!(matches!(plain, Some(MeshEvent::Direct { from, .. }) if from == NodeKey(rover().prefix().to_vec())));
    // A signed one is a room server (the sender) relaying another author's post, with the post's time.
    let post = mesh_event(LinkEvent::Event(Event::decode(&fixtures::CONTACT_MSG_SIGNED)));
    assert_eq!(
        post,
        Some(MeshEvent::RoomPost {
            room: NodeKey(rover().prefix().to_vec()),
            author: crate::AuthorPrefix(vec![0xa1, 0xb2, 0xc3, 0xd4]),
            posted_at: 1_234_567_890,
            text: "ok".to_string(),
            hops: None,
            snr: Some(-2.5),
        })
    );
    // CLI traffic between radios is neither.
    let mut cli = fixtures::CONTACT_MSG_V3;
    cli[11] = TextType::CliData.code();
    assert_eq!(mesh_event(LinkEvent::Event(Event::decode(&cli))), None);
}

#[test]
fn a_late_reply_after_a_timeout_does_not_answer_the_next_command() {
    let t0 = Instant::now();
    let sent = |ack: u8| [0x06, 0x00, ack, 0, 0, 0, 0x10, 0x27, 0, 0];
    let text = |n: u32| Command::SendText {
        kind: TextType::Plain,
        attempt: 0,
        timestamp: n,
        to: rover().prefix(),
        text: "x".into(),
    };
    let mut session: Session<u32> = Session::with_timeout(Framing::Datagram, Duration::from_secs(5));
    session.submit(text(1), 1, t0);
    session.submit(text(2), 2, t0);
    let _ = session.poll_transmit();
    session.handle_timeout(t0 + Duration::from_secs(5));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: 1,
            result: Err(ExchangeError::Timeout)
        })
    ));
    // The probe (a time query) goes before the second send.
    assert_eq!(session.poll_transmit(), Some(vec![0x05]));
    // The first send's late answer, then an error late too: both are events, and the probe still waits.
    session.handle_frame(&sent(1), t0 + Duration::from_secs(6));
    session.handle_frame(&fixtures::ERR_NOT_FOUND, t0 + Duration::from_secs(6));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Event(Event::Sent { expected_ack: 1, .. }))
    ));
    assert!(matches!(session.poll_output(), Some(Output::Event(Event::Err(_)))));
    assert_eq!(session.poll_transmit(), None);
    session.handle_frame(&fixtures::CURRENT_TIME, t0 + Duration::from_secs(6));
    assert!(session.poll_output().is_none());
    // The second send gets its own answer.
    assert_eq!(session.poll_transmit().map(|b| b[0]), Some(0x02));
    session.handle_frame(&sent(2), t0 + Duration::from_secs(7));
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply {
            tag: 2,
            result: Ok(Reply::Frame(Event::Sent { expected_ack: 2, .. }))
        })
    ));

    // A probe that times out too: two in a row, and no third probe.
    session.submit(Command::GetBattery, 3, t0);
    let _ = session.poll_transmit();
    session.handle_timeout(t0 + Duration::from_secs(20));
    let _ = session.poll_output();
    assert_eq!(session.poll_transmit(), Some(vec![0x05]));
    session.handle_timeout(t0 + Duration::from_secs(30));
    assert_eq!(session.timeouts_in_a_row(), 2);
    assert_eq!(session.poll_transmit(), None);
    assert!(!session.is_busy());
}

#[test]
fn key_bytes_stay_out_of_debug_and_events() {
    // A key frame cut short is malformed, without its bytes.
    let short = Event::decode(&fixtures::PRIVATE_KEY[..40]);
    assert_eq!(
        short,
        Event::Malformed {
            code: 0x0e,
            body: vec![]
        }
    );
    // A raw key import prints its length only; another raw command prints its body.
    let import = Command::raw(0x18, vec![0x5a; 64]);
    assert_eq!(
        format!("{import:?}"),
        "Raw(RawCommand { code: 24, body: <64 bytes redacted> })"
    );
    assert!(format!("{:?}", Command::raw(0x7f, vec![1, 2])).contains("[1, 2]"));
}

#[test]
fn a_contact_frame_before_the_list_starts_is_not_part_of_it() {
    let t0 = Instant::now();
    let mut session: Session<u8> = Session::new(Framing::Datagram);
    session.submit(Command::GetContacts { since: None }, 1, t0);
    let _ = session.poll_transmit();
    // A late answer to an earlier contact lookup, before the list's start frame.
    session.handle_frame(&fixtures::CONTACT, t0);
    assert!(matches!(session.poll_output(), Some(Output::Event(Event::Contact(_)))));
    session.handle_frame(&fixtures::CONTACTS_START, t0);
    session.handle_frame(&fixtures::CONTACT, t0);
    session.handle_frame(&fixtures::END_OF_CONTACTS, t0);
    assert!(matches!(
        session.poll_output(),
        Some(Output::Reply { tag: 1, result: Ok(Reply::Contacts { ref contacts, .. }) }) if contacts.len() == 1
    ));
}

#[test]
fn the_contact_cache_refuses_reads_across_links_and_keeps_deletions() {
    use super::connection::{ContactCache, Merged};
    let Event::Contact(rover_contact) = Event::decode(&fixtures::CONTACT) else {
        panic!("not a contact")
    };
    let mut cache = ContactCache::default();
    cache.reset(1);

    // A read begun on link 1 and answered after a reconnect (link 2, perhaps another radio) is not merged.
    let mark = cache.mark();
    cache.reset(2);
    assert_eq!(cache.merge(mark, vec![rover_contact.clone()], 5), Merged::OtherLink);
    assert!(cache.contacts.is_empty());

    // A read that began before the radio's deletion push does not bring the contact back, and the next check reads
    // everything again in case it was added anew.
    assert_eq!(
        cache.merge(cache.mark(), vec![rover_contact.clone()], 5),
        Merged::Complete
    );
    cache.complete = true;
    let mark = cache.mark();
    cache.delete(rover());
    assert_eq!(cache.merge(mark, vec![rover_contact.clone()], 5), Merged::Partial);
    assert!(cache.contacts.is_empty());
    assert!(!cache.complete);
    // A read after the deletion takes it again.
    assert_eq!(
        cache.merge(cache.mark(), vec![rover_contact.clone()], 5),
        Merged::Complete
    );
    assert_eq!(cache.contacts.len(), 1);

    // More deletions during a read than are remembered: nothing merged, and the cache marked incomplete.
    cache.complete = true;
    let mark = cache.mark();
    for n in 0..300u32 {
        let mut key = [0u8; 32];
        key[..4].copy_from_slice(&n.to_le_bytes());
        cache.delete(PublicKey(key));
    }
    assert_eq!(cache.merge(mark, vec![rover_contact.clone()], 5), Merged::Forgotten);
    assert!(!cache.complete);
    cache.restore_pending(mark, vec![rover()]);
    assert_eq!(cache.pending, vec![rover()]);
    cache.pending.clear();
    // After a reconnect the old link's keys are not put back.
    let old_mark = cache.mark();
    cache.reset(3);
    cache.restore_pending(old_mark, vec![rover()]);
    assert!(cache.pending.is_empty());

    // Heard again: its key waits to be read by key.
    cache.heard(rover());
    cache.heard(rover());
    assert_eq!(cache.pending, vec![rover()]);
}

#[test]
fn the_event_queue_coalesces_waiting_and_full_only() {
    use super::connection::Queue;
    let ev = |e: Event| LinkEvent::Event(e);
    let mut queue = Queue::default();
    // Repeats of messages-waiting and contacts-full wait once.
    for _ in 0..5 {
        assert_eq!(queue.push(ev(Event::MessagesWaiting), 8), 0);
        assert_eq!(queue.push(ev(Event::ContactsFull), 8), 0);
    }
    assert_eq!((queue.len(), queue.kept_len()), (2, 2));
    // Read, the next one waits again.
    assert_eq!(queue.pop_front(), Some(ev(Event::MessagesWaiting)));
    assert_eq!(queue.push(ev(Event::MessagesWaiting), 8), 0);
    assert_eq!(queue.len(), 2);
    // Deletions are not coalesced: deleted, heard again, deleted again reaches the reader as it happened.
    queue.push(ev(Event::ContactDeleted(rover())), 8);
    queue.push(ev(Event::Advert(rover())), 8);
    queue.push(ev(Event::ContactDeleted(rover())), 8);
    let mut left = Vec::new();
    while let Some(event) = queue.pop_front() {
        left.push(event);
    }
    assert_eq!(
        left,
        [
            ev(Event::ContactsFull),
            ev(Event::MessagesWaiting),
            ev(Event::ContactDeleted(rover())),
            ev(Event::Advert(rover())),
            ev(Event::ContactDeleted(rover())),
        ]
    );
    assert_eq!(queue.kept_len(), 0);
}

#[test]
fn past_the_ceiling_acks_go_first_then_link_events_and_never_messages() {
    use super::connection::Queue;
    let ack = |ack: u32| LinkEvent::Event(Event::SendConfirmed { ack, round_trip_ms: 0 });
    let message = LinkEvent::Event(Event::decode(&fixtures::CONTACT_MSG_V3));
    let up = || LinkEvent::Connected {
        self_info: Box::new(match Event::decode(&fixtures::SELF_INFO) {
            Event::SelfInfo(info) => *info,
            other => panic!("not self info: {other:?}"),
        }),
        device_info: None,
    };
    let down = |n: u32| LinkEvent::Disconnected { reason: n.to_string() };
    // Capacity 1, so the ceiling is 4.
    let mut queue = Queue::default();
    let mut dropped = 0;
    for event in [up(), message.clone(), ack(1), ack(2), ack(3), down(1), up(), down(2)] {
        dropped += queue.push(event, 1);
    }
    // ack 1, 2 and 3 went first, then the oldest link event.
    assert_eq!(dropped, 4);
    assert_eq!(queue.len(), 4);
    for _ in 0..2 {
        dropped += queue.push(message.clone(), 1);
    }
    // Two more link events went for the messages; the newest stays, with every message.
    assert_eq!(dropped, 6);
    let mut left = Vec::new();
    while let Some(event) = queue.pop_front() {
        left.push(event);
    }
    assert_eq!(left.len(), 4);
    assert_eq!(left.iter().filter(|e| **e == message).count(), 3);
    assert_eq!(left[1], down(2), "the newest link event is the last to go");
    assert_eq!(queue.kept_len(), 0);
}

#[test]
fn the_event_queue_memory_stays_bounded() {
    use super::connection::Queue;
    let advert = |n: u32| {
        let mut key = [0u8; 32];
        key[..4].copy_from_slice(&n.to_le_bytes());
        LinkEvent::Event(Event::Advert(PublicKey(key)))
    };
    // A reader that keeps up: 100k droppable events through, memory as for a handful.
    let mut queue = Queue::default();
    for n in 0..100_000 {
        assert_eq!(queue.push(advert(n), 64), 0);
        assert!(queue.pop_front().is_some());
        assert!(queue.allocated() <= 64, "grew to {}", queue.allocated());
    }
    // A stalled reader under a flood: the queue stays at its capacity.
    let mut dropped = 0;
    for n in 0..100_000 {
        dropped += queue.push(advert(n), 64);
    }
    assert_eq!((queue.len(), dropped), (64, 100_000 - 64));
    assert!(queue.allocated() <= 128, "grew to {}", queue.allocated());
}

#[test]
fn a_full_queue_drops_the_oldest_droppable_event_first() {
    use super::connection::Queue;
    let ev = |e: Event| LinkEvent::Event(e);
    let mut queue = Queue::default();
    queue.push(ev(Event::PathUpdated(rover())), 3);
    queue.push(ev(Event::decode(&fixtures::CONTACT_MSG_V3)), 3);
    queue.push(ev(Event::Advert(rover())), 3);
    // Full: the path update goes for the acknowledgement, then the advert for the next.
    assert_eq!(
        queue.push(
            ev(Event::SendConfirmed {
                ack: 1,
                round_trip_ms: 0
            }),
            3
        ),
        1
    );
    assert_eq!(
        queue.push(
            ev(Event::SendConfirmed {
                ack: 2,
                round_trip_ms: 0
            }),
            3
        ),
        1
    );
    assert_eq!(queue.len(), 3);
    assert!(matches!(
        queue.pop_front(),
        Some(LinkEvent::Event(Event::ContactMessage(_)))
    ));
    assert_eq!(queue.kept_len(), 2);
}
