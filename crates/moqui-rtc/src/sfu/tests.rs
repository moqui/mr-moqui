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

//! The W1 media gate (plans/archive/Comms-Framework.md §6.2) on the in-memory network: two and five parties, simulcast layers
//! following TWCC, renegotiation both ways and glare, ICE restart, ICE-TCP, generations, media taken out and put in, and
//! keyframes asked of a room's publishers (the recorder, W5).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime};
use str0m::net::Protocol;

use super::testnet::{Net, LAYER_BYTES, ROOM, SCREEN_BYTES};
use super::{Layer, LegKey, SfuConfig, SfuError, SfuEvent, SfuOutput, Source};
use crate::tap::{Kind, MediaTap, TapFrame};

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

#[test]
fn two_parties_send_each_other_audio_and_video() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(2));
    assert!(net.client("A").connected && net.client("B").connected);
    for (at, from) in [("A", "B"), ("B", "A")] {
        assert!(net.received(at, from, MediaKind::Audio) > 20, "{at} hears {from}");
        assert!(net.received(at, from, MediaKind::Video) > 10, "{at} sees {from}");
    }
    assert!(net
        .events
        .iter()
        .any(|e| matches!(e, SfuEvent::Connected { key, .. } if &*key.leg == "B")));
}

#[test]
fn five_parties_each_get_the_other_four() {
    let mut net = Net::new();
    let legs = ["A", "B", "C", "D", "E"];
    for leg in legs {
        net.join(leg, false);
        net.run(Duration::from_millis(200));
    }
    net.run(secs(2));
    for at in legs {
        for from in legs.iter().filter(|f| **f != at) {
            assert!(net.received(at, from, MediaKind::Audio) > 20, "{at} hears {from}");
            assert!(net.received(at, from, MediaKind::Video) > 10, "{at} sees {from}");
        }
    }
    assert_eq!(net.sfu.legs(ROOM).len(), 5);
}

#[test]
fn simulcast_layer_follows_the_bandwidth_estimate() {
    let mut net = Net::new();
    net.join("A", true);
    net.join("B", false);
    net.run(secs(8));
    let layer = |net: &Net| net.client("B").last_video_len.get("A").copied();
    assert_eq!(layer(&net), Some(LAYER_BYTES[2]), "unconstrained: the high layer");

    net.client_mut("B").down.bps = Some(350_000);
    net.run(secs(8));
    assert_eq!(layer(&net), Some(LAYER_BYTES[0]), "constrained: the low layer");
    assert!(net
        .events
        .iter()
        .any(|e| matches!(e, SfuEvent::Layer { key, layer: Some(Layer::Low), .. } if &*key.leg == "B")));

    // str0m 0.26 climbs back after about 13 s here, one of its slower cases: over 28 speeds and lengths it took 6 s on
    // average and 15 s at most (0.25: 9 s and 31 s)
    net.client_mut("B").down.bps = None;
    net.run(secs(16));
    assert!(layer(&net) > Some(LAYER_BYTES[0]), "freed again: a higher layer");
}

#[test]
fn a_subscriber_below_the_floor_gets_audio_only() {
    let mut net = Net::new();
    net.join("A", true);
    net.join("B", false);
    net.run(secs(2));
    net.client_mut("B").down.bps = Some(60_000);
    // the switch to audio only comes about 4 s in; what was queued before it is then paced out at the low estimate
    net.run(secs(10));
    let video = net.received("B", "A", MediaKind::Video);
    let audio = net.received("B", "A", MediaKind::Audio);
    net.run(secs(2));
    assert_eq!(
        net.received("B", "A", MediaKind::Video),
        video,
        "no video below the floor"
    );
    assert!(net.received("B", "A", MediaKind::Audio) > audio, "audio goes on");
    assert!(net
        .events
        .iter()
        .any(|e| matches!(e, SfuEvent::Layer { key, layer: None, .. } if &*key.leg == "B")));
}

#[test]
fn a_subscription_caps_the_layer() {
    let mut net = Net::new();
    net.join("A", true);
    net.join("B", false);
    net.run(secs(2));
    let key = LegKey::new(ROOM, "B");
    net.sfu
        .subscribe(net.now, &key, 1, "A", Some(Layer::Low))
        .expect("subscribed");
    net.run(secs(2));
    assert_eq!(net.client("B").last_video_len.get("A").copied(), Some(LAYER_BYTES[0]));
    net.sfu.subscribe(net.now, &key, 1, "A", None).expect("unsubscribed");
    net.run(Duration::from_millis(300));
    let video = net.received("B", "A", MediaKind::Video);
    net.run(secs(1));
    assert_eq!(
        net.received("B", "A", MediaKind::Video),
        video,
        "no video once unsubscribed"
    );
}

#[test]
fn leaving_stops_the_tracks_on_the_others() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let offers = net
        .events
        .iter()
        .filter(|e| matches!(e, SfuEvent::Offer { key, .. } if &*key.leg == "A"))
        .count();
    net.sfu.leave(net.now, &LegKey::new(ROOM, "B"), 1).expect("left");
    net.run(Duration::from_millis(200));
    let after = net
        .events
        .iter()
        .filter(|e| matches!(e, SfuEvent::Offer { key, .. } if &*key.leg == "A"))
        .count();
    assert!(after > offers, "A is offered the stopped tracks");
    assert!(net
        .events
        .iter()
        .any(|e| matches!(e, SfuEvent::Track { key, open: false, .. } if &*key.leg == "B")));
    assert_eq!(net.sfu.legs(ROOM).len(), 1);
}

#[test]
fn the_sfu_gives_way_when_both_offer_at_once() {
    let mut net = Net::new();
    net.join("A", false);
    net.run(Duration::from_millis(300));
    net.hold_offers = Some("A".into());
    net.join("B", false);
    net.run(Duration::from_millis(300));
    let held = net.held.iter().find_map(|e| match e {
        SfuEvent::Offer { key, offer_id, .. } if &*key.leg == "A" => Some(*offer_id),
        _ => None,
    });
    let held = held.unwrap_or_else(|| panic!("A was offered B's tracks: {:?}", net.events));
    net.held.clear();
    net.hold_offers = None;

    let key = LegKey::new(ROOM, "A");
    let offer = net.client_offer("A");
    let answer = net
        .sfu
        .handle_offer(net.now, &key, 1, &offer)
        .expect("A's offer is answered");
    net.client_accept_answer("A", &answer);
    // An answer to the dropped offer is ignored.
    let stale = SdpAnswer::from_sdp_string(&answer).expect("answer").to_sdp_string();
    assert_eq!(net.sfu.handle_answer(net.now, &key, 1, held, &stale), Ok(()));
    net.pump();
    net.run(secs(2));
    assert!(
        net.received("A", "B", MediaKind::Video) > 10,
        "B's tracks are offered again and flow"
    );
}

#[test]
fn ice_restart_keeps_the_media() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let c = net.client_mut("A");
    let mut change = c.rtc.sdp_api();
    change.ice_restart(false);
    let (offer, pending) = change.apply().expect("an offer");
    let answer = net
        .sfu
        .handle_offer(net.now, &LegKey::new(ROOM, "A"), 1, &offer.to_sdp_string())
        .expect("restart");
    let c = net.client_mut("A");
    c.rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).expect("answer"))
        .expect("accepted");
    let before = net.received("B", "A", MediaKind::Audio);
    net.run(secs(2));
    assert!(net.received("B", "A", MediaKind::Audio) > before + 20);
}

