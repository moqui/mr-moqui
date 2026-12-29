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

//! The serve mode on loopback in this process, with the real engine on tiny weights and small model scripts written
//! here, called over plain HTTP/1.1 (and HTTPS) as an OpenAI client calls it.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_ml_proto::message::{Configure, DeviceInfo};
use moqui_ml_proto::types::{DeviceKind, EngineConfig, Mode, ModelSpec};
use serde_json::{json, Value as Json};

use super::{run, Config, Keys, Limits, Setup};
use crate::serve::tests::{scratch, spec, EMBED, TTS};

/// A chat model: `info` says its context and Hermes' tool format; `generate` answers by the last message: `call` a
/// tool call (in two tokens), `overflow` a context overflow, `read` three tokens after 0.7 s of silence, `slow` tokens until it is stopped, `effort` the reasoning
/// options it was given, else three tokens.
const CHAT: &str = r#"
;({
  load() { return {}; },
  info(model) { return {context: 4096, tool_format: 'hermes'}; },
  generate(model, messages, options, onToken) {
    const last = messages[messages.length - 1].content;
    if (last === 'overflow') return {text: '', finish: 'context_overflow', usage: {input: 0, output: 0}};
    if (last === 'slow') {
      let n = 0;
      while (onToken('tick ') !== false) n++;
      return {text: '', finish: 'stop', usage: {input: 1, output: n}};
    }
    if (last === 'read') { const until = Date.now() + 700; while (Date.now() < until) {} }
    if (last === 'effort') {
      const said = JSON.stringify({effort: options.reasoning_effort || null, thinking: options.enable_thinking});
      onToken(said);
      return {text: said, finish: 'stop', usage: {input: 1, output: 1}};
    }
    const tokens = last === 'call'
      ? ['<tool_call>{"name": "lookup", ', '"arguments": {"q": "' + options.max_tokens + '"}}</tool_call>']
      : ['Hello', ', ', 'world'];
    for (const token of tokens) {
      if (onToken(token) === false) break;
    }
    return {text: tokens.join(''), finish: 'stop', usage: {input: 5, cached: 2, output: tokens.length, reasoning: 0}};
  },
})
"#;

/// A transcriber: the samples it heard, in the language asked.
const STT: &str = r"
;({
  load() { return {}; },
  transcribe(model, pcm, opts) {
    return {language: opts.language || 'en', segments: [{start: 0, end: pcm.length / 16000, text: 'heard ' + pcm.length}]};
  },
})
";

/// A reranker's yes or no: P(yes) a twentieth of the text's length; it needs the query as its instruction.
const RERANK: &str = r"
;({
  load() { return {}; },
  classify(model, text, opts) {
    if (!opts.instruction || !opts.task) throw new Error('no instruction or task');
    const p = Math.min(1, text.length / 20);
    return {label: p >= 0.5 ? 'yes' : 'no', scores: {yes: p, no: 1 - p}};
  },
})
";

/// An image model: the prompt's length as its tokens, the size asked, and the seed in its pixels, which for an
/// edit, of two images at most, is their bytes.
const IMAGE: &str = r"
;({
  load() { return {}; },
  generate_image(model, prompt, opts, onStep) {
    const {width, height, seed: own} = Object.assign({width: 256, height: 256, seed: 5}, opts);
    const seed = opts.images ? opts.images.reduce((sum, image) => sum + image.length, 0) : own;
    onStep({step: 1, steps: 1});
    const pixels = new Uint8Array(width * height * 3).fill(seed);
    return {width, height, pixels, seed, steps: 1, tokens: prompt.length};
  },
})
";

/// A chat model that takes 1.5 s to load, then answers 3,000 tokens at once.
const SLOW_LOAD: &str = r"
;({
  load() { const until = Date.now() + 1500; while (Date.now() < until) {} return {}; },
  info(model) { return {context: 8192, tool_format: 'hermes'}; },
  generate(model, messages, options, onToken) {
    for (let i = 0; i < 3000; i++) {
      if (onToken('x') === false) break;
    }
    return {text: '', finish: 'stop', usage: {input: 1, output: 3000}};
  },
})
";

const KEY: &str = "test-key-0123456789abcdef";

