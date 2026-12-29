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

//! The deployments of `org.moqui.git.GitCiServices` (docs/interfaces/Pipelines.md "Deployments"): asked for with the
//! update right on the repository, approved or refused by an approver who is not the requester, cancelled by the
//! requester or with the update right, read with the view right. A repository the caller does not view is not found,
//! and so is its deployment. Why one failed (`errorText`, which may hold the target's own words) is read by a
//! maintainer (the delete right) only. A refusal names no approver group, whoever is refused: `find#CiEnvironments` names
//! an environment's to who maintains the repository. The moves are [`crate::ci::deploy`]'s.

use std::collections::BTreeMap;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::rust_service;
use moqui_lib::object::Value;

use super::{
    add_caught, add_error, authz_disabled, current_user, field_value, int, may, may_unrecorded, none, number, out,
    provider, refuse, status_value, text, word_of,
};
use super::{Out, Parameters};
use crate::ci::file::Event;
use crate::ci::{deploy, field, one, CI_ENVIRONMENT, DEPLOYMENT, PIPELINE_RUN};
use crate::server::permitted_unrecorded;
use crate::values::map;

pub(super) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    rust_service!(map, request_git_deployment)?;
    rust_service!(map, decide_git_deployment)?;
    rust_service!(map, cancel_git_deployment)?;
    rust_service!(map, find_git_deployments)?;
    rust_service!(map, get_git_deployment)?;
    rust_service!(map, find_git_deployment_deciders)?;
    Ok(())
}

/// The environment a deployment is asked for: by `environmentId`, else by its `environment` name, of the repository,
/// or of its owner (`ownerId`, the application's with authorization disabled: a group's environments, which a repository
/// with none of that name uses, DG13).
fn environment_of(facade: &EntityFacade, parameters: &Parameters, repository: &str) -> Option<EntityValue> {
    let owner = text(parameters, "ownerId").filter(|_| authz_disabled());
    let _rows = crate::rows_guard();
    let found = match (text(parameters, "environmentId"), text(parameters, "environment")) {
        (Some(id), _) => one(facade, CI_ENVIRONMENT, "gitCiEnvironmentId", &id)
            .ok()
            .flatten()
            .filter(|row| match field(row, "repositoryId") {
                Some(own) => own == repository,
                None => owner.is_some() && field(row, "ownerId") == owner,
            }),
        (None, Some(name)) => crate::ci::trust::environment_named(facade, repository, owner.as_deref(), &name)
            .ok()
            .flatten(),
        (None, None) => {
            add_error("environment or environmentId is required");
            return None;
        }
    };
    if found.is_none() {
        add_error(format!("repository {repository} has no such environment"));
    }
    found
}

