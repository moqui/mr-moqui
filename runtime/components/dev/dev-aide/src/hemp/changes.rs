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

//! A HEMP operation's change set (plans/archive/Dev-HEMP.md §3.2: "rewrites every link and tag the index knows, in one
//! change set"): the files it writes, creates and removes, all or none. Every file is checked before any is written
//! (the root, the confinement, the upstream lock, the text it was read at, a new file not there yet); each is then
//! saved through the save pipeline ([`crate::workspace::save_text`]) and a removed file goes last. When one fails
//! midway (a save refused, a file changed in between), the files written before it are put back as they were and
//! nothing of the operation stays. The HEMP checks run once every file is written, so a link is checked with the tag or
//! actor the set's next file adds ([`crate::workspace::change_set_problems`]).

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::links::{rewrite_everywhere, Remap};
use super::pins::{self, Roots};
use super::Set;
use crate::audit::{self, Write};
use crate::workspace::{json_value, sha256, Context, Endings};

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
    /// Whose line ends the file gets: its own ones, or those of the text as they are, mixed ones too.
    pub endings: Endings,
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
            endings: Endings::File,
        }
    }

    /// A change of a file read at `base_hash` that only moves something in it: each line keeps its line end.
    pub(crate) fn moved_in(root_id: &str, relative: &str, base_hash: &str, text: String) -> Self {
        Self {
            endings: Endings::AsGiven,
            ..Self::update(root_id, relative, base_hash, text)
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
            endings: Endings::File,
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
            endings: Endings::File,
        }
    }
}

/// A file written, kept to put it back.
#[derive(Clone, Debug)]
pub(crate) struct Written {
    pub root_id: String,
    pub relative: String,
    /// Its bytes before; `None` for a file the change created.
    pub before: Option<Vec<u8>>,
    /// The hash of what the change left there; `None` for a file it removed.
    pub after: Option<String>,
}

/// Where a change set is written: the files of the roots through the save pipeline ([`Pipeline`]), or a test's.
pub(crate) trait Disk {
    /// The bytes of a change's file now, `None` when it is not there.
    fn current(&self, root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError>;
    /// Write one change: its new hash (none for a removal) and whether the server needs a restart; its problems into
    /// `problems`.
    fn write(&mut self, change: &FileChange, problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError>;
    /// Put a written file back as it was: its bytes before, or removed when the change created it.
    fn put_back(&mut self, file: &Written, removal: bool) -> Result<(), LibError>;
    /// Once every change of the set is written: the checks that need the whole set written, into `problems`.
    fn finish(&mut self, _changes: &[FileChange], _problems: &mut Vec<Json>) {}
}

/// What a change set wrote.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub saved: Vec<Json>,
    pub problems: Vec<Json>,
    pub restart: bool,
}

/// One HEMP change set at a time in this process: two operations over the same files would each check the files and
/// then write over the other's.
fn serial() -> &'static std::sync::Mutex<()> {
    static SERIAL: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    SERIAL.get_or_init(|| std::sync::Mutex::new(()))
}

// hemp: dev-aide:process/ChangeSetCommit
/// Write `changes`, all or none, into an answer: `saved` (each file's root, path and hash, or `removed`), `problems`
/// (each save's, with its file), and `restart`. Every link to an activity it adds gets its pin here ([`pins`]).
///
/// # Errors
///
/// Returns an error naming the file when a file may not be written, changed since it was read, is there already, or
/// fails to save; the files written before it are put back.
pub(crate) fn commit(context: &Context, changes: Vec<FileChange>) -> Result<moqui_core::native::Parameters, LibError> {
    commit_remapped(context, changes, &Remap::default())
}

/// Write `changes` of an operation on `of` that moves or renames what `remap` says, with what follows from it, as one
/// change set: every link and tag that names it rewritten ([`rewrite_everywhere`]; `ids` are the index ids of the items
/// moved), and the pin of every link that matched its activity before renewed ([`pins`]). The answer is [`commit`]'s with
/// `skipped`, the files that would change too and that the user may not write.
///
/// # Errors
///
/// As [`commit`].
pub(crate) fn commit_moved(
    context: &Context,
    of: &Set,
    mut changes: Vec<FileChange>,
    remap: &Remap,
    ids: &[String],
) -> Result<moqui_core::native::Parameters, LibError> {
    let own: Vec<(String, String)> = changes
        .iter()
        .map(|change| (change.root_id.clone(), change.relative.clone()))
        .collect();
    let rewrites = rewrite_everywhere(context, of, remap, ids, &own)?;
    changes.extend(rewrites.changes);
    let mut skipped = rewrites.skipped;
    let renewed = pins::renew(context, of, &changes, remap, &mut skipped)?;
    changes.extend(renewed);
    let mut out = commit_remapped(context, changes, remap)?;
    out.insert("skipped".into(), json_value(&skipped));
    Ok(out)
}

