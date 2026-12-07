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

//! The crate's one tensor type (plans/ML-Burn-Engine.md §2, phase B1): [`Tensor`], [`DType`], [`Device`] and the shape
//! vocabulary, with candle's names and semantics (explicit `broadcast_*`, `narrow`, `dims`, `to_dtype`, …), so the rest
//! of the crate is written once for every engine.
//!
//! `Tensor` is an engine enum. Today its one arm is candle's; a second (Burn's, behind a `burn` feature) is phase B2's.
//! Each operation is a `match` over the arms that passes straight through to the engine (inline, no copy); with two
//! arms, an operation over tensors of two engines is an error naming both. The files split by seam: [`create`] (zeros,
//! ranges, from host data, cat and stack), [`elementwise`] (unary, binary, broadcast, comparisons, `where_cond`),
//! [`reduce`] (sums, means, extremes, `cumsum`), [`layout`] (reshape, narrow, transpose, indexing and gathering),
//! [`convert`] (dtypes, devices, host vectors, safetensors) and [`nn`] (matmul, convolutions and the candle_nn
//! functions).
//!
//! What still reaches past this API into candle itself (the CPU fast paths' storage reads, a `CustomOp1`, quantized
//! weights, GGUF files) goes through [`Tensor::as_candle`], [`Tensor::from_candle`] and the `Tensor::Candle` arm, so a
//! second engine finds every place that needs its own implementation by those names.

use std::fmt;

/// Operations of one tensor and no other argument, each passed to the engine's own of the same name.
macro_rules! unary {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[inline]
            pub fn $name(&self) -> Result<Tensor> {
                match self {
                    Tensor::Candle(t) => Ok(Tensor::Candle(t.$name()?)),
                }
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
                match (self, rhs) {
                    (Tensor::Candle(a), Tensor::Candle(b)) => Ok(Tensor::Candle(a.$name(b)?)),
                }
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
                match self {
                    Tensor::Candle(t) => Ok(Tensor::Candle(t.$name(dim)?)),
                }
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
/// from integers and tuples. Plain index arithmetic with no engine in it, taken as candle defines it so every arm reads
/// a dim and a shape (with one hole) the same way, and fails with the same text.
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
    /// A check of the facade's own (shapes that do not broadcast, two engines in one operation).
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
pub enum Tensor {
    /// A candle tensor.
    Candle(candle_core::Tensor),
}

impl fmt::Debug for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tensor::Candle(t) => fmt::Debug::fmt(t, f),
        }
    }
}

impl fmt::Display for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tensor::Candle(t) => fmt::Display::fmt(t, f),
        }
    }
}

impl From<candle_core::Tensor> for Tensor {
    #[inline]
    fn from(t: candle_core::Tensor) -> Self {
        Tensor::Candle(t)
    }
}

/// The candle escape: a candle tensor in and out, for the code that reaches past the facade into candle itself.
impl Tensor {
    /// A candle tensor as a facade tensor.
    #[inline]
    pub fn from_candle(t: candle_core::Tensor) -> Self {
        Tensor::Candle(t)
    }

    /// The candle tensor, when this is one: the CPU fast paths and candle's own types (a `CustomOp1`, `QMatMul`) take
    /// it; another engine's tensor takes the general path.
    #[inline]
    pub fn as_candle(&self) -> Option<&candle_core::Tensor> {
        match self {
            Tensor::Candle(t) => Some(t),
        }
    }
}

/// The properties of a tensor.
impl Tensor {
    #[inline]
    pub fn dims(&self) -> &[usize] {
        match self {
            Tensor::Candle(t) => t.dims(),
        }
    }

    #[inline]
    pub fn rank(&self) -> usize {
        self.dims().len()
    }

    #[inline]
    pub fn elem_count(&self) -> usize {
        match self {
            Tensor::Candle(t) => t.elem_count(),
        }
    }

    #[inline]
    pub fn dtype(&self) -> DType {
        match self {
            Tensor::Candle(t) => DType::from_candle(t.dtype()),
        }
    }

    /// The device the tensor is on.
    #[inline]
    pub fn device(&self) -> Device {
        match self {
            Tensor::Candle(t) => Device::from_candle(t.device()),
        }
    }

    #[inline]
    pub fn is_contiguous(&self) -> bool {
        match self {
            Tensor::Candle(t) => t.is_contiguous(),
        }
    }

    /// The size of dim `dim`.
    #[inline]
    pub fn dim<I: Dim>(&self, dim: I) -> Result<usize> {
        match self {
            Tensor::Candle(t) => Ok(t.dim(dim)?),
        }
    }

    #[inline]
    pub fn dims0(&self) -> Result<()> {
        match self {
            Tensor::Candle(t) => Ok(t.dims0()?),
        }
    }

    #[inline]
    pub fn dims1(&self) -> Result<usize> {
        match self {
            Tensor::Candle(t) => Ok(t.dims1()?),
        }
    }

    #[inline]
    pub fn dims2(&self) -> Result<(usize, usize)> {
        match self {
            Tensor::Candle(t) => Ok(t.dims2()?),
        }
    }

