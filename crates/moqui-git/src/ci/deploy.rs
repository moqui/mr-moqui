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

//! Deployments (plans/Dogfood.md §8.6, DG10; docs/interfaces/Pipelines.md "Deployments"). A `GitDeployment` is a
//! branch's head asked to be deployed to an environment of its repository. The environment's pipeline runs for the
//! commit with the `deploy` event, through the engine's queue, so the run check still decides trust; when that run
//! passes, the deployment waits for `decide#GitDeployment` if the environment requires approval or its branch is one no
//! branch rule protects (never the requester; a run's own approval does not count for it); then the deploy
//! step deploys it. A repository that is not a Moqui component (the framework's own) is not deployed here: its change
//! ships as a new archive or image. Each move is written as the commit status `deploy/<environment>` and told to the
//! requester (and to the approver group's members who may decide it, while one is awaited) on the notification topic
//! [`TOPIC`].
//!
//! **Where it deploys** (plans/archive/Vault-Instances.md §4.6, M3):
//!
//! - An environment that names an `InstanceEnvironment` deploys to its managed instances, over the manager link or SSH,
//!   by `org.moqui.dev.InstanceServices.deploy#GitDeployment` (crates/moqui-instance, called by name): no attestation
//!   is posted. Once the pipeline passed, `prepare#GitDeployment` asks for the lease of the items the deploy opens; the
//!   deployment then waits for approval unless that environment has machine access, and approving it is opening the
//!   lease (one decision).
//! - Any other environment posts an attestation of the passed run ([`super::attest`]) to the target instance's
//!   Component-Deploy REST, which fetches the branch, checks it is still at that commit, and deploys it. The token the
//!   target issued, which signs it, is an operational vault item ([`token_binding`]): signing needs the deployment's
//!   lease, which its approval opens, or the environment's machine access.
//!
//! A lease is held by the cluster member that asked for it, in memory: that member runs the deploy step, woken by a
//! thread that waits for the lease to open ([`watch_lease`]); an approval in the lease dialog is the deployment's
//! decision when the lease's approver may decide it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::Value;

use moqui_core::context::framework_thread;
use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::{Condition, EntityFacade, EntityValue};

use super::file::Event;
use super::queue::{self, RunRequest};
use super::{
    field, millis, now_millis, one, opt, set_fields, status, status_value, word_of, CI_ENVIRONMENT, DEPLOYMENT,
    PIPELINE_RUN,
};
use crate::GitProvider;

pub const REQUESTED: &str = "requested";
pub const WAITING_PIPELINE: &str = "waiting-pipeline";
pub const WAITING_APPROVAL: &str = "waiting-approval";
pub const DEPLOYING: &str = "deploying";
pub const DEPLOYED: &str = "deployed";
pub const FAILED: &str = "failed";
pub const REFUSED: &str = "refused";
pub const CANCELLED: &str = "cancelled";

/// The states a deployment ends in.
pub const ENDED: [&str; 4] = [DEPLOYED, FAILED, REFUSED, CANCELLED];

/// The notification topic of a deployment's moves: `{deploymentId, repositoryId, environment, commitId, statusId}`.
pub const TOPIC: &str = "GitDeployment";

/// The target's Component-Deploy REST that takes an attested deploy (`deploy#AttestedComponent`).
pub const REST_PATH: &str = "/rest/s1/moqui/components/deploy";

/// The managed instances' side (crates/moqui-instance), called by name: the lease a deploy needs, and the deploy.
const PREPARE_SERVICE: &str = "org.moqui.dev.InstanceServices.prepare#GitDeployment";
const DEPLOY_SERVICE: &str = "org.moqui.dev.InstanceServices.deploy#GitDeployment";
/// An approval of a deployment's lease, sent with the decision.
const APPROVE_LEASE: &str = "org.moqui.security.VaultServices.approve#VaultLease";
const VAULT_LEASE: &str = "moqui.security.vault.VaultLease";
const VAULT_ITEM: &str = "moqui.security.vault.VaultItem";

/// The binding of the item that holds a target's token in the environment's vault (an `api-key`, field `secret`).
pub fn token_binding(environment_id: &str) -> String {
    format!("GitCiEnvironment:{environment_id}:targetToken")
}

/// The environment whose vault machine access signs a target's attestations unattended: `git-ci-<environmentId>`.
pub fn machine_environment(environment_id: &str) -> String {
    format!("git-ci-{environment_id}")
}

/// The managed instances' environment a CI environment deploys to, if it names one.
pub fn instance_environment(environment: &EntityValue) -> Option<String> {
    field(environment, "instanceEnvironmentId")
}

/// The commit status context of an environment's deployments.
pub fn context(environment: &str) -> String {
    format!("deploy/{environment}")
}

/// A deployment that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requested {
    pub deployment_id: String,
    pub status: String,
    pub pipeline_run_id: Option<String>,
    pub message: Option<String>,
}

/// What a deployment deploys: a commit along a branch (`refs/heads/...`), its head or an older one, and the tag
/// (`refs/tags/...`) asked for, when one was (plans/Dogfood.md DG13).
#[derive(Clone, Copy, Debug)]
pub struct Along<'a> {
    /// The repository deployed: the environment may be its owner's (a group's, with no repository of its own).
    pub repository_id: &'a str,
    pub ref_name: &'a str,
    pub commit_id: &'a str,
    pub tag: Option<&'a str>,
}

/// Ask for the deployment of `along`'s commit to `environment`, as `user_id`, and queue the environment's pipeline for
/// it with the `deploy` event. The caller checked the rights, the branch and the
/// environment; `protected` says whether a branch rule protects the branch. One that none protects (named by the
/// environment's `allowedRefs` only, so whoever pushes to it chose the commit and its pipeline file) waits for an
/// approver whatever the environment's `approvalRequired` says.
///
/// # Errors
///
/// When a row is not written.
pub fn request(
    provider: &GitProvider,
    entity: &EntityFacade,
    environment: &EntityValue,
    along: &Along<'_>,
    user_id: Option<String>,
    protected: bool,
) -> Result<Requested, Error> {
    let (ref_name, commit_id) = (along.ref_name, along.commit_id);
    let _rows = crate::rows_guard();
    let approval = super::is_yes(environment, "approvalRequired") || !protected;
    let repository = along.repository_id.to_string();
    let pipeline = field(environment, "requiredPipeline").unwrap_or_default();
    let mut row = EntityValue::make(entity, DEPLOYMENT)?;
    row.set_sequenced_id_primary(entity)?;
    let id = field(&row, "deploymentId").unwrap_or_default();
    row.set("repositoryId", Value::string(&repository));
    row.set("gitCiEnvironmentId", opt(field(environment, "gitCiEnvironmentId")));
    row.set("environmentName", opt(field(environment, "name")));
    row.set("commitId", Value::string(commit_id));
    row.set("refName", Value::string(ref_name));
    row.set("tagName", along.tag.map_or(Value::Null, Value::string));
    row.set("statusId", status_value(DEPLOYMENT, REQUESTED));
    row.set("requestedByUserId", opt(user_id.clone()));
    row.set("approvalRequired", Value::string(if approval { "Y" } else { "N" }));
    row.set("createdDate", moqui_core::user::now_value());
    row.create(entity)?;
    write_status(entity, &row, "pending", "Requested");
    let refused = |message: String| -> Result<Requested, Error> {
        end(entity, &id, REQUESTED, FAILED, &message, vec![])?;
        Ok(Requested {
            deployment_id: id.clone(),
            status: FAILED.to_string(),
            pipeline_run_id: None,
            message: Some(message),
        })
    };
    if !queue::enabled(entity) {
        return refused("pipelines are not on here: there is no enabled runner pool".to_string());
    }
    if !queue::on_for(entity, &repository)? {
        return refused(queue::off_for(&repository));
    }
    let mut run_request = RunRequest::new(&repository, Event::Deploy, ref_name, commit_id);
    run_request.user_id = user_id;
    run_request.pipeline_name = Some(pipeline.clone());
    run_request.environment_id = field(environment, "gitCiEnvironmentId");
    let runs = queue::queue(provider, entity, &run_request)?;
    let Some(run) = runs.first() else {
        return refused(format!(
            "{ref_name} at {} has no pipeline {pipeline} with the deploy event (or the run check skips it)",
            short(commit_id)
        ));
    };
    if run.status == "error" {
        let why = one(entity, PIPELINE_RUN, "pipelineRunId", &run.pipeline_run_id)?
            .and_then(|run| field(&run, "statusMessage"))
            .unwrap_or_else(|| "the run was refused".to_string());
        set_fields(
            entity,
            DEPLOYMENT,
            "deploymentId",
            &id,
            None,
            vec![("pipelineRunId", Value::string(&run.pipeline_run_id))],
        )?;
        let mut answer = refused(format!("pipeline {pipeline} run {}: {why}", run.run_num))?;
        answer.pipeline_run_id = Some(run.pipeline_run_id.clone());
        return Ok(answer);
    }
    set_fields(
        entity,
        DEPLOYMENT,
        "deploymentId",
        &id,
        Some(REQUESTED),
        vec![
            ("statusId", Value::string(WAITING_PIPELINE)),
            ("pipelineRunId", Value::string(&run.pipeline_run_id)),
        ],
    )?;
    if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", &id)? {
        write_status(entity, &row, "pending", &format!("Waiting for pipeline {pipeline}"));
    }
    Ok(Requested {
        deployment_id: id,
        status: WAITING_PIPELINE.to_string(),
        pipeline_run_id: Some(run.pipeline_run_id.clone()),
        message: None,
    })
}

