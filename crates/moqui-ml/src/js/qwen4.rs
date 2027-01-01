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

//! Qwen4 (plans/archive/Qwen4-Local.md §5): the whole model in Rust ([`crate::ops::qwen4`]), a model script in control.
//! `ec.ml.Qwen4(body, engram, {device, second_device, context, contexts, contexts_least, kv_cache, mtp, prefill_chunk,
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
//! An image is a `Qwen4Image`: its identity (`hash`, `rows`, `cols`, `tokens`) and the decoder's rows for its tokens. With
//! the option `vision`, the `mmproj` file, `model.encode(bytes)` gives one, named and sized at once and encoded only when
//! a prompt that has it is run or queued, or by then a turn at a time (`image.run(ms)`, true once it is), so that other
//! calls' steps come between (`model.vision` says where its tower is, null without one, and `model.vision_seconds(tokens)`
//! about how long an image takes where that is the CPU); or
//! `model.image(embeds, {rows, cols, hash})`, of rows made elsewhere. A prompt with images has the image token
//! (`model.image_token`) as many times as each has tokens, and `prefill(ids, images)` and `queue(ids, images)` take
//! where they are, `[{start, image}]`; `check(ids, images)` refuses what they would of a whole prompt, before its first
//! piece is queued. `model.is_image(value)` is whether a value is a `Qwen4Image` (an object that looks like one is not). The tokens of two images of a size are the same, so whether a prompt goes on from
//! a context or a parked one is asked of it: `common(ids, images)`, the tokens they share, with no part of an image.
//! `images` are those it holds, `[{start, rows, cols, hash}]`, and `inside_image` is true of a context whose prompt was
//! dropped inside one, from which nothing goes on.
//!
//! A context's `dispose()` lets go of what it holds. A script calls it on each it is done with: its states are 66 MB of a
//! GPU, which the collector does not see.
//!
//! The model and its contexts declare no bytes to the collector: the weights are admission's, and a context's caches
//! are on the GPU, sized once for the context length. A parked context declares its host bytes.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use candle_core::quantized::gguf_file::{Content, Value as GgufValue};

use quickjs_oxide::engine::api::core::{Context as JsContext, JsResult, ObjectRef, Scope, TypedArrayKind, Value};

use super::convert::{
    arg_string, arg_tensor, arg_usize, array_items, get, get_bool, get_num, get_string, is_array, is_nullish,
    numbers_of, options_of, opts_at, usize_of, value_array,
};
use super::generate::sample_options;
use super::tensor::wrap;
use super::{class, func, getter, weights, Fail, LogLevel, Ml, Res};
use crate::ops::qwen4::vision::{EncodedImage, ImageSpan, Vision, Work};
use crate::ops::qwen4::{
    Context, HeldImage, KvCache, Layout, Parked, Placed, PlacementConfig, Qwen4, Take, VisionPlace, VisionSizes,
};

const MIB: u64 = 1024 * 1024;

/// A loaded model, with what its plan said.
struct Model {
    /// Borrowed for each call, and to change only when an image takes the room of some experts.
    model: Rc<RefCell<Qwen4>>,
    plan: String,
    vision: Option<Rc<Vision>>,
    /// Where its tower is, in words.
    vision_text: Option<String>,
    context: usize,
    /// The contexts the plan left room for on the device.
    contexts: usize,
    /// The body's metadata, for its tokenizer and chat template.
    meta: BTreeMap<String, GgufValue>,
}

/// A context and its model.
struct Sequence {
    model: Rc<RefCell<Qwen4>>,
    context: RefCell<Context>,
}

/// A parked context and its model.
struct ParkedSequence {
    model: Rc<RefCell<Qwen4>>,
    parked: Parked,
}

/// An image, or a sound: what it is, and its embeddings or what makes them.
struct Image {
    hash: [u8; 32],
    layout: Layout,
    rows: RefCell<Rows>,
}

enum Rows {
    Encoded(Arc<EncodedImage>),
    /// The script gives them later (`fill`).
    Awaited,
    /// Encoded by the model's tower, at its first use or a turn at a time before it.
    Bytes {
        bytes: Vec<u8>,
        work: Work,
        vision: Rc<Vision>,
        model: Rc<RefCell<Qwen4>>,
    },
}

