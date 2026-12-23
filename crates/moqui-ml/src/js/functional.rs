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

//! `ec.ml.F`, `torch.nn.functional`'s names (plans/archive/Machine-Learning.md §2.1.2): `linear`, the convolutions
//! (stride, padding as a number, a pair, `'same'` or `'valid'`, dilation, groups), the norms, `embedding`, the
//! activations,
//! `pad`, `interpolate`, the fused `scaled_dot_product_attention` (causal top left or bottom right, a mask, grouped
//! query heads), `rope` and `rope_cos_sin` (ours), `snake_beta` (ours: a vocoder's activation), `normalize` and
//! `dropout` (the identity at inference). Keyword
//! arguments may be given as a trailing options object, positional ones in PyTorch's order.

use std::rc::Rc;

use crate::tensor::{self, DType, Tensor};
use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_tensor, arg_usize, bool_of, dtype_device, get, get_bool, get_num, get_string, get_tensor, ints_of, is_nullish,
    num_of, numbers_of, opt_tensor, options_of, tensor_of, trailing_opts,
};
use super::tensor::{cast, float_of, index_select, matmul, norm, reserve_dims, reserve_elems, wrap, wrap_all};
use super::{func, Fail, Ml, Res};
use crate::ops;

/// A keyword argument: from the options object when there is one, else positional argument `i`.
fn kw(s: &mut Scope<'_>, opts: Option<&ObjectRef>, i: usize, name: &str) -> Res<Value> {
    if let Some(o) = opts {
        let v = get(s, Some(o), name)?;
        if !is_nullish(&v) {
            return Ok(v);
        }
    }
    let v = s.arg(i);
    if options_of(s, &v)?.is_some() {
        return Ok(Value::Undefined);
    }
    Ok(v)
}

fn kw_num(s: &mut Scope<'_>, opts: Option<&ObjectRef>, i: usize, name: &str, default: f64) -> Res<f64> {
    let v = kw(s, opts, i, name)?;
    Ok(num_of(&v, name)?.unwrap_or(default))
}

fn kw_tensor(s: &mut Scope<'_>, opts: Option<&ObjectRef>, i: usize, name: &str) -> Res<Option<Tensor>> {
    let v = kw(s, opts, i, name)?;
    if is_nullish(&v) {
        return Ok(None);
    }
    tensor_of(s, &v, name)?
        .map(Some)
        .ok_or_else(|| Fail::Type(format!("{name} must be a Tensor")))
}

/// `F.linear(x, weight, bias)`: `x @ weight.T + bias`.
pub(crate) fn linear(x: &Tensor, w: &Tensor, b: Option<&Tensor>) -> Res<Tensor> {
    let mut operands = vec![("input", x), ("weight", w)];
    if let Some(b) = b {
        operands.push(("bias", b));
    }
    let e = op_err!("linear", &operands);
    if let Some(mut y) = ops::linear::few_rows(x, &[&ops::Linear::dense(w.clone(), b.cloned())])? {
        return Ok(y.remove(0));
    }
    let wt = w.t().map_err(&e)?;
    let y = if x.rank() > 2 {
        let dims = x.dims().to_vec();
        let inner = dims[dims.len() - 1];
        let rows: usize = dims[..dims.len() - 1].iter().product();
        let y = x.reshape((rows, inner)).and_then(|x2| x2.matmul(&wt)).map_err(&e)?;
        let mut out = dims;
        let n = out.len();
        out[n - 1] = w.dims()[0];
        y.reshape(out).map_err(&e)?
    } else {
        matmul(x, &wt).map_err(|_| {
            Fail::Ml(crate::Error::op(
                "linear",
                &operands,
                "the input's last dim must be the weight's in features",
            ))
        })?
    };
    match b {
        Some(b) => y.broadcast_add(b).map_err(e),
        None => Ok(y),
    }
}