#[test]
fn ice_tcp_reaches_a_client_without_udp() {
    let mut net = Net::new();
    net.join("A", false);
    net.join_with("T", false, Protocol::Tcp);
    net.run(secs(2));
    assert!(net.client("T").connected);
    assert!(net.received("T", "A", MediaKind::Audio) > 20);
    assert!(net.received("A", "T", MediaKind::Audio) > 20);
}

/// An ICE-TCP port that opened only after the media node started (plans/archive/Runtime-Config.md RC11-c): a leg that joins
/// after the SFU is told its address is offered it and reaches the SFU over TCP alone, while a leg that joined before
/// keeps what it was offered (a TCP-only one stays unconnected) and one on UDP goes on.
#[test]
fn a_leg_that_joins_after_new_tcp_candidates_is_offered_them() {
    let mut net = Net::new();
    let tcp = std::net::SocketAddr::new(net.sfu_addr.ip(), net.sfu_addr.port() + 1);
    net.sfu = super::Sfu::new(SfuConfig {
        udp_candidates: vec![net.sfu_addr],
        ..Default::default()
    });
    net.join("A", false);
    net.join_with("Early", false, Protocol::Tcp);
    net.run(secs(1));
    assert!(net.client("A").connected);
    assert!(!net.client("Early").connected, "no TCP candidate yet");

    net.sfu.set_tcp_candidates(vec![tcp]);
    assert_eq!(net.sfu.config().tcp_candidates, [tcp]);
    net.join_with("T", false, Protocol::Tcp);
    net.run(secs(2));
    assert!(
        net.client("T").connected,
        "the leg that joined after is offered ICE-TCP"
    );
    assert!(net.received("T", "A", MediaKind::Audio) > 20);
    assert!(net.received("A", "T", MediaKind::Audio) > 20);
    assert!(
        !net.client("Early").connected,
        "the leg that joined before keeps its own"
    );
}

#[test]
fn an_older_generation_is_refused_and_a_newer_replaces() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let key = LegKey::new(ROOM, "A");
    assert_eq!(
        net.sfu.join(net.now, &key, 1, "v=0").err(),
        Some(SfuError::StaleGeneration)
    );
    assert_eq!(
        net.sfu.subscribe(net.now, &key, 2, "B", None).err(),
        Some(SfuError::StaleGeneration)
    );
    assert_eq!(
        net.sfu.leave(net.now, &LegKey::new(ROOM, "Z"), 1).err(),
        Some(SfuError::UnknownLeg)
    );
    assert!(matches!(
        net.sfu.join(net.now, &key, 2, "not sdp"),
        Err(SfuError::BadSdp(_))
    ));
    assert_eq!(net.sfu.generation(&key), Some(1), "a bad offer leaves the peer");
}

#[test]
fn a_room_holds_its_limit() {
    let mut net = Net::new();
    net.sfu = super::Sfu::new(SfuConfig {
        max_legs_per_room: 1,
        udp_candidates: vec![net.sfu_addr],
        ..Default::default()
    });
    net.join("A", false);
    let offer = "v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n";
    let r = net.sfu.join(net.now, &LegKey::new(ROOM, "B"), 1, offer);
    assert_eq!(r.err(), Some(SfuError::RoomFull));
}

type Seen = Arc<Mutex<Vec<(String, Kind, &'static str, Source)>>>;

struct Collect(Seen);

impl MediaTap for Collect {
    fn on_frame(&mut self, f: &TapFrame<'_>) {
        let codec = if f.codec == "opus" { "opus" } else { "vp8" };
        if let Ok(mut v) = self.0.lock() {
            v.push((f.leg.to_string(), f.kind, codec, f.source));
        }
    }
}

#[test]
fn media_is_taken_out_and_put_in() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let seen = Arc::new(Mutex::new(Vec::new()));
    net.sfu.add_tap(ROOM, Box::new(Collect(seen.clone()))).expect("tapped");
    let key = LegKey::new(ROOM, "A");
    let video_mid = net.client("A").video_mid.expect("a video mid").to_string();
    assert!(matches!(
        net.sfu.set_source(&key, 1, &video_mid, Source::Screen),
        Err(SfuError::StageRequired)
    ));
    let before = net.received("B", "A", MediaKind::Video);
    net.run(secs(1));
    assert!(
        net.received("B", "A", MediaKind::Video) <= before + 1,
        "offstage video reached B"
    );
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, _, _, source)| *source == Source::Screen));
    net.sfu.set_screen_stage(ROOM, Some("A"));
    net.sfu
        .set_source(&key, 1, &video_mid, Source::Screen)
        .expect("declared");
    net.run(secs(1));
    {
        let seen = seen.lock().expect("frames");
        assert!(seen
            .iter()
            .any(|(leg, kind, codec, _)| leg == "A" && *kind == Kind::Audio && *codec == "opus"));
        assert!(seen
            .iter()
            .any(|(leg, kind, _, source)| leg == "A" && *kind == Kind::Video && *source == Source::Screen));
        assert!(seen.iter().any(|(leg, _, _, _)| leg == "B"));
    }

    net.sfu.add_injected_source(net.now, ROOM, "PH1").expect("a phone leg");
    net.run(Duration::from_millis(500));
    for n in 0..50u64 {
        let now = net.now;
        net.sfu
            .inject(now, ROOM, "PH1", n * 960, b"phone-audio")
            .expect("injected");
        net.run(Duration::from_millis(20));
    }
    for at in ["A", "B"] {
        assert!(net.received(at, "PH1", MediaKind::Audio) > 30, "{at} hears the phone");
        assert_eq!(
            net.client(at).last_audio.get("PH1").map(|v| v.as_slice()),
            Some(&b"phone-audio"[..])
        );
    }
}

/// The stage decides whose screen goes out: after B takes over from A, A's screen video and screen audio reach no
/// tap (the recorder and the phone mixer read the taps) and B's do; after a host's Stop, nobody's does.
#[test]
fn the_stage_forwards_only_its_presenters_screen_and_screen_audio() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.join("C", false);
    net.run(secs(1));
    let seen = Arc::new(Mutex::new(Vec::new()));
    net.sfu.add_tap(ROOM, Box::new(Collect(seen.clone()))).expect("tapped");
    let screens = |seen: &Seen| -> Vec<(String, Source)> {
        let mut found: Vec<(String, Source)> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, _, source)| source.is_screen())
            .map(|(leg, _, _, source)| (leg.clone(), *source))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0).then(format!("{:?}", a.1).cmp(&format!("{:?}", b.1))));
        found.dedup();
        found
    };
    // a leg's microphone declared as its share's audio stands in for a tab's sound
    let share_audio = |net: &mut Net, leg: &str| {
        let mid = net.client(leg).audio_mid.expect("an audio mid").to_string();
        net.sfu
            .set_source(&LegKey::new(ROOM, leg), 1, &mid, Source::ScreenAudio)
    };

    net.sfu.set_screen_stage(ROOM, Some("A"));
    net.share_screen("A");
    share_audio(&mut net, "A").expect("A's share audio on the stage");
    net.run(secs(1));
    assert_eq!(
        screens(&seen),
        vec![
            ("A".to_string(), Source::Screen),
            ("A".to_string(), Source::ScreenAudio)
        ]
    );
    let before = net.client("C").last_video_len.get("A").copied();
    assert!(before.is_some(), "C sees A's share");

    // B takes over: A's tracks stay open but go nowhere
    net.sfu.set_screen_stage(ROOM, Some("B"));
    assert!(matches!(share_audio(&mut net, "A"), Err(SfuError::StageRequired)));
    net.share_screen("B");
    share_audio(&mut net, "B").expect("B's share audio on the stage");
    seen.lock().unwrap().clear();
    net.run(secs(1));
    assert_eq!(
        screens(&seen),
        vec![
            ("B".to_string(), Source::Screen),
            ("B".to_string(), Source::ScreenAudio)
        ]
    );

    // a host's Stop: no screen at all, cameras and microphones go on
    net.sfu.set_screen_stage(ROOM, None);
    seen.lock().unwrap().clear();
    net.run(secs(1));
    assert!(screens(&seen).is_empty(), "a stopped stage forwards no screen");
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|(leg, kind, _, _)| leg == "C" && *kind == Kind::Audio));
}

