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

//! The Burn arm's operations, with candle's names, arguments, checks and results (plans/ML-Burn-Engine.md §2): each
//! checks what candle checks, with candle's error, then calls Burn's own op of the tensor's kind (float or int) under
//! [`run`], or composes Burn's ops where Burn has none of candle's (`affine`, `elu`, tanh's GELU, the norms, rotary
//! embeddings, `roll`, `pad_with_zeros`).

use std::sync::Arc;

use burn_backend::ops::{ActivationOps, FloatTensorOps, IntTensorOps, ModuleOps};
use burn_backend::TensorMetadata;
use burn_dispatch::{Dispatch, DispatchTensor};
use burn_std::{ConvOptions, ConvTransposeOptions, IndexingUpdateOp, IntDType as BInt, Scalar, Slice};
use candle_core::Error as CandleError;

use super::{burn_shape, float_dtype, int_dtype, run, scalar_at, BurnTensor, Rhs};
use crate::tensor::{DType, Dim, Dims, Error, Result, Shape, ShapeWithOneHole};

/// A binary op of Burn's, float and int.
type Op2 = fn(DispatchTensor, DispatchTensor) -> DispatchTensor;

/// The comparisons, as Burn names them.
#[derive(Clone, Copy)]
enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// One of two calls into Burn by the tensor's kind, the tensor itself bound to `$t` in each.
macro_rules! by_kind {
    ($self:expr, $op:expr, |$t:ident| $float:expr, $int:expr) => {{
        let $t = $self.inner();
        if $self.is_float() {
            run($op, || $float)?
        } else {
            run($op, || $int)?
        }
    }};
}

/// Unary operations of floats alone, each one of Burn's of the same shape.
macro_rules! float_unary {
    ($($name:ident => $f:expr),* $(,)?) => {
        $(
            pub fn $name(&self) -> Result<BurnTensor> {
                self.float_only(stringify!($name))?;
                let t = self.inner();
                self.like(run(stringify!($name), || $f(t))?)
            }
        )*
    };
}

/// Binary operations of two tensors of one shape and dtype.
macro_rules! same_shape {
    ($($name:ident => $float:expr, $int:expr);* $(;)?) => {
        $(
            pub fn $name(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
                self.binary(rhs, stringify!($name), $float, $int)
            }
        )*
    };
}

/// The `broadcast_*` forms: both sides broadcast to one shape, then the plain operation.
macro_rules! broadcast {
    ($($name:ident => $plain:ident),* $(,)?) => {
        $(
            pub fn $name(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
                let (a, b) = self.broadcast_pair(rhs, stringify!($name))?;
                a.$plain(&b)
            }
        )*
    };
}

/// The broadcast comparisons.
macro_rules! broadcast_cmp {
    ($($name:ident => $cmp:ident),* $(,)?) => {
        $(
            pub fn $name(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
                let (a, b) = self.broadcast_pair(rhs, stringify!($name))?;
                a.compare(Rhs::Tensor(&b), Cmp::$cmp)
            }
        )*
    };
}

/// The comparisons with a tensor of the same shape or a scalar.
macro_rules! compare {
    ($($name:ident => $cmp:ident),* $(,)?) => {
        $(
            pub fn $name(&self, rhs: Rhs<'_>) -> Result<BurnTensor> {
                self.compare(rhs, Cmp::$cmp)
            }
        )*
    };
}

/// The shape of `dims` as candle's, for its dim and shape checks.
#[inline]
fn shape(dims: &[usize]) -> Shape {
    Shape::from_dims(dims)
}

/// candle's error for a binary op on two shapes.
fn shape_mismatch(op: &'static str, lhs: &[usize], rhs: &[usize]) -> Error {
    CandleError::ShapeMismatchBinaryOp {
        lhs: shape(lhs),
        rhs: shape(rhs),
        op,
    }
    .into()
}

/// The checks and the plumbing every operation shares.
impl BurnTensor {
    /// A result of the same dims as `self`.
    #[inline]
    fn like(&self, t: DispatchTensor) -> Result<BurnTensor> {
        BurnTensor::wrap(t, self.dims.clone())
    }

    /// `dim` as an index into the tensor's dims, with candle's error.
    #[inline]
    fn index<I: Dim>(&self, dim: I, op: &'static str) -> Result<usize> {
        Ok(dim.to_index(&shape(&self.dims), op)?)
    }

    /// The same elements in `dims` (their count unchecked: the caller's).
    fn reshaped(&self, dims: Vec<usize>) -> Result<BurnTensor> {
        if self.is_empty() {
            return BurnTensor::empty(&dims, self.dtype, &self.device());
        }
        if burn_shape(&dims) == burn_shape(&self.dims) {
            return Ok(self.view(self.inner(), dims));
        }
        let to = burn_shape(&dims);
        let t = by_kind!(
            self,
            "reshape",
            |t| Dispatch::float_reshape(t, to.clone()),
            Dispatch::int_reshape(t, to)
        );
        Ok(self.view(t, dims))
    }

    fn float_only(&self, op: &'static str) -> Result<()> {
        if self.is_float() {
            Ok(())
        } else {
            Err(CandleError::UnsupportedDTypeForOp(self.dtype.to_candle(), op).into())
        }
    }

    fn same_dtype(&self, rhs: &BurnTensor, op: &'static str) -> Result<()> {
        if self.dtype == rhs.dtype {
            Ok(())
        } else {
            Err(CandleError::DTypeMismatchBinaryOp {
                lhs: self.dtype.to_candle(),
                rhs: rhs.dtype.to_candle(),
                op,
            }
            .into())
        }
    }

    fn same_shape(&self, rhs: &BurnTensor, op: &'static str) -> Result<()> {
        if self.dims == rhs.dims {
            Ok(())
        } else {
            Err(shape_mismatch(op, &self.dims, &rhs.dims))
        }
    }

    /// A scalar at the tensor's dtype.
    #[inline]
    fn scalar(&self, value: f64) -> Scalar {
        scalar_at(value, self.dtype)
    }

    /// A binary op of two tensors of one shape and dtype.
    fn binary(&self, rhs: &BurnTensor, op: &'static str, float: Op2, int: Op2) -> Result<BurnTensor> {
        self.same_shape(rhs, op)?;
        self.same_dtype(rhs, op)?;
        let (a, b) = (self.inner(), rhs.inner());
        let t = if self.is_float() {
            run(op, || float(a, b))?
        } else {
            run(op, || int(a, b))?
        };
        self.like(t)
    }

    /// Both tensors broadcast to their common shape, as candle's `broadcast_*` do.
    fn broadcast_pair(&self, rhs: &BurnTensor, op: &'static str) -> Result<(BurnTensor, BurnTensor)> {
        let to = shape(&self.dims).broadcast_shape_binary_op(&shape(&rhs.dims), op)?;
        Ok((self.broadcast_as(to.clone())?, rhs.broadcast_as(to)?))
    }

    /// `indexes`'s values all in `0..size`: Burn reads past a dim where candle refuses. Taken without a read when
    /// their known range is inside (made from host data or an `argmax`, BE8); else, or when that range (a view's may be
    /// wider than its own values) is not, read to the host for the exact answer.
    fn check_indexes(indexes: &BurnTensor, size: usize, op: &'static str) -> Result<()> {
        if let Some((lo, hi)) = indexes.range() {
            if lo >= 0 && (hi as u64) < size as u64 {
                return Ok(());
            }
        }
        #[cfg(test)]
        INDEX_READS.with(|n| n.set(n.get() + 1));
        let values = indexes
            .to_candle_cpu()?
            .flatten_all()?
            .to_dtype(candle_core::DType::I64)?
            .to_vec1::<i64>()?;
        match values.iter().find(|&&v| v < 0 || v as usize >= size) {
            Some(&bad) => Err(CandleError::InvalidIndex {
                op,
                index: bad.max(0) as usize,
                size,
            }
            .into()),
            None => Ok(()),
        }
    }

