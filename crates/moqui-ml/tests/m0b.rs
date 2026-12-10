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

//! M0b's measurements of the Qwen3 defaults (plans/archive/Machine-Learning.md §3 M0b, §2.1.1, §2.3, §2.7): timings,
//! not checks, so every test is ignored. One model per process, so that `/usr/bin/time -l` on the test binary gives
//! that model's peak memory:
//!
//! ```text
//! cargo test -p moqui-ml --release --test m0b [--features accelerate|metal] -- --ignored --nocapture --exact embed
//! ```
//!
//! `MOQUI_ML_TEST_ENGINE` (`candle`, `burn`), `MOQUI_ML_TEST_DEVICE` (`cpu`, `metal`, and on Burn `vulkan`, `cuda`),
//! `MOQUI_M0B_DTYPE` (`f32`; on a GPU another is the checkpoint's own, `bf16` here, or `f16` asked for) and
//! `MOQUI_ML_BENCH_THREADS` (the compute pool; 0 is `ml@threads`' default) choose where it runs, and
//! `MOQUI_M0B_QUANTIZE` (`q8_0`) how its linear weights multiply. Each test prints
//! `M0B {...}`, one JSON line of its numbers.
//!
//! - `embed`, `rerank`, `asr`, `tts`: load (cold: the first in the process; warm: a second session while the first
//!   holds the weights), speed, the live tensor bytes `ec.ml.memory()` reports at the peak of a call, and the script's
//!   overhead: the bindings called (`ec.ml` with its count of calls on, `moqui_ml::js::count_calls`) and the share of
//!   a call's time spent outside them (meaningful on the CPU only: Metal's operations return before the GPU runs them).
//! - `scope`: Qwen3-ASR's loop with `ec.ml.scope` as written, or (`MOQUI_M0B_NOSCOPE=1`) replaced by a plain call, so
//!   that only the collector, pressed by the tensors' declared bytes (D25), frees the step's tensors.
//! - `sessions`: `MOQUI_M0B_MODEL` opened `MOQUI_M0B_SESSIONS` times, the resident memory after each open and
//!   `MOQUI_M0B_CALLS` calls on each, then `MOQUI_M0B_LATE` sessions opened after the calls (the weights shared,
//!   §2.1.4, also once the collector has freed the first sessions' state dicts).
//! - `legs`: `MOQUI_M0B_LEGS` agent legs in one process, each a Qwen3-ASR stream of a 9.7 s turn fed in real time and a
//!   Qwen3-TTS voice speaking at the same time (§2.7's concurrency target).
//!
//! The speech models are `MOQUI_ML_ASR_MODEL` and `MOQUI_ML_TTS_MODEL` (a directory of `runtime/models`, as the real
//! tests take them: `qwen3-asr-1.7b`, `qwen3-tts-1.7b-customvoice`; plans/archive/ML-Helper.md H-7), else the 0.6B
//! ones, found in the nearest `runtime/models` above this crate (a worktree's tests find the main checkout's). On CUDA
//! the reports add the GPU memory this process holds (`nvidia-smi`) after the first load and at the end.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;

use moqui_ml::device::DeviceKind;
use moqui_ml::session::{
    Chunk, EmbedKind, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Pcm, Request, Response, Session,
    Transcript,
};
use moqui_ml::store::need::Need;
use moqui_ml::tokenizer::Tokenizer;
use serde_json::{json, Value};

// ---- where and how ---------------------------------------------------------------------------------------------------

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

/// `runtime/models/<id>` in this checkout or a directory above it (a worktree under the main checkout).
fn models(id: &str) -> PathBuf {
    let rel = format!("runtime/models/{id}");
    let dir = crate_dir()
        .ancestors()
        .map(|dir| dir.join(&rel))
        .find(|dir| dir.join("config.json").is_file());
    dir.unwrap_or_else(|| panic!("needs {rel}"))
}

