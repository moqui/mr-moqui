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

//! The Tensor class of `ec.ml` (plans/archive/Machine-Learning.md §2.1.2): PyTorch's `Tensor` members, shape, indexing
//! and math methods with its names, broadcasting, negative dims and `keepdim`, on a candle tensor held by a host
//! object.
//!
//! - A tensor's host object is sized by its storage (D25). Its datum, [`TensorBox`], holds the candle tensor in a slot:
//!   `dispose()` (or the end of the `scope(fn)` that made it) empties the slot and sets the size to 0, so the storage
//!   is freed at once; a method of a disposed tensor throws.
//! - Binary operations take a tensor or a number and promote dtypes as PyTorch does (an integer with a float gives the
//!   float, `div` of integers gives float32). Comparisons give uint8 (PyTorch's bool).
//! - `max`, `min`, `topk` and `sort` with a dim give `[values, indices]`, an array that also has `values` and `indices`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::tensor::{self, DType, Device, Tensor};
use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_int, arg_operand, arg_tensor, arg_usize, bool_of, dim_at, dims_from, dtype_name, get_bool, get_num, get_string,
    int_of, ints_of, is_array, is_dtype_name, is_nullish, num_of, number_array, options_of, parse_device, parse_dtype,
    tensor_to_typed, tolist, value_array, Operand,
};
use super::{func, getter, string, Fail, Ml, Res};
use crate::ops;

/// The live tensors of one runtime: how many tensor objects hold a tensor, the bytes they declare to the collector,
/// and the storages of the shared, cached weights that live tensor objects hold (by address, with how many objects).
#[derive(Default)]
pub(crate) struct Live {
    pub tensors: Cell<usize>,
    pub bytes: Cell<usize>,
    weights: RefCell<HashMap<usize, usize>>,
}

/// Where a tensor comes from, for what its object declares.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Made by the script: its object declares its storage's bytes.
    Computed,
    /// A cached weight every session shares (admission control accounts for it): its object declares 0, as does
    /// every view of it.
    Weight,
}

/// A tensor host object's datum: the candle tensor until it is disposed.
pub(crate) struct TensorBox {
    slot: RefCell<Option<Tensor>>,
    /// The bytes this object declared: its storage's, or 0 for a shared weight or a view of one.
    bytes: usize,
    /// The storage's address when it is a shared weight's.
    weight: Option<usize>,
    live: Rc<Live>,
}

impl TensorBox {
    /// The tensor, or an error naming `what` once it is disposed.
    pub fn tensor(&self, what: &str) -> Res<Tensor> {
        self.slot
            .borrow()
            .clone()
            .ok_or_else(|| Fail::Error(format!("{what}: the tensor was disposed")))
    }

    /// Lets the tensor go; `false` when it already was.
    pub fn release(&self) -> bool {
        let taken = self.slot.borrow_mut().take();
        match taken {
            Some(t) => {
                drop(t);
                self.live.tensors.set(self.live.tensors.get().saturating_sub(1));
                self.live.bytes.set(self.live.bytes.get().saturating_sub(self.bytes));
                if let Some(address) = self.weight {
                    let mut weights = self.live.weights.borrow_mut();
                    if let Some(count) = weights.get_mut(&address) {
                        *count -= 1;
                        if *count == 0 {
                            weights.remove(&address);
                        }
                    }
                }
                true
            }
            None => false,
        }
    }
}

impl Drop for TensorBox {
    fn drop(&mut self) {
        self.release();
    }
}

/// The bytes a tensor's elements take.
pub(crate) fn bytes_of(t: &Tensor) -> usize {
    t.elem_count() * t.dtype().size_in_bytes()
}

/// A tensor's storage: its address (stable while the tensor lives) and its bytes (a CPU or CUDA storage's whole buffer,
/// else the tensor's own elements; a Burn tensor's storage is sized by the elements of the tensor that made it).
#[cfg_attr(not(feature = "burn"), allow(clippy::infallible_destructuring_match))]
pub(crate) fn storage_of(t: &Tensor) -> (usize, usize) {
    // the candle escape: candle's storage, its address and its buffer's length
    let c = match t {
        Tensor::Candle(c) => c,
        #[cfg(feature = "burn")]
        Tensor::Burn(b) => return b.storage(),
    };
    #[cfg_attr(not(all(feature = "metal", target_vendor = "apple")), allow(unused_variables))]
    let (storage, layout) = c.storage_and_layout();
    let address = &*storage as *const candle_core::Storage as usize;
    let bytes = match &*storage {
        candle_core::Storage::Cpu(cpu) => {
            let n = match cpu {
                candle_core::CpuStorage::U8(v) => v.len(),
                candle_core::CpuStorage::U32(v) => v.len(),
                candle_core::CpuStorage::I16(v) => v.len(),
                candle_core::CpuStorage::I32(v) => v.len(),
                candle_core::CpuStorage::I64(v) => v.len(),
                candle_core::CpuStorage::BF16(v) => v.len(),
                candle_core::CpuStorage::F16(v) => v.len(),
                candle_core::CpuStorage::F32(v) => v.len(),
                candle_core::CpuStorage::F64(v) => v.len(),
                _ => t.elem_count(),
            };
            n * t.dtype().size_in_bytes()
        }
        // a CUDA storage's whole buffer too, so a view (a narrow, an expand) declares what it keeps alive
        #[cfg(feature = "cuda")]
        candle_core::Storage::Cuda(cuda) => {
            use candle_core::cuda_backend::CudaStorageSlice as S;
            let n = match &cuda.slice {
                S::U8(v) => v.len(),
                S::U32(v) => v.len(),
                S::I16(v) => v.len(),
                S::I32(v) => v.len(),
                S::I64(v) => v.len(),
                S::BF16(v) => v.len(),
                S::F16(v) => v.len(),
                S::F32(v) => v.len(),
                S::F64(v) => v.len(),
                _ => t.elem_count(),
            };
            n * t.dtype().size_in_bytes()
        }
        // on Metal the elements its layout reaches (an expand declares its base, a narrow up to its own end): candle
        // hides a Metal storage's element count, and its buffer's length is no measure of the tensor (candle rounds a
        // buffer up to a power of two and hands out a larger idle one from its pool, which the pool holds anyway)
        #[cfg(all(feature = "metal", target_vendor = "apple"))]
        candle_core::Storage::Metal(_) => {
            let reach = if t.elem_count() == 0 {
                0
            } else {
                let last: usize = layout
                    .dims()
                    .iter()
                    .zip(layout.stride())
                    .map(|(&dim, &stride)| (dim - 1) * stride)
                    .sum();
                layout.start_offset() + last + 1
            };
            reach * t.dtype().size_in_bytes()
        }
        _ => bytes_of(t),
    };
    (address, bytes)
}

/// The bytes the tensors in `ts` hold, each storage once.
pub(crate) fn storages_bytes<'a>(ts: impl IntoIterator<Item = &'a Tensor>) -> usize {
    let mut seen = std::collections::HashSet::new();
    ts.into_iter()
        .map(storage_of)
        .filter(|(address, _)| seen.insert(*address))
        .map(|(_, bytes)| bytes)
        .sum()
}

/// Allocations below this size are not checked before they are made: the cap catches them right after.
const RESERVE_FROM: usize = 1 << 20;

/// What [`reserve`] declares for a moment.
struct Probe;

/// Refuses an operation that would make `bytes` of tensors past what the runtime's heap cap leaves, before it allocates
/// them: a host object declaring `bytes` is made and emptied at once, so the engine collects if it must and refuses
/// past the cap, counting the heap and every live tensor (D25).
pub(crate) fn reserve(s: &mut Scope<'_>, op: &str, bytes: usize) -> Res<()> {
    if bytes < RESERVE_FROM {
        return Ok(());
    }
    match s.new_host_object_sized(Probe, None, bytes) {
        Ok(probe) => {
            s.set_host_object_size(&probe, 0)?;
            Ok(())
        }
        Err(quickjs_oxide::engine::api::core::RuntimeError::OutOfMemory) => Err(Fail::Range(format!(
            "{op}: {bytes} bytes of tensors would pass the runtime's memory cap"
        ))),
        Err(e) => Err(Fail::Js(e)),
    }
}

