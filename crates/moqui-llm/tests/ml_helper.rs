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

//! The engine in the built `moqui-ml-helper` binary (plans/archive/ML-Helper.md H-4, "Done when"): the server's
//! `RemoteEngine` starts it (held by Landlock to this test's directories on Linux), and through it a session opens,
//! a stream transcribes (pushes, the partial of an empty push, its finish), speech comes back as frames of samples,
//! texts embed, a chat streams its tokens, a call is canceled in the middle, and a helper killed during a call fails
//! that call, closes its session, and is started again for the next open. The helper is the workspace's
//! (`cargo build -p moqui-ml-helper`; `cargo test --workspace` builds it), or `MOQUI_ML_HELPER`'s: with none built the
//! tests say so and pass over, and one of another version than this test's is refused (rebuild it).
//!
//! On a GPU: `MOQUI_ML_HELPER_DEVICE=cuda` (a `cuda` build of the helper), `vulkan` (a `vulkan` build) or `metal`
//! (the helper as built on macOS) runs the tiny weights on that device through the helper under its sandbox (none on
//! macOS), and its hello reports the device's free memory as admission reads it; without it that test passes over.

#![cfg(unix)]

use std::path::PathBuf;
use std::time::Instant;

use moqui_llm::local::remote::{built_helper, probe, Event, HelperConf, OpenBounds, RemoteEngine, RemoteSession};
use moqui_ml_proto::types::{
    Chunk, DeviceKind, EmbedKind, EngineConfig, ErrorKind, Mode, ModelSpec, Need, Pcm, Request, Response, Transcript,
};
use serde_json::json;

const STT: &str = r"
;({
  load() { return {}; },
  open(model, opts) {
    let n = 0;
    return {
      push(pcm) { n += pcm.length; return {text: pcm.length ? 'so far ' + n : 'partial at ' + n}; },
      finish() { return {language: 'en', text: 'heard ' + n}; },
    };
  },
})
";

/// `text` frames of 1920 samples each its frame's number; `0` until stopped.
const LIVE: &str = r"
({
  load() { return {}; },
  open(model, opts) {
    let shown = 0;
    return {
      see(picture) { shown = picture.length; },
      hear(pcm, notes) {
        return {events: [opts.instructions, ...notes, shown], used: pcm.length, pcm: new Float32Array(480).fill(0.5)};
      },
      finish() { return []; },
    };
  },
})";

const TTS: &str = r"
;({
  load() { return {}; },
  speak(model, text, opts, onFrame) {
    const frames = Number(text);
    for (let i = 0; frames === 0 || i < frames; i++) {
      if (onFrame(new Float32Array(1920).fill(i), []) === false) return {stopped: true};
    }
    return {};
  },
})
";

const EMBED: &str = r"
;({
  load() { return {}; },
  embed(model, texts) { return texts.map((t) => new Float32Array([t.length, 0.5])); },
})
";

const CHAT: &str = r"
;({
  load() { return {}; },
  info() { return {context: 2048}; },
  generate(model, messages, opts, onToken) {
    const words = messages[messages.length - 1].content.split(' ');
    for (const word of words) if (onToken(word) === false) return {text: '', stopped: true};
    return {text: words.join(' ')};
  },
})
";

/// An embedder on tiny weights (a 4 x 4 safetensors): a text's vector is `[length, 1, 0, 0] x w`, computed on the
/// session's device.
const TENSOR_EMBED: &str = r"
;({
  load(weights, conf) {
    const sd = ec.ml.load(weights.files['model.safetensors']);
    return {w: sd.get('w')};
  },
  embed(model, texts, opts) {
    return texts.map((t) => ec.ml.tensor(new Float32Array([t.length, 1, 0, 0])).unsqueeze(0).matmul(model.w)
      .squeeze(0).to_array());
  },
})
";