/// A run ended (the engine, as a run's last job ends or the run is cancelled): each deployment that waited for it
/// fails when it did not pass, and otherwise waits for an approver or deploys. A failure is logged: the run's own end
/// stands.
pub(crate) fn run_ended(entity: &EntityFacade, pipeline_run_id: &str) {
    let moved = (|| -> Result<(), Error> {
        let _rows = crate::rows_guard();
        if !entity.table_ready(DEPLOYMENT) {
            return Ok(());
        }
        let Some(run) = one(entity, PIPELINE_RUN, "pipelineRunId", pipeline_run_id)? else {
            return Ok(());
        };
        if field(&run, "event").as_deref() != Some(Event::Deploy.name()) {
            return Ok(());
        }
        let waiting = entity
            .find(DEPLOYMENT)?
            .eq("pipelineRunId", Value::string(pipeline_run_id))
            .eq("statusId", status_value(DEPLOYMENT, WAITING_PIPELINE))
            .list()?;
        for deployment in waiting.iter() {
            if let Err(err) = after_run(entity, &run, deployment) {
                tracing::error!(deployment = ?field(deployment, "deploymentId"), "a deployment was not moved on after its run: {err}");
            }
        }
        Ok(())
    })();
    if let Err(err) = moved {
        tracing::error!(
            run = pipeline_run_id,
            "the deployments of a run were not moved on: {err}"
        );
    }
}

fn after_run(entity: &EntityFacade, run: &EntityValue, deployment: &EntityValue) -> Result<(), Error> {
    let id = field(deployment, "deploymentId").unwrap_or_default();
    let run_status = word_of(run).unwrap_or_default();
    if run_status != "success" {
        let message = format!(
            "pipeline {} run {} ended {run_status}{}",
            field(run, "pipelineName").unwrap_or_default(),
            field(run, "runNum").unwrap_or_default(),
            field(run, "statusMessage")
                .map(|why| format!(": {why}"))
                .unwrap_or_default()
        );
        return end(entity, &id, WAITING_PIPELINE, FAILED, &message, vec![]);
    }
    let environment = field(deployment, "gitCiEnvironmentId")
        .map(|environment| one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &environment))
        .transpose()?
        .flatten();
    let Some(environment) = environment else {
        return end(entity, &id, WAITING_PIPELINE, FAILED, "its environment is gone", vec![]);
    };
    // the lease the deploy opens, when it opens one: approving the deployment is opening it, so it waits for an
    // approver whatever approvalRequired says (plans/archive/Vault-Instances.md §4.6, step 3)
    let leased = match ask_lease(&environment, deployment) {
        Ok(leased) => leased,
        Err(why) => return end(entity, &id, WAITING_PIPELINE, FAILED, &why, vec![]),
    };
    if let Some(lease_id) = &leased.lease_id {
        set_fields(
            entity,
            DEPLOYMENT,
            "deploymentId",
            &id,
            Some(WAITING_PIPELINE),
            vec![("leaseId", Value::string(lease_id))],
        )?;
        watch_lease(&id, lease_id, leased.limit);
    }
    // decide#GitDeployment is the one approval step: an approval of the run (a job in the environment, for its
    // secrets) is of the run, not of the deploy, and does not count for it (plans/archive/Vault-Instances.md §4.6, where
    // approving opens the lease)
    if leased.approval
        || super::is_yes(deployment, "approvalRequired")
        || super::is_yes(&environment, "approvalRequired")
    {
        if set_fields(
            entity,
            DEPLOYMENT,
            "deploymentId",
            &id,
            Some(WAITING_PIPELINE),
            vec![("statusId", Value::string(WAITING_APPROVAL))],
        )? {
            if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", &id)? {
                write_status(entity, &row, "pending", "Waiting for approval");
                notify(entity, &row, &environment, "waits for approval", true);
            }
        }
        return Ok(());
    }
    ready(entity, &id, WAITING_PIPELINE, vec![])
}

/// The lease a deployment's deploy step opens, asked for once its pipeline passed, and whether its approval is required
/// for it.
struct Leased {
    lease_id: Option<String>,
    /// How long the lease waits for its approval.
    limit: Duration,
    /// The deploy opens vault items and has no machine access: a person approves, which opens the lease.
    approval: bool,
}

/// Asks for the lease of what the deploy step will open (see the module doc). Why not, as the deployment's error.
fn ask_lease(environment: &EntityValue, deployment: &EntityValue) -> Result<Leased, String> {
    let id = field(deployment, "deploymentId").unwrap_or_default();
    let none = Leased {
        lease_id: None,
        limit: Duration::ZERO,
        approval: false,
    };
    if instance_environment(environment).is_some() {
        let parameters: BTreeMap<String, Value> = [("deploymentId".to_string(), Value::string(&id))].into();
        let out = call_service(PREPARE_SERVICE, &parameters)?;
        let lease_id = out
            .get("leaseId")
            .map(moqui_lib::object::to_plain_string)
            .filter(|lease| !lease.is_empty());
        let minutes = out
            .get("leaseMinutes")
            .map(moqui_lib::object::to_plain_string)
            .and_then(|minutes| minutes.parse::<u64>().ok())
            .unwrap_or(240);
        return Ok(Leased {
            limit: Duration::from_secs(minutes * 60),
            approval: lease_id.is_some()
                || out
                    .get("approvalRequired")
                    .is_some_and(|value| matches!(value, Value::Bool(true))),
            lease_id,
        });
    }
    let Some(vault_id) = field(environment, "vaultId") else {
        return Ok(none);
    };
    if super::is_yes(environment, "machineAccess") {
        return Ok(none);
    }
    let environment_id = field(environment, "gitCiEnvironmentId").unwrap_or_default();
    let target = field(environment, "targetUrl").unwrap_or_default();
    let operation = sign_operation(&id, &target);
    let lease_id = moqui_core::vault_hooks::ask_lease(&vault_id, &[token_binding(&environment_id)], &operation, None)
        .map_err(|err| format!("the lease of the target's token was not asked for: {}", err.message()))?;
    Ok(Leased {
        lease_id: Some(lease_id),
        limit: Duration::from_secs(4 * 60 * 60),
        approval: true,
    })
}

