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

//! What the voices of a place stand on in str0m, on the in-memory network: a page offers one `sendonly` line for its
//! microphone and eight `recvonly` ones for the voices it is sent, the server answers, and it changes who speaks on a
//! line by itself. No side makes a second offer.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer};
use str0m::media::{Direction, Frequency, MediaData, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::sfu::testnet::{VoicePage, VOICE_SLOTS};

const STEP: Duration = Duration::from_millis(5);
/// Samples of a 20 ms frame, and in a millisecond.
const FRAME: u64 = 960;
const MS: u64 = 48;

/// What the server keeps of a line it sends on: the last time stamp sent and when, and what is added to the time stamps
/// of who is on it now.
#[derive(Default)]
struct Slot {
    speaker: Option<usize>,
    last: Option<(u64, Instant)>,
    offset: u64,
}

impl Slot {
    /// The time stamp on this line of `speaker`'s frame: another speaker's go on from the last one's, by the time that
    /// went by, as each page counts from a number of its own.
    fn time_of(&mut self, speaker: usize, time: u64, now: Instant) -> (u64, bool) {
        let is_new = self.speaker != Some(speaker);
        if is_new {
            if let Some((last, at)) = self.last {
                let gone = ((now - at).as_millis() as u64 * MS).max(FRAME);
                self.offset = last.wrapping_add(gone).wrapping_sub(time);
            }
            self.speaker = Some(speaker);
        }
        let time = time.wrapping_add(self.offset);
        self.last = Some((time, now));
        (time, is_new)
    }
}

/// The server's side of one page.
struct Line {
    rtc: Rtc,
    slots: Vec<(Mid, Slot)>,
    answer: String,
}

struct Place {
    now: Instant,
    addr: SocketAddr,
    pages: Vec<VoicePage>,
    lines: Vec<Line>,
    /// Who is sent to whom, and on which slot: (speaker, listener) to the slot.
    on: HashMap<(usize, usize), usize>,
}

impl Place {
    /// `count` pages, each connected by its first offer and the server's answer.
    fn new(count: usize) -> Self {
        let now = Instant::now();
        let addr: SocketAddr = ([10, 0, 0, 1], 10_000).into();
        let mut place = Place {
            now,
            addr,
            pages: Vec::new(),
            lines: Vec::new(),
            on: HashMap::new(),
        };
        for n in 0..count {
            let (mut page, pending, offer) = VoicePage::offer(now, n as u8 + 2);
            let mut rtc = Rtc::builder()
                .set_ice_lite(true)
                .clear_codecs()
                .enable_opus(true, false)
                .build(now);
            rtc.add_local_candidate(Candidate::host(addr, "udp").expect("a test address"));
            let offer = SdpOffer::from_sdp_string(&offer).expect("an offer");
            let answer = rtc.sdp_api().accept_offer(offer).expect("the server answers");
            let answer = answer.to_sdp_string();
            page.rtc
                .sdp_api()
                .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).expect("an answer"))
                .expect("the page takes the answer");
            place.lines.push(Line {
                rtc,
                slots: page.slots.iter().map(|mid| (*mid, Slot::default())).collect(),
                answer,
            });
            place.pages.push(page);
        }
        for _ in 0..200 {
            place.turn();
        }
        assert!(place.pages.iter().all(|p| p.connected), "all pages are connected");
        place
    }

    /// One step of the time, with everything that is sent in it delivered.
    fn turn(&mut self) {
        self.now += STEP;
        for page in 0..self.pages.len() {
            self.exchange(page, None);
        }
    }

    /// Datagrams between `page` and the server until neither has any; a voice is passed on as it comes.
    fn exchange(&mut self, page: usize, from_server: Option<Vec<u8>>) {
        let mut sent = Vec::new();
        self.pages[page].turn(self.now, self.addr, from_server.as_deref(), &mut sent);
        let mut heard = Vec::new();
        let mut back = Vec::new();
        for contents in sent.iter().map(Some).chain([None]) {
            let line = &mut self.lines[page];
            if let Some(contents) = contents {
                let receive = Receive {
                    proto: Protocol::Udp,
                    source: self.pages[page].addr,
                    destination: self.addr,
                    contents: contents.as_slice().try_into().expect("a datagram"),
                };
                line.rtc
                    .handle_input(Input::Receive(self.now, receive))
                    .expect("it is taken");
            }
            line.poll(self.now, &mut heard, &mut back);
        }
        for contents in back {
            self.exchange(page, Some(contents));
        }
        for data in heard {
            self.pass_on(page, &data);
        }
    }

    fn pass_on(&mut self, speaker: usize, data: &MediaData) {
        for listener in 0..self.pages.len() {
            let Some(slot) = self.on.get(&(speaker, listener)).copied() else {
                continue;
            };
            let line = &mut self.lines[listener];
            let (mid, slot) = &mut line.slots[slot];
            let (time, is_new) = slot.time_of(speaker, data.time.numer(), self.now);
            let writer = line
                .rtc
                .writer(*mid)
                .expect("a line the page receives on is one to send on");
            let pt = writer.match_params(data.params).expect("Opus");
            writer
                .audio_level(data.ext_vals.audio_level.expect("the level is passed on"), true)
                .start_of_talkspurt(is_new)
                .write(
                    pt,
                    self.now,
                    MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ),
                    data.data.clone(),
                )
                .expect("the voice is passed on");
            let (mut heard, mut back) = (Vec::new(), Vec::new());
            line.poll(self.now, &mut heard, &mut back);
            for contents in back {
                self.exchange(listener, Some(contents));
            }
        }
    }
}

