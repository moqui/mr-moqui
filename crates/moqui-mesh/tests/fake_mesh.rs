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

//! The MeshCore connection end to end over TCP against fake radios (plans/archive/Chat-Mesh.md §5): direct messages
//! with their acknowledgements and a lost one, channel messages and datagrams, waiting messages drained with sync-next,
//! adverts with positions, key export and import, battery and airtime, reconnect, and refused commands.

use std::time::{Duration, Instant};

use moqui_mesh::fake::{FakeMesh, FakeRadio, FakeRadioConfig};
use moqui_mesh::link::TcpConnector;
use moqui_mesh::meshcore::{hashtag_secret, Command, ConnectOptions, Connection, Contact, MeshCore, PrefixMatch};
use moqui_mesh::{ChannelRef, MeshError, MeshEvent, MeshNetwork, NodeKey, PacketMark, SenderMatch};

const WAIT: Duration = Duration::from_secs(2);

fn connect(radio: &FakeRadio, auto_sync: bool) -> MeshCore {
    let options = ConnectOptions {
        command_timeout: Duration::from_secs(1),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        auto_sync,
        keepalive: None,
        ..ConnectOptions::default()
    };
    let core = MeshCore::new(Connection::start(TcpConnector::new("127.0.0.1", radio.port()), options));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    core
}

/// The first event that matches, failing the test after [`WAIT`].
fn wait_for(core: &MeshCore, wanted: impl Fn(&MeshEvent) -> bool) -> MeshEvent {
    let until = Instant::now() + WAIT;
    while let Some(event) = core.next_event(until.saturating_duration_since(Instant::now())) {
        if wanted(&event) {
            return event;
        }
    }
    panic!("no matching event within {WAIT:?}");
}

/// No event that matches arrives within `wait`.
fn assert_none(core: &MeshCore, wait: Duration, unwanted: impl Fn(&MeshEvent) -> bool) {
    let until = Instant::now() + wait;
    while let Some(event) = core.next_event(until.saturating_duration_since(Instant::now())) {
        assert!(!unwanted(&event), "unexpected {event:?}");
    }
}

fn key(radio: &FakeRadio) -> NodeKey {
    NodeKey(radio.public_key().0.to_vec())
}

fn pair() -> (FakeMesh, FakeRadio, FakeRadio) {
    let mesh = FakeMesh::new();
    let alpha = mesh.add(FakeRadioConfig::named("Alpha")).unwrap();
    let bravo = mesh.add(FakeRadioConfig::named("Bravo")).unwrap();
    mesh.introduce(&alpha, &bravo);
    (mesh, alpha, bravo)
}

#[test]
fn a_direct_message_is_acknowledged_and_learns_a_route() {
    let (_mesh, alpha, bravo) = pair();
    let a = connect(&alpha, true);
    let b = connect(&bravo, true);
    assert_eq!(a.identity().map(|i| i.name), Some("Alpha".to_string()));

    let sent = a.send_direct(&key(&bravo), "hello bravo", 1_764_590_000, 0).unwrap();
    assert!(sent.flood, "no route yet, so it floods");
    assert_eq!(sent.timeout, Duration::from_secs(3));
    let ack = wait_for(&a, |e| matches!(e, MeshEvent::Acknowledged { .. }));
    assert!(matches!(ack, MeshEvent::Acknowledged { ack, .. } if ack == sent.ack));
    wait_for(
        &a,
        |e| matches!(e, MeshEvent::PathUpdated { key } if *key == NodeKey(bravo.public_key().0.to_vec())),
    );

    let received = wait_for(&b, |e| matches!(e, MeshEvent::Direct { .. }));
    let MeshEvent::Direct {
        from,
        sender_key,
        sent_at,
        mark,
        text,
        hops,
        snr,
    } = received
    else {
        unreachable!()
    };
    assert_eq!(from, NodeKey(alpha.public_key().prefix().to_vec()));
    // MeshCore's radios authenticate the sender and name it by prefix: resolved among the contacts, never carried
    assert_eq!(sender_key, None);
    // and its time is the sender's own
    assert_eq!(mark, PacketMark::SenderTime);
    assert_eq!(
        (sent_at, text.as_str(), hops, snr),
        (1_764_590_000, "hello bravo", Some(0), Some(8.0))
    );
    let prefix: [u8; 6] = from.0.as_slice().try_into().unwrap();
    assert!(matches!(b.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(c) if c.name == "Alpha"));

    // The second send goes by the learned route.
    let again = a.send_direct(&key(&bravo), "second", 1_764_590_001, 0).unwrap();
    assert!(!again.flood);
    let MeshEvent::Direct { hops, .. } = wait_for(&b, |e| matches!(e, MeshEvent::Direct { .. })) else {
        unreachable!()
    };
    assert_eq!(hops, None, "came by a direct route");
}

