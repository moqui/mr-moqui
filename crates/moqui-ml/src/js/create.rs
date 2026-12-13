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

//! Making tensors, `torch.*`'s functions on `ec.ml` (plans/archive/Machine-Learning.md §2.1.2): `tensor` from a typed
//! array (one copy) or nested arrays, `zeros`, `ones`, `full`, `arange`, `linspace`, `randn` and `rand` (seeded),
//! `eye`, the
//! `_like` forms, `cat`, `stack`, `where`, `einsum`, `hann_window`; `manual_seed`, `devices()` and the dtype names.

use std::rc::Rc;

use crate::tensor::{DType, Device, Tensor};
use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_num, arg_string, arg_tensor, arg_usize, array_items, dim_at, dtype_device, get, get_bool, get_num, ints_of,
    is_array, json_to_js, nested_to_tensor, num_of, operand_of, opt_int, sizes_from, tensor_of, trailing_opts,
    typed_to_tensor,
};
use super::tensor::{cast, promote, reserve, reserve_dims, reserve_elems, where_, wrap};
use super::{func, string, Fail, Ml, Res};
use crate::ops;

/// The tensors of an array argument.
pub(crate) fn tensor_list(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<Vec<Tensor>> {
    let Value::Object(o) = value else {
        return Err(Fail::Type(format!("{what}: expected an array of tensors")));
    };
    if !s.is_array_object(o)? {
        return Err(Fail::Type(format!("{what}: expected an array of tensors")));
    }
    let items = array_items(s, o)?;
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        match tensor_of(s, item, what)? {
            Some(t) => out.push(t),
            None => return Err(Fail::Type(format!("{what}: item {i} is not a Tensor"))),
        }
    }
    if out.is_empty() {
        return Err(Fail::Range(format!("{what}: no tensors given")));
    }
    Ok(out)
}

/// The tensors promoted to one dtype.
fn promoted(ts: Vec<Tensor>, what: &str) -> Res<Vec<Tensor>> {
    let dtype = ts.iter().skip(1).fold(ts[0].dtype(), |d, t| promote(d, t.dtype()));
    ts.iter().map(|t| cast(t, dtype, what)).collect()
}

fn filled(s: &mut Scope<'_>, ml: &Ml, value: f64, name: &str) -> Res<Value> {
    let dims = sizes_from(s, 0, name)?;
    let opts = trailing_opts(s)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let dtype = dtype.unwrap_or(DType::F32);
    reserve_dims(s, name, &dims, dtype)?;
    let t = full(value, &dims, dtype, &device, name)?;
    wrap(s, ml, t)
}

fn full(value: f64, dims: &[usize], dtype: DType, device: &Device, name: &str) -> Res<Tensor> {
    let made = if value == 0.0 {
        Tensor::zeros(dims, dtype, device)
    } else if value == 1.0 {
        Tensor::ones(dims, dtype, device)
    } else if device.is_metal() || !device.supports_dtype(DType::F64) || !value.is_finite() {
        // made at f64 on the engine's CPU and then moved: Metal and Vulkan have no f64, and a NaN or an
        // infinity converts to an integer dtype as candle's CPU converts it (NaN is 0, inf the largest)
        Tensor::full(value, dims, &device.host())
            .and_then(|t| t.to_dtype(dtype))
            .and_then(|t| t.to_device(device))
    } else {
        Tensor::full(value, dims, device).and_then(|t| t.to_dtype(dtype))
    };
    made.map_err(|e| Fail::Ml(crate::Error::op(name, &[], e)))
}

