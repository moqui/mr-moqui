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

//! `ec.ml.nn` (plans/archive/Machine-Learning.md §2.1.2): `torch.nn`'s layers, each made from a state dict and a weight
//! prefix as `load_state_dict` would fill it (`new ec.ml.nn.Linear(sd, 'model.layers.0.mlp.up_proj')`), with
//! `forward(x)`. Hyperparameters the weights do not tell (stride, padding, eps, groups) come in an options object. A
//! GGUF's quantized weight gives a quantized `Linear` without the script asking; weight norm (`weight_g`/`weight_v`, or
//! `parametrizations.weight.original0`/`original1`) is folded into the weight when the module is made.

use std::collections::HashSet;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{arg_string, get, get_bool, get_num, get_string, ints_of, opts_at, value_array};
use super::functional::{
    conv_apply, conv_transpose_apply, embedding, layer_norm, padding_of, per_dim, rms_norm, ConvArgs,
};
use super::tensor::{storage_of, storages_bytes, wrap, wrap_as, Origin};
use super::weights::{dict_arg, Dict};
use super::{class, func, getter, Fail, Ml, Res};
use crate::ops;
use crate::ops::linear::LinearWeight;
use crate::tensor::{DType, Tensor};
use crate::weights::{Hold, Weight};

/// The classes of `ec.ml.nn`.
pub(crate) const CLASSES: &[&str] = &[
    "Linear",
    "Conv1d",
    "Conv2d",
    "ConvTranspose1d",
    "Embedding",
    "LayerNorm",
    "RMSNorm",
    "GroupNorm",
    "BatchNorm1d",
    "LSTM",
    "DecoderLayer",
    "DeltaLayer",
];

/// A layer's datum.
pub(crate) enum Module {
    Linear {
        weight: LinearWeight,
        dense: Option<Tensor>,
        bias: Option<Tensor>,
    },
    Conv {
        n: usize,
        weight: Tensor,
        args: ConvArgs,
    },
    ConvTranspose1d {
        weight: Tensor,
        args: ConvArgs,
    },
    Embedding {
        weight: Tensor,
        /// The dtype rows are given at when the table is held at another (`hold: 'file'`).
        out: Option<DType>,
    },
    /// A GGUF's quantized token embeddings, kept quantized: only the rows looked up are dequantized (a candle
    /// escape: candle's quantized embedding).
    QEmbedding {
        weight: std::sync::Arc<candle_core::quantized::QTensor>,
    },
    LayerNorm {
        weight: Option<Tensor>,
        bias: Option<Tensor>,
        eps: f64,
        dims: usize,
    },
    RmsNorm {
        weight: Option<Tensor>,
        eps: f64,
        dims: usize,
    },
    GroupNorm {
        groups: usize,
        weight: Option<Tensor>,
        bias: Option<Tensor>,
        eps: f64,
    },
    BatchNorm {
        mean: Tensor,
        var: Tensor,
        weight: Option<Tensor>,
        bias: Option<Tensor>,
        eps: f64,
    },
    Lstm(ops::Lstm),
    Decoder(Box<ops::DecoderLayer>),
    Delta(Box<ops::DeltaLayer>),
}

/// A layer's host datum: the module, and the storages of the state dict's own tensors it holds unchanged.
pub(crate) struct Layer {
    module: Module,
    /// Storage addresses of tensors read from the state dict as they are.
    from_dict: HashSet<usize>,
    /// Whether that state dict is a loaded (shared, cached) checkpoint.
    loaded: bool,
}

impl Module {
    /// Every dense tensor the layer holds.
    fn tensors(&self) -> Vec<Tensor> {
        let mut out: Vec<Tensor> = Vec::new();
        match self {
            Module::Lstm(lstm) => {
                for cell in lstm.layers.iter().flatten() {
                    out.push(cell.weight_ih.clone());
                    out.push(cell.weight_hh.clone());
                    out.extend(cell.bias.clone());
                }
            }
            Module::BatchNorm { mean, var, .. } => {
                out.push(mean.clone());
                out.push(var.clone());
            }
            Module::Decoder(layer) => out.extend(super::decoder::tensors(layer)),
            Module::Delta(layer) => out.extend(super::delta::tensors(layer)),
            _ => {}
        }
        out.extend(self.weight());
        out.extend(self.bias());
        out
    }