impl Line {
    fn poll(&mut self, now: Instant, heard: &mut Vec<MediaData>, sent: &mut Vec<Vec<u8>>) {
        self.rtc.handle_input(Input::Timeout(now)).expect("time goes on");
        loop {
            match self.rtc.poll_output().expect("the line goes on") {
                Output::Timeout(_) => break,
                Output::Transmit(t) => sent.push(t.contents.into()),
                Output::Event(Event::MediaData(data)) => heard.push(data),
                Output::Event(_) => {}
            }
        }
    }
}

/// The value of each media section's first line that starts with `name`.
fn of_each_section<'a>(sdp: &'a str, name: &str) -> Vec<Option<&'a str>> {
    sdp.split("\r\nm=")
        .skip(1)
        .map(|section| section.lines().find_map(|line| line.strip_prefix(name)))
        .collect()
}

#[test]
fn the_answer_sends_on_each_line_the_page_receives_on() {
    let mut place = Place::new(1);
    let answer = place.lines[0].answer.clone();
    let microphone = place.pages[0].microphone;
    let slots = place.pages[0].slots.clone();
    let mids = of_each_section(&answer, "a=mid:");
    let expected: Vec<String> = std::iter::once(&microphone).chain(&slots).map(Mid::to_string).collect();
    assert_eq!(mids, expected.iter().map(|m| Some(m.as_str())).collect::<Vec<_>>());
    let rtc = &mut place.lines[0].rtc;
    assert_eq!(rtc.media(microphone).map(|m| m.direction()), Some(Direction::RecvOnly));
    for mid in &slots {
        assert_eq!(rtc.media(*mid).map(|m| m.direction()), Some(Direction::SendOnly));
    }
    // each line has a stream and an SSRC of its own, told in the answer, before anybody is on it
    for name in ["a=msid:", "a=ssrc:"] {
        let values: HashSet<&str> = of_each_section(&answer, name)[1..]
            .iter()
            .map(|value| value.expect(name).split_whitespace().next().expect("a value"))
            .collect();
        assert_eq!(values.len(), VOICE_SLOTS, "{name}");
    }
}

#[test]
fn another_speaker_goes_on_where_the_last_one_stopped() {
    let mut place = Place::new(4);
    let (listener, first, second, beside) = (0, 1, 2, 3);
    // the pages count from numbers of their own, one of them just before the time stamp starts again at 0
    let bases = [0, 4_000_000_000, 7_000, u64::from(u32::MAX) - 30 * FRAME];
    place.on.insert((beside, listener), 5);
    for n in 0..150u64 {
        // the first for a second, 200 ms of quiet, then the second on the same line
        match n {
            0 => place.on.insert((first, listener), 2),
            50 => place.on.remove(&(first, listener)),
            60 => place.on.insert((second, listener), 2),
            _ => None,
        };
        let now = place.now;
        for speaker in [first, second, beside] {
            place.pages[speaker].speak(now, bases[speaker] + n * FRAME, &format!("{speaker}:{n}"));
        }
        for _ in 0..4 {
            place.turn();
        }
    }
    for _ in 0..40 {
        place.turn();
    }
    let on = |slot: usize| -> Vec<&MediaData> {
        let got = &place.pages[listener].got;
        got.iter().filter(|(at, _)| *at == slot).map(|(_, data)| data).collect()
    };
    let frames = |slot: usize| -> Vec<String> {
        let data = on(slot);
        data.iter()
            .map(|d| String::from_utf8_lossy(&d.data).into_owned())
            .collect()
    };
    let said = |speaker: usize, n: std::ops::Range<u64>| n.map(move |n| format!("{speaker}:{n}"));
    assert_eq!(
        frames(2),
        said(first, 0..50).chain(said(second, 60..150)).collect::<Vec<_>>()
    );
    assert_eq!(frames(5), said(beside, 0..150).collect::<Vec<_>>());
    assert_eq!(
        place.pages[listener].got.len(),
        140 + 150,
        "nothing comes on another line"
    );

    for slot in [2, 5] {
        for pair in on(slot).windows(2) {
            // the receiver sees one stream: no number is missing and the time runs on as the clock did
            assert_eq!(**pair[1].seq_range.start(), **pair[0].seq_range.end() + 1);
            let stamps = (pair[1].time.numer() - pair[0].time.numer()) / MS;
            let clock = (pair[1].network_time - pair[0].network_time).as_millis() as u64;
            assert_eq!(stamps, clock, "slot {slot}");
        }
    }
    let starts: Vec<usize> = on(2)
        .iter()
        .enumerate()
        .filter(|(_, d)| d.audio_start_of_talk_spurt)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(starts, [0, 50], "each speaker's first frame is marked");
}
