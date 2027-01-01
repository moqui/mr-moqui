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

//! Qwen4 (`qwen4exp` in a GGUF; Qwen4-35B-A3B) on candle (plans/archive/Qwen4-Local.md). The blocks no other model here has: the n-gram hash and its table read from the file
//! (`ngram`, `engram`), the hyper-connections that replace the residual and its norms (`hyper`), the per-layer n-gram
//! embedding (`ple`), the Gated DeltaNet linear attention (`delta_net`), the gated full attention (`attention`) and the
//! experts (`moe`); the whole text model on the CPU from a GGUF (`model`), and its multi-token prediction block with
//! greedy drafting (`mtp`); and the images a prompt holds (`vision`).
//!
//! Each follows llama.cpp's `src/models/qwen4exp.cpp`, since a GGUF's tensors are laid out for it, and is checked
//! against transformers' `modeling_qwen4_moe.py` where the two are written differently. They take and give the
//! engine's tensors, `(T, ...)` with `T` the tokens of one sequence.
//!
//! Qwen3.5's MoE (`qwen35moe`, the language model of MiniCPM-o 5.5) runs here too, placed and stepped the same: its mixers
//! and experts are these, with the ordinary residual, no n-gram embedding and no indexer ([`arch`]).

pub mod arch;
pub mod attention;
pub mod context;
pub mod delta_net;
pub mod engram;
pub mod hyper;
pub mod model;
pub mod moe;
pub mod mtp;
pub mod ngram;
pub mod placement;
pub mod ple;
pub mod positions;
pub mod preview;
pub mod qsa;
pub mod row_cache;
pub mod vision;

pub use attention::{Attention, AttentionState};
pub use context::{Context, Parked, Take};
pub(crate) use delta_net::{delta_rule, RuleWeights};
pub use delta_net::{DeltaState, GatedDeltaNet, Projections};
pub use engram::{EngramTable, ENGRAM_TENSOR};
pub use hyper::{combine, Before, HyperConnection, Mix};
pub use model::{Engram, Placement, Qwen4, Qwen4State};
pub use moe::{Expert, Experts, Moe};
pub use mtp::{DraftStats, GenerateOptions, Mtp, MtpState};
pub use ngram::{NgramHash, NgramHistory};
pub use placement::{ContextsLimit, KvCache, ModelSizes, PlacementConfig, Plan, VisionPlace, VisionSizes};
pub use ple::{Ple, PleState};
pub use positions::{common_prefix, HeldImage, Images, Layout, Placed, Rope};
pub use qsa::{Indexer, IndexerState};
pub use row_cache::{CacheStats, RowCache};
pub use vision::{check_spans, EncodedImage, ImageSpan};

use crate::error::{Error, OpContext, Result};
use crate::tensor::Tensor;

/// `t` as candle's tensor, for the fused operations of our candle fork, which the engine's other arm lacks.
pub(crate) fn on_candle(op: &str, t: &Tensor) -> Result<candle_core::Tensor> {
    t.as_candle()
        .cloned()
        .ok_or_else(|| Error::op(op, &[("input", t)], "needs candle's tensors"))
}

/// A fused operation's candle result as the engine's tensor, its error naming `op` and `operands`.
pub(crate) fn fused(
    op: &str,
    operands: &[(&str, &Tensor)],
    r: candle_core::Result<candle_core::Tensor>,
) -> Result<Tensor> {
    let t = r.map_err(|e| Error::op(op, operands, e))?;
    Tensor::from_candle(t).op(op, operands)
}

/// Whether candle has no kernel of a fused operation for the tensors' device.
fn no_kernel(e: &candle_core::Error) -> bool {
    let e = e.to_string();
    e.contains("no cuda implementation") || e.contains("no metal implementation")
}

/// The queries of `q` `(T, heads * width)` (each head's first `d` values, its gate after them where `width` is wider)
/// and the keys `k` `(T, kv_heads * d)`, each head RMS-normalized and turned by its token's angles `cos` and `sin`
/// `(T, pairs)`: candle's fused operation, or where it has no kernel (Metal; CUDA before `qk_norm_rope_cos_sin` had
/// one) the same by plain ones.
#[allow(clippy::too_many_arguments)]
pub(crate) fn qk_norm_turn(
    q: &candle_core::Tensor,
    k: &candle_core::Tensor,
    q_norm: &candle_core::Tensor,
    k_norm: &candle_core::Tensor,
    cos: &candle_core::Tensor,
    sin: &candle_core::Tensor,
    heads: usize,
    kv_heads: usize,
    eps: f32,
) -> candle_core::Result<(candle_core::Tensor, candle_core::Tensor)> {
    match candle_nn::fused::qk_norm_rope_cos_sin(q, k, q_norm, k_norm, cos, sin, heads, kv_heads, eps) {
        Err(e) if no_kernel(&e) => Ok((
            norm_turn_plain(q, q_norm, cos, sin, heads, eps)?,
            norm_turn_plain(k, k_norm, cos, sin, kv_heads, eps)?,
        )),
        r => r,
    }
}

/// [`qk_norm_turn`] of one operand by plain operations.
fn norm_turn_plain(
    x: &candle_core::Tensor,
    norm: &candle_core::Tensor,
    cos: &candle_core::Tensor,
    sin: &candle_core::Tensor,
    heads: usize,
    eps: f32,
) -> candle_core::Result<candle_core::Tensor> {
    let (t, width) = x.dims2()?;
    let (d, half) = (norm.dims1()?, cos.dim(1)?);
    let x = x.reshape((t, heads, width / heads))?.narrow(2, 0, d)?;
    let rms = (x.sqr()?.mean_keepdim(2)? + eps as f64)?.sqrt()?;
    let x = x.broadcast_div(&rms)?.broadcast_mul(norm)?;
    let (cos, sin) = (cos.unsqueeze(1)?, sin.unsqueeze(1)?);
    let (a, b) = (x.narrow(2, 0, half)?, x.narrow(2, half, half)?);
    let turned_a = (a.broadcast_mul(&cos)? - b.broadcast_mul(&sin)?)?;
    let turned_b = (a.broadcast_mul(&sin)? + b.broadcast_mul(&cos)?)?;
    candle_core::Tensor::cat(&[&turned_a, &turned_b, &x.narrow(2, 2 * half, d - 2 * half)?], 2)
}

/// The depthwise causal convolution of `x` `(T, C)` after `state` `(hist, C)` with taps `w` `(C, K)` spaced by
/// `dilation`, then SiLU when `silu` (candle_nn::fused::causal_conv1d, one launch); `state` moves on to the last rows.
pub(crate) fn causal_conv(
    op: &str,
    x: &Tensor,
    state: &mut Tensor,
    w: &Tensor,
    dilation: usize,
    silu: bool,
) -> Result<Tensor> {
    let prev = state.clone();
    let operands = [("x", x), ("state", &prev), ("taps", w)];
    let (xc, sc, wc) = (on_candle(op, x)?, on_candle(op, &prev)?, on_candle(op, w)?);
    let (out, next) =
        candle_nn::fused::causal_conv1d(&xc, &sc, &wc, dilation, silu).map_err(|e| Error::op(op, &operands, e))?;
    *state = Tensor::from_candle(next).op(op, &operands)?;
    Tensor::from_candle(out).op(op, &operands)
}

#[cfg(test)]
mod test_util;
