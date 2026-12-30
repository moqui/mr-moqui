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

//! Conversion between context-stack values and quickjs-oxide values, as the QuickJS bindings convert
//! (`script/runtime/convert.rs`): null, booleans, numbers (an `I64` an integer where it fits, an error past the safe
//! range), text, timestamps and dates as their text, lists and maps converted on read, a Set as the stack holds one,
//! bytes as a `Uint8Array`, decimals and entity values as host objects. A host object the oxide bindings do not have
//! yet (a find, an entity list, an upload) and a tools map pass through as opaque objects whose members fall back; a
//! Set from the stack is [`Conv::Unsupported`]: the run falls back to QuickJS.

use moqui_lib::object::{HostObject, Value as HostValue, WrapMark, WRAP_KEY};
use quickjs_oxide::engine::api::core::{
    DataRef, InitValue, Js, JsString, ObjectRef, PropertyKey, RuntimeError, TypedArrayKind, Value,
};

use super::decimal::OxDecimal;
use super::engine::OxideEngine;
use crate::script::runtime::{has_special_key, too_many_values, MAX_VALUES, SAFE_INTEGER, SET_KEY, TOO_DEEP};

/// How deep a host value may nest when it becomes a script value, and a script value when it becomes a host value
/// (the QuickJS bindings' limits).
const MAX_HOST_NESTING: usize = crate::script::runtime::MAX_NESTING + 56;
const MAX_NESTING: usize = crate::script::runtime::MAX_NESTING;
/// The error for a function where a value is held (a `set` into the context, a service parameter).
pub(super) const NOT_A_VALUE_FUNCTION: &str = "a function cannot be kept as a value";

/// The longest array read with no look at how many elements it has, and the most room made for one ahead of them.
const HOLES_MAX: u32 = 65_536;

/// Why a conversion did not give a value.
pub(super) enum Conv {
    /// The engine failed or a script it ran threw.
    Js(RuntimeError),
    /// Something the oxide bindings do not have yet: the run falls back to QuickJS.
    Unsupported(&'static str),
    /// A value that does not convert, with the QuickJS bindings' message.
    Error(String),
}

impl From<RuntimeError> for Conv {
    fn from(err: RuntimeError) -> Self {
        Conv::Js(err)
    }
}

impl From<quickjs_oxide::engine::api::core::JsStringError> for Conv {
    fn from(err: quickjs_oxide::engine::api::core::JsStringError) -> Self {
        Conv::Js(RuntimeError::from(err))
    }
}

/// A property key for `name`.
pub(super) fn key(name: &str) -> Result<PropertyKey, Conv> {
    Ok(PropertyKey::from_js_string(JsString::try_from_utf8(name)?))
}

/// The property key of a literal name the bindings read often (`length`, a node literal's fields), made once per
/// thread: a key is the engine API's own string, not a runtime's.
pub(super) fn static_key(name: &'static str) -> Result<PropertyKey, quickjs_oxide::engine::api::core::JsStringError> {
    thread_local! {
        static KEYS: std::cell::RefCell<Vec<(&'static str, PropertyKey)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    KEYS.with(|keys| {
        if let Some((_, found)) = keys.borrow().iter().find(|(kept, _)| *kept == name) {
            return Ok(found.clone());
        }
        let made = PropertyKey::from_js_string(JsString::try_from_utf8(name)?);
        keys.borrow_mut().push((name, made.clone()));
        Ok(made)
    })
}

/// Whether `text` is `name`, compared by code unit with no copy.
pub(super) fn text_is(text: &JsString, name: &str) -> bool {
    text.eq_str(name)
}

/// The text of a string, for a bare name or a field name an exotic hook reads: a short one without an allocation.
pub(super) struct KeyText {
    inline: [u8; 64],
    len: usize,
    heap: Option<String>,
}

impl std::ops::Deref for KeyText {
    type Target = str;

