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

//! Scaled dot product attention (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `F.scaled_dot_product_attention`):
//! PyTorch's
//! `torch.nn.functional.scaled_dot_product_attention` for inference, fused in one native call.
//!
//! - `query (b, hq, sq, d)`, `key (b, hkv, skv, d)`, `value (b, hkv, skv, dv)`, or the same without the batch dim.
//! - Grouped-query attention when `hkv` divides `hq` (PyTorch's `enable_gqa`): query head `h` uses key/value head
//!   `h / (hq / hkv)`, as `repeat_interleave` gives, without copying the keys and values.
//! - `attn_mask` broadcastable to `(b, hq, sq, skv)`: a float mask is added to the scores; an integer one (u8 as
//!   candle's bool, or an i64 or u32 0/1 `attention_mask` as transformers has) keeps where it is non-zero, as PyTorch's
//!   `True` takes part.
//! - [`Causal`]: PyTorch's `is_causal` is aligned top left (query `i` sees keys `j <= i`); a decoder step over a
//!   key/value cache needs it aligned bottom right (`j <= i + skv - sq`, PyTorch's `causal_lower_right`).
//! - The scores and softmax are computed in f32 for half precision inputs.
//! - A row with every key masked does not give NaN, as PyTorch's does: the scores are floored at the dtype's lowest
//!   finite value before the softmax, so such a row (a left-padded position) attends evenly, as transformers' eager
//!   attention does, and nothing non-finite reaches the next layer.
//! - A decoder step's cost is in its operations, not its arithmetic (§2.1.3, "When a script is too slow"). A few
//!   queries of f32 on the CPU ([`FEW_QUERIES`] or fewer) are computed here directly, reading the keys and values
//!   where they are (a key/value cache's view) and making no tensor but the output: the same arithmetic in the same
//!   order as the general path, within f32 rounding of it. The general path (a GPU, half precision, a prefill)
//!   multiplies by a cache's view in place where the backend takes its strides, makes no causal mask when every query
//!   sees every key (a step over a cache), and no floor when nothing is masked.
//! - The general path holds at most [`SCORES_BYTES`] of scores at once: more queries go in blocks, each over all of
//!   the keys, with the same result. An image's 4,096 tokens over 30 heads would take 2 GiB of f32 scores whole.

use candle_core::{CpuStorage, Layout, Storage};
use rayon::prelude::*;

use super::compute_dtype;
use crate::error::{Error, OpContext, Result};
use crate::tensor::{self, DType, Device, Tensor};

const OP: &str = "scaled_dot_product_attention";

/// The most queries per head the direct path takes.
pub const FEW_QUERIES: usize = 4;

/// The most bytes of f32 scores the general path holds at once.
pub const SCORES_BYTES: usize = 256 << 20;

/// Below this many multiply-adds the direct path stays on the calling thread.
const PARALLEL_FROM: usize = 1 << 17;

/// Which keys a causal mask keeps for each query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Causal {
    /// No causal mask.
    #[default]
    None,
    /// PyTorch's `is_causal=True`: query `i` sees keys `j <= i`.
    TopLeft,
    /// Aligned to the last key: query `i` sees keys `j <= i + skv - sq`, as a step over a key/value cache needs.
    BottomRight,
    /// Query `i` sees keys `j <= i + offset`.
    Offset(isize),
}

impl Causal {
    /// The diagonal for `sq` queries over `skv` keys, or `None` for no mask.
    pub fn diagonal(self, sq: usize, skv: usize) -> Option<isize> {
        match self {
            Causal::None => None,
            Causal::TopLeft => Some(0),
            Causal::BottomRight => Some(skv as isize - sq as isize),
            Causal::Offset(d) => Some(d),
        }
    }
}

