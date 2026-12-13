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

//! Ordering and triangles along any dim, which candle has only for the last dim or not at all (plans/archive/Machine-Learning.md
//! §2.1.2, rule 2): `topk`, `sort`, `tril` and `triu`, and `round` with PyTorch's ties to even. The order is found
//! natively over each row; the values are then gathered from the input, so they keep its dtype exactly. Indices are
//! int64, as PyTorch gives them. NaN sorts above every number, as in PyTorch.

use std::cmp::Ordering;

use crate::tensor::{DType, Tensor};

use crate::error::{Error, OpContext, Result};

/// `dim` (negative from the end) as an index into `x`'s dims.
pub fn dim_index(op: &str, x: &Tensor, dim: isize) -> Result<usize> {
    // a 0-d tensor takes dim 0 or -1, as in PyTorch
    let rank = x.rank() as isize;
    let span = rank.max(1);
    let d = if dim < 0 { dim + span } else { dim };
    if d < 0 || d >= span {
        return Err(Error::op(
            op,
            &[("input", x)],
            format!("dim {dim} is out of range for a tensor of rank {rank}"),
        ));
    }
    Ok(d as usize)
}

/// A sort key: floating point values exactly as f64 (NaN above every number, as PyTorch orders them), integers
/// exactly as i64.
trait Key: Copy {
    fn order(self, other: Self) -> Ordering;
}

impl Key for f64 {
    fn order(self, other: f64) -> Ordering {
        match (self.is_nan(), other.is_nan()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => self.partial_cmp(&other).unwrap_or(Ordering::Equal),
        }
    }
}

impl Key for i64 {
    fn order(self, other: i64) -> Ordering {
        self.cmp(&other)
    }
}

/// `x` with `dim` moved last, and the row length.
fn moved(op: &str, x: &Tensor, dim: usize) -> Result<(Tensor, usize)> {
    let operands = [("input", x)];
    let last = x.rank() - 1;
    let moved = x.transpose(dim, last).and_then(|t| t.contiguous()).op(op, &operands)?;
    let n = x.dim(dim).op(op, &operands)?;
    Ok((moved, n))
}

/// The moved tensor's values in row-major order as keys of `T`, converted on the CPU (Metal has no f64 or i64
/// conversions).
fn keys<T: crate::tensor::WithDType>(op: &str, x: &Tensor, moved: &Tensor, dtype: DType) -> Result<Vec<T>> {
    moved
        .flatten_all()
        .and_then(|t| t.to_device(&t.device().host()))
        .and_then(|t| t.to_dtype(dtype))
        .and_then(|t| t.to_vec1())
        .op(op, &[("input", x)])
}

/// For each row of `n` keys, the indices of its first `k` in order (`k == n` sorts the row): by `cmp`, ties by index.
fn rank_rows<T: Key>(data: &[T], n: usize, k: usize, cmp: impl Fn(T, T) -> Ordering, keep_order: bool) -> Vec<i64> {
    let mut idx = Vec::with_capacity(data.len() / n.max(1) * k);
    if n == 0 {
        return idx;
    }
    let mut row_idx: Vec<usize> = Vec::with_capacity(n);
    for row in data.chunks(n) {
        row_idx.clear();
        row_idx.extend(0..n);
        let by = |a: &usize, b: &usize| cmp(row[*a], row[*b]).then(a.cmp(b));
        if k > 0 && k < n {
            row_idx.select_nth_unstable_by(k - 1, by);
        }
        let top = &mut row_idx[..k];
        if keep_order {
            top.sort_unstable();
        } else {
            top.sort_by(by);
        }
        idx.extend(top.iter().map(|&i| i as i64));
    }
    idx
}

/// [`rank_rows`] over `x`'s keys along the moved dim, exact for its dtype.
fn rank(
    op: &str,
    x: &Tensor,
    moved: &Tensor,
    n: usize,
    k: usize,
    descending: bool,
    keep_order: bool,
) -> Result<Vec<i64>> {
    if x.dtype().is_float() {
        let data = keys::<f64>(op, x, moved, DType::F64)?;
        Ok(rank_rows(
            &data,
            n,
            k,
            |a, b| if descending { b.order(a) } else { a.order(b) },
            keep_order,
        ))
    } else {
        let data = keys::<i64>(op, x, moved, DType::I64)?;
        Ok(rank_rows(
            &data,
            n,
            k,
            |a, b| if descending { b.order(a) } else { a.order(b) },
            keep_order,
        ))
    }
}

/// The index tensor `(.., k)` of the moved layout, put back with `dim` where it was, and the values gathered by it. The
/// gather runs on the CPU (Metal's takes no int64 index), and both go back to `x`'s device.
fn finish(op: &str, x: &Tensor, dim: usize, moved: &Tensor, idx: Vec<i64>, k: usize) -> Result<(Tensor, Tensor)> {
    let operands = [("input", x)];
    let last = x.rank() - 1;
    let mut dims = moved.dims().to_vec();
    dims[last] = k;
    let host = x.device().host();
    let idx = Tensor::from_vec(idx, dims, &host)
        .and_then(|t| t.transpose(dim, last))
        .and_then(|t| t.contiguous())
        .op(op, &operands)?;
    let values = x
        .to_device(&host)
        .and_then(|t| t.contiguous())
        .and_then(|t| t.gather(&idx, dim))
        .and_then(|t| t.to_device(&x.device()))
        .op(op, &operands)?;
    let idx = idx.to_device(&x.device()).op(op, &operands)?;
    Ok((values, idx))
}

