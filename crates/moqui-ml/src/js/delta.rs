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

//! `ec.ml.nn.DeltaLayer`, a pre-norm layer with linear attention ([`crate::ops::delta_layer`]) in one call, and
//! `ec.ml.DeltaState`, what it carries from call to call in the place of a `KVCache`:
//!
//! ```js
//! const layer = new ec.ml.nn.DeltaLayer(sd, 'model.layers.0', {k_heads: 16, v_heads: 32, head_dim: 128, norm_offset: 1})
//! const state = new ec.ml.DeltaState()
//! h = layer.forward(h, {state})
//! ```
//!
//! The names under the prefix are Hugging Face's Qwen3.5 ones (`linear_attn.in_proj_qkv` ... `mlp.down_proj`).

use std::cell::RefCell;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{arg_tensor, get, get_num, is_nullish, opts_at};
use super::decoder::{offset_norm, only_known};
use super::tensor::{reserve, storages_bytes, wrap};
use super::weights::Dict;
use super::{class, func, getter, Fail, Ml, Res};
use crate::ops::qwen4::DeltaState;
use crate::ops::{DeltaLayer, Linear};
use crate::tensor::{DType, Tensor};

const NAME: &str = "DeltaLayer";
const OPTIONS: &[&str] = &["k_heads", "v_heads", "head_dim", "eps", "norm_offset"];

/// A `DeltaState` object's datum: nothing until the first call.
pub(crate) struct State(RefCell<Option<DeltaState>>);

impl State {
    fn bytes(&self) -> usize {
        match &*self.0.borrow() {
            Some(state) => storages_bytes([&state.conv, &state.s]),
            None => 0,
        }
    }
}

/// Every dense tensor a layer holds.
pub(super) fn tensors(layer: &DeltaLayer) -> Vec<Tensor> {
    let mut out = vec![
        layer.conv.clone(),
        layer.dt_bias.clone(),
        layer.a.clone(),
        layer.norm.clone(),
    ];
    for l in [
        &layer.qkv,
        &layer.z,
        &layer.beta,
        &layer.alpha,
        &layer.out,
        &layer.gate,
        &layer.up,
        &layer.down,
    ] {
        out.extend(l.dense_weight().cloned());
        out.extend(l.bias.clone());
    }
    out.extend(layer.input_norm.clone());
    out.extend(layer.post_norm.clone());
    out
}

