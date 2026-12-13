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

//! The crate's one tensor type (plans/archive/ML-Burn-Engine.md §2, phase B1): [`Tensor`], [`DType`], [`Device`] and
//! the shape vocabulary, with candle's names and semantics (explicit `broadcast_*`, `narrow`, `dims`, `to_dtype`, …),
//! so the rest of the crate is written against this API and not candle's.
//!
//! `Tensor` wraps candle's tensor, and each operation passes straight through to candle's own (inline, no copy). A
//! second engine under this API, Burn's, was removed once candle had Vulkan (plans/archive/ML-Burn-Engine.md records
//! the commit that last had it): another engine would make `Tensor` and [`Device`] enums again, an arm each. The files
//! split by seam: [`create`] (zeros, ranges, from host data, cat and stack), [`elementwise`] (unary, binary, broadcast,
//! comparisons, `where_cond`), [`reduce`] (sums, means, extremes, `cumsum`), [`layout`] (reshape, narrow, transpose,
//! indexing and gathering), [`convert`] (dtypes, devices, host vectors, safetensors) and [`nn`] (matmul, convolutions and
//! the candle_nn functions).
//!
//! What still reaches past this API into candle itself (the CPU fast paths' storage reads, a `CustomOp1`, quantized
//! weights, GGUF files) goes through [`Tensor::as_candle`] and [`Tensor::from_candle`]; each such place has a general
//! path beside it, which another engine's tensor would take.

use std::fmt;

/// Operations of one tensor and no other argument, each passed to the engine's own of the same name.
macro_rules! unary {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[inline]
            pub fn $name(&self) -> Result<Tensor> {
                #[cfg(any(feature = "cuda", feature = "metal"))]
                if $crate::tensor::gpu_lacks(&[&self.0]) {
                    return $crate::tensor::on_candle_host(&[self], |h| h[0].$name());
                }
                Ok(Tensor(self.0.$name()?))
            }
        )*
    };
}

/// Operations of two tensors, each passed to the engine's own of the same name.
macro_rules! binary {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[inline]
            pub fn $name(&self, rhs: &Tensor) -> Result<Tensor> {
                #[cfg(any(feature = "cuda", feature = "metal"))]
                if $crate::tensor::gpu_lacks(&[&self.0, &rhs.0]) {
                    return $crate::tensor::on_candle_host(&[self, rhs], |h| h[0].$name(&h[1]));
                }
                Ok(Tensor(self.0.$name(&rhs.0)?))
            }
        )*
    };
}

/// Operations of one tensor along one dim, each passed to the engine's own of the same name.
macro_rules! along_dim {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[inline]
            pub fn $name<I: Dim>(&self, dim: I) -> Result<Tensor> {
                #[cfg(any(feature = "cuda", feature = "metal"))]
                if $crate::tensor::gpu_lacks(&[&self.0]) {
                    return $crate::tensor::on_candle_host(&[self], |h| h[0].$name(dim));
                }
                Ok(Tensor(self.0.$name(dim)?))
            }
        )*
    };
}

pub mod convert;
pub mod create;
pub mod elementwise;
pub mod layout;
pub mod nn;
pub mod reduce;

/// The shape vocabulary: a shape, a dim counted from the end (`D::Minus1`) and the traits that read dims and shapes
/// from integers and tuples. Plain index arithmetic with no engine in it, taken as candle defines it.
pub use candle_core::shape::{Dim, Dims, ShapeWithOneHole};
pub use candle_core::{Shape, D};
pub use convert::save_safetensors;

/// What a tensor operation returns.
pub type Result<T> = std::result::Result<T, Error>;

/// A tensor operation's failure, as the engine said it. Its text is the engine's own: the crate's [`crate::Error::op`]
/// adds the operation's name and its operands.
#[derive(Debug)]
pub enum Error {
    /// candle's error.
    Candle(candle_core::Error),
    /// A check of the facade's own.
    Msg(String),
}