fn commit_remapped(
    context: &Context,
    mut changes: Vec<FileChange>,
    remap: &Remap,
) -> Result<moqui_core::native::Parameters, LibError> {
    let _serial = moqui_lib::sync::lock(serial());
    pins::settle(&Roots::new(context), &mut changes, remap)?;
    // every file checked before any is written
    for change in &changes {
        let root = context.root(&change.root_id)?;
        let resolved = context.resolve(root, &change.relative)?;
        context.may_write(root, &resolved.relative)?;
        if let Some(text) = &change.text {
            if text.len() as u64 > context.settings.max_edit_bytes {
                return Err(LibError::new(format!(
                    "{} would be over {} bytes; nothing was written",
                    change.relative, context.settings.max_edit_bytes
                )));
            }
        }
    }
    let outcome = run(&mut Pipeline { context }, &changes)?;
    let mut out = moqui_core::native::Parameters::new();
    out.insert("saved".into(), json_value(&outcome.saved));
    out.insert("problems".into(), json_value(&outcome.problems));
    out.insert("restart".into(), Value::Bool(outcome.restart));
    Ok(out)
}

/// The change set on `disk`: each file still as it was read (a new one not there), then the writes, the removals last
/// (a rename's new file is there before its old one goes), each removal checked again just before it; when one fails,
/// the files written are put back, the last first, but one changed since this wrote it (a later save), which is named
/// and left as it is.
///
/// # Errors
///
/// As [`commit`].
pub(crate) fn run(disk: &mut dyn Disk, changes: &[FileChange]) -> Result<Outcome, LibError> {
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
    let mut befores: Vec<Option<Vec<u8>>> = Vec::with_capacity(changes.len());
    for change in changes {
        let disk_now = disk.current(&change.root_id, &change.relative)?;
        unchanged(change, disk_now.as_deref())?;
        befores.push(disk_now);
    }
    let mut order: Vec<usize> = (0..changes.len()).collect();
    order.sort_by_key(|index| changes[*index].text.is_none());
    let mut written: Vec<(Written, bool)> = Vec::new();
    let mut outcome = Outcome::default();
    for index in order {
        let change = &changes[index];
        let result = if change.text.is_none() {
            // a removal is checked again just before it: no save pipeline stands between
            disk.current(&change.root_id, &change.relative)
                .and_then(|now| unchanged(change, now.as_deref()))
                .and_then(|()| disk.write(change, &mut outcome.problems))
        } else {
            disk.write(change, &mut outcome.problems)
        };
        match result {
            Ok((hash, restarts)) => {
                outcome.restart |= restarts;
                outcome.saved.push(match &hash {
                    Some(hash) => json!({"rootId": change.root_id, "path": change.relative, "hash": hash}),
                    None => json!({"rootId": change.root_id, "path": change.relative, "removed": true}),
                });
                written.push((
                    Written {
                        root_id: change.root_id.clone(),
                        relative: change.relative.clone(),
                        before: befores[index].clone(),
                        after: hash,
                    },
                    change.text.is_none(),
                ));
            }
            Err(err) => {
                let put_back = roll_back(disk, &written);
                return Err(LibError::new(format!(
                    "{}: {err}; nothing was written{put_back}",
                    change.relative
                )));
            }
        }
    }
    disk.finish(changes, &mut outcome.problems);
    Ok(outcome)
}

/// Why `change` may not be written over `disk_now`: a new file there already, or a file not there or changed since it
/// was read.
fn unchanged(change: &FileChange, disk_now: Option<&[u8]>) -> Result<(), LibError> {
    let why = match (&change.base_hash, disk_now) {
        (None, Some(_)) => "is there already",
        (Some(_), None) => "is not there any more",
        (Some(base), Some(bytes)) if sha256(bytes) != *base => "changed since it was read",
        _ => return Ok(()),
    };
    Err(LibError::new(format!("{} {why}; nothing was written", change.relative)))
}