/// `torch.tensor(data, dtype=, device=)` and our `shape` option.
fn make_tensor(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let data = s.arg(0);
    let opts = super::convert::opts_at(s, 1)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let shape_v = get(s, opts.as_ref(), "shape")?;
    let shape = if super::convert::is_nullish(&shape_v) {
        None
    } else {
        Some(
            ints_of(s, &shape_v, "tensor shape")?
                .into_iter()
                .map(|d| usize::try_from(d).map_err(|_| Fail::Range(format!("tensor: invalid size {d}"))))
                .collect::<Res<Vec<usize>>>()?,
        )
    };
    let t = match &data {
        Value::Object(o) => {
            if let Some(t) = tensor_of(s, &data, "tensor")? {
                reserve_elems(s, "tensor", t.dims(), 16)?;
                let mut r = t.copy().map_err(op_err!("tensor", &[("data", &t)]))?;
                if let Some(d) = dtype {
                    r = cast(&r, d, "tensor")?;
                }
                if !device.same_device(&r.device()) {
                    r = r.to_device(&device).map_err(op_err!("tensor", &[("data", &t)]))?;
                }
                r
            } else if let Some(t) = {
                // the copy, and the dtype it may be converted to
                let elements = match s.typed_array_view(o)? {
                    Some(view) => view.length.unwrap_or(0),
                    None => s.array_buffer_len(o)?.unwrap_or(0),
                };
                reserve_elems(s, "tensor", &[elements], 16)?;
                typed_to_tensor(s, o, shape.clone(), dtype, &device)?
            } {
                return wrap(s, ml, t);
            } else if s.is_array_object(o)? {
                nested_to_tensor(s, &data, dtype, &device)?
            } else {
                return Err(Fail::Type(
                    "tensor: data must be a typed array, an ArrayBuffer, nested arrays, a number or a Tensor"
                        .to_string(),
                ));
            }
        }
        other => {
            let v = num_of(other, "tensor data")?.ok_or_else(|| Fail::Type("tensor: no data given".to_string()))?;
            let d = dtype.unwrap_or(if matches!(other, Value::Bool(_)) {
                DType::U8
            } else {
                DType::F32
            });
            Tensor::new(v, &device.host())
                .and_then(|t| t.to_dtype(d))
                .and_then(|t| t.to_device(&device))
                .map_err(|e| Fail::Ml(crate::Error::op("tensor", &[], e)))?
        }
    };
    let t = match shape {
        Some(dims) => t.reshape(dims).map_err(op_err!("tensor", &[("data", &t)]))?,
        None => t,
    };
    wrap(s, ml, t)
}

/// `torch.arange(end)`, `arange(start, end)`, `arange(start, end, step)`: int64 when every bound is a whole number,
/// float32 otherwise.
fn arange(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let mut nums = Vec::new();
    for i in 0..s.argc().min(3) {
        let v = s.arg(i);
        match v {
            Value::Int(_) | Value::Float(_) => nums.push(num_of(&v, "arange")?.unwrap_or(0.0)),
            _ => break,
        }
    }
    let (start, end, step) = match nums.as_slice() {
        [end] => (0.0, *end, 1.0),
        [start, end] => (*start, *end, 1.0),
        [start, end, step] => (*start, *end, *step),
        _ => return Err(Fail::Type("arange: give end, or start and end, and a step".to_string())),
    };
    if step == 0.0 {
        return Err(Fail::Range("arange: step must not be 0".to_string()));
    }
    let opts = trailing_opts(s)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let ints = nums.iter().all(|n| n.fract() == 0.0);
    let dtype = dtype.unwrap_or(if ints { DType::I64 } else { DType::F32 });
    let n = ((end - start) / step).ceil().max(0.0);
    if n > 1e15 {
        return Err(Fail::Range(format!("arange: {n} values are too many")));
    }
    let n = n as usize;
    reserve_elems(s, "arange", &[n], 8)?;
    let values: Vec<f64> = (0..n).map(|i| start + i as f64 * step).collect();
    let t = Tensor::from_vec(values, n, &device.host())
        .and_then(|t| t.to_dtype(dtype))
        .and_then(|t| t.to_device(&device))
        .map_err(|e| Fail::Ml(crate::Error::op("arange", &[], e)))?;
    wrap(s, ml, t)
}

fn linspace(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let start = arg_num(s, 0, "linspace")?;
    let end = arg_num(s, 1, "linspace")?;
    let steps = arg_usize(s, 2, "linspace")?;
    reserve_elems(s, "linspace", &[steps], 8)?;
    let opts = super::convert::opts_at(s, 3)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let values: Vec<f64> = (0..steps)
        .map(|i| {
            if steps == 1 {
                start
            } else {
                start + (end - start) * i as f64 / (steps - 1) as f64
            }
        })
        .collect();
    let t = Tensor::from_vec(values, steps, &device.host())
        .and_then(|t| t.to_dtype(dtype.unwrap_or(DType::F32)))
        .and_then(|t| t.to_device(&device))
        .map_err(|e| Fail::Ml(crate::Error::op("linspace", &[], e)))?;
    wrap(s, ml, t)
}

