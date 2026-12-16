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

//! Qwen4 (plans/Qwen4-Local.md §5): the whole model in Rust ([`crate::ops::qwen4`]), a model script in control.
//! `ec.ml.Qwen4(body, engram, {device, second_device, context, contexts, kv_cache, mtp, prefill_chunk,
//! cpu_expert_layers, engram_cache_mb, reserve_mb, reserve_others_mb, decode_threads})` loads it, placed by its own plan over the device, a
//! second GPU and the RAM (with room for the caches of `contexts` contexts; with none given, as many as its plan finds
//! room for beside the weights, `model.contexts`); `model.context({seed})` gives a
//! `Qwen4Context` for the model's context length, its caches allocated then. A context's `snapshot()` shares them (only
//! one of a context and its snapshots goes on), so a script makes one context and a snapshot of it for each sequence. A
//! context runs a prompt in (`prefill(ids)`), decodes a step at a time (`step({temperature, top_k, top_p, min_p,
//! presence_penalty, repetition_penalty, drafts})`, the tokens the step decides), and gives the next token's logits to
//! a caller choosing it itself (`logits()`, then `accept(id)`).
//!
//! `model.step(contexts, options)` steps several contexts at once (each one's options, or one for all), the model run
//! once over all of their tokens: each one's tokens. A context's `queue(ids)` gives it a prompt that its steps run a
//! piece at a time in that same call (deciding no token until it is done), so a long prompt does not hold up the
//! others' tokens; `queued` is what is left of it, `drop_queued()` drops that.
//!
//! A context's `park(sharing)` copies it to host memory, a `Qwen4Parked` (its caches' copy taken from `sharing`, one
//! parked with it, where that holds it), and `parked.resume(slot)` writes it back into the caches of `slot`, a context,
//! giving a context that shares them as a snapshot does.
//!
//! An image is a `Qwen4Image`: the decoder's rows for its tokens and its identity (`hash`, `rows`, `cols`, `tokens`),
//! from the tower, or `model.image(embeds, {rows, cols, hash})`. A prompt with images has the image token
//! (`model.image_token`) as many times as each has tokens, and `prefill(ids, images)` and `queue(ids, images)` take
//! where they are, `[{start, image}]`. The tokens of two images of a size are the same, so whether a prompt goes on from
//! a context or a parked one is asked of it: `common(ids, images)`, the tokens they share, with no part of an image.
//! `images` are those it holds, `[{start, rows, cols, hash}]`, and `inside_image` is true of a context whose prompt was
//! dropped inside one, from which nothing goes on.
//!
//! The model and its contexts declare no bytes to the collector: the weights are admission's, and a context's caches
//! are on the GPU, sized once for the context length. A parked context declares its host bytes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use candle_core::quantized::gguf_file::{Content, Value as GgufValue};

use quickjs_oxide::engine::api::core::{Context as JsContext, JsResult, ObjectRef, Scope, Value};

use super::convert::{
    arg_string, arg_tensor, arg_usize, array_items, get, get_bool, get_num, get_string, is_array, is_nullish,
    numbers_of, options_of, opts_at, usize_of, value_array,
};
use super::generate::sample_options;
use super::tensor::wrap;
use super::{class, func, getter, weights, Fail, Ml, Res};
use crate::ops::qwen4::vision::{EncodedImage, ImageSpan};
use crate::ops::qwen4::{Context, HeldImage, KvCache, Parked, PlacementConfig, Qwen4};

const MIB: u64 = 1024 * 1024;

/// A loaded model, with what its plan said.
struct Model {
    model: Rc<Qwen4>,
    plan: String,
    context: usize,
    /// The contexts the plan left room for on the device.
    contexts: usize,
    /// The body's metadata, for its tokenizer and chat template.
    meta: BTreeMap<String, GgufValue>,
}

/// A context and its model.
struct Sequence {
    model: Rc<Qwen4>,
    context: RefCell<Context>,
}

/// A parked context and its model.
struct ParkedSequence {
    model: Rc<Qwen4>,
    parked: Parked,
}

fn this_model(s: &mut Scope<'_>, what: &str) -> Res<Rc<Model>> {
    s.this_host_data::<Model>()?
        .ok_or_else(|| Fail::Type(format!("Qwen4.{what}: the receiver is not an ec.ml.Qwen4")))
}

