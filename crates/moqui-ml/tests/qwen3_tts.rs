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

//! `qwen3_tts.js` in the framework's `ml/` (plans/archive/Machine-Learning.md §2.1.3, §2.6; D32), run through the
//! session engine as the server runs it.
//!
//! - The regression tests build a tiny Qwen3-TTS (talker, code predictor and 12 Hz codec with the checkpoint's own
//!   tensor names and small shapes, four codebooks of 16 codes) with seeded random weights, set so that the end of
//!   speech is never chosen, or always once allowed: voices, frames of a hop each with their timings, a seed's
//!   reproducibility, a stop within one push, the end of speech, and live tensors that do not grow per frame.
//! - The opt-in tests run the real model in `runtime/models` against `testdata/qwen3_audio/tts.json`
//!   (`testdata/gen/qwen3_tts.py`): the reference's logits fed its own codes (teacher forcing) and its greedy codes;
//!   then a sentence spoken to a WAV under `target/qwen3_tts/` with its length, level and timings:
//!   `cargo test -p moqui-ml --release --test qwen3_tts -- --ignored --nocapture`, with `--features metal,accelerate`
//!   for Accelerate and the Metal device.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;

use moqui_ml::device::DeviceKind;
use moqui_ml::session::{
    Chunk, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Pcm, Request, Response, Session,
};
use moqui_ml::store::need::Need;
use moqui_ml::tensor::{Device, Tensor};
use serde_json::{json, Value};

// ---- helpers -------------------------------------------------------------------------------------------------------

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

/// A fresh directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("qwen3_tts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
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

/// Tiny random weights by name.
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
        self.tensors
            .insert(name.to_string(), Tensor::from_vec(data, shape, &Device::Cpu).unwrap());
    }
    fn put(&mut self, name: &str, shape: &[usize], scale: f32) -> Vec<f32> {
        let data = self.rng.uniform(shape.iter().product(), scale);
        self.set(name, shape, data.clone());
        data
    }
    fn fill(&mut self, name: &str, shape: &[usize], value: f32) {
        self.set(name, shape, vec![value; shape.iter().product()]);
    }
    fn linear(&mut self, name: &str, out: usize, inp: usize, bias: bool, gain: f32) {
        self.put(&format!("{name}.weight"), &[out, inp], gain / (inp as f32).sqrt());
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
        moqui_ml::tensor::save_safetensors(&self.tensors, path).expect("save");
    }
}

const HIDDEN: usize = 32;
const TEXT_HIDDEN: usize = 24;
const TEXT_VOCAB: usize = 430;
const VOCAB: usize = 40;
const CODEBOOK: usize = 16;
const GROUPS: usize = 4;
const EOS: usize = 18;
const HOP: usize = 12;

/// The decoder layers of a Qwen3 with the tiny shapes under `prefix`.
fn layers(w: &mut Weights, prefix: &str, n: usize) {
    for i in 0..n {
        let l = format!("{prefix}layers.{i}.");
        w.norm(&format!("{l}input_layernorm"), HIDDEN, false);
        w.norm(&format!("{l}post_attention_layernorm"), HIDDEN, false);
        w.linear(&format!("{l}self_attn.q_proj"), 2 * 16, HIDDEN, false, 1.0);
        w.linear(&format!("{l}self_attn.k_proj"), 16, HIDDEN, false, 1.0);
        w.linear(&format!("{l}self_attn.v_proj"), 16, HIDDEN, false, 1.0);
        w.linear(&format!("{l}self_attn.o_proj"), HIDDEN, 2 * 16, false, 0.5);
        w.norm(&format!("{l}self_attn.q_norm"), 16, false);
        w.norm(&format!("{l}self_attn.k_norm"), 16, false);
        w.linear(&format!("{l}mlp.gate_proj"), 64, HIDDEN, false, 1.0);
        w.linear(&format!("{l}mlp.up_proj"), 64, HIDDEN, false, 1.0);
        w.linear(&format!("{l}mlp.down_proj"), HIDDEN, 64, false, 0.5);
    }
    w.norm(&format!("{prefix}norm"), HIDDEN, false);
}