    /// The index tensor at Burn's int dtype for indexes on this device.
    fn index_tensor(&self, indexes: &BurnTensor, op: &'static str) -> Result<DispatchTensor> {
        if indexes.is_float() {
            return Err(CandleError::UnsupportedDTypeForOp(indexes.dtype.to_candle(), op).into());
        }
        let to = self.index_dtype();
        let ids = indexes.inner();
        if ids.dtype() == to.into() {
            Ok(ids)
        } else {
            run(op, || Dispatch::int_cast(ids, to))
        }
    }
}

/// Element by element.
impl BurnTensor {
    float_unary!(
        exp => Dispatch::float_exp,
        log => Dispatch::float_log,
        sqrt => Dispatch::float_sqrt,
        recip => Dispatch::float_recip,
        sin => Dispatch::float_sin,
        cos => Dispatch::float_cos,
        tanh => Dispatch::float_tanh,
        erf => Dispatch::float_erf,
        gelu_erf => <Dispatch as ActivationOps<Dispatch>>::gelu,
        sigmoid => <Dispatch as ActivationOps<Dispatch>>::sigmoid,
    );

    pub fn abs(&self) -> Result<BurnTensor> {
        self.like(by_kind!(self, "abs", |t| Dispatch::float_abs(t), Dispatch::int_abs(t)))
    }

    pub fn neg(&self) -> Result<BurnTensor> {
        self.like(by_kind!(self, "neg", |t| Dispatch::float_neg(t), Dispatch::int_neg(t)))
    }

    pub fn sign(&self) -> Result<BurnTensor> {
        self.like(by_kind!(
            self,
            "sign",
            |t| Dispatch::float_sign(t),
            Dispatch::int_sign(t)
        ))
    }

    pub fn sqr(&self) -> Result<BurnTensor> {
        self.mul(self)
    }

    /// Integers are whole already.
    pub fn floor(&self) -> Result<BurnTensor> {
        if !self.is_float() {
            return Ok(self.clone());
        }
        let t = self.inner();
        self.like(run("floor", || Dispatch::float_floor(t))?)
    }

    pub fn ceil(&self) -> Result<BurnTensor> {
        if !self.is_float() {
            return Ok(self.clone());
        }
        let t = self.inner();
        self.like(run("ceil", || Dispatch::float_ceil(t))?)
    }

    /// To the nearest integer, ties away from zero, as candle's (Rust's `round`): `sign(x) (floor(|x|) + (frac >= 0.5))`,
    /// the fraction taken exactly (`|x| + 0.5` would round 0.49999997 up in f32).
    pub fn round(&self) -> Result<BurnTensor> {
        if !self.is_float() {
            return Ok(self.clone());
        }
        let a = self.abs()?;
        let whole = a.floor()?;
        let up = a.sub(&whole)?.ge(Rhs::Scalar(0.5))?.to_dtype(self.dtype)?;
        whole.add(&up)?.mul(&self.sign()?)
    }

    pub fn relu(&self) -> Result<BurnTensor> {
        if !self.is_float() {
            return self.maximum(Rhs::Scalar(0.0));
        }
        let t = self.inner();
        self.like(run("relu", || <Dispatch as ActivationOps<Dispatch>>::relu(t))?)
    }

    /// `x * sigmoid(x)`.
    pub fn silu(&self) -> Result<BurnTensor> {
        self.mul(&self.sigmoid()?)
    }

    /// GELU, tanh's approximation, as candle's: `0.5 x (1 + tanh(sqrt(2 / pi) (x + 0.044715 x^3)))`.
    pub fn gelu(&self) -> Result<BurnTensor> {
        self.float_only("gelu")?;
        let cube = self.mul(&self.sqr()?)?;
        let inner = self
            .add(&cube.affine(0.044715, 0.0)?)?
            .affine((2.0 / std::f64::consts::PI).sqrt(), 0.0)?;
        self.mul(&inner.tanh()?.affine(0.5, 0.5)?)
    }

    /// `x` where it is above 0, else `alpha (exp(x) - 1)`.
    pub fn elu(&self, alpha: f64) -> Result<BurnTensor> {
        self.float_only("elu")?;
        let negative = self.exp()?.affine(alpha, -alpha)?;
        self.gt(Rhs::Scalar(0.0))?.where_cond(self, &negative)
    }

    /// `x * mul + add`, the scalars at the tensor's dtype.
    pub fn affine(&self, mul: f64, add: f64) -> Result<BurnTensor> {
        let (m, a) = (self.scalar(mul), self.scalar(add));
        let t = self.inner();
        let out = if self.is_float() {
            run("affine", || {
                Dispatch::float_add_scalar(Dispatch::float_mul_scalar(t, m), a)
            })?
        } else {
            run("affine", || Dispatch::int_add_scalar(Dispatch::int_mul_scalar(t, m), a))?
        };
        self.like(out)
    }

    pub fn powf(&self, e: f64) -> Result<BurnTensor> {
        self.float_only("powf")?;
        // the exponent at the tensor's dtype first, as candle takes it (f16's 1e5 is inf)
        let e = match self.dtype {
            DType::F16 => burn_std::f16::from_f64(e).to_f64(),
            DType::BF16 => burn_std::bf16::from_f64(e).to_f64(),
            DType::F32 => f64::from(e as f32),
            _ => e,
        };
        let t = self.inner();
        // Burn's scalar power takes a whole exponent as an i64 (to_i64 unwrapped): a NaN or infinite one, or one past
        // i64 (an even number, as every f64 past 2^53 is), goes as a tensor of the exponent over |x|, with Rust's
        // powf's 1 where it has one (a GPU's exp(e log x) gives NaN there): for |x| = 1, or for x = 1 alone when the
        // exponent is NaN
        if !e.is_finite() || e.abs() >= 9.223_372_036_854_776e18 {
            let one = BurnTensor::filled(&self.dims, self.dtype, 1.0, &self.device())?;
            if e.is_nan() {
                // NaN everywhere but at 1 (Flex's own powf of |x| would give -1's 1 too)
                let nan = BurnTensor::filled(&self.dims, self.dtype, f64::NAN, &self.device())?;
                return self.eq(Rhs::Scalar(1.0))?.where_cond(&one, &nan);
            }
            let a = self.abs()?;
            let exponent = BurnTensor::filled(&self.dims, self.dtype, e, &self.device())?.inner();
            let base = a.inner();
            let p = self.like(run("powf", || Dispatch::float_powf(base, exponent))?)?;
            return a.eq(Rhs::Scalar(1.0))?.where_cond(&one, &p);
        }
        self.like(run("powf", || Dispatch::float_powf_scalar(t, Scalar::Float(e)))?)
    }

    /// `+ f64`, `- f64`, `* f64` and `/ f64`, as candle's operators: an `affine`.
    pub fn add_scalar(&self, v: f64) -> Result<BurnTensor> {
        self.affine(1.0, v)
    }

    pub fn sub_scalar(&self, v: f64) -> Result<BurnTensor> {
        self.affine(1.0, -v)
    }

    pub fn mul_scalar(&self, v: f64) -> Result<BurnTensor> {
        self.affine(v, 0.0)
    }

    pub fn div_scalar(&self, v: f64) -> Result<BurnTensor> {
        self.affine(1.0 / v, 0.0)
    }

    same_shape!(
        add => Dispatch::float_add, Dispatch::int_add;
        sub => Dispatch::float_sub, Dispatch::int_sub;
        mul => Dispatch::float_mul, Dispatch::int_mul;
        div => Dispatch::float_div, Dispatch::int_div;
    );

    /// `self` to the power of `rhs`, elementwise, as candle's: `exp(rhs * log(self))` (NaN for a negative base).
    pub fn pow(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
        rhs.mul(&self.log()?)?.exp()
    }

    broadcast!(
        broadcast_add => add,
        broadcast_sub => sub,
        broadcast_mul => mul,
        broadcast_div => div,
        broadcast_pow => pow,
    );

    pub fn broadcast_maximum(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
        let (a, b) = self.broadcast_pair(rhs, "broadcast_maximum")?;
        a.maximum(Rhs::Tensor(&b))
    }

    pub fn broadcast_minimum(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
        let (a, b) = self.broadcast_pair(rhs, "broadcast_minimum")?;
        a.minimum(Rhs::Tensor(&b))
    }