#[test]
fn a_lost_acknowledgement_then_a_resend_by_flood() {
    let mesh = FakeMesh::new();
    let mut config = FakeRadioConfig::named("Alpha");
    config.ack_timeout_ms = 150;
    let alpha = mesh.add(config).unwrap();
    let bravo = mesh.add(FakeRadioConfig::named("Bravo")).unwrap();
    mesh.introduce(&alpha, &bravo);
    alpha.lose_next_acks(1);
    let a = connect(&alpha, true);

    let sent = a.send_direct(&key(&bravo), "are you there", 100, 0).unwrap();
    assert_eq!(sent.timeout, Duration::from_millis(150));
    assert_none(&a, sent.timeout, |e| matches!(e, MeshEvent::Acknowledged { .. }));

    // The delivery's second try: forget the route and send again as attempt 1.
    a.reset_route(&key(&bravo)).unwrap();
    let resent = a.send_direct(&key(&bravo), "are you there", 100, 1).unwrap();
    assert!(resent.flood);
    assert_ne!(resent.ack, sent.ack, "the attempt is part of the acknowledgement code");
    let ack = wait_for(&a, |e| matches!(e, MeshEvent::Acknowledged { .. }));
    assert!(matches!(ack, MeshEvent::Acknowledged { ack, .. } if ack == resent.ack));
    assert_eq!(
        bravo.waiting(),
        2,
        "Bravo's app is not connected; its radio keeps both copies for it"
    );
}

#[test]
fn an_unknown_recipient_and_a_stranger() {
    let (mesh, alpha, _bravo) = pair();
    let stranger = mesh.add(FakeRadioConfig::named("Stranger")).unwrap();
    let a = connect(&alpha, true);
    // Alpha has no contact for the stranger: the radio refuses.
    assert_eq!(a.send_direct(&key(&stranger), "hi", 1, 0), Err(MeshError::UnknownNode));
    // The stranger knows Alpha, but Alpha does not know the stranger, so Alpha's radio cannot read it.
    stranger.add_contact(alpha.contact());
    stranger.send_direct(&alpha.public_key(), "let me in");
    assert_none(&a, Duration::from_millis(150), |e| {
        matches!(e, MeshEvent::Direct { .. })
    });
    assert_eq!(alpha.waiting(), 0);
}

