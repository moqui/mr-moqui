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

//! The fused layer against the same layer made of separate operations on candle's general paths (gemm, attention by
//! batched matmul), on tiny random weights: a left-padded prefill in chunks and decode steps over the cache, with and
//! without per-head norms, grouped-query heads and biases.

use crate::tensor::{DType, Device, Tensor};

use super::*;
use crate::ops::attention::general_path;
use crate::ops::{randn, rope_cos_sin, Sampler};
use crate::testdata::{assert_close, on_test_device, test_device};

fn random(shape: &[usize], seed: u64, scale: f64) -> Tensor {
    (randn(shape, &mut Sampler::new(seed), DType::F32, &Device::Cpu).unwrap() * scale).unwrap()
}

/// A layer of `heads`/`kv` heads of `d`, hidden 16, intermediate 24.
fn layer(heads: usize, kv: usize, d: usize, qk_norm: bool, bias: bool, act: Activation) -> DecoderLayer {
    let hidden = 16;
    let inter = 24;
    let mut seed = 100;
    let mut next = || {
        seed += 1;
        seed
    };
    let mut lin = |out: usize, inp: usize, with_bias: bool| {
        let w = random(&[out, inp], next(), 0.25);
        let b = with_bias.then(|| random(&[out], next(), 0.1));
        Linear::dense(w, b)
    };
    let q = lin(heads * d, hidden, bias);
    let k = lin(kv * d, hidden, bias);
    let v = lin(kv * d, hidden, bias);
    let o = lin(hidden, heads * d, false);
    let gate = lin(inter, hidden, false);
    let up = lin(inter, hidden, false);
    let down = lin(hidden, inter, false);
    let norm = |n: usize, s: u64| Some((random(&[n], s, 0.1) + 1.0).unwrap());
    DecoderLayer {
        heads,
        kv_heads: kv,
        head_dim: d,
        eps: 1e-6,
        act,
        input_norm: norm(hidden, 1),
        q,
        k,
        v,
        o,
        q_norm: if qk_norm { norm(d, 2) } else { None },
        k_norm: if qk_norm { norm(d, 3) } else { None },
        post_norm: norm(hidden, 4),
        gate,
        up,
        down,
    }
}

/// `x @ w.T + b` by candle's matmul.
fn lin(x: &Tensor, l: &Linear) -> Tensor {
    let w = l.dense_weight().unwrap();
    let (b, t, i) = x.dims3().unwrap();
    let y = x
        .reshape((b * t, i))
        .unwrap()
        .matmul(&w.t().unwrap())
        .unwrap()
        .reshape((b, t, w.dims()[0]))
        .unwrap();
    match &l.bias {
        Some(bias) => y.broadcast_add(bias).unwrap(),
        None => y,
    }
}

/// The layer as separate operations, as lib/transformer.js wires it.
fn reference(l: &DecoderLayer, h: &Tensor, cache: Option<&mut KVCache>, step: &Step) -> Tensor {
    let (b, t, _) = h.dims3().unwrap();
    let (heads, kv, d) = (l.heads, l.kv_heads, l.head_dim);
    let x = rms_norm(h, l.input_norm.as_ref(), l.eps).unwrap();
    let mut q = lin(&x, &l.q).reshape((b, t, heads, d)).unwrap();
    let mut k = lin(&x, &l.k).reshape((b, t, kv, d)).unwrap();
    let v = lin(&x, &l.v).reshape((b, t, kv, d)).unwrap();
    if l.q_norm.is_some() {
        q = rms_norm(&q, l.q_norm.as_ref(), l.eps).unwrap();
        k = rms_norm(&k, l.k_norm.as_ref(), l.eps).unwrap();
    }
    let q = rope(&q.transpose(1, 2).unwrap(), step.cos, step.sin, step.style, step.layout).unwrap();
    let k = rope(&k.transpose(1, 2).unwrap(), step.cos, step.sin, step.style, step.layout).unwrap();
    let v = v.transpose(1, 2).unwrap();
    let (past, k, v) = match cache {
        Some(c) => {
            let past = c.len();
            let (k, v) = c.append(&k, &v).unwrap();
            (past, k, v)
        }
        None => (0, k, v),
    };
    let chunk = if step.chunk == 0 { t } else { step.chunk };
    let mut parts = Vec::new();
    for c in (0..t).step_by(chunk) {
        let n = chunk.min(t - c);
        let opts = SdpaOptions {
            attn_mask: step.attn_mask,
            causal: Causal::Offset((past + c) as isize),
            scale: None,
        };
        parts.push(general_path(&q.narrow(2, c, n).unwrap(), &k, &v, &opts).unwrap());
    }
    let o = Tensor::cat(&parts, 2).unwrap();
    let o = o.transpose(1, 2).unwrap().reshape((b, t, heads * d)).unwrap();
    let a = (h + lin(&o, &l.o)).unwrap();
    let y = rms_norm(&a, l.post_norm.as_ref(), l.eps).unwrap();
    let g = l.act.apply(&lin(&y, &l.gate)).unwrap();
    (a + lin(&(g * lin(&y, &l.up)).unwrap(), &l.down)).unwrap()
}