impl Error {
    /// A message of the facade's own.
    pub fn msg(message: impl fmt::Display) -> Self {
        Error::Msg(message.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Candle(e) => fmt::Display::fmt(e, f),
            Error::Msg(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<candle_core::Error> for Error {
    #[inline]
    fn from(e: candle_core::Error) -> Self {
        Error::Candle(e)
    }
}

/// A tensor: an n-dimensional array of one dtype on one device, cheap to clone (its storage is shared).
#[derive(Clone)]
pub struct Tensor(candle_core::Tensor);

impl fmt::Debug for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The candle escape: a candle tensor in and out, for the code that reaches past the facade into candle itself.
impl Tensor {
    /// A candle tensor as a facade tensor. Its dtype must be one [`DType`] names (candle's dtype enum may grow): every
    /// facade tensor has one, which [`Tensor::dtype`] relies on.
    #[inline]
    pub fn from_candle(t: candle_core::Tensor) -> Result<Self> {
        DType::from_candle(t.dtype())?;
        Ok(Tensor(t))
    }

    /// The candle tensor: the CPU fast paths and candle's own types (a `CustomOp1`, `QMatMul`) take it. Always `Some`
    /// while candle is the one engine; another engine's tensor would be `None`, and take the general path beside each
    /// use.
    #[inline]
    pub fn as_candle(&self) -> Option<&candle_core::Tensor> {
        Some(&self.0)
    }
}

/// The properties of a tensor.
impl Tensor {
    #[inline]
    pub fn dims(&self) -> &[usize] {
        self.0.dims()
    }

    #[inline]
    pub fn rank(&self) -> usize {
        self.dims().len()
    }

    #[inline]
    pub fn elem_count(&self) -> usize {
        self.dims().iter().product()
    }

    #[inline]
    pub fn dtype(&self) -> DType {
        // Tensor::from_candle admits only the dtypes DType names, and candle's own operations make no others
        DType::from_candle(self.0.dtype()).expect("a candle tensor of the facade has a named dtype")
    }

    /// The device the tensor is on. A GPU device is a clone; [`Tensor::is_cpu`] and [`Tensor::on_device`] ask without
    /// one.
    #[inline]
    pub fn device(&self) -> Device {
        Device::from_candle(self.0.device())
    }

    /// Whether the tensor is on the CPU.
    #[inline]
    pub fn is_cpu(&self) -> bool {
        self.0.device().is_cpu()
    }

    /// Whether the tensor is on `device`.
    #[inline]
    pub fn on_device(&self, device: &Device) -> bool {
        match device {
            Device::Cpu => self.0.device().is_cpu(),
            Device::Candle(gpu) => self.0.device().same_device(&gpu.0),
        }
    }

    #[inline]
    pub fn is_contiguous(&self) -> bool {
        self.0.is_contiguous()
    }

    /// The size of dim `dim`.
    #[inline]
    pub fn dim<I: Dim>(&self, dim: I) -> Result<usize> {
        Ok(self.0.dim(dim)?)
    }

    /// The dims, which must be `n`, or candle's error.
    fn dims_n(&self, n: usize) -> Result<&[usize]> {
        let dims = self.dims();
        if dims.len() == n {
            Ok(dims)
        } else {
            Err(candle_core::Error::UnexpectedNumberOfDims {
                expected: n,
                got: dims.len(),
                shape: Shape::from_dims(dims),
            }
            .into())
        }
    }

    #[inline]
    pub fn dims0(&self) -> Result<()> {
        self.dims_n(0).map(|_| ())
    }

    #[inline]
    pub fn dims1(&self) -> Result<usize> {
        self.dims_n(1).map(|d| d[0])
    }

    #[inline]
    pub fn dims2(&self) -> Result<(usize, usize)> {
        self.dims_n(2).map(|d| (d[0], d[1]))
    }

    #[inline]
    pub fn dims3(&self) -> Result<(usize, usize, usize)> {
        self.dims_n(3).map(|d| (d[0], d[1], d[2]))
    }

    #[inline]
    pub fn dims4(&self) -> Result<(usize, usize, usize, usize)> {
        self.dims_n(4).map(|d| (d[0], d[1], d[2], d[3]))
    }

    #[inline]
    pub fn dims5(&self) -> Result<(usize, usize, usize, usize, usize)> {
        self.dims_n(5).map(|d| (d[0], d[1], d[2], d[3], d[4]))
    }
}

/// A tensor's element type, with candle's names (`u8`, `u32`, `i16`, `i32`, `i64`, `bf16`, `f16`, `f32`, `f64` and the
/// 8, 6 and 4 bit floats).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum DType {
    U8,
    U32,
    I16,
    I32,
    I64,
    BF16,
    F16,
    F32,
    F64,
    F8E4M3,
    F6E2M3,
    F6E3M2,
    F4,
    F8E8M0,
}

impl DType {
    /// The dtype's name (`f32`, `bf16`, `i64`, …).
    #[inline]
    pub fn as_str(&self) -> &'static str {
        self.to_candle().as_str()
    }

    /// The bytes one element takes (a 6 or 4 bit float rounds up to one).
    #[inline]
    pub fn size_in_bytes(&self) -> usize {
        self.to_candle().size_in_bytes()
    }

    #[inline]
    pub fn is_float(&self) -> bool {
        self.to_candle().is_float()
    }

    #[inline]
    pub fn is_int(&self) -> bool {
        self.to_candle().is_int()
    }

    /// candle's dtype.
    #[inline]
    pub fn to_candle(self) -> candle_core::DType {
        match self {
            DType::U8 => candle_core::DType::U8,
            DType::U32 => candle_core::DType::U32,
            DType::I16 => candle_core::DType::I16,
            DType::I32 => candle_core::DType::I32,
            DType::I64 => candle_core::DType::I64,
            DType::BF16 => candle_core::DType::BF16,
            DType::F16 => candle_core::DType::F16,
            DType::F32 => candle_core::DType::F32,
            DType::F64 => candle_core::DType::F64,
            DType::F8E4M3 => candle_core::DType::F8E4M3,
            DType::F6E2M3 => candle_core::DType::F6E2M3,
            DType::F6E3M2 => candle_core::DType::F6E3M2,
            DType::F4 => candle_core::DType::F4,
            DType::F8E8M0 => candle_core::DType::F8E8M0,
        }
    }

    /// The dtype of candle's `dtype`, or an error for one candle added after these (its enum is non-exhaustive).
    #[inline]
    pub fn from_candle(dtype: candle_core::DType) -> Result<Self> {
        Ok(match dtype {
            candle_core::DType::U8 => DType::U8,
            candle_core::DType::U32 => DType::U32,
            candle_core::DType::I16 => DType::I16,
            candle_core::DType::I32 => DType::I32,
            candle_core::DType::I64 => DType::I64,
            candle_core::DType::BF16 => DType::BF16,
            candle_core::DType::F16 => DType::F16,
            candle_core::DType::F32 => DType::F32,
            candle_core::DType::F64 => DType::F64,
            candle_core::DType::F8E4M3 => DType::F8E4M3,
            candle_core::DType::F6E2M3 => DType::F6E2M3,
            candle_core::DType::F6E3M2 => DType::F6E3M2,
            candle_core::DType::F4 => DType::F4,
            candle_core::DType::F8E8M0 => DType::F8E8M0,
            other => return Err(Error::msg(format!("candle's dtype {other:?} has no dtype here"))),
        })
    }
}

impl fmt::Display for DType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for DType {
    type Err = String;

    /// A dtype by its name, as [`DType::as_str`] writes it.
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let dtype = s.parse::<candle_core::DType>().map_err(|e| e.to_string())?;
        DType::from_candle(dtype).map_err(|e| e.to_string())
    }
}

/// A host element type a tensor is made from or read into (`u8`, `u32`, `i64`, `f32`, `f64`, `half`'s `f16` and
/// `bf16`, …).
pub trait WithDType: candle_core::WithDType {
    /// The element type's dtype.
    fn dtype() -> DType {
        // candle's host element types are all of dtypes DType names (its non-exhaustive enum grows by storage types)
        DType::from_candle(<Self as candle_core::WithDType>::DTYPE).expect("a host element type of a named dtype")
    }
}

impl<T: candle_core::WithDType> WithDType for T {}

/// A host array a tensor is made from by [`Tensor::new`]: a scalar, a slice, an array or nested arrays.
pub trait NdArray: candle_core::NdArray {}

impl<T: candle_core::NdArray> NdArray for T {}

/// A host floating point type random values are drawn in (`f32`, `f64`, `half`'s `f16` and `bf16`).
pub trait FloatDType: candle_core::FloatDType {}

impl<T: candle_core::FloatDType> FloatDType for T {}

/// The right side of a comparison, `maximum`, `minimum` or `clamp`: a tensor, or a host scalar taken at the left side's
/// dtype and shape.
#[derive(Debug, Clone, Copy)]
pub enum TensorOrScalar<'a> {
    Tensor(&'a Tensor),
    Scalar(f64),
}

impl<'a> From<&'a Tensor> for TensorOrScalar<'a> {
    #[inline]
    fn from(t: &'a Tensor) -> Self {
        TensorOrScalar::Tensor(t)
    }
}

