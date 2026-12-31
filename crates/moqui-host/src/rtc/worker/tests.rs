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

//! The built-in worker on the fake engine (`fake:stt` hears, `fake:tts` speaks), driven through its channels as the
//! bridge drives it, with synthetic 16 kHz audio sent as fast as it goes: tone bursts above the gate make turns,
//! `vad.start`/`vad.end` and `turn.final`; a say becomes 20 ms frames with `say.first_audio`, visemes and `say.done`;
//! speech during a say is barge-in (`clear`, `barge`, the say stopped and the queue dropped, nothing of it after the
//! clear); `hear` `barge` makes no turns; a refused session says why; the session's end stops a say at once. Also:
//! each sentence and turn metered and a spent quota refused, the node's cap on sessions, a long say paced to the play,
//! a barge after a say's audio was all made, a slow model's backlog joined, and a panicked thread ending the session.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use moqui_llm::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
use moqui_llm::local::{Call, LocalError, Segment, TranscribeStream, Transcript};
use moqui_llm::registry::Target;
use moqui_llm::speak::Speech;
use moqui_llm::speech::SpeechUse;
use serde_json::{json, Map, Value as Json};

use super::speaking::{sentences, shape, Visemes, MAX_SENTENCE_CHARS};
use super::speech::{Bound, Meter, Voices};
use super::*;

/// A model on the local endpoint, answered by the fake engine.
pub(crate) fn fake_target(name: &str, config: Json) -> Target {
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
}

/// The text the fake model hears in every turn.
const HEARD: &str = "hello agent";

/// Room for every test's sessions, its own count, the production pacing.
pub(crate) fn limits() -> Limits {
    Limits {
        legs: 100,
        running: Arc::new(AtomicUsize::new(0)),
        ahead: MAX_AHEAD,
    }
}

/// How a test's worker starts.
struct Setup {
    defaults: Map<String, Json>,
    /// The speaking model's `api-config`.
    tts: Json,
    /// More fields of `session.start`.
    fields: Json,
    meter: Option<Arc<dyn Meter>>,
    limits: Limits,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            defaults: Map::new(),
            tts: json!({}),
            fields: json!({}),
            meter: None,
            limits: limits(),
        }
    }
}

/// `session.start` with `fields`, to `bridge`.
pub(crate) fn start_session(bridge: &mut ChannelTransport, fields: Json) {
    let mut start = json!({"type": "session.start", "in_rate": IN_RATE, "out_rate": OUT_RATE});
    if let (Some(start), Json::Object(fields)) = (start.as_object_mut(), fields) {
        start.extend(fields);
    }
    bridge.send(Msg::Text(start.to_string())).expect("sent");
}

/// A worker on the fake engine, started.
fn start(setup: Setup) -> ChannelTransport {
    let Setup {
        defaults,
        tts,
        fields,
        meter,
        limits,
    } = setup;
    let resolve: Resolve = Box::new(move |options: &Options| {
        let hear = (options.hear == Hear::Turns).then(|| fake_target("fake:stt", json!({"text": HEARD})));
        let mut bound = Bound::new(hear, fake_target("fake:tts", tts));
        if let Some(meter) = meter {
            bound = bound.with_meter(meter);
        }
        Ok(Arc::new(bound) as Arc<dyn Voices>)
    });
    let mut bridge = spawn(defaults, resolve, limits).expect("the worker started");
    start_session(&mut bridge, fields);
    bridge
}

/// A worker on the fake engine (`tts` the speaking model's `api-config`), `fields` its `session.start`'s, started.
fn worker(defaults: Map<String, Json>, tts: Json, fields: Json) -> ChannelTransport {
    start(Setup {
        defaults,
        tts,
        fields,
        ..Setup::default()
    })
}

/// A worker on `voices`, started.
fn start_on(voices: Arc<dyn Voices>) -> ChannelTransport {
    let mut bridge = spawn(Map::new(), Box::new(move |_| Ok(voices)), limits()).expect("started");
    start_session(&mut bridge, json!({}));
    bridge
}

/// What the worker sent.
#[derive(Debug)]
pub(crate) enum Got {
    Event(Json),
    Audio,
}

impl Got {
    fn kind(&self) -> &str {
        match self {
            Got::Event(event) => event["type"].as_str().unwrap_or_default(),
            Got::Audio => "audio",
        }
    }
}