/// The speech to text model: `MOQUI_ML_ASR_MODEL`, else the 0.6B.
fn asr_model() -> String {
    std::env::var("MOQUI_ML_ASR_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "qwen3-asr-0.6b".to_string())
}

/// The text to speech model: `MOQUI_ML_TTS_MODEL`, else the 0.6B.
fn tts_model() -> String {
    std::env::var("MOQUI_ML_TTS_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "qwen3-tts-0.6b-customvoice".to_string())
}

/// The GPU memory this process holds now, in MiB (`nvidia-smi`'s compute apps); `None` off CUDA or without it.
fn gpu_mb() -> Option<f64> {
    let device = std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_default();
    if !device.starts_with("cuda") {
        return None;
    }
    let out = std::process::Command::new("nvidia-smi")
        .args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    let pid = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout).lines().find_map(|line| {
        let (p, mb) = line.split_once(',')?;
        (p.trim() == pid).then(|| mb.trim().parse().ok()).flatten()
    })
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("m0b-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// The device, the settings that give the dtype, and a label: `cpu f32`, `cpu+accelerate f32`, `metal f32`, `metal
/// bf16`; on Burn `burn flex f32`, `burn metal bf16`, ….
fn target() -> (DeviceKind, Value, String) {
    let (device, mut settings, mut label) = target_dtype();
    // MOQUI_M0B_QUANTIZE (`q8_0`): ec.ml.load's quantize, the linear weights at 8 bits (candle's CPU)
    if let Ok(q) = std::env::var("MOQUI_M0B_QUANTIZE") {
        settings["quantize"] = json!(q);
        label = format!("{label} {q}");
    }
    (device, settings, label)
}

fn target_dtype() -> (DeviceKind, Value, String) {
    let device = std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| "cpu".into());
    let dtype = std::env::var("MOQUI_M0B_DTYPE").unwrap_or_else(|_| "f32".into());
    let burn = common::test_engine() == moqui_ml::device::Engine::Burn;
    let engine = if burn { "burn " } else { "" };
    match DeviceKind::parse(&device).expect("MOQUI_ML_TEST_DEVICE") {
        gpu @ (DeviceKind::Metal(_) | DeviceKind::Vulkan(_) | DeviceKind::Cuda(_)) => {
            // the checkpoint's own (bf16) unless another is asked for
            let settings = if dtype == "bf16" {
                json!({})
            } else {
                json!({ "dtype": dtype })
            };
            (gpu, settings, format!("{engine}{device} {dtype}"))
        }
        _ if burn => {
            let settings = if dtype == "f32" {
                json!({})
            } else {
                json!({"dtype": dtype})
            };
            (DeviceKind::Cpu, settings, format!("burn flex {dtype}"))
        }
        _ => {
            let cpu = if cfg!(feature = "accelerate") {
                "cpu+accelerate"
            } else {
                "cpu"
            };
            let settings = if dtype == "f32" {
                json!({})
            } else {
                json!({"dtype": dtype})
            };
            (DeviceKind::Cpu, settings, format!("{cpu} {dtype}"))
        }
    }
}

/// The count of binding calls, on unless `MOQUI_M0B_COUNT=0` (to check that counting does not change the timings).
fn count_calls() {
    moqui_ml::js::count_calls(std::env::var("MOQUI_M0B_COUNT").map_or(true, |v| v != "0"));
}

fn threads() -> usize {
    std::env::var("MOQUI_ML_BENCH_THREADS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

/// The scripts' `m0b {...}` lines.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn hooks(&self) -> EngineHooks {
        let lines = Arc::clone(&self.0);
        EngineHooks {
            logger: Arc::new(move |_model, _level, text| {
                if let Some(numbers) = text.strip_prefix("m0b ") {
                    lines.lock().expect("log").push(numbers.to_string());
                } else {
                    println!("  [script] {text}");
                }
            }),
            ..EngineHooks::default()
        }
    }

    /// The last call's numbers.
    fn last(&self) -> Value {
        let lines = self.0.lock().expect("log");
        serde_json::from_str(lines.last().expect("a measured call")).expect("JSON")
    }
}

fn engine(log: &Log, device: DeviceKind, max_concurrent: usize) -> Engine {
    let config = EngineConfig {
        max_concurrent,
        caller_session_share: max_concurrent,
        threads: threads(),
        engine: common::test_engine(),
        device,
        call_timeout: Duration::from_secs(1800),
        load_timeout: Duration::from_secs(600),
        heap_floor_mb: 64,
        ..EngineConfig::default()
    };
    Engine::new(config, log.hooks())
}

/// How a measuring script wraps the model's script.
#[derive(Clone, Copy, PartialEq)]
enum Wrap {
    /// Counts and times each call.
    Plain,
    /// Also the live tensor bytes at the end of every scope's function (before the scope frees them): the call's peak.
    Peak,
    /// As `Peak`, with `ec.ml.scope` replaced by a plain call.
    NoScope,
    /// As `Plain`, with each `lib/transformer.js` forward's entry noted: the decode steps' calls and time.
    Steps,
}

/// A script around `inner` (a framework script) that logs, as `m0b {...}`, each contract call's bindings called, the
/// time in them, its wall time, the live tensors after it, the peak, and what it returned when that is small.
fn wrapper(dir: &Path, inner: &str, wrap: Wrap) -> PathBuf {
    let mode = match wrap {
        Wrap::Plain => "plain",
        Wrap::Peak => "peak",
        Wrap::NoScope => "noscope",
        Wrap::Steps => "steps",
    };
    let path = dir.join(format!("m0b_{mode}_{inner}"));
    let source = format!(
        r#"(() => {{
const ml = ec.ml
const MODE = "{mode}"
const real_scope = ml.scope
let peak = 0, peak_tensors = 0, sampling = false, steps = []
const sample = () => {{ const m = ml.memory(); if (m.bytes > peak) peak = m.bytes; if (m.tensors > peak_tensors) peak_tensors = m.tensors }}
if (MODE === "peak") ml.scope = (fn) => real_scope(() => {{ const r = fn(); if (sampling) sample(); return r }})
if (MODE === "noscope") ml.scope = (fn) => {{ const r = fn(); if (sampling) sample(); return r }}
if (MODE === "steps") {{
    const T = ml.require("lib/transformer.js")
    const forward = T.forward
    T.forward = function () {{ if (sampling) {{ const m = ml.memory(); steps.push([m.calls, m.native_ms, Date.now()]) }} return forward.apply(this, arguments) }}
}}
const inner = ml.require("{inner}")
let m0 = null, t0 = 0
function begin() {{ peak = 0; peak_tensors = 0; steps = []; sampling = true; m0 = ml.memory(); t0 = Date.now() }}
function end(name, result) {{
    sampling = false
    const m = ml.memory()
    const small = result && typeof result === "object" && !Array.isArray(result) && JSON.stringify(result).length < 4000 ? result : null
    ec.logger.info("m0b " + JSON.stringify({{fn: name, calls: m.calls - m0.calls, native_ms: m.native_ms - m0.native_ms,
        wall_ms: Date.now() - t0, tensors: m.tensors, bytes: m.bytes, peak, peak_tensors, steps, result: small}}))
}}
const wrap = (name) => function (...args) {{ begin(); let r; try {{ r = inner[name](...args); return r }} finally {{ end(name, r) }} }}
const out = {{load: (w, c) => inner.load(w, c)}}
for (const n of ["embed", "classify", "labels", "transcribe", "voices", "speak"]) if (inner[n]) out[n] = wrap(n)
if (inner.open) out.open = (model, opts) => {{
    const s = inner.open(model, opts)
    return {{
        push(pcm) {{ begin(); let r; try {{ r = s.push(pcm); return r }} finally {{ end("push", r) }} }},
        finish() {{ begin(); let r; try {{ r = s.finish(); return r }} finally {{ end("finish", r) }} }},
    }}
}}
return out
}})()
"#
    );
    std::fs::write(&path, source).expect("wrapper");
    path
}

