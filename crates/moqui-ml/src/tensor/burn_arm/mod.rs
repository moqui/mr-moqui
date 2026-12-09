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

//! The facade's Burn arm (plans/ML-Burn-Engine.md §2, phase B2): a tensor of Burn's dispatch backend
//! (`burn_dispatch::DispatchTensor`) worked by its op traits on run-time shapes, as the Burn spike's `Dyn` was
//! (plans/archive/Machine-Learning.md §8), with candle's semantics on top.
//!
//! - **Kinds and dtypes.** A tensor is of Burn's float or int kind, by its dtype; the facade's dtypes are candle's, so a
//!   comparison gives `u8` (Burn's bool is turned into `u8` at once, as candle's comparisons give), an `argmax` `u32`,
//!   and the 8, 6 and 4 bit floats are refused. Burn's rank 0 is a shape of `[1]` under the facade's `[]`: a
//!   [`BurnTensor`] keeps the facade's dims beside Burn's tensor.
//! - **Checks.** Burn panics on what candle refuses with an error (shapes, dtypes, an index out of range), so each
//!   operation checks first, with candle's own errors and texts (both engines refuse a bad operation alike), and every
//!   call into Burn runs under `catch_unwind` (`run`), so what is left is an error too.
//! - **Host data** (a tensor from host values, a read of one) goes through a candle CPU tensor and its bytes: candle's
//!   shapes, dtypes, host conversions and random numbers serve both engines.
//! - **Writes.** A Burn tensor is a value: `slice_assign` gives a new one, which Burn writes in the same buffer when
//!   the tensor it is given is that buffer's only holder.

use std::fmt;
use std::sync::Arc;

use burn_backend::ops::{BoolTensorOps, FloatTensorOps, IntTensorOps};
use burn_backend::TensorMetadata;
use burn_dispatch::{Dispatch, DispatchDevice, DispatchTensor};
use burn_std::{BoolDType, DType as BDType, FloatDType as BFloat, IntDType as BInt, Scalar, TensorData};

use super::{DType, Error, Result};

mod ops;

/// A tensor of Burn's: its dispatch tensor (behind an `Arc`, as large as every backend's tensor is, so the facade's
/// `Tensor` stays small), the facade's dims (`[]` for Burn's `[1]` of a rank 0 tensor) and dtype, and its storage as
/// the memory accounting sees it (`ec.ml`'s, D25): Burn shows no storage of its own, so a tensor made by an operation
/// has one of its own, sized by its elements, and a view (a reshape, a narrow, a transpose, a broadcast) shares the
/// one it was made from. An int tensor whose values are known without reading it (made from host data, an `argmax`,
/// or a view or a move of one) carries their least and greatest, so an index is checked without a read back from the
/// GPU (ML-Burn-Engine BE8).
#[derive(Clone)]
pub struct BurnTensor {
    t: Arc<DispatchTensor>,
    dims: Vec<usize>,
    dtype: DType,
    storage: Arc<Storage>,
    range: Option<(i64, i64)>,
}

/// A storage's identity (its address) and bytes.
#[derive(Debug)]
struct Storage {
    bytes: usize,
}

/// The right side of a comparison, `maximum` or `minimum` on Burn: a tensor or a scalar.
#[derive(Clone, Copy)]
pub enum Rhs<'a> {
    Tensor(&'a BurnTensor),
    Scalar(f64),
}

impl fmt::Debug for BurnTensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Tensor[dims {:?}; {}; burn {:?}]",
            self.dims,
            self.dtype,
            self.t.device()
        )
    }
}

impl fmt::Display for BurnTensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to_candle_cpu() {
            Ok(c) => write!(f, "{c}"),
            Err(e) => write!(f, "{self:?} (unreadable: {e})"),
        }
    }
}

/// Runs a call into Burn, its panic an error naming `op`.
#[inline]
pub(super) fn run<R>(op: &str, f: impl FnOnce() -> R) -> Result<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|panic| {
        let why = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("it panicked");
        Error::msg(format!("{op}: burn failed: {why}"))
    })
}