/// A convolution's padding along one dim: a number, `'valid'` or `'same'`, as `(left, right)`.
pub(crate) fn padding_of(
    value: &Value,
    n: usize,
    kernel: &[usize],
    dilation: &[usize],
    what: &str,
) -> Res<Vec<(usize, usize)>> {
    match value {
        Value::String(text) => {
            let text = text.to_utf8_lossy();
            match text.as_str() {
                "valid" => Ok(vec![(0, 0); n]),
                "same" => Ok((0..n)
                    .map(|i| {
                        let total = dilation[i] * (kernel[i] - 1);
                        (total / 2, total - total / 2)
                    })
                    .collect()),
                _ => Err(Fail::Type(format!("{what}: padding '{text}' is not 'same' or 'valid'"))),
            }
        }
        Value::Undefined | Value::Null => Ok(vec![(0, 0); n]),
        other => {
            let p = match other {
                Value::Object(_) => {
                    return Err(Fail::Type(format!(
                        "{what}: padding must be a number, a list or a mode"
                    )))
                }
                v => vec![num_of(v, what)?.unwrap_or(0.0) as usize; n],
            };
            Ok(p.into_iter().map(|p| (p, p)).collect())
        }
    }
}

/// A per-dim argument: a number or a list of one per spatial dim.
pub(crate) fn per_dim(s: &mut Scope<'_>, value: &Value, n: usize, default: usize, what: &str) -> Res<Vec<usize>> {
    if is_nullish(value) {
        return Ok(vec![default; n]);
    }
    let v: Vec<usize> = numbers_of(s, value, what)?
        .into_iter()
        .map(|x| x.max(0.0) as usize)
        .collect();
    match v.len() {
        1 => Ok(vec![v[0]; n]),
        k if k == n => Ok(v),
        k => Err(Fail::Range(format!("{what}: {k} values for {n} spatial dims"))),
    }
}

/// A convolution's settings.
pub(crate) struct ConvArgs {
    pub bias: Option<Tensor>,
    pub stride: Vec<usize>,
    pub padding: Vec<(usize, usize)>,
    pub dilation: Vec<usize>,
    pub groups: usize,
    pub output_padding: Vec<usize>,
}

/// The arguments of `conv1d`/`conv2d` (`transpose` false) or `conv_transpose1d`, positional in PyTorch's order or in
/// a trailing options object.
fn conv_args(s: &mut Scope<'_>, n: usize, kernel: &[usize], transpose: bool, what: &str) -> Res<ConvArgs> {
    let opts = trailing_opts(s)?;
    let o = opts.as_ref();
    let bias = kw_tensor(s, o, 2, "bias")?;
    let stride_v = kw(s, o, 3, "stride")?;
    let stride = per_dim(s, &stride_v, n, 1, what)?;
    let padding_v = kw(s, o, 4, "padding")?;
    // conv: (stride, padding, dilation, groups); conv_transpose: (stride, padding, output_padding, groups, dilation)
    let (dil_i, groups_i) = if transpose { (7, 6) } else { (5, 6) };
    let dilation_v = kw(s, o, dil_i, "dilation")?;
    let dilation = per_dim(s, &dilation_v, n, 1, what)?;
    let groups = kw_num(s, o, groups_i, "groups", 1.0)? as usize;
    let output_padding = if transpose {
        let v = kw(s, o, 5, "output_padding")?;
        per_dim(s, &v, n, 0, what)?
    } else {
        vec![0; n]
    };
    let padding = if let Value::Object(_) = &padding_v {
        per_dim(s, &padding_v, n, 0, what)?
            .into_iter()
            .map(|p| (p, p))
            .collect()
    } else {
        padding_of(&padding_v, n, kernel, &dilation, what)?
    };
    let groups = if !transpose && groups == 0 { 1 } else { groups.max(1) };
    Ok(ConvArgs {
        bias,
        stride,
        padding,
        dilation,
        groups,
        output_padding,
    })
}

/// `F.conv1d` and `F.conv2d` (`n` spatial dims) over a batched or unbatched input.
fn conv(s: &mut Scope<'_>, n: usize, name: &str) -> Res<Tensor> {
    let x = arg_tensor(s, 0, name)?;
    let w = arg_tensor(s, 1, name)?;
    let kernel: Vec<usize> = w.dims().iter().skip(2).copied().collect();
    if kernel.len() != n {
        return Err(Fail::Ml(crate::Error::op(
            name,
            &[("input", &x), ("weight", &w)],
            format!("the weight must have {} dims", n + 2),
        )));
    }
    let a = conv_args(s, n, &kernel, false, name)?;
    conv_apply(s, &x, &w, &a, n, name)
}