/// [`reserve`] for a tensor of `dims` in `dtype`; a size that overflows is refused too.
pub(crate) fn reserve_dims(s: &mut Scope<'_>, op: &str, dims: &[usize], dtype: DType) -> Res<()> {
    reserve_elems(s, op, dims, dtype.size_in_bytes())
}

/// [`reserve`] for `dims` elements of `size` bytes.
pub(crate) fn reserve_elems(s: &mut Scope<'_>, op: &str, dims: &[usize], size: usize) -> Res<()> {
    let bytes = dims
        .iter()
        .try_fold(size, |acc, &d| acc.checked_mul(d))
        .ok_or_else(|| Fail::Range(format!("{op}: a tensor of {dims:?} is too large")))?;
    reserve(s, op, bytes)
}

/// [`reserve`] for a broadcasting binary operation's result.
pub(crate) fn reserve_binary(s: &mut Scope<'_>, op: &str, a: &Tensor, b: &Operand) -> Res<()> {
    let (dims, size) = match b {
        Operand::Tensor(t) => (
            broadcast_shape(a.dims(), t.dims()).unwrap_or_else(|| a.dims().to_vec()),
            a.dtype().size_in_bytes().max(t.dtype().size_in_bytes()),
        ),
        Operand::Scalar(_) => (a.dims().to_vec(), a.dtype().size_in_bytes()),
    };
    reserve_elems(s, op, &dims, size.max(4))
}

/// [`reserve`] for `matmul`'s result: the broadcast batch dims, the rows of `a` and the columns of `b`.
pub(crate) fn reserve_matmul(s: &mut Scope<'_>, a: &Tensor, b: &Tensor) -> Res<()> {
    let (ad, bd) = (a.dims(), b.dims());
    let rows = if ad.len() >= 2 { ad[ad.len() - 2] } else { 1 };
    let cols = if bd.len() >= 2 { bd[bd.len() - 1] } else { 1 };
    let batch =
        broadcast_shape(&ad[..ad.len().saturating_sub(2)], &bd[..bd.len().saturating_sub(2)]).unwrap_or_default();
    let mut dims = batch;
    dims.push(rows);
    dims.push(cols);
    reserve_elems(
        s,
        "matmul",
        &dims,
        a.dtype().size_in_bytes().max(b.dtype().size_in_bytes()),
    )
}

/// A new tensor object holding `t`, counted live and, inside a `scope(fn)`, owned by it. Its host object declares the
/// storage's bytes to the collector (D25), every object over a storage alike (a view keeps its storage alive however
/// it was made), except a shared cached weight and its views, which declare 0.
pub(crate) fn wrap(s: &mut Scope<'_>, ml: &Ml, t: Tensor) -> Res<Value> {
    wrap_as(s, ml, t, Origin::Computed)
}

pub(crate) fn wrap_as(s: &mut Scope<'_>, ml: &Ml, t: Tensor, origin: Origin) -> Res<Value> {
    let (storage, storage_bytes) = storage_of(&t);
    let weight = {
        let mut weights = ml.live.weights.borrow_mut();
        if origin == Origin::Weight || weights.contains_key(&storage) {
            *weights.entry(storage).or_insert(0) += 1;
            Some(storage)
        } else {
            None
        }
    };
    let bytes = if weight.is_some() { 0 } else { storage_bytes };
    ml.live.tensors.set(ml.live.tensors.get() + 1);
    ml.live.bytes.set(ml.live.bytes.get() + bytes);
    let held = TensorBox {
        slot: RefCell::new(Some(t)),
        bytes,
        weight,
        live: Rc::clone(&ml.live),
    };
    let object = s.new_host_object_sized(held, Some(&ml.protos.tensor), bytes)?;
    if let Some(frame) = ml.scopes.borrow_mut().last_mut() {
        frame.push(object.clone());
    }
    Ok(Value::Object(object))
}

/// Several tensors as an array of tensor objects.
pub(crate) fn wrap_all(s: &mut Scope<'_>, ml: &Ml, ts: Vec<Tensor>) -> Res<Value> {
    let mut values = Vec::with_capacity(ts.len());
    for t in ts {
        values.push(wrap(s, ml, t)?);
    }
    value_array(s, values)
}

/// `[values, indices]`, an array that also has `values` and `indices`, as PyTorch's named tuples read.
pub(crate) fn wrap_pair(s: &mut Scope<'_>, ml: &Ml, values: Tensor, indices: Tensor) -> Res<Value> {
    let v = wrap(s, ml, values)?;
    let i = wrap(s, ml, indices)?;
    let array = s.new_array_from_values(vec![v.clone(), i.clone()])?;
    s.set_property(&array, &super::key("values"), v)?;
    s.set_property(&array, &super::key("indices"), i)?;
    Ok(Value::Object(array))
}

