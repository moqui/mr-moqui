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

//! `ec.ml.nn.DecoderLayer` (plans/Machine-Learning.md §2.1.3, "When a script is too slow"): a pre-norm decoder layer
//! ([`crate::ops::decoder`]) made once from a state dict by the checkpoint's names, and run in one call per layer:
//!
//! ```js
//! const layer = new ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 16, kv_heads: 8, head_dim: 128, eps: 1e-6})
//! h = layer.forward(h, {cos, sin, cache, attn_mask, chunk: 512})
//! ```
//!
//! The names under the prefix are Hugging Face's Llama and Qwen ones (`input_layernorm`, `self_attn.q_proj` ...
//! `mlp.down_proj`, and `self_attn.q_norm`/`k_norm` used when the checkpoint has them); `names` renames any of them.

use candle_core::Tensor;
use quickjs_oxide::engine::api::core::{ObjectRef, Scope, Value};

use super::convert::{arg_tensor, get, get_num, get_string, get_tensor, is_nullish, options_of};
use super::generate::{cache_of, size_cache};
use super::tensor::{reserve, wrap};
use super::weights::Dict;
use super::{Fail, Ml, Res};
use crate::ops::{self, Activation, DecoderLayer, Linear, RopeStyle};

const NAME: &str = "DecoderLayer";

/// The parts' names under the layer's prefix, by the key `names` renames them with.
const NAMES: &[(&str, &str)] = &[
    ("input_layernorm", "input_layernorm"),
    ("q_proj", "self_attn.q_proj"),
    ("k_proj", "self_attn.k_proj"),
    ("v_proj", "self_attn.v_proj"),
    ("o_proj", "self_attn.o_proj"),
    ("q_norm", "self_attn.q_norm"),
    ("k_norm", "self_attn.k_norm"),
    ("post_attention_layernorm", "post_attention_layernorm"),
    ("gate_proj", "mlp.gate_proj"),
    ("up_proj", "mlp.up_proj"),
    ("down_proj", "mlp.down_proj"),
];

/// Every dense tensor a layer holds.
pub(super) fn tensors(layer: &DecoderLayer) -> Vec<Tensor> {
    let mut out = Vec::new();
    for l in [
        &layer.q,
        &layer.k,
        &layer.v,
        &layer.o,
        &layer.gate,
        &layer.up,
        &layer.down,
    ] {
        out.extend(l.dense_weight().cloned());
        out.extend(l.bias.clone());
    }
    for n in [&layer.input_norm, &layer.q_norm, &layer.k_norm, &layer.post_norm] {
        out.extend(n.clone());
    }
    out
}

