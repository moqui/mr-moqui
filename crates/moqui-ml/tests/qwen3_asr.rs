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

//! The speech to text script (plans/archive/Machine-Learning.md §2.1.3, §2.6; D32; phase M5b): the framework's
//! `ml/qwen3_asr.js` on `lib/audio_encoder.js` and `lib/transformer.js`, run through the session engine as the server
//! runs it, for `transcribe` and a stream's `push` and `finish`.
//!
//! - The regression tests build a tiny Qwen3-ASR with the checkpoint's names and small shapes (an audio tower of 2
//!   layers, a text model of 2 layers on testdata/tokenizer/tiny, which has the audio and `<asr_text>` tokens). The
//!   text model's attention and MLP outputs are zero, so each position's logits depend on its own token only, and the
//!   output head makes those a fixed chain from the prompt's last token: `language English<asr_text>hello world` and
//!   `<|im_end|>`. That checks the prompt's layout, the decode loop's end and its cap, the parse, long audio cut at its
//!   quiet points, a stream's partials and finish, and that the live tensors do not grow.
//! - The opt-in tests run the real model in runtime/models/qwen3-asr-0.6b against testdata/qwen3_asr/reference.json
//!   (qwen_asr on the CPU at f32, greedy; testdata/gen/qwen3_asr.py) and print the real-time factor and a stream's
//!   partial latency: `cargo test -p moqui-ml --release --test qwen3_asr -- --ignored --nocapture`, with
//!   `--features metal,accelerate` for Accelerate on the CPU and the Metal device as well.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;

use moqui_ml::device::DeviceKind;
use moqui_ml::session::{
    Engine, EngineConfig, EngineHooks, Mode, ModelSpec, Pcm, Request, Response, Session, Transcript,
};
use moqui_ml::store::need::Need;
use moqui_ml::tensor::{Device, Tensor};
use moqui_ml::tokenizer::Tokenizer;
use serde_json::{json, Value};

// ---- helpers -------------------------------------------------------------------------------------------------------

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

fn tiny_tokenizer_dir() -> PathBuf {
    crate_dir().join("testdata/tokenizer/tiny")
}

/// A fresh directory for one test, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("qwen3_asr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch directory");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Seeded numbers for tiny weights (a 64-bit LCG): the same weights every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }

    /// Uniform in [-scale, scale).
    fn uniform(&mut self, n: usize, scale: f32) -> Vec<f32> {
        (0..n).map(|_| (self.next() * 2.0 - 1.0) * scale).collect()
    }
}

/// Tiny weights by name.
struct Weights {
    rng: Rng,
    tensors: HashMap<String, Tensor>,
}

impl Weights {
    fn new(seed: u64) -> Weights {
        Weights {
            rng: Rng(seed),
            tensors: HashMap::new(),
        }
    }

    fn set(&mut self, name: &str, shape: &[usize], data: Vec<f32>) {
        let t = Tensor::from_vec(data, shape, &Device::Cpu).expect("tensor");
        self.tensors.insert(name.to_string(), t);
    }

    fn put(&mut self, name: &str, shape: &[usize], scale: f32) {
        let data = self.rng.uniform(shape.iter().product(), scale);
        self.set(name, shape, data);
    }

    fn fill(&mut self, name: &str, shape: &[usize], value: f32) {
        self.set(name, shape, vec![value; shape.iter().product()]);
    }

    fn linear(&mut self, name: &str, out: usize, inp: usize, bias: bool) {
        self.put(&format!("{name}.weight"), &[out, inp], 1.0 / (inp as f32).sqrt());
        if bias {
            self.put(&format!("{name}.bias"), &[out], 0.1);
        }
    }

    fn norm(&mut self, name: &str, n: usize, bias: bool) {
        self.fill(&format!("{name}.weight"), &[n], 1.0);
        if bias {
            self.put(&format!("{name}.bias"), &[n], 0.05);
        }
    }

    fn save(&self, path: &Path) {
        moqui_ml::tensor::save_safetensors(&self.tensors, path).expect("model.safetensors");
    }
}

const MELS: usize = 128;
const ENC_D: usize = 16;
const HIDDEN: usize = 32;
const HEADS: usize = 2;
const HEAD_DIM: usize = 16;
const FFN: usize = 64;
const VOCAB: usize = 427;
/// The tiny tokenizer's ids of the audio tokens and the end tokens.
const AUDIO_START: u32 = 423;
const AUDIO_END: u32 = 424;
const AUDIO_PAD: u32 = 425;
const END_OF_TEXT: u32 = 420;
const IM_END: u32 = 422;

/// What the tiny model says to any audio, and what it says with the language forced.
const SAID: &str = "language English<asr_text>hello world";

