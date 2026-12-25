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

//! Instance actions (plans/archive/Vault-Instances.md §4.1, §4.3 step 3): each change to an instance is an `InstanceAction`
//! row with its state, the lease it ran under (or the environment's machine access), who did it, the versions before
//! and after and a report that names what was made, never a value.
//!
//! What lets an action open its items ([`open_authority`]): nothing when it needs none; the environment's machine
//! access, a lease approved by "machine" for the environment the instance's own row names (never one a request
//! names); or a lease handed to it, which this cluster member holds, whose signed statement names this action on this
//! instance and the environment's vault, and which is open. An action that needs items and has none of these is
//! refused, and the refusal is an action row too.
//!
//! From a screen ([`request`]): an action that can run now runs; one that needs a lease asks for it, records the action
//! as waiting with the lease (the page links to the lease dialog), and a thread on this member runs the action once
//! an approver opens the lease, or marks it failed when the lease is not approved in its time limit.

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::framework_thread;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_vault_server::lease::{Ask, LeaseRegistry};
use moqui_vault_server::machine;

use crate::common::{fail, field, find, now, one, ACTION};
use crate::plan::{environment_of, instance, lease_limit};

pub const WAITING: &str = "IasWaiting";
pub const RUNNING: &str = "IasRunning";
pub const DONE: &str = "IasDone";
pub const FAILED: &str = "IasFailed";
pub const REFUSED: &str = "IasRefused";

/// The actions an operator asks for, by their enumeration id and the verb a lease's operation names.
pub const ACTIONS: &[(&str, &str)] = &[
    ("IatProvision", "provision"),
    ("IatStart", "start"),
    ("IatStop", "stop"),
    ("IatRestart", "restart"),
    ("IatRemove", "remove"),
    // back to the versions the instance's last deploy recorded before it (M3, crate::deploy); Monitor's instance
    // recovery adapter asks for it too (M4)
    ("IatRollback", "rollback"),
    // a removed instance's, which its removal asks for itself (crate::removal)
    ("IatLockDatabase", crate::removal::LOCK),
];

/// The actions a deploy records (plans/archive/Vault-Instances.md §4.6), which are not asked for by request#InstanceAction.
pub const DEPLOY_ACTIONS: &[(&str, &str)] = &[("IatDeploy", "deploy"), ("IatBackup", "backup")];

/// The action a rotation records on each instance whose credential it rotates (M5, [`crate::rotate`]), which is asked
/// for by request#InstanceRotation.
pub const ROTATE_ACTIONS: &[(&str, &str)] = &[("IatRotate", "rotate")];

/// The verb of an action's enumeration id.
pub fn verb(action_enum: &str) -> Result<&'static str, LibError> {
    ACTIONS
        .iter()
        .find(|(id, _)| *id == action_enum)
        .map(|(_, verb)| *verb)
        .ok_or_else(|| {
            fail(format!(
                "{action_enum} is not an instance action: provision, start, stop, restart, remove, rollback or lock-database"
            ))
        })
}

fn action_enum(verb: &str) -> &'static str {
    ACTIONS
        .iter()
        .chain(DEPLOY_ACTIONS)
        .chain(ROTATE_ACTIONS)
        .find(|(_, name)| *name == verb)
        .map_or("IatProvision", |(id, _)| *id)
}

/// Writes an action row; its id.
pub fn record(
    facade: &EntityFacade,
    instance_id: &str,
    verb: &str,
    status: &str,
    lease_id: Option<&str>,
    machine: bool,
    report: &str,
) -> Result<String, LibError> {
    let mut row = facade.make_value(ACTION)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("appInstanceId", Value::string(instance_id));
    row.set("actionEnumId", Value::string(action_enum(verb)));
    row.set("statusId", Value::string(status));
    if let Some(lease_id) = lease_id {
        row.set("leaseId", Value::string(lease_id));
    }
    row.set("machineAccess", Value::string(if machine { "Y" } else { "N" }));
    if let Ok(Some(user)) = moqui_core::user::current_user_id() {
        row.set("userId", Value::string(user));
    }
    if let Ok(Some(instance)) = one(facade, crate::common::INSTANCE_DETAIL, "appInstanceId", instance_id) {
        row.set("versionBefore", Value::string(field(&instance, "imageHash")));
    }
    if !report.is_empty() {
        row.set("report", Value::string(report));
    }
    row.set("startDate", now());
    if status != WAITING && status != RUNNING {
        row.set("endDate", now());
    }
    let id = field(&row, "instanceActionId");
    row.create(facade)?;
    if machine {
        crate::monitor::note_machine_access(facade, instance_id, verb);
    }
    // one recorded as failed straight away is a failed deploy too
    crate::monitor::note_action_end(facade, &row, status);
    Ok(id)
}

