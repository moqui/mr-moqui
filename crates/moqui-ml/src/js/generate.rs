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

//! Generating (plans/archive/Machine-Learning.md §2.1.2, §2.11): `KVCache` (keys and values grown in place along a
//! dim),
//! `sample(logits, {temperature, top_k, top_p, min_p, repetition_penalty, presence_penalty, history, seed})` and a seeded `Sampler` for a
//! decoding loop, `chat_template(template, messages, {tools, add_generation_prompt, ...extra})`, and `Grammar`, output
//! held to a JSON schema or a tool call by a mask on the logits (crate::grammar).

use std::cell::RefCell;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_string, arg_tensor, arg_usize, array_items, get, get_bool, get_num, is_array, num_of, numbers_of, options_of,
    opts_at, value_array,
};
use super::tensor::{storages_bytes, wrap};
use super::{class, func, getter, Fail, Ml, Res};
use crate::grammar::{Grammar, Spec};
use crate::ops::{KVCache, SampleOptions, Sampler};
use crate::tokenizer::Tokenizer;

pub(crate) struct Cache(pub(crate) RefCell<KVCache>);

/// Sets a cache object's declared size to the bytes of its key and value buffers.
pub(crate) fn size_cache(s: &mut Scope<'_>, object: &ObjectRef, cache: &Cache) -> Res<()> {
    let (k, v) = {
        let c = cache.0.borrow();
        (c.k()?, c.v()?)
    };
    let bytes = storages_bytes(k.iter().chain(v.iter()));
    s.set_host_object_size(object, bytes)?;
    Ok(())
}

/// The receiver object, for [`size_cache`].
fn this_object(s: &mut Scope<'_>) -> Option<ObjectRef> {
    match s.this() {
        Value::Object(o) => Some(o),
        _ => None,
    }
}

/// The cache object `value` is, for an operation named `what`.
pub(crate) fn cache_of(s: &mut Scope<'_>, value: &Value, what: &str) -> Res<(ObjectRef, Rc<Cache>)> {
    if let Value::Object(o) = value {
        if let Some(cache) = s.host_data::<Cache>(o)? {
            return Ok((o.clone(), cache));
        }
    }
    Err(Fail::Type(format!("{what}: cache must be an ec.ml.KVCache")))
}

fn this_cache(s: &mut Scope<'_>, what: &str) -> Res<Rc<Cache>> {
    s.this_host_data::<Cache>()?
        .ok_or_else(|| Fail::Type(format!("KVCache.{what}: the receiver is not a KVCache")))
}