/// The operation a lease of a target's token names, which its approver reads: the deployment, and where the attestation
/// it signs goes.
fn sign_operation(deployment_id: &str, target: &str) -> String {
    let mut text = format!(
        "deploy GitDeployment {deployment_id}: sign its attestation for {}",
        moqui_lib::http::redacted(target)
    );
    if text.len() > 255 {
        text = format!("deploy GitDeployment {deployment_id}: sign its attestation for its target");
    }
    text
}

/// Calls a service by name as the system; its out-parameters, or its errors.
fn call_service(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, String> {
    let _authz = crate::rows_guard();
    call_as_caller(name, parameters)
}

/// Calls a service by name under the caller's own authorization; its out-parameters, or its errors.
fn call_as_caller(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, String> {
    let answer = moqui_core::service::sync(name, parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("; ");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    match answer {
        Err(err) => Err(format!(
            "{}{}",
            err.message(),
            if errors.is_empty() {
                String::new()
            } else {
                format!(": {errors}")
            }
        )),
        Ok(_) if !errors.is_empty() => Err(errors),
        Ok(out) => Ok(out),
    }
}

/// Whether a deployment's lease is open: approved, and not ended or revoked.
fn lease_open(entity: &EntityFacade, lease_id: &str) -> Result<bool, Error> {
    let _rows = crate::rows_guard();
    Ok(one(entity, VAULT_LEASE, "leaseId", lease_id)?
        .and_then(|row| word_of(&row))
        .is_some_and(|status| status == "VlsOpen"))
}

/// Whether the environment's vault holds the target's token item.
pub(crate) fn has_token(entity: &EntityFacade, environment: &EntityValue) -> bool {
    let (Some(vault_id), Some(environment_id)) =
        (field(environment, "vaultId"), field(environment, "gitCiEnvironmentId"))
    else {
        return false;
    };
    let _rows = crate::rows_guard();
    entity
        .find(VAULT_ITEM)
        .and_then(|find| {
            find.eq("vaultId", Value::string(vault_id))
                .eq("bindingKey", Value::string(token_binding(&environment_id)))
                .count()
        })
        .is_ok_and(|count| count > 0)
}

/// Once the caller's transaction commits (the lease's row is in it), a thread on this member, which holds the lease,
/// waits for the lease to open: an approval in the lease dialog is then the deployment's decision, when its approver
/// may decide it, and the deploy step runs here. A lease that is not approved in its time, or is revoked, fails the
/// deployment that still waits for it.
fn watch_lease(deployment_id: &str, lease_id: &str, limit: Duration) {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return;
    };
    let (deployment_id, lease_id) = (deployment_id.to_string(), lease_id.to_string());
    let start = {
        let factory = Arc::clone(&factory);
        move || {
            let weak = Arc::downgrade(&factory);
            let spawned = std::thread::Builder::new()
                .name("git-ci-deploy-lease".into())
                .spawn(framework_thread(move || {
                    let Some(factory) = weak.upgrade() else { return };
                    let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let context = factory.new_context();
                        let _entered = context.enter();
                        if let Some(entity) = factory.entity() {
                            lease_waited(&entity, &deployment_id, &lease_id, limit);
                        }
                    }));
                    if passed.is_err() {
                        tracing::error!(deployment = %deployment_id, "a deployment's lease watch panicked");
                    }
                }));
            if let Err(err) = spawned {
                tracing::error!("a deployment's lease is not watched: {err}");
            }
        }
    };
    let deferred = factory
        .entity()
        .and_then(|entity| entity.transactions_for(DEPLOYMENT).ok())
        .filter(|transactions| transactions.in_transaction())
        .map(|transactions| transactions.on_commit(start.clone()));
    match deferred {
        Some(Ok(())) => {}
        _ => start(),
    }
}

/// What [`watch_lease`]'s thread does once the lease opened or did not.
fn lease_waited(entity: &EntityFacade, deployment_id: &str, lease_id: &str, limit: Duration) {
    let waited = moqui_core::vault_hooks::wait_lease(lease_id, limit);
    let moved = (|| -> Result<(), Error> {
        let found = {
            let _rows = crate::rows_guard();
            one(entity, DEPLOYMENT, "deploymentId", deployment_id)?
        };
        let Some(deployment) = found else {
            return Ok(());
        };
        let state = word_of(&deployment).unwrap_or_default();
        if let Err(err) = waited {
            if state == WAITING_APPROVAL {
                let why = format!(
                    "its lease {lease_id} was not approved in its time, or was revoked ({}): deploy again",
                    err.message()
                );
                let _rows = crate::rows_guard();
                end(entity, deployment_id, WAITING_APPROVAL, FAILED, &why, vec![])?;
            }
            return Ok(());
        }
        if state == WAITING_APPROVAL {
            decide_by_lease(entity, &deployment, lease_id)?;
        }
        Ok(())
    })();
    if let Err(err) = moved {
        tracing::error!(deployment = %deployment_id, "a deployment did not move on after its lease: {err}");
    }
    // approved (by the decision, or by the lease's own approval): the step runs here, on the member that holds it; not
    // with git-ci start-inline false, as kick does not (a test runs the step itself)
    if super::setting("start-inline") == "false" {
        return;
    }
    let deploying = {
        let _rows = crate::rows_guard();
        one(entity, DEPLOYMENT, "deploymentId", deployment_id)
    }
    .ok()
    .flatten()
    .is_some_and(|row| word_of(&row).as_deref() == Some(DEPLOYING));
    if deploying {
        if let Err(err) = step(entity, deployment_id) {
            tracing::error!(deployment = %deployment_id, "a deploy step failed: {err}");
        }
    }
}

/// The lease of a deployment that waits for its decision was approved in the lease dialog: that is the decision when
/// its approver may decide the deployment (an approver of the environment, not the requester); otherwise the lease
/// ends and the deployment is refused, naming who approved it.
fn decide_by_lease(entity: &EntityFacade, deployment: &EntityValue, lease_id: &str) -> Result<(), Error> {
    let approver = lease_approver(entity, lease_id)?;
    if user_decides(entity, deployment, &approver, crate::server::permitted) {
        decide(entity, deployment, Some(approver), true, None, None)?;
        return Ok(());
    }
    refuse_by_lease(entity, deployment, lease_id, &approver)
}

/// Who approved a lease; empty when no one has.
fn lease_approver(entity: &EntityFacade, lease_id: &str) -> Result<String, Error> {
    let _rows = crate::rows_guard();
    Ok(one(entity, VAULT_LEASE, "leaseId", lease_id)?
        .and_then(|row| field(&row, "approvedByUserId"))
        .unwrap_or_default())
}

/// Whether the user `user_id` decides the deployment, whatever its state: not its requester, and an approver of its
/// environment from whom the application that keeps the repository takes a decision, checked as themselves with
/// authorization on, as decide#GitDeployment checks its caller. Asked of who approved its lease, of who is told that it
/// waits, and by `find#GitDeploymentDeciders`. `permitted` as for [`approver_now`].
pub(crate) fn user_decides(
    entity: &EntityFacade,
    deployment: &EntityValue,
    user_id: &str,
    permitted: fn(&str, &str) -> bool,
) -> bool {
    if user_id.is_empty() || field(deployment, "requestedByUserId").as_deref() == Some(user_id) {
        return false;
    }
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let group = {
        let _rows = crate::rows_guard();
        field(deployment, "gitCiEnvironmentId")
            .and_then(|environment| {
                one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &environment)
                    .ok()
                    .flatten()
            })
            .and_then(|environment| field(&environment, "approverUserGroupId"))
    };
    moqui_core::user::as_user(user_id, || {
        approver_now(group.as_deref(), &repository, permitted)
            && instance_approver(entity, deployment).is_ok()
            && application_takes(&repository).is_ok()
    })
    .unwrap_or(false)
}

