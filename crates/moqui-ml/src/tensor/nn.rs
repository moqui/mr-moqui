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
//! candle_nn (softmax, log-softmax, the norms, sigmoid, leaky ReLU, rotary embeddings), with candle_nn's names. On
//! Burn they are Burn's own (matmul, the convolutions, softmax, sigmoid) or composed of the facade's operations.

#[cfg(feature = "burn")]
use super::Error;
use super::{Dim, Result, Tensor};

/// A function of one tensor, candle_nn's on candle and the Burn arm's of the same name on Burn.
macro_rules! of_one {
    ($xs:ident, $candle:path, $burn:ident ( $($arg:expr),* )) => {
        match $xs {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[$xs], |h| $burn(&h[0], $($arg),*)),
            Tensor::Candle(t) => Ok(Tensor::Candle($candle(t, $($arg),*)?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[$xs], |h| $burn(&h[0], $($arg),*)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.$burn($($arg),*)?)),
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
            (Tensor::Candle(x), Tensor::Candle(w)) if super::gpu_lacks(&[x, w]) => {
                super::on_candle_host(&[self, kernel], |h| {
                    h[0].conv1d(&h[1], padding, stride, dilation, groups)
                })
            }
            (Tensor::Candle(x), Tensor::Candle(w)) => Ok(Tensor::Candle(x.conv1d(
                &*metal_kernel(w)?,
                padding,
                stride,
                dilation,
                groups,
            )?)),
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) if x.is_empty() || w.is_empty() => {
                super::on_host(&[self, kernel], |h| {
                    h[0].conv1d(&h[1], padding, stride, dilation, groups)
                })
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) => Ok(Tensor::Burn(x.conv1d(w, padding, stride, dilation, groups)?)),
            #[cfg(feature = "burn")]
            (a, b) => Err(Error::mixed("conv1d", &[a, b])),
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
            (Tensor::Candle(x), Tensor::Candle(w)) if super::gpu_lacks(&[x, w]) => {
                super::on_candle_host(&[self, kernel], |h| {
                    h[0].conv2d(&h[1], padding, stride, dilation, groups)
                })
            }
            (Tensor::Candle(x), Tensor::Candle(w)) => Ok(Tensor::Candle(x.conv2d(
                &*metal_kernel(w)?,
                padding,
                stride,
                dilation,
                groups,
            )?)),
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) if x.is_empty() || w.is_empty() => {
                super::on_host(&[self, kernel], |h| {
                    h[0].conv2d(&h[1], padding, stride, dilation, groups)
                })
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) => Ok(Tensor::Burn(x.conv2d(w, padding, stride, dilation, groups)?)),
            #[cfg(feature = "burn")]
            (a, b) => Err(Error::mixed("conv2d", &[a, b])),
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
            (Tensor::Candle(x), Tensor::Candle(w)) if super::gpu_lacks(&[x, w]) => {
                super::on_candle_host(&[self, kernel], |h| {
                    h[0].conv_transpose1d(&h[1], padding, output_padding, stride, dilation, groups)
                })
            }
            (Tensor::Candle(x), Tensor::Candle(w)) => Ok(Tensor::Candle(x.conv_transpose1d(
                w,
                padding,
                output_padding,
                stride,
                dilation,
                groups,
            )?)),
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) if x.is_empty() || w.is_empty() => {
                super::on_host(&[self, kernel], |h| {
                    h[0].conv_transpose1d(&h[1], padding, output_padding, stride, dilation, groups)
                })
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(x), Tensor::Burn(w)) => Ok(Tensor::Burn(x.conv_transpose1d(
                w,
                padding,
                output_padding,
                stride,
                dilation,
                groups,
            )?)),
            #[cfg(feature = "burn")]
            (a, b) => Err(Error::mixed("conv_transpose1d", &[a, b])),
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
        Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[xs], |h| softmax_last_dim(&h[0])),
        Tensor::Candle(t) => Ok(Tensor::Candle(candle_nn::ops::softmax_last_dim(t)?)),
        #[cfg(feature = "burn")]
        Tensor::Burn(t) if t.is_empty() => super::on_host(&[xs], |h| softmax_last_dim(&h[0])),
        #[cfg(feature = "burn")]
        Tensor::Burn(t) => Ok(Tensor::Burn(t.softmax(super::D::Minus1)?)),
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
        (Tensor::Candle(x), Tensor::Candle(a)) if super::gpu_lacks(&[x, a]) => {
            super::on_candle_host(&[xs, alpha], |h| rms_norm(&h[0], &h[1], eps))
        }
        (Tensor::Candle(x), Tensor::Candle(a)) => Ok(Tensor::Candle(candle_nn::ops::rms_norm(x, a, eps)?)),
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(a)) if x.is_empty() || a.is_empty() => {
            super::on_host(&[xs, alpha], |h| rms_norm(&h[0], &h[1], eps))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(a)) => Ok(Tensor::Burn(x.rms_norm(a, eps)?)),
        #[cfg(feature = "burn")]
        (a, b) => Err(Error::mixed("rms_norm", &[a, b])),
    }
}

