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

//! The helper network against the fake helper of src/fake/helper.rs (`cargo test -p moqui-mesh --lib helper`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::fake::helper::{FakeDelivery, FakeHelper, FakeHelperConfig};
use crate::network::AckModel;

const WAIT: Duration = Duration::from_secs(5);

/// A public key for the spec, never a radio's: 32 bytes of hex.
fn key(fill: &str) -> String {
    fill.repeat(64 / fill.len())
}

fn traits() -> NetworkTraits {
    NetworkTraits {
        direct_text_max: 228,
        direct_text_max_late: 228,
        channel_text_max: 228,
        ack: AckModel::PerMessage { window: 16 },
        ack_wait: Duration::from_secs(150),
        channel_sender_in_text: false,
        custody: false,
        positions: false,
        airtime: crate::network::AirtimeSource::RadioHourShare,
        signed_senders: false,
    }
}

fn options() -> ConnectOptions {
    ConnectOptions {
        command_timeout: Duration::from_secs(1),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        keepalive: None,
        ..ConnectOptions::default()
    }
}

fn launch(spawn: Arc<dyn Spawn>) -> HelperLaunch {
    HelperLaunch {
        spawn,
        args: fixed_args(vec![
            "meshtastic".to_string(),
            "--serial".to_string(),
            "/dev/fake".to_string(),
        ]),
        network: NetworkId::Meshtastic,
        traits: traits(),
        link: "serial /dev/fake".to_string(),
        client: ("mr-moqui".to_string(), "test".to_string()),
    }
}

fn ann() -> proto::Contact {
    proto::Contact {
        address: "!a1b2c3d4".to_string(),
        name: "Ann".to_string(),
        public_key: Some(key("a1")),
        role: Some("client".to_string()),
        ..proto::Contact::default()
    }
}

fn started(config: FakeHelperConfig) -> (FakeHelper, HelperNetwork) {
    let fake = FakeHelper::new(config);
    let network = HelperNetwork::start(launch(Arc::new(fake.clone())), options());
    (fake, network)
}

/// The next event that `want` takes, within [`WAIT`].
fn event(network: &HelperNetwork, want: impl Fn(&MeshEvent) -> bool) -> MeshEvent {
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        if let Some(event) = network.next_event(Duration::from_millis(100)) {
            if want(&event) {
                return event;
            }
        }
    }
    panic!("no such event came");
}

fn connected(network: &HelperNetwork) -> Identity {
    match event(network, |event| matches!(event, MeshEvent::Connected { .. })) {
        MeshEvent::Connected { identity } => identity,
        _ => unreachable!(),
    }
}

fn down(network: &HelperNetwork) -> String {
    match event(network, |event| matches!(event, MeshEvent::Disconnected { .. })) {
        MeshEvent::Disconnected { reason } => reason,
        _ => unreachable!(),
    }
}

