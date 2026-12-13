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

/// A function of one tensor, candle_nn's `$candle`; `$facade`, this module's function of it, runs it on the host where
/// candle's GPU lacks the kernels.
macro_rules! of_one {
    ($xs:ident, $candle:path, $facade:ident ( $($arg:expr),* )) => {
        match $xs {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[$xs], |h| $facade(&h[0], $($arg),*)),
            Tensor(t) => Ok(Tensor($candle(t, $($arg),*)?)),
        }
    };
}

/// A convolution's kernel as candle's Metal takes it: candle 0.11.1's Metal `conv1d` and `conv2d` copy a kernel that is
/// not contiguous and then multiply by the original (`metal_backend`, the im2col path), so on Metal one is made
/// contiguous first; elsewhere it is passed as it is.
fn metal_kernel(w: &candle_core::Tensor) -> candle_core::Result<std::borrow::Cow<'_, candle_core::Tensor>> {
    if w.device().is_metal() && !w.is_contiguous() {
        Ok(std::borrow::Cow::Owned(w.contiguous()?))
    } else {
        Ok(std::borrow::Cow::Borrowed(w))
    }
}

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
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor(x), Tensor(w)) if super::gpu_lacks(&[x, w]) => super::on_candle_host(&[self, kernel], |h| {
                h[0].conv1d(&h[1], padding, stride, dilation, groups)
            }),
            (Tensor(x), Tensor(w)) => Ok(Tensor(x.conv1d(
                &*metal_kernel(w)?,
                padding,
                stride,
                dilation,
                groups,
            )?)),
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
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor(x), Tensor(w)) if super::gpu_lacks(&[x, w]) => super::on_candle_host(&[self, kernel], |h| {
                h[0].conv2d(&h[1], padding, stride, dilation, groups)
            }),
            (Tensor(x), Tensor(w)) => Ok(Tensor(x.conv2d(
                &*metal_kernel(w)?,
                padding,
                stride,
                dilation,
                groups,
            )?)),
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
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor(x), Tensor(w)) if super::gpu_lacks(&[x, w]) => super::on_candle_host(&[self, kernel], |h| {
                h[0].conv_transpose1d(&h[1], padding, output_padding, stride, dilation, groups)
            }),
            (Tensor(x), Tensor(w)) => Ok(Tensor(x.conv_transpose1d(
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
    of_one!(xs, candle_nn::ops::softmax, softmax(dim))
}

/// Softmax along the last dim, fused (the input contiguous).
#[inline]
pub fn softmax_last_dim(xs: &Tensor) -> Result<Tensor> {
    match xs {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        Tensor(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[xs], |h| softmax_last_dim(&h[0])),
        Tensor(t) => Ok(Tensor(candle_nn::ops::softmax_last_dim(t)?)),
    }
}

/// Log-softmax along `dim`.
#[inline]
pub fn log_softmax<I: Dim>(xs: &Tensor, dim: I) -> Result<Tensor> {
    of_one!(xs, candle_nn::ops::log_softmax, log_softmax(dim))
}

/// RMS norm over the last dim, scaled by `alpha`.
#[inline]
pub fn rms_norm(xs: &Tensor, alpha: &Tensor, eps: f32) -> Result<Tensor> {
    match (xs, alpha) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor(x), Tensor(a)) if super::gpu_lacks(&[x, a]) => {
            super::on_candle_host(&[xs, alpha], |h| rms_norm(&h[0], &h[1], eps))
        }
        (Tensor(x), Tensor(a)) => Ok(Tensor(candle_nn::ops::rms_norm(x, a, eps)?)),
    }
}

/// Layer norm over the last dim, scaled by `alpha` and shifted by `beta`.
#[inline]
pub fn layer_norm(xs: &Tensor, alpha: &Tensor, beta: &Tensor, eps: f32) -> Result<Tensor> {
    match (xs, alpha, beta) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor(x), Tensor(a), Tensor(b)) if super::gpu_lacks(&[x, a, b]) => {
            super::on_candle_host(&[xs, alpha, beta], |h| layer_norm(&h[0], &h[1], &h[2], eps))
        }
        (Tensor(x), Tensor(a), Tensor(b)) => Ok(Tensor(candle_nn::ops::layer_norm(x, a, b, eps)?)),
    }
}

#[inline]
pub fn sigmoid(xs: &Tensor) -> Result<Tensor> {
    of_one!(xs, candle_nn::ops::sigmoid, sigmoid())
}

#[inline]
pub fn leaky_relu(xs: &Tensor, negative_slope: f64) -> Result<Tensor> {
    of_one!(xs, candle_nn::ops::leaky_relu, leaky_relu(negative_slope))
}

/// Rotary embedding, the halves rotated (`[batch, heads, seq, dim]`, `cos` and `sin` `[seq, dim / 2]`).
#[inline]
pub fn rope(xs: &Tensor, cos: &Tensor, sin: &Tensor) -> Result<Tensor> {
    match (xs, cos, sin) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor(x), Tensor(c), Tensor(s)) if super::gpu_lacks(&[x, c, s]) => {
            super::on_candle_host(&[xs, cos, sin], |h| rope(&h[0], &h[1], &h[2]))
        }
        (Tensor(x), Tensor(c), Tensor(s)) => Ok(Tensor(candle_nn::rotary_emb::rope(x, c, s)?)),
    }
}

/// Rotary embedding, interleaved pairs rotated.
#[inline]
pub fn rope_i(xs: &Tensor, cos: &Tensor, sin: &Tensor) -> Result<Tensor> {
    match (xs, cos, sin) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor(x), Tensor(c), Tensor(s)) if super::gpu_lacks(&[x, c, s]) => {
            super::on_candle_host(&[xs, cos, sin], |h| rope_i(&h[0], &h[1], &h[2]))
        }
        (Tensor(x), Tensor(c), Tensor(s)) => Ok(Tensor(candle_nn::rotary_emb::rope_i(x, c, s)?)),
    }
}
