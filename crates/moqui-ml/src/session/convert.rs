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

//! The values that cross between a session and its model script (plans/archive/Machine-Learning.md §2.1.2, rule 5;
//! §2.1.3): samples and vectors as typed arrays with one copy each way, never element by element, and the rest
//! (options, settings, messages, transcripts) as JSON-shaped values.

use quickjs_oxide::engine::api::core::{
    Context, Js, JsString, NativeErrorKind, ObjectRef, PropertyKey, RuntimeError, TypedArrayKind, Value,
};

/// How deep a value is followed when it is read as JSON.
const MAX_DEPTH: usize = 64;

/// The most elements an array from a script may claim: a `length` is the script's to set (`{length: 1e15}`,
/// `new Array(4e9)`), so it is refused past this rather than trusted.
pub(super) const MAX_ELEMENTS: usize = 16 * 1024 * 1024;

/// What is set aside before an array's elements are read: its real size grows the vector past this.
const PREALLOCATE: usize = 65536;

pub(super) type Text = String;

pub(super) fn text_error(err: RuntimeError) -> Text {
    err.to_string()
}

pub(super) fn key(name: &str) -> Result<PropertyKey, Text> {
    JsString::try_from_utf8(name)
        .map(PropertyKey::from_js_string)
        .map_err(|e| e.to_string())
}

pub(super) fn string(js: &mut impl Js, text: &str) -> Result<Value, Text> {
    let _ = js;
    JsString::try_from_utf8(text)
        .map(Value::String)
        .map_err(|e| e.to_string())
}

/// A JSON value as a JavaScript one: objects and arrays made fresh.
pub(super) fn json_to_js(js: &mut impl Js, value: &serde_json::Value) -> Result<Value, Text> {
    Ok(match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::number(n.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(s) => string(js, s)?,
        serde_json::Value::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(json_to_js(js, item)?);
            }
            Value::Object(js.new_array_from_values(values).map_err(text_error)?)
        }
        serde_json::Value::Object(map) => {
            let object = js.new_object().map_err(text_error)?;
            for (name, item) in map {
                let item = json_to_js(js, item)?;
                js.set_property(&object, &key(name)?, item).map_err(text_error)?;
            }
            Value::Object(object)
        }
    })
}

/// Texts as a JavaScript array of strings.
pub(super) fn texts_to_js(js: &mut impl Js, texts: &[String]) -> Result<Value, Text> {
    let mut values = Vec::with_capacity(texts.len());
    for text in texts {
        values.push(string(js, text)?);
    }
    Ok(Value::Object(js.new_array_from_values(values).map_err(text_error)?))
}

/// Samples as a new `Float32Array`, in one copy.
pub(crate) fn f32s_to_js(js: &mut impl Js, samples: &[f32]) -> Result<Value, Text> {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_ne_bytes()).collect();
    typed_array(js, TypedArrayKind::Float32, &bytes)
}

/// Samples as a new `Int16Array`, in one copy.
pub(super) fn i16s_to_js(js: &mut impl Js, samples: &[i16]) -> Result<Value, Text> {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_ne_bytes()).collect();
    typed_array(js, TypedArrayKind::Int16, &bytes)
}

/// A file as a `Uint8Array`.
pub(super) fn bytes_to_js(cx: &mut Context, bytes: &[u8]) -> Result<Value, Text> {
    typed_array(cx, TypedArrayKind::Uint8, bytes)
}

/// Sets `object[name]` to the files, an array of `Uint8Array`s.
pub(super) fn set_files(cx: &mut Context, object: &Value, name: &str, files: &[Vec<u8>]) -> Result<(), Text> {
    let object = object.as_object().ok_or("the options are not an object")?.clone();
    let mut list = Vec::with_capacity(files.len());
    for file in files {
        list.push(typed_array(cx, TypedArrayKind::Uint8, file)?);
    }
    let list = cx.new_array_from_values(list).map_err(text_error)?;
    cx.set_property(&object, &key(name)?, Value::Object(list))
        .map_err(text_error)?;
    Ok(())
}

