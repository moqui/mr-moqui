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

//! The first login has no existing administrator to grant its memberships. Only the account created
//! under the initial setup lock may receive them, through the two fixed writes below.

use std::cell::Cell;
use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::call::{sync_checked, CallOptions};
use super::eca::to_lib;
use super::util::{now_stamp, text_of};
use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, FieldMap};

pub(super) fn register(map: &mut BTreeMap<&'static str, super::rust_services::RustServiceFn>) -> Result<(), String> {
    rust_service!(map, create_first_admin)
}

fn check_needed() -> Result<(), Error> {
    let state = sync_checked(
        "org.moqui.impl.UserServices.get#InitialAdminNeeded",
        &BTreeMap::new(),
        &CallOptions::default(),
    )
    .map_err(to_lib)?;
    if state.get("disabled") == Some(&Value::Bool(true)) {
        return Err(Error::new("Creating the initial admin account is off: set moqui_conf__user_facade__login__initial_admin_enabled=true (in .env) and restart"));
    }
    if state.get("needed") != Some(&Value::Bool(true)) {
        return Err(Error::new(
            "Can only create initial admin account if there are no UserAccount records",
        ));
    }
    Ok(())
}

fn create_first_admin(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, Error> {
    check_needed()?;
    if !crate::user::initial_admin_allowed(&text_of(parameters.get("setupSecret"))) {
        tracing::warn!("Initial admin account refused: not from this machine and no valid setup secret");
        return Err(Error::new(
            "The setup secret is not valid: it is in the server's startup log",
        ));
    }

    // Serialize contenders on the seed row, then check again inside the account creation transaction.
    let lock = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string("_NA_"))
        .disable_authz()
        .use_cache(false)
        .for_update(true)
        .one()?;
    if lock.is_none() {
        return Err(Error::new("The initial administrator requires the seed user account"));
    }
    check_needed()?;
    let input = [
        "username",
        "newPassword",
        "newPasswordVerify",
        "userFullName",
        "emailAddress",
    ]
    .into_iter()
    .filter_map(|key| parameters.get(key).map(|value| (key.to_string(), value.clone())))
    .collect();
    let created = sync_checked(
        "org.moqui.impl.UserServices.create#UserAccount",
        &input,
        &CallOptions::default(),
    )
    .map_err(to_lib)?;
    let user_id = text_of(created.get("userId"));
    if user_id.is_empty() {
        return Err(Error::new("The initial administrator account was not created"));
    }
    add_membership(facade, &user_id, "ADMIN")?;
    if parameters.get("joinAdvanced") == Some(&Value::Bool(true)) {
        add_membership(facade, &user_id, "ADMIN_ADV")?;
    }
    Ok(BTreeMap::from([("userId".into(), Value::string(user_id))]))
}

// Take the exact row once at entry to the before-create rules. Nested writes, including writes
// by a rule itself, never carry this permission. Dropping the guard clears an unused permit.
thread_local! {
    static PENDING: Cell<Option<Membership>> = const { Cell::new(None) };
}

pub(super) struct Membership {
    member_id: String,
    user_id: String,
    group: &'static str,
}

impl Membership {
    pub(super) fn verify(&self, values: &FieldMap) -> Result<(), Error> {
        if text_of(values.get("userGroupMemberId")) != self.member_id
            || text_of(values.get("userId")) != self.user_id
            || text_of(values.get("userGroupId")) != self.group
        {
            return Err(Error::new(
                "The first administrator's membership changed during creation",
            ));
        }
        Ok(())
    }
}

pub(super) fn take_membership() -> Option<Membership> {
    PENDING.take()
}

struct ClearPending;

impl Drop for ClearPending {
    fn drop(&mut self) {
        PENDING.set(None);
    }
}

fn add_membership(facade: &EntityFacade, user_id: &str, group: &'static str) -> Result<(), Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut member = facade.make_value("moqui.security.UserGroupMember")?;
    member.set_sequenced_id_primary(facade)?;
    member.set("userGroupId", Value::string(group));
    member.set("userId", Value::string(user_id));
    member.set("fromDate", now_stamp());
    let _clear = ClearPending;
    PENDING.set(Some(Membership {
        member_id: text_of(member.get("userGroupMemberId")),
        user_id: user_id.into(),
        group,
    }));
    member.create(facade)
}
