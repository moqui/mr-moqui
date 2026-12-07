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

//! The Burn spike (plans/Machine-Learning.md, "Burn spike"): Qwen3-Embedding-0.6B's transformer over one batch, on
//! candle as moqui-ml runs it (its fused `DecoderLayer`, as `qwen3_embed.js` calls it) or on Burn 0.22 (the same
//! layer from Burn's tensor ops and its fused attention), timed, with the pooled vectors (the final norm at each row's
//! last token) written out and compared against a reference run.
//!
//! ```text
//! spike <candle|burn> <device> [--dtype f32|bf16] [--batch 5] [--tokens 253] [--runs 5] [--out file] [--ref file]
//! ```
//!
//! Devices: candle `cpu` or `cuda`; Burn `flex`, `cpu` (CubeCL's, LLVM), `cuda`, `vulkan` or `vulkan:<n>` (the n-th
//! discrete GPU), each needing its cargo feature. `MOQUI_SPIKE_MODEL` is the model's directory (default this
//! checkout's runtime/models/qwen3-embedding-0.6b).

mod dynamic;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

struct Args {
    framework: String,
    device: String,
    dtype: String,
    batch: usize,
    tokens: usize,
    runs: usize,
    out: Option<PathBuf>,
    reference: Option<PathBuf>,
}

fn args() -> Args {
    let mut it = std::env::args().skip(1);
    let framework = it.next().expect("candle or burn");
    let device = it.next().expect("a device");
    let mut a = Args {
        framework,
        device,
        dtype: "f32".into(),
        batch: 5,
        tokens: 253,
        runs: 5,
        out: None,
        reference: None,
    };
    while let Some(flag) = it.next() {
        let value = it.next().expect("a value");
        match flag.as_str() {
            "--dtype" => a.dtype = value,
            "--batch" => a.batch = value.parse().expect("batch"),
            "--tokens" => a.tokens = value.parse().expect("tokens"),
            "--runs" => a.runs = value.parse().expect("runs"),
            "--out" => a.out = Some(value.into()),
            "--ref" => a.reference = Some(value.into()),
            other => panic!("unknown flag {other}"),
        }
    }
    a
}

/// The model's sizes from its config.json.
#[derive(Clone, Copy)]
struct Config {
    hidden: usize,
    layers: usize,
    heads: usize,
    kv_heads: usize,
    head_dim: usize,
    eps: f64,
    theta: f64,
}

fn model_dir() -> PathBuf {
    std::env::var("MOQUI_SPIKE_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/models/qwen3-embedding-0.6b"))
}

fn config() -> Config {
    let text = std::fs::read_to_string(model_dir().join("config.json")).expect("config.json");
    let json: serde_json::Value = serde_json::from_str(&text).expect("json");
    let n = |k: &str| json[k].as_u64().expect(k) as usize;
    Config {
        hidden: n("hidden_size"),
        layers: n("num_hidden_layers"),
        heads: n("num_attention_heads"),
        kv_heads: n("num_key_value_heads"),
        head_dim: n("head_dim"),
        eps: json["rms_norm_eps"].as_f64().expect("eps"),
        theta: json["rope_theta"].as_f64().expect("theta"),
    }
}

/// Deterministic token ids, the same for every run: `batch` rows of `tokens`.
fn ids(batch: usize, tokens: usize) -> Vec<u32> {
    (0..batch * tokens)
        .map(|i| ((i as u64 * 7_919 + 13) % 150_000) as u32 + 100)
        .collect()
}

/// The rotary angles' cos and sin, `(tokens, head_dim / 2)`, as moqui-ml's rope_cos_sin makes them.
fn cos_sin(c: &Config, tokens: usize) -> (Vec<f32>, Vec<f32>) {
    let half = c.head_dim / 2;
    let inv: Vec<f32> = (0..half)
        .map(|i| (1.0 / c.theta.powf((2 * i) as f64 / c.head_dim as f64)) as f32)
        .collect();
    let (mut cos, mut sin) = (Vec::new(), Vec::new());
    for p in 0..tokens {
        for &f in &inv {
            let angle = p as f32 * f;
            cos.push(angle.cos());
            sin.push(angle.sin());
        }
    }
    (cos, sin)
}