#[test]
fn a_helper_says_hello_and_the_radio_connects_with_its_key_status_and_limits() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.limits.direct_text_max = Some(200);
    config.metrics = Some(proto::Metrics {
        channel_utilization: Some(12.5),
        air_util_tx: Some(2.25),
        voltage: Some(4.1),
        battery_level: Some(101),
        ..proto::Metrics::default()
    });
    let (fake, network) = started(config);
    let identity = connected(&network);
    // our radio by its public key, not its node number
    assert_eq!(identity.key.to_hex(), key("0b"));
    assert_eq!(identity.name, "Base");
    assert!(network.is_connected());
    let status = network.status();
    assert_eq!(status.helper, Some(("fake-helper".to_string(), "0.0.1".to_string())));
    assert_eq!(status.region.as_deref(), Some("US"));
    assert_eq!(status.preset.as_deref(), Some("LONG_FAST"));
    assert_eq!(status.channels.len(), 1);
    assert_eq!(status.metrics.and_then(|metrics| metrics.air_util_tx), Some(2.25));
    // the helper's limits under the network's own
    let traits = network.traits();
    assert_eq!(traits.direct_text_max, 200);
    assert_eq!(traits.channel_text_max, 200);
    assert_eq!(traits.in_flight(), 8);
    assert_eq!(network.link_status().battery_mv, Some(4100));
    assert!(network.link_status().link.contains("serial /dev/fake"));
    // the hello came first, with this side's versions
    assert!(
        matches!(fake.commands().first(), Some(proto::Command::Hello(hello)) if hello.protocol == proto::PROTOCOL_VERSION)
    );
    // its standard error is kept as the radio's log
    let until = Instant::now() + WAIT;
    while !network.log_tail().iter().any(|line| line == "fake helper started") {
        assert!(Instant::now() < until, "the helper's log line was kept");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_direct_message_names_its_sender_by_key_only_when_it_came_by_pkc() {
    let (fake, network) = started(FakeHelperConfig::meshtastic("Base", &key("0b")));
    connected(&network);
    let message = |pkc: bool, channel: Option<proto::ChannelRef>| {
        FromHelper::Message(proto::Message {
            from: "!a1b2c3d4".to_string(),
            channel,
            text: "hello".to_string(),
            pkc,
            public_key: pkc.then(|| key("a1")),
            sent_at: Some(1_700_000_000),
            ..proto::Message::default()
        })
    };
    assert!(fake.emit(&message(true, None)));
    match event(&network, |event| matches!(event, MeshEvent::Direct { .. })) {
        MeshEvent::Direct {
            from,
            sender_key,
            sent_at,
            ..
        } => {
            assert_eq!(from.to_hex(), "a1b2c3d4");
            assert_eq!(sender_key.map(|key| key.to_hex()), Some(key("a1")));
            assert_eq!(sent_at, 1_700_000_000);
        }
        _ => unreachable!(),
    }
    // the same node number with no PKC: no key, so no one
    assert!(fake.emit(&message(false, None)));
    match event(&network, |event| matches!(event, MeshEvent::Direct { .. })) {
        MeshEvent::Direct { from, sender_key, .. } => {
            assert_eq!(from.to_hex(), "a1b2c3d4");
            assert_eq!(sender_key, None);
        }
        _ => unreachable!(),
    }
    // a channel's message names its node, never a key
    assert!(fake.emit(&message(false, Some(proto::ChannelRef::Index(2)))));
    match event(&network, |event| matches!(event, MeshEvent::Channel { .. })) {
        MeshEvent::Channel { channel, from, .. } => {
            assert_eq!(channel, ChannelRef::Slot(2));
            assert_eq!(from.map(|from| from.to_hex()), Some("a1b2c3d4".to_string()));
        }
        _ => unreachable!(),
    }
    // a node number never resolves to anyone
    assert_eq!(
        network.resolve_sender(&NodeKey(vec![0xa1, 0xb2, 0xc3, 0xd4])),
        Ok(crate::network::SenderMatch::None)
    );
}

#[test]
fn a_message_is_marked_by_what_its_packet_carries() {
    let (fake, network) = started(FakeHelperConfig::meshtastic("Base", &key("0b")));
    connected(&network);
    let mark = |sent_at: Option<u64>, packet_id: Option<u32>, channel: Option<proto::ChannelRef>| {
        assert!(fake.emit(&FromHelper::Message(proto::Message {
            from: "!a1b2c3d4".to_string(),
            pkc: channel.is_none(),
            public_key: channel.is_none().then(|| key("a1")),
            channel,
            text: "hello".to_string(),
            sent_at,
            received_at: Some(1_700_000_100),
            packet_id,
            ..proto::Message::default()
        })));
        match event(&network, |event| {
            matches!(event, MeshEvent::Direct { .. } | MeshEvent::Channel { .. })
        }) {
            MeshEvent::Direct { sent_at, mark, .. } | MeshEvent::Channel { sent_at, mark, .. } => (sent_at, mark),
            _ => unreachable!(),
        }
    };
    // a radio running Meshtastic: the packet's id, and when it was heard
    assert_eq!(mark(None, Some(77), None), (1_700_000_100, PacketMark::Id(77)));
    assert_eq!(
        mark(None, Some(77), Some(proto::ChannelRef::Index(1))),
        (1_700_000_100, PacketMark::Id(77))
    );
    // a network whose packets carry the sender's time
    assert_eq!(
        mark(Some(1_700_000_000), Some(77), None),
        (1_700_000_000, PacketMark::SenderTime)
    );
    // a helper that leaves the id out
    assert_eq!(mark(None, None, None), (1_700_000_100, PacketMark::None));
}

#[test]
fn a_send_to_a_key_goes_to_its_node_and_each_outcome_comes_back() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.contacts = vec![ann()];
    let (fake, network) = started(config);
    connected(&network);
    let ann_key = NodeKey::from_hex(&key("a1")).unwrap();
    let sent = network.send_direct(&ann_key, "hi Ann", 0, 0).unwrap();
    assert_eq!(sent.timeout, Duration::from_secs(150));
    assert!(fake.commands().iter().any(
        |command| matches!(command, proto::Command::SendDirect(send) if send.to == "!a1b2c3d4"
            && send.want_ack && send.public_key == Some(key("a1")))
    ));
    let acked = event(&network, |event| matches!(event, MeshEvent::Acknowledged { .. }));
    assert!(matches!(acked, MeshEvent::Acknowledged { ack, .. } if ack == sent.ack));
    fake.configure(|config| config.delivery = FakeDelivery::Relayed);
    let sent = network.send_direct(&ann_key, "again", 0, 0).unwrap();
    let relayed = event(&network, |event| matches!(event, MeshEvent::Relayed { .. }));
    assert_eq!(relayed, MeshEvent::Relayed { ack: sent.ack });
    fake.configure(|config| config.delivery = FakeDelivery::Failed("MAX_RETRANSMIT".to_string()));
    let sent = network.send_direct(&ann_key, "once more", 0, 0).unwrap();
    let failed = event(&network, |event| matches!(event, MeshEvent::NotDelivered { .. }));
    assert_eq!(
        failed,
        MeshEvent::NotDelivered {
            ack: sent.ack,
            reason: "MAX_RETRANSMIT".to_string()
        }
    );
    // a radio with its queue full: busy, tried again later
    fake.configure(|config| config.busy = true);
    assert!(matches!(
        network.send_direct(&ann_key, "busy", 0, 0),
        Err(MeshError::Busy { .. })
    ));
    // a key no node has, and a text over the limit
    let stranger = NodeKey::from_hex(&key("ee")).unwrap();
    assert_eq!(network.send_direct(&stranger, "who", 0, 0), Err(MeshError::UnknownNode));
    assert!(matches!(
        network.send_direct(&ann_key, &"x".repeat(201), 0, 0),
        Err(MeshError::TooLong { len: 201, max: 200 })
    ));
    // the heard node, by its key
    let contacts = network.contacts().unwrap();
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].key, ann_key);
    assert_eq!(contacts[0].kind, NodeKind::Person);
}

