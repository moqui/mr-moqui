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

//! The voices of a place on the in-memory network: who hears whom, what an offer may be, and who is on a slot. Whatever a
//! test is of, each frame that reaches a page is checked against the slots the page was told ([`Net::take`]).

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::media::MediaData;

use crate::sfu::testnet::VoicePage;
use crate::sfu::Proto;
use crate::voices::{
    is_check, VoiceLine, VoiceState, Voices, VoicesError, VoicesEvent, VoicesKnown, VoicesOutput, VOICE_SLOTS,
};

const STEP: Duration = Duration::from_millis(5);
/// Samples of a 20 ms frame, and in a millisecond.
const FRAME: u64 = 960;
const MS: u64 = 48;

fn name(page: usize) -> Arc<str> {
    Arc::from(format!("v{page}"))
}

/// The id the pages know a page by.
fn id(page: usize) -> u32 {
    u32::try_from(page).unwrap() + 100
}

struct Net {
    start: Instant,
    now: Instant,
    addr: SocketAddr,
    voices: Voices,
    pages: Vec<VoicePage>,
    /// The pages' numbers in the state, and what each says next: its frames are `<page>:<number>`.
    state: VoiceState,
    spoken: Vec<u64>,
    /// What each page was told of its slots, how often, and which are lost.
    slots: Vec<[u32; VOICE_SLOTS]>,
    told: usize,
    /// The addresses of no page that something was sent to.
    elsewhere: HashSet<SocketAddr>,
    lost: HashSet<Arc<str>>,
    /// The last check of each page, and what the lines are known by.
    checks: Vec<Vec<u8>>,
    known: VoicesKnown,
}

impl Net {
    /// `count` pages that all hear and let each other, the ones of lower numbers nearer to each, connected.
    fn new(count: usize) -> Self {
        let now = Instant::now();
        let addr: SocketAddr = ([10, 0, 0, 1], 10_000).into();
        let mut net = Net {
            start: now,
            now,
            addr,
            voices: Voices::new(vec![addr]),
            pages: Vec::new(),
            state: VoiceState::default(),
            spoken: vec![0; count],
            slots: vec![[0; VOICE_SLOTS]; count],
            told: 0,
            elsewhere: HashSet::new(),
            lost: HashSet::new(),
            checks: vec![Vec::new(); count],
            known: VoicesKnown::default(),
        };
        let others = |page: usize| -> Vec<Arc<str>> { (0..count).filter(|other| *other != page).map(name).collect() };
        net.state.lines = (0..count)
            .map(|page| VoiceLine {
                line: name(page),
                id: id(page),
                speaks: true,
                hears: others(page),
                lets: others(page),
            })
            .collect();
        net.tell();
        for page in 0..count {
            let (made, pending, offer) = VoicePage::offer(now, u8::try_from(page).unwrap() + 2);
            let answer = net.voices.begin(now, &name(page), &offer).expect("an answer");
            net.pages.push(made);
            net.accept(page, pending, &answer);
        }
        net.pass(1_000);
        assert!(net.pages.iter().all(|page| page.connected), "all pages are connected");
        net
    }

    fn accept(&mut self, page: usize, pending: SdpPendingOffer, answer: &str) {
        let answer = SdpAnswer::from_sdp_string(answer).expect("an answer");
        let taken = self.pages[page].rtc.sdp_api().accept_answer(pending, answer);
        taken.expect("the page takes the answer");
    }

    /// Tell the state as it is now.
    fn tell(&mut self) {
        self.state.n += 1;
        assert!(self.voices.set(self.now, &self.state));
    }

    /// Turns for so many milliseconds, in which nobody speaks. The state is not told again.
    fn pass(&mut self, millis: u64) {
        for _ in 0..millis / 5 {
            self.now += STEP;
            self.exchange();
        }
    }

