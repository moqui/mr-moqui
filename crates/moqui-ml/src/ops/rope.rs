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

//! Rotary position embeddings (plans/Machine-Learning.md §2.1.1; §2.1.2, `F.rope`, ours): the rotation styles in use,
//! on candle-nn's fused kernels.
//!
//! - [`RopeStyle::Half`]: GPT-NeoX's, the pairs `(x[i], x[i + d/2])`, which Hugging Face's `rotate_half` gives and
//!   Qwen3 and Llama use there.
//! - [`RopeStyle::Interleaved`]: GPT-J's and Meta's original Llama, the pairs `(x[2i], x[2i + 1])`.
//!
//! `x` is `(b, heads, seq, head_dim)`. `cos` and `sin` are `(seq, n)` or `(b, seq, n)` in the [`CosSinLayout`] the
//! caller names: one angle per pair (`n = rot/2`, candle's), or Hugging Face's full width (`n = rot`, each half
//! repeated for the half style, each angle twice in a row for the interleaved one). The rotary dims `rot` follow from
//! that; when `rot` is less than `head_dim` (partial rotary, as Phi and StableLM have) the dims after it pass through.

use candle_core::{DType, Device, Tensor, D};

use crate::error::{Error, OpContext, Result};

const OP: &str = "rope";

/// Which dims are rotated together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RopeStyle {
    /// `(x[i], x[i + rot/2])`: GPT-NeoX, Hugging Face's Qwen3 and Llama.
    Half,
    /// `(x[2i], x[2i + 1])`: GPT-J, Meta's Llama.
    Interleaved,
}

/// How `cos` and `sin` are laid out along their last dim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CosSinLayout {
    /// One angle per rotated pair: `rot/2` wide, as [`rope_cos_sin`] makes them.
    #[default]
    Pairs,
    /// Hugging Face's: `rot` wide, `cat(freqs, freqs)` for the half style, `repeat_interleave(freqs, 2)` for the
    /// interleaved one.
    Full,
}

impl RopeStyle {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "half" | "neox" | "gpt-neox" => Ok(RopeStyle::Half),
            "interleaved" | "gptj" | "gpt-j" => Ok(RopeStyle::Interleaved),
            _ => Err(Error::invalid(
                OP,
                format!("unknown rope style '{text}': half or interleaved"),
            )),
        }
    }
}

/// The `cos` and `sin` of each position's angles, `(positions, rot/2)` in `dtype`: angle `p * theta^(-2i/rot)`.
pub fn rope_cos_sin(
    positions: &[u32],
    rot: usize,
    theta: f64,
    dtype: DType,
    device: &Device,
) -> Result<(Tensor, Tensor)> {
    if rot == 0 || !rot.is_multiple_of(2) {
        return Err(Error::invalid(
            "rope_cos_sin",
            format!("rotary dims {rot} must be even and positive"),
        ));
    }
    let half = rot / 2;
    // In f32 as Hugging Face computes its inverse frequencies and angles, so positions far out round alike.
    let inv: Vec<f32> = (0..half)
        .map(|i| (1.0 / theta.powf((2 * i) as f64 / rot as f64)) as f32)
        .collect();
    let mut cos = Vec::with_capacity(positions.len() * half);
    let mut sin = Vec::with_capacity(positions.len() * half);
    for &p in positions {
        for &f in &inv {
            let angle = p as f32 * f;
            cos.push(angle.cos());
            sin.push(angle.sin());
        }
    }
    let shape = (positions.len(), half);
    let build = |v: Vec<f32>| Tensor::from_vec(v, shape, device).and_then(|t| t.to_dtype(dtype));
    let (cos, sin) = (build(cos), build(sin));
    Ok((cos.op("rope_cos_sin", &[])?, sin.op("rope_cos_sin", &[])?))
}

/// Rotates `x` by `cos` and `sin`, laid out as `layout`, in `style`.
pub fn rope(x: &Tensor, cos: &Tensor, sin: &Tensor, style: RopeStyle, layout: CosSinLayout) -> Result<Tensor> {
    let operands = [("input", x), ("cos", cos), ("sin", sin)];
    let fail = |m: String| Error::op(OP, &operands, m);
    let (_b, _h, seq, dim) = x.dims4().op(OP, &operands)?;
    if cos.dims() != sin.dims() {
        return Err(fail("cos and sin must have one shape".to_string()));
    }
    let Some(&width) = cos.dims().last() else {
        return Err(fail("cos must be (seq, n) or (b, seq, n)".to_string()));
    };
    let cs_seq = cos.dims().iter().rev().nth(1).copied().unwrap_or(0);
    if cs_seq != seq {
        return Err(fail(format!(
            "cos and sin have {cs_seq} positions for a sequence of {seq}"
        )));
    }
    let rot = match layout {
        CosSinLayout::Pairs => width * 2,
        CosSinLayout::Full => width,
    };
    if rot == 0 || !rot.is_multiple_of(2) || rot > dim {
        return Err(fail(format!(
            "{rot} rotary dims ({layout:?} cos and sin of {width}) for a head of {dim}"
        )));
    }
    let pairs = |t: &Tensor| -> candle_core::Result<Tensor> {
        match (layout, style) {
            (CosSinLayout::Pairs, _) => Ok(t.clone()),
            (CosSinLayout::Full, RopeStyle::Half) => t.narrow(D::Minus1, 0, rot / 2),
            (CosSinLayout::Full, RopeStyle::Interleaved) => {
                let mut dims = t.dims().to_vec();
                if let Some(last) = dims.last_mut() {
                    *last = rot / 2;
                }
                dims.push(2);
                t.contiguous()?
                    .reshape(dims.as_slice())?
                    .narrow(D::Minus1, 0, 1)?
                    .squeeze(D::Minus1)
            }
        }
    };
    let compute = || -> candle_core::Result<Tensor> {
        let cos = pairs(cos)?.to_dtype(x.dtype())?.contiguous()?;
        let sin = pairs(sin)?.to_dtype(x.dtype())?.contiguous()?;
        let (head, rest) = if rot == dim {
            (x.contiguous()?, None)
        } else {
            (
                x.narrow(D::Minus1, 0, rot)?.contiguous()?,
                Some(x.narrow(D::Minus1, rot, dim - rot)?),
            )
        };
        let rotated = match style {
            RopeStyle::Half => candle_nn::rotary_emb::rope(&head, &cos, &sin)?,
            RopeStyle::Interleaved => candle_nn::rotary_emb::rope_i(&head, &cos, &sin)?,
        };
        match rest {
            Some(rest) => Tensor::cat(&[&rotated, &rest], D::Minus1),
            None => Ok(rotated),
        }
    };
    compute().op(OP, &operands)
}

/// Rotates `x` for positions `offset..offset + seq` with base `theta` (the cos and sin made here).
pub fn rope_at(x: &Tensor, offset: usize, theta: f64, style: RopeStyle) -> Result<Tensor> {
    let (_b, _h, seq, dim) = x.dims4().op(OP, &[("input", x)])?;
    let positions: Vec<u32> = (offset..offset + seq).map(|p| p as u32).collect();
    let (cos, sin) = rope_cos_sin(&positions, dim, theta, DType::F32, x.device())?;
    rope(x, &cos, &sin, style, CosSinLayout::Pairs)
}

#[cfg(test)]
#[path = "rope_tests.rs"]
mod tests;
