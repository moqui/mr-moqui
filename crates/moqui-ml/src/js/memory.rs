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

//! A model script's memory (plans/archive/Machine-Learning.md §2.1.4): `scope(fn)` frees every tensor made while `fn`
//! runs except those it returns (in any nesting of arrays and plain objects), as TensorFlow.js's `tidy` does; the kept
//! ones pass to the enclosing scope. `keep(x)` takes tensors out of every open scope, for state that outlives a step;
//! `dispose(x)` frees now; `memory()` counts the live tensors and their bytes. A freed tensor's storage goes at once
//! (its host object's size drops to 0); a method of it throws.

use std::collections::HashSet;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{
    CompleteOrdinaryPropertyDescriptor, Context, InitValue, JsResult, ObjectRef, Scope, Value,
};

use super::tensor::{dispose_object, TensorBox};
use super::{func, key, Fail, Ml, Res};

/// The most arrays and objects a walk visits, and how deep it goes: past either the walk fails rather than miss a
/// tensor. (Handles have no hash, so the walk's record of what it has seen is a list, kept short by this bound.)
const WALK_LIMIT: usize = 10_000;
const WALK_DEPTH: usize = 64;

/// The own data properties' values of an array or a plain object: no getter runs.
fn own_values(s: &mut Scope<'_>, o: &ObjectRef) -> Res<Vec<Value>> {
    if let Some(values) = s.dense_array_values(o)? {
        return Ok(values);
    }
    let mut out = Vec::new();
    for k in s.own_property_keys(o)? {
        if let Some(CompleteOrdinaryPropertyDescriptor::Data { value, .. }) = s.get_own_property(o, &k)? {
            out.push(value);
        }
    }
    Ok(out)
}

/// Calls `visit` for every tensor object in `value`, through arrays and plain objects.
fn walk(s: &mut Scope<'_>, value: &Value, visit: &mut dyn FnMut(&mut Scope<'_>, &ObjectRef) -> Res<()>) -> Res<()> {
    let mut seen: Vec<ObjectRef> = Vec::new();
    let mut stack = vec![(value.clone(), 0usize)];
    while let Some((v, depth)) = stack.pop() {
        let Value::Object(o) = v else { continue };
        if s.host_data::<TensorBox>(&o)?.is_some() {
            visit(s, &o)?;
            continue;
        }
        let container = s.is_array_object(&o)? || (s.is_ordinary_object(&o)? && s.as_callable(&o)?.is_none());
        if !container || seen.contains(&o) {
            continue;
        }
        if depth > WALK_DEPTH || seen.len() >= WALK_LIMIT {
            return Err(Fail::Range(format!(
                "the value nests deeper than {WALK_DEPTH} or holds more than {WALK_LIMIT} arrays and objects: \
                 return or pass tensors in a smaller structure"
            )));
        }
        seen.push(o.clone());
        for item in own_values(s, &o)? {
            stack.push((item, depth + 1));
        }
    }
    Ok(())
}

/// The datum addresses of the tensors in `value`.
fn tensors_in(s: &mut Scope<'_>, value: &Value) -> Res<HashSet<usize>> {
    let mut found = HashSet::new();
    walk(s, value, &mut |s, o| {
        if let Some(held) = s.host_data::<TensorBox>(o)? {
            found.insert(Rc::as_ptr(&held) as usize);
        }
        Ok(())
    })?;
    Ok(found)
}

fn address(s: &mut Scope<'_>, o: &ObjectRef) -> Res<Option<usize>> {
    Ok(s.host_data::<TensorBox>(o)?.map(|held| Rc::as_ptr(&held) as usize))
}

/// `scope(fn)`.
fn scope(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let f = match s.arg(0) {
        Value::Object(o) => s.as_callable(&o)?,
        _ => None,
    };
    let Some(f) = f else {
        return Err(Fail::Type("scope: argument 1 must be a function".to_string()));
    };
    ml.scopes.borrow_mut().push(Vec::new());
    let result = s.call(&f, Value::Undefined, &[]);
    let frame = ml.scopes.borrow_mut().pop().unwrap_or_default();
    match result {
        Ok(value) => {
            let kept = tensors_in(s, &value)?;
            let mut passed = Vec::new();
            for o in frame {
                match address(s, &o)? {
                    Some(a) if kept.contains(&a) => passed.push(o),
                    Some(_) => {
                        dispose_object(s, &o)?;
                    }
                    None => {}
                }
            }
            if let Some(parent) = ml.scopes.borrow_mut().last_mut() {
                parent.extend(passed);
            }
            Ok(value)
        }
        Err(e) => {
            for o in frame {
                dispose_object(s, &o)?;
            }
            Err(Fail::Js(e))
        }
    }
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "scope", 1, scope)?;
    func(context, ml, target, "dispose", 1, |s, _| {
        let value = s.arg(0);
        walk(s, &value, &mut |s, o| dispose_object(s, o).map(|_| ()))?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, target, "keep", 1, |s, ml| {
        let value = s.arg(0);
        let kept = tensors_in(s, &value)?;
        // the frames are replaced only once every tensor is looked at, so a failure leaves them as they were
        let frames: Vec<Vec<ObjectRef>> = ml.scopes.borrow().clone();
        let mut out = Vec::with_capacity(frames.len());
        for frame in frames {
            let mut left = Vec::with_capacity(frame.len());
            for o in frame {
                match address(s, &o)? {
                    Some(a) if kept.contains(&a) => {}
                    _ => left.push(o),
                }
            }
            out.push(left);
        }
        *ml.scopes.borrow_mut() = out;
        Ok(value)
    })?;
    // `synchronize(value?)`: waits until the devices of the tensors in `value` (the session's device without any) have
    // run the work queued on them, so that a time taken after it includes that work (a GPU's ops return before they
    // run); nothing on the CPU.
    func(context, ml, target, "synchronize", 1, |s, ml| {
        let value = s.arg(0);
        let mut devices: Vec<crate::tensor::Device> = Vec::new();
        walk(s, &value, &mut |s, o| {
            if let Some(held) = s.host_data::<TensorBox>(o)? {
                // each tensor's device: a second wait on one device finds nothing queued
                devices.push(held.tensor("synchronize")?.device());
            }
            Ok(())
        })?;
        if devices.is_empty() {
            devices.push(ml.env.device.clone());
        }
        for d in devices {
            d.synchronize()
                .map_err(|e| Fail::Ml(crate::Error::op("synchronize", &[], e)))?;
        }
        Ok(Value::Undefined)
    })?;
    func(context, ml, target, "memory", 0, |s, ml| {
        let entries = [
            (
                key("tensors"),
                InitValue::Value(Value::number(ml.live.tensors.get() as f64)),
            ),
            (
                key("bytes"),
                InitValue::Value(Value::number(ml.live.bytes.get() as f64)),
            ),
            (
                key("scopes"),
                InitValue::Value(Value::number(ml.scopes.borrow().len() as f64)),
            ),
            (key("calls"), InitValue::Value(Value::number(ml.calls.get() as f64))),
            (
                key("native_ms"),
                InitValue::Value(Value::number(ml.native_ns.get() as f64 / 1e6)),
            ),
        ];
        Ok(Value::Object(s.new_object_from(&entries)?))
    })?;
    Ok(())
}