    broadcast_cmp!(
        broadcast_eq => Eq,
        broadcast_ne => Ne,
        broadcast_lt => Lt,
        broadcast_le => Le,
        broadcast_gt => Gt,
        broadcast_ge => Ge,
    );

    compare!(eq => Eq, ne => Ne, lt => Lt, le => Le, gt => Gt, ge => Ge);

    /// A comparison, `u8` 1 where it holds and 0 where not, as candle's.
    fn compare(&self, rhs: Rhs<'_>, cmp: Cmp) -> Result<BurnTensor> {
        let bd = self.bool_dtype();
        let a = self.inner();
        let out = match rhs {
            Rhs::Scalar(v) => {
                let s = self.scalar(v);
                if self.is_float() {
                    run("cmp", || match cmp {
                        Cmp::Eq => Dispatch::float_equal_elem(a, s, bd),
                        Cmp::Ne => Dispatch::float_not_equal_elem(a, s, bd),
                        Cmp::Lt => Dispatch::float_lower_elem(a, s, bd),
                        Cmp::Le => Dispatch::float_lower_equal_elem(a, s, bd),
                        Cmp::Gt => Dispatch::float_greater_elem(a, s, bd),
                        Cmp::Ge => Dispatch::float_greater_equal_elem(a, s, bd),
                    })?
                } else {
                    run("cmp", || match cmp {
                        Cmp::Eq => Dispatch::int_equal_elem(a, s, bd),
                        Cmp::Ne => Dispatch::int_not_equal_elem(a, s, bd),
                        Cmp::Lt => Dispatch::int_lower_elem(a, s, bd),
                        Cmp::Le => Dispatch::int_lower_equal_elem(a, s, bd),
                        Cmp::Gt => Dispatch::int_greater_elem(a, s, bd),
                        Cmp::Ge => Dispatch::int_greater_equal_elem(a, s, bd),
                    })?
                }
            }
            Rhs::Tensor(other) => {
                self.same_shape(other, "cmp")?;
                self.same_dtype(other, "cmp")?;
                let b = other.inner();
                if self.is_float() {
                    run("cmp", || match cmp {
                        Cmp::Eq => Dispatch::float_equal(a, b, bd),
                        Cmp::Ne => Dispatch::float_not_equal(a, b, bd),
                        Cmp::Lt => Dispatch::float_lower(a, b, bd),
                        Cmp::Le => Dispatch::float_lower_equal(a, b, bd),
                        Cmp::Gt => Dispatch::float_greater(a, b, bd),
                        Cmp::Ge => Dispatch::float_greater_equal(a, b, bd),
                    })?
                } else {
                    run("cmp", || match cmp {
                        Cmp::Eq => Dispatch::int_equal(a, b, bd),
                        Cmp::Ne => Dispatch::int_not_equal(a, b, bd),
                        Cmp::Lt => Dispatch::int_lower(a, b, bd),
                        Cmp::Le => Dispatch::int_lower_equal(a, b, bd),
                        Cmp::Gt => Dispatch::int_greater(a, b, bd),
                        Cmp::Ge => Dispatch::int_greater_equal(a, b, bd),
                    })?
                }
            }
        };
        self.like(out)
    }

    /// The larger of each element and `rhs`.
    pub fn maximum(&self, rhs: Rhs<'_>) -> Result<BurnTensor> {
        self.extreme(rhs, true)
    }

    /// The smaller of each element and `rhs`.
    pub fn minimum(&self, rhs: Rhs<'_>) -> Result<BurnTensor> {
        self.extreme(rhs, false)
    }

    fn extreme(&self, rhs: Rhs<'_>, max: bool) -> Result<BurnTensor> {
        let op = if max { "maximum" } else { "minimum" };
        match rhs {
            Rhs::Scalar(v) => {
                let s = self.scalar(v);
                let t = self.inner();
                let out = match (self.is_float(), max) {
                    (true, true) => run(op, || Dispatch::float_clamp_min(t, s))?,
                    (true, false) => run(op, || Dispatch::float_clamp_max(t, s))?,
                    (false, true) => run(op, || Dispatch::int_clamp_min(t, s))?,
                    (false, false) => run(op, || Dispatch::int_clamp_max(t, s))?,
                };
                self.like(out)
            }
            Rhs::Tensor(other) => {
                self.same_shape(other, op)?;
                self.same_dtype(other, op)?;
                // the other's value where it wins, else this one's
                let wins = if max {
                    other.compare(Rhs::Tensor(self), Cmp::Gt)?
                } else {
                    other.compare(Rhs::Tensor(self), Cmp::Lt)?
                };
                wins.where_cond(other, self)
            }
        }
    }

    /// `on_true` where `self` is not zero, else `on_false`; all three of one shape, as candle's.
    pub fn where_cond(&self, on_true: &BurnTensor, on_false: &BurnTensor) -> Result<BurnTensor> {
        self.same_shape(on_true, "where_cond")?;
        on_true.same_shape(on_false, "where_cond")?;
        on_true.same_dtype(on_false, "where")?;
        if self.is_float() {
            return Err(CandleError::UnsupportedDTypeForOp(self.dtype.to_candle(), "where-cond").into());
        }
        let bd = self.bool_dtype();
        let c = self.inner();
        let zero = self.scalar(0.0);
        let mask = run("where_cond", || Dispatch::int_not_equal_elem(c, zero, bd))?;
        let (a, b) = (on_true.inner(), on_false.inner());
        let out = if on_true.is_float() {
            run("where_cond", || Dispatch::float_mask_where(b, mask, a))?
        } else {
            run("where_cond", || Dispatch::int_mask_where(b, mask, a))?
        };
        on_true.like(out)
    }
}

/// Reductions.
impl BurnTensor {
    /// Sums (or means) over `dims`, each kept as a dim of 1.
    fn reduce_keep<I: Dims>(&self, dims: I, mean: bool, op: &'static str) -> Result<BurnTensor> {
        let dims = dims.to_indexes(&shape(&self.dims), op)?;
        let mut t = self.inner();
        let mut out_dims = self.dims.clone();
        for &d in &dims {
            t = match (self.is_float(), mean) {
                (true, false) => run(op, || Dispatch::float_sum_dim(t, d))?,
                (true, true) => run(op, || Dispatch::float_mean_dim(t, d))?,
                (false, false) => run(op, || Dispatch::int_sum_dim(t, d))?,
                (false, true) => run(op, || Dispatch::int_mean_dim(t, d))?,
            };
            out_dims[d] = 1;
        }
        BurnTensor::wrap(t, out_dims)
    }

    /// The reduced dims dropped.
    fn dropped(&self, kept: BurnTensor, dims: &[usize]) -> Result<BurnTensor> {
        let out: Vec<usize> = self
            .dims
            .iter()
            .enumerate()
            .filter(|(i, _)| !dims.contains(i))
            .map(|(_, &d)| d)
            .collect();
        kept.reshaped(out)
    }

    pub fn sum_keepdim<I: Dims>(&self, dims: I) -> Result<BurnTensor> {
        self.reduce_keep(dims, false, "sum")
    }

    pub fn sum<I: Dims>(&self, dims: I) -> Result<BurnTensor> {
        let dims = dims.to_indexes(&shape(&self.dims), "sum")?;
        let kept = self.reduce_keep(dims.as_slice(), false, "sum")?;
        self.dropped(kept, &dims)
    }

    pub fn mean_keepdim<I: Dims>(&self, dims: I) -> Result<BurnTensor> {
        self.reduce_keep(dims, true, "mean")
    }

    pub fn mean<I: Dims>(&self, dims: I) -> Result<BurnTensor> {
        let dims = dims.to_indexes(&shape(&self.dims), "mean")?;
        let kept = self.reduce_keep(dims.as_slice(), true, "mean")?;
        self.dropped(kept, &dims)
    }

    /// A whole-tensor reduction, rank 0 as candle's.
    fn all(
        &self,
        op: &'static str,
        float: fn(DispatchTensor) -> DispatchTensor,
        int: fn(DispatchTensor) -> DispatchTensor,
    ) -> Result<BurnTensor> {
        if self.dims.iter().product::<usize>() == 0 {
            return Err(CandleError::EmptyTensor { op }.into());
        }
        let t = by_kind!(self, op, |t| float(t), int(t));
        BurnTensor::wrap(t, Vec::new())
    }