    fn weight(&self) -> Option<Tensor> {
        match self {
            Module::Linear { dense, .. } => dense.clone(),
            Module::Conv { weight, .. } | Module::ConvTranspose1d { weight, .. } | Module::Embedding { weight, .. } => {
                Some(weight.clone())
            }
            Module::LayerNorm { weight, .. }
            | Module::RmsNorm { weight, .. }
            | Module::GroupNorm { weight, .. }
            | Module::BatchNorm { weight, .. } => weight.clone(),
            Module::Lstm(_) | Module::Decoder(_) | Module::Delta(_) | Module::QEmbedding { .. } => None,
        }
    }

    fn bias(&self) -> Option<Tensor> {
        match self {
            Module::Linear { bias, .. }
            | Module::LayerNorm { bias, .. }
            | Module::GroupNorm { bias, .. }
            | Module::BatchNorm { bias, .. } => bias.clone(),
            Module::Conv { args, .. } | Module::ConvTranspose1d { args, .. } => args.bias.clone(),
            _ => None,
        }
    }
}

/// A layer's weight, weight norm folded: `weight`, or `weight_g` and `weight_v`, or PyTorch's parametrization.
fn folded_weight(d: &Dict) -> Res<Option<Tensor>> {
    if d.has("weight") {
        return Ok(Some(d.get("weight")?));
    }
    for (g, v) in [
        ("weight_g", "weight_v"),
        ("parametrizations.weight.original0", "parametrizations.weight.original1"),
    ] {
        if d.has(g) && d.has(v) {
            let (g, v) = (d.get(g)?, d.get(v)?);
            // the dim weight_norm kept is the one g did not reduce to 1 (0 unless the checkpoint says otherwise)
            let dim = if g.rank() == v.rank() {
                (0..g.rank()).find(|&i| g.dims()[i] != 1).unwrap_or(0)
            } else {
                0
            };
            return Ok(Some(ops::weight_norm(&g, &v, dim)?));
        }
    }
    Ok(None)
}

/// Rows of a quantized embedding by index, in the input's shape, dequantized to f32 (only those rows).
fn q_embedding(ids: &Tensor, q: &candle_core::quantized::QTensor) -> Res<Tensor> {
    let e = |e: crate::tensor::Error| Fail::Ml(crate::Error::op("embedding", &[("input", ids)], e));
    let Some(c) = ids.as_candle() else {
        return Err(Fail::Type(
            "embedding: a quantized embedding takes ids on candle's device".to_string(),
        ));
    };
    let c = crate::tensor::layout::candle_ids(c).map_err(e)?;
    let rows = q.embedding(&c).map_err(crate::tensor::Error::from).map_err(e)?;
    Tensor::from_candle(rows).map_err(e)
}

fn required_weight(d: &Dict, prefix: &str, class: &str) -> Res<Tensor> {
    folded_weight(d)?.ok_or_else(|| {
        Fail::Ml(crate::Error::NotFound {
            what: "weight",
            name: format!("{prefix}.weight (for {class})"),
        })
    })
}

