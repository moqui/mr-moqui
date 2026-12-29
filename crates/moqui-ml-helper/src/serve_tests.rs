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

//! The helper's loop driven as the server drives it, over pipes in this process, with the real engine on tiny weights
//! (a 4 x 4 safetensors) and small model scripts written here.

use std::io::{PipeReader, PipeWriter};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use moqui_ml_proto::message::{read_message, write_message, Body, Configure, DeviceInfo, Envelope};
use moqui_ml_proto::types::{
    Chunk, DeviceKind, EmbedKind, EngineConfig, ErrorKind, Mode, ModelSpec, Need, OpenBounds, Pcm, Request, Response,
};
use serde_json::json;

use super::{serve, Options, EXIT_GPU};

/// `w`, 4 x 4 f32: 2 on the diagonal, and 1 at row 0, column 3.
pub(crate) fn safetensors() -> Vec<u8> {
    let mut values = [0f32; 16];
    for i in 0..4 {
        values[i * 5] = 2.0;
    }
    values[3] = 1.0;
    let mut header = json!({"w": {"dtype": "F32", "shape": [4, 4], "data_offsets": [0, 64]}}).to_string();
    while !header.len().is_multiple_of(8) {
        header.push(' ');
    }
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// An embedder on the tiny weights: a text's vector is `[length, 1, 0, 0] x w`; it logs each call.
pub(crate) const EMBED: &str = r"
;({
  load(weights, conf) {
    const sd = ec.ml.load(weights.files['model.safetensors']);
    return {w: sd.get('w')};
  },
  embed(model, texts, opts) {
    ec.logger.info('embedding ' + texts.length);
    return texts.map((t) => ec.ml.tensor(new Float32Array([t.length, 1, 0, 0])).unsqueeze(0).matmul(model.w)
      .squeeze(0).to_array());
  },
})
";

/// Speech: `frames` frames of 1920 samples (each sample its frame's number), or until stopped when `frames` is 0.
pub(crate) const TTS: &str = r"
;({
  load() { return {}; },
  voices() { return ['a']; },
  speak(model, text, opts, onFrame) {
    const frames = Number(text);
    for (let i = 0; frames === 0 || i < frames; i++) {
      if (onFrame(new Float32Array(1920).fill(i), [{start: i * 0.08, end: (i + 1) * 0.08, text: 'w' + i}]) === false) {
        return {stopped: true};
      }
    }
    return {};
  },
})
";

const STT: &str = r"
;({
  load() { return {}; },
  open(model, opts) {
    let n = 0;
    return {
      push(pcm) { n += pcm.length; return {text: pcm.length ? 'so far ' + n : 'partial ' + n}; },
      finish() { return {language: opts.language || 'en', text: 'total ' + n}; },
    };
  },
})
";

/// A model of `mode` with `script`, its one file the tiny weights.
pub(crate) fn spec(dir: &Path, id: &str, mode: Mode, script: &str) -> ModelSpec {
    let model = dir.join(id);
    std::fs::create_dir_all(&model).unwrap();
    std::fs::write(model.join("model.safetensors"), safetensors()).unwrap();
    let path = dir.join(format!("{id}.js"));
    std::fs::write(&path, script).unwrap();
    ModelSpec {
        id: id.to_string(),
        mode,
        script: path,
        script_sha256: None,
        settings: json!({}),
        dir: model,
        files: vec!["model.safetensors".to_string()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 64,
            working_bytes: 1 << 20,
            exact: true,
        },
        dtype: None,
        device: Some(DeviceKind::Cpu),
        lib_roots: Vec::new(),
    }
}

pub(crate) fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-ml-helper-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// The server's side of a helper running in this process.
struct Server {
    to: Option<PipeWriter>,
    from: PipeReader,
    spill: PathBuf,
    helper: Option<JoinHandle<i32>>,
    next: u64,
    dir: PathBuf,
}

impl Server {
    /// A helper started, its hello read, welcomed and configured with `config`'s engine.
    fn start(name: &str, config: impl FnOnce(&mut EngineConfig)) -> Server {
        Server::start_on(name, || None, config)
    }

    /// The same, whose GPUs are as `lost_gpu` says after a call that failed.
    fn start_on(name: &str, lost_gpu: fn() -> Option<String>, config: impl FnOnce(&mut EngineConfig)) -> Server {
        let dir = scratch(name);
        let spill = dir.join("spill");
        std::fs::create_dir_all(&spill).unwrap();
        let (to_read, to) = std::io::pipe().unwrap();
        let (from, from_write) = std::io::pipe().unwrap();
        let options = Options {
            version: "test".to_string(),
            revision: "test-revision".to_string(),
            confine: false,
            hooks: None,
            devices: Some(vec![DeviceInfo {
                kind: DeviceKind::Cpu.into(),
                name: "cpu".to_string(),
                total_bytes: None,
                free_bytes: None,
                bf16: None,
                integrated: None,
                beats_cpu: None,
            }]),
            lost_gpu,
        };
        let helper = std::thread::spawn(move || serve(to_read, from_write, options));
        let mut server = Server {
            to: Some(to),
            from,
            spill,
            helper: Some(helper),
            next: 1,
            dir,
        };
        let Body::Hello(hello) = server.read().body else {
            panic!("the helper's first message is its hello");
        };
        assert_eq!(hello.protocol, moqui_ml_proto::PROTOCOL);
        assert_eq!(hello.devices.len(), 1);
        // its build: the version and the source revision it was started with
        assert_eq!(hello.version, "test");
        assert_eq!(hello.revision.as_deref(), Some("test-revision"));
        server.send(Envelope::new(Body::Welcome {
            protocol: moqui_ml_proto::PROTOCOL.1,
        }));
        let mut engine = EngineConfig {
            models_location: server.dir.clone(),
            idle_unload_minutes: 0,
            device: DeviceKind::Cpu,
            ..EngineConfig::default()
        };
        config(&mut engine);
        let mut configure = Configure::of(engine);
        configure.spill = Some(server.spill.clone());
        server.send(Envelope::new(Body::Configure(configure)));
        // its engine ready, it says its status unasked (READY_STATUS), its devices as auto weighs them
        let ready = server.answer();
        assert_eq!(ready.call, None, "{ready:?}");
        let Body::Status(status) = ready.body else {
            panic!("the helper says its status once ready: {ready:?}");
        };
        assert_eq!(status.devices.len(), 1);
        assert_eq!(status.devices[0].beats_cpu, None);
        server
    }

    fn send(&mut self, message: Envelope) {
        write_message(self.to.as_mut().expect("open"), &message, Some(&self.spill)).unwrap();
    }

    fn read(&mut self) -> Envelope {
        read_message(&mut self.from, Some(&self.spill))
            .unwrap()
            .expect("a message")
    }

    /// The next message that is not a log line.
    fn answer(&mut self) -> Envelope {
        loop {
            let message = self.read();
            if !matches!(message.body, Body::Log(_)) {
                return message;
            }
        }
    }

    fn call_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Opens a session of `spec`; its id.
    fn open(&mut self, spec: &ModelSpec) -> u64 {
        let call = self.open_call(spec);
        let answer = self.answer();
        assert_eq!(answer.call, Some(call));
        assert_eq!(answer.body, Body::Opened, "{answer:?}");
        answer.session.expect("the session's id")
    }

    fn open_call(&mut self, spec: &ModelSpec) -> u64 {
        let call = self.call_id();
        self.send(Envelope::of_call(
            call,
            Body::Open {
                spec: spec.clone(),
                caller: "user-1".to_string(),
                options: json!({}),
                bounds: OpenBounds::default(),
            },
        ));
        call
    }

    /// Sends `request` on `session`; its call.
    fn call(&mut self, session: u64, request: Request) -> u64 {
        let call = self.call_id();
        self.send(Envelope::on_session(
            Some(call),
            session,
            Body::Call {
                request,
                timeout: Some(Duration::from_secs(20)),
            },
        ));
        call
    }

    /// The input closed: the helper's exit code.
    fn end(mut self) -> i32 {
        self.to.take();
        self.helper.take().unwrap().join().unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn an_open_session_embeds_on_its_weights_and_its_log_lines_reach_the_server() {
    let mut server = Server::start("embed", |_| {});
    let spec = spec(&server.dir, "tiny-embed", Mode::Embed, EMBED);
    let session = server.open(&spec);
    let call = server.call(
        session,
        Request::Embed {
            texts: vec!["ab".to_string(), "abcd".to_string()],
            kind: EmbedKind::Query,
        },
    );
    let log = server.read();
    let Body::Log(record) = log.body else {
        panic!("the script's log line first: {log:?}");
    };
    assert_eq!(
        (record.model.as_deref(), record.message.as_str()),
        (Some("tiny-embed"), "embedding 2")
    );
    let done = server.answer();
    assert_eq!((done.call, done.session), (Some(call), Some(session)));
    // [len, 1, 0, 0] x w: 2 x len, 2, 0, len (the vectors crossed as the payload)
    assert_eq!(
        done.body,
        Body::Done(Response::Embeddings {
            vectors: vec![vec![4.0, 2.0, 0.0, 2.0], vec![8.0, 2.0, 0.0, 4.0]],
        })
    );
    // the model's status, fit and unload while it is held, then after it is let go
    let ask = server.call_id();
    server.send(Envelope::of_call(ask, Body::AskStatus));
    let Body::Status(status) = server.answer().body else {
        panic!("a status");
    };
    assert_eq!(status.loaded.len(), 1);
    assert_eq!((status.loaded[0].id.as_str(), status.loaded[0].busy), ("tiny-embed", 1));
    server.send(Envelope::on_session(None, session, Body::Close));
    let ask = server.call_id();
    server.send(Envelope::of_call(
        ask,
        Body::AskFit {
            model: "tiny-embed".to_string(),
            need: spec.need,
        },
    ));
    assert_eq!(server.answer().body, Body::Fit(moqui_ml_proto::types::Fit::Fits));
    // a closed session's call is refused, naming it
    let late = server.call(session, Request::Voices);
    let refused = server.answer();
    assert_eq!(refused.call, Some(late));
    assert!(
        matches!(&refused.body, Body::Error { message } if message.contains("no session")),
        "{refused:?}"
    );
    let ask = server.call_id();
    server.send(Envelope::of_call(
        ask,
        Body::Unload {
            model: "tiny-embed".to_string(),
        },
    ));
    let unloaded = server.answer();
    assert_eq!(unloaded.call, Some(ask));
    assert!(
        matches!(unloaded.body, Body::Unloaded { sessions: 0 | 1 }),
        "{unloaded:?}"
    );
    assert_eq!(server.end(), 0, "the end of its input ends the helper");
}

#[test]
fn speech_streams_as_frames_of_samples_and_a_cancel_stops_it() {
    let mut server = Server::start("speak", |_| {});
    let spec = spec(&server.dir, "tiny-tts", Mode::Tts, TTS);
    let session = server.open(&spec);
    let speak = |text: &str| Request::Speak {
        text: text.to_string(),
        voice: None,
        rate: None,
    };
    let call = server.call(session, speak("3"));
    for i in 0..3 {
        let frame = server.answer();
        assert_eq!(frame.call, Some(call));
        let Body::Chunk(Chunk::Frame { pcm, timings }) = frame.body else {
            panic!("a frame: {frame:?}");
        };
        assert_eq!(pcm, vec![i as f32; 1920]);
        assert_eq!(timings[0]["text"], format!("w{i}"));
    }
    assert_eq!(
        server.answer().body,
        Body::Done(Response::Spoken {
            frames: 3,
            stopped: false
        })
    );
    // endless until canceled: the callback answers false from then on, and the script ends the call itself
    let call = server.call(session, speak("0"));
    let first = server.answer();
    assert!(matches!(first.body, Body::Chunk(Chunk::Frame { .. })), "{first:?}");
    server.send(Envelope::of_call(call, Body::Cancel { ask: false }));
    let done = loop {
        let message = server.answer();
        if !matches!(message.body, Body::Chunk(_)) {
            break message;
        }
    };
    assert_eq!(done.call, Some(call));
    assert!(
        matches!(done.body, Body::Done(Response::Spoken { stopped: true, .. })),
        "{done:?}"
    );
    // the session goes on
    server.call(session, speak("1"));
    assert!(matches!(server.answer().body, Body::Chunk(_)));
    assert!(matches!(server.answer().body, Body::Done(_)));
    server.send(Envelope::new(Body::Shutdown));
    assert_eq!(server.end(), 0);
}

/// A call's chunks go no further ahead of the server's caller than [`CHUNKS_AHEAD`]: the rest wait in the script until the
/// server says some were taken, or that it waits for none.
#[test]
fn a_calls_chunks_wait_for_the_servers_caller() {
    use moqui_ml_proto::message::CHUNKS_AHEAD;
    let mut server = Server::start("paced", |_| {});
    let spec = spec(&server.dir, "tiny-tts", Mode::Tts, TTS);
    let session = server.open(&spec);
    let text = "300".to_string();
    let speak = Request::Speak {
        text,
        voice: None,
        rate: None,
    };
    let call = server.call(session, speak);
    let chunks = |server: &mut Server, count: u64| {
        for _ in 0..count {
            let message = server.answer();
            assert!(matches!(message.body, Body::Chunk(_)), "{message:?}");
        }
        // the next thing it says is the answer to this, not another chunk
        let ask = server.call_id();
        server.send(Envelope::of_call(ask, Body::AskStatus));
        let message = server.answer();
        assert!(matches!(message.body, Body::Status(_)), "{message:?}");
    };
    chunks(&mut server, CHUNKS_AHEAD);
    server.send(Envelope::of_call(call, Body::Taken { chunks: 10 }));
    chunks(&mut server, 10);
    server.send(Envelope::of_call(call, Body::Taken { chunks: u64::MAX }));
    for _ in CHUNKS_AHEAD + 10..300 {
        assert!(matches!(server.answer().body, Body::Chunk(_)));
    }
    assert!(matches!(server.answer().body, Body::Done(_)));
    server.send(Envelope::new(Body::Shutdown));
    assert_eq!(server.end(), 0);
}

#[test]
fn a_stream_keeps_its_state_across_calls_and_its_partial_is_an_empty_push() {
    let mut server = Server::start("stream", |_| {});
    let spec = spec(&server.dir, "tiny-stt", Mode::Stt, STT);
    let session = server.open(&spec);
    server.call(session, Request::OpenStream { options: json!({}) });
    assert_eq!(server.answer().body, Body::Done(Response::StreamOpened));
    let transcript = |text: &str| moqui_ml_proto::types::Transcript {
        language: None,
        segments: Vec::new(),
        text: Some(text.to_string()),
    };
    server.call(
        session,
        Request::Push {
            pcm: Pcm::I16(vec![7; 1600]),
        },
    );
    assert_eq!(
        server.answer().body,
        Body::Done(Response::Transcript(transcript("so far 1600")))
    );
    server.call(
        session,
        Request::Push {
            pcm: Pcm::F32(vec![0.25; 800]),
        },
    );
    assert_eq!(
        server.answer().body,
        Body::Done(Response::Transcript(transcript("so far 2400")))
    );
    server.call(
        session,
        Request::Push {
            pcm: Pcm::F32(Vec::new()),
        },
    );
    assert_eq!(
        server.answer().body,
        Body::Done(Response::Transcript(transcript("partial 2400")))
    );
    server.call(session, Request::Finish);
    let Body::Done(Response::Transcript(done)) = server.answer().body else {
        panic!("the whole transcript");
    };
    assert_eq!(done.text.as_deref(), Some("total 2400"));
    assert_eq!(server.end(), 0);
}

/// An embedder that serves one text and refuses more.
const ONE_TEXT: &str = r"
;({
  load() { return {}; },
  embed(model, texts) {
    if (texts.length !== 1) throw new Error('one text at a time');
    return [[1, 0]];
  },
})
";

/// A call that fails says why and its session goes on; where a GPU takes no more work the helper ends after the answer,
/// for the server to start another.
#[test]
fn a_failed_call_ends_the_helper_only_when_a_gpu_takes_no_more_work() {
    let texts = |n: usize| Request::Embed {
        texts: vec!["a".to_string(); n],
        kind: EmbedKind::Query,
    };
    let lost: fn() -> Option<String> = || Some("cuda:0: no more work".to_string());
    for (name, lost_gpu) in [("well", (|| None) as fn() -> Option<String>), ("lost", lost)] {
        let mut server = Server::start_on(name, lost_gpu, |_| {});
        let spec = spec(&server.dir, "one-text", Mode::Embed, ONE_TEXT);
        let session = server.open(&spec);
        server.call(session, texts(1));
        assert!(matches!(server.answer().body, Body::Done(_)), "{name}");
        let refused = server.call(session, texts(2));
        let answer = server.answer();
        assert_eq!(answer.call, Some(refused), "{name}");
        let Body::Failed(error) = answer.body else {
            panic!("{name}: {answer:?}");
        };
        assert!(
            matches!(&error.kind, ErrorKind::Script(why) if why.contains("one text")),
            "{error:?}"
        );
        if name == "well" {
            server.call(session, texts(1));
            assert!(matches!(server.answer().body, Body::Done(_)));
            assert_eq!(server.end(), 0);
        } else {
            // it ends by itself, its input still open
            assert_eq!(server.helper.take().unwrap().join().unwrap(), EXIT_GPU);
        }
    }
}

#[test]
fn a_canceled_open_gives_up_its_wait_and_a_failed_one_says_why() {
    let mut server = Server::start("queue", |engine| engine.max_concurrent = 1);
    let spec = spec(&server.dir, "tiny-embed", Mode::Embed, EMBED);
    let held = server.open(&spec);
    // a second caller waits for the one thread
    let waiting = server.open_call(&spec);
    std::thread::sleep(Duration::from_millis(100));
    server.send(Envelope::of_call(waiting, Body::Cancel { ask: false }));
    let answer = server.answer();
    assert_eq!(answer.call, Some(waiting));
    let Body::Failed(error) = answer.body else {
        panic!("given up: {answer:?}");
    };
    assert!(matches!(error.kind, ErrorKind::Busy(_)), "{error:?}");
    // a script that does not load fails its open, naming the model
    let broken = spec_broken(&server.dir);
    let call = server.open_call(&broken);
    server.send(Envelope::on_session(None, held, Body::Close));
    let answer = server.answer();
    assert_eq!(answer.call, Some(call));
    let Body::Failed(error) = answer.body else {
        panic!("a failed open: {answer:?}");
    };
    assert_eq!(error.model, "tiny-broken");
    assert!(matches!(error.kind, ErrorKind::Load(_)), "{error:?}");
    assert_eq!(server.end(), 0);
}

fn spec_broken(dir: &Path) -> ModelSpec {
    spec(
        dir,
        "tiny-broken",
        Mode::Embed,
        "({load() { throw new Error('no weights here'); }})",
    )
}

#[test]
fn a_refused_hello_or_another_version_exits_with_the_version_code() {
    for answer in [
        Body::Refused {
            reason: "another version".to_string(),
        },
        Body::Welcome { protocol: 99 },
    ] {
        let (to_read, mut to) = std::io::pipe().unwrap();
        let (mut from, from_write) = std::io::pipe().unwrap();
        let options = Options {
            version: "test".to_string(),
            revision: "test-revision".to_string(),
            confine: false,
            hooks: None,
            devices: Some(Vec::new()),
            lost_gpu: || None,
        };
        let helper = std::thread::spawn(move || serve(to_read, from_write, options));
        assert!(matches!(
            read_message(&mut from, None).unwrap().unwrap().body,
            Body::Hello(_)
        ));
        write_message(&mut to, &Envelope::new(answer), None).unwrap();
        assert_eq!(helper.join().unwrap(), moqui_ml_proto::EXIT_VERSION);
    }
}

/// A helper welcomed to a version before READY_STATUS (a server of an older build) says no status unasked: the first
/// answer after its configure is the one asked for.
#[test]
fn a_helper_welcomed_before_ready_status_says_no_status_unasked() {
    let (to_read, mut to) = std::io::pipe().unwrap();
    let (mut from, from_write) = std::io::pipe().unwrap();
    let options = Options {
        version: "test".to_string(),
        revision: "test-revision".to_string(),
        confine: false,
        hooks: None,
        devices: Some(Vec::new()),
        lost_gpu: || None,
    };
    let helper = std::thread::spawn(move || serve(to_read, from_write, options));
    assert!(matches!(
        read_message(&mut from, None).unwrap().unwrap().body,
        Body::Hello(_)
    ));
    let older = moqui_ml_proto::READY_STATUS - 1;
    write_message(&mut to, &Envelope::new(Body::Welcome { protocol: older }), None).unwrap();
    let engine = EngineConfig {
        idle_unload_minutes: 0,
        device: DeviceKind::Cpu,
        ..EngineConfig::default()
    };
    write_message(&mut to, &Envelope::new(Body::Configure(Configure::of(engine))), None).unwrap();
    write_message(&mut to, &Envelope::of_call(7, Body::AskStatus), None).unwrap();
    let answer = loop {
        let message = read_message(&mut from, None).unwrap().unwrap();
        if !matches!(message.body, Body::Log(_)) {
            break message;
        }
    };
    assert_eq!(answer.call, Some(7), "{answer:?}");
    assert!(matches!(answer.body, Body::Status(_)), "{answer:?}");
    drop(to);
    assert_eq!(helper.join().unwrap(), 0);
}

#[test]
fn a_cancel_of_a_queued_call_stops_the_one_running_before_it_as_a_sessions_stop_does() {
    let mut server = Server::start("queued", |_| {});
    let spec = spec(&server.dir, "tiny-tts", Mode::Tts, TTS);
    let session = server.open(&spec);
    let speak = |text: &str| Request::Speak {
        text: text.to_string(),
        voice: None,
        rate: None,
    };
    // endless until stopped, and a call queued behind it
    let running = server.call(session, speak("0"));
    let first = server.answer();
    assert!(matches!(first.body, Body::Chunk(_)), "{first:?}");
    let queued = server.call(session, speak("1"));
    server.send(Envelope::of_call(queued, Body::Cancel { ask: false }));
    let mut ended = Vec::new();
    while ended.len() < 2 {
        let message = server.answer();
        if !matches!(message.body, Body::Chunk(_)) {
            ended.push(message);
        }
    }
    assert_eq!(ended[0].call, Some(running), "{ended:?}");
    assert!(
        matches!(ended[0].body, Body::Done(Response::Spoken { stopped: true, .. })),
        "the running call stopped: {ended:?}"
    );
    assert_eq!(ended[1].call, Some(queued));
    assert!(
        matches!(
            ended[1].body,
            Body::Done(Response::Spoken { stopped: true, .. }) | Body::Failed(_)
        ),
        "the queued call stopped as it started: {ended:?}"
    );
    assert_eq!(server.end(), 0);
}

#[test]
fn the_readers_answers_are_sent_while_a_stream_fills_the_queue() {
    let mut server = Server::start("full", |_| {});
    let spec = spec(&server.dir, "tiny-tts", Mode::Tts, TTS);
    let session = server.open(&spec);
    // an endless stream the server does not read: the pipe, then the writer's data queue, fill
    let stream = server.call(
        session,
        Request::Speak {
            text: "0".to_string(),
            voice: None,
            rate: None,
        },
    );
    // a few milliseconds fill them; each moment more is frames the session thread holds and sends after the cancel
    std::thread::sleep(Duration::from_millis(100));
    let asks: Vec<u64> = (0..8)
        .map(|_| {
            let ask = server.call_id();
            server.send(Envelope::of_call(ask, Body::AskStatus));
            ask
        })
        .collect();
    std::thread::sleep(Duration::from_millis(50));
    server.send(Envelope::of_call(stream, Body::Cancel { ask: false }));
    let mut answered = Vec::new();
    loop {
        let message = server.answer();
        if let Body::Status(_) = message.body {
            answered.extend(message.call);
        }
        if message.call == Some(stream) && !matches!(message.body, Body::Chunk(_)) {
            break;
        }
    }
    assert_eq!(answered, asks, "every status answered, none dropped");
    assert_eq!(server.end(), 0);
}
