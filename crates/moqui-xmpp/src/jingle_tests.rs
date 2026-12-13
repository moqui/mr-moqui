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

//! Jingle against a hand-written session-initiate in the form Cheogram's and Conversations' take
//! (`jingle_testdata/`, until JMP-Chat2 JC3 captures a real one).

use minidom::Element;

use super::{Candidate, Jingle, Jmi, ICE_UDP, JMI, NS};

fn initiate() -> Element {
    include_str!("jingle_testdata/session-initiate.xml")
        .parse()
        .expect("the fixture is well formed")
}

#[test]
fn a_session_initiate_reads_whole_and_becomes_one_bundled_audio_offer() {
    let jingle = Jingle::of_iq(&initiate()).expect("a jingle");
    assert_eq!(jingle.action, "session-initiate");
    assert_eq!(jingle.sid, "sid-0001");
    assert_eq!(jingle.bundle, ["0"]);
    let audio = jingle.audio().expect("audio");
    let rtp = audio.rtp.as_ref().unwrap();
    assert_eq!(
        rtp.payloads
            .iter()
            .map(|payload| payload.name.as_str())
            .collect::<Vec<_>>(),
        ["opus", "PCMU", "telephone-event"]
    );
    assert!(rtp.rtcp_mux);
    let transport = audio.transport.as_ref().unwrap();
    assert_eq!(transport.candidates.len(), 2);
    assert_eq!(transport.fingerprint.as_ref().unwrap().setup, "actpass");

    let sdp = jingle.to_sdp().expect("an SDP");
    for wanted in [
        "a=group:BUNDLE 0\r\n",
        "m=audio 9 UDP/TLS/RTP/SAVPF 111 0 126\r\n",
        "a=mid:0\r\n",
        "a=sendrecv\r\n",
        "a=rtcp-mux\r\n",
        "a=ice-ufrag:Hx9b\r\n",
        "a=ice-pwd:2c4k0Q8PCZEUvvBkqzyp8lSb\r\n",
        "a=fingerprint:sha-256 4C:DE:05:8E",
        "a=setup:actpass\r\n",
        "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level\r\n",
        "a=rtpmap:111 opus/48000/2\r\n",
        "a=fmtp:111 minptime=10;useinbandfec=1\r\n",
        "a=rtcp-fb:111 transport-cc\r\n",
        "a=rtpmap:0 PCMU/8000\r\n",
        "a=candidate:842163049 1 udp 2122260223 198.51.100.20 40312 typ host generation 0\r\n",
        "a=candidate:1162875081 1 udp 1686052607 203.0.113.7 40312 typ srflx raddr 198.51.100.20 rport 40312 generation 0\r\n",
    ] {
        assert!(sdp.contains(wanted), "no {wanted:?} in\n{sdp}");
    }
}

#[test]
fn an_sdp_answer_becomes_a_session_accept_and_back_the_same() {
    let answer = "v=0\r\no=- 123 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\n\
        a=fingerprint:sha-256 AA:BB:CC\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111 0\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\n\
        a=sendrecv\r\na=rtcp-mux\r\na=ice-ufrag:abcd\r\na=ice-pwd:0123456789abcdef012345\r\na=setup:active\r\n\
        a=rtpmap:111 opus/48000/2\r\na=fmtp:111 minptime=10;useinbandfec=1\r\na=rtpmap:0 PCMU/8000\r\n\
        a=ssrc:1234 cname:x\r\na=candidate:1 1 udp 2130706431 192.0.2.5 20000 typ host\r\n";
    let jingle = Jingle::from_sdp(answer, "session-accept", "sid-0001", "initiator").expect("a jingle");
    let audio = jingle.audio().unwrap();
    let transport = audio.transport.as_ref().unwrap();
    // the session-level fingerprint with the section's setup
    let fingerprint = transport.fingerprint.as_ref().unwrap();
    assert_eq!(
        (fingerprint.value.as_str(), fingerprint.setup.as_str()),
        ("AA:BB:CC", "active")
    );
    assert_eq!(transport.candidates[0].ip, "192.0.2.5");
    assert_eq!(audio.rtp.as_ref().unwrap().payloads.len(), 2);
    // through the element and back, the same session
    let element = jingle.build();
    assert_eq!(element.attr("action"), Some("session-accept"));
    assert!(element
        .get_child("content", NS)
        .unwrap()
        .get_child("transport", ICE_UDP)
        .is_some());
    assert_eq!(Jingle::parse(&element), jingle);
    let again = jingle.to_sdp().unwrap();
    assert!(
        again.contains("a=setup:active\r\n") && again.contains("a=rtpmap:111 opus/48000/2\r\n"),
        "{again}"
    );
}

#[test]
fn a_candidate_goes_to_sdp_and_back() {
    let line = "candidate:1162875081 1 udp 1686052607 203.0.113.7 40312 typ srflx raddr 198.51.100.20 rport 40312 generation 0";
    let candidate = Candidate::from_sdp(line, "c9").unwrap();
    assert_eq!(candidate.kind, "srflx");
    assert_eq!(candidate.rel_port, Some(40312));
    assert_eq!(candidate.to_sdp(), line);
    assert!(Candidate::from_sdp("candidate:1 1 udp", "x").is_none());
}

#[test]
fn a_call_is_proposed_and_proceeded_by_jingle_message_initiation() {
    let propose = Jmi::Propose {
        id: "call-1".to_string(),
        audio: true,
    }
    .message("m1", "+15550100002@moqui.local/moqui", "+15557778888@cheogram.com");
    assert_eq!(
        Jmi::of_message(&propose),
        Some(Jmi::Propose {
            id: "call-1".to_string(),
            audio: true
        })
    );
    assert!(propose.has_child("propose", JMI));
    let finish = Jmi::Finish {
        id: "call-1".to_string(),
        reason: Some("success".to_string()),
    }
    .message("m2", "a@x", "b@y");
    assert_eq!(
        Jmi::of_message(&finish),
        Some(Jmi::Finish {
            id: "call-1".to_string(),
            reason: Some("success".to_string())
        })
    );
    let plain: Element = "<message xmlns='jabber:client'><body>hi</body></message>"
        .parse()
        .unwrap();
    assert_eq!(Jmi::of_message(&plain), None);
}
