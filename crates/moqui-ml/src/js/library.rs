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
//! plans/archive/Candle-Vulkan.md §6 RH3), by the path the lib roots name it with: a library from it runs only when the bytes
//! read are the pinned SHA-256 of its name, a name not pinned there is refused, and so is every library of it once the
//! root resolves somewhere other than where it did when it was pinned (a link on its path changed). The server pins
//! nothing.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, Value};

use super::convert::arg_string;
use super::{func, Fail, Ml, Res};

/// A pinned root: the path the lib roots name it with, where it resolved when pinned, and its files' SHA-256
/// (lower-case hex) by path relative to it (`/`-separated).
struct Pinned {
    root: PathBuf,
    real: PathBuf,
    pins: Arc<BTreeMap<String, String>>,
}

static PINNED: Mutex<Vec<Pinned>> = Mutex::new(Vec::new());

/// Pins the libraries of `root` in this process, as the lib roots name it: a library required from it runs only when
/// its bytes are `pins`' SHA-256 of its relative path (`lib/transformer.js`), a name `pins` does not hold is refused,
/// and while `root` resolves anywhere but where it does now nothing of it runs. Pinning a root again replaces its pins.
///
/// # Errors
///
/// `root` does not resolve.
pub fn pin_libraries(root: &Path, pins: BTreeMap<String, String>) -> std::io::Result<()> {
    let real = root.canonicalize()?;
    let mut pinned = PINNED.lock().unwrap_or_else(PoisonError::into_inner);
    pinned.retain(|at| at.root != root);
    pinned.push(Pinned {
        root: root.to_path_buf(),
        real,
        pins: Arc::new(pins),
    });
    Ok(())
}

/// The pins of lib root `root` (as named) and where it resolved when pinned, if it is pinned.
fn pinned(root: &Path) -> Option<(PathBuf, Arc<BTreeMap<String, String>>)> {
    let pinned = PINNED.lock().unwrap_or_else(PoisonError::into_inner);
    let at = pinned.iter().find(|at| at.root == root)?;
    Some((at.real.clone(), Arc::clone(&at.pins)))
}

/// Refuses `bytes`, read from `path` in the canonical `root`, when they are not `pins`' pin of it (with `pins`).
fn check_pin(root: &Path, path: &Path, bytes: &[u8], pins: Option<&BTreeMap<String, String>>) -> Res<()> {
    let Some(pins) = pins else {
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

/// A library found: its file, canonical; its root, canonical; and the root's pins when it is pinned.
struct Found {
    path: PathBuf,
    root: PathBuf,
    pins: Option<Arc<BTreeMap<String, String>>>,
}

/// The library file `name` names: the first root holding it, canonical, inside that root. A pinned root that resolves
/// elsewhere than when it was pinned is refused.
fn find(ml: &Ml, name: &str) -> Res<Found> {
    let rel = Path::new(name);
    let plain = !name.is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain {
        return Err(Fail::Type(format!(
            "require: '{name}' must be a relative path of plain names (no '..', '.', or root)"
        )));
    }
    for root in &ml.env.lib_roots {
        let candidate = root.join(rel);
        let pins = pinned(root);
        // a pinned root is resolved first: one that moved refuses at once, never falling through to a later root
        if pins.is_none() && !candidate.is_file() {
            continue;
        }
        let named = root;
        let root = root.canonicalize().map_err(|e| crate::Error::Io {
            path: root.clone(),
            source: e,
        })?;
        if let Some((real, _)) = &pins {
            if root != *real {
                return Err(Fail::Error(format!(
                    "require: {} resolves to {} now, not {} as when its libraries were pinned; '{name}' is not run",
                    named.display(),
                    root.display(),
                    real.display()
                )));
            }
        }
        if !candidate.is_file() {
            continue;
        }
        let real = candidate.canonicalize().map_err(|e| crate::Error::Io {
            path: candidate.clone(),
            source: e,
        })?;
        crate::weights::check_root(&real, Some(&root))?;
        return Ok(Found {
            path: real,
            root,
            pins: pins.map(|(_, pins)| pins),
        });
    }
    let roots: Vec<String> = ml.env.lib_roots.iter().map(|r| r.display().to_string()).collect();
    Err(Fail::Error(format!(
        "require: no library '{name}' in [{}]",
        roots.join(", ")
    )))
}

fn require(s: &mut Scope<'_>, ml: &Ml) -> Res<Value> {
    let name = arg_string(s, 0, "require")?;
    let Found { path, root, pins } = find(ml, &name)?;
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
    check_pin(&root, &path, &bytes, pins.as_deref())?;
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
