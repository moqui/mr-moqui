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

//! The Qwen3 text model scripts (plans/archive/Machine-Learning.md §2.1.3, §2.3, §2.5; phase M5a):
//! `lib/transformer.js`,
//! `qwen3_embed.js` and `qwen3_rerank.js` in the framework's `ml/`, run through the session engine as the server runs
//! them, and the framework's `ml/catalog.json`.
//!
//! - The regression tests build a tiny Qwen3 (two layers, the checkpoints' own tensor names) whose values come from a
//!   hash of each name, the same hash `testdata/gen/qwen3_text.py` used to compute what transformers gives on it
//!   (`testdata/qwen3_text/tiny.json`, with the tokenizer fixture beside it). They check the vectors and the scores
//!   against that, batching against one text at a time, and that a script's live tensors do not grow per call.
//!   A tiny Qwen3.5 likewise (`testdata/gen/qwen3_5_text.py`), for its logits.
//! - The opt-in tests run the real models in `runtime/models` against `testdata/qwen3_text/real.json` and print their
//!   speed: `cargo test -p moqui-ml --test qwen3_text -- --ignored --nocapture`, with `--features metal,accelerate`
//!   for the Metal device as well.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;

use moqui_ml::catalog::Catalog;
use moqui_ml::device::DeviceKind;
use moqui_ml::session::{EmbedKind, Engine, EngineConfig, EngineHooks, Mode, ModelSpec, Request, Response, Session};
use moqui_ml::store::need::Need;
use moqui_ml::tensor::{Device, Tensor};
use moqui_ml::tokenizer::Tokenizer;
use serde_json::{json, Value};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

fn testdata(name: &str) -> PathBuf {
    crate_dir().join("testdata/qwen3_text").join(name)
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn tiny() -> Value {
    read_json(&testdata("tiny.json"))
}

/// A fresh directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("qwen3_text-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0x811c_9dc5;
    for b in text.bytes() {
        h = ((h ^ u64::from(b)) * 0x0100_0193) & 0xffff_ffff;
    }
    h
}

/// A tensor's values from its name: testdata/gen/qwen3_text.py's `weights`, element for element.
fn values(name: &str, count: usize) -> Vec<f32> {
    let seed = fnv1a(name) * 40503 + 12345;
    (0..count as u64)
        .map(|i| {
            let mut x = (i * 2_654_435_761 + seed) & 0xffff_ffff;
            x ^= x >> 15;
            x = (x * 2_246_822_519) & 0xffff_ffff;
            x ^= x >> 13;
            let u = x as f64 / 4_294_967_296.0 - 0.5;
            let v = if name.ends_with("norm.weight") {
                1.0 + u * 0.5
            } else if name.contains("embed_tokens") {
                u * 2.0
            } else {
                u * 0.4
            };
            v as f32
        })
        .collect()
}

/// A model directory: config.json, the tokenizer fixture and a safetensors file of `tensors` (name to shape).
fn tiny_model(dir: &Path, config: &Value, tensors: &Value) {
    std::fs::create_dir_all(dir).expect("model directory");
    std::fs::write(dir.join("config.json"), config.to_string()).expect("config.json");
    std::fs::copy(testdata("tokenizer.json"), dir.join("tokenizer.json")).expect("tokenizer.json");
    let mut made = HashMap::new();
    for (name, shape) in tensors.as_object().expect("tensors") {
        let shape: Vec<usize> = shape
            .as_array()
            .expect("shape")
            .iter()
            .map(|d| d.as_u64().expect("dim") as usize)
            .collect();
        let count = shape.iter().product();
        let t = Tensor::from_vec(values(name, count), shape, &Device::Cpu).expect("tensor");
        made.insert(name.clone(), t);
    }
    moqui_ml::tensor::save_safetensors(&made, dir.join("model.safetensors")).expect("model.safetensors");
}

/// The lines the scripts logged.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn hooks(&self) -> EngineHooks {
        let lines = Arc::clone(&self.0);
        EngineHooks {
            logger: Arc::new(move |_model, _level, text| lines.lock().expect("log").push(text.to_string())),
            ..EngineHooks::default()
        }
    }

    fn memory(&self) -> Vec<String> {
        let lines = self.0.lock().expect("log");
        lines.iter().filter(|l| l.starts_with("memory ")).cloned().collect()
    }
}

fn engine(log: &Log, device: DeviceKind) -> Engine {
    let config = EngineConfig {
        max_concurrent: 2,
        threads: bench_threads().unwrap_or(0),
        device,
        call_timeout: Duration::from_secs(600),
        heap_floor_mb: 64,
        ..EngineConfig::default()
    };
    Engine::new(config, log.hooks())
}

fn spec(id: &str, mode: Mode, script: PathBuf, dir: &Path, settings: Value, working_mb: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode,
        script,
        script_sha256: None,
        settings,
        dir: dir.to_path_buf(),
        files: ["config.json", "tokenizer.json", "model.safetensors"]
            .iter()
            .map(|f| (*f).to_string())
            .collect(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 1 << 20,
            working_bytes: working_mb << 20,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir()],
    }
}