    /// For so many frames of 20 ms the pages `speakers` speak.
    fn speak(&mut self, speakers: &[usize], frames: u64) {
        for _ in 0..frames {
            for speaker in speakers {
                let n = self.spoken[*speaker];
                self.spoken[*speaker] += 1;
                let now = self.now;
                let clock = u64::try_from((now - self.start).as_millis()).unwrap() * MS;
                // each page's clock starts elsewhere, one just before the time stamp starts again at 0
                let base = u64::from(u32::MAX) - 30 * FRAME * (*speaker as u64 + 1);
                self.pages[*speaker].speak(now, base + clock, &format!("{speaker}:{n}"));
            }
            self.pass(20);
        }
    }

    /// Datagrams between the pages and the server until neither has any.
    fn exchange(&mut self) {
        let mut sent: Vec<(usize, Vec<u8>)> = Vec::new();
        for page in 0..self.pages.len() {
            let mut from = Vec::new();
            self.pages[page].turn(self.now, self.addr, None, &mut from);
            sent.extend(from.into_iter().map(|contents| (page, contents)));
        }
        loop {
            for (page, contents) in sent.drain(..) {
                let from = self.pages[page].addr;
                self.voices
                    .handle_receive(self.now, Proto::Udp, from, self.addr, &contents, true);
                if is_check(&contents) {
                    self.checks[page] = contents;
                }
            }
            self.voices.handle_timeout(self.now);
            if let Some(known) = self.voices.take_known() {
                self.known = known;
            }
            loop {
                match self.voices.poll_output() {
                    VoicesOutput::Timeout(_) => break,
                    VoicesOutput::Event(VoicesEvent::Connected { .. }) => {}
                    VoicesOutput::Event(VoicesEvent::Lost { line }) => {
                        self.lost.insert(line);
                    }
                    VoicesOutput::Event(VoicesEvent::Slots { line, slots }) => {
                        let page = (0..self.pages.len()).find(|page| name(*page) == line).unwrap();
                        self.slots[page] = slots;
                        self.told += 1;
                    }
                    VoicesOutput::Transmit(t) => self.take(t.destination, &t.contents, &mut sent),
                }
            }
            if sent.is_empty() {
                break;
            }
        }
    }

    /// A page takes a datagram. What it hears on a slot is of the one it was told of last.
    fn take(&mut self, to: SocketAddr, contents: &[u8], sent: &mut Vec<(usize, Vec<u8>)>) {
        // an address that a check was said to come from is nobody's
        let Some(at) = self.pages.iter().position(|page| page.addr == to) else {
            self.elsewhere.insert(to);
            return;
        };
        let page = &mut self.pages[at];
        let before = page.got.len();
        let mut back = Vec::new();
        page.turn(self.now, self.addr, Some(contents), &mut back);
        sent.extend(back.into_iter().map(|contents| (at, contents)));
        for (slot, data) in &page.got[before..] {
            assert_eq!(self.slots[at][*slot], id(speaker_of(data)), "slot {slot} of page {at}");
        }
    }

    /// Whom each page heard since the last look: (listener, speaker) with the number of frames.
    fn heard(&mut self) -> HashMap<(usize, usize), usize> {
        let mut heard = HashMap::new();
        for (listener, page) in self.pages.iter_mut().enumerate() {
            for (_, data) in page.got.drain(..) {
                *heard.entry((listener, speaker_of(&data))).or_default() += 1;
            }
        }
        heard
    }
}

fn text_of(data: &MediaData) -> String {
    String::from_utf8_lossy(&data.data).into_owned()
}

fn speaker_of(data: &MediaData) -> usize {
    text_of(data).split(':').next().unwrap().parse().unwrap()
}

/// The value of each media section's first line that starts with `name`.
fn of_each_section<'a>(sdp: &'a str, name: &str) -> Vec<Option<&'a str>> {
    sdp.split("\r\nm=")
        .skip(1)
        .map(|section| section.lines().find_map(|line| line.strip_prefix(name)))
        .collect()
}