/// Disposes the tensor `object` holds, if any.
pub(crate) fn dispose_object(s: &mut Scope<'_>, object: &ObjectRef) -> Res<bool> {
    if let Some(held) = s.host_data::<TensorBox>(object)? {
        if held.release() {
            s.set_host_object_size(object, 0)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// The dtype PyTorch promotes two dtypes to.
pub(crate) fn promote(a: DType, b: DType) -> DType {
    if a == b {
        return a;
    }
    let rank = |d: DType| match d {
        DType::U8 => 0,
        DType::I16 => 1,
        DType::I32 => 2,
        DType::U32 => 3,
        DType::I64 => 4,
        DType::F16 | DType::BF16 => 10,
        DType::F32 => 11,
        DType::F64 => 12,
        _ => 11,
    };
    match (a, b) {
        (DType::F16, DType::BF16) | (DType::BF16, DType::F16) => DType::F32,
        _ if rank(a) >= rank(b) => a,
        _ => b,
    }
}

/// Converts `t` to `dtype` unless it already is.
pub(crate) fn cast(t: &Tensor, dtype: DType, name: &str) -> Res<Tensor> {
    if t.dtype() == dtype {
        return Ok(t.clone());
    }
    t.to_dtype(dtype).map_err(op_err!(name, &[("input", t)]))
}

/// A float dtype for `t`: its own when it is one, else float32 (for `exp` of integers and the like).
pub(crate) fn float_of(t: &Tensor, name: &str) -> Res<Tensor> {
    if t.dtype().is_float() {
        Ok(t.clone())
    } else {
        cast(t, DType::F32, name)
    }
}

/// A 0-d tensor of `value` in `dtype` on `device`; on a GPU with no f64 (Metal, Vulkan), made on the
/// engine's CPU and moved.
pub(crate) fn scalar(value: f64, dtype: DType, device: &Device) -> tensor::Result<Tensor> {
    if device.is_metal() || !device.supports_dtype(DType::F64) {
        Tensor::new(value, &device.host())?.to_dtype(dtype)?.to_device(device)
    } else {
        Tensor::new(value, device)?.to_dtype(dtype)
    }
}

/// The binary operations with broadcasting.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Maximum,
    Minimum,
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

impl Bin {
    fn name(self) -> &'static str {
        match self {
            Bin::Add => "add",
            Bin::Sub => "sub",
            Bin::Mul => "mul",
            Bin::Div => "div",
            Bin::Pow => "pow",
            Bin::Maximum => "maximum",
            Bin::Minimum => "minimum",
            Bin::Eq => "eq",
            Bin::Ne => "ne",
            Bin::Gt => "gt",
            Bin::Ge => "ge",
            Bin::Lt => "lt",
            Bin::Le => "le",
        }
    }
}

/// `a <op> b` with PyTorch's broadcasting and promotion.
pub(crate) fn binary(a: &Tensor, b: &Operand, op: Bin) -> Res<Tensor> {
    let name = op.name();
    let b_t = match b {
        Operand::Tensor(t) => t.clone(),
        Operand::Scalar(v) => {
            // a number keeps an integer tensor's dtype only when it is a whole number
            let dtype = if a.dtype().is_float() || v.fract() == 0.0 {
                a.dtype()
            } else {
                DType::F32
            };
            scalar(*v, dtype, &a.device()).map_err(op_err!(name, &[("input", a)]))?
        }
    };
    let operands = [("input", a), ("other", &b_t)];
    let mut dtype = promote(a.dtype(), b_t.dtype());
    if op == Bin::Div && !dtype.is_float() {
        dtype = DType::F32;
    }
    let (x, y) = (cast(a, dtype, name)?, cast(&b_t, dtype, name)?);
    let e = op_err!(name, &operands);
    if op == Bin::Pow && !dtype.is_float() {
        // integers to integer powers stay integers, as in PyTorch; a negative power is refused as there
        let lowest = y
            .flatten_all()
            .and_then(|f| f.to_device(&f.device().host()))
            .and_then(|f| f.to_dtype(DType::F64))
            .and_then(|f| f.min(0))
            .and_then(|m| m.to_scalar::<f64>())
            .unwrap_or(0.0);
        if lowest < 0.0 {
            return Err(Fail::Ml(crate::Error::op(
                name,
                &operands,
                "integers to negative integer powers are not allowed",
            )));
        }
        return pow_tensor(&x, &y).map_err(e);
    }
    if op == Bin::Pow {
        if let Operand::Scalar(v) = b {
            let v = *v;
            let r = if v == 2.0 {
                x.sqr()
            } else if v == 1.0 {
                Ok(x)
            } else if v == 0.5 {
                x.sqrt()
            } else {
                x.powf(v)
            };
            return r.map_err(e);
        }
        return pow_tensor(&x, &y).map_err(e);
    }
    match op {
        Bin::Add => x.broadcast_add(&y),
        Bin::Sub => x.broadcast_sub(&y),
        Bin::Mul => x.broadcast_mul(&y),
        Bin::Div => x.broadcast_div(&y),
        Bin::Maximum => x.broadcast_maximum(&y),
        Bin::Minimum => x.broadcast_minimum(&y),
        Bin::Eq => x.broadcast_eq(&y),
        Bin::Ne => x.broadcast_ne(&y),
        Bin::Gt => x.broadcast_gt(&y),
        Bin::Ge => x.broadcast_ge(&y),
        Bin::Lt => x.broadcast_lt(&y),
        Bin::Le => x.broadcast_le(&y),
        Bin::Pow => unreachable!("handled above"),
    }
    .map_err(e)
}

/// `pow` of two tensors elementwise, negative bases included (candle's `exp(log(x) * y)` gives NaN for them).
fn pow_tensor(x: &Tensor, y: &Tensor) -> tensor::Result<Tensor> {
    let shape = broadcast_shape(x.dims(), y.dims())
        .ok_or_else(|| tensor::Error::Msg(format!("shapes {:?} and {:?} do not broadcast", x.dims(), y.dims())))?;
    let host = x.device().host();
    let xs: Vec<f64> = x
        .broadcast_as(shape.as_slice())?
        .flatten_all()?
        .to_device(&host)?
        .to_dtype(DType::F64)?
        .to_vec1()?;
    let ys: Vec<f64> = y
        .broadcast_as(shape.as_slice())?
        .flatten_all()?
        .to_device(&host)?
        .to_dtype(DType::F64)?
        .to_vec1()?;
    let out: Vec<f64> = xs.iter().zip(&ys).map(|(a, b)| a.powf(*b)).collect();
    Tensor::from_vec(out, shape, &host)?
        .to_dtype(x.dtype())?
        .to_device(&x.device())
}

/// The broadcast shape of two shapes.
pub(crate) fn broadcast_shape(a: &[usize], b: &[usize]) -> Option<Vec<usize>> {
    let n = a.len().max(b.len());
    let mut out = vec![0; n];
    for i in 0..n {
        let x = if i + a.len() >= n { a[i + a.len() - n] } else { 1 };
        let y = if i + b.len() >= n { b[i + b.len() - n] } else { 1 };
        out[i] = match (x, y) {
            (x, y) if x == y => x,
            (1, y) => y,
            (x, 1) => x,
            _ => return None,
        };
    }
    Some(out)
}

/// `torch.where(cond, x, y)` with broadcasting; `cond` non-zero is true.
pub(crate) fn where_(cond: &Tensor, x: &Operand, y: &Operand) -> Res<Tensor> {
    const OP: &str = "where";
    let device = cond.device().clone();
    let to_t = |o: &Operand, like: Option<&Tensor>| -> Res<Tensor> {
        match o {
            Operand::Tensor(t) => Ok(t.clone()),
            Operand::Scalar(v) => {
                let dtype = like.map_or(DType::F32, |l| {
                    if l.dtype().is_float() || v.fract() == 0.0 {
                        l.dtype()
                    } else {
                        DType::F32
                    }
                });
                scalar(*v, dtype, &device).map_err(op_err!(OP, &[("condition", cond)]))
            }
        }
    };
    let xt0 = match x {
        Operand::Tensor(t) => Some(t.clone()),
        _ => None,
    };
    let yt0 = match y {
        Operand::Tensor(t) => Some(t.clone()),
        _ => None,
    };
    let xt = to_t(x, yt0.as_ref())?;
    let yt = to_t(y, xt0.as_ref().or(Some(&xt)))?;
    let operands = [("condition", cond), ("input", &xt), ("other", &yt)];
    let shape = broadcast_shape(cond.dims(), xt.dims())
        .and_then(|s| broadcast_shape(&s, yt.dims()))
        .ok_or_else(|| Fail::Ml(crate::Error::op(OP, &operands, "the shapes do not broadcast")))?;
    let dtype = promote(xt.dtype(), yt.dtype());
    let e = op_err!(OP, &operands);
    let c = if cond.dtype() == DType::U8 {
        cond.clone()
    } else {
        cond.ne(0.0).map_err(&e)?
    };
    let c = c.broadcast_as(shape.as_slice()).map_err(&e)?;
    let xb = cast(&xt, dtype, OP)?.broadcast_as(shape.as_slice()).map_err(&e)?;
    let yb = cast(&yt, dtype, OP)?.broadcast_as(shape.as_slice()).map_err(&e)?;
    c.where_cond(&xb, &yb).map_err(e)
}

/// `torch.matmul(a, b)`: 1-d operands are a vector, batch dims broadcast.
pub(crate) fn matmul(a: &Tensor, b: &Tensor) -> Res<Tensor> {
    const OP: &str = "matmul";
    let operands = [("input", a), ("other", b)];
    let e = op_err!(OP, &operands);
    if a.rank() == 0 || b.rank() == 0 {
        return Err(Fail::Ml(crate::Error::op(
            OP,
            &operands,
            "both operands need at least 1 dim",
        )));
    }
    let dtype = promote(a.dtype(), b.dtype());
    let (a, b) = (cast(a, dtype, OP)?, cast(b, dtype, OP)?);
    let a2 = if a.rank() == 1 {
        a.unsqueeze(0).map_err(&e)?
    } else {
        a.clone()
    };
    let b2 = if b.rank() == 1 {
        b.unsqueeze(1).map_err(&e)?
    } else {
        b.clone()
    };
    let mut out = if a2.rank() == 2 && b2.rank() == 2 {
        a2.matmul(&b2).map_err(&e)?
    } else {
        a2.broadcast_matmul(&b2).map_err(&e)?
    };
    if b.rank() == 1 {
        out = out.squeeze(out.rank() - 1).map_err(&e)?;
    }
    if a.rank() == 1 {
        let r = out.rank();
        out = out
            .squeeze(if b.rank() == 1 { r.saturating_sub(1) } else { r - 2 })
            .map_err(&e)?;
    }
    Ok(out)
}

/// The dims a reduction runs over: one, a list, or all of them (`undefined` or `null`).
fn reduce_dims(s: &mut Scope<'_>, value: &Value, rank: usize, what: &str) -> Res<Option<Vec<usize>>> {
    if is_nullish(value) {
        return Ok(None);
    }
    let dims = ints_of(s, value, what)?;
    let mut out: Vec<usize> = dims.iter().map(|&d| dim_at(d, rank, what)).collect::<Res<_>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(Some(out))
}

/// `keepdim` from a positional argument or an options object.
fn keepdim_at(s: &mut Scope<'_>, i: usize) -> Res<bool> {
    let value = s.arg(i);
    if let Some(o) = options_of(s, &value)? {
        return get_bool(s, Some(&o), "keepdim", false);
    }
    Ok(bool_of(&value, false))
}

/// Sums (or means) over `dims`, keeping them or not.
fn reduce(t: &Tensor, dims: Option<Vec<usize>>, keepdim: bool, mean: bool, name: &str) -> Res<Tensor> {
    let e = op_err!(name, &[("input", t)]);
    let x = if t.dtype().is_float() {
        t.clone()
    } else if mean {
        // PyTorch's mean takes floating point only
        return Err(Fail::Ml(crate::Error::op(
            name,
            &[("input", t)],
            "the input must be floating point: convert it with float() first",
        )));
    } else {
        // the sum of integers is int64, as in PyTorch
        cast(t, DType::I64, name)?
    };
    let dims = match dims {
        Some(d) => d,
        None => (0..x.rank()).collect(),
    };
    let mut out = x.clone();
    let mut count = 1usize;
    for &d in dims.iter().rev() {
        count *= x.dims()[d];
        out = out.sum_keepdim(d).map_err(&e)?;
    }
    if mean {
        out = out.affine(1.0 / count.max(1) as f64, 0.0).map_err(&e)?;
    }
    if !keepdim {
        for &d in dims.iter().rev() {
            out = out.squeeze(d).map_err(&e)?;
        }
    }
    Ok(out)
}

/// `var` (or `std`) over `dims` with Bessel's `correction`.
fn variance(
    t: &Tensor,
    dims: Option<Vec<usize>>,
    correction: f64,
    keepdim: bool,
    std: bool,
    name: &str,
) -> Res<Tensor> {
    let e = op_err!(name, &[("input", t)]);
    let x = float_of(t, name)?;
    let dims = dims.unwrap_or_else(|| (0..x.rank()).collect());
    let n: usize = dims.iter().map(|&d| x.dims()[d]).product();
    let mean = reduce(&x, Some(dims.clone()), true, true, name)?;
    let sq = x.broadcast_sub(&mean).and_then(|d| d.sqr()).map_err(&e)?;
    let mut out = reduce(&sq, Some(dims), keepdim, false, name)?;
    out = out.affine(1.0 / (n as f64 - correction).max(0.0), 0.0).map_err(&e)?;
    if std {
        out = out.sqrt().map_err(&e)?;
    }
    Ok(out)
}

/// `max`/`min` over one dim: values and int64 indices.
fn extreme_dim(t: &Tensor, dim: usize, keepdim: bool, max: bool) -> Res<(Tensor, Tensor)> {
    let name = if max { "max" } else { "min" };
    let e = op_err!(name, &[("input", t)]);
    let (v, i) = if max {
        (t.max_keepdim(dim).map_err(&e)?, t.argmax_keepdim(dim).map_err(&e)?)
    } else {
        (t.min_keepdim(dim).map_err(&e)?, t.argmin_keepdim(dim).map_err(&e)?)
    };
    let i = i.to_dtype(DType::I64).map_err(&e)?;
    if keepdim {
        Ok((v, i))
    } else {
        Ok((v.squeeze(dim).map_err(&e)?, i.squeeze(dim).map_err(&e)?))
    }
}

/// `size` resolved against `numel`: one `-1` takes what is left.
pub(crate) fn resolve_shape(dims: &[i64], numel: usize, what: &str) -> Res<Vec<usize>> {
    let mut out = Vec::with_capacity(dims.len());
    let mut infer = None;
    let mut known = 1usize;
    for (i, &d) in dims.iter().enumerate() {
        if d == -1 {
            if infer.is_some() {
                return Err(Fail::Range(format!("{what}: only one dim can be -1")));
            }
            infer = Some(i);
            out.push(0);
        } else if d < 0 {
            return Err(Fail::Range(format!("{what}: invalid size {d}")));
        } else {
            known *= d as usize;
            out.push(d as usize);
        }
    }
    if let Some(i) = infer {
        if known == 0 || !numel.is_multiple_of(known) {
            return Err(Fail::Range(format!(
                "{what}: shape {dims:?} is invalid for {numel} values"
            )));
        }
        out[i] = numel / known;
    } else if known != numel {
        return Err(Fail::Range(format!(
            "{what}: shape {dims:?} is invalid for {numel} values"
        )));
    }
    Ok(out)
}

/// Python's slice bounds `[start, end)` of a dim of `size`.
pub(crate) fn slice_bounds(start: Option<i64>, end: Option<i64>, size: usize) -> (usize, usize) {
    let size = size as i64;
    let norm = |v: i64| if v < 0 { (v + size).max(0) } else { v.min(size) };
    let s = start.map_or(0, norm);
    let e = end.map_or(size, norm);
    (s as usize, e.max(s) as usize)
}

/// An index tensor as candle takes it: int64 or uint32 (int32 and the others converted).
pub(crate) fn index_tensor(t: &Tensor, name: &str) -> Res<Tensor> {
    match t.dtype() {
        DType::I64 | DType::U32 | DType::U8 => Ok(t.clone()),
        DType::I32 | DType::I16 => cast(t, DType::I64, name),
        d => Err(Fail::Type(format!(
            "{name}: the index must be an integer tensor, not {}",
            dtype_name(d)
        ))),
    }
}

/// The receiver's tensor.
fn this_tensor(s: &mut Scope<'_>, name: &str) -> Res<Tensor> {
    match s.this_host_data::<TensorBox>()? {
        Some(held) => held.tensor(name),
        None => Err(Fail::Type(format!("Tensor.{name}: the receiver is not a Tensor"))),
    }
}

/// Defines the method `name` on the Tensor prototype; `body` gets the receiver's tensor.
fn method(
    context: &mut Context,
    ml: &Rc<Ml>,
    name: &'static str,
    length: u32,
    body: impl Fn(&mut Scope<'_>, &Ml, &Tensor) -> Res<Value> + 'static,
) -> JsResult<()> {
    let proto = ml.protos.tensor.clone();
    func(context, ml, &proto, name, length, move |s, ml| {
        let t = this_tensor(s, name)?;
        body(s, ml, &t)
    })
}

/// A method giving a new tensor of the receiver alone.
fn unary(
    context: &mut Context,
    ml: &Rc<Ml>,
    name: &'static str,
    f: impl Fn(&Tensor) -> tensor::Result<Tensor> + 'static,
    float: bool,
) -> JsResult<()> {
    method(context, ml, name, 0, move |s, ml, t| {
        reserve_elems(s, name, t.dims(), t.dtype().size_in_bytes().max(4))?;
        let x = if float { float_of(t, name)? } else { t.clone() };
        let r = f(&x).map_err(op_err!(name, &[("input", t)]))?;
        wrap(s, ml, r)
    })
}

/// `x.to(...)`'s target: a dtype name, a device name, or `{dtype, device}`.
fn convert_to(s: &mut Scope<'_>, ml: &Ml, t: &Tensor) -> Res<Tensor> {
    let mut dtype = None;
    let mut device = None;
    for i in 0..s.argc() {
        let value = s.arg(i);
        match &value {
            Value::String(text) => {
                let text = text.to_utf8_lossy();
                if is_dtype_name(&text) {
                    dtype = Some(parse_dtype(&text)?);
                } else {
                    device = Some(parse_device(ml, &text)?);
                }
            }
            Value::Object(_) => {
                if let Some(o) = options_of(s, &value)? {
                    if let Some(d) = get_string(s, Some(&o), "dtype")? {
                        dtype = Some(parse_dtype(&d)?);
                    }
                    if let Some(d) = get_string(s, Some(&o), "device")? {
                        device = Some(parse_device(ml, &d)?);
                    }
                } else if let Some(other) = super::convert::tensor_of(s, &value, "to")? {
                    dtype = Some(other.dtype());
                    device = Some(other.device().clone());
                }
            }
            _ => {}
        }
    }
    let e = op_err!("to", &[("input", t)]);
    let mut out = t.clone();
    if let Some(d) = dtype {
        if d != out.dtype() {
            out = out.to_dtype(d).map_err(&e)?;
        }
    }
    if let Some(d) = device {
        if !d.same_device(&out.device()) {
            out = out.to_device(&d).map_err(&e)?;
        }
    }
    Ok(out)
}

/// The scalar a 0-d or one-element tensor holds.
fn item(t: &Tensor) -> Res<f64> {
    if t.elem_count() != 1 {
        return Err(Fail::Ml(crate::Error::op(
            "item",
            &[("input", t)],
            "only a tensor with one element converts to a number",
        )));
    }
    let e = op_err!("item", &[("input", t)]);
    let v = t
        .flatten_all()
        .and_then(|f| f.to_device(&f.device().host()))
        .and_then(|f| f.to_dtype(DType::F64))
        .and_then(|f| f.to_vec1::<f64>())
        .map_err(e)?;
    Ok(v[0])
}

/// The dims a method is given: an array, numbers, or none.
fn dims_or_all(s: &mut Scope<'_>, start: usize, what: &str) -> Res<Vec<i64>> {
    dims_from(s, start, what)
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>) -> JsResult<()> {
    let proto = ml.protos.tensor.clone();

    // ---- members ----
    getter(context, ml, &proto, "shape", |s, _| {
        let t = this_tensor(s, "shape")?;
        let dims: Vec<f64> = t.dims().iter().map(|&d| d as f64).collect();
        number_array(s, &dims)
    })?;
    getter(context, ml, &proto, "dtype", |s, _| {
        let t = this_tensor(s, "dtype")?;
        string(dtype_name(t.dtype()))
    })?;
    getter(context, ml, &proto, "device", |s, _| {
        let t = this_tensor(s, "device")?;
        string(&crate::device::device_name(&t.device()))
    })?;
    getter(context, ml, &proto, "ndim", |s, _| {
        Ok(Value::number(this_tensor(s, "ndim")?.rank() as f64))
    })?;
    method(context, ml, "dim", 0, |_, _, t| Ok(Value::number(t.rank() as f64)))?;
    method(context, ml, "numel", 0, |_, _, t| {
        Ok(Value::number(t.elem_count() as f64))
    })?;
    method(context, ml, "size", 1, |s, _, t| {
        let d = s.arg(0);
        if is_nullish(&d) {
            let dims: Vec<f64> = t.dims().iter().map(|&d| d as f64).collect();
            return number_array(s, &dims);
        }
        let d = dim_at(int_of(num_of(&d, "size")?.unwrap_or(0.0), "size")?, t.rank(), "size")?;
        Ok(Value::number(t.dims()[d] as f64))
    })?;
    method(context, ml, "to", 1, |s, ml, t| {
        reserve_elems(s, "to", t.dims(), 8)?;
        let r = convert_to(s, ml, t)?;
        wrap(s, ml, r)
    })?;
    for (name, dtype) in [
        ("float", DType::F32),
        ("half", DType::F16),
        ("bfloat16", DType::BF16),
        ("double", DType::F64),
        ("long", DType::I64),
        ("int", DType::I32),
    ] {
        method(context, ml, name, 0, move |s, ml, t| {
            reserve_dims(s, name, t.dims(), dtype)?;
            let r = cast(t, dtype, name)?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "bool", 0, |s, ml, t| {
        let r = t.ne(0.0).map_err(op_err!("bool", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "contiguous", 0, |s, ml, t| {
        if !t.is_contiguous() {
            reserve_dims(s, "contiguous", t.dims(), t.dtype())?;
        }
        let r = t.contiguous().map_err(op_err!("contiguous", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "is_contiguous", 0, |_, _, t| {
        Ok(Value::Bool(t.is_contiguous()))
    })?;
    method(context, ml, "clone", 0, |s, ml, t| {
        reserve_dims(s, "clone", t.dims(), t.dtype())?;
        let r = t.copy().map_err(op_err!("clone", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "detach", 0, |s, ml, t| wrap(s, ml, t.clone()))?;
    method(context, ml, "toString", 0, |_, _, t| {
        string(&format!(
            "Tensor(shape={:?}, dtype={}, device={})",
            t.dims(),
            dtype_name(t.dtype()),
            crate::device::device_name(&t.device())
        ))
    })?;
    func(context, ml, &proto, "dispose", 0, |s, _| {
        if let Value::Object(this) = s.this() {
            dispose_object(s, &this)?;
        }
        Ok(Value::Undefined)
    })?;

    // ---- out ----
    method(context, ml, "to_array", 0, |s, _, t| tensor_to_typed(s, t))?;
    method(context, ml, "item", 0, |_, _, t| Ok(Value::number(item(t)?)))?;
    method(context, ml, "tolist", 0, |s, _, t| tolist(s, t))?;

    // ---- shape ----
    for name in ["view", "reshape"] {
        method(context, ml, name, 1, move |s, ml, t| {
            let dims = dims_or_all(s, 0, name)?;
            let shape = resolve_shape(&dims, t.elem_count(), name)?;
            let r = t.reshape(shape).map_err(op_err!(name, &[("input", t)]))?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "transpose", 2, |s, ml, t| {
        let d0 = dim_at(arg_int(s, 0, "transpose")?, t.rank(), "transpose")?;
        let d1 = dim_at(arg_int(s, 1, "transpose")?, t.rank(), "transpose")?;
        let r = t.transpose(d0, d1).map_err(op_err!("transpose", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "t", 0, |s, ml, t| {
        let r = if t.rank() < 2 {
            t.clone()
        } else {
            t.t().map_err(op_err!("t", &[("input", t)]))?
        };
        wrap(s, ml, r)
    })?;
    method(context, ml, "permute", 1, |s, ml, t| {
        let dims = dims_or_all(s, 0, "permute")?;
        if dims.len() != t.rank() {
            return Err(Fail::Range(format!(
                "permute: {} dims for a tensor of rank {}",
                dims.len(),
                t.rank()
            )));
        }
        let perm: Vec<usize> = dims
            .iter()
            .map(|&d| dim_at(d, t.rank(), "permute"))
            .collect::<Res<_>>()?;
        let r = t.permute(perm).map_err(op_err!("permute", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "unsqueeze", 1, |s, ml, t| {
        let d = arg_int(s, 0, "unsqueeze")?;
        let d = dim_at(d, t.rank() + 1, "unsqueeze")?;
        let r = t.unsqueeze(d).map_err(op_err!("unsqueeze", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "squeeze", 1, |s, ml, t| {
        let arg = s.arg(0);
        let e = op_err!("squeeze", &[("input", t)]);
        let dims: Vec<usize> = if is_nullish(&arg) {
            (0..t.rank()).filter(|&d| t.dims()[d] == 1).collect()
        } else {
            let mut ds: Vec<usize> = ints_of(s, &arg, "squeeze")?
                .into_iter()
                .map(|d| dim_at(d, t.rank(), "squeeze"))
                .collect::<Res<_>>()?;
            ds.retain(|&d| t.dims()[d] == 1);
            ds
        };
        let mut r = t.clone();
        let mut sorted = dims;
        sorted.sort_unstable();
        sorted.dedup();
        for &d in sorted.iter().rev() {
            r = r.squeeze(d).map_err(&e)?;
        }
        wrap(s, ml, r)
    })?;
    method(context, ml, "expand", 1, |s, ml, t| {
        let dims = dims_or_all(s, 0, "expand")?;
        if dims.len() < t.rank() {
            return Err(Fail::Range(format!(
                "expand: {} dims for a tensor of rank {}",
                dims.len(),
                t.rank()
            )));
        }
        let lead = dims.len() - t.rank();
        let target: Vec<usize> = dims
            .iter()
            .enumerate()
            .map(|(i, &d)| {
                if d == -1 && i >= lead {
                    t.dims()[i - lead]
                } else {
                    d.max(0) as usize
                }
            })
            .collect();
        let r = t.broadcast_as(target).map_err(op_err!("expand", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "repeat", 1, |s, ml, t| {
        let reps: Vec<usize> = dims_or_all(s, 0, "repeat")?
            .into_iter()
            .map(|d| d.max(0) as usize)
            .collect();
        if reps.len() < t.rank() {
            return Err(Fail::Range(format!(
                "repeat: {} repeats for a tensor of rank {}",
                reps.len(),
                t.rank()
            )));
        }
        let e = op_err!("repeat", &[("input", t)]);
        let mut shape = vec![1usize; reps.len() - t.rank()];
        shape.extend_from_slice(t.dims());
        let out: Vec<usize> = shape.iter().zip(&reps).map(|(d, r)| d.saturating_mul(*r)).collect();
        reserve_dims(s, "repeat", &out, t.dtype())?;
        let r = t.reshape(shape).and_then(|x| x.repeat(reps)).map_err(e)?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "flatten", 2, |s, ml, t| {
        if t.rank() == 0 {
            let r = t.reshape(1).map_err(op_err!("flatten", &[("input", t)]))?;
            return wrap(s, ml, r);
        }
        let start = super::convert::opt_int(s, 0, "flatten")?.unwrap_or(0);
        let end = super::convert::opt_int(s, 1, "flatten")?.unwrap_or(-1);
        let (a, b) = (dim_at(start, t.rank(), "flatten")?, dim_at(end, t.rank(), "flatten")?);
        let r = t.flatten(a, b).map_err(op_err!("flatten", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "chunk", 2, |s, ml, t| {
        let n = arg_usize(s, 0, "chunk")?.max(1);
        let d = dim_at(super::convert::opt_int(s, 1, "chunk")?.unwrap_or(0), t.rank(), "chunk")?;
        let size = t.dims()[d];
        let step = size.div_ceil(n).max(1);
        let sizes: Vec<usize> = (0..size).step_by(step).map(|o| step.min(size - o)).collect();
        let parts = split_sizes(t, &sizes, d, "chunk")?;
        wrap_all(s, ml, parts)
    })?;
    method(context, ml, "split", 2, |s, ml, t| {
        let d = dim_at(super::convert::opt_int(s, 1, "split")?.unwrap_or(0), t.rank(), "split")?;
        let size = t.dims()[d];
        let arg = s.arg(0);
        let sizes: Vec<usize> = if is_array(s, &arg)? {
            ints_of(s, &arg, "split")?
                .into_iter()
                .map(|v| v.max(0) as usize)
                .collect()
        } else {
            let step = arg_usize(s, 0, "split")?.max(1);
            (0..size).step_by(step).map(|o| step.min(size - o)).collect()
        };
        if sizes.iter().sum::<usize>() != size {
            return Err(Fail::Range(format!("split: sizes {sizes:?} do not add up to {size}")));
        }
        let parts = split_sizes(t, &sizes, d, "split")?;
        wrap_all(s, ml, parts)
    })?;
    method(context, ml, "flip", 1, |s, ml, t| {
        let dims: Vec<usize> = dims_or_all(s, 0, "flip")?
            .into_iter()
            .map(|d| dim_at(d, t.rank(), "flip"))
            .collect::<Res<_>>()?;
        let r = t.flip(&dims).map_err(op_err!("flip", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "roll", 2, |s, ml, t| {
        let shifts_v = s.arg(0);
        let shifts = ints_of(s, &shifts_v, "roll")?;
        let dims_v = s.arg(1);
        let e = op_err!("roll", &[("input", t)]);
        let r = if is_nullish(&dims_v) {
            let flat = t.flatten_all().map_err(&e)?;
            let shift = shifts.first().copied().unwrap_or(0);
            flat.roll(shift as i32, 0)
                .and_then(|x| x.reshape(t.dims()))
                .map_err(&e)?
        } else {
            let dims = ints_of(s, &dims_v, "roll")?;
            if dims.len() != shifts.len() {
                return Err(Fail::Range("roll: shifts and dims must be as many".to_string()));
            }
            let mut r = t.clone();
            for (&sh, &d) in shifts.iter().zip(&dims) {
                r = r.roll(sh as i32, dim_at(d, t.rank(), "roll")?).map_err(&e)?;
            }
            r
        };
        wrap(s, ml, r)
    })?;

    // ---- indexing ----
    method(context, ml, "narrow", 3, |s, ml, t| {
        let d = dim_at(arg_int(s, 0, "narrow")?, t.rank(), "narrow")?;
        let mut start = arg_int(s, 1, "narrow")?;
        if start < 0 {
            start += t.dims()[d] as i64;
        }
        let length = arg_usize(s, 2, "narrow")?;
        let r = t
            .narrow(d, start.max(0) as usize, length)
            .map_err(op_err!("narrow", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "select", 2, |s, ml, t| {
        let d = dim_at(arg_int(s, 0, "select")?, t.rank(), "select")?;
        let size = t.dims()[d] as i64;
        let mut i = arg_int(s, 1, "select")?;
        if i < 0 {
            i += size;
        }
        if i < 0 || i >= size {
            return Err(Fail::Range(format!(
                "select: index {} is out of range for dim {d} of size {size}",
                arg_int(s, 1, "select")?
            )));
        }
        let r = t
            .narrow(d, i as usize, 1)
            .and_then(|x| x.squeeze(d))
            .map_err(op_err!("select", &[("input", t)]))?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "slice", 4, |s, ml, t| {
        let d = dim_at(arg_int(s, 0, "slice")?, t.rank(), "slice")?;
        let start = super::convert::opt_int(s, 1, "slice")?;
        let end = super::convert::opt_int(s, 2, "slice")?;
        let step = super::convert::opt_int(s, 3, "slice")?.unwrap_or(1);
        if step <= 0 {
            return Err(Fail::Range(format!("slice: step must be positive, not {step}")));
        }
        let (a, b) = slice_bounds(start, end, t.dims()[d]);
        let e = op_err!("slice", &[("input", t)]);
        let r = if step == 1 {
            t.narrow(d, a, b - a).map_err(&e)?
        } else {
            let mut out = t.dims().to_vec();
            out[d] = (b - a).div_ceil(step as usize);
            reserve_dims(s, "slice", &out, t.dtype())?;
            let idx: Vec<u32> = (a..b).step_by(step as usize).map(|i| i as u32).collect();
            let n = idx.len();
            let idx = Tensor::from_vec(idx, n, &t.device()).map_err(&e)?;
            t.index_select(&idx, d).map_err(&e)?
        };
        wrap(s, ml, r)
    })?;
    method(context, ml, "index_select", 2, |s, ml, t| {
        let d = dim_at(arg_int(s, 0, "index_select")?, t.rank(), "index_select")?;
        let idx = arg_tensor(s, 1, "index_select")?;
        let mut out = t.dims().to_vec();
        out[d] = idx.elem_count();
        reserve_dims(s, "index_select", &out, t.dtype())?;
        let r = index_select(t, d, &idx)?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "gather", 2, |s, ml, t| {
        let d = dim_at(arg_int(s, 0, "gather")?, t.rank(), "gather")?;
        let idx = arg_tensor(s, 1, "gather")?;
        reserve_dims(s, "gather", idx.dims(), t.dtype())?;
        let r = gather(t, d, &idx)?;
        wrap(s, ml, r)
    })?;
    for (name, add) in [("scatter", false), ("scatter_add", true)] {
        method(context, ml, name, 3, move |s, ml, t| {
            let d = dim_at(arg_int(s, 0, name)?, t.rank(), name)?;
            let idx = index_tensor(&arg_tensor(s, 1, name)?, name)?;
            let src = arg_operand(s, 2, name)?;
            let r = scatter(t, d, &idx, &src, add, name)?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "masked_fill", 2, |s, ml, t| {
        let mask = arg_tensor(s, 0, "masked_fill")?;
        if broadcast_shape(mask.dims(), t.dims()).as_deref() != Some(t.dims()) {
            return Err(Fail::Ml(crate::Error::op(
                "masked_fill",
                &[("input", t), ("mask", &mask)],
                "the mask must broadcast to the input's shape",
            )));
        }
        let value = arg_operand(s, 1, "masked_fill")?;
        let value = match value {
            Operand::Tensor(v) => Operand::Scalar(item(&v)?),
            v => v,
        };
        let r = where_(&mask, &value, &Operand::Tensor(t.clone()))?;
        let r = cast(&r, t.dtype(), "masked_fill")?;
        wrap(s, ml, r)
    })?;
    for (name, upper) in [("tril", false), ("triu", true)] {
        method(context, ml, name, 1, move |s, ml, t| {
            let diagonal = super::convert::opt_int(s, 0, name)?.unwrap_or(0);
            let r = ops::triangle(t, diagonal, upper)?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "where", 2, |s, ml, t| {
        let cond = arg_tensor(s, 0, "where")?;
        let other = arg_operand(s, 1, "where")?;
        reserve_binary(s, "where", t, &other)?;
        let r = where_(&cond, &Operand::Tensor(t.clone()), &other)?;
        wrap(s, ml, r)
    })?;

    // ---- math ----
    for op in [
        Bin::Add,
        Bin::Sub,
        Bin::Mul,
        Bin::Div,
        Bin::Pow,
        Bin::Maximum,
        Bin::Minimum,
        Bin::Eq,
        Bin::Ne,
        Bin::Gt,
        Bin::Ge,
        Bin::Lt,
        Bin::Le,
    ] {
        method(context, ml, op.name(), 1, move |s, ml, t| {
            let other = arg_operand(s, 0, op.name())?;
            reserve_binary(s, op.name(), t, &other)?;
            let r = binary(t, &other, op)?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "matmul", 1, |s, ml, t| {
        let other = arg_tensor(s, 0, "matmul")?;
        reserve_matmul(s, t, &other)?;
        let r = matmul(t, &other)?;
        wrap(s, ml, r)
    })?;
    unary(context, ml, "exp", Tensor::exp, true)?;
    unary(context, ml, "log", Tensor::log, true)?;
    unary(context, ml, "sqrt", Tensor::sqrt, true)?;
    unary(context, ml, "rsqrt", |x| x.sqrt()?.recip(), true)?;
    unary(context, ml, "sin", Tensor::sin, true)?;
    unary(context, ml, "cos", Tensor::cos, true)?;
    unary(context, ml, "tanh", Tensor::tanh, true)?;
    unary(context, ml, "sigmoid", tensor::nn::sigmoid, true)?;
    unary(context, ml, "erf", Tensor::erf, true)?;
    unary(context, ml, "reciprocal", Tensor::recip, true)?;
    unary(context, ml, "abs", Tensor::abs, false)?;
    unary(context, ml, "neg", Tensor::neg, false)?;
    unary(context, ml, "square", Tensor::sqr, false)?;
    unary(context, ml, "sign", Tensor::sign, false)?;
    unary(context, ml, "floor", Tensor::floor, false)?;
    unary(context, ml, "ceil", Tensor::ceil, false)?;
    unary(context, ml, "relu", Tensor::relu, false)?;
    method(context, ml, "round", 0, |s, ml, t| {
        let r = ops::round_half_even(t)?;
        wrap(s, ml, r)
    })?;
    method(context, ml, "clamp", 2, |s, ml, t| {
        let (lo, hi) = clamp_bounds(s)?;
        let r = clamp(t, lo, hi)?;
        wrap(s, ml, r)
    })?;
    for (name, mean) in [("sum", false), ("mean", true)] {
        method(context, ml, name, 2, move |s, ml, t| {
            let dims_v = s.arg(0);
            let (dims, keepdim) = match options_of(s, &dims_v)? {
                Some(o) => {
                    let d = super::convert::get(s, Some(&o), "dim")?;
                    (
                        reduce_dims(s, &d, t.rank(), name)?,
                        get_bool(s, Some(&o), "keepdim", false)?,
                    )
                }
                None => (reduce_dims(s, &dims_v, t.rank(), name)?, keepdim_at(s, 1)?),
            };
            let r = reduce(t, dims, keepdim, mean, name)?;
            wrap(s, ml, r)
        })?;
    }
    for (name, std) in [("var", false), ("std", true)] {
        method(context, ml, name, 3, move |s, ml, t| {
            let dims_v = s.arg(0);
            let mut dims_value = dims_v.clone();
            let mut correction = 1.0;
            let mut keepdim = false;
            let mut opts = options_of(s, &dims_v)?;
            if opts.is_some() {
                dims_value = super::convert::get(s, opts.as_ref(), "dim")?;
            } else {
                let second = s.arg(1);
                match &second {
                    Value::Bool(unbiased) => {
                        correction = if *unbiased { 1.0 } else { 0.0 };
                        keepdim = bool_of(&s.arg(2), false);
                    }
                    _ => opts = options_of(s, &second)?,
                }
            }
            if let Some(o) = opts.as_ref() {
                if let Some(c) = get_num(s, Some(o), "correction")? {
                    correction = c;
                }
                let unbiased = super::convert::get(s, Some(o), "unbiased")?;
                if let Value::Bool(u) = unbiased {
                    correction = if u { 1.0 } else { 0.0 };
                }
                keepdim = get_bool(s, Some(o), "keepdim", keepdim)?;
            }
            let dims = reduce_dims(s, &dims_value, t.rank(), name)?;
            let r = variance(t, dims, correction, keepdim, std, name)?;
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "norm", 3, |s, ml, t| {
        let p_v = s.arg(0);
        let p = match &p_v {
            Value::String(text) if text.to_utf8_lossy() == "fro" => 2.0,
            Value::String(text) => return Err(Fail::Type(format!("norm: unknown p '{}'", text.to_utf8_lossy()))),
            other => num_of(other, "norm p")?.unwrap_or(2.0),
        };
        let dims_v = s.arg(1);
        let dims = reduce_dims(s, &dims_v, t.rank(), "norm")?;
        let keepdim = keepdim_at(s, 2)?;
        let r = norm(t, p, dims, keepdim)?;
        wrap(s, ml, r)
    })?;
    for (name, max) in [("max", true), ("min", false)] {
        method(context, ml, name, 2, move |s, ml, t| {
            let d = s.arg(0);
            if let Value::Object(_) = &d {
                if let Some(other) = super::convert::tensor_of(s, &d, name)? {
                    let op = if max { Bin::Maximum } else { Bin::Minimum };
                    let r = binary(t, &Operand::Tensor(other), op)?;
                    return wrap(s, ml, r);
                }
            }
            if is_nullish(&d) {
                let e = op_err!(name, &[("input", t)]);
                let flat = t.flatten_all().map_err(&e)?;
                let r = if max { flat.max(0) } else { flat.min(0) }.map_err(&e)?;
                return wrap(s, ml, r);
            }
            let dim = dim_at(int_of(num_of(&d, name)?.unwrap_or(0.0), name)?, t.rank(), name)?;
            let keepdim = keepdim_at(s, 1)?;
            let (v, i) = extreme_dim(t, dim, keepdim, max)?;
            wrap_pair(s, ml, v, i)
        })?;
    }
    for (name, max) in [("argmax", true), ("argmin", false)] {
        method(context, ml, name, 2, move |s, ml, t| {
            let d = s.arg(0);
            let e = op_err!(name, &[("input", t)]);
            let r = if is_nullish(&d) {
                let flat = t.flatten_all().map_err(&e)?;
                let r = if max { flat.argmax(0) } else { flat.argmin(0) }.map_err(&e)?;
                r.to_dtype(DType::I64).map_err(&e)?
            } else {
                let dim = dim_at(int_of(num_of(&d, name)?.unwrap_or(0.0), name)?, t.rank(), name)?;
                extreme_dim(t, dim, keepdim_at(s, 1)?, max)?.1
            };
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "cumsum", 1, |s, ml, t| {
        let d = arg_int(s, 0, "cumsum")?;
        let r = ops::cumsum(t, d as isize)?;
        wrap(s, ml, r)
    })?;
    for (name, log) in [("softmax", false), ("log_softmax", true)] {
        method(context, ml, name, 1, move |s, ml, t| {
            let d = arg_int(s, 0, name)?;
            let x = float_of(t, name)?;
            let r = if log {
                ops::log_softmax(&x, d as isize)?
            } else {
                ops::softmax(&x, d as isize)?
            };
            wrap(s, ml, r)
        })?;
    }
    method(context, ml, "topk", 4, |s, ml, t| {
        let k = arg_usize(s, 0, "topk")?;
        let dim = super::convert::opt_int(s, 1, "topk")?.unwrap_or(-1);
        let largest = bool_of(&s.arg(2), true);
        let sorted = bool_of(&s.arg(3), true);
        let (v, i) = ops::topk(t, k, dim as isize, largest, sorted)?;
        wrap_pair(s, ml, v, i)
    })?;
    method(context, ml, "sort", 2, |s, ml, t| {
        let first = s.arg(0);
        let (dim, descending) = match options_of(s, &first)? {
            Some(o) => (
                get_num(s, Some(&o), "dim")?.map_or(Ok(-1), |d| int_of(d, "sort"))?,
                get_bool(s, Some(&o), "descending", false)?,
            ),
            None => (
                super::convert::opt_int(s, 0, "sort")?.unwrap_or(-1),
                bool_of(&s.arg(1), false),
            ),
        };
        let (v, i) = ops::sort(t, dim as isize, descending)?;
        wrap_pair(s, ml, v, i)
    })?;
    method(context, ml, "argsort", 2, |s, ml, t| {
        let dim = super::convert::opt_int(s, 0, "argsort")?.unwrap_or(-1);
        let descending = bool_of(&s.arg(1), false);
        let (_, i) = ops::sort(t, dim as isize, descending)?;
        wrap(s, ml, i)
    })?;
    method(context, ml, "multinomial", 3, |s, ml, t| {
        let n = arg_usize(s, 0, "multinomial")?;
        let rows = if t.rank() == 2 { t.dims()[0] } else { 1 };
        reserve_elems(s, "multinomial", &[rows, n], 8)?;
        let second = s.arg(1);
        let (replacement, opts) = match options_of(s, &second)? {
            Some(o) => (get_bool(s, Some(&o), "replacement", false)?, Some(o)),
            None => (bool_of(&second, false), super::convert::opts_at(s, 2)?),
        };
        let seed = get_num(s, opts.as_ref(), "seed")?;
        let r = match seed {
            Some(seed) => ops::multinomial(t, n, replacement, &mut ops::Sampler::new(seed as u64))?,
            None => ops::multinomial(t, n, replacement, &mut ml.rng.borrow_mut())?,
        };
        wrap(s, ml, r)
    })?;
    Ok(())
}

/// Splits `t` along `d` into parts of `sizes`.
fn split_sizes(t: &Tensor, sizes: &[usize], d: usize, name: &str) -> Res<Vec<Tensor>> {
    let e = op_err!(name, &[("input", t)]);
    let mut out = Vec::with_capacity(sizes.len());
    let mut offset = 0;
    for &n in sizes {
        out.push(t.narrow(d, offset, n).map_err(&e)?);
        offset += n;
    }
    Ok(out)
}

/// `index_select` along `d` by a 1-d (or 0-d) index tensor.
pub(crate) fn index_select(t: &Tensor, d: usize, idx: &Tensor) -> Res<Tensor> {
    const OP: &str = "index_select";
    let idx = index_tensor(idx, OP)?;
    let e = op_err!(OP, &[("input", t), ("index", &idx)]);
    let flat = if idx.rank() == 1 {
        idx.clone()
    } else {
        idx.flatten_all().map_err(&e)?
    };
    t.contiguous().and_then(|c| c.index_select(&flat, d)).map_err(e)
}

/// `gather` along `d`: the index may be smaller than the input in the other dims, as PyTorch allows.
pub(crate) fn gather(t: &Tensor, d: usize, idx: &Tensor) -> Res<Tensor> {
    const OP: &str = "gather";
    let idx = index_tensor(idx, OP)?;
    let e = op_err!(OP, &[("input", t), ("index", &idx)]);
    if idx.rank() != t.rank() {
        return Err(Fail::Ml(crate::Error::op(
            OP,
            &[("input", t), ("index", &idx)],
            "the index must have the input's rank",
        )));
    }
    let mut x = t.clone();
    for k in 0..t.rank() {
        if k != d && idx.dims()[k] < t.dims()[k] {
            x = x.narrow(k, 0, idx.dims()[k]).map_err(&e)?;
        }
    }
    x.contiguous().and_then(|c| c.gather(&idx.contiguous()?, d)).map_err(e)
}

/// `scatter`/`scatter_add` along `d`, out of place; `src` may be larger than the index, or a number.
fn scatter(t: &Tensor, d: usize, idx: &Tensor, src: &Operand, add: bool, name: &str) -> Res<Tensor> {
    let e = op_err!(name, &[("input", t), ("index", idx)]);
    let src = match src {
        Operand::Scalar(v) => Tensor::full(*v, idx.dims(), &t.device())
            .and_then(|x| x.to_dtype(t.dtype()))
            .map_err(&e)?,
        Operand::Tensor(s) => {
            let mut s = cast(s, t.dtype(), name)?;
            for k in 0..s.rank().min(idx.rank()) {
                if idx.dims()[k] < s.dims()[k] {
                    s = s.narrow(k, 0, idx.dims()[k]).map_err(&e)?;
                }
            }
            s.contiguous().map_err(&e)?
        }
    };
    let base = t.contiguous().map_err(&e)?;
    let idx = idx.contiguous().map_err(&e)?;
    if add {
        base.scatter_add(&idx, &src, d).map_err(e)
    } else {
        base.scatter(&idx, &src, d).map_err(e)
    }
}

/// `clamp(min, max)`'s bounds: numbers, `null` for none, or `{min, max}`.
fn clamp_bounds(s: &mut Scope<'_>) -> Res<(Option<f64>, Option<f64>)> {
    let first = s.arg(0);
    if let Some(o) = options_of(s, &first)? {
        return Ok((get_num(s, Some(&o), "min")?, get_num(s, Some(&o), "max")?));
    }
    Ok((num_of(&first, "clamp min")?, num_of(&s.arg(1), "clamp max")?))
}

pub(crate) fn clamp(t: &Tensor, lo: Option<f64>, hi: Option<f64>) -> Res<Tensor> {
    let mut r = t.clone();
    if let Some(lo) = lo {
        r = binary(&r, &Operand::Scalar(lo), Bin::Maximum)?;
    }
    if let Some(hi) = hi {
        r = binary(&r, &Operand::Scalar(hi), Bin::Minimum)?;
    }
    Ok(r)
}

/// The `p`-norm over `dims` (all when `None`): 2, 1, any other `p`, `inf` and `-inf`.
pub(crate) fn norm(t: &Tensor, p: f64, dims: Option<Vec<usize>>, keepdim: bool) -> Res<Tensor> {
    const OP: &str = "norm";
    let e = op_err!(OP, &[("input", t)]);
    let x = float_of(t, OP)?;
    let a = x.abs().map_err(&e)?;
    if p.is_infinite() {
        let dims = dims.unwrap_or_else(|| (0..x.rank()).collect());
        let mut r = a;
        for &d in dims.iter().rev() {
            r = if p > 0.0 { r.max_keepdim(d) } else { r.min_keepdim(d) }.map_err(&e)?;
            if !keepdim {
                r = r.squeeze(d).map_err(&e)?;
            }
        }
        return Ok(r);
    }
    let powered = if p == 2.0 {
        a.sqr()
    } else if p == 1.0 {
        Ok(a)
    } else {
        a.powf(p)
    }
    .map_err(&e)?;
    let summed = reduce(&powered, dims, keepdim, false, OP)?;
    if p == 2.0 {
        summed.sqrt().map_err(e)
    } else if p == 1.0 {
        Ok(summed)
    } else {
        summed.powf(1.0 / p).map_err(e)
    }
}