/// `w`, 4 x 4 f32: 2 on the diagonal, and 1 at row 0, column 3.
fn safetensors() -> Vec<u8> {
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

/// The built helper, when there is one of this test's version: `None` (said) when none is built; a helper of another
/// version is refused, since it is not the code under test.
fn helper() -> Option<PathBuf> {
    let Some(program) = built_helper() else {
        eprintln!(
            "passed over: no moqui-ml-helper is built (cargo build -p moqui-ml-helper, which cargo test --workspace \
             does, or name one in MOQUI_ML_HELPER)"
        );
        return None;
    };
    let hello = probe(&program.display().to_string())
        .unwrap_or_else(|why| panic!("{} did not say hello: {why}", program.display()));
    assert_eq!(
        hello.version,
        env!("CARGO_PKG_VERSION"),
        "{} is of another version than this test: rebuild it (cargo build -p moqui-ml-helper)",
        program.display()
    );
    Some(program)
}

struct Bed {
    dir: PathBuf,
    engine: RemoteEngine,
}

impl Bed {
    /// A bed on the CPU, in a directory of its own (`name`).
    fn new(name: &str) -> Option<Bed> {
        Bed::on(DeviceKind::Cpu, name)
    }

    /// A bed whose sessions run on `device`, in a directory of its own (`name`).
    fn on(device: DeviceKind, name: &str) -> Option<Bed> {
        let program = helper()?;
        let dir = std::env::temp_dir().join(format!("moqui-ml-helper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let dir = dir.canonicalize().unwrap();
        for (id, script) in [
            ("stt", STT),
            ("live", LIVE),
            ("tts", TTS),
            ("embed", EMBED),
            ("chat", CHAT),
            ("tensor", TENSOR_EMBED),
        ] {
            std::fs::create_dir_all(dir.join("models").join(id)).unwrap();
            std::fs::write(dir.join("models").join(id).join("config.json"), "{}").unwrap();
            std::fs::write(dir.join(format!("{id}.js")), script).unwrap();
        }
        std::fs::write(dir.join("models/tensor/model.safetensors"), safetensors()).unwrap();
        let config = EngineConfig {
            models_location: dir.join("models"),
            device,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        };
        let conf = HelperConf {
            helper: program.display().to_string(),
            idle_exit: None,
            lib_roots: Vec::new(),
            script_roots: vec![dir.clone()],
            spill: dir.join("spill"),
            files_locations: Vec::new(),
            runtime: dir.join("runtime"),
        };
        Some(Bed {
            engine: RemoteEngine::new(config, conf),
            dir,
        })
    }

    fn spec(&self, id: &str, mode: Mode) -> ModelSpec {
        ModelSpec {
            id: id.to_string(),
            mode,
            script: self.dir.join(format!("{id}.js")),
            script_sha256: None,
            settings: json!({}),
            dir: self.dir.join("models").join(id),
            files: vec!["config.json".to_string()],
            file_sha256: Vec::new(),
            file_loads: Vec::new(),
            need: Need::default(),
            dtype: None,
            device: None,
            lib_roots: Vec::new(),
        }
    }

    fn open(&self, id: &str, mode: Mode) -> RemoteSession {
        self.engine
            .open_bounded(&self.spec(id, mode), "user-1", json!({}), OpenBounds::default())
            .unwrap_or_else(|error| panic!("{id} opens: {error}"))
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        self.engine.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text_of(response: Response) -> String {
    match response {
        Response::Transcript(Transcript { text: Some(text), .. }) => text,
        other => panic!("a transcript: {other:?}"),
    }
}

fn speak(text: &str) -> Request {
    Request::Speak {
        text: text.to_string(),
        voice: None,
        rate: None,
    }
}

#[test]
fn the_built_helper_serves_every_mode_cancels_and_is_started_again_after_a_kill() {
    let started = Instant::now();
    let Some(bed) = Bed::new("modes") else { return };

    // a stream: pushes as i16 and f32 samples, the partial of an empty push, its finish
    let stt = bed.open("stt", Mode::Stt);
    assert_eq!(
        stt.call(Request::OpenStream { options: json!({}) }).unwrap(),
        Response::StreamOpened
    );
    let push = |pcm| text_of(stt.call(Request::Push { pcm }).unwrap());
    assert_eq!(push(Pcm::I16(vec![100; 1600])), "so far 1600");
    assert_eq!(push(Pcm::F32(vec![0.1; 3200])), "so far 4800");
    assert_eq!(push(Pcm::F32(Vec::new())), "partial at 4800");
    assert_eq!(text_of(stt.call(Request::Finish).unwrap()), "heard 4800");
    drop(stt);

    // a live conversation: a picture, the sound and its notes in, the events and its own voice out
    let live = bed.open("live", Mode::Live);
    let options = json!({"instructions": "be brief"});
    assert_eq!(
        live.call(Request::OpenStream { options }).unwrap(),
        Response::StreamOpened
    );
    let picture = vec![7; 3000];
    live.call(Request::See { picture }).unwrap();
    let heard = live.call(Request::Hear {
        pcm: Pcm::F32(vec![0.1; 1280]),
        notes: json!([{"heard": 1}]),
    });
    let said = json!({"events": ["be brief", {"heard": 1}, 3000], "used": 1280});
    let pcm = vec![0.5; 480];
    assert_eq!(heard.unwrap(), Response::Heard { said, pcm });
    drop(live);

    // speech: its frames' samples crossed as they are
    let tts = bed.open("tts", Mode::Tts);
    let mut frames = Vec::new();
    let mut done = None;
    for event in tts.send(speak("4")) {
        match event {
            Event::Chunk(Chunk::Frame { pcm, .. }) => frames.push(pcm),
            Event::Chunk(other) => panic!("a frame: {other:?}"),
            Event::Done(result) => done = Some(result.unwrap()),
        }
    }
    assert_eq!(frames.len(), 4);
    assert!(frames
        .iter()
        .enumerate()
        .all(|(i, pcm)| pcm.len() == 1920 && pcm.iter().all(|s| *s == i as f32)));
    assert_eq!(
        done,
        Some(Response::Spoken {
            frames: 4,
            stopped: false
        })
    );

    // canceled in the middle: the call ends with the script's own answer, and the session goes on
    let mut pending = tts.send(speak("0"));
    let first = pending.next();
    assert!(matches!(first, Some(Event::Chunk(_))), "{first:?}");
    pending.stop();
    let end = pending.find(|event| matches!(event, Event::Done(_)));
    assert!(
        matches!(end, Some(Event::Done(Ok(Response::Spoken { stopped: true, .. })))),
        "{end:?}"
    );
    drop(pending);
    assert!(matches!(tts.call(speak("1")), Ok(Response::Spoken { frames: 1, .. })));
    drop(tts);

    // embeddings and a chat's streamed tokens
    let embed = bed.open("embed", Mode::Embed);
    let vectors = embed
        .call(Request::Embed {
            texts: vec!["one".to_string(), "three".to_string()],
            kind: EmbedKind::Query,
        })
        .unwrap();
    assert_eq!(
        vectors,
        Response::Embeddings {
            vectors: vec![vec![3.0, 0.5], vec![5.0, 0.5]]
        }
    );
    drop(embed);
    let chat = bed.open("chat", Mode::Chat);
    let generate = Request::Generate {
        messages: json!([{"role": "user", "content": "a b c"}]),
        options: json!({}),
        images: Vec::new(),
    };
    let tokens: Vec<String> = chat
        .send(generate)
        .filter_map(|event| match event {
            Event::Chunk(Chunk::Token { token }) => token.as_str().map(str::to_string),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, ["a", "b", "c"]);
    drop(chat);

    // killed during a call: the call fails closed, its session is closed, and the next open starts it again
    assert_eq!(bed.engine.spawns(), 1);
    let pid = bed.engine.helper_pid().expect("its process id");
    let tts = bed.open("tts", Mode::Tts);
    let mut pending = tts.send(speak("0"));
    assert!(matches!(pending.next(), Some(Event::Chunk(_))));
    let killed = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let end = pending.find(|event| matches!(event, Event::Done(_)));
    let Some(Event::Done(Err(error))) = end else {
        panic!("the call failed: {end:?}");
    };
    assert!(
        matches!(&error.kind, ErrorKind::Closed(why) if why.contains("ended")),
        "{error}"
    );
    drop(pending);
    assert!(matches!(tts.call(speak("1")), Err(error) if matches!(error.kind, ErrorKind::Closed(_))));
    drop(tts);
    let tts = bed.open("tts", Mode::Tts);
    assert!(matches!(tts.call(speak("2")), Ok(Response::Spoken { frames: 2, .. })));
    assert_eq!(bed.engine.spawns(), 2, "started again once");
    assert_ne!(bed.engine.helper_pid(), Some(pid));
    drop(tts);
    moqui_lib::test_budget::assert_within(started);
}

/// Whether this kernel has Landlock, which holds the helper to its directories.
fn landlock() -> bool {
    std::fs::read_to_string("/sys/kernel/security/lsm").is_ok_and(|lsm| lsm.split(',').any(|name| name == "landlock"))
}

#[test]
fn the_built_helper_reads_no_model_outside_the_directories_it_was_given() {
    let Some(bed) = Bed::new("outside") else { return };
    if !landlock() {
        eprintln!("passed over: this kernel has no Landlock");
        return;
    }
    // a model whose directory is outside the models, the model roots and the scripts' directories: in a deploy, the
    // runtime beside the server's binary
    let outside = bed
        .dir
        .with_file_name(format!("moqui-ml-helper-elsewhere-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("model.safetensors"), safetensors()).unwrap();
    let mut spec = bed.spec("tensor", Mode::Embed);
    spec.dir.clone_from(&outside);
    spec.files = vec!["model.safetensors".to_string()];
    let refused = bed
        .engine
        .open_bounded(&spec, "user-1", json!({}), OpenBounds::default())
        .and_then(|session| {
            session.call(Request::Embed {
                texts: vec!["abc".to_string()],
                kind: EmbedKind::Query,
            })
        });
    let _ = std::fs::remove_dir_all(&outside);
    let error = refused.expect_err("its weights are out of the helper's reach");
    assert!(
        error.to_string().to_lowercase().contains("permission denied"),
        "{error}"
    );
}

#[test]
fn the_built_helper_computes_on_its_gpu_under_its_sandbox_when_one_is_named() {
    let named = std::env::var("MOQUI_ML_HELPER_DEVICE").unwrap_or_default();
    let device = match named.as_str() {
        "" => {
            eprintln!("passed over: MOQUI_ML_HELPER_DEVICE names no GPU (cuda, vulkan or metal)");
            return;
        }
        "cuda" => DeviceKind::Cuda(0),
        "vulkan" => DeviceKind::Vulkan(0),
        "metal" => DeviceKind::Metal(0),
        other => panic!("MOQUI_ML_HELPER_DEVICE is cuda, vulkan or metal, not {other}"),
    };
    let Some(bed) = Bed::on(device, &format!("gpu-{named}")) else {
        return;
    };
    let mut spec = bed.spec("tensor", Mode::Embed);
    spec.files = vec!["model.safetensors".to_string()];
    spec.device = Some(device);
    let session = bed
        .engine
        .open_bounded(&spec, "user-1", json!({}), OpenBounds::default())
        .unwrap_or_else(|error| panic!("a session on {named}: {error}"));
    let hello = bed.engine.hello().expect("its hello");
    let said = hello
        .devices
        .iter()
        .find(|said| said.kind.known() == Some(device))
        .unwrap_or_else(|| panic!("its hello reports {named}: {:?}", hello.devices));
    if !matches!(device, DeviceKind::Vulkan(_)) {
        // CUDA and Metal read their own free memory, as admission does (plans/archive/ML-Helper.md H-6); Vulkan has it
        // only where the device reports a budget or the system reported it before the sandbox
        let (total, free) = (said.total_bytes.unwrap_or(0), said.free_bytes.unwrap_or(0));
        assert!(
            free > 0 && free <= total,
            "its hello reports {named}'s free memory: {said:?}"
        );
    }
    let vectors = session
        .call(Request::Embed {
            texts: vec!["abc".to_string()],
            kind: EmbedKind::Query,
        })
        .unwrap_or_else(|error| panic!("computed on {named}: {error}"));
    assert_eq!(
        vectors,
        Response::Embeddings {
            vectors: vec![vec![6.0, 2.0, 0.0, 3.0]]
        }
    );
    if matches!(device, DeviceKind::Vulkan(_)) {
        // candle's Vulkan pipeline cache kept under the models, which the sandbox lets the helper write, so its
        // pipelines are not built again at the next start
        let kernels = bed.dir.join("models/.kernels");
        assert!(
            files_under(&kernels) > 0,
            "the helper wrote its kernel cache in {}",
            kernels.display()
        );
    }
}

/// How many files are under `dir`, at any depth.
fn files_under(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    files_under(&path)
                } else {
                    1
                }
            })
            .sum()
    })
}