fn files(id: &str) -> Vec<&'static str> {
    match id {
        "qwen3-embedding-0.6b" | "qwen3-reranker-0.6b" => vec!["config.json", "tokenizer.json", "model.safetensors"],
        // a sharded checkpoint (Qwen3-ASR-1.7B)
        asr if asr.starts_with("qwen3-asr") && models(asr).join("model.safetensors.index.json").is_file() => vec![
            "config.json",
            "generation_config.json",
            "model-00001-of-00002.safetensors",
            "model-00002-of-00002.safetensors",
            "model.safetensors.index.json",
            "vocab.json",
            "merges.txt",
            "tokenizer_config.json",
            "preprocessor_config.json",
            "chat_template.json",
        ],
        asr if asr.starts_with("qwen3-asr") => vec![
            "config.json",
            "generation_config.json",
            "model.safetensors",
            "vocab.json",
            "merges.txt",
            "tokenizer_config.json",
            "preprocessor_config.json",
            "chat_template.json",
        ],
        _ => vec![
            "config.json",
            "generation_config.json",
            "model.safetensors",
            "vocab.json",
            "merges.txt",
            "tokenizer_config.json",
            "preprocessor_config.json",
            "speech_tokenizer/config.json",
            "speech_tokenizer/model.safetensors",
            "speech_tokenizer/preprocessor_config.json",
        ],
    }
}

/// The catalog entry's settings, with the dtype's on top.
fn settings(id: &str, dtype: &Value) -> Value {
    let mut s = match id {
        "qwen3-embedding-0.6b" => {
            json!({"task": "Given a web search query, retrieve relevant passages that answer the \
                                         query", "max_tokens": 8192, "batch_tokens": 4096})
        }
        "qwen3-reranker-0.6b" => json!({"max_tokens": 8192, "batch_tokens": 4096}),
        asr if asr.starts_with("qwen3-asr") => json!({"max_new_tokens": 512, "max_chunk_seconds": 30, "context": "",
                                   "partial_ms": 1000, "stream_max_seconds": 15}),
        _ => json!({"voice": "ryan", "language": "auto", "push_frames": 4}),
    };
    if let (Some(s), Some(d)) = (s.as_object_mut(), dtype.as_object()) {
        for (k, v) in d {
            s.insert(k.clone(), v.clone());
        }
    }
    s
}

fn spec(id: &str, mode: Mode, script: PathBuf, settings: Value, working_mb: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode,
        script,
        script_sha256: None,
        settings,
        dir: models(id),
        files: files(id).into_iter().map(String::from).collect(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 1 << 20,
            working_bytes: working_mb << 20,
            exact: true,
        },
        dtype: None,
        device: None,
        engine: None,
        lib_roots: vec![ml_dir()],
    }
}

/// Opens `spec` and answers the session and how long the open took.
fn open(engine: &Engine, spec: &ModelSpec, options: Value) -> (Session, f64) {
    let started = Instant::now();
    let session = engine.open(spec, "m0b", options).expect("opens");
    (session, started.elapsed().as_secs_f64())
}

/// This process's resident memory now, in MiB (`ps`), beside the peak `/usr/bin/time -l` gives.
fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The share of a measured call's time outside the bindings, and its bindings called.
fn overhead(m: &Value) -> (f64, f64) {
    let wall = m["wall_ms"].as_f64().unwrap_or(0.0).max(1.0);
    let native = m["native_ms"].as_f64().unwrap_or(0.0);
    ((1.0 - native / wall).max(0.0), m["calls"].as_f64().unwrap_or(0.0))
}

fn report(model: &str, label: &str, numbers: Value) {
    let mut all = json!({"model": model, "target": label, "threads": threads()});
    if let (Some(a), Some(n)) = (all.as_object_mut(), numbers.as_object()) {
        for (k, v) in n {
            a.insert(k.clone(), v.clone());
        }
    }
    println!("M0B {all}");
}

// ---- inputs ------------------------------------------------------------------------------------------------------------