/// A script that runs a framework script through `ec.ml.require` and logs `ec.ml.memory()` after each call.
fn measured(dir: &Path, inner: &str) -> PathBuf {
    let path = dir.join(format!("measured_{inner}"));
    let source = format!(
        "const inner = ec.ml.require('{inner}');
function log() {{ const m = ec.ml.memory(); ec.logger.info(`memory ${{m.tensors}} ${{m.bytes}} ${{m.scopes}}`); }}
({{
  load: (w, c) => inner.load(w, c),
  embed(model, texts, opts) {{ const out = inner.embed(model, texts, opts); log(); return out; }},
  classify(model, text, opts) {{ const out = inner.classify(model, text, opts); log(); return out; }},
}})"
    );
    std::fs::write(&path, source).expect("measured script");
    path
}

fn embed(session: &Session, texts: &[String], kind: EmbedKind) -> Vec<Vec<f32>> {
    match session.call(Request::Embed {
        texts: texts.to_vec(),
        kind,
    }) {
        Ok(Response::Embeddings(vectors)) => vectors,
        other => panic!("not embeddings: {other:?}"),
    }
}

fn classify(session: &Session, text: &str, labels: &[String], schema: Option<Value>) -> (Value, HashMap<String, f64>) {
    match session.call(Request::Classify {
        text: text.to_string(),
        labels: labels.to_vec(),
        schema,
    }) {
        Ok(Response::Classification(c)) => (c.label, c.scores.into_iter().collect()),
        other => panic!("not a classification: {other:?}"),
    }
}

fn floats(value: &Value) -> Vec<f32> {
    value
        .as_array()
        .expect("an array of numbers")
        .iter()
        .map(|v| v.as_f64().expect("a number") as f32)
        .collect()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("an array of strings")
        .iter()
        .map(|v| v.as_str().expect("a string").to_string())
        .collect()
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "lengths");
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (na * nb)
}

fn norm(a: &[f32]) -> f32 {
    a.iter().map(|x| x * x).sum::<f32>().sqrt()
}

