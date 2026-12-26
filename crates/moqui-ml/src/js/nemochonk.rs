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

//! One NemoChonk trunk and copy-on-write conversation state. The chat
//! script controls the lifetime of prefix snapshots and the sampling policy.

use quickjs_oxide::engine::api::core::{Context as JsContext, JsResult, ObjectRef, Scope, Value};
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::rc::Rc;

use super::convert::{arg_string, arg_usize, get_num, get_string, json_to_js, opts_at, value_array};
use super::qwen4::ids_at;
use super::{class, func, getter, weights, Fail, Ml, Res};
use crate::ops::nemochonk::{placement, Context, NemoChonk};
use crate::ops::Sampler;

struct Model {
    body: NemoChonk,
    plan: String,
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
// The context starts at draw two so the next token is independent of that draw, also after resuming.
fn step_rng(seed: u64) -> Sampler {
    let mut rng = Sampler::new(seed);
    rng.next_f64();
    rng
}

fn model(s: &mut Scope<'_>) -> Res<Rc<Model>> {
    s.this_host_data::<Model>()?
        .ok_or_else(|| Fail::Type("expected an ec.ml.NemoChonk".into()))
}
fn sequence(s: &mut Scope<'_>) -> Res<Rc<Sequence>> {
    s.this_host_data::<Sequence>()?
        .ok_or_else(|| Fail::Type("expected a NemoChonkContext".into()))
}

impl Sequence {
    // A prefill interrupt callback can call back into the model. Never allow re-entry on its active context.
    fn borrow(&self) -> Res<std::cell::RefMut<'_, Option<State>>> {
        self.state
            .try_borrow_mut()
            .map_err(|_| Fail::Error("NemoChonk context is busy".into()))
    }

