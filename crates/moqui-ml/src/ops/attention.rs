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

//! Scaled dot product attention (plans/Machine-Learning.md §2.1.1; §2.1.2, `F.scaled_dot_product_attention`): PyTorch's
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

use candle_core::{DType, Device, Tensor};

use super::compute_dtype;
use crate::error::{Error, OpContext, Result};

const OP: &str = "scaled_dot_product_attention";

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
}

/// `softmax(q @ k.T * scale + mask) @ v`, with grouped-query heads and an optional causal mask.
pub fn scaled_dot_product_attention(q: &Tensor, k: &Tensor, v: &Tensor, opts: &SdpaOptions) -> Result<Tensor> {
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

    let compute = || -> candle_core::Result<Tensor> {
        // Query heads of one key/value head side by side: (b, hkv, groups * sq, d), so one batched matmul serves the
        // group without repeating keys and values.
        let qg = q4.contiguous()?.reshape((b, hkv, groups * sq, d))?;
        let scores = qg.matmul(&k4.transpose(2, 3)?.contiguous()?)?;
        let mut scores = (scores.to_dtype(work)? * scale)?.reshape((b, hq, sq, skv))?;
        if let Some(diagonal) = opts.causal.diagonal(sq, skv) {
            scores = scores.broadcast_add(&causal_mask(sq, skv, diagonal, work, q.device())?)?;
        }
        if let Some(mask) = opts.attn_mask {
            scores = scores.broadcast_add(&additive_mask(mask, work)?)?;
        }
        // Floored at the lowest finite value, so a fully masked row is even, not NaN.
        let floor = if work == DType::F64 {
            f64::MIN
        } else {
            f64::from(f32::MIN)
        };
        let scores = scores.maximum(floor)?;
        let probs = candle_nn::ops::softmax_last_dim(&scores.contiguous()?)?;
        let probs = probs.to_dtype(dtype)?.reshape((b, hkv, groups * sq, skv))?;
        let out = probs.matmul(&v4.contiguous()?)?.reshape((b, hq, sq, dv))?;
        if rank == 3 {
            out.squeeze(0)
        } else {
            Ok(out)
        }
    };
    let mut all = operands.to_vec();
    if let Some(mask) = opts.attn_mask {
        all.push(("attn_mask", mask));
    }
    compute().op(OP, &all)
}

/// A `(sq, skv)` mask of 0 where key `j <= i + diagonal` and `-inf` elsewhere, made on `device`.
pub fn causal_mask(
    sq: usize,
    skv: usize,
    diagonal: isize,
    dtype: DType,
    device: &Device,
) -> candle_core::Result<Tensor> {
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
fn additive_mask(mask: &Tensor, dtype: DType) -> candle_core::Result<Tensor> {
    if mask.dtype().is_float() {
        return mask.to_dtype(dtype);
    }
    let keep = if mask.dtype() == DType::U8 {
        mask.clone()
    } else {
        mask.to_dtype(DType::F32)?.ne(0f64)?
    };
    let zeros = Tensor::zeros(mask.shape(), dtype, mask.device())?;
    let neg = Tensor::full(f32::NEG_INFINITY, mask.shape(), mask.device())?.to_dtype(dtype)?;
    keep.where_cond(&zeros, &neg)
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