/// The tiny decoder of the 12 Hz speech tokenizer (as tests/qwen3_audio_libs.rs builds it), with GROUPS codebooks of
/// CODEBOOK codes and a hop of HOP samples; its config.json value.
fn tiny_codec(path: &Path) -> Value {
    let mut w = Weights::new(29);
    let p = "decoder.";
    let (bins, cdim, latent, hidden, dec) = (CODEBOOK, 8, 8, 8, 32);
    for (q, n) in [("rvq_first", 1), ("rvq_rest", GROUPS - 1)] {
        let qp = format!("{p}quantizer.{q}.");
        w.put(&format!("{qp}input_proj.weight"), &[cdim / 2, cdim, 1], 0.3);
        w.put(&format!("{qp}output_proj.weight"), &[cdim, cdim / 2, 1], 0.5);
        for i in 0..n {
            let mut usage = w.rng.uniform(bins, 0.5);
            usage.iter_mut().for_each(|u| *u += 1.25);
            w.set(&format!("{qp}vq.layers.{i}._codebook.cluster_usage"), &[bins], usage);
            w.put(
                &format!("{qp}vq.layers.{i}._codebook.embedding_sum"),
                &[bins, cdim / 2],
                1.0,
            );
        }
    }
    w.put(&format!("{p}pre_conv.conv.weight"), &[latent, cdim, 3], 0.3);
    w.put(&format!("{p}pre_conv.conv.bias"), &[latent], 0.05);
    let t = format!("{p}pre_transformer.");
    w.linear(&format!("{t}input_proj"), hidden, latent, true, 1.0);
    w.linear(&format!("{t}output_proj"), latent, hidden, true, 1.0);
    w.norm(&format!("{t}norm"), hidden, false);
    for i in 0..2 {
        let l = format!("{t}layers.{i}.");
        w.norm(&format!("{l}input_layernorm"), hidden, false);
        w.norm(&format!("{l}post_attention_layernorm"), hidden, false);
        for proj in ["q_proj", "k_proj", "v_proj", "o_proj"] {
            w.linear(&format!("{l}self_attn.{proj}"), hidden, hidden, false, 1.0);
        }
        w.linear(&format!("{l}mlp.gate_proj"), 16, hidden, false, 1.0);
        w.linear(&format!("{l}mlp.up_proj"), 16, hidden, false, 1.0);
        w.linear(&format!("{l}mlp.down_proj"), hidden, 16, false, 1.0);
        w.put(&format!("{l}self_attn_layer_scale.scale"), &[hidden], 0.5);
        w.put(&format!("{l}mlp_layer_scale.scale"), &[hidden], 0.5);
    }
    let u = format!("{p}upsample.0.");
    w.put(&format!("{u}0.conv.weight"), &[latent, latent, 2], 0.4);
    w.put(&format!("{u}0.conv.bias"), &[latent], 0.05);
    w.put(&format!("{u}1.dwconv.conv.weight"), &[latent, 1, 7], 0.3);
    w.put(&format!("{u}1.dwconv.conv.bias"), &[latent], 0.05);
    w.norm(&format!("{u}1.norm"), latent, true);
    w.linear(&format!("{u}1.pwconv1"), 4 * latent, latent, true, 1.0);
    w.linear(&format!("{u}1.pwconv2"), latent, 4 * latent, true, 1.0);
    w.put(&format!("{u}1.gamma"), &[latent], 0.5);
    w.put(&format!("{p}decoder.0.conv.weight"), &[dec, latent, 7], 0.2);
    w.put(&format!("{p}decoder.0.conv.bias"), &[dec], 0.05);
    let mut ch = dec;
    for (i, r) in [2usize, 3].iter().enumerate() {
        let b = format!("{p}decoder.{}.block.", i + 1);
        w.put(&format!("{b}0.alpha"), &[ch], 0.3);
        w.put(&format!("{b}0.beta"), &[ch], 0.3);
        w.put(&format!("{b}1.conv.weight"), &[ch, ch / 2, 2 * r], 0.2);
        w.put(&format!("{b}1.conv.bias"), &[ch / 2], 0.05);
        ch /= 2;
        for j in 2..5 {
            for a in ["act1", "act2"] {
                w.put(&format!("{b}{j}.{a}.alpha"), &[ch], 0.3);
                w.put(&format!("{b}{j}.{a}.beta"), &[ch], 0.3);
            }
            w.put(&format!("{b}{j}.conv1.conv.weight"), &[ch, ch, 7], 0.15);
            w.put(&format!("{b}{j}.conv1.conv.bias"), &[ch], 0.05);
            w.put(&format!("{b}{j}.conv2.conv.weight"), &[ch, ch, 1], 0.3);
            w.put(&format!("{b}{j}.conv2.conv.bias"), &[ch], 0.05);
        }
    }
    w.put(&format!("{p}decoder.3.alpha"), &[ch], 0.3);
    w.put(&format!("{p}decoder.3.beta"), &[ch], 0.3);
    w.put(&format!("{p}decoder.4.conv.weight"), &[1, ch, 7], 0.2);
    w.put(&format!("{p}decoder.4.conv.bias"), &[1], 0.01);
    w.save(path);
    json!({
        "decoder_config": {
            "codebook_size": bins, "codebook_dim": cdim, "latent_dim": latent, "hidden_size": hidden,
            "intermediate_size": 16, "num_attention_heads": 2, "num_key_value_heads": 2, "head_dim": 4,
            "num_hidden_layers": 2, "num_quantizers": GROUPS, "num_semantic_quantizers": 1, "sliding_window": 6,
            "rms_norm_eps": 1e-5, "rope_theta": 10000, "decoder_dim": dec, "upsample_rates": [2, 3],
            "upsampling_ratios": [2]
        }
    })
}