    /// The facade never calls this (nor `mean_all`) with no elements: it runs an empty operand on the host
    /// (`tensor::on_host`). The empty branches give candle's answers to a caller of the arm itself.
    pub fn sum_all(&self) -> Result<BurnTensor> {
        if self.dims.iter().product::<usize>() == 0 {
            return BurnTensor::filled(&[], self.dtype, 0.0, &self.device());
        }
        self.all("sum_all", Dispatch::float_sum, Dispatch::int_sum)
    }

    /// The sum over the element count, as candle's (an `affine` at the dtype: an integer tensor's is 0 past one
    /// element, an empty float tensor's NaN).
    pub fn mean_all(&self) -> Result<BurnTensor> {
        let count = self.dims.iter().product::<usize>();
        if count == 0 {
            // candle's 0 * inf: NaN for floats, 0 for integers (u32::MAX times 0)
            return BurnTensor::filled(
                &[],
                self.dtype,
                if self.is_float() { f64::NAN } else { 0.0 },
                &self.device(),
            );
        }
        self.sum_all()?.affine(1.0 / count as f64, 0.0)
    }

    pub fn max_all(&self) -> Result<BurnTensor> {
        self.all("max_all", Dispatch::float_max, Dispatch::int_max)
    }

    pub fn min_all(&self) -> Result<BurnTensor> {
        self.all("min_all", Dispatch::float_min, Dispatch::int_min)
    }

    /// The extreme along `dim`, kept as a dim of 1.
    fn extreme_keep(&self, dim: usize, max: bool, op: &'static str) -> Result<BurnTensor> {
        if self.dims[dim] == 0 {
            return Err(CandleError::EmptyTensor { op }.into());
        }
        let t = self.inner();
        let out = match (self.is_float(), max) {
            (true, true) => run(op, || Dispatch::float_max_dim(t, dim))?,
            (true, false) => run(op, || Dispatch::float_min_dim(t, dim))?,
            (false, true) => run(op, || Dispatch::int_max_dim(t, dim))?,
            (false, false) => run(op, || Dispatch::int_min_dim(t, dim))?,
        };
        let mut dims = self.dims.clone();
        dims[dim] = 1;
        BurnTensor::wrap(out, dims)
    }

    /// The index of the extreme along `dim`, `u32` as candle's, kept as a dim of 1.
    fn arg_keep(&self, dim: usize, max: bool, op: &'static str) -> Result<BurnTensor> {
        if self.dims[dim] == 0 {
            return Err(CandleError::EmptyTensor { op }.into());
        }
        let t = self.inner();
        let out = match (self.is_float(), max) {
            (true, true) => run(op, || Dispatch::float_argmax(t, dim, BInt::U32))?,
            (true, false) => run(op, || Dispatch::float_argmin(t, dim, BInt::U32))?,
            (false, true) => run(op, || Dispatch::int_argmax(t, dim, BInt::U32))?,
            (false, false) => run(op, || Dispatch::int_argmin(t, dim, BInt::U32))?,
        };
        let mut dims = self.dims.clone();
        dims[dim] = 1;
        Ok(BurnTensor::wrap(out, dims)?.with_range(0, self.dims[dim] as i64 - 1))
    }

    pub fn max_keepdim<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "max")?;
        self.extreme_keep(d, true, "max")
    }

    pub fn max<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "max")?;
        let kept = self.extreme_keep(d, true, "max")?;
        self.dropped(kept, &[d])
    }

    pub fn min_keepdim<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "min")?;
        self.extreme_keep(d, false, "min")
    }

    pub fn min<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "min")?;
        let kept = self.extreme_keep(d, false, "min")?;
        self.dropped(kept, &[d])
    }

    pub fn argmax_keepdim<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "argmax")?;
        self.arg_keep(d, true, "argmax")
    }

    pub fn argmax<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "argmax")?;
        let kept = self.arg_keep(d, true, "argmax")?;
        self.dropped(kept, &[d])
    }

    pub fn argmin_keepdim<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "argmin")?;
        self.arg_keep(d, false, "argmin")
    }

    pub fn argmin<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "argmin")?;
        let kept = self.arg_keep(d, false, "argmin")?;
        self.dropped(kept, &[d])
    }

    pub fn cumsum<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "cumsum")?;
        self.like(by_kind!(
            self,
            "cumsum",
            |t| Dispatch::float_cumsum(t, d),
            Dispatch::int_cumsum(t, d)
        ))
    }
}

/// Shape and layout.
impl BurnTensor {
    /// Burn keeps its own layouts: the tensor as it is.
    pub fn contiguous(&self) -> Result<BurnTensor> {
        Ok(self.clone())
    }

    /// A Burn tensor is a value, never written in place: a clone is a copy.
    pub fn copy(&self) -> Result<BurnTensor> {
        Ok(self.clone())
    }

    pub fn reshape<S: ShapeWithOneHole>(&self, s: S) -> Result<BurnTensor> {
        let count: usize = self.dims.iter().product();
        let to = s.into_shape(count)?;
        if to.elem_count() != count {
            return Err(shape_mismatch("reshape", &self.dims, to.dims()));
        }
        self.reshaped(to.dims().to_vec())
    }

    pub fn flatten_all(&self) -> Result<BurnTensor> {
        let count = self.dims.iter().product();
        self.reshaped(vec![count])
    }

    pub fn flatten<D1: Dim, D2: Dim>(&self, start: D1, end: D2) -> Result<BurnTensor> {
        if self.dims.is_empty() {
            return self.reshaped(vec![1]);
        }
        let s = self.index(start, "flatten")?;
        let e = self.index(end, "flatten")?;
        if s >= e {
            return Ok(self.clone());
        }
        let mut dims = self.dims[..s].to_vec();
        dims.push(self.dims[s..=e].iter().product());
        dims.extend_from_slice(&self.dims[e + 1..]);
        self.reshaped(dims)
    }