impl<T: WithDType> From<T> for TensorOrScalar<'_> {
    #[inline]
    fn from(value: T) -> Self {
        TensorOrScalar::Scalar(value.to_f64())
    }
}

/// A GPU device candle opened, CUDA or Metal: never candle's CPU, which is [`Device::Cpu`] alone (only
/// [`Device::from_candle`] makes one, so the CPU has one spelling).
#[derive(Debug, Clone)]
pub struct CandleGpu(candle_core::Device);

impl CandleGpu {
    /// candle's device.
    #[inline]
    pub fn as_candle(&self) -> &candle_core::Device {
        &self.0
    }
}

/// A device tensors live on: candle's CPU, or a GPU candle opened. The creation functions ([`create`]) make a tensor on
/// it.
#[derive(Debug, Clone)]
pub enum Device {
    /// The CPU, candle's.
    Cpu,
    /// A GPU candle opened.
    Candle(CandleGpu),
}

impl Device {
    /// Whether the device is the CPU.
    #[inline]
    pub fn is_cpu(&self) -> bool {
        match self {
            Device::Cpu => true,
            Device::Candle(_) => false,
        }
    }

    #[inline]
    pub fn is_cuda(&self) -> bool {
        match self {
            Device::Cpu => false,
            Device::Candle(d) => d.0.is_cuda(),
        }
    }

