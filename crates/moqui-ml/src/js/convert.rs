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

//! Arguments and data across the boundary (plans/Machine-Learning.md §2.1.2, rules 1 and 5): tensors, numbers, dims,
//! option objects, dtype and device names, and typed arrays in and out with one copy each way (`bytemuck` reads a
//! buffer's bytes as the elements without an intermediate copy, and a CPU tensor's storage is given to the new
//! `ArrayBuffer` as bytes).

use candle_core::{CpuStorage, Storage};
use quickjs_oxide::engine::api::core::{InitValue, JsBigInt, ObjectRef, PropertyKey, Scope, TypedArrayKind, Value};

use super::tensor::TensorBox;
use super::{key, Fail, Ml, Res};
use crate::tensor::{self, DType, Device, Tensor};

/// A binary operation's other side: a tensor or a number (a boolean is 0 or 1).
pub(crate) enum Operand {
    Tensor(Tensor),
    Scalar(f64),
}

/// The tensor a value holds, if it is a tensor.
pub(crate) fn tensor_of(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<Option<Tensor>> {
    let Value::Object(object) = value else {
        return Ok(None);
    };
    match s.host_data::<TensorBox>(object)? {
        Some(held) => held.tensor(what).map(Some),
        None => Ok(None),
    }
}

/// Argument `i` as a tensor.
pub(crate) fn arg_tensor(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Tensor> {
    match s.arg_host_data::<TensorBox>(i)? {
        Some(held) => held.tensor(what),
        None => Err(Fail::Type(format!("{what}: argument {} must be a Tensor", i + 1))),
    }
}

/// Argument `i` as a tensor, or `None` when it is `undefined` or `null`.
pub(crate) fn opt_tensor(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Option<Tensor>> {
    match s.arg(i) {
        Value::Undefined | Value::Null => Ok(None),
        _ => arg_tensor(s, i, what).map(Some),
    }
}

/// A value as a tensor or a number.
pub(crate) fn operand_of(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<Operand> {
    match value {
        Value::Int(n) => Ok(Operand::Scalar(f64::from(*n))),
        Value::Float(n) => Ok(Operand::Scalar(*n)),
        Value::Bool(b) => Ok(Operand::Scalar(if *b { 1.0 } else { 0.0 })),
        _ => match tensor_of(s, value, what)? {
            Some(t) => Ok(Operand::Tensor(t)),
            None => Err(Fail::Type(format!("{what}: expected a Tensor or a number"))),
        },
    }
}

pub(crate) fn arg_operand(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Operand> {
    let value = s.arg(i);
    operand_of(s, &value, what)
}

/// Whether a value is `undefined` or `null`.
pub(crate) fn is_nullish(value: &Value) -> bool {
    matches!(value, Value::Undefined | Value::Null)
}

/// A value as a number, `None` when `undefined` or `null`.
pub(crate) fn num_of(value: &Value, what: &str) -> Res<Option<f64>> {
    match value {
        Value::Undefined | Value::Null => Ok(None),
        Value::Int(n) => Ok(Some(f64::from(*n))),
        Value::Float(n) => Ok(Some(*n)),
        Value::Bool(b) => Ok(Some(if *b { 1.0 } else { 0.0 })),
        Value::BigInt(b) => Ok(Some(b.to_f64())),
        _ => Err(Fail::Type(format!("{what} must be a number"))),
    }
}

pub(crate) fn opt_num(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Option<f64>> {
    num_of(&s.arg(i), what)
}

pub(crate) fn arg_num(s: &mut Scope<'_>, i: usize, what: &str) -> Res<f64> {
    opt_num(s, i, what)?.ok_or_else(|| Fail::Type(format!("{what}: argument {} must be a number", i + 1)))
}

/// An integer, refusing a fraction.
pub(crate) fn int_of(n: f64, what: &str) -> Res<i64> {
    if n.fract() != 0.0 || !n.is_finite() {
        return Err(Fail::Type(format!("{what} must be an integer, not {n}")));
    }
    Ok(n as i64)
}

pub(crate) fn arg_int(s: &mut Scope<'_>, i: usize, what: &str) -> Res<i64> {
    int_of(arg_num(s, i, what)?, what)
}

pub(crate) fn opt_int(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Option<i64>> {
    opt_num(s, i, what)?.map(|n| int_of(n, what)).transpose()
}

/// A non-negative integer.
pub(crate) fn usize_of(n: f64, what: &str) -> Res<usize> {
    let v = int_of(n, what)?;
    usize::try_from(v).map_err(|_| Fail::Range(format!("{what} must not be negative, not {v}")))
}

pub(crate) fn arg_usize(s: &mut Scope<'_>, i: usize, what: &str) -> Res<usize> {
    usize_of(arg_num(s, i, what)?, what)
}

/// A boolean argument, `default` when `undefined` or `null`.
pub(crate) fn bool_of(value: &Value, default: bool) -> bool {
    match value {
        Value::Undefined | Value::Null => default,
        other => other.to_boolean(),
    }
}

/// The text of a string argument.
pub(crate) fn arg_string(s: &mut Scope<'_>, i: usize, what: &str) -> Res<String> {
    s.arg_text(i)
        .ok_or_else(|| Fail::Type(format!("{what}: argument {} must be a string", i + 1)))
}

/// Argument `i` when it is an options object: a plain object, not an array, a tensor or another host object.
pub(crate) fn opts_at(s: &mut Scope<'_>, i: usize) -> Res<Option<ObjectRef>> {
    let value = s.arg(i);
    options_of(s, &value)
}

pub(crate) fn options_of(s: &mut Scope<'_>, value: &Value) -> Res<Option<ObjectRef>> {
    let Value::Object(object) = value else {
        return Ok(None);
    };
    if s.is_array_object(object)? || s.as_callable(object)?.is_some() {
        return Ok(None);
    }
    if s.host_data::<TensorBox>(object)?.is_some() || s.typed_array_view(object)?.is_some() {
        return Ok(None);
    }
    Ok(Some(object.clone()))
}

/// The options object at the end of the arguments, if the last one is one.
pub(crate) fn trailing_opts(s: &mut Scope<'_>) -> Res<Option<ObjectRef>> {
    match s.argc() {
        0 => Ok(None),
        n => opts_at(s, n - 1),
    }
}

/// `options[name]`, `undefined` without options.
pub(crate) fn get(s: &mut Scope<'_>, options: Option<&ObjectRef>, name: &str) -> Res<Value> {
    match options {
        Some(o) => Ok(s.get_property(o, &key(name))?),
        None => Ok(Value::Undefined),
    }
}

pub(crate) fn get_num(s: &mut Scope<'_>, options: Option<&ObjectRef>, name: &str) -> Res<Option<f64>> {
    let value = get(s, options, name)?;
    num_of(&value, name)
}

pub(crate) fn get_bool(s: &mut Scope<'_>, options: Option<&ObjectRef>, name: &str, default: bool) -> Res<bool> {
    Ok(bool_of(&get(s, options, name)?, default))
}

pub(crate) fn get_string(s: &mut Scope<'_>, options: Option<&ObjectRef>, name: &str) -> Res<Option<String>> {
    match get(s, options, name)? {
        Value::Undefined | Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.to_utf8_lossy())),
        _ => Err(Fail::Type(format!("option {name} must be a string"))),
    }
}

pub(crate) fn get_tensor(s: &mut Scope<'_>, options: Option<&ObjectRef>, name: &str) -> Res<Option<Tensor>> {
    let value = get(s, options, name)?;
    if is_nullish(&value) {
        return Ok(None);
    }
    match tensor_of(s, &value, name)? {
        Some(t) => Ok(Some(t)),
        None => Err(Fail::Type(format!("option {name} must be a Tensor"))),
    }
}

/// The elements of an array value.
pub(crate) fn array_items(s: &mut Scope<'_>, object: &ObjectRef) -> Res<Vec<Value>> {
    if let Some(values) = s.dense_array_values(object)? {
        return Ok(values);
    }
    let length = s.get_property(object, &key("length"))?;
    let n = num_of(&length, "length")?.unwrap_or(0.0) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(s.get_property(object, &PropertyKey::index(i as u32))?);
    }
    Ok(out)
}

/// Whether a value is an array.
pub(crate) fn is_array(s: &mut Scope<'_>, value: &Value) -> Res<bool> {
    match value {
        Value::Object(o) => Ok(s.is_array_object(o)?),
        _ => Ok(false),
    }
}

/// A list of numbers: an array, a typed array, or one number.
pub(crate) fn numbers_of(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<Vec<f64>> {
    match value {
        Value::Object(o) if s.is_array_object(o)? => {
            let items = array_items(s, o)?;
            items
                .iter()
                .map(|v| num_of(v, what)?.ok_or_else(|| Fail::Type(format!("{what} must hold numbers"))))
                .collect()
        }
        Value::Object(o) => {
            if let Some(t) = typed_to_tensor(s, o, None, Some(DType::F64), &Device::Cpu)? {
                return t.to_vec1::<f64>().map_err(|e| Fail::Error(format!("{what}: {e}")));
            }
            if let Some(t) = tensor_of(s, value, what)? {
                return t
                    .flatten_all()
                    .and_then(|t| t.to_device(&Device::Cpu))
                    .and_then(|t| t.to_dtype(DType::F64))
                    .and_then(|t| t.to_vec1::<f64>())
                    .map_err(|e| Fail::Error(format!("{what}: {e}")));
            }
            Err(Fail::Type(format!("{what} must be a number or a list of numbers")))
        }
        other => Ok(vec![num_of(other, what)?.ok_or_else(|| {
            Fail::Type(format!("{what} must be a number or a list of numbers"))
        })?]),
    }
}

/// A list of integers (see [`numbers_of`]).
pub(crate) fn ints_of(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<Vec<i64>> {
    numbers_of(s, value, what)?
        .into_iter()
        .map(|n| int_of(n, what))
        .collect()
}

/// Dims given as one array or as numbers from argument `start` on (`x.view(2, 3)` and `x.view([2, 3])`); a trailing
/// options object ends them.
pub(crate) fn dims_from(s: &mut Scope<'_>, start: usize, what: &str) -> Res<Vec<i64>> {
    let first = s.arg(start);
    if is_array(s, &first)? || matches!(&first, Value::Object(o) if s.typed_array_view(o)?.is_some()) {
        return ints_of(s, &first, what);
    }
    let mut dims = Vec::new();
    for i in start..s.argc() {
        let value = s.arg(i);
        match value {
            Value::Int(_) | Value::Float(_) => dims.push(int_of(num_of(&value, what)?.unwrap_or(0.0), what)?),
            _ => break,
        }
    }
    Ok(dims)
}

/// Non-negative dims (see [`dims_from`]).
pub(crate) fn sizes_from(s: &mut Scope<'_>, start: usize, what: &str) -> Res<Vec<usize>> {
    dims_from(s, start, what)?
        .into_iter()
        .map(|d| usize::try_from(d).map_err(|_| Fail::Range(format!("{what}: a size must not be negative, not {d}"))))
        .collect()
}

/// `dim` (negative from the end) as an index for a tensor of `rank`.
pub(crate) fn dim_at(dim: i64, rank: usize, what: &str) -> Res<usize> {
    let span = rank.max(1) as i64;
    let d = if dim < 0 { dim + span } else { dim };
    if d < 0 || d >= span {
        return Err(Fail::Range(format!(
            "{what}: dim {dim} is out of range for a tensor of rank {rank}"
        )));
    }
    Ok(d as usize)
}

/// The dtype named by PyTorch's name (or candle's).
pub(crate) fn parse_dtype(name: &str) -> Res<DType> {
    Ok(match name {
        "float32" | "float" | "f32" => DType::F32,
        "float16" | "half" | "f16" => DType::F16,
        "bfloat16" | "bf16" => DType::BF16,
        "float64" | "double" | "f64" => DType::F64,
        "int64" | "long" | "i64" => DType::I64,
        "int32" | "int" | "i32" => DType::I32,
        "int16" | "short" | "i16" => DType::I16,
        "uint8" | "bool" | "u8" => DType::U8,
        "uint32" | "u32" => DType::U32,
        _ => {
            return Err(Fail::Type(format!(
            "unknown dtype '{name}': float32, float16, bfloat16, float64, int64, int32, int16, uint8, uint32 or bool"
        )))
        }
    })
}

/// PyTorch's name of a dtype (`bool` is `uint8` here).
pub(crate) fn dtype_name(dtype: DType) -> &'static str {
    match dtype {
        DType::F32 => "float32",
        DType::F16 => "float16",
        DType::BF16 => "bfloat16",
        DType::F64 => "float64",
        DType::I64 => "int64",
        DType::I32 => "int32",
        DType::I16 => "int16",
        DType::U8 => "uint8",
        DType::U32 => "uint32",
        other => other.as_str(),
    }
}

/// Whether `name` names a dtype rather than a device.
pub(crate) fn is_dtype_name(name: &str) -> bool {
    parse_dtype(name).is_ok()
}

/// The device named (`cpu`, `metal`, `cuda:1`, `auto`); the session's own when it is the same.
pub(crate) fn parse_device(ml: &Ml, name: &str) -> Res<Device> {
    let kind = crate::device::DeviceKind::parse(name)?;
    let device = crate::device::device(kind)?;
    if device.same_device(&ml.env.device) {
        return Ok(ml.env.device.clone());
    }
    Ok(device)
}

/// `{dtype, device}` of an options object: the dtype asked for (or `None`) and the device (the session's by default).
pub(crate) fn dtype_device(s: &mut Scope<'_>, ml: &Ml, options: Option<&ObjectRef>) -> Res<(Option<DType>, Device)> {
    let dtype = get_string(s, options, "dtype")?.map(|n| parse_dtype(&n)).transpose()?;
    let device = match get_string(s, options, "device")? {
        Some(name) => parse_device(ml, &name)?,
        None => ml.env.device.clone(),
    };
    Ok((dtype, device))
}

/// The dtype a typed array's elements are, and their size.
fn kind_dtype(kind: TypedArrayKind) -> Option<DType> {
    Some(match kind {
        TypedArrayKind::Float32 => DType::F32,
        TypedArrayKind::Float64 => DType::F64,
        TypedArrayKind::Int32 => DType::I32,
        TypedArrayKind::Int16 => DType::I16,
        TypedArrayKind::Uint8 | TypedArrayKind::Uint8Clamped => DType::U8,
        TypedArrayKind::Uint32 => DType::U32,
        TypedArrayKind::BigInt64 => DType::I64,
        _ => return None,
    })
}

/// A tensor of a typed array's elements (or an `ArrayBuffer`'s bytes as uint8), one copy: `shape` when given (its
/// product must be the element count), else 1-d; converted to `dtype` when one is asked for. `None` when the object is
/// neither.
pub(crate) fn typed_to_tensor(
    s: &mut Scope<'_>,
    object: &ObjectRef,
    shape: Option<Vec<usize>>,
    dtype: Option<DType>,
    device: &Device,
) -> Res<Option<Tensor>> {
    let (buffer, from, offset, length) = match s.typed_array_view(object)? {
        Some(view) => {
            let Some(from) = kind_dtype(view.kind) else {
                return Err(Fail::Type(format!(
                    "a {:?} array cannot be a tensor: use Float32Array, Float64Array, Int32Array, Int16Array, \
                     Uint8Array, Uint32Array or BigInt64Array",
                    view.kind
                )));
            };
            let Some(length) = view.length else {
                return Err(Fail::Type("the typed array's buffer is detached".to_string()));
            };
            (view.buffer, from, view.byte_offset, length)
        }
        None => match s.array_buffer_len(object)? {
            Some(n) => (object.clone(), DType::U8, 0, n),
            None => return Ok(None),
        },
    };
    let dims = match shape {
        Some(dims) => {
            let count: usize = dims.iter().product();
            if count != length {
                return Err(Fail::Range(format!(
                    "a shape of {dims:?} holds {count} values, but the array has {length}"
                )));
            }
            dims
        }
        None => vec![length],
    };
    let size = from.size_in_bytes();
    let made = s.with_array_buffer_bytes(&buffer, |bytes| {
        let end = offset + length * size;
        let Some(bytes) = bytes.get(offset..end) else {
            return Err(Fail::Range("the typed array is outside its buffer".to_string()));
        };
        let built = match from {
            DType::F32 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, f32>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            DType::F64 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, f64>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            DType::I32 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, i32>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            DType::I16 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, i16>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            DType::U32 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, u32>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            DType::I64 => Tensor::from_vec(
                bytemuck::pod_collect_to_vec::<u8, i64>(bytes),
                dims.as_slice(),
                &Device::Cpu,
            ),
            _ => Tensor::from_vec(bytes.to_vec(), dims.as_slice(), &Device::Cpu),
        };
        built.map_err(|e| Fail::Error(format!("tensor: {e}")))
    })??;
    let made = match dtype {
        Some(d) if d != from => made.to_dtype(d).map_err(|e| Fail::Error(format!("tensor: {e}")))?,
        _ => made,
    };
    let made = if device.is_cpu() {
        made
    } else {
        made.to_device(device)
            .map_err(|e| Fail::Error(format!("tensor: {e}")))?
    };
    Ok(Some(made))
}

/// The typed array kind a tensor's elements cross as (half precision crosses as float32).
fn dtype_kind(dtype: DType) -> (TypedArrayKind, DType) {
    match dtype {
        DType::F64 => (TypedArrayKind::Float64, DType::F64),
        DType::I64 => (TypedArrayKind::BigInt64, DType::I64),
        DType::I32 => (TypedArrayKind::Int32, DType::I32),
        DType::I16 => (TypedArrayKind::Int16, DType::I16),
        DType::U8 => (TypedArrayKind::Uint8, DType::U8),
        DType::U32 => (TypedArrayKind::Uint32, DType::U32),
        _ => (TypedArrayKind::Float32, DType::F32),
    }
}

/// A tensor's elements, row-major, as a typed array of their kind: one copy from a contiguous CPU tensor's storage
/// into the new buffer.
pub(crate) fn tensor_to_typed(s: &mut Scope<'_>, t: &Tensor) -> Res<Value> {
    let (kind, dtype) = dtype_kind(t.dtype());
    let fail = |e: tensor::Error| Fail::Ml(crate::Error::op("to_array", &[("input", t)], e));
    let mut cpu = t.clone();
    if cpu.dtype() != dtype {
        cpu = cpu.to_dtype(dtype).map_err(fail)?;
    }
    if !cpu.device().is_cpu() {
        cpu = cpu.to_device(&Device::Cpu).map_err(fail)?;
    }
    if !cpu.is_contiguous() {
        cpu = cpu.contiguous().map_err(fail)?;
    }
    let n = cpu.elem_count();
    let buffer = {
        // the candle escape: one copy from candle's CPU storage into the new buffer
        let Tensor::Candle(cpu) = &cpu;
        let (storage, layout) = cpu.storage_and_layout();
        let start = layout.start_offset();
        let Storage::Cpu(storage) = &*storage else {
            return Err(Fail::Error("to_array: the tensor is not on the CPU".to_string()));
        };
        let bytes: &[u8] = match storage {
            CpuStorage::F32(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::F64(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::I64(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::I32(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::I16(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::U32(v) => bytemuck::cast_slice(&v[start..start + n]),
            CpuStorage::U8(v) => &v[start..start + n],
            _ => {
                return Err(Fail::Error(format!(
                    "to_array: no typed array for {}",
                    t.dtype().as_str()
                )))
            }
        };
        s.new_array_buffer(bytes)?
    };
    Ok(Value::Object(s.new_typed_array(kind, &buffer, 0, Some(n))?))
}

/// Nested arrays of numbers or booleans as a tensor (`tensor([[1, 2], [3, 4]])`): float32 unless `dtype` says, bool
/// (uint8) when every value is a boolean.
pub(crate) fn nested_to_tensor(s: &mut Scope<'_>, value: &Value, dtype: Option<DType>, device: &Device) -> Res<Tensor> {
    let mut shape = Vec::new();
    let mut data = Vec::new();
    let mut all_bool = true;
    walk_nested(s, value, 0, &mut shape, &mut data, &mut all_bool)?;
    let dtype = dtype.unwrap_or(if all_bool && !data.is_empty() {
        DType::U8
    } else {
        DType::F32
    });
    Tensor::from_vec(data, shape.as_slice(), &Device::Cpu)
        .and_then(|t| t.to_dtype(dtype))
        .and_then(|t| t.to_device(device))
        .map_err(|e| Fail::Error(format!("tensor: {e}")))
}

fn walk_nested(
    s: &mut Scope<'_>,
    value: &Value,
    depth: usize,
    shape: &mut Vec<usize>,
    data: &mut Vec<f64>,
    all_bool: &mut bool,
) -> Res<()> {
    if depth > 32 {
        return Err(Fail::Range("tensor: arrays nest more than 32 deep".to_string()));
    }
    match value {
        Value::Object(o) if s.is_array_object(o)? => {
            let items = array_items(s, o)?;
            if shape.len() == depth {
                shape.push(items.len());
            } else if shape.get(depth) != Some(&items.len()) {
                return Err(Fail::Range(format!(
                    "tensor: the nested arrays are ragged: {} items where {} were at depth {depth}",
                    items.len(),
                    shape.get(depth).copied().unwrap_or(0)
                )));
            }
            for item in &items {
                walk_nested(s, item, depth + 1, shape, data, all_bool)?;
            }
            Ok(())
        }
        Value::Bool(b) => {
            check_leaf(shape, depth)?;
            data.push(if *b { 1.0 } else { 0.0 });
            Ok(())
        }
        other => {
            check_leaf(shape, depth)?;
            let n = num_of(other, "tensor data")?.ok_or_else(|| Fail::Type("tensor: data holds a null".to_string()))?;
            *all_bool = false;
            data.push(n);
            Ok(())
        }
    }
}

fn check_leaf(shape: &[usize], depth: usize) -> Res<()> {
    if shape.len() > depth {
        return Err(Fail::Range(
            "tensor: the nested arrays are ragged: a number where an array was".to_string(),
        ));
    }
    Ok(())
}

/// A tensor as nested arrays of numbers (a 0-d tensor as a number), as `tolist()` gives it.
pub(crate) fn tolist(s: &mut Scope<'_>, t: &Tensor) -> Res<Value> {
    let fail = |e: tensor::Error| Fail::Ml(crate::Error::op("tolist", &[("input", t)], e));
    let flat: Vec<f64> = t
        .flatten_all()
        .and_then(|f| f.to_device(&Device::Cpu))
        .and_then(|f| f.to_dtype(DType::F64))
        .and_then(|f| f.to_vec1())
        .map_err(fail)?;
    if t.rank() == 0 {
        return Ok(Value::number(flat.first().copied().unwrap_or(0.0)));
    }
    let init = nest(&flat, t.dims());
    match init {
        InitValue::Array(items) => Ok(Value::Object(s.new_array_from_inits(&items)?)),
        InitValue::Value(v) => Ok(v),
        _ => Ok(Value::Undefined),
    }
}

fn nest<'a>(flat: &[f64], dims: &[usize]) -> InitValue<'a> {
    match dims {
        [] => InitValue::Value(Value::number(flat.first().copied().unwrap_or(0.0))),
        [_] => InitValue::Array(flat.iter().map(|&v| InitValue::Value(Value::number(v))).collect()),
        [n, rest @ ..] => {
            let step: usize = rest.iter().product();
            InitValue::Array((0..*n).map(|i| nest(&flat[i * step..(i + 1) * step], rest)).collect())
        }
    }
}

/// An array of numbers.
pub(crate) fn number_array(s: &mut Scope<'_>, values: &[f64]) -> Res<Value> {
    let items: Vec<InitValue<'_>> = values.iter().map(|&v| InitValue::Value(Value::number(v))).collect();
    Ok(Value::Object(s.new_array_from_inits(&items)?))
}

/// An array of values.
pub(crate) fn value_array(s: &mut Scope<'_>, values: Vec<Value>) -> Res<Value> {
    Ok(Value::Object(s.new_array_from_values(values)?))
}

/// JSON as a JavaScript value (state dict metadata, the device report).
pub(crate) fn json_to_js(s: &mut Scope<'_>, value: &serde_json::Value) -> Res<Value> {
    Ok(match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) if i.unsigned_abs() > (1u64 << 53) => {
                Value::BigInt(JsBigInt::from_integral_f64(i as f64).unwrap_or_else(JsBigInt::zero))
            }
            _ => Value::number(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(text) => super::string(text)?,
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_js(s, item)?);
            }
            Value::Object(s.new_array_from_values(out)?)
        }
        serde_json::Value::Object(map) => {
            let object = s.new_object()?;
            for (k, v) in map {
                let v = json_to_js(s, v)?;
                s.set_property(&object, &key(k), v)?;
            }
            Value::Object(object)
        }
    })
}
