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

//! Shape and layout: reshape, views (`narrow`, `transpose`, `permute`, `squeeze`, `broadcast_as`), copies
//! (`contiguous`, `copy`, `flip`, `roll`, `repeat`, `pad_with_zeros`), indexing and gathering (`get`,
//! `index_select`, `gather`, `scatter`, `scatter_add`, `embedding`), and `slice_set`, the one write into a storage.

use super::{Dim, Dims, Result, Shape, ShapeWithOneHole, Tensor};

impl Tensor {
    unary!(
        /// The same elements in a storage of their own, in row-major order (no copy when they already are).
        contiguous,
        /// A copy with a storage of its own.
        copy,
        /// The last two dims swapped.
        t,
        /// All dims as one.
        flatten_all,
    );

    along_dim!(squeeze, unsqueeze);

    #[inline]
    pub fn reshape<S: ShapeWithOneHole>(&self, shape: S) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.reshape(shape)?)),
        }
    }

    /// `len` elements of `dim` from `start`, a view.
    #[inline]
    pub fn narrow<I: Dim>(&self, dim: I, start: usize, len: usize) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.narrow(dim, start, len)?)),
        }
    }

    /// `chunks` views of about equal size along `dim`.
    #[inline]
    pub fn chunk<I: Dim>(&self, chunks: usize, dim: I) -> Result<Vec<Tensor>> {
        match self {
            Tensor::Candle(t) => Ok(t.chunk(chunks, dim)?.into_iter().map(Tensor::Candle).collect()),
        }
    }

    #[inline]
    pub fn transpose<D1: Dim, D2: Dim>(&self, dim1: D1, dim2: D2) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.transpose(dim1, dim2)?)),
        }
    }

    #[inline]
    pub fn permute<I: Dims>(&self, dims: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.permute(dims)?)),
        }
    }

    /// Dims `start_dim` to `end_dim` (both included) as one.
    #[inline]
    pub fn flatten<D1: Dim, D2: Dim>(&self, start_dim: D1, end_dim: D2) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.flatten(start_dim, end_dim)?)),
        }
    }

    /// A view in `shape`, the dims of size 1 (or missing on the left) repeated.
    #[inline]
    pub fn broadcast_as<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.broadcast_as(shape)?)),
        }
    }

    /// A view with `left_shape`'s dims added on the left, the tensor repeated over them.
    #[inline]
    pub fn broadcast_left<S: Into<Shape>>(&self, left_shape: S) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.broadcast_left(left_shape)?)),
        }
    }

    /// The same as [`Tensor::broadcast_as`].
    #[inline]
    pub fn expand<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.expand(shape)?)),
        }
    }

    /// The tensor repeated `shape[i]` times along each dim `i`.
    #[inline]
    pub fn repeat<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.repeat(shape)?)),
        }
    }

    /// The elements of each of `dims` in reverse.
    #[inline]
    pub fn flip(&self, dims: &[usize]) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.flip(dims)?)),
        }
    }

    /// The elements of `dim` shifted by `shift`, those past the end coming round to the start.
    #[inline]
    pub fn roll<I: Dim + Clone>(&self, shift: i32, dim: I) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.roll(shift, dim)?)),
        }
    }

    /// `left` and `right` zeros added along `dim`.
    #[inline]
    pub fn pad_with_zeros<I: Dim>(&self, dim: I, left: usize, right: usize) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.pad_with_zeros(dim, left, right)?)),
        }
    }

    /// Element `i` of the first dim, a view.
    #[inline]
    pub fn get(&self, i: usize) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.get(i)?)),
        }
    }

    /// The slices of `dim` at `indexes` (a rank 1 integer tensor).
    #[inline]
    pub fn index_select<I: Dim>(&self, indexes: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes) {
            (Tensor::Candle(t), Tensor::Candle(ids)) => Ok(Tensor::Candle(t.index_select(ids, dim)?)),
        }
    }

    /// The elements along `dim` at `indexes`, which has the output's shape.
    #[inline]
    pub fn gather<I: Dim>(&self, indexes: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes) {
            (Tensor::Candle(t), Tensor::Candle(ids)) => Ok(Tensor::Candle(t.gather(ids, dim)?)),
        }
    }

    /// A copy with `source`'s elements put at `indexes` along `dim`.
    #[inline]
    pub fn scatter<I: Dim>(&self, indexes: &Tensor, source: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes, source) {
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) => {
                Ok(Tensor::Candle(t.scatter(ids, src, dim)?))
            }
        }
    }

    /// A copy with `source`'s elements added at `indexes` along `dim`.
    #[inline]
    pub fn scatter_add<I: Dim>(&self, indexes: &Tensor, source: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes, source) {
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) => {
                Ok(Tensor::Candle(t.scatter_add(ids, src, dim)?))
            }
        }
    }

    /// The rows of `self` (a rank 2 table) at `ids`.
    #[inline]
    pub fn embedding(&self, ids: &Tensor) -> Result<Tensor> {
        match (self, ids) {
            (Tensor::Candle(t), Tensor::Candle(ids)) => Ok(Tensor::Candle(t.embedding(ids)?)),
        }
    }

    /// Writes `src` into this tensor's storage along `dim` from `offset`: every tensor sharing the storage sees it.
    #[inline]
    pub fn slice_set<I: Dim>(&self, src: &Tensor, dim: I, offset: usize) -> Result<()> {
        match (self, src) {
            (Tensor::Candle(t), Tensor::Candle(src)) => Ok(t.slice_set(src, dim, offset)?),
        }
    }
}
