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

//! Sessions running tiny model scripts written here, with only `ec.logger` and plain JavaScript, and the engine's
//! bounds around them.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::hardware::Memory;
use crate::js::LogLevel;
use crate::store::need::Need;
use crate::store::scratch::Scratch;

const EMBED: &str = r"
function load(weights, conf) {
  ec.logger.info('loading ' + Object.keys(weights.files).join(',') + ' from ' + weights.dir);
  return {dims: conf.dims, calls: 0};
}
function embed(model, texts, opts) {
  model.calls++;
  if (texts[0] === 'throw') throw new RangeError('no such text');
  if (texts[0] === 'loop') for (;;) {}
  if (texts[0] === 'panic') ec.logger.error('panic now');
  if (texts[0] === 'short') return [new Float32Array(2)];
  const sign = opts.kind === 'query' ? 1 : -1;
  return texts.map((t) => {
    const v = new Float32Array(model.dims);
    for (let j = 0; j < model.dims; j++) v[j] = sign * (t.length + j + model.calls / 10);
    return v;
  });
}
;({load, embed})
";

/// Lines the scripts logged; a line `panic now` panics in the native logger (a native call that fails hard).
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn hooks(&self, available: Option<u64>) -> EngineHooks {
        let lines = Arc::clone(&self.0);
        EngineHooks {
            logger: Arc::new(move |model, level, text| {
                assert!(text != "panic now", "the native logger was asked to panic");
                lines.lock().expect("log").push(format!("{model} {level:?} {text}"));
            }),
            memory: Arc::new(move |_| Memory {
                total_bytes: Some(64 << 30),
                available_bytes: available,
            }),
            ..EngineHooks::default()
        }
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().expect("log").clone()
    }
}

/// A time past the idle unload of [`config`]'s.
fn past_idle() -> Instant {
    Instant::now() + Duration::from_secs((config().idle_unload_minutes + 1) * 60)
}

fn config() -> EngineConfig {
    EngineConfig {
        max_concurrent: 2,
        threads: 2,
        device: crate::device::DeviceKind::Cpu,
        call_timeout: Duration::from_secs(10),
        stop_grace: Duration::from_millis(100),
        queue_timeout: Duration::from_secs(10),
        heap_floor_mb: 64,
        ..EngineConfig::default()
    }
}

fn spec(scratch: &Scratch, id: &str, mode: Mode, script: &str, need_mb: u64) -> ModelSpec {
    let path = scratch.write(&format!("{id}.js"), script.as_bytes());
    scratch.write(&format!("models/{id}/config.json"), b"{}");
    ModelSpec {
        id: id.to_string(),
        mode,
        script: path,
        settings: serde_json::json!({"dims": 3}),
        dir: scratch.path().join("models").join(id),
        files: vec!["config.json".to_string()],
        script_sha256: None,
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: need_mb * 1024 * 1024,
            working_bytes: 1024 * 1024,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    }
}

/// Waits until no session is held, loading or releasing (a release finishes on the session's thread).
fn settled(engine: &Engine) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while engine.loaded().iter().any(|m| m.busy > 0) {
        assert!(
            Instant::now() < deadline,
            "a release did not finish: {:?}",
            engine.loaded()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn embed(session: &Session, texts: &[&str]) -> Result<Vec<Vec<f32>>, SessionError> {
    match session.call(Request::Embed {
        texts: texts.iter().map(|t| (*t).to_string()).collect(),
        kind: EmbedKind::Query,
    })? {
        Response::Embeddings(vectors) => Ok(vectors),
        other => panic!("not embeddings: {other:?}"),
    }
}

#[test]
fn an_embed_session_loads_once_and_answers_float_vectors() {
    let scratch = Scratch::new("embed");
    let log = Log::default();
    let engine = Engine::new(config(), log.hooks(None));
    let model = spec(&scratch, "tiny-embed", Mode::Embed, EMBED, 1);
    let session = engine.open(&model, "caller-a", serde_json::json!({})).expect("opens");
    assert_eq!(
        embed(&session, &["ab", "abcd"]).expect("embeds"),
        [vec![2.1, 3.1, 4.1], vec![4.1, 5.1, 6.1]]
    );
    let second = embed(&session, &["x"]).expect("again");
    assert_eq!(second, [vec![1.2, 2.2, 3.2]], "the model object lives across calls");
    let document = session
        .call(Request::Embed {
            texts: vec!["x".to_string()],
            kind: EmbedKind::Document,
        })
        .expect("document");
    assert_eq!(document, Response::Embeddings(vec![vec![-1.3, -2.3, -3.3]]));
    let lines = log.lines();
    assert_eq!(lines.len(), 1, "load ran once: {lines:?}");
    assert!(
        lines[0].starts_with("tiny-embed Info loading config.json from "),
        "{lines:?}"
    );
    // A request of another mode, and a result of the wrong shape, are contract errors naming the model and mode.
    let wrong = session
        .call(Request::Speak {
            text: "hi".to_string(),
            voice: None,
            rate: None,
        })
        .expect_err("not tts");
    assert!(matches!(wrong.kind, ErrorKind::Contract(_)), "{wrong}");
    assert!(
        wrong
            .to_string()
            .starts_with("model 'tiny-embed' (embed): 'speak' is not"),
        "{wrong}"
    );
    let short = embed(&session, &["short", "b"]).expect_err("one vector for two");
    assert!(short.to_string().contains("1 vectors for 2 texts"), "{short}");
    // Let go, the session stays loaded for the next caller, its model made fresh by `load` (the script has no
    // `reset`): the next caller does not see the last one's state.
    drop(session);
    settled(&engine);
    assert_eq!(engine.loaded()[0].idle, 1);
    assert_eq!(log.lines().len(), 2, "load ran again at the release: {:?}", log.lines());
    let again = engine.open(&model, "caller-b", serde_json::json!({})).expect("reopens");
    assert_eq!(embed(&again, &["x"]).expect("fresh"), [vec![1.1, 2.1, 3.1]]);
    assert_eq!(log.lines().len(), 2, "reuse itself does not load");
    drop(again);
    settled(&engine);
    assert_eq!(engine.unload_idle(past_idle()), 1);
    assert!(engine.loaded().is_empty());
}

#[test]
fn a_throw_and_an_endless_loop_answer_that_request_and_the_session_goes_on() {
    let scratch = Scratch::new("failures");
    let log = Log::default();
    let engine = Engine::new(config(), log.hooks(None));
    let model = spec(&scratch, "faulty", Mode::Embed, EMBED, 1);
    let mut session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let thrown = embed(&session, &["throw"]).expect_err("throws");
    assert!(matches!(thrown.kind, ErrorKind::Script(_)), "{thrown}");
    let text = thrown.to_string();
    assert!(
        text.starts_with("model 'faulty' (embed): RangeError: no such text"),
        "{text}"
    );
    assert!(text.contains("faulty.js"), "the stack names the script: {text}");
    session.set_timeout(Duration::from_millis(200));
    let started = Instant::now();
    let looped = embed(&session, &["loop"]).expect_err("interrupted");
    assert!(matches!(looped.kind, ErrorKind::Interrupted(_)), "{looped}");
    assert!(looped.to_string().contains("deadline"), "{looped}");
    assert!(started.elapsed() < Duration::from_secs(5));
    session.set_timeout(Duration::from_secs(10));
    assert_eq!(embed(&session, &["a"]).expect("still serves").len(), 1);
}

/// A panic inside an `ec.ml` binding (here the logger) is rethrown to the script as a catchable error (the bindings'
/// own boundary), so it answers that call as a script error and the session and every other one go on.
#[test]
fn a_native_panic_in_a_binding_is_a_script_error() {
    let scratch = Scratch::new("panic");
    let log = Log::default();
    let engine = Engine::new(config(), log.hooks(None));
    let faulty = spec(&scratch, "panics", Mode::Embed, EMBED, 1);
    let other = spec(&scratch, "steady", Mode::Embed, EMBED, 1);
    let bystander = engine.open(&other, "b", serde_json::json!({})).expect("opens");
    let session = engine.open(&faulty, "a", serde_json::json!({})).expect("opens");
    let panicked = embed(&session, &["panic"]).expect_err("panics");
    assert!(matches!(panicked.kind, ErrorKind::Script(_)), "{panicked}");
    assert!(
        panicked.to_string().contains("the native logger was asked to panic"),
        "{panicked}"
    );
    assert_eq!(embed(&session, &["a"]).expect("still serves").len(), 1);
    assert_eq!(embed(&bystander, &["ok"]).expect("unharmed").len(), 1);
}

#[test]
fn a_script_that_does_not_load_is_refused_and_frees_its_thread() {
    let scratch = Scratch::new("load");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let thrower = spec(
        &scratch,
        "thrower",
        Mode::Embed,
        "({load() { throw new Error('bad weights') }, embed() {}})",
        1,
    );
    let err = engine
        .open(&thrower, "a", serde_json::json!({}))
        .expect_err("load throws");
    assert!(matches!(err.kind, ErrorKind::Load(_)), "{err}");
    assert!(err.to_string().contains("bad weights"), "{err}");
    let number = spec(&scratch, "number", Mode::Embed, "42", 1);
    let err = engine
        .open(&number, "a", serde_json::json!({}))
        .expect_err("not an object");
    assert!(err.to_string().contains("not an object of functions"), "{err}");
    let syntax = spec(&scratch, "syntax", Mode::Embed, "({load(", 1);
    assert!(matches!(
        engine.open(&syntax, "a", serde_json::json!({})).map_err(|e| e.kind),
        Err(ErrorKind::Load(_))
    ));
    let nameless = spec(&scratch, "nameless", Mode::Embed, "({embed() {}})", 1);
    let err = engine.open(&nameless, "a", serde_json::json!({})).expect_err("no load");
    assert!(err.to_string().contains("no function 'load'"), "{err}");
    assert!(engine.loaded().is_empty());
    let good = spec(&scratch, "good", Mode::Embed, EMBED, 1);
    let _a = engine
        .open(&good, "a", serde_json::json!({}))
        .expect("a thread is free");
    let _b = engine.open(&good, "b", serde_json::json!({})).expect("and another");
}

const TTS: &str = r"
({
  load(weights, conf) { return {rate: 24000}; },
  voices(model) { return [{id: 'ryan', language: 'en'}, {id: 'serena', language: 'zh'}]; },
  speak(model, text, opts, onFrame) {
    for (let i = 0; ; i++) {
      const frame = new Int16Array(4).fill(i * 1000);
      if (onFrame(frame, {index: i, voice: opts.voice}) === false) return;
      if (text === 'short' && i === 2) return;
    }
  },
})
";

#[test]
fn speech_streams_frames_and_stops_when_asked() {
    let scratch = Scratch::new("tts");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "tiny-tts", Mode::Tts, TTS, 1);
    let session = engine
        .open(&model, "call-1", serde_json::json!({"voice": "serena"}))
        .expect("opens");
    let Response::Voices(voices) = session.call(Request::Voices).expect("voices") else {
        panic!("voices");
    };
    assert_eq!(voices[1]["id"], "serena");
    let speak = |text: &str| Request::Speak {
        text: text.to_string(),
        voice: None,
        rate: Some(1.0),
    };
    let mut frames = Vec::new();
    let mut pending = session.send(speak("short"));
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Frame { pcm, timings }) => frames.push((pcm, timings)),
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => break result,
        }
    };
    assert_eq!(
        done.expect("spoke"),
        Response::Spoken {
            frames: 3,
            stopped: false
        }
    );
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1].0, vec![1000.0 / 32768.0; 4], "Int16 PCM is made [-1, 1]");
    assert_eq!(
        frames[2].1,
        serde_json::json!({"index": 2, "voice": "serena"}),
        "the open options are defaults"
    );
    // An endless sentence, cut short: the callback answers false once stopped (barge-in).
    let mut pending = session.send(speak("endless"));
    let mut seen = 0;
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(_) => {
                seen += 1;
                if seen == 5 {
                    pending.stop();
                }
            }
            Event::Done(result) => break result,
        }
    };
    let Response::Spoken { frames, stopped } = done.expect("stopped cleanly") else {
        panic!("spoken");
    };
    assert!(stopped && frames >= 5, "{frames}");
    // A caller that goes away stops it too.
    let pending = session.send(speak("endless"));
    drop(pending);
    assert!(matches!(session.call(Request::Voices), Ok(Response::Voices(_))));
}

