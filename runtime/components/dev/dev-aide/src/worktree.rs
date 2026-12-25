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

//! A worktree for an agent's session (plans/archive/design-dev-aide.md 21.8, question 19): `git worktree add` of a working
//! tree, on a branch of its own, under the runtime's `worktrees` directory, kept as a temporary root ("worktree of X")
//! bound to an Assist conversation. The file and git tools of that conversation are rooted in it in place of X
//! (`agent::session_context`), so two sessions edit two worktrees of one repository and share no uncommitted change. A
//! worktree is not loaded (question 19, as proposed): its files are checked and committed, and merged or proposed from
//! there, but not run live; a session that needs the running server works in the main tree. Removing one refuses while
//! it has uncommitted changes, unless they are to be discarded; its branch stays. When its conversation ends (it is
//! archived or deleted: the component's `DevAide.eecas.xml` hears it), a clean worktree is removed the same way and one
//! with uncommitted changes is kept, its user told once.

// hemp: dev-aide:outline/Sessions dev-aide:process/Worktree
use std::path::{Path, PathBuf};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::json;

use crate::git::{Git, Mode, Status};
use crate::roots::{Root, ROOT_ENTITY};
use crate::tier::Tier;
use crate::vcs::{audit_git, git_write_root};
use crate::workspace::{flag, json_value, text, Context};

/// The directory under the runtime that holds the worktrees (git ignores it; the main tree's file tree does not reach
/// it, `confine::WORKTREES`).
pub const DIR: &str = crate::confine::WORKTREES;

/// An Assist conversation, whose user a session's worktree must be.
const CONVERSATION: &str = "moqui.agent.AgentConversation";

/// The worktrees that were removed, by their conversation.
const GONE: &str = "moqui.dev.DevAideWorktreeGone";

/// What the session panel says of every worktree (question 19).
pub const NOT_LOADED: &str = "A worktree is not loaded: its files are checked and committed here, and merged or \
    proposed from its branch, and run_specs tests it, but the running server keeps the main tree's. A session that needs \
    to see what it changes live works in the main tree.";

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_worktrees), get_worktrees)?;
    registry.service_function(moqui_core::service_location!(create_worktree), create_worktree)?;
    registry.service_function(moqui_core::service_location!(remove_worktree), remove_worktree)?;
    registry.service_function(
        moqui_core::service_location!(end_conversation_worktrees),
        end_conversation_worktrees,
    )?;
    registry.service_function(
        moqui_core::service_location!(sweep_conversation_worktrees),
        sweep_conversation_worktrees,
    )
}

/// The status of an Assist conversation that has ended (`AgentConversation` status, framework `AgentTypeData.xml`).
const ARCHIVED: &str = "AgcArchived";

/// What becomes of a session's worktree when its conversation ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// It is removed: nothing in it is uncommitted.
    Remove,
    /// It stays, with its changes, and its user is told (once: `already_told`).
    Keep { tell: bool },
}

/// What becomes of a worktree whose conversation ended, by why it would be kept ([`removal_refusal`]) and whether its user was
/// told already.
#[must_use]
pub fn ending(kept: Option<&str>, already_told: bool) -> Ending {
    match kept {
        None => Ending::Remove,
        Some(_) => Ending::Keep { tell: !already_told },
    }
}

/// A name part from a conversation's id or a label: letters, digits and `-`, at most 24.
#[must_use]
pub fn tag_of(text: &str) -> String {
    let tag: String = text
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let tag = tag.trim_matches('-').to_string();
    tag.chars()
        .take(24)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string()
}

/// The directory of a worktree of root `main_id` with `tag`, under `worktrees`.
#[must_use]
pub fn worktree_dir(worktrees: &Path, main_id: &str, tag: &str) -> PathBuf {
    worktrees.join(format!("{}-{}", tag_of(main_id), tag_of(tag)))
}

/// The branch a worktree is made on when none is named: `agent/<tag>`.
#[must_use]
pub fn default_branch(tag: &str) -> String {
    format!("agent/{}", tag_of(tag))
}

/// `branch`, or the first of `branch-2`, `branch-3` and so on that is not there.
fn first_free(branch: &str, there: impl Fn(&str) -> bool) -> String {
    let more = (2..1000).map(|at| format!("{branch}-{at}"));
    std::iter::once(branch.to_string())
        .chain(more)
        .find(|branch| !there(branch))
        .unwrap_or_else(|| branch.to_string())
}