#[test]
fn channel_messages_and_datagrams() {
    let (_mesh, alpha, bravo) = pair();
    let a = connect(&alpha, true);
    let b = connect(&bravo, true);

    a.send_channel(0, "hi all", 5).unwrap();
    let event = wait_for(&b, |e| matches!(e, MeshEvent::Channel { .. }));
    assert!(
        matches!(event, MeshEvent::Channel { channel: ChannelRef::Slot(0), sent_at: 5, ref text, .. } if text == "Alpha: hi all")
    );

    // The same hashtag channel in different slots.
    a.set_channel(1, "#ops", hashtag_secret("#ops")).unwrap();
    b.set_channel(3, "#ops", hashtag_secret("#ops")).unwrap();
    a.send_channel(1, "gate open", 6).unwrap();
    let event = wait_for(&b, |e| {
        matches!(
            e,
            MeshEvent::Channel {
                channel: ChannelRef::Slot(3),
                ..
            }
        )
    });
    assert!(matches!(event, MeshEvent::Channel { ref text, .. } if text == "Alpha: gate open"));

    a.send_data(1, 0xff01, &[1, 2, 3]).unwrap();
    let event = wait_for(&b, |e| matches!(e, MeshEvent::Data { .. }));
    assert_eq!(
        event,
        MeshEvent::Data {
            channel: ChannelRef::Slot(3),
            app: 0xff01,
            payload: vec![1, 2, 3],
            hops: Some(0),
            snr: Some(8.0)
        }
    );

    // Over the limit: refused before the radio would cut it.
    let long = "x".repeat(160);
    assert!(matches!(
        a.send_channel(0, &long, 7),
        Err(MeshError::TooLong { max: 153, .. })
    ));
    assert!(matches!(
        a.send_data(1, 0xff01, &[0; 166]),
        Err(MeshError::TooLong { max: 165, .. })
    ));
    // A slot with nothing in it.
    assert_eq!(a.send_channel(5, "nobody", 8), Err(MeshError::UnknownNode));
}

