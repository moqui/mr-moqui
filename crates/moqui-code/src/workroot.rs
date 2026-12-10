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

//! The P2 work-root reads and writes (agent-code 16 P2, IP-2.3): turn and thread diffs from checkpoint refs, scratch
//! work roots, the files-viewed marks of a thread's local diff, and the policy of the `thread` terminal kind.
//!
//! | Rule | Why |
//! |---|---|
//! | Each call names a thread the caller owns, else it is "not found" | `AgentCodeAccess`: no route shows another user's thread |
//! | A diff is at most [`DIFF_MAX`] bytes; a longer one is cut and marked `truncated` | One reply stays under the frame limits |
//! | A thread terminal opens only in the thread's work directory or below it | The work root is the thread's place |
//! | A thread terminal needs a dev instance | Without run-as accounts the shell is the server's own account |

use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::terminal::{ThreadOpening, ThreadPlan, ThreadTerminalPolicy};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::checkpoint;
use crate::shell::CONVERSATION;
use crate::support::{in_tx, stamp, text_of};

pub(crate) const WORK_ROOT: &str = "moqui.agent.code.AgentWorkRoot";
pub(crate) const PROJECT: &str = "moqui.agent.code.AgentProject";
const REVIEW_FILE: &str = "moqui.agent.code.AgentReviewFile";

/// The longest diff a reply carries, in bytes (catalog row `agent-code/diff-bytes`).
pub const DIFF_MAX: usize = 4 * 1024 * 1024;
/// The most paths one files-viewed write names.
pub const VIEWED_PATHS_MAX: usize = 1000;
/// The longest path a files-viewed mark keeps.
const PATH_MAX: usize = 1024;

/// A refusal the caller sees: `not_found` or `invalid_params` with its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotFound(String),
    Invalid(String),
}

/// A result with a refusal the caller sees, or a storage or Git failure for the log.
pub type Answer<T> = Result<Result<T, Refusal>, Error>;

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

/// The thread `thread_id` when `user_id` owns it and it is not deleted.
///
/// # Errors
///
/// When the find fails.
pub fn owned_thread(facade: &EntityFacade, user_id: &str, thread_id: &str) -> Result<Option<EntityValue>, Error> {
    Ok(one(facade, CONVERSATION, "conversationId", thread_id)?
        .filter(|row| text_of(row, "userId").as_deref() == Some(user_id))
        .filter(|row| text_of(row, "statusId").as_deref() != Some("AgcDeleted")))
}

fn not_found(thread_id: &str) -> Refusal {
    Refusal::NotFound(format!("there is no thread {thread_id}"))
}

/// The work directory of a thread: its work root, else its project's root.
///
/// # Errors
///
/// When a find fails.
pub fn work_dir(facade: &EntityFacade, conversation: &EntityValue) -> Result<Option<PathBuf>, Error> {
    if let Some(id) = text_of(conversation, "workRootId") {
        let root = one(facade, WORK_ROOT, "workRootId", &id)?;
        if let Some(location) = root.as_ref().and_then(|row| text_of(row, "location")) {
            return Ok(Some(PathBuf::from(location)));
        }
    }
    if let Some(id) = text_of(conversation, "projectId") {
        let project = one(facade, PROJECT, "projectId", &id)?;
        if let Some(location) = project.as_ref().and_then(|row| text_of(row, "rootLocation")) {
            return Ok(Some(PathBuf::from(location)));
        }
    }
    Ok(None)
}

/// The diff of thread `thread_id` from turn `from` to turn `to` (checkpoint ordinals; 0 is the root before the first
/// turn), as T3's `getTurnDiff` answers it: `{threadId, fromTurnCount, toTurnCount, diff, truncated}`.
///
/// # Errors
///
/// A storage or Git failure.
pub fn turn_diff(facade: &EntityFacade, user_id: &str, thread_id: &str, from: i64, to: i64) -> Answer<Json> {
    if from < 0 || to < from {
        return Ok(Err(Refusal::Invalid(
            "the turn counts need 0 <= fromTurnCount <= toTurnCount".into(),
        )));
    }
    let Some(conversation) = owned_thread(facade, user_id, thread_id)? else {
        return Ok(Err(not_found(thread_id)));
    };
    let Some(root) = work_dir(facade, &conversation)?.filter(|root| checkpoint::is_repo(root)) else {
        return Ok(Err(Refusal::NotFound(format!("thread {thread_id} has no checkpoints"))));
    };
    let (from_ref, to_ref) = (
        checkpoint::ref_name(thread_id, from),
        checkpoint::ref_name(thread_id, to),
    );
    for name in [&from_ref, &to_ref] {
        if !checkpoint::exists(&root, name) {
            return Ok(Err(Refusal::NotFound(format!("there is no checkpoint {name}"))));
        }
    }
    let (diff, truncated) = cut(checkpoint::diff(&root, &from_ref, &to_ref)?, DIFF_MAX);
    Ok(Ok(json!({
        "threadId": thread_id,
        "fromTurnCount": from,
        "toTurnCount": to,
        "diff": diff,
        "truncated": truncated,
    })))
}