    pub fn squeeze<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "squeeze")?;
        if self.dims[d] != 1 {
            return Ok(self.clone());
        }
        let mut dims = self.dims.clone();
        dims.remove(d);
        self.reshaped(dims)
    }

    pub fn unsqueeze<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = dim.to_index_plus_one(&shape(&self.dims), "unsqueeze")?;
        let mut dims = self.dims.clone();
        dims.insert(d, 1);
        self.reshaped(dims)
    }

    pub fn narrow<I: Dim>(&self, dim: I, start: usize, len: usize) -> Result<BurnTensor> {
        let d = self.index(dim, "narrow")?;
        let size = self.dims[d];
        let invalid = |msg: &'static str| -> Error {
            CandleError::NarrowInvalidArgs {
                shape: shape(&self.dims),
                dim: d,
                start,
                len,
                msg,
            }
            .into()
        };
        if start > size {
            return Err(invalid("start > dim_len"));
        }
        if start.saturating_add(len) > size {
            return Err(invalid("start + len > dim_len"));
        }
        if start == 0 && len == size {
            return Ok(self.clone());
        }
        let slices: Vec<Slice> = (0..self.dims.len())
            .map(|i| {
                if i == d {
                    Slice::new(start as isize, Some((start + len) as isize), 1)
                } else {
                    Slice::full()
                }
            })
            .collect();
        let mut dims = self.dims.clone();
        dims[d] = len;
        if len == 0 {
            return BurnTensor::empty(&dims, self.dtype, &self.device());
        }
        let t = by_kind!(
            self,
            "narrow",
            |t| Dispatch::float_slice(t, &slices),
            Dispatch::int_slice(t, &slices)
        );
        Ok(self.view(t, dims))
    }

    /// `chunks` narrows of about equal size along `dim`, as candle's.
    pub fn chunk<I: Dim>(&self, chunks: usize, dim: I) -> Result<Vec<BurnTensor>> {
        let d = self.index(dim, "chunk")?;
        let size = self.dims[d];
        if size < chunks {
            return (0..size).map(|i| self.narrow(d, i, 1)).collect();
        }
        let base = size / chunks;
        let extra = size % chunks;
        let mut out = Vec::with_capacity(chunks);
        let mut at = 0;
        for i in 0..chunks {
            let n = if i < extra { base + 1 } else { base };
            out.push(self.narrow(d, at, n)?);
            at += n;
        }
        Ok(out)
    }

    pub fn transpose<D1: Dim, D2: Dim>(&self, dim1: D1, dim2: D2) -> Result<BurnTensor> {
        let a = self.index(dim1, "transpose")?;
        let b = self.index(dim2, "transpose")?;
        if a == b {
            return Ok(self.clone());
        }
        let mut dims = self.dims.clone();
        dims.swap(a, b);
        let t = by_kind!(
            self,
            "transpose",
            |t| Dispatch::float_swap_dims(t, a, b),
            Dispatch::int_swap_dims(t, a, b)
        );
        Ok(self.view(t, dims))
    }

    /// The last two dims swapped.
    pub fn t(&self) -> Result<BurnTensor> {
        let rank = self.dims.len();
        if rank < 2 {
            return Err(CandleError::UnexpectedNumberOfDims {
                expected: 2,
                got: rank,
                shape: shape(&self.dims),
            }
            .into());
        }
        self.transpose(rank - 2, rank - 1)
    }

    pub fn permute<I: Dims>(&self, dims: I) -> Result<BurnTensor> {
        let axes = dims.to_indexes(&shape(&self.dims), "permute")?;
        if axes.len() != self.dims.len() {
            return Err(CandleError::UnexpectedNumberOfDims {
                expected: self.dims.len(),
                got: axes.len(),
                shape: shape(&self.dims),
            }
            .into());
        }
        let out: Vec<usize> = axes.iter().map(|&a| self.dims[a]).collect();
        let t = by_kind!(
            self,
            "permute",
            |t| Dispatch::float_permute(t, &axes),
            Dispatch::int_permute(t, &axes)
        );
        Ok(self.view(t, out))
    }

    /// The tensor repeated over `to`'s dims where it has 1 (or none, on the left), as candle's.
    pub fn broadcast_as<S: Into<Shape>>(&self, to: S) -> Result<BurnTensor> {
        let to: Shape = to.into();
        let target = to.dims();
        if target == self.dims.as_slice() {
            return Ok(self.clone());
        }
        let incompatible = || -> Error {
            CandleError::BroadcastIncompatibleShapes {
                src_shape: shape(&self.dims),
                dst_shape: to.clone(),
            }
            .into()
        };
        if target.len() < self.dims.len() {
            return Err(incompatible());
        }
        let pad = target.len() - self.dims.len();
        for (i, &d) in self.dims.iter().enumerate() {
            if d != 1 && d != target[pad + i] {
                return Err(incompatible());
            }
        }
        if target.contains(&0) {
            return BurnTensor::empty(target, self.dtype, &self.device());
        }
        let mut padded = vec![1; pad];
        padded.extend_from_slice(&self.dims);
        let lifted = self.reshaped(padded)?;
        let goal = burn_shape(target);
        let t = by_kind!(
            lifted,
            "broadcast_as",
            |t| Dispatch::float_expand(t, goal.clone()),
            Dispatch::int_expand(t, goal)
        );
        Ok(self.view(t, target.to_vec()))
    }

    pub fn expand<S: Into<Shape>>(&self, to: S) -> Result<BurnTensor> {
        self.broadcast_as(to)
    }

    pub fn broadcast_left<S: Into<Shape>>(&self, left: S) -> Result<BurnTensor> {
        let mut dims = left.into().dims().to_vec();
        dims.extend_from_slice(&self.dims);
        self.broadcast_as(dims)
    }

    /// The tensor repeated `repeats[i]` times along each dim `i`, as candle's.
    pub fn repeat<S: Into<Shape>>(&self, repeats: S) -> Result<BurnTensor> {
        let repeats: Shape = repeats.into();
        let repeats = repeats.dims();
        if repeats.contains(&0) {
            let mut dims = vec![1; repeats.len().saturating_sub(self.dims.len())];
            dims.extend_from_slice(&self.dims);
            for (d, &times) in repeats.iter().enumerate() {
                dims[d] *= times;
            }
            return BurnTensor::empty(&dims, self.dtype, &self.device());
        }
        let mut out = if self.dims.len() < repeats.len() {
            let mut dims = vec![1; repeats.len() - self.dims.len()];
            dims.extend_from_slice(&self.dims);
            self.reshaped(dims)?
        } else {
            self.clone()
        };
        for (d, &times) in repeats.iter().enumerate() {
            if times > 1 {
                let t = by_kind!(
                    out,
                    "repeat",
                    |t| Dispatch::float_repeat_dim(t, d, times),
                    Dispatch::int_repeat_dim(t, d, times)
                );
                let mut dims = out.dims.clone();
                dims[d] *= times;
                out = BurnTensor::wrap(t, dims)?;
            }
        }
        Ok(out)
    }

    pub fn flip(&self, dims: &[usize]) -> Result<BurnTensor> {
        for &d in dims {
            if d >= self.dims.len() {
                return Err(CandleError::DimOutOfRange {
                    shape: shape(&self.dims),
                    dim: d as i32,
                    op: "flip",
                }
                .into());
            }
        }
        self.like(by_kind!(
            self,
            "flip",
            |t| Dispatch::float_flip(t, dims),
            Dispatch::int_flip(t, dims)
        ))
    }

    /// The elements of `dim` shifted by `shift`, as candle's: two narrows joined the other way round.
    pub fn roll<I: Dim + Clone>(&self, shift: i32, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "roll")?;
        let size = self.dims[d];
        if size == 0 {
            return Ok(self.clone());
        }
        let shift = shift.rem_euclid(size as i32) as usize;
        if shift == 0 {
            return Ok(self.clone());
        }
        let a = self.narrow(d, 0, size - shift)?;
        let b = self.narrow(d, size - shift, shift)?;
        BurnTensor::cat(&[&b, &a], d)
    }

    /// `left` and `right` zeros added along `dim`.
    pub fn pad_with_zeros<I: Dim>(&self, dim: I, left: usize, right: usize) -> Result<BurnTensor> {
        let d = self.index(dim, "pad_with_zeros")?;
        if left == 0 && right == 0 {
            return Ok(self.clone());
        }
        let device = self.device();
        let zeros = |n: usize| {
            let mut dims = self.dims.clone();
            dims[d] = n;
            BurnTensor::filled(&dims, self.dtype, 0.0, &device)
        };
        let mut parts = Vec::with_capacity(3);
        let (l, r);
        if left > 0 {
            l = zeros(left)?;
            parts.push(&l);
        }
        parts.push(self);
        if right > 0 {
            r = zeros(right)?;
            parts.push(&r);
        }
        BurnTensor::cat(&parts, d)
    }

    /// Element `i` of the first dim.
    pub fn get(&self, i: usize) -> Result<BurnTensor> {
        if self.dims.is_empty() {
            return Ok(self.clone());
        }
        self.narrow(0, i, 1)?.reshaped(self.dims[1..].to_vec())
    }

    pub fn index_select<I: Dim>(&self, indexes: &BurnTensor, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "index-select")?;
        let [n] = indexes.dims[..] else {
            return Err(shape_mismatch("index-select", &self.dims, &indexes.dims));
        };
        let mut dims = self.dims.clone();
        dims[d] = n;
        if n == 0 {
            if indexes.is_float() {
                return Err(CandleError::UnsupportedDTypeForOp(indexes.dtype.to_candle(), "index-select").into());
            }
            return BurnTensor::empty(&dims, self.dtype, &self.device());
        }
        let ids = self.index_tensor(indexes, "index-select")?;
        BurnTensor::check_indexes(indexes, self.dims[d], "index-select")?;
        let t = by_kind!(
            self,
            "index-select",
            |t| Dispatch::float_select(t, d, ids.clone()),
            Dispatch::int_select(t, d, ids)
        );
        BurnTensor::wrap(t, dims)
    }

    /// The elements along `dim` at `indexes`, which has the output's shape (its other dims at most the tensor's).
    pub fn gather<I: Dim>(&self, indexes: &BurnTensor, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "gather")?;
        let fits = indexes.dims.len() == self.dims.len()
            && self
                .dims
                .iter()
                .zip(&indexes.dims)
                .enumerate()
                .all(|(i, (&a, &b))| i == d || a >= b);
        if !fits {
            return Err(shape_mismatch("gather", &self.dims, &indexes.dims));
        }
        if indexes.is_empty() {
            return BurnTensor::empty(&indexes.dims, self.dtype, &self.device());
        }
        BurnTensor::check_indexes(indexes, self.dims[d], "gather")?;
        // Burn gathers over a source of the index's own extent in the other dims
        let mut source = self.clone();
        for (i, &n) in indexes.dims.iter().enumerate() {
            if i != d && n < source.dims[i] {
                source = source.narrow(i, 0, n)?;
            }
        }
        let ids = self.index_tensor(indexes, "gather")?;
        let t = by_kind!(
            source,
            "gather",
            |t| Dispatch::float_gather(d, t, ids.clone()),
            Dispatch::int_gather(d, t, ids)
        );
        BurnTensor::wrap(t, indexes.dims.clone())
    }

    /// The rows of a rank 2 table at a rank 1 `ids`.
    pub fn embedding(&self, ids: &BurnTensor) -> Result<BurnTensor> {
        if self.dims.len() != 2 || ids.dims.len() != 1 {
            return Err(shape_mismatch("embedding", &self.dims, &ids.dims));
        }
        self.index_select(ids, 0)
    }

    fn scatter_with<I: Dim>(
        &self,
        indexes: &BurnTensor,
        source: &BurnTensor,
        dim: I,
        update: IndexingUpdateOp,
        op: &'static str,
    ) -> Result<BurnTensor> {
        let d = self.index(dim, op)?;
        let fits = source.dims.len() == self.dims.len()
            && self
                .dims
                .iter()
                .zip(&source.dims)
                .enumerate()
                .all(|(i, (&a, &b))| i == d || a == b);
        if !fits {
            return Err(shape_mismatch("scatter (self, src)", &self.dims, &source.dims));
        }
        if indexes.dims != source.dims {
            return Err(shape_mismatch("scatter (indexes, src)", &indexes.dims, &source.dims));
        }
        self.same_dtype(source, op)?;
        if indexes.is_empty() {
            return Ok(self.clone());
        }
        BurnTensor::check_indexes(indexes, self.dims[d], op)?;
        let ids = self.index_tensor(indexes, op)?;
        let (t, v) = (self.inner(), source.inner());
        let out = if self.is_float() {
            run(op, || Dispatch::float_scatter(d, t, ids, v, update))?
        } else {
            run(op, || Dispatch::int_scatter(d, t, ids, v, update))?
        };
        self.like(out)
    }

    pub fn scatter<I: Dim>(&self, indexes: &BurnTensor, source: &BurnTensor, dim: I) -> Result<BurnTensor> {
        self.scatter_with(indexes, source, dim, IndexingUpdateOp::Assign, "scatter")
    }

    pub fn scatter_add<I: Dim>(&self, indexes: &BurnTensor, source: &BurnTensor, dim: I) -> Result<BurnTensor> {
        self.scatter_with(indexes, source, dim, IndexingUpdateOp::Add, "scatter-add")
    }

    /// `parts` joined along `dim`, as candle's (one dtype, the other dims equal).
    pub fn cat<D: Dim>(parts: &[&BurnTensor], dim: D) -> Result<BurnTensor> {
        let Some(first) = parts.first() else {
            return Err(CandleError::OpRequiresAtLeastOneTensor { op: "cat" }.into());
        };
        let d = first.index(dim, "cat")?;
        let mut dims = first.dims.clone();
        dims[d] = 0;
        for (n, part) in parts.iter().enumerate() {
            first.same_dtype(part, "cat")?;
            let fits = part.dims.len() == first.dims.len()
                && part
                    .dims
                    .iter()
                    .zip(&first.dims)
                    .enumerate()
                    .all(|(i, (&a, &b))| i == d || a == b);
            if !fits {
                return Err(CandleError::ShapeMismatchCat {
                    dim: d,
                    first_shape: shape(&first.dims),
                    n: n + 1,
                    nth_shape: shape(&part.dims),
                }
                .into());
            }
            dims[d] += part.dims[d];
        }
        // the empty parts add nothing, and must not reach Burn (BurnTensor::empty)
        let full: Vec<&&BurnTensor> = parts.iter().filter(|p| !p.is_empty()).collect();
        match full.as_slice() {
            [] => return BurnTensor::empty(&dims, first.dtype, &first.device()),
            [one] if one.dims == dims => return Ok((**one).clone()),
            _ => {}
        }
        let ts: Vec<DispatchTensor> = full.iter().map(|p| p.inner()).collect();
        let t = if first.is_float() {
            run("cat", || Dispatch::float_cat(ts, d))?
        } else {
            run("cat", || Dispatch::int_cat(ts, d))?
        };
        BurnTensor::wrap(t, dims)
    }

    /// `self` with `src` written along `dim` from `offset` (candle's `slice_set`, as a value). Burn writes in place when
    /// `self` holds its tensor alone (no clone or view of it alive), else it copies first.
    pub fn slice_assign<I: Dim>(self, src: &BurnTensor, dim: I, offset: usize) -> Result<BurnTensor> {
        let d = self.index(dim, "slice_assign")?;
        self.same_dtype(src, "slice_assign")?;
        let fits = src.dims.len() == self.dims.len()
            && src
                .dims
                .iter()
                .zip(&self.dims)
                .enumerate()
                .all(|(i, (&a, &b))| if i == d { offset + a <= b } else { a == b });
        if !fits {
            return Err(Error::msg(format!(
                "slice_assign: a source of {:?} does not fit {:?} at {offset} along dim {d}",
                src.dims, self.dims
            )));
        }
        if src.is_empty() {
            return Ok(self);
        }
        let slices: Vec<Slice> = (0..self.dims.len())
            .map(|i| {
                if i == d {
                    Slice::new(offset as isize, Some((offset + src.dims[d]) as isize), 1)
                } else {
                    Slice::full()
                }
            })
            .collect();
        let (dims, float) = (self.dims.clone(), self.is_float());
        let t = Arc::try_unwrap(self.t).unwrap_or_else(|shared| (*shared).clone());
        let value = src.inner();
        let out = if float {
            run("slice_assign", || Dispatch::float_slice_assign(t, &slices, value))?
        } else {
            run("slice_assign", || Dispatch::int_slice_assign(t, &slices, value))?
        };
        BurnTensor::wrap(out, dims)
    }

    /// `parts` stacked along a new dim `dim`.
    pub fn stack<D: Dim>(parts: &[&BurnTensor], dim: D) -> Result<BurnTensor> {
        let Some(first) = parts.first() else {
            return Err(CandleError::OpRequiresAtLeastOneTensor { op: "stack" }.into());
        };
        let d = dim.to_index_plus_one(&shape(&first.dims), "stack")?;
        let lifted = parts.iter().map(|p| p.unsqueeze(d)).collect::<Result<Vec<_>>>()?;
        let refs: Vec<&BurnTensor> = lifted.iter().collect();
        BurnTensor::cat(&refs, d)
    }
}