/// A deployment's lease was approved by someone who does not decide it: the lease ends and the deployment is refused,
/// naming who approved it.
fn refuse_by_lease(
    entity: &EntityFacade,
    deployment: &EntityValue,
    lease_id: &str,
    approver: &str,
) -> Result<(), Error> {
    let id = field(deployment, "deploymentId").unwrap_or_default();
    moqui_core::vault_hooks::end_lease(lease_id);
    let message = format!(
        "its lease was approved by {}, who does not decide this environment's deployments (or asked for it): the lease \
         ended",
        if approver.is_empty() { "no one" } else { approver }
    );
    let _rows = crate::rows_guard();
    end(entity, &id, WAITING_APPROVAL, REFUSED, &message, vec![])
}

/// For a deployment to managed instances, whether the current user (the decider, checked as themselves) is a member of
/// the `InstanceEnvironment`'s approver group when it names one: approving the deployment opens what that environment
/// holds (plans/archive/Vault-Instances.md §4.6). Why not, naming no group.
pub(crate) fn instance_approver(entity: &EntityFacade, deployment: &EntityValue) -> Result<(), String> {
    let group = {
        let _rows = crate::rows_guard();
        field(deployment, "gitCiEnvironmentId")
            .and_then(|id| one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &id).ok().flatten())
            .and_then(|environment| instance_environment(&environment))
            .and_then(|id| {
                one(
                    entity,
                    "moqui.server.instance.InstanceEnvironment",
                    "environmentId",
                    &id,
                )
                .ok()
                .flatten()
            })
            .and_then(|environment| field(&environment, "approverUserGroupId"))
    };
    match group {
        Some(group) if !moqui_core::user::is_in_group(&group).unwrap_or(false) => Err(
            "a deployment to these managed instances is decided only by members of the approver group their environment names"
                .to_string(),
        ),
        _ => Ok(()),
    }
}

/// Whether the current user approves for an environment of `repository_id` whose approver group is `group`; `permitted`
/// asks for a right on the repository, recording a refusal or not.
pub(crate) fn approver_now(group: Option<&str>, repository_id: &str, permitted: fn(&str, &str) -> bool) -> bool {
    match group {
        Some(group) => moqui_core::user::is_in_group(group).unwrap_or(false) && permitted(repository_id, "view"),
        None => permitted(repository_id, "delete"),
    }
}

/// Whether the application that keeps the repository takes a decision from the current user, an approver by the engine's
/// own rule: `git-server` `rest-write-check-service` is asked `deployment.approver` (Smithy takes none from an account
/// with no confirmed address, or one suspended on its site). Why not, in its words. Yes where no application keeps it.
pub(crate) fn application_takes(repository_id: &str) -> Result<(), String> {
    let keeper = crate::service::rest::keeper(repository_id, "deployment.approver", None);
    if keeper.allowed {
        Ok(())
    } else if keeper.message.is_empty() {
        Err("the application that keeps this repository takes no decision from this account".to_string())
    } else {
        Err(keeper.message)
    }
}

/// Move a deployment from `from` to deploying (with `more` fields), and start its deploy step once the caller's
/// transaction commits.
fn ready(entity: &EntityFacade, id: &str, from: &str, more: Vec<(&str, Value)>) -> Result<(), Error> {
    let mut fields = vec![("statusId", Value::string(DEPLOYING))];
    fields.extend(more);
    if set_fields(entity, DEPLOYMENT, "deploymentId", id, Some(from), fields)? {
        if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", id)? {
            write_status(entity, &row, "pending", "Deploying");
        }
        kick(id);
    }
    Ok(())
}

/// Approve or refuse a deployment that waits for approval, as `user_id`; the caller checked that the user is an
/// approver and not the requester. The state it is in then (another than decided when a cancel came first).
///
/// # Errors
///
/// When it does not wait for approval.
///
/// A deployment with a lease (plans/archive/Vault-Instances.md §4.6) is approved by opening it: `lease_approval` is the
/// approver's client's approval of it (`approve#VaultLease`'s `approval`, under the caller's own rights: the vault's
/// approve role and a recent sign-in), unless the lease is open already: then whoever opened it decides it too, and
/// one who does not (its requester, or not an approver of the environment) refuses it, ending the lease, the state
/// answered `refused`. A refusal ends the lease.
pub fn decide(
    entity: &EntityFacade,
    deployment: &EntityValue,
    user_id: Option<String>,
    approve: bool,
    reason: Option<&str>,
    lease_approval: Option<&Value>,
) -> Result<String, Error> {
    let id = field(deployment, "deploymentId").unwrap_or_default();
    // the row as it is now: the lease dialog's approval and a decision may cross, and the second one changes nothing
    let deployment = {
        let _rows = crate::rows_guard();
        one(entity, DEPLOYMENT, "deploymentId", &id)?.unwrap_or_else(|| deployment.clone())
    };
    let deployment = &deployment;
    let state = word_of(deployment).unwrap_or_default();
    if approve && field(deployment, "decidedByUserId").is_some() && matches!(state.as_str(), DEPLOYING | DEPLOYED) {
        return Ok(state);
    }
    if state != WAITING_APPROVAL {
        return Err(Error::new(format!("deployment {id} does not wait for approval")));
    }
    let lease_id = field(deployment, "leaseId");
    let open_already = match &lease_id {
        Some(lease_id) => lease_open(entity, lease_id)?,
        None => false,
    };
    if let (true, false, Some(lease_id), Some(approval)) = (approve, open_already, &lease_id, lease_approval) {
        let parameters: BTreeMap<String, Value> = [
            ("leaseId".to_string(), Value::string(lease_id)),
            ("approval".to_string(), approval.clone()),
        ]
        .into();
        call_as_caller(APPROVE_LEASE, &parameters)
            .map_err(|why| Error::new(format!("its lease {lease_id} was not approved: {why}")))?;
    }
    if let (true, Some(lease_id)) = (approve, &lease_id) {
        if !lease_open(entity, lease_id)? {
            return Err(Error::new(format!(
                "deployment {id} is approved by opening its lease {lease_id}: approve it in the lease dialog, or send \
                 the lease's approval with the decision"
            )));
        }
        // a lease opened before this decision (in the lease dialog) is the approval of whoever opened it: one who does
        // not decide the deployment (its requester, or not an approver of the environment) refuses it, as the lease's
        // watch does
        let approver = lease_approver(entity, lease_id)?;
        if user_id.as_deref() != Some(approver.as_str())
            && !user_decides(entity, deployment, &approver, crate::server::permitted)
        {
            refuse_by_lease(entity, deployment, lease_id, &approver)?;
            return Ok(REFUSED.to_string());
        }
    }
    let _rows = crate::rows_guard();
    if approve {
        ready(
            entity,
            &id,
            WAITING_APPROVAL,
            vec![
                ("decidedByUserId", opt(user_id)),
                ("decidedDate", moqui_core::user::now_value()),
                ("decisionNote", opt(reason.map(str::to_string))),
            ],
        )?;
        return state_now(entity, &id, DEPLOYING);
    }
    let message = format!(
        "Refused by {}{}",
        user_id.clone().unwrap_or_else(|| "the application".to_string()),
        reason.map(|why| format!(": {why}")).unwrap_or_default()
    );
    if let Some(lease_id) = &lease_id {
        moqui_core::vault_hooks::end_lease(lease_id);
    }
    end(
        entity,
        &id,
        WAITING_APPROVAL,
        REFUSED,
        &message,
        vec![
            ("decidedByUserId", opt(user_id)),
            ("decidedDate", moqui_core::user::now_value()),
            ("decisionNote", opt(reason.map(str::to_string))),
        ],
    )?;
    state_now(entity, &id, REFUSED)
}

/// The state deployment `id` is in: `moved_to`, unless something else moved it first (a cancel at the same time).
fn state_now(entity: &EntityFacade, id: &str, moved_to: &str) -> Result<String, Error> {
    Ok(one(entity, DEPLOYMENT, "deploymentId", id)?
        .and_then(|row| word_of(&row))
        .unwrap_or_else(|| moved_to.to_string()))
}