#[test]
fn the_loudest_leg_becomes_the_active_speaker() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.join("C", false);
    net.client_mut("A").audio_level = -10;
    net.client_mut("B").audio_level = -90;
    net.client_mut("C").audio_level = -100;
    net.run(secs(2));
    let speakers = |net: &Net| -> Vec<String> {
        net.events
            .iter()
            .filter_map(|e| match e {
                SfuEvent::ActiveSpeaker { leg, .. } => Some(leg.to_string()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(speakers(&net).last().map(String::as_str), Some("A"));
    // B speaks up, A goes quiet
    net.client_mut("A").audio_level = -90;
    net.client_mut("B").audio_level = -5;
    net.run(secs(2));
    assert_eq!(speakers(&net).last().map(String::as_str), Some("B"));
    // nobody above the floor: the speaker stays
    net.client_mut("B").audio_level = -100;
    let before = speakers(&net).len();
    net.run(secs(1));
    assert_eq!(speakers(&net).len(), before);
}

#[test]
fn a_screen_share_opens_as_its_own_track_and_ends_on_the_others() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    net.sfu.set_screen_stage(ROOM, Some("A"));
    let mid = net.share_screen("A");
    net.run(secs(2));
    assert!(net.events.iter().any(
        |e| matches!(e, SfuEvent::Track { key, source: Source::Screen, open: true, mid: m, .. }
        if &*key.leg == "A" && *m == mid.to_string())
    ));
    assert_eq!(
        net.client("B")
            .last_video_len
            .get("A")
            .copied()
            .map(|n| n == SCREEN_BYTES || n > 0),
        Some(true)
    );
    let offers = net
        .events
        .iter()
        .filter(|e| matches!(e, SfuEvent::Offer { key, .. } if &*key.leg == "B"))
        .count();
    net.stop_screen("A");
    net.run(secs(1));
    assert!(net
        .events
        .iter()
        .any(|e| matches!(e, SfuEvent::Track { key, open: false, mid: m, .. }
        if &*key.leg == "A" && *m == mid.to_string())));
    let after = net
        .events
        .iter()
        .filter(|e| matches!(e, SfuEvent::Offer { key, .. } if &*key.leg == "B"))
        .count();
    assert!(after > offers, "B is offered the stopped share");
    // the camera goes on
    let video = net.received("B", "A", MediaKind::Video);
    net.run(secs(1));
    assert!(net.received("B", "A", MediaKind::Video) > video);
}

#[test]
fn a_room_s_publishers_are_asked_for_keyframes() {
    let mut net = Net::new();
    // one without simulcast, one with: each layer is asked
    net.join("A", false);
    net.join("B", true);
    net.run(secs(2));
    let before = |net: &Net| [net.client("A").keyframe_requests, net.client("B").keyframe_requests];
    let start = before(&net);
    net.run(secs(1));
    assert_eq!(before(&net), start, "nobody asked in a call that goes well");
    let now = net.now;
    net.sfu.request_keyframes(now, ROOM);
    net.sfu.request_keyframes(now, "another room");
    net.run(Duration::from_millis(300));
    let after = before(&net);
    assert!(after[0] > start[0] && after[1] > start[1], "{start:?} then {after:?}");
}

/// HL-008 measurement, opt-in: independent two-party rooms on one node at the same traffic per room (audio every
/// 20 ms and video every 34 ms each way), with the work per received datagram: peers asked whether they accept it,
/// peers polled by the all-peer drive, and the SFU's time per datagram. Linear growth in the per-datagram counts with
/// the number of rooms is the node-wide work the finding describes. Run it with
/// `cargo test -p moqui-rtc --lib sfu_work_per_packet_by_rooms -- --ignored --nocapture` (times are
/// of whatever profile it is built in; the counts do not depend on it).
#[test]
#[ignore = "measurement: prints SFU work per packet as independent rooms grow"]
fn sfu_work_per_packet_by_rooms() {
    for rooms in [1, 4, 16, 48] {
        let mut net = Net::new();
        for room in 0..rooms {
            net.join_room(&format!("R{room}"), &format!("A{room}"));
            net.join_room(&format!("R{room}"), &format!("B{room}"));
        }
        net.run(secs(2));
        let connected = net.clients.iter().filter(|c| c.connected).count();
        let frames = |net: &Net| -> usize { net.clients.iter().map(|c| c.received.values().sum::<usize>()).sum() };
        let (stats, frames_before) = (net.sfu.stats(), frames(&net));
        let (receive_time, receive_polls, timeout_time) = (net.receive_time, net.receive_polls, net.timeout_time);
        net.run(secs(3));
        let after = net.sfu.stats();
        let received = (after.received - stats.received).max(1);
        let accepted = after.accepted - stats.accepted;
        let checks = after.accept_checks - stats.accept_checks;
        let polls = after.peer_polls - stats.peer_polls;
        let drives = after.drives - stats.drives;
        let receive_micros = (net.receive_time - receive_time).as_secs_f64() * 1e6;
        let timeout_micros = (net.timeout_time - timeout_time).as_secs_f64() * 1e6;
        let receive_polls = net.receive_polls - receive_polls;
        let frames_per_room = (frames(&net) - frames_before) as f64 / rooms as f64;
        println!(
            "{rooms:>3} rooms ({connected}/{} connected): {received} datagrams in ({accepted} accepted); per datagram \
             {:.1} accept checks, {:.1} peer polls in its receive ({:.1} with timeouts), {:.2} drives, \
             {:.1} us in receive, {:.1} us in timeouts; {frames_per_room:.0} frames delivered per room in 3 s",
            rooms * 2,
            checks as f64 / received as f64,
            receive_polls as f64 / received as f64,
            polls as f64 / received as f64,
            drives as f64 / received as f64,
            receive_micros / received as f64,
            timeout_micros / received as f64,
        );
    }
}

/// HL-008: a datagram drives the peers it reaches, not every peer of the node: with one busy room and ten idle ones,
/// the polls per datagram received are those of the busy room.
#[test]
fn an_idle_rooms_peers_are_not_polled_by_another_rooms_traffic() {
    let mut net = Net::new();
    for room in 0..11 {
        net.join_room(&format!("R{room}"), &format!("A{room}"));
        net.join_room(&format!("R{room}"), &format!("B{room}"));
    }
    net.run(secs(2));
    assert!(net.clients.iter().all(|c| c.connected));
    // the other rooms stop sending media
    for c in net.clients.iter_mut().filter(|c| &*c.key.room != "R0") {
        c.audio_mid = None;
        c.video_mid = None;
    }
    net.run(secs(1));
    let (received, polls) = (net.sfu.stats().received, net.receive_polls);
    net.run(secs(2));
    let received = net.sfu.stats().received - received;
    let polls = net.receive_polls - polls;
    let per_datagram = polls as f64 / received as f64;
    // two peers in the busy room, a few passes; every peer of the node would be 22 a pass
    assert!(per_datagram < 6.0, "{per_datagram:.1} peer polls per datagram");
    assert!(
        net.received("B0", "A0", MediaKind::Video) > 50,
        "the busy room's media flows"
    );
}

/// HL-008: a peer's own timer fires with no datagram: its deadline is kept, and a timeout before it polls no one.
#[test]
fn a_peers_timer_fires_with_no_traffic() {
    let mut net = Net::new();
    net.join("A", false);
    net.run(secs(1));
    let deadline = loop {
        if let SfuOutput::Timeout(t) = net.sfu.poll_output() {
            break t;
        }
    };
    let polls = net.sfu.stats().peer_polls;
    let received = net.sfu.stats().received;
    if deadline > net.now + Duration::from_millis(1) {
        net.sfu.handle_timeout(net.now);
        assert_eq!(net.sfu.stats().peer_polls, polls, "nothing is due yet");
    }
    net.sfu.handle_timeout(deadline);
    assert!(net.sfu.stats().peer_polls > polls, "the due peer was polled");
    assert_eq!(net.sfu.stats().received, received, "with no datagram");
    assert!(matches!(
        net.sfu.poll_output(),
        SfuOutput::Transmit(_) | SfuOutput::Event(_) | SfuOutput::Timeout(_)
    ));
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-17.2.3 (docs/security/proofs/V17-WebRTC.md), in-process: the media
/// server checks SRTP authentication, so an RTP packet that was not sealed with a peer's keys is not forwarded. On the
/// in-memory network with two browsers in a call, a packet of A's audio held back on its way to the SFU and sent on with
/// one bit of its payload flipped is dropped there (str0m's `SrtpContext::unprotect_rtp` fails its tag), and so is one
/// with that packet's header and a payload and tag of the attacker's: B gets no frame for that packet. Another held
/// packet sent on with a bit flipped and then unchanged is forwarded once, and B goes on hearing A after both. A real
/// packet of A's from an address no peer's ICE session has is not taken (`handle_receive` false). The SIP legs' own SRTP
/// (moqui-sip `srtp.rs`) refuses a changed packet and a replay:
/// `packets_round_trip_across_a_rollover_and_tampering_and_replays_are_refused`.
#[test]
fn rtp_that_fails_its_srtp_authentication_is_dropped_at_the_sfu() {
    use super::Proto;

    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.client_mut("B").keep_audio = true;
    net.run(secs(1));
    assert!(net.client("A").connected && net.client("B").connected);
    let pt = net.opus_pt("A");
    let header_len = |packet: &[u8]| {
        let mut len = 12 + 4 * usize::from(packet[0] & 0x0f);
        if packet[0] & 0x10 != 0 {
            len += 4 + 4 * usize::from(u16::from_be_bytes([packet[len + 2], packet[len + 3]]));
        }
        len
    };
    let hold = |net: &mut Net| loop {
        if let Some(held) = net.take_rtp_to_sfu("A", pt) {
            break held;
        }
        net.run(Duration::from_millis(2));
    };
    let send = |net: &mut Net, source, packet: &[u8]| {
        let (now, to) = (net.now, net.sfu_addr);
        net.sfu.handle_receive(now, Proto::Udp, source, to, packet)
    };

    // one packet changed and one forged in its place; the packet itself never arrives
    let (source, dropped) = hold(&mut net);
    let mut changed = dropped.clone();
    let last_payload_byte = changed.len() - 17;
    changed[last_payload_byte] ^= 0x01;
    assert!(send(&mut net, source, &changed), "A's ICE session takes it");
    let mut forged = dropped[..header_len(&dropped)].to_vec();
    forged.extend_from_slice(b"attacker audio");
    forged.extend_from_slice(&[0x5a; 16]);
    assert!(send(&mut net, source, &forged));
    net.run(Duration::from_millis(100));

    // another changed, then sent on as it was
    let (source, kept) = hold(&mut net);
    let mut changed = kept.clone();
    let last_payload_byte = changed.len() - 17;
    changed[last_payload_byte] ^= 0x01;
    assert!(send(&mut net, source, &changed));
    assert!(send(&mut net, source, &kept));
    net.run(Duration::from_millis(100));

    // a real packet from another address, then from A's
    let (source, real) = hold(&mut net);
    let stranger: std::net::SocketAddr = "10.66.0.9:40000".parse().unwrap();
    assert!(
        !send(&mut net, stranger, &real),
        "no peer's ICE session has that address"
    );
    assert!(send(&mut net, source, &real));
    net.run(Duration::from_millis(500));

    // B's frames from A, by RTP time: one frame step (960) apart but for the one packet that never arrived
    let mut times: Vec<u64> = net.client("B").audio_frames["A"]
        .iter()
        .map(|(time, _)| *time)
        .collect();
    times.sort_unstable();
    let steps: Vec<u64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert_eq!(
        steps.iter().filter(|step| **step == 1920).count(),
        1,
        "only the dropped packet's frame is missing: {steps:?}"
    );
    assert!(steps.iter().all(|step| *step == 960 || *step == 1920), "{steps:?}");
    assert!(
        net.client("B").audio_frames["A"]
            .iter()
            .all(|(_, payload)| payload.as_slice() == b"audio:A"),
        "no frame of the attacker's"
    );
    let after = net.client("B").audio_in["A"].last().map(|(at, _)| *at).unwrap();
    assert!(net.now - after < Duration::from_millis(100), "B still hears A");
}

/// OWASP ASVS 17.2.5: what a leg sends past its allowance is dropped before it is decrypted, the others hear one another
/// meanwhile, and the leg is heard again once it stops. A relay link has no allowance of its own: it is another node's.
/// Does not prove that the socket's buffer has room for the others: the driver empties it (`rtc/driver.rs` `UDP_A_TURN`).
#[test]
fn a_leg_that_floods_is_held_to_its_allowance_and_the_others_go_on() {
    use super::Proto;

    assert_eq!(super::SfuConfig::default().leg_packets_per_second, 5_000);
    let mut net = Net::new();
    net.sfu = super::Sfu::new(super::SfuConfig {
        leg_packets_per_second: 500,
        ..net.sfu.config().clone()
    });
    for leg in ["A", "B", "C"] {
        net.join(leg, false);
    }
    net.run(secs(2));
    assert_eq!(net.sfu.stats().over_allowance, 0, "what a browser sends is within it");
    let (source, to) = (net.client("A").public, net.sfu_addr);
    let mut packet = [0u8; 60];
    (packet[0], packet[1]) = (0x80, net.opus_pt("A"));
    let heard = net.received("C", "B", MediaKind::Audio);
    let accepted = net.sfu.stats().accepted;
    // five times the allowance, for a second
    for _ in 0..50 {
        for _ in 0..50 {
            let now = net.now;
            assert!(
                net.sfu.handle_receive(now, Proto::Udp, source, to, &packet),
                "A's ICE session takes it"
            );
        }
        net.run(Duration::from_millis(20));
    }
    let stats = net.sfu.stats();
    assert!(stats.over_allowance >= 1_400, "{stats:?}");
    assert!(stats.accepted - accepted < 2_500, "{stats:?}");
    let heard = net.received("C", "B", MediaKind::Audio) - heard;
    assert!(heard >= 48, "C heard {heard} of B's 50 frames");
    net.run(secs(1));
    let before = net.received("C", "A", MediaKind::Audio);
    net.run(secs(1));
    let heard = net.received("C", "A", MediaKind::Audio) - before;
    assert!(heard >= 48, "C heard {heard} of A's 50 frames");
}

/// v5.0.0-17.2.4 (docs/security/proofs/V17-WebRTC.md), past the SRTP layer: packets A's own keys sealed, whose payload is
/// no VP8, cost those packets alone. The SFU goes on with A's video and sound, and B gets both. What the audio workers
/// do with a payload that is no Opus is in `malformed_opus_packets_are_dropped_not_a_panic`.
#[test]
fn a_malformed_payload_of_an_authenticated_packet_does_not_end_its_leg() {
    use str0m::rtp::RtpWrite;

    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let mid = net.client("A").video_mid.unwrap();
    let writer = net.client_mut("A").rtc.writer(mid).expect("a writer");
    let pt = writer
        .payload_params()
        .find(|p| p.spec().codec == Codec::Vp8)
        .map(|p| p.pt())
        .expect("VP8");
    for payload in [&[0x90][..], &[0x90, 0x80], &[0xff; 3]] {
        // the packet after the last one A sent, which the SFU does not get
        let last = loop {
            if let Some((_, packet)) = std::iter::from_fn(|| net.take_rtp_to_sfu("A", *pt)).last() {
                break packet;
            }
            net.run(Duration::from_millis(2));
        };
        let seq = u64::from(u16::from_be_bytes([last[2], last[3]])) + 1;
        let time = u32::from_be_bytes([last[4], last[5], last[6], last[7]]) + 90;
        let now = net.now;
        let mut api = net.client_mut("A").rtc.direct_api();
        let stream = api.stream_tx_by_mid(mid, None).expect("A's video stream");
        stream.write_rtp(RtpWrite::new(pt, seq.into(), time, now, payload.to_vec()).marker(true));
        net.run(Duration::from_millis(200));
    }
    let (video, audio) = (
        net.received("B", "A", MediaKind::Video),
        net.received("B", "A", MediaKind::Audio),
    );
    net.run(secs(1));
    assert!(
        net.received("B", "A", MediaKind::Video) > video + 10,
        "A's video goes on"
    );
    assert!(net.received("B", "A", MediaKind::Audio) > audio + 20, "and its sound");
}

/// The extensions of a DTLS 1.2 ClientHello or ServerHello `body` from `at` (the extensions' length), by type.
fn hello_extensions(body: &[u8], mut at: usize) -> Vec<(u16, Vec<u8>)> {
    let read16 = |at: usize| usize::from(u16::from_be_bytes([body[at], body[at + 1]]));
    let end = at + 2 + read16(at);
    at += 2;
    let mut found = Vec::new();
    while at + 4 <= end {
        let (kind, len) = (read16(at) as u16, read16(at + 2));
        found.push((kind, body[at + 4..at + 4 + len].to_vec()));
        at += 4 + len;
    }
    found
}

/// A DTLS 1.2 ClientHello record offering `suites` and, in `use_srtp`, `profiles`, with the extensions WebRTC needs
/// (an EC group, EC point formats, ECDSA and RSA signatures, the extended master secret).
fn client_hello(suites: &[u16], profiles: &[u16]) -> Vec<u8> {
    let mut extensions = Vec::new();
    let mut extension = |kind: u16, data: &[u8]| {
        extensions.extend_from_slice(&kind.to_be_bytes());
        extensions.extend_from_slice(&(data.len() as u16).to_be_bytes());
        extensions.extend_from_slice(data);
    };
    extension(0x000a, &[0x00, 0x04, 0x00, 0x1d, 0x00, 0x17]);
    extension(0x000b, &[0x01, 0x00]);
    extension(0x000d, &[0x00, 0x06, 0x04, 0x03, 0x08, 0x04, 0x04, 0x01]);
    let mut srtp = ((profiles.len() * 2) as u16).to_be_bytes().to_vec();
    for profile in profiles {
        srtp.extend_from_slice(&profile.to_be_bytes());
    }
    srtp.push(0);
    extension(0x000e, &srtp);
    extension(0x0017, &[]);
    let mut body = vec![0xfe, 0xfd];
    body.extend_from_slice(&[0x42; 32]);
    body.extend_from_slice(&[0, 0]); // no session id, no cookie
    body.extend_from_slice(&((suites.len() * 2) as u16).to_be_bytes());
    for suite in suites {
        body.extend_from_slice(&suite.to_be_bytes());
    }
    body.extend_from_slice(&[1, 0]);
    body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
    body.extend_from_slice(&extensions);
    let length = (body.len() as u32).to_be_bytes();
    let mut handshake = vec![1, length[1], length[2], length[3], 0, 0, 0, 0, 0];
    handshake.extend_from_slice(&length[1..]);
    handshake.extend_from_slice(&body);
    let mut record = vec![22, 0xfe, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
    record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
    record.extend_from_slice(&handshake);
    record
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-17.2.2 (docs/security/proofs/V17-WebRTC.md), in-process: the media
/// server's DTLS and SRTP take only strong suites. The SFU builds each peer with str0m's defaults (no crypto provider
/// or DTLS version of its own, `sfu/mod.rs`), so DTLS 1.2 on str0m's aws-lc-rs provider (dimpl). In the client role its
/// ClientHello offers only ECDHE-ECDSA with AES-GCM or ChaCha20-Poly1305 (forward secret, AEAD), asks for the extended
/// master secret, and offers the SRTP profiles AEAD_AES_256_GCM, AEAD_AES_128_GCM and AES128_CM_HMAC_SHA1_80 only. In
/// the server role it answers no ClientHello that offers only weak suites (RSA key exchange, CBC, a null cipher, the
/// PSK suite with its short tag), while one that also offers a strong suite gets a ServerHello choosing it; the SRTP
/// profile it picks is the strongest offered, AEAD_AES_256_GCM, and an offer of only the weak profiles (the 32-bit tag
/// and the null ciphers) gets none. Among the strong DTLS suites the client's order decides (dimpl picks by it).
#[test]
fn the_media_servers_dtls_and_srtp_take_only_strong_suites() {
    use str0m::crypto::dtls::{DtlsInstance, DtlsOutput};

    const STRONG_SUITES: [u16; 3] = [0xc02b, 0xc02c, 0xcca9];
    const STRONG_PROFILES: [u16; 3] = [0x0008, 0x0007, 0x0001];
    let provider = str0m::crypto::from_feature_flags();
    let cert = provider
        .dtls_provider
        .generate_certificate()
        .expect("a DTLS certificate");
    let version = str0m::Rtc::builder().dtls_version();
    let now = std::time::Instant::now();
    let instance = |active: bool| {
        let mut dtls = provider
            .dtls_provider
            .new_dtls(&cert, now, version, None)
            .expect("a DTLS instance");
        dtls.set_active(active);
        dtls.handle_timeout(now).expect("its first timeout");
        dtls
    };
    let output = |dtls: &mut Box<dyn DtlsInstance>| {
        let mut packets = Vec::new();
        let mut buffer = vec![0_u8; 4096];
        loop {
            match dtls.poll_output(&mut buffer) {
                DtlsOutput::Packet(packet) => packets.push(packet.to_vec()),
                DtlsOutput::Timeout(_) => break,
                _ => {}
            }
        }
        packets
    };
    let read16 = |bytes: &[u8], at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]);

    // the client role: what its ClientHello offers
    let mut client = instance(true);
    let hello = output(&mut client).into_iter().next().expect("a ClientHello");
    assert_eq!(
        (hello[0], hello[13]),
        (22, 1),
        "a handshake record holding a ClientHello"
    );
    let body = &hello[25..];
    let mut at = 2 + 32;
    at += 1 + usize::from(body[at]); // session id
    at += 1 + usize::from(body[at]); // cookie
    let suites: Vec<u16> = (0..usize::from(read16(body, at)) / 2)
        .map(|n| read16(body, at + 2 + 2 * n))
        .collect();
    at += 2 + usize::from(read16(body, at));
    at += 1 + usize::from(body[at]); // compression methods
    let extensions = hello_extensions(body, at);
    assert!(
        !suites.is_empty() && suites.iter().all(|suite| STRONG_SUITES.contains(suite)),
        "{suites:04x?}"
    );
    let srtp = &extensions.iter().find(|(kind, _)| *kind == 0x000e).expect("use_srtp").1;
    let profiles: Vec<u16> = (0..usize::from(read16(srtp, 0)) / 2)
        .map(|n| read16(srtp, 2 + 2 * n))
        .collect();
    assert_eq!(profiles, STRONG_PROFILES, "{profiles:04x?}");
    assert!(
        extensions.iter().any(|(kind, _)| *kind == 0x0017),
        "the extended master secret"
    );

    // the server role: what it answers
    let answer = |suites: &[u16], profiles: &[u16]| {
        let mut server = instance(false);
        let taken = server.handle_packet(&client_hello(suites, profiles)).is_ok();
        let _ = server.handle_timeout(now);
        let packets = if taken { output(&mut server) } else { Vec::new() };
        packets
            .into_iter()
            .find(|packet| packet.len() > 25 && packet[0] == 22 && packet[13] == 2)
            .map(|hello| {
                let body = hello[25..].to_vec();
                let at = 2 + 32;
                let at = at + 1 + usize::from(body[at]);
                let suite = read16(&body, at);
                let profile = hello_extensions(&body, at + 3)
                    .into_iter()
                    .find(|(kind, _)| *kind == 0x000e)
                    .map(|(_, data)| read16(&data, 2));
                (suite, profile)
            })
    };
    let weak_suites = [0x002f, 0x009c, 0xc009, 0xc006, 0xc0a8];
    assert_eq!(
        answer(&weak_suites, &STRONG_PROFILES),
        None,
        "weak suites only: no ServerHello"
    );
    let mut offered = weak_suites.to_vec();
    offered.push(0xc02b);
    assert_eq!(
        answer(&offered, &[0x0001, 0x0007, 0x0008]),
        Some((0xc02b, Some(0x0008))),
        "the strong suite, and the strongest SRTP profile offered"
    );
    let chosen = answer(&[0xc02b], &[0x0002, 0x0005, 0x0006]);
    assert!(
        matches!(chosen, None | Some((_, None))),
        "weak SRTP profiles only: none is chosen ({chosen:04x?})"
    );
}

#[test]
fn browser_mdns_host_candidates_do_not_drop_renegotiation() {
    let hostname = "candidate:1 1 udp 2113937151 abc.local 54120 typ host generation 0";
    let numeric = "candidate:2 1 udp 2113937151 192.0.2.1 54121 typ host";
    let sdp = format!("v=0\r\na={hostname}\r\na={numeric}\r\n");
    assert_eq!(super::browser_sdp(&sdp), format!("v=0\r\na={numeric}\r\n"));
    let mut net = Net::new();
    net.join("A", false);
    let key = LegKey::new(ROOM, "A");
    net.sfu.add_candidate(&key, 1, hostname).unwrap();
    assert!(
        net.sfu.add_candidate(&key, 0, hostname).is_err(),
        "generations remain fenced"
    );
}

#[test]
fn a_follow_presenters_first_tracks_are_camera_and_microphone() {
    let mut net = Net::new();
    net.join("B", false);
    net.sfu.set_presentation(ROOM, Some("A"), true);
    net.join("A", false);
    net.run(secs(1));
    let screen = net.share_screen("A");
    net.run(secs(1));
    let opened = |mid: &str, wanted| {
        net.events.iter().any(|e| {
            matches!(e, SfuEvent::Track { key, mid: track, source, open: true, .. }
            if &*key.leg == "A" && track == mid && *source == wanted)
        })
    };
    let client = net.client("A");
    assert!(opened(&client.audio_mid.unwrap().to_string(), Source::Microphone));
    assert!(opened(&client.video_mid.unwrap().to_string(), Source::Camera));
    assert!(opened(&screen.to_string(), Source::Screen));
}

#[test]
fn following_a_screen_forwards_its_video_only_to_a_guest() {
    let mut net = Net::new();
    for leg in ["A", "B", "G"] {
        net.join(leg, false);
    }
    net.run(secs(1));
    net.sfu.set_presentation(ROOM, Some("A"), true);
    net.sfu.set_guest_video_recipient(&LegKey::new(ROOM, "G"), true);
    assert_eq!(
        net.sfu
            .set_source(&LegKey::new(ROOM, "A"), 1, "123", Source::ScreenAudio),
        Err(SfuError::StageRequired)
    );
    let since = net.now;
    net.share_screen("A");
    net.run(secs(3));
    assert!(
        net.client("G").video_after("A", since, |n| n == SCREEN_BYTES).is_some(),
        "guest saw a screen frame"
    );
    assert!(
        net.client("B").video_after("A", since, |n| n == SCREEN_BYTES).is_none(),
        "member must navigate using own session"
    );
}

/// The Assist presenter's video while its host has not let guests watch (plans/archive/Assist-Presenter.md §2.10): the
/// members get the screen, a guest does not; once guests may watch, the guest gets it too.
#[test]
fn a_members_only_screen_reaches_the_members_and_not_a_guest() {
    let mut net = Net::new();
    for leg in ["A", "B", "G"] {
        net.join(leg, false);
    }
    net.run(secs(1));
    net.sfu.set_presentation(ROOM, Some("A"), false);
    net.sfu.set_members_screen_only(ROOM, true);
    net.sfu.set_guest_video_recipient(&LegKey::new(ROOM, "G"), true);
    let since = net.now;
    net.share_screen("A");
    net.run(secs(3));
    assert!(
        net.client("B").video_after("A", since, |n| n == SCREEN_BYTES).is_some(),
        "the member sees the screen"
    );
    assert!(
        net.client("G").video_after("A", since, |n| n == SCREEN_BYTES).is_none(),
        "the guest does not"
    );
    assert!(!net
        .sfu
        .published_tracks(&LegKey::new(ROOM, "G"))
        .iter()
        .any(|t| t.leg == "A" && t.source == "screen"));
    net.sfu.set_members_screen_only(ROOM, false);
    let since = net.now;
    net.run(secs(3));
    assert!(
        net.client("G").video_after("A", since, |n| n == SCREEN_BYTES).is_some(),
        "the guest sees it once guests may watch"
    );
}

#[test]
fn a_follow_screen_a_member_does_not_receive_leaves_the_cameras_their_bandwidth() {
    let mut net = Net::new();
    net.join("A", true);
    net.join("B", false);
    net.run(secs(1));
    net.sfu.set_presentation(ROOM, Some("A"), true);
    net.share_screen("A");
    net.client_mut("B").down.bps = Some(900_000);
    net.run(secs(8));
    let since = net.now;
    net.run(secs(3));
    assert!(
        net.client("B")
            .video_after("A", since, |n| LAYER_BYTES.contains(&n))
            .is_some(),
        "the member still sees the presenter's camera"
    );
    assert!(
        net.client("B").video_after("A", since, |n| n == SCREEN_BYTES).is_none(),
        "and never the screen"
    );
}

/// A native screen share's leg (`CltScreen`, joined for its page leg A): its video is the screen from its first packet,
/// so it reaches the others only while the stage names it; it is offered none of their tracks, and A not its own.
#[test]
fn a_screen_leg_only_publishes_and_its_video_is_the_screen() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.screen_of_join = Some("A");
    net.join("S", false);
    net.screen_of_join = None;
    net.run(secs(2));
    assert!(net.events.iter().any(
        |e| matches!(e, SfuEvent::Track { key, kind: Kind::Video, source: Source::Screen, open: true, .. }
        if &*key.leg == "S")
    ));
    assert!(
        !net.events.iter().any(
            |e| matches!(e, SfuEvent::Track { key, kind: Kind::Video, source: Source::Camera, .. } if &*key.leg == "S")
        ),
        "the screen leg's video is never a camera"
    );
    assert_eq!(
        net.received("B", "S", MediaKind::Video),
        0,
        "no screen before the stage"
    );
    assert!(
        !net.events
            .iter()
            .any(|e| matches!(e, SfuEvent::Offer { key, .. } if &*key.leg == "S")),
        "the screen leg is offered no tracks"
    );
    net.sfu.set_screen_stage(ROOM, Some("S"));
    net.run(secs(2));
    assert!(net.received("B", "S", MediaKind::Video) > 0);
    assert_eq!(
        net.received("A", "S", MediaKind::Video),
        0,
        "its page leg is not sent its own screen"
    );
    assert_eq!(net.received("S", "A", MediaKind::Audio), 0);
    assert_eq!(net.received("S", "B", MediaKind::Video), 0);
    net.sfu.set_screen_stage(ROOM, None);
    net.run(secs(1));
    let video = net.received("B", "S", MediaKind::Video);
    net.run(secs(1));
    assert_eq!(
        net.received("B", "S", MediaKind::Video),
        video,
        "off the stage, the screen stops"
    );
}

#[test]
fn first_screen_keyframe_reaches_an_audio_only_call_promptly() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    // Keep the negotiated video streams idle, as when both cameras are off.
    net.client_mut("A").video_mid = None;
    net.client_mut("B").video_mid = None;
    net.run(secs(1));
    for (subscriber, publisher) in [("A", "B"), ("B", "A")] {
        net.sfu
            .subscribe(net.now, &LegKey::new(ROOM, subscriber), 1, publisher, None)
            .unwrap();
    }
    net.run(secs(10));
    net.screen_of_join = Some("A");
    net.join("S", false);
    net.screen_of_join = None;
    let mid = net.client_mut("S").video_mid.take().unwrap();
    net.client_mut("S").audio_mid = None;
    net.sfu.set_screen_stage(ROOM, Some("S"));
    net.run(Duration::from_millis(150));
    assert!(net.client("S").connected);
    net.sfu
        .subscribe(net.now, &LegKey::new(ROOM, "B"), 1, "S", Some(Layer::Mid))
        .unwrap();

    let since = net.now;
    let writer = net.client_mut("S").rtc.writer(mid).unwrap();
    let pt = writer
        .payload_params()
        .find(|p| p.spec().codec == Codec::Vp8)
        .unwrap()
        .pt();
    // The Android encoder's first VP8 keyframe can span more than 30 RTP packets.
    let bytes = 37_109;
    writer
        .write(pt, since, MediaTime::new(90_000, Frequency::NINETY_KHZ), vec![0; bytes])
        .unwrap();
    // On this fixed-latency link the warm probe estimate can deliver the full frame in 200 ms.
    net.run(Duration::from_millis(200));
    assert!(
        net.client("B").video_after("S", since, |n| n == bytes).is_some(),
        "the first screen keyframe did not reach B within 200 ms"
    );
}

/// Issue #256: the page says the size it shows a screen at before the stage that presents the screen comes, and the
/// viewer is sent the screen as the stage comes, not at the next look at the layers a second later.
#[test]
fn a_screen_asked_for_before_its_stage_is_sent_as_the_stage_comes() {
    // at several times in the second between two looks: the subscription has the viewer's layers chosen
    for after in [200, 400, 600, 800] {
        let mut net = Net::new();
        for leg in ["A", "B"] {
            net.join(leg, false);
            net.client_mut(leg).video_mid = None;
        }
        net.run(secs(10));
        net.screen_of_join = Some("A");
        net.join("S", false);
        net.screen_of_join = None;
        net.run(Duration::from_millis(150));
        net.sfu
            .subscribe(net.now, &LegKey::new(ROOM, "B"), 1, "S", Some(Layer::Mid))
            .unwrap();
        net.run(Duration::from_millis(after));
        assert_eq!(net.received("B", "S", MediaKind::Video), 0, "not presented yet");
        let presented = net.now;
        net.sfu.set_screen_stage(ROOM, Some("S"));
        assert!(due_at_once(&mut net), "the driver waits for no timer of the peers");
        net.run(secs(2));
        let first = net
            .client("B")
            .video_after("S", presented, |_| true)
            .expect("the screen");
        let waited = first - presented;
        assert!(
            waited <= Duration::from_millis(120),
            "{after} ms after it asked, B waited {waited:?} for the screen"
        );
    }
}

/// Whether the SFU has its next timeout at once, as its driver reads it after a command.
fn due_at_once(net: &mut Net) -> bool {
    loop {
        if let SfuOutput::Timeout(at) = net.sfu.poll_output() {
            return at <= net.now;
        }
    }
}

/// Each change of who may watch a screen has the layers chosen at once, and one that changes nothing does not.
#[test]
fn who_may_watch_a_screen_is_chosen_for_at_once_and_only_on_a_change() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("G", false);
    net.run(secs(1));
    let guest = LegKey::new(ROOM, "G");
    let settle = |net: &mut Net, set: &dyn Fn(&mut Net)| {
        set(net);
        let due = due_at_once(net);
        net.run(Duration::from_millis(20));
        due
    };
    assert!(settle(&mut net, &|n| n.sfu.set_presentation(ROOM, Some("A"), false)));
    assert!(settle(&mut net, &|n| n.sfu.set_members_screen_only(ROOM, true)));
    assert!(settle(&mut net, &|n| n.sfu.set_guest_video_recipient(&guest, true)));
    assert!(!settle(&mut net, &|n| {
        n.sfu.set_presentation(ROOM, Some("A"), false);
        n.sfu.set_members_screen_only(ROOM, true);
        n.sfu.set_guest_video_recipient(&guest, true);
    }));
}

