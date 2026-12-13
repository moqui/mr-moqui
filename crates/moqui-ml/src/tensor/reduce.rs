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

//! Reductions, with the reduced dims kept (`*_keepdim`) or dropped, over the whole tensor (`*_all`), and `cumsum`.

use super::{Dim, Dims, Result, Tensor};

/// Reductions over a set of dims, each passed to the engine's own of the same name.
macro_rules! over_dims {
    ($($name:ident),* $(,)?) => {
        $(
            #[inline]
            pub fn $name<I: Dims>(&self, dims: I) -> Result<Tensor> {
                match self {
                    #[cfg(any(feature = "cuda", feature = "metal"))]
                    Tensor::Candle(t) if $crate::tensor::gpu_lacks(&[t]) => {
                        $crate::tensor::on_candle_host(&[self], |h| h[0].$name(dims))
                    }
                    Tensor::Candle(t) => Ok(Tensor::Candle(t.$name(dims)?)),
                    #[cfg(feature = "burn")]
                    Tensor::Burn(t) if t.is_empty() => $crate::tensor::on_host(&[self], |h| h[0].$name(dims)),
                    #[cfg(feature = "burn")]
                    Tensor::Burn(t) => Ok(Tensor::Burn(t.$name(dims)?)),
                }
            }
        )*
    };
}

impl Tensor {
    along_dim!(
        max,
        max_keepdim,
        min,
        min_keepdim,
        argmax,
        argmax_keepdim,
        argmin,
        argmin_keepdim,
        /// The running sum along `dim`.
        cumsum,
    );

    unary!(sum_all, mean_all, max_all, min_all);

    over_dims!(sum, sum_keepdim, mean, mean_keepdim);
}
