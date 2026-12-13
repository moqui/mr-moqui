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

//! `linear` (plans/archive/Machine-Learning.md §2.1.3, "When a script is too slow"; §2.1.2, `F.linear`, `nn.Linear`):
//! `x @ w.T + b` with PyTorch's `(out, in)` weight, and a path of its own for a few rows of f32 on the CPU.
//!
//! A decoder step multiplies one row (a token) by each weight. candle's matmul (gemm) runs such a `(1, k) x (k, n)`
//! product at 23 to 43 GB/s of weights on an M1 Pro, where a dot product per weight row, the rows split over the
//! compute pool, runs at 95 to 150 GB/s, which is near what the memory gives (tests/decoder_bench.rs): the step is
//! bound by reading the weights, and gemm's packing and blocking only pay for many rows. So up to [`FEW_ROWS`] rows of
//! input go by rows of the weight here, and more go to candle. [`linear_many`] runs several weights of one input (a
//! layer's query, key and value; its gate and up projections) in one pass over the pool, without concatenating the
//! weights, which are a shared checkpoint's.
//!
//! The row path takes a dense f32 weight in its own `(out, in)` layout (a checkpoint's, as loaded, is), an f32 input and
//! any bias; anything else (half precision, a quantized weight, a GPU) goes to candle as before. The sums are in
//! another order than gemm's, so the results agree to f32 rounding, not bit for bit.
//!
//! Two candle escapes (plans/ML-Burn-Engine.md §2): the row path reads candle's CPU storage, and a quantized weight is
//! candle's `QMatMul` ([`LinearWeight::Quantized`]).

use candle_core::quantized::QMatMul;
use candle_core::{CpuStorage, Module as _, Storage};
use rayon::prelude::*;

use crate::error::{Error, OpContext, Result};
use crate::tensor::{self, DType, Device, Tensor};

const OP: &str = "linear";

/// The most rows of input (all dims but the last, multiplied) the row path takes.
pub const FEW_ROWS: usize = 4;

/// Weight rows per task on the compute pool.
const ROWS_PER_TASK: usize = 16;

/// Below this many multiply-adds in all the rows are computed on the calling thread.
const PARALLEL_FROM: usize = 1 << 16;

/// A linear layer's weight, `(out, in)`: a dense tensor, or a quantized one.
#[derive(Debug, Clone)]
pub enum LinearWeight {
    Dense(Tensor),
    /// A GGUF's block-quantized weight as candle multiplies it (the candle escape: another engine dequantizes it at
    /// load, plans/ML-Burn-Engine.md §2, Weights, and has only `Dense`).
    Quantized(QuantizedWeight),
}

/// candle's `QMatMul` of a weight that is not a plain dense tensor (a block-quantized one, or candle's f16 form): only
/// [`LinearWeight::from_qmatmul`] makes one, which takes a dense `QMatMul::Tensor` to [`LinearWeight::Dense`] and so
/// through the dense checks.
#[derive(Debug, Clone)]
pub struct QuantizedWeight(QMatMul);

impl QuantizedWeight {
    /// candle's `QMatMul`.
    pub fn as_qmatmul(&self) -> &QMatMul {
        &self.0
    }
}

impl LinearWeight {
    /// candle's `QMatMul` as a linear weight: one candle made dense (a GGUF's f32 or f16 tensor) is [`Self::Dense`].
    pub fn from_qmatmul(q: QMatMul) -> tensor::Result<Self> {
        match q {
            QMatMul::Tensor(t) => Ok(LinearWeight::Dense(Tensor::from_candle(t)?)),
            q => Ok(LinearWeight::Quantized(QuantizedWeight(q))),
        }
    }
}

/// A weight and its optional bias, `(out, in)` and `(out,)`.
#[derive(Debug, Clone)]
pub struct Linear {
    pub weight: LinearWeight,
    pub bias: Option<Tensor>,
}

impl Linear {
    pub fn new(weight: LinearWeight, bias: Option<Tensor>) -> Self {
        Linear { weight, bias }
    }