fn short_texts() -> Vec<String> {
    [
        "How do I reset my password?",
        "Invoice for the March order",
        "Where is the nearest warehouse?",
        "Call me back after four",
        "The shipment arrived damaged",
        "Change the delivery address",
        "What are your opening hours?",
        "Cancel my subscription please",
        "Quarterly sales report for Europe",
        "Printer on the second floor is jammed",
        "New hire onboarding checklist",
        "Refund the duplicate payment",
        "Meeting notes from Tuesday",
        "Book a room for twelve people",
        "Update the tax rate for Ohio",
        "Is the API down right now?",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect()
}

/// Sixteen documents of about 256 tokens each.
fn long_texts(tok: &Tokenizer) -> (Vec<String>, usize) {
    let paragraph = "The warehouse team received the shipment on Tuesday morning and found that three of the twelve \
        pallets had been damaged in transit, most likely when the truck braked hard on the highway. The receiving clerk \
        photographed each pallet, noted the carton counts on the packing slip, and opened a claim with the carrier \
        before noon. Meanwhile the customer service desk called the buyer to explain the delay, offered to ship \
        replacement stock from the regional center, and confirmed the new delivery date for Friday. Finance put the \
        related invoice on hold until the claim is settled, and the operations manager asked for a review of the \
        packaging standards with the supplier, since this is the second damaged delivery this quarter. The review \
        should cover pallet wrapping, corner boards, load weight limits, and the labels that tell drivers which side \
        must stay up. A short report with photos and costs goes to the regional director next week, together with a \
        proposal to require sturdier crates for fragile items and a checklist for the dock staff to use on arrival.";
    let words: Vec<&str> = paragraph
        .split_whitespace()
        .chain(paragraph.split_whitespace())
        .collect();
    let mut texts = Vec::new();
    let mut tokens = 0;
    for i in 0..16 {
        let mut n = words.len();
        let mut text;
        loop {
            text = format!("Report {i}: {}", words[..n].join(" "));
            let count = tok.encode(&text, false).expect("encodes").len();
            if count <= 256 || n < 10 {
                tokens = count;
                break;
            }
            n -= 4;
        }
        texts.push(text);
    }
    (texts, tokens)
}

fn audio(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    moqui_audio::decode::decode_f32(&bytes, 16000, 600).expect("decodes")
}

/// The reading: testdata/audio/fogg16k.wav, a public domain recording of a sentence (9.7 s; testdata/audio/NOTICE).
fn fogg() -> Vec<f32> {
    audio(&crate_dir().join("testdata/audio/fogg16k.wav"))
}

/// About a minute of speech: fogg16k.wav and tts_ryan.wav (resampled) by turns, half a second of silence between.
fn minute() -> Vec<f32> {
    let fogg = fogg();
    let ryan = audio(&crate_dir().join("testdata/audio/tts_ryan.wav"));
    let mut pcm = Vec::new();
    let mut turn = 0;
    while pcm.len() < 60 * 16000 {
        pcm.extend_from_slice(if turn % 2 == 0 { &fogg } else { &ryan });
        pcm.extend(std::iter::repeat_n(0.0, 8000));
        turn += 1;
    }
    pcm
}

fn transcribe(session: &Session, pcm: &[f32]) -> Transcript {
    match session.call(Request::Transcribe {
        pcm: Pcm::F32(pcm.to_vec()),
        language: None,
        timestamps: false,
    }) {
        Ok(Response::Transcript(t)) => t,
        other => panic!("not a transcript: {other:?}"),
    }
}

fn embed(session: &Session, texts: &[String]) {
    match session.call(Request::Embed {
        texts: texts.to_vec(),
        kind: EmbedKind::Document,
    }) {
        Ok(Response::Embeddings(v)) => assert_eq!(v.len(), texts.len()),
        other => panic!("not embeddings: {other:?}"),
    }
}

fn classify(session: &Session, text: &str, labels: &[String], schema: Option<Value>) -> Value {
    match session.call(Request::Classify {
        text: text.to_string(),
        labels: labels.to_vec(),
        schema,
    }) {
        Ok(Response::Classification(c)) => c.label,
        other => panic!("not a classification: {other:?}"),
    }
}

/// A stream of `pcm` in 100 ms pushes, fed in real time when `paced` (each push waits for its audio to have arrived):
/// the partials' latencies, the most a push started behind its audio, and the finish's latency after the end of the
/// audio (the time `turn.final` would wait).
fn stream(session: &Session, pcm: &[f32], paced: bool) -> (Vec<f64>, f64, f64, String) {
    match session.call(Request::OpenStream { options: json!({}) }) {
        Ok(Response::StreamOpened) => {}
        other => panic!("no stream: {other:?}"),
    }
    let started = Instant::now();
    let mut latencies = Vec::new();
    let mut lag: f64 = 0.0;
    let chunks: Vec<&[f32]> = pcm.chunks(1600).collect();
    for (i, piece) in chunks.iter().enumerate() {
        let arrives = Duration::from_millis(100 * (i as u64 + 1));
        if paced {
            let now = started.elapsed();
            if now < arrives {
                std::thread::sleep(arrives - now);
            } else {
                lag = lag.max((now - arrives).as_secs_f64() * 1000.0);
            }
        }
        let t = Instant::now();
        match session.call(Request::Push {
            pcm: Pcm::F32(piece.to_vec()),
        }) {
            Ok(Response::Transcript(p)) => {
                if p.text.is_some() {
                    latencies.push(t.elapsed().as_secs_f64() * 1000.0);
                }
            }
            other => panic!("not a partial: {other:?}"),
        }
    }
    let audio_end = if paced {
        Duration::from_millis(100 * chunks.len() as u64).max(Duration::ZERO)
    } else {
        started.elapsed()
    };
    let text = match session.call(Request::Finish) {
        Ok(Response::Transcript(t)) => t.text.unwrap_or_default(),
        other => panic!("not a transcript: {other:?}"),
    };
    let finish_ms = (started.elapsed().saturating_sub(audio_end)).as_secs_f64() * 1000.0;
    (latencies, lag, finish_ms, text)
}

/// Speaks `text`: (seconds of speech, wall seconds, first audio seconds).
fn speak(session: &Session, text: &str) -> (f64, f64, f64) {
    let started = Instant::now();
    let mut pending = session.send(Request::Speak {
        text: text.to_string(),
        voice: Some("ryan".to_string()),
        rate: None,
    });
    let mut samples = 0usize;
    let mut first = None;
    loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Frame { pcm, .. }) => {
                first.get_or_insert_with(|| started.elapsed().as_secs_f64());
                samples += pcm.len();
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => {
                result.expect("spoke");
                break;
            }
        }
    }
    (
        samples as f64 / 24000.0,
        started.elapsed().as_secs_f64(),
        first.unwrap_or_default(),
    )
}

