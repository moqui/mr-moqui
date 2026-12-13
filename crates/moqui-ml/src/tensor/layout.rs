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
//! `index_select`, `gather`, `scatter`, `scatter_add`, `embedding`), and `slice_assign`, the one write into a tensor's elements.

#[cfg(feature = "burn")]
use super::Error;
use super::{Dim, Dims, Result, Shape, ShapeWithOneHole, Tensor};

/// Operations of one tensor and its arguments, passed to the engine's own of the same name.
macro_rules! pass {
    ($self:ident, $name:ident ( $($arg:expr),* )) => {
        match $self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if $crate::tensor::gpu_lacks(&[t]) => {
                $crate::tensor::on_candle_host(&[$self], |h| h[0].$name($($arg),*))
            }
            Tensor::Candle(t) => Ok(Tensor::Candle(t.$name($($arg),*)?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => $crate::tensor::on_host(&[$self], |h| h[0].$name($($arg),*)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.$name($($arg),*)?)),
        }
    };
}

/// Operations of a tensor and an index tensor and their arguments, passed to the engine's own of the same name;
/// `$empty` is the shape of the result of no ids, from the table and the ids.
macro_rules! indexed {
    ($self:ident, $ids:ident, $name:ident ( $($arg:expr),* ), $empty:expr) => {
        match ($self, $ids) {
            // no ids on candle's CUDA or Metal (which launch no kernel over no elements): the empty result made where the
            // table is, the table not copied to the host
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor::Candle(t), Tensor::Candle(ids))
                if ids.elem_count() == 0 && $crate::tensor::lacks_kernels(t.device()) && ids.device().same_device(t.device()) =>
            {
                let dims: Vec<usize> = $empty(t, ids)?;
                let host = candle_core::Tensor::zeros(dims, t.dtype(), &candle_core::Device::Cpu)?;
                Ok(Tensor::Candle($crate::tensor::candle_onto(&host, t.device())?))
            }
            // the table through the host only when its own kind lacks kernels; i32 ids are widened below
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor::Candle(t), Tensor::Candle(ids)) if $crate::tensor::gpu_lacks(&[t]) => {
                $crate::tensor::on_candle_host(&[$self, $ids], |h| h[0].$name(&h[1], $($arg),*))
            }
            (Tensor::Candle(t), Tensor::Candle(ids)) => {
                let ids = $crate::tensor::layout::candle_ids(ids)?;
                Ok(Tensor::Candle(t.$name(&ids, $($arg),*)?))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Tensor::Burn(_)) if t.is_empty() => {
                $crate::tensor::on_host(&[$self, $ids], |h| h[0].$name(&h[1], $($arg),*))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Tensor::Burn(ids)) => Ok(Tensor::Burn(t.$name(ids, $($arg),*)?)),
            #[cfg(feature = "burn")]
            (a, b) => Err(Error::mixed(stringify!($name), &[a, b])),
        }
    };
}

/// Index ids as candle's kernels take them: its CUDA and Metal index kernels (and casts) know u8, u32 and i64 ids only (an
/// i32 one is "named symbol not found"), so i32 and i16 ids are widened to i64 through the host there (ids are few); on
/// the CPU, and i32 ones on Vulkan (whose kernels read them as u32, with no wait for the GPU), they are used as they are.
pub(crate) fn candle_ids(ids: &candle_core::Tensor) -> Result<std::borrow::Cow<'_, candle_core::Tensor>> {
    match ids.dtype() {
        candle_core::DType::I32 if ids.device().is_vulkan() => Ok(std::borrow::Cow::Borrowed(ids)),
        candle_core::DType::I32 | candle_core::DType::I16 if !ids.device().is_cpu() => Ok(std::borrow::Cow::Owned(
            ids.to_device(&candle_core::Device::Cpu)?
                .to_dtype(candle_core::DType::I64)?
                .to_device(ids.device())?,
        )),
        _ => Ok(std::borrow::Cow::Borrowed(ids)),
    }
}

impl Tensor {
    unary!(
        /// The same elements in a storage of their own, in row-major order (no copy when they already are).
        contiguous,
        /// The last two dims swapped.
        t,
        /// All dims as one.
        flatten_all,
    );