/// A script that speaks `text` frames (a number) as fast as it can, or without end for `endless`.
const FAST_TTS: &str = r"
({
  load() { return {} },
  speak(model, text, opts, onFrame) {
    const n = text === 'endless' ? Infinity : Number(text);
    for (let i = 0; i < n; i++) if (onFrame(new Float32Array(4).fill(i / 4096), {index: i}) === false) return;
  },
})
";

/// A caller slower than the script holds the script back: at most reply::CHUNKS_QUEUED frames wait, none is dropped,
/// and the stream ends with every frame in order (plans/archive/ML-Helper.md H-6).
#[test]
fn a_slow_caller_keeps_the_frames_waiting_bounded_and_gets_every_one() {
    let scratch = Scratch::new("fast-tts");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "fast-tts", Mode::Tts, FAST_TTS, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let total = 3000;
    let mut pending = session.send(Request::Speak {
        text: total.to_string(),
        voice: None,
        rate: None,
    });
    let mut seen = 0usize;
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Frame { timings, .. }) => {
                assert_eq!(timings["index"], seen, "in order, none dropped");
                seen += 1;
                // slow for the first frames, so the script runs ahead and waits
                if seen < 200 {
                    std::thread::sleep(Duration::from_micros(500));
                }
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => break result,
        }
    };
    let peak = pending.peak();
    assert_eq!(
        done.expect("spoke"),
        Response::Spoken {
            frames: total,
            stopped: false
        }
    );
    assert_eq!(seen, total);
    assert!(
        peak <= super::reply::CHUNKS_QUEUED,
        "{peak} frames waited at once, past the bound"
    );
    assert!(peak >= super::reply::CHUNKS_QUEUED / 2, "the script ran ahead: {peak}");
}