impl Image {
    fn held(&self, start: usize) -> HeldImage {
        HeldImage {
            start,
            layout: self.layout.clone(),
            hash: self.hash,
        }
    }

    /// Its embeddings, made now where they are not yet.
    fn encoded(&self, ml: &Ml) -> Res<Arc<EncodedImage>> {
        self.run(ml, None)?
            .ok_or_else(|| Fail::Error("Qwen4Image: an encoding that did not end".to_string()))
    }

    /// A turn of `turn` at making its embeddings, all of it with none given: they, once they are made.
    fn run(&self, ml: &Ml, turn: Option<Duration>) -> Res<Option<Arc<EncodedImage>>> {
        let mut rows = self.rows.borrow_mut();
        let (bytes, work, vision, model) = match &mut *rows {
            Rows::Encoded(image) => return Ok(Some(Arc::clone(image))),
            Rows::Awaited => {
                let why = "Qwen4Image: its embeddings are not there yet (fill)";
                return Err(Fail::Error(why.to_string()));
            }
            Rows::Bytes {
                bytes,
                work,
                vision,
                model,
            } => (bytes, work, vision, model),
        };
        let mut moved = 0;
        let image = vision.turn(bytes, work, turn, &mut |device, need| {
            moved = model.borrow_mut().make_room(device, need)?;
            Ok(())
        })?;
        if moved > 0 {
            (ml.env.logger)(
                LogLevel::Warn,
                &format!(
                    "Qwen4: an image took the GPU's room of {moved} layers' experts, which are in RAM until the GPU has \
                     had room for them for a while: replies are slower by about 8% a layer (the vision setting turns \
                     images off)"
                ),
            );
        }
        let Some(image) = image else { return Ok(None) };
        let image = Arc::new(image);
        *rows = Rows::Encoded(Arc::clone(&image));
        Ok(Some(image))
    }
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
        others: ml.env.others.clone(),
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
    config.contexts_least = get_num(s, o, "contexts_least")?.map_or(1, |n| n.max(1.0) as usize);
    if let Some(name) = get_string(s, o, "kv_cache")? {
        config.kv_cache = KvCache::parse(&name).map_err(|e| Fail::Range(format!("Qwen4: kv_cache: {e}")))?;
    }
    config.mtp = get_bool(s, o, "mtp", true)?;
    if let Some(n) = get_num(s, o, "drafts")? {
        config.drafts = n.max(0.0) as usize;
    }
    if let Some(n) = get_num(s, o, "prefill_chunk")? {
        config.prefill_chunk = n.max(1.0) as usize;
    }
    if let Some(n) = get_num(s, o, "cpu_expert_layers")? {
        config.cpu_expert_layers = Some(n.max(0.0) as usize);
    }
    if let Some(n) = get_num(s, o, "engram_cache_mb")? {
        config.engram_cache = (n.max(0.0) as u64).saturating_mul(MIB);
    }
    if let Some(n) = get_num(s, o, "reserve_others_mb")? {
        config.reserve_others = (n.max(0.0) as u64).saturating_mul(MIB);
    }
    if let Some(n) = get_num(s, o, "reserve_mb")? {
        config.reserve = (n.max(0.0) as u64).saturating_mul(MIB);
    }
    if let Some(n) = get_num(s, o, "decode_threads")? {
        config.cpu_decode_threads = Some(n.max(0.0) as usize);
    }
    config.set_second_device(get_string(s, o, "second_device")?.as_deref());
    Ok(config.bounded())
}

/// The device an argument names (`cuda:1`).
fn device_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<crate::tensor::Device> {
    let name = arg_string(s, i, what)?;
    let kind = crate::device::DeviceKind::parse(&name).map_err(|e| Fail::Range(format!("{what}: {e}")))?;
    Ok(crate::device::device(kind)?)
}

/// Token ids from an array or a typed array.
pub(super) fn ids_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<u32>> {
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
fn images_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<(usize, Rc<Image>)>> {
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
            Value::Object(image) => s.host_data::<Image>(&image)?,
            _ => None,
        };
        let (Some(start), Some(image)) = (start, image) else {
            return Err(Fail::Type(format!(
                "{what}: an image is not {{start, image: a Qwen4Image}}"
            )));
        };
        spans.push((usize_of(start, what)?, image));
    }
    Ok(spans)
}