/// Why a worktree with `status` would lose something by its removal: uncommitted changes, with how many of them are files that
/// were touched and that a filter of git's config changes, of which it is not known whether they are.
#[must_use]
pub fn removal_refusal(status: &Status) -> Option<String> {
    let changed = status.entries.len();
    let filtered = status.entries.iter().filter(|entry| entry.filtered).count();
    let unknown = match filtered {
        0 => String::new(),
        _ => format!(" (of {filtered} it is not known: git runs a filter on them, and they were touched)"),
    };
    (changed > 0).then(|| format!("uncommitted changes in {changed} files{unknown}"))
}

/// What would be lost with the worktree `root`, or why that is not known; `None` when nothing is. A worktree with a submodule is
/// never clean, as to git: what is in that is not looked into.
fn losses(context: &Context, root: &Root) -> Option<String> {
    let git = context.git();
    let status = match git.status(&root.path, &["--untracked-files=all"]) {
        Ok(status) => status,
        Err(err) => return Some(format!("changes that could not be read ({err})")),
    };
    removal_refusal(&status).or_else(|| match git.read(&root.path, &["ls-files", "--stage", "-z"]) {
        Ok(listed) => listed
            .split('\0')
            .any(|entry| entry.starts_with("160000 "))
            .then(|| "a submodule, which is not looked into".to_string())
            .or_else(|| kept_submodules(&git, &root.path)),
        Err(err) => Some(format!("files that could not be read ({err})")),
    })
}