/// A stop reaches a script waiting for room (the caller reading nothing): the call ends at once, not at the grace's
/// interrupt or the deadline; a caller that lets a full call go frees the script too.
#[test]
fn a_stop_while_the_frames_wait_ends_the_call_promptly() {
    let scratch = Scratch::new("full-tts");
    let mut cfg = config();
    cfg.stop_grace = Duration::from_secs(5);
    let engine = Engine::new(cfg, Log::default().hooks(None));
    let model = spec(&scratch, "full-tts", Mode::Tts, FAST_TTS, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let endless = || Request::Speak {
        text: "endless".to_string(),
        voice: None,
        rate: None,
    };
    let mut pending = session.send(endless());
    let deadline = Instant::now() + Duration::from_secs(5);
    while pending.peak() < super::reply::CHUNKS_QUEUED {
        assert!(Instant::now() < deadline, "the queue did not fill");
        std::thread::sleep(Duration::from_millis(2));
    }
    // full, and the script waiting for room
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(pending.peak(), super::reply::CHUNKS_QUEUED);
    let started = Instant::now();
    pending.stop();
    let mut frames = 0;
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(_) => frames += 1,
            Event::Done(result) => break result,
        }
    };
    let elapsed = started.elapsed();
    let Response::Spoken { stopped, .. } = done.expect("stopped cleanly, not interrupted") else {
        panic!("spoken");
    };
    assert!(stopped);
    assert!(frames <= super::reply::CHUNKS_QUEUED + 1, "{frames}");
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    let pending = session.send(endless());
    while pending.peak() < super::reply::CHUNKS_QUEUED {
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(pending);
    let started = Instant::now();
    let next = session.call(Request::Speak {
        text: "3".to_string(),
        voice: None,
        rate: None,
    });
    assert!(matches!(next, Ok(Response::Spoken { frames: 3, .. })), "{next:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_stop_the_script_ignores_is_interrupted_after_the_grace() {
    let scratch = Scratch::new("deaf");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let deaf =
        r"({load() { return {} }, speak(model, text, opts, onFrame) { for (;;) onFrame(new Float32Array(1), null); }})";
    let model = spec(&scratch, "deaf", Mode::Tts, deaf, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let mut pending = session.send(Request::Speak {
        text: "x".to_string(),
        voice: None,
        rate: None,
    });
    assert!(matches!(pending.next(), Some(Event::Chunk(_))));
    session.stop();
    let started = Instant::now();
    let result = pending.wait().expect_err("interrupted");
    assert!(matches!(result.kind, ErrorKind::Interrupted(_)), "{result}");
    assert!(result.to_string().contains("stopped and did not return"), "{result}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A chat script that honours its callback's `false`, then takes 300 ms (past the grace) to finish its answer.
const SLOW_TO_END: &str = r"
({
  load() { return {} },
  info() { return {context: 16} },
  generate(model, messages, opts, onToken) {
    let n = 0;
    while (onToken('x') !== false) n++;
    const t = Date.now();
    while (Date.now() - t < 300) {}
    return {text: 'x'.repeat(n), finish: 'stop', usage: {input: 1, cached: 0, output: n}};
  },
})
";

/// An ask to stop lets the script end the call itself, however long it takes, and its answer comes back; a stop
/// interrupts it past the grace, and an earlier call's stop does not make a later call's ask one.
#[test]
fn an_ask_to_stop_lets_the_script_answer_where_a_stop_interrupts() {
    let scratch = Scratch::new("ask");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "ask", Mode::Chat, SLOW_TO_END, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let generate = || Request::Generate {
        messages: serde_json::json!([]),
        options: serde_json::json!({}),
        images: Vec::new(),
    };
    let mut pending = session.send(generate());
    assert!(matches!(pending.next(), Some(Event::Chunk(_))));
    session.stop();
    let stopped = pending.wait().expect_err("interrupted");
    assert!(matches!(stopped.kind, ErrorKind::Interrupted(_)), "{stopped}");

    let mut pending = session.send(generate());
    assert!(matches!(pending.next(), Some(Event::Chunk(_))));
    session.ask_stop();
    match pending.wait() {
        Ok(Response::Generated { result, stopped, .. }) => {
            assert!(stopped);
            assert!(result["usage"]["output"].as_u64().is_some(), "{result}");
        }
        other => panic!("not an answer: {other:?}"),
    }
}

const STT: &str = r"
({
  load() { return {} },
  async transcribe(model, pcm, opts) {
    return {language: opts.language, segments: [{start: 0, end: pcm.length / 16000, text: pcm.constructor.name}]};
  },
  open(model, opts) {
    return {
      n: 0,
      push(pcm) { this.n += pcm.length; return {text: 'heard ' + this.n}; },
      finish() { return {language: opts.language, segments: [{start: 0, end: this.n / 16000, text: 'done', words: [{start: 0, end: 0.1, text: 'done'}]}]}; },
    };
  },
})
";

#[test]
fn speech_to_text_batch_and_streaming() {
    let scratch = Scratch::new("stt");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "tiny-stt", Mode::Stt, STT, 1);
    let session = engine
        .open(&model, "a", serde_json::json!({"language": "en"}))
        .expect("opens");
    let Response::Transcript(batch) = session
        .call(Request::Transcribe {
            pcm: Pcm::F32(vec![0.0; 8000]),
            language: None,
            timestamps: true,
        })
        .expect("an async transcribe settles")
    else {
        panic!("transcript");
    };
    assert_eq!(batch.language.as_deref(), Some("en"));
    assert_eq!(
        (batch.segments[0].end, batch.full_text()),
        (0.5, "Float32Array".to_string())
    );
    let push = |n: usize| Request::Push {
        pcm: Pcm::I16(vec![0; n]),
    };
    let early = session.call(push(10)).expect_err("no stream");
    assert!(early.to_string().contains("no stream open"), "{early}");
    assert_eq!(
        session
            .call(Request::OpenStream {
                options: serde_json::json!({})
            })
            .expect("opens a stream"),
        Response::StreamOpened
    );
    let Response::Transcript(partial) = session.call(push(1600)).expect("push") else {
        panic!("partial");
    };
    assert_eq!(partial.full_text(), "heard 1600");
    session.call(push(1600)).expect("push");
    let Response::Transcript(last) = session.call(Request::Finish).expect("finish") else {
        panic!("final");
    };
    assert_eq!(last.segments[0].end, 0.2);
    assert_eq!(last.segments[0].words[0].text, "done");
    assert!(session.call(Request::Finish).is_err(), "the stream ended");
}

#[test]
fn a_live_conversation_hears_with_notes_and_starts_anew_for_the_next_caller() {
    let scratch = Scratch::new("live");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let live = spec(
        &scratch,
        "tiny-live",
        Mode::Live,
        "({load() { return {ended: 0} }, reset(model) { model.ended++ },
           open(model, opts) { return {
               hear(pcm, notes) { return {events: notes.concat({type: opts.instructions, ended: model.ended}), used: pcm.length} },
               finish() { return null }
           } }})",
        1,
    );
    let open = |session: &Session| {
        let options = serde_json::json!({"instructions": "be brief"});
        assert_eq!(
            session.call(Request::OpenStream { options }).expect("opens"),
            Response::StreamOpened
        );
    };
    let hear = |notes: serde_json::Value| Request::Hear {
        pcm: Pcm::F32(vec![0.0; 1280]),
        notes,
    };
    let session = engine.open(&live, "a", serde_json::json!({})).expect("live");
    open(&session);
    let wrong = session.call(Request::Push {
        pcm: Pcm::F32(vec![0.0; 1280]),
    });
    assert!(wrong
        .expect_err("not a transcription")
        .to_string()
        .contains("not a request of a live model"));
    let heard = session.call(hear(serde_json::json!([{"heard": 1}]))).expect("hears");
    let events = serde_json::json!([{"heard": 1}, {"type": "be brief", "ended": 0}]);
    assert_eq!(
        heard,
        Response::Heard {
            said: serde_json::json!({"events": events, "used": 1280}),
            pcm: Vec::new(),
        }
    );
    assert_eq!(
        session.call(Request::Finish).expect("finishes"),
        Response::Heard {
            said: serde_json::json!({}),
            pcm: Vec::new(),
        }
    );
    // one let go in the middle is reset for the next
    open(&session);
    drop(session);
    settled(&engine);
    let session = engine.open(&live, "b", serde_json::json!({})).expect("live");
    assert!(
        session.call(hear(serde_json::json!([]))).is_err(),
        "no conversation is left open"
    );
    open(&session);
    let Response::Heard { said: heard, .. } = session.call(hear(serde_json::json!([]))).expect("hears") else {
        panic!("events");
    };
    assert_eq!(heard["events"][0]["ended"], 1);
}

#[test]
fn voice_activity_classification_and_chat_contracts() {
    let scratch = Scratch::new("contracts");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let vad = spec(
        &scratch,
        "tiny-vad",
        Mode::Vad,
        "({load() { return {} }, open(model) { return {push(pcm) { return [{speech: pcm[0] > 0, start: 0, end: pcm.length / 16000}] }} }})",
        1,
    );
    let session = engine.open(&vad, "a", serde_json::json!({})).expect("vad");
    session
        .call(Request::OpenStream {
            options: serde_json::json!({}),
        })
        .expect("stream");
    let speech = session
        .call(Request::Push {
            pcm: Pcm::F32(vec![0.5; 1600]),
        })
        .expect("push");
    assert_eq!(
        speech,
        Response::Speech(vec![SpeechEvent {
            speech: true,
            start: 0.0,
            end: 0.1
        }])
    );
    drop(session);
    let classify = spec(
        &scratch,
        "tiny-classify",
        Mode::Classify,
        "({load() { return {} }, labels() { return ['yes', 'no'] }, classify(model, text, opts) { return {label: opts.labels[1], scores: opts.labels.map((l, i) => 1 / (i + 1))} }})",
        1,
    );
    let session = engine.open(&classify, "a", serde_json::json!({})).expect("classify");
    let Response::Classification(result) = session
        .call(Request::Classify {
            text: "is it?".to_string(),
            labels: vec!["spam".to_string(), "ham".to_string()],
            schema: None,
        })
        .expect("classifies")
    else {
        panic!("classification");
    };
    assert_eq!(result.label, "ham");
    assert_eq!(result.scores.get("ham"), Some(&0.5));
    assert_eq!(
        session.call(Request::Labels).expect("labels"),
        Response::Labels(vec!["yes".into(), "no".into()])
    );
    drop(session);
    let chat = spec(
        &scratch,
        "tiny-chat",
        Mode::Chat,
        "({load() { return {} }, info() { return {context: 4096, template: 'chatml'} }, \
          generate(model, messages, opts, onToken) { let out = ''; for (const t of ['he', 'll', 'o']) { out += t; if (onToken(t) === false) break; } \
          return {text: out, finish: 'stop', max: opts.max_tokens, last: messages[messages.length - 1].content}; }})",
        1,
    );
    let session = engine.open(&chat, "a", serde_json::json!({})).expect("chat");
    assert_eq!(
        session.call(Request::Info).expect("info"),
        Response::Info(serde_json::json!({"context": 4096, "template": "chatml"}))
    );
    let pending = session.send(Request::Generate {
        messages: serde_json::json!([{"role": "user", "content": "hi"}]),
        options: serde_json::json!({"max_tokens": 8}),
        images: Vec::new(),
    });
    let events: Vec<Event> = pending.collect();
    let tokens: Vec<serde_json::Value> = events
        .iter()
        .filter_map(|e| match e {
            Event::Chunk(Chunk::Token { token }) => Some(token.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, ["he", "ll", "o"]);
    let Some(Event::Done(Ok(Response::Generated {
        tokens,
        stopped,
        result,
    }))) = events.last()
    else {
        panic!("generated: {events:?}");
    };
    assert_eq!((*tokens, *stopped), (3, false));
    assert_eq!(
        result,
        &serde_json::json!({"text": "hello", "finish": "stop", "max": 8, "last": "hi"})
    );
    let missing = session.call(Request::Voices).expect_err("not chat");
    assert!(matches!(missing.kind, ErrorKind::Contract(_)));
}

#[test]
fn queues_are_bounded_and_served_fairly() {
    let scratch = Scratch::new("queues");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            queue_depth: 3,
            caller_queue_share: 2,
            ..config()
        },
        Log::default().hooks(None),
    );
    let model = Arc::new(spec(&scratch, "queued", Mode::Embed, EMBED, 1));
    let held = engine
        .open(&model, "A", serde_json::json!({}))
        .expect("the only thread");
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut threads = Vec::new();
    for (n, caller) in ["A", "A", "B"].into_iter().enumerate() {
        let (waiter, model, order) = (engine.clone(), Arc::clone(&model), Arc::clone(&order));
        let label = format!("{caller}{n}");
        threads.push(std::thread::spawn(move || {
            let session = waiter
                .open(&model, caller, serde_json::json!({}))
                .expect("served in turn");
            order.lock().expect("order").push(label);
            drop(session);
        }));
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.queued(Mode::Embed) < n + 1 {
            assert!(Instant::now() < deadline, "the waiter did not queue");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let share = engine
        .open(&model, "A", serde_json::json!({}))
        .expect_err("A has its share queued");
    assert!(share.to_string().contains("'A' already has 2 waiting"), "{share}");
    let full = engine
        .open(&model, "C", serde_json::json!({}))
        .expect_err("the queue is full");
    assert!(full.to_string().contains("queue is full (3 waiting)"), "{full}");
    drop(held);
    for thread in threads {
        thread.join().expect("joined");
    }
    // B, who had been served least recently, before A's second and third.
    assert_eq!(*order.lock().expect("order"), ["B2", "A0", "A1"]);
    // A wait that runs out is refused as busy.
    let short = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            queue_timeout: Duration::from_millis(50),
            ..config()
        },
        Log::default().hooks(None),
    );
    let _held = short.open(&model, "A", serde_json::json!({})).expect("held");
    let waited = short.open(&model, "B", serde_json::json!({})).expect_err("times out");
    assert!(
        matches!(waited.kind, ErrorKind::Busy(_)) && waited.to_string().contains("waited"),
        "{waited}"
    );
    assert_eq!(short.queued(Mode::Embed), 0);
}

#[test]
fn admission_refuses_with_the_numbers_and_unloads_idle_models_for_room() {
    let scratch = Scratch::new("admission");
    // 1 GiB free, a 2 GiB model.
    let engine = Engine::new(config(), Log::default().hooks(Some(1 << 30)));
    let big = spec(&scratch, "big", Mode::Embed, EMBED, 2048);
    let refused = engine.open(&big, "a", serde_json::json!({})).expect_err("too big");
    let ErrorKind::Admission(refusal) = &refused.kind else {
        panic!("{refused}");
    };
    assert_eq!(refusal.need.total(), 2049 * 1024 * 1024);
    let text = refused.to_string();
    assert!(
        text.contains("needs 2049.0 MiB (2048.0 MiB of weights and 1.0 MiB of working memory)"),
        "{text}"
    );
    assert!(text.contains("1024.0 MiB is available"), "{text}");
    assert_eq!(engine.fit("big", &big.need), Fit::Tight);
    assert!(engine.loaded().is_empty());
    // ml@max-memory-mb: 300 MiB. A 200 MiB model loads; a second session shares its weights; another 200 MiB model
    // needs the first unloaded, which happens while it is idle, and is refused while it is busy.
    let limited = Engine::new(
        EngineConfig {
            max_memory_mb: 300,
            max_concurrent: 3,
            ..config()
        },
        Log::default().hooks(Some(16 << 30)),
    );
    let first = spec(&scratch, "first", Mode::Embed, EMBED, 200);
    let other = spec(&scratch, "other", Mode::Embed, EMBED, 200);
    assert_eq!(
        limited.fit("x", &spec(&scratch, "huge", Mode::Embed, EMBED, 400).need),
        Fit::TooLarge
    );
    let a = limited.open(&first, "a", serde_json::json!({})).expect("fits");
    let b = limited
        .open(&first, "b", serde_json::json!({}))
        .expect("shares the weights");
    assert_eq!(limited.loaded()[0].bytes, 202 * 1024 * 1024);
    let busy = limited
        .open(&other, "c", serde_json::json!({}))
        .expect_err("no room while busy");
    let text = busy.to_string();
    assert!(
        text.contains("ml@max-memory-mb allows 300.0 MiB and loaded models hold 202.0 MiB"),
        "{text}"
    );
    drop((a, b));
    settled(&limited);
    let c = limited
        .open(&other, "c", serde_json::json!({}))
        .expect("the idle model made room");
    let loaded: Vec<String> = limited.loaded().into_iter().map(|m| m.id).collect();
    assert_eq!(loaded, ["other"]);
    drop(c);
    // Off and worker isolation are refused before anything runs.
    let off = Engine::new(
        EngineConfig {
            enabled: false,
            ..config()
        },
        EngineHooks::default(),
    );
    assert!(matches!(
        off.open(&first, "a", serde_json::json!({})).map_err(|e| e.kind),
        Err(ErrorKind::Config(_))
    ));
}

#[test]
fn shutdown_interrupts_and_refuses() {
    let scratch = Scratch::new("shutdown");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "endless", Mode::Embed, EMBED, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let pending = session.send(Request::Embed {
        texts: vec!["loop".to_string()],
        kind: EmbedKind::Query,
    });
    std::thread::sleep(Duration::from_millis(50));
    engine.shutdown();
    let err = pending.wait().expect_err("interrupted");
    assert!(matches!(err.kind, ErrorKind::Interrupted(_)), "{err}");
    let refused = engine.open(&model, "b", serde_json::json!({})).expect_err("shut down");
    assert!(matches!(refused.kind, ErrorKind::Closed(_)), "{refused}");
    // The close is for good: a later call on the session is refused, not run.
    let later = embed(&session, &["a"]).expect_err("closed");
    assert!(matches!(later.kind, ErrorKind::Closed(_)), "{later}");
    let _ = LogLevel::Info;
}

#[test]
fn shutdown_waits_for_the_session_threads_and_dropping_the_last_handle_shuts_down() {
    let scratch = Scratch::new("shutdown-wait");
    let model = spec(&scratch, "endless", Mode::Embed, EMBED, 1);
    // one session in a call that never ends, one idle: shutdown returns with neither thread left
    let engine = Engine::new(config(), Log::default().hooks(None));
    let live = engine.live_workers();
    let busy = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let pending = busy.send(Request::Embed {
        texts: vec!["loop".to_string()],
        kind: EmbedKind::Query,
    });
    drop(engine.open(&model, "b", serde_json::json!({})).expect("opens"));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(live(Duration::ZERO), 2);
    engine.shutdown();
    assert!(pending.wait().is_err());
    // the busy session's thread waits for its caller to let it go; then it ends
    drop(busy);
    assert_eq!(live(Duration::from_secs(5)), 0, "the threads ended");

    // the last handle dropped with no session open shuts down and waits
    let engine = Engine::new(config(), Log::default().hooks(None));
    let live = engine.live_workers();
    let second = engine.clone();
    drop(engine.open(&model, "c", serde_json::json!({})).expect("opens"));
    drop(engine);
    assert_eq!(live(Duration::ZERO), 1, "a handle is left: the idle session stays");
    drop(second);
    assert_eq!(
        live(Duration::ZERO),
        0,
        "dropping the last handle waited for the thread"
    );
}

/// A model whose memory takes a while to free: a heap of small objects.
const MANY: &str = r"
({
  load() { return Array.from({length: 200000}, (_, i) => ({i})); },
  embed(model, texts) { return texts.map(() => new Float32Array(1)); },
  reset() {},
})
";

/// The free memory read after an unload has the model's in it (admission's figure, Qwen4's plan): `unload` answers once
/// the session's thread has dropped its model, and a load that unloaded an idle one begins after that.
#[test]
fn an_unload_and_a_load_in_its_place_wait_for_the_models_memory() {
    let scratch = Scratch::new("unload-wait");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            stop_grace: Duration::from_secs(10),
            ..config()
        },
        Log::default().hooks(None),
    );
    let live = engine.live_workers();
    let many = spec(&scratch, "many", Mode::Embed, MANY, 1);
    drop(engine.open(&many, "a", serde_json::json!({})).expect("opens"));
    settled(&engine);
    assert_eq!(engine.unload("many"), 1);
    assert_eq!(live(Duration::ZERO), 0, "the unloaded model's thread is through");

    drop(engine.open(&many, "a", serde_json::json!({})).expect("opens"));
    settled(&engine);
    let other = spec(&scratch, "other", Mode::Embed, EMBED, 1);
    let session = engine.open(&other, "a", serde_json::json!({})).expect("opens");
    assert_eq!(live(Duration::ZERO), 1, "the one it made way for is through");
    drop(session);
}

