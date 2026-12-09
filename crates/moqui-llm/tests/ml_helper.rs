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

//! The engine in the built `moqui-ml-helper` binary (plans/ML-Helper.md H-4, "Done when"): the server's
//! `RemoteEngine` starts it (held by Landlock to this test's directories on Linux), and through it a session opens,
//! a stream transcribes (pushes, the partial of an empty push, its finish), speech comes back as frames of samples,
//! texts embed, a chat streams its tokens, a call is canceled in the middle, and a helper killed during a call fails
//! that call, closes its session, and is started again for the next open. The helper is the workspace's
//! (`cargo build -p moqui-ml-helper`; `cargo test --workspace` builds it), or `MOQUI_ML_HELPER`'s.

#![cfg(unix)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use moqui_llm::local::remote::{built_helper, Event, HelperConf, OpenBounds, RemoteEngine, RemoteSession};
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

struct Bed {
    dir: PathBuf,
    engine: RemoteEngine,
}

impl Bed {
    fn new() -> Bed {
        let program = built_helper().expect(
            "the built helper: cargo build -p moqui-ml-helper (cargo test --workspace builds it), or MOQUI_ML_HELPER",
        );
        let dir = std::env::temp_dir().join(format!("moqui-ml-helper-it-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let dir = dir.canonicalize().unwrap();
        for (id, script) in [("stt", STT), ("tts", TTS), ("embed", EMBED), ("chat", CHAT)] {
            std::fs::create_dir_all(dir.join("models").join(id)).unwrap();
            std::fs::write(dir.join("models").join(id).join("config.json"), "{}").unwrap();
            std::fs::write(dir.join(format!("{id}.js")), script).unwrap();
        }
        let config = EngineConfig {
            models_location: dir.join("models"),
            device: DeviceKind::Cpu,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        };
        let conf = HelperConf {
            helper: program.display().to_string(),
            idle_exit: None,
            lib_roots: Vec::new(),
            script_roots: vec![dir.clone()],
            spill: dir.join("spill"),
        };
        Bed {
            engine: RemoteEngine::new(config, conf),
            dir,
        }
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
    let bed = Bed::new();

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
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}