/// Takes the action `action_id` out of waiting for `body`, which sets what it becomes: the row is read and written under
/// its lock in a transaction of its own, so of two that approve, run or cancel it at once one has it. False when it does
/// not wait any more; `body`'s refusal leaves it waiting.
pub(crate) fn take_waiting(
    facade: &EntityFacade,
    action_id: &str,
    body: impl FnOnce(&mut EntityValue) -> Result<(), LibError>,
) -> Result<bool, LibError> {
    facade
        .transactions_for(ACTION)?
        .run(TransactionAttribute::ForceNew, None, || -> Result<bool, LibError> {
            let row = find(facade, ACTION)?
                .eq("instanceActionId", Value::string(action_id))
                .for_update(true)
                .one()?;
            let Some(mut row) = row.filter(|row| field(row, "statusId") == WAITING) else {
                return Ok(false);
            };
            body(&mut row)?;
            row.update(facade)?;
            Ok(true)
        })
}

/// [`take_waiting`] for one that runs it now.
pub(crate) fn start_waiting(facade: &EntityFacade, action_id: &str, report: &str) -> Result<bool, LibError> {
    take_waiting(facade, action_id, |row| {
        row.set("statusId", Value::string(RUNNING));
        row.set("report", Value::string(report));
        Ok(())
    })
}

/// Ends the action `action_id` as failed with `why`, in the step that takes it out of waiting ([`take_waiting`]): it is
/// never seen running, and one that runs or ended is left as it is. True when it was waiting.
fn fail_waiting(facade: &EntityFacade, action_id: &str, why: &str) -> Result<bool, LibError> {
    let mut ended = None;
    take_waiting(facade, action_id, |row| {
        set_end(facade, row, FAILED, why);
        ended = Some(row.clone());
        Ok(())
    })?;
    if let Some(row) = &ended {
        crate::monitor::note_action_end(facade, row, FAILED);
    }
    Ok(ended.is_some())
}

/// Marks as failed each action that waits for a lease which ended, or whose time passed, a while ago: the thread that
/// waited for it is gone (its server was stopped or started again), so nothing runs it. How many.
pub(crate) fn end_abandoned(facade: &EntityFacade) -> Result<usize, LibError> {
    /// A waiting thread ends its action itself at the lease's time limit: longer after it, none does.
    const GONE_MILLIS: i64 = 5 * 60_000;
    let past = moqui_core::user::now_millis() - GONE_MILLIS;
    let mut ended = 0;
    let waiting = find(facade, ACTION)?
        .eq("statusId", Value::string(WAITING))
        .list()?
        .into_values();
    for action in waiting {
        let (action_id, lease_id) = (field(&action, "instanceActionId"), field(&action, "leaseId"));
        if lease_id.is_empty() {
            continue;
        }
        let done = (|| -> Result<bool, LibError> {
            let over = one(facade, "moqui.security.vault.VaultLease", "leaseId", &lease_id)?.is_none_or(|lease| {
                let ended_at = lease.get("endedDate").and_then(moqui_core::user::value_millis);
                let limit = field(&lease, "expireMillis").parse::<i64>().unwrap_or(0);
                ended_at.unwrap_or(limit) < past
            });
            if !over {
                return Ok(false);
            }
            fail_waiting(
                facade,
                &action_id,
                &format!(
                    "nothing was done: lease {lease_id} is over, and the server that waited for it was stopped or started \
                     again. Ask for the action again"
                ),
            )
        })();
        match done {
            Ok(true) => {
                ended += 1;
                tracing::error!(
                    "Instances: action {action_id} on AppInstance {} waited for lease {lease_id}, which is over, and nothing \
                     runs it any more: it is marked failed; ask for it again",
                    field(&action, "appInstanceId")
                );
            }
            Ok(false) => {}
            Err(err) => tracing::error!("Instances: the waiting action {action_id} was not looked at: {err}"),
        }
    }
    Ok(ended)
}

