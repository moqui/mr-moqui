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

//! What a run changes, for change detection in its jobs (docs/interfaces/Pipelines.md, "Jobs"). A job's checkout is one commit, and its token reads no other ref, so the server works it out: the
//! merge base with the branch the run is compared to and the files changed since then, and the component the
//! repository's root `component.xml` names. A run of a merge request is compared with its target; a push to a branch
//! other than the default one with the default branch; any other run (the default branch, a tag, a schedule) with
//! nothing, so its jobs run everything.

use moqui_core::entity::EntityValue;

use super::{builtin, field};
use crate::GitProvider;

/// What a run's jobs are told of its changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The merge base, when the run is compared with a branch and they share history.
    pub merge_base: Option<String>,
    /// The paths changed from the merge base to the run's commit; `None` when the run is compared with nothing, the
    /// base could not be read or more files changed than a comparison lists, and a job then runs everything.
    pub changed_files: Option<Vec<String>>,
    /// The name in the root `component.xml` at the run's commit, when it has one.
    pub component: Option<String>,
}

/// The ref a run is compared with ([`Changes`]): the run's target (`ref_name`) for a merge request, else the default
/// branch for a push to another branch, else none.
pub fn base_ref(ref_name: &str, merge_request: bool, event: &str, default_branch: &str) -> Option<String> {
    if merge_request {
        return Some(ref_name.to_string()).filter(|name| !name.is_empty());
    }
    let branch = ref_name.strip_prefix("refs/heads/")?;
    (event == "push" && branch != default_branch).then(|| format!("refs/heads/{default_branch}"))
}

/// The [`Changes`] of `run`. A part that cannot be read is logged and left out: change detection then fails open.
pub fn of_run(provider: &GitProvider, run: &EntityValue) -> Changes {
    let repository = field(run, "repositoryId").unwrap_or_default();
    let commit = field(run, "commitId").unwrap_or_default();
    let component = super::queue::read_at(
        provider,
        &repository,
        &commit,
        "component.xml",
        super::limits().max_bytes,
    )
    .inspect_err(|err| tracing::warn!(repository, commit, "the run's component.xml was not read: {err}"))
    .ok()
    .flatten()
    .and_then(Result::ok)
    .and_then(|text| builtin::component(&text))
    .map(|component| component.name);
    let default_branch = match provider.default_branch(&repository) {
        Ok(branch) => branch,
        Err(err) => {
            tracing::warn!(repository, "the default branch was not read for a run's changes: {err}");
            return Changes {
                component,
                ..Changes::default()
            };
        }
    };
    let Some(base) = base_ref(
        &field(run, "refName").unwrap_or_default(),
        field(run, "mergeRequestId").is_some(),
        &field(run, "event").unwrap_or_default(),
        &default_branch,
    ) else {
        return Changes {
            component,
            ..Changes::default()
        };
    };
    // a fork's commit is in this repository too (its merge request's head ref), as the job's checkout reads it
    match provider.changed_since(&repository, &base, &commit, None) {
        Ok(Some(changed)) => Changes {
            merge_base: changed.merge_base.map(|id| id.to_string()),
            changed_files: (changed.merge_base.is_some() && !changed.cut).then_some(changed.paths),
            component,
        },
        Ok(None) => Changes {
            component,
            ..Changes::default()
        },
        Err(err) => {
            tracing::warn!(repository, commit, base, "a run's changed files were not read: {err}");
            Changes {
                component,
                ..Changes::default()
            }
        }
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
