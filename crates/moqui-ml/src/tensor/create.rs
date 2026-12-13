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
//! Tensors made on a device: filled (`zeros`, `ones`, `full`), ranges, random, from host data (`new`, `from_vec`,
//! `from_slice`, `from_raw_buffer`), and joined (`cat`, `stack`).

use super::{candle_all, DType, Device, Dim, FloatDType, NdArray, Result, Shape, ShapeWithOneHole, Tensor, WithDType};

/// A tensor made by `make` on `device`.
#[inline]
fn made(
    device: &Device,
    make: impl FnOnce(&candle_core::Device) -> candle_core::Result<candle_core::Tensor>,
) -> Result<Tensor> {
    Ok(Tensor(make(candle_device(device))?))
}

/// candle's device of `device`.
#[inline]
fn candle_device(device: &Device) -> &candle_core::Device {
    match device {
        Device::Cpu => &super::CANDLE_CPU,
        Device::Candle(gpu) => gpu.as_candle(),
    }
}

/// A tensor of host data (or one made empty) made on candle's CPU by `make` and moved to `device` when that is
/// candle's Metal, which candle does itself for host data, so that an empty one can go there ([`super::candle_onto`]);
/// elsewhere as [`made`] makes it.
#[inline]
fn made_from_host(
    device: &Device,
    make: impl FnOnce(&candle_core::Device) -> candle_core::Result<candle_core::Tensor>,
) -> Result<Tensor> {
    let d = candle_device(device);
    if d.is_metal() {
        return Ok(Tensor(super::candle_onto(&make(&super::CANDLE_CPU)?, d)?));
    }
    made(device, make)
}