/// Makes a layer of `class` from `d` (already at its prefix) and the options.
fn make(s: &mut Scope<'_>, class: &str, d: &Dict, prefix: &str, opts: Option<&ObjectRef>) -> Res<Module> {
    let eps = |s: &mut Scope<'_>, default: f64| -> Res<f64> { Ok(get_num(s, opts, "eps")?.unwrap_or(default)) };
    Ok(match class {
        "Linear" => {
            let bias = d.opt("bias")?;
            if d.has("weight") {
                let weight = d.matmul("weight")?;
                let dense = match &weight {
                    LinearWeight::Dense(t) => Some(t.clone()),
                    LinearWeight::Quantized(_) => None,
                };
                Module::Linear { weight, dense, bias }
            } else {
                let w = required_weight(d, prefix, class)?;
                Module::Linear {
                    weight: LinearWeight::Dense(w.clone()),
                    dense: Some(w),
                    bias,
                }
            }
        }
        "Conv1d" | "Conv2d" => {
            let n = if class == "Conv1d" { 1 } else { 2 };
            let weight = required_weight(d, prefix, class)?;
            let kernel: Vec<usize> = weight.dims().iter().skip(2).copied().collect();
            let args = conv_opts(s, opts, n, &kernel, false, d.opt("bias")?)?;
            Module::Conv { n, weight, args }
        }
        "ConvTranspose1d" => {
            let weight = required_weight(d, prefix, class)?;
            let kernel: Vec<usize> = weight.dims().iter().skip(2).copied().collect();
            let args = conv_opts(s, opts, 1, &kernel, true, d.opt("bias")?)?;
            Module::ConvTranspose1d { weight, args }
        }
        "Embedding" => match get_string(s, opts, "hold")?.as_deref() {
            // a table held quantized (a GGUF's) stays so, only the rows looked up dequantized, whatever the hold
            Some("load" | "file") | None if d.has("weight") && d.is_quantized("weight")? => match d.weight("weight")? {
                Weight::Quantized(weight) => Module::QEmbedding { weight },
                Weight::Dense(weight) => Module::Embedding { weight, out: None },
            },
            // the table as the file holds it (a quantizing load's bf16, half of f32's bytes), rows given at the load's
            None | Some("load") => Module::Embedding {
                weight: required_weight(d, prefix, class)?,
                out: None,
            },
            Some("file") if d.has("weight") => {
                let weight = d.held("weight", Hold::File)?;
                let out = d.get_dtype("weight")?;
                Module::Embedding {
                    out: (out != weight.dtype()).then_some(out),
                    weight,
                }
            }
            Some("file") => Module::Embedding {
                weight: required_weight(d, prefix, class)?,
                out: None,
            },
            Some(other) => {
                return Err(Fail::Type(format!(
                    "Embedding: hold '{other}' is unknown ('file' or 'load')"
                )))
            }
        },
        "LayerNorm" => {
            let weight = d.opt("weight")?;
            let dims = weight.as_ref().map_or(1, |w| w.rank().max(1));
            Module::LayerNorm {
                weight,
                bias: d.opt("bias")?,
                eps: eps(s, 1e-5)?,
                dims,
            }
        }
        "RMSNorm" => {
            let weight = d.opt("weight")?;
            let dims = weight.as_ref().map_or(1, |w| w.rank().max(1));
            Module::RmsNorm {
                weight,
                eps: eps(s, f64::from(f32::EPSILON))?,
                dims,
            }
        }
        "GroupNorm" => {
            let groups = get_num(s, opts, "num_groups")?
                .ok_or_else(|| Fail::Type("GroupNorm: give {num_groups}".to_string()))?
                as usize;
            Module::GroupNorm {
                groups,
                weight: d.opt("weight")?,
                bias: d.opt("bias")?,
                eps: eps(s, 1e-5)?,
            }
        }
        "BatchNorm1d" => Module::BatchNorm {
            mean: d.get("running_mean")?,
            var: d.get("running_var")?,
            weight: d.opt("weight")?,
            bias: d.opt("bias")?,
            eps: eps(s, 1e-5)?,
        },
        "LSTM" => Module::Lstm(lstm(s, d, opts)?),
        "DecoderLayer" => Module::Decoder(Box::new(super::decoder::make(s, d, prefix, opts)?)),
        "DeltaLayer" => Module::Delta(Box::new(super::delta::make(s, d, prefix, opts)?)),
        other => return Err(Fail::Type(format!("nn: no class {other}"))),
    })
}

fn conv_opts(
    s: &mut Scope<'_>,
    opts: Option<&ObjectRef>,
    n: usize,
    kernel: &[usize],
    transpose: bool,
    bias: Option<Tensor>,
) -> Res<ConvArgs> {
    let stride_v = get(s, opts, "stride")?;
    let stride = per_dim(s, &stride_v, n, 1, "stride")?;
    let dilation_v = get(s, opts, "dilation")?;
    let dilation = per_dim(s, &dilation_v, n, 1, "dilation")?;
    let padding_v = get(s, opts, "padding")?;
    let padding = if let Value::Object(_) = &padding_v {
        per_dim(s, &padding_v, n, 0, "padding")?
            .into_iter()
            .map(|p| (p, p))
            .collect()
    } else {
        padding_of(&padding_v, n, kernel, &dilation, "padding")?
    };
    let output_padding = if transpose {
        let v = get(s, opts, "output_padding")?;
        per_dim(s, &v, n, 0, "output_padding")?
    } else {
        vec![0; n]
    };
    let groups = get_num(s, opts, "groups")?.unwrap_or(1.0).max(1.0) as usize;
    Ok(ConvArgs {
        bias,
        stride,
        padding,
        dilation,
        groups,
        output_padding,
    })
}