/// What one framework's run gives: the time to load, each forward's time, and the pooled vectors `(batch, hidden)`.
struct Outcome {
    load_ms: f64,
    first_ms: f64,
    runs_ms: Vec<f64>,
    pooled: Vec<f32>,
}

// ---------- candle, as moqui-ml runs the embedder ----------

mod candle {
    use super::{cos_sin, ids, model_dir, Args, Config, Outcome};
    use moqui_ml::tensor::{DType, Device, Tensor, D};
    use moqui_ml::ops::{rms_norm, Activation, CosSinLayout, DecoderLayer, Linear, RopeStyle, Step};
    use std::time::Instant;

    pub fn run(a: &Args, c: Config) -> Outcome {
        let device = match a.device.as_str() {
            "cpu" => Device::Cpu,
            "cuda" => moqui_ml::device::device(moqui_ml::device::DeviceKind::Cuda(0)).expect("cuda"),
            other => panic!("candle device {other}: cpu or cuda"),
        };
        let dtype = if a.dtype == "bf16" { DType::BF16 } else { DType::F32 };
        let started = Instant::now();
        let raw = moqui_ml::candle_core::safetensors::load(model_dir().join("model.safetensors"), device.as_candle())
            .expect("load");
        let w: std::collections::HashMap<String, Tensor> = raw
            .into_iter()
            .map(|(k, t)| (k, Tensor::from_candle(t).to_dtype(dtype).expect("dtype")))
            .collect();
        let get = |k: &str| w.get(k).unwrap_or_else(|| panic!("{k}")).clone();
        let layers: Vec<DecoderLayer> = (0..c.layers)
            .map(|i| {
                let p = format!("layers.{i}.");
                let lin = |n: &str| Linear::dense(get(&format!("{p}{n}.weight")), None);
                DecoderLayer {
                    heads: c.heads,
                    kv_heads: c.kv_heads,
                    head_dim: c.head_dim,
                    eps: c.eps,
                    act: Activation::Silu,
                    input_norm: Some(get(&format!("{p}input_layernorm.weight"))),
                    q: lin("self_attn.q_proj"),
                    k: lin("self_attn.k_proj"),
                    v: lin("self_attn.v_proj"),
                    o: lin("self_attn.o_proj"),
                    q_norm: Some(get(&format!("{p}self_attn.q_norm.weight"))),
                    k_norm: Some(get(&format!("{p}self_attn.k_norm.weight"))),
                    post_norm: Some(get(&format!("{p}post_attention_layernorm.weight"))),
                    gate: lin("mlp.gate_proj"),
                    up: lin("mlp.up_proj"),
                    down: lin("mlp.down_proj"),
                }
            })
            .collect();
        let embed = get("embed_tokens.weight");
        let norm = get("norm.weight");
        device.synchronize().expect("sync");
        let load_ms = started.elapsed().as_secs_f64() * 1e3;
        let (cos, sin) = cos_sin(&c, a.tokens);
        let half = c.head_dim / 2;
        let cos = Tensor::from_vec(cos, (a.tokens, half), &device)
            .and_then(|t| t.to_dtype(dtype))
            .expect("cos");
        let sin = Tensor::from_vec(sin, (a.tokens, half), &device)
            .and_then(|t| t.to_dtype(dtype))
            .expect("sin");
        let ids = Tensor::from_vec(ids(a.batch, a.tokens), (a.batch * a.tokens,), &device).expect("ids");
        let forward = || -> Vec<f32> {
            let mut h = embed
                .index_select(&ids, 0)
                .and_then(|t| t.reshape((a.batch, a.tokens, c.hidden)))
                .expect("embed");
            let step = Step {
                cos: &cos,
                sin: &sin,
                layout: CosSinLayout::Pairs,
                style: RopeStyle::Half,
                attn_mask: None,
                chunk: 512,
            };
            for layer in &layers {
                h = layer.forward(&h, None, &step).expect("layer");
            }
            let last = h.narrow(1, a.tokens - 1, 1).and_then(|t| t.squeeze(1)).expect("last");
            let pooled = rms_norm(&last, Some(&norm), c.eps).expect("norm");
            let _ = D::Minus1;
            pooled
                .to_dtype(DType::F32)
                .and_then(|t| t.flatten_all())
                .and_then(|t| t.to_vec1())
                .expect("vec")
        };
        let t0 = Instant::now();
        let mut pooled = forward();
        let first_ms = t0.elapsed().as_secs_f64() * 1e3;
        let mut runs_ms = Vec::new();
        for _ in 0..a.runs {
            let t = Instant::now();
            pooled = forward();
            runs_ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        Outcome {
            load_ms,
            first_ms,
            runs_ms,
            pooled,
        }
    }
}

// ---------- Burn ----------

mod burn_side {
    use super::{cos_sin, ids, model_dir, Args, Config, Outcome};
    use burn::tensor::activation::silu;
    use burn::tensor::module::{attention, embedding, linear};
    use burn::tensor::ops::AttentionModuleOptions;
    use burn::tensor::{Device, FloatDType, Int, Tensor, TensorData};
    use std::time::Instant;

