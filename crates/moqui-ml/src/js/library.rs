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

//! Shared libraries of model scripts (plans/archive/Machine-Learning.md §2.1.3, Shared libraries):
//! `ec.ml.require(name)` loads
//! `<root>/<name>` from the first of `MlEnv::lib_roots` that has it (a component's `ml/`, so
//! `require('lib/transformer.js')`), runs it as a script module whose value is an object (`({ ... })`, the shape of a
//! model script), and caches that value per runtime by resolved path. The name is a plain relative path; the file must
//! resolve inside its root (symlinks followed). A library may require others; a cycle is an error.
//!
//! A root may be pinned ([`pin_libraries`]: the standalone helper's copy of the scripts its binary carries,
//! plans/Candle-Vulkan.md §6 RH3): a library from it runs only when the bytes read are the pinned SHA-256 of its name,
//! and a name not pinned there is refused. The server pins nothing.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use sha2::{Digest, Sha256};

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::arg_string;
use super::{func, Fail, Ml, Res};

/// The pinned roots, canonical, each with its files' SHA-256 (lower-case hex) by path relative to it (`/`-separated).
static PINNED: Mutex<Vec<(PathBuf, BTreeMap<String, String>)>> = Mutex::new(Vec::new());

/// Pins the libraries of `root` in this process: a library required from it runs only when its bytes are `pins`'
/// SHA-256 of its relative path (`lib/transformer.js`), and a name `pins` does not hold is refused. Pinning a root
/// again replaces its pins.
///
/// # Errors
///
/// `root` does not resolve.
pub fn pin_libraries(root: &Path, pins: BTreeMap<String, String>) -> std::io::Result<()> {
    let root = root.canonicalize()?;
    let mut pinned = PINNED.lock().unwrap_or_else(PoisonError::into_inner);
    pinned.retain(|(at, _)| *at != root);
    pinned.push((root, pins));
    Ok(())
}

/// Refuses `bytes`, read from `path` in the canonical `root`, when `root` is pinned and they are not its pin.
fn check_pin(root: &Path, path: &Path, bytes: &[u8]) -> Res<()> {
    let pinned = PINNED.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((_, pins)) = pinned.iter().find(|(at, _)| at == root) else {
        return Ok(());
    };
    let relative: Vec<String> = path
        .strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_string())
        .collect();
    let relative = relative.join("/");
    let actual: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    match pins.get(&relative) {
        Some(pin) if pin.eq_ignore_ascii_case(&actual) => Ok(()),
        Some(_) => Err(Fail::Error(format!(
            "require: {} is not the library pinned for {relative} (SHA-256 {actual}); it is not run",
            path.display()
        ))),
        None => Err(Fail::Error(format!(
            "require: {relative} is not one of the libraries pinned in {}; it is not run",
            root.display()
        ))),
    }
}

/// The library file `name` names: the first root holding it, canonical, inside that root; and the root, canonical.
fn find(ml: &Ml, name: &str) -> Res<(PathBuf, PathBuf)> {
    let rel = Path::new(name);
    let plain = !name.is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain {
        return Err(Fail::Type(format!(
            "require: '{name}' must be a relative path of plain names (no '..', '.', or root)"
        )));
    }
    for root in &ml.env.lib_roots {
        let candidate = root.join(rel);
        if !candidate.is_file() {
            continue;
        }
        let root = root.canonicalize().map_err(|e| crate::Error::Io {
            path: root.clone(),
            source: e,
        })?;
        let real = candidate.canonicalize().map_err(|e| crate::Error::Io {
            path: candidate.clone(),
            source: e,
        })?;
        crate::weights::check_root(&real, Some(&root))?;
        return Ok((real, root));
    }
    let roots: Vec<String> = ml.env.lib_roots.iter().map(|r| r.display().to_string()).collect();
    Err(Fail::Error(format!(
        "require: no library '{name}' in [{}]",
        roots.join(", ")
    )))
}

fn require(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let name = arg_string(s, 0, "require")?;
    let (path, root) = find(ml, &name)?;
    let cached = ml
        .libraries
        .borrow()
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, v)| v.clone());
    match cached {
        Some(Some(value)) => return Ok(value),
        Some(None) => {
            return Err(Fail::Error(format!(
                "require: '{name}' requires itself through its libraries"
            )))
        }
        None => {}
    }
    let bytes = std::fs::read(&path).map_err(|e| crate::Error::Io {
        path: path.clone(),
        source: e,
    })?;
    // the bytes that run are the ones checked
    check_pin(&root, &path, &bytes)?;
    let source =
        String::from_utf8(bytes).map_err(|e| Fail::Error(format!("require: {} is not UTF-8: {e}", path.display())))?;
    ml.libraries.borrow_mut().push((path.clone(), None));
    let result = s.eval_with_filename(&source, &path.display().to_string());
    let forget = |ml: &Ml| ml.libraries.borrow_mut().retain(|(p, _)| *p != path);
    let value = match result {
        Ok(v) => v,
        Err(e) => {
            forget(ml);
            return Err(Fail::Js(e));
        }
    };
    if !matches!(value, Value::Object(_)) {
        forget(ml);
        return Err(Fail::Type(format!(
            "require: '{name}' does not give an object: write it as ({{ ... }})"
        )));
    }
    for entry in ml.libraries.borrow_mut().iter_mut() {
        if entry.0 == path {
            entry.1 = Some(value.clone());
        }
    }
    Ok(value)
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "require", 1, require)
}
