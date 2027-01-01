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

use std::net::TcpListener;
use std::sync::mpsc::sync_channel;

use moqui_rtc::{Sfu, SfuConfig};

use super::super::media::Media;
use super::super::transport::{pair, WsTransport};
use super::*;

#[test]
fn endpoint_needs_a_ws_url_from_the_settings() {
    let none = |_: &str| String::new();
    assert_eq!(endpoint(&none), Err("notConfigured"));
    let https = |name: &str| {
        if name == "calls/agent@url" {
            "https://x/bridge".to_string()
        } else {
            String::new()
        }
    };
    assert_eq!(endpoint(&https), Err("badUrl"));
    let plain = |name: &str| match name {
        "calls/agent@url" => " ws://127.0.0.1:8096/bridge ".to_string(),
        "calls/agent@token" => "abc".to_string(),
        _ => String::new(),
    };
    assert_eq!(
        endpoint(&plain),
        Ok(("ws://127.0.0.1:8096/bridge".to_string(), Some("Bearer abc".to_string())))
    );
}

#[test]
fn endpoint_reads_the_token_file() {
    let dir = std::env::temp_dir().join(format!("moqui-agent-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("token");
    std::fs::write(&file, "secret\n").unwrap();
    let path = file.to_string_lossy().to_string();
    let settings = move |name: &str| match name {
        "calls/agent@url" => "ws://127.0.0.1:1/bridge".to_string(),
        "calls/agent@token-file" => path.clone(),
        _ => String::new(),
    };
    assert_eq!(endpoint(&settings).unwrap().1.as_deref(), Some("Bearer secret"));
    let missing = |name: &str| match name {
        "calls/agent@url" => "ws://127.0.0.1:1/bridge".to_string(),
        "calls/agent@token-file" => "/nonexistent/moqui-agent-token".to_string(),
        _ => String::new(),
    };
    assert_eq!(endpoint(&missing), Err("tokenUnreadable"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pcm_messages_round_trip_with_the_leg_byte() {
    let pcm = [0i16, 1, -1, i16::MAX, i16::MIN];
    let bytes = pcm_message(&pcm);
    assert_eq!(bytes[0], 0);
    assert_eq!(bytes.len(), 1 + pcm.len() * 2);
    assert_eq!(message_pcm(&bytes), pcm);
    assert!(message_pcm(&[]).is_empty());
}

#[test]
fn a_clear_moves_the_worker_clock_to_what_was_played() {
    let mut clock = Clock {
        received: 100,
        pushed: 100,
        shift: 0,
    };
    assert_eq!(clock.played_ms(500.0), 500.0);
    // 40 frames held here and in the source are dropped: the worker's next frame (100) plays as frame 60
    clock.cleared(60);
    assert_eq!(clock.pushed, 60);
    assert_eq!(clock.shift, -40);
    assert_eq!(clock.played_ms(2000.0), 1200.0);
}

/// A say's text is its leg's caption when its first audio plays on the leg's played clock; one cleared before it
/// plays has none (plans/archive/Machine-Learning.md §2.8).
#[test]
fn a_says_text_is_its_caption_when_its_audio_plays() {
    let mut lines = SaidLines::default();
    let mut clock = Clock::default();
    lines.sent(&json!({"type": "say", "id": "s1", "text": " It is ten. "}));
    lines.sent(&json!({"type": "say", "id": 2, "text": "Your stand-up is at noon."}));
    lines.sent(&json!({"type": "clear"}));
    lines.event(&json!({"type": "say.first_audio", "id": "s1", "from_ms": 100}), &clock);
    assert!(lines.due(4).is_empty(), "not yet played");
    assert_eq!(lines.due(5), vec!["It is ten.".to_string()]);
    assert!(lines.due(50).is_empty(), "said once");
    // the second plays from 400 ms on the worker's clock; two frames held here are dropped first, so later
    clock.shift = 2;
    lines.event(&json!({"type": "say.first_audio", "id": 2, "from_ms": 400}), &clock);
    assert!(lines.due(21).is_empty());
    assert_eq!(lines.due(22), vec!["Your stand-up is at noon.".to_string()]);
    // a say cleared before its audio plays is not said
    lines.sent(&json!({"type": "say", "id": "s3", "text": "Never heard."}));
    lines.event(&json!({"type": "say.first_audio", "id": "s3", "from_ms": 1000}), &clock);
    lines.cleared(30);
    assert!(lines.due(1_000).is_empty());
    // a say that ends with no audio lets its text go
    lines.sent(&json!({"type": "say", "id": "s4", "text": "Failed."}));
    lines.event(&json!({"type": "say.error", "id": "s4"}), &clock);
    lines.event(&json!({"type": "say.first_audio", "id": "s4", "from_ms": 0}), &clock);
    assert!(lines.due(1_000).is_empty());
}

#[test]
fn mouth_shapes_move_to_the_played_clock() {
    let clock = Clock {
        received: 10,
        pushed: 12,
        shift: 2,
    };
    let mut event = json!({"type": "say.visemes", "from_ms": 100.0, "cues": [[100.0, "A"], [180.5, "B"]]});
    to_played(&mut event, &clock);
    assert_eq!(event["from_ms"], json!(140.0));
    assert_eq!(event["cues"], json!([[140.0, "A"], [220.5, "B"]]));
}

#[test]
fn endpoint_takes_the_built_in_worker_with_no_token() {
    let local = |name: &str| match name {
        "calls/agent@url" => "local:?hear=barge".to_string(),
        "calls/agent@token-file" => "/nonexistent/moqui-agent-token".to_string(),
        _ => String::new(),
    };
    assert_eq!(endpoint(&local), Ok(("local:?hear=barge".to_string(), None)));
}

// ---------- the bridge's loop over each transport ----------

/// A stand-in for the driver thread: the real `Media` on a bare SFU, turning every 2 ms; the frames for the room's legs
/// go to the room's own listener in `listeners`, else to `rooms`.
fn fake_driver(commands: Receiver<Command>, rooms: Sender<Json>, listeners: RoomListeners) {
    let mut sfu = Sfu::new(SfuConfig::default());
    let mut media = Media::default();
    loop {
        match commands.recv_timeout(Duration::from_millis(2)) {
            Ok(Command::Media(command)) => media.command(&mut sfu, Instant::now(), command),
            Ok(Command::ToRoom { room, frame, .. }) => {
                let _ = lock(&listeners).get(&room).unwrap_or(&rooms).send(frame);
            }
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
        media.turn(&mut sfu, Instant::now());
    }
}

/// Where the frames of the rooms with a listener of their own go, by room.
type RoomListeners = Arc<Mutex<std::collections::HashMap<String, Sender<Json>>>>;

/// A media node for one test: the frames sent to the rooms' legs, and the driver to stop.
struct FakeMedia {
    rooms: Receiver<Json>,
    listeners: RoomListeners,
    driver: Option<std::thread::JoinHandle<()>>,
}

impl FakeMedia {
    fn start() -> FakeMedia {
        let (tx, rx) = sync_channel(1_024);
        *lock(super::super::media()) = Some((super::super::next_generation(), tx));
        let (rooms_tx, rooms) = mpsc::channel();
        let listeners = RoomListeners::default();
        let each = Arc::clone(&listeners);
        let driver = std::thread::spawn(move || fake_driver(rx, rooms_tx, each));
        FakeMedia {
            rooms,
            listeners,
            driver: Some(driver),
        }
    }

    /// The frames of `room` alone, apart from [`FakeMedia::rooms`], for a test with several.
    #[cfg(feature = "ml")]
    fn listen(&self, room: &str) -> Receiver<Json> {
        let (tx, frames) = mpsc::channel();
        lock(&self.listeners).insert(room.to_string(), tx);
        frames
    }

    /// The room frames until one `matches` (panics after `wait`).
    fn room_frame(&self, wait: Duration, matches: impl Fn(&Json) -> bool) -> Json {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.rooms.recv_timeout(left) {
                Ok(frame) if matches(&frame) => return frame,
                Ok(_) => {}
                Err(_) => panic!("no such room frame in time"),
            }
        }
    }
}

impl Drop for FakeMedia {
    fn drop(&mut self) {
        let _ = lock(super::super::media())
            .take()
            .map(|(_, tx)| tx.send(Command::Stop).is_ok());
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
    }
}

/// A worker that answers like a real one: `session.ready` to `session.start`; to `say`, ten frames of a tone then
/// `say.first_audio`, `say.visemes` and `say.done`; `clear` back to `clear`. Out: the types of the JSON it got, and the
/// count of the bridge's audio frames.
fn fake_worker(mut transport: Box<dyn Transport>) -> (Vec<String>, usize) {
    let mut got = Vec::new();
    let mut frames = 0;
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        match transport.try_recv() {
            Received::Msg(Msg::Binary(bytes)) => {
                assert_eq!(bytes.len(), 1 + 320 * 2, "20 ms at 16 kHz");
                frames += 1;
            }
            Received::Msg(Msg::Text(text)) => {
                let message: Json = serde_json::from_str(&text).expect("JSON");
                let kind = message["type"].as_str().unwrap_or_default().to_string();
                let send = |transport: &mut Box<dyn Transport>, event: Json| {
                    transport.send(Msg::Text(event.to_string())).expect("sent");
                };
                match kind.as_str() {
                    "session.start" => {
                        assert_eq!(
                            (&message["in_rate"], &message["out_rate"]),
                            (&json!(16_000), &json!(24_000))
                        );
                        send(&mut transport, json!({"type": "session.ready"}));
                    }
                    "say" => {
                        for n in 0..10 {
                            let frame: Vec<i16> = (0..480)
                                .map(|at| (8_000.0 * ((n * 480 + at) as f32 * 0.06).sin()) as i16)
                                .collect();
                            transport.send(Msg::Binary(pcm_message(&frame))).expect("sent");
                        }
                        let id = message["id"].clone();
                        send(
                            &mut transport,
                            json!({"type": "say.first_audio", "id": id, "from_ms": 0}),
                        );
                        send(
                            &mut transport,
                            json!({"type": "say.visemes", "id": id, "from_ms": 0, "cues": [[0, "D"], [100, "C"]]}),
                        );
                        send(
                            &mut transport,
                            json!({"type": "say.done", "id": id, "interrupted": false}),
                        );
                    }
                    "clear" => send(&mut transport, json!({"type": "clear"})),
                    _ => {}
                }
                got.push(kind);
            }
            Received::Empty => std::thread::sleep(Duration::from_millis(2)),
            Received::Closed => break,
        }
        let _ = transport.flush();
    }
    (got, frames)
}

/// The event service's events, waiting up to `wait` for one of `kind`.
fn sink_event(events: &Receiver<Json>, kind: &str, wait: Duration) -> Json {
    let until = Instant::now() + wait;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(event) if event["type"] == kind => return event,
            Ok(_) => {}
            Err(_) => panic!("no {kind} event in time"),
        }
    }
}

/// Runs the bridge's loop on `transport` in room `room` for leg `AG` in its own thread: its commands, the event
/// service's events, and the loop's end reason.
fn run_bridge(
    room: &'static str,
    transport: Box<dyn Transport>,
) -> (Sender<AgentCommand>, Receiver<Json>, std::thread::JoinHandle<String>) {
    let (commands, inbox) = mpsc::channel();
    let (queue, events) = sync_channel(EVENT_QUEUE);
    let runner = std::thread::spawn(move || {
        let options = StartOptions {
            call: "CS1".to_string(),
            leg: "AG".to_string(),
            ..StartOptions::default()
        };
        let mut agent = Agent::attach(room, &options, transport).expect("the agent attached");
        let sink = EventSink { queue: Some(queue) };
        agent.run(&inbox, room, &sink)
    });
    (commands, events, runner)
}

/// The bridge's loop against the fake worker on `bridge` (its other end `worker`): a say's audio plays into the room,
/// its events reach the event service, its visemes every leg, the clock runs, and a stop ends the session.
fn the_bridge_drives_a_worker(
    room: &'static str,
    bridge: Box<dyn Transport>,
    worker: std::thread::JoinHandle<(Vec<String>, usize)>,
) {
    let media = FakeMedia::start();
    let (commands, events, runner) = run_bridge(room, bridge);
    sink_event(&events, "session.ready", Duration::from_secs(5));
    commands
        .send(AgentCommand::Send(
            json!({"type": "say", "id": "s1", "text": "Hi."}).to_string(),
        ))
        .expect("sent");
    assert_eq!(
        sink_event(&events, "say.first_audio", Duration::from_secs(5))["id"],
        "s1"
    );
    assert_eq!(sink_event(&events, "say.done", Duration::from_secs(5))["id"], "s1");
    let visemes = media.room_frame(Duration::from_secs(5), |frame| frame["event"]["type"] == "say.visemes");
    assert_eq!(visemes["rtc"], "agent");
    assert_eq!(visemes["leg"], "AG");
    assert_eq!(visemes["event"]["cues"], json!([[0.0, "D"], [100.0, "C"]]));
    // ten frames played in real time, then the clock says the agent stopped
    let played = media.room_frame(Duration::from_secs(5), |frame| {
        frame["clock"]["queuedMs"] == 0 && frame["clock"]["playedMs"].as_u64().is_some_and(|ms| ms >= 200)
    });
    assert_eq!(played["leg"], "AG");
    commands
        .send(AgentCommand::Send(json!({"type": "clear"}).to_string()))
        .expect("sent");
    media.room_frame(Duration::from_secs(5), |frame| frame["event"]["type"] == "clear");
    commands.send(AgentCommand::Stop).expect("sent");
    assert_eq!(runner.join().expect("the bridge ended"), "stopped");
    let (got, frames) = worker.join().expect("the worker ended");
    assert_eq!(got, ["session.start", "say", "clear", "session.end"]);
    assert!(frames >= 5, "the room's audio went to the worker every 20 ms: {frames}");
}

#[test]
fn the_bridge_drives_a_worker_over_channels() {
    let _one = lock(&super::super::CHANNEL_TESTS);
    let (bridge, worker) = pair();
    let worker = std::thread::spawn(move || fake_worker(Box::new(worker)));
    the_bridge_drives_a_worker("CS-AGENT-CH", Box::new(bridge), worker);
}

#[test]
fn the_bridge_drives_a_worker_over_a_websocket() {
    let _one = lock(&super::super::CHANNEL_TESTS);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let url = format!("ws://{}/bridge", listener.local_addr().expect("an address"));
    let worker = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accepted");
        let socket = tungstenite::accept(stream).expect("a handshake");
        fake_worker(Box::new(WsTransport::over(socket).expect("non-blocking")))
    });
    let bridge = WsTransport::connect(&url, None).expect("connected");
    the_bridge_drives_a_worker("CS-AGENT-WS", Box::new(bridge), worker);
}

