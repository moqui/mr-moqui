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

//! What a run may have (plans/Dogfood.md §8.4, docs/interfaces/Pipelines.md "Trust and approval"). A run is trusted
//! only when it is for a ref of the repository itself, pushed or asked for by an account with the update right. A
//! run for a fork's or a pushed-for-review merge request, or by an account without update, is untrusted: no secrets,
//! caches read and not written, only a pool that takes untrusted runs, and it waits for approval. A secret is given
//! only to a job of a trusted run on a protected branch or tag, or in an environment, and is masked in the log.

use moqui_lib::object::Value;

use moqui_core::context::Error;
use moqui_core::entity::{EntityFacade, EntityValue};

use super::file::Event;
use super::{field, is_yes, CI_ENVIRONMENT, CI_SECRET};

/// Who and what a run is for.
#[derive(Clone, Debug, Default)]
pub struct Origin<'a> {
    pub repository_id: &'a str,
    pub user_id: Option<&'a str>,
    /// The repository a merge request's commits come from, when it is another one (a fork).
    pub source_repository_id: Option<&'a str>,
    pub pushed_for_review: bool,
    /// A merge request that stopped following its source (a fork its author lost, or that was deleted).
    pub source_detached: bool,
    /// A schedule run of the default branch or of a protected one ([`is_protected`]): what is on it is the
    /// repository's own, whoever pushed last. A schedule run of any other branch is decided by its head's pusher.
    pub schedule_own_ref: bool,
}

/// Whether `user_id` has the update right on the repository, decided as that user with authorization on; a closed
/// account has none.
pub(crate) fn has_update(repository_id: &str, user_id: &str) -> bool {
    let id = repository_id.to_string();
    moqui_core::user::as_user_whole(user_id, move || crate::server::permitted(&id, "update")).unwrap_or(false)
}

/// Whether a run of `event` from `origin` is trusted. A schedule run of the default branch or a protected one is: it
/// is the repository's own branch, by its own file. A schedule run of another branch is decided as a push of its head
/// is, by the account that pushed it (`user_id`, the head's `GitCommitPush`; untrusted when none is known), since an
/// account without the update right may make such a branch (SEC-GIT-88). Every other run needs an account with the
/// update right, and a merge request's commits must be the repository's own.
pub fn is_trusted(event: Event, origin: &Origin<'_>) -> bool {
    if origin.pushed_for_review
        || origin.source_detached
        || origin
            .source_repository_id
            .is_some_and(|source| source != origin.repository_id)
    {
        return false;
    }
    match (event, origin.user_id) {
        (Event::Schedule, _) if origin.schedule_own_ref => true,
        (_, Some(user)) => has_update(origin.repository_id, user),
        (_, None) => false,
    }
}

/// Whether `ref_name` is protected: a branch rule that names it restricts who pushes to it directly (a push group,
/// or a merge request required with at least one approval), so what is on it was pushed or merged by one of those
/// ([`check_merger`](crate::rules::check_merger)) or merged by review. A merge request with no approval required is no review (a Developer merges their own), and a rule that only
/// keeps a branch from a force push or a delete protects nothing a secret needs. A secret of the `protected` or
/// `tags` scope is given only then. Never for a merge request's run, whose commits are not the protected branch's yet.
pub fn is_protected(entity: &EntityFacade, repository_id: &str, event: Event, ref_name: &str) -> Result<bool, Error> {
    if event == Event::MergeRequest {
        return Ok(false);
    }
    Ok(crate::rules::rules_for(entity, repository_id, ref_name)?
        .iter()
        .any(|rule| rule.push_group.is_some() || (rule.require_merge_request && rule.required_approvals >= 1)))
}

/// Whether the protected ref of `run` vouches for its commit when the run is made again: the run was a protected one,
/// and the ref still has the commit. A run from before the ref was protected, or of a commit the ref was moved off or
/// made anew without, builds what no rule of the ref let in; its new run has none of the ref's secrets.
pub(crate) fn vouched_for(provider: &crate::GitProvider, run: &EntityValue) -> Result<bool, Error> {
    if !is_yes(run, "protectedRef") {
        return Ok(false);
    }
    let repository_id = field(run, "repositoryId").unwrap_or_default();
    let (Some(ref_name), Some(commit)) = (
        field(run, "refName"),
        field(run, "commitId").and_then(|id| gix::ObjectId::from_hex(id.as_bytes()).ok()),
    ) else {
        return Ok(false);
    };
    let Some(head) = provider.resolve_commit(&repository_id, &ref_name)? else {
        return Ok(false);
    };
    let repo = provider.repo(&repository_id)?;
    crate::revwalk::is_ancestor(repo.store.as_ref(), &commit, &head)
}

/// A secret a job is given: the variable and the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Given {
    pub env: String,
    pub value: String,
}

impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never the value
        f.debug_struct("Given").field("env", &self.env).finish_non_exhaustive()
    }
}

fn scope_allows(secret: &EntityValue, run: &EntityValue, environment: Option<&EntityValue>) -> bool {
    let protected = is_yes(run, "protectedRef");
    let is_tag = field(run, "refName").is_some_and(|name| name.starts_with("refs/tags/"));
    match field(secret, "scope").as_deref() {
        Some("protected") => protected,
        Some("tags") => protected && is_tag,
        Some("environment") => {
            let Some(environment) = environment else {
                return false;
            };
            let wanted = field(secret, "gitCiEnvironmentId");
            wanted.is_some()
                && wanted == field(environment, "gitCiEnvironmentId")
                && environment_allows(environment, run)
        }
        _ => false,
    }
}

/// Whether a run may have the secrets of `environment`: never a merge request's (its commits are not the branch's
/// yet, whatever the job names); a run of a protected ref, or of a branch the environment allows (`allowedRefs`); and
/// with `approvalRequired`, a run someone approved.
pub(crate) fn environment_allows(environment: &EntityValue, run: &EntityValue) -> bool {
    if field(run, "event").as_deref() == Some("merge-request") || field(run, "mergeRequestId").is_some() {
        return false;
    }
    if is_yes(environment, "approvalRequired") && field(run, "approvalState").as_deref() != Some("approved") {
        return false;
    }
    if is_yes(run, "protectedRef") {
        return true;
    }
    allowed_ref(environment, &field(run, "refName").unwrap_or_default())
}

/// Whether the environment's `allowedRefs` names `ref_name` (a full ref): a pattern that starts with `refs/` is
/// matched against the ref, any other against a branch's name. Its secrets go to such a ref's runs, and a deployment
/// of such a branch is taken, besides those of protected refs.
pub(crate) fn allowed_ref(environment: &EntityValue, ref_name: &str) -> bool {
    let branch = ref_name.strip_prefix("refs/heads/");
    field(environment, "allowedRefs")
        .unwrap_or_default()
        .split_whitespace()
        .any(|pattern| {
            if pattern.starts_with("refs/") {
                crate::rules::glob(pattern, ref_name)
            } else {
                branch.is_some_and(|branch| crate::rules::glob(pattern, branch))
            }
        })
}

/// The environment a job names, by its name, of the run's repository or owner.
fn environment_of(entity: &EntityFacade, run: &EntityValue, name: &str) -> Result<Option<EntityValue>, Error> {
    environment_named(
        entity,
        &field(run, "repositoryId").unwrap_or_default(),
        field(run, "ownerId").as_deref(),
        name,
    )
}