/// A convolution of `n` spatial dims with its arguments.
pub(crate) fn conv_apply(s: &mut Scope<'_>, x: &Tensor, w: &Tensor, a: &ConvArgs, n: usize, name: &str) -> Res<Tensor> {
    // the padded input and the output, at most the padded input's positions times the output channels
    let lead = x.rank().saturating_sub(n);
    let mut padded: Vec<usize> = x.dims()[..lead].to_vec();
    for (i, &d) in x.dims()[lead..].iter().enumerate() {
        let (l, r) = a.padding.get(i).copied().unwrap_or((0, 0));
        padded.push(d.saturating_add(l).saturating_add(r));
    }
    reserve_elems(s, name, &padded, 2 * x.dtype().size_in_bytes())?;
    let mut out = padded.clone();
    if lead > 0 {
        out[lead - 1] = w.dims().first().copied().unwrap_or(1);
    }
    reserve_dims(s, name, &out, x.dtype())?;
    let mut operands = vec![("input", x), ("weight", w)];
    if let Some(b) = &a.bias {
        operands.push(("bias", b));
    }
    let e = op_err!(name, &operands);
    let unbatched = x.rank() == n + 1;
    let mut xb = if unbatched {
        x.unsqueeze(0).map_err(&e)?
    } else {
        x.clone()
    };
    let symmetric = a.padding.iter().all(|(l, r)| l == r) && a.padding.iter().all(|(l, _)| *l == a.padding[0].0);
    let pad = if symmetric {
        a.padding[0].0
    } else {
        let mut pads = Vec::new();
        for &(l, r) in a.padding.iter().rev() {
            pads.push(l as i64);
            pads.push(r as i64);
        }
        xb = ops::pad(&xb, &pads, ops::PadKind::Constant(0.0))?;
        0
    };
    let w = cast(w, xb.dtype(), name)?;
    let mut y = if n == 1 {
        ops::conv1d(&xb, &w, pad, a.stride[0], a.dilation[0], a.groups)?
    } else {
        if a.stride[0] != a.stride[1] || a.dilation[0] != a.dilation[1] {
            return Err(Fail::Ml(crate::Error::op(
                name,
                &operands,
                "a stride or dilation that differs between height and width is not supported",
            )));
        }
        xb.conv2d(&w, pad, a.stride[0], a.dilation[0], a.groups).map_err(&e)?
    };
    if let Some(b) = &a.bias {
        let mut shape = vec![1usize; y.rank()];
        shape[1] = b.elem_count();
        y = y
            .broadcast_add(&cast(b, y.dtype(), name)?.reshape(shape).map_err(&e)?)
            .map_err(&e)?;
    }
    if unbatched {
        y = y.squeeze(0).map_err(&e)?;
    }
    Ok(y)
}

/// `F.conv_transpose1d(x, weight, bias, stride, padding, output_padding, groups, dilation)`.
fn conv_transpose1d(s: &mut Scope<'_>) -> Res<Tensor> {
    const OP: &str = "conv_transpose1d";
    let x = arg_tensor(s, 0, OP)?;
    let w = arg_tensor(s, 1, OP)?;
    let kernel: Vec<usize> = w.dims().iter().skip(2).copied().collect();
    let a = conv_args(s, 1, &kernel, true, OP)?;
    conv_transpose_apply(s, &x, &w, &a)
}