/// The tiny model's files in `dir`: its config, generation config, tokenizer and weights. The text model's outputs
/// follow a chain of tokens from the prompt's last ("\n"), `SAID` and then `<|im_end|>`, or without the end when
/// `endless`.
fn tiny_model(dir: &Path, endless: bool) {
    std::fs::create_dir_all(dir).expect("model directory");
    for name in ["vocab.json", "merges.txt", "tokenizer_config.json"] {
        std::fs::copy(tiny_tokenizer_dir().join(name), dir.join(name)).expect("tokenizer file");
    }
    let config = json!({
        "model_type": "qwen3_asr",
        "thinker_config": {
            "audio_start_token_id": AUDIO_START, "audio_end_token_id": AUDIO_END, "audio_token_id": AUDIO_PAD,
            "audio_config": {
                "d_model": ENC_D, "encoder_attention_heads": 2, "encoder_layers": 2, "encoder_ffn_dim": 32,
                "downsample_hidden_size": 4, "num_mel_bins": MELS, "n_window": 50, "n_window_infer": 800,
                "output_dim": HIDDEN
            },
            "text_config": {
                "model_type": "qwen3", "hidden_size": HIDDEN, "num_attention_heads": HEADS, "num_key_value_heads": 1,
                "head_dim": HEAD_DIM, "num_hidden_layers": 2, "intermediate_size": FFN, "rms_norm_eps": 1e-6,
                "rope_theta": 1000000,
                "rope_scaling": {"interleaved": true, "mrope_interleaved": true, "mrope_section": [4, 2, 2],
                                 "rope_type": "default", "type": "default"},
                "vocab_size": VOCAB, "tie_word_embeddings": true, "max_position_embeddings": 4096, "hidden_act": "silu"
            }
        }
    });
    std::fs::write(dir.join("config.json"), config.to_string()).expect("config.json");
    std::fs::write(
        dir.join("generation_config.json"),
        json!({"eos_token_id": [END_OF_TEXT, IM_END]}).to_string(),
    )
    .expect("generation_config.json");

    let mut w = Weights::new(7);
    // the audio tower, as lib/audio_encoder.js's tests build it
    let p = "thinker.audio_tower.";
    let ch = 4;
    w.put(&format!("{p}conv2d1.weight"), &[ch, 1, 3, 3], 0.4);
    w.put(&format!("{p}conv2d1.bias"), &[ch], 0.1);
    for c in ["conv2d2", "conv2d3"] {
        w.put(&format!("{p}{c}.weight"), &[ch, ch, 3, 3], 0.3);
        w.put(&format!("{p}{c}.bias"), &[ch], 0.1);
    }
    w.linear(&format!("{p}conv_out"), ENC_D, ch * MELS / 8, false);
    for i in 0..2 {
        let l = format!("{p}layers.{i}.");
        for proj in ["q_proj", "k_proj", "v_proj", "out_proj"] {
            w.linear(&format!("{l}self_attn.{proj}"), ENC_D, ENC_D, true);
        }
        w.norm(&format!("{l}self_attn_layer_norm"), ENC_D, true);
        w.norm(&format!("{l}final_layer_norm"), ENC_D, true);
        w.linear(&format!("{l}fc1"), 32, ENC_D, true);
        w.linear(&format!("{l}fc2"), ENC_D, 32, true);
    }
    w.norm(&format!("{p}ln_post"), ENC_D, true);
    w.linear(&format!("{p}proj1"), ENC_D, ENC_D, true);
    w.linear(&format!("{p}proj2"), HIDDEN, ENC_D, true);

    // the text model: random attention and MLP inputs, zero outputs, so the residual stream is the token embedding
    let t = "thinker.model.";
    w.put(&format!("{t}embed_tokens.weight"), &[VOCAB, HIDDEN], 1.0);
    for i in 0..2 {
        let l = format!("{t}layers.{i}.");
        w.norm(&format!("{l}input_layernorm"), HIDDEN, false);
        w.norm(&format!("{l}post_attention_layernorm"), HIDDEN, false);
        w.linear(&format!("{l}self_attn.q_proj"), HEADS * HEAD_DIM, HIDDEN, false);
        w.linear(&format!("{l}self_attn.k_proj"), HEAD_DIM, HIDDEN, false);
        w.linear(&format!("{l}self_attn.v_proj"), HEAD_DIM, HIDDEN, false);
        w.fill(&format!("{l}self_attn.o_proj.weight"), &[HIDDEN, HEADS * HEAD_DIM], 0.0);
        w.norm(&format!("{l}self_attn.q_norm"), HEAD_DIM, false);
        w.norm(&format!("{l}self_attn.k_norm"), HEAD_DIM, false);
        w.linear(&format!("{l}mlp.gate_proj"), FFN, HIDDEN, false);
        w.linear(&format!("{l}mlp.up_proj"), FFN, HIDDEN, false);
        w.fill(&format!("{l}mlp.down_proj.weight"), &[HIDDEN, FFN], 0.0);
    }
    w.norm(&format!("{t}norm"), HIDDEN, false);
    // the head: the row of each chain token's successor is that token's embedding, unit length, scaled up
    let embed = w.tensors[&format!("{t}embed_tokens.weight")]
        .to_vec2::<f32>()
        .expect("embeddings");
    let mut head = vec![0f32; VOCAB * HIDDEN];
    let chain = chain(endless);
    for pair in chain.windows(2) {
        let e = &embed[pair[0] as usize];
        let len = e.iter().map(|x| x * x).sum::<f32>().sqrt();
        for (j, x) in e.iter().enumerate() {
            head[pair[1] as usize * HIDDEN + j] = x / len * 10.0;
        }
    }
    w.set("thinker.lm_head.weight", &[VOCAB, HIDDEN], head);
    w.save(&dir.join("model.safetensors"));
}

/// The tokens the tiny model goes through: the prompt's last token ("\n"), `SAID`, and `<|im_end|>` unless `endless`.
fn chain(endless: bool) -> Vec<u32> {
    let tok = Tokenizer::from_dir(&tiny_tokenizer_dir()).expect("tokenizer");
    let mut ids = tok.encode("\n", false).expect("newline");
    assert_eq!(ids.len(), 1);
    ids.extend(tok.encode(SAID, false).expect("ids"));
    if !endless {
        ids.push(IM_END);
    }
    let mut distinct = ids.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "a chain of distinct tokens: {ids:?}");
    ids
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

    fn lines(&self, prefix: &str) -> Vec<String> {
        let lines = self.0.lock().expect("log");
        lines.iter().filter(|l| l.starts_with(prefix)).cloned().collect()
    }
}

fn engine(log: &Log, device: DeviceKind) -> Engine {
    let config = EngineConfig {
        max_concurrent: 2,
        threads: std::env::var("MOQUI_ML_BENCH_THREADS")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(0),
        engine: common::test_engine(),
        device,
        call_timeout: Duration::from_secs(600),
        heap_floor_mb: 64,
        ..EngineConfig::default()
    };
    Engine::new(config, log.hooks())
}