/// A test's own directory, removed when dropped (after the helper using it stopped).
pub(super) struct Scratch(pub(super) PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A serve-mode helper on loopback in this process, stopped when dropped.
struct Served {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<i32>>,
    _dir: Scratch,
}

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A helper serving a model of each mode (`chat`, `embed`, `stt`, `tts`, `rerank`), with `engine` and `limits` as the
/// test sets them.
fn serve(
    name: &str,
    keys: Option<&str>,
    tls: Option<std::sync::Arc<rustls::ServerConfig>>,
    engine: impl FnOnce(&mut EngineConfig),
    limits: impl FnOnce(&mut Limits),
) -> Served {
    serve_with(name, keys, tls, engine, limits, |_| Vec::new())
}

/// [`serve`] with `more` models after its own.
fn serve_with(
    name: &str,
    keys: Option<&str>,
    tls: Option<std::sync::Arc<rustls::ServerConfig>>,
    engine: impl FnOnce(&mut EngineConfig),
    limits: impl FnOnce(&mut Limits),
    more: impl FnOnce(&std::path::Path) -> Vec<ModelSpec>,
) -> Served {
    let scratch = Scratch(scratch(&format!("api-{name}")));
    let dir = scratch.0.clone();
    let mut models = vec![
        spec(&dir, "chat", Mode::Chat, CHAT),
        spec(&dir, "embed", Mode::Embed, EMBED),
        spec(&dir, "stt", Mode::Stt, STT),
        spec(&dir, "tts", Mode::Tts, TTS),
        spec(&dir, "rerank", Mode::Classify, RERANK),
        spec(&dir, "image", Mode::Image, IMAGE),
        spec(&dir, "slow-load", Mode::Chat, SLOW_LOAD),
    ];
    for model in models.iter_mut().filter(|model| model.id == "image") {
        model.settings = json!({"max_images": 2});
    }
    models.extend(more(&dir));
    let mut config = EngineConfig {
        models_location: dir.clone(),
        idle_unload_minutes: 0,
        device: DeviceKind::Cpu,
        ..EngineConfig::default()
    };
    engine(&mut config);
    let mut bounds = Limits::default();
    limits(&mut bounds);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let setup = Setup {
        admin: None,
        config: Config {
            configure: Configure::of(config),
            models,
            // the chat model's options at two of its reasoning levels, as a catalog entry's agent.reasoning gives them
            reasoning: [(
                "chat".to_string(),
                json!({"none": {"reasoning_effort": "off"}, "high": {"reasoning_effort": "high"}})
                    .as_object()
                    .cloned()
                    .unwrap(),
            )]
            .into(),
        },
        keys: keys.map(|key| Keys::parse(key).unwrap()),
        tls,
        listener,
        confine: false,
        strict: false,
        limits: bounds,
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
        addr,
        stop: Some(stop),
        thread: Some(thread),
        _dir: scratch,
    }
}

/// An answer: its status, its headers (names in lower case) and its body (de-chunked).
#[derive(Debug)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Json {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The `data:` lines of a stream of server-sent events.
    fn events(&self) -> Vec<String> {
        self.text()
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(str::to_string)
            .collect()
    }
}

/// A chunked body's bytes.
fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let Some(end) = raw.windows(2).position(|window| window == b"\r\n") else {
            return body;
        };
        let size = usize::from_str_radix(std::str::from_utf8(&raw[..end]).unwrap().trim(), 16).unwrap();
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&raw[end + 2..end + 2 + size]);
        raw = &raw[end + 2 + size + 2..];
    }
}

/// `request` (its head without the end line, then `body`) over `stream`, which is read to its end.
fn exchange(mut stream: impl Read + Write, head: &str, body: &[u8]) -> Answer {
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no head in {:?}", String::from_utf8_lossy(&raw)));
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let rest = &raw[split + 4..];
    let chunked = headers
        .iter()
        .any(|(key, value)| key == "transfer-encoding" && value.contains("chunked"));
    Answer {
        status,
        headers,
        body: if chunked { dechunk(rest) } else { rest.to_vec() },
    }
}

/// The head of a request with a body of `length` bytes of `content_type`, and the key.
fn head(method: &str, path: &str, key: Option<&str>, content_type: &str, length: usize) -> String {
    let auth = key.map_or(String::new(), |key| format!("Authorization: Bearer {key}\r\n"));
    format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{auth}Content-Type: {content_type}\r\nContent-Length: {length}\r\n\r\n"
    )
}

impl Served {
    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream
    }

    fn send(&self, method: &str, path: &str, key: Option<&str>, content_type: &str, body: &[u8]) -> Answer {
        exchange(self.connect(), &head(method, path, key, content_type, body.len()), body)
    }

    fn get(&self, path: &str) -> Answer {
        self.send("GET", path, None, "application/json", b"")
    }

    fn post(&self, path: &str, body: &Json) -> Answer {
        self.send("POST", path, None, "application/json", body.to_string().as_bytes())
    }
}

