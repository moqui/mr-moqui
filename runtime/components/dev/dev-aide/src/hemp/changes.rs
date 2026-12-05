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

//! A HEMP operation's change set (plans/Dev-HEMP.md §3.2: "rewrites every link and tag the index knows, in one change
//! set"): the files it writes, creates and removes, all or none. Every file is checked before any is written (the root,
//! the confinement, the upstream lock, the text it was read at, a new file not there yet); each is then saved through
//! the save pipeline ([`crate::workspace::save_text`]) and a removed file goes last. When one fails midway (a save
//! refused, a file changed in between), the files written before it are put back as they were and nothing of the
//! operation stays.

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::audit::{self, Write};
use crate::workspace::{json_value, sha256, Context};

/// One file of a change set.
#[derive(Clone, Debug)]
pub(crate) struct FileChange {
    pub root_id: String,
    /// The path in the root.
    pub relative: String,
    /// The hash of the file as it was read; `None` for a file the change creates.
    pub base_hash: Option<String>,
    /// The new text; `None` removes the file.
    pub text: Option<String>,
    /// For a removed file, where it went (a rename): audited as a move.
    pub moved_to: Option<String>,
}

impl FileChange {
    /// A change of a file read at `base_hash`.
    pub(crate) fn update(root_id: &str, relative: &str, base_hash: &str, text: String) -> Self {
        Self {
            root_id: root_id.to_string(),
            relative: relative.to_string(),
            base_hash: Some(base_hash.to_string()),
            text: Some(text),
            moved_to: None,
        }
    }

    /// A new file.
    pub(crate) fn create(root_id: &str, relative: &str, text: String) -> Self {
        Self {
            root_id: root_id.to_string(),
            relative: relative.to_string(),
            base_hash: None,
            text: Some(text),
            moved_to: None,
        }
    }

    /// The removal of a file read at `base_hash`, moved to `moved_to` when it was renamed.
    pub(crate) fn remove(root_id: &str, relative: &str, base_hash: &str, moved_to: Option<String>) -> Self {
        Self {
            root_id: root_id.to_string(),
            relative: relative.to_string(),
            base_hash: Some(base_hash.to_string()),
            text: None,
            moved_to,
        }
    }
}

/// A file written, kept to put it back.
struct Written {
    root_id: String,
    relative: String,
    /// Its bytes before; `None` for a file the change created.
    before: Option<Vec<u8>>,
}

/// Write `changes`, all or none, into an answer: `saved` (each file's root, path and hash, or `removed`), `problems`
/// (each save's, with its file), and `restart`.
///
/// # Errors
///
/// Returns an error naming the file when a file may not be written, changed since it was read, is there already, or
/// fails to save; the files written before it are put back.
pub(crate) fn commit(context: &Context, changes: Vec<FileChange>) -> Result<moqui_core::native::Parameters, LibError> {
    // a file twice is one change too many: the later would overwrite the earlier's text
    for (index, change) in changes.iter().enumerate() {
        if changes[..index]
            .iter()
            .any(|other| other.root_id == change.root_id && other.relative == change.relative)
        {
            return Err(LibError::new(format!(
                "{} is changed twice in one operation",
                change.relative
            )));
        }
    }
    // every file checked before any is written
    let mut befores: Vec<Option<Vec<u8>>> = Vec::with_capacity(changes.len());
    for change in &changes {
        let root = context.root(&change.root_id)?;
        let resolved = context.resolve(root, &change.relative)?;
        context.may_write(root, &resolved.relative)?;
        let disk = std::fs::read(&resolved.path).ok();
        match (&change.base_hash, &disk) {
            (None, Some(_)) => {
                return Err(LibError::new(format!(
                    "{} is there already; nothing was written",
                    change.relative
                )))
            }
            (Some(_), None) => {
                return Err(LibError::new(format!(
                    "{} is not there any more; nothing was written",
                    change.relative
                )))
            }
            (Some(base), Some(bytes)) if sha256(bytes) != *base => {
                return Err(LibError::new(format!(
                    "{} changed since it was read; nothing was written",
                    change.relative
                )))
            }
            _ => {}
        }
        if let Some(text) = &change.text {
            if text.len() as u64 > context.settings.max_edit_bytes {
                return Err(LibError::new(format!(
                    "{} would be over {} bytes; nothing was written",
                    change.relative, context.settings.max_edit_bytes
                )));
            }
        }
        befores.push(disk);
    }
    // writes first, removals last: a rename's new file is there before its old one goes
    let mut order: Vec<usize> = (0..changes.len()).collect();
    order.sort_by_key(|index| changes[*index].text.is_none());
    let mut written: Vec<Written> = Vec::new();
    let mut saved: Vec<Json> = Vec::new();
    let mut problems: Vec<Json> = Vec::new();
    let mut restart = false;
    for index in order {
        let change = &changes[index];
        match write_one(context, change, &mut problems) {
            Ok((hash, restarts)) => {
                restart |= restarts;
                written.push(Written {
                    root_id: change.root_id.clone(),
                    relative: change.relative.clone(),
                    before: befores[index].clone(),
                });
                saved.push(match hash {
                    Some(hash) => json!({"rootId": change.root_id, "path": change.relative, "hash": hash}),
                    None => json!({"rootId": change.root_id, "path": change.relative, "removed": true}),
                });
            }
            Err(err) => {
                let put_back = roll_back(context, &written);
                return Err(LibError::new(format!(
                    "{}: {err}; nothing was written{put_back}",
                    change.relative
                )));
            }
        }
    }
    let mut out = moqui_core::native::Parameters::new();
    out.insert("saved".into(), json_value(&saved));
    out.insert("problems".into(), json_value(&problems));
    out.insert("restart".into(), Value::Bool(restart));
    Ok(out)
}

