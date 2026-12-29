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

//! A model's own text files (plans/archive/Machine-Learning.md §2.1.3, "What a script can reach"): `read_text(file)`
//! and
//! `read_json(file)`, so a script's `load` reads its checkpoint's `config.json` (and the like) as the weights and the
//! tokenizer are read. Held to the model's directory as `load` and `tokenizer` are (symlinks followed), at most
//! [`MAX_BYTES`], UTF-8 only. And `read_image(bytes, {max_area, multiple})`, the pixels of an image a request came with,
//! which is no file of the model's: through the decoder of the vision models, with its limits and its permit for memory
//! (ops/qwen4/vision).

use std::io::Read;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::{arg_string, dtype_device, get_num, json_to_js, opts_at};
use super::qwen4::bytes_at;
use super::tensor::{reserve_elems, wrap};
use super::weights::{inside, resolve, root_of};
use super::{func, string, Fail, Ml, Res};
use crate::ops::qwen4::vision::prepare::{fitted, ImageLimits};
use crate::tensor::{DType, Tensor};

/// The largest file read: the catalog's own bound on a JSON or text file is 64 MiB, but a script's settings files are
/// small, and the text lands on the script's heap.
pub(crate) const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// The text of a file inside the model's directory.
fn read(ml: &Ml, name: &str, what: &str) -> Res<String> {
    root_of(ml, what)?;
    let path = inside(ml, &resolve(ml, name))?;
    let io = |e: std::io::Error| {
        Fail::Ml(crate::Error::Io {
            path: path.clone(),
            source: e,
        })
    };
    let file = std::fs::File::open(&path).map_err(io)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Fail::Range(format!(
            "{what}: {} is over the {MAX_BYTES} bytes a script may read",
            path.display()
        )));
    }
    String::from_utf8(bytes).map_err(|_| Fail::Error(format!("{what}: {} is not UTF-8 text", path.display())))
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "read_text", 1, |s, ml| {
        let name = arg_string(s, 0, "read_text")?;
        string(&read(ml, &name, "read_text")?)
    })?;
    func(context, ml, target, "read_json", 1, |s, ml| {
        let name = arg_string(s, 0, "read_json")?;
        let text = read(ml, &name, "read_json")?;
        let json: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| Fail::Error(format!("read_json: {name} is not JSON: {e}")))?;
        json_to_js(s, &json)
    })?;
    func(context, ml, target, "read_image", 2, read_image)?;
    Ok(())
}

/// A PNG, JPEG, GIF or WebP as `(1, 3, h, w)` of -1 to 1.
fn read_image(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    const WHAT: &str = "read_image";
    let opts = opts_at(s, 1)?;
    let (dtype, device) = dtype_device(s, ml, opts.as_ref())?;
    let limits = ImageLimits::default();
    let most = limits.pixels as f64;
    let whole = |n: Option<f64>, or: f64, name: &str| {
        let n = n.unwrap_or(or);
        if n >= 1.0 && n <= most && n.fract() == 0.0 {
            Ok(n as usize)
        } else {
            Err(Fail::Range(format!(
                "{WHAT}: {name} {n} is not a whole number from 1 to {most}"
            )))
        }
    };
    let area = whole(get_num(s, opts.as_ref(), "max_area")?, most, "max_area")?;
    let multiple = whole(get_num(s, opts.as_ref(), "multiple")?, 1.0, "multiple")?;
    if multiple.checked_mul(multiple).is_none_or(|least| least > area) {
        return Err(Fail::Range(format!(
            "{WHAT}: a side of {multiple} is over max_area {area}"
        )));
    }
    let bytes = bytes_at(s, 0, WHAT)?;
    let (rgb, width, height) = fitted(&bytes, &limits, area, multiple).map_err(|e| match e {
        // the request's fault, said so that it is answered as that
        crate::Error::Invalid { message, .. } => Fail::Range(format!("{}{message}", moqui_ml_proto::image::REFUSED)),
        other => Fail::Ml(other),
    })?;
    let dtype = dtype.unwrap_or(DType::F32);
    reserve_elems(s, WHAT, &[3, height, width], 4 + dtype.size_in_bytes())?;
    let t = Tensor::from_vec(rgb, (height, width, 3), &device.host())
        .and_then(|t| t.permute((2, 0, 1))?.to_dtype(DType::F32)?.affine(2.0 / 255.0, -1.0))
        .and_then(|t| t.unsqueeze(0)?.contiguous()?.to_dtype(dtype)?.to_device(&device))
        .map_err(|e| Fail::Ml(crate::Error::op(WHAT, &[], e)))?;
    wrap(s, ml, t)
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