/// A 1-d transposed convolution with its arguments.
pub(crate) fn conv_transpose_apply(s: &mut Scope<'_>, x: &Tensor, w: &Tensor, a: &ConvArgs) -> Res<Tensor> {
    const OP: &str = "conv_transpose1d";
    // the output's length: (l - 1) * stride - 2 * padding + dilation * (k - 1) + output_padding + 1
    let l = x.dims().last().copied().unwrap_or(0);
    let k = w.dims().last().copied().unwrap_or(1);
    let length = l
        .saturating_sub(1)
        .saturating_mul(a.stride[0])
        .saturating_add(a.dilation[0].saturating_mul(k.saturating_sub(1)))
        .saturating_add(a.output_padding[0])
        .saturating_add(1);
    let batch = if x.rank() == 3 { x.dims()[0] } else { 1 };
    let channels = w.dims().get(1).copied().unwrap_or(1).saturating_mul(a.groups);
    reserve_dims(s, OP, &[batch, channels, length], x.dtype())?;
    let e = op_err!(OP, &[("input", x), ("weight", w)]);
    let unbatched = x.rank() == 2;
    let xb = if unbatched {
        x.unsqueeze(0).map_err(&e)?
    } else {
        x.clone()
    };
    let w = cast(w, xb.dtype(), OP)?;
    let mut y = xb
        .conv_transpose1d(
            &w,
            a.padding[0].0,
            a.output_padding[0],
            a.stride[0],
            a.dilation[0],
            a.groups,
        )
        .map_err(&e)?;
    if let Some(b) = &a.bias {
        y = y
            .broadcast_add(&cast(b, y.dtype(), OP)?.reshape((1, b.elem_count(), 1)).map_err(&e)?)
            .map_err(&e)?;
    }
    if unbatched {
        y = y.squeeze(0).map_err(&e)?;
    }
    Ok(y)
}