fn this_parked(s: &mut Scope<'_>, what: &str) -> Res<Rc<ParkedSequence>> {
    s.this_host_data::<ParkedSequence>()?
        .ok_or_else(|| Fail::Type(format!("Qwen4Parked.{what}: the receiver is not a Qwen4Parked")))
}

fn this_sequence(s: &mut Scope<'_>, what: &str) -> Res<Rc<Sequence>> {
    s.this_host_data::<Sequence>()?
        .ok_or_else(|| Fail::Type(format!("Qwen4Context.{what}: the receiver is not a Qwen4Context")))
}

/// The placement an options object asks for, on the session's device unless it names one.
fn placement(s: &mut Scope<'_>, ml: &Ml, o: Option<&ObjectRef>) -> Res<PlacementConfig> {
    let mut config = PlacementConfig {
        device: crate::device::device_name(&ml.env.device),
        ..PlacementConfig::default()
    };
    if let Some(device) = get_string(s, o, "device")? {
        config.device = device;
    }
    if let Some(n) = get_num(s, o, "context")? {
        config.context = n.max(1.0) as usize;
    }
    // none given: as many as the device holds beside the weights, chosen by the plan
    config.contexts = get_num(s, o, "contexts")?.map(|n| n.max(1.0) as usize);
    if let Some(name) = get_string(s, o, "kv_cache")? {
        config.kv_cache = KvCache::parse(&name).map_err(|e| Fail::Range(format!("Qwen4: kv_cache: {e}")))?;
    }
    config.mtp = get_bool(s, o, "mtp", true)?;
    if let Some(n) = get_num(s, o, "prefill_chunk")? {
        config.prefill_chunk = n.max(1.0) as usize;
    }
    if let Some(n) = get_num(s, o, "cpu_expert_layers")? {
        config.cpu_expert_layers = Some(n.max(0.0) as usize);
    }
    if let Some(n) = get_num(s, o, "engram_cache_mb")? {
        config.engram_cache = n.max(0.0) as u64 * MIB;
    }
    if let Some(n) = get_num(s, o, "reserve_others_mb")? {
        config.reserve_others = n.max(0.0) as u64 * MIB;
    }
    if let Some(n) = get_num(s, o, "reserve_mb")? {
        config.reserve = n.max(0.0) as u64 * MIB;
    }
    if let Some(n) = get_num(s, o, "decode_threads")? {
        config.cpu_decode_threads = Some(n.max(0.0) as usize);
    }
    config.second_device = match get_string(s, o, "second_device")?.as_deref() {
        None | Some("auto") => crate::ops::qwen4::preview::second_gpu(&config.device),
        Some("none") | Some("") => None,
        Some(name) => Some(name.to_string()),
    };
    Ok(config)
}

/// Token ids from an array or a typed array.
fn ids_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<u32>> {
    let value = s.arg(i);
    let numbers = numbers_of(s, &value, what)?;
    numbers
        .into_iter()
        .map(|n| {
            if n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 {
                Ok(n as u32)
            } else {
                Err(Fail::Range(format!("{what}: {n} is not a token id")))
            }
        })
        .collect()
}

/// Where a prompt's images are, from an array of `{start, image}`; none when not given.
fn images_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<ImageSpan>> {
    let value = s.arg(i);
    if is_nullish(&value) {
        return Ok(Vec::new());
    }
    let list = match &value {
        Value::Object(o) if is_array(s, &value)? => array_items(s, o)?,
        _ => return Err(Fail::Type(format!("{what}: the images are not an array"))),
    };
    let mut spans = Vec::with_capacity(list.len());
    for item in &list {
        let o = options_of(s, item)?;
        let start = get_num(s, o.as_ref(), "start")?;
        let image = match get(s, o.as_ref(), "image")? {
            Value::Object(image) => s.host_data::<Arc<EncodedImage>>(&image)?,
            _ => None,
        };
        let (Some(start), Some(image)) = (start, image) else {
            return Err(Fail::Type(format!(
                "{what}: an image is not {{start, image: a Qwen4Image}}"
            )));
        };
        spans.push(ImageSpan {
            start: usize_of(start, what)?,
            image: Arc::clone(&image),
        });
    }
    Ok(spans)
}

/// `image` as a script has it.
pub(crate) fn image_value(s: &mut Scope<'_>, ml: &Ml, image: Arc<EncodedImage>) -> Res<Value> {
    let bytes = image.embeds.elem_count() * image.embeds.dtype().size_in_bytes();
    Ok(Value::Object(s.new_host_object_sized(
        image,
        Some(&ml.protos.qwen4_image),
        bytes,
    )?))
}