/// Viewers chosen together as a stage comes ask for one keyframe, which leaves one whose track opens just after its own.
#[test]
fn a_viewer_whose_track_opens_after_many_others_were_chosen_gets_a_keyframe_at_once() {
    let mut net = Net::new();
    let viewers = ["A", "B", "C", "D", "E", "F", "H"];
    for leg in viewers {
        net.join(leg, false);
        net.client_mut(leg).video_mid = None;
    }
    net.run(secs(1));
    net.hold_offers = Some("H".into());
    net.screen_of_join = Some("A");
    net.join("S", false);
    net.screen_of_join = None;
    net.run(Duration::from_millis(150));
    for leg in &viewers[1..] {
        net.sfu
            .subscribe(net.now, &LegKey::new(ROOM, leg), 1, "S", Some(Layer::Mid))
            .unwrap();
    }
    net.run(Duration::from_millis(40));
    net.sfu.set_screen_stage(ROOM, Some("S"));
    net.run(Duration::from_millis(50));
    let opened = net.now;
    net.answer_held("H");
    net.run(secs(1));
    let first = net.client("H").video_after("S", opened, |_| true).expect("the screen");
    let waited = first - opened;
    assert!(waited <= Duration::from_millis(120), "H waited {waited:?}");
}

/// Issue #256: a viewer whose track opens just after a keyframe was asked for (for another viewer, or for itself before
/// its track was open) is sent one of its own at once, not at the next request the limit lets through.
#[test]
fn viewers_that_open_a_screen_one_after_the_other_each_get_a_keyframe_at_once() {
    let mut net = Net::new();
    for leg in ["A", "B", "C"] {
        net.join(leg, false);
        net.client_mut(leg).video_mid = None;
    }
    net.run(secs(1));
    net.hold_offers = Some("C".into());
    net.screen_of_join = Some("A");
    net.join("S", false);
    net.screen_of_join = None;
    net.sfu.set_screen_stage(ROOM, Some("S"));
    net.run(Duration::from_millis(150));
    assert!(net.client("S").connected);
    // each page says the size it shows as soon as it hears of the track, C before its track is open
    let asked = net.now;
    for leg in ["B", "C"] {
        net.sfu
            .subscribe(asked, &LegKey::new(ROOM, leg), 1, "S", Some(Layer::Mid))
            .unwrap();
    }
    net.run(Duration::from_millis(100));
    let opened = net.now;
    net.answer_held("C");
    net.run(Duration::from_millis(600));
    for (leg, since) in [("B", asked), ("C", opened)] {
        let first = net.client(leg).video_after("S", since, |_| true).expect("the screen");
        let waited = first - since;
        assert!(
            waited <= Duration::from_millis(120),
            "{leg} waited {waited:?} for a keyframe"
        );
    }

    // what a viewer asks for after that stays limited
    let before = net.client("S").keyframe_requests;
    for _ in 0..50 {
        net.ask_keyframe("B", "S");
        net.run(Duration::from_millis(20));
    }
    let asked = net.client("S").keyframe_requests - before;
    assert!((1..=3).contains(&asked), "{asked} keyframe requests in a second");
}

