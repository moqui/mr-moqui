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

use moqui_ml_proto::message::{Configure, DeviceInfo};
use moqui_ml_proto::types::{DeviceKind, EngineConfig, Mode};
use serde_json::{json, Value as Json};

use super::{run, Config, Keys, Limits, Setup};
use crate::serve::tests::{scratch, spec, EMBED, TTS};

/// A chat model: `info` says its context and Hermes' tool format; `generate` answers by the last message: `call` a
/// tool call (in two tokens), `overflow` a context overflow, `slow` tokens until it is stopped, else three tokens.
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

const KEY: &str = "test-key-0123456789abcdef";

/// A serve-mode helper on loopback in this process, stopped when dropped.
struct Served {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<i32>>,
    _dir: PathBuf,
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
    let dir = scratch(&format!("api-{name}"));
    let models = vec![
        spec(&dir, "chat", Mode::Chat, CHAT),
        spec(&dir, "embed", Mode::Embed, EMBED),
        spec(&dir, "stt", Mode::Stt, STT),
        spec(&dir, "tts", Mode::Tts, TTS),
        spec(&dir, "rerank", Mode::Classify, RERANK),
    ];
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
        config: Config {
            configure: Configure::of(config),
            models,
        },
        keys: keys.map(|key| Keys::parse(key).unwrap()),
        tls,
        listener,
        confine: false,
        limits: bounds,
        devices: Some(vec![DeviceInfo {
            kind: DeviceKind::Cpu.into(),
            name: "cpu".to_string(),
            total_bytes: None,
            free_bytes: None,
            bf16: None,
            integrated: None,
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
        _dir: dir,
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
        "{method} {path} HTTP/1.1\r\nHost: helper\r\nConnection: close\r\n{auth}Content-Type: {content_type}\r\nContent-Length: {length}\r\n\r\n"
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
    assert_eq!(ids, ["chat", "embed", "stt", "tts", "rerank"]);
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
    assert_eq!(none.json()["error"]["code"], "invalid_api_key");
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
    let served = serve("bounds", None, None, |_| {}, |limits| limits.json_body = 64 * 1024);
    // a body over the limit, by its length and by its bytes
    let big = json!({"model": "chat", "messages": [{"role": "user", "content": "x".repeat(70_000)}]});
    let over = served.post("/v1/chat/completions", &big);
    assert_eq!(over.status, 413);
    assert_eq!(over.json()["error"]["code"], "request_too_large");
    let body = big.to_string();
    let chunked = exchange(
        served.connect(),
        "POST /v1/chat/completions HTTP/1.1\r\nHost: helper\r\nConnection: close\r\nContent-Type: application/json\r\n\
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
    let mut stream = served.connect();
    let body = body.to_string();
    stream
        .write_all(head("POST", "/v1/chat/completions", None, "application/json", body.len()).as_bytes())
        .unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    std::thread::sleep(wait);
    drop(stream);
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
    let dir = scratch("api-tls-files");
    let (cert, key, der) = certificate(&dir);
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