/// Cancel a deployment whose deploy step has not begun; a run of its pipeline that has not ended is cancelled too.
///
/// # Errors
///
/// When it has ended or its deploy step has begun.
pub fn cancel(entity: &EntityFacade, deployment: &EntityValue, user_id: Option<&str>) -> Result<(), Error> {
    let _rows = crate::rows_guard();
    let id = field(deployment, "deploymentId").unwrap_or_default();
    let state = word_of(deployment).unwrap_or_default();
    let message = format!("Cancelled by {}", user_id.unwrap_or("the application"));
    let cancelled = match state.as_str() {
        REQUESTED | WAITING_PIPELINE | WAITING_APPROVAL => {
            end(entity, &id, &state, CANCELLED, &message, vec![]).map(|()| {
                one(entity, DEPLOYMENT, "deploymentId", &id)
                    .ok()
                    .flatten()
                    .is_some_and(|row| word_of(&row).as_deref() == Some(CANCELLED))
            })?
        }
        // not yet begun: the step's claim and this cancel take the same row by one conditional update each
        DEPLOYING => {
            let changed = crate::conditional::update_where(
                entity,
                DEPLOYMENT,
                &[
                    ("statusId", status_value(DEPLOYMENT, CANCELLED)),
                    ("errorText", Value::string(&message)),
                    ("finishedDate", moqui_core::user::now_value()),
                ],
                &not_started(&id),
                super::Commit::Caller,
            )? > 0;
            if changed {
                super::audit_status(
                    entity,
                    DEPLOYMENT,
                    &id,
                    DEPLOYING,
                    &[("statusId", Value::string(CANCELLED))],
                );
                if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", &id)? {
                    write_status(entity, &row, "error", public_description(CANCELLED));
                    notify_end(entity, &row);
                }
            }
            changed
        }
        _ => false,
    };
    if !cancelled {
        return Err(Error::new(format!(
            "deployment {id} has ended or its deploy step has begun ({state})"
        )));
    }
    if state == WAITING_PIPELINE {
        if let Some(run_id) = field(deployment, "pipelineRunId") {
            // a run that has ended meanwhile is left as it is
            let _ = super::engine::cancel_run(entity, &run_id);
        }
    }
    // its lease opens nothing for a cancelled deployment; the member that holds it stops waiting for it
    if let Some(lease_id) = field(deployment, "leaseId") {
        moqui_core::vault_hooks::end_lease(&lease_id);
    }
    Ok(())
}

fn not_started(id: &str) -> Condition {
    Condition::and(vec![
        Condition::equals("deploymentId", Value::string(id)),
        Condition::equals("statusId", status_value(DEPLOYMENT, DEPLOYING)),
        Condition::is_null("startedDate"),
    ])
}

/// The description of a deployment's commit status as it ends: a status is read by whoever views the repository, so
/// it says no more than how it ended; why is in `errorText`, which only a maintainer reads (get#GitDeployment).
fn public_description(state: &str) -> &'static str {
    match state {
        DEPLOYED => "Deployed",
        REFUSED => "Deploy refused",
        CANCELLED => "Deploy cancelled",
        _ => "Deploy failed",
    }
}

/// End a deployment that is still in `from`: its `errorText`, the status and the notices.
fn end(
    entity: &EntityFacade,
    id: &str,
    from: &str,
    to: &str,
    message: &str,
    more: Vec<(&str, Value)>,
) -> Result<(), Error> {
    let mut fields = vec![
        ("statusId", Value::string(to)),
        ("errorText", Value::string(message)),
        ("finishedDate", moqui_core::user::now_value()),
    ];
    fields.extend(more);
    if set_fields(entity, DEPLOYMENT, "deploymentId", id, Some(from), fields)? {
        if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", id)? {
            let state = if to == FAILED { "failure" } else { "error" };
            write_status(entity, &row, state, public_description(to));
            notify_end(entity, &row);
        }
    }
    Ok(())
}

// ---- the deploy step ----

/// Start the deploy step of `id` soon, on a thread of its own, once the caller's transaction commits (the step reads
/// what it wrote). Not with `git-ci` `start-inline` false, as the job starts are not: a test runs [`step`] itself,
/// and `end#OverdueJobRuns` starts a step left waiting.
fn kick(id: &str) {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return;
    };
    if super::setting("start-inline") == "false" {
        return;
    }
    let id = id.to_string();
    let deferred = (|| -> Result<bool, Error> {
        let Some(entity) = factory.entity() else {
            return Ok(false);
        };
        let transactions = entity.transactions_for(DEPLOYMENT)?;
        if !transactions.in_transaction() {
            return Ok(false);
        }
        let factory = Arc::clone(&factory);
        let id = id.clone();
        transactions.on_commit(move || spawn_step(&factory, id))?;
        Ok(true)
    })()
    .unwrap_or(false);
    if !deferred {
        spawn_step(&factory, id);
    }
}

fn spawn_step(factory: &Arc<moqui_core::context::ExecutionContextFactory>, id: String) {
    let weak = Arc::downgrade(factory);
    let spawned = std::thread::Builder::new()
        .name("git-ci-deploy".into())
        .spawn(framework_thread(move || {
            let Some(factory) = weak.upgrade() else { return };
            let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                if let Some(entity) = factory.entity() {
                    if let Err(err) = step(&entity, &id) {
                        tracing::error!(deployment = %id, "a deploy step failed: {err}");
                    }
                }
            }));
            if passed.is_err() {
                tracing::error!(deployment = %id, "a deploy step panicked");
            }
        }));
    if let Err(err) = spawned {
        tracing::warn!("a deploy step was left for the overdue job: {err}");
    }
}

/// Deployments the deploy step did not take (a server that stopped before the thread ran) are started again, and
/// those whose step began more than its time limit ago and never ended (a server that stopped while it ran) fail, as
/// of `now`. For `end#OverdueJobRuns`. The count of each.
pub fn resume(entity: &EntityFacade, now: i64) -> Result<(usize, usize), Error> {
    let _rows = crate::rows_guard();
    if !entity.table_ready(DEPLOYMENT) {
        return Ok((0, 0));
    }
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()));
    let limit = i64::try_from(timeout().as_millis()).unwrap_or(i64::MAX) + 5 * 60_000;
    let (mut started, mut ended) = (0, 0);
    // a deployment whose lease ended, was revoked, is past its time or is held by no member any more (a restarted member
    // marks its leases ended) cannot deploy: it fails, so nothing waits on it
    for row in entity
        .find(DEPLOYMENT)?
        .condition(Condition::is_not_null("leaseId"))
        .list()?
        .iter()
    {
        let state = word_of(row).unwrap_or_default();
        // a step that began ends its lease as it ends: the step's own time limit below covers it
        let begun = millis(row, "startedDate").is_some();
        if !(state == WAITING_APPROVAL || (state == DEPLOYING && !begun)) {
            continue;
        }
        let id = field(row, "deploymentId").unwrap_or_default();
        let lease_id = field(row, "leaseId").unwrap_or_default();
        let lease = one(entity, VAULT_LEASE, "leaseId", &lease_id)?;
        let live = lease.as_ref().is_some_and(|lease| {
            matches!(field(lease, "statusId").as_deref(), Some("VlsRequested" | "VlsOpen"))
                && super::long(lease, "expireMillis").is_some_and(|expires| expires > now)
        });
        if !live {
            let why =
                format!("its lease {lease_id} ended, was revoked or passed its time before it deployed: deploy again");
            end(entity, &id, &state, FAILED, &why, vec![])?;
            ended += 1;
        }
    }
    for row in entity
        .find(DEPLOYMENT)?
        .eq("statusId", status_value(DEPLOYMENT, DEPLOYING))
        .list()?
        .iter()
    {
        let id = field(row, "deploymentId").unwrap_or_default();
        match millis(row, "startedDate") {
            None => {
                let quiet = millis(row, "lastUpdatedStamp").is_none_or(|stamp| now - stamp > 60_000);
                if let (true, Some(factory)) = (quiet, factory.as_ref()) {
                    spawn_step(factory, id);
                    started += 1;
                }
            }
            Some(began) if now - began > limit => {
                let fields = vec![
                    ("statusId", Value::string(FAILED)),
                    (
                        "errorText",
                        Value::string("the deploy step never ended (the server stopped while it ran?): deploy again"),
                    ),
                    ("finishedDate", moqui_core::user::now_value()),
                ];
                if set_fields(entity, DEPLOYMENT, "deploymentId", &id, Some(DEPLOYING), fields)? {
                    if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", &id)? {
                        write_status(entity, &row, "failure", public_description(FAILED));
                        notify_end(entity, &row);
                    }
                    ended += 1;
                }
            }
            Some(_) => {}
        }
    }
    Ok((started, ended))
}