/// The same for a publisher in layers, which are known to the SFU at the first frame after the track opened.
#[test]
fn a_viewer_that_opens_a_simulcast_track_gets_a_keyframe_at_once() {
    let mut net = Net::new();
    net.join("B", false);
    net.run(secs(1));
    net.hold_offers = Some("B".into());
    net.join("A", true);
    net.run(secs(1));
    assert!(net.client("A").connected);
    let now = net.now;
    net.sfu.request_keyframes(now, ROOM);
    net.run(Duration::from_millis(100));
    let opened = net.now;
    net.answer_held("B");
    net.run(secs(1));
    let first = net.client("B").video_after("A", opened, |_| true).expect("A's video");
    let waited = first - opened;
    assert!(
        waited <= Duration::from_millis(120),
        "B waited {waited:?} for a keyframe"
    );
}

/// A viewer that joins again and again, its tracks opening each time, has a publisher asked for a few keyframes a second
/// and no more.
#[test]
fn a_viewer_that_opens_its_tracks_over_and_over_does_not_get_a_keyframe_each_time() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let before = net.client("A").keyframe_requests;
    for _ in 0..50 {
        net.rejoin("B");
        net.run(Duration::from_millis(20));
    }
    let asked = net.client("A").keyframe_requests - before;
    assert!((1..=11).contains(&asked), "{asked} keyframe requests in a second");
}