/// `request#GitDeployment`: deploy a commit of a branch (`refName`, the default branch when empty) to an environment of
/// the repository, as the caller: its head, or `commitId` when given (an older commit of the branch, DG13); or a tag
/// (`refName` `refs/tags/...`), whose commit must be on the branch `branch` (the default branch when empty). A commit
/// that is not the branch's head deploys only to a target that fetches from this server (no `cloneUrl`, no managed
/// instances), which its fetch token gives the branch at that commit. Needs the update right; the branch, and a tag,
/// must be protected or named by the environment's `allowedRefs` (one no branch rule protects waits for an approver);
/// the environment must name its pipeline, and the managed instances' environment or its target and the vault of its
/// token. Out: `deploymentId`, `statusId`, `pipelineRunId`, `message`.
fn request_git_deployment(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(repository) = text(parameters, "repositoryId") else {
        add_error("repositoryId is required");
        return none();
    };
    if !may(&repository, "update") {
        refuse(&repository, "deploying");
        return none();
    }
    let Some(environment) = environment_of(facade, parameters, &repository) else {
        return none();
    };
    let name = field(&environment, "name").unwrap_or_default();
    if field(&environment, "requiredPipeline").is_none() {
        add_error(format!(
            "environment {name} names no pipeline that must pass (requiredPipeline)"
        ));
        return none();
    }
    let managed = deploy::instance_environment(&environment).is_some();
    if !managed && (field(&environment, "targetUrl").is_none() || !deploy::has_token(facade, &environment)) {
        add_error(format!(
            "environment {name} names no managed instances' environment, or no target URL, or no vault holding the \
             target's token (the item {})",
            deploy::token_binding(&field(&environment, "gitCiEnvironmentId").unwrap_or_default())
        ));
        return none();
    }
    let Some(provider) = provider() else { return none() };
    let repo = provider.repo(&repository)?;
    let as_branch = |name: String| {
        if name.starts_with("refs/") {
            name
        } else {
            crate::ops::branch_ref(&name)
        }
    };
    // a tag deploys along a branch: the one named, else the default
    let tag_ref = text(parameters, "refName").filter(|name| name.starts_with("refs/tags/"));
    let ref_name = match (&tag_ref, text(parameters, "refName")) {
        (Some(_), _) => {
            text(parameters, "branch").map_or_else(|| crate::ops::branch_ref(&repo.definition.branch), as_branch)
        }
        (None, Some(name)) => as_branch(name),
        (None, None) => crate::ops::branch_ref(&repo.definition.branch),
    };
    if !ref_name.starts_with("refs/heads/") {
        add_error("a deployment is along a branch (refName, or branch for a tag): the target fetches the branch");
        return none();
    }
    // the refs themselves, never a revision expression (release/1~1): the branch's head, its rules and its protection
    // are read by these names, so the commits must be theirs
    if let Some(bad) = [Some(&ref_name), tag_ref.as_ref()]
        .into_iter()
        .flatten()
        .find(|name| !crate::hosting::valid_ref_name(name))
    {
        add_error(format!("{bad} is not a branch or tag name"));
        return none();
    }
    let Some(head) = provider.resolve_commit(&repository, &ref_name)? else {
        add_error(format!("repository {repository} has no {ref_name}"));
        return none();
    };
    let resolved = |revision: &str| -> Result<Option<gix::ObjectId>, moqui_core::context::Error> {
        provider.resolve_commit(&repository, revision)
    };
    let tagged = match &tag_ref {
        Some(tag) => {
            let Some(at) = resolved(tag)? else {
                add_error(format!("repository {repository} has no {tag}"));
                return none();
            };
            Some(at)
        }
        None => None,
    };
    let asked = match text(parameters, "commitId") {
        Some(asked) => {
            let Some(at) = resolved(&asked)? else {
                add_error(format!("repository {repository} has no commit {asked}"));
                return none();
            };
            if tagged.is_some_and(|tagged| tagged != at) {
                add_error(format!(
                    "commit {asked} is not the commit of {}",
                    tag_ref.clone().unwrap_or_default()
                ));
                return none();
            }
            Some(at)
        }
        None => None,
    };
    let commit = tagged.or(asked).unwrap_or(head);
    if commit != head {
        // an older commit of the branch (a tag's, or one asked for): only along the branch, and only to a target that
        // fetches it from this server with the deploy step's token, which is given the branch at this commit
        let on_branch = crate::revwalk::is_ancestor(repo.store.as_ref(), &commit, &head)?;
        if !on_branch {
            add_error(format!(
                "commit {} is not on {ref_name}: a deployment is of a commit of its branch",
                deploy::short(&commit.to_string())
            ));
            return none();
        }
        if deploy::instance_environment(&environment).is_some() || field(&environment, "cloneUrl").is_some() {
            add_error(format!(
                "environment {name} fetches from elsewhere (a cloneUrl, or managed instances): it deploys a branch's \
                 head only, so deploy the head"
            ));
            return none();
        }
    }
    let protected = {
        let _rows = crate::rows_guard();
        let branch = crate::ci::trust::is_protected(facade, &repository, Event::Deploy, &ref_name)?;
        let tag = match &tag_ref {
            Some(tag) => crate::ci::trust::is_protected(facade, &repository, Event::Deploy, tag)?,
            None => true,
        };
        (branch, tag)
    };
    if !protected.0 && !crate::ci::trust::allowed_ref(&environment, &ref_name) {
        add_error(format!(
            "environment {name} takes protected branches and those its allowedRefs names; {ref_name} is neither"
        ));
        return none();
    }
    if let Some(tag) = &tag_ref {
        if !protected.1 && !crate::ci::trust::allowed_ref(&environment, tag) {
            add_error(format!(
                "environment {name} takes protected tags and those its allowedRefs names; {tag} is neither"
            ));
            return none();
        }
    }
    let requested = deploy::request(
        &provider,
        facade,
        &environment,
        &deploy::Along {
            repository_id: &repository,
            ref_name: &ref_name,
            commit_id: &commit.to_string(),
            tag: tag_ref.as_deref(),
        },
        current_user(),
        protected.0 && protected.1,
    )?;
    Ok(out([
        ("deploymentId", Value::string(&requested.deployment_id)),
        ("statusId", status_value(DEPLOYMENT, &requested.status)),
        ("statusCode", Value::string(&requested.status)),
        (
            "pipelineRunId",
            requested.pipeline_run_id.map_or(Value::Null, Value::string),
        ),
        ("message", requested.message.map_or(Value::Null, Value::string)),
    ]))
}