/// The rotary cos and sin of each row's positions, `(b, t, d/2)`.
fn angles(positions: &[Vec<u32>], d: usize) -> (Tensor, Tensor) {
    let mut cos = Vec::new();
    let mut sin = Vec::new();
    for row in positions {
        let (c, s) = rope_cos_sin(row, d, 10000.0, DType::F32, &Device::Cpu).unwrap();
        cos.push(c);
        sin.push(s);
    }
    (Tensor::stack(&cos, 0).unwrap(), Tensor::stack(&sin, 0).unwrap())
}

/// A left-padded prefill of 5 positions (the second row has 2 of padding) in chunks of 2, then decode steps of 1, 2 and
/// 1 positions over a cache, on `device`: each call's output by `call(h, cache, step)`.
fn steps(device: &Device, d: usize, mut call: impl FnMut(&Tensor, &mut KVCache, &Step) -> Tensor) -> Vec<Tensor> {
    let b = 2;
    let mut mask_rows = [vec![1u32; 5], vec![0, 0, 1, 1, 1]];
    let mut cache = KVCache::new(2, 16);
    let mut seed = 500;
    let mut outs = Vec::new();
    for (i, t) in [5usize, 1, 2, 1].into_iter().enumerate() {
        if i > 0 {
            for row in mask_rows.iter_mut() {
                row.extend(std::iter::repeat_n(1, t));
            }
        }
        let width = mask_rows[0].len();
        // each row counts its positions from its first token
        let positions: Vec<Vec<u32>> = mask_rows
            .iter()
            .map(|row| {
                let mut n = 0u32;
                let all: Vec<u32> = row
                    .iter()
                    .map(|&m| {
                        n += m;
                        n.saturating_sub(1)
                    })
                    .collect();
                all[width - t..].to_vec()
            })
            .collect();
        let (cos, sin) = angles(&positions, d);
        let flat: Vec<u32> = mask_rows.concat();
        let mask = Tensor::from_vec(flat, (b, 1, 1, width), &Device::Cpu).unwrap();
        seed += 1;
        let h = random(&[b, t, 16], seed, 1.0);
        let on = |x: &Tensor| x.to_any_device(device).unwrap();
        let (cos, sin, mask, h) = (on(&cos), on(&sin), on(&mask), on(&h));
        let step = Step {
            cos: &cos,
            sin: &sin,
            layout: CosSinLayout::Pairs,
            style: RopeStyle::Half,
            attn_mask: Some(&mask),
            chunk: 2,
        };
        let out = call(&h, &mut cache, &step);
        assert_eq!(out.dims(), &[b, t, 16]);
        outs.push(out.to_any_device(&Device::Cpu).unwrap());
    }
    assert_eq!(cache.len(), 9);
    outs
}

/// The fused layer on the test device against the reference on candle's CPU over [`steps`], each with a cache of its
/// own.
fn prefill_and_steps(l: &DecoderLayer, what: &str) {
    let device = test_device();
    let here = moved(l, &device);
    let got = steps(&device, l.head_dim, |h, cache, step| {
        here.forward(h, Some(cache), step).unwrap()
    });
    let want = steps(&Device::Cpu, l.head_dim, |h, cache, step| {
        reference(l, h, Some(cache), step)
    });
    // the steps' results are read back to candle's CPU: widened for the device they were computed on
    let (atol, rtol) = crate::testdata::tf32_tolerance(1e-4, 1e-4, &device);
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_close(g, w, atol as f32, rtol as f32, &format!("{what}: call {i}"));
    }
}

