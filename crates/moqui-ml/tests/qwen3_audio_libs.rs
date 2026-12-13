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

//! The audio libraries of the framework's model scripts (plans/archive/Machine-Learning.md §2.1.3 Shared libraries,
//! §2.3, §4): `ml/lib/audio_encoder.js` (Qwen3-ASR's audio tower) and `ml/lib/codec/qwen3_tts_tokenizer.js` (the
//! decoder of Qwen3-TTS's 12 Hz speech tokenizer), run through `ec.ml.require` on a runtime with `js::install`.
//!
//! - The regression tests build tiny random weights with the checkpoints' names and small shapes, written as
//!   safetensors to a temporary directory: shapes and token counts, the encoder's windows being independent, the
//!   codec's stream equal to its whole decode, the reference's chunked decode, and no tensors left behind.
//! - The opt-in tests (`--ignored`) run the real weights in runtime/models against the summaries
//!   testdata/gen/qwen3_audio_libs.py made with the reference, and print timings. `MOQUI_ML_TEST_DEVICE` (`metal`,
//!   `cuda`) runs them on a GPU of a build with that feature.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

mod common;

use moqui_ml::js::{install, MlEnv};
use moqui_ml::tensor::{Device, Tensor};
use quickjs_oxide::engine::api::core::{
    Context, HeapLimits, JsString, PropertyKey, Runtime, RuntimeError, RuntimeOptions, SystemHost, TypedArrayKind,
    Value,
};

// ---- helpers -------------------------------------------------------------------------------------------------------

/// A runtime with `ec` whose libraries are the framework's `ml/` and whose weight files are in `root`.
struct Js_ {
    context: Context,
    // the context is the runtime's; it goes first
    _runtime: Runtime,
}

fn framework_ml() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml")
}

fn runtime(root: &Path, device: Device) -> Js_ {
    let options = RuntimeOptions {
        heap: HeapLimits {
            max_bytes: 1024 * 1024 * 1024,
        },
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(SystemHost, options);
    let mut context = runtime.context();
    let env = MlEnv {
        root: Some(root.to_path_buf()),
        device,
        logger: Arc::new(|_, _| {}),
        lib_roots: vec![framework_ml()],
    };
    install(&mut context, env).expect("ec.ml installs");
    Js_ {
        context,
        _runtime: runtime,
    }
}

impl Js_ {
    fn error_text(&self, e: RuntimeError) -> String {
        let RuntimeError::Exception(thrown) = e else {
            return format!("{e}");
        };
        let Some(object) = thrown.as_object().cloned() else {
            return self.context.print_value(&thrown).unwrap_or_default();
        };
        let get = |name: &'static str| -> String {
            let key = PropertyKey::from_js_string(JsString::from_static(name));
            match self.context.get_property(&object, &key) {
                Ok(Value::String(s)) => s.to_utf8_lossy(),
                _ => String::new(),
            }
        };
        format!("{}: {}\n{}", get("name"), get("message"), get("stack"))
    }

    /// Runs `source`, which ends in a value; JSON-stringified and parsed back.
    fn json(&self, source: &str) -> serde_json::Value {
        let wrapped = format!("JSON.stringify((() => {{ {source} }})())");
        match self.context.clone().eval(&wrapped) {
            Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("JSON"),
            Ok(other) => panic!("not a string: {}", self.context.print_value(&other).unwrap_or_default()),
            Err(e) => panic!("{}", self.error_text(e)),
        }
    }

    /// Calls `function(args...) { body }` with each argument a `Float32Array`; its value JSON-stringified, parsed.
    fn call_json(&self, params: &str, body: &str, args: &[&[f32]]) -> serde_json::Value {
        let cx = self.context.clone();
        let f = cx
            .eval(&format!(
                "(function({params}) {{ return JSON.stringify((() => {{ {body} }})()) }})"
            ))
            .unwrap_or_else(|e| panic!("{}", self.error_text(e)));
        let callable = f
            .as_object()
            .and_then(|o| cx.as_callable(o).ok().flatten())
            .expect("a function");
        let mut values = Vec::new();
        for a in args {
            let bytes: Vec<u8> = a.iter().flat_map(|s| s.to_ne_bytes()).collect();
            let buffer = cx.new_array_buffer(&bytes).expect("buffer");
            values.push(Value::Object(
                cx.new_typed_array(TypedArrayKind::Float32, &buffer, 0, None)
                    .expect("array"),
            ));
        }
        match cx.call(&callable, Value::Undefined, &values) {
            Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("JSON"),
            Ok(other) => panic!("not a string: {}", self.context.print_value(&other).unwrap_or_default()),
            Err(e) => panic!("{}", self.error_text(e)),
        }
    }
}