#[test]
fn native_screen_bitrate_follows_the_highest_viewer_request() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.join("C", false);
    net.screen_of_join = Some("A");
    net.join("S", false);
    net.sfu.set_screen_stage(ROOM, Some("S"));
    net.run(secs(2));

    let b = LegKey::new(ROOM, "B");
    let c = LegKey::new(ROOM, "C");
    net.sfu.subscribe(net.now, &b, 1, "S", Some(Layer::Low)).unwrap();
    net.run(secs(2));
    assert_eq!(net.client("S").remb_bps, None, "C still wants the default high layer");

    net.sfu.subscribe(net.now, &c, 1, "S", Some(Layer::Mid)).unwrap();
    net.run(secs(2));
    assert_eq!(net.client("S").remb_bps, Some(500_000));

    net.sfu.subscribe(net.now, &c, 1, "S", None).unwrap();
    net.run(secs(2));
    assert_eq!(net.client("S").remb_bps, Some(150_000));

    net.sfu.subscribe(net.now, &c, 1, "S", Some(Layer::High)).unwrap();
    net.run(secs(1)); // Deliver feedback already in flight.
    net.client_mut("S").remb_bps = None;
    net.run(secs(2));
    assert_eq!(net.client("S").remb_bps, None, "the cap is no longer refreshed");
    assert_eq!(net.client("A").remb_bps, None, "camera publishers get no cap");
}