/// An LSTM from `weight_ih_l{k}`, `weight_hh_l{k}`, `bias_ih_l{k}`, `bias_hh_l{k}` and their `_reverse` twins.
fn lstm(s: &mut Scope<'_>, d: &Dict, opts: Option<&ObjectRef>) -> Res<ops::Lstm> {
    let bidirectional = d.has("weight_ih_l0_reverse");
    let layers = match get_num(s, opts, "num_layers")? {
        Some(n) => n as usize,
        None => (0..).take_while(|k| d.has(&format!("weight_ih_l{k}"))).count(),
    };
    if layers == 0 {
        return Err(Fail::Ml(crate::Error::NotFound {
            what: "LSTM weight",
            name: "weight_ih_l0".to_string(),
        }));
    }
    let cell = |suffix: &str| -> Res<ops::LstmCell> {
        let bias = match (
            d.opt(&format!("bias_ih_{suffix}"))?,
            d.opt(&format!("bias_hh_{suffix}"))?,
        ) {
            (Some(a), Some(b)) => Some(
                a.add(&b)
                    .map_err(op_err!("LSTM", &[("bias_ih", &a), ("bias_hh", &b)]))?,
            ),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        Ok(ops::LstmCell {
            weight_ih: d.get(&format!("weight_ih_{suffix}"))?,
            weight_hh: d.get(&format!("weight_hh_{suffix}"))?,
            bias,
        })
    };
    let mut all = Vec::with_capacity(layers);
    for k in 0..layers {
        let mut dirs = vec![cell(&format!("l{k}"))?];
        if bidirectional {
            dirs.push(cell(&format!("l{k}_reverse"))?);
        }
        all.push(dirs);
    }
    let hidden = all[0][0].weight_hh.dims().get(1).copied().unwrap_or(0);
    Ok(ops::Lstm {
        layers: all,
        hidden,
        batch_first: get_bool(s, opts, "batch_first", false)?,
    })
}

/// `module.forward(x)`.
fn forward(s: &mut Scope<'_>, ml: &Ml, m: &Module) -> Res<Value> {
    let x = super::convert::arg_tensor(s, 0, "forward")?;
    let y = match m {
        Module::Linear { weight, bias, .. } => ops::Linear::new(weight.clone(), bias.clone()).forward(&x)?,
        Module::Conv { n, weight, args } => {
            conv_apply(s, &x, weight, args, *n, if *n == 1 { "Conv1d" } else { "Conv2d" })?
        }
        Module::ConvTranspose1d { weight, args } => conv_transpose_apply(s, &x, weight, args)?,
        Module::QEmbedding { weight } => q_embedding(&x, weight)?,
        Module::Embedding { weight, out } => {
            let rows = embedding(&x, weight)?;
            match out {
                Some(dtype) => rows
                    .to_dtype(*dtype)
                    .map_err(|e| crate::Error::op("Embedding", &[("rows", &rows)], e))?,
                None => rows,
            }
        }
        Module::LayerNorm {
            weight,
            bias,
            eps,
            dims,
        } => layer_norm(&x, *dims, weight.as_ref(), bias.as_ref(), *eps)?,
        Module::RmsNorm { weight, eps, dims } => rms_norm(&x, *dims, weight.as_ref(), *eps)?,
        Module::GroupNorm {
            groups,
            weight,
            bias,
            eps,
        } => ops::group_norm(&x, *groups, weight.as_ref(), bias.as_ref(), *eps)?,
        Module::BatchNorm {
            mean,
            var,
            weight,
            bias,
            eps,
        } => ops::batch_norm(&x, mean, var, weight.as_ref(), bias.as_ref(), *eps)?,
        Module::Decoder(layer) => return super::decoder::forward(s, ml, layer),
        Module::Delta(layer) => return super::delta::forward(s, ml, layer),
        Module::Lstm(lstm) => {
            let state = s.arg(1);
            let st = match &state {
                Value::Object(o) if s.is_array_object(o)? => {
                    let items = super::convert::array_items(s, o)?;
                    let h = super::convert::tensor_of(s, items.first().unwrap_or(&Value::Undefined), "LSTM h0")?;
                    let c = super::convert::tensor_of(s, items.get(1).unwrap_or(&Value::Undefined), "LSTM c0")?;
                    match (h, c) {
                        (Some(h), Some(c)) => Some((h, c)),
                        _ => return Err(Fail::Type("LSTM.forward: the state must be [h0, c0]".to_string())),
                    }
                }
                _ => None,
            };
            let out = lstm.forward(&x, st.as_ref().map(|(h, c)| (h, c)))?;
            let output = wrap(s, ml, out.output)?;
            let h = wrap(s, ml, out.h)?;
            let c = wrap(s, ml, out.c)?;
            let state = value_array(s, vec![h, c])?;
            return value_array(s, vec![output, state]);
        }
    };
    wrap(s, ml, y)
}

/// A weight or bias of a layer as a tensor object: a loaded checkpoint's tensor held as it is declares 0.
fn wrap_part(s: &mut Scope<'_>, ml: &Ml, layer: &Layer, t: Tensor) -> Res<Value> {
    let shared = layer.loaded && layer.from_dict.contains(&storage_of(&t).0);
    wrap_as(s, ml, t, if shared { Origin::Weight } else { Origin::Computed })
}

/// A layer object, sized by the bytes it holds that its state dict does not (folded weights, summed biases).
fn wrap_layer(s: &mut Scope<'_>, d: &Dict, module: Module, proto: &ObjectRef) -> Res<Value> {
    let mut from_dict = HashSet::new();
    for k in d.keys() {
        for t in d.held_now(&k) {
            from_dict.insert(storage_of(&t).0);
        }
    }
    let tensors = module.tensors();
    let bytes = storages_bytes(tensors.iter().filter(|t| !from_dict.contains(&storage_of(t).0)));
    let layer = Layer {
        module,
        from_dict,
        loaded: matches!(d, Dict::Loaded(_)),
    };
    Ok(Value::Object(s.new_host_object_sized(layer, Some(proto), bytes)?))
}

fn this_module(s: &mut Scope<'_>, what: &str) -> Res<Rc<Layer>> {
    s.this_host_data::<Layer>()?
        .ok_or_else(|| Fail::Type(format!("{what}: the receiver is not an ec.ml.nn module")))
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef, base: &ObjectRef) -> JsResult<()> {
    func(context, ml, base, "forward", 1, |s, ml| {
        let m = this_module(s, "forward")?;
        forward(s, ml, &m.module)
    })?;
    getter(context, ml, base, "weight", |s, ml| {
        let m = this_module(s, "weight")?;
        match m.module.weight() {
            Some(w) => wrap_part(s, ml, &m, w),
            None => Ok(Value::Null),
        }
    })?;
    getter(context, ml, base, "bias", |s, ml| {
        let m = this_module(s, "bias")?;
        match m.module.bias() {
            Some(b) => wrap_part(s, ml, &m, b),
            None => Ok(Value::Null),
        }
    })?;
    if let Some(proto) = ml.protos.module("Linear").cloned() {
        let made = proto.clone();
        func(context, ml, &proto, "rows", 1, move |s, _| {
            let m = this_module(s, "Linear.rows")?;
            let Module::Linear { weight, bias, .. } = &m.module else {
                return Err(Fail::Type("Linear.rows: the receiver is not a Linear".to_string()));
            };
            let arg = s.arg(0);
            let ids: Vec<u32> = ints_of(s, &arg, "Linear.rows")?
                .into_iter()
                .map(|i| u32::try_from(i).map_err(|_| Fail::Type(format!("Linear.rows: row {i} is not an index"))))
                .collect::<Res<_>>()?;
            let l = ops::Linear::new(weight.clone(), bias.clone()).rows(&ids)?;
            let dense = l.dense_weight().cloned();
            // the rows are the new layer's own, a quantized weight's too
            let quantized = l.quantized_bytes();
            let module = Module::Linear {
                weight: l.weight,
                dense,
                bias: l.bias,
            };
            let bytes = storages_bytes(module.tensors().iter()) + quantized;
            let layer = Layer {
                module,
                from_dict: HashSet::new(),
                loaded: false,
            };
            Ok(Value::Object(s.new_host_object_sized(layer, Some(&made), bytes)?))
        })?;
    }
    for name in CLASSES {
        let name: &'static str = name;
        let Some(proto) = ml.protos.module(name).cloned() else {
            continue;
        };
        let proto_for_body = proto.clone();
        class(context, ml, target, name, 3, &proto, move |s, _| {
            let sd = dict_arg(s, 0, name)?;
            let (prefix, opts_index) = match s.arg(1) {
                Value::String(_) => (arg_string(s, 1, name)?, 2),
                _ => (String::new(), 1),
            };
            let opts = opts_at(s, opts_index)?;
            let d = if prefix.is_empty() { sd } else { sd.prefix(&prefix) };
            let module = make(s, name, &d, &prefix, opts.as_ref())?;
            wrap_layer(s, &d, module, &proto_for_body)
        })?;
    }
    Ok(())
}
