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

//! Hosting services of `org.moqui.git.GitServices` (and `GitReviewServices.merge#MergeRequest`): the repository
//! list and push log, a directory with each entry's last commit, refs, compare, merge, archive, commit statuses and
//! webhooks. No Java counterpart. Each checks the repository's rights (`AT_GIT_REPOSITORY`, or the drive's rule for a
//! drive's repository) as the git server does; the rows are `moqui.*` entities that entity filters do not reach, so
//! they are read only here. Guide: `docs/interfaces/Git-Hosting.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use gix::ObjectId;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use super::{
    add_caught, add_error, add_message, add_refusal, change_value, count, flag, hidden_guard, number, out,
    path_segments, provider_and_id, text, viewable,
};
use moqui_core::context::{Error, ErrorKind, ExecutionContext};
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::rust_service;

use crate::hosting::{CheckResult, Compare, MergeOutcome, MergeSource, RefRules, RefWrite};
use crate::merge::{Mergeability, Method};
use crate::rules::{self, BranchRule};
use crate::server::path::GIT_PATH_REDIRECT;
use crate::values::{commit_value, map, opt_text, timestamp};
use crate::{rows_guard, GitProvider, GIT_REPOSITORY};

const GIT_COMMIT_STATUS: &str = "moqui.resource.GitCommitStatus";
const GIT_WEBHOOK: &str = "moqui.resource.GitWebhook";
pub(crate) const GIT_WEBHOOK_STATE: &str = "moqui.resource.GitWebhookState";
const GIT_MERGE_REQUEST: &str = "moqui.resource.GitMergeRequest";
const GIT_MERGE_REQUEST_REVIEWER: &str = "moqui.resource.GitMergeRequestReviewer";
const SYSTEM_MESSAGE: &str = "moqui.service.message.SystemMessage";
const SYSTEM_MESSAGE_ERROR: &str = "moqui.service.message.SystemMessageError";

/// The states of a commit status, as GitHub's.
const STATES: [&str; 4] = ["pending", "success", "failure", "error"];

/// Webhook calls give up after this long.
const WEBHOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub(crate) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_repository_access)?;
    rust_service!(map, find_repositories)?;
    rust_service!(map, set_repository_path)?;
    rust_service!(map, find_updates)?;
    rust_service!(map, get_update_contexts)?;
    rust_service!(map, get_tree)?;
    rust_service!(map, create_ref)?;
    rust_service!(map, delete_ref)?;
    rust_service!(map, get_compare)?;
    rust_service!(map, merge_refs)?;
    rust_service!(map, archive_repository)?;
    rust_service!(map, unarchive_repository)?;
    rust_service!(map, update_repository)?;
    rust_service!(map, get_branch_rules)?;
    rust_service!(map, create_commit_status)?;
    rust_service!(map, get_commit_statuses)?;
    rust_service!(map, queue_webhook_push)?;
    rust_service!(map, queue_webhook_event)?;
    rust_service!(map, send_webhook_delivery)?;
    rust_service!(map, test_webhook)?;
    rust_service!(map, check_webhook_url)?;
    rust_service!(map, get_webhook_limits)?;
    rust_service!(map, merge_merge_request)?;
    rust_service!(map, get_merge_request_approvals)?;
    Ok(())
}

pub(super) type Parameters = BTreeMap<String, Value>;
pub(super) type Out = Result<BTreeMap<String, Value>, LibError>;

pub(super) fn none() -> Out {
    Ok(BTreeMap::new())
}

fn field(row: &EntityValue, name: &str) -> Option<String> {
    row.get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .filter(|text| !text.trim().is_empty())
}

fn field_value(row: &EntityValue, name: &str) -> Value {
    row.get(name).cloned().unwrap_or(Value::Null)
}

fn opt(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::string)
}

fn id_value(id: Option<ObjectId>) -> Value {
    id.map_or(Value::Null, |id| Value::string(id.to_string()))
}