/// Ends an action that waits for its lease (Monitor cancelled or timed out its recovery action): marked failed with
/// `why`, and its lease ended, so its waiting thread runs nothing. True when it was waiting; an action that runs or
/// ended is left as it is.
pub fn cancel_waiting(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    action_id: &str,
    why: &str,
) -> Result<bool, LibError> {
    let Some(row) = one(facade, ACTION, "instanceActionId", action_id)? else {
        return Err(fail(format!("No InstanceAction {action_id}")));
    };
    if !fail_waiting(facade, action_id, why)? {
        return Ok(false);
    }
    let lease_id = field(&row, "leaseId");
    if !lease_id.is_empty() {
        if let Err(err) = registry.end(facade, &lease_id) {
            registry.forget(&lease_id);
            tracing::error!("Instances: the lease {lease_id} of the cancelled action {action_id} was not ended: {err}");
        }
    }
    Ok(true)
}

/// The caller's check of an action on `instance_id`, run under the caller's own authorization before a service turns it
/// off (with it off every caller would pass): INSTANCE_ADMIN, and the environment's approver group when it names one.
pub fn check_instance_caller(facade: &EntityFacade, instance_id: &str) -> Result<(), LibError> {
    crate::common::require_instance_admin()?;
    let row = instance(facade, instance_id)?;
    check_caller(&environment_of(facade, &row)?)
}

/// Whether `user_id`, another user than the caller (the one who approved a Monitor recovery decision), may take actions
/// in `environment`: INSTANCE_ADMIN, and a member of its approver group when it names one.
pub fn check_user(environment: &EntityValue, user_id: &str) -> Result<(), LibError> {
    if !moqui_core::user::user_has_permission(user_id, crate::common::INSTANCE_ADMIN).unwrap_or(false) {
        return Err(fail(format!(
            "{user_id} does not hold {}, which an action on a managed instance needs (reasonCode notInstanceAdmin)",
            crate::common::INSTANCE_ADMIN
        )));
    }
    let group = field(environment, "approverUserGroupId");
    if group.is_empty()
        || moqui_core::user::user_group_ids(Some(user_id))
            .map(|groups| groups.contains(&group))
            .unwrap_or(false)
    {
        return Ok(());
    }
    Err(fail(format!(
        "Actions in environment {} are taken by members of group {group}, and {user_id} is not one (reasonCode \
         notEnvironmentMember)",
        field(environment, "environmentId")
    )))
}

/// Sets an action's state on its row, with its report, the instance's version after it and, when it ended, when.
fn set_end(facade: &EntityFacade, row: &mut EntityValue, status: &str, report: &str) {
    row.set("statusId", Value::string(status));
    if !report.is_empty() {
        row.set("report", Value::string(report));
    }
    let instance_id = field(row, "appInstanceId");
    if let Ok(Some(instance)) = one(facade, crate::common::INSTANCE_DETAIL, "appInstanceId", &instance_id) {
        row.set("versionAfter", Value::string(field(&instance, "imageHash")));
    }
    if status != WAITING && status != RUNNING {
        row.set("endDate", now());
    }
}

/// Changes an action's state, with its report and the instance's version after it.
pub fn finish(facade: &EntityFacade, action_id: &str, status: &str, report: &str) -> Result<(), LibError> {
    let Some(mut row) = one(facade, ACTION, "instanceActionId", action_id)? else {
        return Err(fail(format!("No InstanceAction {action_id}")));
    };
    set_end(facade, &mut row, status, report);
    row.update(facade)?;
    crate::monitor::note_action_end(facade, &row, status);
    Ok(())
}