fn this_image(s: &mut Scope<'_>, what: &str) -> Res<Arc<EncodedImage>> {
    match s.this_host_data::<Arc<EncodedImage>>()? {
        Some(image) => Ok(Arc::clone(&image)),
        None => Err(Fail::Type(format!(
            "Qwen4Image.{what}: the receiver is not a Qwen4Image"
        ))),
    }
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// A hash from its 64 hexadecimal digits.
fn hash_of(text: &str) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, b) in hash.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(hash)
}

fn held_value(s: &mut Scope<'_>, images: &[HeldImage]) -> Res<Value> {
    let list = images
        .iter()
        .map(|i| serde_json::json!({"start": i.start, "rows": i.grid.0, "cols": i.grid.1, "hash": hex(&i.hash)}))
        .collect();
    super::convert::json_to_js(s, &serde_json::Value::Array(list))
}

fn ids_value(s: &mut Scope<'_>, ids: &[u32]) -> Res<Value> {
    value_array(s, ids.iter().map(|&id| Value::from(id as f64)).collect())
}

pub(crate) fn install(context: &mut JsContext, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let model_proto = ml.protos.qwen4.clone();
    let made_model = model_proto.clone();
    class(context, ml, target, "Qwen4", 3, &model_proto, move |s, ml| {
        let body = weights::inside(ml, &weights::resolve(ml, &arg_string(s, 0, "Qwen4 body")?))?;
        let engram = weights::inside(ml, &weights::resolve(ml, &arg_string(s, 1, "Qwen4 engram")?))?;
        let o = opts_at(s, 2)?;
        let config = placement(s, ml, o.as_ref())?;
        let meta = std::fs::File::open(&body)
            .map_err(|e| crate::Error::Io {
                path: body.clone(),
                source: e,
            })
            .and_then(|mut file| Content::read(&mut file).map_err(|e| crate::Error::format(&body, e)))?
            .metadata
            .into_iter()
            .collect();
        let (model, plan) = Qwen4::load_with(&body, &engram, &config, ml.env.map_weights)?;
        let contexts = plan.contexts;
        let plan = plan.describe();
        (ml.env.logger)(super::LogLevel::Info, &format!("Qwen4 on {}: {plan}", config.device));
        Ok(Value::Object(s.new_host_object_sized(
            Model {
                model: Rc::new(model),
                plan,
                context: config.context,
                contexts,
                meta,
            },
            Some(&made_model),
            0,
        )?))
    })?;
    let sequence_proto = ml.protos.qwen4_context.clone();
    let made_sequence = sequence_proto.clone();
    func(context, ml, &model_proto, "context", 1, move |s, ml| {
        let m = this_model(s, "context")?;
        let o = opts_at(s, 0)?;
        let seed = match get_num(s, o.as_ref(), "seed")? {
            Some(seed) => seed as u64,
            None => (ml.rng.borrow_mut().next_f64() * 9.0e15) as u64,
        };
        let context = m.model.context(m.context, seed)?;
        Ok(Value::Object(s.new_host_object_sized(
            Sequence {
                model: Rc::clone(&m.model),
                context: RefCell::new(context),
            },
            Some(&made_sequence),
            0,
        )?))
    })?;
    func(context, ml, &model_proto, "tokenizer", 0, |s, ml| {
        let tokenizer = crate::tokenizer::Tokenizer::from_gguf(&this_model(s, "tokenizer")?.meta)?;
        Ok(Value::Object(s.new_host_object(tokenizer, Some(&ml.protos.tokenizer))?))
    })?;
    func(context, ml, &model_proto, "meta", 1, |s, _| {
        let m = this_model(s, "meta")?;
        let key = arg_string(s, 0, "Qwen4.meta key")?;
        match m.meta.get(&key) {
            Some(v) => super::convert::json_to_js(s, &crate::weights::gguf_value_to_json(v)),
            None => Ok(Value::Undefined),
        }
    })?;
    getter(context, ml, &model_proto, "plan", |s, _| {
        super::string(&this_model(s, "plan")?.plan)
    })?;
    getter(context, ml, &model_proto, "context_length", |s, _| {
        Ok(Value::from(this_model(s, "context_length")?.context as f64))
    })?;
    func(context, ml, &model_proto, "step", 2, |s, _| {
        let m = this_model(s, "step")?;
        let list = match s.arg(0) {
            Value::Object(o) if is_array(s, &Value::Object(o.clone()))? => array_items(s, &o)?,
            _ => return Err(Fail::Type("Qwen4.step: the contexts are not an array".to_string())),
        };
        let mut seqs: Vec<Rc<Sequence>> = Vec::with_capacity(list.len());
        for item in &list {
            let seq = match item {
                Value::Object(o) => s.host_data::<Sequence>(o)?,
                _ => None,
            }
            .ok_or_else(|| Fail::Type("Qwen4.step: a context is not a Qwen4Context".to_string()))?;
            if !Rc::ptr_eq(&seq.model, &m.model) {
                return Err(Fail::Range("Qwen4.step: a context is another model's".to_string()));
            }
            if seqs.iter().any(|q| Rc::ptr_eq(q, &seq)) {
                return Err(Fail::Range("Qwen4.step: a context given twice".to_string()));
            }
            seqs.push(seq);
        }
        // one options object for all, or an array of one a context
        let given = s.arg(1);
        let each = match &given {
            Value::Object(o) if is_array(s, &given)? => Some(array_items(s, o)?),
            _ => None,
        };
        let mut opts = Vec::with_capacity(seqs.len());
        for i in 0..seqs.len() {
            let value = match &each {
                Some(items) => items.get(i).cloned().unwrap_or(Value::Undefined),
                None => given.clone(),
            };
            let o = options_of(s, &value)?;
            let sample = sample_options(s, o.as_ref())?;
            crate::ops::sample::check(&sample)?;
            let drafts = get_num(s, o.as_ref(), "drafts")?.map_or(0, |d| d.max(0.0) as usize);
            opts.push((sample, drafts));
        }
        let mut contexts: Vec<std::cell::RefMut<'_, Context>> = seqs.iter().map(|q| q.context.borrow_mut()).collect();
        let mut steps: Vec<(&mut Context, &crate::ops::SampleOptions, usize)> = contexts
            .iter_mut()
            .zip(&opts)
            .map(|(c, (o, d))| (&mut **c, o, *d))
            .collect();
        let out = Context::step_many(&m.model, &mut steps)?;
        drop(steps);
        drop(contexts);
        let mut values = Vec::with_capacity(out.len());
        for ids in &out {
            values.push(ids_value(s, ids)?);
        }
        value_array(s, values)
    })?;
    getter(context, ml, &model_proto, "contexts", |s, _| {
        Ok(Value::from(this_model(s, "contexts")?.contexts as f64))
    })?;
    // what its load mapped (the engine's admission counts it held: session/worker.rs, `mapped_bytes`)
    getter(context, ml, &model_proto, "mapped_bytes", |s, _| {
        Ok(Value::from(this_model(s, "mapped_bytes")?.model.mapped_bytes as f64))
    })?;
    getter(context, ml, &model_proto, "image_token", |s, _| {
        let token = this_model(s, "image_token")?.model.image_token;
        Ok(token.map_or(Value::Null, |id| Value::from(id as f64)))
    })?;
    func(context, ml, &model_proto, "image", 2, |s, ml| {
        this_model(s, "image")?;
        let embeds = arg_tensor(s, 0, "Qwen4.image embeds")?;
        let o = opts_at(s, 1)?;
        let mut side = |name: &str| -> Res<usize> {
            let n = get_num(s, o.as_ref(), name)?;
            usize_of(n.unwrap_or(0.0), &format!("Qwen4.image {name}"))
        };
        let grid = (side("rows")?, side("cols")?);
        let hash = get_string(s, o.as_ref(), "hash")?
            .as_deref()
            .and_then(hash_of)
            .ok_or_else(|| Fail::Range("Qwen4.image: the hash is not 64 hexadecimal digits".to_string()))?;
        image_value(s, ml, Arc::new(EncodedImage::new(hash, grid, embeds)?))
    })?;
    let image_proto = ml.protos.qwen4_image.clone();
    getter(context, ml, &image_proto, "hash", |s, _| {
        super::string(&hex(&this_image(s, "hash")?.hash))
    })?;
    getter(context, ml, &image_proto, "rows", |s, _| {
        Ok(Value::from(this_image(s, "rows")?.grid.0 as f64))
    })?;
    getter(context, ml, &image_proto, "cols", |s, _| {
        Ok(Value::from(this_image(s, "cols")?.grid.1 as f64))
    })?;
    getter(context, ml, &image_proto, "tokens", |s, _| {
        Ok(Value::from(this_image(s, "tokens")?.tokens() as f64))
    })?;
    getter(context, ml, &model_proto, "mtp", |s, _| {
        Ok(Value::Bool(this_model(s, "mtp")?.model.mtp.is_some()))
    })?;

    let made_snapshot = sequence_proto.clone();
    func(context, ml, &sequence_proto, "snapshot", 0, move |s, _| {
        let q = this_sequence(s, "snapshot")?;
        let copy = q.context.borrow().snapshot()?;
        Ok(Value::Object(s.new_host_object_sized(
            Sequence {
                model: Rc::clone(&q.model),
                context: RefCell::new(copy),
            },
            Some(&made_snapshot),
            0,
        )?))
    })?;
    func(context, ml, &sequence_proto, "prefill", 2, |s, _| {
        let q = this_sequence(s, "prefill")?;
        let ids = ids_at(s, 0, "Qwen4Context.prefill")?;
        let images = images_at(s, 1, "Qwen4Context.prefill")?;
        q.context.borrow_mut().prefill_images(&q.model, &ids, &images)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "queue", 2, |s, _| {
        let q = this_sequence(s, "queue")?;
        let ids = ids_at(s, 0, "Qwen4Context.queue")?;
        let images = images_at(s, 1, "Qwen4Context.queue")?;
        q.context.borrow_mut().queue_images(&ids, &images)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "common", 2, |s, _| {
        let q = this_sequence(s, "common")?;
        let ids = ids_at(s, 0, "Qwen4Context.common")?;
        let images = images_at(s, 1, "Qwen4Context.common")?;
        let common = q.context.borrow().common(&ids, &images);
        Ok(Value::from(common as f64))
    })?;
    getter(context, ml, &sequence_proto, "images", |s, _| {
        let images = this_sequence(s, "images")?.context.borrow().images().to_vec();
        held_value(s, &images)
    })?;
    getter(context, ml, &sequence_proto, "inside_image", |s, _| {
        Ok(Value::Bool(
            this_sequence(s, "inside_image")?.context.borrow().inside_image(),
        ))
    })?;
    func(context, ml, &sequence_proto, "drop_queued", 0, |s, _| {
        this_sequence(s, "drop_queued")?.context.borrow_mut().drop_queued();
        Ok(Value::Undefined)
    })?;
    getter(context, ml, &sequence_proto, "queued", |s, _| {
        Ok(Value::from(this_sequence(s, "queued")?.context.borrow().queued() as f64))
    })?;
    func(context, ml, &sequence_proto, "step", 1, |s, _| {
        let q = this_sequence(s, "step")?;
        let o = opts_at(s, 0)?;
        let opts = sample_options(s, o.as_ref())?;
        crate::ops::sample::check(&opts)?;
        let drafts = get_num(s, o.as_ref(), "drafts")?.map_or(0, |d| d.max(0.0) as usize);
        let out = q.context.borrow_mut().step(&q.model, &opts, drafts)?;
        ids_value(s, &out)
    })?;
    func(context, ml, &sequence_proto, "logits", 0, |s, ml| {
        let q = this_sequence(s, "logits")?;
        let logits = q.context.borrow_mut().logits(&q.model)?;
        let n = logits.len();
        let t = candle_core::Tensor::from_vec(logits, (n,), &candle_core::Device::Cpu)
            .map_err(|e| Fail::Error(format!("Qwen4Context.logits: {e}")))?;
        let t = crate::tensor::Tensor::from_candle(t).map_err(|e| Fail::Error(format!("Qwen4Context.logits: {e}")))?;
        wrap(s, ml, t)
    })?;
    func(context, ml, &sequence_proto, "accept", 1, |s, _| {
        let q = this_sequence(s, "accept")?;
        let id = arg_usize(s, 0, "Qwen4Context.accept id")?;
        q.context.borrow_mut().accept(&q.model, id as u32)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "drop_pending", 0, |s, _| {
        this_sequence(s, "drop_pending")?.context.borrow_mut().drop_pending();
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "reseed", 1, |s, _| {
        let q = this_sequence(s, "reseed")?;
        let seed = arg_usize(s, 0, "Qwen4Context.reseed seed")?;
        q.context.borrow_mut().reseed(seed as u64);
        Ok(Value::Undefined)
    })?;
    getter(context, ml, &sequence_proto, "tokens", |s, _| {
        let q = this_sequence(s, "tokens")?;
        let ids = q.context.borrow().tokens().to_vec();
        ids_value(s, &ids)
    })?;
    getter(context, ml, &sequence_proto, "pending", |s, _| {
        let q = this_sequence(s, "pending")?;
        let pending = q.context.borrow().pending();
        Ok(pending.map_or(Value::Null, |id| Value::from(id as f64)))
    })?;
    getter(context, ml, &sequence_proto, "length", |s, _| {
        Ok(Value::from(this_sequence(s, "length")?.context.borrow().len() as f64))
    })?;
    getter(context, ml, &sequence_proto, "max_len", |s, _| {
        Ok(Value::from(
            this_sequence(s, "max_len")?.context.borrow().max_len() as f64
        ))
    })?;
    getter(context, ml, &sequence_proto, "stats", |s, _| {
        let stats = this_sequence(s, "stats")?.context.borrow().stats();
        let json = serde_json::json!({"steps": stats.steps, "drafted": stats.drafted, "accepted": stats.accepted});
        super::convert::json_to_js(s, &json)
    })?;

    let parked_proto = ml.protos.qwen4_parked.clone();
    let made_parked = parked_proto.clone();
    func(context, ml, &sequence_proto, "park", 1, move |s, _| {
        let q = this_sequence(s, "park")?;
        let sharing = s.arg_host_data::<ParkedSequence>(0)?;
        let parked = q.context.borrow().park(&q.model, sharing.as_ref().map(|p| &p.parked))?;
        let shared = sharing.as_ref().is_some_and(|p| parked.shares_caches(&p.parked));
        let bytes = parked.bytes() + if shared { 0 } else { parked.cache_bytes() };
        Ok(Value::Object(s.new_host_object_sized(
            ParkedSequence {
                model: Rc::clone(&q.model),
                parked,
            },
            Some(&made_parked),
            bytes as usize,
        )?))
    })?;
    let made_resumed = sequence_proto.clone();
    func(context, ml, &parked_proto, "resume", 1, move |s, _| {
        let p = this_parked(s, "resume")?;
        let slot = s
            .arg_host_data::<Sequence>(0)?
            .ok_or_else(|| Fail::Type("Qwen4Parked.resume: the slot is not a Qwen4Context".to_string()))?;
        let context = p.parked.resume(&p.model, &slot.context.borrow())?;
        Ok(Value::Object(s.new_host_object_sized(
            Sequence {
                model: Rc::clone(&p.model),
                context: RefCell::new(context),
            },
            Some(&made_resumed),
            0,
        )?))
    })?;
    func(context, ml, &parked_proto, "shares_caches", 1, |s, _| {
        let p = this_parked(s, "shares_caches")?;
        let other = s.arg_host_data::<ParkedSequence>(0)?;
        Ok(Value::Bool(other.is_some_and(|o| p.parked.shares_caches(&o.parked))))
    })?;
    func(context, ml, &parked_proto, "common", 2, |s, _| {
        let p = this_parked(s, "common")?;
        let ids = ids_at(s, 0, "Qwen4Parked.common")?;
        let images = images_at(s, 1, "Qwen4Parked.common")?;
        Ok(Value::from(p.parked.common(&ids, &images) as f64))
    })?;
    getter(context, ml, &parked_proto, "images", |s, _| {
        let images = this_parked(s, "images")?.parked.images().to_vec();
        held_value(s, &images)
    })?;
    getter(context, ml, &parked_proto, "tokens", |s, _| {
        let ids = this_parked(s, "tokens")?.parked.tokens().to_vec();
        ids_value(s, &ids)
    })?;
    getter(context, ml, &parked_proto, "pending", |s, _| {
        let pending = this_parked(s, "pending")?.parked.pending();
        Ok(pending.map_or(Value::Null, |id| Value::from(id as f64)))
    })?;
    getter(context, ml, &parked_proto, "length", |s, _| {
        Ok(Value::from(this_parked(s, "length")?.parked.len() as f64))
    })?;
    getter(context, ml, &parked_proto, "bytes", |s, _| {
        Ok(Value::from(this_parked(s, "bytes")?.parked.bytes() as f64))
    })?;
    getter(context, ml, &parked_proto, "cache_bytes", |s, _| {
        Ok(Value::from(this_parked(s, "cache_bytes")?.parked.cache_bytes() as f64))
    })?;
    Ok(())
}