/// Makes a layer from `d` (at the layer's prefix) and its options.
pub(super) fn make(s: &mut Scope<'_>, d: &Dict, prefix: &str, opts: Option<&ObjectRef>) -> Res<DeltaLayer> {
    only_known(s, NAME, opts, OPTIONS, "option")?;
    let missing = |name: &str| {
        Fail::Ml(crate::Error::NotFound {
            what: "weight",
            name: format!("{prefix}.{name} (for {NAME})"),
        })
    };
    let size = |s: &mut Scope<'_>, key: &str| -> Res<usize> {
        match get_num(s, opts, key)? {
            Some(n) if n >= 1.0 => Ok(n as usize),
            _ => Err(Fail::Type(format!("{NAME}: give {{{key}}}, a positive number"))),
        }
    };
    let (k_heads, v_heads, head_dim) = (size(s, "k_heads")?, size(s, "v_heads")?, size(s, "head_dim")?);
    if !v_heads.is_multiple_of(k_heads) {
        return Err(Fail::Range(format!(
            "{NAME}: {v_heads} value heads are not a multiple of {k_heads} key heads"
        )));
    }
    let norm_offset = get_num(s, opts, "norm_offset")?.unwrap_or(0.0);
    let (keys, values) = (k_heads * head_dim, v_heads * head_dim);
    let linear = |name: &str, want: Option<usize>| -> Res<Linear> {
        let sub = d.prefix(name);
        if !sub.has("weight") {
            return Err(missing(&format!("{name}.weight")));
        }
        let l = Linear::new(sub.matmul("weight")?, sub.opt("bias")?);
        let (n, _) = l.features();
        match want {
            Some(want) if n != want => Err(Fail::Range(format!(
                "{NAME}: {prefix} {name} gives {n} features, not {want}"
            ))),
            _ => Ok(l),
        }
    };
    let norm = |name: &str| -> Res<Option<Tensor>> {
        let w = d.prefix(name).opt("weight")?;
        if w.is_none() {
            return Err(missing(&format!("{name}.weight")));
        }
        offset_norm(w, norm_offset)
    };
    // what candle's rule reads, at f32 whatever the load's dtype
    let part = |name: &str, dims: &[usize], negative_exp: bool| -> Res<Tensor> {
        let full = format!("linear_attn.{name}");
        let t = d.opt(&full)?.ok_or_else(|| missing(&full))?;
        let at = |e: crate::tensor::Error| Fail::Ml(crate::Error::op(NAME, &[(name, &t)], e));
        let f = t.to_dtype(DType::F32).map_err(at)?;
        let f = if negative_exp {
            f.exp().and_then(|f| f.neg()).map_err(at)?
        } else {
            f
        };
        f.reshape(dims).and_then(|f| f.contiguous()).map_err(at)
    };
    let channels = 2 * keys + values;
    let taps = match d.has("linear_attn.conv1d.weight") {
        true => d.shape("linear_attn.conv1d.weight")?.last().copied().unwrap_or(0),
        false => return Err(missing("linear_attn.conv1d.weight")),
    };
    Ok(DeltaLayer {
        k_heads,
        v_heads,
        head_dim,
        eps: get_num(s, opts, "eps")?.unwrap_or(1e-6),
        input_norm: norm("input_layernorm")?,
        qkv: linear("linear_attn.in_proj_qkv", Some(channels))?,
        z: linear("linear_attn.in_proj_z", Some(values))?,
        beta: linear("linear_attn.in_proj_b", Some(v_heads))?,
        alpha: linear("linear_attn.in_proj_a", Some(v_heads))?,
        conv: part("conv1d.weight", &[channels, taps], false)?,
        dt_bias: part("dt_bias", &[v_heads], false)?,
        a: part("A_log", &[v_heads], true)?,
        // this one scales by its weight alone
        norm: part("norm.weight", &[head_dim], false)?,
        out: linear("linear_attn.out_proj", None)?,
        post_norm: norm("post_attention_layernorm")?,
        gate: linear("mlp.gate_proj", None)?,
        up: linear("mlp.up_proj", None)?,
        down: linear("mlp.down_proj", None)?,
    })
}

/// `layer.forward(h, {state})`: the new hidden state, `state` moved on past the new positions.
pub(super) fn forward(s: &mut Scope<'_>, ml: &Ml, layer: &DeltaLayer) -> Res<Value> {
    const OP: &str = "DeltaLayer.forward";
    let h = arg_tensor(s, 0, OP)?;
    let o = opts_at(s, 1)?;
    let value = get(s, o.as_ref(), "state")?;
    let held = match &value {
        value if is_nullish(value) => None,
        Value::Object(object) => match s.host_data::<State>(object)? {
            Some(state) => Some((object.clone(), state)),
            None => return Err(Fail::Type(format!("{OP}: state must be an ec.ml.DeltaState"))),
        },
        _ => return Err(Fail::Type(format!("{OP}: state must be an ec.ml.DeltaState"))),
    };
    reserve(s, OP, layer.working_bytes(h.dims().get(1).copied().unwrap_or(0)))?;
    let y = match &held {
        Some((object, state)) => {
            let y = layer.forward(&h, &mut state.0.borrow_mut());
            s.set_host_object_size(object, state.bytes())?;
            y
        }
        None => layer.forward(&h, &mut None),
    };
    wrap(s, ml, y?)
}

fn this_state(s: &mut Scope<'_>, what: &str) -> Res<Rc<State>> {
    s.this_host_data::<State>()?
        .ok_or_else(|| Fail::Type(format!("DeltaState.{what}: the receiver is not a DeltaState")))
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let proto = ml.protos.delta_state.clone();
    let made = proto.clone();
    class(context, ml, target, "DeltaState", 0, &proto, move |s, _| {
        Ok(Value::Object(
            s.new_host_object(State(RefCell::new(None)), Some(&made))?,
        ))
    })?;
    getter(context, ml, &proto, "bytes", |s, _| {
        let state = this_state(s, "bytes")?;
        Ok(Value::number(state.bytes() as f64))
    })?;
    func(context, ml, &proto, "reset", 0, |s, _| {
        let state = this_state(s, "reset")?;
        state.0.borrow_mut().take();
        if let Value::Object(this) = s.this() {
            s.set_host_object_size(&this, 0)?;
        }
        Ok(Value::Undefined)
    })
}