#[test]
fn the_embedder_on_tiny_weights_gives_transformers_vectors_batched_or_not() {
    let tiny = tiny();
    let dir = scratch("embed");
    let model = dir.join("tiny-embed");
    tiny_model(&model, &tiny["config"], &tiny["embed"]["tensors"]);
    let reference = &tiny["embed"];
    let documents = strings(&reference["documents"]);
    let expected: Vec<Vec<f32>> = reference["vectors"]
        .as_array()
        .expect("vectors")
        .iter()
        .map(floats)
        .collect();
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let script = ml_dir().join("qwen3_embed.js");
    let base = spec("tiny-embed", Mode::Embed, script.clone(), &model, json!({}), 256);
    let session = engine.open(&base, "test", json!({})).expect("opens");

    let batched = embed(&session, &documents, EmbedKind::Document);
    assert_eq!(batched.len(), documents.len());
    for (i, v) in batched.iter().enumerate() {
        assert_eq!(v.len(), 32, "the hidden size");
        assert!((norm(v) - 1.0).abs() < 1e-5, "unit length: {}", norm(v));
        assert!(
            max_diff(v, &expected[i]) < 1e-4,
            "document {i}: {v:?} vs {:?}",
            expected[i]
        );
    }
    for (i, text) in documents.iter().enumerate() {
        let alone = embed(&session, std::slice::from_ref(text), EmbedKind::Document);
        assert!(
            max_diff(&alone[0], &batched[i]) < 1e-5,
            "document {i} alone and in a batch"
        );
    }
    let query = reference["query"].as_str().expect("query").to_string();
    let as_query = embed(&session, std::slice::from_ref(&query), EmbedKind::Query);
    assert!(
        max_diff(&as_query[0], &expected[3]) < 1e-4,
        "the query with its instruction"
    );
    let as_document = embed(&session, std::slice::from_ref(&query), EmbedKind::Document);
    assert!(
        max_diff(&as_query[0], &as_document[0]) > 1e-2,
        "a query is prefixed, a document not"
    );
    drop(session);

    // One text a batch (a budget under every text's length), and Matryoshka truncation to 16 dims.
    let small = spec(
        "tiny-embed",
        Mode::Embed,
        script.clone(),
        &model,
        json!({"batch_tokens": 4}),
        256,
    );
    let session = engine.open(&small, "test", json!({})).expect("opens");
    let one_by_one = embed(&session, &documents, EmbedKind::Document);
    for (i, v) in one_by_one.iter().enumerate() {
        assert!(max_diff(v, &batched[i]) < 1e-5, "document {i} in batches of one");
    }
    drop(session);
    let cut = spec("tiny-embed", Mode::Embed, script, &model, json!({"dims": 16}), 256);
    let session = engine.open(&cut, "test", json!({})).expect("opens");
    let expected16: Vec<Vec<f32>> = reference["vectors_dims16"]
        .as_array()
        .expect("dims16")
        .iter()
        .map(floats)
        .collect();
    for (i, v) in embed(&session, &documents, EmbedKind::Document).iter().enumerate() {
        assert_eq!(v.len(), 16);
        assert!(max_diff(v, &expected16[i]) < 1e-4, "document {i} at 16 dims");
    }
    drop(session);

    // The live tensors and their bytes are the same after every call.
    let measured = spec(
        "tiny-embed-measured",
        Mode::Embed,
        measured(&dir, "qwen3_embed.js"),
        &model,
        json!({}),
        256,
    );
    let session = engine.open(&measured, "test", json!({})).expect("opens");
    for _ in 0..4 {
        embed(&session, &documents, EmbedKind::Document);
    }
    let memory = log.memory();
    assert_eq!(memory.len(), 4, "{memory:?}");
    assert!(memory.iter().all(|m| *m == memory[0]), "live tensors grew: {memory:?}");
    drop(session);
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A script of the transformer library's own checks, each the largest difference of two ways to the same numbers:
/// left and right padding, a prefill and a decode step over the cache, attention in chunks, and logits for chosen token
/// ids against the full vocabulary's.
const TRANSFORMER_CHECKS: &str = r#"
const T = ec.ml.require("lib/transformer.js")
function diff(a, b) {
    return a.sub(b).abs().max().item()
}
;({
    load(weights) {
        const sd = ec.ml.load(weights.files["model.safetensors"])
        const json = ec.ml.read_json(weights.files["config.json"])
        return {
            tf: T.load(sd, T.config(json)),
            chunked: T.load(sd, T.config(json, {attention_chunk: 3})),
            tok: ec.ml.tokenizer(weights.files["tokenizer.json"])
        }
    },
    embed(model, texts) {
        const checks = ec.ml.scope(() => {
            const rows = texts.map(t => model.tok.encode(t, {add_special_tokens: true}))
            const tf = model.tf
            const left = T.pad(rows, {pad_id: 0, side: "left"})
            const right = T.pad(rows, {pad_id: 0, side: "right"})
            const a = T.pick(T.forward(tf, left.ids, {attention_mask: left.attention_mask}).hidden, "last")
            const out = T.forward(tf, right.ids, {attention_mask: right.attention_mask})
            const b = T.pick(out.hidden, T.last_index(right.attention_mask))
            const n = left.ids.shape[1]
            const cache = T.new_cache(tf)
            T.forward(tf, left.ids.narrow(1, 0, n - 1), {attention_mask: left.attention_mask.narrow(1, 0, n - 1), cache})
            const step = T.forward(tf, left.ids.narrow(1, n - 1, 1), {attention_mask: left.attention_mask, cache, logits_at: "last"})
            const chunked = T.pick(T.forward(model.chunked, left.ids, {attention_mask: left.attention_mask}).hidden, "last")
            const full = T.forward(tf, left.ids, {attention_mask: left.attention_mask, logits_at: "last", hidden: false}).logits
            const two = T.forward(tf, left.ids, {attention_mask: left.attention_mask, logits_at: "last", vocab_rows: [5, 7]})
            return [
                diff(a, b),
                diff(a, step.hidden.select(1, 0)),
                diff(full, step.logits),
                diff(a, chunked),
                diff(two.logits, full.index_select(1, ec.ml.tensor(new Uint32Array([5, 7])))),
                full.shape[1],
                two.logits.shape[1],
                cache.length,
                n
            ]
        })
        return texts.map((_, i) => (i === 0 ? Float32Array.from(checks) : new Float32Array(0)))
    }
})
"#;

#[test]
fn the_transformer_pads_either_side_decodes_over_its_cache_and_chunks_attention_alike() {
    let tiny = tiny();
    let dir = scratch("transformer");
    let model = dir.join("tiny-lm");
    tiny_model(&model, &tiny["config"], &tiny["rerank"]["tensors"]);
    let script = dir.join("checks.js");
    std::fs::write(&script, TRANSFORMER_CHECKS).expect("checks.js");
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let checks = spec("tiny-lm", Mode::Embed, script, &model, json!({}), 256);
    let session = engine.open(&checks, "test", json!({})).expect("opens");
    let texts: Vec<String> = ["The quick brown fox jumps over the lazy dog.", "Hello, world!", "a"]
        .iter()
        .map(|t| (*t).to_string())
        .collect();
    let got = embed(&session, &texts, EmbedKind::Document);
    let c = &got[0];
    assert!(c[0] < 1e-4, "left and right padding: {c:?}");
    assert!(c[1] < 1e-4, "a decode step over the cache: {c:?}");
    assert!(c[2] < 1e-3, "its logits: {c:?}");
    assert!(c[3] < 1e-5, "attention in chunks: {c:?}");
    assert!(c[4] < 1e-5, "logits of chosen token ids: {c:?}");
    assert_eq!(c[5], 430.0, "the full vocabulary");
    assert_eq!(c[6], 2.0, "two token ids");
    assert_eq!(c[7], c[8], "the cache holds every position");
    drop(session);
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a tiny Qwen3.5 gives by the transformer library, whole, a token at a time and in two pieces, with fused layers
/// and with the full attention's separate calls: `[[the logits of each position], ...]`.
const QWEN3_5_CHECKS: &str = r#"
const T = ec.ml.require("lib/transformer.js")
;({
    load(weights) {
        const sd = ec.ml.load(weights.files["model.safetensors"])
        const json = ec.ml.read_json(weights.files["config.json"])
        return [{}, {fused: false}].map(o => T.load(sd, T.config(json, o)))
    },
    embed(models, texts) {
        const ids = Uint32Array.from(JSON.parse(texts[0]))
        const out = []
        for (const tf of models) {
            for (const pieces of [[ids.length], ids.length, [5, ids.length - 5]]) {
                const cache = T.new_cache(tf, 64)
                const parts = []
                let at = 0
                for (const n of Array.isArray(pieces) ? pieces : new Array(pieces).fill(1)) {
                    parts.push(...ec.ml.scope(() => {
                        const x = ec.ml.tensor(ids.slice(at, at + n)).unsqueeze(0)
                        return T.logits(tf, T.forward(tf, x, {cache}).hidden).flatten().to_array()
                    }))
                    at += n
                }
                out.push(Float32Array.from(parts))
            }
        }
        return texts.map((_, i) => out[i] || new Float32Array(0))
    }
})
"#;

/// Its norms held less one, the gate beside each query, the quarter of a head that turns, and the linear layers' heads
/// of values two to a head of keys.
#[test]
fn a_tiny_qwen3_5_gives_transformers_logits_whole_and_a_token_at_a_time() {
    let tiny = read_json(&testdata("qwen3_5.json"));
    let dir = scratch("qwen3_5");
    let model = dir.join("tiny-lm");
    tiny_model(&model, &tiny["config"], &tiny["tensors"]);
    let script = dir.join("checks.js");
    std::fs::write(&script, QWEN3_5_CHECKS).expect("checks.js");
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let session = engine
        .open(
            &spec("tiny-lm", Mode::Embed, script, &model, json!({}), 256),
            "test",
            json!({}),
        )
        .expect("opens");
    let texts = vec![tiny["ids"].to_string(); 6];
    let got = embed(&session, &texts, EmbedKind::Document);
    let want: Vec<f32> = tiny["logits"]
        .as_array()
        .expect("rows")
        .iter()
        .flat_map(floats)
        .collect();
    for (way, logits) in got.iter().enumerate() {
        assert_eq!(logits.len(), want.len(), "way {way}");
        let off = max_diff(logits, &want);
        assert!(off < 2e-4, "way {way} is {off} off");
    }
    drop(session);
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_reranker_on_tiny_weights_scores_labels_and_yes_or_no_as_transformers() {
    let tiny = tiny();
    let dir = scratch("rerank");
    let model = dir.join("tiny-rerank");
    tiny_model(&model, &tiny["config"], &tiny["rerank"]["tensors"]);
    let reference = &tiny["rerank"];
    let text = reference["text"].as_str().expect("text");
    let labels = strings(&reference["labels"]);
    let expected = floats(&reference["label_scores"]);
    let best = (0..expected.len())
        .max_by(|a, b| expected[*a].total_cmp(&expected[*b]))
        .expect("a best label");
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let script = ml_dir().join("qwen3_rerank.js");
    let base = spec("tiny-rerank", Mode::Classify, script, &model, json!({}), 256);
    let session = engine.open(&base, "test", json!({})).expect("opens");

    let (label, scores) = classify(&session, text, &labels, None);
    assert_eq!(label, json!(labels[best]), "the best label");
    assert_eq!(scores.len(), labels.len());
    for (i, l) in labels.iter().enumerate() {
        assert!(
            (scores[l] as f32 - expected[i]).abs() < 1e-4,
            "{l}: {} vs {}",
            scores[l],
            expected[i]
        );
    }
    // The values of an enum schema are labels as the caller's are.
    let (by_enum, enum_scores) = classify(&session, text, &[], Some(json!({"enum": labels})));
    assert_eq!(by_enum, label);
    assert_eq!(enum_scores, scores);
    let shaped = json!({"type": "object", "properties": {"label": {"enum": labels}}});
    assert_eq!(classify(&session, text, &[], Some(shaped)).0, label);
    // Neither labels nor a schema with values is a script error that names the need.
    let refused = session
        .call(Request::Classify {
            text: text.to_string(),
            labels: Vec::new(),
            schema: None,
        })
        .expect_err("nothing to choose from");
    assert!(refused.to_string().contains("classify needs labels"), "{refused}");
    drop(session);

    // Scores as a softmax over the labels' log-odds: the same label, the same order, summing to 1.
    let session = engine
        .open(&base, "test", json!({"scores_mode": "softmax"}))
        .expect("opens");
    let (soft_label, soft) = classify(&session, text, &labels, None);
    assert_eq!(soft_label, json!(labels[best]));
    assert!((soft.values().sum::<f64>() - 1.0).abs() < 1e-6, "{soft:?}");
    for a in &labels {
        for b in &labels {
            if expected[labels.iter().position(|l| l == a).expect("a")]
                > expected[labels.iter().position(|l| l == b).expect("b")]
            {
                assert!(soft[a] > soft[b], "{a} over {b}: {soft:?}");
            }
        }
    }
    drop(session);

    // A yes or no question: the instruction as the query.
    let question = reference["question"].as_str().expect("question");
    let p = reference["yes_no_score"].as_f64().expect("yes_no_score");
    let session = engine
        .open(&base, "test", json!({"instruction": question}))
        .expect("opens");
    let (answer, scores) = classify(&session, text, &[], Some(json!({"type": "boolean"})));
    assert_eq!(answer, json!(if p >= 0.5 { "yes" } else { "no" }));
    assert!((scores["yes"] - p).abs() < 1e-4, "P(yes) {} vs {p}", scores["yes"]);
    assert!((scores["yes"] + scores["no"] - 1.0).abs() < 1e-6);
    drop(session);

    let measured = spec(
        "tiny-rerank-measured",
        Mode::Classify,
        measured(&dir, "qwen3_rerank.js"),
        &model,
        json!({}),
        256,
    );
    let session = engine.open(&measured, "test", json!({})).expect("opens");
    for _ in 0..4 {
        classify(&session, text, &labels, None);
    }
    let memory = log.memory();
    assert_eq!(memory.len(), 4, "{memory:?}");
    assert!(memory.iter().all(|m| *m == memory[0]), "live tensors grew: {memory:?}");
    drop(session);
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The reranker's prompt around its middle, as qwen3_rerank.js has it.
const RERANK_PREFIX: &str = "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query \
     and the Instruct provided. Note that the answer can only be \"yes\" or \"no\".<|im_end|>\n<|im_start|>user\n";
const RERANK_SUFFIX: &str = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
const YES_NO_TASK: &str = "Answer the query about the document with yes or no";

#[test]
fn truncation_keeps_the_embedders_end_token_and_cuts_only_the_rerankers_middle() {
    let tiny = tiny();
    let dir = scratch("truncation");
    let tok = Tokenizer::from_file(&testdata("tokenizer.json")).expect("tokenizer");
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());

    // The embedder: a text over max_tokens keeps its first max_tokens - 1 ids and the end token, so its vector is that
    // of the text those ids spell (which ends with the end token in turn), not of the uncut text.
    let model = dir.join("tiny-embed");
    tiny_model(&model, &tiny["config"], &tiny["embed"]["tensors"]);
    let long = "The quick brown fox jumps over the lazy dog.".to_string();
    let ids = tok.encode_with(&long, false, true).expect("ids");
    let end = tok.token_to_id("<|endoftext|>").expect("end token");
    let full = tok.encode_with(&long, true, true).expect("ids");
    assert_eq!(
        full.last(),
        Some(&end),
        "the post-processor ends a text with the end token"
    );
    let head = tok.decode(&ids[..4], false).expect("head");
    assert_eq!(tok.encode_with(&head, false, true).expect("ids"), ids[..4], "{head:?}");
    let script = ml_dir().join("qwen3_embed.js");
    let capped = spec(
        "tiny-embed",
        Mode::Embed,
        script.clone(),
        &model,
        json!({"max_tokens": 5}),
        256,
    );
    let session = engine.open(&capped, "test", json!({})).expect("opens");
    let cut = embed(&session, std::slice::from_ref(&long), EmbedKind::Document);
    drop(session);
    let whole = spec("tiny-embed", Mode::Embed, script, &model, json!({}), 256);
    let session = engine.open(&whole, "test", json!({})).expect("opens");
    let spelled = embed(&session, &[head, long.clone()], EmbedKind::Document);
    drop(session);
    assert!(
        max_diff(&cut[0], &spelled[0]) < 1e-5,
        "the cut text is its head and the end token"
    );
    assert!(max_diff(&cut[0], &spelled[1]) > 1e-3, "the cap applied");

    // The reranker: the prefix and suffix stay whole and the middle loses its end.
    let model = dir.join("tiny-rerank");
    tiny_model(&model, &tiny["config"], &tiny["rerank"]["tensors"]);
    let question = "Is the fox quick?";
    let scaffold = format!("<Instruct>: {YES_NO_TASK}\n<Query>: {question}\n<Document>: ");
    let middle = tok.encode_with(&format!("{scaffold}{long}"), false, true).expect("ids");
    let kept = middle.len() - 3;
    let short = tok.decode(&middle[..kept], false).expect("short");
    assert_eq!(
        tok.encode_with(&short, false, true).expect("ids"),
        middle[..kept],
        "{short:?}"
    );
    let document = short
        .strip_prefix(&scaffold)
        .expect("the cut is inside the document")
        .to_string();
    let frame =
        tok.encode(RERANK_PREFIX, false).expect("ids").len() + tok.encode(RERANK_SUFFIX, false).expect("ids").len();
    let script = ml_dir().join("qwen3_rerank.js");
    let yes_no = Some(json!({"type": "boolean"}));
    let capped = spec(
        "tiny-rerank",
        Mode::Classify,
        script.clone(),
        &model,
        json!({"max_tokens": frame + kept}),
        256,
    );
    let session = engine
        .open(&capped, "test", json!({"instruction": question}))
        .expect("opens");
    let (_, cut) = classify(&session, &long, &[], yes_no.clone());
    drop(session);
    let whole = spec("tiny-rerank", Mode::Classify, script, &model, json!({}), 256);
    let session = engine
        .open(&whole, "test", json!({"instruction": question}))
        .expect("opens");
    let (_, spelled) = classify(&session, &document, &[], yes_no.clone());
    let (_, uncut) = classify(&session, &long, &[], yes_no);
    drop(session);
    assert!((cut["yes"] - spelled["yes"]).abs() < 1e-6, "{cut:?} vs {spelled:?}");
    assert!(
        (cut["yes"] - uncut["yes"]).abs() > 1e-6,
        "the cap applied: {cut:?} vs {uncut:?}"
    );
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_framework_catalog_parses_and_its_scripts_exist() {
    let path = ml_dir().join("catalog.json");
    let text = std::fs::read_to_string(&path).expect("catalog.json");
    let catalog = Catalog::parse(&text, "framework").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let ids: Vec<&str> = catalog.models.iter().map(|m| m.id.as_str()).collect();
    for id in [
        "qwen3-embedding-0.6b",
        "qwen3-reranker-0.6b",
        "qwen3-asr-0.6b",
        "qwen3-tts-0.6b-customvoice",
        "qwen3-1.7b-q8_0",
        "qwen3-4b-q4_k_m",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    for entry in &catalog.models {
        let name = entry
            .script
            .strip_prefix("component://framework/ml/")
            .unwrap_or_else(|| panic!("{}: {}", entry.id, entry.script));
        assert!(ml_dir().join(name).is_file(), "{}: no script {name}", entry.id);
        let repository = entry.repository.as_deref().expect("repository");
        let revision = entry.revision.as_deref().expect("revision");
        // Concise is published under a quant-specific directory. Keep the local
        // file name flat so an existing single-file download works unchanged.
        let subdir = match entry.id.as_str() {
            "nemochonk-nano-95b-a7b-concise-v2-q3_k" => "Q3_K/",
            _ => "",
        };
        for file in &entry.files {
            // an image or a video model's text encoder and decoder, Phonon's voices, and a live model's speech encoder and voice
            // detector (each where its script looks for it) are other repositories' files, each at its own pinned revision
            let pinned = format!("https://huggingface.co/{repository}/resolve/{revision}/");
            let from_others =
                matches!(entry.mode, Mode::Image | Mode::Video | Mode::Live) || entry.id == "phonon-31m-en";
            if from_others && !file.url.starts_with(&pinned) {
                let (_, rest) = file.url.split_once("/resolve/").expect("a repository's file");
                let (at, path) = rest.split_once('/').expect("a revision");
                assert!(
                    at.len() == 40 && at.bytes().all(|b| b.is_ascii_hexdigit()),
                    "{}",
                    file.url
                );
                if entry.mode == Mode::Live {
                    let name = |path: &str| path.rsplit('/').next().map(str::to_string);
                    assert_eq!(name(path), name(&file.path), "{}", file.url);
                } else {
                    assert_eq!(path, file.path, "{}", file.url);
                }
                continue;
            }
            assert_eq!(
                file.url,
                format!(
                    "https://huggingface.co/{repository}/resolve/{revision}/{subdir}{}",
                    file.path
                )
            );
        }
        // a chat, image or video model is a GGUF, the others safetensors (one file, or shards with their index: the 1.7B
        // speech to text), but TinyASR, which has its own kind
        let weights = if entry.id.starts_with("tinyasr-") {
            ".tzf.gz"
        } else if matches!(entry.mode, Mode::Chat | Mode::Image | Mode::Video) {
            ".gguf"
        } else {
            ".safetensors"
        };
        assert!(entry.files.iter().any(|f| f.path.ends_with(weights)), "{}", entry.id);
        assert_eq!(
            (entry.licence.code.as_str(), entry.licence.weights.as_str()),
            match entry.id.as_str() {
                "nemochonk-nano-95b-a7b-preview-mxfp4_moe" | "nemochonk-nano-95b-a7b-concise-v2-q3_k" => {
                    ("CC0-1.0", "Mistral 5 Ecosystem Open-Weight License")
                }
                "fastwan2.2-5b-q6_k" | "fastwan2.2-5b-q8_0" | "tinyasr-en-es-it-pt" =>
                    ("Apache-2.0", "Apache-2.0, MIT"),
                "amphionlive-1.0-4b" | "amphionlive-1.0-9b" => ("Apache-2.0", "Apache-2.0, OpenMDW-1.1, MIT"),
                "phonon-31m-en" => ("MIT OR Apache-2.0", "Apache-2.0"),
                id if id.starts_with("pocket-tts-") => ("MIT OR Apache-2.0", "CC-BY-4.0"),
                _ => ("Apache-2.0", "Apache-2.0"),
            },
            "{}",
            entry.id
        );
    }
    // the small speech models run on the CPU alone, in a build that has them, and each names a voice it brings the file of
    for entry in catalog.models.iter().filter(|m| !m.requires.is_empty()) {
        assert!(entry.cpu_only() && entry.requires == ["small-speech"], "{}", entry.id);
        assert!(
            entry.mode != Mode::Tts || entry.voices.iter().any(|v| entry.settings["voice"] == v.id),
            "{}",
            entry.id
        );
        if entry.id.starts_with("pocket-tts-") {
            for voice in &entry.voices {
                let file = format!("/embeddings/{}.safetensors", voice.id);
                assert!(
                    entry.files.iter().any(|f| f.path.ends_with(&file)),
                    "{}: {file}",
                    entry.id
                );
            }
        }
    }
    let embed = catalog.get("qwen3-embedding-0.6b").expect("embedder");
    assert_eq!(embed.mode, Mode::Embed);
    assert_eq!(embed.embedding.as_ref().map(|e| e.dims), Some(1024));
    assert_eq!(
        catalog.get("qwen3-reranker-0.6b").expect("reranker").mode,
        Mode::Classify
    );
    let asr = catalog.get("qwen3-asr-0.6b").expect("speech to text");
    assert_eq!(asr.mode, Mode::Stt);
    assert!(
        asr.files.iter().any(|f| f.path == "chat_template.json"),
        "{:?}",
        asr.files
    );
    let tts = catalog.get("qwen3-tts-0.6b-customvoice").expect("text to speech");
    assert_eq!(tts.mode, Mode::Tts);
    assert_eq!(tts.script, "component://framework/ml/qwen3_tts.js");
    assert_eq!(tts.settings["voice"], "ryan");
    for id in ["qwen3-1.7b-q8_0", "qwen3-4b-q4_k_m"] {
        let chat = catalog.get(id).expect("a chat model");
        assert_eq!(
            (chat.mode, chat.script.as_str()),
            (Mode::Chat, "component://framework/ml/chat.js")
        );
        assert_eq!(chat.settings["max_tokens"], 8192, "{id}: its context");
    }
}

// The opt-in tests on the real models.

fn real() -> Value {
    read_json(&testdata("real.json"))
}

/// The model's directory under `runtime/models`, found walking up (a worktree's checkout has none of its own).
fn models(id: &str) -> PathBuf {
    let mut dir = crate_dir();
    loop {
        let candidate = dir.join("runtime/models").join(id);
        if candidate.join("model.safetensors").is_file() || !dir.pop() {
            return candidate;
        }
    }
}

fn real_spec(id: &str, mode: Mode, script: &str, settings: Value) -> ModelSpec {
    let dir = models(id);
    assert!(dir.join("model.safetensors").is_file(), "needs runtime/models/{id}");
    spec(id, mode, ml_dir().join(script), &dir, settings, 2048)
}

#[test]
#[ignore = "needs runtime/models/qwen3-embedding-0.6b"]
fn the_real_qwen3_embedding_matches_sentence_transformers() {
    let reference = real();
    let reference = &reference["embed"];
    let queries = strings(&reference["queries"]);
    let documents = strings(&reference["documents"]);
    let want_q: Vec<Vec<f32>> = reference["query_vectors"]
        .as_array()
        .expect("q")
        .iter()
        .map(floats)
        .collect();
    let want_d: Vec<Vec<f32>> = reference["document_vectors"]
        .as_array()
        .expect("d")
        .iter()
        .map(floats)
        .collect();
    for common::RealDevice {
        name,
        kind: device,
        settings,
        strict,
    } in common::real_devices()
    {
        let model = real_spec("qwen3-embedding-0.6b", Mode::Embed, "qwen3_embed.js", settings);
        let log = Log::default();
        let engine = engine(&log, device);
        println!(
            "compute pool {} threads; candle's matmul splits its work {} ways",
            engine.compute_threads(),
            moqui_ml::candle_core::utils::get_num_threads()
        );
        let started = Instant::now();
        let session = engine.open(&model, "test", json!({})).expect("opens");
        let loaded = started.elapsed();
        let started = Instant::now();
        let got_q = embed(&session, &queries, EmbedKind::Query);
        let got_d = embed(&session, &documents, EmbedKind::Document);
        let first = started.elapsed();
        let started = Instant::now();
        let rounds = 3;
        for _ in 0..rounds {
            embed(&session, &documents, EmbedKind::Document);
        }
        let per_text = started.elapsed().as_secs_f64() / (rounds * documents.len()) as f64;
        println!(
            "qwen3-embedding-0.6b on {name}: load {loaded:?}, first {} texts {first:?}, {:.1} texts/s in batches of {}",
            queries.len() + documents.len(),
            1.0 / per_text,
            documents.len()
        );
        let mut worst = 1.0f32;
        for (got, want) in got_q.iter().zip(&want_q).chain(got_d.iter().zip(&want_d)) {
            assert_eq!(got.len(), 1024);
            worst = worst.min(cosine(got, want));
        }
        println!("  lowest cosine to sentence-transformers: {worst:.6}");
        common::print_vulkan_fallbacks(&name, device);
        assert!(worst >= if strict { 0.999 } else { 0.99 }, "{name}: cosine {worst}");
        // The same ranking of the documents for each query, where the reference's scores are not a near tie.
        for (qi, (q, want)) in got_q.iter().zip(&want_q).enumerate() {
            for a in 0..want_d.len() {
                for b in 0..want_d.len() {
                    let (ra, rb) = (cosine(want, &want_d[a]), cosine(want, &want_d[b]));
                    if ra - rb > 0.01 {
                        assert!(
                            cosine(q, &got_d[a]) > cosine(q, &got_d[b]),
                            "{name}: query {qi} ranks document {b} over {a}"
                        );
                    }
                }
            }
        }
        drop(session);
        engine.shutdown();
    }
}

#[test]
#[ignore = "needs runtime/models/qwen3-reranker-0.6b"]
fn the_real_qwen3_reranker_matches_transformers() {
    let reference = real();
    let reference = &reference["rerank"];
    let task = reference["task"].as_str().expect("task");
    let pairs = reference["pairs"].as_array().expect("pairs");
    let want = floats(&reference["pair_scores"]);
    let text = reference["text"].as_str().expect("text");
    let labels = strings(&reference["labels"]);
    let want_labels = floats(&reference["label_scores"]);
    let best = (0..want_labels.len())
        .max_by(|a, b| want_labels[*a].total_cmp(&want_labels[*b]))
        .expect("best");
    for common::RealDevice {
        name,
        kind: device,
        settings,
        strict,
    } in common::real_devices()
    {
        let model = real_spec("qwen3-reranker-0.6b", Mode::Classify, "qwen3_rerank.js", settings);
        let tolerance = if strict { 0.01 } else { 0.05 };
        let log = Log::default();
        let engine = engine(&log, device);
        let started = Instant::now();
        drop(engine.open(&model, "test", json!({})).expect("opens"));
        let loaded = started.elapsed();
        // A (query, document) pair as the model card scores it: the retrieval task as the Instruct, the query as a
        // yes or no question about the document.
        let started = Instant::now();
        for (i, pair) in pairs.iter().enumerate() {
            let query = pair[0].as_str().expect("query");
            let document = pair[1].as_str().expect("document");
            let session = engine
                .open(&model, "test", json!({"instruction": query, "task": task}))
                .expect("opens");
            let (_, scores) = classify(&session, document, &[], Some(json!({"type": "boolean"})));
            println!("  pair {i}: P(yes) {:.4}, reference {:.4}", scores["yes"], want[i]);
            assert!(
                (scores["yes"] as f32 - want[i]).abs() <= tolerance,
                "{name}: pair {i}: {} vs {}",
                scores["yes"],
                want[i]
            );
        }
        let per_pair = started.elapsed().as_secs_f64() * 1000.0 / pairs.len() as f64;
        let session = engine.open(&model, "test", json!({})).expect("opens");
        let started = Instant::now();
        let (label, scores) = classify(&session, text, &labels, None);
        let classified = started.elapsed();
        println!(
            "qwen3-reranker-0.6b on {name}: load {loaded:?}, {per_pair:.0} ms per pair alone, {} labels in \
             {classified:?} ({:.0} ms per label batched): {label} {scores:?}",
            labels.len(),
            classified.as_secs_f64() * 1000.0 / labels.len() as f64
        );
        common::print_vulkan_fallbacks(&name, device);
        assert_eq!(label, json!(labels[best]), "{name}: the reference's best label");
        for (i, l) in labels.iter().enumerate() {
            assert!(
                (scores[l] as f32 - want_labels[i]).abs() <= tolerance,
                "{name}: {l}: {} vs {}",
                scores[l],
                want_labels[i]
            );
        }
        drop(session);
        engine.shutdown();
    }
}

/// `MOQUI_ML_BENCH_THREADS`, for the timings: the compute threads (0 is `ml@threads`' default).
fn bench_threads() -> Option<usize> {
    std::env::var("MOQUI_ML_BENCH_THREADS")
        .ok()
        .and_then(|t| t.parse().ok())
}