/// What lets an action open its items.
#[derive(Debug, Clone, Default)]
pub struct Opened {
    /// The lease it runs under, none when it needs no item.
    pub lease_id: Option<String>,
    /// The lease was opened from the environment's machine access.
    pub machine: bool,
    /// The lease is this action's while it runs: a second action handed the same lease is refused.
    _claim: Option<Arc<Claim>>,
}

/// The leases an action runs under now, on this cluster member.
static CLAIMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A lease claimed by one action; dropped, it is free again.
#[derive(Debug)]
struct Claim(String);

impl Drop for Claim {
    fn drop(&mut self) {
        moqui_lib::sync::lock(&CLAIMED).retain(|claimed| *claimed != self.0);
    }
}

/// Claims a lease for one action: two actions do not run under one lease at once.
fn claim(lease_id: &str) -> Result<Arc<Claim>, LibError> {
    let mut claimed = moqui_lib::sync::lock(&CLAIMED);
    if claimed.iter().any(|known| known == lease_id) {
        return Err(fail(format!(
            "The lease {lease_id} is in use by another action: one action runs under a lease (reasonCode leaseBusy)"
        )));
    }
    claimed.push(lease_id.to_string());
    Ok(Arc::new(Claim(lease_id.to_string())))
}

/// An environment that names an approver group takes its actions only from that group's members, besides
/// INSTANCE_ADMIN (§3.8: its items serve its own operations); a caller with authorization disabled (a job, the waiting
/// action of a member who asked) passes.
pub fn check_caller(environment: &EntityValue) -> Result<(), LibError> {
    let group = field(environment, "approverUserGroupId");
    if group.is_empty() {
        return Ok(());
    }
    let disabled =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::authz_disabled)
            .unwrap_or(false);
    if disabled || moqui_core::user::is_in_group(&group).unwrap_or(false) {
        return Ok(());
    }
    Err(fail(format!(
        "Actions in environment {} are taken by members of group {group} (reasonCode notEnvironmentMember)",
        field(environment, "environmentId")
    )))
}

/// What an action needs to open `bindings` of `vault_id` for `operation` (see the module doc). A refusal names what
/// to do, never a value. The `places` of the logins that go into a container ([`crate::plan::places`]) are kept with the
/// environment's machine access once a lease opened them; under machine access a login goes to a kept place, or to its
/// first.
#[allow(clippy::too_many_arguments)]
pub fn open_authority(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    environment_id: &str,
    vault_id: &str,
    machine_access: bool,
    bindings: &[String],
    places: &[(String, String)],
    operation: &str,
    lease_id: Option<&str>,
) -> Result<Opened, LibError> {
    if bindings.is_empty() {
        return Ok(Opened::default());
    }
    if let Some(lease_id) = lease_id.filter(|id| !id.is_empty()) {
        let Some((named, vault)) = registry.statement_of(lease_id) else {
            return Err(fail(format!(
                "The lease {lease_id} is not held by this server, or it ended: ask again (reasonCode leaseEnded)"
            )));
        };
        if named != operation || vault != vault_id {
            return Err(fail(format!(
                "The lease {lease_id} is for {named:?} in vault {vault}, not {operation:?} in vault {vault_id}"
            )));
        }
        let claimed = claim(lease_id)?;
        registry.wait_open(facade, lease_id, Duration::ZERO).map_err(|_| {
            fail(format!(
                "The lease {lease_id} is waiting for approval: an approver opens it in the lease dialog"
            ))
        })?;
        machine::note_places(facade, environment_id, vault_id, places)?;
        return Ok(Opened {
            lease_id: Some(lease_id.to_string()),
            machine: false,
            _claim: Some(claimed),
        });
    }
    if machine_access {
        if let Some(changed) = machine::changed_place(facade, environment_id, vault_id, places)? {
            return Err(fail(format!(
                "{changed}: under machine access an item goes only where it went before. Ask for a lease of the \
                 action and approve it (reasonCode leaseRequired)"
            )));
        }
        machine::note_places(facade, environment_id, vault_id, places)?;
        let lease = machine::machine_lease(registry, facade, environment_id, vault_id, bindings, operation)?;
        let claimed = claim(&lease.lease_id)?;
        return Ok(Opened {
            lease_id: Some(lease.lease_id),
            machine: true,
            _claim: Some(claimed),
        });
    }
    Err(fail(format!(
        "{operation} opens vault items ({}) and runs only under a lease of them that an approver opened, or under its \
         environment's machine access: ask for the lease (request#InstanceAction) and approve it (reasonCode leaseRequired)",
        bindings.join(", ")
    )))
}