/// A description keeps its first candidates, as many as there is room for, and everything else it says.
#[test]
fn a_description_keeps_as_many_candidates_as_there_is_room_for() {
    let sdp = "v=0\r\na=candidate:1 1 udp 1 192.0.2.1 1 typ host\r\na=mid:0\r\na=candidate:2 1 udp 1 192.0.2.1 2 typ host\r\n";
    assert_eq!(super::keep_candidates(sdp.into(), 2), sdp);
    assert_eq!(
        super::keep_candidates(sdp.into(), 1),
        "v=0\r\na=candidate:1 1 udp 1 192.0.2.1 1 typ host\r\na=mid:0\r\n"
    );
}

/// A leg's candidates past those kept of it change nothing: its media goes on, through a renegotiation too.
#[test]
fn a_leg_whose_candidates_are_all_taken_keeps_its_media() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let key = LegKey::new(ROOM, "A");
    let id = net.sfu.peer_id(&key, 1).expect("A's peer");
    let peer = net.sfu.peers.get_mut(&id).expect("A's peer");
    peer.take_candidates(usize::MAX);
    assert_eq!(peer.take_candidates(1), 0);
    let candidate = "candidate:9 1 udp 2130706431 10.0.9.9 5000 typ host";
    assert_eq!(net.sfu.add_candidate(&key, 1, candidate), Ok(()));
    let offer = net.client_offer("A");
    let answer = net.sfu.handle_offer(net.now, &key, 1, &offer).expect("A's offer");
    net.client_accept_answer("A", &answer);
    let before = net.received("B", "A", MediaKind::Audio);
    net.run(secs(1));
    assert!(net.received("B", "A", MediaKind::Audio) > before + 10);
}

/// The layer a leg chose of a publisher it receives is kept whatever number of publishers came and went.
#[test]
fn a_layer_choice_of_a_present_publisher_is_kept() {
    let mut net = Net::new();
    net.join("A", false);
    net.join("B", false);
    net.run(secs(1));
    let key = LegKey::new(ROOM, "A");
    let id = net.sfu.peer_id(&key, 1).expect("A's peer");
    let peer = net.sfu.peers.get_mut(&id).expect("A's peer");
    peer.set_wanted("B", Some(Layer::Low));
    for gone in 0..600 {
        peer.set_wanted(&format!("gone{gone}"), None);
    }
    assert_eq!(peer.wanted_of("B"), Some(Layer::Low));
    assert_eq!(peer.wanted_of("gone599"), None);
}