/// With `hear` `live` the worker hears the leg the server names and no other, what it said before that first, until its
/// conversation ends; what it asks for goes out with its leg.
#[test]
fn a_live_worker_hears_only_the_leg_it_talks_with() {
    let _one = lock(&super::super::CHANNEL_TESTS);
    let _media = FakeMedia::start();
    let room = "CS-AGENT-LIVE";
    let (bridge, mut worker) = pair();
    let (commands, inbox) = mpsc::channel();
    let (asks, asked) = mpsc::channel();
    let runner = std::thread::spawn(move || {
        let mut options = StartOptions {
            call: "CS1".to_string(),
            leg: "AG".to_string(),
            ..StartOptions::default()
        };
        options.session.insert("hear".to_string(), json!("live"));
        let mut agent = Agent::attach(room, &options, Box::new(bridge)).expect("the agent attached");
        agent.live.as_mut().expect("live").asks = Some(Box::new(move |said| {
            let _ = asks.send(said);
        }));
        agent.run(&inbox, room, &EventSink { queue: None })
    });
    // PH speaks at one level and OTHER at twice that, all the time
    let speaking = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let people: Vec<_> = [("PH", 4_000i16), ("OTHER", 8_000)]
        .into_iter()
        .map(|(leg, level)| {
            let speaking = Arc::clone(&speaking);
            let mut source = super::super::media::add_pcm_source(room, leg).expect("a person's leg");
            std::thread::spawn(move || {
                let frame: Vec<i16> = (0..FRAME)
                    .map(|at| (f32::from(level) * (at as f32 * std::f32::consts::TAU / 48.0).sin()) as i16)
                    .collect();
                let mut next = Instant::now();
                while speaking.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = source.push(&frame);
                    next += Duration::from_millis(FRAME_MS);
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            })
        })
        .collect();
    /// The loudest sample of the next messages: whether one was a lead, and the last 5 of the others.
    fn loudest(worker: &mut dyn Transport, count: usize) -> (Option<i16>, i16) {
        let (mut lead, mut frames, mut peak) = (None, 0, 0);
        let until = Instant::now() + Duration::from_secs(5);
        while frames < count && Instant::now() < until {
            match worker.try_recv() {
                Received::Msg(Msg::Binary(bytes)) => {
                    let top = message_pcm(&bytes)
                        .into_iter()
                        .map(i16::saturating_abs)
                        .max()
                        .unwrap_or(0);
                    if bytes[0] == LEAD_BYTE {
                        lead = Some(top);
                    } else {
                        frames += 1;
                        if frames + 5 > count {
                            peak = peak.max(top);
                        }
                    }
                }
                Received::Msg(Msg::Text(_)) => {}
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        assert_eq!(frames, count);
        (lead, peak)
    }
    let near = |top: i16, level: i16| (i32::from(top) - i32::from(level)).abs() < i32::from(level) / 4;
    // everyone, for the barge-in of what it says
    let (lead, all) = loudest(&mut worker, 40);
    assert!(lead.is_none() && near(all, 12_000), "both: {all}");
    let open = json!({"type": "live.open", "leg": "PH", "name": "Pip", "text": ""});
    commands.send(AgentCommand::Send(open.to_string())).expect("sent");
    let (lead, one) = loudest(&mut worker, 40);
    let lead = lead.expect("what PH said before");
    assert!(near(lead, 4_000) && near(one, 4_000), "PH alone: {lead}, {one}");
    // the end of an earlier opening is not this one's
    let event = |worker: &mut dyn Transport, event: Json| {
        worker.send(Msg::Text(event.to_string())).expect("sent");
    };
    event(&mut worker, json!({"type": "live.ended", "leg": "PH", "n": 0}));
    let (_, one) = loudest(&mut worker, 20);
    assert!(near(one, 4_000), "still PH: {one}");
    event(
        &mut worker,
        json!({"type": "live.ask", "leg": "PH", "kind": "task", "text": "open orders"}),
    );
    let said = asked.recv_timeout(Duration::from_secs(5)).expect("it was asked");
    assert_eq!(
        (said.leg.as_str(), said.text.as_str(), said.ask.as_deref()),
        ("PH", "open orders", Some("task"))
    );
    event(&mut worker, json!({"type": "live.ended", "leg": "PH", "n": 1}));
    let (_, all) = loudest(&mut worker, 30);
    assert!(near(all, 12_000), "everyone again: {all}");
    speaking.store(false, std::sync::atomic::Ordering::Relaxed);
    people.into_iter().for_each(|person| person.join().expect("ended"));
    commands.send(AgentCommand::Stop).expect("sent");
    assert_eq!(runner.join().expect("the bridge ended"), "stopped");
}

/// Room for a test's built-in worker sessions, counted apart from the node's.
#[cfg(feature = "llm")]
fn test_limits() -> super::super::worker::Limits {
    super::super::worker::Limits {
        legs: 4,
        running: Arc::default(),
        ahead: super::super::worker::MAX_AHEAD,
    }
}

/// The whole leg on `local:`: a person's tone burst in the room is a turn the built-in worker hears (on the fake
/// engine), and a say comes back into the room with its events.
#[cfg(feature = "llm")]
#[test]
fn an_agent_leg_on_the_built_in_worker_hears_a_turn_and_answers_a_say() {
    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::registry::Target;

    use super::super::worker::speech::{Bound, Voices};

    let _one = lock(&super::super::CHANNEL_TESTS);
    let media = FakeMedia::start();
    let fake = |name: &str, config: Json| {
        let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "local:");
        endpoint.local = true;
        let mut model = ModelConf::new(name, "local", name);
        model.api_config = Some(config);
        Target {
            endpoint,
            model,
            reasoning: ReasoningLevel::None,
            feature: None,
            fell_back_from: None,
        }
    };
    let voices: Arc<dyn Voices> = Arc::new(Bound::new(
        Some(fake("fake:stt", json!({"text": "what time is it"}))),
        fake("fake:tts", json!({})),
    ));
    let bridge = super::super::worker::spawn(serde_json::Map::new(), Box::new(move |_| Ok(voices)), test_limits())
        .expect("the worker started");
    let (commands, events, runner) = run_bridge("CS-AGENT-LOCAL", Box::new(bridge));
    assert_eq!(
        sink_event(&events, "session.ready", Duration::from_secs(5))["hear"],
        "turns"
    );

    // a person speaks for 600 ms, then is quiet
    let mut person = super::super::media::add_pcm_source("CS-AGENT-LOCAL", "PH").expect("a person's leg");
    let mut next = Instant::now();
    for n in 0..30 {
        let frame: Vec<i16> = (0..FRAME)
            .map(|at| (8_000.0 * ((n * FRAME + at) as f32 * 0.03).sin()) as i16)
            .collect();
        person.push(&frame).expect("pushed");
        next += Duration::from_millis(FRAME_MS);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let start = media.room_frame(Duration::from_secs(5), |frame| frame["event"]["type"] == "vad.start");
    assert_eq!(start["leg"], "AG");
    media.room_frame(Duration::from_secs(5), |frame| frame["event"]["type"] == "vad.end");
    let turn = sink_event(&events, "turn.final", Duration::from_secs(5));
    assert_eq!(turn["text"], "what time is it");
    let heard_ms = turn["end_ms"].as_u64().expect("a time") - turn["start_ms"].as_u64().expect("a time");
    // the 600 ms spoken, and any gap a busy machine left in its play
    assert!((400..=1_500).contains(&heard_ms), "about the 600 ms spoken: {turn}");

    commands
        .send(AgentCommand::Send(
            json!({"type": "say", "id": "a1", "text": "It is noon."}).to_string(),
        ))
        .expect("sent");
    assert_eq!(
        sink_event(&events, "say.first_audio", Duration::from_secs(5))["id"],
        "a1"
    );
    assert_eq!(
        sink_event(&events, "say.done", Duration::from_secs(5))["interrupted"],
        false
    );
    let visemes = media.room_frame(Duration::from_secs(5), |frame| frame["event"]["type"] == "say.visemes");
    assert_eq!(visemes["event"]["id"], "a1");
    media.room_frame(Duration::from_secs(5), |frame| {
        frame["clock"]["playedMs"].as_u64().is_some_and(|ms| ms >= 400)
    });
    drop(person);
    commands.send(AgentCommand::Stop).expect("sent");
    assert_eq!(runner.join().expect("the bridge ended"), "stopped");
}

// ---------- acceptance: the voice agent on `local:` with the real models ----------

/// Acceptance (plans/archive/Machine-Learning.md §3 M6 "Done when", §4 "the voice agent on `local:`"): an agent leg on
/// the built-in worker, with the real Qwen3-ASR-0.6B bound to `transcribe-live` and Qwen3-TTS-0.6B-CustomVoice to
/// `speak`, in a call (the bridge, the room's real media on a stand-in driver, a person's leg playing 9.7 s of speech
/// in real time) produces `turn.final` and answers `say` with audio. It asserts only that; §2.7's targets (first audio
/// within 500 ms of `say`, `turn.final` within 1 s of the end of the turn, the speech keeping up as it plays) are
/// measured and printed, not asserted: M0b found CPU text to speech slower than real time (RTF about 1.6; Metal bf16
/// 0.9), so on the default server device (cpu) "keeping up" is expected to be missed. The models come from
/// `moqui_conf__ml__models_location` when set, else this checkout's `runtime/models` (`moqui_conf__ml__device` and
/// `moqui_conf__ml__threads` are read too); without them the test prints SKIPPED and passes, or fails when
/// `MOQUI_ACCEPT_REQUIRE_MODELS=1`. The worker runs without a meter here (no database). Run alone, once (the engine
/// is registered once a process):
/// `cargo test -p moqui-host --lib -- --ignored --nocapture --exact rtc::agent::tests::acceptance_the_voice_agent_on_local_with_the_qwen3_models`.
/// `MOQUI_ACCEPT_ASR_MODEL` and `MOQUI_ACCEPT_TTS_MODEL` bind others (a model's id or a family's, `qwen3-asr` and
/// `qwen3-tts`: the 1.7B variants on a GPU, plans/archive/ML-Helper.md H-7); what a family resolved to is printed.
/// `MOQUI_ACCEPT_LEGS` (1, at most 4) is how many legs run at once, each in a call of its own and all in step.
#[cfg(feature = "ml")]
#[test]
#[ignore = "acceptance: needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice"]
fn acceptance_the_voice_agent_on_local_with_the_qwen3_models() {
    use std::path::PathBuf;

    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::local::engine::BuiltIn;
    use moqui_llm::local::models::moqui_ml_meta::store::Fetch;
    use moqui_llm::local::models::{HttpFetch, MlSettings, Sources};
    use moqui_llm::local::Call;
    use moqui_llm::registry::Target;

    use super::super::worker::speech::{Bound, Voices};

    // the legs at once, each in a call of its own
    const ROOMS: [&str; 4] = [
        "CS-AGENT-ACCEPT",
        "CS-AGENT-ACCEPT-2",
        "CS-AGENT-ACCEPT-3",
        "CS-AGENT-ACCEPT-4",
    ];
    let legs = std::env::var("MOQUI_ACCEPT_LEGS").map_or(1, |n| n.parse().expect("MOQUI_ACCEPT_LEGS is a count"));
    let rooms = ROOMS
        .get(..legs)
        .filter(|rooms| !rooms.is_empty())
        .expect("MOQUI_ACCEPT_LEGS is 1 to 4");
    let (asr_name, tts_name) = speech_bindings();
    let (asr_id, tts_id) = (asr_name.as_str(), tts_name.as_str());
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let models = models_dir(&[asr_id, tts_id]);
    if let Some(missing) = [asr_id, tts_id].into_iter().find(|id| !has_model(&models, id)) {
        let why = format!("{missing} is not in {}", models.display());
        assert!(
            std::env::var("MOQUI_ACCEPT_REQUIRE_MODELS").as_deref() != Ok("1"),
            "the voice agent's acceptance test needs its models: {why}"
        );
        println!("\n*** SKIPPED: the voice agent on local: was not tested: {why} ***\n");
        return;
    }
    let _one = lock(&super::super::CHANNEL_TESTS);
    let scratch = std::env::temp_dir().join(format!("moqui-agent-accept-{}", std::process::id()));
    let location = models.display().to_string();
    let settings = MlSettings::read(&repo.join("runtime"), |name| match name {
        "models-location" => location.clone(),
        "download" => "never".to_string(),
        // the workspace's helper binary (cargo build -p moqui-ml-helper), unless the environment names one
        "helper" => std::env::var("moqui_conf__ml__helper").unwrap_or_else(|_| built_helper()),
        other => std::env::var(format!("moqui_conf__ml__{}", other.replace('-', "_"))).unwrap_or_default(),
    });
    let engine = BuiltIn::new(
        &settings,
        Sources::new(
            &repo.join("runtime/components/base/framework"),
            &[],
            scratch.join("ml-scripts"),
        ),
        |stop| Arc::new(HttpFetch::stopped_by(stop)) as Arc<dyn Fetch + Send + Sync>,
        None,
    );
    let target = |name: &str| {
        let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "local:");
        endpoint.local = true;
        Target {
            endpoint,
            model: ModelConf::new(name, "local", name),
            reasoning: ReasoningLevel::None,
            feature: None,
            fell_back_from: None,
        }
    };
    let (asr, tts) = (target(asr_id), target(tts_id));
    for model in [&asr, &tts] {
        let loading = Instant::now();
        engine
            .warm(&model.model, &Call::within(Duration::from_secs(300)))
            .unwrap_or_else(|error| panic!("{} did not load: {error}", model.model.name));
        println!("{} loaded in {} ms", model.model.name, loading.elapsed().as_millis());
    }
    let device = format!("{}; {}", helper_devices(&engine), resolved(&engine, &[asr_id, tts_id]));
    assert!(
        moqui_llm::local::set_engine(Box::new(engine)).is_ok(),
        "another engine is registered in this process: run this test alone"
    );
    let voices: Arc<dyn Voices> = Arc::new(Bound::new(Some(asr), tts));
    // one short sentence and a second of silence first, as a server that has served a call before
    let priming = Instant::now();
    voices
        .speak(
            &moqui_llm::speak::Speech {
                text: "Hello.",
                ..Default::default()
            },
            &mut |_| true,
            &Call::within(Duration::from_secs(120)),
        )
        .expect("the priming sentence");
    let call = Call::within(Duration::from_secs(120));
    let mut stream = voices.open_hearing(Some("en"), &call).expect("a stream");
    stream.push(&[0.0; 16_000], &call).expect("pushed");
    stream.finish(&call).expect("finished");
    println!("primed in {} ms", priming.elapsed().as_millis());

    let media = FakeMedia::start();
    // 9.7 s of speech at 48 kHz
    let opus = std::fs::read(repo.join("crates/moqui-ml/testdata/audio/fogg16k.opus")).expect("the speech file");
    let speech = moqui_audio::decode::decode_f32(&opus, 48_000, 30).expect("decoded");
    println!(
        "M6 acceptance: the voice agent on local:, ml@device {:?} ({device}), ml@threads {}, {} at once",
        settings.device,
        settings.threads,
        rooms.len()
    );
    // the legs in step, the worst case: every person speaks at once, then every agent
    std::thread::scope(|scope| {
        for &room in rooms {
            let (frames, voices, speech) = (media.listen(room), &voices, &speech);
            scope.spawn(move || agent_leg_heard_and_answered(room, &frames, voices, speech));
        }
    });
    drop(media);
    let _ = std::fs::remove_dir_all(&scratch);
}

/// One leg of [`acceptance_the_voice_agent_on_local_with_the_qwen3_models`] in `room`, whose frames come by `rooms`: a
/// person says `speech`, the agent answers, and the times are printed.
#[cfg(feature = "ml")]
fn agent_leg_heard_and_answered(
    room: &'static str,
    rooms: &Receiver<Json>,
    voices: &Arc<dyn super::super::worker::speech::Voices>,
    speech: &[f32],
) {
    use std::fmt::Write;

    let resolve_voices = Arc::clone(voices);
    let bridge = super::super::worker::spawn(
        serde_json::Map::from_iter([("language".to_string(), json!("en"))]),
        Box::new(move |_| Ok(resolve_voices)),
        test_limits(),
    )
    .expect("the worker started");
    let (commands, events, runner) = run_bridge(room, Box::new(bridge));
    sink_event(&events, "session.ready", Duration::from_secs(10));

    // the person: the speech, one frame each 20 ms on a fixed schedule
    let mut person = super::super::media::add_pcm_source(room, "PH").expect("a person's leg");
    let mut next = Instant::now();
    for chunk in speech.chunks(FRAME) {
        let mut frame: Vec<i16> = chunk.iter().map(|sample| moqui_rtc::audio::to_i16(*sample)).collect();
        frame.resize(FRAME, 0);
        let _ = person.push(&frame);
        next += Duration::from_millis(FRAME_MS);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let spoken_end = Instant::now();
    let spoken_ms = speech.len() as u64 * 1000 / 48_000;
    // every turn the gate found heard (a long pause in the speech makes two), the last one's time
    let (mut starts, mut ends, mut turns) = (0, 0, Vec::new());
    let until = Instant::now() + Duration::from_secs(120);
    while (turns.is_empty() || turns.len() < starts || ends < starts) && Instant::now() < until {
        while let Ok(event) = events.try_recv() {
            if event["type"] == "turn.final" || event["type"] == "ignored" {
                turns.push(event);
            }
        }
        if let Ok(frame) = rooms.recv_timeout(Duration::from_millis(10)) {
            match frame["event"]["type"].as_str() {
                Some("vad.start") => starts += 1,
                Some("vad.end") => ends += 1,
                _ => {}
            }
        }
    }
    let turn_after = spoken_end.elapsed().as_millis();
    let turn = turns.last().cloned().unwrap_or(Json::Null);

    // the answer, and its play in the room: clock frames say when the agent's audio runs and stalls
    let answer = "Thanks for calling. I can call you back at four thirty this afternoon.";
    let said = Instant::now();
    commands
        .send(AgentCommand::Send(
            json!({"type": "say", "id": "a1", "text": answer}).to_string(),
        ))
        .expect("sent");
    let (mut first, mut done) = (None, None);
    let (mut play_start, mut play_end, mut stalls) = (None::<(Instant, u64)>, None::<(Instant, u64)>, 0u32);
    let mut speaking = false;
    let until = Instant::now() + Duration::from_secs(300);
    while play_end.is_none() && Instant::now() < until {
        while let Ok(event) = events.try_recv() {
            match event["type"].as_str() {
                Some("say.first_audio") => first = Some((Instant::now(), event)),
                Some("say.done") | Some("say.error") => done = Some((Instant::now(), event)),
                _ => {}
            }
        }
        let Ok(frame) = rooms.recv_timeout(Duration::from_millis(10)) else {
            continue;
        };
        let (Some(played), Some(queued)) = (frame["clock"]["playedMs"].as_u64(), frame["clock"]["queuedMs"].as_u64())
        else {
            continue;
        };
        if queued > 0 && !speaking {
            speaking = true;
            play_start.get_or_insert((Instant::now(), played));
        } else if queued == 0 && speaking {
            speaking = false;
            if done.is_some() {
                play_end = Some((Instant::now(), played));
            } else {
                stalls += 1;
            }
        }
    }
    drop(person);
    commands.send(AgentCommand::Stop).expect("sent");
    assert_eq!(runner.join().expect("the bridge ended"), "stopped");

    let texts: Vec<&str> = turns.iter().filter_map(|turn| turn["text"].as_str()).collect();
    let text = texts.join(" ");
    let (first_at, first) = first.expect("say.first_audio: the say was answered with audio");
    let (done_at, done) = done.expect("say.done");
    let audio_ms = done["audio_ms"].as_u64().unwrap_or(0);
    let made_ms = done_at.duration_since(said).as_millis();
    let first_ms = first_at.duration_since(said).as_millis();
    // printed whole, so that the legs' lines do not mix
    let mut out = String::new();
    let mark = |met: bool| if met { "met" } else { "missed" };
    let _ = writeln!(
        out,
        "  {room} heard ({spoken_ms} ms of speech, {} turns): {text:?}",
        turns.len()
    );
    let _ = writeln!(
        out,
        "  the last turn.final {turn_after} ms after the speech ended (target <= 1000 ms: {}), the gate closing the \
         turn after 600 ms of silence; the text {} ms after it closed",
        mark(turn_after <= 1000),
        turn["took_ms"]
    );
    let _ = writeln!(
        out,
        "  first audio {first_ms} ms after say (worker {} ms; target <= 500 ms: {})",
        first["latency_ms"],
        mark(first_ms <= 500)
    );
    let _ = writeln!(
        out,
        "  speech: {audio_ms} ms of audio made in {made_ms} ms (RTF {:.2}; keeps up below 1: {})",
        made_ms as f64 / audio_ms.max(1) as f64,
        mark(made_ms as u64 <= audio_ms)
    );
    if let (Some((start, from)), Some((end, to))) = (play_start, play_end) {
        let wall = end.duration_since(start).as_millis() as u64;
        let played = to - from;
        let _ = writeln!(
            out,
            "  played: {played} ms of audio over {wall} ms in the call, {stalls} stalls, {} ms waiting (keeping up: {})",
            wall.saturating_sub(played),
            mark(stalls == 0)
        );
    } else {
        let _ = writeln!(out, "  played: the play did not end within the test's wait");
    }
    print!("{out}");
    assert!(!text.trim().is_empty(), "turn.final has the turn's words: {turns:?}");
    assert_eq!(done["type"], "say.done", "the say was spoken: {done}");
    assert_eq!(done["interrupted"], false);
    assert!(audio_ms > 1_000, "the answer's audio: {done}");
}

// ---------- acceptance: the assistant's name heard through local speech ----------

/// Acceptance (docs/ai/Assist.md "The assistant's name", plans/archive/Machine-Learning.md §2.8 and §2.10): the wake
/// word as the real models hear it. Each phrase is spoken by Qwen3-TTS-0.6B-CustomVoice (`speak`, seeded so a run is
/// the same each time), cut as a caption is (a leg's 48 kHz frames through captions' gate, `voice::Chunker`),
/// transcribed by Qwen3-ASR-0.6B (`transcribe-live`), and the text is given to `moqui_llm::name::addressed` with the
/// name "Pip": the phrases addressed to Pip wake, the one that only begins with its letters does not. The texts heard
/// are printed. The models and the variables are the voice agent's test's (above); without them it prints SKIPPED. Run
/// alone, once (the engine is registered once a process):
/// `cargo test -p moqui-host --lib -- --ignored --nocapture --exact rtc::agent::tests::acceptance_the_name_wakes_through_the_local_speech_models`.
#[cfg(feature = "ml")]
#[test]
#[ignore = "acceptance: needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice"]
fn acceptance_the_name_wakes_through_the_local_speech_models() {
    use std::path::PathBuf;

    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::local::engine::BuiltIn;
    use moqui_llm::local::models::moqui_ml_meta::store::Fetch;
    use moqui_llm::local::models::{HttpFetch, MlSettings, Sources};
    use moqui_llm::local::Call;
    use moqui_llm::registry::Target;

    use super::super::worker::speech::{Bound, Voices};

    const ASR: &str = "qwen3-asr-0.6b";
    const TTS: &str = "qwen3-tts-0.6b-customvoice";
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let models = std::env::var("moqui_conf__ml__models_location")
        .ok()
        .filter(|location| !location.trim().is_empty())
        .map_or_else(|| repo.join("runtime/models"), PathBuf::from);
    if let Some(missing) = [ASR, TTS].into_iter().find(|id| !models.join(id).is_dir()) {
        let why = format!("{missing} is not in {}", models.display());
        assert!(
            std::env::var("MOQUI_ACCEPT_REQUIRE_MODELS").as_deref() != Ok("1"),
            "the name's acceptance test needs its models: {why}"
        );
        println!("\n*** SKIPPED: the name through local speech was not tested: {why} ***\n");
        return;
    }
    let scratch = std::env::temp_dir().join(format!("moqui-name-accept-{}", std::process::id()));
    let location = models.display().to_string();
    let settings = MlSettings::read(&repo.join("runtime"), |name| match name {
        "models-location" => location.clone(),
        "download" => "never".to_string(),
        // the workspace's helper binary (cargo build -p moqui-ml-helper), unless the environment names one
        "helper" => std::env::var("moqui_conf__ml__helper").unwrap_or_else(|_| built_helper()),
        other => std::env::var(format!("moqui_conf__ml__{}", other.replace('-', "_"))).unwrap_or_default(),
    });
    let engine = BuiltIn::new(
        &settings,
        Sources::new(
            &repo.join("runtime/components/base/framework"),
            &[],
            scratch.join("ml-scripts"),
        ),
        |stop| Arc::new(HttpFetch::stopped_by(stop)) as Arc<dyn Fetch + Send + Sync>,
        None,
    );
    let target = |name: &str| {
        let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "local:");
        endpoint.local = true;
        Target {
            endpoint,
            model: ModelConf::new(name, "local", name),
            reasoning: ReasoningLevel::None,
            feature: None,
            fell_back_from: None,
        }
    };
    let (asr, mut tts) = (target(ASR), target(TTS));
    // text to speech samples (temperature 0.9): a seed makes each phrase spoken the same each run
    tts.model.api_config = Some(json!({"seed": 7}));
    for model in [&asr, &tts] {
        engine
            .warm(&model.model, &Call::within(Duration::from_secs(300)))
            .unwrap_or_else(|error| panic!("{} did not load: {error}", model.model.name));
    }
    assert!(
        moqui_llm::local::set_engine(Box::new(engine)).is_ok(),
        "another engine is registered in this process: run this test alone"
    );
    let voices = Bound::new(Some(asr), tts);
    // the phrase spoken, at 24 kHz
    let spoken = |phrase: &str| -> Vec<i16> {
        let mut pcm: Vec<i16> = Vec::new();
        voices
            .speak(
                &moqui_llm::speak::Speech {
                    text: phrase,
                    language: Some("en"),
                    ..Default::default()
                },
                &mut |frame| {
                    pcm.extend(frame.iter().map(|sample| moqui_rtc::audio::to_i16(*sample)));
                    true
                },
                &Call::within(Duration::from_secs(300)),
            )
            .unwrap_or_else(|error| panic!("{phrase:?} was not spoken: {error:?}"));
        pcm
    };
    // 16 kHz speech transcribed as the worker's turns are, in pieces of 100 ms
    let transcribed = |pcm16k: &[i16]| -> String {
        let call = Call::within(Duration::from_secs(300));
        let samples: Vec<f32> = pcm16k.iter().map(|sample| f32::from(*sample) / 32_768.0).collect();
        let mut stream = voices.open_hearing(Some("en"), &call).expect("a stream");
        for piece in samples.chunks(1_600) {
            stream.push(piece, &call).expect("pushed");
        }
        stream.finish(&call).expect("finished").text()
    };
    // the speech as a caption hears it: a leg's 48 kHz frames, a second of silence around it, cut by captions' gate
    let captioned = |pcm24k: &[i16]| -> String {
        let mut leg = vec![0i16; 48_000];
        leg.extend(moqui_audio::resample::resample(pcm24k, 24_000, 48_000));
        leg.extend(vec![0i16; 48_000]);
        let mut chunker = super::super::voice::Chunker::new();
        let mut chunks = Vec::new();
        for frame in leg.chunks(moqui_rtc::audio::FRAME) {
            let mut frame = frame.to_vec();
            frame.resize(moqui_rtc::audio::FRAME, 0);
            chunks.extend(chunker.push(Some(&frame), Duration::from_secs(5)));
        }
        chunks.extend(chunker.finish());
        chunks
            .iter()
            .map(|chunk| transcribed(&chunk.samples))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut wrong = Vec::new();
    // text to speech says a name that opens the phrase badly on some seeds and devices ("Poo.", or nothing), which is
    // its sampling and not the hearing under test: the names here have a word before them, as "hey" or "okay"
    for (phrase, wakes) in [
        ("Hey Pip, open today's orders.", true),
        ("Okay Pip, what is due this week?", true),
        ("Pipeline review is done.", false),
    ] {
        let text = captioned(&spoken(phrase));
        let request = moqui_llm::name::addressed(&text, "Pip");
        println!("  said {phrase:?}, heard {text:?}: {request:?}");
        if request.is_some() != wakes {
            wrong.push(format!("{phrase:?} heard as {text:?}"));
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(wrong.is_empty(), "the name was not told right: {wrong:?}");
}

// ---------- acceptance: Assist in a call ----------

/// The helper binary the acceptance tests run the engine in: the workspace's (`cargo build -p moqui-ml-helper`, with
/// `--release` for a release run), else `auto`'s lookup.
#[cfg(feature = "ml")]
fn built_helper() -> String {
    moqui_llm::local::remote::built_helper().map_or_else(|| "auto".to_string(), |path| path.display().to_string())
}

/// The helper's program and the devices its hello said, for the printed numbers.
#[cfg(feature = "ml")]
fn helper_devices(engine: &moqui_llm::local::engine::BuiltIn) -> String {
    let (program, _) = engine.engine().helper();
    let devices = engine.engine().hello().map_or_else(
        || "no hello".to_string(),
        |hello| {
            let names: Vec<String> = hello.devices.iter().map(|device| device.kind.name()).collect();
            format!("{} engine, devices {}", hello.engine.as_str(), names.join(", "))
        },
    );
    format!("helper {}: {devices}", program.unwrap_or_else(|| "?".to_string()))
}

/// The speech models' directory: `moqui_conf__ml__models_location` when set, else the nearest `runtime/models` of this
/// checkout or a directory above it (a worktree under the main checkout finds the main checkout's models).
#[cfg(feature = "ml")]
fn models_dir(ids: &[&str]) -> std::path::PathBuf {
    use std::path::PathBuf;
    if let Some(location) = std::env::var("moqui_conf__ml__models_location")
        .ok()
        .filter(|location| !location.trim().is_empty())
    {
        return PathBuf::from(location);
    }
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    repo.ancestors()
        .map(|dir| dir.join("runtime/models"))
        .find(|models| ids.iter().all(|id| has_model(models, id)))
        .unwrap_or_else(|| repo.join("runtime/models"))
}

/// The speech bindings of the acceptance tests: `MOQUI_ACCEPT_ASR_MODEL` and `MOQUI_ACCEPT_TTS_MODEL` (a model's id, or
/// a family's: `qwen3-asr`, `qwen3-tts`), else the 0.6B models.
#[cfg(feature = "ml")]
fn speech_bindings() -> (String, String) {
    let named = |name: &str, default: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| default.to_string())
    };
    (
        named("MOQUI_ACCEPT_ASR_MODEL", "qwen3-asr-0.6b"),
        named("MOQUI_ACCEPT_TTS_MODEL", "qwen3-tts-0.6b-customvoice"),
    )
}

/// Whether `models` has the model `name`, or for a family's name (`qwen3-asr`) a variant of it (`qwen3-asr-1.7b`).
#[cfg(feature = "ml")]
fn has_model(models: &std::path::Path, name: &str) -> bool {
    models.join(name).is_dir()
        || std::fs::read_dir(models).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(&format!("{name}-")))
        })
}