const SAY_SHORT: &str = "Thanks for calling. How can I help you today?";
const SAY_LONG: &str = "Hello, this is the built-in voice of the server. Your meeting starts in five minutes.";

// ---- the models ----------------------------------------------------------------------------------------------------------

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-embedding-0.6b"]
fn embedding() {
    count_calls();
    let id = "qwen3-embedding-0.6b";
    let (device, dtype, label) = target();
    let dir = scratch("embed");
    let log = Log::default();
    let engine = engine(&log, device, 4);
    let s = settings(id, &dtype);
    let (session, cold) = open(
        &engine,
        &spec(
            id,
            Mode::Embed,
            wrapper(&dir, "qwen3_embed.js", Wrap::Plain),
            s.clone(),
            2048,
        ),
        json!({}),
    );
    let rss_loaded = rss_mb();
    let (peak_session, warm) = open(
        &engine,
        &spec(id, Mode::Embed, wrapper(&dir, "qwen3_embed.js", Wrap::Peak), s, 2048),
        json!({}),
    );
    let tok = Tokenizer::from_file(&models(id).join("tokenizer.json")).expect("tokenizer");
    let short = short_texts();
    let short_tokens: usize = short
        .iter()
        .map(|t| tok.encode(t, false).expect("encodes").len())
        .sum::<usize>()
        / short.len();
    let (long, long_tokens) = long_texts(&tok);
    embed(&session, &short[..1]);
    embed(&session, &long[..2]);
    let rate = |texts: &[String], batch: usize, rounds: usize| {
        let started = Instant::now();
        for _ in 0..rounds {
            for b in texts.chunks(batch) {
                embed(&session, b);
            }
        }
        (rounds * texts.len()) as f64 / started.elapsed().as_secs_f64()
    };
    let short_1 = rate(&short, 1, 1);
    let short_16 = rate(&short, 16, 3);
    let long_1 = rate(&long, 1, 1);
    let long_16 = rate(&long, 16, 1);
    let m = log.last();
    let (outside, calls) = overhead(&m);
    embed(&peak_session, &long);
    let p = log.last();
    let rss_end = rss_mb();
    report(
        id,
        &label,
        json!({"rss_loaded_mb": rss_loaded, "rss_end_mb": rss_end, "load_cold_s": cold, "load_warm_s": warm, "short_tokens": short_tokens, "long_tokens": long_tokens,
               "short_b1_per_s": short_1, "short_b16_per_s": short_16, "long_b1_per_s": long_1, "long_b16_per_s": long_16,
               "calls_per_batch16": calls, "outside_native": outside, "peak_live_mb": p["peak"].as_f64().unwrap_or(0.0) / 1048576.0}),
    );
    drop(session);
    drop(peak_session);
    engine.shutdown();
}

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-reranker-0.6b"]
fn rerank() {
    count_calls();
    let id = "qwen3-reranker-0.6b";
    let (device, dtype, label) = target();
    let dir = scratch("rerank");
    let reference: Value = serde_json::from_str(
        &std::fs::read_to_string(crate_dir().join("testdata/qwen3_text/real.json")).expect("real.json"),
    )
    .expect("JSON");
    let r = &reference["rerank"];
    let task = r["task"].as_str().expect("task");
    let pairs = r["pairs"].as_array().expect("pairs");
    let query = pairs[0][0].as_str().expect("query");
    let documents: Vec<&str> = pairs.iter().map(|p| p[1].as_str().expect("document")).collect();
    let text = r["text"].as_str().expect("text");
    let labels: Vec<String> = r["labels"]
        .as_array()
        .expect("labels")
        .iter()
        .map(|l| l.as_str().unwrap().to_string())
        .collect();
    let log = Log::default();
    let engine = engine(&log, device, 4);
    let s = settings(id, &dtype);
    let (session, cold) = open(
        &engine,
        &spec(
            id,
            Mode::Classify,
            wrapper(&dir, "qwen3_rerank.js", Wrap::Plain),
            s.clone(),
            2048,
        ),
        json!({}),
    );
    let rss_loaded = rss_mb();
    let (pair_session, warm) = open(
        &engine,
        &spec(
            id,
            Mode::Classify,
            wrapper(&dir, "qwen3_rerank.js", Wrap::Plain),
            s.clone(),
            2048,
        ),
        json!({"instruction": query, "task": task}),
    );
    let boolean = Some(json!({"type": "boolean"}));
    classify(&pair_session, documents[0], &[], boolean.clone());
    classify(&session, text, &labels, None);
    let rss_first = rss_mb();
    let started = Instant::now();
    let rounds = 2;
    for _ in 0..rounds {
        for d in &documents {
            classify(&pair_session, d, &[], boolean.clone());
        }
    }
    let per_pair = started.elapsed().as_secs_f64() * 1000.0 / (rounds * documents.len()) as f64;
    let (pair_outside, pair_calls) = overhead(&log.last());
    let rss_pairs = rss_mb();
    let mut batches = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        classify(&session, text, &labels, None);
        batches.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let batch = median(batches);
    let (outside, calls) = overhead(&log.last());
    let rss_batches = rss_mb();
    let (peak_session, peak_open) = open(
        &engine,
        &spec(
            id,
            Mode::Classify,
            wrapper(&dir, "qwen3_rerank.js", Wrap::Peak),
            s,
            2048,
        ),
        json!({}),
    );
    println!(
        "  rss after the peak session opened (in {peak_open:.2} s): {:.0} MiB",
        rss_mb()
    );
    classify(&peak_session, text, &labels, None);
    println!("  rss after its call: {:.0} MiB", rss_mb());
    let p = log.last();
    let rss_end = rss_mb();
    report(
        id,
        &label,
        json!({"rss_loaded_mb": rss_loaded, "rss_first_mb": rss_first, "rss_pairs_mb": rss_pairs, "rss_batches_mb": rss_batches, "rss_end_mb": rss_end, "load_cold_s": cold, "load_warm_s": warm, "pair_ms": per_pair, "labels": labels.len(),
               "label_batch_ms": batch, "per_label_ms": batch / labels.len() as f64, "calls_per_pair": pair_calls,
               "pair_outside_native": pair_outside, "calls_per_label_batch": calls, "outside_native": outside,
               "peak_live_mb": p["peak"].as_f64().unwrap_or(0.0) / 1048576.0}),
    );
    drop((session, pair_session, peak_session));
    engine.shutdown();
}

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-asr-0.6b"]
fn asr() {
    count_calls();
    let id = &asr_model();
    let (device, dtype, label) = target();
    let dir = scratch("asr");
    let log = Log::default();
    let engine = engine(&log, device, 4);
    let s = settings(id, &dtype);
    let (session, cold) = open(
        &engine,
        &spec(
            id,
            Mode::Stt,
            wrapper(&dir, "qwen3_asr.js", Wrap::Plain),
            s.clone(),
            2048,
        ),
        json!({}),
    );
    let rss_loaded = rss_mb();
    let gpu_loaded = gpu_mb();
    let (steps_session, warm) = open(
        &engine,
        &spec(
            id,
            Mode::Stt,
            wrapper(&dir, "qwen3_asr.js", Wrap::Steps),
            s.clone(),
            2048,
        ),
        json!({}),
    );
    let fogg = fogg();
    let fogg_s = fogg.len() as f64 / 16000.0;
    transcribe(&session, &fogg[..16000]);
    let mut walls = Vec::new();
    let mut text = String::new();
    for _ in 0..3 {
        let started = Instant::now();
        text = transcribe(&session, &fogg).full_text();
        walls.push(started.elapsed().as_secs_f64());
    }
    let fogg_rtf = median(walls) / fogg_s;
    let (outside, calls) = overhead(&log.last());
    let long = minute();
    let long_s = long.len() as f64 / 16000.0;
    let started = Instant::now();
    let long_text = transcribe(&session, &long).full_text();
    let long_rtf = started.elapsed().as_secs_f64() / long_s;
    println!(
        "  fogg: {text:?}\n  minute: {} words",
        long_text.split_whitespace().count()
    );
    let (partials, _, finish_fast, _) = stream(&session, &fogg, false);
    let (paced_partials, lag, final_ms, paced_text) = stream(&session, &fogg, true);
    println!("  paced stream: {paced_text:?}");
    // the decode steps: each forward's entry after the prefill's
    transcribe(&steps_session, &fogg);
    let st = log.last();
    let entries = st["steps"].as_array().cloned().unwrap_or_default();
    let (mut step_calls, mut step_native, mut step_wall) = (0.0, 0.0, 0.0);
    let n = entries.len().saturating_sub(2) as f64;
    if entries.len() > 2 {
        let a = &entries[1];
        let b = &entries[entries.len() - 1];
        // each entry made one `memory()` call of its own
        step_calls = (b[0].as_f64().unwrap() - a[0].as_f64().unwrap()) / n - 1.0;
        step_native = (b[1].as_f64().unwrap() - a[1].as_f64().unwrap()) / n;
        step_wall = (b[2].as_f64().unwrap() - a[2].as_f64().unwrap()) / n;
    }
    let (peak_session, _) = open(
        &engine,
        &spec(id, Mode::Stt, wrapper(&dir, "qwen3_asr.js", Wrap::Peak), s, 2048),
        json!({}),
    );
    transcribe(&peak_session, &fogg);
    let p = log.last();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let rss_end = rss_mb();
    report(
        id,
        &label,
        json!({"rss_loaded_mb": rss_loaded, "rss_end_mb": rss_end, "gpu_loaded_mb": gpu_loaded, "gpu_end_mb": gpu_mb(),
               "load_cold_s": cold, "load_warm_s": warm, "fogg_s": fogg_s, "fogg_rtf": fogg_rtf, "minute_s": long_s,
               "minute_rtf": long_rtf, "calls_per_fogg": calls, "outside_native": outside,
               "stream_partials": partials.len(), "partial_mean_ms": mean(&partials), "partial_max_ms": max(&partials),
               "finish_ms": finish_fast, "paced_partial_mean_ms": mean(&paced_partials),
               "paced_partial_max_ms": max(&paced_partials), "paced_max_lag_ms": lag, "turn_final_ms": final_ms,
               "decode_steps": n, "calls_per_step": step_calls, "step_ms": step_wall, "step_native_ms": step_native,
               "step_outside_native": if step_wall > 0.0 { 1.0 - step_native / step_wall } else { 0.0 },
               "peak_live_mb": p["peak"].as_f64().unwrap_or(0.0) / 1048576.0}),
    );
    drop((session, steps_session, peak_session));
    engine.shutdown();
}

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-tts-0.6b-customvoice"]
fn tts() {
    count_calls();
    let id = &tts_model();
    let (device, dtype, label) = target();
    let dir = scratch("tts");
    let log = Log::default();
    let engine = engine(&log, device, 4);
    let s = settings(id, &dtype);
    let (session, cold) = open(
        &engine,
        &spec(
            id,
            Mode::Tts,
            wrapper(&dir, "qwen3_tts.js", Wrap::Plain),
            s.clone(),
            2048,
        ),
        json!({"seed": 7}),
    );
    let rss_loaded = rss_mb();
    let gpu_loaded = gpu_mb();
    let (peak_session, warm) = open(
        &engine,
        &spec(id, Mode::Tts, wrapper(&dir, "qwen3_tts.js", Wrap::Peak), s, 2048),
        json!({"seed": 7}),
    );
    speak(&session, "Hello.");
    let (short_s, short_wall, short_first) = speak(&session, SAY_SHORT);
    let short_m = log.last();
    let (long_s, long_wall, long_first) = speak(&session, SAY_LONG);
    let m = log.last();
    let r = &m["result"];
    let frames = r["frames"].as_f64().unwrap_or(1.0).max(1.0);
    let (outside, calls) = overhead(&m);
    speak(&peak_session, SAY_SHORT);
    let p = log.last();
    let ms = |k: &str| r[k].as_f64().unwrap_or(0.0);
    let rss_end = rss_mb();
    report(
        id,
        &label,
        json!({"rss_loaded_mb": rss_loaded, "rss_end_mb": rss_end, "gpu_loaded_mb": gpu_loaded, "gpu_end_mb": gpu_mb(),
               "load_cold_s": cold, "load_warm_s": warm, "short_speech_s": short_s, "short_rtf": short_wall / short_s,
               "short_first_audio_ms": short_first * 1000.0,
               "short_script_first_audio_ms": short_m["result"]["first_audio_ms"],
               "long_speech_s": long_s, "long_rtf": long_wall / long_s, "long_first_audio_ms": long_first * 1000.0,
               "frames": frames, "prefill_ms": ms("prefill_ms"), "talker_ms_per_frame": ms("talker_ms") / frames,
               "predictor_ms_per_frame": ms("predictor_ms") / frames, "codec_ms_per_frame": ms("codec_ms") / frames,
               "frame_budget_ms": 80.0, "calls_per_frame": calls / frames, "outside_native": outside,
               "peak_live_mb": p["peak"].as_f64().unwrap_or(0.0) / 1048576.0}),
    );
    drop((session, peak_session));
    engine.shutdown();
}