#[test]
fn a_helper_of_another_protocol_version_is_refused() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.protocol = 99;
    let (_fake, network) = started(config);
    let reason = down(&network);
    assert!(reason.contains("another protocol version"), "{reason}");
    assert!(!network.is_connected());
    assert!(matches!(network.status().refused, Some(Refusal::Version(_))));
    // one that answers `version` itself
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.version_error = true;
    let (_fake, network) = started(config);
    assert!(down(&network).contains("another protocol version"));
    // and one that drives another network
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.network = "meshcore".to_string();
    let (_fake, network) = started(config);
    assert!(down(&network).contains("drives meshcore"));
    assert!(matches!(network.status().refused, Some(Refusal::Network(_))));
}

#[test]
fn a_helper_not_installed_is_said_so_and_looked_for_again() {
    let spawn = Arc::new(CommandSpawn {
        program: "moqui-gpl-helper-not-installed-for-this-test".to_string(),
        env: Vec::new(),
    });
    let network = HelperNetwork::start(launch(spawn), options());
    let reason = down(&network);
    assert!(reason.starts_with(NOT_INSTALLED), "{reason}");
    assert!(network.status().not_installed);
    assert!(!network.is_connected());
    assert_eq!(network.link_status().last_error.as_deref(), Some(reason.as_str()));
    // said once, though it is looked for again
    std::thread::sleep(Duration::from_millis(300));
    assert!(network.next_event(Duration::from_millis(50)).is_none());
    assert_eq!(
        network.send_direct(&NodeKey(vec![1, 2, 3, 4]), "x", 0, 0),
        Err(MeshError::NotConnected)
    );
}

#[test]
fn a_helper_that_ends_is_started_again_with_backoff() {
    let (fake, network) = started(FakeHelperConfig::meshtastic("Base", &key("0b")));
    connected(&network);
    assert_eq!(fake.spawns(), 1);
    fake.end();
    let reason = down(&network);
    assert!(reason.starts_with("the helper ended"), "{reason}");
    connected(&network);
    assert_eq!(fake.spawns(), 2);
    assert_eq!(network.spawns(), 2);
    assert_eq!(network.link_status().connects, 2);
    // closed, it is not started again
    network.close();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.spawns(), 2);
}

#[test]
fn a_link_that_comes_up_later_connects_then() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.link_up = false;
    let (fake, network) = started(config);
    // the hello answered, the radio not yet attached
    let until = Instant::now() + WAIT;
    while fake.commands().is_empty() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!network.is_connected());
    fake.configure(|config| config.link_up = true);
    let identity = FakeHelperConfig::meshtastic("Base", &key("0b")).identity;
    assert!(fake.emit(&FromHelper::Link(proto::LinkState {
        up: true,
        reason: None,
        identity: Some(identity),
    })));
    connected(&network);
    assert!(fake.emit(&FromHelper::Link(proto::LinkState {
        up: false,
        reason: Some("serial port closed".to_string()),
        identity: None,
    })));
    assert_eq!(down(&network), "serial port closed");
    assert!(!network.is_connected());
}

