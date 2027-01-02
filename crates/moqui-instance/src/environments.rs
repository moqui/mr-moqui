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

//! An environment's own row (plans/archive/Vault-Instances.md §4.1): who approves in it, what gates it and what it may do with
//! nobody there. Once it names an approver group, only a member changes it, and a change that lets more happen with fewer
//! people ([`loosened`]) waits as an `InstanceEnvironmentChange` until another member approves it, the row as it was
//! meanwhile. A group with no other member who could approve has nobody to ask: the change is made. Either way each field's
//! change is in the audit log.
//!
//! An approver group is taken only with a member who can act for it ([`can_act`]). When none is left (they left the group,
//! or lost INSTANCE_ADMIN or their account), a member of ADMIN who holds INSTANCE_ADMIN names another group in their place,
//! and changes nothing else ([`check_changer`]): the log says it, and an `InstanceEnvironmentChange` that is done.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::extension::RustServiceFn;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::actions::{self, DONE, REFUSED, WAITING};
use crate::common::{
    authz_off, fail, field, find, now, one, out, require_instance_admin, required, rows, Out, Params, ENVIRONMENT,
    ENVIRONMENT_CHANGE, INSTANCE_ADMIN,
};
use crate::services::{check_indicator, check_vault, prepare, Given};

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, store_instance_environment)?;
    moqui_core::rust_service!(map, approve_instance_environment_change)?;
    moqui_core::rust_service!(map, cancel_instance_environment_change)?;
    Ok(())
}

const FIELDS: &[&str] = &[
    "environmentName",
    "environmentTypeEnumId",
    "vaultId",
    "approverUserGroupId",
    "recoveryUserGroupId",
    "requiredPipeline",
    "machineAccess",
    "unsealPolicyEnumId",
    "unsealMethod",
    "transportEnumId",
    "leaseLimitMinutes",
    "singlePersonDeploy",
    "automaticRecovery",
];

/// Whether the unseal policy `policy` lets an instance unseal with no approval: automatic, or none given. Any other value
/// waits for one.
pub(crate) fn unseals_alone(policy: &str) -> bool {
    matches!(policy, "" | "IupAutomatic")
}

fn check(facade: &EntityFacade, given: &Given) -> Result<(), LibError> {
    // a CI environment's machine access is named git-ci-<id> (crates/moqui-git): no InstanceEnvironment takes it
    if given.existing.is_none() && given.id.starts_with("git-ci-") {
        return Err(fail(
            "An InstanceEnvironment id does not start with git-ci-, which CI environments' machine access names",
        ));
    }
    check_vault(facade, given)?;
    if let Some(group) = given.new_value("approverUserGroupId").filter(|group| !group.is_empty()) {
        check_group(facade, &group)?;
        if !members_who(facade, &group, can_act)? {
            return Err(fail(format!(
                "Group {group} has no member with an open account who holds {INSTANCE_ADMIN}, so nobody could act in the \
                 environment or approve for it (reasonCode noApprover)"
            )));
        }
    }
    if let Some(group) = given.new_value("recoveryUserGroupId").filter(|group| !group.is_empty()) {
        check_group(facade, &group)?;
        if !members_who(facade, &group, open_account)? {
            return Err(fail(format!(
                "Group {group} has no member with an open account, so nobody could hold a recovery share (reasonCode \
                 noHolder)"
            )));
        }
    }
    for name in ["singlePersonDeploy", "machineAccess", "automaticRecovery"] {
        check_indicator(given, name)?;
    }
    if let Some(policy) = given.new_value("unsealPolicyEnumId") {
        if !matches!(policy.as_str(), "" | "IupAutomatic" | "IupApproval") {
            return Err(fail(format!(
                "{policy} is not an unseal policy: IupAutomatic, or IupApproval for a member's approval of each unseal"
            )));
        }
    }
    if let Some(method) = given.new_value("unsealMethod") {
        if !matches!(method.as_str(), "" | "transit" | "tpm" | "passphrase" | "shamir") {
            return Err(fail(format!(
                "{method} is not an unseal method: transit, tpm, passphrase or shamir"
            )));
        }
    }
    Ok(())
}

fn check_group(facade: &EntityFacade, group: &str) -> Result<(), LibError> {
    match one(facade, "moqui.security.UserGroup", "userGroupId", group)? {
        Some(_) => Ok(()),
        None => Err(fail(format!("No user group {group} (reasonCode noGroup)"))),
    }
}