/// The answer to a page's one offer has a line to send on for each it receives on, with a stream and an SSRC of its own
/// before anybody speaks, Opus alone, and keeps the page's names of the lines.
#[test]
fn the_answer_sends_on_each_line_the_page_receives_on() {
    let now = Instant::now();
    let mut voices = Voices::new(vec![([10, 0, 0, 1], 10_000).into()]);
    let line = VoiceLine {
        line: name(0),
        ..VoiceLine::default()
    };
    voices.set(
        now,
        &VoiceState {
            n: 1,
            lines: vec![line],
        },
    );
    let (page, _, offer) = VoicePage::offer(now, 2);
    let answer = voices.begin(now, &name(0), &offer).expect("an answer");
    let mids: Vec<String> = std::iter::once(&page.microphone)
        .chain(&page.slots)
        .map(ToString::to_string)
        .collect();
    let told = of_each_section(&answer, "a=mid:");
    assert_eq!(told, mids.iter().map(|mid| Some(mid.as_str())).collect::<Vec<_>>());
    assert_eq!(
        (
            answer.matches("a=recvonly").count(),
            answer.matches("a=sendonly").count()
        ),
        (1, VOICE_SLOTS)
    );
    assert!(!answer.contains("red/") && !answer.contains("m=video"), "{answer}");
    for name in ["a=msid:", "a=ssrc:"] {
        let values: HashSet<&str> = of_each_section(&answer, name)[1..]
            .iter()
            .map(|value| value.expect(name).split_whitespace().next().expect("a value"))
            .collect();
        assert_eq!(values.len(), VOICE_SLOTS, "{name}");
    }
}

/// A voice goes on only while its speaker's microphone is on, the listener hears the speaker and the speaker lets the
/// listener: without any one of them nothing comes.
#[test]
fn each_of_the_three_words_alone_lets_nothing_through() {
    let mut net = Net::new(2);
    let whole = net.state.lines.clone();
    let mut heard = |change: &dyn Fn(&mut [VoiceLine])| {
        net.state.lines.clone_from(&whole);
        change(&mut net.state.lines);
        net.tell();
        net.speak(&[0], 10);
        net.heard().get(&(1, 0)).copied().unwrap_or_default()
    };
    assert_eq!(heard(&|_| {}), 10);
    assert_eq!(heard(&|lines| lines[0].speaks = false), 0, "a microphone that is off");
    assert_eq!(heard(&|lines| lines[1].hears.clear()), 0, "who does not listen");
    assert_eq!(
        heard(&|lines| lines[0].lets.clear()),
        0,
        "whom the speaker is not told of"
    );
    // what the other direction says is nothing for this one
    assert_eq!(heard(&|lines| (lines[0].hears, lines[1].lets) = Default::default()), 10);
    assert_eq!(heard(&|lines| lines[1].speaks = false), 10);
}

/// Who goes from one space into another hears nothing of either, and is heard in neither, from the state in which they
/// belong to nobody until the one in which they are there. All talk all the time.
#[test]
fn not_one_packet_of_either_space_comes_between_two_states() {
    let mut net = Net::new(4);
    let space = |net: &mut Net, with: usize, alone: bool| {
        for (page, line) in net.state.lines.iter_mut().enumerate() {
            // page 0 stands with `with`; the other two, and who is left, hear nobody of these
            let other = match page {
                0 if !alone => Some(with),
                page if page == with && !alone => Some(0),
                _ => None,
            };
            let others: Vec<Arc<str>> = other.map(name).into_iter().collect();
            (line.speaks, line.hears, line.lets) = (!(alone && page == 0), others.clone(), others);
        }
        net.tell();
    };
    space(&mut net, 1, false);
    net.speak(&[0, 1, 2, 3], 20);
    assert_eq!(net.heard(), HashMap::from([((0, 1), 20), ((1, 0), 20)]));
    space(&mut net, 1, true);
    net.exchange();
    assert_eq!(net.slots[..2], [[0; VOICE_SLOTS]; 2]);
    net.speak(&[0, 1, 2, 3], 60);
    assert_eq!(net.heard(), HashMap::new());
    space(&mut net, 2, false);
    net.speak(&[0, 1, 2, 3], 20);
    assert_eq!(net.heard(), HashMap::from([((0, 2), 20), ((2, 0), 20)]));
}