/// An image from a script, `{width, height, pixels, ...}`: its RGB bytes, its sizes, and the rest of the object as JSON.
/// `stopped` is that it was ended before there were pixels, which are then none.
pub(super) fn js_image(cx: &mut Context, value: &Value) -> Result<(Vec<u8>, u32, u32, serde_json::Value), Text> {
    let object = value.as_object().ok_or("no object")?.clone();
    let pixels = get(cx, value, "pixels")?;
    // taken off, so that the rest is not made a list of millions of numbers
    cx.set_property(&object, &key("pixels")?, Value::Null)
        .map_err(text_error)?;
    let mut rest = js_to_json(cx, value)?;
    let fields = rest.as_object_mut().ok_or("no object")?;
    fields.remove("pixels");
    let mut side = |name: &str| {
        let n = fields.remove(name).and_then(|n| n.as_u64());
        n.and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("no whole {name}"))
    };
    let (width, height) = (side("width")?, side("height")?);
    let bytes = match &pixels {
        Value::Undefined | Value::Null => Vec::new(),
        _ => js_bytes(cx, &pixels)?,
    };
    let expected = (u64::from(width) * u64::from(height)).checked_mul(3);
    if !bytes.is_empty() && Some(bytes.len() as u64) != expected {
        return Err(format!("{} bytes of pixels for {width} by {height}", bytes.len()));
    }
    Ok((bytes, width, height, rest))
}

/// RGB pixels of some frames, with how many they are, their width and height.
pub(super) type Frames = (Vec<u8>, [u32; 3]);

/// The frames of a video from a script, `{pixels, frames, width, height}`: their RGB bytes, how many, and a frame's sides.
/// `None` where it has no `pixels`: another part.
pub(super) fn js_frames(js: &mut impl Js, value: &Value) -> Result<Option<Frames>, Text> {
    let pixels = get(js, value, "pixels")?;
    if matches!(pixels, Value::Undefined | Value::Null) {
        return Ok(None);
    }
    let bytes = js_bytes(js, &pixels)?;
    let mut sizes = [0; 3];
    for (size, name) in sizes.iter_mut().zip(["frames", "width", "height"]) {
        *size = match get(js, value, name)? {
            Value::Int(n) => u32::try_from(n).ok(),
            Value::Float(n) if n.fract() == 0.0 => Some(n as u32),
            _ => None,
        }
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("no whole {name}"))?;
    }
    let expected = sizes.iter().try_fold(3u64, |all, n| all.checked_mul(u64::from(*n)));
    if expected != Some(bytes.len() as u64) {
        let [frames, width, height] = sizes;
        return Err(format!(
            "{} bytes for {frames} frames of {width} by {height}",
            bytes.len()
        ));
    }
    Ok(Some((bytes, sizes)))
}

/// A `Uint8Array`'s bytes.
fn js_bytes(js: &mut impl Js, value: &Value) -> Result<Vec<u8>, Text> {
    let wrong = "pixels that are no Uint8Array";
    let object = value.as_object().ok_or(wrong)?;
    let view = js.typed_array_view(object).map_err(text_error)?.ok_or(wrong)?;
    let whole = matches!(view.kind, TypedArrayKind::Uint8 | TypedArrayKind::Uint8Clamped);
    let length = view.length.filter(|_| whole).ok_or(wrong)?;
    let start = view.byte_offset;
    js.with_array_buffer_bytes(&view.buffer, |bytes| {
        bytes.get(start..start + length).map(<[u8]>::to_vec)
    })
    .map_err(text_error)?
    .ok_or_else(|| "a typed array past its buffer".to_string())
}

fn typed_array(js: &mut impl Js, kind: TypedArrayKind, bytes: &[u8]) -> Result<Value, Text> {
    let buffer = js.new_array_buffer(bytes).map_err(text_error)?;
    let array = js.new_typed_array(kind, &buffer, 0, None).map_err(text_error)?;
    Ok(Value::Object(array))
}

/// How a typed array's elements are read as f32.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scale {
    /// Each element's value.
    Numeric,
    /// Integer PCM made [-1, 1] (an `Int16Array` divided by 32768); floats as they are.
    Pcm,
}