    /// A dense weight.
    pub fn dense(weight: Tensor, bias: Option<Tensor>) -> Self {
        Linear {
            weight: LinearWeight::Dense(weight),
            bias,
        }
    }

    /// The bytes of a weight that is not a dense tensor (a block-quantized one, candle's f16 form); 0 for a dense one.
    pub fn quantized_bytes(&self) -> usize {
        match &self.weight {
            LinearWeight::Dense(_) => 0,
            LinearWeight::Quantized(QuantizedWeight(QMatMul::Tensor(t) | QMatMul::TensorF16(t))) => {
                t.elem_count() * t.dtype().size_in_bytes()
            }
            LinearWeight::Quantized(QuantizedWeight(QMatMul::QTensor(q))) => q.storage_size_in_bytes(),
        }
    }

    /// The dense weight, when it is one.
    pub fn dense_weight(&self) -> Option<&Tensor> {
        match &self.weight {
            LinearWeight::Dense(t) => Some(t),
            LinearWeight::Quantized(_) => None,
        }
    }

    /// The weight's `(out, in)` features, quantized or not.
    pub fn features(&self) -> (usize, usize) {
        let dims: Vec<usize> = match &self.weight {
            LinearWeight::Dense(t) => t.dims().to_vec(),
            LinearWeight::Quantized(QuantizedWeight(QMatMul::Tensor(t) | QMatMul::TensorF16(t))) => t.dims().to_vec(),
            LinearWeight::Quantized(QuantizedWeight(QMatMul::QTensor(q))) => q.shape().dims().to_vec(),
        };
        match dims.as_slice() {
            [out, inp] => (*out, *inp),
            _ => (0, 0),
        }
    }

    /// The layer of only the output features `ids` (a vocabulary's few rows of an output head): a dense weight's rows
    /// selected, a block-quantized one's rows taken as they are (each row is whole blocks), and the bias's.
    pub fn rows(&self, ids: &[u32]) -> Result<Linear> {
        let op = "linear rows";
        let (out, _) = self.features();
        if let Some(&bad) = ids.iter().find(|&&i| i as usize >= out) {
            return Err(Error::invalid(op, format!("row {bad} of a layer of {out} outputs")));
        }
        let select = |t: &Tensor| -> Result<Tensor> {
            // the index made where the weight is (a Burn weight's device is Burn's)
            let index = Tensor::from_slice(ids, ids.len(), &t.device()).map_err(|e| Error::op(op, &[], e))?;
            t.index_select(&index, 0)
                .map_err(|e| Error::op(op, &[("weight", t)], e))
        };
        let weight = match &self.weight {
            LinearWeight::Dense(w) => LinearWeight::Dense(select(w)?),
            LinearWeight::Quantized(QuantizedWeight(QMatMul::Tensor(t))) => {
                let t = Tensor::from_candle(t.clone()).map_err(|e| Error::op(op, &[], e))?;
                LinearWeight::Dense(select(&t)?)
            }
            // candle's f16 form stays one, so it takes an input of any float dtype and gives the input's, as before
            LinearWeight::Quantized(QuantizedWeight(QMatMul::TensorF16(t))) => {
                let t = Tensor::from_candle(t.clone()).map_err(|e| Error::op(op, &[], e))?;
                let rows = select(&t)?;
                let Some(rows) = rows.as_candle() else {
                    return Err(Error::invalid(op, "candle's f16 weight's rows are not candle's"));
                };
                LinearWeight::Quantized(QuantizedWeight(QMatMul::TensorF16(rows.clone())))
            }
            LinearWeight::Quantized(QuantizedWeight(QMatMul::QTensor(q))) => {
                let q = quantized_rows(q, ids).map_err(|e| Error::op(op, &[], e))?;
                LinearWeight::from_qmatmul(
                    QMatMul::from_arc(std::sync::Arc::new(q)).map_err(|e| Error::op(op, &[], e))?,
                )
                .map_err(|e| Error::op(op, &[], e))?
            }
        };
        let bias = self.bias.as_ref().map(&select).transpose()?;
        Ok(Linear { weight, bias })
    }