#[test]
fn every_route_answers_on_loopback() {
    let served = serve("routes", None, None, |_| {}, |_| {});
    // the models: each offered by its id; a chat model's context once its script said it
    let models = served.get("/v1/models").json();
    let ids: Vec<&str> = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["chat", "embed", "stt", "tts", "rerank", "image", "slow-load"]);
    assert_eq!(served.get("/v1/models/embed").json()["id"], "embed");
    let missing = served.get("/v1/models/nope");
    assert_eq!(missing.status, 404);
    assert_eq!(missing.json()["error"]["code"], "model_not_found");
    assert_eq!(served.get("/v1/nothing").status, 404);
    assert_eq!(served.get("/v1/chat/completions").status, 405);

    // chat, whole
    let chat = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(chat.status, 200, "{}", chat.text());
    let answer = chat.json();
    assert_eq!(answer["object"], "chat.completion");
    assert_eq!(answer["choices"][0]["message"]["content"], "Hello, world");
    assert_eq!(answer["choices"][0]["finish_reason"], "stop");
    assert_eq!(answer["usage"]["prompt_tokens"], 5);
    assert_eq!(answer["usage"]["prompt_tokens_details"]["cached_tokens"], 2);
    assert_eq!(served.get("/v1/models/chat").json()["context_length"], 4096);
    // a model of another mode, and one not offered
    let wrong = served.post(
        "/v1/chat/completions",
        &json!({"model": "embed", "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(
        (wrong.status, wrong.json()["error"]["code"].clone()),
        (400, json!("unsupported_model"))
    );
    let unknown = served.post(
        "/v1/chat/completions",
        &json!({"model": "gpt-9", "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(
        (unknown.status, unknown.json()["error"]["code"].clone()),
        (404, json!("model_not_found"))
    );

    // chat, streamed: the role first, the text, the finish, the usage asked for, and [DONE]
    let stream = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "stream": true, "stream_options": {"include_usage": true},
            "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(stream.status, 200);
    assert_eq!(stream.header("content-type"), Some("text/event-stream"));
    let events = stream.events();
    assert_eq!(events.last().map(String::as_str), Some("[DONE]"));
    let chunks: Vec<Json> = events[..events.len() - 1]
        .iter()
        .map(|e| serde_json::from_str(e).unwrap())
        .collect();
    assert_eq!(chunks[0]["choices"][0]["delta"]["role"], "assistant");
    let text: String = chunks
        .iter()
        .filter_map(|c| c["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(text, "Hello, world");
    assert!(chunks.iter().any(|c| c["choices"][0]["finish_reason"] == "stop"));
    assert_eq!(chunks.last().unwrap()["usage"]["completion_tokens"], 3);

    // Responses, whole and streamed
    let responses = served.post("/v1/responses", &json!({"model": "chat", "input": "hi"}));
    assert_eq!(responses.status, 200, "{}", responses.text());
    assert_eq!(responses.json()["output"][0]["content"][0]["text"], "Hello, world");
    let streamed = served.post(
        "/v1/responses",
        &json!({"model": "chat", "input": "hi", "stream": true}),
    );
    assert!(
        streamed.text().contains("event: response.completed"),
        "{}",
        streamed.text()
    );

    // a prompt over the context: 400 before anything streams
    let overflow = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "stream": true, "messages": [{"role": "user", "content": "overflow"}]}),
    );
    assert_eq!(overflow.status, 400);
    assert_eq!(overflow.json()["error"]["code"], "context_length_exceeded");

    // embeddings: [length, 1, 0, 0] x w
    let embedded = served.post("/v1/embeddings", &json!({"model": "embed", "input": ["abc", "a"]}));
    assert_eq!(embedded.status, 200, "{}", embedded.text());
    let embedded = embedded.json();
    assert_eq!(embedded["data"][0]["embedding"], json!([6.0, 2.0, 0.0, 3.0]));
    assert_eq!(embedded["data"][1]["embedding"], json!([2.0, 2.0, 0.0, 1.0]));
    let dimensions = served.post(
        "/v1/embeddings",
        &json!({"model": "embed", "input": "abc", "dimensions": 2}),
    );
    assert_eq!(dimensions.status, 400);

    // a transcription: a WAV in a multipart form
    let wav = moqui_audio::wav::write(&vec![0_i16; 8000], 16_000);
    let boundary = "helper-test-boundary";
    let mut form = Vec::new();
    for (name, value) in [
        ("model", "stt"),
        ("language", "pt"),
        ("response_format", "verbose_json"),
    ] {
        form.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    form.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
            .as_bytes(),
    );
    form.extend_from_slice(&wav);
    form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let heard = served.send(
        "POST",
        "/v1/audio/transcriptions",
        None,
        &format!("multipart/form-data; boundary={boundary}"),
        &form,
    );
    assert_eq!(heard.status, 200, "{}", heard.text());
    let heard = heard.json();
    assert_eq!(heard["text"], "heard 8000");
    assert_eq!(heard["language"], "pt");
    assert_eq!(heard["duration"], 0.5);

    // speech: WAV whole, PCM streamed (three frames of 1920 samples)
    let spoken = served.post("/v1/audio/speech", &json!({"model": "tts", "input": "3"}));
    assert_eq!(spoken.status, 200, "{}", spoken.text());
    assert_eq!(spoken.header("content-type"), Some("audio/wav"));
    assert_eq!(&spoken.body[..4], b"RIFF");
    let pcm = served.post(
        "/v1/audio/speech",
        &json!({"model": "tts", "input": "3", "response_format": "pcm"}),
    );
    assert_eq!(pcm.header("content-type"), Some("audio/pcm"));
    assert_eq!(pcm.body.len(), 3 * 1920 * 2);
    let mp3 = served.post(
        "/v1/audio/speech",
        &json!({"model": "tts", "input": "3", "response_format": "mp3"}),
    );
    assert_eq!(mp3.status, 400);

    // an image: one PNG in base64, with the seed that makes it again
    let asked = json!({"model": "image", "prompt": "A fox", "size": "320x256", "seed": 9});
    let made = served.post("/v1/images/generations", &asked);
    assert_eq!(made.status, 200, "{}", made.text());
    let made = made.json();
    assert_eq!(
        (&made["size"], &made["data"][0]["seed"]),
        (&json!("320x256"), &json!(9))
    );
    assert_eq!(made["usage"]["input_tokens"], 5);
    let png = base64::engine::general_purpose::STANDARD
        .decode(made["data"][0]["b64_json"].as_str().unwrap())
        .unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    let bad = served.post(
        "/v1/images/generations",
        &json!({"model": "image", "prompt": "a", "size": "9x9"}),
    );
    assert_eq!((bad.status, &bad.json()["error"]["param"]), (400, &json!("size")));
    let chat = served.post("/v1/images/generations", &json!({"model": "chat", "prompt": "a"}));
    assert_eq!(chat.json()["error"]["code"], "unsupported_model");

    // an edit: a form with the images
    let edit = |images: usize| {
        let mut form = String::new();
        for (name, value) in [("model", "image"), ("prompt", "Snow"), ("size", "256x256")] {
            form.push_str(&format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            ));
        }
        for _ in 0..images {
            form.push_str(&format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"a.gif\"\r\n\r\nGIF89a\r\n"
            ));
        }
        form.push_str(&format!("--{boundary}--\r\n"));
        let content_type = format!("multipart/form-data; boundary={boundary}");
        served.send("POST", "/v1/images/edits", None, &content_type, form.as_bytes())
    };
    let made = edit(2);
    assert_eq!(made.status, 200, "{}", made.text());
    assert_eq!(made.json()["data"][0]["seed"], 12, "two files of 6 bytes");
    for (images, says) in [(0, "image to edit"), (3, "at most 2 images")] {
        let refused = edit(images);
        assert_eq!(
            (refused.status, &refused.json()["error"]["param"]),
            (400, &json!("image"))
        );
        assert!(refused.text().contains(says), "{}", refused.text());
    }

    // rerank: best first, the documents returned when asked
    let ranked = served.post(
        "/v1/rerank",
        &json!({"model": "rerank", "query": "q", "documents": ["short", "a much longer text", "mid length"],
            "top_n": 2, "return_documents": true}),
    );
    assert_eq!(ranked.status, 200, "{}", ranked.text());
    let results = ranked.json()["results"].clone();
    assert_eq!(results.as_array().unwrap().len(), 2);
    assert_eq!(results[0]["index"], 1);
    assert_eq!(results[0]["document"]["text"], "a much longer text");
    assert_eq!(results[1]["index"], 2);
}

