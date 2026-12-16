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
                    (Tensor(t), TensorOrScalar::Scalar(v)) if $crate::tensor::gpu_lacks(&[t]) => {
                        $crate::tensor::on_candle_host(&[self], |h| h[0].$name(v))
                    }
                    #[cfg(any(feature = "cuda", feature = "metal"))]
                    (Tensor(t), TensorOrScalar::Tensor(o @ Tensor(b)))
                        if $crate::tensor::gpu_lacks(&[t, b]) =>
                    {
                        $crate::tensor::on_candle_host(&[self, o], |h| h[0].$name(&h[1]))
                    }
                    (Tensor(t), TensorOrScalar::Scalar(v)) => Ok(Tensor(t.$name(v)?)),
                    (Tensor(t), TensorOrScalar::Tensor(Tensor(b))) => Ok(Tensor(t.$name(b)?)),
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
            Tensor(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].affine(mul, add)),
            Tensor(t) => Ok(Tensor(t.affine(mul, add)?)),
        }
    }

    #[inline]
    pub fn powf(&self, e: f64) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].powf(e)),
            Tensor(t) => Ok(Tensor(t.powf(e)?)),
        }
    }

    #[inline]
    pub fn elu(&self, alpha: f64) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].elu(alpha)),
            Tensor(t) => Ok(Tensor(t.elu(alpha)?)),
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
            (Tensor(c), Tensor(a), Tensor(b)) if super::gpu_lacks(&[c, a, b]) => {
                super::on_candle_host(&[self, on_true, on_false], |h| h[0].where_cond(&h[1], &h[2]))
            }
            (Tensor(c), Tensor(a), Tensor(b)) => Ok(Tensor(c.where_cond(a, b)?)),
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
                    Tensor(a) if $crate::tensor::gpu_lacks(&[a]) => {
                        $crate::tensor::on_candle_host(&[self], |h| std::ops::$trait::$fn(&h[0], rhs))
                    }
                    Tensor(a) => Ok(Tensor(std::ops::$trait::$fn(a, rhs)?)),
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
