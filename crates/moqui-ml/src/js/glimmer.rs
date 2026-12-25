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

//! A loaded Muse Glimmer model and independent rollback-safe conversations. The model script controls
//! prompt rendering, stopping, grammar masks, scheduling and the lifetime of parked contexts.

use quickjs_oxide::engine::api::core::{Context as JsContext, JsResult, ObjectRef, Scope, Value};
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::rc::Rc;

use super::convert::{arg_string, arg_usize, get_num, get_string, json_to_js, opts_at, value_array};
use super::qwen4::ids_at;
use super::{class, func, getter, weights, Fail, Ml, Res};
use crate::ops::glimmer::{placement, vision::Vision, Context, Decode, Glimmer};
use crate::ops::Sampler;

struct Model {
    body: Glimmer,
    vision: Option<Vision>,
    plan: String,
    contexts: usize,
    held: Json,
}

struct State {
    ctx: Context,
    rng: Sampler,
    parked: bool,
}

struct Sequence {
    model: Rc<Model>,
    state: RefCell<Option<State>>,
}

// The model script uses the first draw to choose the pending anchor from the prompt's last logits.
// The context starts at draw two so the first draft is independent of that draw, also after resuming.
fn step_rng(seed: u64) -> Sampler {
    let mut rng = Sampler::new(seed);
    rng.next_f64();
    rng
}

fn model(s: &mut Scope<'_>) -> Res<Rc<Model>> {
    s.this_host_data::<Model>()?
        .ok_or_else(|| Fail::Type("expected an ec.ml.Glimmer".into()))
}
fn sequence(s: &mut Scope<'_>) -> Res<Rc<Sequence>> {
    s.this_host_data::<Sequence>()?
        .ok_or_else(|| Fail::Type("expected a GlimmerContext".into()))
}

impl Sequence {
    // A prefill interrupt callback can call back into the model. Never allow re-entry on its active context.
    fn borrow(&self) -> Res<std::cell::RefMut<'_, Option<State>>> {
        self.state
            .try_borrow_mut()
            .map_err(|_| Fail::Error("Glimmer context is busy".into()))
    }

    fn with<T>(&self, parked: bool, f: impl FnOnce(&Glimmer, &mut State) -> Res<T>) -> Res<T> {
        let mut state = self.borrow()?;
        let state = state
            .as_mut()
            .ok_or_else(|| Fail::Error("disposed Glimmer context".into()))?;
        if !parked && state.parked {
            return Err(Fail::Error("resume the parked Glimmer context first".into()));
        }
        f(&self.model.body, state)
    }
}

fn wrap_logits(s: &mut Scope<'_>, ml: &Ml, logits: candle_core::Tensor) -> Res<Value> {
    super::tensor::wrap(
        s,
        ml,
        crate::tensor::Tensor::from_candle(logits.flatten_all().map_err(|e| Fail::Error(e.to_string()))?)
            .map_err(|e| Fail::Error(e.to_string()))?,
    )
}

fn prefill(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let ids = ids_at(s, 0, "GlimmerContext.prefill")?;
    let poll = match s.arg(1) {
        Value::Object(o) => s.as_callable(&o)?,
        _ => None,
    }
    .ok_or_else(|| Fail::Type("GlimmerContext.prefill requires a polling function".into()))?;
    let logits = sequence(s)?.with(false, |m, st| {
        let mut thrown = None;
        let result = m.prefill(&mut st.ctx, &ids, || match s.call(&poll, Value::Undefined, &[]) {
            Ok(v) => matches!(v, Value::Bool(false)),
            Err(e) => {
                thrown = Some(e);
                true
            }
        });
        if let Some(e) = thrown {
            return Err(Fail::Js(e));
        }
        Ok(result?)
    })?;
    match logits {
        Some(logits) => wrap_logits(s, ml, logits),
        None => Ok(Value::Null),
    }
}

fn array(s: &mut Scope<'_>, index: usize) -> Res<Vec<Value>> {
    match s.arg(index) {
        Value::Object(o) if super::convert::is_array(s, &Value::Object(o.clone()))? => {
            super::convert::array_items(s, &o)
        }
        _ => Err(Fail::Type("Glimmer.step requires an array".into())),
    }
}