    fn with<T>(&self, parked: bool, f: impl FnOnce(&NemoChonk, &mut State) -> Res<T>) -> Res<T> {
        let mut state = self.borrow()?;
        let state = state
            .as_mut()
            .ok_or_else(|| Fail::Error("disposed NemoChonk context".into()))?;
        if !parked && state.parked {
            return Err(Fail::Error("resume the parked NemoChonk context first".into()));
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
    let ids = ids_at(s, 0, "NemoChonkContext.prefill")?;
    let poll = match s.arg(1) {
        Value::Object(o) => s.as_callable(&o)?,
        _ => None,
    }
    .ok_or_else(|| Fail::Type("NemoChonkContext.prefill requires a polling function".into()))?;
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

pub(crate) fn install(context: &mut JsContext, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let p = ml.protos.nemochonk.clone();
    let made = p.clone();
    class(context, ml, target, "NemoChonk", 3, &p, move |s, ml| {
        let file =
            |s: &mut Scope<'_>, i| weights::inside(ml, &weights::resolve(ml, &arg_string(s, i, "NemoChonk shard")?));
        let first = file(s, 0)?;
        let mut paths = vec![first.as_path()];
        let second;
        if !super::convert::is_nullish(&s.arg(1)) {
            second = file(s, 1)?;
            paths.push(second.as_path());
        }
        let o = opts_at(s, 2)?;
        let mut settings = json!({});
        for key in [
            "max_tokens",
            "contexts",
            "prefill_chunk",
            "reserve_mb",
            "parked_mb",
            "mtp_drafts",
        ] {
            if let Some(v) = get_num(s, o.as_ref(), key)? {
                settings[key] = json!(v)
            }
        }
        for key in ["second_device", "expert_quant"] {
            if let Some(v) = get_string(s, o.as_ref(), key)? {
                settings[key] = json!(v);
            }
        }
        let (cfg, plan) = placement::plan(&settings, &ml.env.device, &ml.env.others)?;
        if let Some(why) = plan.refused {
            return Err(Fail::Error(why));
        }
        let mut gpus = Vec::new();
        if !ml.env.device.is_cpu() {
            gpus.push(
                json!({"device":plan.device,"bytes":plan.fixed+plan.device_experts,"movable":0,"steps":0,"back":0}),
            );
        }
        if let Some(name) = &plan.second_device {
            gpus.push(json!({"device":name,"bytes":plan.second_used,"movable":0,"steps":0,"back":0}));
        }
        let mapped = if crate::weights::gguf::maps(ml.env.map_weights) {
            placement::mapped(&plan, &settings)
        } else {
            0
        };
        let body = NemoChonk::load(&paths, cfg, ml.env.map_weights)?;
        let model = Model {
            body,
            plan: plan.text,
            held: json!({"gpus":gpus,"mapped_bytes":mapped}),
        };
        Ok(Value::Object(s.new_host_object_sized(model, Some(&made), 0)?))
    })?;
    func(context, ml, &p, "held", 0, |s, _| {
        let m = model(s)?;
        json_to_js(s, &m.held)
    })?;
    getter(context, ml, &p, "plan", |s, _| super::string(&model(s)?.plan))?;
    func(context, ml, &p, "tokenizer", 0, |s, ml| {
        let tokenizer = crate::tokenizer::Tokenizer::from_gguf(&model(s)?.body.metadata)?;
        Ok(Value::Object(s.new_host_object(tokenizer, Some(&ml.protos.tokenizer))?))
    })?;
    func(context, ml, &p, "meta", 1, |s, _| {
        let key = arg_string(s, 0, "NemoChonk.meta")?;
        match model(s)?.body.metadata.get(&key) {
            Some(v) => json_to_js(s, &crate::weights::gguf_value_to_json(v)),
            None => Ok(Value::Undefined),
        }
    })?;
    let c = ml.protos.nemochonk_context.clone();
    let made = c.clone();
    func(context, ml, &p, "context", 1, move |s, _| {
        let model = model(s)?;
        let rng = step_rng(arg_usize(s, 0, "NemoChonk.context seed")? as u64);
        let ctx = model.body.context();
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
        sequence(s)?.with(true, |_, st| Ok(Value::from(st.ctx.position as f64)))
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
                ctx: st.ctx.clone(),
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
            Ok(Value::from(st.ctx.bytes() as f64))
        })
    })?;
    func(context, ml, &c, "resume", 0, |s, _| {
        let seed = if matches!(s.arg(0), Value::Undefined) {
            None
        } else {
            Some(arg_usize(s, 0, "NemoChonkContext.resume seed")?)
        };
        sequence(s)?.with(true, |_, st| {
            if let Some(n) = seed {
                st.rng = step_rng(n as u64);
            }
            st.ctx.draft_count = Default::default();
            st.parked = false;
            Ok(Value::Undefined)
        })
    })?;
    func(context, ml, &c, "prefill", 2, prefill)?;

    func(context, ml, &c, "drafts", 1, |s, _| {
        let most = arg_usize(s, 0, "NemoChonkContext.drafts most")?;
        sequence(s)?.with(false, |_, st| Ok(Value::from(st.ctx.draft_count.next(most) as f64)))
    })?;
    func(context, ml, &c, "step", 3, |s, _| {
        let anchor = arg_usize(s, 0, "NemoChonkContext.step token")?;
        let anchor = u32::try_from(anchor).map_err(|_| Fail::Range("token out of range".into()))?;
        let history = ids_at(s, 1, "NemoChonkContext.step history")?;
        let o = opts_at(s, 2)?;
        let opts = super::generate::sample_options(s, o.as_ref())?;
        let drafts = get_num(s, o.as_ref(), "drafts")?.unwrap_or(0.);
        if !(0.0..=3.0).contains(&drafts) || drafts.fract() != 0. {
            return Err(Fail::Range("NemoChonk drafts must be an integer in 0..=3".into()));
        }
        let ids = sequence(s)?.with(false, |model, state| {
            Ok(model.step(&mut state.ctx, &history, anchor, &opts, &mut state.rng, drafts as usize)?)
        })?;
        value_array(s, ids.into_iter().map(|id| Value::from(id as f64)).collect())
    })?;
    Ok(())
}