    #[inline]
    pub fn is_metal(&self) -> bool {
        match self {
            Device::Cpu => false,
            Device::Candle(d) => d.0.is_metal(),
        }
    }

    /// Whether the device is a Vulkan GPU.
    #[inline]
    pub fn is_vulkan(&self) -> bool {
        match self {
            Device::Cpu => false,
            Device::Candle(d) => d.0.is_vulkan(),
        }
    }

    /// Whether `self` and `other` are one device (tensors on two devices do not mix).
    #[inline]
    pub fn same_device(&self, other: &Device) -> bool {
        match (self, other) {
            (Device::Cpu, Device::Cpu) => true,
            (Device::Candle(a), Device::Candle(b)) => a.0.same_device(&b.0),
            _ => false,
        }
    }

    /// Whether the device computes in bf16.
    #[inline]
    pub fn supports_bf16(&self) -> bool {
        match self {
            Device::Cpu => CANDLE_CPU.supports_bf16(),
            Device::Candle(d) => d.0.supports_bf16(),
        }
    }

    /// Whether the device computes in `dtype`: every dtype candle makes there (an operation names one its kernels
    /// lack), but f64 on Apple's GPUs.
    #[inline]
    pub fn supports_dtype(&self, dtype: DType) -> bool {
        match self {
            Device::Cpu => true,
            // Apple's GPUs have no f64
            Device::Candle(d) => !(d.0.is_metal() && dtype == DType::F64),
        }
    }