/// A list parameter: a List, or a comma separated text.
pub(super) fn list_param(parameters: &Parameters, key: &str) -> Vec<String> {
    match parameters.get(key) {
        Some(Value::List(items)) => items
            .iter()
            .map(to_plain_string)
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect(),
        Some(value) if !is_empty(value) => to_plain_string(value)
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// A Boolean parameter that is unset (`None`), or true or false.
fn tri(parameters: &Parameters, key: &str) -> Option<bool> {
    text(parameters, key).map(|value| matches!(value.as_str(), "true" | "Y" | "y"))
}

/// Whether the current user may do `action` (view, create, update, delete) on the repository, by its authorization
/// or as a member of the drive it holds.
pub(super) fn may(repository_id: &str, action: &str) -> bool {
    crate::server::permitted(repository_id, action)
}

/// [`may`], where the answer only decides what is told and refuses nothing: no refusal is recorded.
pub(super) fn may_unrecorded(repository_id: &str, action: &str) -> bool {
    crate::server::permitted_unrecorded(repository_id, action)
}

/// The provider and repository id when the user may do `action`; otherwise the error recorded.
pub(super) fn allowed(parameters: &Parameters, action: &str) -> Option<(GitProvider, String)> {
    let (provider, id) = provider_and_id(parameters, true)?;
    if action == "view" {
        return viewable(parameters);
    }
    if may(&id, action) {
        return Some((provider, id));
    }
    if may(&id, "view") {
        add_error(format!("you may not {action} in repository {id}"));
    } else {
        add_error(format!("repository {id} not found"));
    }
    None
}

fn current_user() -> Option<String> {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
}

fn username_of(entity: &EntityFacade, user_id: &str) -> Option<String> {
    let _rows = rows_guard();
    entity
        .find("moqui.security.UserAccount")
        .ok()?
        .eq("userId", Value::string(user_id))
        .one()
        .ok()
        .flatten()
        .and_then(|row| field(&row, "username"))
}

fn repository_row(entity: &EntityFacade, id: &str) -> Result<Option<EntityValue>, LibError> {
    let _rows = rows_guard();
    entity.find(GIT_REPOSITORY)?.eq("repositoryId", Value::string(id)).one()
}

/// The page of a list: `pageIndex` and `pageSize` (20; `pageNoLimit` for all).
fn page(parameters: &Parameters) -> (usize, usize) {
    if flag(parameters, "pageNoLimit") {
        return (0, usize::MAX);
    }
    (
        number(parameters, "pageIndex", 0),
        number(parameters, "pageSize", 20).max(1),
    )
}

// ---- access, the repository list and the push log ----

/// `get#GitRepositoryAccess`: what the current user may do in a repository. Out: `canView`, `canCreate`,
/// `canUpdate`, `canDelete`, `archived`.
///
/// `userId`, another user, is asked for only with authorization disabled (else an error): the rights are decided as
/// that user with authorization on ([`moqui_core::user::as_user`]); a user who is not found, or whose account is
/// closed, may do nothing.
fn get_repository_access(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((_, id)) = provider_and_id(parameters, true) else {
        return none();
    };
    let current = current_user();
    let other = text(parameters, "userId").filter(|user| current.as_deref() != Some(user.as_str()));
    if let Some(other) = &other {
        if !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
            add_error(format!(
                "the access of another user ({other}) is asked for only with authorization disabled"
            ));
            return none();
        }
    }
    let archived = repository_row(facade, &id)
        .ok()
        .flatten()
        .is_some_and(|row| field(&row, "archivedDate").is_some());
    let rights = || ["view", "create", "update", "delete"].map(|action| may_unrecorded(&id, action));
    let [view, create, update, delete] = match &other {
        Some(other) => moqui_core::user::as_user(other, rights).unwrap_or([false; 4]),
        None => rights(),
    };
    Ok(out([
        ("canView", Value::Bool(view)),
        ("canCreate", Value::Bool(create)),
        ("canUpdate", Value::Bool(update)),
        ("canDelete", Value::Bool(delete)),
        ("archived", Value::Bool(archived)),
    ]))
}

/// `find#GitRepositories`: the repositories the user may view, by id, paged; archived ones and those a mirror set made
/// only when asked. Out:
/// `repositoryList`, `repositoryListCount`.
fn find_repositories(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let wanted: Vec<String> = list_param(parameters, "repositoryIdList");
    let search = text(parameters, "text").map(|text| text.to_lowercase());
    let kind = text(parameters, "repositoryKind");
    let archived_only = flag(parameters, "archivedOnly");
    let include_archived = archived_only || flag(parameters, "includeArchived");
    // the mirrors of the mirror sets, hundreds of them, are given to who asks for them or names one
    let mirror_set = text(parameters, "mirrorSetId");
    let include_sets = mirror_set.is_some() || !wanted.is_empty() || flag(parameters, "includeMirrorSets");
    let rows = {
        let _rows = rows_guard();
        let mut find = facade.find(GIT_REPOSITORY)?.order_by("repositoryId", false);
        if !wanted.is_empty() {
            find = find.condition(Condition::is_in(
                "repositoryId",
                wanted.iter().map(Value::string).collect(),
            ));
        }
        if let Some(kind) = &kind {
            find = find.eq("repositoryKind", Value::string(kind));
        }
        if let Some(mirror_set) = &mirror_set {
            find = find.eq("mirrorSetId", Value::string(mirror_set));
        } else if !include_sets {
            find = find.condition(Condition::is_null("mirrorSetId"));
        }
        find.list()?
    };
    let mut visible: Vec<EntityValue> = Vec::new();
    for row in rows.iter() {
        let id = field(row, "repositoryId").unwrap_or_default();
        let archived = field(row, "archivedDate").is_some();
        if (archived && !include_archived) || (archived_only && !archived) {
            continue;
        }
        if let Some(search) = &search {
            let haystack = format!(
                "{} {} {}",
                id.to_lowercase(),
                field(row, "repositoryPath").unwrap_or_default().to_lowercase(),
                field(row, "description").unwrap_or_default().to_lowercase()
            );
            if !haystack.contains(search.as_str()) {
                continue;
            }
        }
        if may_unrecorded(&id, "view") {
            visible.push(row.clone());
        }
    }
    let total = visible.len();
    let (index, size) = page(parameters);
    let shown: Vec<EntityValue> = visible
        .into_iter()
        .skip(index.saturating_mul(size))
        .take(size)
        .collect();
    // open merge requests of the page's repositories, in one query
    let mut open: HashMap<String, i64> = HashMap::new();
    if !shown.is_empty() {
        let _rows = rows_guard();
        let ids: Vec<Value> = shown
            .iter()
            .filter_map(|row| field(row, "repositoryId"))
            .map(Value::string)
            .collect();
        for row in facade
            .find(GIT_MERGE_REQUEST)?
            .condition(Condition::is_in("repositoryId", ids))
            .condition(Condition::is_in(
                "statusId",
                vec![Value::string("GmrOpen"), Value::string("GmrDraft")],
            ))
            .select_field("repositoryId")
            .select_field("mergeRequestId")
            .list()?
            .iter()
        {
            *open.entry(field(row, "repositoryId").unwrap_or_default()).or_default() += 1;
        }
    }
    // the head and the last change are the repositories' state rows (GitRepositoryState)
    let shown_ids: Vec<String> = shown.iter().filter_map(|row| field(row, "repositoryId")).collect();
    let states = crate::repository_states(facade, &shown_ids)?;
    let state_value = |id: &str, name: &str| states.get(id).map_or(Value::Null, |state| field_value(state, name));
    let list: Vec<Value> = shown
        .iter()
        .map(|row| {
            let id = field(row, "repositoryId").unwrap_or_default();
            map([
                ("repositoryId", Value::string(&id)),
                ("repositoryPath", field_value(row, "repositoryPath")),
                ("description", field_value(row, "description")),
                (
                    "repositoryKind",
                    Value::string(field(row, "repositoryKind").unwrap_or_else(|| "local".into())),
                ),
                (
                    "branch",
                    Value::string(field(row, "branch").unwrap_or_else(|| "main".into())),
                ),
                ("headCommitId", state_value(&id, "headCommitId")),
                ("lastUpdateDate", state_value(&id, "lastUpdateDate")),
                ("archivedDate", field_value(row, "archivedDate")),
                ("defaultMergeMethodEnumId", field_value(row, "defaultMergeMethodEnumId")),
                ("remoteUrl", shown_remote_url(row, &id)),
                ("mirrorSetId", field_value(row, "mirrorSetId")),
                ("openMergeRequestCount", Value::I64(open.get(&id).copied().unwrap_or(0))),
            ])
        })
        .collect();
    Ok(out([
        ("repositoryList", Value::List(list)),
        ("repositoryListCount", count(total)),
        ("pageIndex", count(index)),
        ("pageSize", count(if size == usize::MAX { total } else { size })),
    ]))
}

/// The most contexts `get#GitUpdateEventContexts` answers.
const MAX_EVENT_CONTEXTS: usize = 50;

/// `get#GitUpdateEventContexts`: the contexts the rules of `event` had from an update of the push log, built as the
/// events build them (`events::context`), for trying a rule's condition against a recorded push. For who may push to
/// the repository, as the whole log is (they hold the user, the push options and object ids), and listing only the
/// commits that user reads by id. Out: `contextList`
/// (`label`, `context`), `truncated` (some were left out).
fn get_update_contexts(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "update") else {
        return none();
    };
    let Some(update_id) = text(parameters, "updateId") else {
        add_error("name the update (updateId) of the push log");
        return none();
    };
    let event = text(parameters, "event").unwrap_or_else(|| "post-receive".to_string());
    let contexts = match provider.event_contexts(&id, &update_id, &event, MAX_EVENT_CONTEXTS) {
        Ok(contexts) => contexts,
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let truncated = contexts.truncated;
    let list = contexts
        .contexts
        .into_iter()
        .map(|context| {
            map([
                ("label", Value::string(context.label)),
                ("context", Value::Map(context.fields.into_iter().collect())),
            ])
        })
        .collect();
    Ok(out([
        ("contextList", Value::List(list)),
        ("truncated", Value::Bool(truncated)),
    ]))
}

/// `find#GitUpdates`: a repository's push log, newest first, each with its refs. Out: `updateList`,
/// `updateListCount`.
///
/// A caller without the update right is given what a reader may know: no address, no object id that no ref reaches
/// now, no row of a push for review whose head is not read, no text of a refusal or of a rule's error (they name
/// objects and say what a rule checks), and a count of the rows it was given, one more while rows may follow, not
/// of the log.
fn find_updates(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = viewable(parameters) else {
        return none();
    };
    // the whole log is for who may push: a reader is told no address, and no object id that no ref reaches now (the
    // old tip of a forced or deleted branch, the head of a hidden or replaced push for review), which would be a
    // name to ask the store by
    let whole = may_unrecorded(&id, "update");
    let (index, size) = page(parameters);
    let _rows = rows_guard();
    let mut find = facade
        .find(crate::events::GIT_UPDATE)?
        .eq("repositoryId", Value::string(&id));
    if let Some(source) = text(parameters, "source") {
        find = find.eq("source", Value::string(source));
    }
    let total = if whole { find.clone().count()? } else { 0 };
    let rows = find
        .order_by("updateDate", true)
        .order_by("updateId", true)
        .offset(i64::try_from(index.saturating_mul(size)).unwrap_or(i64::MAX))
        .limit(i64::try_from(size).unwrap_or(i64::MAX))
        .list()?;
    let ids: Vec<Value> = rows
        .iter()
        .filter_map(|row| field(row, "updateId"))
        .map(Value::string)
        .collect();
    let mut refs: HashMap<String, Vec<Value>> = HashMap::new();
    let mut withheld: HashSet<String> = HashSet::new();
    if !ids.is_empty() {
        let ref_rows = facade
            .find(crate::events::GIT_UPDATE_REF)?
            .condition(Condition::is_in("updateId", ids))
            .order_by("refName", false)
            .list()?;
        let reached: Option<HashSet<String>> = if whole {
            None
        } else {
            let named: Vec<ObjectId> = ref_rows
                .iter()
                .flat_map(|row| [field(row, "oldObjectId"), field(row, "newObjectId")])
                .flatten()
                .filter_map(|hex| ObjectId::from_hex(hex.as_bytes()).ok())
                .collect();
            let repo = provider.repo(&id)?;
            Some(
                provider
                    .reachable_of(&repo, &named)?
                    .into_iter()
                    .map(|id| id.to_string())
                    .collect(),
            )
        };
        let shown = |row: &EntityValue, name: &str| match (&reached, field(row, name)) {
            (Some(reached), Some(hex)) if !reached.contains(&hex) => Value::Null,
            (_, hex) => opt(hex),
        };
        for row in ref_rows.iter() {
            let name = field(row, "refName").unwrap_or_default();
            let update_id = field(row, "updateId").unwrap_or_default();
            let new = shown(row, "newObjectId");
            if name.starts_with(crate::reach::REVIEW_REFS) && matches!(new, Value::Null) && reached.is_some() {
                // a push for review whose head a reader does not read: not its row either
                withheld.insert(update_id);
                continue;
            }
            refs.entry(update_id).or_default().push(map([
                ("refName", Value::string(&name)),
                ("shortName", Value::string(crate::browse::short_name(&name))),
                ("changeType", field_value(row, "changeType")),
                ("oldObjectId", shown(row, "oldObjectId")),
                ("newObjectId", new),
                (
                    "result",
                    match (whole, field(row, "result").as_deref()) {
                        (true, _) => field_value(row, "result"),
                        (false, Some(made @ ("ok" | "pending"))) => Value::string(made),
                        (false, _) => Value::string("refused"),
                    },
                ),
            ]));
        }
    }
    // an update is left out only when all of its refs were
    withheld.retain(|update_id| !refs.contains_key(update_id));
    let mut users: HashMap<String, Option<String>> = HashMap::new();
    let list: Vec<Value> = rows
        .iter()
        .filter(|row| !withheld.contains(&field(row, "updateId").unwrap_or_default()))
        .map(|row| {
            let update_id = field(row, "updateId").unwrap_or_default();
            let user_id = field(row, "userId");
            let username = user_id.as_ref().and_then(|user| {
                users
                    .entry(user.clone())
                    .or_insert_with(|| username_of(facade, user))
                    .clone()
            });
            map([
                ("updateId", Value::string(&update_id)),
                ("source", field_value(row, "source")),
                ("transport", field_value(row, "transport")),
                ("userId", opt(user_id)),
                ("username", opt(username)),
                (
                    "remoteAddress",
                    if whole {
                        field_value(row, "remoteAddress")
                    } else {
                        Value::Null
                    },
                ),
                ("updateDate", field_value(row, "updateDate")),
                ("ecaStatus", field_value(row, "ecaStatus")),
                (
                    // the interface's name for the row's lastError
                    "ecaError",
                    if whole {
                        field_value(row, "lastError")
                    } else {
                        Value::Null
                    },
                ),
                ("processedDate", field_value(row, "processedDate")),
                ("refList", Value::List(refs.remove(&update_id).unwrap_or_default())),
            ])
        })
        .collect();
    let total = if whole {
        total
    } else {
        // what was given so far, and one more while the log may go on
        let full_page = size != usize::MAX && rows.iter().count() >= size;
        let before = if size == usize::MAX {
            0
        } else {
            index.saturating_mul(size)
        };
        i64::try_from(before.saturating_add(list.len()).saturating_add(usize::from(full_page))).unwrap_or(i64::MAX)
    };
    Ok(out([
        ("updateList", Value::List(list)),
        ("updateListCount", Value::I64(total)),
    ]))
}

// ---- the tree, refs, compare, merge ----

fn commit_summary(commit: &crate::ops::CommitDetails) -> Value {
    map([
        ("commitId", Value::string(commit.id.to_string())),
        ("shortId", Value::string(commit.id.to_hex_with_len(10).to_string())),
        ("summary", Value::string(commit.summary())),
        ("authorName", opt_text(&commit.author.name)),
        ("authorEmail", opt_text(&commit.author.email)),
        ("authorDate", timestamp(commit.author.seconds)),
        ("committerDate", timestamp(commit.committer.seconds)),
        (
            "moquiUserId",
            crate::ops::user_of(&commit.message).map_or(Value::Null, Value::string),
        ),
    ])
}

/// `get#GitTree`: the directory at `path` in `revision`, each entry with its last commit. Out: `commitId`, `branch`,
/// `isFile`, `entryList`; nothing when the revision or the path names nothing.
fn get_tree(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = viewable(parameters) else {
        return none();
    };
    let _hidden = hidden_guard(parameters);
    let revision = text(parameters, "revision").unwrap_or_default();
    let with_last = text(parameters, "withLastCommit").is_none() || flag(parameters, "withLastCommit");
    match provider.tree(&id, &revision, &path_segments(parameters, "path"), with_last) {
        Ok(Some(listing)) => Ok(out([
            ("commitId", Value::string(listing.commit.to_string())),
            ("branch", opt(listing.branch)),
            ("isFile", Value::Bool(listing.is_file)),
            (
                "entryList",
                Value::List(
                    listing
                        .entries
                        .iter()
                        .map(|entry| {
                            map([
                                ("name", Value::string(&entry.name)),
                                ("path", Value::string(&entry.path)),
                                ("type", Value::string(entry.kind)),
                                ("objectId", Value::string(entry.id.to_string())),
                                (
                                    "size",
                                    entry.size.map_or(Value::Null, |size| {
                                        Value::I64(i64::try_from(size).unwrap_or(i64::MAX))
                                    }),
                                ),
                                ("lfs", Value::Bool(entry.lfs_oid.is_some())),
                                ("lfsOid", opt(entry.lfs_oid.clone())),
                                ("lastCommit", entry.last.as_ref().map_or(Value::Null, commit_summary)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])),
        Ok(None) => none(),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

/// A ref name from a parameter and its type: `refs/...` as it is, else a branch (or a tag with `refType` tag).
fn full_ref(name: &str, ref_type: Option<&str>) -> String {
    if name.starts_with("refs/") {
        name.to_string()
    } else if ref_type == Some("tag") {
        format!("refs/tags/{name}")
    } else {
        format!("refs/heads/{name}")
    }
}

fn valid_ref(name: &str) -> bool {
    crate::hosting::valid_ref_name(name)
}

/// `create#GitRef`: a branch, or a tag (annotated when a message is given), at a revision. Needs create. Out:
/// `refName`, `objectId`, `commitId`.
fn create_ref(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "create") else {
        return none();
    };
    let Some(name) = text(parameters, "refName") else {
        add_error("refName is required");
        return none();
    };
    let ref_type = text(parameters, "refType");
    let full = full_ref(name.trim(), ref_type.as_deref());
    if !valid_ref(&full) {
        add_error(format!("{name} is not a valid branch or tag name"));
        return none();
    }
    let revision = text(parameters, "revision").unwrap_or_default();
    let outcome = (|| -> Result<Result<(ObjectId, ObjectId), String>, moqui_core::context::Error> {
        let Some(commit) = provider.resolve_commit(&id, &revision)? else {
            return Ok(Err(format!("{revision} names no commit in repository {id}")));
        };
        if provider.ref_of(&id, &full)?.is_some() {
            return Ok(Err(format!("{} already exists", crate::browse::short_name(&full))));
        }
        let target = match text(parameters, "message").filter(|_| full.starts_with("refs/tags/")) {
            Some(message) => provider.write_tag(&id, crate::browse::short_name(&full), commit, &message)?,
            None => commit,
        };
        let written = provider.write_refs(
            &id,
            &[RefWrite {
                name: full.clone(),
                expected: None,
                new: Some(target),
            }],
            RefRules::Direct,
            None,
            None,
        )?;
        Ok(match written.into_iter().next() {
            Some(Ok(())) => Ok((target, commit)),
            Some(Err(reason)) => Err(reason),
            None => Err("no ref written".into()),
        })
    })();
    match outcome {
        Ok(Ok((target, commit))) => Ok(out([
            ("refName", Value::string(&full)),
            ("objectId", Value::string(target.to_string())),
            ("commitId", Value::string(commit.to_string())),
        ])),
        Ok(Err(reason)) => {
            add_refusal(reason);
            none()
        }
        Err(err) => {
            add_refusal(err.message());
            none()
        }
    }
}

/// `delete#GitRef`: delete a branch or tag. Needs delete; the default branch cannot be deleted.
fn delete_ref(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "delete") else {
        return none();
    };
    let Some(name) = text(parameters, "refName") else {
        add_error("refName is required");
        return none();
    };
    let outcome = (|| -> Result<Result<(), String>, moqui_core::context::Error> {
        let full = if name.starts_with("refs/") {
            Some(name.clone())
        } else if let Some(ref_type) = text(parameters, "refType") {
            Some(full_ref(&name, Some(&ref_type)))
        } else {
            provider.ref_of(&id, &name)?.map(|(full, _)| full)
        };
        let Some(full) = full else {
            return Ok(Err(format!("no branch or tag {name}")));
        };
        let Some((_, current)) = provider.ref_of(&id, &full)? else {
            return Ok(Err(format!("no branch or tag {name}")));
        };
        let written = provider.write_refs(
            &id,
            &[RefWrite {
                name: full,
                expected: Some(current),
                new: None,
            }],
            RefRules::Direct,
            None,
            None,
        )?;
        Ok(written.into_iter().next().unwrap_or(Err("no ref written".into())))
    })();
    match outcome {
        Ok(Ok(())) => none(),
        Ok(Err(reason)) => {
            add_refusal(reason);
            none()
        }
        Err(err) => {
            add_refusal(err.message());
            none()
        }
    }
}

fn mergeability_entries(checked: &Mergeability) -> Vec<(&'static str, Value)> {
    vec![
        (
            "mergeable",
            Value::Bool(!checked.merged && checked.conflicts.is_empty()),
        ),
        ("alreadyMerged", Value::Bool(checked.merged)),
        ("fastForward", Value::Bool(checked.fast_forward)),
        ("baseCommitId", id_value(checked.base)),
        (
            "conflictPaths",
            Value::List(checked.conflicts.iter().map(Value::string).collect()),
        ),
    ]
}

/// How long a visitor's comparison waits for one of the others to end.
const VISITOR_WAIT: Duration = Duration::from_secs(2);

/// The comparisons running for visitors who are not signed in (`get#GitCompare` with `forVisitor`), at most
/// `git-server` `anonymous-max-concurrent` at once, apart from the clones and downloads that setting counts: a
/// comparison may walk a long history, and signed-in users keep the server's threads for theirs.
struct VisitorComparisons {
    running: Mutex<usize>,
    ended: Condvar,
    max: usize,
}

/// One running comparison of [`VisitorComparisons`], until it is dropped.
struct VisitorSlot(Arc<VisitorComparisons>);

impl VisitorComparisons {
    fn new(max: usize) -> Self {
        Self {
            running: Mutex::new(0),
            ended: Condvar::new(),
            max,
        }
    }

    /// The current factory's.
    fn current() -> Option<Arc<Self>> {
        let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))?;
        Some(factory.extension(|factory| Self::new(crate::server::anonymous_share(factory))))
    }

    /// A slot, waited for up to `wait`; `None` when none is free by then.
    fn take(self: &Arc<Self>, wait: Duration) -> Option<VisitorSlot> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut running, _) = self
            .ended
            .wait_timeout_while(running, wait, |running| *running >= self.max)
            .unwrap_or_else(PoisonError::into_inner);
        if *running >= self.max {
            return None;
        }
        *running += 1;
        Some(VisitorSlot(Arc::clone(self)))
    }
}

impl Drop for VisitorSlot {
    fn drop(&mut self) {
        *self.0.running.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.ended.notify_one();
    }
}

/// `get#GitCompare`: what `head` has that `base` lacks: the merge base, the commits (oldest first), ahead and behind,
/// the files changed from the merge base with their stats (not with `withFiles` false), and with `withDiffs` each
/// file's diff as the `moqui-diff` html and as hunks of numbered lines. With `checkMergeable` a trial merge of head
/// into base. Out: nothing when either names no commit.
fn get_compare(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = viewable(parameters) else {
        return none();
    };
    let base = text(parameters, "base").unwrap_or_default();
    let Some(head) = text(parameters, "head") else {
        add_error("head is required");
        return none();
    };
    let with_diffs = flag(parameters, "withDiffs");
    let with_files = with_diffs || text(parameters, "withFiles").is_none() || flag(parameters, "withFiles");
    let _hidden = hidden_guard(parameters);
    // the head in another repository of the fork network, which the user may view too
    let head_repository = text(parameters, "headRepositoryId").filter(|other| *other != id);
    if let Some(other) = &head_repository {
        let network = |repository: &str| provider.definition(repository).ok().and_then(|found| found.network);
        if !may(other, "view") || network(other).is_none() {
            add_error(format!("repository {other} not found"));
            return none();
        }
        if network(other) != network(&id) {
            add_error(format!(
                "GitNotInNetwork: {other} and {id} are not forks of one repository"
            ));
            return none();
        }
    }
    let _slot = if flag(parameters, "forVisitor") {
        let slot = VisitorComparisons::current().and_then(|comparisons| comparisons.take(VISITOR_WAIT));
        if slot.is_none() {
            add_error("GitBusy: other comparisons are being made for visitors now; try again in a moment, or sign in");
            return none();
        }
        slot
    } else {
        None
    };
    match provider.compare(
        &id,
        &base,
        &head,
        head_repository.as_deref(),
        Compare {
            files: with_files,
            diffs: with_diffs,
            only: text(parameters, "path").filter(|path| !path.is_empty()).as_deref(),
            mergeable: flag(parameters, "checkMergeable"),
        },
    ) {
        Ok(Some(compared)) => {
            let (mut insertions, mut deletions) = (0, 0);
            // the diffs a caller asks for: one file's (path), at most maxDiffLines changed lines in all and at most
            // maxFileDiffLines in one file (0: no bound; a file past either is listed with diffOmitted and no diff, and
            // the files after it are still given), and the html only with withHtml; with diffLineLimit a file's hunks
            // have only the lines of that window from diffLineOffset (diff_window)
            let only = text(parameters, "path").filter(|path| !path.is_empty());
            let max_lines = number(parameters, "maxDiffLines", 0);
            let max_file_lines = number(parameters, "maxFileDiffLines", 0);
            let line_offset = number(parameters, "diffLineOffset", 0);
            let line_limit = number(parameters, "diffLineLimit", 0);
            let with_html =
                text(parameters, "withHtml").is_none_or(|value| matches!(value.as_str(), "true" | "Y" | "y"));
            let mut given = 0usize;
            let files: Vec<Value> = compared
                .files
                .iter()
                .enumerate()
                .map(|(position, (change, file))| {
                    // past the first files, only the one asked for has its lines (the others their counts)
                    let full = position < crate::hosting::MAX_COMPARE_FILES
                        || only.as_deref().is_some_and(|path| path == change.path);
                    let mut value = match file {
                        Some(file) => change_value(change, Some(file)),
                        None => change_value(change, None),
                    };
                    if let (Value::Map(entries), Some(Some(text))) = (&mut value, file.as_ref().map(|file| &file.diff))
                    {
                        insertions += text.stats.insertions;
                        deletions += text.stats.deletions;
                        let changed = text.stats.insertions + text.stats.deletions;
                        let wanted = only.as_deref().is_none_or(|path| path == change.path);
                        let within = (max_lines == 0 || given + changed <= max_lines)
                            && (max_file_lines == 0 || changed <= max_file_lines);
                        if with_diffs && wanted && within && full {
                            given += changed;
                            if with_html {
                                entries.insert("html".to_string(), Value::string(text.render_html()));
                            }
                            diff_window(entries, text, line_offset, line_limit);
                        } else if with_diffs && wanted {
                            entries.insert("diffOmitted".to_string(), Value::Bool(true));
                        }
                    }
                    if let Value::Map(entries) = &mut value {
                        entries.insert("diffed".to_string(), Value::Bool(file.is_some()));
                    }
                    value
                })
                .collect();
            let mut entries = vec![
                ("baseCommitId", Value::string(compared.base.to_string())),
                ("headCommitId", Value::string(compared.head.to_string())),
                ("mergeBaseId", id_value(compared.merge_base)),
                ("aheadBy", count(compared.ahead)),
                ("behindBy", count(compared.behind)),
                (
                    "commitList",
                    Value::List(compared.commits.iter().map(commit_value).collect()),
                ),
                ("commitsTruncated", Value::Bool(compared.ahead > compared.commits.len())),
                ("fileList", Value::List(files)),
                ("filesTruncated", Value::Bool(compared.files_cut)),
                ("insertions", count(insertions)),
                ("deletions", count(deletions)),
            ];
            if let Some(checked) = &compared.mergeability {
                entries.extend(mergeability_entries(checked));
            }
            Ok(out(entries))
        }
        Ok(None) => none(),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

/// `merge#GitRefs`: merge a source revision into a target branch by `method` (a merge commit by default,
/// fast-forward, squash or rebase), as the current user; refused on a conflict, by the branch rules (a protected
/// target changes through a merge request), or when the target already has the source. With `checkOnly` a trial
/// merge that changes nothing (view is enough). Out: `commitId` (the target's new head), `madeCommitIds`, and the
/// mergeability: `mergeable`, `alreadyMerged`, `fastForward`, `baseCommitId`, `conflictPaths`.
fn merge_refs(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let check_only = flag(parameters, "checkOnly");
    let Some((provider, id)) = allowed(parameters, if check_only { "view" } else { "update" }) else {
        return none();
    };
    let (Some(source), Some(target)) = (text(parameters, "source"), text(parameters, "target")) else {
        add_error("source and target are required");
        return none();
    };
    let Some(method) = Method::parse(&text(parameters, "method").unwrap_or_default()) else {
        add_error("method must be GmmMerge, GmmFastForward, GmmSquash or GmmRebase");
        return none();
    };
    let message = text(parameters, "message");
    let _hidden = hidden_guard(parameters);
    match provider.merge_refs(
        &id,
        MergeSource::Revision(&source),
        &target,
        method,
        message.as_deref(),
        None,
        check_only,
        None,
        None,
        None,
    ) {
        Ok(outcome) => Ok(merge_out(outcome)),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

fn merge_out(outcome: MergeOutcome) -> BTreeMap<String, Value> {
    match outcome {
        MergeOutcome::Checked(checked) => out(mergeability_entries(&checked)),
        MergeOutcome::Merged(merged) => out([
            ("commitId", Value::string(merged.head.to_string())),
            (
                "madeCommitIds",
                Value::List(merged.made.iter().map(|id| Value::string(id.to_string())).collect()),
            ),
            ("mergeable", Value::Bool(true)),
            ("conflictPaths", Value::List(Vec::new())),
        ]),
        MergeOutcome::Refused { reason, conflicts } => {
            add_refusal(reason);
            out([
                ("mergeable", Value::Bool(false)),
                (
                    "conflictPaths",
                    Value::List(conflicts.iter().map(Value::string).collect()),
                ),
            ])
        }
    }
}

// ---- the repository: archive and settings ----

fn set_row(facade: &EntityFacade, id: &str, fields: &[(&str, Value)]) -> Result<(), LibError> {
    let _rows = rows_guard();
    let mut row = EntityValue::make(facade, GIT_REPOSITORY)?;
    row.set("repositoryId", Value::string(id));
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.update(facade)?;
    Ok(())
}

/// The open (and draft) merge requests of a repository closed, as it is archived. How many.
fn close_open_merge_requests(facade: &EntityFacade, id: &str) -> Result<i64, LibError> {
    let _rows = rows_guard();
    facade
        .find(GIT_MERGE_REQUEST)?
        .eq("repositoryId", Value::string(id))
        .condition(Condition::is_in(
            "statusId",
            vec![Value::string("GmrOpen"), Value::string("GmrDraft")],
        ))
        .update_all([
            ("statusId".to_string(), Value::string("GmrClosed")),
            ("closedDate".to_string(), moqui_core::user::now_value()),
            ("lastUpdatedDate".to_string(), moqui_core::user::now_value()),
        ])
}

/// `archive#GitRepository`: read only from now (pushes, ref writes, merges and writes refused), its open merge
/// requests closed, left out of the lists. Needs delete.
fn archive_repository(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "delete") else {
        return none();
    };
    let outcome = set_row(facade, &id, &[("archivedDate", moqui_core::user::now_value())])
        .and_then(|()| close_open_merge_requests(facade, &id));
    provider.row_changed(&id);
    match outcome {
        Ok(closed) => {
            add_message(format!("Archived repository {id}; {closed} open merge requests closed"));
            Ok(out([("closedMergeRequestCount", Value::I64(closed))]))
        }
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

/// `unarchive#GitRepository`: writable again. Needs delete.
fn unarchive_repository(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "delete") else {
        return none();
    };
    let outcome = set_row(facade, &id, &[("archivedDate", Value::Null)]);
    provider.row_changed(&id);
    if let Err(err) = outcome {
        add_caught(err.message(), &err);
    }
    none()
}

/// `update#GitRepository`: the description, the default branch (an existing branch), the default merge method
/// (GmmMerge or GmmSquash) and whether pipelines run (`pipelinesEnabled`; an operator's to turn on for the storage of a
/// drive or a wiki space). Needs delete.
fn update_repository(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = allowed(parameters, "delete") else {
        return none();
    };
    let mut fields: Vec<(&str, Value)> = Vec::new();
    if parameters.contains_key("description") {
        fields.push(("description", opt(text(parameters, "description"))));
    }
    if let Some(method) = text(parameters, "defaultMergeMethodEnumId") {
        if !matches!(method.as_str(), "GmmMerge" | "GmmSquash") {
            add_error("the default merge method is GmmMerge or GmmSquash");
            return none();
        }
        fields.push(("defaultMergeMethodEnumId", Value::string(method)));
    }
    if parameters.contains_key("pipelinesEnabled") {
        let enabled = text(parameters, "pipelinesEnabled");
        match enabled.as_deref() {
            None | Some("N") => {}
            Some("Y") => {
                if crate::ci::queue::is_storage(facade, &id)?
                    && !crate::ci::service::pools::operator("turning pipelines on for a drive or a wiki space")
                {
                    return none();
                }
            }
            Some(_) => {
                add_error("pipelinesEnabled is Y, N or empty");
                return none();
            }
        }
        fields.push(("pipelinesEnabled", opt(enabled)));
    }
    let branch = text(parameters, "branch").map(|branch| branch.trim_start_matches("refs/heads/").to_string());
    if let Some(branch) = &branch {
        match provider.ref_of(&id, &format!("refs/heads/{branch}")) {
            Ok(Some(_)) => fields.push(("branch", Value::string(branch))),
            Ok(None) => {
                add_error(format!("no branch {branch} in repository {id}"));
                return none();
            }
            Err(err) => {
                add_caught(err.message(), &err);
                return none();
            }
        }
    }
    if fields.is_empty() {
        return none();
    }
    let outcome = set_row(facade, &id, &fields);
    if let (Ok(()), Some(branch)) = (&outcome, &branch) {
        provider.change_default_branch(&id, branch);
    }
    provider.row_changed(&id);
    if let Err(err) = outcome {
        add_caught(err.message(), &err);
    }
    none()
}

/// `set#GitRepositoryPath`: the path git URLs carry for a repository (`moqui/mr-moqui`), or none (then its id is its
/// address). Needs update. Paths are one path whatever their case (`repositoryPathKey`). The path it had stays a way to
/// it (`GitRepositoryPathRedirect`), until a repository takes that path. Refused: a path that is not one
/// ([`crate::server::path::check_path`]), a path of one segment that is not the repository's own id (a one-segment
/// address is an id's, so no path can stand in front of another repository's id), and another repository's path. Out:
/// `oldRepositoryPath`.
fn set_repository_path(parameters: &Parameters, facade: &EntityFacade) -> Out {
    use crate::server::path::{check_path, path_key};
    let Some((provider, id)) = allowed(parameters, "update") else {
        return none();
    };
    let new_path = text(parameters, "repositoryPath").map(|path| path.trim().to_string());
    let Some(row) = repository_row(facade, &id)? else {
        add_error(format!("repository {id} not found"));
        return none();
    };
    let old_path = field(&row, "repositoryPath");
    let old_key = field(&row, "repositoryPathKey").or_else(|| old_path.as_deref().map(path_key));
    let new_key = new_path.as_deref().map(path_key);
    if new_path == old_path && new_key == field(&row, "repositoryPathKey") {
        return Ok(out([("oldRepositoryPath", opt(old_path))]));
    }
    if let (Some(path), Some(key)) = (&new_path, &new_key) {
        if let Err(why) = check_path(path) {
            add_error(format!("{path} is not a repository path: {why}"));
            return none();
        }
        if !path.contains('/') && *path != id {
            add_error(format!(
                "{path} is not a repository path for {id}: a path of one segment is the repository's own id"
            ));
            return none();
        }
        let _rows = rows_guard();
        let taken = facade
            .find(GIT_REPOSITORY)?
            .eq("repositoryPathKey", Value::string(key))
            .list()?
            .iter()
            .any(|other| field(other, "repositoryId").as_deref() != Some(id.as_str()));
        if taken {
            add_error(format!("the path {path} is another repository's"));
            return none();
        }
    }
    let outcome = (|| -> Result<(), LibError> {
        let _rows = rows_guard();
        set_row(
            facade,
            &id,
            &[
                ("repositoryPath", opt(new_path.clone())),
                ("repositoryPathKey", opt(new_key.clone())),
            ],
        )?;
        // the path is this repository's now, whatever repository had it once
        if let Some(key) = &new_key {
            facade
                .find(GIT_PATH_REDIRECT)?
                .eq("oldPathKey", Value::string(key))
                .delete_all()?;
        }
        if let (Some(old), Some(key)) = (&old_path, &old_key) {
            if new_key.as_ref() != Some(key) {
                let mut redirect = EntityValue::make(facade, GIT_PATH_REDIRECT)?;
                redirect.set("oldPathKey", Value::string(key));
                redirect.set("oldPath", Value::string(old));
                redirect.set("repositoryId", Value::string(&id));
                redirect.set("createdDate", moqui_core::user::now_value());
                redirect.create_or_update(facade)?;
            }
        }
        Ok(())
    })();
    provider.row_changed(&id);
    match outcome {
        Ok(()) => Ok(out([("oldRepositoryPath", opt(old_path))])),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

// ---- branch rules ----

/// Whether the caller is told which user groups the branch rules and the environments of repository `id` name: who
/// maintains it (the delete right on it, which changes both), and a call with authorization disabled. Anyone else who views
/// it is told that a group is set. Every answer that has a group asks this (docs/interfaces/Git-Hosting.md, "Branch
/// rules"; docs/interfaces/Pipelines.md, "Deployments").
pub(crate) fn tells_groups(id: &str) -> bool {
    ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) || may_unrecorded(id, "delete")
}

/// A rule as `get#GitBranchRules` answers it; `told`: with the ids of its groups ([`tells_groups`]).
fn rule_value(rule: &BranchRule, told: bool) -> Value {
    let group = |group: &Option<String>| opt(group.clone().filter(|_| told));
    map([
        ("branchRuleId", Value::string(&rule.id)),
        ("refPattern", Value::string(&rule.pattern)),
        ("allowForcePush", Value::Bool(rule.allow_force_push)),
        ("allowDelete", Value::Bool(rule.allow_delete)),
        ("requireMergeRequest", Value::Bool(rule.require_merge_request)),
        ("requiredApprovals", Value::I64(i64::from(rule.required_approvals))),
        ("dismissStaleApprovals", Value::Bool(rule.dismiss_stale_approvals)),
        ("excludePusherApprovals", Value::Bool(rule.exclude_pusher_approvals)),
        (
            "requiredStatusContexts",
            Value::List(rule.required_contexts.iter().map(Value::string).collect()),
        ),
        (
            "allowedMergeMethods",
            Value::List(rule.allowed_methods.iter().map(Value::string).collect()),
        ),
        ("pushUserGroupId", group(&rule.push_group)),
        ("pushGroupSet", Value::Bool(rule.push_group.is_some())),
        (
            "protectedPaths",
            Value::List(rule.protected_paths.iter().map(Value::string).collect()),
        ),
        ("pathApproverGroupId", group(&rule.path_group)),
        ("pathApproverGroupSet", Value::Bool(rule.path_group.is_some())),
    ])
}

/// `get#GitBranchRules`: the branch rules of a repository that name a ref (all of them without one), and what they
/// ask together. Out: `ruleList`, `protected`, `requireMergeRequest`, `requiredApprovals`, `dismissStaleApprovals`,
/// `excludePusherApprovals`, `requiredStatusContexts`, `allowedMergeMethods` (empty: any), `mayPushDirectly`, `mayMerge`.
/// A rule's groups are named to who maintains the repository ([`tells_groups`]).
fn get_branch_rules(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((_, id)) = viewable(parameters) else {
        return none();
    };
    let found: Vec<BranchRule> = match text(parameters, "refName") {
        Some(name) => {
            let full = full_ref(&name, text(parameters, "refType").as_deref());
            match rules::rules_for(facade, &id, &full) {
                Ok(found) => found,
                Err(err) => {
                    add_caught(err.message(), &err);
                    return none();
                }
            }
        }
        None => {
            let _rows = rows_guard();
            facade
                .find(rules::GIT_BRANCH_RULE)?
                .eq("repositoryId", Value::string(&id))
                .order_by("refPattern", false)
                .list()?
                .iter()
                .map(BranchRule::of)
                .collect()
        }
    };
    let mut contexts: Vec<String> = Vec::new();
    let mut methods: Option<Vec<String>> = None;
    for rule in &found {
        for context in &rule.required_contexts {
            if !contexts.contains(context) {
                contexts.push(context.clone());
            }
        }
        if !rule.allowed_methods.is_empty() {
            methods = Some(match methods {
                None => rule.allowed_methods.clone(),
                Some(kept) => kept
                    .into_iter()
                    .filter(|method| rule.allowed_methods.contains(method))
                    .collect(),
            });
        }
    }
    let full = text(parameters, "refName").map(|name| full_ref(&name, text(parameters, "refType").as_deref()));
    let direct = full.as_ref().is_none_or(|full| {
        rules::check_direct(&found, full, rules::RefChangeKind::Update, &rules::current_user_in).is_ok()
    });
    let merger = full
        .as_ref()
        .is_none_or(|full| rules::check_merger(&found, full, &rules::current_user_in).is_ok());
    let told = found
        .iter()
        .any(|rule| rule.push_group.is_some() || rule.path_group.is_some())
        && tells_groups(&id);
    Ok(out([
        (
            "ruleList",
            Value::List(found.iter().map(|rule| rule_value(rule, told)).collect()),
        ),
        ("protected", Value::Bool(!found.is_empty())),
        (
            "requireMergeRequest",
            Value::Bool(found.iter().any(|rule| rule.require_merge_request)),
        ),
        (
            "requiredApprovals",
            Value::I64(i64::from(
                found.iter().map(|rule| rule.required_approvals).max().unwrap_or(0),
            )),
        ),
        (
            "dismissStaleApprovals",
            Value::Bool(found.iter().any(|rule| rule.dismiss_stale_approvals)),
        ),
        (
            "excludePusherApprovals",
            Value::Bool(found.iter().any(|rule| rule.exclude_pusher_approvals)),
        ),
        (
            "requiredStatusContexts",
            Value::List(contexts.iter().map(Value::string).collect()),
        ),
        (
            "allowedMergeMethods",
            Value::List(methods.unwrap_or_default().iter().map(Value::string).collect()),
        ),
        (
            "protectedPaths",
            Value::List(
                found
                    .iter()
                    .flat_map(|rule| rule.protected_paths.iter())
                    .map(Value::string)
                    .collect(),
            ),
        ),
        ("mayPushDirectly", Value::Bool(direct)),
        ("mayMerge", Value::Bool(merger)),
    ]))
}

// ---- commit statuses ----

fn status_value(row: &EntityValue, facade: &EntityFacade) -> Value {
    let created_by = field(row, "createdByUserId");
    let creator = created_by.as_ref().and_then(|user| username_of(facade, user));
    map([
        ("commitStatusId", field_value(row, "commitStatusId")),
        ("id", field_value(row, "commitStatusId")),
        ("commitId", field_value(row, "commitId")),
        (
            "context",
            Value::string(field(row, "context").unwrap_or_else(|| "default".into())),
        ),
        ("state", field_value(row, "stateCode")),
        ("targetUrl", field_value(row, "targetUrl")),
        ("target_url", field_value(row, "targetUrl")),
        ("description", field_value(row, "description")),
        ("createdByUserId", opt(created_by)),
        ("creator", opt(creator)),
        ("createdDate", field_value(row, "createdDate")),
        ("created_at", field_value(row, "createdDate")),
    ])
}

/// `create#GitCommitStatus`: a check of a commit by outside CI, in GitHub's shape (`state`, `target_url` or
/// `targetUrl`, `description`, `context`). Needs a push right on the repository; the commit must be one the caller
/// reads there ([`GitProvider::resolve_commit`]): an id no ref reaches is answered as a commit that is not there,
/// so a status is not attached to a hidden merge request's head but by the application (`includeHidden`, with
/// authorization disabled). Out: the status, with GitHub's names too (`id`, `target_url`, `created_at`).
fn create_commit_status(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = provider_and_id(parameters, true) else {
        return none();
    };
    let _hidden = hidden_guard(parameters);
    if !["create", "update", "delete"].iter().any(|action| may(&id, action)) {
        if may(&id, "view") {
            add_error(format!("posting a commit status needs a push right on repository {id}"));
        } else {
            add_error(format!("repository {id} not found"));
        }
        return none();
    }
    let state = text(parameters, "state").unwrap_or_default().to_lowercase();
    if !STATES.contains(&state.as_str()) {
        add_error("state must be pending, success, failure or error");
        return none();
    }
    // the contexts a hosting application keeps for the system (git-server reserved-status-contexts: an agreement
    // check, its CI engine) are written with authorization disabled only, so a required check is not met by a user
    // with a push right posting it. None by default: an outside CI posts ci/... with a user's token
    let context = text(parameters, "context").unwrap_or_default();
    let reserved = crate::setting("reserved-status-contexts");
    let reserved = reserved
        .split(',')
        .map(str::trim)
        .find(|prefix| !prefix.is_empty() && context.starts_with(prefix));
    if let Some(prefix) = reserved {
        if !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
            add_error(format!(
                "GitReservedContext: the status contexts that start with {prefix} are written by the system only"
            ));
            return none();
        }
    }
    let Some(revision) = text(parameters, "commitId") else {
        add_error("commitId is required");
        return none();
    };
    let commit = match provider.resolve_commit(&id, &revision) {
        Ok(Some(commit)) => commit,
        Ok(None) => {
            add_error(format!("no commit {revision} in repository {id}"));
            return none();
        }
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let target_url = text(parameters, "targetUrl").or_else(|| text(parameters, "target_url"));
    if target_url
        .as_deref()
        .is_some_and(|url| !(url.starts_with("https://") || url.starts_with("http://")))
    {
        add_error("target_url must be an http or https URL");
        return none();
    }
    let _rows = rows_guard();
    let mut row = EntityValue::make(facade, GIT_COMMIT_STATUS)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("repositoryId", Value::string(&id));
    row.set("commitId", Value::string(commit.to_string()));
    row.set(
        "context",
        Value::string(text(parameters, "context").unwrap_or_else(|| "default".into())),
    );
    row.set("stateCode", Value::string(&state));
    row.set("targetUrl", opt(target_url));
    row.set("description", opt(text(parameters, "description")));
    row.set("createdByUserId", opt(current_user()));
    row.set("createdDate", moqui_core::user::now_value());
    row.create(facade)?;
    match status_value(&row, facade) {
        Value::Map(entries) => Ok(entries.into_iter().collect()),
        _ => none(),
    }
}

/// The latest status of each context of each commit of `commits` in a repository, by commit.
fn latest_statuses(
    facade: &EntityFacade,
    id: &str,
    commits: &[String],
) -> Result<BTreeMap<String, Vec<EntityValue>>, LibError> {
    let _rows = rows_guard();
    let rows = facade
        .find(GIT_COMMIT_STATUS)?
        .eq("repositoryId", Value::string(id))
        .condition(Condition::is_in(
            "commitId",
            commits.iter().map(Value::string).collect(),
        ))
        .order_by("createdDate", true)
        .list()?;
    // Newest first; two in one millisecond by their sequenced ids as numbers, which a text order gets wrong ("99999"
    // after "100000"): the longer id is the later one.
    let created = |row: &EntityValue| match row.get("createdDate") {
        Some(Value::Timestamp(stamp)) => stamp.as_millisecond(),
        Some(other) => moqui_lib::object::to_plain_string(other)
            .parse::<jiff::Timestamp>()
            .map_or(i64::MIN, |stamp| stamp.as_millisecond()),
        None => i64::MIN,
    };
    let mut rows: Vec<EntityValue> = rows.iter().cloned().collect();
    rows.sort_by_cached_key(|row| {
        let id = field(row, "commitStatusId").unwrap_or_default();
        std::cmp::Reverse((created(row), id.len(), id))
    });
    let mut by_commit: BTreeMap<String, Vec<EntityValue>> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for row in &rows {
        let commit = field(row, "commitId").unwrap_or_default();
        let context = field(row, "context").unwrap_or_else(|| "default".into());
        if seen.insert((commit.clone(), context)) {
            by_commit.entry(commit).or_default().push(row.clone());
        }
    }
    Ok(by_commit)
}

/// The combined state of statuses, as GitHub's: failure when any failed or erred, pending when any is pending,
/// success when all succeeded; empty for none.
fn combined(statuses: &[EntityValue]) -> Option<&'static str> {
    if statuses.is_empty() {
        return None;
    }
    let states: Vec<String> = statuses.iter().filter_map(|row| field(row, "stateCode")).collect();
    Some(if states.iter().any(|state| state == "failure" || state == "error") {
        "failure"
    } else if states.iter().any(|state| state == "pending") {
        "pending"
    } else {
        "success"
    })
}

/// `get#GitCommitStatuses`: the statuses of a commit (or of each of `commitIdList`), the latest of each context, and
/// the combined state. With `allStatuses` every status, newest first. Out: `state`, `statusList`, and with
/// `commitIdList` `stateByCommit` (a Map of commit id to its combined state). Of the commits the caller reads by id
/// ([`GitProvider::readable_by_id`]): the statuses of another say that it is there, and what was checked of it.
fn get_commit_statuses(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = viewable(parameters) else {
        return none();
    };
    let _hidden = hidden_guard(parameters);
    let listed = list_param(parameters, "commitIdList");
    let mut commits = Vec::new();
    if !listed.is_empty() {
        let repo = provider.repo(&id)?;
        let ids: Vec<ObjectId> = listed
            .iter()
            .filter_map(|hex| ObjectId::from_hex(hex.as_bytes()).ok())
            .collect();
        let reached = provider.reachable_of(&repo, &ids)?;
        for commit in ids {
            if reached.contains(&commit) || provider.readable_by_id(&repo, &commit)? {
                commits.push(commit.to_string());
            }
        }
    }
    if let Some(revision) = text(parameters, "commitId") {
        match provider.resolve_commit(&id, &revision) {
            Ok(Some(commit)) => commits.push(commit.to_string()),
            Ok(None) => {}
            Err(err) => {
                add_caught(err.message(), &err);
                return none();
            }
        }
    }
    if commits.is_empty() {
        return Ok(out([("statusList", Value::List(Vec::new()))]));
    }
    if flag(parameters, "allStatuses") {
        let _rows = rows_guard();
        let rows = facade
            .find(GIT_COMMIT_STATUS)?
            .eq("repositoryId", Value::string(&id))
            .condition(Condition::is_in(
                "commitId",
                commits.iter().map(Value::string).collect(),
            ))
            .order_by("createdDate", true)
            .list()?;
        return Ok(out([(
            "statusList",
            Value::List(rows.iter().map(|row| status_value(row, facade)).collect()),
        )]));
    }
    let latest = latest_statuses(facade, &id, &commits)?;
    let all: Vec<EntityValue> = latest.values().flatten().cloned().collect();
    let by_commit: BTreeMap<String, Value> = latest
        .iter()
        .map(|(commit, rows)| (commit.clone(), opt(combined(rows).map(str::to_string))))
        .collect();
    Ok(out([
        ("state", opt(combined(&all).map(str::to_string))),
        (
            "statusList",
            Value::List(all.iter().map(|row| status_value(row, facade)).collect()),
        ),
        ("stateByCommit", Value::Map(by_commit.into_iter().collect())),
    ]))
}

// ---- webhooks ----

/// The active webhooks of a repository that take `event`.
fn webhooks_for(facade: &EntityFacade, id: &str, event: &str) -> Result<Vec<EntityValue>, LibError> {
    let _rows = rows_guard();
    Ok(facade
        .find(GIT_WEBHOOK)?
        .eq("repositoryId", Value::string(id))
        .condition(Condition::or(vec![
            Condition::is_null("disabled"),
            Condition::not_equals("disabled", Value::string("Y")),
        ]))
        .list()?
        .iter()
        .filter(|row| {
            let events = field(row, "events").unwrap_or_default();
            events.trim().is_empty() || events.split(',').any(|item| item.trim() == event)
        })
        .cloned()
        .collect())
}

pub(crate) fn repository_json(id: &str, branch: &str) -> serde_json::Value {
    let base = crate::server::public_base_url();
    // as GitHub: the name is the last segment of the path, the full name the path
    let path = crate::server::path::path_of(id);
    let name = path.rsplit('/').next().unwrap_or(&path);
    serde_json::json!({
        "id": id,
        "name": name,
        "full_name": path,
        "clone_url": format!("{base}/git/{path}.git"),
        "default_branch": branch,
    })
}

fn sender_json(facade: &EntityFacade, user_id: Option<&str>) -> serde_json::Value {
    match user_id {
        Some(user_id) => serde_json::json!({
            "user_id": user_id,
            "login": username_of(facade, user_id).unwrap_or_else(|| user_id.to_string()),
        }),
        None => serde_json::Value::Null,
    }
}

/// Queue a delivery of `payload` to a webhook: a SystemMessage of type GitWebhook, sent soon after (and retried by
/// `retry#GitWebhookDeliveries`). Its id.
fn queue_delivery(webhook: &EntityValue, event: &str, payload: &serde_json::Value, send_now: bool) -> Option<String> {
    let webhook_id = field(webhook, "webhookId").unwrap_or_default();
    let mut parameters = BTreeMap::new();
    parameters.insert("systemMessageTypeId".to_string(), Value::string("GitWebhook"));
    // angle brackets as JSON escapes (the same text to a JSON reader): a service parameter takes none, and a
    // title or a commit message has them
    let body = payload.to_string().replace('<', "\\u003c").replace('>', "\\u003e");
    parameters.insert("messageText".to_string(), Value::string(body));
    parameters.insert("receiverId".to_string(), Value::string(&webhook_id));
    parameters.insert("docType".to_string(), Value::string(event));
    parameters.insert("docSubType".to_string(), opt(field(webhook, "repositoryId")));
    parameters.insert("sendNow".to_string(), Value::Bool(send_now));
    // the delivery is the framework's own row, whoever's change it tells of (a reader's merge request): written
    // with authorization off, as the provider's other rows are
    let options = moqui_core::service::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    match moqui_core::service::call::sync_with(
        "org.moqui.impl.SystemMessageServices.queue#SystemMessage",
        &parameters,
        &options,
    ) {
        Ok(result) => result.get("systemMessageId").map(to_plain_string),
        Err(err) => {
            tracing::error!(webhook = %webhook_id, event, "webhook delivery not queued: {err}");
            None
        }
    }
}

/// `queue#GitWebhookPush`: for the framework's post-receive rule: a push event per branch that changed and a tag
/// event per tag, to each active webhook that takes it. A webhook that cannot be queued is logged and the others
/// still are.
fn queue_webhook_push(parameters: &Parameters, facade: &EntityFacade) -> Out {
    // its user, source and ref updates are taken as given, and each event is signed with the webhook's secret
    if !super::internal_call() {
        add_error("queue#GitWebhookPush is called by the framework's gitECA rule only");
        return none();
    }
    let Some((provider, id)) = provider_and_id(parameters, true) else {
        return none();
    };
    let push_hooks = webhooks_for(facade, &id, "push")?;
    let tag_hooks = webhooks_for(facade, &id, "tag")?;
    if push_hooks.is_empty() && tag_hooks.is_empty() {
        return none();
    }
    if let Err(why) = crate::outbound_allowed(&id, crate::Outbound::Webhook, "push") {
        tracing::info!(repository = %id, "webhook deliveries not queued: {why}");
        return none();
    }
    let refs: Vec<BTreeMap<String, Value>> = match parameters.get("refUpdates") {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Map(entries) => Some(entries.clone().into_iter().collect()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let user_id = text(parameters, "userId");
    let source = text(parameters, "source").unwrap_or_else(|| "push".into());
    let branch = provider
        .refs(&id, "refs/heads/")
        .map(|refs| refs.branch)
        .unwrap_or_else(|_| "main".into());
    let mut queued = 0;
    for reference in refs {
        let name = text(&reference, "refName").unwrap_or_default();
        let (event, hooks) = if name.starts_with("refs/tags/") {
            ("tag", &tag_hooks)
        } else if name.starts_with("refs/heads/") {
            ("push", &push_hooks)
        } else {
            continue;
        };
        if hooks.is_empty() {
            continue;
        }
        let old = text(&reference, "oldId");
        let new = text(&reference, "newId");
        let change = text(&reference, "changeType").unwrap_or_default();
        let mut commits = Vec::new();
        let mut total = 0;
        if let Some(new) = new.as_deref().filter(|_| event == "push") {
            let range = provider.compare(&id, old.as_deref().unwrap_or(""), new, None, Compare::default());
            if let (Some(_), Ok(Some(compared))) = (&old, &range) {
                total = compared.ahead;
                commits = compared.commits.iter().rev().take(20).rev().cloned().collect();
            } else if old.is_none() {
                if let Ok(page) = provider.log(&id, new, &[], None, 20) {
                    total = page.commits.len();
                    commits = page.commits.into_iter().rev().collect();
                }
            }
        }
        let commit_json = |commit: &crate::ops::CommitDetails| {
            serde_json::json!({
                "id": commit.id.to_string(),
                "message": commit.message,
                "timestamp": jiff::Timestamp::from_second(commit.author.seconds).map(|t| t.to_string()).unwrap_or_default(),
                "author": {"name": commit.author.name, "email": commit.author.email},
                "committer": {"name": commit.committer.name, "email": commit.committer.email},
            })
        };
        let payload = serde_json::json!({
            "event": event,
            "ref": name,
            "before": old.clone().unwrap_or_else(|| "0".repeat(40)),
            "after": new.clone().unwrap_or_else(|| "0".repeat(40)),
            "created": change == "create",
            "deleted": change == "delete",
            "forced": change == "force",
            "source": source,
            "repository": repository_json(&id, &branch),
            "pusher": sender_json(facade, user_id.as_deref()),
            "sender": sender_json(facade, user_id.as_deref()),
            "commits": commits.iter().map(commit_json).collect::<Vec<_>>(),
            "head_commit": commits.last().map(commit_json),
            "total_commits": total,
        });
        for hook in hooks {
            if queue_delivery(hook, event, &payload, true).is_some() {
                queued += 1;
            }
        }
    }
    Ok(out([("queuedCount", count(queued))]))
}

/// `queue#GitWebhookEvent`: an event of the repository (`merge_request`, with an `action`) to each active webhook
/// that takes it, with `payload` (a Map) as its body beside the repository and the sender. Needs update on the
/// repository (or authorization disabled, as the framework's services and an application call it): the event is
/// signed with each webhook's secret, so who may queue one is who may change the repository.
fn queue_webhook_event(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if allowed(parameters, "update").is_none() {
        return none();
    }
    queue_event(parameters, facade)
}

/// [`queue_webhook_event`] for a service of this crate that checked its caller itself.
fn queue_event(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some((provider, id)) = provider_and_id(parameters, true) else {
        return none();
    };
    let Some(event) = text(parameters, "event") else {
        add_error("event is required");
        return none();
    };
    let hooks = webhooks_for(facade, &id, &event)?;
    if hooks.is_empty() {
        return Ok(out([("queuedCount", count(0))]));
    }
    if let Err(why) = crate::outbound_allowed(&id, crate::Outbound::Webhook, &event) {
        tracing::info!(repository = %id, event, "webhook deliveries not queued: {why}");
        return Ok(out([("queuedCount", count(0))]));
    }
    let branch = provider
        .refs(&id, "refs/heads/")
        .map(|refs| refs.branch)
        .unwrap_or_else(|_| "main".into());
    let mut payload = match parameters.get("payload") {
        Some(value @ Value::Map(_)) => moqui_lib::json::to_json(value),
        _ => serde_json::json!({}),
    };
    if let serde_json::Value::Object(object) = &mut payload {
        object.insert("event".into(), serde_json::Value::String(event.clone()));
        if let Some(action) = text(parameters, "action") {
            object.insert("action".into(), serde_json::Value::String(action));
        }
        object.insert("repository".into(), repository_json(&id, &branch));
        object.insert("sender".into(), sender_json(facade, current_user().as_deref()));
    }
    let queued = hooks
        .iter()
        .filter(|hook| queue_delivery(hook, &event, &payload, true).is_some())
        .count();
    Ok(out([("queuedCount", count(queued))]))
}

/// Queue the `merge_request` event `action` of the merge request `row` for its repository's webhooks, with the
/// payload `queue#MergeRequestEvent` sends. Nothing for a hidden one: its title, text and head are not sent to a
/// webhook before the application shows it.
pub(crate) fn queue_merge_request_event(facade: &EntityFacade, row: &EntityValue, action: &str) -> Out {
    if field(row, "hiddenDate").is_some() {
        return Ok(out([("queuedCount", count(0))]));
    }
    let status = field(row, "statusId").unwrap_or_default();
    let state = match status.as_str() {
        "GmrDraft" => "draft",
        "GmrOpen" => "open",
        "GmrMerged" => "merged",
        "GmrClosed" => "closed",
        other => other,
    };
    let repository_id = field(row, "repositoryId").unwrap_or_default();
    let author = field(row, "authorUserId");
    let author_name = author.as_deref().and_then(|user| username_of(facade, user)).or(author);
    let num = field(row, "mergeRequestNum").unwrap_or_default();
    let mut event = BTreeMap::new();
    event.insert("repositoryId".to_string(), Value::string(&repository_id));
    event.insert("event".to_string(), Value::string("merge_request"));
    event.insert("action".to_string(), Value::string(action));
    event.insert(
        "payload".to_string(),
        map([(
            "merge_request",
            map([
                ("id", field_value(row, "mergeRequestId")),
                ("number", field_value(row, "mergeRequestNum")),
                ("title", field_value(row, "title")),
                ("description", field_value(row, "description")),
                ("state", Value::string(state)),
                ("draft", Value::Bool(status == "GmrDraft")),
                ("source_branch", field_value(row, "sourceRef")),
                ("target_branch", field_value(row, "targetRef")),
                (
                    "source_repository",
                    Value::string(field(row, "sourceRepositoryId").unwrap_or(repository_id)),
                ),
                (
                    "pushed_for_review",
                    Value::Bool(field(row, "pushedForReview").as_deref() == Some("Y")),
                ),
                (
                    "head_ref",
                    Value::string(format!("{}{num}/head", crate::reach::MERGE_REQUEST_REFS)),
                ),
                ("head_sha", field_value(row, "headCommitId")),
                ("base_sha", field_value(row, "baseCommitId")),
                ("merge_commit_sha", field_value(row, "mergeCommitId")),
                ("author", opt(author_name)),
            ]),
        )]),
    );
    queue_event(&event, facade)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The `sha256=<hex>` signature of a body with a webhook's secret, as GitHub's `X-Hub-Signature-256`.
pub(crate) fn signature(secret: &str, body: &[u8]) -> String {
    use hmac::{KeyInit, Mac};
    let mut mac = <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(secret.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(body);
    format!("sha256={}", hex(&mac.finalize().into_bytes()))
}

/// Whether a webhook may go to `url`, as a mirror's URL is checked: https, or http only with `git-server`
/// `webhook-private-network`, and no user or password in it (SEC-GIT-16): a delivery carries commit messages, author
/// addresses and its signature, and a URL's credential would be kept in clear and answered by `find#GitWebhooks`. A
/// query is allowed, as some receivers take their key in it: it is kept as the rest of the address is, in clear and read
/// by the repository's maintainers, and left out of logs and messages.
fn webhook_url_allowed(url: &str) -> Result<(), String> {
    crate::server::smart_http::check_webhook_url(url, crate::setting("webhook-private-network") == "true")
}

/// The most webhooks a repository has, when `git-server` `max-webhooks` does not say.
const DEFAULT_MAX_WEBHOOKS: i64 = 20;

/// `get#GitWebhookLimits`: for `store#GitWebhook` and `retry#GitWebhookDeliveries` (SEC-GIT-18): `maxWebhooks`, the
/// most webhooks of a repository (`git-server` `max-webhooks`, 20; 0 none), and `passSeconds`, how long a pass of the
/// retries starts sends (`queue-pass-seconds`, 300; 0 no bound). With `startPass`, `passMayStart`: whether a pass of
/// the retries may start now, at least `queue-pass-gap-seconds` after the last (300; 0 no gap), recorded as started.
fn get_webhook_limits(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let most = super::max_per_repository("max-webhooks", DEFAULT_MAX_WEBHOOKS);
    let pass = crate::queue_pass_seconds().and_then(|seconds| i64::try_from(seconds).ok());
    let start = matches!(parameters.get("startPass"), Some(Value::Bool(true)))
        || text(parameters, "startPass").as_deref() == Some("true");
    Ok(out([
        ("maxWebhooks", Value::I64(if most == i64::MAX { 0 } else { most })),
        ("passSeconds", Value::I64(pass.unwrap_or(0))),
        (
            "passMayStart",
            Value::Bool(!start || crate::queue_pass_may_start("webhooks")),
        ),
    ]))
}

/// `check#GitWebhookUrl`: [`webhook_url_allowed`] for `store#GitWebhook`; an error says why not.
fn check_webhook_url(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let url = text(parameters, "url").unwrap_or_default();
    if let Err(why) = webhook_url_allowed(&url) {
        add_error(format!("Webhook URL {}: {why}", moqui_lib::http::redacted(&url)));
    }
    none()
}

/// A repository's `remoteUrl` as the list answers it (SEC-GIT-16): only to who may delete the repository (who may set
/// it), and a URL's user, password and query left out.
fn shown_remote_url(row: &EntityValue, id: &str) -> Value {
    match field(row, "remoteUrl") {
        Some(url) if may_unrecorded(id, "delete") => Value::string(if url.contains("://") {
            moqui_lib::http::redacted(&url)
        } else {
            url
        }),
        _ => Value::Null,
    }
}

/// POST a webhook's body. The status, or why it was not sent.
pub(crate) fn deliver(url: &str, event: &str, delivery: &str, secret: Option<&str>, body: &str) -> Result<u16, String> {
    webhook_url_allowed(url).map_err(|why| format!("{}: {why}", moqui_lib::http::redacted(url)))?;
    let private = crate::setting("webhook-private-network") == "true";
    let sim = ExecutionContext::with_current(|ec| ec.factory().entity().is_some_and(|entity| entity.sim_active()))
        .unwrap_or(false);
    let client = moqui_lib::http::RestClient::new()
        .private_network(private)
        .timeout(WEBHOOK_TIMEOUT)
        .max_response_bytes(64 * 1024)
        .truncate_body(true)
        .redirects(0, false);
    let mut call = client
        .post(url)
        .header("user-agent", "Moqui-Webhook/1.0")
        .header("x-moqui-event", event)
        .header("x-moqui-delivery", delivery);
    if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
        let signed = signature(secret, body.as_bytes());
        call = call
            .header("x-hub-signature-256", signed.clone())
            .header("x-moqui-signature-256", signed);
    }
    let mut traced = moqui_core::outbound::ClientCall::start("POST", url);
    for (name, value) in traced.headers() {
        call = call.header(name, value);
    }
    match call.text("application/json", body).send(sim) {
        Ok(response) => {
            traced.status(response.status());
            Ok(response.status())
        }
        Err(err) => {
            traced.error(err.message());
            Err(err.to_string())
        }
    }
}

/// The outcome of an attempt on the webhook's state (`GitWebhookState`, not the webhook's own row), in a transaction
/// of its own: a failed delivery rolls its send back.
fn record_attempt(facade: &EntityFacade, webhook_id: &str, status: &str) {
    let _rows = rows_guard();
    let outcome = (|| -> Result<(), LibError> {
        facade.transactions_for(GIT_WEBHOOK_STATE)?.run(
            moqui_core::transaction::TransactionAttribute::ForceNew,
            None,
            || {
                let mut state = EntityValue::make(facade, GIT_WEBHOOK_STATE)?;
                state.set("webhookId", Value::string(webhook_id));
                state.set("lastDeliveryDate", moqui_core::user::now_value());
                state.set("lastDeliveryStatus", Value::string(status));
                state.create_or_update(facade)?;
                Ok(())
            },
        )
    })();
    if let Err(err) = outcome {
        tracing::error!(webhook = webhook_id, "webhook delivery not recorded: {err}");
    }
}

/// `send#GitWebhookDelivery`: the send service of SystemMessage type GitWebhook: POST the message's JSON to its
/// webhook's URL, signed with the webhook's secret. A status that is not 2xx, or no answer, is an error, so the
/// message stays to be retried. Out: `remoteMessageId` (the HTTP status).
fn send_webhook_delivery(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(message_id) = text(parameters, "systemMessageId") else {
        add_error("systemMessageId is required");
        return none();
    };
    let _rows = rows_guard();
    let Some(message) = facade
        .find(SYSTEM_MESSAGE)?
        .eq("systemMessageId", Value::string(&message_id))
        .one()?
    else {
        add_error(format!("no system message {message_id}"));
        return none();
    };
    let webhook_id = field(&message, "receiverId").unwrap_or_default();
    let Some(webhook) = facade
        .find(GIT_WEBHOOK)?
        .eq("webhookId", Value::string(&webhook_id))
        .one()?
    else {
        add_error(format!("webhook {webhook_id} of message {message_id} is gone"));
        return none();
    };
    let event = field(&message, "docType").unwrap_or_else(|| "push".into());
    let body = field(&message, "messageText").unwrap_or_else(|| "{}".into());
    let url = field(&webhook, "url").unwrap_or_default();
    drop(_rows);
    let sent = match webhook.secret_text("secret") {
        Ok(secret) => deliver(&url, &event, &message_id, secret.as_deref(), &body),
        Err(err) => Err(err.to_string()),
    };
    match sent {
        Ok(status) => {
            record_attempt(facade, &webhook_id, &status.to_string());
            if (200..300).contains(&status) {
                Ok(out([("remoteMessageId", Value::string(status.to_string()))]))
            } else {
                add_error(format!(
                    "webhook {webhook_id} at {} answered HTTP {status}",
                    moqui_lib::http::redacted(&url)
                ));
                none()
            }
        }
        Err(reason) => {
            record_attempt(facade, &webhook_id, "error");
            add_error(format!("webhook {webhook_id} not delivered: {reason}"));
            none()
        }
    }
}

/// `test#GitWebhook`: send a `ping` event to a webhook now, recorded as its other deliveries are. Needs delete on its
/// repository. Out: `systemMessageId`, `statusCode`, `delivered`, `errorText`.
fn test_webhook(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(webhook_id) = text(parameters, "webhookId") else {
        add_error("webhookId is required");
        return none();
    };
    let webhook = {
        let _rows = rows_guard();
        facade
            .find(GIT_WEBHOOK)?
            .eq("webhookId", Value::string(&webhook_id))
            .one()?
    };
    let Some(webhook) = webhook else {
        add_error(format!("no webhook {webhook_id}"));
        return none();
    };
    let repository_id = field(&webhook, "repositoryId").unwrap_or_default();
    let mut scoped = parameters.clone();
    scoped.insert("repositoryId".into(), Value::string(&repository_id));
    let Some((provider, id)) = allowed(&scoped, "delete") else {
        return none();
    };
    let branch = provider
        .refs(&id, "refs/heads/")
        .map(|refs| refs.branch)
        .unwrap_or_else(|_| "main".into());
    let payload = serde_json::json!({
        "event": "ping",
        "zen": "Moqui says hello",
        "hook_id": webhook_id,
        "repository": repository_json(&id, &branch),
        "sender": sender_json(facade, current_user().as_deref()),
    });
    let Some(message_id) = queue_delivery(&webhook, "ping", &payload, false) else {
        add_error("the test delivery could not be queued");
        return none();
    };
    let sent = moqui_core::service::sync(
        "org.moqui.impl.SystemMessageServices.send#ProducedSystemMessage",
        &[("systemMessageId".to_string(), Value::string(&message_id))]
            .into_iter()
            .collect(),
    );
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text().join("; ");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    let (status, delivered, recorded_error) = {
        let _rows = rows_guard();
        let delivery = facade
            .find(SYSTEM_MESSAGE)?
            .eq("systemMessageId", Value::string(&message_id))
            .one()?;
        let delivered = delivery
            .as_ref()
            .is_some_and(|row| field(row, "statusId").as_deref() == Some("SmsgSent"));
        let status = match delivery.as_ref().and_then(|row| field(row, "remoteMessageId")) {
            Some(remote) => Some(remote),
            None => facade
                .find(GIT_WEBHOOK_STATE)?
                .eq("webhookId", Value::string(&webhook_id))
                .one()?
                .and_then(|row| field(&row, "lastDeliveryStatus")),
        };
        // The last error SystemMessage saved, only needed when the ping was not sent.
        let recorded_error = if delivered {
            None
        } else {
            facade
                .find(SYSTEM_MESSAGE_ERROR)?
                .eq("systemMessageId", Value::string(&message_id))
                .order_by("errorDate", true)
                .order_by("systemMessageErrorId", true)
                .limit(1)
                .list()?
                .iter()
                .next()
                .and_then(|row| field(row, "errorText"))
        };
        (status, delivered, recorded_error)
    };
    // SystemMessage records delivery errors and returns normally so its retry remains scheduled. Its saved outcome,
    // rather than the wrapper call returning Ok, says whether the ping reached its receiver.
    let error_text = if delivered {
        None
    } else {
        match sent {
            Err(err) => Some(err.to_string()),
            Ok(_) if !errors.is_empty() => Some(errors),
            Ok(_) => Some(recorded_error.unwrap_or_else(|| "The test delivery was not sent".to_string())),
        }
    };
    if let Some(error) = &error_text {
        add_message(format!("Test delivery failed: {error}"));
    }
    Ok(out([
        ("systemMessageId", Value::string(message_id)),
        ("statusCode", opt(status)),
        ("delivered", Value::Bool(delivered)),
        ("errorText", opt(error_text)),
    ]))
}

// ---- merging a merge request ----

/// The approvals of a merge request, by the branch rules of its target.
struct Approvals {
    /// The users whose approval counts toward `requiredApprovals`.
    counted: Vec<String>,
    /// Those left out as they pushed commits that no other approval covers (`excludePusherApprovals`).
    pushers: Vec<String>,
    /// Each counted approver with the commit their approval was given on (before `dismissStaleApprovals`, excluding
    /// uncovered pushers), for protected path checks ([`rules::check_paths`]).
    by_commit: Vec<(String, String)>,
    /// Those of `by_commit` who maintain the repository (delete), decided as that user now. Asked only where a rule
    /// leaves its protected paths to them ([`rules::maintainers_approve`]).
    maintainers: Vec<String>,
}

/// The approvals of merge request `request`, with its source at `head`, that count toward the required approvals of its
/// target's `rules`: approved (of `head` when the rules dismiss stale approvals) by a user who may push to repository
/// `id` (update), decided as that user now. A viewer's review is a comment, not an approval, and an approval stops
/// counting when its reviewer loses the push right. Its author's and its importer's (`importedByUserId`, who counts as
/// an author) never count, and where the rules ask it ([`BranchRule::exclude_pusher_approvals`]) neither does that of who
/// pushed commits no other approval covers.
fn counted_approvals(
    provider: &GitProvider,
    facade: &EntityFacade,
    id: &str,
    request: &EntityValue,
    head: &str,
    rules: &[BranchRule],
) -> Result<Approvals, LibError> {
    let mr_id = field(request, "mergeRequestId").unwrap_or_default();
    let authors = [field(request, "authorUserId"), field(request, "importedByUserId")];
    let dismiss = rules.iter().any(|rule| rule.dismiss_stale_approvals);
    // each with the commit its reviewer read
    let approved: Vec<(String, String)> = {
        let _rows = rows_guard();
        facade
            .find(GIT_MERGE_REQUEST_REVIEWER)?
            .eq("mergeRequestId", Value::string(&mr_id))
            .eq("statusId", Value::string("GmrrApproved"))
            .order_by("userId", false)
            .list()?
            .iter()
            .filter_map(|reviewer| {
                let read = field(reviewer, "reviewedCommitId").unwrap_or_default();
                field(reviewer, "userId").map(|user| (user, read))
            })
            .filter(|(user, _)| !authors.iter().flatten().any(|author| author == user))
            .collect()
    };
    let approved: Vec<(String, String)> = approved
        .into_iter()
        .filter(|(user, _)| moqui_core::user::as_user(user, || may_unrecorded(id, "update")).unwrap_or(false))
        .collect();
    let eligible: Vec<(String, String)> = approved
        .iter()
        .filter(|(_, read)| !dismiss || read == head)
        .cloned()
        .collect();
    let pushers = if rules.iter().any(|rule| rule.exclude_pusher_approvals) {
        uncovered_pushers(provider, facade, id, request, head, &eligible)?
    } else {
        Vec::new()
    };
    let counted = eligible
        .into_iter()
        .map(|(user, _)| user)
        .filter(|user| !pushers.contains(user))
        .collect();
    let by_commit: Vec<(String, String)> = approved
        .into_iter()
        .filter(|(user, _)| !pushers.contains(user))
        .collect();
    let maintainers = if rules::maintainers_approve(rules) {
        by_commit
            .iter()
            .map(|(user, _)| user)
            .filter(|user| moqui_core::user::as_user(user, || may_unrecorded(id, "delete")).unwrap_or(false))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    Ok(Approvals {
        counted,
        pushers,
        by_commit,
        maintainers,
    })
}

/// Of the users who `approved` (each with the commit they read), those who pushed a commit the merge would bring into the
/// target that no other counted approval covers: that is in the history of no commit another of them read. One left out
/// covers nothing either, so it goes on until the rest cover each other.
fn uncovered_pushers(
    provider: &GitProvider,
    facade: &EntityFacade,
    id: &str,
    request: &EntityValue,
    head: &str,
    approved: &[(String, String)],
) -> Result<Vec<String>, LibError> {
    let Ok(head) = ObjectId::from_hex(head.as_bytes()) else {
        return Ok(Vec::new());
    };
    if approved.is_empty() {
        return Ok(Vec::new());
    }
    let repo = provider.repo(id)?;
    let store = repo.store.as_ref();
    let target = format!("refs/heads/{}", field(request, "targetRef").unwrap_or_default());
    let tip = store.read_ref(&target)?;
    let brought: Vec<String> = crate::revwalk::new_commits(store, &[head], tip.as_slice())?
        .iter()
        .map(|commit| commit.id.to_string())
        .collect();
    let mut repositories = vec![id.to_string()];
    repositories.extend(field(request, "sourceRepositoryId").filter(|source| source != id));
    let users: Vec<&str> = approved.iter().map(|(user, _)| user.as_str()).collect();
    let pushed = pushers_of(provider, facade, &repositories, &brought, &users)?;
    let mut uncovered: Vec<String> = Vec::new();
    loop {
        let before = uncovered.len();
        for (user, _) in approved {
            if uncovered.contains(user) || !pushed.values().any(|users| users.contains(user)) {
                continue;
            }
            let mut covered: Vec<ObjectId> = tip.into_iter().collect();
            for (other, read) in approved {
                if other != user && !uncovered.contains(other) {
                    // one the store no longer has (a head pushed over since) covers nothing
                    covered.extend(
                        ObjectId::from_hex(read.as_bytes())
                            .ok()
                            .and_then(|read| crate::revwalk::peel_to_commit(store, &read).ok().flatten()),
                    );
                }
            }
            let theirs = crate::revwalk::new_commits(store, &[head], &covered)?
                .iter()
                .any(|commit| {
                    pushed
                        .get(&commit.id.to_string())
                        .is_some_and(|users| users.contains(user))
                });
            if theirs {
                uncovered.push(user.clone());
            }
        }
        if uncovered.len() == before {
            return Ok(uncovered);
        }
    }
}

/// Who pushed each of `commits` to one of `repositories` (`GitCommitPush`). One with nobody noted is of a mirror or an
/// import, or of a change whose note is not whole ([`crate::events::pushers_not_noted`]). Of such changes by one of
/// `users` what each brought is read from its refs.
fn pushers_of(
    provider: &GitProvider,
    facade: &EntityFacade,
    repositories: &[String],
    commits: &[String],
    users: &[&str],
) -> Result<HashMap<String, HashSet<String>>, LibError> {
    let in_repositories = || Condition::is_in("repositoryId", repositories.iter().map(Value::string).collect());
    let mut pushed: HashMap<String, HashSet<String>> = HashMap::new();
    let changes = {
        let _rows = rows_guard();
        for chunk in commits.chunks(500) {
            for row in facade
                .find("moqui.resource.GitCommitPush")?
                .condition(in_repositories())
                .condition(Condition::is_in("commitId", chunk.iter().map(Value::string).collect()))
                .list()?
                .iter()
            {
                if let Some((commit, user)) = field(row, "commitId").zip(field(row, "userId")) {
                    pushed.entry(commit).or_default().insert(user);
                }
            }
        }
        if commits.iter().all(|commit| pushed.contains_key(commit)) {
            return Ok(pushed);
        }
        facade
            .find("moqui.resource.GitUpdate")?
            .condition(in_repositories())
            .condition(Condition::is_in(
                "userId",
                users.iter().copied().map(Value::string).collect(),
            ))
            .condition(crate::events::pushers_not_noted())
            .list()?
    };
    let unknown: HashSet<&String> = commits.iter().filter(|commit| !pushed.contains_key(*commit)).collect();
    let mut found: Vec<(String, String)> = Vec::new();
    for change in changes.iter() {
        let Some(user) = field(change, "userId") else {
            continue;
        };
        match crate::events::commits_brought(provider, facade, change) {
            Ok(brought) => found.extend(
                brought
                    .into_iter()
                    .filter(|commit| unknown.contains(commit))
                    .map(|commit| (commit, user.clone())),
            ),
            // what it brought cannot be told (its commits are gone since): it may be any of them
            Err(err) => {
                tracing::warn!(
                    "the commits git change {} brought were not read: {}",
                    field(change, "updateId").unwrap_or_default(),
                    err.message()
                );
                found.extend(unknown.iter().map(|commit| ((*commit).clone(), user.clone())));
            }
        }
    }
    for (commit, user) in found {
        pushed.entry(commit).or_default().insert(user);
    }
    Ok(pushed)
}

/// The files a merge request changes from its merge base with `target` to `head`, read only when one of `rules`
/// protects a path (none otherwise; docs/interfaces/Git-Hosting.md, "Branch rules"). An error when they cannot be read:
/// the lock is then not decided, so it does not merge.
fn changed_for_lock(
    provider: &GitProvider,
    id: &str,
    target: &str,
    head: &str,
    rules: &[BranchRule],
) -> Result<Vec<String>, Error> {
    if !locks_paths(rules) {
        return Ok(Vec::new());
    }
    match provider.changed_since(id, &format!("refs/heads/{target}"), head, None)? {
        Some(changed) => rules::every_path(changed.paths, changed.cut, target)
            .map_err(|reason| Error::of_kind(ErrorKind::BadRequest, reason)),
        None => Err(Error::of_kind(
            ErrorKind::BadRequest,
            format!("GitNoSuchRef: the target {target} or the head {head} is gone"),
        )),
    }
}

/// Whether one of `rules` protects a path.
fn locks_paths(rules: &[BranchRule]) -> bool {
    rules.iter().any(|rule| !rule.protected_paths.is_empty())
}

/// Whether `user` is in `group`, decided as that user; a failure to read reads as no.
fn user_in_group(user: &str, group: &str) -> bool {
    moqui_core::user::as_user(user, || rules::current_user_in(group)).unwrap_or(false)
}

/// `get#MergeRequestApprovals`: for a viewer of the merge request's repository, the approvals that count toward the
/// target's branch rules ([`counted_approvals`]; of the current head when the rules dismiss stale approvals). Out:
/// `approvalCount`, `approverUserIdList`, `pusherUserIdList` (who approved and pushed what no other approval covers),
/// `protectedPathRefusal`, with the files that wait for an approval as `protectedPathList`, whether the rule names a group
/// that gives it as `protectedPathGroupSet` (else a maintainer of the repository does), and that group as
/// `protectedPathGroupId` for who is told of it ([`tells_groups`]).
fn get_merge_request_approvals(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(mr_id) = text(parameters, "mergeRequestId") else {
        add_error("mergeRequestId is required");
        return none();
    };
    let row = {
        let _rows = rows_guard();
        facade
            .find(GIT_MERGE_REQUEST)?
            .eq("mergeRequestId", Value::string(&mr_id))
            .one()?
    };
    let Some(row) = row else {
        add_error(format!("no merge request {mr_id}"));
        return none();
    };
    let mut scoped = parameters.clone();
    scoped.insert(
        "repositoryId".into(),
        Value::string(field(&row, "repositoryId").unwrap_or_default()),
    );
    let Some((provider, id)) = allowed(&scoped, "view") else {
        return none();
    };
    // a hidden one is its author's and the application's
    let internal = ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false);
    if field(&row, "hiddenDate").is_some() && !internal && field(&row, "authorUserId") != current_user() {
        add_error(format!("no merge request {mr_id}"));
        return none();
    }
    let target = field(&row, "targetRef").unwrap_or_default();
    let found = rules::rules_for(facade, &id, &format!("refs/heads/{target}"))?;
    let head = field(&row, "headCommitId").unwrap_or_default();
    let approvals = counted_approvals(&provider, facade, &id, &row, &head, &found)?;
    // an open one's protected paths, as merge#MergeRequest decides them; a closed or merged one has none to approve
    let open = matches!(field(&row, "statusId").as_deref(), Some("GmrOpen" | "GmrDraft"));
    let changed = if open && !head.is_empty() {
        changed_for_lock(&provider, &id, &target, &head, &found)
    } else {
        Ok(Vec::new())
    };
    let review = rules::PathReview {
        changed_paths: changed.as_deref().unwrap_or_default(),
        head: &head,
        approvals: &approvals.by_commit,
        in_group: &user_in_group,
        maintainers: &approvals.maintainers,
    };
    // what cannot be compared (its target is gone) does not merge, and the approvals are told all the same
    let path_refusal = match &changed {
        Ok(_) => rules::check_paths(&found, &review).err(),
        Err(err) => Some(err.message().to_string()),
    };
    let locked = rules::locked_paths(&found, &review);
    let group = locked.as_ref().and_then(|locked| locked.group);
    Ok(out([
        ("approvalCount", Value::I64(approvals.counted.len() as i64)),
        (
            "approverUserIdList",
            Value::List(approvals.counted.iter().map(Value::string).collect()),
        ),
        (
            "pusherUserIdList",
            Value::List(approvals.pushers.iter().map(Value::string).collect()),
        ),
        ("protectedPathRefusal", opt(path_refusal)),
        (
            "protectedPathList",
            Value::List(
                locked
                    .iter()
                    .flat_map(|locked| &locked.paths)
                    .map(|path| Value::string(*path))
                    .collect(),
            ),
        ),
        (
            "protectedPathGroupId",
            opt(group.filter(|_| tells_groups(&id)).map(str::to_string)),
        ),
        ("protectedPathGroupSet", Value::Bool(group.is_some())),
    ]))
}

/// `GitReviewServices.merge#MergeRequest`: merge an open merge request by its method (the one given, else its own,
/// else the repository's default) once the target's branch rules are met: the approvals (of the head, when stale
/// approvals are dismissed; only those of users who may push, [`counted_approvals`]), the required checks successful on
/// the head, a method they allow, and where they ask for no approval a caller of their push group. Needs update on the
/// repository. The merge request becomes merged with the target's new head; the source branch is deleted when asked
/// (a refusal there is a message, the merge stands); webhooks get a merge_request event.
fn merge_merge_request(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(mr_id) = text(parameters, "mergeRequestId") else {
        add_error("mergeRequestId is required");
        return none();
    };
    let row = {
        let _rows = rows_guard();
        facade
            .find(GIT_MERGE_REQUEST)?
            .eq("mergeRequestId", Value::string(&mr_id))
            .one()?
    };
    let Some(row) = row else {
        add_error(format!("no merge request {mr_id}"));
        return none();
    };
    let repository_id = field(&row, "repositoryId").unwrap_or_default();
    let mut scoped = parameters.clone();
    scoped.insert("repositoryId".into(), Value::string(&repository_id));
    let Some((provider, id)) = allowed(&scoped, "update") else {
        return none();
    };
    match field(&row, "statusId").as_deref() {
        Some("GmrOpen") => {}
        Some("GmrDraft") => {
            add_error("a draft merge request does not merge: mark it ready first");
            return none();
        }
        _ => {
            add_error(format!("merge request {mr_id} is not open"));
            return none();
        }
    }
    if field(&row, "hiddenDate").is_some() {
        add_error(format!(
            "merge request {mr_id} is hidden, and does not merge until it is shown"
        ));
        return none();
    }
    let source = field(&row, "sourceRef").unwrap_or_default();
    let target = field(&row, "targetRef").unwrap_or_default();
    // the head of one from a fork or pushed for review is its own ref in this repository; a branch's is the branch
    let source_repository = field(&row, "sourceRepositoryId").filter(|other| *other != id);
    let pushed = field(&row, "pushedForReview").as_deref() == Some("Y");
    let num = field(&row, "mergeRequestNum").unwrap_or_default();
    let (source_revision, source_label) = if pushed {
        (
            format!("{}{num}/head", crate::reach::MERGE_REQUEST_REFS),
            format!("merge request !{num}"),
        )
    } else if let Some(other) = &source_repository {
        (
            format!("{}{num}/head", crate::reach::MERGE_REQUEST_REFS),
            format!("{}:{source}", crate::server::path::path_of(other)),
        )
    } else {
        (format!("refs/heads/{source}"), source.clone())
    };
    let repository = repository_row(facade, &id)?;
    let method_id = text(parameters, "mergeMethodEnumId")
        .or_else(|| field(&row, "mergeMethodEnumId"))
        .or_else(|| {
            repository
                .as_ref()
                .and_then(|row| field(row, "defaultMergeMethodEnumId"))
        })
        .unwrap_or_else(|| "GmmMerge".into());
    let Some(method) = Method::parse(&method_id) else {
        add_error(format!("{method_id} is not a merge method"));
        return none();
    };
    let head = match provider.ref_of(&id, &source_revision) {
        Ok(Some((_, head))) => head,
        Ok(None) => {
            add_error(format!("GitNoSuchRef: the source {source_label} is gone"));
            return none();
        }
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    // the head the caller looked at (its diff, its checks): another now is refused, before anything is written
    if let Some(expected) = text(parameters, "expectedHeadCommitId") {
        if !expected.trim().eq_ignore_ascii_case(&head.to_string()) {
            add_error(format!(
                "GitStaleRef: the head of merge request !{num} is {head}, not {}: it moved since it was read",
                expected.trim()
            ));
            return none();
        }
    }
    let target_ref = format!("refs/heads/{target}");
    let found = rules::rules_for(facade, &id, &target_ref)?;
    let head_text = head.to_string();
    let approvals = counted_approvals(&provider, facade, &id, &row, &head_text, &found)?;
    let changed = match changed_for_lock(&provider, &id, &target, &head_text, &found) {
        Ok(changed) => changed,
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let refuse = |reason: String| {
        // a refusal with a code starts with it (docs/interfaces/Git-Hosting.md, "Errors")
        let (code, reason) = match reason.strip_prefix("GitProtectedPath: ") {
            Some(rest) => ("GitProtectedPath: ", rest.to_string()),
            None => ("", reason),
        };
        add_error(format!(
            "{code}merge request !{} cannot merge yet: {reason}",
            field(&row, "mergeRequestNum").unwrap_or_default()
        ));
    };
    let successful: Vec<String> = latest_statuses(facade, &id, &[head.to_string()])?
        .values()
        .flatten()
        .filter(|status| field(status, "stateCode").as_deref() == Some("success"))
        .filter_map(|status| field(status, "context"))
        .collect();
    if let Err(reason) = rules::check_merge(
        &found,
        method.enum_id(),
        u32::try_from(approvals.counted.len()).unwrap_or(u32::MAX),
        &successful,
        &rules::PathReview {
            changed_paths: &changed,
            head: &head_text,
            approvals: &approvals.by_commit,
            in_group: &user_in_group,
            maintainers: &approvals.maintainers,
        },
    )
    .and_then(|()| rules::check_merger(&found, &target_ref, &rules::current_user_in))
    {
        refuse(reason);
        return none();
    }
    // the paths once more, of what the merge would write: the target as it is now, and the method's own result
    let locked = |paths: Vec<String>, cut: bool| {
        rules::check_paths(
            &found,
            &rules::PathReview {
                changed_paths: &rules::every_path(paths, cut, &target)?,
                head: &head_text,
                approvals: &approvals.by_commit,
                in_group: &user_in_group,
                maintainers: &approvals.maintainers,
            },
        )
    };
    let author = field(&row, "authorUserId").map(|user| provider.author_for_user(&user));
    let message = text(parameters, "message");
    // exactly the commit the approvals and checks were counted for, by its id and not by a name read again: a
    // source that moves meanwhile is not merged, nor is a branch or tag named as that id
    let outcome = match provider.merge_refs(
        &id,
        MergeSource::Commit(head),
        &target,
        method,
        message.as_deref(),
        author,
        false,
        Some(&mr_id),
        Some(&source_label),
        locks_paths(&found).then_some(&locked as &CheckResult),
    ) {
        Ok(outcome) => outcome,
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let merged = match outcome {
        MergeOutcome::Merged(merged) => merged,
        MergeOutcome::Refused { reason, .. } if reason.starts_with("GitProtectedPath: ") => {
            refuse(reason);
            return none();
        }
        other => return Ok(merge_out(other)),
    };
    let user = current_user();
    {
        let _rows = rows_guard();
        facade
            .find(GIT_MERGE_REQUEST)?
            .eq("mergeRequestId", Value::string(&mr_id))
            .update_all([
                ("statusId".to_string(), Value::string("GmrMerged")),
                ("mergedDate".to_string(), moqui_core::user::now_value()),
                ("lastUpdatedDate".to_string(), moqui_core::user::now_value()),
                ("mergedByUserId".to_string(), opt(user.clone())),
                ("mergeCommitId".to_string(), Value::string(merged.head.to_string())),
                ("mergeMethodEnumId".to_string(), Value::string(method.enum_id())),
                ("headCommitId".to_string(), Value::string(head.to_string())),
                ("mergeableEnumId".to_string(), Value::string("GmaMerged")),
                ("conflictPaths".to_string(), Value::Null),
            ])?;
    }
    let delete_source = tri(parameters, "deleteSourceBranch")
        .unwrap_or_else(|| field(&row, "deleteSourceBranch").as_deref() == Some("Y"));
    // the source branch goes only where there is one. In another repository (a fork) only when the calling user
    // holds the delete right there, decided as that user with authorization on: a call with authorization disabled
    // is the application's word for this repository, not for the fork, unless it says so (forceDeleteSourceBranch)
    let source_home = source_repository.clone().unwrap_or_else(|| id.clone());
    let internal = ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false);
    let forced = internal && flag(parameters, "forceDeleteSourceBranch");
    let may_delete_there = || {
        user.as_deref()
            .is_some_and(|user| moqui_core::user::as_user(user, || may(&source_home, "delete")).unwrap_or(false))
    };
    if delete_source && !pushed && source_repository.is_some() && !forced && !may_delete_there() {
        add_message(format!(
            "The source branch {source} was kept: deleting it needs the delete right on {source_home}"
        ));
    } else if delete_source && !pushed {
        let deleted = provider.write_refs(
            &source_home,
            &[RefWrite {
                name: format!("refs/heads/{source}"),
                expected: Some(head),
                new: None,
            }],
            RefRules::MergedSource,
            None,
            None,
        );
        match deleted.map(|results| results.into_iter().next()) {
            Ok(Some(Ok(()))) => {}
            Ok(Some(Err(reason))) => add_message(format!("The source branch {source} was kept: {reason}")),
            Ok(None) => {}
            Err(err) => add_message(format!("The source branch {source} was kept: {}", err.message())),
        }
    }
    let mut event = BTreeMap::new();
    event.insert("repositoryId".to_string(), Value::string(&id));
    event.insert("event".to_string(), Value::string("merge_request"));
    event.insert("action".to_string(), Value::string("merged"));
    event.insert(
        "payload".to_string(),
        map([(
            "merge_request",
            map([
                ("id", Value::string(&mr_id)),
                ("number", field_value(&row, "mergeRequestNum")),
                ("title", field_value(&row, "title")),
                ("source_branch", Value::string(&source)),
                ("target_branch", Value::string(&target)),
                ("state", Value::string("merged")),
                ("merge_commit_sha", Value::string(merged.head.to_string())),
                ("head_sha", Value::string(head.to_string())),
            ]),
        )]),
    );
    if let Err(err) = queue_event(&event, facade) {
        tracing::error!(merge_request = %mr_id, "merge request webhooks not queued: {err}");
    }
    Ok(out([
        ("commitId", Value::string(merged.head.to_string())),
        (
            "madeCommitIds",
            Value::List(merged.made.iter().map(|id| Value::string(id.to_string())).collect()),
        ),
        ("mergeMethodEnumId", Value::string(method.enum_id())),
    ]))
}

/// A file's hunks for a diff's caller: every line, or with `limit` the lines of the window from `offset`
/// ([`TextDiff::window`]) with `diffLineCount` (the lines of all its hunks, for the count of parts) and `diffLineOffset`
/// (where the window starts: an offset past the end gives the last window). Only the lines a page shows become values,
/// so a large file's diff is not made whole for each script that passes it on.
pub(super) fn diff_window(
    entries: &mut moqui_lib::object::ValueMap,
    text: &moqui_core::resource::textdiff::TextDiff,
    offset: usize,
    limit: usize,
) {
    let window = text.window(offset, limit);
    entries.insert("hunks".to_string(), text.hunks_value(&window));
    if limit > 0 {
        entries.insert("diffLineCount".to_string(), count(window.total));
        entries.insert("diffLineOffset".to_string(), count(window.offset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_is_githubs() {
        // the example of GitHub's "Validating webhook deliveries"
        assert_eq!(
            signature("It's a Secret to Everybody", b"Hello, World!"),
            "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        );
    }

    #[test]
    fn a_webhook_to_an_internal_address_is_refused_by_default() {
        let refused = deliver("https://127.0.0.1:9/hook", "push", "1", None, "{}").unwrap_err();
        assert!(refused.contains("internal address"), "{refused}");
        // plain http and a credential in the URL only as a mirror's URL takes them (SEC-GIT-16)
        let refused = deliver("http://hooks.example.com/hook", "push", "1", None, "{}").unwrap_err();
        assert!(refused.contains("webhook-private-network"), "{refused}");
        let refused = deliver("https://u:p@hooks.example.com/hook", "push", "1", None, "{}").unwrap_err();
        assert!(
            refused.contains("user or password") && !refused.contains("u:p"),
            "{refused}"
        );
        let refused = deliver("ftp://example.com/hook", "push", "1", None, "{}").unwrap_err();
        assert!(refused.contains("not an https URL"), "{refused}");
    }

    /// Many receivers take their token in the address's query: no message shows it (this one stops at the internal
    /// address).
    #[test]
    fn a_refused_webhook_does_not_show_its_query() {
        let refused = deliver("https://127.0.0.1:9/hook?token=t0ken", "push", "1", None, "{}").unwrap_err();
        assert!(
            refused.contains("internal address") && !refused.contains("t0ken"),
            "{refused}"
        );
    }

    /// As many comparisons for visitors as the share run at once; one more waits for a slot and takes it when one ends.
    #[test]
    fn a_visitors_comparison_takes_a_slot_that_another_gives_back() {
        let comparisons = Arc::new(VisitorComparisons::new(2));
        let first = comparisons.take(Duration::ZERO).expect("a free slot");
        let _second = comparisons.take(Duration::ZERO).expect("a free slot");
        assert!(comparisons.take(Duration::ZERO).is_none());
        let waiting = {
            let comparisons = Arc::clone(&comparisons);
            std::thread::spawn(move || comparisons.take(Duration::from_secs(10)).is_some())
        };
        drop(first);
        assert!(waiting.join().unwrap());
        assert!(comparisons.take(Duration::ZERO).is_some());
    }

    /// Two statuses of one context made in the same millisecond: the later by its sequenced id is the latest, though
    /// "99999" sorts after "100000" as text.
    #[test]
    fn a_status_made_in_the_same_millisecond_with_a_longer_id_is_the_latest() {
        let facade = moqui_core::testing::open();
        let at = moqui_core::user::now_value();
        for (id, state) in [("99999", "failure"), ("100000", "success")] {
            let mut row = facade.make_value(GIT_COMMIT_STATUS).unwrap();
            row.set("commitStatusId", Value::string(id));
            row.set("repositoryId", Value::string("R1"));
            row.set("commitId", Value::string("c0ffee"));
            row.set("context", Value::string("ci/build"));
            row.set("stateCode", Value::string(state));
            row.set("createdDate", at.clone());
            row.create(&facade).unwrap();
        }
        let latest = latest_statuses(&facade, "R1", &["c0ffee".to_string()]).unwrap();
        let rows = &latest["c0ffee"];
        assert_eq!(rows.len(), 1);
        assert_eq!(field(&rows[0], "commitStatusId").as_deref(), Some("100000"));
        assert_eq!(field(&rows[0], "stateCode").as_deref(), Some("success"));
    }
}
