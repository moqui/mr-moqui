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

//! The thread of the voices with pages on real sockets of this machine: from the first line to the last, and over a failure.

use std::net::UdpSocket;

use str0m::change::SdpAnswer;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use super::*;
use moqui_rtc::VoiceLine;

/// A page: its socket and connection, its microphone's line, and how many frames it heard.
struct Page {
    socket: UdpSocket,
    rtc: Rtc,
    microphone: Mid,
    is_up: bool,
    heard: usize,
}

struct World {
    voices: Arc<PlaceVoices>,
    /// The driver's end of the socket.
    socket: UdpSocket,
    told: std::sync::mpsc::Receiver<Told>,
    seen: Vec<Told>,
    state: State,
}

fn line(n: usize) -> Arc<str> {
    Arc::from(format!("line-{n}"))
}

impl World {
    fn new() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let tell: Tell = Box::new(move |one| tell.send(one).is_ok());
        let public = socket.local_addr().unwrap();
        let voices = PlaceVoices::new(socket.try_clone().unwrap(), public, tell, Arc::default());
        Self {
            voices: Arc::new(voices),
            socket,
            told,
            seen: Vec::new(),
            state: State::default(),
        }
    }

    /// These lines all hear and let each other.
    fn set(&mut self, lines: &[usize]) {
        self.state.voices.n += 1;
        self.state.sockets = lines.iter().map(|n| (line(*n), *n as u64)).collect();
        let others = |n: usize| -> Vec<_> { lines.iter().filter(|other| **other != n).map(|n| line(*n)).collect() };
        let of = |n: &usize| VoiceLine {
            line: line(*n),
            id: u32::try_from(*n).unwrap(),
            speaks: true,
            hears: others(*n),
            lets: others(*n),
        };
        self.state.voices.lines = lines.iter().map(of).collect();
        self.voices.set(self.state.clone());
    }

    /// Wait for something the thread says.
    fn wait_told(&mut self, what: &str, is_it: impl Fn(&Told) -> bool) -> Told {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Some(at) = self.seen.iter().position(&is_it) {
                return self.seen.remove(at);
            }
            self.seen.extend(self.told.recv_timeout(Duration::from_millis(20)));
        }
        panic!("{what} was not told: {:?}", self.seen);
    }

    fn page(&mut self, n: usize) -> Page {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .build(Instant::now());
        rtc.add_local_candidate(Candidate::host(socket.local_addr().unwrap(), "udp").unwrap());
        let mut change = rtc.sdp_api();
        let microphone = change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
        for _ in 0..8 {
            change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
        }
        let (offer, pending) = change.apply().expect("an offer");
        self.voices
            .frame(&line(n), Frame::Begin(offer.to_sdp_string()))
            .expect("it is taken");
        let answer = self.wait_told(
            "an answer",
            |told| matches!(told, Told::Page { socket, frame } if *socket == n as u64 && frame["answer"].is_string()),
        );
        let Told::Page { frame, .. } = answer else {
            unreachable!()
        };
        let answer = SdpAnswer::from_sdp_string(frame["answer"].as_str().unwrap()).unwrap();
        rtc.sdp_api().accept_answer(pending, answer).unwrap();
        Page {
            socket,
            rtc,
            microphone,
            is_up: false,
            heard: 0,
        }
    }

    /// The pages and the driver run until `done`, five seconds at most; each page that is up speaks.
    fn run(&mut self, pages: &mut [Page], done: impl Fn(&[Page]) -> bool) {
        let (start, mut buf) = (Instant::now(), vec![0; 2_000]);
        let mut frames = 0;
        while !done(pages) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "it took too long: {:?}",
                self.seen
            );
            while let Ok((n, from)) = self.socket.recv_from(&mut buf) {
                self.voices.datagram(from, true, &buf[..n]);
            }
            let speak = start.elapsed().as_millis() / 20 >= frames;
            frames += u128::from(speak);
            for page in pages.iter_mut() {
                if speak && page.is_up {
                    page.speak(u64::try_from(frames).unwrap() * 960);
                }
                page.turn(self.voices.public, &mut buf);
            }
            self.seen.extend(self.told.try_iter());
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Page {
    fn speak(&mut self, time: u64) {
        let writer = self.rtc.writer(self.microphone).unwrap();
        let pt = writer.payload_params().next().unwrap().pt();
        let time = MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ);
        let writer = writer.audio_level(-20, true);
        writer.write(pt, Instant::now(), time, vec![1, 2, 3]).unwrap();
    }

    fn turn(&mut self, server: SocketAddr, buf: &mut [u8]) {
        while let Ok((n, source)) = self.socket.recv_from(buf) {
            let destination = self.socket.local_addr().unwrap();
            let Ok(contents) = buf[..n].try_into() else { continue };
            let received = Receive {
                proto: Protocol::Udp,
                source,
                destination,
                contents,
            };
            self.rtc.handle_input(Input::Receive(Instant::now(), received)).unwrap();
        }
        self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(_) => return,
                Output::Transmit(sent) if sent.destination == server => {
                    let _ = self.socket.send_to(&sent.contents, server);
                }
                Output::Event(Event::Connected) => self.is_up = true,
                Output::Event(Event::MediaData(_)) => self.heard += 1,
                _ => {}
            }
        }
    }
}

fn is_line(told: &Told, n: usize, up: bool) -> bool {
    matches!(told, Told::Line { line: of, is_up } if *of == line(n) && *is_up == up)
}