/// The deployment `deploymentId` when the caller views its repository; otherwise not found, the same for one that is
/// not there.
fn deployment_of(
    facade: &EntityFacade,
    parameters: &Parameters,
) -> Result<Option<EntityValue>, moqui_lib::error::Error> {
    let Some(id) = text(parameters, "deploymentId") else {
        add_error("deploymentId is required");
        return Ok(None);
    };
    let found = {
        let _rows = crate::rows_guard();
        one(facade, DEPLOYMENT, "deploymentId", &id)?
    };
    match found.filter(|row| may(&field(row, "repositoryId").unwrap_or_default(), "view")) {
        Some(row) => Ok(Some(row)),
        None => {
            add_error(format!("no deployment {id}"));
            Ok(None)
        }
    }
}

fn environment_row(facade: &EntityFacade, deployment: &EntityValue) -> Option<EntityValue> {
    let _rows = crate::rows_guard();
    field(deployment, "gitCiEnvironmentId")
        .and_then(|id| one(facade, CI_ENVIRONMENT, "gitCiEnvironmentId", &id).ok().flatten())
}

/// Whether the caller approves `deployment`: an approver of its environment who did not ask for it, or the application
/// (authorization disabled) for a requester other than its own user; and the application that keeps the repository takes
/// the approver's decision. Why not, naming no group. `permitted` asks for a right on the repository:
/// `crate::server::permitted` for a decision, `permitted_unrecorded` for what is told of one.
fn may_decide(
    facade: &EntityFacade,
    deployment: &EntityValue,
    permitted: fn(&str, &str) -> bool,
) -> Result<(), String> {
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let user = current_user();
    if user.is_some() && user == field(deployment, "requestedByUserId") {
        return Err("a deployment is approved by another than who asked for it".to_string());
    }
    if authz_disabled() {
        return Ok(());
    }
    // managed instances: their environment's approver group too, the decider checked as themselves
    deploy::instance_approver(facade, deployment)?;
    let group = environment_row(facade, deployment).and_then(|environment| field(&environment, "approverUserGroupId"));
    if deploy::approver_now(group.as_deref(), &repository, permitted) {
        deploy::application_takes(&repository)
    } else {
        Err(if group.is_some() {
            "a deployment is decided only by members of the approver group its environment names".to_string()
        } else {
            format!("deciding a deployment needs the delete right on repository {repository} (a maintainer)")
        })
    }
}

/// `find#GitDeploymentDeciders`: which of `userIds` decide a deployment, by the rule `decide#GitDeployment` holds its
/// caller to, whatever state it is in: for an application that offers the decision, with authorization disabled, since it
/// tells of the rights of others. Out: `userIds`.
fn find_git_deployment_deciders(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        add_error("who decides a deployment is told to the application only (authorization disabled)");
        return none();
    }
    let Some(deployment) = deployment_of(facade, parameters)? else {
        return none();
    };
    let asked = match parameters.get("userIds") {
        Some(Value::List(users)) => users.iter().map(moqui_lib::object::to_plain_string).collect(),
        _ => Vec::new(),
    };
    let deciders = asked
        .into_iter()
        .filter(|user| deploy::user_decides(facade, &deployment, user, permitted_unrecorded))
        .map(Value::string)
        .collect();
    Ok(out([("userIds", Value::List(deciders))]))
}