/// The worker's messages until `done` holds for the last one (or `wait` passes).
pub(crate) fn take_until(bridge: &mut ChannelTransport, wait: Duration, done: impl Fn(&Got) -> bool) -> Vec<Got> {
    let until = Instant::now() + wait;
    let mut got = Vec::new();
    while Instant::now() < until {
        match bridge.recv_timeout(Duration::from_millis(20)) {
            Received::Msg(Msg::Text(text)) => got.push(Got::Event(serde_json::from_str(&text).expect("JSON"))),
            Received::Msg(Msg::Binary(bytes)) => {
                assert_eq!(bytes.len(), 1 + 2 * OUT_FRAME, "a 20 ms frame at 24 kHz");
                got.push(Got::Audio);
            }
            Received::Empty => continue,
            Received::Closed => break,
        }
        if got.last().is_some_and(&done) {
            return got;
        }
    }
    got
}

pub(crate) fn is(kind: &'static str) -> impl Fn(&Got) -> bool {
    move |got| got.kind() == kind
}

pub(crate) fn kinds(got: &[Got]) -> Vec<&str> {
    got.iter().map(Got::kind).filter(|kind| *kind != "audio").collect()
}

pub(crate) fn event<'a>(got: &'a [Got], kind: &str) -> &'a Json {
    got.iter()
        .find_map(|got| match got {
            Got::Event(event) if event["type"] == kind => Some(event),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {kind} in {got:?}"))
}

/// `n` frames of 16 kHz audio: a loud tone, or silence.
pub(crate) fn send_frames(bridge: &mut ChannelTransport, n: usize, loud: bool) {
    for _ in 0..n {
        let frame: Vec<i16> = (0..320)
            .map(|at| {
                if loud {
                    (8_000.0 * (at as f32 * 0.2).sin()) as i16
                } else {
                    0
                }
            })
            .collect();
        bridge.send(Msg::Binary(pcm_message(&frame))).expect("sent");
    }
}

fn say(bridge: &mut ChannelTransport, id: &str, text: &str) {
    bridge
        .send(Msg::Text(json!({"type": "say", "id": id, "text": text}).to_string()))
        .expect("sent");
}

const LONG: &str = "This sentence is long enough that the fake model takes a good while to speak all of it out loud. \
                    And this is a second sentence of the same kind, which it should never reach.";

#[test]
fn a_tone_burst_with_a_pause_is_a_turn_with_its_text() {
    let mut bridge = worker(Map::new(), json!({}), json!({"language": "en"}));
    let ready = take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    assert_eq!(
        event(&ready, "session.ready"),
        &json!({"type": "session.ready", "hear": "turns", "transcribe": "local (fake:stt)", "speak": "local (fake:tts)"})
    );
    // 200 ms of silence, 500 ms of speech, 700 ms of silence
    send_frames(&mut bridge, 10, false);
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("turn.final"));
    assert_eq!(kinds(&got), ["vad.start", "vad.end", "turn.final"]);
    assert_eq!(event(&got, "vad.start")["start_ms"], 200);
    assert_eq!(event(&got, "vad.end")["start_ms"], 200);
    assert_eq!(
        event(&got, "vad.end")["end_ms"],
        700,
        "the end of the speech, before the pause"
    );
    let turn = event(&got, "turn.final");
    assert_eq!((&turn["text"], &turn["language"]), (&json!(HEARD), &json!("en")));
    assert_eq!((&turn["start_ms"], &turn["end_ms"]), (&json!(200), &json!(700)));
    assert!(turn["took_ms"].as_u64().is_some());
    // a click (100 ms) is no turn
    send_frames(&mut bridge, 5, true);
    send_frames(&mut bridge, 35, false);
    assert!(take_until(&mut bridge, Duration::from_millis(300), |_| false).is_empty());
}

