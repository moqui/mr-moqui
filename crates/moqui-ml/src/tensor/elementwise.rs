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

//! Element by element: the unary functions, the binary ones on equal shapes and their `broadcast_*` forms,
//! comparisons (to `u8` 0 and 1), `where_cond`, and the ones with scalar arguments (`affine`, `powf`, `elu`, `clamp`).

#[cfg(feature = "burn")]
use super::{burn_arm::Rhs, Error};
use super::{Result, Tensor, TensorOrScalar};

/// Operations of a tensor and a [`TensorOrScalar`]: a scalar is taken at the tensor's dtype and shape.
macro_rules! with_operand {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[inline]
            pub fn $name<'a>(&self, rhs: impl Into<TensorOrScalar<'a>>) -> Result<Tensor> {
                match (self, rhs.into()) {
                    #[cfg(any(feature = "cuda", feature = "metal"))]
                    (Tensor::Candle(t), TensorOrScalar::Scalar(v)) if $crate::tensor::gpu_lacks(&[t]) => {
                        $crate::tensor::on_candle_host(&[self], |h| h[0].$name(v))
                    }
                    #[cfg(any(feature = "cuda", feature = "metal"))]
                    (Tensor::Candle(t), TensorOrScalar::Tensor(o @ Tensor::Candle(b)))
                        if $crate::tensor::gpu_lacks(&[t, b]) =>
                    {
                        $crate::tensor::on_candle_host(&[self, o], |h| h[0].$name(&h[1]))
                    }
                    (Tensor::Candle(t), TensorOrScalar::Scalar(v)) => Ok(Tensor::Candle(t.$name(v)?)),
                    (Tensor::Candle(t), TensorOrScalar::Tensor(Tensor::Candle(b))) => Ok(Tensor::Candle(t.$name(b)?)),
                    #[cfg(feature = "burn")]
                    (Tensor::Burn(t), TensorOrScalar::Scalar(v)) if t.is_empty() => {
                        $crate::tensor::on_host(&[self], |h| h[0].$name(v))
                    }
                    #[cfg(feature = "burn")]
                    (Tensor::Burn(t), TensorOrScalar::Tensor(o @ Tensor::Burn(b))) if t.is_empty() || b.is_empty() => {
                        $crate::tensor::on_host(&[self, o], |h| h[0].$name(&h[1]))
                    }
                    #[cfg(feature = "burn")]
                    (Tensor::Burn(t), TensorOrScalar::Scalar(v)) => Ok(Tensor::Burn(t.$name(Rhs::Scalar(v))?)),
                    #[cfg(feature = "burn")]
                    (Tensor::Burn(t), TensorOrScalar::Tensor(Tensor::Burn(b))) => {
                        Ok(Tensor::Burn(t.$name(Rhs::Tensor(b))?))
                    }
                    #[cfg(feature = "burn")]
                    (a, TensorOrScalar::Tensor(b)) => Err(Error::mixed(stringify!($name), &[a, b])),
                }
            }
        )*
    };
}

impl Tensor {
    unary!(
        abs,
        neg,
        exp,
        log,
        sqrt,
        sqr,
        recip,
        sin,
        cos,
        tanh,
        erf,
        floor,
        ceil,
        round,
        sign,
        relu,
        silu,
        /// GELU, tanh's approximation.
        gelu,
        /// GELU, exact (erf's).
        gelu_erf,
    );

    binary!(add, sub, mul, div, pow);

    binary!(
        broadcast_add,
        broadcast_sub,
        broadcast_mul,
        broadcast_div,
        broadcast_maximum,
        broadcast_minimum,
        broadcast_pow,
        broadcast_eq,
        broadcast_ne,
        broadcast_lt,
        broadcast_le,
        broadcast_gt,
        broadcast_ge,
    );

    with_operand!(
        /// The larger of each element and `rhs` (a tensor of the same shape, or a scalar).
        maximum,
        /// The smaller of each element and `rhs` (a tensor of the same shape, or a scalar).
        minimum,
        eq,
        ne,
        lt,
        le,
        gt,
        ge,
    );