    struct Layer {
        input_norm: Tensor<1>,
        q: Tensor<2>,
        k: Tensor<2>,
        v: Tensor<2>,
        o: Tensor<2>,
        q_norm: Tensor<1>,
        k_norm: Tensor<1>,
        post_norm: Tensor<1>,
        gate: Tensor<2>,
        up: Tensor<2>,
        down: Tensor<2>,
    }

    fn device_of(name: &str) -> Device {
        match name {
            #[cfg(feature = "flex")]
            "flex" => Device::flex(),
            #[cfg(feature = "burn-cpu")]
            "cpu" => Device::cpu(),
            #[cfg(feature = "burn-cuda")]
            "cuda" => Device::cuda(0),
            #[cfg(feature = "vulkan")]
            "vulkan-integrated" => Device::vulkan(burn::tensor::DeviceKind::IntegratedGpu(0)),
            #[cfg(feature = "vulkan")]
            v if v.starts_with("vulkan") => {
                let n = v.strip_prefix("vulkan:").map_or(0, |n| n.parse().expect("index"));
                Device::vulkan(burn::tensor::DeviceKind::DiscreteGpu(n))
            }

            other => panic!("burn device {other}: not built (flex, cpu, cuda, vulkan[:n] by feature)"),
        }
    }

    /// `x * rsqrt(mean(x^2) + eps) * w` over the last dim.
    fn rms<const D: usize>(x: Tensor<D>, w: &Tensor<1>, eps: f64) -> Tensor<D> {
        let var = x.clone().square().mean_dim(D - 1);
        let scaled = x * (var + eps).sqrt().recip();
        scaled * w.clone().unsqueeze::<D>()
    }

    /// Rotates `x (b, h, t, d)` by `cos`, `sin` `(1, 1, t, d/2)`: Hugging Face's rotate_half.
    fn rope(x: Tensor<4>, cos: &Tensor<4>, sin: &Tensor<4>) -> Tensor<4> {
        let d = x.dims()[3];
        let x1 = x.clone().narrow(3, 0, d / 2);
        let x2 = x.narrow(3, d / 2, d / 2);
        Tensor::cat(
            vec![
                x1.clone() * cos.clone() - x2.clone() * sin.clone(),
                x2 * cos.clone() + x1 * sin.clone(),
            ],
            3,
        )
    }

    /// `(b, kv, t, d)` repeated to `(b, kv * rep, t, d)`, each kv head `rep` times in a row (grouped-query attention).
    fn repeat_kv(x: Tensor<4>, rep: usize) -> Tensor<4> {
        if rep == 1 {
            return x;
        }
        let [b, kv, t, d] = x.dims();
        x.unsqueeze_dim::<5>(2)
            .expand([b, kv, rep, t, d])
            .reshape([b, kv * rep, t, d])
    }

    pub fn check_dynamic(device: &str) {
        crate::dynamic::run(&device_of(device));
    }