#[test]
fn a_tool_call_comes_back_as_tool_calls() {
    let served = serve("tools", None, None, |_| {}, |_| {});
    let tools = json!([{"type": "function", "function": {"name": "lookup", "parameters": {"type": "object",
        "properties": {"q": {"type": "string"}}}}}]);
    let whole = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "tools": tools, "max_tokens": 77, "messages": [{"role": "user", "content": "call"}]}),
    );
    assert_eq!(whole.status, 200, "{}", whole.text());
    let choice = &whole.json()["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls");
    let call = &choice["message"]["tool_calls"][0];
    assert_eq!(call["function"]["name"], "lookup");
    // the request's output limit reached the script
    assert_eq!(call["function"]["arguments"], r#"{"q":"77"}"#);
    assert!(call["id"].as_str().unwrap().starts_with("call_"));

    let stream = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "tools": tools, "stream": true, "messages": [{"role": "user", "content": "call"}]}),
    );
    let chunks: Vec<Json> = stream
        .events()
        .iter()
        .filter(|event| *event != "[DONE]")
        .map(|event| serde_json::from_str(event).unwrap())
        .collect();
    let started = chunks
        .iter()
        .find_map(|chunk| chunk["choices"][0]["delta"]["tool_calls"][0]["function"]["name"].as_str());
    assert_eq!(started, Some("lookup"));
    assert!(chunks
        .iter()
        .any(|chunk| chunk["choices"][0]["finish_reason"] == "tool_calls"));
}

/// A request's effort gives the chat model's options for its level (Qwen4's `reasoning_effort`), which say whether it
/// thinks; an effort the model has none for thinks at medium or more; none asked is none.
#[test]
fn the_effort_gives_the_model_its_options_for_the_level() {
    let served = serve("effort", None, None, |_| {}, |_| {});
    let said = |effort: Option<&str>| {
        let mut body = json!({"model": "chat", "messages": [{"role": "user", "content": "effort"}]});
        if let Some(effort) = effort {
            body["reasoning_effort"] = json!(effort);
        }
        let answer = served.post("/v1/chat/completions", &body);
        assert_eq!(answer.status, 200, "{}", answer.text());
        let content = answer.json()["choices"][0]["message"]["content"]
            .as_str()
            .unwrap()
            .to_string();
        serde_json::from_str::<Json>(&content).unwrap()
    };
    assert_eq!(said(Some("high")), json!({"effort": "high", "thinking": true}));
    assert_eq!(said(Some("none")), json!({"effort": "off", "thinking": false}));
    assert_eq!(said(Some("medium")), json!({"effort": null, "thinking": true}));
    assert_eq!(said(Some("low")), json!({"effort": null, "thinking": false}));
    assert_eq!(said(None), json!({"effort": null, "thinking": false}));
}

#[test]
fn a_key_is_required_when_keys_are_set() {
    let served = serve("keys", Some(KEY), None, |_| {}, |_| {});
    let body = json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]}).to_string();
    let none = served.send(
        "POST",
        "/v1/chat/completions",
        None,
        "application/json",
        body.as_bytes(),
    );
    assert_eq!(none.status, 401);
    assert_eq!(none.header("www-authenticate"), Some("Bearer"));
    assert_eq!(none.header("connection"), Some("close"));
    assert_eq!(none.json()["error"]["code"], "invalid_api_key");
    // one answer before the key, whatever the path: no list of routes
    let nowhere = served.send("GET", "/v1/nothing", None, "application/json", b"");
    assert_eq!(
        (nowhere.status, nowhere.json()["error"]["code"].clone()),
        (401, json!("invalid_api_key"))
    );
    // with a key, a JSON route takes JSON alone (a cross-site form or text/plain is no call)
    let form = served.send("POST", "/v1/chat/completions", Some(KEY), "text/plain", body.as_bytes());
    assert_eq!(
        (form.status, form.json()["error"]["code"].clone()),
        (415, json!("unsupported_media_type"))
    );
    let wrong = served.send(
        "GET",
        "/v1/models",
        Some("test-key-0123456789abcdeX"),
        "application/json",
        b"",
    );
    assert_eq!(wrong.status, 401);
    let right = served.send(
        "POST",
        "/v1/chat/completions",
        Some(KEY),
        "application/json",
        body.as_bytes(),
    );
    assert_eq!(right.status, 200, "{}", right.text());
}