    /// `self * mul + add`.
    #[inline]
    pub fn affine(&self, mul: f64, add: f64) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].affine(mul, add)),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.affine(mul, add)?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[self], |h| h[0].affine(mul, add)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.affine(mul, add)?)),
        }
    }

    #[inline]
    pub fn powf(&self, e: f64) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].powf(e)),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.powf(e)?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[self], |h| h[0].powf(e)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.powf(e)?)),
        }
    }

    #[inline]
    pub fn elu(&self, alpha: f64) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].elu(alpha)),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.elu(alpha)?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[self], |h| h[0].elu(alpha)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.elu(alpha)?)),
        }
    }

    /// Each element held between `min` and `max` (tensors of the same shape, or scalars), as candle's: the larger of
    /// it and `min`, then the smaller of that and `max`.
    #[inline]
    pub fn clamp<'a, 'b>(
        &self,
        min: impl Into<TensorOrScalar<'a>>,
        max: impl Into<TensorOrScalar<'b>>,
    ) -> Result<Tensor> {
        self.maximum(min)?.minimum(max)
    }

    /// `on_true` where `self` (a `u8` or `u32` mask) is not zero, else `on_false`; all three of one shape.
    #[inline]
    pub fn where_cond(&self, on_true: &Tensor, on_false: &Tensor) -> Result<Tensor> {
        match (self, on_true, on_false) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor::Candle(c), Tensor::Candle(a), Tensor::Candle(b)) if super::gpu_lacks(&[c, a, b]) => {
                super::on_candle_host(&[self, on_true, on_false], |h| h[0].where_cond(&h[1], &h[2]))
            }
            (Tensor::Candle(c), Tensor::Candle(a), Tensor::Candle(b)) => Ok(Tensor::Candle(c.where_cond(a, b)?)),
            #[cfg(feature = "burn")]
            (Tensor::Burn(c), Tensor::Burn(a), Tensor::Burn(b)) if c.is_empty() || a.is_empty() || b.is_empty() => {
                super::on_host(&[self, on_true, on_false], |h| h[0].where_cond(&h[1], &h[2]))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(c), Tensor::Burn(a), Tensor::Burn(b)) => Ok(Tensor::Burn(c.where_cond(a, b)?)),
            #[cfg(feature = "burn")]
            _ => Err(Error::mixed("where_cond", &[self, on_true, on_false])),
        }
    }
}

/// `+`, `-`, `*` and `/` of two tensors (of one shape) or of a tensor and an `f64`, giving a `Result` as candle's do.
macro_rules! operator {
    ($trait:ident, $fn:ident, $scalar:ident) => {
        impl std::ops::$trait<&Tensor> for &Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: &Tensor) -> Result<Tensor> {
                Tensor::$fn(self, rhs)
            }
        }

        impl std::ops::$trait<Tensor> for Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: Tensor) -> Result<Tensor> {
                std::ops::$trait::$fn(&self, &rhs)
            }
        }

        impl std::ops::$trait<&Tensor> for Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: &Tensor) -> Result<Tensor> {
                std::ops::$trait::$fn(&self, rhs)
            }
        }

        impl std::ops::$trait<Tensor> for &Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: Tensor) -> Result<Tensor> {
                std::ops::$trait::$fn(self, &rhs)
            }
        }

        impl std::ops::$trait<f64> for &Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: f64) -> Result<Tensor> {
                match self {
                    #[cfg(any(feature = "cuda", feature = "metal"))]
                    Tensor::Candle(a) if $crate::tensor::gpu_lacks(&[a]) => {
                        $crate::tensor::on_candle_host(&[self], |h| std::ops::$trait::$fn(&h[0], rhs))
                    }
                    Tensor::Candle(a) => Ok(Tensor::Candle(std::ops::$trait::$fn(a, rhs)?)),
                    #[cfg(feature = "burn")]
                    Tensor::Burn(a) if a.is_empty() => {
                        $crate::tensor::on_host(&[self], |h| std::ops::$trait::$fn(&h[0], rhs))
                    }
                    #[cfg(feature = "burn")]
                    Tensor::Burn(a) => Ok(Tensor::Burn(a.$scalar(rhs)?)),
                }
            }
        }

        impl std::ops::$trait<f64> for Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: f64) -> Result<Tensor> {
                std::ops::$trait::$fn(&self, rhs)
            }
        }
    };
}

operator!(Add, add, add_scalar);
operator!(Sub, sub, sub_scalar);
operator!(Mul, mul, mul_scalar);
operator!(Div, div, div_scalar);
