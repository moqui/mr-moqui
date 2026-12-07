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

    #[inline]
    pub fn sum<I: Dims>(&self, dims: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.sum(dims)?)),
        }
    }

    #[inline]
    pub fn sum_keepdim<I: Dims>(&self, dims: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.sum_keepdim(dims)?)),
        }
    }

    #[inline]
    pub fn mean<I: Dims>(&self, dims: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.mean(dims)?)),
        }
    }

    #[inline]
    pub fn mean_keepdim<I: Dims>(&self, dims: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.mean_keepdim(dims)?)),
        }
    }
}