/// Burn's dtype of `dtype`, or an error naming `op` for one Burn has none of.
pub(super) fn burn_dtype(dtype: DType, op: &str) -> Result<BDType> {
    Ok(match dtype {
        DType::U8 => BDType::U8,
        DType::U32 => BDType::U32,
        DType::I16 => BDType::I16,
        DType::I32 => BDType::I32,
        DType::I64 => BDType::I64,
        DType::BF16 => BDType::BF16,
        DType::F16 => BDType::F16,
        DType::F32 => BDType::F32,
        DType::F64 => BDType::F64,
        other => return Err(Error::not_on_burn(&format!("{op} of dtype {other}"))),
    })
}

/// The facade's dtype of Burn's `dtype` (Burn's bool is read as `u8`).
fn facade_dtype(dtype: BDType) -> Result<DType> {
    Ok(match dtype {
        BDType::U8 | BDType::Bool(_) => DType::U8,
        BDType::U32 => DType::U32,
        BDType::I16 => DType::I16,
        BDType::I32 => DType::I32,
        BDType::I64 => DType::I64,
        BDType::BF16 => DType::BF16,
        BDType::F16 => DType::F16,
        BDType::F32 | BDType::Flex32 => DType::F32,
        BDType::F64 => DType::F64,
        other => return Err(Error::msg(format!("burn's dtype {other:?} has no dtype here"))),
    })
}

pub(super) fn float_dtype(dtype: DType, op: &str) -> Result<BFloat> {
    Ok(match dtype {
        DType::BF16 => BFloat::BF16,
        DType::F16 => BFloat::F16,
        DType::F32 => BFloat::F32,
        DType::F64 => BFloat::F64,
        other => return Err(Error::not_on_burn(&format!("{op} to dtype {other}"))),
    })
}

pub(super) fn int_dtype(dtype: DType, op: &str) -> Result<BInt> {
    Ok(match dtype {
        DType::U8 => BInt::U8,
        DType::U32 => BInt::U32,
        DType::I16 => BInt::I16,
        DType::I32 => BInt::I32,
        DType::I64 => BInt::I64,
        other => return Err(Error::not_on_burn(&format!("{op} to dtype {other}"))),
    })
}

/// `value` as a scalar of `dtype`, cast as candle casts a host f64 to the dtype (Rust's `as`: saturating, truncating
/// toward zero): burn_std's own conversion panics on a value the int dtype cannot hold (-1 as u32).
pub(super) fn scalar_at(value: f64, dtype: DType) -> Scalar {
    match dtype {
        DType::U8 => Scalar::UInt(u64::from(value as u8)),
        DType::U32 => Scalar::UInt(u64::from(value as u32)),
        DType::I16 => Scalar::Int(i64::from(value as i16)),
        DType::I32 => Scalar::Int(i64::from(value as i32)),
        DType::I64 => Scalar::Int(value as i64),
        _ => Scalar::Float(value),
    }
}

/// Burn's shape of the facade's `dims` (a rank 0 tensor is `[1]`).
pub(super) fn burn_shape(dims: &[usize]) -> burn_std::Shape {
    if dims.is_empty() {
        burn_std::Shape::from(vec![1])
    } else {
        burn_std::Shape::from(dims.to_vec())
    }
}