// ---- memory without scope (D25) --------------------------------------------------------------------------------------------

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-asr-0.6b"]
fn scope() {
    let id = &asr_model();
    let (device, dtype, label) = target();
    let no_scope = std::env::var("MOQUI_M0B_NOSCOPE").is_ok_and(|v| v == "1");
    let dir = scratch("scope");
    let log = Log::default();
    let engine = engine(&log, device, 2);
    let wrap = if no_scope { Wrap::NoScope } else { Wrap::Peak };
    let (session, _) = open(
        &engine,
        &spec(
            id,
            Mode::Stt,
            wrapper(&dir, "qwen3_asr.js", wrap),
            settings(id, &dtype),
            2048,
        ),
        json!({}),
    );
    // MOQUI_M0B_MINUTE=1: the minute of speech (two pieces of up to 35 s) in place of the 9.7 s clip
    let fogg = if std::env::var("MOQUI_M0B_MINUTE").is_ok_and(|v| v == "1") {
        minute()
    } else {
        fogg()
    };
    let rss_loaded = rss_mb();
    let mut rss = Vec::new();
    let started = Instant::now();
    let mut peaks = Vec::new();
    let mut after = Vec::new();
    for _ in 0..5 {
        transcribe(&session, &fogg);
        let m = log.last();
        peaks.push(m["peak"].as_f64().unwrap_or(0.0) / 1048576.0);
        after.push(m["bytes"].as_f64().unwrap_or(0.0) / 1048576.0);
        rss.push(rss_mb());
    }
    report(
        id,
        &label,
        json!({"scope": !no_scope, "rounds": 5, "seconds": started.elapsed().as_secs_f64(), "peak_live_mb": peaks,
               "live_after_mb": after,
               "audio_s": fogg.len() as f64 / 16000.0, "rss_loaded_mb": rss_loaded, "rss_after_mb": rss}),
    );
    drop(session);
    engine.shutdown();
}