/// `torch.topk(x, k, dim, largest, sorted)`: the `k` largest (or smallest) values along `dim` and their indices
/// (int64). With `sorted` they come largest first (smallest first when not `largest`); otherwise in index order.
pub fn topk(x: &Tensor, k: usize, dim: isize, largest: bool, sorted: bool) -> Result<(Tensor, Tensor)> {
    const OP: &str = "topk";
    if x.rank() == 0 {
        return Err(Error::op(OP, &[("input", x)], "topk of a 0-d tensor"));
    }
    let dim = dim_index(OP, x, dim)?;
    let (moved, n) = moved(OP, x, dim)?;
    if k > n {
        return Err(Error::op(
            OP,
            &[("input", x)],
            format!("k {k} is more than the {n} values along dim {dim}"),
        ));
    }
    let idx = rank(OP, x, &moved, n, k, largest, !sorted)?;
    finish(OP, x, dim, &moved, idx, k)
}

/// `torch.sort(x, dim, descending, stable=True)`: the values along `dim` in order and their indices (int64); equal
/// values keep their index order.
pub fn sort(x: &Tensor, dim: isize, descending: bool) -> Result<(Tensor, Tensor)> {
    const OP: &str = "sort";
    if x.rank() == 0 {
        return Ok((
            x.clone(),
            Tensor::zeros((), DType::I64, &x.device()).op(OP, &[("input", x)])?,
        ));
    }
    let dim = dim_index(OP, x, dim)?;
    let (moved, n) = moved(OP, x, dim)?;
    let idx = rank(OP, x, &moved, n, n, descending, false)?;
    finish(OP, x, dim, &moved, idx, n)
}

/// `torch.cumsum(x, dim)`: running sums along `dim`, accumulated in f64 (candle's multiplies by a `size x size`
/// triangle, too large for a long signal). Floating point inputs keep their dtype; integers give int64, as in PyTorch.
pub fn cumsum(x: &Tensor, dim: isize) -> Result<Tensor> {
    const OP: &str = "cumsum";
    let operands = [("input", x)];
    if x.rank() == 0 {
        return Ok(x.clone());
    }
    let dim = dim_index(OP, x, dim)?;
    let last = x.rank() - 1;
    let moved = x.transpose(dim, last).and_then(|t| t.contiguous()).op(OP, &operands)?;
    let n = x.dim(dim).op(OP, &operands)?;
    let data: Vec<f64> = moved
        .flatten_all()
        .and_then(|t| t.to_device(&t.device().host()))
        .and_then(|t| t.to_dtype(DType::F64))
        .and_then(|t| t.to_vec1())
        .op(OP, &operands)?;
    let mut out = Vec::with_capacity(data.len());
    for row in data.chunks(n.max(1)) {
        let mut sum = 0.0;
        for &v in row {
            sum += v;
            out.push(sum);
        }
    }
    let dtype = if x.dtype().is_float() { x.dtype() } else { DType::I64 };
    Tensor::from_vec(out, moved.dims(), &x.device().host())
        .and_then(|t| t.to_dtype(dtype))
        .and_then(|t| t.to_device(&x.device()))
        .and_then(|t| t.transpose(dim, last))
        .and_then(|t| t.contiguous())
        .op(OP, &operands)
}

/// `torch.tril(x, diagonal)` (`upper` false) or `torch.triu(x, diagonal)` (`upper` true) over the last two dims.
pub fn triangle(x: &Tensor, diagonal: i64, upper: bool) -> Result<Tensor> {
    let op = if upper { "triu" } else { "tril" };
    let operands = [("input", x)];
    let rank = x.rank();
    if rank < 2 {
        return Err(Error::op(op, &operands, "the input must have at least 2 dims"));
    }
    let (rows, cols) = (x.dims()[rank - 2], x.dims()[rank - 1]);
    let mut mask = Vec::with_capacity(rows * cols);
    for i in 0..rows as i64 {
        for j in 0..cols as i64 {
            let keep = if upper { j >= i + diagonal } else { j <= i + diagonal };
            mask.push(u8::from(keep));
        }
    }
    let mask = Tensor::from_vec(mask, (rows, cols), &x.device())
        .and_then(|m| m.broadcast_as(x.dims()))
        .op(op, &operands)?;
    let zeros = x.zeros_like().op(op, &operands)?;
    mask.where_cond(x, &zeros).op(op, &operands)
}

/// `torch.round(x)`: to the nearest integer, ties to even (candle's `round` takes ties away from zero). Integer
/// tensors are given back as they are.
pub fn round_half_even(x: &Tensor) -> Result<Tensor> {
    const OP: &str = "round";
    let operands = [("input", x)];
    match x.dtype() {
        DType::F64 => {
            let v: Vec<f64> = x
                .flatten_all()
                .and_then(|t| t.to_device(&t.device().host()))
                .and_then(|t| t.to_vec1())
                .op(OP, &operands)?;
            let v: Vec<f64> = v.into_iter().map(f64::round_ties_even).collect();
            Tensor::from_vec(v, x.dims(), &x.device()).op(OP, &operands)
        }
        DType::F32 | DType::F16 | DType::BF16 => {
            let v: Vec<f32> = x
                .to_dtype(DType::F32)
                .and_then(|t| t.flatten_all())
                .and_then(|t| t.to_device(&t.device().host()))
                .and_then(|t| t.to_vec1())
                .op(OP, &operands)?;
            let v: Vec<f32> = v.into_iter().map(f32::round_ties_even).collect();
            Tensor::from_vec(v, x.dims(), &x.device().host())
                .and_then(|t| t.to_dtype(x.dtype()))
                .and_then(|t| t.to_device(&x.device()))
                .op(OP, &operands)
        }
        _ => Ok(x.clone()),
    }
}

#[cfg(test)]
#[path = "select_tests.rs"]
mod tests;