/// A tiny Qwen3-TTS CustomVoice in `dir`: config.json, generation_config.json, the tiny tokenizer, model.safetensors and
/// speech_tokenizer/. Every codec embedding and the text projection's output lean one way on the first dimension, and
/// the codec head's row for the end of speech points along it (`end` true) or against it, so the end is always chosen
/// once allowed, or never.
fn tiny_model(dir: &Path, end: bool) {
    std::fs::create_dir_all(dir.join("speech_tokenizer")).expect("model directory");
    let lean = |mut v: Vec<f32>, cols: usize, by: f32| {
        for row in v.chunks_mut(cols) {
            row[0] += by;
        }
        v
    };
    let mut w = Weights::new(11);
    let rows = w.rng.uniform(VOCAB * HIDDEN, 0.5);
    w.set(
        "talker.model.codec_embedding.weight",
        &[VOCAB, HIDDEN],
        lean(rows, HIDDEN, 1.5),
    );
    w.put("talker.model.text_embedding.weight", &[TEXT_VOCAB, TEXT_HIDDEN], 0.5);
    w.linear("talker.text_projection.linear_fc1", TEXT_HIDDEN, TEXT_HIDDEN, true, 1.0);
    w.linear("talker.text_projection.linear_fc2", HIDDEN, TEXT_HIDDEN, true, 1.0);
    let bias = w.rng.uniform(HIDDEN, 0.1);
    w.set(
        "talker.text_projection.linear_fc2.bias",
        &[HIDDEN],
        lean(bias, HIDDEN, 1.5),
    );
    layers(&mut w, "talker.model.", 2);
    let mut head = w.rng.uniform(VOCAB * HIDDEN, 0.3);
    head[EOS * HIDDEN..(EOS + 1) * HIDDEN].fill(0.0);
    head[EOS * HIDDEN] = if end { 60.0 } else { -60.0 };
    w.set("talker.codec_head.weight", &[VOCAB, HIDDEN], head);
    layers(&mut w, "talker.code_predictor.model.", 2);
    for i in 0..GROUPS - 1 {
        w.put(
            &format!("talker.code_predictor.model.codec_embedding.{i}.weight"),
            &[CODEBOOK, HIDDEN],
            0.5,
        );
        w.put(
            &format!("talker.code_predictor.lm_head.{i}.weight"),
            &[CODEBOOK, HIDDEN],
            0.5,
        );
    }
    w.save(&dir.join("model.safetensors"));
    let codec = tiny_codec(&dir.join("speech_tokenizer/model.safetensors"));
    std::fs::write(dir.join("speech_tokenizer/config.json"), codec.to_string()).expect("codec config");
    let decoder = |layers: usize| {
        json!({
            "hidden_size": HIDDEN, "num_attention_heads": 2, "num_key_value_heads": 1, "head_dim": 16,
            "intermediate_size": 64, "num_hidden_layers": layers, "rms_norm_eps": 1e-6, "rope_theta": 10000,
            "hidden_act": "silu", "use_sliding_window": false, "sliding_window": null, "max_position_embeddings": 4096
        })
    };
    let mut predictor = decoder(2);
    predictor["vocab_size"] = json!(CODEBOOK);
    predictor["num_code_groups"] = json!(GROUPS);
    predictor["model_type"] = json!("qwen3_tts_talker_code_predictor");
    let mut talker = decoder(2);
    let extra = json!({
        "model_type": "qwen3_tts_talker", "vocab_size": VOCAB, "text_vocab_size": TEXT_VOCAB,
        "text_hidden_size": TEXT_HIDDEN, "num_code_groups": GROUPS,
        "rope_scaling": {"interleaved": true, "mrope_section": [4, 2, 2], "rope_type": "default", "type": "default"},
        "codec_pad_id": 16, "codec_bos_id": 17, "codec_eos_token_id": EOS, "codec_think_id": 19,
        "codec_nothink_id": 20, "codec_think_bos_id": 21, "codec_think_eos_id": 22,
        "codec_language_id": {"english": 23, "chinese": 24, "beijing_dialect": 25},
        "spk_id": {"ryan": 26, "vivian": 27, "dylan": 28},
        "spk_is_dialect": {"ryan": false, "vivian": false, "dylan": "beijing_dialect"},
        "code_predictor_config": predictor
    });
    for (k, v) in extra.as_object().unwrap() {
        talker[k] = v.clone();
    }
    let config = json!({
        "model_type": "qwen3_tts", "tts_model_size": "0b6", "tts_model_type": "custom_voice",
        "tts_bos_token_id": 410, "tts_eos_token_id": 411, "tts_pad_token_id": 412,
        "im_start_token_id": 421, "im_end_token_id": 422, "talker_config": talker
    });
    std::fs::write(dir.join("config.json"), config.to_string()).expect("config.json");
    let generation = json!({
        "do_sample": true, "repetition_penalty": 1.05, "temperature": 0.9, "top_p": 1.0, "top_k": 50,
        "subtalker_dosample": true, "subtalker_temperature": 0.9, "subtalker_top_p": 1.0, "subtalker_top_k": 50,
        "max_new_tokens": 8192
    });
    std::fs::write(dir.join("generation_config.json"), generation.to_string()).expect("generation_config.json");
    let tokenizer = crate_dir().join("testdata/tokenizer/tiny");
    for f in ["vocab.json", "merges.txt", "tokenizer_config.json"] {
        std::fs::copy(tokenizer.join(f), dir.join(f)).expect("tokenizer file");
    }
}

const FILES: [&str; 8] = [
    "config.json",
    "generation_config.json",
    "vocab.json",
    "merges.txt",
    "tokenizer_config.json",
    "model.safetensors",
    "speech_tokenizer/config.json",
    "speech_tokenizer/model.safetensors",
];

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

    /// The probe's results, in order.
    fn results(&self) -> Vec<Value> {
        let lines = self.0.lock().expect("log");
        lines
            .iter()
            .filter_map(|l| l.strip_prefix("probe "))
            .map(|l| serde_json::from_str(l).expect("probe JSON"))
            .collect()
    }
}

fn engine(log: &Log, device: DeviceKind) -> Engine {
    let config = EngineConfig {
        max_concurrent: 2,
        engine: common::test_engine(),
        device,
        call_timeout: Duration::from_secs(1800),
        heap_floor_mb: 64,
        ..EngineConfig::default()
    };
    Engine::new(config, log.hooks())
}

fn spec(id: &str, script: PathBuf, dir: &Path, settings: Value, working_mb: u64) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode: Mode::Tts,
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