    pub fn run(a: &Args, c: Config) -> Outcome {
        let mut device = device_of(&a.device);
        let dtype = match a.dtype.as_str() {
            "bf16" => FloatDType::BF16,
            "f16" => FloatDType::F16,
            _ => FloatDType::F32,
        };
        eprintln!(
            "burn: {} supports bf16 {}, f16 {}",
            a.device,
            device.supports_dtype(FloatDType::BF16),
            device.supports_dtype(FloatDType::F16)
        );
        // a reduced precision is the device's default float type, set before any tensor is made
        if dtype != FloatDType::F32 {
            device.configure(dtype).expect("the device takes the dtype");
        }
        let started = Instant::now();
        let bytes = std::fs::read(model_dir().join("model.safetensors")).expect("read");
        let st = safetensors::SafeTensors::deserialize(&bytes).expect("safetensors");
        // a checkpoint tensor as f32 values on the device, cast to the run's dtype
        let load = |name: &str| -> (Vec<usize>, TensorData) {
            let view = st.tensor(name).unwrap_or_else(|_| panic!("{name}"));
            assert_eq!(view.dtype(), safetensors::Dtype::BF16, "{name}");
            let values: Vec<half::bf16> = view
                .data()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| half::bf16::from_le_bytes([b[0], b[1]]))
                .collect();
            let shape = view.shape().to_vec();
            (shape.clone(), TensorData::new(values, shape))
        };
        let t1 = |name: &str| -> Tensor<1> { Tensor::<1>::from_data(load(name).1, &device).cast(dtype) };
        let t2 = |name: &str| -> Tensor<2> { Tensor::<2>::from_data(load(name).1, &device).cast(dtype) };
        // Burn's linear takes (in, out): the checkpoint's (out, in) transposed once, made contiguous by a copy
        let lin = |name: &str| -> Tensor<2> {
            let (shape, data) = load(name);
            let t = Tensor::<2>::from_data(data, &device).cast(dtype).transpose();
            let values = t.into_data();
            Tensor::<2>::from_data(values, &device).reshape([shape[1], shape[0]])
        };
        let layers: Vec<Layer> = (0..c.layers)
            .map(|i| {
                let p = format!("layers.{i}.");
                Layer {
                    input_norm: t1(&format!("{p}input_layernorm.weight")),
                    q: lin(&format!("{p}self_attn.q_proj.weight")),
                    k: lin(&format!("{p}self_attn.k_proj.weight")),
                    v: lin(&format!("{p}self_attn.v_proj.weight")),
                    o: lin(&format!("{p}self_attn.o_proj.weight")),
                    q_norm: t1(&format!("{p}self_attn.q_norm.weight")),
                    k_norm: t1(&format!("{p}self_attn.k_norm.weight")),
                    post_norm: t1(&format!("{p}post_attention_layernorm.weight")),
                    gate: lin(&format!("{p}mlp.gate_proj.weight")),
                    up: lin(&format!("{p}mlp.up_proj.weight")),
                    down: lin(&format!("{p}mlp.down_proj.weight")),
                }
            })
            .collect();
        let embed = t2("embed_tokens.weight");
        let norm = t1("norm.weight");
        eprintln!(
            "burn: weights {:?}, a projection {:?}",
            embed.dtype(),
            layers[0].q.dtype()
        );
        drop(st);
        drop(bytes);
        device.sync().expect("sync");
        let load_ms = started.elapsed().as_secs_f64() * 1e3;
        let (b, t, h, kv, d) = (a.batch, a.tokens, c.heads, c.kv_heads, c.head_dim);
        let (cos, sin) = cos_sin(&c, t);
        let angles = |v: Vec<f32>| -> Tensor<4> {
            Tensor::<4>::from_data(TensorData::new(v, [1, 1, t, d / 2]), &device).cast(dtype)
        };
        let (cos, sin) = (angles(cos), angles(sin));
        let ids_data: Vec<i64> = ids(b, t).into_iter().map(i64::from).collect();
        let ids = Tensor::<2, Int>::from_data(TensorData::new(ids_data, [b, t]), &device);
        let options = AttentionModuleOptions {
            scale: None,
            softcap: None,
            is_causal: true,
        };
        let forward = || -> Vec<f32> {
            let mut x: Tensor<3> = embedding(embed.clone(), ids.clone());
            for l in &layers {
                let y = rms(x.clone(), &l.input_norm, c.eps);
                let q = rms(
                    linear(y.clone(), l.q.clone(), None).reshape([b, t, h, d]),
                    &l.q_norm,
                    c.eps,
                );
                let k = rms(
                    linear(y.clone(), l.k.clone(), None).reshape([b, t, kv, d]),
                    &l.k_norm,
                    c.eps,
                );
                let v = linear(y, l.v.clone(), None).reshape([b, t, kv, d]).swap_dims(1, 2);
                let q = rope(q.swap_dims(1, 2), &cos, &sin);
                let k = rope(k.swap_dims(1, 2), &cos, &sin);
                let o = attention(q, repeat_kv(k, h / kv), repeat_kv(v, h / kv), None, None, options);
                let a2 = x + linear(o.swap_dims(1, 2).reshape([b, t, h * d]), l.o.clone(), None);
                let y = rms(a2.clone(), &l.post_norm, c.eps);
                let mlp = silu(linear(y.clone(), l.gate.clone(), None)) * linear(y, l.up.clone(), None);
                x = a2 + linear(mlp, l.down.clone(), None);
            }
            let last: Tensor<2> = x.narrow(1, t - 1, 1).reshape([b, c.hidden]);
            let pooled = rms(last, &norm, c.eps).cast(FloatDType::F32);
            pooled.into_data().try_to_vec::<f32>().expect("f32")
        };
        let t0 = Instant::now();
        let mut pooled = forward();
        let first_ms = t0.elapsed().as_secs_f64() * 1e3;
        let mut runs_ms = Vec::new();
        for _ in 0..a.runs {
            let start = Instant::now();
            pooled = forward();
            runs_ms.push(start.elapsed().as_secs_f64() * 1e3);
        }
        Outcome {
            load_ms,
            first_ms,
            runs_ms,
            pooled,
        }
    }
}