/// Layer norm over the last dim, scaled by `alpha` and shifted by `beta`.
#[inline]
pub fn layer_norm(xs: &Tensor, alpha: &Tensor, beta: &Tensor, eps: f32) -> Result<Tensor> {
    match (xs, alpha, beta) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor::Candle(x), Tensor::Candle(a), Tensor::Candle(b)) if super::gpu_lacks(&[x, a, b]) => {
            super::on_candle_host(&[xs, alpha, beta], |h| layer_norm(&h[0], &h[1], &h[2], eps))
        }
        (Tensor::Candle(x), Tensor::Candle(a), Tensor::Candle(b)) => {
            Ok(Tensor::Candle(candle_nn::ops::layer_norm(x, a, b, eps)?))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(a), Tensor::Burn(b)) if x.is_empty() || a.is_empty() || b.is_empty() => {
            super::on_host(&[xs, alpha, beta], |h| layer_norm(&h[0], &h[1], &h[2], eps))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(a), Tensor::Burn(b)) => Ok(Tensor::Burn(x.layer_norm(a, b, eps)?)),
        #[cfg(feature = "burn")]
        _ => Err(Error::mixed("layer_norm", &[xs, alpha, beta])),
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
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) if super::gpu_lacks(&[x, c, s]) => {
            super::on_candle_host(&[xs, cos, sin], |h| rope(&h[0], &h[1], &h[2]))
        }
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) => {
            Ok(Tensor::Candle(candle_nn::rotary_emb::rope(x, c, s)?))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(c), Tensor::Burn(s)) if x.is_empty() || c.is_empty() || s.is_empty() => {
            super::on_host(&[xs, cos, sin], |h| rope(&h[0], &h[1], &h[2]))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(c), Tensor::Burn(s)) => Ok(Tensor::Burn(x.rope(c, s, false)?)),
        #[cfg(feature = "burn")]
        _ => Err(Error::mixed("rope", &[xs, cos, sin])),
    }
}

/// Rotary embedding, interleaved pairs rotated.
#[inline]
pub fn rope_i(xs: &Tensor, cos: &Tensor, sin: &Tensor) -> Result<Tensor> {
    match (xs, cos, sin) {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) if super::gpu_lacks(&[x, c, s]) => {
            super::on_candle_host(&[xs, cos, sin], |h| rope_i(&h[0], &h[1], &h[2]))
        }
        (Tensor::Candle(x), Tensor::Candle(c), Tensor::Candle(s)) => {
            Ok(Tensor::Candle(candle_nn::rotary_emb::rope_i(x, c, s)?))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(c), Tensor::Burn(s)) if x.is_empty() || c.is_empty() || s.is_empty() => {
            super::on_host(&[xs, cos, sin], |h| rope_i(&h[0], &h[1], &h[2]))
        }
        #[cfg(feature = "burn")]
        (Tensor::Burn(x), Tensor::Burn(c), Tensor::Burn(s)) => Ok(Tensor::Burn(x.rope(c, s, true)?)),
        #[cfg(feature = "burn")]
        _ => Err(Error::mixed("rope_i", &[xs, cos, sin])),
    }
}

/// Burn's own scaled dot-product attention, `softmax(q @ k.T * scale) @ v` over `[batch, heads, seq, dim]` with as
/// many key/value heads as query heads, bottom-right causal when `causal`, `scale` `1 / sqrt(dim)` when `None`: `None`
/// on candle, whose attention is composed by the caller (`ops::attention`). On a GPU Burn's fused (flash) kernel takes
/// only the default scale (burn-cubecl sends a given one to its composed fallback); on Flex it is composed. A row with
/// every key masked gives zeros, not an even row: the caller sends none.
#[inline]
pub fn burn_attention(q: &Tensor, k: &Tensor, v: &Tensor, scale: Option<f64>, causal: bool) -> Result<Option<Tensor>> {
    match (q, k, v) {
        #[cfg(feature = "burn")]
        (Tensor::Burn(q), Tensor::Burn(k), Tensor::Burn(v)) if !(q.is_empty() || k.is_empty() || v.is_empty()) => {
            Ok(Some(Tensor::Burn(q.attention(k, v, scale, causal)?)))
        }
        _ => {
            let _ = (scale, causal);
            Ok(None)
        }
    }
}