/// A script around qwen3_tts.js whose `speak` logs, as `probe {...}`, what the inner speak returned, the codes of each
/// frame, `ec.ml.memory()` at each frame and before and after; with the option `stop_after` its callback answers false
/// after that many frames, and with `score_codes` it runs the teacher-forced `score` instead.
fn probe(dir: &Path) -> PathBuf {
    let path = dir.join("probe_qwen3_tts.js");
    let source = r"const inner = ec.ml.require('qwen3_tts.js');
const mem = () => { const m = ec.ml.memory(); return [m.tensors, m.bytes]; };
({
  load: (w, c) => inner.load(w, c),
  voices: (m) => inner.voices(m),
  speak(model, text, opts, onFrame) {
    if (opts.score_codes) {
      ec.logger.info('probe ' + JSON.stringify({score: inner.score(model, text, opts, opts.score_codes)}));
      return;
    }
    const codes = [];
    const frames = [];
    const before = mem();
    let count = 0;
    const result = inner.speak(model, text, Object.assign({}, opts, {on_codes: (c) => codes.push(c)}), (pcm, t) => {
      count++;
      frames.push(mem());
      const go = onFrame(pcm, t);
      if (opts.stop_after && count >= opts.stop_after) return false;
      return go;
    });
    ec.logger.info('probe ' + JSON.stringify({result, codes, frames, before, after: mem()}));
  },
})";
    std::fs::write(&path, source).expect("probe script");
    path
}

/// What a speak sent: its frames (PCM, timings) and its response.
fn speak(session: &Session, text: &str, voice: Option<&str>) -> (Vec<(Vec<f32>, Value)>, Response) {
    let mut pending = session.send(Request::Speak {
        text: text.to_string(),
        voice: voice.map(str::to_string),
        rate: None,
    });
    let mut frames = Vec::new();
    loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Frame { pcm, timings }) => frames.push((pcm, timings)),
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => return (frames, result.expect("spoke")),
        }
    }
}

fn tiny(name: &str, end: bool) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let model = dir.join("model");
    tiny_model(&model, end);
    (dir, model)
}

// ---- regression ----------------------------------------------------------------------------------------------------

#[test]
fn the_tiny_model_lists_its_voices_and_speaks_frames_of_a_hop() {
    let (dir, model) = tiny("frames", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let base = spec(
        "tiny-tts",
        ml_dir().join("qwen3_tts.js"),
        &model,
        json!({"push_frames": 2}),
        64,
    );
    let session = engine
        .open(&base, "test", json!({"seed": 3, "max_frames": 7}))
        .expect("opens");
    let Response::Voices(voices) = session.call(Request::Voices).expect("voices") else {
        panic!("voices");
    };
    let ids: Vec<&str> = voices.iter().map(|v| v["id"].as_str().unwrap()).collect();
    // in config.json's order (serde_json writes the tiny one's keys sorted)
    assert_eq!(ids, ["dylan", "ryan", "vivian"]);
    assert_eq!(voices[1]["name"], "Ryan");
    assert_eq!(voices[1]["language"], "en");
    assert_eq!(voices[0]["dialect"], "Beijing");
    assert_eq!(voices[1]["languages"], json!(["zh", "en"]));

    // Seven frames (the end never comes), in pushes of two and a last of one, each a hop with its time.
    let (frames, done) = speak(&session, "Hello there, and audio.", None);
    assert_eq!(
        done,
        Response::Spoken {
            frames: 7,
            stopped: false
        }
    );
    assert_eq!(frames.len(), 7);
    for (i, (pcm, t)) in frames.iter().enumerate() {
        assert_eq!(pcm.len(), HOP, "frame {i}");
        assert!(pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.0), "frame {i}");
        assert_eq!(t["frame"], json!(i));
        let (start, end) = (t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap());
        assert!(
            (start - i as f64 * 0.0005).abs() < 1e-9 && (end - start - 0.0005).abs() < 1e-9,
            "{t}"
        );
    }
    assert!(frames.iter().any(|(pcm, _)| pcm.iter().any(|s| *s != 0.0)), "silence");

    // A language and a dialect speaker are spoken too.
    drop(session);
    let session = engine
        .open(&base, "test", json!({"seed": 3, "max_frames": 2, "language": "zh"}))
        .expect("opens");
    assert_eq!(speak(&session, "Hello", Some("dylan")).0.len(), 2);
    let err = session
        .call(Request::Speak {
            text: "x".to_string(),
            voice: Some("nobody".to_string()),
            rate: None,
        })
        .expect_err("no such voice");
    assert!(err.to_string().contains("no voice 'nobody'"), "{err}");
    // an inherited property is not a voice or a language
    for voice in ["constructor", "__proto__", "toString"] {
        let err = session
            .call(Request::Speak {
                text: "x".to_string(),
                voice: Some(voice.to_string()),
                rate: None,
            })
            .expect_err("not a voice");
        assert!(
            err.to_string()
                .contains(&format!("no voice '{}'", voice.to_lowercase())),
            "{err}"
        );
    }
    // a code with a region (a page's locale) is the model's language; one the model does not speak, or an inherited
    // property, is told from the text (auto) rather than refused
    drop(session);
    for language in ["en-US", "EN", "ar", "constructor", "__proto__"] {
        let spoken = engine
            .open(&base, "test", json!({"seed": 3, "max_frames": 2, "language": language}))
            .expect("opens");
        assert_eq!(speak(&spoken, "Hello", None).0.len(), 2, "{language}");
    }
    let session = engine
        .open(&base, "test", json!({"max_text_tokens": 3}))
        .expect("opens");
    // A blank text speaks nothing; a text over max_text_tokens is refused.
    for blank in ["", "  \n\t "] {
        let (frames, done) = speak(&session, blank, None);
        assert!(frames.is_empty());
        assert_eq!(
            done,
            Response::Spoken {
                frames: 0,
                stopped: false
            }
        );
    }
    let err = session
        .call(Request::Speak {
            text: "Hello there, and audio, and more audio.".to_string(),
            voice: None,
            rate: None,
        })
        .expect_err("too long");
    assert!(err.to_string().contains("over max_text_tokens (3)"), "{err}");
    drop(session);

    // Each voice, language and text is a prompt of its own: the logits differ, fed the same codes.
    let probed = spec("tiny-tts", probe(&dir), &model, json!({}), 64);
    let score = |voice: &str, language: &str, text: &str| {
        let codes = json!([[1, 2, 3, 4], [5, 6, 7, 8]]);
        let session = engine
            .open(&probed, "test", json!({"language": language, "score_codes": codes}))
            .expect("opens");
        speak(&session, text, Some(voice));
        log.results().pop().expect("score")["score"].clone()
    };
    let ryan = score("ryan", "auto", "Hello there");
    assert_eq!(ryan.as_array().unwrap().len(), 2);
    assert_eq!(ryan[0]["groups"].as_array().unwrap().len(), GROUPS - 1);
    assert_eq!(ryan, score("ryan", "auto", "Hello there"), "the same prompt");
    for (voice, language, text) in [
        ("vivian", "auto", "Hello there"),
        ("ryan", "english", "Hello there"),
        ("ryan", "auto", "Hello their"),
    ] {
        assert_ne!(
            ryan[0]["head"],
            score(voice, language, text)[0]["head"],
            "{voice} {language} {text}"
        );
    }
    // a dialect speaker's tag is its dialect's, whether Chinese is asked for or no language
    assert_eq!(score("dylan", "zh", "Hello"), score("dylan", "auto", "Hello"));
    assert_ne!(score("dylan", "en", "Hello"), score("dylan", "auto", "Hello"));
}

