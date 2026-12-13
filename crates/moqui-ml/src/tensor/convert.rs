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

//! Conversions: to another dtype or device, out to host values (`to_scalar`, `to_vec1` to `to_vec3`), and to a
//! safetensors file.

use std::collections::HashMap;
use std::path::Path;

use super::{DType, Device, Result, Tensor, WithDType};

/// A host read of a tensor, through candle's.
macro_rules! read {
    ($self:ident, $name:ident) => {{
        // read from a host copy where candle's GPU would launch a kernel it lacks (an i32 copy, an empty tensor)
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if $crate::tensor::gpu_lacks(&[&$self.0]) {
            return Ok($self.0.to_device(&candle_core::Device::Cpu)?.$name::<T>()?);
        }
        Ok($self.0.$name::<T>()?)
    }};
}

impl Tensor {
    /// The tensor at `dtype` (no copy when it already is).
    #[inline]
    pub fn to_dtype(&self, dtype: DType) -> Result<Tensor> {
        // candle's Metal casts from or to i32 and i16, and over no elements, on the host (no kernel of either); its
        // CUDA casts them itself
        #[cfg(any(feature = "cuda", feature = "metal"))]
        if super::lacks_int_casts(self.0.device())
            && (super::gpu_lacks(&[&self.0]) || (matches!(dtype, DType::I32 | DType::I16) && dtype != self.dtype()))
        {
            return super::on_candle_host(&[self], |h| h[0].to_dtype(dtype));
        }
        Ok(Tensor(self.0.to_dtype(dtype.to_candle())?))
    }

    /// The tensor on `device` (no copy when it already is there).
    #[inline]
    pub fn to_device(&self, device: &Device) -> Result<Tensor> {
        match device {
            Device::Cpu => Ok(Tensor(self.0.to_device(&candle_core::Device::Cpu)?)),
            Device::Candle(gpu) => Ok(Tensor(super::candle_onto(&self.0, gpu.as_candle())?)),
        }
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

    /// The tensor as a candle CPU tensor: itself when it is one, else read to the host. For what reads a tensor's
    /// elements whatever its device (safetensors, a typed array's bytes).
    pub fn to_host_candle(&self) -> Result<candle_core::Tensor> {
        Ok(self.0.to_device(&candle_core::Device::Cpu)?)
    }
}

/// Writes `tensors` by name to a safetensors file (the tests' checkpoints, a script's saved weights).
pub fn save_safetensors<K: AsRef<str> + Ord + std::fmt::Display, P: AsRef<Path>>(
    tensors: &HashMap<K, Tensor>,
    path: P,
) -> Result<()> {
    let candle: HashMap<&str, candle_core::Tensor> =
        tensors.iter().map(|(name, t)| (name.as_ref(), t.0.clone())).collect();
    Ok(candle_core::safetensors::save(&candle, path)?)
}