/// Put back the files written, the last first; one changed since this wrote it (a later save, a removed file there
/// again) is left as it is. What was not put back is named (", and a.xml was not put back: ...").
fn roll_back(disk: &mut dyn Disk, written: &[(Written, bool)]) -> String {
    let mut failed = Vec::new();
    for (file, removal) in written.iter().rev() {
        let now = disk.current(&file.root_id, &file.relative);
        let ours = match (&now, &file.after) {
            (Ok(Some(bytes)), Some(hash)) => sha256(bytes) == *hash,
            (Ok(None), None) => true,
            _ => false,
        };
        let result = match now {
            Err(err) => Err(err),
            Ok(_) if !ours => Err(LibError::new("it changed since this operation wrote it")),
            Ok(_) => disk.put_back(file, *removal),
        };
        if let Err(err) = result {
            tracing::error!("HEMP change set: {} was not put back: {err}", file.relative);
            failed.push(format!("{} was not put back: {err}", file.relative));
        }
    }
    if failed.is_empty() {
        String::new()
    } else {
        format!(", and {}", failed.join("; "))
    }
}

/// The files of the roots, written through the save pipeline, each save's HEMP checks left for [`Disk::finish`]
/// ([`crate::workspace::change_set_problems`]).
struct Pipeline<'a> {
    context: &'a Context,
}

impl Disk for Pipeline<'_> {
    fn current(&self, root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError> {
        let root = self.context.root(root_id)?;
        let resolved = self.context.resolve(root, relative)?;
        match std::fs::read(&resolved.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(LibError::new(format!("{relative}: {err}"))),
        }
    }

    fn write(&mut self, change: &FileChange, problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError> {
        let context = self.context;
        let root = context.root(&change.root_id)?;
        let resolved = context.resolve(root, &change.relative)?;
        match &change.text {
            Some(text) => {
                let base = change.base_hash.clone().unwrap_or_default();
                let answer = crate::workspace::save_text_in_set(context, root, &resolved, text, &base, change.endings)?;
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
                crate::workspace::delete_entry(&resolved).map_err(|err| LibError::new(err.to_string()))?;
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
                announce(context, &root.id, &resolved.relative, "");
                let paths = if root.worktree_of.is_some() {
                    Vec::new()
                } else {
                    vec![resolved.path.clone()]
                };
                // the HEMP links elsewhere that named what the removed file held (H32) are taken in `finish`
                let report = moqui_devkit::reload_paths(&context.factory, &paths);
                for problem in report.problems() {
                    let mut problem = serde_json::to_value(problem).unwrap_or(Json::Null);
                    problem["file"] = json!(change.relative);
                    problems.push(problem);
                }
                Ok((None, report.restart))
            }
        }
    }

    fn finish(&mut self, changes: &[FileChange], problems: &mut Vec<Json>) {
        let context = self.context;
        let mut files = Vec::with_capacity(changes.len());
        for change in changes {
            let Ok(root) = context.root(&change.root_id) else {
                continue;
            };
            let Ok(resolved) = context.resolve(root, &change.relative) else {
                continue;
            };
            files.push(crate::workspace::SetFile {
                root,
                resolved,
                text: change.text.clone(),
            });
        }
        for (file, problem) in crate::workspace::change_set_problems(context, &files) {
            let mut problem = serde_json::to_value(&problem).unwrap_or(Json::Null);
            problem["file"] = json!(file);
            problems.push(problem);
        }
    }

    fn put_back(&mut self, file: &Written, removal: bool) -> Result<(), LibError> {
        let context = self.context;
        let root = context.root(&file.root_id)?;
        let resolved = context.resolve(root, &file.relative)?;
        match &file.before {
            Some(bytes) => crate::workspace::write_atomic(&resolved.path, bytes)?,
            None => crate::workspace::delete_entry(&resolved).map_err(|err| LibError::new(err.to_string()))?,
        }
        let hash = file.before.as_deref().map(sha256);
        audit::record(
            &context.facade,
            &Write {
                action: match (&file.before, removal) {
                    (None, _) => "DAA_DELETE",
                    (Some(_), true) => "DAA_CREATE",
                    (Some(_), false) => "DAA_SAVE",
                },
                root: &root.id,
                path: &resolved.relative,
                hash_before: file.after.as_deref(),
                hash_after: hash.as_deref(),
                detail: Some(json!({ "rolledBack": true })),
            },
        );
        announce(
            context,
            &root.id,
            &resolved.relative,
            hash.as_deref().unwrap_or_default(),
        );
        if root.worktree_of.is_none() {
            moqui_devkit::reload_paths(&context.factory, std::slice::from_ref(&resolved.path));
        }
        Ok(())
    }
}

/// Tell the other users of a shared dev server (D19) that a file changed, as a save does.
fn announce(context: &Context, root_id: &str, relative: &str, hash: &str) {
    if context.settings.shared {
        let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
        let username = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
        crate::notify::announce_save(&context.facade, &user, &username, root_id, relative, hash);
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