/// The environments of `specs` (the jobs' `jobSpecJson`s, each naming its `environment`) that require approval
/// (`approvalRequired`), by name, of the repository or its owner: a run with such a job waits for a maintainer's
/// approval before it is queued, and is approved only by another than who triggered it (plans/Dogfood.md §8.4, §8.6).
pub(crate) fn approval_environments<'a>(
    entity: &EntityFacade,
    repository_id: &str,
    owner_id: Option<&str>,
    specs: impl IntoIterator<Item = &'a serde_json::Value>,
) -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = Vec::new();
    for spec in specs {
        let Some(name) = spec["environment"].as_str().filter(|name| !name.is_empty()) else {
            continue;
        };
        if names.iter().any(|known| known == name) {
            continue;
        }
        if environment_named(entity, repository_id, owner_id, name)?
            .is_some_and(|environment| is_yes(&environment, "approvalRequired"))
        {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

pub(crate) fn environment_named(
    entity: &EntityFacade,
    repository: &str,
    owner: Option<&str>,
    name: &str,
) -> Result<Option<EntityValue>, Error> {
    let found = entity
        .find(CI_ENVIRONMENT)?
        .eq("repositoryId", Value::string(repository))
        .eq("name", Value::string(name))
        .one()?;
    if found.is_some() {
        return Ok(found);
    }
    let Some(owner) = owner else {
        return Ok(None);
    };
    Ok(entity
        .find(CI_ENVIRONMENT)?
        .eq("ownerId", Value::string(owner))
        .eq("name", Value::string(name))
        .list()?
        .iter()
        .find(|row| field(row, "repositoryId").is_none())
        .cloned())
}

/// The secrets the job of `spec` (its `jobSpecJson`) is given in `run`: none for an untrusted run or one its protected
/// ref does not vouch for ([`vouched_for`]); otherwise each one it asks for whose scope the run meets, the repository's
/// before its owner's. A secret that is not given leaves its
/// variable unset. `touch` records the use (`GitCiSecretUse.lastUsedDate`).
pub fn secrets_for(
    entity: &EntityFacade,
    run: &EntityValue,
    spec: &serde_json::Value,
    touch: bool,
) -> Result<Vec<Given>, Error> {
    if !is_yes(run, "trusted") || is_yes(run, "outsideRef") {
        return Ok(Vec::new());
    }
    let asks: Vec<(String, String)> = spec["secrets"]
        .as_array()
        .map(|asks| {
            asks.iter()
                .filter_map(|ask| Some((ask["name"].as_str()?.to_string(), ask["env"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    if asks.is_empty() {
        return Ok(Vec::new());
    }
    let environment = match spec["environment"].as_str() {
        Some(name) => environment_of(entity, run, name)?,
        None => None,
    };
    let repository = field(run, "repositoryId").unwrap_or_default();
    let owner = field(run, "ownerId");
    let mut given = Vec::new();
    for (name, env) in asks {
        let mut candidates: Vec<EntityValue> = entity
            .find(CI_SECRET)?
            .eq("repositoryId", Value::string(&repository))
            .eq("name", Value::string(&name))
            .list()?
            .iter()
            .cloned()
            .collect();
        if let Some(owner) = &owner {
            let of_owner = entity
                .find(CI_SECRET)?
                .eq("ownerId", Value::string(owner))
                .eq("name", Value::string(&name))
                .list()?;
            candidates.extend(
                of_owner
                    .iter()
                    .filter(|row| field(row, "repositoryId").is_none())
                    .cloned(),
            );
        }
        // an environment's secret before a general one
        candidates.sort_by_key(|row| field(row, "scope").as_deref() != Some("environment"));
        let Some(secret) = candidates
            .iter()
            .find(|secret| scope_allows(secret, run, environment.as_ref()))
        else {
            continue;
        };
        let Some(value) = field(secret, "secretValue") else {
            continue;
        };
        // the use is the secret's GitCiSecretUse row, not the secret's own (D4)
        if touch {
            // the job is given each secret it asks for as it was set, or it is not run
            secret.secret_text("secretValue")?;
            if let Some(id) = field(secret, "secretId") {
                let mut used = moqui_core::entity::EntityValue::make(entity, super::CI_SECRET_USE)?;
                used.set("secretId", Value::string(&id));
                used.set("lastUsedDate", moqui_core::user::now_value());
                used.create_or_update(entity)?;
            }
        }
        given.push(Given { env, value });
    }
    Ok(given)
}

/// What stands for a secret in a log.
pub const MASK: &str = "***";

/// The shortest value that is masked: a shorter one would blank ordinary text.
const MASK_MIN: usize = 4;

/// What to look for in a log to hide `values`: each value, and each line of one with several lines, longest first so
/// a value that holds another is hidden whole.
pub fn mask_patterns(values: &[String]) -> Vec<String> {
    let mut patterns: Vec<String> = Vec::new();
    for value in values {
        for part in std::iter::once(value.as_str()).chain(value.lines()) {
            let part = part.trim();
            if part.len() >= MASK_MIN && !patterns.iter().any(|known| known == part) {
                patterns.push(part.to_string());
            }
        }
    }
    patterns.sort_by_key(|pattern| std::cmp::Reverse(pattern.len()));
    patterns
}

/// `text` with every pattern replaced by [`MASK`].
pub fn mask(text: &str, patterns: &[String]) -> String {
    let mut out = std::borrow::Cow::Borrowed(text);
    for pattern in patterns {
        if out.contains(pattern.as_str()) {
            out = std::borrow::Cow::Owned(out.replace(pattern.as_str(), MASK));
        }
    }
    out.into_owned()
}

/// One batch of a job's log [`mask`]ed, and at its ends what may be part of a secret a runner cut between two batches
/// (SEC-GIT-08): at the end a start of a pattern, and at the start an end of one when the batch `continues` a line
/// the batch before left open, each of at least [`MASK_MIN`] bytes and the longest one. A secret cut that way shows
/// fewer than [`MASK_MIN`] bytes on one side of the cut at most, as a value that short is never masked.
pub fn mask_batch(text: &str, patterns: &[String], continues: bool) -> String {
    let mut out = mask(text, patterns);
    let open_end = patterns
        .iter()
        .filter_map(|pattern| {
            (MASK_MIN..pattern.len())
                .rev()
                .find(|n| pattern.get(..*n).is_some_and(|head| out.ends_with(head)))
        })
        .max();
    if let Some(cut) = open_end {
        out.truncate(out.len() - cut);
        out.push_str(MASK);
    }
    if continues {
        let open_start = patterns
            .iter()
            .filter_map(|pattern| {
                (MASK_MIN..pattern.len()).rev().find(|n| {
                    pattern
                        .get(pattern.len() - n..)
                        .is_some_and(|tail| out.starts_with(tail))
                })
            })
            .max();
        if let Some(cut) = open_start {
            out.replace_range(..cut, MASK);
        }
    }
    out
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