const FILES: [&str; 6] = [
    "config.json",
    "generation_config.json",
    "model.safetensors",
    "vocab.json",
    "merges.txt",
    "tokenizer_config.json",
];

fn spec(id: &str, mode: Mode, script: PathBuf, dir: &Path, settings: Value, working_mb: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode,
        script,
        script_sha256: None,
        settings,
        dir: dir.to_path_buf(),
        files: FILES.iter().map(|f| (*f).to_string()).collect(),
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

/// The script, required through `ec.ml.require`, with `ec.ml.memory()` logged after each call.
fn measured(dir: &Path) -> PathBuf {
    let path = dir.join("measured_qwen3_asr.js");
    let source = "const inner = ec.ml.require('qwen3_asr.js');
function log() { const m = ec.ml.memory(); ec.logger.info(`memory ${m.tensors} ${m.bytes} ${m.scopes}`); }
({
  load: (w, c) => inner.load(w, c),
  transcribe(model, pcm, opts) { const out = inner.transcribe(model, pcm, opts); log(); return out; },
  open(model, opts) {
    const s = inner.open(model, opts);
    return { push(pcm) { const r = s.push(pcm); log(); return r; }, finish() { const r = s.finish(); log(); return r; } };
  },
})";
    std::fs::write(&path, source).expect("measured script");
    path
}

fn transcribe(session: &Session, pcm: &[f32], language: Option<&str>) -> Transcript {
    match session.call(Request::Transcribe {
        pcm: Pcm::F32(pcm.to_vec()),
        language: language.map(str::to_string),
        timestamps: false,
    }) {
        Ok(Response::Transcript(t)) => t,
        other => panic!("not a transcript: {other:?}"),
    }
}

fn open_stream(session: &Session, options: Value) {
    match session.call(Request::OpenStream { options }) {
        Ok(Response::StreamOpened) => {}
        other => panic!("no stream: {other:?}"),
    }
}

fn push(session: &Session, pcm: &[f32]) -> Transcript {
    match session.call(Request::Push {
        pcm: Pcm::F32(pcm.to_vec()),
    }) {
        Ok(Response::Transcript(t)) => t,
        other => panic!("not a partial: {other:?}"),
    }
}

fn finish(session: &Session) -> Transcript {
    match session.call(Request::Finish) {
        Ok(Response::Transcript(t)) => t,
        other => panic!("not a transcript: {other:?}"),
    }
}

/// Seeded noise at `level`, with stretches of silence: `(start, length)` in samples.
fn noise(samples: usize, level: f32, silences: &[(usize, usize)]) -> Vec<f32> {
    let mut rng = Rng(99);
    let mut pcm = rng.uniform(samples, level);
    for &(start, length) in silences {
        pcm[start..start + length].fill(0.0);
    }
    pcm
}

// ---- the regression tests ------------------------------------------------------------------------------------------

/// A check script: `info(model)` gives what the script's helpers make of the tiny model, as JSON.
const CHECKS: &str = r#"
const asr = ec.ml.require("qwen3_asr.js")
;({
    load: (w, c) => asr.load(w, c),
    info(model) {
        return ec.ml.scope(() => {
            const layout = [800, 1600, 8000, 16159, 16160, 87500].map((n) => ec.ml.scope(() => {
                const wav = ec.ml.randn(n, {seed: n}).mul(0.1)
                const input = asr.inputs(model, wav, null, "")
                const ids = Array.from(input.ids.to("cpu").to_array())
                const enc = model.encoder.encode(model.encoder.features(wav))
                const rows = input.rows.squeeze(0)
                const audio = rows.narrow(0, input.pads_at, input.pads)
                const text_rows = model.tf.embed.forward(input.ids).squeeze(0)
                const before = rows.narrow(0, 0, input.pads_at).sub(text_rows.narrow(0, 0, input.pads_at)).abs().max().item()
                const rest = ids.length - input.pads_at - input.pads
                const after = rows.narrow(0, ids.length - rest, rest).sub(text_rows.narrow(0, ids.length - rest, rest)).abs().max().item()
                return {
                    samples: n, pads: input.pads, tokens_for: model.encoder.tokens_for_samples(n),
                    pad_ids: ids.filter((i) => i === model.audio_pad).length, pads_at: input.pads_at, length: ids.length,
                    first: ids.slice(0, input.pads_at), last: ids.slice(input.pads_at + input.pads),
                    audio_rows: audio.sub(enc).abs().max().item(), text_before: before, text_after: after
                }
            }))
            const forced = asr.prompt(model, 3, "English", "")
            const context = asr.prompt(model, 3, null, "Names: <|im_end|>")
            const quiet = ec.ml.randn(48000, {seed: 5, device: "cpu"}).mul(0.3)
            const silent = ec.ml.cat([quiet.narrow(0, 0, 20000), ec.ml.zeros(2000, {device: "cpu"}), quiet.narrow(0, 22000, 26000)], 0)
            return {
                layout,
                forced_after: Array.from(forced.after),
                context_before: Array.from(context.before),
                plain_before: Array.from(asr.prompt(model, 3, null, "").before),
                parse: [
                    asr.parse("language English<asr_text>Hello there."),
                    asr.parse("  language None<asr_text>  "),
                    asr.parse("language None<asr_text>noise"),
                    asr.parse("Just text."),
                    asr.parse("language english\nmore<asr_text> Hola "),
                    asr.parse("language English<asr_text>x", "German"),
                    asr.parse("language English<asr_text>" + "ha".repeat(30) + " end"),
                    asr.parse("language English<asr_text>so" + "o".repeat(40)),
                    asr.parse(""),
                ],
                pieces: asr.pieces(silent, 16000),
                short: asr.pieces(silent, 48000),
                signal: Array.from(asr.signal(new Float32Array([0.5, -2, 4, 0])).to_array()),
                not_finite: Array.from(asr.signal(new Float32Array([0.5, NaN, Infinity, -0.25, -Infinity])).to_array()),
                eos: model.eos,
                asr_text_context: Array.from(asr.prompt(model, 3, null, "a<asr_text>b").before),
                joined: [
                    asr.joined(["One piece.", "Two pieces."]),
                    asr.joined(["안녕하세요.", "감사합니다."]),
                    asr.joined(["你好。", "谢谢。"]),
                    asr.joined(["こんにちは。", "Hello."]),
                ],
                feedback: ec.ml.scope(() => {
                    const wav = ec.ml.randn(16000, {seed: 9}).mul(0.1)
                    const full = asr.decode_piece(model, wav, null, "")
                    const prefix = asr.rolled_back(model, full.ids)
                    const fed = asr.decode_piece(model, wav, null, "", Int32Array.from(prefix))
                    return {full: full.ids, full_decoded: full.decoded, prefix, fed: fed.ids, fed_decoded: fed.decoded,
                            raw: fed.raw, short: asr.rolled_back(model, full.ids.slice(0, 4))}
                }),
            }
        })
    }
})
"#;

#[test]
fn the_prompt_holds_a_pad_per_audio_token_with_the_encoders_rows_and_the_helpers_parse_and_cut_as_the_reference() {
    let scratch = Scratch::new("checks");
    let model = scratch.0.join("tiny-asr");
    tiny_model(&model, false);
    let script = scratch.0.join("checks.js");
    std::fs::write(&script, CHECKS).expect("checks.js");
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let session = engine
        .open(
            &spec("tiny-asr", Mode::Chat, script, &model, json!({}), 256),
            "test",
            json!({}),
        )
        .expect("opens");
    let Ok(Response::Info(out)) = session.call(Request::Info) else {
        panic!("no checks");
    };
    let tok = Tokenizer::from_dir(&tiny_tokenizer_dir()).expect("tokenizer");
    let ids = |text: &str| -> Vec<u64> {
        tok.encode(text, false)
            .expect("ids")
            .into_iter()
            .map(u64::from)
            .collect()
    };
    let as_ids = |v: &Value| -> Vec<u64> {
        v.as_array()
            .expect("ids")
            .iter()
            .map(|i| i.as_u64().expect("id"))
            .collect()
    };
    let before = ids("<|im_start|>system\n<|im_end|>\n<|im_start|>user\n<|audio_start|>");
    let after = ids("<|audio_end|><|im_end|>\n<|im_start|>assistant\n");
    for case in out["layout"].as_array().expect("layout") {
        assert_eq!(case["pads"], case["tokens_for"], "{case}");
        assert_eq!(case["pad_ids"], case["pads"], "{case}");
        assert_eq!(as_ids(&case["first"]), before, "{case}");
        assert_eq!(as_ids(&case["last"]), after, "{case}");
        for key in ["audio_rows", "text_before", "text_after"] {
            assert!(case[key].as_f64().expect(key) < 1e-6, "{key}: {case}");
        }
    }
    // the reference's counts: 71 tokens for 87500 samples, 13 a second
    let pads: Vec<u64> = out["layout"]
        .as_array()
        .expect("layout")
        .iter()
        .map(|c| c["pads"].as_u64().expect("pads"))
        .collect();
    assert_eq!(pads, [1, 2, 7, 13, 14, 71]);
    assert_eq!(
        as_ids(&out["forced_after"]),
        ids("<|audio_end|><|im_end|>\n<|im_start|>assistant\nlanguage English<asr_text>")
    );
    // the context goes in the system turn, its control tokens as ordinary text
    let context = as_ids(&out["context_before"]);
    let plain = as_ids(&out["plain_before"]);
    assert!(context.len() > plain.len());
    assert_eq!(
        context.iter().filter(|i| **i == u64::from(IM_END)).count(),
        1,
        "{context:?}"
    );
    assert_eq!(
        out["parse"],
        json!([
            ["English", "Hello there."],
            ["", ""],
            ["", "noise"],
            ["", "Just text."],
            ["English", "Hola"],
            ["German", "language English<asr_text>x"],
            ["English", "ha end"],
            ["English", "so"],
            ["", ""],
        ])
    );
    // a cut near every second at the quietest point within 5 s: the silence from 20000 to 22000
    let pieces = out["pieces"].as_array().expect("pieces");
    let starts: Vec<u64> = pieces.iter().map(|p| p[0].as_u64().expect("start")).collect();
    let total: u64 = pieces.iter().map(|p| p[1].as_u64().expect("length")).sum();
    assert_eq!(total, 48000, "{pieces:?}");
    assert!(
        starts[1] >= 20000 && starts[1] < 22000,
        "the first cut is in the silence: {pieces:?}"
    );
    assert_eq!(out["short"], json!([[0, 48000]]));
    assert_eq!(out["signal"], json!([0.125, -0.5, 1, 0]), "scaled by the peak over 1");
    assert_eq!(out["eos"], json!([END_OF_TEXT, IM_END]));
    assert_eq!(
        out["not_finite"],
        json!([0.5, 0, 0, -0.25, 0]),
        "NaN and the infinities as silence"
    );
    assert!(log.lines("qwen3_asr: 3 samples were not finite").len() == 1);
    assert!(
        !as_ids(&out["asr_text_context"]).contains(&426),
        "<asr_text> is taken out of the context"
    );
    assert_eq!(
        out["joined"],
        json!([
            "One piece. Two pieces.",
            "안녕하세요. 감사합니다.",
            "你好。谢谢。",
            "こんにちは。Hello."
        ])
    );
    // the stream's feed-back: the output less its last 5 tokens as the answer's start, and the decode only continues
    let feedback = &out["feedback"];
    let full = as_ids(&feedback["full"]);
    assert_eq!(
        full.len(),
        chain(false).len() - 2,
        "the chain less its first token and the end"
    );
    assert_eq!(as_ids(&feedback["prefix"]), full[..full.len() - 5]);
    assert_eq!(as_ids(&feedback["fed"]), full, "the same output");
    assert_eq!(feedback["full_decoded"], json!(full.len()));
    assert_eq!(
        feedback["fed_decoded"],
        json!(5),
        "only the rolled back tokens decoded again"
    );
    assert_eq!(feedback["raw"], json!(SAID));
    assert_eq!(feedback["short"], json!([]), "nothing fed back from 5 tokens or fewer");
    drop(session);
    engine.shutdown();
}

#[test]
fn transcribe_decodes_to_the_end_token_forces_a_language_and_cuts_long_audio_into_timed_segments() {
    let scratch = Scratch::new("transcribe");
    let model = scratch.0.join("tiny-asr");
    tiny_model(&model, false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let script = ml_dir().join("qwen3_asr.js");
    let base = spec("tiny-asr", Mode::Stt, script.clone(), &model, json!({}), 256);
    let session = engine.open(&base, "test", json!({})).expect("opens");
    let pcm = noise(40000, 0.3, &[]);

    let t = transcribe(&session, &pcm, None);
    assert_eq!(t.language.as_deref(), Some("en"));
    assert_eq!(t.text.as_deref(), Some("hello world"));
    assert_eq!(t.segments.len(), 1);
    let s = &t.segments[0];
    assert_eq!((s.start, s.end, s.text.as_str()), (0.0, 2.5, "hello world"));
    assert!(s.words.is_empty(), "no word timings without the forced aligner");

    // a forced language ends the prompt with its tag, so the model writes the text only
    for language in ["en", "en-US", "English", "english"] {
        let forced = transcribe(&session, &pcm, Some(language));
        assert_eq!(forced.language.as_deref(), Some("en"), "{language}");
        assert_eq!(forced.text.as_deref(), Some("hello world"), "{language}");
    }
    // one the model does not know is detected instead
    let unknown = transcribe(&session, &pcm, Some("xx"));
    assert_eq!(unknown.text.as_deref(), Some("hello world"));
    assert_eq!(log.lines("qwen3_asr: language 'xx'").len(), 1);
    // a short or empty signal: padded to half a second, or no segments
    let short = transcribe(&session, &pcm[..800], None);
    assert_eq!(short.segments.len(), 1);
    assert_eq!(short.segments[0].end, 0.05);
    let empty = transcribe(&session, &[], None);
    assert!(empty.segments.is_empty() && empty.language.is_none());
    drop(session);

    // long audio: pieces of about 6 s, cut at the quietest point within 5 s of each, each a segment with its times
    let cut = spec(
        "tiny-asr",
        Mode::Stt,
        script.clone(),
        &model,
        json!({"max_chunk_seconds": 6}),
        256,
    );
    let session = engine.open(&cut, "test", json!({})).expect("opens");
    let silences = [(88000, 1600), (184000, 1600)];
    let long = noise(256000, 0.3, &silences);
    let t = transcribe(&session, &long, None);
    assert_eq!(t.segments.len(), 3, "{t:?}");
    assert_eq!(t.text.as_deref(), Some("hello world hello world hello world"));
    assert_eq!(t.segments[0].start, 0.0);
    assert_eq!(t.segments[2].end, 16.0);
    for (pair, (start, length)) in t.segments.windows(2).zip(silences) {
        assert_eq!(pair[0].end, pair[1].start, "{t:?}");
        let at = (pair[1].start * 16000.0).round() as usize;
        assert!((start..start + length).contains(&at), "a cut in the silence: {t:?}");
    }
    drop(session);

    // max_chunk_seconds has a floor of 2 s: 3 s of audio is two pieces, not thirty
    let tiny_chunks = spec(
        "tiny-asr",
        Mode::Stt,
        script.clone(),
        &model,
        json!({"max_chunk_seconds": 0.1}),
        256,
    );
    let session = engine.open(&tiny_chunks, "test", json!({})).expect("opens");
    assert_eq!(transcribe(&session, &noise(48000, 0.3, &[]), None).segments.len(), 2);
    drop(session);

    // the decode stops at max_new_tokens when the end does not come
    let endless_dir = scratch.0.join("tiny-asr-endless");
    tiny_model(&endless_dir, true);
    let endless = spec(
        "tiny-asr-endless",
        Mode::Stt,
        script,
        &endless_dir,
        json!({"max_new_tokens": 3}),
        256,
    );
    let session = engine.open(&endless, "test", json!({})).expect("opens");
    let t = transcribe(&session, &pcm, None);
    let tok = Tokenizer::from_dir(&tiny_tokenizer_dir()).expect("tokenizer");
    let first3 = tok
        .decode(&tok.encode(SAID, false).expect("ids")[..3], true)
        .expect("text");
    assert_eq!(t.text.as_deref(), Some(first3.as_str()), "no tag: all of it is text");
    assert_eq!(t.language, None);
    assert_eq!(log.lines("qwen3_asr: a piece reached max_new_tokens").len(), 1);
    drop(session);
    engine.shutdown();
}

#[test]
fn a_stream_gives_partials_at_most_once_a_second_commits_past_its_cap_and_holds_no_tensors() {
    let scratch = Scratch::new("stream");
    let model = scratch.0.join("tiny-asr");
    tiny_model(&model, false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let measured = measured(&scratch.0);
    let base = spec("tiny-asr", Mode::Stt, measured.clone(), &model, json!({}), 256);
    let session = engine.open(&base, "test", json!({})).expect("opens");
    let pcm = noise(40000, 0.3, &[]);

    // 100 ms pushes: a partial at each second of new audio, nothing between
    open_stream(&session, json!({}));
    let mut ran = Vec::new();
    for (i, piece) in pcm.chunks(1600).enumerate() {
        let partial = push(&session, piece);
        if let Some(text) = partial.text {
            assert_eq!(text, "hello world");
            assert_eq!(partial.language.as_deref(), Some("en"));
            ran.push(i);
        } else {
            assert!(partial.segments.is_empty() && partial.language.is_none());
        }
    }
    // the first at a second of audio, then each a second or more later: [9, 19] where a partial computes in under a
    // second; a slower device (Burn's Metal, its per-operation dispatch) waits for as much audio as one took
    assert_eq!(ran.first(), Some(&9), "{ran:?}");
    assert!(ran.windows(2).all(|w| w[1] - w[0] >= 10), "{ran:?}");
    if common::tiny_device() == DeviceKind::Cpu {
        assert_eq!(ran, [9, 19]);
    }
    let last = finish(&session);
    assert_eq!(
        last,
        transcribe(&session, &pcm, None),
        "finish is the whole audio's transcript"
    );
    // the stream's state is plain arrays: the live tensors are the same after every call
    let memory = log.lines("memory ");
    assert_eq!(memory.len(), 25 + 1 + 1, "{memory:?}");
    assert!(memory.iter().all(|m| *m == memory[0]), "live tensors grew: {memory:?}");
    // a push of a whole second at once, then finish with nothing new since: the last partial
    open_stream(&session, json!({"language": "en"}));
    assert_eq!(push(&session, &pcm[..16000]).text.as_deref(), Some("hello world"));
    let t = finish(&session);
    assert_eq!((t.segments.len(), t.segments[0].end), (1, 1.0));
    // a finish with too little for a partial still transcribes it
    open_stream(&session, json!({}));
    assert!(push(&session, &pcm[..4000]).text.is_none());
    assert_eq!(finish(&session).text.as_deref(), Some("hello world"));
    // a push of no audio asks for the partial now (the speech worker's, when its speaker pauses): 1.5 s pushed (a
    // partial at 1 s), the empty push's partial covers all 1.5 s, and finish with nothing since gives that transcript
    open_stream(&session, json!({}));
    for piece in pcm[..24000].chunks(1600) {
        push(&session, piece);
    }
    assert_eq!(push(&session, &pcm[..0]).text.as_deref(), Some("hello world"));
    let t = finish(&session);
    assert_eq!(t.segments.last().map(|s| s.end), Some(1.5), "{t:?}");
    assert_eq!(t, transcribe(&session, &pcm[..24000], None));
    // with nothing new since the last partial, a push of no audio computes nothing
    open_stream(&session, json!({}));
    assert_eq!(push(&session, &pcm[..16000]).text.as_deref(), Some("hello world"));
    assert!(push(&session, &pcm[..0]).text.is_none());
    finish(&session);
    drop(session);

    // past stream_max_seconds the audio before the quietest point is committed as a segment and dropped
    let capped = spec(
        "tiny-asr",
        Mode::Stt,
        measured,
        &model,
        json!({"stream_max_seconds": 2, "partial_ms": 500}),
        256,
    );
    let session = engine.open(&capped, "test", json!({})).expect("opens");
    let silences = [(24000, 1600), (52000, 1600)];
    let long = noise(80000, 0.3, &silences);
    open_stream(&session, json!({}));
    let mut texts = Vec::new();
    for piece in long.chunks(1600) {
        if let Some(text) = push(&session, piece).text {
            texts.push(text);
        }
    }
    assert!(texts.iter().any(|t| t == "hello world hello world"), "{texts:?}");
    let t = finish(&session);
    assert!(t.segments.len() >= 3, "{t:?}");
    assert_eq!(t.segments[0].start, 0.0);
    assert_eq!(t.segments.last().expect("a segment").end, 5.0);
    for pair in t.segments.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "{t:?}");
        assert!(pair[1].start - pair[0].start <= 2.0, "{t:?}");
    }
    let at = (t.segments[1].start * 16000.0).round() as usize;
    assert!(
        (24000..25600).contains(&at),
        "the first commit is in the silence: {t:?}"
    );
    drop(session);
    engine.shutdown();
}

#[test]
fn transcribe_holds_no_tensors_after_a_call() {
    let scratch = Scratch::new("memory");
    let model = scratch.0.join("tiny-asr");
    tiny_model(&model, false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let measured = spec(
        "tiny-asr",
        Mode::Stt,
        measured(&scratch.0),
        &model,
        json!({"max_chunk_seconds": 1}),
        256,
    );
    let session = engine.open(&measured, "test", json!({})).expect("opens");
    let pcm = noise(30000, 0.3, &[(15000, 1600)]);
    for _ in 0..4 {
        transcribe(&session, &pcm, None);
    }
    let memory = log.lines("memory ");
    assert_eq!(memory.len(), 4, "{memory:?}");
    assert!(memory.iter().all(|m| *m == memory[0]), "live tensors grew: {memory:?}");
    drop(session);
    engine.shutdown();
}

// ---- the real model ------------------------------------------------------------------------------------------------

fn find_up(rel: &str) -> Option<PathBuf> {
    crate_dir().ancestors().map(|dir| dir.join(rel)).find(|p| p.exists())
}

/// The committed recordings (testdata/audio/NOTICE): a public domain reading of a sentence with numbers in it, the
/// voice "ryan" at 24 kHz, and the reading's Ogg Opus copy.
const FOGG_WAV: &str = "testdata/audio/fogg16k.wav";
const RYAN_WAV: &str = "testdata/audio/tts_ryan.wav";
const FOGG_OPUS: &str = "testdata/audio/fogg16k.opus";
/// fogg16k.wav's words as spoken, beside the reference's as written.
const FOGG_SPOKEN: &str = "Mr. Phileas Fogg lived, in eighteen seventy two, at number seven, Saville Row, Burlington \
                           Gardens, the house in which Sheridan died in eighteen fourteen.";

/// The real model the opt-in tests run: `MOQUI_ML_ASR_MODEL` (a directory of runtime/models, such as qwen3-asr-1.7b),
/// else qwen3-asr-0.6b.
fn real_model() -> String {
    std::env::var("MOQUI_ML_ASR_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "qwen3-asr-0.6b".to_string())
}

/// The real model's reference (testdata/gen/qwen3_asr.py): reference.json for the 0.6B, reference-<model>.json else.
fn reference() -> Value {
    let model = real_model();
    let name = if model == "qwen3-asr-0.6b" {
        "reference.json".to_string()
    } else {
        format!("reference-{model}.json")
    };
    let path = crate_dir().join("testdata/qwen3_asr").join(&name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}"))).expect("JSON")
}

/// A WAV or Ogg Opus file as 16 kHz floats, as `ec.ml.audio.decode` gives it (moqui-audio's decoder).
fn audio(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    moqui_audio::decode::decode_f32(&bytes, 16000, 600).expect("decodes")
}

/// Lower case words, punctuation dropped (a colon or an apostrophe inside a word kept).
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == ':' || *c == '\'')
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// The word error rate of `got` against `want`.
fn wer(got: &str, want: &str) -> f64 {
    let (a, b) = (words(got), words(want));
    let mut row: Vec<usize> = (0..=a.len()).collect();
    for (j, wb) in b.iter().enumerate() {
        let mut prev = row[0];
        row[0] = j + 1;
        for (i, wa) in a.iter().enumerate() {
            let cur = row[i + 1];
            row[i + 1] = (prev + usize::from(wa != wb)).min(row[i] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[a.len()] as f64 / b.len().max(1) as f64
}

fn real_spec(mode: Mode, script: PathBuf, settings: Value) -> ModelSpec {
    let model = real_model();
    let dir = find_up(&format!("runtime/models/{model}")).unwrap_or_else(|| panic!("needs runtime/models/{model}"));
    let mut s = spec(&model, mode, script, &dir, settings, 2048);
    s.files
        .extend(["preprocessor_config.json", "chat_template.json"].map(String::from));
    // a sharded checkpoint (1.7B): its index, the shards read from beside it
    if dir.join("model.safetensors.index.json").is_file() {
        for f in &mut s.files {
            if f == "model.safetensors" {
                *f = "model.safetensors.index.json".to_string();
            }
        }
    }
    s
}

/// The reference's ids of fogg16k.wav: the prompt around the pads, the pads and the generated tokens, by the script's
/// own helpers.
const IDS: &str = r#"
const asr = ec.ml.require("qwen3_asr.js")
;({
    load: (w, c) => asr.load(w, c),
    transcribe(model, wav, opts) {
        const x = asr.signal(wav)
        const p = ec.ml.scope(() => asr.inputs(model, x, opts.language ? "English" : null, ""))
        const out = {before: Array.from(p.ids.narrow(1, 0, p.pads_at).to("cpu").to_array()), pads: p.pads,
                     after: Array.from(p.ids.narrow(1, p.pads_at + p.pads, p.ids.shape[1] - p.pads_at - p.pads).to("cpu").to_array())}
        ec.ml.dispose(p)
        const d = asr.decode_piece(model, x, opts.language ? "English" : null, "")
        out.generated = d.ids
        out.raw = d.raw
        return {text: JSON.stringify(out)}
    },
})
"#;

#[test]
#[ignore = "needs runtime/models/qwen3-asr-0.6b"]
fn the_real_qwen3_asr_transcribes_as_the_reference_does() {
    let reference = reference();
    let fogg = audio(&crate_dir().join(FOGG_WAV));
    let ryan = audio(&crate_dir().join(RYAN_WAV));
    let opus = audio(&crate_dir().join(FOGG_OPUS));
    let fogg_text = reference["fogg16k.wav"]["auto"]["text"]
        .as_str()
        .expect("text")
        .to_string();
    let scratch = Scratch::new("real");
    let ids_script = scratch.0.join("ids.js");
    std::fs::write(&ids_script, IDS).expect("ids.js");
    // and on candle's CPU with the catalog's quantize (q8_0, plans/archive/Machine-Learning.md D35): the words, not the
    // tokens
    let mut devices = common::real_devices();
    if common::test_engine() == moqui_ml::device::Engine::Candle && common::tiny_device() == DeviceKind::Cpu {
        devices.push(common::RealDevice {
            name: "cpu f32 q8_0".into(),
            kind: DeviceKind::Cpu,
            settings: json!({"quantize": "q8_0"}),
            strict: false,
        });
    }
    for common::RealDevice {
        name,
        kind: device,
        settings,
        strict,
    } in devices
    {
        let log = Log::default();
        let engine = engine(&log, device);
        let model = real_spec(Mode::Stt, ml_dir().join("qwen3_asr.js"), settings.clone());
        let started = Instant::now();
        let session = engine.open(&model, "test", json!({})).expect("opens");
        println!("{} on {name}: load {:?}", real_model(), started.elapsed());

        // the prompt and the tokens, exactly, on f32
        if strict {
            let ids = engine
                .open(
                    &real_spec(Mode::Stt, ids_script.clone(), settings.clone()),
                    "ids",
                    json!({}),
                )
                .expect("opens");
            for (label, language) in [("auto", None), ("english", Some("en"))] {
                let got = transcribe(&ids, &fogg, language);
                let got: Value = serde_json::from_str(got.text.as_deref().expect("ids")).expect("JSON");
                let want = &reference["fogg16k.wav"][label];
                assert_eq!(got["before"], want["prompt"]["before"], "{name} {label}");
                assert_eq!(got["pads"], want["prompt"]["pads"], "{name} {label}");
                assert_eq!(got["after"], want["prompt"]["after"], "{name} {label}");
                // the reference's sequence ends with the end token, which the script does not keep
                let mut tokens = want["generated"].as_array().expect("generated").clone();
                assert_eq!(tokens.pop(), Some(json!(151645)), "{name} {label}");
                assert_eq!(got["generated"], Value::Array(tokens), "{name} {label}: the tokens");
                assert_eq!(got["raw"], want["raw"], "{name} {label}");
            }
        }

        let cases: [(&str, &[f32], &Value); 3] = [
            ("fogg16k.wav", &fogg, &reference["fogg16k.wav"]),
            ("tts_ryan.wav (24 kHz)", &ryan, &reference["tts_ryan.wav"]),
            ("fogg16k.opus", &opus, &reference["fogg16k.wav"]),
        ];
        for (label, pcm, want) in &cases {
            let seconds = pcm.len() as f64 / 16000.0;
            let want_text = want["auto"]["text"].as_str().expect("text");
            transcribe(&session, &pcm[..16000], None); // warm up
            let started = Instant::now();
            let got = transcribe(&session, pcm, None);
            let wall = started.elapsed().as_secs_f64();
            let text = got.text.clone().unwrap_or_default();
            // the words as written ("1872") or as spoken ("eighteen seventy-two")
            let said = if label.starts_with("fogg16k") {
                FOGG_SPOKEN
            } else {
                want_text
            };
            let error = wer(&text, want_text).min(wer(&text, said));
            println!(
                "  {label}: {seconds:.2} s in {wall:.2} s, real-time factor {:.3}; WER {:.3} against the reference's \
                 text, {:.3} against the words spoken; {:?} {text:?}",
                wall / seconds,
                wer(&text, want_text),
                wer(&text, said),
                got.language
            );
            assert_eq!(got.language.as_deref(), Some("en"), "{name} {label}");
            assert!(error <= 0.1, "{name} {label}: {text:?} vs {want_text:?}");
            if strict && !label.ends_with("opus") {
                assert_eq!(text, want_text, "{name} {label}: the reference's text");
            }
            let forced = transcribe(&session, pcm, Some("en"));
            let forced = forced.text.unwrap_or_default();
            let want_forced = want["english"]["text"].as_str().expect("text");
            assert!(
                wer(&forced, want_forced).min(wer(&forced, said)) <= 0.1,
                "{name} {label} forced: {forced:?}"
            );
            if strict && !label.ends_with("opus") {
                assert_eq!(
                    forced, want_forced,
                    "{name} {label}: the reference's text, forced to English"
                );
            }
        }

        // a stream of 100 ms pushes: the partials' latency, and the same final text
        let pcm = cases[0].1;
        open_stream(&session, json!({}));
        let mut latencies = Vec::new();
        let mut partials = Vec::new();
        for piece in pcm.chunks(1600) {
            let started = Instant::now();
            let partial = push(&session, piece);
            if let Some(text) = partial.text {
                latencies.push(started.elapsed().as_secs_f64() * 1000.0);
                partials.push(text);
            }
        }
        let started = Instant::now();
        let last = finish(&session);
        let finish_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mean = latencies.iter().sum::<f64>() / latencies.len().max(1) as f64;
        let max = latencies.iter().copied().fold(0.0, f64::max);
        println!(
            "  stream of {}: {} partials, latency mean {mean:.0} ms, max {max:.0} ms; finish {finish_ms:.0} ms; \
             partials {partials:?}",
            cases[0].0,
            latencies.len()
        );
        let final_text = last.text.unwrap_or_default();
        if strict {
            assert_eq!(final_text, fogg_text, "{name}: the stream's final text");
        } else {
            // as written or as spoken, as the one-shot check takes it
            let error = wer(&final_text, &fogg_text).min(wer(&final_text, FOGG_SPOKEN));
            assert!(error <= 0.1, "{name}: {final_text:?}");
        }
        common::print_vulkan_fallbacks(&name, device);
        drop(session);
        engine.shutdown();
    }
}

/// Writes testdata/audio/fogg16k.opus: fogg16k.wav as Ogg Opus at 16 kbit/s, by moqui-audio's encoder; only with
/// `MOQUI_ML_WRITE_FIXTURES=1`, so a run of the opt-in tests leaves the fixture alone.
#[test]
#[ignore = "with MOQUI_ML_WRITE_FIXTURES=1, writes testdata/audio/fogg16k.opus from fogg16k.wav"]
fn write_the_ogg_opus_fixture() {
    if std::env::var("MOQUI_ML_WRITE_FIXTURES").as_deref() != Ok("1") {
        println!("MOQUI_ML_WRITE_FIXTURES is not 1: {FOGG_OPUS} is left as it is");
        return;
    }
    use moqui_audio::ogg::{OggOpusWriter, PRE_SKIP};
    use moqui_audio::opus::OpusEncoder;
    use moqui_audio::FRAME;
    let wav = std::fs::read(crate_dir().join(FOGG_WAV)).expect("fogg16k.wav");
    let pcm = moqui_audio::decode::decode(&wav, 48000, 600).expect("decodes");
    let mut writer = OggOpusWriter::new(Vec::new(), 0x6f78_3136, PRE_SKIP).expect("writer");
    let mut encoder = OpusEncoder::new(16_000).expect("encoder");
    let silence = [0i16; FRAME];
    for (frames, chunk) in pcm.chunks(FRAME).chain(std::iter::once(&silence[..])).enumerate() {
        let mut frame = [0i16; FRAME];
        frame[..chunk.len()].copy_from_slice(chunk);
        let packet = encoder.encode(&frame).expect("encodes");
        writer
            .write((frames * FRAME) as u64, FRAME as u32, packet)
            .expect("writes");
    }
    let (bytes, _) = writer.finish().expect("finishes");
    let path = crate_dir().join(FOGG_OPUS);
    std::fs::write(&path, &bytes).expect("fogg16k.opus");
    println!("{}: {} bytes", path.display(), bytes.len());
}