/// Makes a layer from `d` (at the layer's prefix) and its options.
pub(super) fn make(s: &mut Scope<'_>, d: &Dict, prefix: &str, opts: Option<&ObjectRef>) -> Res<DecoderLayer> {
    let names_value = get(s, opts, "names")?;
    let names = if is_nullish(&names_value) {
        None
    } else {
        Some(options_of(s, &names_value)?.ok_or_else(|| Fail::Type(format!("{NAME}: names must be an object")))?)
    };
    let name_of = |s: &mut Scope<'_>, key: &str| -> Res<String> {
        let default = NAMES.iter().find(|(k, _)| *k == key).map_or(key, |(_, n)| *n);
        Ok(get_string(s, names.as_ref(), key)?.unwrap_or_else(|| default.to_string()))
    };
    let full = |name: &str| {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        }
    };
    let linear = |s: &mut Scope<'_>, key: &str| -> Res<Linear> {
        let name = name_of(s, key)?;
        let sub = d.prefix(&name);
        if !sub.has("weight") {
            return Err(Fail::Ml(crate::Error::NotFound {
                what: "weight",
                name: format!("{}.weight (for {NAME})", full(&name)),
            }));
        }
        Ok(Linear::new(sub.matmul("weight")?, sub.opt("bias")?))
    };
    let q = linear(s, "q_proj")?;
    let k = linear(s, "k_proj")?;
    let v = linear(s, "v_proj")?;
    let o = linear(s, "o_proj")?;
    let gate = linear(s, "gate_proj")?;
    let up = linear(s, "up_proj")?;
    let down = linear(s, "down_proj")?;
    let norm = |s: &mut Scope<'_>, key: &str, required: bool| -> Res<Option<Tensor>> {
        let name = name_of(s, key)?;
        let w = d.prefix(&name).opt("weight")?;
        if w.is_none() && required {
            return Err(Fail::Ml(crate::Error::NotFound {
                what: "weight",
                name: format!("{}.weight (for {NAME})", full(&name)),
            }));
        }
        Ok(w)
    };
    let input_norm = norm(s, "input_layernorm", true)?;
    let post_norm = norm(s, "post_attention_layernorm", true)?;
    let q_norm = norm(s, "q_norm", false)?;
    let k_norm = norm(s, "k_norm", false)?;
    if q_norm.is_some() != k_norm.is_some() {
        return Err(Fail::Type(format!(
            "{NAME}: {prefix} has one of q_norm and k_norm without the other"
        )));
    }
    let heads = get_num(s, opts, "heads")?
        .filter(|h| *h >= 1.0)
        .ok_or_else(|| Fail::Type(format!("{NAME}: give {{heads}}, the number of query heads")))?
        as usize;
    let kv_heads = get_num(s, opts, "kv_heads")?.map_or(heads, |h| h.max(1.0) as usize);
    let q_out = q.dense_weight().map(|w| w.dims()[0]);
    let head_dim = match get_num(s, opts, "head_dim")? {
        Some(hd) => hd.max(1.0) as usize,
        None => q_out
            .map(|n| n / heads)
            .ok_or_else(|| Fail::Type(format!("{NAME}: give {{head_dim}} for a quantized query projection")))?,
    };
    if !heads.is_multiple_of(kv_heads) {
        return Err(Fail::Range(format!(
            "{NAME}: {heads} query heads are not a multiple of {kv_heads} key/value heads"
        )));
    }
    let out_of = |l: &Linear| l.dense_weight().map(|w| w.dims()[0]);
    for (part, l, want) in [
        ("q_proj", &q, heads * head_dim),
        ("k_proj", &k, kv_heads * head_dim),
        ("v_proj", &v, kv_heads * head_dim),
    ] {
        if let Some(n) = out_of(l) {
            if n != want {
                return Err(Fail::Range(format!(
                    "{NAME}: {prefix} {part} gives {n} features, not {want} for its heads of {head_dim}"
                )));
            }
        }
    }
    let act = match get_string(s, opts, "act")? {
        Some(a) => Activation::parse(&a)?,
        None => Activation::Silu,
    };
    Ok(DecoderLayer {
        heads,
        kv_heads,
        head_dim,
        eps: get_num(s, opts, "eps")?.unwrap_or(1e-6),
        act,
        input_norm,
        q,
        k,
        v,
        o,
        q_norm,
        k_norm,
        post_norm,
        gate,
        up,
        down,
    })
}

/// `layer.forward(h, {cos, sin, cache, attn_mask, chunk, style})`: the new hidden state.
pub(super) fn forward(s: &mut Scope<'_>, ml: &Ml, layer: &DecoderLayer) -> Res<Value> {
    const OP: &str = "DecoderLayer.forward";
    let h = arg_tensor(s, 0, OP)?;
    let o = super::convert::opts_at(s, 1)?;
    let o = o.as_ref();
    let (Some(cos), Some(sin)) = (get_tensor(s, o, "cos")?, get_tensor(s, o, "sin")?) else {
        return Err(Fail::Type(format!(
            "{OP}: give {{cos, sin}}, the rotary angles' cos and sin"
        )));
    };
    let attn_mask = get_tensor(s, o, "attn_mask")?;
    let chunk = get_num(s, o, "chunk")?.map_or(0, |c| c.max(0.0) as usize);
    let style = match get_string(s, o, "style")? {
        Some(st) => RopeStyle::parse(&st)?,
        None => RopeStyle::Half,
    };
    let cache_value = get(s, o, "cache")?;
    let cache = if is_nullish(&cache_value) {
        None
    } else {
        Some(cache_of(s, &cache_value, OP)?)
    };
    let (b, t) = match h.dims() {
        [b, t, _] => (*b, *t),
        _ => {
            return Err(Fail::Ml(crate::Error::op(
                OP,
                &[("input", &h)],
                "the hidden state must be (batch, seq, hidden)",
            )))
        }
    };
    let past = cache.as_ref().map_or(0, |(_, c)| c.0.borrow().len());
    reserve(s, OP, layer.working_bytes(b, t, past, chunk))?;
    let step = ops::Step {
        cos: &cos,
        sin: &sin,
        style,
        attn_mask: attn_mask.as_ref(),
        chunk,
    };
    let y = match &cache {
        Some((_, c)) => layer.forward(&h, Some(&mut c.0.borrow_mut()), &step)?,
        None => layer.forward(&h, None, &step)?,
    };
    if let Some((object, c)) = &cache {
        size_cache(s, object, c)?;
    }
    wrap(s, ml, y)
}