/// The number of trailing dims a `normalized_shape` names.
fn normalized_dims(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<usize> {
    if is_nullish(value) {
        return Ok(1);
    }
    Ok(ints_of(s, value, what)?.len().max(1))
}

/// Runs a last-dim norm over the trailing `k` dims by flattening them.
fn over_trailing(x: &Tensor, k: usize, f: impl Fn(&Tensor) -> Res<Tensor>, what: &str) -> Res<Tensor> {
    if k <= 1 {
        return f(x);
    }
    let e = op_err!(what, &[("input", x)]);
    let dims = x.dims().to_vec();
    let lead = dims.len().saturating_sub(k);
    let mut flat: Vec<usize> = dims[..lead].to_vec();
    flat.push(dims[lead..].iter().product());
    let y = f(&x.reshape(flat).map_err(&e)?)?;
    y.reshape(dims).map_err(e)
}

fn flatten_opt(t: Option<Tensor>, what: &str) -> Res<Option<Tensor>> {
    t.map(|t| t.flatten_all().map_err(op_err!(what, &[("weight", &t)])))
        .transpose()
}

/// `F.layer_norm(x, normalized_shape, weight, bias, eps)`.
pub(crate) fn layer_norm(x: &Tensor, k: usize, w: Option<&Tensor>, b: Option<&Tensor>, eps: f64) -> Res<Tensor> {
    let w = flatten_opt(w.cloned(), "layer_norm")?;
    let b = flatten_opt(b.cloned(), "layer_norm")?;
    over_trailing(
        x,
        k,
        |x| Ok(ops::layer_norm(x, w.as_ref(), b.as_ref(), eps)?),
        "layer_norm",
    )
}

/// `F.rms_norm(x, normalized_shape, weight, eps)`.
pub(crate) fn rms_norm(x: &Tensor, k: usize, w: Option<&Tensor>, eps: f64) -> Res<Tensor> {
    let w = flatten_opt(w.cloned(), "rms_norm")?;
    over_trailing(x, k, |x| Ok(ops::rms_norm(x, w.as_ref(), eps)?), "rms_norm")
}

/// `F.embedding(input, weight)`: rows of `weight` by index, in the input's shape.
pub(crate) fn embedding(ids: &Tensor, w: &Tensor) -> Res<Tensor> {
    let e = op_err!("embedding", &[("input", ids), ("weight", w)]);
    let rows = index_select(w, 0, ids)?;
    let mut dims = ids.dims().to_vec();
    dims.push(w.dims().get(1).copied().unwrap_or(1));
    rows.reshape(dims).map_err(e)
}

/// `F.gelu(x, approximate)`: exact (erf) unless `approximate` is `'tanh'`.
pub(crate) fn gelu(x: &Tensor, tanh: bool) -> Res<Tensor> {
    let x = float_of(x, "gelu")?;
    let r = if tanh { x.gelu() } else { x.gelu_erf() };
    r.map_err(op_err!("gelu", &[("input", &x)]))
}

fn act(
    context: &mut Context,
    ml: &Rc<Ml>,
    target: &ObjectRef,
    name: &'static str,
    f: impl Fn(&Tensor) -> tensor::Result<Tensor> + 'static,
) -> JsResult<()> {
    func(context, ml, target, name, 1, move |s, ml| {
        let x = float_of(&arg_tensor(s, 0, name)?, name)?;
        let r = f(&x).map_err(op_err!(name, &[("input", &x)]))?;
        wrap(s, ml, r)
    })
}

/// `F.scaled_dot_product_attention(q, k, v, attn_mask, dropout_p, is_causal, scale, enable_gqa)`.
fn sdpa(s: &mut Scope<'_>) -> Res<Tensor> {
    const OP: &str = "scaled_dot_product_attention";
    let q = arg_tensor(s, 0, OP)?;
    let k = arg_tensor(s, 1, OP)?;
    let v = arg_tensor(s, 2, OP)?;
    let opts = trailing_opts(s)?;
    let o = opts.as_ref();
    let mask = match get_tensor(s, o, "attn_mask")? {
        Some(m) => Some(m),
        None => {
            let a = s.arg(3);
            tensor_of(s, &a, OP)?
        }
    };
    let is_causal = get_bool(s, o, "is_causal", false)? || (opts.is_none() && bool_of(&s.arg(5), false));
    let causal = match get(s, o, "causal")? {
        Value::String(t) => match t.to_utf8_lossy().as_str() {
            "top_left" => ops::Causal::TopLeft,
            "bottom_right" => ops::Causal::BottomRight,
            other => {
                return Err(Fail::Type(format!(
                    "{OP}: causal '{other}' is not 'top_left' or 'bottom_right'"
                )))
            }
        },
        Value::Bool(true) => ops::Causal::TopLeft,
        v @ (Value::Int(_) | Value::Float(_)) => ops::Causal::Offset(num_of(&v, "causal")?.unwrap_or(0.0) as isize),
        _ if is_causal => ops::Causal::TopLeft,
        _ => ops::Causal::None,
    };
    let scale = match get_num(s, o, "scale")? {
        Some(sc) => Some(sc),
        None if opts.is_none() => num_of(&s.arg(6), "scale")?,
        None => None,
    };
    let options = ops::SdpaOptions {
        attn_mask: mask.as_ref(),
        causal,
        scale,
        half: get_bool(s, o, "half", false)?,
    };
    Ok(ops::scaled_dot_product_attention(&q, &k, &v, &options)?)
}

/// `F.rope(x, cos, sin, {style, layout})`: Hugging Face's full-width cos and sin are recognised by their width.
fn rope(s: &mut Scope<'_>) -> Res<Tensor> {
    let x = arg_tensor(s, 0, "rope")?;
    let cos = arg_tensor(s, 1, "rope")?;
    let sin = arg_tensor(s, 2, "rope")?;
    let opts = super::convert::opts_at(s, 3)?;
    let style = match get_string(s, opts.as_ref(), "style")? {
        Some(st) => ops::RopeStyle::parse(&st)?,
        None => ops::RopeStyle::Half,
    };
    let layout = match get_string(s, opts.as_ref(), "layout")? {
        Some(l) if l == "full" => ops::CosSinLayout::Full,
        Some(l) if l == "pairs" => ops::CosSinLayout::Pairs,
        Some(l) => return Err(Fail::Type(format!("rope: layout '{l}' is not 'pairs' or 'full'"))),
        None if cos.dims().last() == x.dims().last() => ops::CosSinLayout::Full,
        None => ops::CosSinLayout::Pairs,
    };
    let (cos, sin) = (cast(&cos, x.dtype(), "rope")?, cast(&sin, x.dtype(), "rope")?);
    Ok(ops::rope(&x, &cos, &sin, style, layout)?)
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "linear", 3, |s, ml| {
        let x = arg_tensor(s, 0, "linear")?;
        let w = arg_tensor(s, 1, "linear")?;
        let b = opt_tensor(s, 2, "linear")?;
        let r = linear(&x, &w, b.as_ref())?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "conv1d", 7, |s, ml| {
        let r = conv(s, 1, "conv1d")?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "conv2d", 7, |s, ml| {
        let r = conv(s, 2, "conv2d")?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "conv_transpose1d", 8, |s, ml| {
        let r = conv_transpose1d(s)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "layer_norm", 5, |s, ml| {
        let x = arg_tensor(s, 0, "layer_norm")?;
        let shape = s.arg(1);
        let k = normalized_dims(s, &shape, "layer_norm")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let w = kw_tensor(s, o, 2, "weight")?;
        let b = kw_tensor(s, o, 3, "bias")?;
        let eps = kw_num(s, o, 4, "eps", 1e-5)?;
        let r = layer_norm(&x, k, w.as_ref(), b.as_ref(), eps)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "rms_norm", 4, |s, ml| {
        let x = arg_tensor(s, 0, "rms_norm")?;
        let shape = s.arg(1);
        let k = normalized_dims(s, &shape, "rms_norm")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let w = kw_tensor(s, o, 2, "weight")?;
        let eps = kw_num(s, o, 3, "eps", f64::from(f32::EPSILON))?;
        let r = rms_norm(&x, k, w.as_ref(), eps)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "group_norm", 5, |s, ml| {
        let x = arg_tensor(s, 0, "group_norm")?;
        let groups = arg_usize(s, 1, "group_norm")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let w = kw_tensor(s, o, 2, "weight")?;
        let b = kw_tensor(s, o, 3, "bias")?;
        let eps = kw_num(s, o, 4, "eps", 1e-5)?;
        let r = ops::group_norm(&x, groups, w.as_ref(), b.as_ref(), eps)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "batch_norm", 8, |s, ml| {
        let x = arg_tensor(s, 0, "batch_norm")?;
        let mean = arg_tensor(s, 1, "batch_norm")?;
        let var = arg_tensor(s, 2, "batch_norm")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let w = kw_tensor(s, o, 3, "weight")?;
        let b = kw_tensor(s, o, 4, "bias")?;
        let eps = kw_num(s, o, 7, "eps", 1e-5)?;
        if bool_of(&kw(s, o, 5, "training")?, false) {
            return Err(Fail::Type(
                "batch_norm: training is not supported (inference only); use the running statistics".to_string(),
            ));
        }
        let r = ops::batch_norm(&x, &mean, &var, w.as_ref(), b.as_ref(), eps)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "embedding", 2, |s, ml| {
        let ids = arg_tensor(s, 0, "embedding")?;
        let w = arg_tensor(s, 1, "embedding")?;
        let mut out = ids.dims().to_vec();
        out.push(w.dims().get(1).copied().unwrap_or(1));
        reserve_dims(s, "embedding", &out, w.dtype())?;
        let r = embedding(&ids, &w)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "gelu", 2, |s, ml| {
        let x = arg_tensor(s, 0, "gelu")?;
        let a = s.arg(1);
        let approximate = match options_of(s, &a)? {
            Some(o) => get_string(s, Some(&o), "approximate")?,
            None => s.arg_text(1),
        };
        let r = match approximate.as_deref() {
            None | Some("none") => gelu(&x, false)?,
            Some("tanh") => gelu(&x, true)?,
            Some(other) => {
                return Err(Fail::Type(format!(
                    "gelu: approximate '{other}' is not 'none' or 'tanh'"
                )))
            }
        };
        wrap(s, ml, r)
    })?;
    act(context, ml, target, "silu", Tensor::silu)?;
    func(context, ml, target, "silu_mul", 2, |s, ml| {
        let gate = float_of(&arg_tensor(s, 0, "silu_mul")?, "silu_mul")?;
        let up = float_of(&arg_tensor(s, 1, "silu_mul")?, "silu_mul")?;
        let r = ops::silu_mul(&gate, &up)?;
        wrap(s, ml, r)
    })?;
    act(context, ml, target, "relu", Tensor::relu)?;
    act(context, ml, target, "sigmoid", tensor::nn::sigmoid)?;
    act(context, ml, target, "tanh", Tensor::tanh)?;
    func(context, ml, target, "elu", 2, |s, ml| {
        let x = float_of(&arg_tensor(s, 0, "elu")?, "elu")?;
        let opts = trailing_opts(s)?;
        let alpha = kw_num(s, opts.as_ref(), 1, "alpha", 1.0)?;
        let r = x.elu(alpha).map_err(op_err!("elu", &[("input", &x)]))?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "leaky_relu", 2, |s, ml| {
        let x = float_of(&arg_tensor(s, 0, "leaky_relu")?, "leaky_relu")?;
        let opts = trailing_opts(s)?;
        let slope = kw_num(s, opts.as_ref(), 1, "negative_slope", 0.01)?;
        let r = tensor::nn::leaky_relu(&x, slope).map_err(op_err!("leaky_relu", &[("input", &x)]))?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "glu", 2, |s, ml| {
        let x = float_of(&arg_tensor(s, 0, "glu")?, "glu")?;
        let opts = trailing_opts(s)?;
        let dim = kw_num(s, opts.as_ref(), 1, "dim", -1.0)? as i64;
        let d = super::convert::dim_at(dim, x.rank(), "glu")?;
        let e = op_err!("glu", &[("input", &x)]);
        if !x.dims()[d].is_multiple_of(2) {
            return Err(Fail::Ml(crate::Error::op(
                "glu",
                &[("input", &x)],
                format!("dim {dim} must have an even size"),
            )));
        }
        let half = x.dims()[d] / 2;
        let a = x.narrow(d, 0, half).map_err(&e)?;
        let b = x.narrow(d, half, half).map_err(&e)?;
        let r = tensor::nn::sigmoid(&b).and_then(|g| a.mul(&g)).map_err(&e)?;
        wrap(s, ml, r)
    })?;
    for (name, log) in [("softmax", false), ("log_softmax", true)] {
        func(context, ml, target, name, 2, move |s, ml| {
            let x = float_of(&arg_tensor(s, 0, name)?, name)?;
            let opts = trailing_opts(s)?;
            let dim = kw_num(s, opts.as_ref(), 1, "dim", -1.0)? as isize;
            let r = if log {
                ops::log_softmax(&x, dim)?
            } else {
                ops::softmax(&x, dim)?
            };
            wrap(s, ml, r)
        })?;
    }
    func(context, ml, target, "normalize", 4, |s, ml| {
        let x = float_of(&arg_tensor(s, 0, "normalize")?, "normalize")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let p = kw_num(s, o, 1, "p", 2.0)?;
        let dim = kw_num(s, o, 2, "dim", 1.0)? as i64;
        let eps = kw_num(s, o, 3, "eps", 1e-12)?;
        let d = super::convert::dim_at(dim, x.rank(), "normalize")?;
        let n = norm(&x, p, Some(vec![d]), true)?;
        let e = op_err!("normalize", &[("input", &x)]);
        let r = n.maximum(eps).and_then(|n| x.broadcast_div(&n)).map_err(e)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "dropout", 1, |s, ml| {
        let x = arg_tensor(s, 0, "dropout")?;
        wrap(s, ml, x)
    })?;
    func(context, ml, target, "pad", 4, |s, ml| {
        let x = arg_tensor(s, 0, "pad")?;
        let pads_v = s.arg(1);
        let pads = ints_of(s, &pads_v, "pad")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let mode_v = kw(s, o, 2, "mode")?;
        let mode = match &mode_v {
            Value::String(t) => t.to_utf8_lossy(),
            _ => "constant".to_string(),
        };
        let value = kw_num(s, o, 3, "value", 0.0)?;
        let mut out = x.dims().to_vec();
        for (i, pair) in pads.chunks(2).enumerate() {
            if let Some(d) = x.rank().checked_sub(1 + i) {
                let grown = out[d] as i64 + pair[0] + pair.get(1).copied().unwrap_or(0);
                out[d] = grown.max(0) as usize;
            }
        }
        reserve_dims(s, "pad", &out, x.dtype())?;
        let r = ops::pad(&x, &pads, ops::PadKind::parse(&mode, value)?)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "interpolate", 5, |s, ml| {
        let x = arg_tensor(s, 0, "interpolate")?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let spatial = x.rank().saturating_sub(2);
        let size_v = kw(s, o, 1, "size")?;
        let scale_v = kw(s, o, 2, "scale_factor")?;
        let mode_v = kw(s, o, 3, "mode")?;
        let align_corners = bool_of(&kw(s, o, 4, "align_corners")?, false);
        let mode = match &mode_v {
            Value::String(t) => t.to_utf8_lossy(),
            _ => "nearest".to_string(),
        };
        let mode = ops::InterpolateMode::parse(&mode)?;
        let (size, scales) = if !is_nullish(&size_v) {
            (per_dim(s, &size_v, spatial, 1, "interpolate size")?, None)
        } else if !is_nullish(&scale_v) {
            let mut sc = numbers_of(s, &scale_v, "interpolate scale_factor")?;
            if sc.len() == 1 {
                sc = vec![sc[0]; spatial];
            }
            if sc.len() != spatial {
                return Err(Fail::Range(format!(
                    "interpolate: {} scale factors for {spatial} spatial dims",
                    sc.len()
                )));
            }
            let size = sc
                .iter()
                .zip(&x.dims()[2..])
                .map(|(f, &d)| (d as f64 * f).floor() as usize)
                .collect();
            (size, Some(sc))
        } else {
            return Err(Fail::Type("interpolate: give size or scale_factor".to_string()));
        };
        let mut out = x.dims()[..2.min(x.rank())].to_vec();
        out.extend_from_slice(&size);
        reserve_elems(s, "interpolate", &out, 3 * x.dtype().size_in_bytes().max(4))?;
        let r = ops::interpolate(&x, &size, scales.as_deref(), mode, align_corners)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "snake_beta", 4, |s, ml| {
        const OP: &str = "snake_beta";
        let x = arg_tensor(s, 0, OP)?;
        let alpha = arg_tensor(s, 1, OP)?;
        let beta = arg_tensor(s, 2, OP)?;
        let opts = trailing_opts(s)?;
        let o = opts.as_ref();
        let logscale = bool_of(&kw(s, o, 3, "logscale")?, true);
        let eps = kw_num(s, o, 4, "eps", 1e-9)?;
        reserve_dims(s, OP, x.dims(), x.dtype())?;
        let r = ops::snake_beta(&x, &alpha, &beta, &ops::SnakeOptions { logscale, eps })?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "scaled_dot_product_attention", 4, |s, ml| {
        let r = sdpa(s)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "rope", 4, |s, ml| {
        let r = rope(s)?;
        wrap(s, ml, r)
    })?;
    func(context, ml, target, "rope_cos_sin", 3, |s, ml| {
        let pos_v = s.arg(0);
        let positions: Vec<u32> = match &pos_v {
            Value::Int(_) | Value::Float(_) => (0..num_of(&pos_v, "positions")?.unwrap_or(0.0) as u32).collect(),
            other => numbers_of(s, other, "positions")?
                .into_iter()
                .map(|p| p.max(0.0) as u32)
                .collect(),
        };
        let rot = arg_usize(s, 1, "rope_cos_sin")?;
        let opts = super::convert::opts_at(s, 2)?;
        let theta = get_num(s, opts.as_ref(), "theta")?.unwrap_or(10_000.0);
        let offset = get_num(s, opts.as_ref(), "offset")?.unwrap_or(0.0) as u32;
        let positions: Vec<u32> = positions.into_iter().map(|p| p + offset).collect();
        let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
        let (cos, sin) = ops::rope_cos_sin(&positions, rot, theta, dtype.unwrap_or(DType::F32), &device)?;
        wrap_all(s, ml, vec![cos, sin])
    })?;
    Ok(())
}