#[test]
fn grouped_query_heads_with_per_head_norms_match_the_separate_operations() {
    prefill_and_steps(&layer(4, 2, 8, true, false, Activation::Silu), "Qwen3-like");
}

#[test]
fn biases_without_per_head_norms_or_grouping_match_the_separate_operations() {
    prefill_and_steps(&layer(2, 2, 8, false, true, Activation::Silu), "Qwen2-like");
    prefill_and_steps(
        &layer(4, 1, 4, false, false, Activation::GeluTanh),
        "GeGLU, one key/value head",
    );
}

#[test]
fn without_a_cache_or_mask_and_with_full_width_angles() {
    let l = layer(4, 2, 8, true, false, Activation::Silu);
    let positions = vec![vec![0u32, 1, 2]];
    let (cos, sin) = angles(&positions, 8);
    let h = random(&[1, 3, 16], 9, 1.0);
    let step = Step {
        cos: &cos,
        sin: &sin,
        layout: CosSinLayout::Pairs,
        style: RopeStyle::Half,
        attn_mask: None,
        chunk: 0,
    };
    let want = reference(&l, &h, None, &step);
    let device = test_device();
    let (here, d) = (moved(&l, &device), |x: &Tensor| on_test_device(x));
    let (cos_d, sin_d, h_d) = (d(&cos), d(&sin), d(&h));
    let step_d = Step {
        cos: &cos_d,
        sin: &sin_d,
        ..step
    };
    let got = here.forward(&h_d, None, &step_d).unwrap();
    let (atol, rtol) = crate::testdata::tf32_tolerance(1e-4, 1e-4, &device);
    assert_close(&got, &want, atol as f32, rtol as f32, "no cache");
    // Hugging Face's full width: each half of the angles repeated
    let full_cos = Tensor::cat(&[&cos, &cos], 2).unwrap();
    let full_sin = Tensor::cat(&[&sin, &sin], 2).unwrap();
    let full = Step {
        cos: &full_cos,
        sin: &full_sin,
        layout: CosSinLayout::Full,
        ..step
    };
    assert_close(&l.forward(&h, None, &full).unwrap(), &want, 1e-5, 1e-5, "full width");
}

#[test]
fn wrong_heads_are_refused() {
    let mut l = layer(4, 2, 8, false, false, Activation::Silu);
    l.kv_heads = 3;
    let (cos, sin) = angles(&[vec![0]], 8);
    let h = random(&[1, 1, 16], 9, 1.0);
    let step = Step {
        cos: &cos,
        sin: &sin,
        layout: CosSinLayout::Pairs,
        style: RopeStyle::Half,
        attn_mask: None,
        chunk: 0,
    };
    let e = l.forward(&h, None, &step).unwrap_err().to_string();
    assert!(e.contains("not a multiple"), "{e}");
    assert!(Activation::parse("relu").is_err());
}

/// A layer's tensors moved to `device`.
fn moved(l: &DecoderLayer, device: &Device) -> DecoderLayer {
    let t = |x: &Tensor| x.to_any_device(device).unwrap();
    let opt = |x: &Option<Tensor>| x.as_ref().map(t);
    let lin = |x: &Linear| Linear::dense(t(x.dense_weight().unwrap()), opt(&x.bias));
    DecoderLayer {
        input_norm: opt(&l.input_norm),
        q: lin(&l.q),
        k: lin(&l.k),
        v: lin(&l.v),
        o: lin(&l.o),
        q_norm: opt(&l.q_norm),
        k_norm: opt(&l.k_norm),
        post_norm: opt(&l.post_norm),
        gate: lin(&l.gate),
        up: lin(&l.up),
        down: lin(&l.down),
        ..l.clone()
    }
}