    /// Waits for the device's queued work.
    #[inline]
    pub fn synchronize(&self) -> Result<()> {
        match self {
            Device::Cpu => Ok(()),
            Device::Candle(d) => Ok(d.0.synchronize()?),
        }
    }

    /// The CPU, where host values are staged for the device: a dtype the GPU lacks (f64 on Metal or Vulkan) is made or
    /// read there.
    #[inline]
    pub fn host(&self) -> Device {
        Device::Cpu
    }

    /// candle's device (the candle escape): always `Some` while candle is the one engine, as [`Tensor::as_candle`] is.
    #[inline]
    pub fn as_candle(&self) -> Option<&candle_core::Device> {
        match self {
            Device::Cpu => Some(&CANDLE_CPU),
            Device::Candle(d) => Some(&d.0),
        }
    }

    /// The device of candle's `device` (the candle escape): its CPU is [`Device::Cpu`].
    #[inline]
    pub fn from_candle(device: &candle_core::Device) -> Self {
        match device {
            candle_core::Device::Cpu => Device::Cpu,
            gpu => Device::Candle(CandleGpu(gpu.clone())),
        }
    }
}

/// What candle's GPU kernels lack (plans/archive/ML-Helper.md H-0, H-6): candle builds its CUDA kernels for u8, u32,
/// i64 and the floats; for i32 and i16 it has casts, fills and copies (the fork took upstream's #3870,
/// plans/Candle-Upstream.md D) but no arithmetic, reduction, comparison or index over one ("named symbol not found"),
/// and a launch over no elements is refused ("invalid argument") by kernels outside candle-core's own, which take one
/// since #4229. Its Metal kernels lack more (no i32 or i16 cast or fill, [`lacks_int_casts`]; a launch over no elements
/// divides by zero inside candle-metal-kernels and poisons the device's command lock for every later call). An
/// operation with such an operand, all of its operands on one CUDA or Metal device, runs on candle's CPU over host
/// copies ([`on_candle_host`]) and its result is moved back: an i32 or i16 tensor on the GPU is rare and small (the
/// scripts' ids are widened to i64 as they are made, [`layout::candle_ids`]; an index's i32 ids alone are widened, its
/// table staying on the GPU), and an empty one costs nothing to copy (an index by no ids is made empty where its table
/// is, which is not copied). So an operation over no elements never reaches a GPU kernel, and an i32 view there (a
/// `narrow`, a `reshape`) is a copy, not a view. Operands on two devices are left to candle, which names them.
#[cfg(any(feature = "cuda", feature = "metal"))]
#[inline]
pub(crate) fn gpu_lacks(ts: &[&candle_core::Tensor]) -> bool {
    let Some(first) = ts.first() else {
        return false;
    };
    let device = first.device();
    lacks_kernels(device)
        && ts.iter().all(|t| t.device().same_device(device))
        && ts
            .iter()
            .any(|t| t.elem_count() == 0 || matches!(t.dtype(), candle_core::DType::I32 | candle_core::DType::I16))
}

/// Whether `device` is a candle GPU whose kernels [`gpu_lacks`] some: CUDA or Metal.
#[cfg(any(feature = "cuda", feature = "metal"))]
#[inline]
pub(crate) fn lacks_kernels(device: &candle_core::Device) -> bool {
    device.is_cuda() || device.is_metal()
}