/// Ends the lease an action ran under, at the action's end (§3.7, step 4).
pub fn end_lease(facade: &EntityFacade, registry: &LeaseRegistry, opened: &Opened) {
    if let Some(lease_id) = &opened.lease_id {
        if let Err(err) = registry.end(facade, lease_id) {
            registry.forget(lease_id);
            tracing::error!("Instances: the lease {lease_id} was not marked ended: {err}");
        }
    }
}

/// The vault items an action needs, by binding, and the operation its lease names (with where each item goes): a
/// provision's plan, else the host's client key.
pub fn needs(facade: &EntityFacade, instance_id: &str, verb: &str) -> Result<(Vec<String>, String), LibError> {
    needs_as(
        facade,
        instance_id,
        verb,
        verb == "provision" && crate::provision::may_pair(),
    )
    .map(|(bindings, operation, _)| (bindings, operation))
}

/// [`needs`], and whether the action runs under the environment's machine access.
fn needs_as(
    facade: &EntityFacade,
    instance_id: &str,
    verb: &str,
    may_pair: bool,
) -> Result<(Vec<String>, String, bool), LibError> {
    if verb == "provision" {
        let plan = crate::plan::build(facade, instance_id)?;
        crate::provision::check_helpers(&plan, may_pair)?;
        return Ok((plan.lease_bindings, plan.operation, plan.machine_access));
    }
    if verb == "rollback" {
        let plan = crate::deploy::plan(
            facade,
            &crate::deploy::ServiceLink,
            &crate::deploy::rollback_request(facade, instance_id)?,
        )?;
        return Ok((plan.bindings, plan.operation, plan.machine_access));
    }
    if verb == crate::removal::LOCK {
        return crate::removal::needs(facade, instance_id);
    }
    let (bindings, operation) = crate::lifecycle::needs(facade, instance_id, verb)?;
    let environment = environment_of(facade, &instance(facade, instance_id)?)?;
    Ok((bindings, operation, field(&environment, "machineAccess") == "Y"))
}

/// Runs an action now: a provision, or start, stop, restart or remove through the host type's services.
pub fn run(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    instance_id: &str,
    verb: &str,
    lease_id: Option<&str>,
    remove_volumes: bool,
) -> Result<crate::provision::Outcome, LibError> {
    check_instance_caller(facade, instance_id)?;
    let may_pair = verb == "provision" && crate::provision::may_pair();
    let _authz = crate::common::authz_off();
    run_as(facade, registry, instance_id, verb, lease_id, remove_volumes, may_pair)
}

fn run_as(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    instance_id: &str,
    verb: &str,
    lease_id: Option<&str>,
    remove_volumes: bool,
    may_pair: bool,
) -> Result<crate::provision::Outcome, LibError> {
    match verb {
        "provision" => crate::provision::provision_as(facade, registry, instance_id, lease_id, may_pair),
        "rollback" => crate::deploy::rollback_last(facade, registry, instance_id, lease_id),
        crate::removal::LOCK => crate::removal::lock(facade, registry, instance_id, lease_id),
        _ => crate::lifecycle::act(facade, registry, instance_id, verb, lease_id, remove_volumes),
    }
}

/// What [`request`] did.
#[derive(Debug, Clone, Default)]
pub struct Requested {
    pub action_id: String,
    pub status: String,
    /// The lease to approve, when the action waits for one.
    pub lease_id: Option<String>,
}