    fn deref(&self) -> &str {
        match &self.heap {
            Some(text) => text,
            None => std::str::from_utf8(&self.inline[..self.len]).unwrap_or_default(),
        }
    }
}

/// [`KeyText`] of `text`, as `to_utf8_lossy` gives it.
pub(super) fn text_of(text: &JsString) -> KeyText {
    let mut out = KeyText {
        inline: [0; 64],
        len: 0,
        heap: None,
    };
    for decoded in char::decode_utf16(text.utf16_units()) {
        let ch = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
        if let Some(heap) = &mut out.heap {
            heap.push(ch);
            continue;
        }
        let width = ch.len_utf8();
        if out.len + width <= out.inline.len() {
            ch.encode_utf8(&mut out.inline[out.len..]);
            out.len += width;
        } else {
            let mut heap = String::with_capacity(out.len * 2 + width);
            heap.push_str(std::str::from_utf8(&out.inline[..out.len]).unwrap_or_default());
            heap.push(ch);
            out.heap = Some(heap);
        }
    }
    out
}

pub(super) fn text(value: &str) -> Result<Value, Conv> {
    Ok(Value::String(JsString::try_from_utf8(value)?))
}

/// A host value as an oxide value.
pub(super) fn to_js<J: Js>(js: &mut J, engine: &OxideEngine, value: &HostValue) -> Result<Value, Conv> {
    to_js_at(js, engine, value, 0)
}

fn to_js_at<J: Js>(js: &mut J, engine: &OxideEngine, value: &HostValue, depth: usize) -> Result<Value, Conv> {
    Ok(match value {
        HostValue::Null => Value::Null,
        HostValue::Bool(flag) => Value::Bool(*flag),
        HostValue::String(text) => Value::String(JsString::try_from_utf8(text)?),
        HostValue::I32(number) => Value::Int(*number),
        HostValue::I64(number) => match i32::try_from(*number) {
            Ok(small) => Value::Int(small),
            Err(_) if number.unsigned_abs() > SAFE_INTEGER.unsigned_abs() => {
                return Err(Conv::Error(
                    "integer is too large for a script number; it would lose precision".to_string(),
                ))
            }
            #[allow(clippy::cast_precision_loss)]
            Err(_) => Value::Float(*number as f64),
        },
        HostValue::F64(number) => Value::Float(*number),
        HostValue::Decimal(_) => {
            Value::Object(js.new_host_object(OxDecimal { inner: value.clone() }, Some(&engine.protos.decimal))?)
        }
        HostValue::Timestamp(_) | HostValue::Date(_) | HostValue::Time(_) => {
            text(&crate::script::runtime::temporal_text(value))?
        }
        HostValue::List(items) => {
            if depth >= MAX_HOST_NESTING {
                return Err(Conv::Error(TOO_DEEP.to_string()));
            }
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(to_init(js, engine, item, depth + 1)?);
            }
            Value::Object(js.new_array_from_inits(&values)?)
        }
        HostValue::Map(entries) => {
            if depth >= MAX_HOST_NESTING {
                return Err(Conv::Error(TOO_DEEP.to_string()));
            }
            // the names treated apart all start `__`: a map without one skips their lookups
            let special = has_special_key(entries);
            if special {
                // A tools object keeps its data on the stack and gets its methods back from the tools shim's wrapper: its
                // entries converted, then `__moquiWrap(name, object)`, which sets the mark in the place kept for it. Only
                // a mark host code made makes one ([`WrapMark`]): a map with another value under that key is data.
                if let Some(name) = WrapMark::of(entries) {
                    if let Some(wrap) = engine.tools_wrap() {
                        let object = js.new_object()?;
                        for (key, item) in entries {
                            let item = if key == WRAP_KEY {
                                Value::Null
                            } else {
                                to_js_at(js, engine, item, depth + 1)?
                            };
                            js.set_property(&object, &engine.key(key)?, item)?;
                        }
                        return Ok(js.call(wrap, Value::Undefined, &[text(name)?, Value::Object(object)])?);
                    }
                    // a runtime still starting: it passes through as itself, and a read of its members falls back
                    return Ok(Value::Object(js.new_host_exotic(
                        super::names::OpaqueTarget(HostObject::new(value.clone())),
                        &engine.protos.opaque,
                        Some(&engine.protos.object_prototype),
                    )?));
                }
                // A Set the stack holds stays QuickJS's for now: its `add` and `delete` change it in place, and an oxide
                // copy would not be written back (the static check lets `add` through, for decimals).
                if entries.len() == 1 && entries.contains_key(SET_KEY) {
                    // a Set read by name is tracked as a list or map is, and written back at a flush
                    let items = match entries.get(SET_KEY) {
                        Some(HostValue::List(items)) => items.as_slice(),
                        _ => &[],
                    };
                    let mut values = Vec::with_capacity(items.len());
                    for item in items {
                        values.push(to_js_at(js, engine, item, depth + 1)?);
                    }
                    let array = js.new_array_from_values(values)?;
                    return Ok(js.construct(&engine.protos.set, &[Value::Object(array)])?);
                }
            }
            // made in one step, as an object literal makes its properties; `__proto__` is a name that [[Set]]s the
            // prototype instead
            if !special || !entries.contains_key("__proto__") {
                let mut made = Vec::with_capacity(entries.len());
                for (name, item) in entries {
                    made.push((engine.key(name)?, to_init(js, engine, item, depth + 1)?));
                }
                return Ok(Value::Object(js.new_object_from(&made)?));
            }
            let object = js.new_object()?;
            for (name, item) in entries {
                let item = to_js_at(js, engine, item, depth + 1)?;
                js.set_property(&object, &engine.key(name)?, item)?;
            }
            Value::Object(object)
        }
        HostValue::Bytes(bytes) => {
            let buffer = js.new_array_buffer(bytes)?;
            Value::Object(js.new_typed_array(TypedArrayKind::Uint8, &buffer, 0, Some(bytes.len()))?)
        }
        HostValue::Object(object) => object_to_js(js, engine, object)?,
    })
}