/// A temporary directory removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-ml-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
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

/// Tiny random weights by name, written to `model.safetensors` in `dir`.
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
    fn put(&mut self, name: &str, shape: &[usize], scale: f32) {
        let n = shape.iter().product();
        let data = self.rng.uniform(n, scale);
        self.tensors
            .insert(name.to_string(), Tensor::from_vec(data, shape, &Device::Cpu).unwrap());
    }
    fn fill(&mut self, name: &str, shape: &[usize], value: f32) {
        let n = shape.iter().product();
        self.tensors.insert(
            name.to_string(),
            Tensor::from_vec(vec![value; n], shape, &Device::Cpu).unwrap(),
        );
    }
    /// A linear layer's weight (out, in) and, when asked, its bias.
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
    fn save(&self, dir: &Path) {
        moqui_ml::tensor::save_safetensors(&self.tensors, dir.join("model.safetensors")).expect("save");
    }
}

fn floats(v: &serde_json::Value) -> Vec<f64> {
    v.as_array()
        .expect("an array")
        .iter()
        .map(|x| x.as_f64().expect("a number"))
        .collect()
}

fn usizes(v: &serde_json::Value) -> Vec<usize> {
    v.as_array()
        .expect("an array")
        .iter()
        .map(|x| x.as_u64().expect("a count") as usize)
        .collect()
}

fn fixture(name: &str) -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/qwen3_audio")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("the fixture")).expect("JSON")
}

fn max_abs_diff(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len(), "lengths");
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

// ---- the audio encoder on tiny weights -----------------------------------------------------------------------------

const ENC_MELS: usize = 16;
const ENC_D: usize = 16;
const ENC_OUT: usize = 24;

/// Qwen3-ASR's audio tower with its real names: 16 mels, d_model 16, 2 heads, 2 layers, 4 conv channels, output 24.
fn tiny_encoder(dir: &Path) -> String {
    let mut w = Weights::new(11);
    let p = "thinker.audio_tower.";
    let ch = 4;
    w.put(&format!("{p}conv2d1.weight"), &[ch, 1, 3, 3], 0.4);
    w.put(&format!("{p}conv2d1.bias"), &[ch], 0.1);
    for c in ["conv2d2", "conv2d3"] {
        w.put(&format!("{p}{c}.weight"), &[ch, ch, 3, 3], 0.3);
        w.put(&format!("{p}{c}.bias"), &[ch], 0.1);
    }
    let f = ENC_MELS.div_ceil(2).div_ceil(2).div_ceil(2);
    w.linear(&format!("{p}conv_out"), ENC_D, ch * f, false);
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
    w.linear(&format!("{p}proj2"), ENC_OUT, ENC_D, true);
    w.save(dir);
    serde_json::json!({
        "thinker_config": {
            "audio_config": {
                "d_model": ENC_D, "encoder_attention_heads": 2, "encoder_layers": 2, "encoder_ffn_dim": 32,
                "downsample_hidden_size": ch, "num_mel_bins": ENC_MELS, "n_window": 50, "n_window_infer": 800,
                "output_dim": ENC_OUT, "activation_function": "gelu"
            }
        }
    })
    .to_string()
}

fn encoder_js(config: &str) -> String {
    format!(
        "const enc = ec.ml.require('lib/audio_encoder.js').load(ec.ml.load('model.safetensors'), {config});
         const feats = (n, seed) => ec.ml.randn({ENC_MELS}, n, {{seed}});"
    )
}

#[test]
fn the_encoder_counts_tokens_as_the_reference_does() {
    let dir = TempDir::new("enc");
    let config = tiny_encoder(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    let reference = fixture("encoder.json");
    let lengths = usizes(&reference["lengths"]);
    let out = js.json(&format!(
        "{} return {{tokens: {lengths:?}.map((n) => enc.tokens_for(n)), window: [enc.window_frames, enc.window_tokens],
                   samples: [enc.tokens_for_samples(87500), enc.frames_for(16159), enc.frames_for(16160)]}}",
        encoder_js(&config)
    ));
    assert_eq!(
        usizes(&out["tokens"]),
        usizes(&reference["tokens"]),
        "tokens per length"
    );
    assert_eq!(usizes(&out["window"]), vec![800, 104]);
    assert_eq!(usizes(&out["samples"]), vec![71, 100, 101]);
}