/// Not told is no: without a state for three seconds nobody hears anybody, after ten all lines are closed. A state that is
/// older than the last is not taken, and a line that is not in it is closed.
#[test]
fn it_fails_closed() {
    let mut net = Net::new(2);
    net.tell();
    net.speak(&[0], 149);
    assert_eq!(net.heard(), HashMap::from([((1, 0), 149)]));
    net.speak(&[0], 40);
    let late = net.heard().get(&(1, 0)).copied().unwrap_or_default();
    assert!(late <= 1, "{late} came three seconds after the last state");
    net.tell();
    net.speak(&[0], 5);
    assert_eq!(net.heard(), HashMap::from([((1, 0), 5)]), "told again, it goes on");

    let mut old = net.state.clone();
    net.state.lines[0].speaks = false;
    net.tell();
    old.lines[0].speaks = true;
    assert!(!net.voices.set(net.now, &old));
    net.speak(&[0], 5);
    assert_eq!(net.heard(), HashMap::new());

    net.pass(8_000);
    assert!(net.lost.is_empty() && !net.voices.is_empty());
    net.pass(2_000);
    assert_eq!((net.lost.len(), net.voices.is_empty()), (2, true));

    let mut net = Net::new(2);
    let left = net.state.lines.pop().unwrap();
    net.tell();
    assert_eq!(net.voices.restart(&left.line, ""), Err(VoicesError::NotVoice));
    let (_, _, offer) = VoicePage::offer(net.now, 9);
    assert_eq!(net.voices.restart(&left.line, &offer), Err(VoicesError::Unknown));
    assert!(net.lost.is_empty(), "who told the state knows");
}

/// An offer is one line to send a voice on and eight to receive one. Anything else is refused before it is read further,
/// and a line begins once.
#[test]
fn an_offer_of_anything_but_voices_is_refused() {
    let now = Instant::now();
    let mut voices = Voices::new(vec![([10, 0, 0, 1], 10_000).into()]);
    let line = VoiceLine {
        line: name(0),
        ..VoiceLine::default()
    };
    voices.set(
        now,
        &VoiceState {
            n: 1,
            lines: vec![line],
        },
    );
    let (_, _, offer) = VoicePage::offer(now, 2);
    let last = offer.rfind("m=audio").unwrap();
    let ninth = offer[last..].to_string();
    let changed = |from: &str, to: &str| offer.replacen(from, to, 1);
    let session = changed("m=audio", "a=recvonly\r\nm=audio");
    for (wrong, code) in [
        (changed("m=audio", "m=video"), "notVoice"),
        (
            format!("{offer}m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:x\r\na=sendonly\r\n"),
            "notVoice",
        ),
        (
            format!("{offer}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:x\r\n"),
            "notVoice",
        ),
        (
            format!(
                "{}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:x\r\n",
                &offer[..last]
            ),
            "notVoice",
        ),
        (format!("{offer}{ninth}"), "notVoice"),
        (offer[..last].to_string(), "notVoice"),
        (changed("a=sendonly", "a=sendrecv"), "notVoice"),
        (changed("a=recvonly", "a=sendrecv"), "notVoice"),
        (changed("a=recvonly", "a=recvonly\r\na=sendonly"), "notVoice"),
        (changed("a=recvonly\r\n", ""), "notVoice"),
        (session, "notVoice"),
        (changed("a=recvonly", "a=recvonly\rm=video 9 X 1"), "badSdp"),
        (changed("a=mid:", "a=mid:1\r\na=mid:"), "badSdp"),
        (format!("{offer}a={}\r\n", "x".repeat(64 * 1024)), "tooLarge"),
        (String::new(), "notVoice"),
    ] {
        let refused = voices.begin(now, &name(0), &wrong).expect_err("it is refused");
        assert_eq!(refused.code(), code, "{wrong}");
    }
    assert_eq!(voices.begin(now, &name(7), &offer), Err(VoicesError::Unknown));
    assert_eq!(voices.candidate(&name(0), "candidate:1"), Err(VoicesError::Unknown));
    assert!(
        voices.begin(now, &name(0), &offer).is_ok(),
        "none of them was its first offer"
    );
    assert_eq!(voices.begin(now, &name(0), &offer), Err(VoicesError::Unknown));
    let (_, _, other) = VoicePage::offer(now, 3);
    assert_eq!(
        voices.restart(&name(0), &other),
        Err(VoicesError::NotVoice),
        "other lines"
    );
    assert_eq!(
        voices.candidate(&name(0), &"x".repeat(1_025)),
        Err(VoicesError::TooLarge)
    );
    assert_eq!(voices.candidate(&name(0), "nothing"), Err(VoicesError::BadSdp));
}