/// `request#InstanceAction`: a rollback as a deploy by hand is asked for ([`crate::deploy::request`]); any other action runs now when it needs no item or the environment has machine access; else asks
/// for its lease, records the action as waiting, and runs it on this member once the lease opens.
pub fn request(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    registry: &Arc<LeaseRegistry>,
    instance_id: &str,
    verb: &str,
    remove_volumes: bool,
) -> Result<Requested, LibError> {
    crate::common::require_instance_admin()?;
    let row = instance(facade, instance_id)?;
    let environment = environment_of(facade, &row)?;
    check_caller(&environment)?;
    // Preserve the requesting operator's permission across the lease wait. The worker runs
    // with authorization disabled and cannot infer this from its own execution context.
    let may_pair = verb == "provision" && crate::provision::may_pair();
    let _authz = crate::common::authz_off();
    if verb == "rollback" {
        // a rollback is a deploy, and waits for another member as one asked for from the deploy's own page does
        let rollback = crate::deploy::rollback_request(facade, instance_id)?;
        let stored = rollback.stored_rollback();
        let link = Arc::new(crate::deploy::ServiceLink);
        return crate::deploy::request(factory, facade, registry, link, rollback, &stored);
    }
    request_as(factory, facade, registry, instance_id, verb, remove_volumes, may_pair)
}

/// [`request`] once its caller was checked, with authorization off, and no other member asked: a screen's action other
/// than a rollback; Monitor's recovery step, a rollback too, which its decision approved or its environment lets run with
/// nobody there; and what a removal asks for after it.
pub(crate) fn request_as(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    registry: &Arc<LeaseRegistry>,
    instance_id: &str,
    verb: &str,
    remove_volumes: bool,
    may_pair: bool,
) -> Result<Requested, LibError> {
    let environment = environment_of(facade, &instance(facade, instance_id)?)?;
    let (bindings, operation, machine_access) = needs_as(facade, instance_id, verb, may_pair)?;
    if bindings.is_empty() || machine_access {
        let outcome = run_as(facade, registry, instance_id, verb, None, remove_volumes, may_pair)?;
        return Ok(Requested {
            action_id: outcome.action_id,
            status: DONE.to_string(),
            lease_id: None,
        });
    }
    let vault_id = field(&environment, "vaultId");
    let lease = registry.ask(
        facade,
        &Ask {
            vault_id: &vault_id,
            bindings: &bindings,
            operation: &operation,
            limit: lease_limit(&environment),
            environment_id: None,
        },
    )?;
    let lease_id = lease.lease_id.clone();
    let action_id = record(
        facade,
        instance_id,
        verb,
        WAITING,
        Some(&lease_id),
        false,
        &format!("waiting for an approver to open lease {lease_id}"),
    )?;
    let limit = Duration::from_millis(u64::try_from(lease.expires_at - moqui_core::user::now_millis()).unwrap_or(0));
    let instance = instance_id.to_string();
    let verb_owned = verb.to_string();
    wait_then_run(
        factory,
        registry,
        &action_id,
        &lease_id,
        limit,
        &format!("instance-{verb}-{instance_id}"),
        move |facade, registry, lease_id| {
            run_as(
                facade,
                registry,
                &instance,
                &verb_owned,
                Some(lease_id),
                remove_volumes,
                may_pair,
            )
            .map(|outcome| format!("ran as action {}", outcome.action_id))
        },
    )?;
    Ok(Requested {
        action_id,
        status: WAITING.to_string(),
        lease_id: Some(lease_id),
    })
}

/// Signs in the thread's context as the user `user_id`, by the username their account has, for an action that runs on
/// a thread of its own (`what` names it in the warning when that cannot be done: it then runs as no user).
pub(crate) fn sign_in_as(facade: &EntityFacade, user_id: &str, what: &str) {
    let username = one(facade, "moqui.security.UserAccount", "userId", user_id)
        .ok()
        .flatten()
        .map(|account| field(&account, "username"))
        .filter(|name| !name.is_empty());
    let signed_in = match &username {
        Some(username) => moqui_core::user::internal_login_user(username).map_err(|err| err.to_string()),
        None => Err(format!("no account of user {user_id}")),
    };
    if let Err(err) = signed_in {
        tracing::warn!("Instances: {what} runs with no user: {err}");
    }
}

