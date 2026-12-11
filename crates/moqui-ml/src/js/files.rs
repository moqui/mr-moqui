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
//! [`MAX_BYTES`], UTF-8 only.

use std::io::Read;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef};

use super::convert::{arg_string, json_to_js};
use super::weights::{inside, resolve, root_of};
use super::{func, string, Fail, Ml, Res};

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
    Ok(())
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