#[test]
fn a_say_is_spoken_sentence_by_sentence_in_20_ms_frames() {
    let mut bridge = worker(Map::new(), json!({}), json!({}));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "Hello there. How are you?");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    // each sentence 12 characters: 0.72 s of fake speech, 36 frames
    let audio = got.iter().filter(|got| matches!(got, Got::Audio)).count();
    assert_eq!(audio, 72);
    assert_eq!(got[0].kind(), "audio", "say.first_audio follows the first frame");
    assert_eq!(got[1].kind(), "say.first_audio");
    let first = event(&got, "say.first_audio");
    assert_eq!((&first["id"], &first["from_ms"]), (&json!("s1"), &json!(0)));
    assert!(first["latency_ms"].as_u64().is_some());
    assert_eq!(
        event(&got, "say.done"),
        &json!({"type": "say.done", "id": "s1", "interrupted": false, "audio_ms": 1440})
    );
    let visemes: Vec<&Json> = got
        .iter()
        .filter_map(|got| match got {
            Got::Event(event) if event["type"] == "say.visemes" => Some(event),
            _ => None,
        })
        .collect();
    // a cue at each 200 ms event's start; the fake tone is loud, so wide open throughout
    assert_eq!(visemes.len(), 8);
    assert_eq!(
        visemes[0],
        &json!({"type": "say.visemes", "id": "s1", "from_ms": 0, "cues": [[0, "D"]]})
    );
    assert_eq!(visemes[7]["from_ms"], 1400);
    // the out clock goes on from the last say
    say(&mut bridge, "s2", "Bye.");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    assert_eq!(event(&got, "say.first_audio")["from_ms"], 1440);
}

#[test]
fn speech_during_a_say_is_barge_in_and_stops_it_and_the_queue() {
    // a slow model: 40 ms for each 80 ms frame, so the say is still being made when the person speaks
    let mut bridge = worker(Map::new(), json!({"frame_ms": 40}), json!({}));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", LONG);
    say(&mut bridge, "s2", "Never spoken.");
    take_until(&mut bridge, Duration::from_secs(5), is("say.first_audio"));
    send_frames(&mut bridge, 20, true);
    let got = take_until(
        &mut bridge,
        Duration::from_secs(5),
        |got| matches!(got, Got::Event(event) if event["type"] == "say.done" && event["id"] == "s2"),
    );
    let after_clear: Vec<&str> = got
        .iter()
        .skip_while(|got| got.kind() != "clear")
        .map(Got::kind)
        .collect();
    assert_eq!(
        after_clear,
        ["clear", "barge", "say.done", "say.done"],
        "no frame of the say after the clear: {got:?}"
    );
    assert!(kinds(&got).contains(&"vad.start"));
    assert_eq!(event(&got, "barge")["id"], "s1");
    assert_eq!(event(&got, "barge")["start_ms"], 0);
    let done: Vec<&Json> = got
        .iter()
        .filter_map(|got| match got {
            Got::Event(event) if event["type"] == "say.done" => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!((&done[0]["id"], &done[0]["interrupted"]), (&json!("s1"), &json!(true)));
    assert!(
        done[0]["audio_ms"].as_u64().is_some_and(|ms| ms > 0),
        "some of it was sent"
    );
    assert_eq!(
        done[1],
        &json!({"type": "say.done", "id": "s2", "interrupted": true, "audio_ms": 0})
    );
    // the person's turn goes on to its end and is heard
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("turn.final"));
    assert_eq!(event(&got, "turn.final")["text"], HEARD);
    // a say after the barge is spoken
    say(&mut bridge, "s3", "Yes?");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    assert_eq!(event(&got, "say.done")["interrupted"], false);
}

#[test]
fn hear_barge_makes_no_turns_but_barges_in() {
    let defaults = url_options("local:?hear=barge").expect("a local URL");
    let mut bridge = worker(defaults, json!({"frame_ms": 40}), json!({}));
    let ready = take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    assert_eq!(event(&ready, "session.ready")["hear"], "barge");
    assert_eq!(event(&ready, "session.ready")["transcribe"], Json::Null);
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_millis(500), |_| false);
    assert_eq!(kinds(&got), ["vad.start", "vad.end"], "no turn.final");
    say(&mut bridge, "s1", LONG);
    take_until(&mut bridge, Duration::from_secs(5), is("say.first_audio"));
    send_frames(&mut bridge, 20, true);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    assert!(kinds(&got).ends_with(&["clear", "barge", "say.done"]), "{got:?}");
}