#[test]
fn pushes_frames_bounds_and_the_last_frame() {
    let (dir, model) = tiny("pushes", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let run = |settings: Value, options: Value| {
        let probed = spec("tiny-tts", probe(&dir), &model, settings, 64);
        let session = engine.open(&probed, "test", options).expect("opens");
        let (frames, _) = speak(&session, "Hello there", None);
        let result = log.results().pop().expect("probe")["result"].clone();
        assert_eq!(result["frames"].as_u64(), Some(frames.len() as u64), "{result}");
        result
    };
    // One frame first, then pushes of three: 1 + 3 + 3 for seven frames; the default is one first, then four.
    let r = run(
        json!({"first_push_frames": 1, "push_frames": 3}),
        json!({"seed": 1, "max_frames": 7}),
    );
    assert_eq!((r["frames"].as_u64(), r["pushes"].as_u64()), (Some(7), Some(3)), "{r}");
    assert_eq!(r["steps"], 6, "no talker step after the last allowed frame: {r}");
    assert_eq!(r["reason"], "max_frames");
    let r = run(json!({}), json!({"seed": 1, "max_frames": 9}));
    assert_eq!(r["pushes"], 3, "1 + 4 + 4: {r}");
    // With no max_frames, at most 60 + 8 a text token.
    let r = run(json!({}), json!({"seed": 1}));
    let words = r["words"].as_u64().unwrap();
    assert!(words > 0);
    assert_eq!(r["max_frames"].as_u64(), Some(60 + 8 * words), "{r}");
    assert_eq!(r["frames"], r["max_frames"], "{r}");
}

#[test]
fn a_seed_gives_the_same_speech() {
    let (_dir, model) = tiny("seed", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let base = spec("tiny-tts", ml_dir().join("qwen3_tts.js"), &model, json!({}), 64);
    let run = |seed: u64| {
        let session = engine
            .open(&base, "test", json!({"seed": seed, "max_frames": 6}))
            .expect("opens");
        let (frames, _) = speak(&session, "Hello there", None);
        frames.into_iter().flat_map(|(pcm, _)| pcm).collect::<Vec<f32>>()
    };
    let a = run(5);
    assert_eq!(a.len(), 6 * HOP);
    assert_eq!(a, run(5), "the same seed");
    assert_ne!(a, run(6), "another seed");
    // Greedy is the same with any seed.
    let greedy = |seed: u64| {
        let session = engine
            .open(
                &base,
                "test",
                json!({"seed": seed, "max_frames": 6, "do_sample": false, "subtalker_dosample": false}),
            )
            .expect("opens");
        speak(&session, "Hello there", None).0
    };
    assert_eq!(greedy(1), greedy(2));
}

/// Asked for f16, the script loads at f32 (BE6: the code predictor's logits overflow at f16), and says so.
#[test]
fn f16_is_loaded_at_f32() {
    let (_dir, model) = tiny("f16", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let run = |settings: Value| {
        let base = spec("tiny-tts", ml_dir().join("qwen3_tts.js"), &model, settings, 64);
        let session = engine
            .open(
                &base,
                "test",
                json!({"max_frames": 6, "do_sample": false, "subtalker_dosample": false}),
            )
            .expect("opens");
        let (frames, _) = speak(&session, "Hello there", None);
        frames.into_iter().flat_map(|(pcm, _)| pcm).collect::<Vec<f32>>()
    };
    let f32 = run(json!({"dtype": "float32"}));
    assert_eq!(run(json!({"dtype": "f16"})), f32);
    assert!(
        log.0
            .lock()
            .expect("log")
            .iter()
            .any(|l| l.contains("dtype f16 gives NaN in the code predictor; loading at float32")),
        "the warning"
    );
}

#[test]
fn a_false_return_stops_within_one_push() {
    let (dir, model) = tiny("stop", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let probed = spec(
        "tiny-tts",
        probe(&dir),
        &model,
        json!({"first_push_frames": 4, "push_frames": 4}),
        64,
    );
    let session = engine
        .open(&probed, "test", json!({"seed": 1, "max_frames": 40, "stop_after": 3}))
        .expect("opens");
    speak(&session, "Hello there, and audio.", None);
    let result = &log.results()[0]["result"];
    assert_eq!(result["frames"], 3, "{result}");
    assert_eq!(result["stopped"], true);
    assert_eq!(result["reason"], "stopped");
    assert_eq!(
        result["steps"], 3,
        "no talker step after the push that was stopped: {result}"
    );
    drop(session);

    // The caller's stop (barge-in): the frames of the push under way are not sent.
    let base = spec(
        "tiny-tts",
        ml_dir().join("qwen3_tts.js"),
        &model,
        json!({"push_frames": 4}),
        64,
    );
    let session = engine
        .open(&base, "test", json!({"seed": 1, "max_frames": 400}))
        .expect("opens");
    let mut pending = session.send(Request::Speak {
        text: "Hello there, and audio.".to_string(),
        voice: None,
        rate: None,
    });
    let mut seen = 0;
    let done = loop {
        match pending.next().expect("an event") {
            Event::Chunk(_) => {
                seen += 1;
                if seen == 1 {
                    pending.stop();
                }
            }
            Event::Done(result) => break result.expect("stopped cleanly"),
        }
    };
    let Response::Spoken { frames, stopped } = done else {
        panic!("spoken");
    };
    assert!(stopped, "stopped");
    assert!(frames < 1 + 4, "at most the rest of one push: {frames}");
}

#[test]
fn the_end_of_speech_ends_it_after_the_first_two_frames() {
    let (dir, model) = tiny("end", true);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let probed = spec("tiny-tts", probe(&dir), &model, json!({}), 64);
    let session = engine
        .open(&probed, "test", json!({"seed": 2, "max_frames": 40}))
        .expect("opens");
    let (frames, done) = speak(&session, "Hello there, and audio.", None);
    assert_eq!(frames.len(), 2, "the end is refused for two frames, then taken");
    assert_eq!(
        done,
        Response::Spoken {
            frames: 2,
            stopped: false
        }
    );
    let probe = &log.results()[0];
    assert_eq!(probe["result"]["reason"], "end");
    let codes = probe["codes"].as_array().unwrap();
    assert_eq!(codes.len(), 2);
    for frame in codes {
        let frame: Vec<u64> = frame.as_array().unwrap().iter().map(|c| c.as_u64().unwrap()).collect();
        assert_eq!(frame.len(), GROUPS);
        assert!(
            frame.iter().all(|c| (*c as usize) < CODEBOOK),
            "codes of the codebook: {frame:?}"
        );
    }
}

#[test]
fn live_tensors_do_not_grow_per_frame() {
    let (dir, model) = tiny("memory", false);
    let log = Log::default();
    let engine = engine(&log, common::tiny_device());
    let probed = spec("tiny-tts", probe(&dir), &model, json!({"push_frames": 1}), 64);
    let session = engine
        .open(&probed, "test", json!({"seed": 4, "max_frames": 24}))
        .expect("opens");
    speak(&session, "Hello there, and audio.", None);
    speak(&session, "Hello there, and audio.", None);
    let results = log.results();
    for probe in &results {
        let frames = probe["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 24);
        // the codec stream's state is complete once its attention window (6 frames in the tiny codec) is full
        let steady = &frames[6];
        for (i, f) in frames.iter().enumerate().skip(6) {
            assert_eq!(f, steady, "frame {i}: tensors and bytes as at frame 6: {frames:?}");
        }
        assert_eq!(probe["after"], probe["before"], "nothing left after the call");
    }
    assert_eq!(results[0]["before"], results[1]["before"], "nor across calls");
}

// ---- the real model (opt-in) ---------------------------------------------------------------------------------------

fn models(id: &str) -> PathBuf {
    let mut dir = crate_dir();
    loop {
        let candidate = dir.join("runtime/models").join(id);
        if candidate.join("model.safetensors").is_file() {
            return candidate;
        }
        assert!(dir.pop(), "needs runtime/models/{id}");
    }
}

/// The real model the opt-in tests run: `MOQUI_ML_TTS_MODEL` (a directory of runtime/models, such as
/// qwen3-tts-1.7b-customvoice), else qwen3-tts-0.6b-customvoice.
fn real_model() -> String {
    std::env::var("MOQUI_ML_TTS_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "qwen3-tts-0.6b-customvoice".to_string())
}

fn real(dir: &Path, settings: Value) -> ModelSpec {
    let model = real_model();
    spec(&model, probe(dir), &models(&model), settings, 2048)
}

/// The real devices of the build but f16: Qwen3-TTS's code predictor gives NaN or infinite logits at f16 (on candle's
/// CUDA and Burn's Vulkan alike; plans/ML-Burn-Engine.md BE6), so the script loads at f32 when f16 is asked for, and an
/// f16 device would only repeat the f32 one. On Burn's CUDA the checkpoint's bf16 loads at f32 as well (BE7).
fn tts_devices() -> Vec<common::RealDevice> {
    common::real_devices()
        .into_iter()
        .filter(|d| d.settings["dtype"] != "f16" && d.name != "burn cuda bf16")
        .collect()
}

/// The real model's reference (testdata/gen/qwen3_tts.py): tts.json for the 0.6B, tts-<model>.json else.
fn reference() -> Value {
    let model = real_model();
    let name = if model == "qwen3-tts-0.6b-customvoice" {
        "tts.json".to_string()
    } else {
        format!("tts-{model}.json")
    };
    let path = crate_dir().join("testdata/qwen3_audio").join(&name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"))).expect("JSON")
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect()
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

/// Ours against the reference's top five: (top-1 the same, or a near tie; the largest difference of the top logit).
fn compare(ours: &Value, theirs: &Value) -> (bool, f64) {
    let (oi, ov) = (ints(&ours["ids"]), floats(&ours["values"]));
    let (ti, tv) = (ints(&theirs["ids"]), floats(&theirs["values"]));
    let same = oi[0] == ti[0] || (tv[0] - tv[1]).abs() < 0.05;
    (same, (ov[0] - tv[0]).abs())
}

#[test]
#[ignore = "needs runtime/models/qwen3-tts-0.6b-customvoice"]
fn the_real_model_computes_the_references_logits_and_greedy_codes() {
    let reference = reference();
    let text = reference["sentence"].as_str().unwrap();
    let language = reference["language"].as_str().unwrap();
    for common::RealDevice {
        name,
        kind: device,
        settings,
        strict,
    } in tts_devices()
    {
        let dir = scratch("real-equivalence");
        let log = Log::default();
        let engine = engine(&log, device);
        let model = real(&dir, settings);
        // Teacher forcing: the reference's sampled codes in, our raw logits at each step against its.
        let session = engine
            .open(
                &model,
                "test",
                json!({"language": language, "score_codes": reference["sampled"]}),
            )
            .expect("opens");
        speak(&session, text, Some("ryan"));
        drop(session);
        let ours = log.results().pop().expect("score")["score"].clone();
        let steps = reference["steps"].as_array().unwrap();
        let ours = ours.as_array().unwrap();
        assert_eq!(ours.len(), steps.len());
        let (mut agree, mut total, mut worst) = (0, 0, 0.0f64);
        for (o, t) in ours.iter().zip(steps) {
            let pairs = std::iter::once((&o["head"], &t["head"])).chain(
                o["groups"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(t["groups"].as_array().unwrap()),
            );
            for (a, b) in pairs {
                let (same, diff) = compare(a, b);
                agree += usize::from(same);
                total += 1;
                worst = worst.max(diff);
            }
        }
        println!(
            "{name}: teacher forced over {} frames: top-1 agrees {agree}/{total}, largest top-logit difference {worst:.4}",
            steps.len()
        );
        // Greedy: the reference's codes, frame by frame.
        let want = reference["greedy"].as_array().unwrap();
        let session = engine
            .open(
                &model,
                "test",
                json!({"language": language, "do_sample": false, "subtalker_dosample": false,
                       "max_frames": want.len()}),
            )
            .expect("opens");
        speak(&session, text, Some("ryan"));
        let got = log.results().pop().expect("greedy")["codes"].clone();
        let got = got.as_array().unwrap();
        let same = got.iter().zip(want).take_while(|(a, b)| a == b).count();
        let codes_same: usize = got
            .iter()
            .zip(want)
            .map(|(a, b)| ints(a).iter().zip(ints(b)).filter(|(x, y)| **x == *y).count())
            .sum();
        println!(
            "{name}: greedy: the first {same} of {} frames equal the reference's ({codes_same} of {} codes)",
            want.len(),
            want.len() * 16
        );
        common::print_vulkan_fallbacks(&name, device);
        // f32 (the CPU, candle's or Burn's Flex, and a GPU but CUDA's TF32) to the reference's tolerance, half
        // precision looser
        if strict {
            assert_eq!(agree, total, "{name}: teacher-forced top-1");
            assert!(worst < 0.05, "{name}: top logits differ by {worst}");
            assert!(same >= 8, "{name}: greedy frames equal: {same}");
        } else {
            // bf16's drift is the checkpoint's on either engine (on the M1 Pro, 2026-12-07: candle's Metal 368/384,
            // Burn's Metal 363/384, both greedy past 3 frames; on the RTX 5070 Ti, 2026-12-09: candle's CUDA 355/384,
            // which still speaks the sentence in its usual length; 2026-12-12: candle's CUDA 361/384, candle's Vulkan
            // 366/384, the RADV iGPU 360/384)
            assert!(
                agree * 100 >= total * 92,
                "{name}: teacher-forced top-1 {agree}/{total}"
            );
        }
        drop(session);
        engine.shutdown();
    }
}

fn write_wav(path: &Path, pcm: &[f32], rate: u32) {
    let mut bytes = Vec::with_capacity(44 + pcm.len() * 2);
    let data = (pcm.len() * 2) as u32;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    std::fs::create_dir_all(path.parent().unwrap()).expect("wav directory");
    std::fs::write(path, bytes).expect("wav");
}

#[test]
#[ignore = "needs runtime/models/qwen3-tts-0.6b-customvoice"]
fn the_real_model_speaks_a_sentence_in_real_time_or_not() {
    let text = "Hello, this is the built-in voice of the server. Your meeting starts in five minutes.";
    // the sampling's seed: 7, or MOQUI_ML_TEST_SEED to see whether a length is the seed's or the device's
    let seed: u64 = std::env::var("MOQUI_ML_TEST_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let out = crate_dir().join("../../target/qwen3_tts");
    let hearer = Hearer::open();
    for common::RealDevice {
        name,
        kind: device,
        settings,
        strict,
    } in tts_devices()
    {
        for (lead, push) in [(4, 4), (2, 4), (1, 4)] {
            let dir = scratch("real-speak");
            let log = Log::default();
            let engine = engine(&log, device);
            let mut settings = settings.clone();
            settings["push_frames"] = json!(push);
            settings["first_push_frames"] = json!(lead);
            let model = real(&dir, settings);
            let started = Instant::now();
            let session = engine.open(&model, "test", json!({"seed": seed})).expect("opens");
            let loaded = started.elapsed();
            let started = Instant::now();
            let mut pending = session.send(Request::Speak {
                text: text.to_string(),
                voice: Some("ryan".to_string()),
                rate: None,
            });
            let mut pcm = Vec::new();
            let mut first = None;
            loop {
                match pending.next().expect("an event") {
                    Event::Chunk(Chunk::Frame { pcm: p, .. }) => {
                        first.get_or_insert_with(|| started.elapsed());
                        pcm.extend(p);
                    }
                    Event::Chunk(other) => panic!("{other:?}"),
                    Event::Done(result) => {
                        result.expect("spoke");
                        break;
                    }
                }
            }
            let wall = started.elapsed().as_secs_f64();
            let seconds = pcm.len() as f64 / 24000.0;
            let rms = (pcm.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / pcm.len().max(1) as f64).sqrt();
            let probe = log.results().pop().expect("probe");
            let r = &probe["result"];
            let file = out.join(format!("ryan-{}-first{lead}-push{push}.wav", name.replace(' ', "-")));
            write_wav(&file, &pcm, 24000);
            println!(
                "{name}, first push {lead}, then {push}: load {loaded:?}; {seconds:.2} s of speech in {wall:.2} s (real-time factor \
                 {:.2}), first audio {:?}; {} frames ({}): prefill {} ms, talker {} ms, code predictor {} ms, codec {} \
                 ms; RMS {rms:.4}; {}",
                wall / seconds,
                first.unwrap_or_default(),
                r["frames"],
                r["reason"],
                r["prefill_ms"],
                r["talker_ms"],
                r["predictor_ms"],
                r["codec_ms"],
                file.display()
            );
            common::print_vulkan_fallbacks(&name, device);
            // the words, heard by Qwen3-ASR, once per device (the pushes do not change the speech)
            let heard = (lead == 4).then(|| hearer.as_ref().map(|h| h.hear(&file))).flatten();
            match &heard {
                Some(heard) => println!("  heard: {heard:?}, WER {:.3}", wer(heard, text)),
                None if lead == 4 => println!("  not heard: runtime/models/qwen3-asr-0.6b is not here"),
                None => {}
            }
            assert_eq!(r["reason"], "end", "the end of speech came");
            // f32 to the sentence's usual length; bf16's sampling drifts from f32's at once (its greedy codes part
            // from the reference's in the first frames), and some seeds speak it with longer pauses on any device
            // (2026-12-12, seeds 7 to 14 on the RTX 5070 Ti: candle's CUDA 13.4 s at seed 9 and 10.0 at 13, candle's
            // Vulkan 9.8 at seed 7, all the words heard), so it is held to a wider range and to its words
            let range = if strict { 3.0..=8.0 } else { 2.5..=12.0 };
            assert!(range.contains(&seconds), "{name}: {seconds} s of speech");
            assert!(rms > 0.01, "{name}: RMS {rms}");
            if let Some(heard) = &heard {
                assert!(wer(heard, text) <= 0.2, "{name}: heard {heard:?}");
            }
            drop(session);
            engine.shutdown();
        }
    }
}

/// Qwen3-ASR 0.6B on the CPU (at the catalog's q8_0), to hear what the real model spoke; none without its files.
struct Hearer {
    engine: Engine,
    session: Session,
}

impl Hearer {
    fn open() -> Option<Hearer> {
        let id = "qwen3-asr-0.6b";
        let dir = asr_model_dir(id)?;
        let engine = engine(&Log::default(), DeviceKind::Cpu);
        let mut model = spec(
            id,
            ml_dir().join("qwen3_asr.js"),
            &dir,
            json!({"quantize": "q8_0"}),
            1024,
        );
        model.mode = Mode::Stt;
        model.files = [
            "config.json",
            "generation_config.json",
            "model.safetensors",
            "vocab.json",
            "merges.txt",
            "tokenizer_config.json",
            "preprocessor_config.json",
            "chat_template.json",
        ]
        .map(String::from)
        .to_vec();
        let session = engine.open(&model, "hear", json!({})).expect("Qwen3-ASR opens");
        Some(Hearer { engine, session })
    }

    /// The words of a WAV file, in English.
    fn hear(&self, wav: &Path) -> String {
        let bytes = std::fs::read(wav).expect("the wav");
        let pcm = moqui_audio::decode::decode_f32(&bytes, 16000, 600).expect("decodes");
        match self.session.call(Request::Transcribe {
            pcm: Pcm::F32(pcm),
            language: Some("en".to_string()),
            timestamps: false,
        }) {
            Ok(Response::Transcript(t)) => t.text.unwrap_or_default(),
            other => panic!("not a transcript: {other:?}"),
        }
    }
}

impl Drop for Hearer {
    fn drop(&mut self) {
        self.engine.shutdown();
    }
}

/// `runtime/models/<id>` in this checkout or a directory above it, when its weights are there.
fn asr_model_dir(id: &str) -> Option<PathBuf> {
    crate_dir()
        .ancestors()
        .map(|dir| dir.join("runtime/models").join(id))
        .find(|dir| dir.join("model.safetensors").is_file())
}

/// Lower case words, punctuation dropped (a colon or an apostrophe inside a word kept).
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|w| {
            w.chars()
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