/// A frame that is longer than any voice is not passed on, nor is what a page sends beyond a voice's packets.
#[test]
fn what_is_no_voice_is_not_passed_on() {
    let mut net = Net::new(2);
    let now = net.now;
    for bytes in [400, 401] {
        let frame = format!("0:{}", "x".repeat(bytes - 2));
        net.pages[0].speak(now, 7 * FRAME * bytes as u64, &frame);
        net.pass(20);
    }
    assert_eq!(net.pages[1].got.len(), 1);
    assert_eq!(net.pages[1].got[0].1.data.len(), 400);
    net.heard();
    for n in 0..600_u64 {
        let now = net.now;
        net.pages[0].speak(now, 1_000_000 + n * FRAME, &format!("0:{n}"));
        net.exchange();
        if n % 5 == 4 {
            net.pass(5);
        }
    }
    let came = net.heard()[&(1, 0)];
    assert!((100..300).contains(&came), "{came} of 600 frames in 0.6 s");
}

/// An ICE restart goes on with the same lines and slots, and no word is lost.
#[test]
fn a_restart_keeps_the_voices() {
    let mut net = Net::new(2);
    net.speak(&[0], 10);
    let before = net.slots[1];
    let mut change = net.pages[1].rtc.sdp_api();
    change.ice_restart(true);
    let (offer, pending) = change.apply().unwrap();
    let answer = net.voices.restart(&name(1), &offer.to_sdp_string()).expect("an answer");
    net.accept(1, pending, &answer);
    net.speak(&[0], 50);
    assert_eq!((net.heard(), net.slots[1]), (HashMap::from([((1, 0), 60)]), before));
}

/// Of nine who talk the farthest is not heard. Who has a slot keeps it while they are quiet, until another needs it: then
/// who was silent longest gives way. Between two on one slot there are 200 ms of quiet, and none on one nobody had lately.
#[test]
fn the_nearest_who_talk_have_the_slots() {
    let mut net = Net::new(11);
    let (me, all): (usize, Vec<usize>) = (10, (0..10).collect());
    // only that page listens, and 9 is the nearest to it, 0 the farthest
    for line in &mut net.state.lines[..me] {
        line.hears.clear();
    }
    net.state.lines[me].hears.reverse();
    net.tell();
    // one who does not talk loud enough has none
    net.pages[4].level = -70;
    net.speak(&[4], 10);
    assert!(net.heard().is_empty());
    net.pages[4].level = -30;
    net.speak(&all[..9], 25);
    net.heard();
    let told = net.told;
    net.speak(&all[..9], 25);
    let heard = net.heard();
    assert_eq!((heard.len(), heard.get(&(me, 0))), (8, None), "{heard:?}");
    assert_eq!(net.told, told, "nor does the farthest take a slot from any of them");
    // nearer than all of them: the farthest who has one goes
    net.speak(&all, 25);
    let heard = net.heard();
    assert_eq!((heard.get(&(me, 1)), heard[&(me, 2)]), (Some(&1), 25));
    assert!(
        (14..=16).contains(&heard[&(me, 9)]),
        "200 ms of quiet of 500: {heard:?}"
    );
    assert!(!net.slots[me].contains(&id(0)) && !net.slots[me].contains(&id(1)));

    // 3 falls silent first, then all but 5; who talks now has the slot of 3, and all others keep theirs
    net.speak(&[2, 4, 5, 6, 7, 8, 9], 20);
    net.tell();
    net.speak(&[5], 60);
    let _ = net.heard();
    let before = net.slots[me];
    net.speak(&[0], 10);
    assert_eq!(
        net.heard()[&(me, 0)],
        10,
        "nobody was on it for a second, so it is not quiet first"
    );
    let changed: Vec<(u32, u32)> = before
        .into_iter()
        .zip(net.slots[me])
        .filter(|(was, is)| was != is)
        .collect();
    assert_eq!(changed, [(id(3), id(0))]);
    // who is quiet in their slot is heard still, and nothing more is told
    let told = net.told;
    net.pages[2].level = -90;
    net.speak(&[2], 10);
    assert_eq!((net.heard()[&(me, 2)], net.told), (10, told));
}