#[test]
fn a_clear_stops_the_say_without_a_barge_and_the_session_end_stops_at_once() {
    let mut bridge = worker(Map::new(), json!({"frame_ms": 40}), json!({}));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", LONG);
    take_until(&mut bridge, Duration::from_secs(5), is("say.first_audio"));
    bridge
        .send(Msg::Text(json!({"type": "clear"}).to_string()))
        .expect("sent");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    let after: Vec<&str> = got
        .iter()
        .skip_while(|got| got.kind() != "clear")
        .map(Got::kind)
        .collect();
    assert_eq!(after, ["clear", "say.done"]);
    assert_eq!(event(&got, "say.done")["interrupted"], true);
    // the session ends mid-say: the worker stops speaking and lets go at once
    say(&mut bridge, "s2", LONG);
    take_until(&mut bridge, Duration::from_secs(5), is("say.first_audio"));
    let ended = Instant::now();
    bridge
        .send(Msg::Text(json!({"type": "session.end"}).to_string()))
        .expect("sent");
    while !matches!(bridge.recv_timeout(Duration::from_millis(50)), Received::Closed) {
        assert!(ended.elapsed() < Duration::from_secs(2), "the worker did not stop");
    }
}

#[test]
fn a_session_without_its_models_or_with_bad_options_is_refused() {
    let resolve: Resolve = Box::new(|_: &Options| {
        Err(SpeechError::new(
            "notConfigured",
            "no model is bound to the transcribe-live feature",
        ))
    });
    let mut bridge = spawn(Map::new(), resolve, limits()).expect("started");
    start_session(&mut bridge, json!({}));
    let got = take_until(&mut bridge, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "notConfigured");
    assert_eq!(bridge.recv_timeout(Duration::from_secs(2)), Received::Closed);

    let mut bridge = worker(Map::new(), json!({}), json!({"hear": "everything"}));
    let got = take_until(&mut bridge, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "invalid");
    let mut bridge = worker(Map::new(), json!({}), json!({"in_rate": 8000}));
    let got = take_until(&mut bridge, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "invalid");
}

#[test]
fn a_sentence_that_fails_ends_the_say_with_say_error() {
    let mut bridge = worker(Map::new(), json!({"fail": true}), json!({}));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "Hello.");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.error"));
    let error = event(&got, "say.error");
    assert_eq!((&error["id"], &error["error"]), (&json!("s1"), &json!("failed")));
    assert!(!got.iter().any(|got| got.kind() == "say.done"));
}

#[test]
fn local_urls_and_session_options_read() {
    assert_eq!(url_options("local:"), Ok(Map::new()));
    let options = url_options("local:?hear=barge&voice=ryan").expect("read");
    assert_eq!(options.get("hear"), Some(&json!("barge")));
    assert_eq!(url_options("local:x?hear=barge"), Err("badUrl"));
    assert_eq!(url_options("ws://h/x"), Err("badUrl"));
    let mut fields = options;
    fields.insert("speed".to_string(), json!("1.5"));
    fields.insert("language".to_string(), json!("de"));
    assert_eq!(
        Options::read(&fields),
        Ok(Options {
            hear: Hear::Barge,
            language: Some("de".to_string()),
            voice: Some("ryan".to_string()),
            speed: Some(1.5)
        })
    );
    for (name, bad) in [
        ("speed", json!("fast")),
        ("speed", json!(9)),
        ("speed", json!("0.1")),
        ("language", json!("en us!")),
        ("voice", json!("../ryan")),
    ] {
        let mut fields = fields.clone();
        fields.insert(name.to_string(), bad.clone());
        assert_eq!(
            Options::read(&fields).map_err(|error| error.code),
            Err("invalid"),
            "{name} {bad}"
        );
    }
}

#[test]
fn text_is_cut_into_sentences() {
    assert_eq!(
        sentences("Hello there. How are you?\nFine! v1.2 is \"out.\" 好的。谢谢"),
        [
            "Hello there.",
            "How are you?",
            "Fine!",
            "v1.2 is \"out.\"",
            "好的。",
            "谢谢"
        ]
    );
    assert!(sentences("  \n ").is_empty());
    let long = format!("{}, {}", "word ".repeat(70), "more ".repeat(30));
    let pieces = sentences(&long);
    assert!(pieces.iter().all(|piece| piece.chars().count() <= MAX_SENTENCE_CHARS));
    assert!(pieces[0].ends_with(','), "cut at the comma: {pieces:?}");
}