/// Write one change: its new hash (none for a removal) and whether the server needs a restart; its problems into
/// `problems`.
fn write_one(
    context: &Context,
    change: &FileChange,
    problems: &mut Vec<Json>,
) -> Result<(Option<String>, bool), LibError> {
    let root = context.root(&change.root_id)?;
    let resolved = context.resolve(root, &change.relative)?;
    match &change.text {
        Some(text) => {
            let base = change.base_hash.clone().unwrap_or_default();
            let answer = crate::workspace::save_text(context, root, &resolved, text, &base, None)?;
            if answer.get("conflict") == Some(&Value::Bool(true)) {
                return Err(LibError::new("it changed while it was written"));
            }
            if let Some(Json::Array(found)) = answer.get("problems").map(moqui_lib::json::to_json) {
                for mut problem in found {
                    problem["file"] = json!(change.relative);
                    problems.push(problem);
                }
            }
            let hash = answer
                .get("hash")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default();
            Ok((Some(hash), answer.get("restart") == Some(&Value::Bool(true))))
        }
        None => {
            crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
            std::fs::remove_file(&resolved.path).map_err(|err| LibError::new(err.to_string()))?;
            audit::record(
                &context.facade,
                &Write {
                    action: if change.moved_to.is_some() {
                        "DAA_MOVE"
                    } else {
                        "DAA_DELETE"
                    },
                    root: &root.id,
                    path: &resolved.relative,
                    hash_before: change.base_hash.as_deref(),
                    detail: change.moved_to.as_ref().map(|to| json!({ "to": to })),
                    ..Write::default()
                },
            );
            let paths = if root.worktree_of.is_some() {
                Vec::new()
            } else {
                vec![resolved.path.clone()]
            };
            let report = moqui_devkit::reload_paths(&context.factory, &paths);
            // the HEMP links elsewhere that named what the removed file held (H32)
            let broken = moqui_devkit::index::take_broken_links(&context.factory, &paths);
            for problem in report
                .problems()
                .cloned()
                .chain(broken.iter().map(moqui_devkit::hemp::check::broken_link_problem))
            {
                let mut problem = serde_json::to_value(&problem).unwrap_or(Json::Null);
                problem["file"] = json!(change.relative);
                problems.push(problem);
            }
            Ok((None, report.restart))
        }
    }
}

/// Put back the files written, the last first: each as its bytes were, a created one removed; what could not be put
/// back is named (", and a.xml could not be put back: ...").
fn roll_back(context: &Context, written: &[Written]) -> String {
    let mut failed = Vec::new();
    for file in written.iter().rev() {
        let result = (|| -> Result<(), LibError> {
            let root = context.root(&file.root_id)?;
            let resolved = context.resolve(root, &file.relative)?;
            match &file.before {
                Some(bytes) => crate::workspace::write_atomic(&resolved.path, bytes)?,
                None => std::fs::remove_file(&resolved.path).map_err(|err| LibError::new(err.to_string()))?,
            }
            audit::record(
                &context.facade,
                &Write {
                    action: if file.before.is_some() {
                        "DAA_SAVE"
                    } else {
                        "DAA_DELETE"
                    },
                    root: &root.id,
                    path: &resolved.relative,
                    hash_after: file.before.as_deref().map(sha256).as_deref(),
                    detail: Some(json!({ "rolledBack": true })),
                    ..Write::default()
                },
            );
            if root.worktree_of.is_none() {
                moqui_devkit::reload_paths(&context.factory, std::slice::from_ref(&resolved.path));
            }
            Ok(())
        })();
        if let Err(err) = result {
            tracing::error!("HEMP change set: {} was not put back: {err}", file.relative);
            failed.push(format!("{} could not be put back: {err}", file.relative));
        }
    }
    if failed.is_empty() {
        String::new()
    } else {
        format!(", and {}", failed.join("; "))
    }
}