/// On Metal the layer takes candle's general paths throughout (and the attention reads the cache's view in place).
#[test]
#[ignore = "needs --features metal and a Metal GPU"]
fn the_layer_on_metal_gives_the_cpus_answers() {
    let Ok(gpu) = crate::device::device(crate::device::Engine::Candle, crate::device::DeviceKind::Metal(0)) else {
        return;
    };
    let l = layer(4, 2, 8, true, false, Activation::Silu);
    let on_gpu = moved(&l, &gpu);
    let want = steps(&Device::Cpu, 8, |h, cache, step| {
        l.forward(h, Some(cache), step).unwrap()
    });
    let got = steps(&gpu, 8, |h, cache, step| on_gpu.forward(h, Some(cache), step).unwrap());
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_close(g, w, 1e-4, 1e-4, &format!("Metal: call {i}"));
    }
}

fn step<'a>(
    cos: &'a Tensor,
    sin: &'a Tensor,
    layout: CosSinLayout,
    mask: Option<&'a Tensor>,
    chunk: usize,
) -> Step<'a> {
    Step {
        cos,
        sin,
        layout,
        style: RopeStyle::Half,
        attn_mask: mask,
        chunk,
    }
}

#[test]
fn partial_rotary_with_full_width_angles_rotates_only_its_dims() {
    // heads of 8 with 4 rotary dims: full-width cos and sin of 4 are partial, not pairs of a whole head
    let l = layer(4, 2, 8, true, false, Activation::Silu);
    let (cos, sin) = angles(&[vec![0u32, 1, 2]], 4);
    let (full_cos, full_sin) = (
        Tensor::cat(&[&cos, &cos], 2).unwrap(),
        Tensor::cat(&[&sin, &sin], 2).unwrap(),
    );
    let h = random(&[1, 3, 16], 11, 1.0);
    let want = reference(&l, &h, None, &step(&cos, &sin, CosSinLayout::Pairs, None, 0));
    let got = l
        .forward(&h, None, &step(&full_cos, &full_sin, CosSinLayout::Full, None, 0))
        .unwrap();
    assert_close(&got, &want, 1e-5, 1e-5, "partial rotary");
}

#[test]
fn a_mask_with_a_row_per_query_is_chunked_with_the_queries() {
    let l = layer(4, 2, 8, false, false, Activation::Silu);
    let (cos, sin) = angles(&[vec![0u32, 1, 2, 3, 4]], 8);
    let h = random(&[1, 5, 16], 12, 1.0);
    let mask = random(&[1, 1, 5, 5], 13, 1.0);
    let want = reference(&l, &h, None, &step(&cos, &sin, CosSinLayout::Pairs, Some(&mask), 0));
    let got = l
        .forward(&h, None, &step(&cos, &sin, CosSinLayout::Pairs, Some(&mask), 2))
        .unwrap();
    assert_close(&got, &want, 1e-4, 1e-4, "per-query mask in chunks of 2");
}

#[test]
fn a_call_that_fails_after_the_append_leaves_the_cache_as_it_was() {
    let l = layer(4, 2, 8, false, false, Activation::Silu);
    let mut broken = l.clone();
    broken.o = Linear::dense(random(&[16, 31], 14, 0.2), None);
    let mut cache = KVCache::new(2, 16);
    let (cos, sin) = angles(&[vec![0u32, 1, 2]], 8);
    l.forward(
        &random(&[1, 3, 16], 15, 1.0),
        Some(&mut cache),
        &step(&cos, &sin, CosSinLayout::Pairs, None, 0),
    )
    .unwrap();
    let (cos, sin) = angles(&[vec![3u32]], 8);
    let one = step(&cos, &sin, CosSinLayout::Pairs, None, 0);
    let x = random(&[1, 1, 16], 16, 1.0);
    assert!(broken.forward(&x, Some(&mut cache), &one).is_err());
    assert_eq!(cache.len(), 3);
    l.forward(&x, Some(&mut cache), &one).unwrap();
    assert_eq!(cache.len(), 4);
}

#[test]
fn the_working_bytes_count_the_caches_new_buffers() {
    let l = layer(4, 2, 8, false, false, Activation::Silu);
    let cache = KVCache::new(2, 1024);
    let without = l.working_bytes(1, 3, 0, None);
    let with = l.working_bytes(1, 3, 0, Some(&cache));
    // the first buffers: 256 positions of 2 heads of 8, keys and values, f32
    assert_eq!(with - without, 2 * 256 * 16 * 4);
    assert_eq!(l.q.features(), (32, 16));
}