/// The little-endian bytes of a candle CPU tensor's elements, in row-major order.
fn candle_bytes(c: &candle_core::Tensor) -> Result<Vec<u8>> {
    fn pod<T: candle_core::WithDType + bytemuck::Pod>(c: &candle_core::Tensor) -> Result<Vec<u8>> {
        Ok(bytemuck::cast_slice(&c.to_vec1::<T>()?).to_vec())
    }
    let flat = c.flatten_all()?;
    Ok(match c.dtype() {
        candle_core::DType::U8 => flat.to_vec1::<u8>()?,
        candle_core::DType::U32 => pod::<u32>(&flat)?,
        candle_core::DType::I16 => pod::<i16>(&flat)?,
        candle_core::DType::I32 => pod::<i32>(&flat)?,
        candle_core::DType::I64 => pod::<i64>(&flat)?,
        candle_core::DType::F32 => pod::<f32>(&flat)?,
        candle_core::DType::F64 => pod::<f64>(&flat)?,
        candle_core::DType::F16 => flat
            .to_vec1::<burn_std::f16>()?
            .iter()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .collect(),
        candle_core::DType::BF16 => flat
            .to_vec1::<burn_std::bf16>()?
            .iter()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .collect(),
        other => return Err(Error::not_on_burn(&format!("a tensor of dtype {other:?}"))),
    })
}

impl BurnTensor {
    /// A dispatch tensor as the facade's, with `dims` (Burn's shape, or `[]` for a rank 0 result of Burn's `[1]`); a
    /// bool tensor is taken as `u8`.
    pub(super) fn wrap(t: DispatchTensor, dims: Vec<usize>) -> Result<BurnTensor> {
        let t = if t.dtype().is_bool() {
            run("bool to u8", || Dispatch::bool_into_int(t, BInt::U8))?
        } else {
            t
        };
        let dtype = facade_dtype(t.dtype())?;
        let bytes = dims.iter().product::<usize>() * dtype.size_in_bytes();
        Ok(BurnTensor {
            t: Arc::new(t),
            dims,
            dtype,
            storage: Arc::new(Storage { bytes }),
            range: None,
        })
    }

    /// A view of this tensor's storage: `t` in `dims`, the storage shared (and the values, so their range too).
    pub(super) fn view(&self, t: DispatchTensor, dims: Vec<usize>) -> BurnTensor {
        BurnTensor {
            t: Arc::new(t),
            dims,
            dtype: self.dtype,
            storage: Arc::clone(&self.storage),
            range: self.range,
        }
    }

    /// The same tensor known to hold int values in `lo..=hi`.
    pub(super) fn with_range(mut self, lo: i64, hi: i64) -> BurnTensor {
        if !self.is_float() {
            self.range = Some((lo, hi));
        }
        self
    }

    /// The least and greatest of an int tensor's values, when they are known without reading it.
    pub(super) fn range(&self) -> Option<(i64, i64)> {
        self.range
    }

    /// The storage's address (one for every view of it, while it lives) and bytes, for the memory accounting.
    pub fn storage(&self) -> (usize, usize) {
        (Arc::as_ptr(&self.storage) as usize, self.storage.bytes)
    }

    /// A dispatch tensor of Burn's own shape.
    pub(super) fn wrap_shaped(t: DispatchTensor) -> Result<BurnTensor> {
        let dims = t.shape().to_vec();
        BurnTensor::wrap(t, dims)
    }