/// A helper that stops answering (CM11b review): after [`HUNG_TIMEOUTS`] commands in a row with no answer it is killed
/// and started again, the reason said.
#[test]
fn a_helper_that_stops_answering_is_killed_and_started_again() {
    let fake = FakeHelper::new(FakeHelperConfig::meshtastic("Base", &key("0b")));
    let network = HelperNetwork::start(
        launch(Arc::new(fake.clone())),
        ConnectOptions {
            command_timeout: Duration::from_millis(150),
            ..options()
        },
    );
    connected(&network);
    fake.configure(|config| config.mute = true);
    for _ in 0..HUNG_TIMEOUTS {
        assert_eq!(network.contacts(), Err(MeshError::Timeout));
    }
    fake.configure(|config| config.mute = false);
    let reason = down(&network);
    assert!(reason.starts_with("the helper stopped answering"), "{reason}");
    assert!(reason.ends_with("killed and started again"), "{reason}");
    connected(&network);
    assert_eq!(fake.spawns(), 2);
    // answered again: the count starts over
    assert!(network.contacts().is_ok());
}

/// A helper that does not read its input (CM11b review): writes go through the writer thread's bounded queue, so a
/// full pipe holds no caller and no lock; the queue full counts as no answer, and close kills it within its grace.
#[test]
fn a_helper_that_does_not_read_its_input_never_holds_up_a_caller_or_close() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.deaf = true;
    let (fake, network) = started(config);
    // the hello was its last read
    let until = Instant::now() + WAIT;
    while network.status().helper.is_none() {
        assert!(Instant::now() < until, "the hello was answered");
        std::thread::sleep(Duration::from_millis(20));
    }
    // more than its pipe and the queue hold: the writes past them are refused at once, never blocking
    let text = "x".repeat(1000);
    let flooded = Instant::now();
    let mut refused = 0;
    for _ in 0..(WRITE_QUEUE + 200) {
        let command = proto::Command::SetName(proto::SetName {
            name: text.clone(),
            short_name: None,
        });
        if network.shared.send(command) == Err(MeshError::Timeout) {
            refused += 1;
        }
    }
    assert!(refused > 0, "the queue filled");
    assert!(flooded.elapsed() < Duration::from_secs(2), "no send waited on the pipe");
    let closing = Instant::now();
    network.close();
    assert!(
        closing.elapsed() < STOP_GRACE + Duration::from_secs(2),
        "close did not hang"
    );
    assert_eq!(fake.spawns(), 1);
}

/// The nodes kept are bounded (CM11b review): past [`MAX_CONTACTS`] the least recently heard go; a delivery never
/// heard is not waited for past the network's acknowledgement wait.
#[test]
fn the_nodes_and_the_sends_awaited_are_bounded() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.contacts = vec![ann()];
    config.delivery = FakeDelivery::Held;
    let fake = FakeHelper::new(config);
    let mut short = launch(Arc::new(fake.clone()));
    short.traits.ack_wait = Duration::from_millis(100);
    let network = HelperNetwork::start(short, options());
    connected(&network);
    for number in 0..(MAX_CONTACTS + 10) {
        assert!(fake.emit(&FromHelper::Node(proto::Contact {
            address: format!("!{number:08x}"),
            name: format!("Node {number}"),
            ..proto::Contact::default()
        })));
    }
    let last = format!("!{:08x}", MAX_CONTACTS + 9);
    let until = Instant::now() + WAIT;
    while !lock(&network.shared.state).nodes.contains_key(&last) {
        assert!(Instant::now() < until, "the nodes came");
        std::thread::sleep(Duration::from_millis(20));
    }
    {
        let state = lock(&network.shared.state);
        assert_eq!(state.nodes.len(), MAX_CONTACTS);
        // the first heard went (Ann, read with the node list, first of all)
        assert!(!state.nodes.contains_key("!a1b2c3d4"));
        assert!(!state.nodes.contains_key("!00000000"));
    }
    let ann_key = NodeKey::from_hex(&key("a1")).unwrap();
    network.send_direct(&ann_key, "one", 0, 0).unwrap();
    network.send_direct(&ann_key, "two", 0, 0).unwrap();
    assert_eq!(lock(&network.shared.state).sends.len(), 2);
    // both sent past the wait for a delivery (the ack wait with the command's time and the radio's slack)
    {
        let mut state = lock(&network.shared.state);
        let long_ago = Instant::now() - Duration::from_secs(30);
        for sent in state.sends.values_mut() {
            *sent = long_ago;
        }
    }
    network.send_direct(&ann_key, "three", 0, 0).unwrap();
    assert_eq!(
        lock(&network.shared.state).sends.len(),
        1,
        "the two past the wait forgotten"
    );
}