fn draft_count(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<usize> {
    let n = get_num(s, o, "drafts")?.unwrap_or_default();
    let drafts = super::convert::usize_of(n, "Glimmer.step drafts")?;
    if drafts > 15 {
        return Err(Fail::Range("Glimmer.step drafts must be between 0 and 15".into()));
    }
    Ok(drafts)
}

fn step_many(s: &mut Scope<'_>, _: &Ml) -> Res<Value> {
    use super::convert::{numbers_of, options_of, usize_of};
    let model = model(s)?;
    let anchors = ids_at(s, 1, "Glimmer.step anchors")?;
    let contexts = array(s, 0)?;
    let options = array(s, 2)?;
    let histories = array(s, 3)?;
    let n = contexts.len();
    if n > model.contexts || anchors.len() != n || options.len() != n || histories.len() != n {
        return Err(Fail::Range(
            "Glimmer.step needs one anchor, options and history per active context".into(),
        ));
    }
    let mut sequences: Vec<Rc<Sequence>> = Vec::with_capacity(n);
    let mut args = Vec::with_capacity(n);
    for (i, ctx) in contexts.iter().enumerate() {
        let seq = match ctx {
            Value::Object(o) => s.host_data::<Sequence>(o)?,
            _ => None,
        }
        .ok_or_else(|| Fail::Type("Glimmer.step expects Glimmer contexts".into()))?;
        if !Rc::ptr_eq(&model, &seq.model) || sequences.iter().any(|other| Rc::ptr_eq(&seq, other)) {
            return Err(Fail::Range(
                "Glimmer.step contexts must be distinct and belong to this model".into(),
            ));
        }
        sequences.push(seq);
        let history = numbers_of(s, &histories[i], "Glimmer.step history")?
            .into_iter()
            .map(|v| {
                let id = usize_of(v, "Glimmer.step history")?;
                u32::try_from(id).map_err(|_| Fail::Range("Glimmer.step token out of range".into()))
            })
            .collect::<Res<Vec<_>>>()?;
        let o = options_of(s, &options[i])?;
        let sampling = super::generate::sample_options(s, o.as_ref())?;
        let drafts = draft_count(s, o.as_ref())?;
        args.push((history, sampling, drafts));
    }
    // Read and validate every JS value before borrowing any mutable state.
    let mut guards = sequences.iter().map(|seq| seq.borrow()).collect::<Res<Vec<_>>>()?;
    let mut jobs = Vec::with_capacity(n);
    for (i, state) in guards.iter_mut().enumerate() {
        let st = state
            .as_mut()
            .filter(|s| !s.parked)
            .ok_or_else(|| Fail::Error("Glimmer context is disposed or parked".into()))?;
        let (history, opts, drafts) = &args[i];
        jobs.push(Decode {
            ctx: &mut st.ctx,
            anchor: anchors[i],
            drafts: *drafts,
            opts,
            history,
            rng: &mut st.rng,
        });
    }
    let outputs = model.body.step_many(&mut jobs)?;
    drop(jobs);
    drop(guards);
    let rows = outputs
        .into_iter()
        .map(|row| value_array(s, row.into_iter().map(|id| Value::from(id as f64)).collect()))
        .collect::<Res<Vec<_>>>()?;
    value_array(s, rows)
}

pub(crate) fn install(context: &mut JsContext, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let p = ml.protos.glimmer.clone();
    let made = p.clone();
    class(context, ml, target, "Glimmer", 2, &p, move |s, ml| {
        let body = weights::inside(ml, &weights::resolve(ml, &arg_string(s, 0, "Glimmer body")?))?;
        let o = opts_at(s, 1)?;
        let mut settings = json!({});
        for key in ["contexts", "max_tokens", "prefill_chunk", "reserve_mb"] {
            if let Some(n) = get_num(s, o.as_ref(), key)? {
                settings[key] = json!(n)
            }
        }
        for key in ["kv_cache", "second_device", "layer_split"] {
            if let Some(v) = get_string(s, o.as_ref(), key)? {
                settings[key] = json!(v)
            }
        }
        let draft = get_string(s, o.as_ref(), "draft")?
            .map(|name| weights::inside(ml, &weights::resolve(ml, &name)))
            .transpose()?;
        let projector = get_string(s, o.as_ref(), "vision")?
            .map(|name| weights::inside(ml, &weights::resolve(ml, &name)))
            .transpose()?;
        let mut sizes = placement::Sizes::read(&body, draft.as_deref(), projector.as_deref(), &ml.env.device);
        let (mut cfg, mut plan) = placement::plan(&settings, &ml.env.device, &ml.env.others, &sizes)?;
        if let Some(why) = plan.refused {
            return Err(Fail::Error(why));
        }
        let warning =
            |message: &str| (ml.env.logger)(super::LogLevel::Error, &format!("Glimmer cannot see images: {message}"));
        let vision = match projector.as_ref() {
            None => None,
            Some(_) if plan.vision.is_none() => {
                warning("the image tower does not fit");
                None
            }
            Some(path) => match Vision::load(path, &cfg.device) {
                Ok(v) => Some(v),
                Err(e) => {
                    warning(&e.to_string());
                    sizes.omit_vision();
                    (cfg, plan) = placement::plan(&settings, &ml.env.device, &ml.env.others, &sizes)?;
                    if let Some(why) = plan.refused {
                        return Err(Fail::Error(why));
                    }
                    None
                }
            },
        };
        cfg.map_weights = ml.env.map_weights;
        let mapped_bytes = if crate::weights::gguf::maps(cfg.map_weights) {
            sizes.mapped_bytes(vision.is_some())
        } else {
            0
        };
        let mut loaded = Glimmer::load(&body, cfg)?;
        if let Some(path) = draft {
            loaded = loaded.with_draft(&path)?;
        }
        let gpus: Vec<_> = plan
            .glimmer
            .into_iter()
            .flatten()
            .filter(|d| d.device != "cpu")
            .map(|d| json!({"device":d.device,"bytes":placement::total(&d)-d.working,"movable":0,"steps":0,"back":0}))
            .collect();
        let held = json!({"gpus":gpus,"mapped_bytes":mapped_bytes});
        let model = Model {
            body: loaded,
            vision,
            plan: plan.text,
            contexts: plan.contexts,
            held,
        };
        Ok(Value::Object(s.new_host_object_sized(model, Some(&made), 0)?))
    })?;
    func(context, ml, &p, "step", 4, step_many)?;
    func(context, ml, &p, "held", 0, |s, _| {
        let m = model(s)?;
        json_to_js(s, &m.held)
    })?;
    getter(context, ml, &p, "vision", |s, _| {
        Ok(Value::Bool(model(s)?.vision.is_some()))
    })?;
    func(context, ml, &p, "image_tokens", 1, |s, _| {
        let bytes = super::qwen4::bytes_at(s, 0, "Glimmer.image_tokens")?;
        Ok(Value::from(crate::ops::glimmer::vision::Vision::tokens(&bytes)? as f64))
    })?;
    func(context, ml, &p, "vision_seconds", 1, |s, _| {
        let tokens = arg_usize(s, 0, "Glimmer.vision_seconds tokens")?;
        let seconds = model(s)?.vision.as_ref().and_then(|vision| vision.seconds(tokens));
        Ok(seconds.map_or(Value::Null, Value::from))
    })?;
    func(context, ml, &p, "encode", 1, |s, ml| {
        let bytes = super::qwen4::bytes_at(s, 0, "Glimmer.encode")?;
        let m = model(s)?;
        let tower = m
            .vision
            .as_ref()
            .ok_or_else(|| Fail::Error("Glimmer has no image tower".into()))?;
        let embeddings = tower.encode(&bytes)?;
        super::tensor::wrap(
            s,
            ml,
            crate::tensor::Tensor::from_candle(embeddings).map_err(|e| Fail::Error(e.to_string()))?,
        )
    })?;
    getter(context, ml, &p, "plan", |s, _| super::string(&model(s)?.plan))?;
    getter(context, ml, &p, "contexts", |s, _| {
        Ok(Value::from(model(s)?.contexts as f64))
    })?;
    getter(context, ml, &p, "pipeline", |s, _| {
        Ok(Value::Bool(model(s)?.body.pipeline_split().is_some()))
    })?;
    func(context, ml, &p, "tokenizer", 0, |s, ml| {
        let tokenizer = crate::tokenizer::Tokenizer::from_gguf(&model(s)?.body.metadata)?;
        Ok(Value::Object(s.new_host_object(tokenizer, Some(&ml.protos.tokenizer))?))
    })?;
    func(context, ml, &p, "meta", 1, |s, _| {
        let key = arg_string(s, 0, "Glimmer.meta")?;
        match model(s)?.body.metadata.get(&key) {
            Some(v) => json_to_js(s, &crate::weights::gguf_value_to_json(v)),
            None => Ok(Value::Undefined),
        }
    })?;
    let c = ml.protos.glimmer_context.clone();
    let made = c.clone();
    func(context, ml, &p, "context", 1, move |s, _| {
        let model = model(s)?;
        let rng = step_rng(arg_usize(s, 0, "Glimmer.context seed")? as u64);
        let ctx = model.body.context()?;
        let state = RefCell::new(Some(State {
            ctx,
            rng,
            parked: false,
        }));
        Ok(Value::Object(s.new_host_object_sized(
            Sequence { model, state },
            Some(&made),
            0,
        )?))
    })?;
    getter(context, ml, &c, "position", |s, _| {
        sequence(s)?.with(true, |_, st| Ok(Value::from(st.ctx.position() as f64)))
    })?;
    func(context, ml, &c, "dispose", 0, |s, _| {
        sequence(s)?.borrow()?.take();
        Ok(Value::Undefined)
    })?;
    let snapshot = c.clone();
    func(context, ml, &c, "snapshot", 0, move |s, _| {
        let seq = sequence(s)?;
        let parked = seq.with(false, |_, st| {
            Ok(State {
                ctx: st.ctx.snapshot()?,
                rng: st.rng.clone(),
                parked: true,
            })
        })?;
        let copy = Sequence {
            model: Rc::clone(&seq.model),
            state: RefCell::new(Some(parked)),
        };
        Ok(Value::Object(s.new_host_object_sized(copy, Some(&snapshot), 0)?))
    })?;
    func(context, ml, &c, "park", 0, |s, _| {
        sequence(s)?.with(true, |_, st| {
            st.parked = true;
            Ok(Value::from(st.ctx.park()? as f64))
        })
    })?;
    func(context, ml, &c, "resume", 0, |s, _| {
        let seed = if matches!(s.arg(0), Value::Undefined) {
            None
        } else {
            Some(arg_usize(s, 0, "GlimmerContext.resume seed")?)
        };
        sequence(s)?.with(true, |m, st| {
            m.resume(&mut st.ctx)?;
            if let Some(n) = seed {
                st.rng = step_rng(n as u64);
            }
            st.parked = false;
            Ok(Value::Undefined)
        })
    })?;
    func(context, ml, &c, "prefill", 2, prefill)?;
    func(context, ml, &c, "forward", 1, |s, ml| {
        let ids = ids_at(s, 0, "GlimmerContext.forward")?;
        let images = if matches!(s.arg(1), Value::Undefined) {
            None
        } else {
            let tensor = super::convert::arg_tensor(s, 1, "GlimmerContext.forward embeddings")?;
            let offset = arg_usize(s, 2, "GlimmerContext.forward offset")?;
            let length = arg_usize(s, 3, "GlimmerContext.forward length")?;
            if length != ids.len()
                || offset
                    .checked_add(length)
                    .is_none_or(|end| end > tensor.dims().first().copied().unwrap_or(0))
            {
                return Err(Fail::Range("Glimmer image range outside its embeddings".into()));
            }
            let t = tensor
                .as_candle()
                .ok_or_else(|| Fail::Type("Glimmer image requires a Candle tensor".into()))?;
            Some(t.narrow(0, offset, length).map_err(|e| Fail::Error(e.to_string()))?)
        };
        let logits = sequence(s)?.with(false, |m, st| {
            Ok(m.forward_with(&mut st.ctx, &ids, false, images.as_ref())?)
        })?;
        wrap_logits(s, ml, logits)
    })?;
    func(context, ml, &c, "step", 3, |s, _| {
        let anchor = u32::try_from(arg_usize(s, 0, "GlimmerContext.step anchor")?)
            .map_err(|_| Fail::Range("GlimmerContext.step token out of range".into()))?;
        let o = opts_at(s, 1)?;
        let opts = super::generate::sample_options(s, o.as_ref())?;
        let drafts = draft_count(s, o.as_ref())?;
        let history = ids_at(s, 2, "GlimmerContext.step history")?;
        let ids = sequence(s)?.with(false, |m, st| {
            Ok(m.step(&mut st.ctx, anchor, drafts, &opts, &history, &mut st.rng)?)
        })?;
        value_array(s, ids.into_iter().map(|id| Value::from(id as f64)).collect())
    })?;
    Ok(())
}
