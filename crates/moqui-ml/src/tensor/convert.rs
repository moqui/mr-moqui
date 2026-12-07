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

impl Tensor {
    /// The tensor at `dtype` (no copy when it already is).
    #[inline]
    pub fn to_dtype(&self, dtype: DType) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.to_dtype(dtype.to_candle())?)),
        }
    }

    /// The tensor on `device` (no copy when it already is).
    #[inline]
    pub fn to_device(&self, device: &Device) -> Result<Tensor> {
        match self {
            Tensor::Candle(t) => Ok(Tensor::Candle(t.to_device(device.as_candle())?)),
        }
    }

    /// The one element of a rank 0 tensor, which must be of `T`'s dtype.
    #[inline]
    pub fn to_scalar<T: WithDType>(&self) -> Result<T> {
        match self {
            Tensor::Candle(t) => Ok(t.to_scalar::<T>()?),
        }
    }

    #[inline]
    pub fn to_vec0<T: WithDType>(&self) -> Result<T> {
        match self {
            Tensor::Candle(t) => Ok(t.to_vec0::<T>()?),
        }
    }

    #[inline]
    pub fn to_vec1<T: WithDType>(&self) -> Result<Vec<T>> {
        match self {
            Tensor::Candle(t) => Ok(t.to_vec1::<T>()?),
        }
    }

    #[inline]
    pub fn to_vec2<T: WithDType>(&self) -> Result<Vec<Vec<T>>> {
        match self {
            Tensor::Candle(t) => Ok(t.to_vec2::<T>()?),
        }
    }

    #[inline]
    pub fn to_vec3<T: WithDType>(&self) -> Result<Vec<Vec<Vec<T>>>> {
        match self {
            Tensor::Candle(t) => Ok(t.to_vec3::<T>()?),
        }
    }
}

/// Writes `tensors` by name to a safetensors file (the tests' checkpoints, a script's saved weights).
pub fn save_safetensors<K: AsRef<str> + Ord + std::fmt::Display, P: AsRef<Path>>(
    tensors: &HashMap<K, Tensor>,
    path: P,
) -> Result<()> {
    let candle: HashMap<&str, candle_core::Tensor> = tensors
        .iter()
        .map(|(name, t)| match t {
            Tensor::Candle(c) => (name.as_ref(), c.clone()),
        })
        .collect();
    Ok(candle_core::safetensors::save(&candle, path)?)
}
