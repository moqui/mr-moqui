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

use super::*;

fn settings(pairs: &[(&str, &str)]) -> Result<Option<SipSettings>, String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    settings_from(&|name| map.get(name).cloned().unwrap_or_default())
}

/// The settings of the switch on, and `pairs`.
fn on(pairs: &[(&str, &str)]) -> Result<Option<SipSettings>, String> {
    let mut all = vec![("sip-server@enabled", "true")];
    all.extend_from_slice(pairs);
    settings(&all)
}

/// The engine is on by its switch (plans/archive/Runtime-Config.md §3.2): off whatever the ports say; on, an empty port leaves
/// that transport off, and on with both empty it does not start, naming them.
#[test]
fn the_listeners_are_off_until_a_port_is_set_and_take_their_hosts() {
    assert_eq!(settings(&[("sip-server@rtp-ports", "20000-20999")]), Ok(None));
    assert_eq!(settings(&[("sip-server@port", "5060")]), Ok(None));
    let none = on(&[("sip-server@rtp-ports", "20000-20999")]).unwrap_err();
    assert!(
        none.contains("sip-server@port") && none.contains("sip-server@tls-port"),
        "{none}"
    );
    let s = on(&[("sip-server@port", "5060")]).unwrap().unwrap();
    // MD5 for the phones and trunks that know nothing else, unless it is turned off
    assert!(s.md5_digest);
    let off = on(&[("sip-server@port", "5060"), ("sip-server@md5-digest", "false")]);
    assert!(!off.unwrap().unwrap().md5_digest);
    assert_eq!(s.listen, Some("127.0.0.1:5060".parse().unwrap()));
    assert_eq!(s.tls, None);
    assert_eq!(s.rtp_ports, "20000-20999");
    assert_eq!(s.rtp_host, "127.0.0.1".parse::<IpAddr>().unwrap());
    let s = on(&[
        ("sip-server@tls-port", "5061"),
        ("sip-server@host", "0.0.0.0"),
        ("sip-server@tls-host", "127.0.0.2"),
        ("sip-server@rtp-host", "127.0.0.3"),
        ("sip-server@rtp-ports", "30000-30010"),
        ("sip-server@public-address", "198.51.100.20"),
        ("sip-server@tls-ca-file", "/nowhere/ca.pem"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(s.listen, None);
    assert_eq!(s.tls, Some("127.0.0.2:5061".parse().unwrap()));
    assert_eq!(s.rtp_host, "127.0.0.3".parse::<IpAddr>().unwrap());
    assert_eq!(s.public, Some("198.51.100.20".parse().unwrap()));
    assert_eq!(s.ca_file, Some(PathBuf::from("/nowhere/ca.pem")));
    assert_eq!(s.limits, RequestLimits::default());
    let s = on(&[
        ("sip-server@port", "5060"),
        ("sip-server/limits@request-rate", "5"),
        ("sip-server/limits@request-burst", "10"),
        ("sip-server/limits@max-transactions", "300"),
        ("sip-server/limits@max-connections", "many"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(
        s.limits,
        RequestLimits {
            rate: 5.0,
            burst: 10,
            max_transactions: 300,
            max_connections: 500,
            max_connections_per_source: 100,
            max_connections_per_unknown_source: 10,
            unauthenticated_seconds: 30,
            max_unknown_connections: 250,
        },
        "one that is not a number keeps its default"
    );
    assert!(on(&[("sip-server@port", "fifty")]).is_err());
    assert!(on(&[
        ("sip-server@port", "5060"),
        ("sip-server@public-address", "sip.example")
    ])
    .is_err());
}

#[test]
fn the_registrar_is_off_until_enabled_and_takes_its_limits_and_domain() {
    let s = on(&[("sip-server@port", "5060")]).unwrap().unwrap();
    assert_eq!(s.registrar, None, "off by default, even with the listener on");
    assert_eq!(s.domain, "moqui");
    let s = on(&[
        ("sip-server@port", "5060"),
        ("sip-server@public-address", "198.51.100.20"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(
        s.domain, "198.51.100.20",
        "the realm is the public address when no domain is set"
    );
    let s = on(&[
        ("sip-server@port", "5060"),
        ("sip-server@domain", "sip.example.com"),
        ("sip-server/registrar@enabled", "true"),
        ("sip-server/registrar@min-expires", "120"),
        ("sip-server/registrar@max-expires", "60"),
        ("sip-server/registrar@nat-expires", "often"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(s.domain, "sip.example.com");
    let limits = s.registrar.expect("on");
    assert_eq!(limits.min_expires, 120);
    assert_eq!(limits.max_expires, 120, "the maximum is never under the minimum");
    assert_eq!(limits.default_expires, 600);
    assert_eq!(
        limits.nat_expires, 120,
        "one that is not a number keeps its default, held to the minimum"
    );
}

#[test]
fn a_port_range_hands_out_free_ports_and_wraps() {
    let range = PortRange::parse("41850-41852", "127.0.0.1".parse().unwrap()).unwrap();
    let a = range.take().unwrap();
    let b = range.take().unwrap();
    assert_ne!(a.local_addr().unwrap().port(), b.local_addr().unwrap().port());
    let c = range.take();
    let d = range.take();
    // three ports, so a fourth is refused while the three are held (one may be taken by another process)
    assert!(c.is_none() || d.is_none());
    drop((a, b, c, d));
    assert!(range.take().is_some(), "freed ports come back");
    assert!(PortRange::parse("2000", "127.0.0.1".parse().unwrap()).is_err());
    assert!(PortRange::parse("3000-2000", "127.0.0.1".parse().unwrap()).is_err());
}

#[test]
fn each_notice_is_its_own_tone_pattern_then_the_deployments_audio() {
    use prompt::{notice_prompt, Notice};
    let length = |notice, audio: Option<&[i16]>| notice_prompt(notice, audio).0.len();
    // 400 ms; 400 + 200 + 400 ms; 250 + 150 + 250 ms, at 48 kHz
    assert_eq!(length(Notice::Recording, None), 400 * 48);
    assert_eq!(length(Notice::RecordingAck, None), 1000 * 48);
    assert_eq!(length(Notice::Captions, None), 650 * 48);
    // the ack pattern is two bursts: silence in its middle, sound on both sides
    let ack = notice_prompt(Notice::RecordingAck, None).0;
    assert!(ack[500 * 48..600 * 48].iter().all(|s| *s == 0));
    assert!(ack[100 * 48..300 * 48].iter().any(|s| s.abs() > 3000));
    assert!(ack[700 * 48..900 * 48].iter().any(|s| s.abs() > 3000));
    // the audio follows a 300 ms gap
    let audio = vec![1234i16; 4800];
    let with = notice_prompt(Notice::Captions, Some(&audio)).0;
    assert_eq!(with.len(), (650 + 300) * 48 + 4800);
    assert!(with[with.len() - 4800..].iter().all(|s| *s == 1234));
    assert_eq!(Notice::from_code("recordingAck"), Notice::RecordingAck);
    assert_eq!(Notice::from_code("captions"), Notice::Captions);
    assert_eq!(Notice::from_code(""), Notice::Recording);
    assert_eq!(Notice::Captions.audio_property(), "calls/captions@prompt-audio");
    assert_eq!(Notice::RecordingAck.audio_property(), "calls/recording@prompt-audio");
    // a kept transcript (plans/archive/Machine-Learning.md §2.9): its own tone, twice when each leg must press 1
    assert_eq!(Notice::from_code("transcript"), Notice::Transcript);
    assert_eq!(Notice::from_code("transcriptAck"), Notice::TranscriptAck);
    assert_eq!(length(Notice::TranscriptAck, None), 1000 * 48);
    assert_eq!(Notice::TranscriptAck.text_property(), "calls/transcript@prompt-text");
    // Assist listening (plans/archive/Machine-Learning.md §2.8): a prompt of its own, three rising tones, then its audio or text
    assert_eq!(Notice::from_code("assist"), Notice::Assist);
    assert_eq!(length(Notice::Assist, None), 800 * 48);
    assert_eq!(Notice::Assist.audio_property(), "calls/assist@prompt-audio");
    assert_eq!(Notice::Assist.text_property(), "calls/assist@prompt-text");
}

/// A notice's text is localized before it is spoken (a phone leg has no locale: the server's default; with no
/// translation the text as written), and a deployment with nothing bound to `speak` is warned of once, not for every
/// phone at every notice; a text that failed otherwise is a warning each time.
#[test]
fn a_notice_text_is_localized_and_no_speak_binding_is_warned_of_once() {
    let context = ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let words = "Assist is listening: the hosts, and the members they choose, can ask it by name";
    assert_eq!(prompt::notice_text(&factory, &format!(" {words} ")), words);
    let warned = AtomicBool::new(false);
    assert!(prompt::unspoken_is_warned("notConfigured", &warned));
    assert!(!prompt::unspoken_is_warned("notConfigured", &warned));
    assert!(!prompt::unspoken_is_warned("notBuiltIn", &warned));
    assert!(prompt::unspoken_is_warned("failed", &warned));
    assert!(prompt::unspoken_is_warned("busy", &warned));
}

#[test]
fn a_prompt_queues_after_the_one_playing() {
    let mut queue = vec![1, 2, 3, 4];
    let mut at = 3;
    leg::queue_prompt(&mut queue, &mut at, &[7, 8]);
    assert_eq!((queue.as_slice(), at), (&[4, 7, 8][..], 0));
    // one fully played is gone
    let mut at = 3;
    leg::queue_prompt(&mut queue, &mut at, &[9]);
    assert_eq!(queue, vec![9]);
}

#[test]
fn a_phone_rings_for_the_call_s_time_left_to_ring() {
    use phones::device_ring_timeout;
    // a voicemail box's ten rings and the grace: longer than the default
    assert_eq!(
        device_ring_timeout(&serde_json::json!({"ringSeconds": 90})),
        Duration::from_secs(90)
    );
    assert_eq!(
        device_ring_timeout(&serde_json::json!({"ringSeconds": "12"})),
        Duration::from_secs(12)
    );
    // missing, zero or not a number: the default; never longer than five minutes
    assert_eq!(device_ring_timeout(&serde_json::json!({})), RING_TIMEOUT);
    assert_eq!(
        device_ring_timeout(&serde_json::json!({"ringSeconds": 0})),
        RING_TIMEOUT
    );
    assert_eq!(
        device_ring_timeout(&serde_json::json!({"ringSeconds": "soon"})),
        RING_TIMEOUT
    );
    assert_eq!(
        device_ring_timeout(&serde_json::json!({"ringSeconds": 86_400})),
        Duration::from_secs(300)
    );
}

#[test]
fn a_busy_phone_is_not_a_decline_and_a_decline_is_the_person_s() {
    use moqui_sip::ua::EndReason;
    assert_eq!(super::ended_event(EndReason::Busy), ("busy", Some(486)));
    assert_eq!(super::ended_event(EndReason::Declined), ("declined", Some(603)));
    assert_eq!(super::ended_event(EndReason::Failed(Some(480))), ("failed", Some(480)));
    assert_eq!(super::ended_event(EndReason::Bye), ("ended", None));
    assert_eq!(super::ended_event(EndReason::TimedOut), ("canceled", None));
}

#[test]
fn call_handling_refusals_answer_their_sip_status() {
    assert_eq!(super::refusal_status("anonymous"), 433);
    assert_eq!(super::refusal_status("declined"), 603);
    assert_eq!(super::refusal_status("notFound"), 404);
    assert_eq!(super::refusal_status("busy"), 486);
    assert_eq!(super::refusal_status("unavailable"), 480);
}

#[test]
fn only_a_leg_s_last_ring_timer_moves_its_call_on() {
    let mut timers = super::RingTimers::default();
    let first = timers.arm("L1", Some("1".to_string()));
    // the plan's next step rings with a new timer: the first one's end does nothing
    let second = timers.arm("L1", Some("2".to_string()));
    let other = timers.arm("L2", None);
    assert_eq!(timers.fire("L1", first), None);
    // the current one's end carries its step's token, which begin#Voicemail checks against the plan's step
    assert_eq!(timers.fire("L1", second), Some(Some("2".to_string())));
    // once fired it is gone: a repeat does nothing
    assert_eq!(timers.fire("L1", second), None);
    // a step with no timer, or a leg that ended, clears it
    timers.clear("L2");
    assert_eq!(timers.fire("L2", other), None);
}

#[test]
fn a_step_token_reads_from_text_or_a_number() {
    assert_eq!(
        super::step_token(&serde_json::json!({"stepToken": "7"})),
        Some("7".to_string())
    );
    assert_eq!(
        super::step_token(&serde_json::json!({"stepToken": 7})),
        Some("7".to_string())
    );
    assert_eq!(super::step_token(&serde_json::json!({"stepToken": ""})), None);
    assert_eq!(super::step_token(&serde_json::json!({"stepToken": null})), None);
    assert_eq!(super::step_token(&serde_json::json!({})), None);
}

/// What a listener opened by a later pass tells (plans/archive/Runtime-Config.md RC11-d): TLS opened beside UDP and TCP adds
/// `tlsAddress`, so the node registers again (the change count moves) and a node that takes links advertises it; TCP
/// beside UDP on the same port changes no address, so nothing registers again; the slot's address follows what is open
/// while the slot is this engine's.
#[test]
fn a_listener_opened_later_is_registered_and_advertised_only_when_an_address_changes() {
    let context = ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let settings = on(&[
        ("sip-server@port", "5060"),
        ("sip-server@tls-port", "5061"),
        ("sip-server@domain", "sip.example.test"),
    ])
    .unwrap()
    .unwrap();
    let udp: SocketAddr = "127.0.0.1:5060".parse().unwrap();
    let tls: SocketAddr = "127.0.0.1:5061".parse().unwrap();
    let tcp_only = moqui_sip::ua::Bound {
        udp: None,
        tcp: Some(udp),
        tls: None,
    };
    let shared = Arc::new(SipShared {
        generation: 7,
        factory: Arc::downgrade(&factory),
        settings: settings.clone(),
        stopping: Arc::new(AtomicBool::new(false)),
        commands: unbounded_channel().0,
        addresses: Arc::new(Addresses::new(addresses_of(&tcp_only, settings.public))),
        dedicated: true,
        runs: AtomicUsize::new(0),
        running: Mutex::new(None),
    });
    *lock(&factory.extension(|_| SipSlot::default()).0) = Some(SipNow {
        generation: 7,
        address: address_of(&tcp_only),
        shared: Arc::clone(&shared),
    });

    let both = moqui_sip::ua::Bound {
        udp: Some(udp),
        ..tcp_only
    };
    shared.tell(&factory, &both, true);
    assert_eq!(shared.addresses.changes(), 0, "UDP on TCP's port changes no address");
    assert_eq!(
        moqui_core::edge::media::sip_advert(&factory),
        None,
        "nothing to advertise anew"
    );
    assert_eq!(address(&factory), Some(udp));

    let all = moqui_sip::ua::Bound { tls: Some(tls), ..both };
    shared.tell(&factory, &all, true);
    assert_eq!(shared.addresses.changes(), 1, "registered again");
    assert_eq!(
        shared.addresses.now(),
        vec![("sipAddress", udp.to_string()), ("tlsAddress", tls.to_string())]
    );
    let advert = moqui_core::edge::media::sip_advert(&factory).expect("advertised");
    assert_eq!(
        (
            advert.sip_address.as_str(),
            advert.tls_address.as_str(),
            advert.domain.as_str()
        ),
        ("127.0.0.1:5060", "127.0.0.1:5061", "sip.example.test")
    );
    shared.tell(&factory, &all, true);
    assert_eq!(shared.addresses.changes(), 1, "told again, nothing new");

    // another engine's slot is left as it is
    *lock(&factory.extension(|_| SipSlot::default()).0) = Some(SipNow {
        generation: 8,
        address: None,
        shared: Arc::clone(&shared),
    });
    shared.tell(&factory, &all, false);
    assert_eq!(address(&factory), None);
    *lock(&factory.extension(|_| SipSlot::default()).0) = None;
}

/// A bridge's session for the Jingle way's test.
struct Session;

impl moqui_core::comms::BridgeLink for Session {
    fn bound(&self) -> String {
        "ann@example.org/moqui-1".to_string()
    }

    fn send(&self, _stanza_xml: &str) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_jingle_legs_way_is_the_federation_or_its_bridges_session() {
    use super::jingle::Via;
    use moqui_core::comms::JingleFrom;
    let federation = Via::of(&JingleFrom::Federation {
        domain: "cheogram.com".to_string(),
    });
    assert_eq!(federation, Via::Federation);
    assert_eq!(
        federation.ours("+15550100003@moqui.local").as_deref(),
        Some("+15550100003@moqui.local/moqui")
    );
    let bridge = Via::of(&JingleFrom::Bridge {
        bridge_id: "SIP_VIA_TEST".to_string(),
        number: "+15550100003".to_string(),
        domain: "cheogram.com".to_string(),
    });
    assert_eq!(bridge, Via::Bridge("SIP_VIA_TEST".to_string()));
    // our JID on a bridge is its session's, while it is signed in
    assert_eq!(bridge.ours("ann@example.org"), None);
    let link: std::sync::Arc<dyn moqui_core::comms::BridgeLink> = std::sync::Arc::new(Session);
    moqui_core::comms::install_bridge_link("SIP_VIA_TEST", std::sync::Arc::clone(&link));
    assert_eq!(
        bridge.ours("ann@example.org").as_deref(),
        Some("ann@example.org/moqui-1")
    );
    moqui_core::comms::remove_bridge_link("SIP_VIA_TEST", &link);
    assert_eq!(bridge.ours("ann@example.org"), None);
}

/// A blocked domain's calls end, its subdomains' too; another's, and one a bridge's own session carries, go on.
#[test]
fn a_blocked_domains_federated_calls_are_the_ones_to_end() {
    use super::jingle::{blocked_legs, JingleSignal, Via};
    let signal = |peer: &str, via: Via| JingleSignal {
        sid: "s1".to_string(),
        peer: peer.to_string(),
        ours: "+15550100003@moqui.local/moqui".to_string(),
        via,
        answer: None,
        offer: None,
        begun: true,
    };
    let signals = std::collections::HashMap::from([
        (
            "a".to_string(),
            signal("+15557770003@calls.other.example/sip", Via::Federation),
        ),
        (
            "b".to_string(),
            signal("+15557770004@else.example/sip", Via::Federation),
        ),
        (
            "c".to_string(),
            signal("+15557770005@other.example/sip", Via::Bridge("B1".to_string())),
        ),
    ]);
    let blocks = moqui_xmpp::s2s::limits::Blocks::default();
    assert!(blocked_legs(&signals, &blocks).is_empty());
    blocks.set(["other.example".to_string()]);
    assert_eq!(blocked_legs(&signals, &blocks), ["a"]);
}

/// What comes for a call on its way in is kept until it is here: its session's stanzas in their order, and the controls
/// for its leg; and one server's calls leave room for another's.
#[test]
fn what_comes_for_a_call_on_its_way_waits_for_it() {
    use super::jingle::Via;
    use super::routing::{Routing, SessionKey};

    let key = |sid: &str, peer: &str| SessionKey {
        sid: sid.to_string(),
        peer: peer.to_string(),
        via: Via::Federation,
    };
    let stanza = |id: &str| -> moqui_xmpp::minidom::Element {
        format!("<iq xmlns='jabber:client' type='set' id='{id}'/>")
            .parse()
            .unwrap()
    };
    let mut routing = Routing::default();
    let answer = serde_json::json!({"action": "answer", "callLegId": "leg-1"});
    assert!(!routing.keep_control(&answer), "no call is on its way");
    let call = key("s1", "+15550100009@gateway.example");
    assert!(routing.begin_session(&call, "gateway.example"));
    assert!(routing.is_routing(&call));
    assert!(routing.keep_stanza(&call, &stanza("a")) && routing.keep_stanza(&call, &stanza("b")));
    assert!(!routing.keep_stanza(&key("s2", "+15550100009@gateway.example"), &stanza("c")));
    // the session's end is kept, and is the last of it
    let end: moqui_xmpp::minidom::Element =
        "<iq xmlns='jabber:client' type='set' id='end' from='+15550100009@gateway.example' \
        to='+15550100003@moqui.local'><jingle xmlns='urn:xmpp:jingle:1' action='session-terminate' sid='s1'/></iq>"
            .parse()
            .unwrap();
    assert!(routing.keep_stanza(&call, &end) && routing.keep_stanza(&call, &stanza("d")));
    assert!(routing.keep_control(&answer));
    let dial = serde_json::json!({"action": "dial", "callLegId": "leg-2"});
    assert!(!routing.keep_control(&dial), "a dial never waits");
    let mut begun = 1;
    while routing.begin_session(&key(&format!("t{begun}"), "x@gateway.example"), "gateway.example") {
        begun += 1;
    }
    assert_eq!(begun, 8);
    assert!(routing.begin_session(&key("s1", "y@other.example"), "other.example"));
    let waited = routing.end_session(&call);
    let ids: Vec<Option<&str>> = waited.stanzas.iter().map(|stanza| stanza.attr("id")).collect();
    assert_eq!(ids, [Some("a"), Some("b"), Some("end")]);
    assert!(!waited.blocked);
    assert_eq!(routing.take_controls(), [answer]);
}

/// The far end answers a proposal from a full JID of the bare one it went to, and goes on from it.
#[test]
fn a_jingle_session_is_its_peers_whatever_device_answers() {
    use super::jingle::{JingleSignal, Via};
    let signal = JingleSignal {
        sid: "s1".to_string(),
        peer: "+15557770003@cheogram.com".to_string(),
        ours: "+15550100003@moqui.local/moqui".to_string(),
        via: Via::Federation,
        answer: None,
        offer: None,
        begun: false,
    };
    assert!(signal.is_of("s1", "+15557770003@cheogram.com", &Via::Federation));
    assert!(signal.is_of("s1", "+15557770003@Cheogram.com/sip-7", &Via::Federation));
    assert!(!signal.is_of("s2", "+15557770003@cheogram.com/sip-7", &Via::Federation));
}

/// The number of a dial, by a trunk or by Jingle, as the engine places it: in E.164, an emergency number as dialed on
/// the emergency path, and a kind of number the deployment calls.
#[test]
fn a_dial_is_placed_to_its_number_by_the_policy() {
    let mut policy = DialPolicy::default();
    let target = |number: &str, emergency: bool, policy: &DialPolicy| {
        dial_target(&serde_json::json!({ "toNumber": number }), emergency, policy)
    };
    assert_eq!(target("(202) 555-0123", false, &policy), Ok("+12025550123".to_string()));
    assert_eq!(target("911", true, &policy), Ok("911".to_string()));
    policy.international_enabled = true;
    assert_eq!(
        target("+44 20 7946 0123", false, &policy),
        Ok("+442079460123".to_string())
    );
}