impl Tensor {
    #[inline]
    pub fn zeros<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        let d = candle_device(device);
        #[cfg(any(feature = "cuda", feature = "metal"))]
        let shape: Shape = shape.into();
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_cannot_make(d, dtype, shape.elem_count()) {
            let host = candle_core::Tensor::zeros(shape, dtype.to_candle(), &candle_core::Device::Cpu)?;
            return Ok(Tensor(super::candle_onto(&host, d)?));
        }
        Ok(Tensor(candle_core::Tensor::zeros(shape, dtype.to_candle(), d)?))
    }

    #[inline]
    pub fn ones<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        let d = candle_device(device);
        #[cfg(any(feature = "cuda", feature = "metal"))]
        let shape: Shape = shape.into();
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_cannot_make(d, dtype, shape.elem_count()) {
            let host = candle_core::Tensor::ones(shape, dtype.to_candle(), &candle_core::Device::Cpu)?;
            return Ok(Tensor(super::candle_onto(&host, d)?));
        }
        Ok(Tensor(candle_core::Tensor::ones(shape, dtype.to_candle(), d)?))
    }

    /// A tensor of `value` at its type's dtype.
    #[inline]
    pub fn full<T: WithDType, S: Into<Shape>>(value: T, shape: S, device: &Device) -> Result<Tensor> {
        let d = candle_device(device);
        #[cfg(any(feature = "cuda", feature = "metal"))]
        let shape: Shape = shape.into();
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_cannot_make(d, <T as WithDType>::dtype(), shape.elem_count()) {
            let host = candle_core::Tensor::full(value, shape, &candle_core::Device::Cpu)?;
            return Ok(Tensor(super::candle_onto(&host, d)?));
        }
        Ok(Tensor(candle_core::Tensor::full(value, shape, d)?))
    }

    #[inline]
    pub fn zeros_like(&self) -> Result<Tensor> {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_cannot_make(self.0.device(), self.dtype(), self.elem_count()) {
            return super::on_candle_host(&[self], |h| h[0].zeros_like());
        }
        Ok(Tensor(self.0.zeros_like()?))
    }

    #[inline]
    pub fn ones_like(&self) -> Result<Tensor> {
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_cannot_make(self.0.device(), self.dtype(), self.elem_count()) {
            return super::on_candle_host(&[self], |h| h[0].ones_like());
        }
        Ok(Tensor(self.0.ones_like()?))
    }

    /// `start`, `start + 1`, … below `end`.
    #[inline]
    pub fn arange<T: WithDType>(start: T, end: T, device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| candle_core::Tensor::arange(start, end, d))
    }

    #[inline]
    pub fn arange_step<T: WithDType>(start: T, end: T, step: T, device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| candle_core::Tensor::arange_step(start, end, step, d))
    }

    /// Uniform values in `[lo, up)`.
    #[inline]
    pub fn rand<S: Into<Shape>, T: FloatDType>(lo: T, up: T, shape: S, device: &Device) -> Result<Tensor> {
        let shape: Shape = shape.into();
        if shape.elem_count() == 0 {
            return made_from_host(device, |d| candle_core::Tensor::rand(lo, up, shape, d));
        }
        made(device, |d| candle_core::Tensor::rand(lo, up, shape, d))
    }

    /// Normal values of `mean` and `std`.
    #[inline]
    pub fn randn<S: Into<Shape>, T: FloatDType>(mean: T, std: T, shape: S, device: &Device) -> Result<Tensor> {
        let shape: Shape = shape.into();
        if shape.elem_count() == 0 {
            return made_from_host(device, |d| candle_core::Tensor::randn(mean, std, shape, d));
        }
        made(device, |d| candle_core::Tensor::randn(mean, std, shape, d))
    }

    /// A tensor of a host scalar, array or nested arrays, in their shape.
    #[inline]
    pub fn new<A: NdArray>(array: A, device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| candle_core::Tensor::new(array, d))
    }

    /// A tensor that takes `data`'s elements, in `shape`.
    #[inline]
    pub fn from_vec<S: ShapeWithOneHole, T: WithDType>(data: Vec<T>, shape: S, device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| candle_core::Tensor::from_vec(data, shape, d))
    }

    #[inline]
    pub fn from_slice<S: ShapeWithOneHole, T: WithDType>(data: &[T], shape: S, device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| candle_core::Tensor::from_slice(data, shape, d))
    }

    /// A tensor of `dtype` from its elements' little-endian bytes.
    #[inline]
    pub fn from_raw_buffer(data: &[u8], dtype: DType, shape: &[usize], device: &Device) -> Result<Tensor> {
        made_from_host(device, |d| {
            candle_core::Tensor::from_raw_buffer(data, dtype.to_candle(), shape, d)
        })
    }

    /// `args` joined along `dim`, which each has.
    #[inline]
    pub fn cat<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        let ts = candle_all(args.iter().map(AsRef::as_ref));
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_lacks(&ts) {
            // the empty parts of a cat of floats add nothing: left out, the rest stays on the GPU (a key/value cache's
            // first part); only parts candle would join (the same dtype, and the same size but along `dim`), so a
            // mismatch is still refused
            let full: Vec<&candle_core::Tensor> = ts.iter().copied().filter(|t| t.elem_count() > 0).collect();
            let rank = ts[0].rank();
            if !full.is_empty() && !super::gpu_lacks(&full) && ts.iter().all(|t| t.rank() == rank) {
                let at = dim.to_index(ts[0].shape(), "cat")?;
                let like = |t: &&candle_core::Tensor| {
                    t.dtype() == full[0].dtype()
                        && t.dims()
                            .iter()
                            .zip(full[0].dims())
                            .enumerate()
                            .all(|(i, (a, b))| i == at || a == b)
                };
                if ts.iter().all(like) {
                    return Ok(Tensor(candle_core::Tensor::cat(&full, dim)?));
                }
            }
            let all: Vec<&Tensor> = args.iter().map(AsRef::as_ref).collect();
            return super::on_candle_host(&all, |h| Tensor::cat(h, dim));
        }
        Ok(Tensor(candle_core::Tensor::cat(&ts, dim)?))
    }

    /// `args` stacked along a new dim `dim`.
    #[inline]
    pub fn stack<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        let ts = candle_all(args.iter().map(AsRef::as_ref));
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::gpu_lacks(&ts) {
            let all: Vec<&Tensor> = args.iter().map(AsRef::as_ref).collect();
            return super::on_candle_host(&all, |h| Tensor::stack(h, dim));
        }
        Ok(Tensor(candle_core::Tensor::stack(&ts, dim)?))
    }
}

impl AsRef<Tensor> for Tensor {
    #[inline]
    fn as_ref(&self) -> &Tensor {
        self
    }
}