#[test]
fn mouth_shapes_follow_the_energy() {
    let tone = |amplitude: f32| -> Vec<i16> {
        (0..OUT_FRAME)
            .map(|at| (amplitude * (at as f32 * 0.3).sin()) as i16)
            .collect()
    };
    assert_eq!(shape(&[0; OUT_FRAME]), "X");
    assert_eq!(shape(&tone(400.0)), "B");
    assert_eq!(shape(&tone(2_000.0)), "C");
    assert_eq!(shape(&tone(12_000.0)), "D");
    let mut visemes = Visemes::default();
    assert_eq!(visemes.push(0, &tone(12_000.0)), None);
    assert_eq!(visemes.push(20, &tone(12_000.0)), None);
    assert_eq!(visemes.push(40, &[0; OUT_FRAME]), None);
    assert_eq!(visemes.flush(), Some(vec![(0, "D"), (40, "X")]));
    assert_eq!(visemes.flush(), None);
}

/// A meter that keeps what it is told, and refuses once spent.
#[derive(Default)]
struct TestMeter {
    calls: Mutex<Vec<(String, SpeechUse, bool)>>,
    spent: AtomicBool,
}

impl Meter for TestMeter {
    fn check(&self) -> Result<(), SpeechError> {
        if self.spent.load(Ordering::SeqCst) {
            Err(SpeechError::new("quotaExceeded", "the token quota is used up"))
        } else {
            Ok(())
        }
    }

    fn record(&self, target: &Target, used: SpeechUse, _took: Duration, outcome: Result<(), &SpeechError>) {
        lock(&self.calls).push((target.model.name.clone(), used, outcome.is_ok()));
    }
}

#[test]
fn each_sentence_and_turn_is_metered_and_a_spent_quota_is_refused() {
    let meter = Arc::new(TestMeter::default());
    let mut bridge = start(Setup {
        meter: Some(Arc::clone(&meter) as Arc<dyn Meter>),
        ..Setup::default()
    });
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "Hello there. How are you?");
    take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 35, false);
    take_until(&mut bridge, Duration::from_secs(5), is("turn.final"));
    assert_eq!(
        *lock(&meter.calls),
        [
            (
                "fake:tts".to_string(),
                SpeechUse::Spoken {
                    chars: 12,
                    audio_ms: 720
                },
                true
            ),
            (
                "fake:tts".to_string(),
                SpeechUse::Spoken {
                    chars: 12,
                    audio_ms: 720
                },
                true
            ),
            (
                "fake:stt".to_string(),
                SpeechUse::Heard {
                    audio_ms: 700,
                    chars: HEARD.len()
                },
                true
            ),
        ],
        "a call per sentence and per turn (the turn's audio from its start to 200 ms into the pause that ended it)"
    );
    // spent mid-session: a say and a turn are refused, and nothing more is metered
    meter.spent.store(true, Ordering::SeqCst);
    say(&mut bridge, "s2", "Hello.");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.error"));
    assert_eq!(event(&got, "say.error")["error"], "quotaExceeded");
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("ignored"));
    assert_eq!(event(&got, "ignored")["error"], "quotaExceeded");
    assert_eq!(lock(&meter.calls).len(), 3);
    // a session of a spent principal does not start
    let mut bridge = start(Setup {
        meter: Some(meter as Arc<dyn Meter>),
        ..Setup::default()
    });
    let got = take_until(&mut bridge, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "quotaExceeded");
}

#[test]
fn a_node_runs_at_most_its_cap_of_sessions() {
    let shared = Limits { legs: 1, ..limits() };
    let mut first = start(Setup {
        limits: shared.clone(),
        ..Setup::default()
    });
    take_until(&mut first, Duration::from_secs(5), is("session.ready"));
    let mut second = start(Setup {
        limits: shared.clone(),
        ..Setup::default()
    });
    let got = take_until(&mut second, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "busy");
    // the first ends: its place is free again
    first
        .send(Msg::Text(json!({"type": "session.end"}).to_string()))
        .expect("sent");
    while !matches!(first.recv_timeout(Duration::from_millis(50)), Received::Closed) {}
    let mut third = start(Setup {
        limits: shared,
        ..Setup::default()
    });
    take_until(&mut third, Duration::from_secs(5), is("session.ready"));
}