/// Conversions.
impl BurnTensor {
    /// The tensor at `dtype` (no copy when it already is).
    pub fn to_dtype(&self, dtype: DType) -> Result<BurnTensor> {
        if dtype == self.dtype {
            return Ok(self.clone());
        }
        self.device().check_dtype(dtype, "to_dtype")?;
        let t = self.inner();
        let out = match (self.is_float(), dtype.is_float()) {
            (true, true) => {
                let to = float_dtype(dtype, "to_dtype")?;
                run("to_dtype", || Dispatch::float_cast(t, to))?
            }
            (true, false) => {
                let to = int_dtype(dtype, "to_dtype")?;
                run("to_dtype", || Dispatch::float_into_int(t, to))?
            }
            (false, true) => {
                let to = float_dtype(dtype, "to_dtype")?;
                run("to_dtype", || Dispatch::int_into_float(t, to))?
            }
            (false, false) => {
                let to = int_dtype(dtype, "to_dtype")?;
                let cast = self.like(run("to_dtype", || Dispatch::int_cast(t, to))?)?;
                // a cast that holds every value keeps them, so their range (an argmax made i64 by a script)
                return Ok(match self.range() {
                    Some((lo, hi)) if holds(dtype, lo) && holds(dtype, hi) => cast.with_range(lo, hi),
                    _ => cast,
                });
            }
        };
        self.like(out)
    }
}