/// Two pages hear each other over the thread; one that fails tells the pages that their lines are lost, takes no datagram of
/// theirs for its own any more, and serves the lines that come after it. It ends with the last line, begins again with the
/// next, and a stop closes what there is.
#[test]
fn a_failure_ends_the_lines_and_not_the_thread() {
    let mut world = World::new();
    assert_eq!(
        world.voices.frame(&line(1), Frame::Begin(String::new())),
        Err("unknown")
    );
    world.set(&[1, 2]);
    let mut pages = [world.page(1), world.page(2)];
    world.run(&mut pages, |pages| pages.iter().all(|page| page.heard > 5));
    for n in [1, 2] {
        world.wait_told("a line that is up", |told| is_line(told, n, true));
        world.wait_told("its slots", |told| {
            matches!(told, Told::Page { socket, frame } if *socket == n as u64
                && frame["slots"] == json!([3 - n, 0, 0, 0, 0, 0, 0, 0]))
        });
    }
    let from = pages[0].socket.local_addr().unwrap();
    assert!(world.voices.knows(Proto::Udp, from, &[0x80]));
    assert!(
        !world.voices.knows(Proto::Udp, from, &[0, 1]),
        "a check that names no line"
    );

    world.voices.frame(&line(1), Frame::Panic).unwrap();
    for n in [1, 2] {
        world.wait_told("a line that is lost", |told| is_line(told, n, false));
    }
    assert!(!world.voices.knows(Proto::Udp, from, &[0x80]));
    world.set(&[3, 4]);
    let mut pages = [world.page(3), world.page(4)];
    world.run(&mut pages, |pages| pages.iter().all(|page| page.heard > 5));

    // the address of a line that ended is another's from then on
    let from = [0, 1].map(|n: usize| pages[n].socket.local_addr().unwrap());
    let knows = |world: &World| from.map(|from| world.voices.knows(Proto::Udp, from, &[0x80]));
    assert_eq!(knows(&world), [true, true]);
    world.set(&[3]);
    let until = Instant::now() + Duration::from_secs(5);
    while knows(&world)[1] && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(knows(&world), [true, false]);

    world.set(&[]);
    let until = Instant::now() + Duration::from_secs(5);
    while world.voices.runs.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        world.voices.frame(&line(3), Frame::Begin(String::new())),
        Err("unknown")
    );
    world.set(&[5]);
    let _page = world.page(5);
    world.voices.stop();
    world.wait_told("a line that is lost", |told| is_line(told, 5, false));
    world.set(&[6]);
    assert_eq!(
        world.voices.frame(&line(6), Frame::Begin(String::new())),
        Err("unknown"),
        "it is over"
    );
    // whoever holds it still, as a stopped node does for a moment, does not hold the calls' port
    assert!(lock(&world.voices.socket).is_none());
}

/// The newest state is never refused and an older one never taken; of the pages' frames so many wait and no more.
#[test]
fn a_page_that_says_too_much_is_refused_and_no_state_is() {
    let world = World::new();
    lock(&world.voices.queue).runs = true;
    for _ in 0..FRAMES {
        assert_eq!(world.voices.frame(&line(1), Frame::Candidate(String::new())), Ok(()));
    }
    assert_eq!(
        world.voices.frame(&line(1), Frame::Candidate(String::new())),
        Err("rate")
    );
    for (n, held) in [(5, 5), (7, 7), (6, 7)] {
        let mut state = State::default();
        state.voices.n = n;
        world.voices.set(state);
        assert_eq!(lock(&world.voices.queue).state.as_ref().unwrap().voices.n, held);
    }
}

/// A voice that waited too long is dropped, and what a connection stands on is not. A page that cannot be told whose voice it
/// plays has no line any more.
#[test]
fn who_is_late_or_cannot_be_told_is_let_go() {
    let world = World::new();
    let mut turns = Turns::new(world.voices.public);
    let (from, now) = (SocketAddr::from(([127, 0, 0, 1], 9)), Instant::now());
    let ago = |millis| now.checked_sub(Duration::from_millis(millis)).unwrap();
    for (first, at, dropped) in [(0x80, now, 0), (22, ago(500), 0), (0x80, ago(500), 1)] {
        let datagram = Datagram::Udp(from, true, vec![first; 60]);
        world.voices.take(&mut turns, datagram, at);
        assert_eq!(world.voices.counts_for_test().1, dropped, "{first}");
    }

    let mut world = World::new();
    let (tell, told) = std::sync::mpsc::channel();
    let tell: Tell = Box::new(move |one| {
        let takes = !matches!(&one, Told::Page { frame, .. } if frame["slots"].is_array());
        let _ = tell.send(one);
        takes
    });
    let socket = world.socket.try_clone().unwrap();
    world.voices = Arc::new(PlaceVoices::new(socket, world.voices.public, tell, Arc::default()));
    world.told = told;
    world.set(&[1, 2]);
    let mut pages = [world.page(1), world.page(2)];
    let until = Instant::now() + Duration::from_secs(5);
    while !world
        .seen
        .iter()
        .any(|told| matches!(told, Told::Line { is_up: false, .. }))
    {
        assert!(Instant::now() < until, "{:?}", world.seen);
        let start = Instant::now();
        world.run(&mut pages, |_| start.elapsed() > Duration::from_millis(50));
    }
    world.voices.stop();
}