/// A host value as what an object's property or an array's element is made from: text as itself, made a string in
/// one copy, else [`to_js_at`].
fn to_init<'a, J: Js>(
    js: &mut J,
    engine: &OxideEngine,
    value: &'a HostValue,
    depth: usize,
) -> Result<InitValue<'a>, Conv> {
    match value {
        // a plain list or map nested in another is made in the same crossing, with no handle of its own
        HostValue::List(items) if depth < MAX_HOST_NESTING => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(to_init(js, engine, item, depth + 1)?);
            }
            Ok(InitValue::Array(values))
        }
        HostValue::Map(entries) if depth < MAX_HOST_NESTING && !has_special_key(entries) => {
            let mut made = Vec::with_capacity(entries.len());
            for (name, item) in entries {
                made.push((engine.key(name)?, to_init(js, engine, item, depth + 1)?));
            }
            Ok(InitValue::Object(made))
        }
        HostValue::String(text) => {
            if text.len() > JsString::MAX_LEN {
                // the cap as `JsString::try_from_utf8` checks it, in UTF-16 units
                JsString::try_from_utf8(text)?;
            }
            Ok(InitValue::Text(text))
        }
        _ => Ok(InitValue::Value(to_js_at(js, engine, value, depth)?)),
    }
}

fn object_to_js<J: Js>(js: &mut J, engine: &OxideEngine, object: &HostObject) -> Result<Value, Conv> {
    if let Some(value) = super::bind::entities::object_to_js(js, engine, object)? {
        return Ok(value);
    }
    if let Some(tool) = object.downcast::<crate::native::ToolHandle>() {
        let prototype = engine.protos.object_prototype.clone();
        return Ok(Value::Object(super::bind::tool::tool_object(
            js,
            &engine.protos.tools,
            tool,
            Some(&prototype),
        )?));
    }
    // Any other host object (an upload, a stream, an entity list, a find) passes through a script as itself, as on
    // QuickJS: a host call's result that holds one converts, and goes back to the host as it came. Only a read of its
    // members falls back (`names::OpaqueValues`), so a run fails only when it uses one.
    Ok(Value::Object(js.new_host_exotic(
        super::names::OpaqueTarget(object.clone()),
        &engine.protos.opaque,
        Some(&engine.protos.object_prototype),
    )?))
}

/// An oxide value as a host value; an error for one that cannot be held (a function, a symbol, a cyclic value).
pub(super) fn to_host<J: Js>(js: &mut J, engine: &OxideEngine, value: &Value) -> Result<HostValue, Conv> {
    to_host_in(js, engine, value, &mut Walk::default())
}

