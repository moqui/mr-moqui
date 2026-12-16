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

//! Qwen4 (`qwen4exp` in a GGUF; Qwen4-35B-A3B) on candle (plans/Qwen4-Local.md). The blocks no other model here has: the n-gram hash and its table read from the file
//! (`ngram`, `engram`), the hyper-connections that replace the residual and its norms (`hyper`), the per-layer n-gram
//! embedding (`ple`), the Gated DeltaNet linear attention (`delta_net`), the gated full attention (`attention`) and the
//! experts (`moe`); the whole text model on the CPU from a GGUF (`model`), and its multi-token prediction block with
//! greedy drafting (`mtp`); and the images a prompt holds (`vision`).
//!
//! Each follows llama.cpp's `src/models/qwen4exp.cpp`, since a GGUF's tensors are laid out for it, and is checked
//! against transformers' `modeling_qwen4_moe.py` where the two are written differently. They take and give the
//! engine's tensors, `(T, ...)` with `T` the tokens of one sequence.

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
pub mod preview;
pub mod qsa;
pub mod row_cache;
pub mod vision;

pub use attention::{Attention, AttentionState};
pub use context::{Context, Parked};
pub use delta_net::{DeltaState, GatedDeltaNet};
pub use engram::{EngramTable, ENGRAM_TENSOR};
pub use hyper::{combine, HyperConnection, Mix};
pub use model::{Placement, Qwen4, Qwen4State};
pub use moe::{Expert, Experts, Moe};
pub use mtp::{DraftStats, GenerateOptions, Mtp, MtpState};
pub use ngram::{NgramHash, NgramHistory};
pub use placement::{ContextsLimit, KvCache, ModelSizes, PlacementConfig, Plan};
pub use ple::{Ple, PleState};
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