#[test]
fn waiting_messages_are_drained_with_sync_next() {
    let (_mesh, alpha, bravo) = pair();
    // Heard while no app was connected.
    for (i, text) in ["one", "two", "three"].iter().enumerate() {
        bravo.queue_direct_from(&alpha.public_key(), 10 + i as u32, text);
    }
    assert_eq!(bravo.waiting(), 3);
    let b = connect(&bravo, false);
    let drained = b.fetch_waiting().unwrap();
    let texts: Vec<&str> = drained
        .iter()
        .map(|e| match e {
            MeshEvent::Direct { text, .. } => text.as_str(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(texts, ["one", "two", "three"]);
    assert_eq!(b.fetch_waiting().unwrap(), vec![]);

    // While connected the radio says so, and the caller fetches when it chooses.
    bravo.queue_direct_from(&alpha.public_key(), 20, "four");
    wait_for(&b, |e| *e == MeshEvent::MessagesWaiting);
    assert_eq!(b.fetch_waiting().unwrap().len(), 1);

    // With auto sync, the connection fetches them itself.
    bravo.queue_direct_from(&alpha.public_key(), 21, "five");
    drop(b);
    let b = connect(&bravo, true);
    let event = wait_for(&b, |e| matches!(e, MeshEvent::Direct { .. }));
    assert!(matches!(event, MeshEvent::Direct { ref text, .. } if text == "five"));
    assert_eq!(bravo.waiting(), 0);
}

#[test]
fn a_full_queue_drops_channel_messages_first() {
    let mut config = FakeRadioConfig::named("Small");
    config.queue_capacity = 2;
    let radio = FakeRadio::standalone(config).unwrap();
    let sender = moqui_mesh::meshcore::PublicKey([9; 32]);
    let public = moqui_mesh::meshcore::consts::PUBLIC_CHANNEL_SECRET;
    assert!(radio.queue_channel_message(&public, 1, "Someone: chatter"));
    radio.queue_direct_from(&sender, 2, "first");
    radio.queue_direct_from(&sender, 3, "second");
    radio.queue_direct_from(&sender, 4, "third, dropped");
    let core = connect(&radio, false);
    let texts: Vec<String> = core
        .fetch_waiting()
        .unwrap()
        .into_iter()
        .map(|e| match e {
            MeshEvent::Direct { text, .. } => text,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(texts, ["first", "second"]);
}

#[test]
fn adverts_carry_positions_and_add_contacts() {
    let mesh = FakeMesh::new();
    let alpha = mesh.add(FakeRadioConfig::named("Alpha")).unwrap();
    let bravo = mesh.add(FakeRadioConfig::named("Bravo")).unwrap();
    let b = connect(&bravo, true);
    alpha.set_position(47.6062, -122.3321);
    alpha.advertise();
    // Added by the radio's auto-add: pushed by key alone, as the firmware does; the details are in the contacts.
    let event = wait_for(&b, |e| matches!(e, MeshEvent::Advert { .. }));
    assert_eq!(
        event,
        MeshEvent::Advert {
            key: key(&alpha),
            not_stored: None
        }
    );
    let contacts = b.contacts().unwrap();
    assert_eq!((contacts.len(), contacts[0].name.as_str()), (1, "Alpha"));
    assert_eq!(contacts[0].position, Some((47.6062, -122.3321)));
    // Heard again, the same.
    alpha.advertise();
    let event = wait_for(&b, |e| matches!(e, MeshEvent::Advert { .. }));
    assert_eq!(
        event,
        MeshEvent::Advert {
            key: key(&alpha),
            not_stored: None
        }
    );
    assert_eq!(b.contacts().unwrap().len(), 1);

    // Our own advert, with our position set through the connection.
    let a = connect(&alpha, true);
    a.set_position(1.5, 2.25).unwrap();
    a.send_advert(true).unwrap();
    wait_for(&b, |e| matches!(e, MeshEvent::Advert { .. }));
    let contacts = b.contacts().unwrap();
    assert_eq!(contacts[0].position, Some((1.5, 2.25)));
}

#[test]
fn a_replacement_radio_keeps_the_identity() {
    let mesh = FakeMesh::new();
    let old = mesh.add(FakeRadioConfig::named("Old")).unwrap();
    let new = mesh.add(FakeRadioConfig::named("New")).unwrap();
    let key = connect(&old, true).export_private_key().unwrap();
    assert_eq!(key.expose(), &old.private_key());
    let replacement = connect(&new, true);
    replacement.import_private_key(key).unwrap();
    assert_eq!(new.public_key(), old.public_key());
    // the connection says the identity it has now, with no reconnect
    assert_eq!(
        replacement.identity().map(|identity| identity.key),
        Some(NodeKey(old.public_key().0.to_vec()))
    );

    let mut locked = FakeRadioConfig::named("Locked");
    locked.key_export = false;
    let locked = FakeRadio::standalone(locked).unwrap();
    assert_eq!(connect(&locked, true).export_private_key(), Err(MeshError::Unsupported));
}

#[test]
fn radio_state_settings_and_refusals() {
    let (_mesh, alpha, _bravo) = pair();
    alpha.set_battery_mv(3712);
    let a = connect(&alpha, true);
    let state = a.radio_state().unwrap();
    assert!(state.connected);
    assert_eq!(state.battery_mv, Some(3712));
    assert_eq!(state.heard.len(), 1);
    assert!(state.airtime_tx_secs.is_some());
    assert_eq!(a.connection().status().battery_mv, Some(3712));

    let settings = a.radio_settings().unwrap();
    assert_eq!(settings.name, "Alpha");
    assert_eq!(
        (settings.frequency_khz, settings.bandwidth_hz, settings.spreading_factor),
        (869_618, 62_500, 8)
    );
    let clock = settings.clock.unwrap();
    // The connection set the radio's clock at connect; the radio refuses to go back.
    assert!(matches!(a.set_clock(clock - 3600), Err(MeshError::Refused(_))));
    a.set_clock(clock + 60).unwrap();
    a.set_name("Alpha Base").unwrap();
    assert_eq!(alpha.name(), "Alpha Base");
    // The channel limit follows the new name (160 bytes less "Alpha Base: ").
    assert!(matches!(
        a.send_channel(0, &"x".repeat(150), 9),
        Err(MeshError::TooLong { max: 148, .. })
    ));

    // An unknown command code is refused, not a hang.
    assert_eq!(a.request(Command::raw(0x7f, vec![])), Err(MeshError::Unsupported));
}

#[test]
fn an_ambiguous_prefix_is_refused() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Base")).unwrap();
    let mut one = radio.contact();
    let mut two = radio.contact();
    one.key.0 = [7; 32];
    two.key.0 = [7; 32];
    two.key.0[31] = 8;
    radio.add_contact(one);
    radio.add_contact(two);
    let core = connect(&radio, true);
    assert_eq!(core.resolve_prefix(&[7; 6]).unwrap(), PrefixMatch::Ambiguous);
    assert_eq!(core.resolve_prefix(&[8; 6]).unwrap(), PrefixMatch::None);
}

/// A contact whose key shares `radio`'s 48-bit prefix and differs after it.
fn imposter_of(radio: &FakeRadio) -> Contact {
    let mut imposter = radio.contact();
    imposter.key.0[31] ^= 1;
    imposter.name = "Imposter".to_string();
    imposter
}

#[test]
fn a_send_to_a_shared_prefix_is_refused() {
    let (_mesh, alpha, bravo) = pair();
    let a = connect(&alpha, true);
    a.send_direct(&key(&bravo), "hello", 1, 0).unwrap();
    // A ground key with Bravo's prefix lands in Alpha's contacts with no push: the read before the send finds it, and
    // the send is refused, since the radio would send to whichever contact with the prefix it finds first.
    alpha.add_contact(imposter_of(&bravo));
    assert_eq!(
        a.send_direct(&key(&bravo), "for the admin", 2, 0),
        Err(MeshError::AmbiguousNode)
    );
    // Only a full key, and no empty text.
    let prefix_only = NodeKey(bravo.public_key().prefix().to_vec());
    assert_eq!(a.send_direct(&prefix_only, "x", 3, 0), Err(MeshError::UnknownNode));
    assert_eq!(a.send_direct(&key(&bravo), "", 3, 0), Err(MeshError::Empty));
}

#[test]
fn a_contact_added_after_the_last_read_makes_a_prefix_ambiguous() {
    let (_mesh, alpha, bravo) = pair();
    let a = connect(&alpha, true);
    let prefix = bravo.public_key().prefix();
    assert!(matches!(a.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(c) if c.name == "Bravo"));
    // Heard by advert while connected: the new-contact push reaches the cache.
    let imposter = imposter_of(&bravo);
    alpha.hear_advert(imposter.clone());
    wait_for(&a, |e| matches!(e, MeshEvent::Advert { not_stored: None, .. }));
    assert_eq!(a.resolve_prefix(&prefix).unwrap(), PrefixMatch::Ambiguous);
    // Deleted, with its push: Bravo alone again.
    alpha.delete_contact(&imposter.key);
    assert!(matches!(a.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(c) if c.name == "Bravo"));
}

#[test]
fn a_radio_that_stops_answering_is_reconnected() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Base")).unwrap();
    let options = ConnectOptions {
        command_timeout: Duration::from_millis(100),
        keepalive: Some(Duration::from_millis(100)),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        ..ConnectOptions::default()
    };
    let core = MeshCore::new(Connection::start(TcpConnector::new("127.0.0.1", radio.port()), options));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    core.radio_state().unwrap();
    // The link stays open, but the keepalive goes unanswered.
    radio.set_silent(true);
    let lost = wait_for(&core, |e| matches!(e, MeshEvent::Disconnected { .. }));
    assert_eq!(
        lost,
        MeshEvent::Disconnected {
            reason: "the radio stopped answering its keepalive".to_string()
        }
    );
    radio.set_silent(false);
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    assert!(core.radio_state().is_ok());
}

#[test]
fn a_command_and_its_probe_unanswered_end_the_link() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Base")).unwrap();
    let options = ConnectOptions {
        command_timeout: Duration::from_millis(100),
        keepalive: None,
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        ..ConnectOptions::default()
    };
    let core = MeshCore::new(Connection::start(TcpConnector::new("127.0.0.1", radio.port()), options));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    // Let the connect's own commands (the clock, the fetch) finish first.
    core.radio_state().unwrap();
    radio.set_silent(true);
    // No keepalive: the caller's command times out, the probe after it too, and that ends the link.
    assert_eq!(core.radio_settings(), Err(MeshError::Timeout));
    let lost = wait_for(&core, |e| matches!(e, MeshEvent::Disconnected { .. }));
    assert_eq!(
        lost,
        MeshEvent::Disconnected {
            reason: "the radio answered neither a command nor the probe after it".to_string()
        }
    );
    radio.set_silent(false);
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
}

#[test]
fn a_node_the_radio_does_not_store_is_announced_whole_and_not_cached() {
    let mut config = FakeRadioConfig::named("Manual");
    config.auto_add_contacts = false;
    let mesh = FakeMesh::new();
    let manual = mesh.add(config).unwrap();
    let bravo = mesh.add(FakeRadioConfig::named("Bravo")).unwrap();
    manual.add_contact(bravo.contact());
    let core = connect(&manual, true);
    let prefix = bravo.public_key().prefix();
    assert!(matches!(core.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(_)));
    // A node sharing Bravo's prefix is heard, but a radio in manual mode does not store it: the push carries it whole,
    // and it is not taken for a contact.
    let imposter = imposter_of(&bravo);
    manual.hear_advert(imposter.clone());
    let event = wait_for(&core, |e| matches!(e, MeshEvent::Advert { .. }));
    assert!(matches!(event, MeshEvent::Advert { not_stored: Some(ref c), .. } if c.name == "Imposter"));
    assert!(matches!(core.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(c) if c.name == "Bravo"));
    assert_eq!(manual.contacts().len(), 1);
}

#[test]
fn unread_pushes_never_push_out_messages_and_fetching_waits_for_the_reader() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Base")).unwrap();
    let options = ConnectOptions {
        backoff_min: Duration::from_millis(20),
        keepalive: None,
        event_capacity: 4,
        ..ConnectOptions::default()
    };
    let core = MeshCore::new(Connection::start(TcpConnector::new("127.0.0.1", radio.port()), options));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    let sender = moqui_mesh::meshcore::PublicKey([9; 32]);
    // Six messages: auto-sync stops while the queue is over half full, so the rest wait on the radio.
    for n in 1..=6 {
        radio.queue_direct_from(&sender, n, &n.to_string());
    }
    let until = Instant::now() + WAIT;
    while radio.waiting() > 3 {
        assert!(Instant::now() < until, "auto-sync did not fetch");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(radio.waiting(), 3, "three fetched, three left on the radio");
    // Adverts flood in: they push out each other, never a message.
    for n in 0..10u8 {
        let mut other = radio.contact();
        other.key.0 = [n + 20; 32];
        radio.hear_advert(other);
    }
    let until = Instant::now() + WAIT;
    while core.connection().status().dropped_events < 9 {
        assert!(Instant::now() < until, "the adverts were not dropped");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Reading resumes the fetch: all six come, in order.
    let until = Instant::now() + WAIT;
    let mut texts = Vec::new();
    while texts.len() < 6 {
        let left = until.saturating_duration_since(Instant::now());
        match core.next_event(left) {
            Some(MeshEvent::Direct { text, .. }) => texts.push(text),
            Some(_) => {}
            None => panic!("only {texts:?} within {WAIT:?}"),
        }
    }
    assert_eq!(texts, ["1", "2", "3", "4", "5", "6"]);
    assert_eq!(radio.waiting(), 0);
}

#[test]
fn a_dropped_link_reconnects() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Base")).unwrap();
    let core = connect(&radio, true);
    radio.drop_client();
    wait_for(&core, |e| matches!(e, MeshEvent::Disconnected { .. }));
    wait_for(&core, |e| matches!(e, MeshEvent::Connected { .. }));
    assert!(core.is_connected());
    assert_eq!(core.connection().status().connects, 2);
    assert!(core.radio_state().is_ok());
}

#[test]
fn a_radio_that_is_not_there() {
    // A port nothing listens on: calls fail at once with NotConnected, and the link keeps trying.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let options = ConnectOptions {
        backoff_min: Duration::from_millis(20),
        keepalive: None,
        ..ConnectOptions::default()
    };
    let core = MeshCore::new(Connection::start(TcpConnector::new("127.0.0.1", port), options));
    let started = Instant::now();
    assert_eq!(core.send_channel(0, "anyone", 1), Err(MeshError::NotConnected));
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(!core.is_connected());
    assert!(core.connection().status().last_error.is_some());
}

#[test]
fn a_kept_contact_is_a_favourite_and_its_messages_are_read() {
    let mesh = FakeMesh::new();
    let alpha = mesh.add(FakeRadioConfig::named("Alpha")).unwrap();
    let bravo = mesh.add(FakeRadioConfig::named("Bravo")).unwrap();
    // Bravo knows Alpha; Alpha has never heard Bravo, so it cannot read Bravo's messages yet
    bravo.add_contact(alpha.contact());
    let a = connect(&alpha, true);
    bravo.send_direct(&alpha.public_key(), "before");
    assert_none(&a, Duration::from_millis(200), |e| {
        matches!(e, MeshEvent::Direct { .. })
    });

    assert!(a.keep_contact(&key(&bravo), "Bravo radio").unwrap());
    let kept = alpha
        .contacts()
        .into_iter()
        .find(|c| c.key == bravo.public_key())
        .unwrap();
    assert_eq!(
        (kept.name.as_str(), kept.flags & Contact::FAVOURITE),
        ("Bravo radio", Contact::FAVOURITE)
    );
    assert!(
        !a.keep_contact(&key(&bravo), "another name").unwrap(),
        "a favourite is not written again"
    );
    let prefix: [u8; 6] = bravo.public_key().prefix();
    assert!(matches!(a.resolve_prefix(&prefix).unwrap(), PrefixMatch::One(c) if c.key == bravo.public_key()));

    bravo.send_direct(&alpha.public_key(), "after");
    let MeshEvent::Direct { text, .. } = wait_for(&a, |e| matches!(e, MeshEvent::Direct { .. })) else {
        unreachable!()
    };
    assert_eq!(text, "after");
}

#[test]
fn a_sender_resolves_only_by_a_six_byte_prefix() {
    let (_mesh, alpha, bravo) = pair();
    let b = connect(&bravo, true);
    let alpha_key = NodeKey(alpha.public_key().0.to_vec());
    let prefix = NodeKey(alpha.public_key().prefix().to_vec());
    assert_eq!(
        b.resolve_sender(&prefix),
        Ok(SenderMatch::One {
            key: alpha_key.clone(),
            name: "Alpha".into()
        })
    );
    // neither a shorter name nor the whole key is the prefix MeshCore names a sender by
    assert_eq!(
        b.resolve_sender(&NodeKey(prefix.0[..4].to_vec())),
        Ok(SenderMatch::None)
    );
    assert_eq!(b.resolve_sender(&alpha_key), Ok(SenderMatch::None));
}

#[test]
fn a_key_of_the_wrong_length_is_refused_before_the_radio() {
    let (_mesh, alpha, _bravo) = pair();
    let a = connect(&alpha, true);
    let network: &dyn MeshNetwork = &a;
    assert_eq!(
        network.import_private_key(moqui_mesh::PrivateKey::from_slice(&[7; 32])),
        Err(MeshError::InvalidKey)
    );
}