#[test]
fn the_bounds_refuse_what_is_past_them() {
    let served = serve(
        "bounds",
        None,
        None,
        |_| {},
        |limits| {
            limits.json_body = 64 * 1024;
            limits.audio_bytes = 1000;
        },
    );
    // audio over its limit in a form within the body's, and a form over the body's
    let (content_type, form) = transcription_form(&moqui_audio::wav::write(&[0_i16; 2500], 16_000));
    let audio = served.send("POST", "/v1/audio/transcriptions", None, &content_type, &form);
    assert_eq!(
        (audio.status, audio.json()["error"]["code"].clone()),
        (413, json!("file_too_large"))
    );
    let (content_type, form) = transcription_form(&vec![0_u8; 100_000]);
    let whole = served.send("POST", "/v1/audio/transcriptions", None, &content_type, &form);
    assert_eq!(
        (whole.status, whole.json()["error"]["code"].clone()),
        (413, json!("request_too_large"))
    );
    // a body over the limit, by its length and by its bytes
    let big = json!({"model": "chat", "messages": [{"role": "user", "content": "x".repeat(70_000)}]});
    let over = served.post("/v1/chat/completions", &big);
    assert_eq!(over.status, 413);
    assert_eq!(over.json()["error"]["code"], "request_too_large");
    let body = big.to_string();
    let chunked = exchange(
        served.connect(),
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\r\n",
        format!("{:x}\r\n{body}\r\n0\r\n\r\n", body.len()).as_bytes(),
    );
    assert_eq!(chunked.status, 413);
    // moqui-ml-api's bounds: more tools than a request may offer
    let tools: Vec<Json> = (0..129)
        .map(|n| json!({"type": "function", "function": {"name": format!("t{n}")}}))
        .collect();
    let many = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "tools": tools, "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(many.status, 400, "{}", many.text());
    assert_eq!(many.json()["error"]["param"], "tools");
    // a field the API does not take
    let field = served.post(
        "/v1/chat/completions",
        &json!({"model": "chat", "messages": [], "store": true}),
    );
    assert_eq!(field.status, 400);
}

/// A connection that sends `body` to the chat route and goes away once `wait` passes, its answer unread.
fn leave(served: &Served, body: &Json, wait: Duration) {
    leave_on(served, "/v1/chat/completions", body, wait);
}

/// A connection that sends `body` to `path` and goes away once `wait` passes, its answer unread.
fn leave_on(served: &Served, path: &str, body: &Json, wait: Duration) {
    let stream = unread(served, path, None, body);
    std::thread::sleep(wait);
    drop(stream);
}

/// A connection that sends `body` to `path` (with `key`) and reads nothing of its answer.
fn unread(served: &Served, path: &str, key: Option<&str>, body: &Json) -> TcpStream {
    let mut stream = served.connect();
    let body = body.to_string();
    stream
        .write_all(head("POST", path, key, "application/json", body.len()).as_bytes())
        .unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    stream
}

/// A transcription form for model `stt` of `file`: its content type and its body.
fn transcription_form(file: &[u8]) -> (String, Vec<u8>) {
    let boundary = "helper-test-boundary";
    let mut form = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nstt\r\n--{boundary}\r\n\
         Content-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
    )
    .into_bytes();
    form.extend_from_slice(file);
    form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), form)
}

#[test]
fn a_client_that_goes_away_stops_its_call() {
    // one session at a time, and a short wait in the queue: a call left running would hold the next one out
    let served = serve(
        "cancel",
        None,
        None,
        |engine| {
            engine.max_concurrent = 1;
            engine.queue_timeout = Duration::from_secs(3);
        },
        |_| {},
    );
    // a speech made whole, of frames until it is stopped: a call that is not a chat is stopped too
    leave_on(
        &served,
        "/v1/audio/speech",
        &json!({"model": "tts", "input": "0"}),
        Duration::from_millis(500),
    );
    let started = Instant::now();
    let spoken = served.post("/v1/audio/speech", &json!({"model": "tts", "input": "3"}));
    assert_eq!(spoken.status, 200, "{}", spoken.text());
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    let next = json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]});
    for stream in [false, true] {
        let slow = json!({"model": "chat", "stream": stream, "messages": [{"role": "user", "content": "slow"}]});
        leave(&served, &slow, Duration::from_millis(500));
        let started = Instant::now();
        let answer = served.post("/v1/chat/completions", &next);
        assert_eq!(answer.status, 200, "stream {stream}: {}", answer.text());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "stream {stream}: {:?}",
            started.elapsed()
        );
    }
}

/// A self-signed certificate of `localhost` and 127.0.0.1: its PEM chain and key, and its DER.
fn certificate(dir: &std::path::Path) -> (PathBuf, PathBuf, rustls::pki_types::CertificateDer<'static>) {
    use base64::Engine as _;
    let key = rcgen::KeyPair::generate().unwrap();
    let params = rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    let pem = |label: &str, der: &[u8]| {
        let text = base64::engine::general_purpose::STANDARD.encode(der);
        let lines: Vec<&str> = text
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    };
    let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert_path, pem("CERTIFICATE", cert.der())).unwrap();
    std::fs::write(&key_path, pem("PRIVATE KEY", &key.serialize_der())).unwrap();
    (cert_path, key_path, cert.der().clone())
}

#[test]
fn https_serves_with_a_certificate() {
    let files = Scratch(scratch("api-tls-files"));
    let dir = &files.0;
    let (cert, key, der) = certificate(dir);
    let tls = super::tls::server_config(&cert, &key).unwrap();
    let served = serve("tls", Some(KEY), Some(tls), |_| {}, |_| {});
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der).unwrap();
    let client =
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let connection = rustls::ClientConnection::new(std::sync::Arc::new(client), name).unwrap();
    let stream = rustls::StreamOwned::new(connection, served.connect());
    let answer = exchange(
        stream,
        &head("GET", "/v1/models", Some(KEY), "application/json", 0),
        b"",
    );
    assert_eq!(answer.status, 200);
    assert_eq!(answer.json()["data"][0]["id"], "chat");
    // plain HTTP on the HTTPS port is not served
    let mut plain = served.connect();
    plain
        .write_all(head("GET", "/v1/models", Some(KEY), "application/json", 0).as_bytes())
        .unwrap();
    let mut raw = Vec::new();
    let _ = plain.read_to_end(&mut raw);
    assert!(!raw.starts_with(b"HTTP/1.1 200"));
}