// ---- agent legs at once (§2.7) ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "M0b timing: needs runtime/models/qwen3-asr-0.6b and qwen3-tts-0.6b-customvoice"]
fn legs() {
    let legs: usize = std::env::var("MOQUI_M0B_LEGS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let (device, dtype, label) = target();
    let dir = scratch("legs");
    let log = Log::default();
    let engine = engine(&log, device, 2 * legs + 1);
    let (asr_id, tts_id) = (asr_model(), tts_model());
    let asr = spec(
        &asr_id,
        Mode::Stt,
        ml_dir().join("qwen3_asr.js"),
        settings(&asr_id, &dtype),
        768,
    );
    let tts = spec(
        &tts_id,
        Mode::Tts,
        ml_dir().join("qwen3_tts.js"),
        settings(&tts_id, &dtype),
        768,
    );
    let _ = dir;
    let fogg = fogg();
    let mut sessions = Vec::new();
    for _ in 0..legs {
        let a = engine.open(&asr, "m0b", json!({})).expect("asr");
        let t = engine.open(&tts, "m0b", json!({"seed": 7})).expect("tts");
        // warm each once, alone
        transcribe(&a, &fogg[..16000]);
        speak(&t, "Hello.");
        sessions.push((a, t));
    }
    let results: Vec<Value> = std::thread::scope(|scope| {
        let handles: Vec<_> = sessions
            .iter()
            .map(|(a, t)| {
                let fogg = &fogg;
                let hear = scope.spawn(move || {
                    let mut finals = Vec::new();
                    let mut lags = Vec::new();
                    for _ in 0..2 {
                        let (_, lag, final_ms, _) = stream(a, fogg, true);
                        finals.push(final_ms);
                        lags.push(lag);
                    }
                    (finals, lags)
                });
                let say = scope.spawn(move || {
                    let mut rtfs = Vec::new();
                    let mut firsts = Vec::new();
                    for text in [SAY_SHORT, SAY_LONG] {
                        let (s, wall, first) = speak(t, text);
                        rtfs.push(wall / s);
                        firsts.push(first * 1000.0);
                    }
                    (rtfs, firsts)
                });
                (hear, say)
            })
            .collect();
        handles
            .into_iter()
            .map(|(h, s)| {
                let (finals, lags) = h.join().expect("hear");
                let (rtfs, firsts) = s.join().expect("say");
                json!({"turn_final_ms": finals, "push_lag_ms": lags, "tts_rtf": rtfs, "first_audio_ms": firsts})
            })
            .collect()
    });
    report(
        "legs",
        &label,
        json!({"legs": legs, "asr": asr_id, "tts": tts_id, "gpu_end_mb": gpu_mb(), "each": results}),
    );
    drop(sessions);
    engine.shutdown();
}

// ---- memory per session ----------------------------------------------------------------------------------------------------

/// `MOQUI_M0B_MODEL` (an id) opened `MOQUI_M0B_SESSIONS` times in one engine: the resident memory after each open,
/// which shares the weights (§2.1.4), and after one call on each.
#[test]
#[ignore = "M0b timing: needs runtime/models"]
fn sessions() {
    let id = std::env::var("MOQUI_M0B_MODEL").unwrap_or_else(|_| "qwen3-reranker-0.6b".into());
    let n: usize = std::env::var("MOQUI_M0B_SESSIONS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    let (device, dtype, label) = target();
    count_calls();
    let working: u64 = std::env::var("MOQUI_M0B_WORKING_MB")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1024);
    let (mode, script) = match id.as_str() {
        "qwen3-embedding-0.6b" => (Mode::Embed, "qwen3_embed.js"),
        "qwen3-reranker-0.6b" => (Mode::Classify, "qwen3_rerank.js"),
        asr if asr.starts_with("qwen3-asr") => (Mode::Stt, "qwen3_asr.js"),
        _ => (Mode::Tts, "qwen3_tts.js"),
    };
    let log = Log::default();
    // MOQUI_M0B_LATE: sessions opened after the calls, once the collector has run (a load that still shares the
    // weights is warm and adds only its working memory), each then called once
    let late: usize = std::env::var("MOQUI_M0B_LATE")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let engine = engine(&log, device, n + late + 1);
    // MOQUI_M0B_WRAP: `plain` or `peak` runs the script inside the measuring wrapper, else as it is
    let dir = scratch("sessions");
    let path = match std::env::var("MOQUI_M0B_WRAP").as_deref() {
        Ok("plain") => wrapper(&dir, script, Wrap::Plain),
        Ok("peak") => wrapper(&dir, script, Wrap::Peak),
        _ => ml_dir().join(script),
    };
    let model = spec(&id, mode, path, settings(&id, &dtype), working);
    let before = rss_mb();
    let mut opened = Vec::new();
    let mut rss = Vec::new();
    // MOQUI_M0B_WRAP=mixed: every other session runs the peak wrapper (another script, the same weights)
    let other = spec(
        &id,
        mode,
        wrapper(&dir, script, Wrap::Peak),
        settings(&id, &dtype),
        1024,
    );
    let mixed = std::env::var("MOQUI_M0B_WRAP").is_ok_and(|w| w == "mixed");
    for i in 0..n {
        let m = if mixed && i % 2 == 1 { &other } else { &model };
        let started = Instant::now();
        opened.push(engine.open(m, "m0b", json!({})).expect("opens"));
        println!("  open {i}: {:?}", started.elapsed());
        rss.push(rss_mb());
    }
    let fogg = fogg();
    let calls: usize = std::env::var("MOQUI_M0B_CALLS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let call = |s: &Session| match mode {
        Mode::Embed => embed(s, &short_texts()),
        Mode::Classify => {
            classify(
                s,
                "My invoice shows a double charge.",
                &["billing".into(), "sales".into()],
                None,
            );
        }
        Mode::Stt => {
            transcribe(s, &fogg);
        }
        _ => {
            speak(s, SAY_SHORT);
        }
    };
    let mut after_call = Vec::new();
    for s in opened.iter().flat_map(|s| std::iter::repeat_n(s, calls)) {
        call(s);
        after_call.push(rss_mb());
    }
    let (mut late_open_s, mut late_rss) = (Vec::new(), Vec::new());
    for i in 0..late {
        let started = Instant::now();
        let session = engine.open(&model, "m0b-late", json!({})).expect("opens late");
        late_open_s.push(started.elapsed().as_secs_f64());
        println!("  late open {i}: {:?}", started.elapsed());
        call(&session);
        late_rss.push(rss_mb());
        opened.push(session);
    }
    report(
        &id,
        &label,
        json!({"rss_before_mb": before, "rss_after_open_mb": rss, "rss_after_call_mb": after_call,
               "late_open_s": late_open_s, "rss_after_late_mb": late_rss}),
    );
    drop(opened);
    engine.shutdown();
}
