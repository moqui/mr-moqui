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

//! The server on a remote helper (plans/archive/Candle-Vulkan.md §6, RH4; docs/interfaces/Ml-Helper.md, "A server on a remote
//! helper"): a `moqui-ml-helper serve` on loopback, in this test's own process with the real engine and small model
//! scripts, configured as an endpoint of the `chat-completions` protocol with a key, as the conf names one. Through it
//! a chat with a tool offered comes back as a tool call, the conf's reasoning levels reach the model's script as its
//! catalog levels give them, each conversation keeps its own cache namespace, and the tool's result is answered with
//! reasoning and usage; texts embed, audio is transcribed and text spoken.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_ml_helper::api::{run, Config, Keys, Limits, Setup};
use moqui_ml_proto::message::{Configure, DeviceInfo};
use moqui_ml_proto::types::{DeviceKind, EngineConfig, Mode, ModelSpec, Need};
use serde_json::json;

use super::{call, CallOptions, Finish, Message, ModelRequest, ToolSpec};
use crate::conf::{LlmConf, ReasoningLevel};
use crate::registry::{Registry, Target};
use crate::usage::CallSource;

const KEY: &str = "remote-helper-key-0123456789";

/// A chat model with Hermes' tool format. Asked with a tool offered, it calls it with the options it was given (the
/// reasoning level's, the cache namespace, the output limit); given the tool's result, it reasons over it and answers.
const CHAT: &str = r#"
;({
  load() { return {}; },
  info(model) { return {context: 8192, tool_format: 'hermes'}; },
  generate(model, messages, options, onToken) {
    const last = messages[messages.length - 1];
    let tokens;
    if (last.role === 'tool') {
      tokens = ['<think>', 'it said ' + last.content, '</think>', 'Three ', 'orders.'];
    } else {
      const said = {effort: options.reasoning_effort || null, thinking: options.enable_thinking,
        cache: options.cache, max: options.max_tokens};
      tokens = ['<tool_call>{"name": "find_orders", ', '"arguments": ' + JSON.stringify(said) + '}</tool_call>'];
    }
    for (const token of tokens) {
      if (onToken(token) === false) break;
    }
    return {text: tokens.join(''), finish: 'stop', usage: {input: 40, cached: 8, output: tokens.length, reasoning: 0}};
  },
})
"#;

/// An embedder on tiny weights: a text's vector is `[length, 1, 0, 0] x w`.
const EMBED: &str = r"
;({
  load(weights, conf) { return {w: ec.ml.load(weights.files['model.safetensors']).get('w')}; },
  embed(model, texts, opts) {
    return texts.map((t) => ec.ml.tensor(new Float32Array([t.length, 1, 0, 0])).unsqueeze(0).matmul(model.w)
      .squeeze(0).to_array());
  },
})
";

/// A transcriber: the samples it heard, in the language asked.
const STT: &str = r"
;({
  load() { return {}; },
  transcribe(model, pcm, opts) {
    return {language: opts.language || 'en', segments: [{start: 0, end: 1, text: 'heard ' + pcm.length}]};
  },
})
";

/// Speech: as many frames of 1920 samples as the text's number.
const TTS: &str = r"
;({
  load() { return {}; },
  voices() { return ['a']; },
  speak(model, text, opts, onFrame) {
    for (let i = 0; i < Number(text); i++) {
      if (onFrame(new Float32Array(1920).fill(0.25), []) === false) return {stopped: true};
    }
    return {};
  },
})
";