#[test]
fn without_keys_only_loopback_names_and_origins_are_answered() {
    let served = serve("local", None, None, |_| {}, |_| {});
    let ask = |host: &str, origin: Option<&str>| {
        let origin = origin.map_or(String::new(), |origin| format!("Origin: {origin}\r\n"));
        exchange(
            served.connect(),
            &format!("GET /v1/models HTTP/1.1\r\nHost: {host}\r\n{origin}Connection: close\r\n\r\n"),
            b"",
        )
    };
    for host in ["127.0.0.1", "localhost:8090", "LOCALHOST", "[::1]:80", "127.0.0.2:1"] {
        assert_eq!(ask(host, None).status, 200, "{host}");
    }
    // a name rebound to 127.0.0.1 by a web page's DNS
    let rebound = ask("attacker.example:8090", None);
    assert_eq!(
        (rebound.status, rebound.json()["error"]["code"].clone()),
        (403, json!("host_not_allowed"))
    );
    assert_eq!(rebound.header("connection"), Some("close"));
    assert_eq!(ask("10.0.0.5", None).status, 403);
    // a page of another origin, a sandboxed one, and this machine's own
    let page = ask("127.0.0.1", Some("https://attacker.example"));
    assert_eq!(
        (page.status, page.json()["error"]["code"].clone()),
        (403, json!("origin_not_allowed"))
    );
    assert_eq!(ask("127.0.0.1", Some("null")).status, 403);
    assert_eq!(ask("127.0.0.1", Some("http://localhost:3000")).status, 200);
    // a cross-site simple request (a form, text/plain) reaches no JSON route
    let body = json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]}).to_string();
    let simple = served.send("POST", "/v1/chat/completions", None, "text/plain", body.as_bytes());
    assert_eq!(simple.status, 415);
    let form = served.send("POST", "/v1/rerank", None, "application/x-www-form-urlencoded", b"a=b");
    assert_eq!(form.status, 415);
}

/// A connection that sends a request with `key` and reads its whole answer, kept open (keep-alive).
fn kept(served: &Served, key: &str) -> TcpStream {
    let mut stream = served.connect();
    stream
        .write_all(
            format!("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {key}\r\n\r\n").as_bytes(),
        )
        .unwrap();
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "the answer ended early: {}", String::from_utf8_lossy(&raw));
        raw.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&raw);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            assert!(head.starts_with("HTTP/1.1 200"), "{head}");
            let length: usize = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|n| n.trim().parse().unwrap())
                })
                .unwrap();
            if body.len() >= length {
                return stream;
            }
        }
    }
}

/// Whether the helper closed `stream` within `within` (a read that ends or fails).
fn closed_within(stream: &mut TcpStream, within: Duration) -> bool {
    stream.set_read_timeout(Some(within)).unwrap();
    let mut buffer = [0_u8; 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => return true,
            Ok(_) => continue,
            Err(error) => {
                return !matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                );
            }
        }
    }
}

#[test]
fn idlers_with_no_key_cannot_hold_the_connections_from_a_client_with_one() {
    let served = serve(
        "slots",
        Some(KEY),
        None,
        |_| {},
        |limits| {
            limits.connections = 4;
            limits.pending_grace = Duration::from_millis(200);
        },
    );
    // idlers in every slot; once past their grace, each newcomer evicts the oldest
    let mut idlers: Vec<TcpStream> = (0..4).map(|_| served.connect()).collect();
    std::thread::sleep(Duration::from_millis(300));
    idlers.push(served.connect());
    assert!(
        closed_within(&mut idlers[0], Duration::from_secs(2)),
        "the oldest idler was evicted"
    );
    // a keyed client is answered all the same once the idlers had their grace, and its connections stay
    std::thread::sleep(Duration::from_millis(300));
    let mut keyed: Vec<TcpStream> = (0..4).map(|_| kept(&served, KEY)).collect();
    // every slot is held past its key: one more is answered 503, and closed
    let refused = exchange(
        served.connect(),
        &head("GET", "/v1/models", Some(KEY), "application/json", 0),
        b"",
    );
    assert_eq!(refused.status, 503);
    assert_eq!(refused.json()["error"]["code"], "too_many_connections");
    // one goes, and another comes in its place
    drop(keyed.pop());
    std::thread::sleep(Duration::from_millis(300));
    keyed.push(kept(&served, KEY));
}

#[test]
fn slow_and_idle_clients_are_closed_and_their_calls_stopped() {
    let served = serve(
        "slow",
        Some(KEY),
        None,
        |engine| {
            engine.max_concurrent = 1;
            engine.queue_timeout = Duration::from_secs(8);
        },
        |limits| {
            limits.first_head_timeout = Duration::from_secs(1);
            limits.header_timeout = Duration::from_secs(1);
            limits.write_stall = Duration::from_secs(1);
        },
    );
    // a connection that sends nothing, one that sends half a head, and a keyed one idle after its answer
    let mut silent = served.connect();
    let mut half = served.connect();
    half.write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .unwrap();
    let mut idle = kept(&served, KEY);
    for (name, stream) in [("silent", &mut silent), ("half a head", &mut half), ("idle", &mut idle)] {
        assert!(closed_within(stream, Duration::from_secs(4)), "{name}");
    }
    // a client that takes none of a speech streamed until it is stopped: its connection closed, its call stopped
    let stalled = unread(
        &served,
        "/v1/audio/speech",
        Some(KEY),
        &json!({"model": "tts", "input": "0", "response_format": "pcm"}),
    );
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    let body = json!({"model": "tts", "input": "3"}).to_string();
    let next = served.send(
        "POST",
        "/v1/audio/speech",
        Some(KEY),
        "application/json",
        body.as_bytes(),
    );
    assert_eq!(next.status, 200, "{}", next.text());
    assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
    drop(stalled);
}