/// A vector from a script: a typed array (copied out of its buffer in one borrow) or an array of numbers.
pub(super) fn js_f32s(js: &mut impl Js, value: &Value, scale: Scale) -> Result<Vec<f32>, Text> {
    let Some(object) = value.as_object() else {
        return Err(format!("a {} where a Float32Array was expected", kind_of(js, value)));
    };
    if let Some(view) = js.typed_array_view(object).map_err(text_error)? {
        let Some(length) = view.length else {
            return Err("a typed array whose buffer is detached".to_string());
        };
        let start = view.byte_offset;
        let read = |bytes: &[u8]| -> Result<Vec<f32>, Text> {
            let width = match view.kind {
                TypedArrayKind::Float32 | TypedArrayKind::Int32 | TypedArrayKind::Uint32 => 4,
                TypedArrayKind::Float64 => 8,
                TypedArrayKind::Int16 | TypedArrayKind::Uint16 | TypedArrayKind::Float16 => 2,
                TypedArrayKind::Int8 | TypedArrayKind::Uint8 | TypedArrayKind::Uint8Clamped => 1,
                TypedArrayKind::BigInt64 | TypedArrayKind::BigUint64 => {
                    return Err("a BigInt typed array where numbers were expected".to_string())
                }
            };
            let end = start + length * width;
            let bytes = bytes
                .get(start..end)
                .ok_or_else(|| "a typed array past its buffer".to_string())?;
            let pcm = scale == Scale::Pcm;
            Ok(match view.kind {
                TypedArrayKind::Float32 => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_ne_bytes(*c))
                    .collect(),
                TypedArrayKind::Float64 => bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|c| f64::from_ne_bytes(*c) as f32)
                    .collect(),
                TypedArrayKind::Int16 => bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| {
                        let v = f32::from(i16::from_ne_bytes(*c));
                        if pcm {
                            v / 32768.0
                        } else {
                            v
                        }
                    })
                    .collect(),
                TypedArrayKind::Int32 => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| i32::from_ne_bytes(*c) as f32)
                    .collect(),
                TypedArrayKind::Uint32 => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_ne_bytes(*c) as f32)
                    .collect(),
                TypedArrayKind::Uint16 => bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f32::from(u16::from_ne_bytes(*c)))
                    .collect(),
                TypedArrayKind::Int8 => bytes.iter().map(|b| f32::from(*b as i8)).collect(),
                _ => {
                    return Err(format!(
                        "a {:?} typed array where a Float32Array was expected",
                        view.kind
                    ))
                }
            })
        };
        return js.with_array_buffer_bytes(&view.buffer, read).map_err(text_error)?;
    }
    if js.is_array_object(object).map_err(text_error)? {
        let length = array_length(js, object)?;
        let mut out = Vec::with_capacity(length.min(PREALLOCATE));
        for index in 0..length {
            let item = js
                .get_property(object, &PropertyKey::index(index as u32))
                .map_err(text_error)?;
            let number = item
                .as_number()
                .ok_or_else(|| format!("element {index} is not a number"))?;
            out.push(number as f32);
        }
        return Ok(out);
    }
    Err("an object where a Float32Array or an array of numbers was expected".to_string())
}

pub(super) fn array_length(js: &mut impl Js, object: &ObjectRef) -> Result<usize, Text> {
    let length = js.get_property(object, &key("length")?).map_err(text_error)?;
    let length = length
        .as_number()
        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
        .ok_or_else(|| "an array without a length".to_string())?;
    if length > MAX_ELEMENTS as f64 {
        return Err(format!(
            "an array of {length} elements, over the {MAX_ELEMENTS} the engine reads"
        ));
    }
    Ok(length as usize)
}

/// The elements of an array.
pub(super) fn js_array(js: &mut impl Js, value: &Value) -> Result<Vec<Value>, Text> {
    let object = value
        .as_object()
        .filter(|o| js.is_array_object(o).unwrap_or(false))
        .ok_or_else(|| format!("a {} where an array was expected", kind_of(js, value)))?
        .clone();
    let length = array_length(js, &object)?;
    let mut out = Vec::with_capacity(length.min(PREALLOCATE));
    for index in 0..length {
        out.push(
            js.get_property(&object, &PropertyKey::index(index as u32))
                .map_err(text_error)?,
        );
    }
    Ok(out)
}

/// A JavaScript value read as JSON: `undefined`, functions and symbols are null in arrays and left out of objects; a
/// typed array is an array of its numbers; a non-finite number is null.
pub(crate) fn js_to_json(js: &mut impl Js, value: &Value) -> Result<serde_json::Value, Text> {
    to_json(js, value, 0)
}