/// `text` cut to at most `max` bytes on a character boundary, and whether it was cut.
fn cut(mut text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

/// The Agent Code home: `<runtime>/agent-code`.
#[must_use]
pub fn home() -> PathBuf {
    moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().runtime_dir().to_path_buf())
        .unwrap_or_else(std::env::temp_dir)
        .join("agent-code")
}

/// The scratch folder name (agent-code 02 §2): `<date>-<first words>-<8 hex>`.
#[must_use]
pub fn scratch_name(now: i64, title: &str, salt: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().take(4).collect();
    let words = crate::worktree::slug(&words.join(" "));
    let words: String = words.chars().take(32).collect();
    // FNV-1a over the salt and the time: stable in a test, distinct per thread
    let mut hash: u32 = 0x811c_9dc5;
    for byte in salt.bytes().chain(now.to_le_bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!(
        "{}-{}-{hash:08x}",
        moqui_core::service::durable::utc_day(now),
        words.trim_matches('-')
    )
}

/// Make a scratch work root under `<home>/scratch` for thread `thread_id` and bind it to the thread
/// (`projects.ensureScratch`). A thread that has a scratch root keeps it; a thread with another work root or a project is
/// refused. The answer is `{workRootId, location, created}`.
///
/// # Errors
///
/// A storage or file system failure.
pub fn ensure_scratch(facade: &EntityFacade, user_id: &str, thread_id: &str, home: &Path, now: i64) -> Answer<Json> {
    if let Some(active_user) = crate::support::current_user() {
        if active_user != user_id || !crate::support::has_permission(crate::USE_PERMISSION) {
            return Ok(Err(Refusal::Invalid(format!(
                "this needs the {} permission",
                crate::USE_PERMISSION
            ))));
        }
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    in_tx(facade, CONVERSATION, || {
        let Some(mut conversation) = facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(thread_id))
            .for_update(true)
            .disable_authz()
            .one()?
            .filter(|row| text_of(row, "userId").as_deref() == Some(user_id))
            .filter(|row| text_of(row, "statusId").as_deref() != Some("AgcDeleted"))
        else {
            return Ok(Err(not_found(thread_id)));
        };
        if let Some(id) = text_of(&conversation, "workRootId") {
            let root = one(facade, WORK_ROOT, "workRootId", &id)?;
            return Ok(match root {
                Some(row) if text_of(&row, "kindEnumId").as_deref() == Some("AgwkScratch") => Ok(json!({
                    "workRootId": id,
                    "location": text_of(&row, "location"),
                    "created": false,
                })),
                _ => Err(Refusal::Invalid(format!("thread {thread_id} has another work root"))),
            });
        }
        if text_of(&conversation, "projectId").is_some() {
            return Ok(Err(Refusal::Invalid(format!("thread {thread_id} works in a project"))));
        }
        let title = text_of(&conversation, "title").unwrap_or_default();
        let location = home.join("scratch").join(scratch_name(now, &title, thread_id));
        // limit: agent-code/scratch-roots (one folder per thread)
        std::fs::create_dir_all(&location)
            .map_err(|err| Error::new(format!("scratch folder {}: {err}", location.display())))?;
        let mut row = facade.make_value(WORK_ROOT)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "workRootId").unwrap_or_default();
        row.set("conversationId", Value::string(thread_id));
        row.set("kindEnumId", Value::string("AgwkScratch"));
        row.set("location", Value::string(location.to_string_lossy()));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        conversation.set("workRootId", Value::string(&id));
        conversation.update(facade)?;
        Ok(Ok(json!({
            "workRootId": id,
            "location": location.to_string_lossy(),
            "created": true,
        })))
    })
}

/// The thread of a review key: `thread:<id>` is the local diff of a thread. Other keys (pull requests) are K5's.
fn review_thread(key: &str) -> Result<&str, Refusal> {
    key.strip_prefix("thread:")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Refusal::Invalid("the reviewKey is thread:<threadId>".into()))
}