/// How long the target is given to fetch and deploy: `git-ci` `deploy-timeout-seconds` (600).
fn timeout() -> std::time::Duration {
    std::time::Duration::from_secs(super::number_setting("deploy-timeout-seconds", 600))
}

/// What the target answered.
struct Answer {
    component: Option<String>,
    outcome: Result<String, String>,
}

/// Run the deploy step of a deployment that is ready: claimed by one conditional update (`startedDate` set), so of
/// two threads or members only one calls the target; then the call, and the outcome on the row, the environment, the
/// status and the notices.
///
/// # Errors
///
/// When a row is not read or written.
pub fn step(entity: &EntityFacade, id: &str) -> Result<(), Error> {
    let _rows = crate::rows_guard();
    // a deployment with a lease is deployed by the member that holds it ([`watch_lease`])
    let lease_id = one(entity, DEPLOYMENT, "deploymentId", id)?.and_then(|row| field(&row, "leaseId"));
    if lease_id
        .as_deref()
        .is_some_and(|lease| !moqui_core::vault_hooks::holds_lease(lease))
    {
        return Ok(());
    }
    let claimed = crate::conditional::update_where(
        entity,
        DEPLOYMENT,
        &[("startedDate", moqui_core::user::now_value())],
        &not_started(id),
        super::Commit::Caller,
    )? > 0;
    if !claimed {
        return Ok(());
    }
    let Some(deployment) = one(entity, DEPLOYMENT, "deploymentId", id)? else {
        return Ok(());
    };
    let answer = call_target(entity, &deployment);
    if let Some(lease_id) = &lease_id {
        // the deploy's own end ends it too (a managed deploy's); ending it twice is harmless
        if moqui_core::vault_hooks::holds_lease(lease_id) {
            moqui_core::vault_hooks::end_lease(lease_id);
        }
    }
    let mut fields = vec![("componentName", opt(answer.component.clone()))];
    // the target's own words go to errorText only, never to the public status
    let (to, state) = match &answer.outcome {
        Ok(result) => {
            fields.push(("deployResult", Value::string(result)));
            (DEPLOYED, "success")
        }
        Err(why) => {
            fields.push(("errorText", Value::string(why)));
            (FAILED, "failure")
        }
    };
    fields.push(("statusId", Value::string(to)));
    fields.push(("finishedDate", moqui_core::user::now_value()));
    if !set_fields(entity, DEPLOYMENT, "deploymentId", id, Some(DEPLOYING), fields)? {
        return Ok(());
    }
    if to == DEPLOYED {
        if let Some(environment) = field(&deployment, "gitCiEnvironmentId") {
            set_fields(
                entity,
                CI_ENVIRONMENT,
                "gitCiEnvironmentId",
                &environment,
                None,
                vec![
                    ("lastCommitId", opt(field(&deployment, "commitId"))),
                    ("lastDeploymentId", Value::string(id)),
                    ("lastDeployDate", moqui_core::user::now_value()),
                ],
            )?;
        }
    }
    if let Some(row) = one(entity, DEPLOYMENT, "deploymentId", id)? {
        write_status(entity, &row, state, public_description(to));
        notify_end(entity, &row);
    }
    Ok(())
}

/// The deploy call: the component at the commit, the target and its token, the outbound check, then the signed
/// attestation posted to the target. Never logs or answers the token, which is not sent either.
fn call_target(entity: &EntityFacade, deployment: &EntityValue) -> Answer {
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let commit = field(deployment, "commitId").unwrap_or_default();
    let component = match component_at(&repository, &commit) {
        Ok(Some(name)) => name,
        Ok(None) => {
            return Answer {
                component: None,
                outcome: Err(format!(
                    "not deployable here: repository {repository} is not a Moqui component (no component.xml at its \
                     top); a framework change deploys as a new archive or image"
                )),
            }
        }
        Err(err) => {
            return Answer {
                component: None,
                outcome: Err(format!("its component.xml was not read: {err}")),
            }
        }
    };
    let environment = field(deployment, "gitCiEnvironmentId")
        .and_then(|id| one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &id).ok().flatten());
    let outcome = match environment.as_ref().and_then(instance_environment) {
        Some(_) => deploy_managed(entity, deployment, environment.as_ref(), &component),
        None => attest_and_post(entity, deployment, &component),
    };
    Answer {
        component: Some(component),
        outcome,
    }
}