#[test]
fn a_long_say_waits_for_the_play_between_sentences() {
    // a fast model and a bound of 300 ms ahead: four sentences of 720 ms each go out as the play catches up
    let mut bridge = start(Setup {
        limits: Limits {
            ahead: Duration::from_millis(300),
            ..limits()
        },
        ..Setup::default()
    });
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    let said = Instant::now();
    say(
        &mut bridge,
        "s1",
        "Hello there. How are you? Fine, thanks. Bye for now.",
    );
    let got = take_until(&mut bridge, Duration::from_secs(10), is("say.done"));
    let took = said.elapsed();
    let frames = got.iter().filter(|got| matches!(got, Got::Audio)).count();
    assert_eq!(event(&got, "say.done")["audio_ms"], json!(frames * 20));
    // the last sentence starts when no more than 300 ms of the first three's audio is left to play
    assert!(took >= Duration::from_millis(1_500), "paced: {took:?}");
    assert!(took < Duration::from_millis(4_000), "not held longer: {took:?}");
}

#[test]
fn speech_after_a_say_was_all_made_but_still_plays_barges_in_on_it() {
    let mut bridge = worker(Map::new(), json!({}), json!({}));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "Hello there, how are you today?");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("say.done"));
    assert_eq!(event(&got, "say.done")["interrupted"], false, "all of it was made");
    // its 1.8 s of audio is still playing
    send_frames(&mut bridge, 20, true);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("barge"));
    assert_eq!(kinds(&got), ["vad.start", "clear", "barge"]);
    assert_eq!(event(&got, "barge")["id"], "s1", "the barge names the say it cut");
}

/// Voices for the tests of a slow stream and a broken model.
struct Scripted {
    pushes: Arc<Mutex<Vec<usize>>>,
    panics: bool,
}

/// A stream that takes 40 ms for each push.
struct SlowStream(Arc<Mutex<Vec<usize>>>);

impl TranscribeStream for SlowStream {
    fn push(&mut self, pcm16k: &[f32], _call: &Call<'_>) -> Result<Option<String>, LocalError> {
        std::thread::sleep(Duration::from_millis(40));
        lock(&self.0).push(pcm16k.len());
        Ok(None)
    }

    fn finish(self: Box<Self>, _call: &Call<'_>) -> Result<Transcript, LocalError> {
        Ok(Transcript {
            language: None,
            segments: vec![Segment {
                start: 0.0,
                end: 0.0,
                text: "slow".to_string(),
                words: Vec::new(),
            }],
        })
    }
}

