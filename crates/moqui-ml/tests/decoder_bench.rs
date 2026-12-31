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

//! Timings of a decoder step on the CPU (plans/archive/Machine-Learning.md §2.1.3, "When a script is too slow"):
//! ignored, not checks. `cargo test -p moqui-ml --release --test decoder_bench -- --ignored --nocapture`.
//!
//! - `linear_timings`: a projection of a few rows by candle's matmul (as `nn.Linear` computed it) and by `ops::linear`'s
//!   row path, at Qwen3-0.6B's shapes, with the weight bytes read per second.
//! - `layer_step_timings`: one `DecoderLayer` step at those sizes over 8, 200 and 1000 cached positions, and how much of
//!   it is the seven projections.
//! - `attention_step_timings`: the attention of one query per head over a cache's view, and the cache's append.

use std::time::Instant;

use moqui_ml::candle_core::quantized::QMatMul;
use moqui_ml::candle_core::Module;
use moqui_ml::ops::{
    linear_many, rope_cos_sin, scaled_dot_product_attention, Activation, Causal, CosSinLayout, DecoderLayer, KVCache,
    Linear, RopeStyle, SdpaOptions, Step,
};
use moqui_ml::tensor::{DType, Device, Tensor};

/// Deterministic values in [-0.2, 0.2).
fn values(count: usize, seed: u64) -> Vec<f32> {
    (0..count as u64)
        .map(|i| ((((i + seed) * 2_654_435_761) & 0xffff_ffff) as f64 / 4_294_967_296.0 - 0.5) as f32 * 0.4)
        .collect()
}

fn tensor(shape: &[usize], seed: u64) -> Tensor {
    Tensor::from_vec(values(shape.iter().product(), seed), shape, &Device::Cpu).expect("tensor")
}

/// Microseconds per call of `f`, after one call to warm up.
fn micros(n: usize, f: &mut dyn FnMut()) -> f64 {
    f();
    let started = Instant::now();
    for _ in 0..n {
        f();
    }
    started.elapsed().as_secs_f64() / n as f64 * 1e6
}

#[test]
#[ignore = "timing: cargo test -p moqui-ml --release --test decoder_bench -- --ignored --nocapture"]
fn linear_timings() {
    let threads = moqui_ml::session::pool::init_compute_pool(0);
    println!(
        "compute pool {threads} threads; candle's matmul splits its work {} ways",
        moqui_ml::candle_core::utils::get_num_threads()
    );
    // Qwen3-0.6B's projections, then the speech codec's transformer's (hidden 512)
    for (inner, out) in [
        (1024usize, 2048usize),
        (1024, 1024),
        (2048, 1024),
        (1024, 3072),
        (3072, 1024),
        (512, 1024),
        (1024, 512),
    ] {
        let w = tensor(&[out, inner], 7);
        // candle's own matmul, as nn.Linear computed it before the row path (the bench of candle itself)
        let q = QMatMul::Tensor(w.as_candle().expect("candle").clone());
        let layer = Linear::dense(w, None);
        let gb = (out * inner * 4) as f64 / 1e3;
        for rows in [1usize, 2, 4] {
            let x = tensor(&[1, rows, inner], 3);
            let xc = x.as_candle().expect("candle");
            let candle = micros(50, &mut || {
                q.forward(xc).expect("candle");
            });
            let ours = micros(50, &mut || {
                layer.forward(&x).expect("rows");
            });
            println!(
                "  [{rows}x{inner}]x[{inner}x{out}]: candle {candle:7.1} us ({:5.1} GB/s), rows {ours:7.1} us \
                 ({:5.1} GB/s)",
                gb / candle,
                gb / ours
            );
        }
    }
}