#[test]
fn the_encoder_gives_a_row_per_token_and_its_windows_are_independent() {
    let dir = TempDir::new("enc");
    let config = tiny_encoder(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    let out = js.json(&format!(
        "{}
         const shapes = [37, 100, 101, 546, 1650].map((n) => ec.ml.scope(() => [enc.encode(feats(n, n)).shape, enc.tokens_for(n)]));
         const x = feats(1650, 3);
         const whole = enc.encode(x);
         const later = enc.encode(x, {{start: 800}});
         const tail = whole.narrow(0, 104, whole.shape[0] - 104);
         // a change in the first window leaves the others as they were
         const changed = enc.encode(ec.ml.cat([x.narrow(1, 0, 800).mul(-1), x.narrow(1, 800, 850)], 1));
         // a short audio's one chunk, unpadded
         const short = enc.encode(feats(60, 9).unsqueeze(0)).shape;
         return {{shapes, later: later.shape, diff: later.sub(tail).abs().max().item(),
                  first: changed.narrow(0, 0, 104).sub(whole.narrow(0, 0, 104)).abs().max().item(),
                  rest: changed.narrow(0, 104, 111).sub(tail).abs().max().item(), short,
                  finite: whole.abs().max().item()}}",
        encoder_js(&config)
    ));
    for s in out["shapes"].as_array().unwrap() {
        let tokens = s[1].as_u64().unwrap() as usize;
        assert_eq!(usizes(&s[0]), vec![tokens, ENC_OUT], "{s}");
    }
    assert_eq!(usizes(&out["later"]), vec![215 - 104, ENC_OUT]);
    assert!(
        out["diff"].as_f64().unwrap() < 1e-5,
        "start gives the whole audio's rows: {out}"
    );
    assert!(
        out["first"].as_f64().unwrap() > 1e-3,
        "the changed window changes: {out}"
    );
    assert!(out["rest"].as_f64().unwrap() < 1e-5, "the other windows do not: {out}");
    assert_eq!(usizes(&out["short"]), vec![8, ENC_OUT]);
    assert!(out["finite"].as_f64().unwrap().is_finite());
}

#[test]
fn the_encoder_leaves_no_tensors_behind() {
    let dir = TempDir::new("enc");
    let config = tiny_encoder(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    let out = js.json(&format!(
        "{}
         const counts = [];
         for (let i = 0; i < 4; i++) {{
             ec.ml.scope(() => {{ enc.encode(feats(900, i)) }});
             counts.push(ec.ml.memory().tensors);
         }}
         const x = ec.ml.scope(() => feats(900, 1)); const e = enc.encode(x); e.dispose(); x.dispose();
         counts.push(ec.ml.memory().tensors);
         return counts",
        encoder_js(&config)
    ));
    let counts = usizes(&out);
    assert!(
        counts.windows(2).all(|w| w[0] == w[1]),
        "live tensors per call: {counts:?}"
    );
}

// ---- the codec on tiny weights -------------------------------------------------------------------------------------

const CODEC_Q: usize = 4;
const CODEC_HOP: usize = 12;

/// The 12 Hz tokenizer's decoder with its real names: 4 codebooks of 16, latent 8, a transformer of 2 layers with a
/// sliding window of 6, one x2 upsampling and two vocoder blocks (x2, x3): 12 samples a frame.
fn tiny_codec(dir: &Path) -> String {
    let mut w = Weights::new(29);
    let p = "decoder.";
    let (bins, cdim, latent, hidden, dec) = (16, 8, 8, 8, 32);
    for (q, n) in [("rvq_first", 1), ("rvq_rest", CODEC_Q - 1)] {
        let qp = format!("{p}quantizer.{q}.");
        w.put(&format!("{qp}input_proj.weight"), &[cdim / 2, cdim, 1], 0.3);
        w.put(&format!("{qp}output_proj.weight"), &[cdim, cdim / 2, 1], 0.5);
        for i in 0..n {
            let mut usage = w.rng.uniform(bins, 0.5);
            usage.iter_mut().for_each(|u| *u += 1.25);
            w.tensors.insert(
                format!("{qp}vq.layers.{i}._codebook.cluster_usage"),
                Tensor::from_vec(usage, bins, &Device::Cpu).unwrap(),
            );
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
    w.linear(&format!("{t}input_proj"), hidden, latent, true);
    w.linear(&format!("{t}output_proj"), latent, hidden, true);
    w.norm(&format!("{t}norm"), hidden, false);
    for i in 0..2 {
        let l = format!("{t}layers.{i}.");
        w.norm(&format!("{l}input_layernorm"), hidden, false);
        w.norm(&format!("{l}post_attention_layernorm"), hidden, false);
        for proj in ["q_proj", "k_proj", "v_proj", "o_proj"] {
            w.linear(&format!("{l}self_attn.{proj}"), hidden, hidden, false);
        }
        w.linear(&format!("{l}mlp.gate_proj"), 16, hidden, false);
        w.linear(&format!("{l}mlp.up_proj"), 16, hidden, false);
        w.linear(&format!("{l}mlp.down_proj"), hidden, 16, false);
        w.put(&format!("{l}self_attn_layer_scale.scale"), &[hidden], 0.5);
        w.put(&format!("{l}mlp_layer_scale.scale"), &[hidden], 0.5);
    }
    let u = format!("{p}upsample.0.");
    w.put(&format!("{u}0.conv.weight"), &[latent, latent, 2], 0.4);
    w.put(&format!("{u}0.conv.bias"), &[latent], 0.05);
    w.put(&format!("{u}1.dwconv.conv.weight"), &[latent, 1, 7], 0.3);
    w.put(&format!("{u}1.dwconv.conv.bias"), &[latent], 0.05);
    w.norm(&format!("{u}1.norm"), latent, true);
    w.linear(&format!("{u}1.pwconv1"), 4 * latent, latent, true);
    w.linear(&format!("{u}1.pwconv2"), latent, 4 * latent, true);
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
    w.save(dir);
    serde_json::json!({
        "decoder_config": {
            "codebook_size": bins, "codebook_dim": cdim, "latent_dim": latent, "hidden_size": hidden,
            "intermediate_size": 16, "num_attention_heads": 2, "num_key_value_heads": 2, "head_dim": 4,
            "num_hidden_layers": 2, "num_quantizers": CODEC_Q, "num_semantic_quantizers": 1, "sliding_window": 6,
            "rms_norm_eps": 1e-5, "rope_theta": 10000, "decoder_dim": dec, "upsample_rates": [2, 3],
            "upsampling_ratios": [2]
        }
    })
    .to_string()
}

fn codec_js(config: &str) -> String {
    format!(
        "const codec = ec.ml.require('lib/codec/qwen3_tts_tokenizer.js').load(ec.ml.load('model.safetensors'), {config});
         const codes = (n, seed) => ec.ml.rand({CODEC_Q}, n, {{seed}}).mul(16).floor().long();"
    )
}

#[test]
fn the_codec_gives_a_hop_of_samples_per_frame() {
    let dir = TempDir::new("codec");
    let config = tiny_codec(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    let out = js.json(&format!(
        "{}
         const lengths = [1, 7, 20].map((n) => codec.decode(codes(n, n)).length);
         const t = codec.decode(codes(5, 1), {{tensor: true}});
         const dq = ec.ml.scope(() => codec.dequantize(codes(5, 1)).shape);
         return {{lengths, hop: codec.hop, shape: t.shape, max: t.abs().max().item(), dq}}",
        codec_js(&config)
    ));
    assert_eq!(usizes(&out["lengths"]), vec![CODEC_HOP, 7 * CODEC_HOP, 20 * CODEC_HOP]);
    assert_eq!(out["hop"].as_u64(), Some(CODEC_HOP as u64));
    assert_eq!(usizes(&out["shape"]), vec![5 * CODEC_HOP]);
    let max = out["max"].as_f64().unwrap();
    assert!(max > 0.0 && max <= 1.0, "{out}");
    assert_eq!(usizes(&out["dq"]), vec![1, 8, 5]);
}

#[test]
fn the_codec_stream_equals_the_whole_decode() {
    let dir = TempDir::new("codec");
    let config = tiny_codec(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    // 20 frames pushed 1, 1, 3, 1, 5, 2, 7 at a time, past the sliding window of 6
    let out = js.json(&format!(
        "{}
         const c = codes(20, 5);
         const whole = Array.from(codec.decode(c, {{slice: 0}}));
         const sliced = Array.from(codec.decode(c, {{slice: 3}}));
         const s = codec.stream();
         let streamed = [];
         let at = 0;
         for (const n of [1, 1, 3, 1, 5, 2, 7]) {{
             const pcm = s.push(c.narrow(1, at, n));
             if (pcm.length !== n * codec.hop) throw new Error('push ' + n + ' gave ' + pcm.length);
             streamed = streamed.concat(Array.from(pcm));
             at += n;
         }}
         const frames = s.frames;
         const rest = s.finish().length;
         // after finish the stream starts again
         const again = Array.from(s.push(c.narrow(1, 0, 4)));
         s.finish();
         // one frame (16,) at a time
         // no frames, a push that fails (the wrong number of codebooks, a code past its codebook) and the stream goes on
         const g = codec.stream();
         const empty = g.push(c.narrow(1, 0, 0)).length;
         let guarded = Array.from(g.push(c.narrow(1, 0, 5)));
         const errors = [];
         for (const bad of [c.narrow(0, 0, 3).narrow(1, 5, 2), c.narrow(1, 5, 2).add(16)]) {{
             try {{ g.push(bad); }} catch (e) {{ errors.push(String(e.message)); }}
         }}
         guarded = guarded.concat(Array.from(g.push(c.narrow(1, 5, 15))));
         g.finish();
         const one = codec.stream();
         let single = [];
         for (let i = 0; i < 8; i++) single = single.concat(Array.from(one.push(c.select(1, i))));
         one.finish();
         return {{whole, sliced, streamed, frames, rest, again, single, empty, guarded, errors}}",
        codec_js(&config)
    ));
    let whole = floats(&out["whole"]);
    let streamed = floats(&out["streamed"]);
    assert_eq!(streamed.len(), 20 * CODEC_HOP);
    let d = max_abs_diff(&whole, &streamed);
    assert!(d < common::tf32_tol(1e-5), "stream vs whole: {d}");
    let d = max_abs_diff(&whole, &floats(&out["sliced"]));
    assert!(d < common::tf32_tol(1e-5), "decode in slices vs one pass: {d}");
    assert_eq!(out["frames"].as_u64(), Some(20));
    assert_eq!(out["rest"].as_u64(), Some(0));
    let again = floats(&out["again"]);
    assert!(
        max_abs_diff(&again, &whole[..4 * CODEC_HOP]) < common::tf32_tol(1e-5),
        "a finished stream starts again"
    );
    assert_eq!(out["empty"].as_u64(), Some(0), "no frames, no samples");
    let errors = out["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[1].as_str().unwrap().contains("past its codebook"), "{errors:?}");
    assert!(
        max_abs_diff(&floats(&out["guarded"]), &whole) < common::tf32_tol(1e-5),
        "a failed push leaves the stream as it was"
    );
    let single = floats(&out["single"]);
    assert!(
        max_abs_diff(&single, &whole[..8 * CODEC_HOP]) < common::tf32_tol(1e-5),
        "frame by frame"
    );
}

#[test]
fn a_long_codec_stream_stays_one_pass() {
    let dir = TempDir::new("codec");
    let config = tiny_codec(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    // 240 frames, 40 windows of 6, pushed in uneven pieces; positions stay bounded in the stream, absolute in one pass
    let out = js.json(&format!(
        "{}
         const c = codes(240, 13);
         const whole = codec.decode(c, {{chunk_size: 240, slice: 0, tensor: true}});
         const s = codec.stream();
         const parts = [];
         let at = 0, k = 0;
         while (at < 240) {{ const n = Math.min([1, 4, 2, 9, 3][k++ % 5], 240 - at); parts.push(s.push(c.narrow(1, at, n))); at += n; }}
         s.finish();
         const streamed = ec.ml.cat(parts.map((p) => ec.ml.tensor(p)), 0);
         return {{diff: streamed.sub(whole).abs().max().item(), scale: whole.abs().max().item(), n: streamed.shape[0]}}",
        codec_js(&config)
    ));
    assert_eq!(out["n"].as_u64(), Some(240 * CODEC_HOP as u64));
    let d = out["diff"].as_f64().unwrap();
    assert!(
        d < common::tf32_tol(1e-4),
        "long stream vs one pass: {d} (scale {})",
        out["scale"]
    );
}

#[test]
fn the_codec_decodes_in_the_references_chunks() {
    let dir = TempDir::new("codec");
    let config = tiny_codec(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    // chunks of 8 frames with 3 of context: [0, 8), [8, 16) with 5..8 before it, [16, 20) with 13..16
    let out = js.json(&format!(
        "{}
         const c = codes(20, 8);
         const chunked = Array.from(codec.decode(c, {{chunk_size: 8, left_context: 3}}));
         const whole = Array.from(codec.decode(c, {{slice: 0}}));
         const second = Array.from(codec.decode(c.narrow(1, 5, 11))).slice(3 * codec.hop);
         const third = Array.from(codec.decode(c.narrow(1, 13, 7))).slice(3 * codec.hop);
         return {{chunked, whole, second, third}}",
        codec_js(&config)
    ));
    let chunked = floats(&out["chunked"]);
    let whole = floats(&out["whole"]);
    let h = CODEC_HOP;
    assert_eq!(chunked.len(), 20 * h);
    assert!(
        max_abs_diff(&chunked[..8 * h], &whole[..8 * h]) < common::tf32_tol(1e-6),
        "the first chunk is the whole decode's"
    );
    assert!(max_abs_diff(&chunked[8 * h..16 * h], &floats(&out["second"])) < common::tf32_tol(1e-6));
    assert!(max_abs_diff(&chunked[16 * h..], &floats(&out["third"])) < common::tf32_tol(1e-6));
}

#[test]
fn the_codec_leaves_no_tensors_behind() {
    let dir = TempDir::new("codec");
    let config = tiny_codec(&dir.0);
    let js = runtime(&dir.0, common::device(common::tiny_device()));
    let out = js.json(&format!(
        "{}
         const c = ec.ml.keep(ec.ml.scope(() => codes(30, 2)));
         const base = ec.ml.memory().tensors;
         const decodes = [];
         for (let i = 0; i < 3; i++) {{ codec.decode(c); decodes.push(ec.ml.memory().tensors); }}
         const s = codec.stream();
         const pushes = [];
         for (let i = 0; i < 12; i++) {{ ec.ml.scope(() => {{ s.push(c.narrow(1, i, 1)) }}); pushes.push(ec.ml.memory().tensors); }}
         s.finish();
         return {{base, decodes, pushes, after: ec.ml.memory().tensors}}",
        codec_js(&config)
    ));
    let base = out["base"].as_u64().unwrap() as usize;
    assert!(usizes(&out["decodes"]).iter().all(|&n| n == base), "decode: {out}");
    let pushes = usizes(&out["pushes"]);
    // the state grows over the first pushes (the attention window fills) and then holds
    assert!(pushes[6..].windows(2).all(|w| w[0] == w[1]), "pushes: {pushes:?}");
    assert_eq!(out["after"].as_u64().unwrap() as usize, base, "finish frees the state");
}

// ---- the real weights ----------------------------------------------------------------------------------------------

fn find_up(rel: &str) -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join(rel))
        .find(|p| p.exists())
}

fn test_device() -> Device {
    common::device(common::tiny_device())
}

/// A 16-bit mono WAV's samples and rate.
fn read_wav(path: &Path) -> (Vec<f32>, u32) {
    let bytes = std::fs::read(path).expect("the wav");
    assert_eq!(&bytes[..4], b"RIFF");
    let mut at = 12;
    let mut rate = 0;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        if id == b"fmt " {
            assert_eq!(u16::from_le_bytes([body[0], body[1]]), 1, "PCM");
            assert_eq!(u16::from_le_bytes([body[2], body[3]]), 1, "mono");
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes([body[14], body[15]]), 16, "16-bit");
        } else if id == b"data" {
            let (pairs, _) = body.as_chunks::<2>();
            let samples = pairs
                .iter()
                .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
                .collect();
            return (samples, rate);
        }
        at += 8 + len + (len & 1);
    }
    panic!("no data chunk");
}

fn relative(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

#[test]
#[ignore = "needs runtime/models/qwen3-asr-0.6b"]
fn the_encoder_matches_the_reference_on_the_real_weights() {
    let model = find_up("runtime/models/qwen3-asr-0.6b").expect("runtime/models/qwen3-asr-0.6b");
    let (pcm, rate) = read_wav(&Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio/fogg16k.wav"));
    assert_eq!(rate, 16000);
    let config = std::fs::read_to_string(model.join("config.json")).expect("config.json");
    let reference = fixture("encoder.json");
    let js = runtime(&model, test_device());
    let started = Instant::now();
    let out = js.call_json(
        "pcm",
        &format!(
            "const t0 = Date.now();
             const enc = ec.ml.require('lib/audio_encoder.js').load(ec.ml.load('model.safetensors', {{dtype: 'float32'}}), {config});
             const t1 = Date.now();
             const feats = enc.features(ec.ml.tensor(pcm));
             const runs = [];
             let out;
             for (let i = 0; i < 3; i++) {{
                 if (out) out.dispose();
                 const s = Date.now();
                 out = enc.encode(feats);
                 out.to_array();
                 runs.push(Date.now() - s);
             }}
             const probe = ec.ml.arange(out.shape[1]).float().add(1).mul(0.37).sin();
             return {{frames: feats.shape[1], shape: out.shape, mean: out.mean().item(), std: out.std().item(),
                      token_mean: Array.from(out.mean(1).to_array()), token_std: Array.from(out.std(1).to_array()),
                      token_probe: Array.from(out.matmul(probe).to_array()),
                      rows: {rows}.map((r) => Array.from(out.select(0, r).to_array())), load_ms: t1 - t0, runs}}",
            rows = reference["rows"]
        ),
        &[&pcm],
    );
    let seconds = pcm.len() as f64 / 16000.0;
    assert_eq!(out["frames"], reference["frames"]);
    assert_eq!(out["shape"], reference["shape"]);
    let (mean, mean_ref) = (out["mean"].as_f64().unwrap(), reference["mean"].as_f64().unwrap());
    let (std, std_ref) = (out["std"].as_f64().unwrap(), reference["std"].as_f64().unwrap());
    // TF32 on Burn's CUDA widens the bounds (ML-Burn-Engine BE3)
    let bound = common::tf32_tol(1e-3);
    // the mean is near zero beside the spread, so it is held to the spread, as the per-token checks are
    assert!(
        (mean - mean_ref).abs() < bound * std_ref,
        "mean {mean} against {mean_ref}"
    );
    assert!(relative(std, std_ref) < bound, "std {std} against {std_ref}");
    for key in ["token_mean", "token_std", "token_probe"] {
        let (a, b) = (floats(&out[key]), floats(&reference[key]));
        let scale = if key == "token_probe" { std_ref * 32.0 } else { std_ref };
        let d = max_abs_diff(&a, &b);
        assert!(
            d < bound * scale.max(b.iter().fold(0.0f64, |m, v| m.max(v.abs()))),
            "{key}: {d}"
        );
    }
    for (row, (a, b)) in out["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(reference["row_values"].as_array().unwrap())
        .enumerate()
    {
        let (a, b) = (floats(a), floats(b));
        let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        let cos = dot / (a.iter().map(|x| x * x).sum::<f64>().sqrt() * b.iter().map(|x| x * x).sum::<f64>().sqrt());
        assert!(cos > 0.999, "row {row}: cosine {cos}");
    }
    let best = usizes(&out["runs"]).into_iter().min().unwrap() as f64;
    eprintln!(
        "audio encoder on {:?}: load {} ms, encode {:.0} ms for {seconds:.2} s of audio ({:.0} ms per second), {:.1} s in all",
        test_device(),
        out["load_ms"],
        best,
        best / seconds,
        started.elapsed().as_secs_f64()
    );
    common::print_vulkan_fallbacks("audio encoder", common::tiny_device());
}

#[test]
#[ignore = "needs runtime/models/qwen3-tts-0.6b-customvoice"]
fn the_codec_matches_the_reference_on_the_real_weights() {
    let model = find_up("runtime/models/qwen3-tts-0.6b-customvoice/speech_tokenizer")
        .expect("runtime/models/qwen3-tts-0.6b-customvoice/speech_tokenizer");
    let config = std::fs::read_to_string(model.join("config.json")).expect("config.json");
    let reference = fixture("codec.json");
    let frames = reference["frames"].as_u64().unwrap() as usize;
    assert!(frames > 300, "the fixture must span more than one 300-frame chunk");
    // [[start, length], ...] as JSON for the script
    let windows: Vec<[usize; 2]> = reference["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            [
                w["start"].as_u64().unwrap() as usize,
                w["samples"].as_array().unwrap().len(),
            ]
        })
        .collect();
    let js = runtime(&model, test_device());
    // decode() as the reference (300-frame chunks); one pass (one chunk of all the frames); the stream frame by frame
    // and four frames a push. The comparisons are made here, so only summaries cross.
    let out = js.json(&format!(
        "const t0 = Date.now();
         const codec = ec.ml.require('lib/codec/qwen3_tts_tokenizer.js').load(ec.ml.load('model.safetensors', {{dtype: 'float32'}}), {config});
         const t1 = Date.now();
         const codes = ec.ml.tensor({codes}, {{dtype: 'int64'}});
         const frames = codes.shape[1];
         const runs = [];
         let pcm;
         for (let i = 0; i < 2; i++) {{ const s = Date.now(); pcm = codec.decode(codes); runs.push(Date.now() - s); }}
         const one = codec.decode(codes, {{chunk_size: frames}});
         const s = codec.stream();
         const pieces = [];
         const ts = Date.now();
         let worst = 0;
         for (let i = 0; i < frames; i++) {{
             const p0 = Date.now();
             pieces.push(ec.ml.scope(() => s.push(codes.narrow(1, i, 1))));
             worst = Math.max(worst, Date.now() - p0);
         }}
         s.finish();
         const stream_ms = Date.now() - ts;
         const s4 = codec.stream();
         const t4 = Date.now();
         for (let i = 0; i < frames; i += 4) ec.ml.scope(() => {{ s4.push(codes.narrow(1, i, Math.min(4, frames - i))) }});
         s4.finish();
         const stream4_ms = Date.now() - t4;
         return ec.ml.scope(() => {{
             const a = ec.ml.tensor(pcm), b = ec.ml.tensor(one);
             const st = ec.ml.cat(pieces.map((p) => ec.ml.tensor(p)), 0);
             const diff = (x, y, from, n) => x.narrow(0, from, n).sub(y.narrow(0, from, n)).abs().max().item();
             const chunk = 300 * codec.hop;
             return {{length: pcm.length, rms: a.square().mean().sqrt().item(),
                      envelope: Array.from(a.reshape(frames, codec.hop).square().mean(1).sqrt().to_array()),
                      windows: {windows:?}.map(([w0, n]) => Array.from(pcm.subarray(w0, w0 + n))),
                      stream_vs_one: diff(st, b, 0, pcm.length), stream_vs_decode_first: diff(st, a, 0, chunk),
                      stream_vs_decode_rest: diff(st, a, chunk, pcm.length - chunk),
                      load_ms: t1 - t0, runs, stream_ms, stream4_ms, worst}};
         }});",
        codes = reference["codes"]
    ));
    let length = reference["length"].as_u64().unwrap() as usize;
    assert_eq!(out["length"].as_u64().unwrap() as usize, length);
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for (w, mine) in reference["windows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(out["windows"].as_array().unwrap())
    {
        theirs.extend(floats(&w["samples"]));
        ours.extend(floats(mine));
    }
    let corr = correlation(&ours, &theirs);
    let rms = out["rms"].as_f64().unwrap();
    let rms_ref = reference["rms"].as_f64().unwrap();
    let env_corr = correlation(&floats(&out["envelope"]), &floats(&reference["envelope"]));
    let num = |k: &str| out[k].as_f64().unwrap();
    let seconds = length as f64 / 24000.0;
    let best = usizes(&out["runs"]).into_iter().min().unwrap() as f64 / 1000.0;
    let stream_s = num("stream_ms") / 1000.0;
    let stream4_s = num("stream4_ms") / 1000.0;
    eprintln!(
        "codec on {:?}, {frames} frames: load {} ms; decode {best:.2} s for {seconds:.2} s (real-time factor {:.3}); \
         streamed frame by frame {stream_s:.2} s (factor {:.3}, worst frame {} ms), four frames a push {stream4_s:.2} s \
         (factor {:.3}); correlation {corr:.5}, envelope {env_corr:.5}, RMS {rms:.5} vs {rms_ref:.5}; stream vs one \
         pass {:.2e}, vs decode() {:.2e} in its first chunk and {:.2e} after",
        test_device(),
        out["load_ms"],
        best / seconds,
        stream_s / seconds,
        out["worst"],
        stream4_s / seconds,
        num("stream_vs_one"),
        num("stream_vs_decode_first"),
        num("stream_vs_decode_rest"),
    );
    common::print_vulkan_fallbacks("codec", common::tiny_device());
    assert!(corr >= 0.99, "correlation {corr}");
    assert!(env_corr >= 0.99, "envelope correlation {env_corr}");
    assert!(relative(rms, rms_ref) < 0.01, "RMS {rms} vs {rms_ref}");
    assert!(num("stream_vs_one") < 1e-3, "stream vs one pass");
    assert!(
        num("stream_vs_decode_first") < 1e-3,
        "stream vs decode() in the first chunk"
    );
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa.sqrt() * bb.sqrt())
}