/// `decide#GitDeployment`: approve or refuse (`decision`, with a `reason`) a deployment whose pipeline passed and that
/// waits for approval. By an approver (the environment's approver group, else a maintainer), never the requester. A
/// deployment with a lease is approved by opening it: `leaseApproval`, the approver's client's approval of the lease,
/// goes with the decision unless the lease is open already (plans/archive/Vault-Instances.md §4.6). Out: `statusId`.
fn decide_git_deployment(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(deployment) = deployment_of(facade, parameters)? else {
        return none();
    };
    let approve = match text(parameters, "decision").as_deref() {
        Some("approve") => true,
        Some("refuse") => false,
        _ => {
            add_error("decision is approve or refuse");
            return none();
        }
    };
    if let Err(why) = may_decide(facade, &deployment, crate::server::permitted) {
        add_error(why);
        return none();
    }
    match deploy::decide(
        facade,
        &deployment,
        current_user(),
        approve,
        text(parameters, "reason").as_deref(),
        parameters
            .get("leaseApproval")
            .filter(|value| !matches!(value, Value::Null)),
    ) {
        Ok(status) => Ok(out([
            ("statusId", status_value(DEPLOYMENT, &status)),
            ("statusCode", Value::string(status)),
        ])),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

/// `cancel#GitDeployment`: cancel a deployment whose deploy step has not begun, and its pipeline's run when it has not
/// ended. By the requester, or with the update right. Out: `statusId`.
fn cancel_git_deployment(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(deployment) = deployment_of(facade, parameters)? else {
        return none();
    };
    let repository = field(&deployment, "repositoryId").unwrap_or_default();
    let mine = current_user().is_some() && current_user() == field(&deployment, "requestedByUserId");
    if !mine && !may(&repository, "update") {
        refuse(&repository, "cancelling a deployment");
        return none();
    }
    match deploy::cancel(facade, &deployment, current_user().as_deref()) {
        Ok(()) => Ok(out([
            ("statusId", status_value(DEPLOYMENT, deploy::CANCELLED)),
            ("statusCode", Value::string(deploy::CANCELLED)),
        ])),
        Err(err) => {
            add_caught(err.message(), &err);
            none()
        }
    }
}

/// Whether the caller is given a deployment's lease: a maintainer, or who may approve it, by opening the lease.
fn sees_lease(facade: &EntityFacade, row: &EntityValue, maintainer: bool) -> bool {
    maintainer || (field(row, "leaseId").is_some() && may_decide(facade, row, permitted_unrecorded).is_ok())
}

/// What a `deployResult` tells whoever views the repository: whether it went through, of which component and commit. The
/// rest (the problems the target reports, the instances and what was done on each) is about the target.
fn public_result(result: &str) -> Value {
    let Ok(result) = serde_json::from_str::<serde_json::Value>(result) else {
        return Value::Null;
    };
    let kept: serde_json::Map<String, serde_json::Value> = ["status", "component", "commitId"]
        .into_iter()
        .filter_map(|name| Some((name.to_string(), result.get(name)?.clone())))
        .collect();
    Value::string(serde_json::Value::Object(kept).to_string())
}

/// A deployment as the services answer it: `errorText`, `decisionNote` and all of `deployResult` only to a maintainer
/// (`maintainer`), `leaseId` only with `lease` ([`sees_lease`]).
fn deployment_value(facade: &EntityFacade, row: &EntityValue, maintainer: bool, lease: bool) -> Value {
    let copy = |name: &'static str| (name, field_value(row, name));
    let maintainers = |name: &str| {
        if maintainer {
            field_value(row, name)
        } else {
            Value::Null
        }
    };
    // one decision on the row, answered as the approval or the refusal it was
    let refused = crate::ci::word_of(row).as_deref() == Some("refused");
    let decided = |name: &str, when: bool| if when { field_value(row, name) } else { Value::Null };
    let run_num = field(row, "pipelineRunId")
        .and_then(|id| one(facade, PIPELINE_RUN, "pipelineRunId", &id).ok().flatten())
        .and_then(|run| crate::ci::long(&run, "runNum"));
    map([
        copy("deploymentId"),
        copy("repositoryId"),
        ("environmentId", field_value(row, "gitCiEnvironmentId")),
        ("environment", field_value(row, "environmentName")),
        copy("commitId"),
        copy("refName"),
        copy("componentName"),
        copy("statusId"),
        ("statusCode", crate::ci::opt(crate::ci::word_of(row))),
        copy("pipelineRunId"),
        ("runNum", run_num.map_or(Value::Null, int)),
        copy("requestedByUserId"),
        ("approvedByUserId", decided("decidedByUserId", !refused)),
        ("approvedDate", decided("decidedDate", !refused)),
        copy("approvalRequired"),
        ("refusedByUserId", decided("decidedByUserId", refused)),
        copy("decidedDate"),
        ("decisionNote", maintainers("decisionNote")),
        (
            "leaseId",
            if lease {
                field_value(row, "leaseId")
            } else {
                Value::Null
            },
        ),
        (
            "deployResult",
            match field(row, "deployResult") {
                Some(result) if !maintainer => public_result(&result),
                _ => field_value(row, "deployResult"),
            },
        ),
        ("errorText", maintainers("errorText")),
        copy("createdDate"),
        copy("startedDate"),
        copy("finishedDate"),
    ])
}

/// `find#GitDeployments`: the deployments of a repository the caller views, newest first, by `environment` (name),
/// `statusId` and `commitId`; paged in the database (`pageIndex`, `pageSize` 20, at most 100). Out: `deploymentList`,
/// `deploymentCount` (all that match).
fn find_git_deployments(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(repository) = text(parameters, "repositoryId") else {
        add_error("repositoryId is required");
        return none();
    };
    if !may(&repository, "view") {
        add_error(format!("repository {repository} not found"));
        return none();
    }
    let maintainer = may_unrecorded(&repository, "delete");
    let rows = crate::rows_guard();
    let filtered = || -> Result<_, moqui_lib::error::Error> {
        let mut find = facade.find(DEPLOYMENT)?.eq("repositoryId", Value::string(&repository));
        for (parameter, field_name) in [
            ("environment", "environmentName"),
            ("statusId", "statusId"),
            ("commitId", "commitId"),
        ] {
            if let Some(value) = text(parameters, parameter) {
                find = find.eq(field_name, Value::string(value));
            }
        }
        if let Some(word) = text(parameters, "statusCode") {
            find = find.eq("statusId", status_value(DEPLOYMENT, word));
        }
        Ok(find)
    };
    let count = filtered()?.count()?;
    let size = number(parameters, "pageSize", 20).clamp(1, 100);
    let index = number(parameters, "pageIndex", 0).clamp(0, i64::from(u32::MAX));
    let page = filtered()?
        .order_by("createdDate", true)
        .order_by("deploymentId", true)
        .offset(index.saturating_mul(size))
        .limit(size)
        .list()?;
    drop(rows);
    let leases: Vec<bool> = page.iter().map(|row| sees_lease(facade, row, maintainer)).collect();
    let _rows = crate::rows_guard();
    let page: Vec<Value> = page
        .iter()
        .zip(leases)
        .map(|(row, lease)| deployment_value(facade, row, maintainer, lease))
        .collect();
    Ok(out([
        ("deploymentList", Value::List(page)),
        ("deploymentCount", int(count)),
    ]))
}

/// `get#GitDeployment`: one deployment of a repository the caller views. Out: `deployment`, `canDecide` (it waits
/// for approval and the caller may decide it), `canCancel`.
fn get_git_deployment(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(deployment) = deployment_of(facade, parameters)? else {
        return none();
    };
    let repository = field(&deployment, "repositoryId").unwrap_or_default();
    let state = word_of(&deployment).unwrap_or_default();
    let can_decide = state == deploy::WAITING_APPROVAL && may_decide(facade, &deployment, permitted_unrecorded).is_ok();
    let mine = current_user().is_some() && current_user() == field(&deployment, "requestedByUserId");
    let can_cancel = (mine || may_unrecorded(&repository, "update"))
        && (matches!(
            state.as_str(),
            deploy::REQUESTED | deploy::WAITING_PIPELINE | deploy::WAITING_APPROVAL
        ) || (state == deploy::DEPLOYING && field(&deployment, "startedDate").is_none()));
    let value = {
        let maintainer = may_unrecorded(&repository, "delete");
        let lease = sees_lease(facade, &deployment, maintainer);
        let _rows = crate::rows_guard();
        deployment_value(facade, &deployment, maintainer, lease)
    };
    Ok(out([
        ("deployment", value),
        ("canDecide", Value::Bool(can_decide)),
        ("canCancel", Value::Bool(can_cancel)),
    ]))
}
