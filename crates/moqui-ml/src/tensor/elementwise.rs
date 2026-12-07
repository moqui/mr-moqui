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

    /// `self * mul + add`.
    #[inline]
    pub fn affine(&self, mul: f64, add: f64) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.affine(mul, add)?)),
        }
    }

    #[inline]
    pub fn powf(&self, e: f64) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.powf(e)?)),
        }
    }

    #[inline]
    pub fn elu(&self, alpha: f64) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.elu(alpha)?)),
        }
    }

    /// The larger of each element and `rhs` (a tensor of the same shape, or a scalar).
    #[inline]
    pub fn maximum<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.maximum(rhs.to_candle())?)),
        }
    }

    /// The smaller of each element and `rhs` (a tensor of the same shape, or a scalar).
    #[inline]
    pub fn minimum<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.minimum(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn clamp<T1: TensorOrScalar, T2: TensorOrScalar>(&self, min: T1, max: T2) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.clamp(min.to_candle(), max.to_candle())?)),
        }
    }

    #[inline]
    pub fn eq<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.eq(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn ne<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.ne(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn lt<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.lt(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn le<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.le(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn gt<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.gt(rhs.to_candle())?)),
        }
    }

    #[inline]
    pub fn ge<T: TensorOrScalar>(&self, rhs: T) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.ge(rhs.to_candle())?)),
        }
    }

    /// `on_true` where `self` (a `u8` or `u32` mask) is not zero, else `on_false`; all three of one shape.
    #[inline]
    pub fn where_cond(&self, on_true: &Tensor, on_false: &Tensor) -> Result<Tensor> {
        match (self, on_true, on_false) {
            (Tensor::Candle(c), Tensor::Candle(a), Tensor::Candle(b)) => Ok(Tensor::Candle(c.where_cond(a, b)?)),
        }
    }
}

/// `+`, `-`, `*` and `/` of two tensors (of one shape) or of a tensor and an `f64`, giving a `Result` as candle's do.
macro_rules! operator {
    ($trait:ident, $fn:ident) => {
        impl std::ops::$trait<&Tensor> for &Tensor {
            type Output = Result<Tensor>;

            #[inline]
            fn $fn(self, rhs: &Tensor) -> Result<Tensor> {
                match (self, rhs) {
                    (Tensor::Candle(a), Tensor::Candle(b)) => Ok(Tensor::Candle(std::ops::$trait::$fn(a, b)?)),
                }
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
                    Tensor::Candle(a) => Ok(Tensor::Candle(std::ops::$trait::$fn(a, rhs)?)),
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

operator!(Add, add);
operator!(Sub, sub);
operator!(Mul, mul);
operator!(Div, div);