/// The deploy to managed instances (plans/archive/Vault-Instances.md §4.6): `deploy#GitDeployment` of crates/moqui-instance,
/// which checks the passed run itself, opens the deployment's lease (or the environment's machine access) and rolls the
/// instances; its report.
fn deploy_managed(
    entity: &EntityFacade,
    deployment: &EntityValue,
    environment: Option<&EntityValue>,
    component: &str,
) -> Result<String, String> {
    let environment = environment.ok_or_else(|| "its environment is gone".to_string())?;
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let base = crate::server::public_base_url();
    let repository_url = field(environment, "cloneUrl")
        .unwrap_or_else(|| format!("{base}/git/{}.git", crate::server::path::path_of(&repository)));
    let run = field(deployment, "pipelineRunId")
        .and_then(|id| one(entity, PIPELINE_RUN, "pipelineRunId", &id).ok().flatten())
        .ok_or_else(|| "its pipeline run is gone".to_string())?;
    if word_of(&run).as_deref() != Some("success") {
        return Err("its pipeline run did not pass".to_string());
    }
    let parameters: BTreeMap<String, Value> = [
        ("deploymentId", opt(field(deployment, "deploymentId"))),
        ("leaseId", opt(field(deployment, "leaseId"))),
        ("componentName", Value::string(component)),
        ("repositoryUrl", Value::string(&repository_url)),
        ("source", Value::string(&base)),
        ("dataTypes", Value::string(data_types(environment).join(","))),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect();
    let out = call_service(DEPLOY_SERVICE, &parameters)?;
    Ok(out
        .get("deployResult")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default())
}

/// The name in `component.xml` at the commit, read as the engine reads a pipeline file.
fn component_at(repository: &str, commit: &str) -> Result<Option<String>, Error> {
    let Some(provider) = ExecutionContext::with_current(|ec| crate::provider(ec.factory())).flatten() else {
        return Err(Error::new("git resources are not installed"));
    };
    let _rows = crate::rows_guard();
    let _hidden = crate::reach::with_hidden(true);
    Ok(provider
        .blob_at(repository, commit, &["component.xml".to_string()])?
        .and_then(|bytes| super::builtin::component(&String::from_utf8_lossy(&bytes)))
        .map(|component| component.name))
}

/// Signs an attestation with the token the target issued, an item of the environment's vault (plans/archive/Vault-Instances.md
/// §4.6): read under the deployment's lease, held here and open, or the environment's machine access; dropped once
/// signed. The one place it is read.
fn sign_with_token(
    environment: &EntityValue,
    deployment: &EntityValue,
    attestation: &super::attest::Attestation,
) -> Result<super::attest::Signed, String> {
    let name = field(environment, "name").unwrap_or_default();
    let environment_id = field(environment, "gitCiEnvironmentId").unwrap_or_default();
    if field(environment, "vaultId").is_none() {
        return Err(format!(
            "environment {name} names no vault that holds its target's token"
        ));
    }
    let binding = token_binding(&environment_id);
    let sign = || -> Result<super::attest::Signed, moqui_lib::error::Error> {
        let token = moqui_core::vault_hooks::leased(&binding, Some("secret"))?;
        let token = zeroize::Zeroizing::new(moqui_lib::object::to_plain_string(&token));
        super::attest::sign(&token, attestation).map_err(moqui_lib::error::Error::new)
    };
    let deployment_id = field(deployment, "deploymentId").unwrap_or_default();
    let target = field(environment, "targetUrl").unwrap_or_default();
    let signed = match field(deployment, "leaseId") {
        Some(lease_id) => {
            moqui_core::vault_hooks::run_leased(&lease_id, &sign_operation(&deployment_id, &target), sign)
        }
        None if super::is_yes(environment, "machineAccess") => moqui_core::vault_hooks::machine_run(
            &machine_environment(&environment_id),
            std::slice::from_ref(&binding),
            &sign_operation(&deployment_id, &target),
            sign,
        ),
        None => {
            return Err(format!(
                "environment {name}'s token is read under the deployment's lease or the environment's machine access, \
                 and this deployment has neither"
            ))
        }
    };
    signed.map_err(|err| format!("the target's token was not read: {}", err.message()))
}

/// The endpoint of an environment's target: `https`, or `http` to a loopback IP literal only (the instance and
/// itself), and no credentials in the URL. Why not.
pub(crate) fn endpoint(target_url: &str) -> Result<String, String> {
    let base = target_url.trim().trim_end_matches('/');
    let Some((scheme, rest)) = base.split_once("://") else {
        return Err("the environment's target URL is not an http(s) URL".to_string());
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("the environment's target URL has no host, or holds credentials".to_string());
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => {}
        "http" if moqui_lib::http::host_address(base).is_some_and(|address| address.is_loopback()) => {}
        _ => {
            return Err("the environment's target URL must be https (http only to a loopback IP address)".to_string());
        }
    }
    Ok(format!("{base}{REST_PATH}"))
}

/// A clone URL the target fetches from: `https` or `ssh`, with no credentials in it (the target fetches with none, and
/// the URL is read by maintainers and sent in the attestation); `ssh://git@host/...` names the ssh account, which is
/// no secret. Why not.
pub(crate) fn check_clone_url(url: &str) -> Result<(), String> {
    let refused = || Err("the clone URL must be https:// or ssh://, with no user or password in it".to_string());
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return refused();
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "ssh" {
        return refused();
    }
    let authority = rest.split('/').next().unwrap_or_default();
    let (userinfo, host) = match authority.rsplit_once('@') {
        Some((userinfo, host)) => (Some(userinfo), host),
        None => (None, authority),
    };
    let account_only = scheme == "ssh" && userinfo.is_some_and(|user| !user.is_empty() && !user.contains(':'));
    if host.is_empty() || (userinfo.is_some() && !account_only) {
        return refused();
    }
    Ok(())
}

/// The data types an environment names (`dataTypes`, separated by commas or spaces), which its attestations carry.
fn data_types(environment: &EntityValue) -> Vec<String> {
    field(environment, "dataTypes")
        .unwrap_or_default()
        .split([',', ' '])
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .map(str::to_string)
        .collect()
}

fn attest_and_post(entity: &EntityFacade, deployment: &EntityValue, component: &str) -> Result<String, String> {
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let environment = field(deployment, "gitCiEnvironmentId")
        .and_then(|id| one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &id).ok().flatten())
        .ok_or_else(|| "its environment is gone".to_string())?;
    let name = field(&environment, "name").unwrap_or_default();
    let target = field(&environment, "targetUrl").unwrap_or_default();
    let url = endpoint(&target)?;
    crate::outbound_allowed(&repository, crate::Outbound::Deploy, &name)?;
    let run = field(deployment, "pipelineRunId")
        .and_then(|id| one(entity, PIPELINE_RUN, "pipelineRunId", &id).ok().flatten())
        .ok_or_else(|| "its pipeline run is gone".to_string())?;
    if word_of(&run).as_deref() != Some("success") {
        return Err("its pipeline run did not pass".to_string());
    }
    let base = crate::server::public_base_url();
    let repository_url = field(&environment, "cloneUrl")
        .unwrap_or_else(|| format!("{base}/git/{}.git", crate::server::path::path_of(&repository)));
    let attestation = super::attest::Attestation {
        kind: super::attest::KIND.to_string(),
        v: super::attest::VERSION,
        audience: super::attest::base_url(&target),
        repository_url,
        ref_name: field(deployment, "refName").unwrap_or_default(),
        commit_id: field(deployment, "commitId").unwrap_or_default(),
        component: component.to_string(),
        pipeline: field(&run, "pipelineName").unwrap_or_default(),
        pipeline_run_id: field(&run, "pipelineRunId").unwrap_or_default(),
        run_num: super::long(&run, "runNum").unwrap_or(0),
        run_status: "success".to_string(),
        environment: name.clone(),
        deployment_id: field(deployment, "deploymentId").unwrap_or_default(),
        issued_at: now_millis(),
        source: base,
        data_types: data_types(&environment),
    };
    let signed = sign_with_token(&environment, deployment, &attestation)?;
    // a target that fetches from this server (no cloneUrl) does it with the step's fetch token: the repository's
    // branch at the deployment's commit, whatever the repository's visibility (DG13); never stored by the target
    let fetch = if field(&environment, "cloneUrl").is_none() {
        Some(FetchToken::grant(entity, &attestation.deployment_id)?)
    } else {
        None
    };
    let answered = post(
        &url,
        &attestation.deployment_id,
        &signed,
        fetch.as_ref().map(|fetch| fetch.token.as_str()),
    );
    drop(fetch);
    let answered = answered?;
    // a 2xx that is not a deploy's answer for this commit (a page at that URL, another service) deployed nothing
    let status = answered["deployStatus"].as_str().unwrap_or_default();
    if !matches!(status, "deployed" | "up-to-date")
        || answered["commitId"].as_str() != Some(attestation.commit_id.as_str())
    {
        return Err(format!(
            "the target {} did not answer as a deploy of this commit does",
            moqui_lib::http::redacted(&url)
        ));
    }
    let result = serde_json::json!({
        "status": status,
        "component": answered["componentName"],
        "commitId": answered["commitId"],
        "problems": answered["report"]["problems"],
    });
    Ok(result.to_string())
}

/// A deploy step's fetch token (DG13): its hash on the deployment, committed at once so the target's fetch (another
/// request, on any member) finds it while the step posts, until `deploy-timeout-seconds`; cleared when dropped, so the
/// token is good while the step posts and never after.
struct FetchToken {
    token: String,
    entity: EntityFacade,
    deployment_id: String,
}

impl FetchToken {
    fn grant(entity: &EntityFacade, deployment_id: &str) -> Result<Self, String> {
        let (token, hashed) = super::token::new_token(super::token::DEPLOY_PREFIX).map_err(|err| err.to_string())?;
        let until = now_millis() + i64::try_from(timeout().as_millis()).unwrap_or(i64::MAX);
        Self::set(
            entity,
            deployment_id,
            Value::string(hashed),
            moqui_core::user::stamp_value(until),
        )?;
        Ok(Self {
            token,
            entity: entity.clone(),
            deployment_id: deployment_id.to_string(),
        })
    }

    fn set(entity: &EntityFacade, deployment_id: &str, hashed: Value, until: Value) -> Result<(), String> {
        let _rows = crate::rows_guard();
        crate::conditional::update_where(
            entity,
            DEPLOYMENT,
            &[("fetchTokenHash", hashed), ("fetchTokenExpireDate", until)],
            &Condition::equals("deploymentId", Value::string(deployment_id)),
            crate::conditional::Commit::Own,
        )
        .map(|_| ())
        .map_err(|err| format!("the deployment's fetch token was not stored: {err}"))
    }
}

