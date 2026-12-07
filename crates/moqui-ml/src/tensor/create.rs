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
//! `from_slice`, `from_raw_buffer`), and joined (`cat`, `stack`). The engine is the device's.

use super::{candle_all, DType, Device, Dim, FloatDType, NdArray, Result, Shape, ShapeWithOneHole, Tensor, WithDType};

impl Tensor {
    #[inline]
    pub fn zeros<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::zeros(
            shape,
            dtype.to_candle(),
            device.as_candle(),
        )?))
    }

    #[inline]
    pub fn ones<S: Into<Shape>>(shape: S, dtype: DType, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::ones(
            shape,
            dtype.to_candle(),
            device.as_candle(),
        )?))
    }

    /// A tensor of `value` at its type's dtype.
    #[inline]
    pub fn full<T: WithDType, S: Into<Shape>>(value: T, shape: S, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::full(
            value,
            shape,
            device.as_candle(),
        )?))
    }

    #[inline]
    pub fn zeros_like(&self) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.zeros_like()?)),
        }
    }

    #[inline]
    pub fn ones_like(&self) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.ones_like()?)),
        }
    }

    /// `start`, `start + 1`, … below `end`.
    #[inline]
    pub fn arange<T: WithDType>(start: T, end: T, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::arange(
            start,
            end,
            device.as_candle(),
        )?))
    }

    #[inline]
    pub fn arange_step<T: WithDType>(start: T, end: T, step: T, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::arange_step(
            start,
            end,
            step,
            device.as_candle(),
        )?))
    }

    /// Uniform values in `[lo, up)`.
    #[inline]
    pub fn rand<S: Into<Shape>, T: FloatDType>(lo: T, up: T, shape: S, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::rand(
            lo,
            up,
            shape,
            device.as_candle(),
        )?))
    }

    /// Normal values of `mean` and `std`.
    #[inline]
    pub fn randn<S: Into<Shape>, T: FloatDType>(mean: T, std: T, shape: S, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::randn(
            mean,
            std,
            shape,
            device.as_candle(),
        )?))
    }

    /// A tensor of a host scalar, array or nested arrays, in their shape.
    #[inline]
    pub fn new<A: NdArray>(array: A, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::new(array, device.as_candle())?))
    }

    /// A tensor that takes `data`'s elements, in `shape`.
    #[inline]
    pub fn from_vec<S: ShapeWithOneHole, T: WithDType>(data: Vec<T>, shape: S, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::from_vec(
            data,
            shape,
            device.as_candle(),
        )?))
    }

    #[inline]
    pub fn from_slice<S: ShapeWithOneHole, T: WithDType>(data: &[T], shape: S, device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::from_slice(
            data,
            shape,
            device.as_candle(),
        )?))
    }

    /// A tensor of `dtype` from its elements' little-endian bytes.
    #[inline]
    pub fn from_raw_buffer(data: &[u8], dtype: DType, shape: &[usize], device: &Device) -> Result<Tensor> {
        Ok(Tensor::Candle(candle_core::Tensor::from_raw_buffer(
            data,
            dtype.to_candle(),
            shape,
            device.as_candle(),
        )?))
    }

    /// `args` joined along `dim`, which each has.
    #[inline]
    pub fn cat<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        let ts = candle_all(args.iter().map(AsRef::as_ref));
        Ok(Tensor::Candle(candle_core::Tensor::cat(&ts, dim)?))
    }

    /// `args` stacked along a new dim `dim`.
    #[inline]
    pub fn stack<A: AsRef<Tensor>, D: Dim>(args: &[A], dim: D) -> Result<Tensor> {
        let ts = candle_all(args.iter().map(AsRef::as_ref));
        Ok(Tensor::Candle(candle_core::Tensor::stack(&ts, dim)?))
    }
}

impl AsRef<Tensor> for Tensor {
    #[inline]
    fn as_ref(&self) -> &Tensor {
        self
    }
}