const SLOW: &str = r"
({
  load(weights, conf) { const t = Date.now(); while (Date.now() - t < conf.ms) {} return {}; },
  embed(model, texts) { return texts.map(() => new Float32Array(1)); },
})
";

fn slow(scratch: &Scratch, id: &str, ms: u64, need_mb: u64) -> ModelSpec {
    let mut model = spec(scratch, id, Mode::Embed, SLOW, need_mb);
    model.settings = serde_json::json!({ "ms": ms });
    model
}

#[test]
fn a_session_let_go_mid_call_keeps_its_thread_until_the_call_ends() {
    let scratch = Scratch::new("letgo");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            stop_grace: Duration::from_millis(300),
            ..config()
        },
        Log::default().hooks(None),
    );
    // A script that ignores a stop: its call runs until the grace interrupts it.
    let deaf =
        r"({load() { return {} }, speak(model, text, opts, onFrame) { for (;;) onFrame(new Float32Array(1), null); }})";
    let model = spec(&scratch, "busy", Mode::Tts, deaf, 1);
    let other = Arc::new(spec(&scratch, "next", Mode::Embed, EMBED, 1));
    let session = engine.open(&model, "A", serde_json::json!({})).expect("opens");
    let mut pending = session.send(Request::Speak {
        text: "x".to_string(),
        voice: None,
        rate: None,
    });
    assert!(matches!(pending.next(), Some(Event::Chunk(_))), "the call runs");
    drop(pending);
    drop(session);
    // Its thread still runs the call (stopped, then interrupted after the grace): the slot stays busy, so B waits.
    assert_eq!(engine.loaded()[0].busy, 1);
    let (waiter, next) = (engine.clone(), Arc::clone(&other));
    let b = std::thread::spawn(move || {
        waiter
            .open(&next, "B", serde_json::json!({}))
            .map(|s| s.model().to_string())
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.queued(Mode::Embed) == 0 {
        assert!(!b.is_finished(), "B was served while A's call still ran");
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(b.join().expect("joined").expect("served once the call ended"), "next");
    settled(&engine);
    let loaded: Vec<String> = engine.loaded().into_iter().map(|m| m.id).collect();
    assert_eq!(loaded, ["next"], "one thread in all");
}

#[test]
fn a_stop_reaches_only_the_calls_it_was_meant_for() {
    let scratch = Scratch::new("generations");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "gen-tts", Mode::Tts, TTS, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let speak = |text: &str| Request::Speak {
        text: text.to_string(),
        voice: None,
        rate: None,
    };
    let mut first = session.send(speak("endless"));
    let second = session.send(Request::Voices);
    assert!(matches!(first.next(), Some(Event::Chunk(_))));
    first.stop();
    let Response::Spoken { stopped, .. } = first.wait().expect("stopped") else {
        panic!("spoken");
    };
    assert!(stopped);
    assert!(
        matches!(second.wait(), Ok(Response::Voices(_))),
        "the call after it ran"
    );
    // A stop after the calls ended does not reach the next one.
    session.stop();
    assert_eq!(
        session.call(speak("short")).expect("spoke"),
        Response::Spoken {
            frames: 3,
            stopped: false
        }
    );
}

#[test]
fn an_array_claiming_billions_of_elements_is_refused() {
    let scratch = Scratch::new("huge");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let huge = "({load() { return {} }, embed(model, texts) { const a = []; a.length = 4e9; \
                return texts[0] === 'outer' ? a : [a]; }})";
    let model = spec(&scratch, "huge", Mode::Embed, huge, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    for text in ["outer", "inner"] {
        let err = embed(&session, &[text]).expect_err("refused");
        assert!(err.to_string().contains("over the 16777216"), "{err}");
    }
}

#[test]
fn a_confirmed_script_that_changed_is_refused_even_warm() {
    let scratch = Scratch::new("confirmed");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = spec(&scratch, "by-hand", Mode::Embed, EMBED, 1);
    model.script_sha256 = Some(super::worker::sha256_hex(EMBED.as_bytes()));
    let session = engine.open(&model, "a", serde_json::json!({})).expect("as confirmed");
    drop(session);
    settled(&engine);
    assert_eq!(engine.loaded()[0].idle, 1);
    scratch.write("by-hand.js", format!("{EMBED}\n// changed").as_bytes());
    let err = engine.open(&model, "a", serde_json::json!({})).expect_err("changed");
    assert!(matches!(err.kind, ErrorKind::Load(_)), "{err}");
    assert!(err.to_string().contains("confirm it again"), "{err}");
    assert!(engine.loaded().is_empty(), "the warm session is not kept");
}

#[test]
fn a_file_that_is_not_the_catalogs_is_refused_before_it_is_used() {
    let scratch = Scratch::new("corrupt");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = spec(&scratch, "copied", Mode::Embed, EMBED, 1);
    model.file_sha256 = vec![("config.json".to_string(), super::worker::sha256_hex(b"{}"))];
    drop(
        engine
            .open(&model, "a", serde_json::json!({}))
            .expect("the catalog's file"),
    );
    settled(&engine);
    engine.unload("copied");
    std::thread::sleep(Duration::from_millis(5));
    scratch.write("models/copied/config.json", b"[]");
    let err = engine.open(&model, "a", serde_json::json!({})).expect_err("corrupted");
    assert!(
        err.to_string().contains("config.json: SHA-256") && err.to_string().contains("verify the model"),
        "{err}"
    );
}

/// A file the caller found to have its hash is not read again while it is that file; one that changed since is.
#[test]
fn a_file_the_caller_checked_is_taken_while_it_is_unchanged() {
    let scratch = Scratch::new("checked");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = spec(&scratch, "known", Mode::Embed, EMBED, 1);
    // what the caller says it found, which the helper would not
    let said = super::worker::sha256_hex(b"what the caller found");
    model.file_sha256 = vec![("config.json".to_string(), said.clone())];
    let path = scratch.path().join("models/known/config.json");
    let told = |identity| {
        vec![crate::store::checked::CheckedFile {
            file: "config.json".to_string(),
            sha256: said.clone(),
            identity,
        }]
    };
    let Some(identity) = crate::store::checked::FileIdentity::of_path(&path) else {
        // a file system that tells no identity: every file is checked
        return;
    };
    let open = |checked: &[crate::store::checked::CheckedFile]| {
        let bounds = OpenBounds {
            checked,
            ..OpenBounds::default()
        };
        engine.open_bounded(&model, "a", serde_json::json!({}), bounds)
    };
    drop(open(&told(identity)).expect("taken as the caller found it"));
    settled(&engine);
    engine.unload("known");
    let mut other = identity;
    other.changed += 1;
    let err = open(&told(other)).expect_err("checked again");
    assert!(err.to_string().contains("config.json: SHA-256"), "{err}");
}

#[test]
fn loads_under_way_count_against_the_free_memory() {
    let scratch = Scratch::new("concurrent");
    // 3 GiB free; two 2 GiB models loading at once cannot both fit.
    let engine = Engine::new(config(), Log::default().hooks(Some(3 << 30)));
    let first = Arc::new(slow(&scratch, "slow-a", 300, 2048));
    let second = slow(&scratch, "slow-b", 0, 2048);
    let (loader, model) = (engine.clone(), Arc::clone(&first));
    let a = std::thread::spawn(move || {
        loader
            .open(&model, "a", serde_json::json!({}))
            .map(|s| s.model().to_string())
    });
    std::thread::sleep(Duration::from_millis(50));
    let err = engine
        .open(&second, "b", serde_json::json!({}))
        .expect_err("no room while the first loads");
    assert!(matches!(err.kind, ErrorKind::Admission(_)), "{err}");
    assert_eq!(a.join().expect("joined").expect("the first loads"), "slow-a");
}

#[test]
fn shutdown_reaches_a_session_still_loading() {
    let scratch = Scratch::new("shutload");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = Arc::new(slow(&scratch, "slow-load", 10_000, 1));
    let (loader, spec) = (engine.clone(), Arc::clone(&model));
    let started = Instant::now();
    let a = std::thread::spawn(move || {
        loader
            .open(&spec, "a", serde_json::json!({}))
            .map(|s| s.model().to_string())
    });
    std::thread::sleep(Duration::from_millis(100));
    engine.shutdown();
    let err = a.join().expect("joined").expect_err("closed while loading");
    assert!(err.to_string().contains("closed"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_kept_callback_is_inert_and_a_reset_hook_replaces_the_reload() {
    let scratch = Scratch::new("inert");
    let log = Log::default();
    let engine = Engine::new(config(), log.hooks(None));
    let keeper = "({load() { return {} }, \
                  speak(model, text, opts, onFrame) { model.kept = onFrame; onFrame(new Float32Array(1), null); }, \
                  voices(model) { return [{id: String(model.kept(new Float32Array(1), null))}]; }})";
    let model = spec(&scratch, "keeper", Mode::Tts, keeper, 1);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let spoken = session.call(Request::Speak {
        text: "x".to_string(),
        voice: None,
        rate: None,
    });
    assert_eq!(
        spoken.expect("spoke"),
        Response::Spoken {
            frames: 1,
            stopped: false
        }
    );
    let events: Vec<Event> = session.send(Request::Voices).collect();
    assert_eq!(events.len(), 1, "no chunk from the kept callback: {events:?}");
    let Some(Event::Done(Ok(Response::Voices(voices)))) = events.first() else {
        panic!("{events:?}");
    };
    assert_eq!(voices[0]["id"], "false");
    drop(session);
    let counter =
        "({load() { ec.logger.info('load'); return {n: 0} }, reset(model) { ec.logger.info('reset'); model.n = 0; }, \
                   embed(model, texts) { model.n++; return texts.map(() => new Float32Array([model.n])); }})";
    let model = spec(&scratch, "counter", Mode::Embed, counter, 1);
    let first = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    embed(&first, &["x"]).expect("one");
    assert_eq!(embed(&first, &["x"]).expect("two"), [vec![2.0]]);
    drop(first);
    settled(&engine);
    let second = engine.open(&model, "b", serde_json::json!({})).expect("reused");
    assert_eq!(embed(&second, &["x"]).expect("fresh"), [vec![1.0]]);
    let lines: Vec<String> = log.lines().into_iter().filter(|l| l.starts_with("counter")).collect();
    assert_eq!(lines, ["counter Info load", "counter Info reset"]);
}

#[test]
fn one_caller_cannot_hold_every_thread() {
    let scratch = Scratch::new("share");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 3,
            ..config()
        },
        Log::default().hooks(None),
    );
    let model = Arc::new(spec(&scratch, "shared", Mode::Embed, EMBED, 1));
    let a1 = engine.open(&model, "A", serde_json::json!({})).expect("one");
    let _a2 = engine.open(&model, "A", serde_json::json!({})).expect("two");
    let (waiter, spec_a) = (engine.clone(), Arc::clone(&model));
    let a3 = std::thread::spawn(move || {
        waiter
            .open(&spec_a, "A", serde_json::json!({}))
            .map(|s| s.model().to_string())
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.queued(Mode::Embed) == 0 {
        assert!(Instant::now() < deadline, "A's third did not wait");
        std::thread::sleep(Duration::from_millis(1));
    }
    let b = engine
        .open(&model, "B", serde_json::json!({}))
        .expect("the thread left for others");
    assert_eq!(embed(&b, &["x"]).expect("serves").len(), 1);
    assert_eq!(engine.queued(Mode::Embed), 1, "A still waits");
    drop(a1);
    assert_eq!(a3.join().expect("joined").expect("A's turn came"), "shared");
}

#[test]
fn the_heap_cap_is_the_floor_and_the_working_memory_not_the_weights() {
    let mib = 1024 * 1024;
    let with_working = Need {
        weights_bytes: 2048 * mib,
        working_bytes: 300 * mib,
        exact: true,
    };
    assert_eq!(super::engine::script_heap_bytes(256, &with_working), 556 * mib);
    let without = Need {
        working_bytes: 0,
        ..with_working
    };
    assert_eq!(super::engine::script_heap_bytes(256, &without), (256 + 512) * mib);
}

/// A script as the model scripts are written: `load` keeps a module made from the state dict and drops the state dict.
const SHARED: &str = r"
function load(weights, conf) {
  let sd = ec.ml.load(weights.files['model.safetensors']);
  const lin = new ec.ml.nn.Linear(sd, 'lin');
  sd = null;
  return {lin};
}
function reset(model) { return model; }
function embed(model, texts) {
  return texts.map((t) => model.lin.forward(ec.ml.tensor([[t.length, 1]])).flatten().to_array());
}
;({load, reset, embed})
";

#[test]
fn sessions_share_the_weights_after_the_collector_frees_the_state_dict_and_free_them_when_unloaded() {
    use crate::weights::{is_cached, reads};
    let scratch = Scratch::new("shared");
    let mut model = spec(&scratch, "shared", Mode::Embed, SHARED, 1);
    let file = model.dir.join("model.safetensors");
    let weight = crate::tensor::Tensor::new(&[[1f32, 2.0], [3.0, 4.0]], &crate::tensor::Device::Cpu).unwrap();
    crate::tensor::save_safetensors(&std::collections::HashMap::from([("lin.weight", weight)]), &file).unwrap();
    model.files.push("model.safetensors".to_string());
    let files = [file.clone()];
    let cached = || is_cached(&files, &crate::weights::LoadOptions::default());
    let engine = Engine::new(config(), Log::default().hooks(None));
    let first = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    assert_eq!(embed(&first, &["abc"]).expect("embeds"), [vec![5.0, 13.0]]);
    // The release resets the model and runs the collector, which frees the script's state dict.
    drop(first);
    settled(&engine);
    let again = engine
        .open(&model, "a", serde_json::json!({}))
        .expect("the idle session");
    let second = engine
        .open(&model, "b", serde_json::json!({}))
        .expect("a second session");
    assert_eq!(embed(&second, &["a"]).expect("embeds"), [vec![3.0, 7.0]]);
    assert_eq!(
        reads(&file),
        1,
        "the second session's load found the first one's weights"
    );
    let loaded = engine.loaded();
    assert_eq!(
        (loaded[0].busy, loaded[0].bytes),
        (2, 3 * 1024 * 1024),
        "the weights counted once"
    );
    drop((again, second));
    settled(&engine);
    assert!(cached(), "idle sessions keep the weights");
    assert_eq!(engine.unload_idle(past_idle()), 2);
    let deadline = Instant::now() + Duration::from_secs(10);
    while cached() {
        assert!(
            Instant::now() < deadline,
            "the weights stayed after every session was unloaded"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A session that says which it is: its id, made at its load and kept by its reset.
const WHICH: &str = r"
function load(weights, conf) { return {id: 1 + Math.floor(Math.random() * 1e6)}; }
function reset(model) { return model; }
function embed(model, texts) { return texts.map(() => Float32Array.of(model.id)); }
;({load, reset, embed})
";

/// A session serves several conversations: a conversation's next open goes to the session that served it, though
/// that session served another conversation after it.
#[test]
fn an_affinity_finds_the_session_that_served_it_among_several() {
    let scratch = Scratch::new("affinity");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "which", Mode::Embed, WHICH, 1);
    let open = |caller: &str, affinity: &str| {
        let bounds = OpenBounds {
            affinity: Some(affinity),
            ..OpenBounds::default()
        };
        engine
            .open_bounded(&model, caller, serde_json::json!({}), bounds)
            .expect("opens")
    };
    let id = |session: &Session| embed(session, &["x"]).expect("embeds")[0][0];
    // two sessions: the first serves x, the second a
    let (x, a) = (open("u1", "x"), open("u2", "a"));
    let (first, second) = (id(&x), id(&a));
    assert_ne!(first, second);
    drop((x, a));
    settled(&engine);
    // while the first is held, d goes to the second, which served a before it
    let x = open("u1", "x");
    assert_eq!(id(&x), first);
    let d = open("u2", "d");
    assert_eq!(id(&d), second);
    drop((x, d));
    settled(&engine);
    // a goes back to the second (it once went to the first: the second remembered only d)
    let a = open("u2", "a");
    assert_eq!(id(&a), second);
}

/// A script that loads a linear weight with q8_0 and says which engine its device is of and whether the load quantized.
const WHERE: &str = r"
function load(weights, conf) {
  const sd = ec.ml.load(weights.files['m.safetensors'], {quantize: 'q8_0'});
  const d = ec.ml.devices().find((d) => d.default);
  ec.logger.info('on ' + d.engine + ' ' + d.name + ' quantize ' + sd.quantize);
  return {};
}
function embed(model, texts) { return texts.map(() => new Float32Array(3)); }
;({load, embed})
";

/// A CPU session runs on candle's CPU, its devices of the engine `candle`, and a load there quantizes at q8_0.
#[test]
fn a_cpu_session_runs_on_candle_and_quantizes() {
    use crate::tensor::{Device as TensorDevice, Tensor};
    let scratch = Scratch::new("session-engine");
    let log = Log::default();
    let engine = Engine::new(config(), log.hooks(None));
    let mut model = spec(&scratch, "where", Mode::Embed, WHERE, 1);
    let weights: Vec<f32> = (0..4 * 32).map(|i| (i % 7) as f32 / 7.0).collect();
    crate::tensor::save_safetensors(
        &std::collections::HashMap::from([(
            "lin.weight",
            Tensor::from_vec(weights, (4, 32), &TensorDevice::Cpu).expect("a tensor"),
        )]),
        model.dir.join("m.safetensors"),
    )
    .expect("written");
    model.files.push("m.safetensors".to_string());
    let candle = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    embed(&candle, &["x"]).expect("embeds");
    assert!(
        log.lines()
            .iter()
            .any(|line| line.ends_with("on candle cpu quantize q8_0")),
        "{:?}",
        log.lines()
    );
}

/// A model whose script steps its calls together (`start`, `step`): a step of 20 ms gives each job a token, and a job
/// ends after its `steps` steps or once its callback answers `false`; one with a `prompt` first spends that many steps
/// in it, asking its callback without a token whether it goes on. `info` counts its resets, its starts and the most
/// jobs a step had.
const BATCHES: &str = r"
({
  load() { return {resets: 0, started: 0, most: 0} },
  info(m) { return {resets: m.resets, started: m.started, most: m.most} },
  reset(m) { m.resets++; return m },
  generate(m) { return {text: 'alone', finish: 'stop'} },
  start(m, messages, opts, onToken) {
    m.started++;
    return {left: opts.steps || 3, prompt: opts.prompt || 0, onToken, text: '', stopped: false};
  },
  step(m, jobs) {
    m.most = Math.max(m.most, jobs.length);
    const t = Date.now();
    while (Date.now() - t < 20) {}
    return jobs.map((j) => {
      if (j.prompt > 0) {
        j.prompt--;
        if (j.onToken() === false) j.stopped = true;
        return j.stopped ? {text: j.text, finish: 'stop'} : null;
      }
      if (j.onToken('x') === false) j.stopped = true; else j.text += 'x';
      j.left--;
      return j.stopped || j.left <= 0 ? {text: j.text, finish: j.stopped ? 'stop' : 'length'} : null;
    });
  },
})
";

fn batching(scratch: &Scratch) -> ModelSpec {
    let mut model = spec(scratch, "batches", Mode::Chat, BATCHES, 1);
    model.settings = serde_json::json!({"batches": true, "contexts": 2});
    model
}

fn steps(n: u64) -> Request {
    Request::Generate {
        messages: serde_json::json!([]),
        options: serde_json::json!({"steps": n}),
        images: Vec::new(),
    }
}

fn info_of(session: &Session) -> serde_json::Value {
    match session.call(Request::Info) {
        Ok(Response::Info(info)) => info,
        other => panic!("info: {other:?}"),
    }
}

/// [`BATCHES`] that holds conversations too: each says with a sound how many samples it was given, and `info` which are open.
const TALKS: &str = r"
(() => {
  const chat = BATCHES
  let last = 0
  return {...chat,
    load() { return {...chat.load(), open: []} },
    info(m) { return {open: m.open, resets: m.resets} },
    held(m) { return {gpus: [], parked: m.open.length * 1000} },
    open(m, options) {
      const me = {id: ++last, heard: 0, picture: 0}
      m.open.push(me.id)
      return {
        see(file) { me.picture = file[0]; return {events: []} },
        hear(pcm, notes) {
          me.heard += pcm.length
          const said = {type: 'speech', reply: me.id, samples: 2, told: notes.length, saw: me.picture, options}
          return {events: [said], pcm: new Float32Array([me.heard, 0.5]), slots: 10, used: me.id, other: 'x'}
        },
        finish() { m.open = m.open.filter((id) => id !== me.id); return {events: []} },
      }
    },
  }
})()
";

/// A chat model whose settings say `live` holds conversations beside its chats: one a session, on the one loaded model, each
/// ended when its session ends, whatever the others do. One whose settings do not refuses them.
#[test]
fn a_chat_model_holds_conversations_beside_its_chats() {
    let scratch = Scratch::new("talks");
    let engine = Engine::new(config(), EngineHooks::default());
    let script = TALKS.replace("BATCHES", BATCHES.trim());
    let mut model = spec(&scratch, "talks", Mode::Chat, &script, 1);
    model.settings = serde_json::json!({"batches": true, "contexts": 3, "live": {"speaks": true}});
    let open = |caller: &str| engine.open(&model, caller, serde_json::json!({})).expect("opens");
    let begin = |session: &Session, who: &str| {
        let options = serde_json::json!({"instructions": who});
        assert_eq!(
            session.call(Request::OpenStream { options }).unwrap(),
            Response::StreamOpened
        );
    };
    let hear = |session: &Session, samples: usize| {
        let pcm = Pcm::F32(vec![0.0; samples]);
        let notes = serde_json::json!([{"tell": "user", "text": "hi"}]);
        match session.call(Request::Hear { pcm, notes }) {
            Ok(Response::Heard { said, pcm }) => (said, pcm),
            other => panic!("heard: {other:?}"),
        }
    };
    let (chat, one, two) = (open("a"), open("b"), open("c"));
    assert!(chat.call(Request::Finish).is_err(), "no conversation of its own");
    begin(&one, "one");
    begin(&two, "two");
    let replying = chat.send(steps(20));
    assert_eq!(hear(&one, 100).1, [100.0, 0.5]);
    let picture = Request::See { picture: vec![7, 8] };
    assert!(matches!(two.call(picture), Ok(Response::Heard { .. })));
    let (said, pcm) = hear(&two, 30);
    assert_eq!(pcm, [30.0, 0.5]);
    let event = &said["events"][0];
    assert_eq!(
        (&event["saw"], &event["told"], &event["options"]["instructions"]),
        (&7.into(), &1.into(), &"two".into())
    );
    assert_eq!((&said["used"], said.get("other")), (&2.into(), None));
    assert_eq!(hear(&one, 100).1, [200.0, 0.5], "each its own");
    // one ends with its session, in the middle of the others'
    drop(two);
    assert_eq!(info_of(&one)["open"], serde_json::json!([1]));
    assert!(matches!(replying.wait(), Ok(Response::Generated { tokens: 20, .. })));
    assert!(matches!(one.call(Request::Finish), Ok(Response::Heard { .. })));
    assert_eq!(info_of(&chat)["open"], serde_json::json!([]));
    begin(&one, "again");
    // the last one's, before the model is given a fresh state
    drop(one);
    drop(chat);
    settled(&engine);
    let next = open("d");
    assert_eq!(info_of(&next), serde_json::json!({"open": [], "resets": 1}));

    let mut plain = spec(&scratch, "plain", Mode::Chat, BATCHES, 1);
    plain.settings = serde_json::json!({"batches": true});
    let session = engine.open(&plain, "a", serde_json::json!({})).expect("opens");
    let options = serde_json::json!({});
    let refused = session.call(Request::OpenStream { options }).unwrap_err();
    assert!(matches!(refused.kind, ErrorKind::Contract(_)), "{refused}");
}

/// Sessions of a model that batches share its thread and its steps: two hold it at once (one load, past a
/// `max_concurrent` of 1), their calls run in the same steps; a third waits for a place and is refused past its wait;
/// one leaving resets nothing while another holds it, and the last one leaving resets it.
#[test]
fn sessions_of_a_batching_model_share_its_thread_and_steps() {
    let scratch = Scratch::new("batches");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            idle_unload_minutes: 5,
            ..config()
        },
        Log::default().hooks(None),
    );
    let model = batching(&scratch);
    let a = engine.open(&model, "a", serde_json::json!({})).expect("a opens");
    let b = engine.open(&model, "b", serde_json::json!({})).expect("b joins");
    let loaded = engine.loaded();
    assert_eq!((loaded.len(), loaded[0].busy), (1, 1), "one thread");
    let (ra, rb) = std::thread::scope(|s| {
        let ha = s.spawn(|| a.send(steps(10)).wait());
        let hb = s.spawn(|| b.send(steps(10)).wait());
        (ha.join().expect("a"), hb.join().expect("b"))
    });
    for r in [&ra, &rb] {
        match r {
            Ok(Response::Generated { result, tokens, .. }) => {
                assert_eq!(result["text"], "x".repeat(10));
                assert_eq!(*tokens, 10);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(info_of(&a)["most"], 2, "the two calls stepped together");
    let started = Instant::now();
    let refused = engine
        .open_bounded(
            &model,
            "c",
            serde_json::json!({}),
            OpenBounds {
                wait: Some(Duration::from_millis(200)),
                give_up: None,
                affinity: None,
                checked: &[],
            },
        )
        .expect_err("no place");
    assert!(matches!(refused.kind, ErrorKind::Busy(_)), "{refused}");
    assert!(started.elapsed() >= Duration::from_millis(200));
    drop(b);
    let c = engine.open(&model, "c", serde_json::json!({})).expect("c joins");
    assert_eq!(info_of(&c)["resets"], 0, "no reset while a holds it");
    drop(a);
    drop(c);
    let d = engine.open(&model, "d", serde_json::json!({})).expect("d opens");
    assert_eq!(info_of(&d)["resets"], 1, "the last one leaving reset it");
    assert_eq!(engine.loaded().len(), 1, "still one");
}

/// A stop reaches the stopped session's call alone: the other's goes on to its end in the same steps.
#[test]
fn a_stop_on_a_shared_model_reaches_its_own_call() {
    let scratch = Scratch::new("batch-stop");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = batching(&scratch);
    let a = engine.open(&model, "a", serde_json::json!({})).expect("a opens");
    let b = engine.open(&model, "b", serde_json::json!({})).expect("b joins");
    std::thread::scope(|s| {
        let other = s.spawn(|| b.send(steps(12)).wait());
        let mut pending = a.send(steps(200));
        assert!(matches!(pending.next(), Some(Event::Chunk(_))));
        a.stop();
        match pending.wait() {
            Ok(Response::Generated { result, stopped, .. }) => {
                assert!(stopped);
                assert_eq!(result["finish"], "stop", "{result}");
            }
            other => panic!("a: {other:?}"),
        }
        match other.join().expect("b") {
            Ok(Response::Generated { result, stopped, .. }) => {
                assert!(!stopped);
                assert_eq!(result["text"], "x".repeat(12), "{result}");
            }
            other => panic!("b: {other:?}"),
        }
    });
    assert_eq!(info_of(&b)["most"], 2);
}

/// A call in its prompt (its script asking `onToken()` without a token each step, which sends nothing) is ended there
/// by its stop, long before its prompt would end, while the other call goes on.
#[test]
fn a_stop_reaches_a_call_in_its_prompt() {
    let scratch = Scratch::new("batch-prompt-stop");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = batching(&scratch);
    let a = engine.open(&model, "a", serde_json::json!({})).expect("a opens");
    let b = engine.open(&model, "b", serde_json::json!({})).expect("b joins");
    std::thread::scope(|s| {
        let other = s.spawn(|| b.send(steps(12)).wait());
        let started = Instant::now();
        let pending = a.send(Request::Generate {
            messages: serde_json::json!([]),
            options: serde_json::json!({"prompt": 500, "steps": 3}),
            images: Vec::new(),
        });
        std::thread::sleep(Duration::from_millis(100));
        a.stop();
        match pending.wait() {
            Ok(Response::Generated {
                result,
                stopped,
                tokens,
            }) => {
                assert!(stopped);
                assert_eq!(
                    (tokens, &result["finish"], &result["text"]),
                    (0, &serde_json::json!("stop"), &serde_json::json!(""))
                );
            }
            other => panic!("a: {other:?}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ended in its prompt, not after its 500 steps"
        );
        match other.join().expect("b") {
            Ok(Response::Generated { result, stopped, .. }) => {
                assert!(!stopped);
                assert_eq!(result["text"], "x".repeat(12), "{result}");
            }
            other => panic!("b: {other:?}"),
        }
    });
}

/// A sound in a message, which a template leaves out in silence, reaches only a script that says it hears.
#[test]
fn a_sound_reaches_only_a_model_that_hears() {
    let scratch = Scratch::new("hears");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let ask = |id: &str, hears: &str| {
        let script = format!(
            "({{ {hears} load() {{ return {{}} }}, info() {{ return {{}} }}, generate(m, messages, opts) {{ \
             const [part] = messages[0].content; return {{text: `${{part.type}} ${{opts.images[part.audio].length}}`}} }} }})"
        );
        let model = spec(&scratch, id, Mode::Chat, &script, 1);
        let session = engine.open(&model, id, serde_json::json!({})).expect("opens");
        session.call(Request::Generate {
            messages: serde_json::json!([{"role": "user", "content": [{"type": "audio", "audio": 0}]}]),
            options: serde_json::json!({}),
            images: vec![vec![1, 2, 3]],
        })
    };
    match ask("deaf", "") {
        Err(error) => assert!(
            error.request_refusal().is_some_and(|why| why.contains("no sound")),
            "{error}"
        ),
        other => panic!("{other:?}"),
    }
    match ask("hearing", "hears: true,") {
        Ok(Response::Generated { result, .. }) => assert_eq!(result["text"], "audio 3"),
        other => panic!("{other:?}"),
    }
}

/// A pipeline can poll several times in one step. A late poll and a late token must both see the deadline,
/// even when the step returns a completed response before yielding to the scheduler.
#[test]
fn a_batched_deadline_reaches_polls_within_one_step() {
    let scratch = Scratch::new("batch-poll-deadline");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let script = r"
    ({
      load() { return {} },
      info(m) { return {poll: m.poll, sent: m.sent} },
      start(m, messages, opts, onToken) { return {onToken} },
      step(m, jobs) {
        const j = jobs[0];
        j.onToken();
        const t = Date.now();
        while (Date.now() - t < 100) {}
        m.poll = j.onToken();
        m.sent = j.onToken('late');
        return [{text: '', finish: 'stop'}];
      }
    })";
    let mut model = spec(&scratch, "batch-poll-deadline", Mode::Chat, script, 1);
    model.settings = serde_json::json!({"batches": true, "contexts": 1});
    let session = engine.open(&model, "a", serde_json::json!({})).expect("open");
    let mut pending = session.send_within(steps(1), Duration::from_millis(50));
    match pending.next() {
        Some(Event::Done(Err(e))) => assert!(matches!(e.kind, ErrorKind::Interrupted(_)), "{e}"),
        other => panic!("expected interruption without a token, got {other:?}"),
    }
    assert_eq!(info_of(&session), serde_json::json!({"poll": false, "sent": false}));
}

/// A call's time counts its wait for the calls before it: one that waits past its deadline is answered so then, and not
/// started, while the call that runs goes on to its end.
#[test]
fn a_waiting_calls_deadline_counts_its_wait() {
    let scratch = Scratch::new("batch-wait-deadline");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = batching(&scratch);
    model.settings = serde_json::json!({"batches": true, "contexts": 1});
    let session = engine.open(&model, "a", serde_json::json!({})).expect("opens");
    let running = session.send(steps(40));
    let began = Instant::now();
    let waiting = session.send_within(steps(1), Duration::from_millis(200));
    let late = waiting.wait().expect_err("past its deadline");
    assert!(matches!(late.kind, ErrorKind::Interrupted(_)), "{late}");
    assert!(began.elapsed() >= Duration::from_millis(200));
    assert!(matches!(running.wait(), Ok(Response::Generated { tokens: 40, .. })));
    assert_eq!(info_of(&session)["started"], 1);
}

/// Of a shared model's three places one caller holds two at most: its next open waits, and another caller has the third.
#[test]
fn a_shared_model_keeps_a_place_for_another_caller() {
    let scratch = Scratch::new("places-share");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = batching(&scratch);
    model.settings = serde_json::json!({"batches": true, "contexts": 3});
    let open = |caller: &str| {
        let bounds = OpenBounds {
            wait: Some(Duration::from_millis(100)),
            ..OpenBounds::default()
        };
        engine.open_bounded(&model, caller, serde_json::json!({}), bounds)
    };
    let first = open("a").expect("a place");
    let second = open("a").expect("a second");
    let refused = open("a").expect_err("the last is kept");
    assert!(matches!(refused.kind, ErrorKind::Busy(_)), "{refused}");
    let other = open("b").expect("the last, for another");
    drop(first);
    let again = open("a").expect("its second again");
    drop((second, other, again));
}

/// A shared model whose settings set no `contexts` is shared among as many sessions as its loaded model says (Qwen4's
/// plan's number, `contexts` on its model): one until it has loaded, then three here; a fourth waits for a place. A
/// number written `2.0` reads as 2.
#[test]
fn a_shared_model_holds_the_sessions_its_loaded_model_says() {
    let scratch = Scratch::new("places");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            ..config()
        },
        Log::default().hooks(None),
    );
    let script = BATCHES.replace(
        "load() { return {resets: 0, started: 0, most: 0} }",
        "load() { return {resets: 0, started: 0, most: 0, contexts: 3} }",
    );
    assert_ne!(script, BATCHES, "the load was given its contexts");
    let mut model = spec(&scratch, "places", Mode::Chat, &script, 1);
    model.settings = serde_json::json!({"batches": true});
    assert_eq!(super::engine::batches(&model), 1, "one until it has loaded");
    let held: Vec<Session> = ["a", "b", "c"]
        .iter()
        .map(|caller| engine.open(&model, caller, serde_json::json!({})).expect("a place"))
        .collect();
    assert_eq!(engine.loaded().len(), 1, "one model for the three");
    let refused = engine
        .open_bounded(
            &model,
            "d",
            serde_json::json!({}),
            OpenBounds {
                wait: Some(Duration::from_millis(100)),
                give_up: None,
                affinity: None,
                checked: &[],
            },
        )
        .expect_err("no place");
    assert!(
        matches!(&refused.kind, ErrorKind::Busy(why) if why.contains("3 sessions")),
        "{refused}"
    );
    drop(held);
    let mut written = model.clone();
    written.settings = serde_json::json!({"batches": true, "contexts": 2.0});
    assert_eq!(super::engine::batches(&written), 2);
}

/// A model that places itself answers its own plan with its fit while it is not loaded (Qwen4's planner, chosen by
/// its script `qwen4.js`): here a refusal, its body not being there, which marks it too large; once loaded, no plan,
/// since the device's free memory no longer counts it.
#[test]
fn a_model_that_places_itself_answers_its_plan_while_not_loaded() {
    let scratch = Scratch::new("places-itself");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let script = "({ load() { return {} }, info(m) { return {} }, generate(m) { return {text: '', finish: 'stop'} } })";
    let mut model = spec(&scratch, "qwen4", Mode::Chat, script, 1);
    model.settings = serde_json::json!({"places_itself": true, "max_tokens": 4096});
    model.files = vec!["big-00001-of-00002.gguf".to_string()];
    let report = engine.fit_spec(&model);
    let plan = report.plan.expect("its plan");
    assert_eq!((plan.device.as_str(), plan.context), ("cpu", 4096));
    assert!(
        plan.refused
            .as_deref()
            .is_some_and(|why| why.contains("big-00001-of-00002.gguf")),
        "{plan:?}"
    );
    assert_eq!(report.fit, Fit::TooLarge);
    let session = engine.open(&model, "a", serde_json::json!({})).expect("it loads");
    let report = engine.fit_spec(&model);
    assert_eq!(report.plan, None, "no plan while loaded");
    assert_ne!(report.fit, Fit::TooLarge);
    drop(session);
    // another script that places itself has no planner here
    let mut other = spec(&scratch, "other", Mode::Chat, script, 1);
    other.settings = serde_json::json!({"places_itself": true});
    assert_eq!(engine.fit_spec(&other).plan, None);
}

/// The handshake of a shared model's capacity: a caller that arrives while the first one's slow load runs waits (the
/// slot's capacity is 1 until the load is done) and joins once the loaded model says 3, rather than loading a copy;
/// with a short wait it is refused, saying the model still loads.
#[test]
fn a_caller_arriving_mid_load_joins_once_the_capacity_is_known() {
    let scratch = Scratch::new("places-mid-load");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            ..config()
        },
        Log::default().hooks(None),
    );
    let script = BATCHES.replace(
        "load() { return {resets: 0, started: 0, most: 0} }",
        "load() { const t = Date.now(); while (Date.now() - t < 400) {} return {resets: 0, started: 0, most: 0, contexts: 3} }",
    );
    assert_ne!(script, BATCHES, "the load was made slow");
    let mut model = spec(&scratch, "mid-load", Mode::Chat, &script, 1);
    model.settings = serde_json::json!({"batches": true});
    std::thread::scope(|s| {
        let first = s.spawn(|| engine.open(&model, "a", serde_json::json!({})).expect("a loads"));
        std::thread::sleep(Duration::from_millis(100));
        let short = engine
            .open_bounded(
                &model,
                "b",
                serde_json::json!({}),
                OpenBounds {
                    wait: Some(Duration::from_millis(50)),
                    give_up: None,
                    affinity: None,
                    checked: &[],
                },
            )
            .expect_err("no place yet");
        assert!(
            matches!(&short.kind, ErrorKind::Busy(why) if why.contains("while it loads")),
            "{short}"
        );
        let joiner = engine
            .open(&model, "c", serde_json::json!({}))
            .expect("c joins once loaded");
        let held = first.join().expect("a");
        assert_eq!(engine.loaded().len(), 1, "one model, not a copy");
        assert_eq!(engine.loaded()[0].busy, 1, "one slot held by both");
        drop((held, joiner));
    });
}

const IMAGE: &str = r"
({
  load(weights, conf) { return {}; },
  generate_image(model, prompt, opts, onStep) {
    const {width, height, steps} = opts;
    for (let i = 0; i <= steps; i++) {
      if (onStep({step: i, steps, stage: 'step'}) === false) return {width, height, seed: opts.seed};
    }
    const pixels = new Uint8Array(prompt === 'short' ? 5 : width * height * 3).fill(7);
    return {width, height, pixels, seed: opts.seed, noise: opts.noise === undefined};
  },
})
";

/// An image's steps stream, its pixels come back as bytes apart from the rest, and a stop gives none.
#[test]
fn an_image_streams_its_steps_and_gives_its_pixels() {
    let scratch = Scratch::new("image");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let model = spec(&scratch, "tiny-image", Mode::Image, IMAGE, 1);
    let session = engine
        .open(&model, "call-1", serde_json::json!({"width": 4, "height": 2}))
        .expect("opens");
    let image = |prompt: &str, steps: u64| Request::GenerateImage {
        prompt: prompt.to_string(),
        options: serde_json::json!({"steps": steps, "seed": 9, "noise": [1]}),
        images: Vec::new(),
    };
    let mut steps = Vec::new();
    let mut pending = session.send(image("a fox", 2));
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Step { step }) => steps.push(step["step"].as_u64()),
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => break result,
        }
    };
    assert_eq!(steps, [Some(0), Some(1), Some(2)]);
    assert_eq!(
        done.expect("an image"),
        Response::Image {
            pixels: vec![7; 24],
            width: 4,
            height: 2,
            stopped: false,
            result: serde_json::json!({"seed": 9, "noise": true}),
        },
        "and a request's options give no tensors"
    );
    let mut pending = session.send(image("a fox", 1_000_000));
    pending.next();
    pending.stop();
    let Ok(Response::Image { pixels, stopped, .. }) = pending.wait() else {
        panic!("a stopped image");
    };
    assert!(stopped && pixels.is_empty());
    let error = session.call(image("short", 1)).expect_err("too few pixels");
    assert!(error.to_string().contains("5 bytes of pixels for 4 by 2"), "{error}");
}

/// A side past the model's own `max_side` is refused as asked for, before its script runs, and the session goes on.
#[test]
fn an_image_past_the_models_own_size_is_refused_as_the_callers_mistake() {
    let scratch = Scratch::new("image-side");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = spec(&scratch, "small-image", Mode::Image, IMAGE, 1);
    model.settings = serde_json::json!({"max_side": 8});
    let session = engine
        .open(&model, "call-1", serde_json::json!({"width": 4, "height": 2}))
        .expect("opens");
    let image = |options: serde_json::Value| Request::GenerateImage {
        prompt: "a fox".to_string(),
        options,
        images: Vec::new(),
    };
    let error = session
        .call(image(serde_json::json!({"steps": 1, "height": 16})))
        .expect_err("too high");
    let said = error.to_string();
    let why = moqui_ml_proto::image::making_refusal(&said).expect("the caller's mistake");
    assert!(why.contains("height 16") && why.contains('8'), "{said}");
    let made = session.call(image(serde_json::json!({"steps": 1, "height": 8})));
    assert!(matches!(made, Ok(Response::Image { height: 8, .. })), "{made:?}");
}

/// One loaded image model serves its callers in turn: another waits, also while the model gets its fresh state between
/// two, and no copy is loaded beside it.
#[test]
fn callers_of_an_image_model_wait_for_the_one_loaded() {
    let scratch = Scratch::new("image-turns");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let script = IMAGE.replace(
        "load(weights, conf) { return {}; },",
        "load(weights, conf) { return {}; },\n  reset(model) { const t = Date.now(); while (Date.now() - t < 60) {} },",
    );
    assert_ne!(script, IMAGE, "its reset was made slow");
    let model = spec(&scratch, "turns", Mode::Image, &script, 1);
    let short = OpenBounds {
        wait: Some(Duration::from_millis(30)),
        give_up: None,
        affinity: None,
        checked: &[],
    };
    let first = engine.open(&model, "a", serde_json::json!({})).expect("a loads it");
    let busy = engine.open_bounded(&model, "b", serde_json::json!({}), short);
    assert!(
        matches!(&busy, Err(e) if matches!(e.kind, ErrorKind::Busy(_))),
        "{busy:?}"
    );
    drop(first);
    // at once, as the next request of a client that had its answer
    let second = engine.open(&model, "b", serde_json::json!({})).expect("b has it next");
    assert_eq!(engine.loaded().len(), 1, "one model, not a copy");
    drop(second);
}

const VIDEO: &str = r"
({
  load(weights, conf) { return {}; },
  generate_video(model, prompt, opts, onPart) {
    const {width, height, frames} = opts;
    // 'on' and 'on silent' go on until they are stopped
    for (let i = 0; i <= 2 || prompt.startsWith('on'); i++) {
      if (onPart({step: Math.min(i, 2), steps: 2, stage: 'step'}) === false) return prompt.endsWith('silent') ? {} : {stopped: true};
    }
    for (let i = 0; i < frames; i++) {
      const pixels = new Uint8Array(prompt === 'short' ? 5 : width * height * 3).fill(i);
      if (onPart({pixels, frames: 1, width, height}) === false) return {stopped: true};
    }
    return prompt === 'silent' ? {} : {seed: opts.seed, tensors: opts.noises !== undefined, stopped: false};
  },
})
";

/// A video's steps stream and then its frames, each as they are made; frames of another size than they say are refused, and a
/// size past the model's own is the caller's mistake.
#[test]
fn a_video_streams_its_steps_and_then_its_frames() {
    let scratch = Scratch::new("video");
    let engine = Engine::new(config(), Log::default().hooks(None));
    let mut model = spec(&scratch, "tiny-video", Mode::Video, VIDEO, 1);
    model.settings = serde_json::json!({"max_pixels": 8, "max_frames": 5});
    let session = engine.open(&model, "call-1", serde_json::json!({})).expect("opens");
    let video = |prompt: &str, height: u32| Request::GenerateVideo {
        prompt: prompt.to_string(),
        options: serde_json::json!({"width": 2, "height": height, "frames": 3, "seed": 9, "noises": [1]}),
    };
    let (mut steps, mut frames) = (0, Vec::new());
    let mut pending = session.send(video("a fox", 4));
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Step { .. }) => steps += 1,
            Event::Chunk(Chunk::Pictures {
                pixels,
                frames: 1,
                width: 2,
                height: 4,
            }) => frames.push(pixels),
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => break result,
        }
    };
    assert_eq!((steps, frames), (3, vec![vec![0; 24], vec![1; 24], vec![2; 24]]));
    let result = serde_json::json!({"seed": 9, "tensors": false, "stopped": false});
    assert_eq!(done.expect("a video"), Response::Video { stopped: false, result });
    let mut pending = session.send(video("on", 4));
    pending.next();
    pending.stop();
    assert!(matches!(pending.wait(), Ok(Response::Video { stopped: true, .. })));
    // a script that does not say whether it was stopped: it was when the caller asked it to
    let mut pending = session.send(video("on silent", 4));
    pending.next();
    pending.stop();
    assert!(matches!(pending.wait(), Ok(Response::Video { stopped: true, .. })));
    let done = session.call(video("silent", 4));
    assert!(matches!(done, Ok(Response::Video { stopped: false, .. })), "{done:?}");
    let error = session.call(video("short", 4)).expect_err("too few pixels").to_string();
    assert!(error.contains("5 bytes for 1 frames of 2 by 4"), "{error}");
    let error = session.call(video("a fox", 5)).expect_err("too large").to_string();
    assert!(moqui_ml_proto::image::making_refusal(&error).is_some(), "{error}");
}
