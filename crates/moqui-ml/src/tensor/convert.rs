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

//! Conversions: to another dtype or device (of the tensor's engine: a device of another engine is an error naming
//! both), out to host values (`to_scalar`, `to_vec1` to `to_vec3`), and to a safetensors file.

use std::collections::HashMap;
use std::path::Path;

use super::{DType, Device, Error, Result, Tensor, WithDType};

/// A host read of a tensor, through candle's (a Burn tensor is read into a candle CPU tensor first).
macro_rules! read {
    ($self:ident, $name:ident) => {
        match $self {
            // read from a host copy where candle's GPU would launch a kernel it lacks (an i32 copy, an empty tensor)
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t) if $crate::tensor::gpu_lacks(&[t]) => {
                Ok(t.to_device(&candle_core::Device::Cpu)?.$name::<T>()?)
            }
            Tensor::Candle(t) => Ok(t.$name::<T>()?),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(t.to_candle_cpu()?.$name::<T>()?),
        }
    };
}

impl Tensor {
    /// The tensor at `dtype` (no copy when it already is).
    #[inline]
    pub fn to_dtype(&self, dtype: DType) -> Result<Tensor> {
        match self {
            // candle's CUDA and Metal cast from or to i32 and i16 on the host (no kernel of either)
            #[cfg(any(feature = "cuda", feature = "metal"))]
            Tensor::Candle(t)
                if super::gpu_lacks(&[t])
                    || (super::lacks_kernels(t.device())
                        && matches!(dtype, DType::I32 | DType::I16)
                        && dtype != self.dtype()) =>
            {
                super::on_candle_host(&[self], |h| h[0].to_dtype(dtype))
            }
            Tensor::Candle(t) => Ok(Tensor::Candle(t.to_dtype(dtype.to_candle())?)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) if t.is_empty() => super::on_host(&[self], |h| h[0].to_dtype(dtype)),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => Ok(Tensor::Burn(t.to_dtype(dtype)?)),
        }
    }

    /// The tensor on `device`, which must be of the tensor's engine (no copy when it already is there).
    #[inline]
    pub fn to_device(&self, device: &Device) -> Result<Tensor> {
        match (self, device) {
            (Tensor::Candle(t), Device::Cpu) => Ok(Tensor::Candle(t.to_device(&candle_core::Device::Cpu)?)),
            (Tensor::Candle(t), Device::Candle(gpu)) => Ok(Tensor::Candle(super::candle_onto(t, gpu.as_candle())?)),
            #[cfg(feature = "burn")]
            (Tensor::Burn(t), Device::Burn(d)) => Ok(Tensor::Burn(t.to_device(d)?)),
            #[cfg(feature = "burn")]
            (t, d) => Err(Error::msg(format!(
                "to_device: a {} tensor cannot go to a {} device (tensors of two engines do not mix)",
                t.engine(),
                d.engine()
            ))),
        }
    }

    /// The tensor on `device` of either engine: [`Tensor::to_device`] within an engine, through the host between two
    /// (a copy of every element: a load's or a test's, not an operation's).
    pub fn to_any_device(&self, device: &Device) -> Result<Tensor> {
        #[cfg(feature = "burn")]
        match (self, device) {
            (Tensor::Candle(t), Device::Burn(d)) => {
                let host = t.to_device(&candle_core::Device::Cpu)?;
                return Ok(Tensor::Burn(super::burn_arm::BurnTensor::from_candle_cpu(&host, d)?));
            }
            (Tensor::Burn(t), Device::Cpu | Device::Candle(_)) => {
                return Tensor::Candle(t.to_candle_cpu()?).to_device(device)
            }
            _ => {}
        }
        self.to_device(device)
    }

    /// The one element of a rank 0 tensor, which must be of `T`'s dtype.
    #[inline]
    pub fn to_scalar<T: WithDType>(&self) -> Result<T> {
        read!(self, to_scalar)
    }

    #[inline]
    pub fn to_vec0<T: WithDType>(&self) -> Result<T> {
        read!(self, to_vec0)
    }

    #[inline]
    pub fn to_vec1<T: WithDType>(&self) -> Result<Vec<T>> {
        read!(self, to_vec1)
    }

    #[inline]
    pub fn to_vec2<T: WithDType>(&self) -> Result<Vec<Vec<T>>> {
        read!(self, to_vec2)
    }

    #[inline]
    pub fn to_vec3<T: WithDType>(&self) -> Result<Vec<Vec<Vec<T>>>> {
        read!(self, to_vec3)
    }

    /// The tensor as a candle CPU tensor: itself when it is one, else read to the host (a candle GPU tensor or a Burn
    /// tensor). For what reads a tensor's elements whatever its engine (safetensors, a typed array's bytes).
    pub fn to_host_candle(&self) -> Result<candle_core::Tensor> {
        match self {
            Tensor::Candle(t) => Ok(t.to_device(&candle_core::Device::Cpu)?),
            #[cfg(feature = "burn")]
            Tensor::Burn(t) => t.to_candle_cpu(),
        }
    }
}

/// Writes `tensors` by name to a safetensors file (the tests' checkpoints, a script's saved weights); a Burn tensor is
/// read to the host first.
pub fn save_safetensors<K: AsRef<str> + Ord + std::fmt::Display, P: AsRef<Path>>(
    tensors: &HashMap<K, Tensor>,
    path: P,
) -> Result<()> {
    let candle: HashMap<&str, candle_core::Tensor> = tensors
        .iter()
        .map(|(name, t)| {
            let c = match t {
                Tensor::Candle(c) => c.clone(),
                #[cfg(feature = "burn")]
                Tensor::Burn(b) => b.to_candle_cpu()?,
            };
            Ok::<_, Error>((name.as_ref(), c))
        })
        .collect::<Result<_>>()?;
    Ok(candle_core::safetensors::save(&candle, path)?)
}