#[test]
fn a_slow_reader_holds_no_session_past_the_calls_time() {
    // the call's own time and grace short, the stall longer: the call's deadline is what lets the session go
    let served = serve(
        "deadline",
        None,
        None,
        |engine| {
            engine.max_concurrent = 1;
            engine.call_timeout = Duration::from_secs(1);
            engine.queue_timeout = Duration::from_secs(10);
        },
        |limits| {
            limits.answer_grace = Duration::from_millis(200);
            limits.write_stall = Duration::from_secs(4);
        },
    );
    let reader = unread(
        &served,
        "/v1/audio/speech",
        None,
        &json!({"model": "tts", "input": "0", "response_format": "pcm"}),
    );
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    let next = served.post("/v1/audio/speech", &json!({"model": "tts", "input": "3"}));
    assert_eq!(next.status, 200, "{}", next.text());
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "before the stall: {:?}",
        started.elapsed()
    );
    // the call stopped at its deadline: what was sent is not ended as whole (no last chunk), so the client cannot take
    // a truncated PCM for the whole speech
    let mut reader = reader;
    reader.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    let mut raw = Vec::new();
    let _ = reader.read_to_end(&mut raw);
    assert!(raw.starts_with(b"HTTP/1.1 200"));
    assert!(!raw.ends_with(b"\r\n0\r\n\r\n"), "the stream was ended as whole");
    drop(reader);
}

#[test]
fn a_silent_stream_is_kept_alive() {
    let served = serve(
        "alive",
        None,
        None,
        |_| {},
        |limits| limits.keep_alive = Duration::from_millis(200),
    );
    let ask = |stream: bool| {
        served.post(
            "/v1/chat/completions",
            &json!({"model": "chat", "stream": stream, "messages": [{"role": "user", "content": "read"}]}),
        )
    };
    let stream = ask(true);
    assert_eq!(stream.status, 200);
    let text = stream.text();
    assert!(text.starts_with(": working\n\n"), "{text}");
    assert!(text.contains("world") && text.ends_with("data: [DONE]\n\n"), "{text}");
    // a whole answer has no such lines
    assert_eq!(ask(false).json()["choices"][0]["message"]["content"], "Hello, world");
}

#[test]
fn a_keyed_burst_from_one_address_is_all_answered() {
    let served = serve("burst", Some(KEY), None, |_| {}, |_| {});
    let addr = served.addr;
    let body = json!({"model": "nope", "input": "abc"}).to_string();
    let answers: Vec<u16> = std::thread::scope(|scope| {
        let callers: Vec<_> = (0..32)
            .map(|_| {
                let body = body.clone();
                scope.spawn(move || {
                    let stream = TcpStream::connect(addr).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                    exchange(
                        stream,
                        &head("POST", "/v1/embeddings", Some(KEY), "application/json", body.len()),
                        body.as_bytes(),
                    )
                    .status
                })
            })
            .collect();
        callers.into_iter().map(|caller| caller.join().unwrap()).collect()
    });
    assert!(answers.iter().all(|status| *status == 404), "{answers:?}");
}

/// Idlers with no key, churned from `addresses` (127.0.0.2 on) for `run`, each opened at most every `every`.
#[cfg(target_os = "linux")]
fn churn(served: &Served, addresses: u8, every: Duration, run: Duration) -> Vec<std::thread::JoinHandle<usize>> {
    (0..addresses)
        .map(|n| {
            let addr = served.addr;
            std::thread::spawn(move || {
                let source: SocketAddr = format!("127.0.0.{}:0", n + 2).parse().unwrap();
                let until = Instant::now() + run;
                let mut held = std::collections::VecDeque::new();
                let mut opened = 0;
                while Instant::now() < until {
                    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
                    if socket.bind(&source.into()).is_ok() && socket.connect(&addr.into()).is_ok() {
                        opened += 1;
                        held.push_back(socket);
                        if held.len() > 40 {
                            held.pop_front();
                        }
                    }
                    std::thread::sleep(every);
                }
                opened
            })
        })
        .collect()
}