/// Whether the account of `user` is open.
fn open_account(user: &str) -> Result<bool, LibError> {
    Ok(!moqui_core::user::user_account_closed(user)?)
}

/// Whether `user`, a member of an environment's approver group, could act for it: an open account that holds
/// INSTANCE_ADMIN.
fn can_act(user: &str) -> Result<bool, LibError> {
    Ok(open_account(user)? && moqui_core::user::user_has_permission(user, INSTANCE_ADMIN)?)
}

/// Whether a member of `group` now is one that `can` takes. A read that fails is an error, never a member who cannot:
/// what is asked here lets a change through where nobody is left to ask.
fn members_who(
    facade: &EntityFacade,
    group: &str,
    can: impl Fn(&str) -> Result<bool, LibError>,
) -> Result<bool, LibError> {
    let _authz = authz_off();
    let now = moqui_core::user::now_value();
    for member in rows(facade, "moqui.security.UserGroupMember", "userGroupId", group)? {
        if moqui_core::user::membership_open(&member, &now) && can(&field(&member, "userId"))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The caller may change `environment`: as [`actions::check_caller`], or, when its approver group is gone or has nobody
/// left who could act for it, as a member of ADMIN, who names another group and changes nothing else: true then
/// ([`put_right`]). The caller's INSTANCE_ADMIN is checked before.
fn check_changer(facade: &EntityFacade, environment: &EntityValue, given: &Given) -> Result<bool, LibError> {
    let refused = match actions::check_caller(environment) {
        Ok(()) => return Ok(false),
        Err(refused) => refused,
    };
    let group = field(environment, "approverUserGroupId");
    if !moqui_core::user::is_in_group("ADMIN")? || members_who(facade, &group, can_act)? {
        return Err(refused);
    }
    if given.changed.iter().any(|name| *name != "approverUserGroupId")
        || field(&given.row, "approverUserGroupId").is_empty()
    {
        return Err(fail(format!(
            "Nobody in group {group} could act in environment {} any more: a member of ADMIN names another approver group \
             for it, and changes nothing else; the new group's members do the rest (reasonCode approverGroupOnly)",
            given.id
        )));
    }
    Ok(true)
}

/// Writes the approver group a member of ADMIN names in place of one with nobody left who could act ([`check_changer`]),
/// with an `InstanceEnvironmentChange` that is done: by whom, from what to what, and why nobody of the group was asked.
fn put_right(facade: &EntityFacade, stored: &EntityValue, given: &Given) -> Result<(), LibError> {
    if given.changed.is_empty() {
        return Ok(());
    }
    let user = moqui_core::user::current_user_id()?.unwrap_or_default();
    let group = field(stored, "approverUserGroupId");
    let why = format!("nobody in group {group} could act in the environment any more: named by a member of ADMIN");
    facade.transactions_for(ENVIRONMENT_CHANGE)?.run(
        TransactionAttribute::UseOrBegin,
        None,
        || -> Result<(), LibError> {
            let mut row = change_row(facade, stored, given, &user, DONE)?;
            row.set("reasonText", Value::string(&why));
            row.set("decidedByUserId", Value::string(&user));
            row.set("decidedDate", now());
            row.create(facade)?;
            given.write(facade)
        },
    )?;
    tracing::warn!(
        "Instances: the approver group of environment {} is {} by user {user}: {why}",
        given.id,
        field(&given.row, "approverUserGroupId")
    );
    Ok(())
}

/// The fields of `new` that let more happen with fewer people than `stored`: another or no approver group, recovery
/// group, vault, required pipeline or unseal method, a longer time limit of its leases or none, and a person alone,
/// machine access, automatic recovery or an automatic unseal turned on.
fn loosened(stored: &EntityValue, new: &EntityValue) -> Vec<&'static str> {
    let changed = |name: &&'static str| field(stored, name) != field(new, name);
    let mut fields: Vec<&'static str> = [
        "approverUserGroupId",
        "recoveryUserGroupId",
        "vaultId",
        "requiredPipeline",
        "unsealMethod",
    ]
    .into_iter()
    .filter(changed)
    .collect();
    fields.extend(
        ["singlePersonDeploy", "machineAccess", "automaticRecovery"]
            .into_iter()
            .filter(changed)
            .filter(|name| field(new, name) == "Y"),
    );
    if unseals_alone(&field(new, "unsealPolicyEnumId")) && !unseals_alone(&field(stored, "unsealPolicyEnumId")) {
        fields.push("unsealPolicyEnumId");
    }
    if let Some(had) = crate::plan::lease_limit(stored) {
        if crate::plan::lease_limit(new).is_none_or(|limit| limit > had) {
            fields.push("leaseLimitMinutes");
        }
    }
    fields
}