impl Drop for FetchToken {
    fn drop(&mut self) {
        if let Err(err) = Self::set(&self.entity, &self.deployment_id, Value::Null, Value::Null) {
            // it ends anyway when the step leaves deploying, and at its expiry
            tracing::error!(deployment = %self.deployment_id, "{err}");
        }
    }
}

/// POST the signed attestation, as webhooks are sent: no redirect, a time limit, internal addresses refused unless
/// `git-ci` `deploy-private-network` is true; with the step's fetch token beside it, never in the signed text. What the
/// target answered, or why it failed.
fn post(
    url: &str,
    deployment_id: &str,
    signed: &super::attest::Signed,
    fetch_token: Option<&str>,
) -> Result<serde_json::Value, String> {
    let private = super::setting("deploy-private-network") == "true";
    let sim = ExecutionContext::with_current(|ec| ec.factory().entity().is_some_and(|entity| entity.sim_active()))
        .unwrap_or(false);
    let client = moqui_lib::http::RestClient::new()
        .private_network(private)
        .timeout(timeout())
        .max_response_bytes(1024 * 1024)
        .truncate_body(true)
        .redirects(0, false);
    let mut body = serde_json::json!({"attestation": signed.text, "signature": signed.signature});
    if let Some(token) = fetch_token {
        body["fetchToken"] = serde_json::Value::String(token.to_string());
    }
    let mut call = client
        .post(url)
        .header("user-agent", "Moqui-Deploy/1.0")
        .header("x-moqui-deployment", deployment_id)
        .json(&body);
    let mut traced = moqui_core::outbound::ClientCall::start("POST", url);
    for (name, value) in traced.headers() {
        call = call.header(name, value);
    }
    let shown = moqui_lib::http::redacted(url);
    let response = match call.send(sim) {
        Ok(response) => {
            traced.status(response.status());
            response
        }
        Err(err) => {
            traced.error(err.message());
            return Err(format!("the target {shown} was not reached: {}", err.message()));
        }
    };
    let answered: serde_json::Value = serde_json::from_str(response.body()).unwrap_or(serde_json::Value::Null);
    if !(200..300).contains(&response.status()) {
        return Err(format!(
            "the target {shown} answered {}: {}",
            response.status(),
            errors_of(&answered, response.body())
        ));
    }
    Ok(answered)
}

/// The errors of a REST answer, else the start of its text.
fn errors_of(answered: &serde_json::Value, body: &str) -> String {
    let text = match &answered["errors"] {
        serde_json::Value::String(errors) => errors.clone(),
        serde_json::Value::Array(errors) => errors
            .iter()
            .map(|error| error.as_str().map_or_else(|| error.to_string(), str::to_string))
            .collect::<Vec<_>>()
            .join("; "),
        _ => answered["error"]
            .as_str()
            .map_or_else(|| body.chars().take(300).collect(), str::to_string),
    };
    text.chars().take(2000).collect()
}

// ---- statuses and notices ----

/// Write the `deploy/<environment>` status of a deployment's commit, as the system. A failure is logged.
fn write_status(entity: &EntityFacade, deployment: &EntityValue, state: &str, description: &str) {
    let (Some(repository), Some(commit), Some(environment)) = (
        field(deployment, "repositoryId"),
        field(deployment, "commitId"),
        field(deployment, "environmentName"),
    ) else {
        return;
    };
    let target = field(deployment, "pipelineRunId")
        .and_then(|id| one(entity, PIPELINE_RUN, "pipelineRunId", &id).ok().flatten())
        .and_then(|run| status::run_url(&run, None));
    if let Err(err) = status::write(&repository, &commit, &context(&environment), state, description, target) {
        tracing::warn!(deployment = ?field(deployment, "deploymentId"), "the status of a deployment was not written: {err}");
    }
}

/// Tell the requester how a deployment ended (and the members of the approver group who decide it, when one was awaited
/// or decided).
fn notify_end(entity: &EntityFacade, deployment: &EntityValue) {
    let environment = field(deployment, "gitCiEnvironmentId")
        .and_then(|id| one(entity, CI_ENVIRONMENT, "gitCiEnvironmentId", &id).ok().flatten());
    let state = word_of(deployment).unwrap_or_default();
    let what = match state.as_str() {
        DEPLOYED => "was deployed",
        REFUSED => "was refused",
        CANCELLED => "was cancelled",
        _ => "failed",
    };
    let to_approvers = field(deployment, "decidedByUserId").is_some() || state == REFUSED;
    match environment {
        Some(environment) => notify(entity, deployment, &environment, what, to_approvers),
        None => notify_users(deployment, &[], what),
    }
}

fn notify(entity: &EntityFacade, deployment: &EntityValue, environment: &EntityValue, what: &str, to_approvers: bool) {
    let group = field(environment, "approverUserGroupId").filter(|_| to_approvers);
    let approvers = group.map_or_else(Vec::new, |group| {
        deciding_members(entity, deployment, &group).unwrap_or_else(|err| {
            tracing::error!(deployment = ?field(deployment, "deploymentId"), "the approvers of a deployment were not read, so none is told: {err}");
            Vec::new()
        })
    });
    notify_users(deployment, &approvers, what);
}

/// The members now of the approver group `group` who decide the deployment ([`user_decides`]), each once: who is told of
/// it can decide it.
fn deciding_members(entity: &EntityFacade, deployment: &EntityValue, group: &str) -> Result<Vec<String>, Error> {
    let members = {
        let _rows = crate::rows_guard();
        entity
            .find("moqui.security.UserGroupMember")?
            .eq("userGroupId", Value::string(group))
            .list()?
    };
    let now = moqui_core::user::now_value();
    let users: std::collections::BTreeSet<String> = members
        .iter()
        .filter(|member| moqui_core::user::membership_open(member, &now))
        .filter_map(|member| field(member, "userId"))
        .collect();
    Ok(users
        .into_iter()
        .filter(|user| user_decides(entity, deployment, user, crate::server::permitted_unrecorded))
        .collect())
}

fn notify_users(deployment: &EntityValue, approvers: &[String], what: &str) {
    let id = field(deployment, "deploymentId").unwrap_or_default();
    let repository = field(deployment, "repositoryId").unwrap_or_default();
    let environment = field(deployment, "environmentName").unwrap_or_default();
    let commit = field(deployment, "commitId").unwrap_or_default();
    let title = format!(
        "The deployment of {repository} {} to {environment} {what}",
        short(&commit)
    );
    let message = || {
        let mut message = moqui_lib::object::ValueMap::default();
        for (key, value) in [
            ("deploymentId", id.as_str()),
            ("repositoryId", repository.as_str()),
            ("environment", environment.as_str()),
            ("commitId", commit.as_str()),
        ] {
            message.insert(key.to_string(), Value::string(value));
        }
        message.insert("statusId".to_string(), opt(field(deployment, "statusId")));
        message.insert("statusCode".to_string(), opt(word_of(deployment)));
        // the lease its approval opens, for the lease dialog
        message.insert("leaseId".to_string(), opt(field(deployment, "leaseId")));
        message
    };
    let requester: Vec<String> = field(deployment, "requestedByUserId").into_iter().collect();
    for users in [requester.as_slice(), approvers] {
        if users.is_empty() {
            continue;
        }
        let mut notice = moqui_core::notify::NotificationMessage::new();
        notice
            .topic(TOPIC)
            .sub_topic(&repository)
            .title(title.clone())
            .message_map(message())
            .persist(true)
            .show_alert(true)
            .user_ids(users);
        if let Err(err) = notice.send() {
            tracing::warn!(deployment = %id, "a deployment notice was not sent: {err}");
        }
    }
}

pub(crate) fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

#[cfg(test)]
#[path = "deploy_tests.rs"]
mod tests;