/// Starts `start` (a thread that waits on the action and lease rows the caller wrote) once the caller's transaction
/// commits, so it reads them; a rollback writes none and starts nothing. With no transaction, now. When the thread
/// cannot be started the waiting action `action_id` is marked failed: then, or at the commit (logged).
pub(crate) fn start_after_commit(
    facade: &EntityFacade,
    action_id: &str,
    start: impl FnOnce() -> std::io::Result<()> + Send + 'static,
) -> Result<(), LibError> {
    const FAILED_START: &str = "the action could not wait for its lease";
    let in_transaction = facade.transactions_for(ACTION).ok().filter(|tx| tx.in_transaction());
    match in_transaction {
        Some(tx) => {
            let (facade, action_id) = (facade.clone(), action_id.to_string());
            tx.on_commit(move || {
                if let Err(err) = start() {
                    tracing::error!("Instances: the action {action_id} could not wait for its lease: {err}");
                    if let Err(err) = finish(&facade, &action_id, FAILED, FAILED_START) {
                        tracing::error!("Instances: the waiting action {action_id} was not updated: {err}");
                    }
                }
            })?;
            Ok(())
        }
        None => start().or_else(|err| {
            finish(facade, action_id, FAILED, FAILED_START)?;
            Err(fail(format!("The action could not wait for its lease: {err}")))
        }),
    }
}

/// The thread on this member that waits for `lease_id` to open (at most `limit`) and then runs `body` under it, as the
/// user who asked, for the waiting action `action_id`: marked running, then done with `body`'s line or failed with its
/// error. An action cancelled while it waited ([`cancel_waiting`]) runs nothing; its lease is ended. A request#
/// service's waiting action (an instance action, a deploy, a rotation) is run by this.
pub fn wait_then_run(
    factory: &Arc<ExecutionContextFactory>,
    registry: &Arc<LeaseRegistry>,
    action_id: &str,
    lease_id: &str,
    limit: Duration,
    thread_name: &str,
    body: impl FnOnce(&EntityFacade, &LeaseRegistry, &str) -> Result<String, LibError> + Send + 'static,
) -> Result<(), LibError> {
    let here = factory.entity().ok_or_else(|| fail("No entity facade is installed"))?;
    let (factory, registry) = (Arc::clone(factory), Arc::clone(registry));
    let waiting_action = action_id.to_string();
    let thread_lease = lease_id.to_string();
    // the user who asked, so the action and its lease's use are theirs on the thread too
    let user = moqui_core::user::current_user_id().ok().flatten();
    let name: String = thread_name.chars().take(60).collect();
    let start = move || {
        std::thread::Builder::new().name(name).spawn(framework_thread(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            let Some(facade) = factory.entity() else {
                return;
            };
            let _authz = crate::common::authz_off();
            if let Some(user) = &user {
                sign_in_as(&facade, user, &format!("the waiting action {waiting_action}"));
            }
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let opened = registry.wait_open(&facade, &thread_lease, limit);
                if opened.is_err() {
                    registry.forget(&thread_lease);
                }
                // running: a cancel from here on leaves it to end as it does; one before it ended the action, which runs
                // nothing
                let started = start_waiting(&facade, &waiting_action, "its lease is open: running");
                if !matches!(started, Ok(true)) && opened.is_ok() {
                    // nothing runs under it: one cancelled, or whose row was not written
                    end_lease(
                        &facade,
                        &registry,
                        &Opened {
                            lease_id: Some(thread_lease.clone()),
                            ..Opened::default()
                        },
                    );
                }
                if !started? {
                    return Ok(None);
                }
                opened?;
                body(&facade, &registry, &thread_lease).map(Some)
            }));
            let (status, report) = match ran {
                Ok(Ok(Some(line))) => (DONE, line),
                // cancelled while it waited: its row says so already
                Ok(Ok(None)) => return,
                Ok(Err(err)) => (FAILED, err.message().to_string()),
                Err(_) => (FAILED, "the action failed".to_string()),
            };
            if let Err(err) = finish(&facade, &waiting_action, status, &report) {
                tracing::error!("Instances: the waiting action {waiting_action} was not updated: {err}");
            }
        }))?;
        Ok(())
    };
    start_after_commit(&here, action_id, start)
}