    #[inline]
    pub fn dims3(&self) -> Result<(usize, usize, usize)> {
        match self {
            Tensor::Candle(t) => Ok(t.dims3()?),
        }
    }

    #[inline]
    pub fn dims4(&self) -> Result<(usize, usize, usize, usize)> {
        match self {
            Tensor::Candle(t) => Ok(t.dims4()?),
        }
    }

    #[inline]
    pub fn dims5(&self) -> Result<(usize, usize, usize, usize, usize)> {
        match self {
            Tensor::Candle(t) => Ok(t.dims5()?),
        }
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

    /// The dtype of candle's `dtype`.
    #[inline]
    pub fn from_candle(dtype: candle_core::DType) -> Self {
        match dtype {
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
            other => unreachable!("candle {other:?}: candle 0.11's dtypes are all mapped"),
        }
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
        s.parse::<candle_core::DType>()
            .map(DType::from_candle)
            .map_err(|e| e.to_string())
    }
}

/// A host element type a tensor is made from or read into (`u8`, `u32`, `i64`, `f32`, `f64`, `half`'s `f16` and
/// `bf16`, …).
pub trait WithDType: candle_core::WithDType {
    /// The element type's dtype.
    fn dtype() -> DType {
        DType::from_candle(<Self as candle_core::WithDType>::DTYPE)
    }
}

impl<T: candle_core::WithDType> WithDType for T {}

/// A host array a tensor is made from by [`Tensor::new`]: a scalar, a slice, an array or nested arrays.
pub trait NdArray: candle_core::NdArray {}

impl<T: candle_core::NdArray> NdArray for T {}

/// A host floating point type random values are drawn in (`f32`, `f64`, `half`'s `f16` and `bf16`).
pub trait FloatDType: candle_core::FloatDType {}

impl<T: candle_core::FloatDType> FloatDType for T {}

/// The right side of a comparison, `maximum`, `minimum` or `clamp`: a tensor, or a host scalar taken at the left
/// side's dtype and shape.
pub trait TensorOrScalar {
    /// What candle takes for it.
    type Candle<'a>: candle_core::scalar::TensorOrScalar
    where
        Self: 'a;

    fn to_candle(&self) -> Self::Candle<'_>;
}

impl TensorOrScalar for &Tensor {
    type Candle<'a>
        = &'a candle_core::Tensor
    where
        Self: 'a;

    #[inline]
    fn to_candle(&self) -> &candle_core::Tensor {
        match self {
            Tensor::Candle(t) => t,
        }
    }
}

impl<T: WithDType> TensorOrScalar for T {
    type Candle<'a>
        = T
    where
        Self: 'a;

    #[inline]
    fn to_candle(&self) -> T {
        *self
    }
}

/// A device tensors live on: the CPU, or a GPU as an engine opened it.
#[derive(Debug, Clone)]
pub enum Device {
    /// The CPU (candle's).
    Cpu,
    /// A device candle opened: a CUDA or Metal GPU, never the CPU (that is [`Device::Cpu`]).
    Candle(candle_core::Device),
}

/// candle's CPU device, borrowed by [`Device::as_candle`].
static CANDLE_CPU: candle_core::Device = candle_core::Device::Cpu;

impl Device {
    #[inline]
    pub fn is_cpu(&self) -> bool {
        matches!(self, Device::Cpu)
    }

    #[inline]
    pub fn is_cuda(&self) -> bool {
        match self {
            Device::Cpu => false,
            Device::Candle(d) => d.is_cuda(),
        }
    }

    #[inline]
    pub fn is_metal(&self) -> bool {
        match self {
            Device::Cpu => false,
            Device::Candle(d) => d.is_metal(),
        }
    }

    /// Whether `self` and `other` are one device (tensors on two devices do not mix).
    #[inline]
    pub fn same_device(&self, other: &Device) -> bool {
        match (self, other) {
            (Device::Cpu, Device::Cpu) => true,
            (Device::Candle(a), Device::Candle(b)) => a.same_device(b),
            _ => false,
        }
    }

    /// Whether the device computes in bf16.
    #[inline]
    pub fn supports_bf16(&self) -> bool {
        self.as_candle().supports_bf16()
    }

    /// Waits for the device's queued work.
    #[inline]
    pub fn synchronize(&self) -> Result<()> {
        Ok(self.as_candle().synchronize()?)
    }

    /// candle's device (the candle escape).
    #[inline]
    pub fn as_candle(&self) -> &candle_core::Device {
        match self {
            Device::Cpu => &CANDLE_CPU,
            Device::Candle(d) => d,
        }
    }

    /// The device of candle's `device` (the candle escape).
    #[inline]
    pub fn from_candle(device: &candle_core::Device) -> Self {
        match device {
            candle_core::Device::Cpu => Device::Cpu,
            gpu => Device::Candle(gpu.clone()),
        }
    }
}

/// The candle tensors of a list of facade tensors, for an operation over many (`cat`, `stack`).
fn candle_all<'a>(ts: impl IntoIterator<Item = &'a Tensor>) -> Vec<&'a candle_core::Tensor> {
    ts.into_iter()
        .map(|t| match t {
            Tensor::Candle(c) => c,
        })
        .collect()
}

#[cfg(test)]
mod tests;