/// A layer at Qwen3-0.6B's sizes (the TTS talker's and code predictor's).
fn qwen3_layer() -> DecoderLayer {
    let (hidden, heads, kv, d, inter) = (1024usize, 16usize, 8usize, 128usize, 3072usize);
    let mut seed = 0;
    let mut lin = |out: usize, inp: usize| {
        seed += 1;
        Linear::dense(tensor(&[out, inp], seed), None)
    };
    let norm = |n: usize| Some(Tensor::ones(n, DType::F32, &Device::Cpu).expect("ones"));
    DecoderLayer {
        heads,
        kv_heads: kv,
        head_dim: d,
        gated: false,
        eps: 1e-6,
        act: Activation::Silu,
        input_norm: norm(hidden),
        q: lin(heads * d, hidden),
        k: lin(kv * d, hidden),
        v: lin(kv * d, hidden),
        o: lin(hidden, heads * d),
        q_norm: norm(d),
        k_norm: norm(d),
        post_norm: norm(hidden),
        gate: lin(inter, hidden),
        up: lin(inter, hidden),
        down: lin(hidden, inter),
    }
}

#[test]
#[ignore = "timing: cargo test -p moqui-ml --release --test decoder_bench -- --ignored --nocapture"]
fn layer_step_timings() {
    moqui_ml::session::pool::init_compute_pool(0);
    let layer = qwen3_layer();
    let weight_bytes = 4.0 * 1024.0 * (2048.0 * 2.0 + 1024.0 * 2.0 + 3.0 * 3072.0);
    let n = 100;
    for past in [8usize, 200, 1000] {
        let mut cache = KVCache::new(2, past + n + 8);
        let positions: Vec<u32> = (0..past as u32).collect();
        let (cos, sin) = rope_cos_sin(&positions, 128, 1e6, DType::F32, &Device::Cpu).expect("angles");
        let step = Step {
            cos: &cos,
            sin: &sin,
            layout: CosSinLayout::Pairs,
            style: RopeStyle::Half,
            attn_mask: None,
            chunk: 512,
        };
        layer
            .forward(&tensor(&[1, past, 1024], 99), Some(&mut cache), &step)
            .expect("prefill");
        let x = tensor(&[1, 1, 1024], 5);
        let (cos, sin) = rope_cos_sin(&[past as u32], 128, 1e6, DType::F32, &Device::Cpu).expect("angles");
        let step = Step {
            cos: &cos,
            sin: &sin,
            ..step
        };
        let whole = micros(n, &mut || {
            layer.forward(&x, Some(&mut cache), &step).expect("step");
        });
        let (o_in, down_in) = (tensor(&[1, 1, 2048], 1), tensor(&[1, 1, 3072], 2));
        let projections = micros(n, &mut || {
            linear_many(&x, &[&layer.q, &layer.k, &layer.v]).expect("qkv");
            layer.o.forward(&o_in).expect("o");
            linear_many(&x, &[&layer.gate, &layer.up]).expect("gate, up");
            layer.down.forward(&down_in).expect("down");
        });
        println!(
            "  one step over {past} cached: {whole:7.1} us ({:5.1} GB/s of weights), the projections {projections:7.1} \
             us ({:.0}%), the rest {:6.1} us",
            weight_bytes / (whole * 1e3),
            projections / whole * 100.0,
            whole - projections
        );
    }
}

#[test]
#[ignore = "timing: cargo test -p moqui-ml --release --test decoder_bench -- --ignored --nocapture"]
fn attention_step_timings() {
    moqui_ml::session::pool::init_compute_pool(0);
    let n = 200;
    for past in [8usize, 200, 1000] {
        let q = tensor(&[1, 16, 1, 128], 1);
        let buffer = tensor(&[1, 8, 2 * past, 128], 2);
        let k = buffer.narrow(2, 0, past).expect("view");
        let opts = SdpaOptions {
            attn_mask: None,
            causal: Causal::BottomRight,
            scale: None,
            half: false,
        };
        let attention = micros(n, &mut || {
            scaled_dot_product_attention(&q, &k, &k, &opts).expect("attention");
        });
        let mut cache = KVCache::new(2, past + n + 8);
        let kv = tensor(&[1, 8, past, 128], 2);
        cache.append(&kv, &kv).expect("append");
        let one = tensor(&[1, 8, 1, 128], 3);
        let append = micros(n, &mut || {
            cache.append(&one, &one).expect("append");
        });
        println!("  attention over {past} cached: {attention:7.1} us; the cache's append {append:5.1} us");
    }
}