/// What gives a find its conditions as a host value: [`to_host`], and a script `Map`, the value itself or an item of its
/// list, as the map of its entries. The host knows no `Map`, so anywhere else it is a map with none of them.
pub(super) fn conditions_to_host<J: Js>(js: &mut J, engine: &OxideEngine, value: &Value) -> Result<HostValue, Conv> {
    let mut converted = to_host(js, engine, value)?;
    let Value::Object(object) = value else {
        return Ok(converted);
    };
    match &mut converted {
        HostValue::Map(_) => {
            if let Some(entries) = map_entries(js, engine, object)? {
                return Ok(entries);
            }
        }
        HostValue::List(items) => {
            for (index, item) in (0u32..).zip(items.iter_mut()) {
                if !matches!(item, HostValue::Map(_)) {
                    continue;
                }
                if let Value::Object(object) = js.get_property(object, &PropertyKey::index(index))? {
                    if let Some(entries) = map_entries(js, engine, &object)? {
                        *item = entries;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(converted)
}

/// The entries of a script `Map`; `None` for any other object. A key that is no text is an error: it names no field.
fn map_entries<J: Js>(js: &mut J, engine: &OxideEngine, object: &ObjectRef) -> Result<Option<HostValue>, Conv> {
    let prototype = js.get_prototype_of(object)?;
    if prototype.as_ref() == Some(&engine.protos.object_prototype)
        || !reaches(js, prototype, &engine.protos.map_prototype)?
    {
        return Ok(None);
    }
    let pairs = js.call(
        &engine.protos.array_from,
        Value::Undefined,
        &[Value::Object(object.clone())],
    )?;
    let HostValue::List(pairs) = to_host(js, engine, &pairs)? else {
        return Ok(None);
    };
    let mut entries = indexmap::IndexMap::default();
    for pair in pairs {
        let HostValue::List(pair) = pair else { continue };
        let mut pair = pair.into_iter();
        let (Some(HostValue::String(name)), Some(value)) = (pair.next(), pair.next()) else {
            return Err(Conv::Error(
                "a Map of conditions has a key that is not a field's name".to_string(),
            ));
        };
        entries.insert(name, value);
    }
    Ok(Some(HostValue::Map(entries)))
}

/// A value that is not an object as a host value.
fn scalar_to_host(value: &Value) -> Result<HostValue, Conv> {
    Ok(match value {
        Value::Undefined | Value::Null => HostValue::Null,
        Value::Bool(flag) => HostValue::Bool(*flag),
        Value::Int(number) => HostValue::I32(*number),
        Value::Float(number) => {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            if number.fract() == 0.0 && number.abs() <= SAFE_INTEGER as f64 {
                return Ok(HostValue::I64(*number as i64));
            }
            HostValue::F64(*number)
        }
        Value::String(text) => HostValue::String(text.to_utf8_lossy()),
        Value::BigInt(_) | Value::Symbol(_) => return Err(Conv::Error("cannot convert this value".to_string())),
        Value::Object(_) => return Err(Conv::Error("an object is not a scalar".to_string())),
    })
}

fn to_host_in<J: Js>(js: &mut J, engine: &OxideEngine, value: &Value, walk: &mut Walk) -> Result<HostValue, Conv> {
    let Value::Object(object) = value else {
        return scalar_to_host(value);
    };
    // a plain array or object, read in one step: none of the checks below would take it. Text is copied once from
    // where it lies, a scalar converted there; the objects after, in their places.
    let mut list = Vec::new();
    let mut deferred = Vec::new();
    let mut failed = None;
    let visited = js.visit_dense_array(object, &mut |element| {
        match element {
            DataRef::Text(text) => list.push(HostValue::String(text.to_string_lossy())),
            DataRef::Value(Value::Object(item)) => {
                deferred.push((list.len(), item));
                list.push(HostValue::Null);
            }
            DataRef::Value(item) => match scalar_to_host(&item) {
                Ok(converted) => list.push(converted),
                Err(err) => {
                    failed = Some(err);
                    return false;
                }
            },
            DataRef::Callable => {
                failed = Some(Conv::Error(NOT_A_VALUE_FUNCTION.to_string()));
                return false;
            }
        }
        true
    })?;
    if visited.is_some() {
        if let Some(err) = failed {
            return Err(err);
        }
        walk.enter(object, list.len())?;
        for (index, item) in deferred {
            let converted = to_host_in(js, engine, &Value::Object(item), walk)?;
            if let Some(slot) = list.get_mut(index) {
                *slot = converted;
            }
        }
        walk.leave();
        return Ok(HostValue::List(list));
    }
    let mut map = indexmap::IndexMap::default();
    let mut deferred = Vec::new();
    // an object with a symbol key is read by the walk below
    let visited = js.visit_plain_own_text(object, Some(&engine.protos.object_prototype), &mut |property| {
        if !property.enumerable || matches!(property.value, DataRef::Callable) {
            return true;
        }
        match property.value {
            DataRef::Text(text) => {
                map.insert(
                    property.key.to_string_lossy(),
                    HostValue::String(text.to_string_lossy()),
                );
            }
            DataRef::Value(item) => {
                deferred.push((map.len(), item));
                map.insert(property.key.to_string_lossy(), HostValue::Null);
            }
            DataRef::Callable => {}
        }
        true
    })?;
    if visited.is_some() {
        walk.enter(object, map.len())?;
        for (index, item) in &deferred {
            let converted = to_host_in(js, engine, item, walk)?;
            if let Some((_, slot)) = map.get_index_mut(*index) {
                *slot = converted;
            }
        }
        walk.leave();
        return Ok(HostValue::Map(map));
    }
    if js.as_callable(object)?.is_some() {
        return Err(Conv::Error(NOT_A_VALUE_FUNCTION.to_string()));
    }
    if let Some(decimal) = js.host_data::<OxDecimal>(object)? {
        return Ok(decimal.inner.clone());
    }
    if super::context::is_stack(js, object)? {
        return super::context::combined_map(js);
    }
    if let Some(tool) = js.host_data::<std::sync::Arc<crate::native::ToolHandle>>(object)? {
        return Ok(HostValue::Object(HostObject(std::sync::Arc::clone(&tool) as _)));
    }
    if let Some(opaque) = js.host_data::<super::names::OpaqueTarget>(object)? {
        // a tools object passed through is the stack's value it was made from
        if let Some(held) = opaque.0.downcast::<HostValue>() {
            return Ok((*held).clone());
        }
        return Ok(HostValue::Object(opaque.0.clone()));
    }
    if let Some(host) = super::bind::entities::object_to_host(js, object)? {
        return Ok(host);
    }
    if js.is_array_object(object)? {
        let length = js.get_property(object, &static_key("length")?)?;
        let length = js.to_number(&length)?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let length = length as u32;
        // the length is the script's word: a dense array was read above, so one this long with fewer elements than half
        // of it is holes, which would each be a value here (SEC-SCR-201)
        if length > HOLES_MAX && js.own_property_keys(object)?.len() < length as usize / 2 {
            return Err(Conv::Error(format!(
                "an array of length {length} that is mostly empty cannot be kept as a value"
            )));
        }
        walk.enter(object, length as usize)?;
        let mut items = Vec::with_capacity(length.min(HOLES_MAX) as usize);
        for index in 0..length {
            let item = js.get_property(object, &PropertyKey::index(index))?;
            items.push(to_host_in(js, engine, &item, walk)?);
        }
        walk.leave();
        return Ok(HostValue::List(items));
    }
    let prototype = js.get_prototype_of(object)?;
    let plain = prototype.as_ref() == Some(&engine.protos.object_prototype);
    if !plain {
        if let Some(converted) = class_to_host(js, engine, object, prototype.as_ref())? {
            return Ok(converted);
        }
    }
    if !plain && is_set(js, engine, prototype)? {
        walk.enter(object, 1)?;
        let items = js.call(
            &engine.protos.array_from,
            Value::Undefined,
            &[Value::Object(object.clone())],
        )?;
        let mut map = indexmap::IndexMap::default();
        map.insert(SET_KEY.to_string(), to_host_in(js, engine, &items, walk)?);
        walk.leave();
        return Ok(HostValue::Map(map));
    }
    // A method of the object is not data, so it is left out, as the QuickJS conversion leaves it out; the own
    // enumerable string keys in their order, as QuickJS lists them.
    let keys = js.own_property_keys(object)?;
    walk.enter(object, keys.len())?;
    let mut map = indexmap::IndexMap::with_capacity_and_hasher(keys.len(), Default::default());
    for property in keys {
        if property.as_symbol().is_some() {
            continue;
        }
        let enumerable = js
            .get_own_property(object, &property)?
            .is_some_and(|descriptor| descriptor.enumerable());
        if !enumerable {
            continue;
        }
        let Some(name) = property.to_js_string() else {
            continue;
        };
        let item = js.get_property(object, &property)?;
        if let Value::Object(inner) = &item {
            if js.as_callable(inner)?.is_some() {
                continue;
            }
        }
        map.insert(name.to_utf8_lossy(), to_host_in(js, engine, &item, walk)?);
    }
    walk.leave();
    Ok(HostValue::Map(map))
}

/// Where a conversion to a host value is.
#[derive(Default)]
pub(super) struct Walk {
    /// The lists and objects above the value.
    path: Vec<ObjectRef>,
    /// How many values the lists and objects entered so far hold, an object entered twice counted twice.
    values: usize,
}

impl Walk {
    /// Go into `object`, which holds `values` items or entries. A cycle or a value nested past [`MAX_NESTING`] is an
    /// error, and so is one of more than [`MAX_VALUES`] in all.
    fn enter(&mut self, object: &ObjectRef, values: usize) -> Result<(), Conv> {
        if self.path.len() >= MAX_NESTING || self.path.contains(object) {
            return Err(Conv::Error(TOO_DEEP.to_string()));
        }
        self.count(values)?;
        self.path.push(object.clone());
        Ok(())
    }

    pub(super) fn count(&mut self, values: usize) -> Result<(), Conv> {
        self.values = self.values.saturating_add(values);
        if self.values > MAX_VALUES {
            return Err(Conv::Error(too_many_values()));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.path.pop();
    }
}

/// Bytes of a `Uint8Array` or an `ArrayBuffer`, or a `Date`'s time stamp; `None` for an object that converts by its
/// properties.
fn class_to_host<J: Js>(
    js: &mut J,
    engine: &OxideEngine,
    object: &ObjectRef,
    prototype: Option<&ObjectRef>,
) -> Result<Option<HostValue>, Conv> {
    if let Some(view) = js.typed_array_view(object)? {
        if view.kind != TypedArrayKind::Uint8 {
            return Ok(None);
        }
        let Some(length) = view.length else {
            return Ok(None);
        };
        let bytes = js.array_buffer_to_vec(&view.buffer)?;
        let end = (view.byte_offset + length).min(bytes.len());
        let start = view.byte_offset.min(end);
        return Ok(Some(HostValue::Bytes(bytes[start..end].to_vec())));
    }
    if js.array_buffer_len(object)?.is_some() {
        return Ok(Some(HostValue::Bytes(js.array_buffer_to_vec(object)?)));
    }
    if prototype.is_some() && reaches(js, prototype.cloned(), &engine.protos.date_prototype)? {
        // the intrinsic getTime reads the time; an object that only inherits from Date.prototype has none
        if let Ok(millis) = js.call(&engine.protos.date_get_time, Value::Object(object.clone()), &[]) {
            if let Some(millis) = millis.as_number().filter(|millis| millis.is_finite()) {
                #[allow(clippy::cast_possible_truncation)]
                let millis = HostValue::I64(millis as i64);
                return Ok(Some(moqui_lib::object::basic_convert(&millis, "Timestamp").value));
            }
        }
    }
    Ok(None)
}

fn is_set<J: Js>(js: &mut J, engine: &OxideEngine, prototype: Option<ObjectRef>) -> Result<bool, Conv> {
    reaches(js, prototype, &engine.protos.set_prototype)
}

/// Whether `target` is on the prototype chain from `prototype`.
fn reaches<J: Js>(js: &mut J, mut prototype: Option<ObjectRef>, target: &ObjectRef) -> Result<bool, Conv> {
    let mut steps = 0;
    while let Some(current) = prototype {
        if current == *target {
            return Ok(true);
        }
        steps += 1;
        if steps > 32 {
            return Ok(false);
        }
        prototype = js.get_prototype_of(&current)?;
    }
    Ok(false)
}

/// Whether an oxide value is true for a condition: JavaScript's truth, as the QuickJS path's `js_truthy`.
pub(super) fn truthy(value: &Value) -> bool {
    value.to_boolean()
}