/// Whether `device` is a candle GPU with no i32 or i16 cast or fill, and no fill or cast over no elements: Metal.
/// candle's CUDA has them since the fork took upstream's #3870 and #4229 (plans/Candle-Upstream.md D), and its Vulkan
/// casts what it has no kernel for on the host itself.
#[cfg(any(feature = "cuda", feature = "metal"))]
#[inline]
pub(crate) fn lacks_int_casts(device: &candle_core::Device) -> bool {
    device.is_metal()
}

/// Whether a tensor of `dtype` and `elements` made on `device` is made on candle's CPU and moved there
/// ([`lacks_int_casts`]).
#[cfg(any(feature = "cuda", feature = "metal"))]
#[inline]
pub(crate) fn gpu_cannot_make(device: &candle_core::Device, dtype: DType, elements: usize) -> bool {
    lacks_int_casts(device) && (elements == 0 || matches!(dtype, DType::I32 | DType::I16))
}

/// An operation [`gpu_lacks`] the kernels of, run on candle's CPU over host copies of its operands (`f` gets them in
/// the order given), its result moved back to the operands' GPU.
#[cfg(any(feature = "cuda", feature = "metal"))]
pub(crate) fn on_candle_host<R: OntoCandle>(ts: &[&Tensor], f: impl FnOnce(&[Tensor]) -> Result<R>) -> Result<R> {
    let device = ts
        .iter()
        .find_map(|t| t.as_candle())
        .map_or(candle_core::Device::Cpu, |c| c.device().clone());
    let host = ts
        .iter()
        .map(|t| Ok(Tensor(t.0.to_device(&candle_core::Device::Cpu)?)))
        .collect::<Result<Vec<_>>>()?;
    f(&host)?.onto_candle(&device)
}

/// What [`on_candle_host`] gives back: a host result moved to the GPU.
#[cfg(any(feature = "cuda", feature = "metal"))]
pub(crate) trait OntoCandle: Sized {
    fn onto_candle(self, device: &candle_core::Device) -> Result<Self>;
}

#[cfg(any(feature = "cuda", feature = "metal"))]
impl OntoCandle for Tensor {
    fn onto_candle(self, device: &candle_core::Device) -> Result<Self> {
        Ok(Tensor(candle_onto(&self.0, device)?))
    }
}

#[cfg(any(feature = "cuda", feature = "metal"))]
impl OntoCandle for Vec<Tensor> {
    fn onto_candle(self, device: &candle_core::Device) -> Result<Self> {
        self.into_iter().map(|t| t.onto_candle(device)).collect()
    }
}

/// candle's tensor `t` on `device` (no copy when it is there already). Metal makes no buffer of no bytes
/// (`newBufferWithLength:0` is nil, which candle answers "Failed to create metal resource"), so an empty tensor goes
/// there as a contiguous view of no elements over a buffer of one (narrowed to none, then given the tensor's shape):
/// its shape and dtype are the tensor's, and no kernel ever runs over it ([`gpu_lacks`] sends what it takes to the
/// host).
pub(crate) fn candle_onto(
    t: &candle_core::Tensor,
    device: &candle_core::Device,
) -> candle_core::Result<candle_core::Tensor> {
    if t.elem_count() == 0 && device.is_metal() && !t.device().same_device(device) {
        return candle_core::Tensor::zeros(1, t.dtype(), &candle_core::Device::Cpu)?
            .to_device(device)?
            .narrow(0, 0, 0)?
            .reshape(t.dims());
    }
    t.to_device(device)
}

/// candle's CPU device, borrowed by [`Device::as_candle`].
static CANDLE_CPU: candle_core::Device = candle_core::Device::Cpu;

/// The candle tensors of a list of facade tensors, for an operation over many (`cat`, `stack`).
fn candle_all<'a>(ts: impl IntoIterator<Item = &'a Tensor>) -> Vec<&'a candle_core::Tensor> {
    ts.into_iter().map(|t| &t.0).collect()
}

#[cfg(test)]
mod tests;