/// [`images_at`], encoded to run: those not yet are now, one at a time.
fn spans_at(s: &mut Scope<'_>, ml: &Ml, i: usize, what: &str) -> Res<Vec<ImageSpan>> {
    let span = |(start, image): (usize, Rc<Image>)| {
        let image = image.encoded(ml)?;
        Ok(ImageSpan { start, image })
    };
    images_at(s, i, what)?.into_iter().map(span).collect()
}

/// [`images_at`] by their names alone.
fn held_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<HeldImage>> {
    let images = images_at(s, i, what)?;
    Ok(images.iter().map(|(start, image)| image.held(*start)).collect())
}

/// `image` as a script has it, which keeps `bytes` alive.
fn image_value(s: &mut Scope<'_>, ml: &Ml, image: Image, bytes: usize) -> Res<Value> {
    Ok(Value::Object(s.new_host_object_sized(
        image,
        Some(&ml.protos.qwen4_image),
        bytes,
    )?))
}

fn this_image(s: &mut Scope<'_>, what: &str) -> Res<Rc<Image>> {
    s.this_host_data::<Image>()?
        .ok_or_else(|| Fail::Type(format!("Qwen4Image.{what}: the receiver is not a Qwen4Image")))
}

/// The bytes of a typed array.
pub(super) fn bytes_at(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<u8>> {
    let view = match s.arg(i) {
        Value::Object(o) => s.typed_array_view(&o)?,
        _ => None,
    };
    let Some((view, length)) = view
        .filter(|v| v.kind == TypedArrayKind::Uint8)
        .and_then(|v| Some((v.length?, v)))
        .map(|(length, v)| (v, length))
    else {
        return Err(Fail::Type(format!("{what}: the image is not a Uint8Array")));
    };
    let range = view.byte_offset..view.byte_offset + length;
    s.with_array_buffer_bytes(&view.buffer, |bytes| bytes.get(range).map(<[u8]>::to_vec))?
        .ok_or_else(|| Fail::Range(format!("{what}: the array is outside its buffer")))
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

/// The rows and columns a script sees: none where the tokens' positions were given.
fn sides(layout: &Layout) -> (Option<usize>, Option<usize>) {
    match layout {
        Layout::Grid(rows, cols) => (Some(*rows), Some(*cols)),
        Layout::Placed(_) => (None, None),
    }
}

/// The layout an image's options give: `rows` and `cols`, or `positions` (three numbers a token), `advance` and
/// `embedded` (`[from, to)` pairs of tokens, all of them by default).
fn layout_at(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<Layout> {
    const WHAT: &str = "Qwen4.image";
    let whole = |n: f64, name: &str| usize_of(n, &format!("{WHAT} {name}"));
    let positions = get(s, o, "positions")?;
    if is_nullish(&positions) {
        let rows = get_num(s, o, "rows")?.unwrap_or(0.0);
        let cols = get_num(s, o, "cols")?.unwrap_or(0.0);
        return Ok(Layout::Grid(whole(rows, "rows")?, whole(cols, "cols")?));
    }
    let numbers = numbers_of(s, &positions, WHAT)?;
    let (triples, []) = numbers.as_chunks::<3>() else {
        return Err(Fail::Range(format!("{WHAT}: positions are three numbers a token")));
    };
    let within = |n: f64| n.fract() == 0.0 && n.abs() <= 1e6;
    if !numbers.iter().all(|&n| within(n)) {
        return Err(Fail::Range(format!(
            "{WHAT}: a position is not a whole number within 1000000"
        )));
    }
    let positions: Vec<[i32; 3]> = triples.iter().map(|t| t.map(|n| n as i32)).collect();
    let advance = get_num(s, o, "advance")?.unwrap_or(positions.len() as f64);
    let embedded = get(s, o, "embedded")?;
    let runs = match is_nullish(&embedded) {
        true => std::iter::once(0..positions.len()).collect(),
        false => {
            let ends = numbers_of(s, &embedded, WHAT)?;
            let (pairs, []) = ends.as_chunks::<2>() else {
                return Err(Fail::Range(format!(
                    "{WHAT}: embedded are pairs of tokens, from and to"
                )));
            };
            let run = |[from, to]: &[f64; 2]| Ok(whole(*from, "embedded")?..whole(*to, "embedded")?);
            pairs.iter().map(run).collect::<Res<Vec<_>>>()?
        }
    };
    let placed = Placed::new(positions, whole(advance, "advance")?, runs)?;
    Ok(Layout::Placed(Arc::new(placed)))
}

fn held_value(s: &mut Scope<'_>, images: &[HeldImage]) -> Res<Value> {
    let list = images
        .iter()
        .map(|i| {
            let (rows, cols) = sides(&i.layout);
            let tokens = i.layout.tokens();
            serde_json::json!({"start": i.start, "tokens": tokens, "rows": rows, "cols": cols, "hash": hex(&i.hash)})
        })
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
        let engram = match is_nullish(&s.arg(1)) {
            true => None,
            false => Some(weights::inside(
                ml,
                &weights::resolve(ml, &arg_string(s, 1, "Qwen4 engram")?),
            )?),
        };
        let o = opts_at(s, 2)?;
        let mut config = placement(s, ml, o.as_ref())?;
        let mmproj = match get_string(s, o.as_ref(), "vision")? {
            Some(file) => Some(weights::inside(ml, &weights::resolve(ml, &file))?),
            None => None,
        };
        // a tower that does not read or load is said and left out: the model answers text without it
        let without = |why: crate::Error| {
            let message = format!("Qwen4's vision tower is left out, so it sees no images: {why}");
            (ml.env.logger)(LogLevel::Error, &message);
        };
        let meta = std::fs::File::open(&body)
            .map_err(|e| crate::Error::Io {
                path: body.clone(),
                source: e,
            })
            .and_then(|mut file| Content::read(&mut file).map_err(|e| crate::Error::format(&body, e)))?
            .metadata;
        if let Some(file) = &mmproj {
            let sizes = crate::ops::qwen4::vision::Body::of(&body, &meta)
                .and_then(|body| Vision::check(file, &body))
                .and_then(|()| VisionSizes::read(file));
            config.vision = sizes.map_err(without).ok();
        }
        let meta: BTreeMap<String, GgufValue> = meta.into_iter().collect();
        let (mut model, plan) = Qwen4::load_with(&body, engram.as_deref(), &config, ml.env.map_weights)?;
        // the token that stands for an embedding, for a body whose file does not name it
        if let Some(text) = get_string(s, o.as_ref(), "image_token")? {
            let tokens = meta.get("tokenizer.ggml.tokens").and_then(|v| v.to_vec().ok());
            let is_it = |v: &GgufValue| v.to_string().is_ok_and(|t| *t == text);
            let id = tokens.and_then(|tokens| tokens.iter().position(is_it));
            let id = id.ok_or_else(|| Fail::Range(format!("Qwen4: the body has no token {text}")))?;
            model.set_image_token(id as u32)?;
        }
        let contexts = plan.contexts;
        let place: Option<VisionPlace> = plan.vision.as_ref().map(|(place, _)| place.clone());
        let vision_text = plan.vision_text();
        let vision = match (mmproj, place) {
            (Some(file), Some(place)) => Vision::load(&file, place).map_err(without).ok(),
            _ => None,
        };
        let mut plan = plan;
        if vision.is_none() {
            plan.vision = None;
        }
        let plan = plan.describe();
        (ml.env.logger)(LogLevel::Info, &format!("Qwen4 on {}: {plan}", config.device));
        Ok(Value::Object(s.new_host_object_sized(
            Model {
                model: Rc::new(RefCell::new(model)),
                plan,
                vision_text: vision_text.filter(|_| vision.is_some()),
                vision: vision.map(Rc::new),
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
        let context = m.model.borrow().context(m.context, seed)?;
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
            let take = Take {
                drafts: get_num(s, o.as_ref(), "drafts")?.map_or(0, |d| d.max(0.0) as usize),
                until: get_num(s, o.as_ref(), "until")?.map(|id| id as u32),
                logits: get_bool(s, o.as_ref(), "logits", false)?,
            };
            opts.push((sample, take));
        }
        let mut contexts: Vec<std::cell::RefMut<'_, Context>> = seqs.iter().map(|q| q.context.borrow_mut()).collect();
        let mut steps: Vec<(&mut Context, &crate::ops::SampleOptions, Take)> = contexts
            .iter_mut()
            .zip(&opts)
            .map(|(c, (o, d))| (&mut **c, o, *d))
            .collect();
        // A model with more slots may admit another caller on its next step.
        // Keep its ordinary single-chunk scheduling even when it is briefly alone.
        let model = m.model.borrow();
        let out = if m.contexts == 1 && steps.len() == 1 && steps[0].0.prompt_group(&model)? {
            vec![Vec::new()]
        } else {
            Context::step_many(&model, &mut steps)?
        };
        drop(model);
        drop(steps);
        drop(contexts);
        let mut values = Vec::with_capacity(out.len());
        for ids in &out {
            values.push(ids_value(s, ids)?);
        }
        value_array(s, values)
    })?;
    // whether `step` takes `until` and `logits`, for a script newer than its helper
    getter(context, ml, &model_proto, "takes_logits", |_, _| Ok(Value::Bool(true)))?;
    getter(context, ml, &model_proto, "contexts", |s, _| {
        Ok(Value::from(this_model(s, "contexts")?.contexts as f64))
    })?;
    // what it holds now, for the engine's admission (session/worker.rs, `held_of`)
    func(context, ml, &model_proto, "held", 0, |s, _| {
        let m = this_model(s, "held")?;
        let model = m.model.borrow();
        let tower = m.vision.as_ref().and_then(|vision| vision.kept_on());
        let gpus: Vec<serde_json::Value> = model
            .gpus()
            .into_iter()
            .map(|gpu| {
                let images = tower
                    .as_ref()
                    .filter(|(on, _)| *on == gpu.device)
                    .map_or(0, |(_, bytes)| *bytes);
                serde_json::json!({
                    "device": gpu.device, "bytes": gpu.bytes + images, "movable": gpu.movable, "steps": gpu.steps,
                    "back": gpu.back
                })
            })
            .collect();
        let held = serde_json::json!({
            "mapped_bytes": model.mapped_bytes(),
            "gpus": gpus,
            "aside": {"layers": model.aside().len(), "of": model.layers.len()},
        });
        super::convert::json_to_js(s, &held)
    })?;
    func(context, ml, &model_proto, "make_room", 2, |s, _| {
        let m = this_model(s, "make_room")?;
        let device = device_at(s, 0, "Qwen4.make_room")?;
        let bytes = arg_usize(s, 1, "Qwen4.make_room bytes")? as u64;
        let moved = m.model.borrow_mut().make_room(&device, bytes)?;
        Ok(Value::from(moved as f64))
    })?;
    func(context, ml, &model_proto, "move_back", 2, |s, _| {
        let m = this_model(s, "move_back")?;
        let device = device_at(s, 0, "Qwen4.move_back")?;
        let keep = arg_usize(s, 1, "Qwen4.move_back bytes")? as u64;
        let layer = m.model.borrow_mut().move_back(&device, keep)?;
        Ok(Value::Bool(layer.is_some()))
    })?;
    getter(context, ml, &model_proto, "image_token", |s, _| {
        let token = this_model(s, "image_token")?.model.borrow().image_token;
        Ok(token.map_or(Value::Null, |id| Value::from(id as f64)))
    })?;
    func(context, ml, &model_proto, "image", 2, |s, ml| {
        this_model(s, "image")?;
        let embeds = match is_nullish(&s.arg(0)) {
            true => None,
            false => Some(arg_tensor(s, 0, "Qwen4.image embeds")?),
        };
        let o = opts_at(s, 1)?;
        let layout = layout_at(s, o.as_ref())?;
        let hash = get_string(s, o.as_ref(), "hash")?
            .as_deref()
            .and_then(hash_of)
            .ok_or_else(|| Fail::Range("Qwen4.image: the hash is not 64 hexadecimal digits".to_string()))?;
        let bytes = embeds
            .as_ref()
            .map_or(0, |e| e.elem_count() * e.dtype().size_in_bytes());
        let rows = match embeds {
            Some(embeds) => Rows::Encoded(Arc::new(EncodedImage::laid_out(hash, layout.clone(), embeds)?)),
            None => Rows::Awaited,
        };
        let rows = RefCell::new(rows);
        image_value(s, ml, Image { hash, layout, rows }, bytes)
    })?;
    func(context, ml, &model_proto, "is_image", 1, |s, _| {
        this_model(s, "is_image")?;
        let image = match s.arg(0) {
            Value::Object(o) => s.host_data::<Image>(&o)?,
            _ => None,
        };
        Ok(Value::Bool(image.is_some()))
    })?;
    func(context, ml, &model_proto, "encode", 1, |s, ml| {
        let m = this_model(s, "encode")?;
        let vision = m
            .vision
            .as_ref()
            .ok_or_else(|| Fail::Error("Qwen4.encode: the model was loaded with no vision tower".to_string()))?;
        let bytes = bytes_at(s, 0, "Qwen4.encode")?;
        let named = vision.name(&bytes).map_err(|e| match e {
            // the image's own fault, said so that its request alone is refused
            crate::Error::Invalid { message, .. } => {
                Fail::Range(format!("{}{message}", moqui_ml_proto::image::REFUSED))
            }
            e => e.into(),
        })?;
        let held = bytes.len() + named.prepared.as_ref().map_or(0, |p| p.rgb().2.len());
        let image = Image {
            hash: named.hash,
            layout: Layout::Grid(named.grid.0, named.grid.1),
            rows: RefCell::new(Rows::Bytes {
                bytes,
                work: Work::new(named.prepared),
                vision: Rc::clone(vision),
                model: Rc::clone(&m.model),
            }),
        };
        image_value(s, ml, image, held)
    })?;
    getter(context, ml, &model_proto, "vision", |s, _| {
        match &this_model(s, "vision")?.vision_text {
            Some(text) => super::string(text),
            None => Ok(Value::Null),
        }
    })?;
    func(context, ml, &model_proto, "vision_seconds", 1, |s, _| {
        let m = this_model(s, "vision_seconds")?;
        let tokens = arg_usize(s, 0, "Qwen4.vision_seconds tokens")?;
        let seconds = m.vision.as_ref().and_then(|vision| vision.seconds(tokens));
        Ok(seconds.map_or(Value::Null, Value::from))
    })?;
    let image_proto = ml.protos.qwen4_image.clone();
    func(context, ml, &image_proto, "run", 1, |s, ml| {
        let image = this_image(s, "run")?;
        let ms = match s.arg(0) {
            v if is_nullish(&v) => None,
            _ => Some(Duration::from_millis(arg_usize(s, 0, "Qwen4Image.run ms")? as u64)),
        };
        Ok(Value::Bool(image.run(ml, ms)?.is_some()))
    })?;
    func(context, ml, &image_proto, "fill", 1, |s, _| {
        let image = this_image(s, "fill")?;
        let embeds = arg_tensor(s, 0, "Qwen4Image.fill embeds")?;
        if !matches!(&*image.rows.borrow(), Rows::Awaited) {
            return Err(Fail::Error("Qwen4Image.fill: it has its embeddings".to_string()));
        }
        let encoded = EncodedImage::laid_out(image.hash, image.layout.clone(), embeds)?;
        *image.rows.borrow_mut() = Rows::Encoded(Arc::new(encoded));
        Ok(Value::Undefined)
    })?;
    getter(context, ml, &image_proto, "hash", |s, _| {
        super::string(&hex(&this_image(s, "hash")?.hash))
    })?;
    getter(context, ml, &image_proto, "rows", |s, _| {
        let (rows, _) = sides(&this_image(s, "rows")?.layout);
        Ok(rows.map_or(Value::Null, |n| Value::from(n as f64)))
    })?;
    getter(context, ml, &image_proto, "cols", |s, _| {
        let (_, cols) = sides(&this_image(s, "cols")?.layout);
        Ok(cols.map_or(Value::Null, |n| Value::from(n as f64)))
    })?;
    getter(context, ml, &image_proto, "tokens", |s, _| {
        Ok(Value::from(this_image(s, "tokens")?.layout.tokens() as f64))
    })?;
    getter(context, ml, &model_proto, "mtp", |s, _| {
        Ok(Value::Bool(this_model(s, "mtp")?.model.borrow().mtp.is_some()))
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
    func(context, ml, &sequence_proto, "prefill", 2, |s, ml| {
        let q = this_sequence(s, "prefill")?;
        let ids = ids_at(s, 0, "Qwen4Context.prefill")?;
        let images = spans_at(s, ml, 1, "Qwen4Context.prefill")?;
        q.context
            .borrow_mut()
            .prefill_images(&q.model.borrow(), &ids, &images)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "queue", 2, |s, ml| {
        let q = this_sequence(s, "queue")?;
        let ids = ids_at(s, 0, "Qwen4Context.queue")?;
        let images = spans_at(s, ml, 1, "Qwen4Context.queue")?;
        q.context.borrow_mut().queue_images(&ids, &images)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "common", 2, |s, _| {
        let q = this_sequence(s, "common")?;
        let ids = ids_at(s, 0, "Qwen4Context.common")?;
        let images = held_at(s, 1, "Qwen4Context.common")?;
        let common = q.context.borrow().common_held(&ids, &images);
        Ok(Value::from(common as f64))
    })?;
    func(context, ml, &sequence_proto, "check", 2, |s, _| {
        let q = this_sequence(s, "check")?;
        let ids = ids_at(s, 0, "Qwen4Context.check")?;
        let images = images_at(s, 1, "Qwen4Context.check")?;
        let held: Vec<HeldImage> = images.iter().map(|(start, image)| image.held(*start)).collect();
        q.context.borrow().check_prompt(&ids, &held)?;
        let d = q.model.borrow().d;
        for (_, image) in &images {
            if let Rows::Encoded(image) = &*image.rows.borrow() {
                if image.embeds.dims() != [image.layout.embedded(), d] {
                    let why = format!("Qwen4Context.check: an image's embeddings do not fit the decoder's {d}");
                    return Err(Fail::Range(why));
                }
            }
        }
        Ok(Value::Undefined)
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
    func(context, ml, &sequence_proto, "dispose", 0, |s, _| {
        this_sequence(s, "dispose")?.context.borrow_mut().release();
        Ok(Value::Undefined)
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
        let out = q.context.borrow_mut().step(&q.model.borrow(), &opts, drafts)?;
        ids_value(s, &out)
    })?;
    func(context, ml, &sequence_proto, "logits", 0, |s, ml| {
        let q = this_sequence(s, "logits")?;
        let logits = q.context.borrow_mut().logits(&q.model.borrow())?;
        let n = logits.len();
        let t = candle_core::Tensor::from_vec(logits, (n,), &candle_core::Device::Cpu)
            .map_err(|e| Fail::Error(format!("Qwen4Context.logits: {e}")))?;
        let t = crate::tensor::Tensor::from_candle(t).map_err(|e| Fail::Error(format!("Qwen4Context.logits: {e}")))?;
        wrap(s, ml, t)
    })?;
    func(context, ml, &sequence_proto, "hidden", 0, |s, ml| {
        let q = this_sequence(s, "hidden")?;
        let hidden = q.context.borrow().hidden(&q.model.borrow())?;
        wrap(s, ml, hidden)
    })?;
    func(context, ml, &sequence_proto, "accept", 1, |s, _| {
        let q = this_sequence(s, "accept")?;
        let id = arg_usize(s, 0, "Qwen4Context.accept id")?;
        q.context.borrow_mut().accept(&q.model.borrow(), id as u32)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "drop_pending", 0, |s, _| {
        this_sequence(s, "drop_pending")?.context.borrow_mut().drop_pending();
        Ok(Value::Undefined)
    })?;
    func(context, ml, &sequence_proto, "drafts", 1, |s, _| {
        let q = this_sequence(s, "drafts")?;
        let most = arg_usize(s, 0, "Qwen4Context.drafts most")?;
        let count = q.context.borrow().drafts(most);
        Ok(Value::from(count as f64))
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
        let parked = q
            .context
            .borrow()
            .park(&q.model.borrow(), sharing.as_ref().map(|p| &p.parked))?;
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
        let context = p.parked.resume(&p.model.borrow(), &slot.context.borrow())?;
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
        let images = held_at(s, 1, "Qwen4Parked.common")?;
        Ok(Value::from(p.parked.common_held(&ids, &images) as f64))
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