/// The options of [`scaled_dot_product_attention`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SdpaOptions<'a> {
    pub attn_mask: Option<&'a Tensor>,
    pub causal: Causal,
    /// The scale of the scores; `1 / sqrt(d)` when `None`.
    pub scale: Option<f64>,
    /// Keys, values and scaled queries are known to fit f16, so the products may be taken in it (their sums in f32)
    /// where a kernel does so: CUDA's tensor cores for f32 operands without a mask. Elsewhere it changes nothing.
    pub half: bool,
}

/// `softmax(q @ k.T * scale + mask) @ v`, with grouped-query heads and an optional causal mask.
pub fn scaled_dot_product_attention(q: &Tensor, k: &Tensor, v: &Tensor, opts: &SdpaOptions) -> Result<Tensor> {
    sdpa(q, k, v, opts, true)
}

/// [`scaled_dot_product_attention`], by the direct path where it applies when `direct`.
fn sdpa(q: &Tensor, k: &Tensor, v: &Tensor, opts: &SdpaOptions, direct: bool) -> Result<Tensor> {
    sdpa_within(q, k, v, opts, direct, SCORES_BYTES)
}

/// [`sdpa`] with at most `scores_bytes` of scores at once on the general path (one query's at the least).
fn sdpa_within(
    q: &Tensor,
    k: &Tensor,
    v: &Tensor,
    opts: &SdpaOptions,
    direct: bool,
    scores_bytes: usize,
) -> Result<Tensor> {
    let operands = [("query", q), ("key", k), ("value", v)];
    let fail = |m: String| Error::op(OP, &operands, m);
    let rank = q.rank();
    if rank != k.rank() || rank != v.rank() || !(rank == 3 || rank == 4) {
        return Err(fail(
            "query, key and value must all be (b, h, s, d) or (h, s, d)".to_string(),
        ));
    }
    let (q4, k4, v4) = if rank == 3 {
        (q.unsqueeze(0), k.unsqueeze(0), v.unsqueeze(0))
    } else {
        (Ok(q.clone()), Ok(k.clone()), Ok(v.clone()))
    };
    let (q4, k4, v4) = (q4.op(OP, &operands)?, k4.op(OP, &operands)?, v4.op(OP, &operands)?);
    let (b, hq, sq, d) = q4.dims4().op(OP, &operands)?;
    let (bk, hkv, skv, dk) = k4.dims4().op(OP, &operands)?;
    let (bv, hv, sv, dv) = v4.dims4().op(OP, &operands)?;
    if bk != b || bv != b || hv != hkv || sv != skv || dk != d {
        return Err(fail(
            "key and value must match query's batch and head size, and each other's heads and length".into(),
        ));
    }
    if hkv == 0 || hq % hkv != 0 {
        return Err(fail(format!(
            "query heads {hq} are not a multiple of key/value heads {hkv}"
        )));
    }
    if q.dtype() != k.dtype() || q.dtype() != v.dtype() {
        return Err(fail("query, key and value must have one dtype".to_string()));
    }
    let groups = hq / hkv;
    let scale = opts.scale.unwrap_or(1.0 / (d as f64).sqrt());
    let dtype = q.dtype();
    let work = compute_dtype(dtype);
    let mut all = operands.to_vec();
    if let Some(mask) = opts.attn_mask {
        all.push(("attn_mask", mask));
    }
    let shape = Dims {
        b,
        hq,
        hkv,
        sq,
        skv,
        d,
        dv,
    };
    if direct && sq <= FEW_QUERIES {
        // the direct path reads candle's CPU storage (the candle escape): f32 on the CPU, the mask candle's too
        let mask = match opts.attn_mask {
            None => Some(None),
            Some(m) => m.as_candle().map(Some),
        };
        if let (Some(qc), Some(kc), Some(vc), Some(mc)) = (cpu_f32(&q4), cpu_f32(&k4), cpu_f32(&v4), mask) {
            let out = few_queries(qc, kc, vc, mc, opts.causal, scale, shape).op(OP, &all)?;
            let out = Tensor::from_candle(out).op(OP, &all)?;
            return if rank == 3 {
                out.squeeze(0).op(OP, &all)
            } else {
                Ok(out)
            };
        }
    }

    // A decode step on a Vulkan GPU: candle's kernel for a few f32 queries that see every key, in two dispatches
    // where the general path takes four; a case it does not take (a key's values not contiguous) goes the general way,
    // and a device's failure is the error.
    let all_keys = opts
        .causal
        .diagonal(sq, skv)
        .is_none_or(|diagonal| diagonal >= skv as isize - 1);
    // candle's limits, checked first so that no copy is made for a case it would not take.
    let fits = groups * sq <= 16 && d <= 256 && dv <= 256;
    if opts.attn_mask.is_none() && all_keys && dtype == DType::F32 && fits {
        if let (Some(qc), Some(kc), Some(vc)) = (q4.as_candle(), k4.as_candle(), v4.as_candle()) {
            if qc.device().is_vulkan() {
                let fused = qc
                    .contiguous()
                    .and_then(|qc| candle_nn::ops::sdpa_decode(&qc, kc, vc, scale as f32))
                    .map_err(tensor::Error::from)
                    .op(OP, &all)?;
                if let Some(out) = fused {
                    let out = Tensor::from_candle(out).op(OP, &all)?;
                    return if rank == 3 {
                        out.squeeze(0).op(OP, &all)
                    } else {
                        Ok(out)
                    };
                }
            }
        }
    }

    // A prompt on a Vulkan GPU: candle's flash attention, with no matrix of scores; a case it does not take (a mask, a
    // diagonal that hides every key from a query, a key's values not contiguous) goes the general way.
    let diagonal = opts
        .causal
        .diagonal(sq, skv)
        .map_or(Some(skv), |d| usize::try_from(d).ok());
    if let (Some(diagonal), None, DType::F32) = (diagonal, opts.attn_mask, dtype) {
        if let (Some(qc), Some(kc), Some(vc)) = (q4.as_candle(), k4.as_candle(), v4.as_candle()) {
            if qc.device().is_vulkan() {
                let fused = qc
                    .contiguous()
                    .and_then(|qc| candle_nn::ops::sdpa_prefill(&qc, kc, vc, scale as f32, diagonal.min(skv)))
                    .map_err(tensor::Error::from)
                    .op(OP, &all)?;
                if let Some(out) = fused {
                    let out = Tensor::from_candle(out).op(OP, &all)?;
                    return if rank == 3 {
                        out.squeeze(0).op(OP, &all)
                    } else {
                        Ok(out)
                    };
                }
            }
        }
    }

    // On CUDA, where the caller allows f16 products: flash attention on the tensor cores.
    if let (true, true, Some(diagonal), None) = (direct, opts.half, diagonal, opts.attn_mask) {
        if let (Some(qc), Some(kc), Some(vc)) = (q4.as_candle(), k4.as_candle(), v4.as_candle()) {
            let fused = candle_nn::fused::sdpa_half(qc, kc, vc, scale as f32, diagonal)
                .map_err(tensor::Error::from)
                .op(OP, &all)?;
            if let Some(out) = fused {
                let out = Tensor::from_candle(out).op(OP, &all)?;
                return if rank == 3 {
                    out.squeeze(0).op(OP, &all)
                } else {
                    Ok(out)
                };
            }
        }
    }

    let block = (scores_bytes / (b * hq * skv * work.size_in_bytes()).max(1)).max(1);
    if sq > block {
        let blocks = || -> Result<Tensor> {
            let mut parts = Vec::with_capacity(sq.div_ceil(block));
            for first in (0..sq).step_by(block) {
                let n = block.min(sq - first);
                // a mask with a row per query gives the block its rows; one that broadcasts over them serves as it is
                let mask = match opts.attn_mask {
                    Some(m) if m.rank() >= 2 && m.dims()[m.rank() - 2] == sq => {
                        Some(m.narrow(m.rank() - 2, first, n).op(OP, &all)?)
                    }
                    other => other.cloned(),
                };
                let part = SdpaOptions {
                    attn_mask: mask.as_ref(),
                    causal: opts
                        .causal
                        .diagonal(sq, skv)
                        .map_or(Causal::None, |d| Causal::Offset(d + first as isize)),
                    scale: opts.scale,
                    half: false,
                };
                let queries = q4.narrow(2, first, n).op(OP, &all)?;
                parts.push(sdpa_within(&queries, &k4, &v4, &part, false, scores_bytes)?);
            }
            Tensor::cat(&parts, 2).op(OP, &all)
        };
        let out = blocks()?;
        return if rank == 3 {
            out.squeeze(0).op(OP, &all)
        } else {
            Ok(out)
        };
    }

    let compute = || -> tensor::Result<Tensor> {
        // Query heads of one key/value head side by side: (b, hkv, groups * sq, d), so one batched matmul serves the
        // group without repeating keys and values.
        // In f32 the scale is taken on the queries, which are fewer than the scores when there are more keys than
        // the head's width (a prefill); in half precision on the f32 scores, so that it is not rounded twice.
        let fold = dtype == DType::F32 && skv > d;
        let q4 = if fold { (&q4 * scale)? } else { q4.clone() };
        let qg = q4.contiguous()?.reshape((b, hkv, groups * sq, d))?;
        let scores = matmul_strided(&qg, &k4.transpose(2, 3)?)?.to_dtype(work)?;
        let scores = if fold { scores } else { (scores * scale)? };
        let mut scores = scores.reshape((b, hq, sq, skv))?;
        // a causal mask every query sees all the keys under (a decode step's) changes nothing, and is not made
        let causal = opts
            .causal
            .diagonal(sq, skv)
            .filter(|&diagonal| diagonal < skv as isize - 1);
        if let Some(diagonal) = causal {
            scores = scores.broadcast_add(&causal_mask(sq, skv, diagonal, work, &q.device())?)?;
        }
        if let Some(mask) = opts.attn_mask {
            scores = scores.broadcast_add(&additive_mask(mask, work)?)?;
        }
        // A causal mask alone whose diagonal is not below the first key masks no row whole: no floor.
        if causal.is_some_and(|diagonal| diagonal < 0) || opts.attn_mask.is_some() {
            // Floored at the lowest finite value, so a fully masked row is even, not NaN.
            let floor = if work == DType::F64 {
                f64::MIN
            } else {
                f64::from(f32::MIN)
            };
            scores = scores.maximum(floor)?;
        }
        let probs = tensor::nn::softmax_last_dim(&scores.contiguous()?)?;
        let probs = probs.to_dtype(dtype)?.reshape((b, hkv, groups * sq, skv))?;
        let out = matmul_strided(&probs, &v4)?.reshape((b, hq, sq, dv))?;
        if rank == 3 {
            out.squeeze(0)
        } else {
            Ok(out)
        }
    };
    compute().op(OP, &all)
}

