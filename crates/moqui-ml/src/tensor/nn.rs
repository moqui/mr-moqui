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

//! The network operations: `matmul` and the convolutions as methods, and as functions the ones candle keeps in
//! candle_nn (softmax, log-softmax, the norms, sigmoid, leaky ReLU, rotary embeddings), with candle_nn's names.

use super::{Dim, Result, Tensor};

impl Tensor {
    binary!(
        /// The matrix product over the last two dims; the batch dims must be equal.
        matmul,
        /// The matrix product over the last two dims, the batch dims broadcast.
        broadcast_matmul,
    );

    /// A 1D convolution: `self` `[batch, in, length]`, `kernel` `[out, in / groups, k]`.
    #[inline]
    pub fn conv1d(
        &self,
        kernel: &Tensor,
        padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<Tensor> {
        match (self, kernel) {
            (Tensor::Candle(x), Tensor::Candle(w)) => {
                Ok(Tensor::Candle(x.conv1d(w, padding, stride, dilation, groups)?))
            }
        }
    }

    /// A 2D convolution: `self` `[batch, in, height, width]`, `kernel` `[out, in / groups, kh, kw]`.
    #[inline]
    pub fn conv2d(
        &self,
        kernel: &Tensor,
        padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<Tensor> {
        match (self, kernel) {
            (Tensor::Candle(x), Tensor::Candle(w)) => {
                Ok(Tensor::Candle(x.conv2d(w, padding, stride, dilation, groups)?))
            }
        }
    }

    /// A 1D transposed convolution: `self` `[batch, in, length]`, `kernel` `[in, out / groups, k]`.
    #[inline]
    pub fn conv_transpose1d(
        &self,
        kernel: &Tensor,
        padding: usize,
        output_padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<Tensor> {
        match (self, kernel) {
            (Tensor::Candle(x), Tensor::Candle(w)) => Ok(Tensor::Candle(x.conv_transpose1d(
                w,
                padding,
                output_padding,
                stride,
                dilation,
                groups,
            )?)),
        }
    }
}

/// Softmax along `dim`.
#[inline]
pub fn softmax<I: Dim>(xs: &Tensor, dim: I) -> Result<Tensor> {
    match xs {
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::softmax(t, dim)?)),
    }
}

/// Softmax along the last dim, fused (the input contiguous).
#[inline]
pub fn softmax_last_dim(xs: &Tensor) -> Result<Tensor> {
    match xs {
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::softmax_last_dim(t)?)),
    }
}

/// Log-softmax along `dim`.
#[inline]
pub fn log_softmax<I: Dim>(xs: &Tensor, dim: I) -> Result<Tensor> {
    match xs {
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::log_softmax(t, dim)?)),
    }
}

/// RMS norm over the last dim, scaled by `alpha`.
#[inline]
pub fn rms_norm(xs: &Tensor, alpha: &Tensor, eps: f32) -> Result<Tensor> {
    match (xs, alpha) {
        (Tensor::Candle(x), Tensor::Candle(a)) => Ok(Tensor::Candle(candle_nn::ops::rms_norm(x, a, eps)?)),
    }
}

/// Layer norm over the last dim, scaled by `alpha` and shifted by `beta`.
#[inline]
pub fn layer_norm(xs: &Tensor, alpha: &Tensor, beta: &Tensor, eps: f32) -> Result<Tensor> {
    match (xs, alpha, beta) {
        (Tensor::Candle(x), Tensor::Candle(a), Tensor::Candle(b)) => {
            Ok(Tensor::Candle(candle_nn::ops::layer_norm(x, a, b, eps)?))
        }
    }
}

#[inline]
pub fn sigmoid(xs: &Tensor) -> Result<Tensor> {
    match xs {
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::sigmoid(t)?)),
    }
}

#[inline]
pub fn leaky_relu(xs: &Tensor, negative_slope: f64) -> Result<Tensor> {
    match xs {
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::leaky_relu(t, negative_slope)?)),
    }
}

/// Rotary embedding, the halves rotated (`[batch, heads, seq, dim]`, `cos` and `sin` `[seq, dim / 2]`).
#[inline]
pub fn rope(xs: &Tensor, cos: &Tensor, sin: &Tensor) -> Result<Tensor> {
    match (xs, cos, sin) {
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) => {
            Ok(Tensor::Candle(candle_nn::rotary_emb::rope(x, c, s)?))
        }
    }
}

/// Rotary embedding, interleaved pairs rotated.
#[inline]
pub fn rope_i(xs: &Tensor, cos: &Tensor, sin: &Tensor) -> Result<Tensor> {
    match (xs, cos, sin) {
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) => {
            Ok(Tensor::Candle(candle_nn::rotary_emb::rope_i(x, c, s)?))
        }
    }
}
