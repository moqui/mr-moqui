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

//! The fused blocks (plans/archive/Machine-Learning.md §2.1.1): operations a model script would otherwise make from
//! many calls in a hot path. Each takes and gives candle tensors, with PyTorch's layouts and meaning (§2.1.2, rule 1);
//! candle-nn's kernels are used where they exist and are right, and the rest is written here. Beside them are the
//! operations candle lacks that `ec.ml` needs (§2.1.2, rule 2): `einsum`, `topk`, `sort` and `cumsum` along any dim,
//! `tril`/`triu`, `pad`'s modes,
//! `interpolate`, an LSTM, batch norm and weight norm, seeded random tensors and `multinomial`; and for the vocoders of
//! speech codecs a `conv1d` without candle's im2col and the SnakeBeta activation. For a decoder's hot path (§2.1.3,
//! "When a script is too slow"): `linear` with a path of its own for a few rows on the CPU, and a whole pre-norm decoder
//! layer in one call (`DecoderLayer`).

pub mod attention;
pub mod batch_norm;
pub mod conv;
pub mod decoder;
pub mod delta_layer;
pub mod draft_count;
pub mod einsum;
pub mod glimmer;
pub mod interpolate;
pub mod kv_cache;
pub mod linear;
pub mod lstm;
pub mod nemochonk;
pub mod norm;
pub mod pad;
pub mod qwen4;
pub mod random;
pub mod rope;
pub mod sample;
pub mod select;
pub mod snake;
pub mod softmax;

pub use attention::{scaled_dot_product_attention, Causal, SdpaOptions};
pub use batch_norm::{batch_norm, weight_norm};
pub use conv::conv1d;
pub use decoder::{silu_mul, Activation, DecoderLayer, Step};
pub use delta_layer::DeltaLayer;
pub use einsum::einsum;
pub use interpolate::{interpolate, InterpolateMode};
pub use kv_cache::KVCache;
pub use linear::{linear, linear_many, Linear};
pub use lstm::{Lstm, LstmCell, LstmOutput};
pub use norm::{group_norm, layer_norm, rms_norm};
pub use pad::{pad, PadKind};
pub use random::{multinomial, rand, randn};
pub use rope::{rope, rope_at, rope_cos_sin, CosSinLayout, RopeStyle};
pub use sample::{probabilities, sample, SampleOptions, Sampler};
pub use select::{cumsum, dim_index, round_half_even, sort, topk, triangle};
pub use snake::{snake_beta, SnakeOptions};
pub use softmax::{log_softmax, softmax};

use crate::tensor::{DType, Tensor};

use crate::error::{OpContext, Result};

/// The dtype an operation computes in: f32 for the half precision types, as PyTorch accumulates them.
pub(crate) fn compute_dtype(dtype: DType) -> DType {
    match dtype {
        DType::F16 | DType::BF16 => DType::F32,
        d => d,
    }
}

/// `t` in its compute dtype (a no-op for f32).
pub(crate) fn upcast(op: &str, t: &Tensor) -> Result<Tensor> {
    let to = compute_dtype(t.dtype());
    if to == t.dtype() {
        return Ok(t.clone());
    }
    t.to_dtype(to).op(op, &[("input", t)])
}