/// The sampling options of an options object.
pub(crate) fn sample_options(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<SampleOptions> {
    let defaults = SampleOptions::default();
    let top_k = get_num(s, o, "top_k")?.map(|k| k.max(0.0) as usize);
    Ok(SampleOptions {
        temperature: get_num(s, o, "temperature")?.map_or(defaults.temperature, crate::ops::sample::temperature),
        top_k: top_k.filter(|&k| k > 0),
        top_p: get_num(s, o, "top_p")?,
        repetition_penalty: get_num(s, o, "repetition_penalty")?.unwrap_or(defaults.repetition_penalty),
        presence_penalty: get_num(s, o, "presence_penalty")?.unwrap_or(defaults.presence_penalty),
        min_p: get_num(s, o, "min_p")?.filter(|&m| m > 0.0),
    })
}

/// `history`: one list of token ids, or one per row.
fn history(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<Vec<Vec<u32>>> {
    let value = get(s, o, "history")?;
    if super::convert::is_nullish(&value) {
        return Ok(Vec::new());
    }
    if let Value::Object(obj) = &value {
        if s.is_array_object(obj)? {
            let items = array_items(s, obj)?;
            let nested = match items.first() {
                Some(first) => {
                    is_array(s, first)? || matches!(first, Value::Object(f) if s.typed_array_view(f)?.is_some())
                }
                None => false,
            };
            if nested {
                let mut rows = Vec::with_capacity(items.len());
                for item in &items {
                    rows.push(numbers_of(s, item, "history")?.into_iter().map(|v| v as u32).collect());
                }
                return Ok(rows);
            }
        }
    }
    Ok(vec![numbers_of(s, &value, "history")?
        .into_iter()
        .map(|v| v as u32)
        .collect()])
}

/// Draws from `logits` with `rng`: a number for `(vocab,)`, an array of numbers for `(batch, vocab)`.
fn draw(s: &mut Scope<'_>, rng: &mut Sampler, o: Option<&ObjectRef>) -> Res<Value> {
    let logits = arg_tensor(s, 0, "sample")?;
    let opts = sample_options(s, o)?;
    let rows = history(s, o)?;
    let refs: Vec<&[u32]> = rows.iter().map(Vec::as_slice).collect();
    let refs: &[&[u32]] = if logits.rank() == 1 && refs.len() > 1 {
        &refs[..1]
    } else {
        &refs
    };
    let ids = rng.sample(&logits, &opts, refs)?;
    if logits.rank() == 1 {
        return Ok(Value::number(f64::from(ids.first().copied().unwrap_or(0))));
    }
    let values: Vec<f64> = ids.iter().map(|&i| f64::from(i)).collect();
    super::convert::number_array(s, &values)
}

fn this_grammar(s: &mut Scope<'_>, what: &str) -> Res<Rc<RefCell<Grammar>>> {
    s.this_host_data::<RefCell<Grammar>>()?
        .ok_or_else(|| Fail::Type(format!("Grammar.{what}: the receiver is not a Grammar")))
}

/// A grammar's spec from its options (argument 2): `{schema}`, or `{tools: [{name, parameters}], name_key, args_key}`
/// (a tool may also be given as Chat Completions' `{type: 'function', function: {name, parameters}}`).
fn grammar_spec(s: &mut Scope<'_>) -> Res<Spec> {
    let value = s.arg(1);
    let json = crate::session::convert::js_to_json(s, &value).map_err(Fail::Type)?;
    if let Some(schema) = json.get("schema") {
        return Ok(Spec::Schema(schema.clone()));
    }
    let Some(tools) = json.get("tools").and_then(serde_json::Value::as_array) else {
        return Err(Fail::Type("Grammar: give {schema} or {tools}".to_string()));
    };
    let mut list = Vec::with_capacity(tools.len());
    for tool in tools {
        let tool = tool.get("function").unwrap_or(tool);
        let Some(name) = tool.get("name").and_then(serde_json::Value::as_str) else {
            return Err(Fail::Type("Grammar: each tool needs a name".to_string()));
        };
        let parameters = tool.get("parameters").cloned().unwrap_or(serde_json::Value::Null);
        list.push((name.to_string(), parameters));
    }
    if list.is_empty() {
        return Err(Fail::Type("Grammar: no tools".to_string()));
    }
    let key = |k: &str, default: &str| {
        json.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(default)
            .to_string()
    };
    Ok(Spec::Tools {
        tools: list,
        name_key: key("name_key", "name"),
        args_key: key("args_key", "arguments"),
    })
}

/// A JavaScript value as a template value: objects keep their key order.
fn template_value(s: &mut Scope<'_>, value: &Value, depth: usize) -> Res<minijinja::Value> {
    if depth > 64 {
        return Err(Fail::Range(
            "chat_template: the data nests more than 64 deep".to_string(),
        ));
    }
    Ok(match value {
        Value::Undefined => minijinja::Value::UNDEFINED,
        Value::Null => minijinja::Value::from(()),
        Value::Bool(b) => minijinja::Value::from(*b),
        Value::Int(i) => minijinja::Value::from(i64::from(*i)),
        Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => minijinja::Value::from(*f as i64),
        Value::Float(f) => minijinja::Value::from(*f),
        Value::BigInt(b) => minijinja::Value::from(b.to_f64() as i64),
        Value::String(text) => minijinja::Value::from(text.to_utf8_lossy()),
        Value::Symbol(_) => minijinja::Value::UNDEFINED,
        Value::Object(o) => {
            if s.is_array_object(o)? {
                let items = array_items(s, o)?;
                let mut out = Vec::with_capacity(items.len());
                for item in &items {
                    out.push(template_value(s, item, depth + 1)?);
                }
                minijinja::Value::from(out)
            } else if s.as_callable(o)?.is_some() {
                minijinja::Value::UNDEFINED
            } else {
                let mut pairs = Vec::new();
                for k in s.own_property_keys(o)? {
                    let Some(name) = k.to_js_string() else { continue };
                    let item = s.get_property(o, &k)?;
                    if matches!(item, Value::Undefined) {
                        continue;
                    }
                    pairs.push((name.to_utf8_lossy(), template_value(s, &item, depth + 1)?));
                }
                minijinja::Value::from_pairs(pairs)
            }
        }
    })
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let proto = ml.protos.kv_cache.clone();
    let made_proto = proto.clone();
    class(context, ml, target, "KVCache", 2, &proto, move |s, _| {
        let first = s.arg(0);
        let (dim, max_len) = match options_of(s, &first)? {
            Some(o) => (
                get_num(s, Some(&o), "dim")?.unwrap_or(2.0),
                get_num(s, Some(&o), "max_len")?.unwrap_or(32_768.0),
            ),
            None => (
                num_of(&first, "dim")?.unwrap_or(2.0),
                num_of(&s.arg(1), "max_len")?.unwrap_or(32_768.0),
            ),
        };
        let cache = KVCache::new(dim.max(0.0) as usize, max_len.max(1.0) as usize);
        Ok(Value::Object(
            s.new_host_object(Cache(RefCell::new(cache)), Some(&made_proto))?,
        ))
    })?;
    func(context, ml, &proto, "append", 2, |s, ml| {
        let cache = this_cache(s, "append")?;
        let k = arg_tensor(s, 0, "KVCache.append")?;
        let v = arg_tensor(s, 1, "KVCache.append")?;
        // the new buffers when the append passes their capacity, and the contiguous copies of what is appended
        let add = k.dims().get(cache.0.borrow().dim()).copied().unwrap_or(0);
        let grow = cache.0.borrow().append_bytes(k.dims(), add, k.dtype());
        let copies = 2 * k.elem_count() * k.dtype().size_in_bytes();
        super::tensor::reserve(s, "KVCache.append", grow.saturating_add(copies))?;
        let (ka, va) = cache.0.borrow_mut().append(&k, &v)?;
        if let Some(this) = this_object(s) {
            size_cache(s, &this, &cache)?;
        }
        let ka = wrap(s, ml, ka)?;
        let va = wrap(s, ml, va)?;
        value_array(s, vec![ka, va])
    })?;
    for (name, keys) in [("k", true), ("v", false)] {
        getter(context, ml, &proto, name, move |s, ml| {
            let cache = this_cache(s, name)?;
            let t = if keys {
                cache.0.borrow().k()?
            } else {
                cache.0.borrow().v()?
            };
            match t {
                Some(t) => wrap(s, ml, t),
                None => Ok(Value::Null),
            }
        })?;
    }
    getter(context, ml, &proto, "length", |s, _| {
        let cache = this_cache(s, "length")?;
        let n = cache.0.borrow().len();
        Ok(Value::number(n as f64))
    })?;
    getter(context, ml, &proto, "max_len", |s, _| {
        let cache = this_cache(s, "max_len")?;
        let n = cache.0.borrow().max_len();
        Ok(Value::number(n as f64))
    })?;
    getter(context, ml, &proto, "capacity", |s, _| {
        let cache = this_cache(s, "capacity")?;
        let n = cache.0.borrow().capacity();
        Ok(Value::number(n as f64))
    })?;
    getter(context, ml, &proto, "bytes", |s, _| {
        let cache = this_cache(s, "bytes")?;
        let n = cache.0.borrow().bytes();
        Ok(Value::number(n as f64))
    })?;
    func(context, ml, &proto, "truncate", 2, |s, _| {
        let cache = this_cache(s, "truncate")?;
        let n = arg_usize(s, 0, "KVCache.truncate")?;
        let o = opts_at(s, 1)?;
        if get_bool(s, o.as_ref(), "in_place", false)? {
            cache.0.borrow_mut().truncate_in_place(n);
        } else {
            cache.0.borrow_mut().truncate(n);
        }
        if let Some(this) = this_object(s) {
            size_cache(s, &this, &cache)?;
        }
        Ok(Value::Undefined)
    })?;
    func(context, ml, &proto, "reset", 0, |s, _| {
        let cache = this_cache(s, "reset")?;
        cache.0.borrow_mut().reset();
        if let Some(this) = this_object(s) {
            size_cache(s, &this, &cache)?;
        }
        Ok(Value::Undefined)
    })?;
    func(context, ml, &proto, "clone", 0, |s, ml| {
        let cache = this_cache(s, "clone")?;
        let held = {
            let c = cache.0.borrow();
            let (k, v) = (c.k()?, c.v()?);
            storages_bytes(k.iter().chain(v.iter()))
        };
        super::tensor::reserve(s, "KVCache.clone", held)?;
        let copy = Cache(RefCell::new(cache.0.borrow().clone()));
        let object = s.new_host_object(copy, Some(&ml.protos.kv_cache))?;
        if let Some(made) = s.host_data::<Cache>(&object)? {
            size_cache(s, &object, &made)?;
        }
        Ok(Value::Object(object))
    })?;

    func(context, ml, target, "sample", 2, |s, ml| {
        let o = opts_at(s, 1)?;
        match get_num(s, o.as_ref(), "seed")? {
            Some(seed) => draw(s, &mut Sampler::new(seed as u64), o.as_ref()),
            None => {
                let mut rng = ml.rng.borrow().clone();
                let out = draw(s, &mut rng, o.as_ref());
                *ml.rng.borrow_mut() = rng;
                out
            }
        }
    })?;
    let sampler_proto = ml.protos.sampler.clone();
    let made_sampler = sampler_proto.clone();
    class(context, ml, target, "Sampler", 1, &sampler_proto, move |s, ml| {
        let seed = match super::convert::opt_num(s, 0, "Sampler seed")? {
            Some(seed) => seed as u64,
            None => (ml.rng.borrow_mut().next_f64() * 9.0e15) as u64,
        };
        Ok(Value::Object(s.new_host_object(
            RefCell::new(Sampler::new(seed)),
            Some(&made_sampler),
        )?))
    })?;
    func(context, ml, &sampler_proto, "sample", 2, |s, _| {
        let Some(rng) = s.this_host_data::<RefCell<Sampler>>()? else {
            return Err(Fail::Type("Sampler.sample: the receiver is not a Sampler".to_string()));
        };
        let o = opts_at(s, 1)?;
        let mut state = rng.borrow().clone();
        let out = draw(s, &mut state, o.as_ref());
        *rng.borrow_mut() = state;
        out
    })?;

    let grammar_proto = ml.protos.grammar.clone();
    let made_grammar = grammar_proto.clone();
    class(context, ml, target, "Grammar", 2, &grammar_proto, move |s, _| {
        let Some(tokenizer) = s.arg_host_data::<Tokenizer>(0)? else {
            return Err(Fail::Type("Grammar: argument 1 must be an ec.ml.tokenizer".to_string()));
        };
        let spec = grammar_spec(s)?;
        let grammar =
            Grammar::new(&spec, tokenizer.grammar_vocab()).map_err(|why| Fail::Range(format!("Grammar: {why}")))?;
        Ok(Value::Object(
            s.new_host_object(RefCell::new(grammar), Some(&made_grammar))?,
        ))
    })?;
    func(context, ml, &grammar_proto, "mask", 1, |s, ml| {
        let g = this_grammar(s, "mask")?;
        let logits = arg_tensor(s, 0, "Grammar.mask")?;
        let e = |e: crate::tensor::Error| Fail::Ml(crate::Error::op("Grammar.mask", &[("logits", &logits)], e));
        let dims = logits.dims().to_vec();
        let vocab = dims.last().copied().unwrap_or(0);
        let mut values: Vec<f32> = logits
            .to_dtype(crate::tensor::DType::F32)
            .and_then(|t| t.flatten_all())
            .and_then(|t| t.to_vec1::<f32>())
            .map_err(e)?;
        // none allowed (alternatives past the matcher's limit dropped): the logits as they are, never a dead mask
        let Some(allowed) = g.borrow().allowed_or_none() else {
            return wrap(s, ml, logits.clone());
        };
        for row in values.chunks_mut(vocab.max(1)) {
            for (i, logit) in row.iter_mut().enumerate() {
                if !allowed.get(i).copied().unwrap_or(false) {
                    *logit = f32::NEG_INFINITY;
                }
            }
        }
        let masked = crate::tensor::Tensor::from_vec(values, dims.as_slice(), &logits.device())
            .and_then(|t| t.to_dtype(logits.dtype()))
            .map_err(e)?;
        wrap(s, ml, masked)
    })?;
    func(context, ml, &grammar_proto, "accept", 1, |s, _| {
        let g = this_grammar(s, "accept")?;
        let id = arg_usize(s, 0, "Grammar.accept")?;
        let accepted = g.borrow_mut().accept(id as u32);
        Ok(Value::Bool(accepted))
    })?;
    func(context, ml, &grammar_proto, "accept_text", 1, |s, _| {
        let g = this_grammar(s, "accept_text")?;
        let text = arg_string(s, 0, "Grammar.accept_text")?;
        let accepted = g.borrow_mut().accept_bytes(text.as_bytes());
        Ok(Value::Bool(accepted))
    })?;
    func(context, ml, &grammar_proto, "reset", 0, |s, _| {
        let g = this_grammar(s, "reset")?;
        g.borrow_mut().reset();
        Ok(Value::Undefined)
    })?;
    getter(context, ml, &grammar_proto, "done", |s, _| {
        let g = this_grammar(s, "done")?;
        let done = g.borrow().done();
        Ok(Value::Bool(done))
    })?;

    func(context, ml, target, "chat_template", 3, |s, _| {
        let template = arg_string(s, 0, "chat_template")?;
        let messages = s.arg(1);
        if !is_array(s, &messages)? {
            return Err(Fail::Type(
                "chat_template: argument 2 must be an array of messages".to_string(),
            ));
        }
        let mut vars = vec![("messages".to_string(), template_value(s, &messages, 0)?)];
        if let Some(o) = opts_at(s, 2)? {
            for k in s.own_property_keys(&o)? {
                let Some(name) = k.to_js_string() else { continue };
                let item = s.get_property(&o, &k)?;
                vars.push((name.to_utf8_lossy(), template_value(s, &item, 0)?));
            }
        }
        if !vars.iter().any(|(k, _)| k == "add_generation_prompt") {
            vars.push(("add_generation_prompt".to_string(), minijinja::Value::from(false)));
        }
        let text = super::template::chat_template(&template, vars)?;
        super::string(&text)
    })?;
    Ok(())
}