/// The files `user_id` marked viewed in review `key`: `{reviewKey, files: [{path, headSha, viewedAt}]}`.
///
/// # Errors
///
/// A storage failure.
pub fn files_viewed(facade: &EntityFacade, user_id: &str, key: &str) -> Answer<Json> {
    let thread_id = match review_thread(key) {
        Ok(id) => id,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if owned_thread(facade, user_id, thread_id)?.is_none() {
        return Ok(Err(not_found(thread_id)));
    }
    let rows = facade
        .find(REVIEW_FILE)?
        .eq("reviewKey", Value::string(key))
        .eq("userId", Value::string(user_id))
        .order_by("path", false)
        .disable_authz()
        .list()?;
    let files: Vec<Json> = rows
        .iter()
        .map(|row| {
            json!({
                "path": text_of(row, "path"),
                "headSha": text_of(row, "headSha"),
                "viewedAt": crate::support::millis_of(row, "viewedDate").map(crate::support::iso),
            })
        })
        .collect();
    Ok(Ok(json!({"reviewKey": key, "files": files})))
}

/// Mark `paths` viewed (or not) by `user_id` in review `key` at `head_sha`; answers as [`files_viewed`].
///
/// # Errors
///
/// A storage failure.
pub fn set_files_viewed(
    facade: &EntityFacade,
    user_id: &str,
    key: &str,
    paths: &[String],
    viewed: bool,
    head_sha: Option<&str>,
    now: i64,
) -> Answer<Json> {
    let thread_id = match review_thread(key) {
        Ok(id) => id,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if paths.is_empty() || paths.len() > VIEWED_PATHS_MAX {
        return Ok(Err(Refusal::Invalid(format!("name 1 to {VIEWED_PATHS_MAX} paths"))));
    }
    if paths
        .iter()
        .any(|path| path.is_empty() || path.len() > PATH_MAX || path.contains('\0'))
    {
        return Ok(Err(Refusal::Invalid(format!(
            "a path is 1 to {PATH_MAX} bytes without NUL"
        ))));
    }
    if owned_thread(facade, user_id, thread_id)?.is_none() {
        return Ok(Err(not_found(thread_id)));
    }
    if let Some(active_user) = crate::support::current_user() {
        if active_user != user_id || !crate::support::has_permission(crate::USE_PERMISSION) {
            return Ok(Err(Refusal::Invalid(format!(
                "this needs the {} permission",
                crate::USE_PERMISSION
            ))));
        }
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    in_tx(facade, REVIEW_FILE, || {
        for path in paths {
            let found = facade
                .find(REVIEW_FILE)?
                .eq("reviewKey", Value::string(key))
                .eq("userId", Value::string(user_id))
                .eq("path", Value::string(path))
                .disable_authz()
                .one()?;
            match (found, viewed) {
                (Some(row), false) => row.delete(facade)?,
                (None, false) => {}
                (found, true) => {
                    let mut row = match found {
                        Some(row) => row,
                        None => {
                            let mut row = facade.make_value(REVIEW_FILE)?;
                            row.set("reviewKey", Value::string(key));
                            row.set("userId", Value::string(user_id));
                            row.set("path", Value::string(path));
                            row
                        }
                    };
                    row.set("headSha", head_sha.map_or(Value::Null, Value::string));
                    row.set("viewedDate", stamp(now));
                    row.set("changedSince", Value::string("N"));
                    row.create_or_update(facade)?;
                }
            }
        }
        Ok(())
    })?;
    files_viewed(facade, user_id, key)
}

/// The thread terminal plan for `user_id` (the policy's rules, without the execution context).
///
/// # Errors
///
/// Why the opening is refused.
pub fn terminal_plan(facade: &EntityFacade, user_id: &str, opening: &ThreadOpening) -> Result<ThreadPlan, String> {
    let refused = |err: Error| {
        tracing::warn!("agent code: thread terminal for {user_id}: {err}");
        "That terminal is not available here".to_string()
    };
    let conversation = owned_thread(facade, user_id, &opening.conversation_id)
        .map_err(refused)?
        .ok_or_else(|| format!("there is no thread {}", opening.conversation_id))?;
    if !opening.work_root_id.is_empty()
        && text_of(&conversation, "workRootId").as_deref() != Some(opening.work_root_id.as_str())
    {
        return Err("the work root is not the thread's".into());
    }
    let root = work_dir(facade, &conversation)
        .map_err(refused)?
        .ok_or_else(|| "the thread has no work directory".to_string())?;
    let root = root
        .canonicalize()
        .map_err(|_| "the thread's work directory is not there".to_string())?;
    let directory = if opening.directory.is_empty() {
        root.clone()
    } else {
        let asked = Path::new(&opening.directory);
        let asked = if asked.is_absolute() {
            asked.to_path_buf()
        } else {
            root.join(asked)
        };
        asked
            .canonicalize()
            .map_err(|_| "the directory is not there".to_string())?
    };
    if !directory.starts_with(&root) {
        return Err("the directory is outside the thread's work directory".into());
    }
    Ok(ThreadPlan {
        directory,
        run_as: None,
        env: vec![("MOQUI_CODE_THREAD_ID".into(), opening.conversation_id.clone())],
        needs_dev_instance: true,
        argv: Vec::new(),
    })
}

/// The `thread` terminal kind's policy for Agent Code threads. Called as the user; refused while Agent Code is off.
pub struct TerminalPolicy;

impl ThreadTerminalPolicy for TerminalPolicy {
    fn plan(&self, opening: &ThreadOpening) -> Result<ThreadPlan, String> {
        if !crate::switched_on() {
            return Err(crate::OFF_MESSAGE.into());
        }
        let user_id = crate::support::current_user().ok_or_else(|| "sign in first".to_string())?;
        let facade = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity())
            .flatten()
            .ok_or_else(|| "That terminal is not available here".to_string())?;
        terminal_plan(&facade, &user_id, opening)
    }
}

#[cfg(test)]
#[path = "workroot_tests.rs"]
mod tests;