    along_dim!(squeeze, unsqueeze);

    #[inline]
    pub fn reshape<S: ShapeWithOneHole>(&self, shape: S) -> Result<Tensor> {
        pass!(self, reshape(shape))
    }

    /// `len` elements of `dim` from `start`, a view.
    #[inline]
    pub fn narrow<I: Dim>(&self, dim: I, start: usize, len: usize) -> Result<Tensor> {
        pass!(self, narrow(dim, start, len))
    }

    /// `chunks` views of about equal size along `dim`.
    #[inline]
    pub fn chunk<I: Dim>(&self, chunks: usize, dim: I) -> Result<Vec<Tensor>> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].chunk(chunks, dim)),
            Tensor::Candle(t) => Ok(t.chunk(chunks, dim)?.into_iter().map(Tensor::Candle).collect()),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[self], |h| h[0].chunk(chunks, dim)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(t.chunk(chunks, dim)?.into_iter().map(Tensor::Burn).collect()),
        }
    }

    #[inline]
    pub fn transpose<D1: Dim, D2: Dim>(&self, dim1: D1, dim2: D2) -> Result<Tensor> {
        pass!(self, transpose(dim1, dim2))
    }

    #[inline]
    pub fn permute<I: Dims>(&self, dims: I) -> Result<Tensor> {
        pass!(self, permute(dims))
    }

    /// Dims `start_dim` to `end_dim` (both included) as one.
    #[inline]
    pub fn flatten<D1: Dim, D2: Dim>(&self, start_dim: D1, end_dim: D2) -> Result<Tensor> {
        pass!(self, flatten(start_dim, end_dim))
    }

    /// A view in `shape`, the dims of size 1 (or missing on the left) repeated.
    #[inline]
    pub fn broadcast_as<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        pass!(self, broadcast_as(shape))
    }

    /// A view with `left_shape`'s dims added on the left, the tensor repeated over them.
    #[inline]
    pub fn broadcast_left<S: Into<Shape>>(&self, left_shape: S) -> Result<Tensor> {
        pass!(self, broadcast_left(left_shape))
    }

    /// The same as [`Tensor::broadcast_as`].
    #[inline]
    pub fn expand<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        pass!(self, expand(shape))
    }

    /// The tensor repeated `shape[i]` times along each dim `i`.
    #[inline]
    pub fn repeat<S: Into<Shape>>(&self, shape: S) -> Result<Tensor> {
        pass!(self, repeat(shape))
    }

    /// The elements of each of `dims` in reverse.
    #[inline]
    pub fn flip(&self, dims: &[usize]) -> Result<Tensor> {
        pass!(self, flip(dims))
    }

    /// The elements of `dim` shifted by `shift`, those past the end coming round to the start.
    #[inline]
    pub fn roll<I: Dim + Clone>(&self, shift: i32, dim: I) -> Result<Tensor> {
        pass!(self, roll(shift, dim))
    }

    /// `left` and `right` zeros added along `dim`.
    #[inline]
    pub fn pad_with_zeros<I: Dim>(&self, dim: I, left: usize, right: usize) -> Result<Tensor> {
        pass!(self, pad_with_zeros(dim, left, right))
    }

    /// Element `i` of the first dim, a view.
    #[inline]
    pub fn get(&self, i: usize) -> Result<Tensor> {
        pass!(self, get(i))
    }

    /// The slices of `dim` at `indexes` (a rank 1 integer tensor).
    #[inline]
    pub fn index_select<I: Dim>(&self, indexes: &Tensor, dim: I) -> Result<Tensor> {
        indexed!(self, indexes, index_select(dim), |t: &candle_core::Tensor,
                                                    ids: &candle_core::Tensor|
         -> Result<Vec<usize>> {
            let mut dims = t.dims().to_vec();
            dims[dim.to_index(t.shape(), "index-select")?] = ids.elem_count();
            Ok(dims)
        })
    }

    /// The elements along `dim` at `indexes`, which has the output's shape.
    #[inline]
    pub fn gather<I: Dim>(&self, indexes: &Tensor, dim: I) -> Result<Tensor> {
        indexed!(self, indexes, gather(dim), |_: &candle_core::Tensor,
                                              ids: &candle_core::Tensor|
         -> Result<Vec<usize>> {
            Ok(ids.dims().to_vec())
        })
    }

    /// The rows of `self` (a rank 2 table) at `ids`.
    #[inline]
    pub fn embedding(&self, ids: &Tensor) -> Result<Tensor> {
        indexed!(self, ids, embedding(), |t: &candle_core::Tensor,
                                          ids: &candle_core::Tensor|
         -> Result<Vec<usize>> {
            let mut dims = ids.dims().to_vec();
            dims.push(t.dims().last().copied().unwrap_or(0));
            Ok(dims)
        })
    }

    /// A copy with `source`'s elements put at `indexes` along `dim`.
    #[inline]
    pub fn scatter<I: Dim>(&self, indexes: &Tensor, source: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes, source) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) if super::gpu_lacks(&[t, ids, src]) => {
                super::on_candle_host(&[self, indexes, source], |h| h[0].scatter(&h[1], &h[2], dim))
            }
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) => {
                Ok(Tensor::Candle(t.scatter(ids, src, dim)?))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), _, _) if t.is_empty() => {
                super::on_host(&[self, indexes, source], |h| h[0].scatter(&h[1], &h[2], dim))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Tensor::Burn(ids), Tensor::Burn(src)) => Ok(Tensor::Burn(t.scatter(ids, src, dim)?)),
            #[cfg(feature = "burn")]
            _ => Err(Error::mixed("scatter", &[self, indexes, source])),
        }
    }

    /// A copy with `source`'s elements added at `indexes` along `dim`.
    #[inline]
    pub fn scatter_add<I: Dim>(&self, indexes: &Tensor, source: &Tensor, dim: I) -> Result<Tensor> {
        match (self, indexes, source) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) if super::gpu_lacks(&[t, ids, src]) => {
                super::on_candle_host(&[self, indexes, source], |h| h[0].scatter_add(&h[1], &h[2], dim))
            }
            (Tensor::Candle(t), Tensor::Candle(ids), Tensor::Candle(src)) => {
                Ok(Tensor::Candle(t.scatter_add(ids, src, dim)?))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), _, _) if t.is_empty() => {
                super::on_host(&[self, indexes, source], |h| h[0].scatter_add(&h[1], &h[2], dim))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Tensor::Burn(ids), Tensor::Burn(src)) => Ok(Tensor::Burn(t.scatter_add(ids, src, dim)?)),
            #[cfg(feature = "burn")]
            _ => Err(Error::mixed("scatter_add", &[self, indexes, source])),
        }
    }

    /// A copy with a storage of its own. candle's Metal `copy` shares the buffer (its storage's `try_clone` clones the
    /// buffer's `Arc`), so a write in place ([`Tensor::slice_assign`]) into one would show in the other: there the copy
    /// is made into a new buffer.
    #[inline]
    pub fn copy(&self) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].copy()),
            Tensor::Candle(t) if t.device().is_metal() => Ok(Tensor::Candle(t.force_contiguous()?)),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.copy()?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.copy()?)),
        }
    }

    /// This tensor with `src` written along `dim` from `offset`. Taken by value and given back: candle writes into
    /// the storage in place (every tensor sharing it sees the write), Burn makes a new value, in the same buffer when
    /// this tensor is its only holder (a key/value cache's buffer that the caller moves in and keeps the result of).
    #[inline]
    pub fn slice_assign<I: Dim>(self, src: &Tensor, dim: I, offset: usize) -> Result<Tensor> {
        match (self, src) {
            (Tensor::Candle(t), Tensor::Candle(src)) => {
                t.slice_set(src, dim, offset)?;
                Ok(Tensor::Candle(t))
            }
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Tensor::Burn(src)) => Ok(Tensor::Burn(t.slice_assign(src, dim, offset)?)),
            #[cfg(feature = "burn")]
            (a, b) => Err(Error::mixed("slice_assign", &[&a, b])),
        }
    }
}