/// `w`, 4 x 4 f32: the identity, as safetensors.
fn safetensors() -> Vec<u8> {
    let mut header = json!({"w": {"dtype": "F32", "shape": [4, 4], "data_offsets": [0, 64]}}).to_string();
    while !header.len().is_multiple_of(8) {
        header.push(' ');
    }
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    for index in 0..16 {
        let value: f32 = if index % 5 == 0 { 1.0 } else { 0.0 };
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn spec(dir: &Path, id: &str, mode: Mode, script: &str) -> ModelSpec {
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

/// A serve-mode helper on loopback in this process, stopped when dropped, its directory removed.
struct Served {
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<i32>>,
    dir: PathBuf,
}

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A helper offering a model of each mode the server uses, with a key; the chat model's reasoning levels are Qwen4's
/// catalog entry's (`agent.reasoning`).
fn serve() -> Served {
    let dir = std::env::temp_dir().join(format!("moqui-llm-remote-helper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let models = vec![
        spec(&dir, "chat", Mode::Chat, CHAT),
        spec(&dir, "embed", Mode::Embed, EMBED),
        spec(&dir, "stt", Mode::Stt, STT),
        spec(&dir, "tts", Mode::Tts, TTS),
    ];
    let levels = json!({"none": {"reasoning_effort": "off"}, "low": {"reasoning_effort": "low"},
        "medium": {"reasoning_effort": "low"}, "high": {"reasoning_effort": "high"}, "max": {"reasoning_effort": "xhigh"}});
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let setup = Setup {
        admin: None,
        config: Config {
            configure: Configure::of(EngineConfig {
                models_location: dir.clone(),
                idle_unload_minutes: 0,
                device: DeviceKind::Cpu,
                ..EngineConfig::default()
            }),
            models,
            reasoning: [("chat".to_string(), levels.as_object().cloned().unwrap())].into(),
        },
        keys: Some(Keys::parse(&format!("{KEY}\n")).unwrap()),
        tls: None,
        listener,
        confine: false,
        strict: false,
        limits: Limits::default(),
        devices: Some(vec![DeviceInfo {
            kind: DeviceKind::Cpu.into(),
            name: "cpu".to_string(),
            total_bytes: None,
            free_bytes: None,
            bf16: None,
            integrated: None,
            beats_cpu: None,
        }]),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::spawn(move || {
        run(setup, async move {
            let _ = stopped.await;
        })
    });
    Served {
        port,
        stop: Some(stop),
        thread: Some(thread),
        dir,
    }
}

/// The conf of a server using the helper on `port`, as docs/interfaces/Ml-Helper.md gives it: one endpoint, a model
/// of each mode on it, the chat model's levels as OpenAI's efforts and its conversations keyed (`prompt-cache-key`).
fn conf(port: u16) -> LlmConf {
    let xml = format!(
        r#"<moqui-conf><llm-facade>
        <endpoint id="local-remote" protocol="chat-completions" url="http://127.0.0.1:{port}" api-key="{KEY}"/>
        <model id="qwen4-remote" endpoint="local-remote" name="chat" tier="balanced" context-window="8192"
                max-output="2000" prompt-cache-key="true">
            <reasoning level="none">{{"reasoning_effort":"none"}}</reasoning>
            <reasoning level="low">{{"reasoning_effort":"low"}}</reasoning>
            <reasoning level="medium">{{"reasoning_effort":"medium"}}</reasoning>
            <reasoning level="high">{{"reasoning_effort":"high"}}</reasoning>
            <reasoning level="max">{{"reasoning_effort":"xhigh"}}</reasoning>
        </model>
        <model id="embed-remote" endpoint="local-remote" name="embed" tier="fast"/>
        <model id="stt-remote" endpoint="local-remote" name="stt" tier="fast"/>
        <model id="tts-remote" endpoint="local-remote" name="tts" tier="fast"/>
    </llm-facade></moqui-conf>"#
    );
    let conf = LlmConf::from_conf_text(&xml).unwrap();
    assert!(conf.problems.is_empty(), "{:?}", conf.problems);
    conf
}

fn find_orders() -> ToolSpec {
    ToolSpec::new(
        "find_orders",
        "Finds orders.",
        json!({"type": "object", "properties": {"effort": {"type": ["string", "null"]}, "thinking": {"type": "boolean"},
            "cache": {"type": "string"}, "max": {"type": "integer"}}}),
    )
}

/// A conversation's first step, at `level`.
fn ask(target: &Target, conversation: &str, level: ReasoningLevel) -> super::Reply {
    let request = ModelRequest {
        system: vec!["You help.".to_string()],
        tools: vec![find_orders()],
        history: vec![Message::user("How many open orders?")],
        reasoning: Some(level),
        cache_key: Some(conversation.to_string()),
        ..ModelRequest::default()
    };
    call(target, &request, &mut options())
}

fn options<'a>() -> CallOptions<'a> {
    let mut options = CallOptions::new(CallSource::Test);
    options.idle = Some(Duration::from_secs(10));
    options.max_attempts = 1;
    options
}

#[test]
fn the_server_calls_a_remote_helper_as_an_endpoint() {
    let started = Instant::now();
    // an installed sender has no streaming; the fixtures' test installs one under this lock
    let _turn = moqui_core::user::session::cookie_property_lock();
    moqui_core::outbound::clear_http_sender();
    let served = serve();
    let registry = Registry::from_conf(&conf(served.port));
    let target = registry.resolve_model("qwen4-remote", ReasoningLevel::None).unwrap();

    // a chat with a tool offered: the call comes back as tool_calls, with the high level's options and a cache of its
    // conversation's own
    let reply = ask(&target, "100250", ReasoningLevel::High);
    assert_eq!(reply.finish, Finish::ToolCalls, "{reply:?}");
    let [found] = reply.tool_calls.as_slice() else {
        panic!("{reply:?}");
    };
    assert_eq!(found.name, "find_orders");
    let said = &found.arguments;
    assert_eq!(
        (&said["effort"], &said["thinking"], &said["max"]),
        (&json!("high"), &json!(true), &json!(2000)),
        "{said}"
    );
    let cache = said["cache"].as_str().unwrap().to_string();
    assert!(found.id.starts_with("call_"), "{found:?}");
    assert_eq!(
        (reply.usage.input, reply.usage.cached_input),
        (40, 8),
        "{:?}",
        reply.usage
    );
    // the level none is the model's off; the same conversation keeps its namespace, another has its own
    let none = ask(&target, "100250", ReasoningLevel::None);
    let said = &none.tool_calls[0].arguments;
    assert_eq!(
        (&said["effort"], &said["thinking"]),
        (&json!("off"), &json!(false)),
        "{said}"
    );
    assert_eq!(said["cache"], cache.as_str());
    let other = ask(&target, "100251", ReasoningLevel::Max);
    let said = &other.tool_calls[0].arguments;
    assert_eq!(said["effort"], "xhigh");
    assert_ne!(said["cache"], cache.as_str());

    // the tool's result: the answer, with its reasoning
    let request = ModelRequest {
        system: vec!["You help.".to_string()],
        tools: vec![find_orders()],
        history: vec![
            Message::user("How many open orders?"),
            reply.assistant_message(),
            Message::tool_result(&found.id, "find_orders", "3 rows"),
        ],
        reasoning: Some(ReasoningLevel::High),
        cache_key: Some("100250".to_string()),
        ..ModelRequest::default()
    };
    let answer = call(&target, &request, &mut options());
    assert_eq!(answer.finish, Finish::Stop, "{answer:?}");
    assert_eq!(answer.text, "Three orders.");
    assert_eq!(answer.reasoning, "it said 3 rows");

    // texts embed, in their order
    let embedder = registry.resolve_model("embed-remote", ReasoningLevel::None).unwrap();
    let url = crate::embed::embeddings_url(&embedder.endpoint);
    let body = crate::embed::request_body(&embedder, json!(["abc", "abcdefg"]));
    let limits = super::pump::Limits::new(Duration::from_secs(10), None);
    let posted = crate::embed::post(
        &embedder,
        &url,
        &body,
        &limits,
        &super::CancelToken::new(),
        super::MAX_JSON_BODY,
    )
    .unwrap()
    .unwrap();
    assert_eq!(posted.status, 200, "{}", posted.body);
    let vectors = crate::embed::vectors_of(&serde_json::from_str(&posted.body).unwrap(), 2).unwrap();
    assert_eq!(vectors, [vec![3.0, 1.0, 0.0, 0.0], vec![7.0, 1.0, 0.0, 0.0]]);

    // audio transcribed: a second of 16 kHz WAV
    let transcriber = registry.resolve_model("stt-remote", ReasoningLevel::None).unwrap();
    let wav = moqui_audio::wav::write(&[0_i16; 16_000], 16_000);
    let request = moqui_core::llm_hooks::SpeechRequest {
        audio: &wav,
        media_type: "audio/wav",
        language: Some("de"),
        timeout: Some(Duration::from_secs(10)),
        ..moqui_core::llm_hooks::SpeechRequest::default()
    };
    assert_eq!(
        crate::speech::transcribe_with(&transcriber, &request).unwrap(),
        "heard 16000"
    );

    // text spoken: three frames of 24 kHz samples
    let speaker = registry.resolve_model("tts-remote", ReasoningLevel::None).unwrap();
    let mut samples = Vec::new();
    let call = crate::local::Call {
        deadline: Some(Instant::now() + Duration::from_secs(10)),
        cancel: None,
        opened: None,
    };
    let speech = crate::speak::Speech {
        text: "3",
        ..crate::speak::Speech::default()
    };
    let given = crate::speak::speak_with(
        &speaker,
        &speech,
        &mut |pcm| {
            samples.extend_from_slice(pcm);
            true
        },
        &call,
    )
    .unwrap();
    assert_eq!(given, 3 * 1920);
    assert!(samples.iter().all(|sample| (sample - 0.25).abs() < 0.001));
    drop(served);
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}