/// A key the node list puts on two nodes is refused, until a PKC message from one of them settles it (CM11b review).
#[test]
fn a_key_on_two_nodes_is_refused_until_a_pkc_message_settles_it() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    let mut twin = ann();
    twin.address = "!a1b2c3d5".to_string();
    config.contacts = vec![ann(), twin];
    let (fake, network) = started(config);
    connected(&network);
    let ann_key = NodeKey::from_hex(&key("a1")).unwrap();
    assert_eq!(
        network.send_direct(&ann_key, "who", 0, 0),
        Err(MeshError::AmbiguousNode)
    );
    assert!(fake.emit(&FromHelper::Message(proto::Message {
        from: "!a1b2c3d4".to_string(),
        text: "it is me".to_string(),
        pkc: true,
        public_key: Some(key("a1")),
        ..proto::Message::default()
    })));
    event(&network, |event| matches!(event, MeshEvent::Direct { .. }));
    network.send_direct(&ann_key, "hello", 0, 0).unwrap();
    assert!(fake.commands().iter().any(
        |command| matches!(command, proto::Command::SendDirect(send) if send.to == "!a1b2c3d4" && send.text == "hello")
    ));
    // a later node list does not take a PKC message's key away
    network.contacts().unwrap();
    network.send_direct(&ann_key, "again", 0, 0).unwrap();
}

/// A person's radio set up again has a new key on the same node number, and what is for that key goes to it.
#[test]
fn a_node_with_a_new_key_is_reached_by_it() {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.contacts = vec![ann()];
    let (fake, network) = started(config);
    connected(&network);
    network
        .send_direct(&NodeKey::from_hex(&key("a1")).unwrap(), "before", 0, 0)
        .unwrap();
    let mut again = ann();
    again.public_key = Some(key("a2"));
    fake.configure(|config| config.contacts = vec![again]);
    network.contacts().unwrap();
    network
        .send_direct(&NodeKey::from_hex(&key("a2")).unwrap(), "after", 0, 0)
        .unwrap();
    assert!(fake.commands().iter().any(
        |command| matches!(command, proto::Command::SendDirect(send) if send.text == "after"
            && send.to == "!a1b2c3d4" && send.public_key == Some(key("a2")))
    ));
}

/// Acceptance: the real helper, `MOQUI_GPL_HELPER` its path (moqui-gpl-helper, installed or built apart; never linked),
/// pointed at a TCP port nothing listens on: it answers the hello at once with its name, version and network, this side
/// agrees, and with no radio the link stays down; closing its input ends it. Its fake radio is a library of its own
/// tests, not a program that runs standalone, so a radio's side is not run here. Run it alone:
/// `MOQUI_GPL_HELPER=.../moqui-gpl-helper cargo test -p moqui-mesh --lib helper::network::tests::the_real_helper -- --ignored`.
#[test]
#[ignore = "acceptance: runs the real moqui-gpl-helper that MOQUI_GPL_HELPER names"]
fn the_real_helper_says_hello_and_with_no_radio_its_link_stays_down() {
    let Ok(program) = std::env::var("MOQUI_GPL_HELPER") else {
        eprintln!("MOQUI_GPL_HELPER is not set: nothing to run");
        return;
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let mut launch = launch(Arc::new(CommandSpawn {
        program,
        env: Vec::new(),
    }));
    launch.args = fixed_args(vec![
        "meshtastic".to_string(),
        "--tcp".to_string(),
        format!("127.0.0.1:{port}"),
    ]);
    let network = HelperNetwork::start(launch, options());
    let until = Instant::now() + Duration::from_secs(10);
    while network.status().helper.is_none() {
        assert!(Instant::now() < until, "the helper answered its hello");
        std::thread::sleep(Duration::from_millis(50));
    }
    let (name, version) = network.status().helper.unwrap();
    assert!(name.contains("moqui-gpl-helper"), "{name}");
    assert!(!version.is_empty());
    assert_eq!(network.status().refused, None);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!network.is_connected(), "no radio on the port");
    assert_eq!(network.spawns(), 1, "not ended by its own failure to reach the radio");
    network.close();
}
