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
//! `from_slice`, `from_raw_buffer`), and joined (`cat`, `stack`). The engine is the device's: on Burn, host data is
//! read through a candle CPU tensor (candle's shapes, dtypes and random numbers) and its bytes handed to Burn.

#[cfg(feature = "burn")]
use super::burn_arm::{BurnDevice, BurnTensor};
use super::{
    candle_all, DType, Device, Dim, Error, FloatDType, NdArray, Result, Shape, ShapeWithOneHole, Tensor, WithDType,
};

/// Where a tensor is made: a device of candle's or of Burn's.
enum Target<'a> {
    Candle(&'a candle_core::Device),
    #[cfg(feature = "burn")]
    Burn(&'a BurnDevice),
}

fn target(device: &Device) -> Target<'_> {
    match device {
        Device::Cpu => Target::Candle(&super::CANDLE_CPU),
        Device::Candle(gpu) => Target::Candle(gpu.as_candle()),
        #[cfg(feature = "burn")]
        Device::Burn(d) => Target::Burn(d),
    }
}

/// A tensor made on candle's CPU by `make`, on `device`: candle's own device makes it there, Burn's takes its bytes.
#[inline]
fn made(
    device: &Device,
    make: impl FnOnce(&candle_core::Device) -> candle_core::Result<candle_core::Tensor>,
) -> Result<Tensor> {
    match target(device) {
        Target::Candle(d) => Ok(Tensor::Candle(make(d)?)),
        #[cfg(feature = "burn")]
        Target::Burn(d) => Ok(Tensor::Burn(BurnTensor::from_candle_cpu(
            &make(&super::CANDLE_CPU)?,
            d,
        )?)),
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
    match target(device) {
        Target::Candle(d) if d.is_metal() => Ok(Tensor::Candle(super::candle_onto(&make(&super::CANDLE_CPU)?, d)?)),
        _ => made(device, make),
    }
}

impl Tensor {
    #[inline]
    pub fn zeros<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        match target(device) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Target::Candle(d) => {
                let shape: Shape = shape.into();
                if super::gpu_cannot_make(d, dtype, shape.elem_count()) {
                    let host = candle_core::Tensor::zeros(shape, dtype.to_candle(), &candle_core::Device::Cpu)?;
                    return Ok(Tensor::Candle(super::candle_onto(&host, d)?));
                }
                Ok(Tensor::Candle(candle_core::Tensor::zeros(shape, dtype.to_candle(), d)?))
            }
            #[cfg(not(any(feature = "cuda", feature = "metal")))]
            Target::Candle(d) => Ok(Tensor::Candle(candle_core::Tensor::zeros(shape, dtype.to_candle(), d)?)),
            #[cfg(feature = "burn")]
            Target::Burn(d) => Ok(Tensor::Burn(BurnTensor::filled(shape.into().dims(), dtype, 0.0, d)?)),
        }
    }

    #[inline]
    pub fn ones<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        match target(device) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Target::Candle(d) => {
                let shape: Shape = shape.into();
                if super::gpu_cannot_make(d, dtype, shape.elem_count()) {
                    let host = candle_core::Tensor::ones(shape, dtype.to_candle(), &candle_core::Device::Cpu)?;
                    return Ok(Tensor::Candle(super::candle_onto(&host, d)?));
                }
                Ok(Tensor::Candle(candle_core::Tensor::ones(shape, dtype.to_candle(), d)?))
            }
            #[cfg(not(any(feature = "cuda", feature = "metal")))]
            Target::Candle(d) => Ok(Tensor::Candle(candle_core::Tensor::ones(shape, dtype.to_candle(), d)?)),
            #[cfg(feature = "burn")]
            Target::Burn(d) => Ok(Tensor::Burn(BurnTensor::filled(shape.into().dims(), dtype, 1.0, d)?)),
        }
    }

    /// A tensor of `value` at its type's dtype.
    #[inline]
    pub fn full<T: WithDType, S: Into<Shape>>(value: T, shape: S, device: &Device) -> Result<Tensor> {
        match target(device) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Target::Candle(d) => {
                let shape: Shape = shape.into();
                if super::gpu_cannot_make(d, <T as WithDType>::dtype(), shape.elem_count()) {
                    let host = candle_core::Tensor::full(value, shape, &candle_core::Device::Cpu)?;
                    return Ok(Tensor::Candle(super::candle_onto(&host, d)?));
                }
                Ok(Tensor::Candle(candle_core::Tensor::full(value, shape, d)?))
            }
            #[cfg(not(any(feature = "cuda", feature = "metal")))]
            Target::Candle(d) => Ok(Tensor::Candle(candle_core::Tensor::full(value, shape, d)?)),
            #[cfg(feature = "burn")]
            Target::Burn(d) => Ok(Tensor::Burn(BurnTensor::filled(
                shape.into().dims(),
                <T as WithDType>::dtype(),
                value.to_f64(),
                d,
            )?)),
        }
    }

    #[inline]
    pub fn zeros_like(&self) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].zeros_like()),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.zeros_like()?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(BurnTensor::filled(t.dims(), t.dtype(), 0.0, &t.device())?)),
        }
    }

    #[inline]
    pub fn ones_like(&self) -> Result<Tensor> {
        match self {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if super::gpu_lacks(&[t]) => super::on_candle_host(&[self], |h| h[0].ones_like()),
            Tensor::Candle(t) => Ok(Tensor::Candle(t.ones_like()?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(BurnTensor::filled(t.dims(), t.dtype(), 1.0, &t.device())?)),
        }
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
        match target(device) {
            Target::Candle(_) => made_from_host(device, |d| {
                candle_core::Tensor::from_raw_buffer(data, dtype.to_candle(), shape, d)
            }),
            #[cfg(feature = "burn")]
            Target::Burn(d) => Ok(Tensor::Burn(BurnTensor::from_bytes(data, dtype, shape, d)?)),
        }
    }

    /// `args` joined along `dim`, which each has.
    #[inline]
    pub fn cat<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        if let Some(ts) = candle_all(args.iter().map(AsRef::as_ref)) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            if super::gpu_lacks(&ts) {
                // the empty parts of a cat of floats add nothing: left out, the rest stays on the GPU (a key/value
                // cache's first part); only parts candle would join (the same dtype, and the same size but along `dim`),
                // so a mismatch is still refused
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
                        return Ok(Tensor::Candle(candle_core::Tensor::cat(&full, dim)?));
                    }
                }
                let all: Vec<&Tensor> = args.iter().map(AsRef::as_ref).collect();
                return super::on_candle_host(&all, |h| Tensor::cat(h, dim));
            }
            return Ok(Tensor::Candle(candle_core::Tensor::cat(&ts, dim)?));
        }
        #[cfg(feature = "burn")]
        if let Some(ts) = burn_all(args.iter().map(AsRef::as_ref)) {
            return Ok(Tensor::Burn(BurnTensor::cat(&ts, dim)?));
        }
        Err(mixed_list("cat", args))
    }

    /// `args` stacked along a new dim `dim`.
    #[inline]
    pub fn stack<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        if let Some(ts) = candle_all(args.iter().map(AsRef::as_ref)) {
            #[cfg(any(feature = "cuda", feature = "metal"))]
            if super::gpu_lacks(&ts) {
                let all: Vec<&Tensor> = args.iter().map(AsRef::as_ref).collect();
                return super::on_candle_host(&all, |h| Tensor::stack(h, dim));
            }
            return Ok(Tensor::Candle(candle_core::Tensor::stack(&ts, dim)?));
        }
        #[cfg(feature = "burn")]
        if let Some(ts) = burn_all(args.iter().map(AsRef::as_ref)) {
            return Ok(Tensor::Burn(BurnTensor::stack(&ts, dim)?));
        }
        Err(mixed_list("stack", args))
    }
}

/// The Burn tensors of a list, `None` when one is of another engine.
#[cfg(feature = "burn")]
fn burn_all<'a>(ts: impl IntoIterator<Item = &'a Tensor>) -> Option<Vec<&'a BurnTensor>> {
    ts.into_iter()
        .map(|t| match t {
            Tensor::Burn(b) => Some(b),
            Tensor::Candle(_) => None,
        })
        .collect()
}

/// The error of an operation over a list of tensors of two engines.
fn mixed_list<A: AsRef<Tensor>>(op: &str, args: &[A]) -> Error {
    let all: Vec<&Tensor> = args.iter().map(AsRef::as_ref).collect();
    Error::mixed(op, &all)
}

impl AsRef<Tensor> for Tensor {
    #[inline]
    fn as_ref(&self) -> &Tensor {
        self
    }
}