/// The network operations.
impl BurnTensor {
    /// The matrix product over the last two dims, the batch dims equal, as candle's.
    pub fn matmul(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
        let (a, b) = (&self.dims, &rhs.dims);
        let r = a.len();
        if r < 2 || b.len() != r || a[..r - 2] != b[..r - 2] || a[r - 1] != b[r - 2] {
            return Err(shape_mismatch("matmul", a, b));
        }
        self.same_dtype(rhs, "matmul")?;
        self.float_only("matmul")?;
        let mut dims = a[..r - 1].to_vec();
        dims.push(b[r - 1]);
        // At half precision on CUDA a batch of 1 is multiplied at rank 2: Burn's main (cubek 0.4.0-pre) panics on
        // CUDA's TMA routines (sm_90 and newer) on a half precision product of rank 3 or more whose batch is 1 and
        // whose rhs is column-major (a transposed weight), tracel-ai/cubek#1310; the same product of rank 2 runs. Not
        // at f32, where it runs and rank 2 is slower (an ASR decode step 31 ms against 27 on the RTX 5070 Ti).
        if r > 2
            && matches!(self.dtype, DType::BF16 | DType::F16)
            && a[..r - 2].iter().all(|&d| d == 1)
            && self.device().is_cuda()
        {
            let x = self.reshaped(a[r - 2..].to_vec())?;
            let y = rhs.reshaped(b[r - 2..].to_vec())?;
            return x.matmul(&y)?.reshaped(dims);
        }
        let (x, y) = (self.inner(), rhs.inner());
        BurnTensor::wrap(run("matmul", || Dispatch::float_matmul(x, y))?, dims)
    }

    /// The matrix product with the batch dims broadcast, as candle's (its shape rule and texts).
    pub fn broadcast_matmul(&self, rhs: &BurnTensor) -> Result<BurnTensor> {
        let (a, b) = (&self.dims, &rhs.dims);
        if a.len() < 2 || b.len() < 2 {
            return Err(Error::Candle(CandleError::Msg(format!(
                "only 2d matrixes are supported {:?} {:?}",
                shape(a),
                shape(b)
            ))));
        }
        let (m, k) = (a[a.len() - 2], a[a.len() - 1]);
        let (rk, n) = (b[b.len() - 2], b[b.len() - 1]);
        if k != rk {
            return Err(Error::Candle(CandleError::Msg(format!(
                "different inner dimensions in broadcast matmul {:?} {:?}",
                shape(a),
                shape(b)
            ))));
        }
        let batch =
            shape(&a[..a.len() - 2]).broadcast_shape_binary_op(&shape(&b[..b.len() - 2]), "broadcast_matmul")?;
        let l = [batch.dims(), &[m, k]].concat();
        let r = [batch.dims(), &[k, n]].concat();
        self.broadcast_as(l)?.matmul(&rhs.broadcast_as(r)?)
    }