    /// `x @ w.T + b` over the last dim of `x`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        Ok(linear_many(x, &[self])?.remove(0))
    }

    /// `residual + (x @ w.T + b)`, `residual` of the result's shape: on a Vulkan GPU, a quantized weight with no bias
    /// over a few rows of f32 (a decode step) adds the residual as its product is stored (candle's
    /// `QMatMul::forward_add`, one dispatch where two take it otherwise); else the product, then the sum.
    pub fn forward_add(&self, x: &Tensor, residual: &Tensor) -> Result<Tensor> {
        if let (LinearWeight::Quantized(QuantizedWeight(q)), None) = (&self.weight, &self.bias) {
            if let (Some(xc), Some(rc)) = (x.as_candle(), residual.as_candle()) {
                if xc.device().is_vulkan() && xc.rank() >= 2 && xc.is_contiguous() {
                    let operands = [("input", x), ("residual", residual)];
                    let y = q.forward_add(xc, rc).map_err(|err| Error::op(OP, &operands, err))?;
                    return Tensor::from_candle(y).op(OP, &operands);
                }
            }
        }
        let y = self.forward(x)?;
        residual
            .add(&y)
            .map_err(|err| Error::op(OP, &[("input", x), ("residual", residual)], err))
    }
}

/// Rows `ids` of a block-quantized `(out, in)` weight, their bytes copied as they are: a row of `in` features is
/// `in / block` blocks.
fn quantized_rows(
    q: &candle_core::quantized::QTensor,
    ids: &[u32],
) -> candle_core::Result<candle_core::quantized::QTensor> {
    let dtype = q.dtype();
    let dims = q.shape().dims();
    let [_, inp] = dims else {
        candle_core::bail!("a quantized weight of {} dims, not 2", dims.len())
    };
    if !inp.is_multiple_of(dtype.block_size()) {
        candle_core::bail!("{inp} features are not whole blocks of {}", dtype.block_size())
    }
    let row = inp / dtype.block_size() * dtype.type_size();
    let data = q.data()?;
    let mut bytes = Vec::with_capacity(row * ids.len());
    for &i in ids {
        let at = i as usize * row;
        bytes.extend_from_slice(&data[at..at + row]);
    }
    candle_core::quantized::ggml_file::qtensor_from_ggml(dtype, &bytes, vec![ids.len(), *inp], &q.device())
}

/// `F.linear(x, w, b)`: `x (..., in)`, `w (out, in)`, `b (out,)`, giving `(..., out)`.
pub fn linear(x: &Tensor, w: &Tensor, b: Option<&Tensor>) -> Result<Tensor> {
    Linear::dense(w.clone(), b.cloned()).forward(x)
}

/// Each layer of `layers` applied to `x`, in one pass over the compute pool when the row path takes them all.
pub fn linear_many(x: &Tensor, layers: &[&Linear]) -> Result<Vec<Tensor>> {
    if let Some(out) = few_rows(x, layers)? {
        return Ok(out);
    }
    layers.iter().map(|l| with_candle(x, l)).collect()
}

/// The checks and the engine's product, as `nn.Linear` has always computed it.
fn with_candle(x: &Tensor, l: &Linear) -> Result<Tensor> {
    let operands = [("input", x)];
    let e = |err: tensor::Error| Error::op(OP, &operands, err);
    let y = match &l.weight {
        LinearWeight::Dense(w) => {
            check(x, w)?;
            let xin = if x.dtype() == w.dtype() {
                x.clone()
            } else {
                x.to_dtype(w.dtype()).map_err(e)?
            };
            dense_product(&xin, w).map_err(e)?
        }
        // the candle escape: candle's quantized multiply (a Burn input meets none: Burn's loads are dense)
        LinearWeight::Quantized(QuantizedWeight(q)) => {
            let Some(xc) = x.as_candle() else {
                return Err(e(tensor::Error::msg(format!(
                    "a quantized weight is candle's, and a {} tensor does not meet it",
                    x.engine()
                ))));
            };
            // candle's quantized kernels read their input contiguous (a transposed one is refused) and of rank 2 or
            // more (a vector is a row of one)
            let vector = xc.rank() == 1;
            let xc = if vector { xc.unsqueeze(0) } else { Ok(xc.clone()) }
                .and_then(|x| x.contiguous())
                .map_err(|err| e(err.into()))?;
            let y = q.forward(&xc).map_err(|err| e(err.into()))?;
            let y = if vector {
                y.squeeze(0).map_err(|err| e(err.into()))?
            } else {
                y
            };
            Tensor::from_candle(y).map_err(e)?
        }
    };
    match &l.bias {
        Some(b) => y.broadcast_add(&b.to_dtype(y.dtype()).map_err(e)?).map_err(e),
        None => Ok(y),
    }
}