    /// Whether the tensor has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.dims.contains(&0)
    }

    /// A tensor of no elements in `dims`, made from host data, never by an operation of Burn's.
    ///
    /// Burn 0.22.1's fusion (with CubeCL's wgpu: Vulkan and Metal alike) gives a dim of 1 the relative shape id 0 (burn-fusion
    /// stream/context.rs) and treats a new dim of 0 as a broadcast (burn-cubecl-fusion engine/fuser.rs,
    /// `output_is_compatible`): an operation whose output has 1 where a pending operation of its rank over no elements
    /// has 0 joins that zero-element block, which runs on no threads, and its output is never written (after
    /// m.narrow(0, 0, 0) * 3, a (1, 4) a * 2 reads zeros or m's old values; zeros(0) then full(5.0, [1]) reads 1.0).
    /// An upstream bug. So no operation over no elements reaches Burn: the facade runs one with an empty operand on
    /// the host (`tensor::on_host`), and the arm makes an empty result of a non-empty operand (an empty narrow, a
    /// broadcast to a dim of 0, an empty index) here. That also keeps a debug build clear of CubeCL's overflow on a
    /// dim of 0 ((shape - 1) * stride, burn-cubecl's base.rs) on a device's server thread. An empty tensor made from
    /// data, as here, does not trigger it (checked on Metal).
    pub fn empty(dims: &[usize], dtype: DType, device: &BurnDevice) -> Result<BurnTensor> {
        BurnTensor::from_bytes(&[], dtype, dims, device)
    }

    #[inline]
    pub fn dims(&self) -> &[usize] {
        &self.dims
    }

    #[inline]
    pub fn dtype(&self) -> DType {
        self.dtype
    }

    #[inline]
    pub(super) fn is_float(&self) -> bool {
        self.dtype.is_float()
    }

    /// The dispatch tensor (a clone shares its storage).
    #[inline]
    pub(super) fn inner(&self) -> DispatchTensor {
        (*self.t).clone()
    }

    pub fn device(&self) -> BurnDevice {
        BurnDevice(burn::tensor::Device::new(self.t.device()))
    }

    #[inline]
    pub fn is_cpu(&self) -> bool {
        matches!(self.t.device(), DispatchDevice::Flex(_))
    }

    /// Whether the tensor is on `device`.
    #[inline]
    pub fn on(&self, device: &BurnDevice) -> bool {
        self.t.device() == *device.dispatch()
    }

    /// A tensor of `dims` and `dtype` filled with `value`.
    pub fn filled(dims: &[usize], dtype: DType, value: f64, device: &BurnDevice) -> Result<BurnTensor> {
        device.check_dtype(dtype, "full")?;
        if dims.contains(&0) {
            return BurnTensor::empty(dims, dtype, device);
        }
        let shape = burn_shape(dims);
        let d = device.dispatch();
        let t = if dtype.is_float() {
            let fd = float_dtype(dtype, "full")?;
            run("full", || Dispatch::float_full(shape, Scalar::Float(value), d, fd))?
        } else {
            let id = int_dtype(dtype, "full")?;
            let scalar = scalar_at(value, dtype);
            run("full", || Dispatch::int_full(shape, scalar, d, id))?
        };
        BurnTensor::wrap(t, dims.to_vec())
    }

    /// A tensor of `dtype` and `dims` from its elements' little-endian bytes.
    pub fn from_bytes(data: &[u8], dtype: DType, dims: &[usize], device: &BurnDevice) -> Result<BurnTensor> {
        device.check_dtype(dtype, "from_raw_buffer")?;
        let count: usize = dims.iter().product();
        if data.len() != count * dtype.size_in_bytes() {
            return Err(Error::msg(format!(
                "from_raw_buffer: {} bytes are not {count} elements of {dtype}",
                data.len()
            )));
        }
        let range = int_range(data, dtype);
        let data = TensorData::from_bytes_vec(data.to_vec(), burn_shape(dims), burn_dtype(dtype, "from_raw_buffer")?);
        let d = device.dispatch();
        let t = if dtype.is_float() {
            run("from_raw_buffer", || Dispatch::float_from_data(data, d))?
        } else {
            run("from_raw_buffer", || Dispatch::int_from_data(data, d))?
        };
        let made = BurnTensor::wrap(t, dims.to_vec())?;
        Ok(match range {
            Some((lo, hi)) => made.with_range(lo, hi),
            None => made,
        })
    }

    /// The candle CPU tensor `c` as a tensor on `device` (host data in).
    pub fn from_candle_cpu(c: &candle_core::Tensor, device: &BurnDevice) -> Result<BurnTensor> {
        let dtype = DType::from_candle(c.dtype())?;
        BurnTensor::from_bytes(&candle_bytes(c)?, dtype, c.dims(), device)
    }

    /// The tensor read to a candle CPU tensor (host data out: `to_vec*`, `to_scalar`, display, safetensors).
    pub fn to_candle_cpu(&self) -> Result<candle_core::Tensor> {
        if self.is_empty() {
            return Ok(candle_core::Tensor::zeros(
                self.dims.as_slice(),
                self.dtype.to_candle(),
                &candle_core::Device::Cpu,
            )?);
        }
        let t = self.inner();
        let float = self.is_float();
        let read = run("read", || {
            if float {
                burn_std::future::block_on(Dispatch::float_into_data(t))
            } else {
                burn_std::future::block_on(Dispatch::int_into_data(t))
            }
        })?
        .map_err(|e| Error::msg(format!("read: burn failed: {e:?}")))?;
        let dtype = facade_dtype(read.dtype())?;
        let c = candle_core::Tensor::from_raw_buffer(
            read.as_bytes(),
            dtype.to_candle(),
            &self.dims,
            &candle_core::Device::Cpu,
        )?;
        // a dtype Burn stores another way (its bool as u8 is the same) reads back as the facade's
        if dtype == self.dtype {
            Ok(c)
        } else {
            Ok(c.to_dtype(self.dtype.to_candle())?)
        }
    }

    /// The tensor on `device` (no copy when it already is there; another device takes its data through the host).
    pub fn to_device(&self, device: &BurnDevice) -> Result<BurnTensor> {
        if self.on(device) {
            return Ok(self.clone());
        }
        // a dtype the device does not compute in (bf16 made on the host, moved to NVIDIA's Vulkan) would be misread
        device.check_dtype(self.dtype, "to_device")?;
        if self.is_empty() {
            return BurnTensor::empty(&self.dims, self.dtype, device);
        }
        let d = device.dispatch();
        let t = self.inner();
        let moved = if self.is_float() {
            run("to_device", || {
                burn_std::future::block_on(Dispatch::float_into_data(t)).map(|data| Dispatch::float_from_data(data, d))
            })?
        } else {
            run("to_device", || {
                burn_std::future::block_on(Dispatch::int_into_data(t)).map(|data| Dispatch::int_from_data(data, d))
            })?
        }
        .map_err(|e| Error::msg(format!("to_device: burn failed: {e:?}")))?;
        let mut out = BurnTensor::wrap(moved, self.dims.clone())?;
        out.range = self.range;
        Ok(out)
    }

    /// Burn's bool dtype on the tensor's device, for a comparison's result before it becomes `u8`.
    pub(super) fn bool_dtype(&self) -> BoolDType {
        burn_backend::get_device_settings::<Dispatch>(&self.t.device()).bool_dtype
    }

    /// Burn's int dtype for an index on the tensor's device.
    pub(super) fn index_dtype(&self) -> BInt {
        burn_backend::get_device_settings::<Dispatch>(&self.t.device()).int_dtype
    }
}