    pub fn softmax<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "softmax")?;
        self.float_only("softmax")?;
        let t = self.inner();
        self.like(run("softmax", || <Dispatch as ActivationOps<Dispatch>>::softmax(t, d))?)
    }

    pub fn log_softmax<I: Dim>(&self, dim: I) -> Result<BurnTensor> {
        let d = self.index(dim, "log_softmax")?;
        self.float_only("log_softmax")?;
        let t = self.inner();
        self.like(run("log_softmax", || {
            <Dispatch as ActivationOps<Dispatch>>::log_softmax(t, d)
        })?)
    }

    pub fn leaky_relu(&self, slope: f64) -> Result<BurnTensor> {
        self.float_only("leaky_relu")?;
        let t = self.inner();
        self.like(run("leaky_relu", || {
            <Dispatch as ActivationOps<Dispatch>>::leaky_relu(t, Scalar::Float(slope))
        })?)
    }

    /// The input in f32 when it is a half precision float (candle_nn's norms compute in f32 there), and back.
    fn in_f32(&self, f: impl FnOnce(&BurnTensor) -> Result<BurnTensor>) -> Result<BurnTensor> {
        match self.dtype {
            DType::F16 | DType::BF16 => f(&self.to_dtype(DType::F32)?)?.to_dtype(self.dtype),
            _ => f(self),
        }
    }

    /// RMS norm over the last dim, scaled by `alpha`: `x / sqrt(mean(x^2) + eps) * alpha`.
    pub fn rms_norm(&self, alpha: &BurnTensor, eps: f32) -> Result<BurnTensor> {
        self.float_only("rms-norm")?;
        let last = self
            .dims
            .len()
            .checked_sub(1)
            .ok_or_else(|| shape_mismatch("rms-norm", &self.dims, &alpha.dims))?;
        if alpha.dims != [self.dims[last]] {
            return Err(shape_mismatch("rms-norm", &self.dims, &alpha.dims));
        }
        self.in_f32(|x| {
            let scale = x
                .sqr()?
                .mean_keepdim(last)?
                .affine(1.0, f64::from(eps))?
                .sqrt()?
                .recip()?;
            x.broadcast_mul(&scale)?.broadcast_mul(&alpha.to_dtype(x.dtype)?)
        })
    }

    /// Layer norm over the last dim: `(x - mean) / sqrt(var + eps) * alpha + beta`.
    pub fn layer_norm(&self, alpha: &BurnTensor, beta: &BurnTensor, eps: f32) -> Result<BurnTensor> {
        self.float_only("layer-norm")?;
        let last = self
            .dims
            .len()
            .checked_sub(1)
            .ok_or_else(|| shape_mismatch("layer-norm", &self.dims, &alpha.dims))?;
        if alpha.dims != [self.dims[last]] || beta.dims != alpha.dims {
            return Err(shape_mismatch("layer-norm", &self.dims, &alpha.dims));
        }
        self.in_f32(|x| {
            let centred = x.broadcast_sub(&x.mean_keepdim(last)?)?;
            let scale = centred
                .sqr()?
                .mean_keepdim(last)?
                .affine(1.0, f64::from(eps))?
                .sqrt()?
                .recip()?;
            centred
                .broadcast_mul(&scale)?
                .broadcast_mul(&alpha.to_dtype(x.dtype)?)?
                .broadcast_add(&beta.to_dtype(x.dtype)?)
        })
    }

    /// Rotary embedding of `[batch, heads, seq, dim]` by `cos` and `sin` of `[seq, dim / 2]` (or `[batch, seq, dim /
    /// 2]`): the halves rotated, or with `interleaved` the pairs, as candle_nn's `rope` and `rope_i`.
    pub fn rope(&self, cos: &BurnTensor, sin: &BurnTensor, interleaved: bool) -> Result<BurnTensor> {
        let op = if interleaved { "rope-i" } else { "rope" };
        let [b, h, t, d] = self.dims[..] else {
            return Err(shape_mismatch(op, &self.dims, &cos.dims));
        };
        let half = d / 2;
        let fits = |c: &BurnTensor| c.dims == [t, half] || c.dims == [b, t, half];
        if d % 2 != 0 || !fits(cos) || cos.dims != sin.dims {
            return Err(shape_mismatch(op, &self.dims, &cos.dims));
        }
        let lift = |c: &BurnTensor| -> Result<BurnTensor> {
            let batch = if c.dims.len() == 3 { b } else { 1 };
            let dims = if interleaved {
                vec![batch, 1, t, half, 1]
            } else {
                vec![batch, 1, t, half]
            };
            c.to_dtype(self.dtype)?.reshaped(dims)
        };
        let (c, s) = (lift(cos)?, lift(sin)?);
        if interleaved {
            let pairs = self.reshaped(vec![b, h, t, half, 2])?;
            let (x0, x1) = (pairs.narrow(4, 0, 1)?, pairs.narrow(4, 1, 1)?);
            let o0 = x0.broadcast_mul(&c)?.sub(&x1.broadcast_mul(&s)?)?;
            let o1 = x0.broadcast_mul(&s)?.add(&x1.broadcast_mul(&c)?)?;
            BurnTensor::cat(&[&o0, &o1], 4)?.reshaped(vec![b, h, t, d])
        } else {
            let (x1, x2) = (self.narrow(3, 0, half)?, self.narrow(3, half, half)?);
            let o1 = x1.broadcast_mul(&c)?.sub(&x2.broadcast_mul(&s)?)?;
            let o2 = x2.broadcast_mul(&c)?.add(&x1.broadcast_mul(&s)?)?;
            BurnTensor::cat(&[&o1, &o2], 3)
        }
    }

    /// The checks candle's convolutions make: input and kernel of `rank` dims, the input's channels the kernel's times
    /// `groups`, one dtype, floats.
    fn conv_checks(&self, kernel: &BurnTensor, rank: usize, channels: usize, op: &'static str) -> Result<()> {
        if self.dims.len() != rank || kernel.dims.len() != rank || self.dims[1] != channels {
            return Err(shape_mismatch(op, &self.dims, &kernel.dims));
        }
        self.same_dtype(kernel, op)?;
        self.float_only(op)
    }

    /// A convolution's spatial dims: each padded input at least as long as the dilated kernel, so the output has at
    /// least one element (Burn would underflow its output size and panic).
    fn conv_lengths(&self, kernel: &BurnTensor, padding: usize, dilation: usize, op: &'static str) -> Result<()> {
        for (&l, &k) in self.dims[2..].iter().zip(&kernel.dims[2..]) {
            if k == 0 || l + 2 * padding < dilation * (k - 1) + 1 {
                return Err(Error::msg(format!(
                    "{op}: the kernel ({k}, dilation {dilation}) is longer than the input ({l}) with its padding \
                     ({padding} each side), input {:?}, kernel {:?}",
                    self.dims, kernel.dims
                )));
            }
        }
        Ok(())
    }

    /// Burn's attention over `[batch, heads, seq, dim]` (`k` and `v` with `self`'s heads), bottom-right causal when
    /// `causal`, `scale` `1 / sqrt(dim)` when `None`.
    pub fn attention(&self, k: &BurnTensor, v: &BurnTensor, scale: Option<f64>, causal: bool) -> Result<BurnTensor> {
        let fits = self.dims.len() == 4
            && k.dims.len() == 4
            && v.dims.len() == 4
            && k.dims[..2] == self.dims[..2]
            && v.dims[..3] == k.dims[..3]
            && k.dims[3] == self.dims[3];
        if !fits {
            return Err(shape_mismatch("attention", &self.dims, &k.dims));
        }
        self.same_dtype(k, "attention")?;
        self.same_dtype(v, "attention")?;
        self.float_only("attention")?;
        let dims = vec![self.dims[0], self.dims[1], self.dims[2], v.dims[3]];
        // Built without autotune (CUDA and Vulkan, plans/ML-Burn-Engine.md BE4) Burn takes its separate kernels (the
        // whole score matrix; QK^T made in the input's dtype, then scaled); there the queries are scaled first and the
        // scale given as 1: the same product, its scores smaller by the scale (sqrt(head_dim) by default), so a half
        // precision QK^T is less likely to overflow. With autotune (Metal) cubek's tile routines take the attention at
        // any scale; the queries are scaled first there too where one length is four times the other or a scale is
        // given, as under Burn 0.22.1, whose flash kernel could not launch there on CUDA ("No tile size is
        // available"; Burn's main runs those shapes, checked on CUDA and Vulkan with autotune 2026-12-09).
        let (sq, skv) = (self.dims[2], k.dims[2]);
        let device = self.device();
        let separate = !self.is_cpu()
            && (scale.is_some() || device.is_cuda() || device.is_vulkan() || skv >= 4 * sq || sq >= 4 * skv);
        let (q, scale) = if separate {
            let s = scale.unwrap_or_else(|| 1.0 / (self.dims[3] as f64).sqrt());
            (self.mul_scalar(s)?, Some(1.0))
        } else {
            (self.clone(), scale)
        };
        let options = burn_std::AttentionModuleOptions {
            scale,
            softcap: None,
            is_causal: causal,
            causal_alignment: burn_std::CausalAlignment::BottomRight,
            sliding_window: None,
        };
        let (q, k, v) = (q.inner(), k.inner(), v.inner());
        let t = run("attention", || {
            <Dispatch as ModuleOps<Dispatch>>::attention(q, k, v, None, None, None, options)
        })?;
        BurnTensor::wrap(t, dims)
    }

    /// A 1D convolution: `self` `[batch, in, length]`, `kernel` `[out, in / groups, k]`.
    pub fn conv1d(
        &self,
        kernel: &BurnTensor,
        padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<BurnTensor> {
        let per_group = kernel.dims.get(1).copied().unwrap_or(0);
        self.conv_checks(kernel, 3, per_group * groups, "conv1d")?;
        self.conv_lengths(kernel, padding, dilation, "conv1d")?;
        let (x, w) = (self.inner(), kernel.inner());
        let options = ConvOptions::new([stride], [padding], [dilation], groups);
        let t = run("conv1d", || {
            <Dispatch as ModuleOps<Dispatch>>::conv1d(x, w, None, options)
        })?;
        BurnTensor::wrap_shaped(t)
    }

    /// A 2D convolution: `self` `[batch, in, height, width]`, `kernel` `[out, in / groups, kh, kw]`.
    pub fn conv2d(
        &self,
        kernel: &BurnTensor,
        padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<BurnTensor> {
        let per_group = kernel.dims.get(1).copied().unwrap_or(0);
        self.conv_checks(kernel, 4, per_group * groups, "conv2d")?;
        self.conv_lengths(kernel, padding, dilation, "conv2d")?;
        let (x, w) = (self.inner(), kernel.inner());
        let options = ConvOptions::new([stride; 2], [padding; 2], [dilation; 2], groups);
        let t = run("conv2d", || {
            <Dispatch as ModuleOps<Dispatch>>::conv2d(x, w, None, options)
        })?;
        BurnTensor::wrap_shaped(t)
    }

    /// A 1D transposed convolution: `self` `[batch, in, length]`, `kernel` `[in, out / groups, k]`.
    pub fn conv_transpose1d(
        &self,
        kernel: &BurnTensor,
        padding: usize,
        output_padding: usize,
        stride: usize,
        dilation: usize,
        groups: usize,
    ) -> Result<BurnTensor> {
        let channels = kernel.dims.first().copied().unwrap_or(0);
        self.conv_checks(kernel, 3, channels, "conv_transpose1d")?;
        // the output, (l - 1) * stride + dilation * (k - 1) + output_padding + 1 - 2 * padding, has an element
        let (l, k) = (self.dims[2], kernel.dims[2]);
        if l == 0 || k == 0 || (l - 1) * stride + dilation * (k - 1) + output_padding < 2 * padding {
            return Err(Error::msg(format!(
                "conv_transpose1d: the padding ({padding} each side) leaves no output, input {:?}, kernel {:?}",
                self.dims, kernel.dims
            )));
        }
        let (x, w) = (self.inner(), kernel.inner());
        let options = ConvTransposeOptions::new([stride], [padding], [output_padding], [dilation], groups);
        let t = run("conv_transpose1d", || {
            <Dispatch as ModuleOps<Dispatch>>::conv_transpose1d(x, w, None, options)
        })?;
        BurnTensor::wrap_shaped(t)
    }
}

/// Whether an int `dtype` holds `v`.
fn holds(dtype: DType, v: i64) -> bool {
    match dtype {
        DType::U8 => (0..=i64::from(u8::MAX)).contains(&v),
        DType::U32 => (0..=i64::from(u32::MAX)).contains(&v),
        DType::I16 => (i64::from(i16::MIN)..=i64::from(i16::MAX)).contains(&v),
        DType::I32 => (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v),
        DType::I64 => true,
        _ => false,
    }
}

#[cfg(test)]
thread_local! {
    /// The index checks that read their indexes back to the host, on this thread (the tests' count).
    pub(super) static INDEX_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