/// `x @ w.T` as candle's `QMatMul::Tensor` computes it: the weight broadcast over a batch of three or four dims.
fn dense_product(x: &Tensor, w: &Tensor) -> tensor::Result<Tensor> {
    let w = match *x.dims() {
        [b1, b2, _, _] => w.broadcast_left((b1, b2))?.t()?,
        [bsize, _, _] => w.broadcast_left(bsize)?.t()?,
        // a vector is one row, as PyTorch's linear takes it
        [_] => return x.unsqueeze(0)?.matmul(&w.t()?)?.squeeze(0),
        _ => w.t()?,
    };
    x.matmul(&w)
}

/// A weight of two dims whose in features are the input's last dim.
fn check(x: &Tensor, w: &Tensor) -> Result<()> {
    let operands = [("input", x), ("weight", w)];
    if w.rank() != 2 || x.rank() == 0 || x.dims()[x.rank() - 1] != w.dims()[1] {
        return Err(Error::op(
            OP,
            &operands,
            "the weight must be (out, in) with the input's last dim as in",
        ));
    }
    Ok(())
}

/// A tensor's elements as an f32 slice, when it is a contiguous f32 tensor on the CPU (candle's storage read).
fn with_f32<R>(t: &candle_core::Tensor, f: impl FnOnce(&[f32]) -> R) -> Option<R> {
    let (storage, layout) = t.storage_and_layout();
    let Storage::Cpu(CpuStorage::F32(data)) = &*storage else {
        return None;
    };
    let (start, end) = layout.contiguous_offsets()?;
    Some(f(&data[start..end]))
}

/// The row path, or `None` when it does not take these operands (then candle's product is the one to use, and the one
/// to name a wrong operand).
pub fn few_rows(x: &Tensor, layers: &[&Linear]) -> Result<Option<Vec<Tensor>>> {
    if x.dtype() != DType::F32
        || x.as_candle().is_none_or(|c| !c.device().is_cpu())
        || x.rank() == 0
        || layers.is_empty()
    {
        return Ok(None);
    }
    let dims = x.dims();
    let inner = dims[dims.len() - 1];
    let rows: usize = dims[..dims.len() - 1].iter().product();
    if rows == 0 || rows > FEW_ROWS || inner == 0 {
        return Ok(None);
    }
    let mut weights = Vec::with_capacity(layers.len());
    for l in layers {
        match l.dense_weight() {
            Some(Tensor::Candle(w))
                if w.dtype() == candle_core::DType::F32
                    && w.device().is_cpu()
                    && w.is_contiguous()
                    && w.rank() == 2
                    && w.dims()[1] == inner =>
            {
                weights.push(w);
            }
            _ => return Ok(None),
        }
    }
    let operands = [("input", x)];
    let e = |err: tensor::Error| Error::op(OP, &operands, err);
    let x = x.contiguous().map_err(e)?;
    let outs: Vec<usize> = weights.iter().map(|w| w.dims()[0]).collect();
    let Some(xc) = x.as_candle() else {
        return Ok(None);
    };
    let Some(products) = with_f32(xc, |xs| products(xs, rows, inner, &weights, &outs)) else {
        return Ok(None);
    };
    let Some(mut products) = products else {
        return Ok(None);
    };
    let mut result = Vec::with_capacity(layers.len());
    for (i, l) in layers.iter().enumerate() {
        let y = std::mem::take(&mut products[i]);
        let n = outs[i];
        let y = if rows > 1 { transpose(&y, n, rows) } else { y };
        let mut shape = dims.to_vec();
        let last = shape.len() - 1;
        shape[last] = n;
        let mut t = Tensor::from_vec(y, shape, &Device::Cpu).map_err(e)?;
        if let Some(b) = &l.bias {
            t = t.broadcast_add(&b.to_dtype(DType::F32).map_err(e)?).map_err(e)?;
        }
        result.push(t);
    }
    Ok(Some(result))
}