/// A device of Burn's, as the facade's [`super::Device::Burn`] holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurnDevice(burn::tensor::Device);

impl BurnDevice {
    /// Burn's device as the facade's.
    pub fn new(device: burn::tensor::Device) -> Self {
        BurnDevice(device)
    }

    /// Flex, Burn's CPU backend.
    pub fn flex() -> Self {
        BurnDevice(burn::tensor::Device::flex())
    }

    /// Burn's device.
    pub fn as_burn(&self) -> &burn::tensor::Device {
        &self.0
    }

    #[inline]
    pub(super) fn dispatch(&self) -> &DispatchDevice {
        self.0.as_dispatch()
    }

    pub fn is_cpu(&self) -> bool {
        matches!(self.dispatch(), DispatchDevice::Flex(_))
    }

    pub fn is_cuda(&self) -> bool {
        self.runtime() == Some(Runtime::Cuda)
    }

    pub fn is_vulkan(&self) -> bool {
        self.runtime() == Some(Runtime::Vulkan)
    }

    pub fn is_metal(&self) -> bool {
        self.runtime() == Some(Runtime::Metal)
    }

    /// Whether the device is an integrated GPU (wgpu's, opened as one: `vulkan:0` on a machine with no discrete GPU).
    pub fn is_integrated_gpu(&self) -> bool {
        match self.dispatch() {
            #[cfg(any(feature = "burn-vulkan", feature = "burn-metal"))]
            DispatchDevice::Cube(burn_dispatch::devices::CubeDevice::Wgpu(w)) => {
                matches!(w.kind, burn_dispatch::devices::WgpuDeviceKind::IntegratedGpu(_))
            }
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }

    /// The CubeCL runtime of a GPU device. Vulkan and Metal are both wgpu's, told apart by the graphics API the device
    /// is pinned to (`Device::vulkan`, `Device::metal`).
    fn runtime(&self) -> Option<Runtime> {
        match self.dispatch() {
            #[cfg(any(feature = "burn-cuda", feature = "burn-vulkan", feature = "burn-metal"))]
            DispatchDevice::Cube(device) => match device.runtime() {
                burn_dispatch::devices::RuntimeId::Cuda => Some(Runtime::Cuda),
                #[cfg(any(feature = "burn-vulkan", feature = "burn-metal"))]
                burn_dispatch::devices::RuntimeId::Wgpu => match device {
                    burn_dispatch::devices::CubeDevice::Wgpu(w)
                        if w.backend == burn_dispatch::devices::WgpuBackend::Metal =>
                    {
                        Some(Runtime::Metal)
                    }
                    _ => Some(Runtime::Vulkan),
                },
                _ => None,
            },
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// Whether the device computes in `dtype`. Vulkan does not compute in f64, though the device may say so: CubeCL
    /// writes f64's log, sin, cos, tanh, pow and GELU as GLSL.std.450 instructions, which SPIR-V defines for 16- and
    /// 32-bit floats only, and NVIDIA's shader compiler (driver 595) dies on them with SIGILL, taking the process with
    /// it; exp gives f32's precision.
    pub fn supports(&self, dtype: DType) -> bool {
        if dtype == DType::F64 && self.is_vulkan() {
            return false;
        }
        burn_dtype(dtype, "supports").is_ok_and(|d| self.0.supports_dtype(d))
    }

    /// An error naming `op` when the device does not compute in `dtype`: Burn would make the tensor anyway, its bytes
    /// read as another dtype's.
    pub(super) fn check_dtype(&self, dtype: DType, op: &str) -> Result<()> {
        burn_dtype(dtype, op)?;
        if self.supports(dtype) {
            Ok(())
        } else {
            Err(Error::msg(format!(
                "{op}: this device ({:?}) does not compute in {dtype}",
                self.0
            )))
        }
    }

    /// Waits for the device's queued work.
    pub fn synchronize(&self) -> Result<()> {
        run("synchronize", || self.0.sync())?.map_err(|e| Error::msg(format!("synchronize: burn failed: {e:?}")))
    }

    /// Gives the free pages of a GPU's memory pools back to the driver (CubeCL keeps them for its next allocations,
    /// and a new thread's stream does not take another's).
    pub fn release_memory(&self) -> Result<()> {
        if self.is_cpu() {
            return Ok(());
        }
        run("release_memory", || self.0.memory_cleanup())
    }
}

/// The CubeCL runtimes the facade names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runtime {
    Cuda,
    Vulkan,
    Metal,
}

#[cfg(test)]
mod tests;

/// The least and greatest of int elements in their little-endian bytes (none for a float dtype or no elements).
fn int_range(data: &[u8], dtype: DType) -> Option<(i64, i64)> {
    let size = dtype.size_in_bytes();
    if dtype.is_float() || data.is_empty() {
        return None;
    }
    let value = |b: &[u8]| -> Option<i64> {
        Some(match dtype {
            DType::U8 => i64::from(b[0]),
            DType::U32 => i64::from(u32::from_le_bytes(b.try_into().ok()?)),
            DType::I16 => i64::from(i16::from_le_bytes(b.try_into().ok()?)),
            DType::I32 => i64::from(i32::from_le_bytes(b.try_into().ok()?)),
            DType::I64 => i64::from_le_bytes(b.try_into().ok()?),
            _ => return None,
        })
    };
    let mut range: Option<(i64, i64)> = None;
    for b in data.chunks_exact(size) {
        let v = value(b)?;
        range = Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
    }
    range
}