/// `a.matmul(b)` with `b` as it is (a key/value cache's view, or its transpose), which the backends' multiplies read
/// through its strides; copied first only when the backend refuses its layout.
fn matmul_strided(a: &Tensor, b: &Tensor) -> tensor::Result<Tensor> {
    match a.matmul(b) {
        Ok(out) => Ok(out),
        Err(_) => a.matmul(&b.contiguous()?),
    }
}

/// The sizes of an attention: batch, query and key/value heads, query and key positions, key and value widths.
#[derive(Debug, Clone, Copy)]
struct Dims {
    b: usize,
    hq: usize,
    hkv: usize,
    sq: usize,
    skv: usize,
    d: usize,
    dv: usize,
}

/// The candle tensor the direct path takes: f32 on the CPU.
fn cpu_f32(t: &Tensor) -> Option<&candle_core::Tensor> {
    t.as_candle()
        .filter(|c| c.dtype() == candle_core::DType::F32 && c.device().is_cpu())
}

/// A strided f32 tensor of four dims on the CPU: its elements and where element `(i, j, k, l)` is.
struct View<'a> {
    data: &'a [f32],
    start: usize,
    stride: [usize; 4],
}

impl<'a> View<'a> {
    fn new(storage: &'a Storage, layout: &Layout) -> candle_core::Result<View<'a>> {
        let Storage::Cpu(CpuStorage::F32(data)) = storage else {
            candle_core::bail!("expected f32 on the CPU")
        };
        let s = layout.stride();
        if s.len() != 4 {
            candle_core::bail!("expected four dims")
        }
        Ok(View {
            data,
            start: layout.start_offset(),
            stride: [s[0], s[1], s[2], s[3]],
        })
    }

    /// The `n` elements of row `(i, j, k)` along the last dim, copied only when they are not adjacent.
    fn row<'s>(&'s self, i: usize, j: usize, k: usize, n: usize, scratch: &'s mut Vec<f32>) -> &'s [f32] {
        let at = self.start + i * self.stride[0] + j * self.stride[1] + k * self.stride[2];
        if self.stride[3] == 1 || n <= 1 {
            &self.data[at..at + n]
        } else {
            scratch.clear();
            scratch.extend((0..n).map(|l| self.data[at + l * self.stride[3]]));
            scratch
        }
    }
}

/// The attention of a few queries, computed in place: per query, the scores over the keys (scaled, the causal mask and
/// `mask` applied, floored at f32's lowest), their softmax, and the values weighted by it; `(b, hq, sq, dv)`.
fn few_queries(
    q: &candle_core::Tensor,
    k: &candle_core::Tensor,
    v: &candle_core::Tensor,
    mask: Option<&candle_core::Tensor>,
    causal: Causal,
    scale: f64,
    n: Dims,
) -> candle_core::Result<candle_core::Tensor> {
    use candle_core::{DType, Device, Tensor};
    let Dims {
        b,
        hq,
        hkv,
        sq,
        skv,
        d,
        dv,
    } = n;
    let groups = hq / hkv;
    let diagonal = causal.diagonal(sq, skv);
    // the mask as f32, broadcast to (b, hq, sq, skv) without copying; an integer one keeps where it is non-zero
    let (mask, mask_is_float) = match mask {
        Some(m) => (
            Some(m.to_dtype(DType::F32)?.broadcast_as((b, hq, sq, skv))?),
            m.dtype().is_float(),
        ),
        None => (None, false),
    };
    let q = q.contiguous()?;
    let (q_storage, q_layout) = q.storage_and_layout();
    let (k_storage, k_layout) = k.storage_and_layout();
    let (v_storage, v_layout) = v.storage_and_layout();
    let qv = View::new(&q_storage, q_layout)?;
    let kv = View::new(&k_storage, k_layout)?;
    let vv = View::new(&v_storage, v_layout)?;
    let mask_guard = mask.as_ref().map(|m| m.storage_and_layout());
    let mv = match &mask_guard {
        Some((storage, layout)) => Some(View::new(storage, layout)?),
        None => None,
    };
    let scale = scale as f32;
    if b * hq * sq * dv == 0 {
        return Tensor::zeros((b, hq, sq, dv), DType::F32, &Device::Cpu);
    }
    let mut out = vec![0f32; b * hq * sq * dv];
    // one task per (batch, head): its sq rows of the output
    let head = |(bh, rows): (usize, &mut [f32])| {
        let (bi, h) = (bh / hq, bh % hq);
        let g = h / groups;
        let mut scores = vec![0f32; skv];
        let mut scratch = Vec::new();
        let mut scratch_k = Vec::new();
        for (i, row) in rows.chunks_mut(dv).enumerate() {
            let qi = qv.row(bi, h, i, d, &mut scratch).to_vec();
            for (j, score) in scores.iter_mut().enumerate() {
                let mut s = super::linear::dot(&qi, kv.row(bi, g, j, d, &mut scratch_k)) * scale;
                if let Some(diag) = diagonal {
                    if j as isize > i as isize + diag {
                        s = f32::NEG_INFINITY;
                    }
                }
                if let Some(m) = &mv {
                    let value =
                        m.data[m.start + bi * m.stride[0] + h * m.stride[1] + i * m.stride[2] + j * m.stride[3]];
                    s += if mask_is_float {
                        value
                    } else if value != 0.0 {
                        0.0
                    } else {
                        f32::NEG_INFINITY
                    };
                }
                *score = s.max(f32::MIN);
            }
            let max = scores.iter().copied().fold(f32::MIN, f32::max);
            let mut sum = 0f32;
            for s in scores.iter_mut() {
                *s = (*s - max).exp();
                sum += *s;
            }
            row.fill(0.0);
            for (j, s) in scores.iter().enumerate() {
                let p = *s / sum;
                for (o, x) in row.iter_mut().zip(vv.row(bi, g, j, dv, &mut scratch_k)) {
                    *o = super::linear::madd(p, *x, *o);
                }
            }
        }
    };
    let work = b * hq * sq * skv * (d + dv);
    if work < PARALLEL_FROM {
        out.chunks_mut(sq * dv).enumerate().for_each(head);
    } else {
        out.par_chunks_mut(sq * dv).enumerate().for_each(head);
    }
    Tensor::from_vec(out, (b, hq, sq, dv), &Device::Cpu)
}

/// The general path of [`scaled_dot_product_attention`] for operands the direct path would take, for the tests that
/// hold the two to each other.
#[cfg(test)]
pub(crate) fn general_path(q: &Tensor, k: &Tensor, v: &Tensor, opts: &SdpaOptions) -> Result<Tensor> {
    sdpa(q, k, v, opts, false)
}

/// The general path holding at most `scores_bytes` of scores, for the test that holds its blocks to the whole.
#[cfg(test)]
pub(crate) fn general_path_within(
    q: &Tensor,
    k: &Tensor,
    v: &Tensor,
    opts: &SdpaOptions,
    scores_bytes: usize,
) -> Result<Tensor> {
    sdpa_within(q, k, v, opts, false, scores_bytes)
}

/// A `(sq, skv)` mask of 0 where key `j <= i + diagonal` and `-inf` elsewhere, made on `device`.
pub fn causal_mask(sq: usize, skv: usize, diagonal: isize, dtype: DType, device: &Device) -> tensor::Result<Tensor> {
    // f32 positions are exact far beyond any context length, and every backend compares them.
    let rows = Tensor::arange(0f32, sq as f32, device)?
        .affine(1.0, diagonal as f64)?
        .reshape((sq, 1))?;
    let cols = Tensor::arange(0f32, skv as f32, device)?.reshape((1, skv))?;
    let keep = cols.broadcast_le(&rows)?;
    let zeros = Tensor::zeros((sq, skv), dtype, device)?;
    let neg = Tensor::full(f32::NEG_INFINITY, (sq, skv), device)?.to_dtype(dtype)?;
    keep.where_cond(&zeros, &neg)
}

/// A mask as scores to add: a float mask as it is, an integer one as 0 where non-zero and `-inf` where zero.
fn additive_mask(mask: &Tensor, dtype: DType) -> tensor::Result<Tensor> {
    if mask.dtype().is_float() {
        return mask.to_dtype(dtype);
    }
    let keep = if mask.dtype() == DType::U8 {
        mask.clone()
    } else {
        mask.to_dtype(DType::F32)?.ne(0f64)?
    };
    let zeros = Tensor::zeros(mask.dims(), dtype, &mask.device())?;
    let neg = Tensor::full(f32::NEG_INFINITY, mask.dims(), &mask.device())?.to_dtype(dtype)?;
    keep.where_cond(&zeros, &neg)
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