/// Per row, the cosine of the two pooled vectors, and the largest absolute difference over all.
fn compare(got: &[f32], want: &[f32], hidden: usize) -> (f64, f64) {
    let mut worst_cos = 1.0f64;
    let mut max_abs = 0.0f64;
    for (g, w) in got.chunks(hidden).zip(want.chunks(hidden)) {
        let dot: f64 = g.iter().zip(w).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
        let ng: f64 = g.iter().map(|a| f64::from(*a).powi(2)).sum::<f64>().sqrt();
        let nw: f64 = w.iter().map(|a| f64::from(*a).powi(2)).sum::<f64>().sqrt();
        worst_cos = worst_cos.min(dot / (ng * nw));
        for (a, b) in g.iter().zip(w) {
            max_abs = max_abs.max((f64::from(*a) - f64::from(*b)).abs());
        }
    }
    (worst_cos, max_abs)
}

fn main() {
    // `spike dyn <device>`: the run-time rank check (src/dynamic.rs)
    let raw: Vec<String> = std::env::args().collect();
    if raw.get(1).map(String::as_str) == Some("dyn") {
        burn_side::check_dynamic(raw.get(2).map_or("flex", String::as_str));
        return;
    }
    let a = args();
    let c = config();
    moqui_ml::session::pool::init_compute_pool(0);
    let outcome = match a.framework.as_str() {
        "candle" => candle::run(&a, c),
        "burn" => burn_side::run(&a, c),
        other => panic!("framework {other}: candle or burn"),
    };
    let mut sorted = outcome.runs_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN);
    let tokens = (a.batch * a.tokens) as f64;
    let mut line: HashMap<&str, serde_json::Value> = HashMap::new();
    line.insert("framework", a.framework.clone().into());
    line.insert("device", a.device.clone().into());
    line.insert("dtype", a.dtype.clone().into());
    line.insert("batch", a.batch.into());
    line.insert("tokens", a.tokens.into());
    line.insert("load_ms", (outcome.load_ms.round()).into());
    line.insert("first_ms", (outcome.first_ms.round()).into());
    line.insert("median_ms", (median.round()).into());
    line.insert("min_ms", (sorted.first().copied().unwrap_or(f64::NAN).round()).into());
    line.insert("tokens_per_s", ((tokens / (median / 1e3)).round()).into());
    if let Some(path) = &a.reference {
        let bytes = std::fs::read(path).expect("ref");
        let want: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let (cos, max_abs) = compare(&outcome.pooled, &want, c.hidden);
        line.insert("worst_row_cosine", format!("{cos:.8}").into());
        line.insert("max_abs_diff", format!("{max_abs:.5}").into());
    }
    if let Some(path) = &a.out {
        let bytes: Vec<u8> = outcome.pooled.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, bytes).expect("out");
    }
    let _ = Instant::now();
    println!("SPIKE {}", serde_json::to_string(&line).expect("json"));
}