/// The products of `rows` rows of `x` with each weight, each as `(out, rows)`; `None` if a weight is not a contiguous
/// f32 tensor on the CPU after all.
fn products(
    x: &[f32],
    rows: usize,
    inner: usize,
    weights: &[&candle_core::Tensor],
    outs: &[usize],
) -> Option<Vec<Vec<f32>>> {
    let guards: Vec<_> = weights.iter().map(|w| w.storage_and_layout()).collect();
    let mut slices = Vec::with_capacity(guards.len());
    for (storage, layout) in &guards {
        let Storage::Cpu(CpuStorage::F32(data)) = &**storage else {
            return None;
        };
        let (start, end) = layout.contiguous_offsets()?;
        slices.push(&data[start..end]);
    }
    let mut buffers: Vec<Vec<f32>> = outs.iter().map(|&n| vec![0f32; n * rows]).collect();
    let work: usize = outs.iter().sum::<usize>() * inner * rows;
    // (weight, its first row, the outputs of its rows): one task per ROWS_PER_TASK rows of every weight
    let mut tasks = Vec::new();
    for (i, buffer) in buffers.iter_mut().enumerate() {
        for (c, chunk) in buffer.chunks_mut(ROWS_PER_TASK * rows).enumerate() {
            tasks.push((i, c * ROWS_PER_TASK, chunk));
        }
    }
    let run = |(i, first, chunk): (usize, usize, &mut [f32])| {
        let w = slices[i];
        for (j, out) in chunk.chunks_mut(rows).enumerate() {
            let r = first + j;
            let wr = &w[r * inner..(r + 1) * inner];
            for (k, v) in out.iter_mut().enumerate() {
                *v = dot(&x[k * inner..(k + 1) * inner], wr);
            }
        }
    };
    if work < PARALLEL_FROM {
        tasks.into_iter().for_each(run);
    } else {
        tasks.into_par_iter().for_each(run);
    }
    Some(buffers)
}

/// `(n, rows)` as `(rows, n)`.
fn transpose(y: &[f32], n: usize, rows: usize) -> Vec<f32> {
    let mut out = vec![0f32; n * rows];
    for (r, row) in y.chunks_exact(rows).enumerate() {
        for (k, v) in row.iter().enumerate() {
            out[k * n + r] = *v;
        }
    }
    out
}

/// `a * b + c`: fused where that is one instruction (aarch64, an x86_64 built with FMA), else a multiply and an add,
/// since `f32::mul_add` without the instruction is a call to libm's `fmaf` per element, which also stops the loop
/// from being vectorised.
#[inline(always)]
pub(crate) fn madd(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(any(target_arch = "aarch64", target_feature = "fma"))]
    {
        a.mul_add(b, c)
    }
    #[cfg(not(any(target_arch = "aarch64", target_feature = "fma")))]
    {
        a * b + c
    }
}

/// The dot product of two equal-length slices, in sixteen lanes the compiler vectorises.
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 16;
    let n = a.len().min(b.len());
    let (a_chunks, a_tail) = a[..n].as_chunks::<LANES>();
    let (b_chunks, b_tail) = b[..n].as_chunks::<LANES>();
    let mut acc = [0f32; LANES];
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for i in 0..LANES {
            acc[i] = madd(x[i], y[i], acc[i]);
        }
    }
    let mut sum: f32 = acc.iter().sum();
    for (x, y) in a_tail.iter().zip(b_tail) {
        sum = madd(*x, *y, sum);
    }
    sum
}

#[cfg(test)]
#[path = "linear_tests.rs"]
mod tests;