/// The caller's user, when another member of the environment's approver group could approve what they change; none when
/// the environment names no group, nobody else could, or the framework itself calls.
fn asks_another(facade: &EntityFacade, environment: &EntityValue) -> Result<Option<String>, LibError> {
    let group = field(environment, "approverUserGroupId");
    if group.is_empty() || ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
        return Ok(None);
    }
    let caller = moqui_core::user::current_user_id()?.unwrap_or_default();
    Ok(members_who(facade, &group, |user| Ok(user != caller && can_act(user)?))?.then_some(caller))
}

/// `store#InstanceEnvironment`: by [`check_changer`].
pub(crate) fn store_instance_environment(params: &Params, facade: &EntityFacade) -> Out {
    let given = prepare(facade, params, ENVIRONMENT, "environmentId", FIELDS)?;
    if let Some(stored) = &given.existing {
        if check_changer(facade, stored, &given)? {
            let _authz = authz_off();
            check(facade, &given)?;
            put_right(facade, stored, &given)?;
            return Ok(out([("environmentId", Value::string(&given.id))]));
        }
        let loosened = loosened(stored, &given.row);
        if !loosened.is_empty() {
            if let Some(user) = asks_another(facade, stored)? {
                let _authz = authz_off();
                check(facade, &given)?;
                let change_id = ask(facade, stored, &given, &user)?;
                let group = field(stored, "approverUserGroupId");
                ExecutionContext::with_current(|ec| {
                    ec.message().add_message(format!(
                        "The change of {} waits for another member of group {group} to approve it, below; nothing is \
                         changed until then",
                        loosened.join(", ")
                    ));
                });
                return Ok(out([
                    ("environmentId", Value::string(&given.id)),
                    ("environmentChangeId", Value::string(change_id)),
                ]));
            }
        }
    }
    let _authz = authz_off();
    check(facade, &given)?;
    given.write(facade)?;
    Ok(out([("environmentId", Value::string(&given.id))]))
}

/// The row, not written yet, of the change of `given` that `user` asks for.
fn change_row(
    facade: &EntityFacade,
    stored: &EntityValue,
    given: &Given,
    user: &str,
    status: &str,
) -> Result<EntityValue, LibError> {
    let fields: BTreeMap<&str, Json> = given
        .changed
        .iter()
        .map(|name| {
            (
                *name,
                json!({ "from": field(stored, name), "to": field(&given.row, name) }),
            )
        })
        .collect();
    let mut row = facade.make_value(ENVIRONMENT_CHANGE)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("environmentId", Value::string(&given.id));
    row.set("changeText", Value::string(json!(fields).to_string()));
    row.set("statusId", Value::string(status));
    row.set("requestedByUserId", Value::string(user));
    row.set("requestedDate", now());
    Ok(row)
}

/// Keeps the change of `given` until another member approves it, in place of one that waits already; its id.
fn ask(facade: &EntityFacade, stored: &EntityValue, given: &Given, user: &str) -> Result<String, LibError> {
    let waiting = find(facade, ENVIRONMENT_CHANGE)?
        .eq("environmentId", Value::string(&given.id))
        .eq("statusId", Value::string(WAITING))
        .list()?
        .into_values();
    for mut older in waiting {
        older.set("statusId", Value::string(REFUSED));
        older.set("decidedByUserId", Value::string(user));
        older.set("decidedDate", now());
        older.update(facade)?;
    }
    let row = change_row(facade, stored, given, user, WAITING)?;
    let id = field(&row, "environmentChangeId");
    row.create(facade)?;
    Ok(id)
}