/// The receiver sees one stream on a slot, whoever is on it: no packet number is missing and the time stamps run on as the
/// clock did, over a change of speaker and a microphone that was off meanwhile.
#[test]
fn another_speaker_goes_on_where_the_last_one_stopped() {
    let mut net = Net::new(4);
    // more changes than there are slots, so that each has had two of the three
    for change in 0..20 {
        for (page, line) in net.state.lines.iter_mut().enumerate() {
            line.speaks = page == 1 + change % 3;
        }
        net.tell();
        net.speak(&[1, 2, 3], 10);
    }
    let on = |slot: usize| -> Vec<&MediaData> {
        let got = net.pages[0].got.iter().filter(|(at, _)| *at == slot);
        got.map(|(_, data)| data).collect()
    };
    let told: usize = (0..VOICE_SLOTS).map(|slot| on(slot).len()).sum();
    assert_eq!(
        told, 200,
        "nothing of who has the microphone off, and all of who has it on"
    );
    let speakers: HashSet<usize> = on(0).into_iter().map(speaker_of).collect();
    assert!(speakers.len() > 1);
    for slot in 0..VOICE_SLOTS {
        for pair in on(slot).windows(2) {
            assert_eq!(**pair[1].seq_range.start(), **pair[0].seq_range.end() + 1);
            let stamps = (pair[1].time.numer() - pair[0].time.numer()) / MS;
            let clock = u64::try_from((pair[1].network_time - pair[0].network_time).as_millis()).unwrap();
            assert_eq!(stamps, clock, "slot {slot}");
        }
    }
}

/// Whoever sends a check of their own line from another's address, or from one that is no line's to have, takes nothing of what
/// comes from there. Of all addresses a line was checked from a few are kept, and who goes on with that has no line any more.
#[test]
fn a_check_from_anothers_address_takes_nothing() {
    let mut net = Net::new(3);
    let from = |page: usize| -> SocketAddr { ([10, 0, 2, u8::try_from(page).unwrap() + 2], 5_000).into() };
    let check = |net: &mut Net, source: SocketAddr, is_free: bool| {
        let (now, to, check) = (net.now, net.addr, net.checks[2].clone());
        let taken = net.voices.handle_receive(now, Proto::Udp, source, to, &check, is_free);
        assert!(taken, "it is the line's own");
        net.exchange();
    };
    assert_eq!((net.known.addresses.len(), net.known.names.len()), (3, 3));
    for _ in 0..20 {
        check(&mut net, from(0), true);
        net.speak(&[0], 5);
    }
    assert_eq!(net.heard()[&(1, 0)], 100, "all of who has that address");
    // an address of a call
    let of_a_call: SocketAddr = "10.0.9.9:7".parse().unwrap();
    check(&mut net, of_a_call, false);
    assert!(!net.known.addresses.contains(&(Proto::Udp, of_a_call)));
    net.pass(500);
    assert!(
        !net.elsewhere.contains(&of_a_call),
        "nothing is sent to an address that is another's"
    );

    for port in 1..=300 {
        check(&mut net, ([10, 0, 9, 8], port).into(), true);
        net.pass(10);
    }
    assert_eq!(net.known.addresses.len(), 2 + 8, "of one line eight");
    assert!(net.lost.is_empty());
    // nobody checks from those any more
    for _ in 0..4 {
        net.tell();
        net.pass(8_000);
    }
    net.tell();
    assert_eq!(net.known.addresses.len(), 3, "those in use stay");
    let more = (1_000..1_300).take_while(|port| {
        check(&mut net, ([10, 0, 9, 8], *port).into(), true);
        net.pass(10);
        net.lost.is_empty()
    });
    assert!((100..299).contains(&more.count()));
    assert_eq!(net.lost, HashSet::from([name(2)]));
    assert_eq!((net.known.addresses.len(), net.known.names.len()), (2, 2));
}