fn to_json(js: &mut impl Js, value: &Value, depth: usize) -> Result<serde_json::Value, Text> {
    if depth > MAX_DEPTH {
        return Err("a value nested too deep (or a cycle)".to_string());
    }
    Ok(match value {
        Value::Undefined | Value::Null | Value::Symbol(_) => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(n) => serde_json::Value::from(*n),
        Value::Float(f) => float_json(*f),
        Value::BigInt(_) => serde_json::Value::String(js.to_js_string(value).map_err(text_error)?.to_utf8_lossy()),
        Value::String(s) => serde_json::Value::String(s.to_utf8_lossy()),
        Value::Object(object) => {
            if js.as_callable(object).map_err(text_error)?.is_some() {
                return Ok(serde_json::Value::Null);
            }
            if js.typed_array_view(object).map_err(text_error)?.is_some() {
                let numbers = js_f32s(js, value, Scale::Numeric)?;
                return Ok(serde_json::Value::Array(
                    numbers.into_iter().map(|n| float_json(f64::from(n))).collect(),
                ));
            }
            if js.is_array_object(object).map_err(text_error)? {
                let items = js_array(js, value)?;
                let mut out = Vec::with_capacity(items.len().min(PREALLOCATE));
                for item in &items {
                    out.push(to_json(js, item, depth + 1)?);
                }
                return Ok(serde_json::Value::Array(out));
            }
            let mut map = serde_json::Map::new();
            for property in js.own_property_keys(object).map_err(text_error)? {
                let name = match (property.as_index(), property.to_js_string()) {
                    (Some(index), _) => index.to_string(),
                    (None, Some(name)) => name.to_utf8_lossy(),
                    (None, None) => continue,
                };
                let item = js.get_property(object, &property).map_err(text_error)?;
                if matches!(item, Value::Undefined) {
                    continue;
                }
                if let Value::Object(o) = &item {
                    if js.as_callable(o).map_err(text_error)?.is_some() {
                        continue;
                    }
                }
                map.insert(name, to_json(js, &item, depth + 1)?);
            }
            serde_json::Value::Object(map)
        }
    })
}

/// A number as JSON: an integral one as an integer (so `2.0` reads as `2`), a non-finite one as null.
fn float_json(f: f64) -> serde_json::Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        serde_json::Value::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map_or(serde_json::Value::Null, serde_json::Value::Number)
    }
}

/// A property of an object (`undefined` when the value is not an object).
pub(super) fn get(js: &mut impl Js, value: &Value, name: &str) -> Result<Value, Text> {
    match value.as_object() {
        Some(object) => js.get_property(object, &key(name)?).map_err(text_error),
        None => Ok(Value::Undefined),
    }
}

/// `typeof`, for messages.
pub(super) fn kind_of(js: &mut impl Js, value: &Value) -> String {
    match value {
        Value::Object(o) if js.is_array_object(o).unwrap_or(false) => "array".to_string(),
        Value::Null => "null".to_string(),
        other => js.type_of(other).unwrap_or_else(|_| "value".to_string()),
    }
}

/// A thrown error as `<name>: <message>` and its stack; a thrown value that is not an error as it prints.
pub(super) fn exception_text(js: &mut impl Js, err: RuntimeError) -> String {
    let RuntimeError::Exception(thrown) = err else {
        return err.to_string();
    };
    let object = thrown.as_object().cloned();
    let Some(object) = object.filter(|o| js.is_error_object(o).unwrap_or(false)) else {
        return format!("threw {}", js.print_value(&thrown).unwrap_or_default());
    };
    let mut read = |name: &str| -> Option<String> {
        match js.get_property(&object, &key(name).ok()?).ok()? {
            Value::String(text) => Some(text.to_utf8_lossy()),
            _ => None,
        }
    };
    let name = read("name").unwrap_or_else(|| "Error".to_string());
    let message = read("message").unwrap_or_default();
    let mut text = format!("{name}: {message}");
    if let Some(stack) = read("stack").filter(|s| !s.is_empty()) {
        text.push('\n');
        text.push_str(stack.trim_end());
    }
    text
}

/// A `TypeError` for a host function to throw.
pub(super) fn type_error(js: &mut impl Js, message: &str) -> RuntimeError {
    js.throw_error(NativeErrorKind::Type, message)
}