/// A keyed client 50 ms away making 20 requests, each on a new connection, while `attackers` addresses churn idlers
/// and it holds `held` connections past their key; that each was answered, against how many idlers.
#[cfg(target_os = "linux")]
fn keyed_against_churn(name: &str, attackers: u8, held: usize) {
    // one attack at a time: several at once load the machine enough to slow the other tests' calls
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let served = serve(name, Some(KEY), None, |_| {}, |limits| limits.connections = 16);
    let _held: Vec<TcpStream> = (0..held).map(|_| kept(&served, KEY)).collect();
    let churning = churn(&served, attackers, Duration::from_millis(1), Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(500));
    let mut answered = 0;
    let tries = 20;
    for _ in 0..tries {
        let mut stream = served.connect();
        // its head comes well after its connection
        std::thread::sleep(Duration::from_millis(50));
        let sent = stream.write_all(head("GET", "/v1/models", Some(KEY), "application/json", 0).as_bytes());
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        if sent.is_ok() && raw.starts_with(b"HTTP/1.1 200") {
            answered += 1;
        }
    }
    let opened: usize = churning.into_iter().map(|attacker| attacker.join().unwrap()).sum();
    assert!(
        opened > 1000,
        "the attack was too slow to test anything: {opened} connections"
    );
    assert_eq!(
        answered, tries,
        "{answered} of {tries} keyed requests answered against {opened} connections of {attackers} addresses, {held} held"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "opens thousands of loopback connections, which fails when the machine is short of sockets (TIME_WAIT); the eviction rules are tested by server_tests.rs; run with --ignored"]
fn a_churning_attacker_of_several_addresses_cannot_keep_a_keyed_client_out() {
    keyed_against_churn("churn", 6, 0);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "opens thousands of loopback connections, which fails when the machine is short of sockets (TIME_WAIT); the eviction rules are tested by server_tests.rs; run with --ignored"]
fn a_keyed_client_holding_half_the_slots_still_opens_more_against_churn() {
    // the share is of the slots pending connections can hold, not of all of them
    keyed_against_churn("churn-held-one", 1, 8);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "opens thousands of loopback connections, which fails when the machine is short of sockets (TIME_WAIT); the eviction rules are tested by server_tests.rs; run with --ignored"]
fn a_keyed_client_holding_slots_still_opens_more_against_many_churning_addresses() {
    keyed_against_churn("churn-held-many", 6, 4);
}

#[test]
fn a_stream_after_a_slow_load_is_not_cut() {
    // the load (1.5 s) is longer than the call's time (1 s), its grace and the stall together: the send's deadline
    // counts from the call, and the body's cut from the call's end
    let served = serve(
        "slowload",
        None,
        None,
        |engine| engine.call_timeout = Duration::from_secs(1),
        |limits| {
            limits.answer_grace = Duration::from_millis(100);
            limits.write_stall = Duration::from_millis(300);
        },
    );
    let stream = served.post(
        "/v1/chat/completions",
        &json!({"model": "slow-load", "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(stream.status, 200);
    let events = stream.events();
    assert_eq!(events.last().map(String::as_str), Some("[DONE]"), "{}", stream.text());
    let text: String = events
        .iter()
        .filter(|event| *event != "[DONE]")
        .filter_map(|event| serde_json::from_str::<Json>(event).ok())
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str().map(str::to_string))
        .collect();
    assert_eq!(text.len(), 3000);
}

#[test]
fn off_loopback_it_serves_only_confined() {
    let held = || (Ok((true, "fully enforced")), Ok(()));
    let no_landlock = || (Ok((false, "not supported by this kernel")), Ok(()));
    let no_seccomp = || (Ok((true, "fully enforced")), Err("no seccomp".to_string()));
    assert_eq!(super::confined(true, held), Ok(()));
    assert_eq!(super::confined(true, no_landlock), Err(super::EXIT_UNCONFINED));
    assert_eq!(super::confined(true, no_seccomp), Err(super::EXIT_UNCONFINED));
    // on loopback, or told to: said and served
    assert_eq!(super::confined(false, no_landlock), Ok(()));
    assert_ne!(super::EXIT_UNCONFINED, super::cli::EXIT_USAGE);
}

/// Says what images it was given, and refuses one that begins with `!` as the tower does.
const EYES: &str = r"
;({
  load() { return {}; },
  info(model) { return {context: 4096, tool_format: 'hermes'}; },
  generate(model, messages, options, onToken) {
    const images = options.images || [];
    if (images.some(i => i[0] === 33)) throw new Error('image refused: image 1: not a picture');
    if (images.some(i => i[0] === 34)) throw new Error('too many images are being read now: try again in a moment');
    onToken(messages[0].content.map(p => p.type === 'image' ? 'image of ' + images[p.image].length : p.text).join(', '));
    return {text: '', finish: 'stop', usage: {input: 1, output: 1}};
  },
})
";

/// A model with its vision file takes an image of more than a text request's size; a bad one refuses its own request
/// with a 400, and a model without the file says what it lacks.
#[test]
fn an_image_goes_to_a_model_that_sees() {
    let served = serve_with(
        "eyes",
        None,
        None,
        |_| {},
        |limits| limits.json_body = 64 * 1024,
        |dir| {
            let mut eyes = spec(dir, "eyes", Mode::Chat, EYES);
            std::fs::write(eyes.dir.join("mmproj-F16.gguf"), b"tower").unwrap();
            eyes.files.push("mmproj-F16.gguf".to_string());
            vec![eyes]
        },
    );
    let ask = |model: &str, url: &str| {
        let content = json!([{"type": "image_url", "image_url": {"url": url}}, {"type": "text", "text": "what is it"}]);
        served.post(
            "/v1/chat/completions",
            &json!({"model": model, "messages": [{"role": "user", "content": content}]}),
        )
    };
    // 90,000 bytes
    let large = format!("data:image/png;base64,{}", "AAAA".repeat(30_000));
    let said = ask("eyes", &large);
    assert_eq!(said.status, 200, "{}", said.text());
    assert_eq!(
        said.json()["choices"][0]["message"]["content"],
        "image of 90000, what is it"
    );
    for (model, url, code) in [
        ("eyes", "data:image/png;base64,IQ==", "invalid_image"),
        ("eyes", "data:image/png;base64,", "invalid_image"),
        ("eyes", "https://example.com/a.png", "unsupported_image_url"),
        ("chat", "data:image/png;base64,AAAA", "unsupported_content"),
    ] {
        let refused = ask(model, url);
        assert_eq!(
            (refused.status, &refused.json()["error"]["code"]),
            (400, &json!(code)),
            "{url}"
        );
    }
    // no memory to read one in now: the caller may try again
    let busy = ask("eyes", "data:image/png;base64,Ig==");
    assert_eq!(
        (busy.status, &busy.json()["error"]["code"]),
        (503, &json!("model_busy"))
    );
}