/// The change `id`, its environment, and the caller's user: INSTANCE_ADMIN and a member of the environment's group.
fn waiting_change(facade: &EntityFacade, id: &str) -> Result<(EntityValue, EntityValue, String), LibError> {
    require_instance_admin()?;
    let change = one(facade, ENVIRONMENT_CHANGE, "environmentChangeId", id)?
        .ok_or_else(|| fail(format!("No InstanceEnvironmentChange {id}")))?;
    let environment_id = field(&change, "environmentId");
    let environment = one(facade, ENVIRONMENT, "environmentId", &environment_id)?
        .ok_or_else(|| fail(format!("No InstanceEnvironment {environment_id}")))?;
    actions::check_caller(&environment)?;
    let user = moqui_core::user::current_user_id()?
        .filter(|user| !user.is_empty())
        .ok_or_else(|| fail("A change of an environment is decided by a signed-in member of its group"))?;
    Ok((change, environment, user))
}

/// Runs `body` on the change `id` as it is under its lock, refused when it does not wait any more, and writes it as
/// `status` by `user`.
fn decide(
    facade: &EntityFacade,
    id: &str,
    user: &str,
    status: &str,
    body: impl FnOnce(&EntityValue) -> Result<(), LibError>,
) -> Result<(), LibError> {
    facade.transactions_for(ENVIRONMENT_CHANGE)?.run(
        TransactionAttribute::UseOrBegin,
        None,
        || -> Result<(), LibError> {
            let mut change = find(facade, ENVIRONMENT_CHANGE)?
                .eq("environmentChangeId", Value::string(id))
                .for_update(true)
                .one()?
                .filter(|change| field(change, "statusId") == WAITING)
                .ok_or_else(|| {
                    fail(format!(
                        "InstanceEnvironmentChange {id} does not wait for a decision any more"
                    ))
                })?;
            body(&change)?;
            change.set("statusId", Value::string(status));
            change.set("decidedByUserId", Value::string(user));
            change.set("decidedDate", now());
            change.update(facade)?;
            Ok(())
        },
    )
}

/// `approve#InstanceEnvironmentChange`: another member of the environment's group than who asked; refused when the
/// environment is no longer as it was then.
pub(crate) fn approve_instance_environment_change(params: &Params, facade: &EntityFacade) -> Out {
    let id = required(params, "environmentChangeId")?;
    let (change, environment, user) = waiting_change(facade, &id)?;
    if user == field(&change, "requestedByUserId") {
        return Err(fail(
            "A change of an environment is approved by another member of the group than who asked for it (reasonCode \
             selfApproval)",
        ));
    }
    let _authz = authz_off();
    let environment_id = field(&environment, "environmentId");
    decide(facade, &id, &user, DONE, |change| {
        let fields: BTreeMap<String, Json> =
            serde_json::from_str(&field(change, "changeText")).map_err(|err| fail(err.to_string()))?;
        // the change's row, then its environment's
        let stored = find(facade, ENVIRONMENT)?
            .eq("environmentId", Value::string(&environment_id))
            .for_update(true)
            .one()?
            .ok_or_else(|| fail(format!("No InstanceEnvironment {environment_id}")))?;
        let mut asked = Params::new();
        asked.insert("environmentId".to_string(), Value::string(&environment_id));
        for (name, change) in &fields {
            if field(&stored, name) != change["from"].as_str().unwrap_or_default() {
                return Err(fail(format!(
                    "InstanceEnvironment {environment_id}'s {name} was changed since this change was asked for: cancel it \
                     and ask again"
                )));
            }
            asked.insert(name.clone(), Value::string(change["to"].as_str().unwrap_or_default()));
        }
        let given = prepare(facade, &asked, ENVIRONMENT, "environmentId", FIELDS)?;
        check(facade, &given)?;
        given.write(facade)
    })?;
    Ok(out([("environmentId", Value::string(environment_id))]))
}

/// `cancel#InstanceEnvironmentChange`: any member of the environment's group, who asked for it too.
pub(crate) fn cancel_instance_environment_change(params: &Params, facade: &EntityFacade) -> Out {
    let id = required(params, "environmentChangeId")?;
    let (_, environment, user) = waiting_change(facade, &id)?;
    let _authz = authz_off();
    decide(facade, &id, &user, REFUSED, |_| Ok(()))?;
    Ok(out([(
        "environmentId",
        Value::string(field(&environment, "environmentId")),
    )]))
}