impl Voices for Scripted {
    fn open_hearing(
        &self,
        _language: Option<&str>,
        _call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, SpeechError> {
        Ok(Box::new(SlowStream(Arc::clone(&self.pushes))))
    }

    fn speak(
        &self,
        _speech: &Speech<'_>,
        _on_frame: &mut dyn FnMut(&[f32]) -> bool,
        _call: &Call<'_>,
    ) -> Result<u64, SpeechError> {
        assert!(!self.panics, "a broken model");
        Ok(0)
    }

    fn labels(&self) -> (Option<String>, String) {
        (Some("scripted".to_string()), "scripted".to_string())
    }
}

#[test]
fn a_slow_model_s_backlog_of_pushes_goes_as_one() {
    let pushes = Arc::new(Mutex::new(Vec::new()));
    let mut bridge = start_on(Arc::new(Scripted {
        pushes: Arc::clone(&pushes),
        panics: false,
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("turn.final"));
    assert_eq!(event(&got, "turn.final")["text"], "slow");
    let pushes = lock(&pushes).clone();
    assert_eq!(
        pushes.iter().sum::<usize>(),
        35 * 320,
        "the turn from its start to 200 ms into the pause; the rest of the pause is held back"
    );
    assert_eq!(
        pushes.last(),
        Some(&0),
        "then the text asked for at the pause: {pushes:?}"
    );
    assert!(
        pushes.len() < 11,
        "11 pushes of 100 ms joined while the model was busy: {pushes:?}"
    );
}

/// At 200 ms into a pause the stream is asked for its text, so the turn's end (600 ms in) finds it done; when the
/// speaker goes on, the quiet held back since is pushed with what follows, and the next pause asks again.
#[test]
fn a_pause_asks_for_the_text_and_holds_back_the_quiet_until_the_speaker_goes_on() {
    let pushes = Arc::new(Mutex::new(Vec::new()));
    let mut bridge = start_on(Arc::new(Scripted {
        pushes: Arc::clone(&pushes),
        panics: false,
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    send_frames(&mut bridge, 25, true);
    send_frames(&mut bridge, 15, false);
    send_frames(&mut bridge, 10, true);
    send_frames(&mut bridge, 35, false);
    let got = take_until(&mut bridge, Duration::from_secs(5), is("turn.final"));
    assert_eq!(event(&got, "turn.final")["text"], "slow");
    let pushes = lock(&pushes).clone();
    assert_eq!(
        pushes.iter().sum::<usize>(),
        (25 + 15 + 10 + 10) * 320,
        "the first pause whole (the speaker went on), the second to 200 ms: {pushes:?}"
    );
    assert_eq!(
        pushes.iter().filter(|n| **n == 0).count(),
        2,
        "asked at each pause: {pushes:?}"
    );
    assert_eq!(pushes.last(), Some(&0));
}

#[test]
fn a_panicked_speaking_thread_ends_the_session() {
    let mut bridge = start_on(Arc::new(Scripted {
        pushes: Arc::default(),
        panics: true,
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "Hello.");
    let got = take_until(&mut bridge, Duration::from_secs(5), is("session.error"));
    assert_eq!(event(&got, "session.error")["error"], "failed");
}

/// Voices whose speech takes `per_frame` to make a 20 ms frame, in pushes of four after a first push of one (as
/// Qwen3-TTS's `first_push_frames` 1 and `push_frames` 4), 70 ms of audio a character of text.
struct Paced {
    per_frame: Duration,
}

impl Voices for Paced {
    fn open_hearing(
        &self,
        _language: Option<&str>,
        _call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, SpeechError> {
        Ok(Box::new(SlowStream(Arc::default())))
    }

    fn speak(
        &self,
        speech: &Speech<'_>,
        on_frame: &mut dyn FnMut(&[f32]) -> bool,
        _call: &Call<'_>,
    ) -> Result<u64, SpeechError> {
        let frames = (speech.text.chars().count() as f64 * 3.5).round() as usize;
        let mut made = 0;
        while made < frames {
            let push = if made == 0 { 1 } else { 4.min(frames - made) };
            std::thread::sleep(self.per_frame * push as u32);
            let pcm = vec![0.3f32; push * OUT_FRAME];
            made += push;
            if !on_frame(&pcm) {
                break;
            }
        }
        Ok(made as u64)
    }

    fn labels(&self) -> (Option<String>, String) {
        (Some("paced".to_string()), "paced".to_string())
    }
}

/// The arrival of each audio frame and the events, until `say.done`.
fn audio_times(bridge: &mut ChannelTransport, wait: Duration) -> (Vec<Instant>, Vec<Json>) {
    let until = Instant::now() + wait;
    let (mut frames, mut events) = (Vec::new(), Vec::new());
    while Instant::now() < until {
        match bridge.recv_timeout(Duration::from_millis(5)) {
            Received::Msg(Msg::Binary(_)) => frames.push(Instant::now()),
            Received::Msg(Msg::Text(text)) => {
                let event: Json = serde_json::from_str(&text).expect("JSON");
                let done = event["type"] == "say.done";
                events.push(event);
                if done {
                    break;
                }
            }
            Received::Empty => continue,
            Received::Closed => break,
        }
    }
    (frames, events)
}

/// The most a frame came after its time in a play that starts with the first frame and goes on at real time.
fn worst_lateness(frames: &[Instant]) -> Duration {
    let start = frames[0];
    frames
        .iter()
        .enumerate()
        .map(|(i, at)| at.saturating_duration_since(start + Duration::from_millis(i as u64 * 20)))
        .max()
        .unwrap_or_default()
}

const SENTENCE: &str = "The numbers are in, and they look good.";

#[test]
fn a_slow_model_s_sentence_is_held_until_it_plays_without_a_gap() {
    // 30 ms to make 20 ms of audio (rtf 1.5): sent as made, a 2.7 s sentence would fall 1.4 s behind its play
    let mut bridge = start_on(Arc::new(Paced {
        per_frame: Duration::from_millis(30),
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    let said = Instant::now();
    say(&mut bridge, "s1", SENTENCE);
    let (frames, events) = audio_times(&mut bridge, Duration::from_secs(20));
    let done = events.iter().find(|e| e["type"] == "say.done").expect("say.done");
    assert_eq!(done["interrupted"], false);
    assert_eq!(done["audio_ms"], json!(frames.len() * 20));
    let late = worst_lateness(&frames);
    assert!(late < Duration::from_millis(400), "a gap in the play: {late:?}");
    // the lead (about a third of the sentence at rtf 1.5) came first
    let first = frames[0].duration_since(said);
    assert!(first > Duration::from_millis(700), "held: {first:?}");
    let latency = events
        .iter()
        .find(|e| e["type"] == "say.first_audio")
        .expect("first audio")["latency_ms"]
        .as_u64()
        .unwrap();
    assert!(latency >= 700, "say.first_audio counts the lead: {latency}");
}

#[test]
fn a_fast_model_s_sentence_is_not_held_once_measured() {
    // 15 ms a frame (rtf 0.75): the session's first sentence waits for its measure (the first push and one of four
    // after it, 75 ms), the next for nothing but its first push (15 ms)
    let mut bridge = start_on(Arc::new(Paced {
        per_frame: Duration::from_millis(15),
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    let said = Instant::now();
    say(&mut bridge, "s1", SENTENCE);
    let (frames, _) = audio_times(&mut bridge, Duration::from_secs(10));
    let first = frames[0].duration_since(said);
    assert!(first >= Duration::from_millis(60), "measured first: {first:?}");
    let said = Instant::now();
    say(&mut bridge, "s2", SENTENCE);
    let (frames, _) = audio_times(&mut bridge, Duration::from_secs(10));
    let first = frames[0].duration_since(said);
    assert!(first < Duration::from_millis(50), "not held: {first:?}");
}

#[test]
fn a_slow_model_s_later_sentences_follow_without_a_silence() {
    // the first sentence's lead covers the say, within the bound ahead: the second needs no wait of its own
    let mut bridge = start_on(Arc::new(Paced {
        per_frame: Duration::from_millis(30),
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", "The numbers are in. They look good.");
    let (frames, events) = audio_times(&mut bridge, Duration::from_secs(20));
    assert_eq!(
        events.iter().find(|e| e["type"] == "say.done").expect("say.done")["interrupted"],
        false
    );
    let late = worst_lateness(&frames);
    assert!(
        late < Duration::from_millis(400),
        "a gap between the sentences: {late:?}"
    );
}

#[test]
fn a_clear_drops_the_frames_held_for_the_lead() {
    let mut bridge = start_on(Arc::new(Paced {
        per_frame: Duration::from_millis(40),
    }));
    take_until(&mut bridge, Duration::from_secs(5), is("session.ready"));
    say(&mut bridge, "s1", SENTENCE);
    std::thread::sleep(Duration::from_millis(400));
    bridge
        .send(Msg::Text(json!({"type": "clear"}).to_string()))
        .expect("sent");
    let (frames, events) = audio_times(&mut bridge, Duration::from_secs(10));
    assert!(frames.is_empty(), "nothing held went out: {}", frames.len());
    let done = events.iter().find(|e| e["type"] == "say.done").expect("say.done");
    assert_eq!(done["interrupted"], true);
    assert_eq!(done["audio_ms"], 0);
}

/// A leg's rows are written in the scope of its call's owner, on the pool's thread, and the next job there has none.
#[test]
fn a_leg_s_calls_are_kept_for_the_owner_of_its_room() {
    use moqui_core::edge::{media::room_owner, owner};

    static WRITTEN: std::sync::Mutex<Vec<(String, Option<owner::Owner>)>> = std::sync::Mutex::new(Vec::new());
    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let factory = context.factory();
    for room in ["CALL1", "local-a\u{1f}CALL2", "CALL3"] {
        let meter = super::speech::FactoryMeter {
            factory: Arc::clone(factory),
            user: None,
            owner: room_owner(room),
            client: room.to_string(),
            write: |_, call| {
                WRITTEN
                    .lock()
                    .unwrap()
                    .push((call.client_id.to_string(), owner::scoped()));
            },
        };
        let used = SpeechUse::Heard {
            audio_ms: 100,
            chars: 5,
        };
        meter.record(&fake_target("fake:stt", json!({})), used, Duration::ZERO, Ok(()));
    }
    let until = Instant::now() + Duration::from_secs(10);
    while WRITTEN.lock().unwrap().len() < 3 {
        assert!(Instant::now() < until, "the rows are written");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut written = WRITTEN.lock().unwrap().clone();
    written.sort_by(|a, b| a.0.cmp(&b.0));
    let owners: Vec<_> = written.into_iter().map(|(_, owner)| owner.unwrap()).collect();
    assert_eq!(
        owners,
        [owner::Owner::Own, owner::Owner::Own, owner::Owner::paired("local-a")]
    );
}