/// What each family among `names` resolved to when its session opened, for the printed numbers.
#[cfg(feature = "ml")]
fn resolved(engine: &moqui_llm::local::engine::BuiltIn, names: &[&str]) -> String {
    let each: Vec<String> = names
        .iter()
        .map(|name| match engine.resolution(name) {
            Some(resolved) => format!(
                "{name} -> {} on {}{}",
                resolved.model,
                resolved.device.name(),
                resolved
                    .fallback
                    .map(|why| format!(" (fell back: {why})"))
                    .unwrap_or_default()
            ),
            None => format!("{name} (a model)"),
        })
        .collect();
    each.join(", ")
}

/// Acceptance (plans/archive/Machine-Learning.md §3 M7 "Done when", §4 "Assist in a call"): a director's spoken request
/// to their assistant by its name is heard and answered aloud, a sentence that does not begin with the name is not, and
/// Assist's own words are never sent to speech to text. With the real Qwen3-ASR-0.6B (the captions' `transcribe-live`)
/// and Qwen3-TTS-0.6B-CustomVoice (the person's voice, seeded, and Assist's), in a call on a stand-in driver: a
/// person's leg says "Hey Assist, what is the capital of France?" and then "Pipeline review is done." in real time;
/// the captions' loop cuts and transcribes each leg, joins its chunks up to a pause and hands what it said to the test,
/// which decides it with `moqui_llm::name::addressed` (as `hear#CallAssist` does; the director's run on the fake
/// model and its database side are `moqui_llm::call_assist` tests); the request's answer, a fixed text standing for the
/// model's, is cut as its streamed text is (`moqui_llm::call_assist::Voice`) and said on an agent leg of the built-in
/// worker with `hear` `barge`; each say comes back as that leg's caption when it plays, and the agent leg's audio is
/// never transcribed. The times are printed. The models are the voice agent's test's (above; found above a worktree
/// too); without them it prints SKIPPED. Run alone, once (the engine is registered once a process):
/// `cargo test -p moqui-host --lib --release -- --ignored --nocapture --exact rtc::agent::tests::acceptance_assist_in_a_call`.
#[cfg(feature = "ml")]
#[test]
#[ignore = "acceptance: needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice"]
fn acceptance_assist_in_a_call() {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use moqui_core::llm_hooks::SpeechError;
    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::local::engine::BuiltIn;
    use moqui_llm::local::models::moqui_ml_meta::store::Fetch;
    use moqui_llm::local::models::{HttpFetch, MlSettings, Sources};
    use moqui_llm::local::Call;
    use moqui_llm::registry::Target;

    use super::super::captions::{self, Outside, Speaker, Transcriber};
    use super::super::worker::speech::{Bound, Voices};

    let (asr_name, tts_name) = speech_bindings();
    let (asr_id, tts_id) = (asr_name.as_str(), tts_name.as_str());
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let models = models_dir(&[asr_id, tts_id]);
    if let Some(missing) = [asr_id, tts_id].into_iter().find(|id| !has_model(&models, id)) {
        let why = format!("{missing} is not in {}", models.display());
        assert!(
            std::env::var("MOQUI_ACCEPT_REQUIRE_MODELS").as_deref() != Ok("1"),
            "Assist in a call's acceptance test needs its models: {why}"
        );
        println!("\n*** SKIPPED: Assist in a call was not tested: {why} ***\n");
        return;
    }
    let _one = lock(&super::super::CHANNEL_TESTS);
    let scratch = std::env::temp_dir().join(format!("moqui-assist-accept-{}", std::process::id()));
    let location = models.display().to_string();
    let settings = MlSettings::read(&repo.join("runtime"), |name| match name {
        "models-location" => location.clone(),
        "download" => "never".to_string(),
        // the workspace's helper binary (cargo build -p moqui-ml-helper), unless the environment names one
        "helper" => std::env::var("moqui_conf__ml__helper").unwrap_or_else(|_| built_helper()),
        other => std::env::var(format!("moqui_conf__ml__{}", other.replace('-', "_"))).unwrap_or_default(),
    });
    let engine = BuiltIn::new(
        &settings,
        Sources::new(
            &repo.join("runtime/components/base/framework"),
            &[],
            scratch.join("ml-scripts"),
        ),
        |stop| Arc::new(HttpFetch::stopped_by(stop)) as Arc<dyn Fetch + Send + Sync>,
        None,
    );
    let target = |name: &str| {
        let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "local:");
        endpoint.local = true;
        Target {
            endpoint,
            model: ModelConf::new(name, "local", name),
            reasoning: ReasoningLevel::None,
            feature: None,
            fell_back_from: None,
        }
    };
    let (asr, mut tts) = (target(asr_id), target(tts_id));
    // text to speech samples: a seed makes the person's phrases the same each run
    tts.model.api_config = Some(json!({"seed": 7}));
    for model in [&asr, &tts] {
        let loading = Instant::now();
        engine
            .warm(&model.model, &Call::within(Duration::from_secs(300)))
            .unwrap_or_else(|error| panic!("{} did not load: {error}", model.model.name));
        println!("{} loaded in {} ms", model.model.name, loading.elapsed().as_millis());
    }
    let device = format!("{}; {}", helper_devices(&engine), resolved(&engine, &[asr_id, tts_id]));
    assert!(
        moqui_llm::local::set_engine(Box::new(engine)).is_ok(),
        "another engine is registered in this process: run this test alone"
    );
    let voices: Arc<dyn Voices> = Arc::new(Bound::new(Some(asr), tts));

    // the person's phrases, spoken at 24 kHz, at 48 kHz for the call
    let spoken = |phrase: &str| -> Vec<i16> {
        let mut pcm: Vec<i16> = Vec::new();
        voices
            .speak(
                &moqui_llm::speak::Speech {
                    text: phrase,
                    language: Some("en"),
                    ..Default::default()
                },
                &mut |frame| {
                    pcm.extend(frame.iter().map(|sample| moqui_rtc::audio::to_i16(*sample)));
                    true
                },
                &Call::within(Duration::from_secs(300)),
            )
            .unwrap_or_else(|error| panic!("{phrase:?} was not spoken: {error:?}"));
        moqui_audio::resample::resample(&pcm, 24_000, 48_000)
    };
    let asked = "Hey Assist, what is the capital of France?";
    let aside = "Pipeline review is done.";
    let phrases = [spoken(asked), spoken(aside)];

    /// The captions' transcriber on the local speech to text model, counting its calls.
    struct Local {
        voices: Arc<dyn Voices>,
        calls: AtomicUsize,
    }
    impl Transcriber for Local {
        fn transcribe(&self, wav: &[u8]) -> Result<String, SpeechError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let pcm = moqui_audio::wav::read_at(wav, 16_000, 60).map_err(|error| SpeechError::new("invalid", error))?;
            let samples: Vec<f32> = pcm.iter().map(|sample| f32::from(*sample) / 32_768.0).collect();
            let call = Call::within(Duration::from_secs(120));
            let mut stream = self
                .voices
                .open_hearing(Some("en"), &call)
                .map_err(|error| SpeechError::new("failed", format!("{error:?}")))?;
            for piece in samples.chunks(1_600) {
                stream
                    .push(piece, &call)
                    .map_err(|error| SpeechError::new("failed", format!("{error:?}")))?;
            }
            Ok(stream
                .finish(&call)
                .map_err(|error| SpeechError::new("failed", format!("{error:?}")))?
                .text())
        }
    }
    /// The node's side of the captions, recorded: the agent leg `AG` is a voice agent's, Assist listens.
    struct Recorded {
        frames: Arc<Mutex<Vec<(Instant, Json)>>>,
        heard: Arc<Mutex<Vec<(Instant, String, String)>>>,
        said: mpsc::Receiver<(Arc<str>, String)>,
    }
    impl Outside for Recorded {
        fn send(&mut self, frame: Json) {
            lock(&self.frames).push((Instant::now(), frame));
        }
        fn speaker(&mut self, leg: &str) -> Speaker {
            Speaker {
                participant: Some(format!("P-{leg}")),
                name: Some(if leg == "AG" { "Assist" } else { "Ann" }.to_string()),
            }
        }
        fn store(&mut self, _leg: &str, _seq: u64, _speaker: &Speaker, _text: &str) {}
        fn spawn(&mut self, job: Box<dyn FnOnce() + Send>) {
            std::thread::spawn(job);
        }
        fn agent(&mut self, leg: &str) -> bool {
            leg == "AG"
        }
        fn said(&mut self) -> Vec<(Arc<str>, String)> {
            self.said.try_iter().collect()
        }
        fn listening(&self) -> bool {
            true
        }
        fn heard(&mut self, leg: &str, text: &str) {
            lock(&self.heard).push((Instant::now(), leg.to_string(), text.to_string()));
        }
    }

    let media = FakeMedia::start();
    let room = "CS-ASSIST-ACCEPT";
    // Assist's voice: the built-in worker hearing only for barge-in
    let resolve_voices = Arc::clone(&voices);
    let bridge = super::super::worker::spawn(
        serde_json::Map::from_iter([
            ("hear".to_string(), json!("barge")),
            ("language".to_string(), json!("en")),
        ]),
        Box::new(move |_| Ok(resolve_voices)),
        test_limits(),
    )
    .expect("the worker started");
    let (commands, events, runner) = run_bridge(room, Box::new(bridge));
    let ready = sink_event(&events, "session.ready", Duration::from_secs(10));
    assert_eq!(ready["hear"], "barge", "the worker hears only for barge-in: {ready}");
    // the captions' loop on the room's audio, as captions::start runs it on a node
    let consumer = super::super::media::attach(room, super::super::media::Kinds::Audio, 1_000).expect("a consumer");
    let local = Arc::new(Local {
        voices: Arc::clone(&voices),
        calls: AtomicUsize::new(0),
    });
    let transcriber: Arc<dyn Transcriber> = local.clone();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let loop_thread = {
        let mut outside = Recorded {
            frames: Arc::clone(&frames),
            heard: Arc::clone(&heard),
            said: captions::said_in_test(room),
        };
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let settings = captions::Settings {
                timeout: Duration::from_secs(120),
                ..captions::Settings::default()
            };
            captions::run(&consumer, &mut outside, &transcriber, &settings, &stop);
        })
    };

    // the person speaks, a second and a half of quiet after each phrase
    let mut person = super::super::media::add_pcm_source(room, "PH").expect("a person's leg");
    let mut next = Instant::now();
    let mut spoken_end = Vec::new();
    let quiet = vec![0i16; 72_000];
    for phrase in &phrases {
        for (n, chunk) in phrase.chunks(FRAME).chain(quiet.chunks(FRAME)).enumerate() {
            if n == phrase.len().div_ceil(FRAME) {
                spoken_end.push(Instant::now());
            }
            let mut frame = chunk.to_vec();
            frame.resize(FRAME, 0);
            let _ = person.push(&frame);
            next += Duration::from_millis(FRAME_MS);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    }
    let until = Instant::now() + Duration::from_secs(120);
    while lock(&heard).len() < 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let heard_now = lock(&heard).clone();
    let requests: Vec<(Instant, String)> = heard_now
        .iter()
        .filter_map(|(at, _, text)| {
            moqui_llm::name::addressed(text, "Assist").map(|request| (*at, request.to_string()))
        })
        .collect();

    // the request's answer, cut as its streamed text is and said on the agent leg; each say is its leg's caption
    let answer = "The capital of France is **Paris**. It sits on the Seine.";
    let mut voice = moqui_llm::call_assist::Voice::new("R1");
    let mut says = voice.event(
        "text.delta",
        &json!({"messageId": "M1", "part": 0, "offset": 0, "text": answer}),
    );
    says.extend(voice.event("part.done", &json!({"messageId": "M1", "part": 0})));
    let answered = Instant::now();
    for (id, text) in &says {
        let say = json!({"type": "say", "id": id, "text": text});
        commands.send(AgentCommand::Send(say.to_string())).expect("sent");
    }
    let mut done = Vec::new();
    let mut first = None;
    let until = Instant::now() + Duration::from_secs(300);
    while done.len() < says.len() && Instant::now() < until {
        if let Ok(event) = events.recv_timeout(Duration::from_millis(20)) {
            match event["type"].as_str() {
                Some("say.first_audio") => {
                    first.get_or_insert(Instant::now());
                }
                Some("say.done") | Some("say.error") => done.push(event),
                _ => {}
            }
        }
    }
    // the last caption comes when its audio plays
    let until = Instant::now() + Duration::from_secs(60);
    let agent_lines = || -> Vec<String> {
        lock(&frames)
            .iter()
            .filter(|(_, frame)| frame["rtc"] == "caption" && frame["leg"] == "AG")
            .map(|(_, frame)| frame["text"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    while agent_lines().len() < says.len() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let calls_after_answer = local.calls.load(Ordering::SeqCst);
    // Assist's audio played through the room; a second more for any chunk of it the captions would have cut
    std::thread::sleep(Duration::from_secs(2));
    drop(person);
    commands.send(AgentCommand::Stop).expect("sent");
    assert_eq!(runner.join().expect("the bridge ended"), "stopped");
    stop.store(true, Ordering::Release);
    loop_thread.join().expect("the captions' loop ended");
    captions::stop(room);
    drop(media);
    let _ = std::fs::remove_dir_all(&scratch);

    let person_lines: Vec<String> = lock(&frames)
        .iter()
        .filter(|(_, frame)| frame["rtc"] == "caption" && frame["leg"] == "PH")
        .map(|(_, frame)| frame["text"].as_str().unwrap_or_default().to_string())
        .collect();
    println!(
        "M7 acceptance: Assist in a call, ml@device {:?} ({device}), ml@threads {}",
        settings.device, settings.threads
    );
    println!("  said {asked:?} and {aside:?}; the person's captions: {person_lines:?}");
    for (at, leg, text) in &heard_now {
        let after = spoken_end
            .iter()
            .rfind(|end| **end <= *at)
            .map_or(0, |end| at.duration_since(*end).as_millis());
        println!(
            "  heard from {leg} {after} ms after the phrase ended: {text:?} -> {:?}",
            moqui_llm::name::addressed(text, "Assist")
        );
    }
    println!(
        "  the answer's says: {:?}",
        says.iter().map(|(_, text)| text).collect::<Vec<_>>()
    );
    if let Some(first) = first {
        println!(
            "  first audio {} ms after the answer was said",
            first.duration_since(answered).as_millis()
        );
    }
    println!("  Assist's captions (its say text): {:?}", agent_lines());
    println!(
        "  speech to text calls: {} for the person's chunks, {} after Assist spoke",
        calls_after_answer,
        local.calls.load(Ordering::SeqCst) - calls_after_answer
    );
    assert_eq!(requests.len(), 1, "one request heard, the aside not: {heard_now:?}");
    assert!(
        requests[0].1.to_lowercase().contains("capital"),
        "the request after the name: {requests:?}"
    );
    assert!(
        done.iter()
            .all(|event| event["type"] == "say.done" && event["interrupted"] == false),
        "the answer was said: {done:?}"
    );
    assert_eq!(
        agent_lines(),
        says.iter().map(|(_, text)| text.clone()).collect::<Vec<_>>(),
        "Assist's captions are its say text"
    );
    assert_eq!(
        local.calls.load(Ordering::SeqCst),
        calls_after_answer,
        "Assist's own words were never sent to speech to text"
    );
}

/// Two calls whose legs have the same id (one is a paired node's) have each their own agent: a message or a stop reaches
/// the agent of the call it names.
#[test]
fn an_agent_is_found_by_its_call_and_leg() {
    let paired = moqui_core::edge::media::room_key(Some("agent-key-node"), "agent-key-call");
    let calls = ["agent-key-call", paired.as_str()];
    let inboxes = calls.map(|call| {
        let (commands, inbox) = mpsc::channel();
        lock(running()).insert(LegKey::new(call, "agent-key-leg"), commands);
        inbox
    });
    let got = |inbox: &Receiver<AgentCommand>| match inbox.try_recv() {
        Ok(AgentCommand::Send(message)) => message,
        Ok(AgentCommand::See(picture)) => format!("a picture of {}", picture.len()),
        Ok(AgentCommand::Stop) => "stop".to_string(),
        Err(_) => String::new(),
    };
    assert_eq!(see(calls[0], "agent-key-leg", vec![1, 2, 3]), Ok(()));
    assert_eq!(
        (got(&inboxes[0]), got(&inboxes[1])),
        ("a picture of 3".to_string(), String::new())
    );
    assert_eq!(send(calls[0], "agent-key-leg", &json!({"type": "clear"})), Ok(()));
    assert_eq!(got(&inboxes[0]), r#"{"type":"clear"}"#);
    stop(calls[1], "agent-key-leg");
    assert_eq!(got(&inboxes[1]), "stop");
    assert!(!is_running(calls[1], "agent-key-leg"));
    assert!(is_running(calls[0], "agent-key-leg"));
    stop(calls[0], "agent-key-leg");
    assert_eq!(got(&inboxes[0]), "stop");
}