fn random(s: &mut Scope<'_>, ml: &Ml, normal: bool) -> Res<Value> {
    let name = if normal { "randn" } else { "rand" };
    let dims = sizes_from(s, 0, name)?;
    let opts = trailing_opts(s)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let dtype = dtype.unwrap_or(DType::F32);
    reserve_elems(s, name, &dims, 4 + dtype.size_in_bytes())?;
    let seed = get_num(s, opts.as_ref(), "seed")?;
    let mut own;
    let mut shared;
    let rng: &mut ops::Sampler = match seed {
        Some(seed) => {
            own = ops::Sampler::new(seed as u64);
            &mut own
        }
        None => {
            shared = ml.rng.borrow_mut();
            &mut shared
        }
    };
    let t = if normal {
        ops::randn(&dims, rng, dtype, &device)?
    } else {
        ops::rand(&dims, rng, dtype, &device)?
    };
    wrap(s, ml, t)
}

fn like(s: &mut Scope<'_>, ml: &Ml, value: Option<f64>, name: &str) -> Res<Value> {
    let t = arg_tensor(s, 0, name)?;
    let (value, opts_at) = match value {
        Some(v) => (v, 1),
        None => (arg_num(s, 1, name)?, 2),
    };
    let opts = super::convert::opts_at(s, opts_at)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let device = if opts.is_some() && get(s, opts.as_ref(), "device")?.to_boolean() {
        device
    } else {
        t.device().clone()
    };
    reserve_dims(s, name, t.dims(), dtype.unwrap_or(t.dtype()))?;
    let r = full(value, t.dims(), dtype.unwrap_or(t.dtype()), &device, name)?;
    wrap(s, ml, r)
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "tensor", 2, make_tensor)?;
    func(context, ml, target, "zeros", 1, |s, ml| filled(s, ml, 0.0, "zeros"))?;
    func(context, ml, target, "ones", 1, |s, ml| filled(s, ml, 1.0, "ones"))?;
    func(context, ml, target, "full", 3, |s, ml| {
        let size = s.arg(0);
        let dims: Vec<usize> = ints_of(s, &size, "full")?
            .into_iter()
            .map(|d| d.max(0) as usize)
            .collect();
        let value = arg_num(s, 1, "full")?;
        let opts = super::convert::opts_at(s, 2)?;
        let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
        reserve_dims(s, "full", &dims, dtype.unwrap_or(DType::F32))?;
        let t = full(value, &dims, dtype.unwrap_or(DType::F32), &device, "full")?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "zeros_like", 2, |s, ml| {
        like(s, ml, Some(0.0), "zeros_like")
    })?;
    func(context, ml, target, "ones_like", 2, |s, ml| {
        like(s, ml, Some(1.0), "ones_like")
    })?;
    func(context, ml, target, "full_like", 3, |s, ml| {
        like(s, ml, None, "full_like")
    })?;
    func(context, ml, target, "arange", 3, arange)?;
    func(context, ml, target, "linspace", 4, linspace)?;
    func(context, ml, target, "randn", 1, |s, ml| random(s, ml, true))?;
    func(context, ml, target, "rand", 1, |s, ml| random(s, ml, false))?;
    func(context, ml, target, "eye", 2, |s, ml| {
        let n = arg_usize(s, 0, "eye")?;
        let second = s.arg(1);
        let m = match num_of(&second, "eye").ok().flatten() {
            Some(m) => super::convert::usize_of(m, "eye")?,
            None => n,
        };
        let opts = trailing_opts(s)?;
        let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
        reserve_elems(s, "eye", &[n, m], 8)?;
        let mut v = vec![0f32; n * m];
        for i in 0..n.min(m) {
            v[i * m + i] = 1.0;
        }
        let t = Tensor::from_vec(v, (n, m), &device.host())
            .and_then(|t| t.to_dtype(dtype.unwrap_or(DType::F32)))
            .and_then(|t| t.to_device(&device))
            .map_err(|e| Fail::Ml(crate::Error::op("eye", &[], e)))?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "cat", 2, |s, ml| {
        let list = s.arg(0);
        let ts = promoted(tensor_list(s, &list, "cat")?, "cat")?;
        let d = dim_at(opt_int(s, 1, "cat")?.unwrap_or(0), ts[0].rank(), "cat")?;
        let named: Vec<(String, &Tensor)> = ts.iter().enumerate().map(|(i, t)| (format!("tensor{i}"), t)).collect();
        let operands: Vec<(&str, &Tensor)> = named.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        reserve(
            s,
            "cat",
            ts.iter()
                .map(super::tensor::bytes_of)
                .fold(0usize, usize::saturating_add),
        )?;
        let r = Tensor::cat(&ts, d).map_err(op_err!("cat", &operands))?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "stack", 2, |s, ml| {
        let list = s.arg(0);
        let ts = promoted(tensor_list(s, &list, "stack")?, "stack")?;
        let d = dim_at(opt_int(s, 1, "stack")?.unwrap_or(0), ts[0].rank() + 1, "stack")?;
        let named: Vec<(String, &Tensor)> = ts.iter().enumerate().map(|(i, t)| (format!("tensor{i}"), t)).collect();
        let operands: Vec<(&str, &Tensor)> = named.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        reserve(
            s,
            "stack",
            ts.iter()
                .map(super::tensor::bytes_of)
                .fold(0usize, usize::saturating_add),
        )?;
        let r = Tensor::stack(&ts, d).map_err(op_err!("stack", &operands))?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "where", 3, |s, ml| {
        let cond = arg_tensor(s, 0, "where")?;
        let x = s.arg(1);
        let y = s.arg(2);
        let (x, y) = (operand_of(s, &x, "where")?, operand_of(s, &y, "where")?);
        let r = where_(&cond, &x, &y)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "einsum", 2, |s, ml| {
        let eq = arg_string(s, 0, "einsum")?;
        let second = s.arg(1);
        let ts = if is_array(s, &second)? {
            tensor_list(s, &second, "einsum")?
        } else {
            (1..s.argc())
                .map(|i| arg_tensor(s, i, "einsum"))
                .collect::<Res<Vec<_>>>()?
        };
        let r = ops::einsum(&eq, &promoted(ts, "einsum")?)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "hann_window", 2, |s, ml| {
        let n = arg_usize(s, 0, "hann_window")?;
        let opts = super::convert::opts_at(s, 1)?;
        let periodic = get_bool(s, opts.as_ref(), "periodic", true)?;
        let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
        reserve_elems(s, "hann_window", &[n], 8)?;
        let w = crate::audio::hann_window(n, periodic);
        let t = Tensor::from_vec(w, n, &device.host())
            .and_then(|t| t.to_dtype(dtype.unwrap_or(DType::F32)))
            .and_then(|t| t.to_device(&device))
            .map_err(|e| Fail::Ml(crate::Error::op("hann_window", &[], e)))?;
        wrap(s, ml, t)
    })?;
    func(context, ml, target, "manual_seed", 1, |s, ml| {
        let seed = arg_num(s, 0, "manual_seed")?;
        *ml.rng.borrow_mut() = ops::Sampler::new(seed as u64);
        Ok(Value::Undefined)
    })?;
    func(context, ml, target, "devices", 0, |s, ml| {
        let report = super::device_report(&ml.env.device);
        json_to_js(s, &report)
    })?;
    for (name, dtype) in [
        ("float32", "float32"),
        ("float", "float32"),
        ("float16", "float16"),
        ("half", "float16"),
        ("bfloat16", "bfloat16"),
        ("float64", "float64"),
        ("double", "float64"),
        ("int64", "int64"),
        ("long", "int64"),
        ("int32", "int32"),
        ("int", "int32"),
        ("int16", "int16"),
        ("uint8", "uint8"),
        ("uint32", "uint32"),
        ("bool", "uint8"),
    ] {
        let value = string(dtype).map_err(|_| quickjs_oxide::engine::api::core::RuntimeError::Invariant("a dtype"))?;
        context.define_own_property(
            target,
            &super::key(name),
            &quickjs_oxide::engine::api::core::OrdinaryPropertyDescriptor::data(value, false, true, false),
        )?;
    }
    Ok(())
}
