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

//! `ec.ml.nn.DecoderLayer` (plans/archive/Machine-Learning.md §2.1.3, "When a script is too slow"): a pre-norm decoder
//! layer ([`crate::ops::decoder`]) made once from a state dict by the checkpoint's names, and run in one call per
//! layer:
//!
//! ```js
//! const layer = new ec.ml.nn.DecoderLayer(sd, 'model.layers.0', {heads: 16, kv_heads: 8, head_dim: 128, eps: 1e-6})
//! h = layer.forward(h, {cos, sin, cache, attn_mask, chunk: 512})
//! ```
//!
//! The names under the prefix are Hugging Face's Llama and Qwen ones (`input_layernorm`, `self_attn.q_proj` ...
//! `mlp.down_proj`, and `self_attn.q_norm`/`k_norm` used when the checkpoint has them); `names` renames any of them.

use crate::tensor::Tensor;
use quickjs_oxide::engine::api::core::{ObjectRef, Scope, Value};

use super::convert::{arg_tensor, get, get_bool, get_num, get_string, get_tensor, is_nullish, options_of};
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

/// The options a layer takes: any other is refused rather than ignored, since it would be something this layer cannot
/// express (capped scores, a sliding window).
const OPTIONS: &[&str] = &[
    "heads",
    "kv_heads",
    "head_dim",
    "eps",
    "act",
    "names",
    "gated",
    "norm_offset",
];

/// Refuses a key of `o` not in `known`, naming `what`.
pub(super) fn only_known(s: &mut Scope<'_>, class: &str, o: Option<&ObjectRef>, known: &[&str], what: &str) -> Res<()> {
    let Some(o) = o else { return Ok(()) };
    for k in s.own_property_keys(o)? {
        let Some(name) = k.to_js_string() else { continue };
        let name = name.to_utf8_lossy();
        if !known.contains(&name.as_str()) {
            return Err(Fail::Type(format!(
                "{class}: no {what} '{name}' (it takes {})",
                known.join(", ")
            )));
        }
    }
    Ok(())
}

/// A norm's weight with `offset` added, for norms that scale by `offset + weight`: at f32, as the sum of a bf16 one would
/// be rounded.
pub(super) fn offset_norm(w: Option<Tensor>, offset: f64) -> Res<Option<Tensor>> {
    match w {
        Some(w) if offset != 0.0 => {
            let sum = w
                .to_dtype(crate::tensor::DType::F32)
                .and_then(|f| f + offset)
                .map_err(|e| Fail::Ml(crate::Error::op("norm_offset", &[("weight", &w)], e)))?;
            Ok(Some(sum))
        }
        w => Ok(w),
    }
}

/// Makes a layer from `d` (at the layer's prefix) and its options.
pub(super) fn make(s: &mut Scope<'_>, d: &Dict, prefix: &str, opts: Option<&ObjectRef>) -> Res<DecoderLayer> {
    only_known(s, NAME, opts, OPTIONS, "option")?;
    let names_value = get(s, opts, "names")?;
    let names = if is_nullish(&names_value) {
        None
    } else {
        Some(options_of(s, &names_value)?.ok_or_else(|| Fail::Type(format!("{NAME}: names must be an object")))?)
    };
    let parts: Vec<&str> = NAMES.iter().map(|(k, _)| *k).collect();
    only_known(s, NAME, names.as_ref(), &parts, "part")?;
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
    let norm_offset = get_num(s, opts, "norm_offset")?.unwrap_or(0.0);
    let gated = get_bool(s, opts, "gated", false)?;
    let query_width = if gated { 2 } else { 1 };
    let norm = |s: &mut Scope<'_>, key: &str, required: bool| -> Res<Option<Tensor>> {
        let name = name_of(s, key)?;
        let w = d.prefix(&name).opt("weight")?;
        if w.is_none() && required {
            return Err(Fail::Ml(crate::Error::NotFound {
                what: "weight",
                name: format!("{}.weight (for {NAME})", full(&name)),
            }));
        }
        offset_norm(w, norm_offset)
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
    let kv_heads = match get_num(s, opts, "kv_heads")? {
        Some(h) if h >= 1.0 => h as usize,
        Some(h) => {
            return Err(Fail::Range(format!(
                "{NAME}: kv_heads {h} is not a positive number of heads"
            )))
        }
        None => heads,
    };
    let head_dim = match get_num(s, opts, "head_dim")? {
        Some(hd) if hd >= 1.0 => hd as usize,
        Some(hd) => return Err(Fail::Range(format!("{NAME}: head_dim {hd} is not a positive size"))),
        None => q.features().0 / heads / query_width,
    };
    if !heads.is_multiple_of(kv_heads) {
        return Err(Fail::Range(format!(
            "{NAME}: {heads} query heads are not a multiple of {kv_heads} key/value heads"
        )));
    }
    for (part, l, want) in [
        ("q_proj", &q, heads * head_dim * query_width),
        ("k_proj", &k, kv_heads * head_dim),
        ("v_proj", &v, kv_heads * head_dim),
    ] {
        let (n, _) = l.features();
        if n != want {
            return Err(Fail::Range(format!(
                "{NAME}: {prefix} {part} gives {n} features, not {want} for its heads of {head_dim}"
            )));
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
        gated,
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

/// `layer.forward(h, {cos, sin, layout, cache, attn_mask, chunk, style})`: the new hidden state. `layout` is `'pairs'`
/// or `'full'`; without it the width tells, as `F.rope` does (full when it is the head's).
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
    let layout = match get_string(s, o, "layout")? {
        Some(l) if l == "full" => ops::CosSinLayout::Full,
        Some(l) if l == "pairs" => ops::CosSinLayout::Pairs,
        Some(l) => return Err(Fail::Type(format!("{OP}: layout '{l}' is not 'pairs' or 'full'"))),
        None if cos.dims().last() == Some(&layer.head_dim) => ops::CosSinLayout::Full,
        None => ops::CosSinLayout::Pairs,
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
    let bytes = match &cache {
        Some((_, c)) => layer.working_bytes(b, t, chunk, Some(&c.0.borrow())),
        None => layer.working_bytes(b, t, chunk, None),
    };
    reserve(s, OP, bytes)?;
    let step = ops::Step {
        cos: &cos,
        sin: &sin,
        layout,
        style,
        attn_mask: attn_mask.as_ref(),
        chunk,
    };
    let y = match &cache {
        Some((_, c)) => layer.forward(&h, Some(&mut c.0.borrow_mut()), &step),
        None => layer.forward(&h, None, &step),
    };
    // sized whether the layer gave a result or not: a failed call leaves the cache's length as it was, its buffers
    // perhaps grown
    if let Some((object, c)) = &cache {
        size_cache(s, object, c)?;
    }
    wrap(s, ml, y?)
}
