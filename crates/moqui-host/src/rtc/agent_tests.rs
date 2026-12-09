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
/// go to `rooms`.
fn fake_driver(commands: Receiver<Command>, rooms: Sender<Json>) {
    let mut sfu = Sfu::new(SfuConfig::default());
    let mut media = Media::default();
    loop {
        match commands.recv_timeout(Duration::from_millis(2)) {
            Ok(Command::Media(command)) => media.command(&mut sfu, Instant::now(), command),
            Ok(Command::ToRoom { frame, .. }) => {
                let _ = rooms.send(frame);
            }
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
        media.turn(&mut sfu, Instant::now());
    }
}

/// A media node for one test: the frames sent to the rooms' legs, and the driver to stop.
struct FakeMedia {
    rooms: Receiver<Json>,
    driver: Option<std::thread::JoinHandle<()>>,
}

impl FakeMedia {
    fn start() -> FakeMedia {
        let (tx, rx) = sync_channel(1_024);
        *lock(super::super::media()) = Some((super::super::next_generation(), tx));
        let (rooms_tx, rooms) = mpsc::channel();
        let driver = std::thread::spawn(move || fake_driver(rx, rooms_tx));
        FakeMedia {
            rooms,
            driver: Some(driver),
        }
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

/// Acceptance (plans/Machine-Learning.md §3 M6 "Done when", §4 "the voice agent on `local:`"): an agent leg on the
/// built-in worker, with the real Qwen3-ASR-0.6B bound to `transcribe-live` and Qwen3-TTS-0.6B-CustomVoice to `speak`,
/// in a call (the bridge, the room's real media on a stand-in driver, a person's leg playing 9.7 s of speech in real
/// time) produces `turn.final` and answers `say` with audio. It asserts only that; §2.7's targets (first audio within
/// 500 ms of `say`, `turn.final` within 1 s of the end of the turn, the speech keeping up as it plays) are measured and
/// printed, not asserted: M0b found CPU text to speech slower than real time (RTF about 1.6; Metal bf16 0.9), so on
/// the default server device (cpu) "keeping up" is expected to be missed. The models come from
/// `moqui_conf__ml__models_location` when set, else this checkout's `runtime/models` (`moqui_conf__ml__device` and
/// `moqui_conf__ml__threads` are read too); without them the test prints SKIPPED and passes, or fails when
/// `MOQUI_ACCEPT_REQUIRE_MODELS=1`. The worker runs without a meter here (no database). Run alone, once (the engine
/// is registered once a process):
/// `cargo test -p moqui-host --lib -- --ignored --nocapture --exact rtc::agent::tests::acceptance_the_voice_agent_on_local_with_the_qwen3_models`.
#[cfg(feature = "ml")]
#[test]
#[ignore = "acceptance: needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice"]
fn acceptance_the_voice_agent_on_local_with_the_qwen3_models() {
    use std::path::PathBuf;

    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::local::engine::BuiltIn;
    use moqui_llm::local::models::moqui_ml::session::EngineHooks;
    use moqui_llm::local::models::moqui_ml::store::Fetch;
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
        EngineHooks::default(),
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
    let (asr, tts) = (target(ASR), target(TTS));
    for model in [&asr, &tts] {
        let loading = Instant::now();
        engine
            .warm(&model.model, &Call::within(Duration::from_secs(300)))
            .unwrap_or_else(|error| panic!("{} did not load: {error}", model.model.name));
        println!("{} loaded in {} ms", model.model.name, loading.elapsed().as_millis());
    }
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
    let resolve_voices = Arc::clone(&voices);
    let bridge = super::super::worker::spawn(
        serde_json::Map::from_iter([("language".to_string(), json!("en"))]),
        Box::new(move |_| Ok(resolve_voices)),
        test_limits(),
    )
    .expect("the worker started");
    let room = "CS-AGENT-ACCEPT";
    let (commands, events, runner) = run_bridge(room, Box::new(bridge));
    sink_event(&events, "session.ready", Duration::from_secs(10));

    // the person: 9.7 s of speech at 48 kHz, one frame each 20 ms on a fixed schedule
    let opus = std::fs::read(repo.join("crates/moqui-ml/testdata/audio/fogg16k.opus")).expect("the speech file");
    let speech = moqui_audio::decode::decode_f32(&opus, 48_000, 30).expect("decoded");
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
        if let Ok(frame) = media.rooms.recv_timeout(Duration::from_millis(10)) {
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
        let Ok(frame) = media.rooms.recv_timeout(Duration::from_millis(10)) else {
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
    let _ = std::fs::remove_dir_all(&scratch);

    let texts: Vec<&str> = turns.iter().filter_map(|turn| turn["text"].as_str()).collect();
    let text = texts.join(" ");
    let (first_at, first) = first.expect("say.first_audio: the say was answered with audio");
    let (done_at, done) = done.expect("say.done");
    let audio_ms = done["audio_ms"].as_u64().unwrap_or(0);
    let made_ms = done_at.duration_since(said).as_millis();
    let first_ms = first_at.duration_since(said).as_millis();
    let mark = |met: bool| if met { "met" } else { "missed" };
    let device = moqui_llm::local::models::moqui_ml::device::device(settings.engine, settings.device).map_or_else(
        |error| format!("? ({error})"),
        |device| moqui_llm::local::models::moqui_ml::device::device_name(&device),
    );
    println!(
        "M6 acceptance: the voice agent on local:, ml@engine {}, ml@device {:?} ({device}), ml@threads {}",
        settings.engine, settings.device, settings.threads
    );
    println!("  heard ({spoken_ms} ms of speech, {} turns): {text:?}", turns.len());
    println!(
        "  the last turn.final {turn_after} ms after the speech ended (target <= 1000 ms: {}), the gate closing the \
         turn after 600 ms of silence; the text {} ms after it closed",
        mark(turn_after <= 1000),
        turn["took_ms"]
    );
    println!(
        "  first audio {first_ms} ms after say (worker {} ms; target <= 500 ms: {})",
        first["latency_ms"],
        mark(first_ms <= 500)
    );
    println!(
        "  speech: {audio_ms} ms of audio made in {made_ms} ms (RTF {:.2}; keeps up below 1: {})",
        made_ms as f64 / audio_ms.max(1) as f64,
        mark(made_ms as u64 <= audio_ms)
    );
    if let (Some((start, from)), Some((end, to))) = (play_start, play_end) {
        let wall = end.duration_since(start).as_millis() as u64;
        let played = to - from;
        println!(
            "  played: {played} ms of audio over {wall} ms in the call, {stalls} stalls, {} ms waiting (keeping up: {})",
            wall.saturating_sub(played),
            mark(stalls == 0)
        );
    } else {
        println!("  played: the play did not end within the test's wait");
    }
    assert!(!text.trim().is_empty(), "turn.final has the turn's words: {turns:?}");
    assert_eq!(done["type"], "say.done", "the say was spoken: {done}");
    assert_eq!(done["interrupted"], false);
    assert!(audio_ms > 1_000, "the answer's audio: {done}");
}

// ---------- acceptance: the assistant's name heard through local speech ----------

/// Acceptance (docs/ai/Assist.md "The assistant's name", plans/Machine-Learning.md §2.8 and §2.10): the wake word as
/// the real models hear it. Each phrase is spoken by Qwen3-TTS-0.6B-CustomVoice (`speak`, seeded so a run is the same
/// each time), cut as a caption is (a leg's 48 kHz frames through captions' gate, `voice::Chunker`), transcribed by
/// Qwen3-ASR-0.6B (`transcribe-live`), and the text is given to `moqui_llm::name::addressed` with the name "Pip": the
/// phrases addressed to Pip wake, the one that only begins with its letters does not. The texts heard are printed. The models and the variables are the voice agent's test's (above); without them it prints SKIPPED.
/// Run alone, once (the engine is registered once a process):
/// `cargo test -p moqui-host --lib -- --ignored --nocapture --exact rtc::agent::tests::acceptance_the_name_wakes_through_the_local_speech_models`.
#[cfg(feature = "ml")]
#[test]
#[ignore = "acceptance: needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice"]
fn acceptance_the_name_wakes_through_the_local_speech_models() {
    use std::path::PathBuf;

    use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use moqui_llm::local::engine::BuiltIn;
    use moqui_llm::local::models::moqui_ml::session::EngineHooks;
    use moqui_llm::local::models::moqui_ml::store::Fetch;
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
        EngineHooks::default(),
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
            .map(|chunk| transcribed(chunk))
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