/// Whether git keeps the repository of a submodule with the worktree at `path`, one taken out of its index too: it goes with the
/// worktree, and with it the commits that were made in it. So git removes no such worktree unless it is forced.
fn kept_submodules(git: &Git, path: &Path) -> Option<String> {
    let unread = |why: &str| Some(format!("submodules that could not be read ({why})"));
    let modules = match git.read(path, &["rev-parse", "--git-path", "modules"]) {
        Ok(modules) => path.join(modules.trim_end_matches('\n')),
        Err(err) => return unread(&err.to_string()),
    };
    match std::fs::read_dir(modules) {
        Ok(mut entries) => entries
            .next()
            .map(|_| "the commits of a submodule, which are not looked into".to_string()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => unread(&err.to_string()),
    }
}

/// Take the root at `location` out of the roots, and keep for the workers of its conversation, when it was a session's worktree,
/// that it is gone ([`gone_since`]).
pub(crate) fn forget(context: &Context, location: &Path) -> Result<(), LibError> {
    let Some(row) = crate::roots::root_row(&context.facade, location) else {
        return Ok(());
    };
    if let Some(conversation) = row.get("conversationId").filter(|id| !moqui_lib::object::is_empty(id)) {
        // the clock's, as a run's dates are
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let now = moqui_core::user::stamp_value(i64::try_from(now.as_millis()).unwrap_or(i64::MAX));
        let mut gone = context.facade.make_value(GONE)?;
        gone.set_sequenced_id_primary(&context.facade)?;
        gone.set("conversationId", conversation.clone());
        gone.set("location", Value::string(location.display().to_string()));
        gone.set("goneDate", now);
        gone.create(&context.facade)?;
    }
    row.delete(&context.facade).map(|_| ())
}

/// A worktree of the conversation `manager` that was removed since its worker's conversation `worker` began: the tree that the
/// worker was given its task about, in place of which it would read another.
///
/// # Errors
///
/// When the rows cannot be read.
pub(crate) fn gone_since(context: &Context, manager: &str, worker: &str) -> Result<Option<String>, LibError> {
    let first = context
        .facade
        .find("moqui.agent.AgentRun")?
        .eq("conversationId", Value::string(worker))
        .order_by("submittedDate", false)
        .limit(1)
        .disable_authz()
        .list()?;
    let Some(began) = first.iter().next().and_then(|run| run.get("submittedDate").cloned()) else {
        return Ok(None);
    };
    let gone = context
        .facade
        .find(GONE)?
        .eq("conversationId", Value::string(manager))
        .condition(moqui_core::entity::Condition::greater_equal("goneDate", began))
        .limit(1)
        .disable_authz()
        .list()?;
    let location = |row: &moqui_core::entity::EntityValue| row.get("location").map(moqui_lib::object::to_plain_string);
    let found = gone.iter().next().map(|row| location(row).unwrap_or_default());
    Ok(found)
}

/// End the worktree `root` of a worker's task: removed, unless it has changes in no commit, which keep it (out: what they are).
/// With `merged_into`, the worktree its work was merged into, its branch is deleted too, where git checks that it is merged.
///
/// # Errors
///
/// When it is not under the runtime's worktrees, or git does not remove it.
pub(crate) fn end_worker_tree(
    context: &Context,
    root: &Root,
    merged_into: Option<&Path>,
) -> Result<Option<String>, LibError> {
    let main = context.root(root.worktree_of.as_deref().unwrap_or_default())?;
    if !in_worktrees(context.factory.runtime_dir(), &root.path) {
        return Err(LibError::new(format!("{} is not in runtime/{DIR}", root.label)));
    }
    if let Some(lost) = losses(context, root) {
        return Ok(Some(lost));
    }
    let branch = context
        .git()
        .read(&root.path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    let location = root.path.display().to_string();
    remove(context, main, root)?;
    forget(context, &root.path)?;
    let deleted = merged_into
        .filter(|_| !branch.is_empty() && branch != "HEAD")
        .map(|dir| {
            context
                .git()
                .run(dir, Mode::QuietWrite, &["branch", "-d", &branch], &[], None)
                .and_then(|out| out.checked("branch"))
                .inspect_err(|err| tracing::warn!("Dev AIDE: the branch {branch} of a task was not deleted: {err}"))
                .is_ok()
        });
    audit_git(
        context,
        main,
        "worktree-remove",
        json!({ "location": location, "branch": branch, "task": true, "branchDeleted": deleted.unwrap_or(false) }),
    );
    Ok(None)
}

/// Remove the worktree `root` of `main`, which holds nothing to keep or is to go all the same. Git is told not to look through
/// it first: it would compare a file that a filter changes with what is committed, and its status has no filter run.
fn remove(context: &Context, main: &Root, root: &Root) -> Result<(), LibError> {
    let location = root.path.display().to_string();
    let args = ["worktree", "remove", "--force", &location];
    context
        .git()
        .run(&main.path, Mode::QuietWrite, &args, &[], None)?
        .checked("worktree remove")
        .map(|_| ())
}

/// The worktree roots of an agent's conversation that `user_id` made, each as (the main root's id, the worktree root's
/// id): the tools of that session use the worktree in place of the main tree. Another user's worktree is never a
/// session's, whatever conversation it names.
#[must_use]
pub fn redirects(roots: &[Root], conversation_id: &str, user_id: &str) -> Vec<(String, String)> {
    if conversation_id.is_empty() || user_id.is_empty() {
        return Vec::new();
    }
    roots
        .iter()
        .filter(|root| root.conversation_id.as_deref() == Some(conversation_id))
        .filter(|root| root.worktree_user_id.as_deref() == Some(user_id))
        .filter_map(|root| root.worktree_of.clone().map(|main| (main, root.id.clone())))
        .collect()
}

/// [`redirects`] of a session's `context`, as the rows have them.
///
/// # Errors
///
/// When a worktree the session has is not among the roots (its directory, or its main tree's root, is gone): its tools would
/// work in the main tree in its place, which is live.
pub(crate) fn session_redirects(
    context: &Context,
    conversation_id: &str,
    user_id: &str,
) -> Result<Vec<(String, String)>, LibError> {
    let found = redirects(&context.roots, conversation_id, user_id);
    if conversation_id.is_empty() || user_id.is_empty() {
        return Ok(found);
    }
    let rows = context
        .facade
        .find(ROOT_ENTITY)?
        .eq("conversationId", Value::string(conversation_id))
        .eq("worktreeUserId", Value::string(user_id))
        .disable_authz()
        .list()?;
    let known = |location: &str| {
        let path = Path::new(location);
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        found
            .iter()
            .any(|(_, id)| context.root(id).is_ok_and(|root| root.path == path))
    };
    for row in rows.iter() {
        let text = |field: &str| {
            row.get(field)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        if !text("worktreeOf").is_empty() && !known(&text("location")) {
            return Err(LibError::new(format!(
                "This conversation's worktree {} is not there, and nothing is done in the main tree in its place: work in a \
                 new conversation",
                text("location")
            )));
        }
    }
    Ok(found)
}

/// Why a session with worktrees (`redirect`) may not reach `root`: another worktree (not one of the session's), or a
/// root inside a tree the session has a worktree of (a nested repository of the running checkout), which is the live
/// tree the worktree stands in for. `None` when it may, and always outside a session with worktrees.
#[must_use]
pub fn session_refusal(roots: &[Root], redirect: &[(String, String)], root: &Root) -> Option<String> {
    if redirect.is_empty() || redirect.iter().any(|(_, worktree)| *worktree == root.id) {
        return None;
    }
    if root.worktree_of.is_some() {
        return Some(format!("{} is a worktree of another session", root.label));
    }
    let inside_main = redirect.iter().any(|(main, _)| {
        roots
            .iter()
            .find(|found| found.id == *main)
            .is_some_and(|main| crate::confine::inside(&root.path, &main.path))
    });
    inside_main.then(|| {
        format!(
            "{} is in the tree this session has a worktree of: work in the worktree",
            root.label
        )
    })
}

/// Whether a location is in the runtime's worktrees directory: the only place `remove#Worktree` removes.
#[must_use]
pub fn in_worktrees(runtime: &Path, location: &Path) -> bool {
    let worktrees = runtime.join(DIR);
    let worktrees = std::fs::canonicalize(&worktrees).unwrap_or(worktrees);
    location != worktrees && crate::confine::inside(location, &worktrees)
}

/// Whether the current user may remove a worktree: the one who made it, or an administrator.
fn may_remove(root: &Root) -> bool {
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    (!user.is_empty() && root.worktree_user_id.as_deref() == Some(user.as_str()))
        || moqui_core::user::is_in_group("ADMIN").unwrap_or(false)
}

/// That the current user may throw away changes in `root`: in a worktree the one who made it, or an administrator, as they
/// may be in no commit yet.
pub(crate) fn may_discard(root: &Root) -> Result<(), LibError> {
    if root.worktree_of.is_none() || may_remove(root) {
        return Ok(());
    }
    Err(LibError::new(format!(
        "{} is another person's worktree: the changes in it are discarded by who made it or by an administrator",
        root.label
    )))
}

fn root_json(context: &Context, root: &Root) -> serde_json::Value {
    let changes = context
        .git()
        .status(&root.path, &[])
        .map_or(0, |status| status.entries.len());
    let branch = context
        .git()
        .read(&root.path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    json!({
        "rootId": root.id, "label": root.label, "location": root.path.display().to_string(),
        "mainRootId": root.worktree_of, "conversationId": root.conversation_id, "branch": branch,
        "changes": changes,
    })
}

/// `get#Worktrees`: the worktree roots (of `rootId`, or of a conversation, or all), each with its branch and its
/// uncommitted changes, and what the panel says of them (not loaded).
fn get_worktrees(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let _authz = ec.disable_authz();
    let main = text(parameters, "rootId");
    let conversation = text(parameters, "conversationId");
    let list: Vec<serde_json::Value> = context
        .roots
        .iter()
        .filter(|root| root.worktree_of.is_some())
        .filter(|root| main.is_empty() || root.worktree_of.as_deref() == Some(main.as_str()))
        .filter(|root| conversation.is_empty() || root.conversation_id.as_deref() == Some(conversation.as_str()))
        .map(|root| root_json(&context, root))
        .collect();
    let mut out = Parameters::new();
    out.insert("worktrees".into(), json_value(&list));
    out.insert("note".into(), Value::string(NOT_LOADED));
    Ok(out)
}

/// `create#Worktree`: a worktree of `rootId` for an agent's session (`conversationId`), on `branch` (a new
/// `agent/<tag>` by default, or an existing branch not checked out elsewhere), kept as a temporary root. With `newBranch` the
/// branch is never one that is there, which may be anyone's.
fn create_worktree(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let main = git_write_root(&context, parameters, "makes worktrees")?;
    if main.worktree_of.is_some() {
        return Err(LibError::new(format!(
            "{} is a worktree: make another of its main tree",
            main.label
        )));
    }
    let conversation = text(parameters, "conversationId");
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    if !conversation.is_empty() {
        // a session's worktree is for one of the caller's own conversations, never another user's
        let owner = context
            .facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(&conversation))
            .one()?
            .and_then(|row| row.get("userId").map(moqui_lib::object::to_plain_string));
        if owner.as_deref() != Some(user.as_str()) || user.is_empty() {
            return Err(LibError::new(format!("No Assist conversation {conversation} of yours")));
        }
    }
    let tag = if conversation.is_empty() {
        moqui_core::user::random_string(8)?
    } else {
        conversation.clone()
    };
    if tag_of(&tag).is_empty() {
        return Err(LibError::new("a worktree's conversation id has letters or digits"));
    }
    let there = |branch: &str| {
        let name = format!("refs/heads/{branch}");
        let found = context
            .git()
            .read(&main.path, &["rev-parse", "--verify", "--quiet", &name]);
        found.is_ok_and(|out| !out.trim().is_empty())
    };
    let new_only = flag(parameters, "newBranch");
    let named = text(parameters, "branch").trim().to_string();
    let branch = match named.as_str() {
        // that of a worktree the conversation had before stays when the worktree goes
        "" if new_only => first_free(&default_branch(&tag), there),
        "" => default_branch(&tag),
        named => named.to_string(),
    };
    crate::vcs::valid_branch(&branch)?;
    let exists = there(&branch);
    if !exists {
        crate::vcs::valid_new_branch(&branch)?;
    }
    if exists && new_only {
        return Err(LibError::new(format!(
            "{} has a branch {branch} already: name a new one",
            main.label
        )));
    }
    // a worker's begins at its manager's commit, which is in this repository as the manager's worktree is
    let given = text(parameters, "startPoint");
    let start = match start_point(&given, exists)? {
        None => "HEAD".to_string(),
        Some(start) => {
            let commit = format!("{start}^{{commit}}");
            context
                .git()
                .read(&main.path, &["rev-parse", "--verify", "--quiet", &commit])
                .ok()
                .filter(|found| found.trim() == start)
                .ok_or_else(|| LibError::new(format!("{} has no commit {start}", main.label)))?
        }
    };
    let worktrees = context.factory.runtime_dir().join(DIR);
    std::fs::create_dir_all(&worktrees).map_err(|err| LibError::new(format!("{}: {err}", worktrees.display())))?;
    let dir = worktree_dir(&worktrees, &main.id, &tag);
    if dir.exists() {
        return Err(LibError::new(format!("{} is there already", dir.display())));
    }
    let dir_text = dir.display().to_string();
    let args: Vec<&str> = if exists {
        vec!["worktree", "add", &dir_text, &branch]
    } else {
        vec!["worktree", "add", "-b", &branch, &dir_text, start.trim()]
    };
    context
        .git()
        .run(&main.path, Mode::Write, &args, &[], None)?
        .checked("worktree add")?;
    let location = std::fs::canonicalize(&dir).unwrap_or(dir);
    let label = Some(text(parameters, "label"))
        .filter(|label| !label.trim().is_empty())
        .unwrap_or_else(|| format!("worktree of {} ({branch})", main.label));
    let mut row = context.facade.make_value(ROOT_ENTITY)?;
    row.set_sequenced_id_primary(&context.facade)?;
    row.set("location", Value::string(location.display().to_string()));
    row.set("label", Value::string(&label));
    row.set("worktreeOf", Value::string(main.path.display().to_string()));
    row.set("worktreeBranch", Value::string(&branch));
    row.set("worktreeBranchMade", Value::string(if exists { "N" } else { "Y" }));
    row.set("worktreeUserId", Value::string(&user));
    if !conversation.is_empty() {
        row.set("conversationId", Value::string(&conversation));
    }
    row.create(&context.facade)?;
    audit_git(
        &context,
        main,
        "worktree-add",
        json!({ "location": location.display().to_string(), "branch": branch, "conversationId": conversation }),
    );
    let roots = crate::roots::roots(&context.factory, &context.settings, Some(&context.facade))?;
    let made = roots.iter().find(|root| root.path == location);
    let mut out = Parameters::new();
    out.insert(
        "rootId".into(),
        made.map_or(Value::Null, |root| Value::string(&root.id)),
    );
    out.insert("location".into(), Value::string(location.display().to_string()));
    out.insert("branch".into(), Value::string(branch));
    out.insert("note".into(), Value::string(NOT_LOADED));
    Ok(out)
}

/// The `startPoint` of `create#Worktree`: none, or a commit's whole hash (SHA-1 or SHA-256) for a new branch, never a name or an
/// option that git would read otherwise.
///
/// # Errors
///
/// For anything else.
pub(crate) fn start_point(text: &str, exists: bool) -> Result<Option<&str>, LibError> {
    let start = text.trim();
    if start.is_empty() {
        return Ok(None);
    }
    let hex = (start.len() == 40 || start.len() == 64) && start.bytes().all(|byte| byte.is_ascii_hexdigit());
    if exists || !hex {
        return Err(LibError::new("startPoint is a commit's whole hash, for a new branch"));
    }
    Ok(Some(start))
}

/// `remove#Worktree`: a worktree root removed (`git worktree remove`) with its row, refused while it has uncommitted
/// changes unless `discardChanges`; its branch stays, with its commits.
fn remove_worktree(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = context.root(&text(parameters, "rootId"))?;
    let Some(main_id) = root.worktree_of.as_deref() else {
        return Err(LibError::new(format!("{} is not a worktree of a session", root.label)));
    };
    let main = context.root(main_id)?;
    if !may_remove(root) {
        return Err(LibError::new(format!(
            "{} is another user's worktree: they remove it, or an administrator",
            root.label
        )));
    }
    if !in_worktrees(context.factory.runtime_dir(), &root.path) {
        return Err(LibError::new(format!(
            "{} is not in runtime/{DIR}: only a session's worktree there is removed",
            root.label
        )));
    }
    let discard = flag(parameters, "discardChanges");
    let lost = losses(&context, root);
    if let Some(lost) = lost.as_ref().filter(|_| !discard) {
        return Err(LibError::new(format!(
            "{} has {lost}: commit them first, or remove it discarding them",
            root.label
        )));
    }
    let branch = context
        .git()
        .read(&root.path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    let location = root.path.display().to_string();
    remove(&context, main, root)?;
    forget(&context, &root.path)?;
    audit_git(
        &context,
        main,
        "worktree-remove",
        json!({ "location": location, "branch": branch, "discarded": lost.is_some() }),
    );
    let mut out = Parameters::new();
    out.insert("branch".into(), Value::string(&branch));
    out.insert(
        "message".into(),
        Value::string(format!(
            "Removed {}; the branch {branch} stays in {}",
            root.label, main.label
        )),
    );
    Ok(out)
}

/// Tell a worktree's user it was kept when its conversation ended, as a notification that stays until read.
fn tell_kept(root: &Root, main: &Root, lost: &str) {
    let Some(user) = root.worktree_user_id.as_deref().filter(|user| !user.is_empty()) else {
        return;
    };
    let message = json!({
        "rootId": root.id, "mainRootId": main.id, "location": root.path.display().to_string(), "kept": lost,
    });
    let sent = moqui_core::notify::NotificationMessage::new()
        .topic("DevAideWorktreeKept")
        .user_id(user)
        .title(format!(
            "The Assist session of {} ended: its worktree is kept, with {lost}",
            root.label
        ))
        .link(format!("/qapps/dev/Workspace?rootId={}", root.id))
        .message_json(message.to_string())
        .persist(true)
        .show_alert(true)
        .send();
    if let Err(err) = sent {
        tracing::warn!("Dev AIDE: the user of {} was not told it was kept: {err}", root.label);
    }
}

/// `end#ConversationWorktrees`: the worktrees of a conversation that ended (`AgcArchived`, or deleted), after the write
/// that ended it commits (`DevAide.eecas.xml`): [`end_for`].
fn end_conversation_worktrees(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let conversation = text(parameters, "conversationId");
    if conversation.is_empty() {
        return Ok(Parameters::new());
    }
    let context = Context::of_rule(ec)?;
    let _authz = ec.disable_authz();
    end_for(&context, &conversation)
}

/// `sweep#ConversationWorktrees` (a ServiceJob, `data/DevAideJobData.xml`): every session's worktree whose
/// conversation ended while a run of it was still at work, or while this server was down, ended as [`end_for`] ends
/// it. A conversation that fails is logged, and the others go on. Out: `conversationCount`.
fn sweep_conversation_worktrees(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of_rule(ec)?;
    let _authz = ec.disable_authz();
    let mut conversations: Vec<String> = context
        .roots
        .iter()
        .filter(|root| root.worktree_of.is_some())
        .filter_map(|root| root.conversation_id.clone())
        .collect();
    conversations.sort();
    conversations.dedup();
    for conversation in &conversations {
        if let Err(err) = end_for(&context, conversation) {
            tracing::error!("Dev AIDE: the worktrees of conversation {conversation} were not swept: {err}");
        }
    }
    sweep_gone(&context);
    let mut out = Parameters::new();
    out.insert(
        "conversationCount".into(),
        Value::I64(i64::try_from(conversations.len()).unwrap_or(0)),
    );
    Ok(out)
}

/// Delete what is kept of removed worktrees ([`GONE`]), and of the AGENTS.md files a conversation was told of
/// (`DevAideAgentsFileNamed`), whose conversation is gone: each entity by itself, each conversation once. One that cannot
/// be read or deleted is logged, and the rest go on.
fn sweep_gone(context: &Context) {
    for entity in [GONE, "moqui.dev.DevAideAgentsFileNamed"] {
        let conversations = || -> Result<std::collections::BTreeSet<String>, LibError> {
            let rows = context.facade.find(entity)?.select_field("conversationId").list()?;
            Ok(rows
                .iter()
                .filter_map(|row| row.get("conversationId").map(moqui_lib::object::to_plain_string))
                .filter(|conversation| !conversation.is_empty())
                .collect())
        };
        let conversations = match conversations() {
            Ok(conversations) => conversations,
            Err(err) => {
                tracing::error!("Dev AIDE: the rows of {entity} were not read to sweep: {err}");
                continue;
            }
        };
        for conversation in conversations {
            let gone = || -> Result<bool, LibError> {
                let there = context
                    .facade
                    .find(CONVERSATION)?
                    .eq("conversationId", Value::string(&conversation))
                    .count()?;
                Ok(there == 0)
            };
            let swept = gone().and_then(|gone| {
                if gone {
                    context
                        .facade
                        .find(entity)?
                        .eq("conversationId", Value::string(&conversation))
                        .delete_all()?;
                }
                Ok(())
            });
            if let Err(err) = swept {
                tracing::error!("Dev AIDE: the {entity} rows of conversation {conversation} were not swept: {err}");
            }
        }
    }
}

/// The worktrees of `conversation`, when it ended (archived, or deleted): each clean one removed as `remove#Worktree`
/// removes it (its branch stays), each with uncommitted changes kept and its user told once. A conversation that is
/// there and has not ended ends nothing, and its worktrees' end notice is cleared (restored, a later end tells again).
/// While a run of it is still at work its worktrees stay (`waitingForRun`): the sweep job ends them once the run has
/// ended. One worktree that fails is logged, and the others go on.
fn end_for(context: &Context, conversation: &str) -> Result<Parameters, LibError> {
    let mut out = Parameters::new();
    // a worker's worktree is ended by its task, and with its manager's conversation
    if crate::agent::workers::is_worker(context, conversation)? {
        return Ok(out);
    }
    let workers = crate::agent::workers::workers_of(context, conversation)?;
    let worktrees: Vec<&Root> = context
        .roots
        .iter()
        .filter(|root| root.worktree_of.is_some())
        .filter(|root| {
            root.conversation_id
                .as_ref()
                .is_some_and(|of| of == conversation || workers.contains(of))
        })
        .collect();
    // Order the archive callback, sweep and restore on the same conversation. Otherwise a slow Git
    // check can finish after the restore and put back the notice it just cleared.
    let ended = context
        .facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation))
        .for_no_key_update(!worktrees.is_empty())
        .one()?
        .is_none_or(|row| row.get("statusId").map(moqui_lib::object::to_plain_string).as_deref() == Some(ARCHIVED));
    if !ended {
        // restored: a later end tells its user again
        for root in &worktrees {
            if let Some(mut row) = crate::roots::root_row(&context.facade, &root.path) {
                moqui_lib::sync::lock(told()).remove(&root.path.display().to_string());
                if row
                    .get("worktreeEndedDate")
                    .is_some_and(|date| !moqui_lib::object::is_empty(date))
                {
                    row.set("worktreeEndedDate", Value::Null);
                    row.update(&context.facade)?;
                }
            }
        }
        return Ok(out);
    }
    // a run still at work in the session keeps its worktree until it ends: the sweep job asks again
    let mut active = false;
    for of in std::iter::once(conversation).chain(workers.iter().map(String::as_str)) {
        active = active || run_active(&context.facade, of)?;
    }
    if !worktrees.is_empty() && active {
        out.insert("waitingForRun".into(), Value::Bool(true));
        return Ok(out);
    }
    let mut removed = Vec::new();
    let mut kept = Vec::new();
    for root in worktrees {
        match end_one(context, root) {
            Ok(true) => removed.push(Value::string(&root.id)),
            Ok(false) => kept.push(Value::string(&root.id)),
            Err(err) => {
                tracing::error!(
                    "Dev AIDE: the worktree {} of ended conversation {conversation}: {err}",
                    root.label
                );
                kept.push(Value::string(&root.id));
            }
        }
    }
    out.insert("removedRootIds".into(), Value::List(removed));
    out.insert("keptRootIds".into(), Value::List(kept));
    Ok(out)
}

/// The worktrees whose user this server told of their end, by location: what the stored `worktreeEndedDate` says,
/// before its write commits.
fn told() -> &'static std::sync::Mutex<std::collections::BTreeSet<String>> {
    static TOLD: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<String>>> = std::sync::OnceLock::new();
    TOLD.get_or_init(Default::default)
}

/// The states of a run still at work (`AgentRun` status: submitted, working, or paused for its user).
const ACTIVE_RUN: [&str; 4] = ["AgrSubmitted", "AgrWorking", "AgrInputRequired", "AgrAuthRequired"];

/// Whether a run of `conversation` is still at work.
pub(crate) fn run_active(facade: &moqui_core::entity::EntityFacade, conversation: &str) -> Result<bool, LibError> {
    let active = facade
        .find("moqui.agent.AgentRun")?
        .eq("conversationId", Value::string(conversation))
        .condition(moqui_core::entity::Condition::is_in(
            "statusId",
            ACTIVE_RUN.iter().map(|status| Value::string(*status)).collect(),
        ))
        .disable_authz()
        .count()?;
    Ok(active > 0)
}

/// End one worktree of a conversation that ended: whether it was removed.
fn end_one(context: &Context, root: &Root) -> Result<bool, LibError> {
    let main_id = root.worktree_of.as_deref().unwrap_or_default();
    let main = context.root(main_id)?;
    // only a session's worktree under runtime/worktrees, as remove#Worktree
    if !in_worktrees(context.factory.runtime_dir(), &root.path) {
        return Err(LibError::new(format!("{} is not in runtime/{DIR}", root.label)));
    }
    let lost = losses(context, root);
    let row = crate::roots::root_row(&context.facade, &root.path);
    let already_told = row.as_ref().is_some_and(|row| {
        row.get("worktreeEndedDate")
            .is_some_and(|date| !moqui_lib::object::is_empty(date))
    });
    match ending(lost.as_deref(), already_told) {
        Ending::Remove => {
            let location = root.path.display().to_string();
            remove(context, main, root)?;
            forget(context, &root.path)?;
            audit_git(
                context,
                main,
                "worktree-remove",
                json!({ "location": location, "conversationEnded": root.conversation_id }),
            );
            Ok(true)
        }
        Ending::Keep { tell } => {
            // two ends heard at once (the rule's and one asked again) tell its user once: the first here marks it
            let marked = tell && moqui_lib::sync::lock(told()).insert(root.path.display().to_string());
            if marked {
                if let Some(mut row) = row {
                    row.set("worktreeEndedDate", moqui_core::user::now_value());
                    row.update(&context.facade)?;
                }
                tell_kept(root, main, lost.as_deref().unwrap_or("changes"));
            }
            Ok(false)
        }
    }
}

#[cfg(test)]
#[path = "worktree_tests.rs"]
mod tests;
