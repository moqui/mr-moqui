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

//! What the vaults do when the account of a member closes or opens again: a closed account keeps the wraps it had and
//! stands in the signed member list until a manager removes it, so the managers are told, once for each closing
//! (`VeAccountClosed`) and each opening after it (`VeAccountOpened`).

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::extension::RustServiceFn;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_vault::keyversion::recovery_key_of;

use crate::common::{
    authz_off, fail, field, find, int_field, out, text, vault_row, Out, Params, MEMBER, OPERATIONAL, VAULT,
};
use crate::events::{self, Event};

const CLOSED: &str = "VeAccountClosed";
const OPENED: &str = "VeAccountOpened";
const EVENT: &str = "moqui.security.vault.VaultEvent";
/// The most ids of one query.
const AT_ONCE: usize = 500;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, tell_vault_managers)?;
    Ok(())
}

/// `tell#VaultManagers`: the managers of each vault whose member's account closed, or opened again, since they were last
/// told: of one user (`userId`), after a change of the account, or of everyone, by the daily check, since an end date
/// that passes changes no row. Each vault is a transaction of its own; one that fails is logged, stays due, and the
/// others go on. No client calls it.
fn tell_vault_managers(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let only = text(params, "userId");
    let members = current_members(facade, &only)?;
    let closed =
        moqui_core::user::closed_accounts(facade, members.iter().map(|(_, user_id)| user_id.clone()).collect())?;
    let told = told_closed(facade, None, &only)?;
    let mut count = 0;
    for pair in members {
        let is_closed = closed.contains(&pair.1);
        if is_closed == told.contains(&pair) {
            continue;
        }
        let (vault_id, user_id) = &pair;
        let done = facade.transactions_for(EVENT).and_then(|tx| {
            tx.run(TransactionAttribute::ForceNew, None, || {
                tell(facade, vault_id, user_id, is_closed)
            })
        });
        match done {
            Ok(true) => count += 1,
            Ok(false) => {}
            Err(err) => {
                tracing::error!("Vault {vault_id}: its managers were not told of the account of {user_id}: {err}");
            }
        }
    }
    Ok(out([("vaultCount", Value::I64(count))]))
}

/// The people of each vault's current key version, of one user when named: (vault, user).
fn current_members(facade: &EntityFacade, only: &str) -> Result<BTreeSet<(String, String)>, LibError> {
    let mut found = find(facade, MEMBER)?.select_field("vaultId,userId,keyVersion");
    if !only.is_empty() {
        found = found.eq("userId", Value::string(only));
    }
    let rows = found.list()?;
    let ids: BTreeSet<String> = rows.iter().map(|row| field(row, "vaultId")).collect();
    let ids: Vec<Value> = ids.into_iter().map(Value::string).collect();
    let mut versions = BTreeMap::new();
    for part in ids.chunks(AT_ONCE) {
        let vaults = find(facade, VAULT)?
            .condition(Condition::is_in("vaultId", part.to_vec()))
            .select_field("vaultId,keyVersion")
            .list()?;
        versions.extend(
            vaults
                .iter()
                .map(|vault| (field(vault, "vaultId"), int_field(vault, "keyVersion"))),
        );
    }
    Ok(rows
        .iter()
        .filter(|row| versions.get(&field(row, "vaultId")) == Some(&int_field(row, "keyVersion")))
        .map(|row| (field(row, "vaultId"), field(row, "userId")))
        .filter(|(_, user_id)| recovery_key_of(user_id).is_none())
        .collect())
}

/// Of whose closed account a vault's managers were told last: (vault, user). Someone who left or was removed since starts
/// anew when they are added again.
fn told_closed(
    facade: &EntityFacade,
    vault_id: Option<&str>,
    only: &str,
) -> Result<BTreeSet<(String, String)>, LibError> {
    let kinds = [CLOSED, OPENED, "VeMemberLeft", "VeMemberRemoved"];
    let mut found = find(facade, EVENT)?
        .condition(Condition::is_in("eventTypeEnumId", kinds.map(Value::string).to_vec()))
        .select_field("vaultEventId,vaultId,subjectUserId,eventTypeEnumId,eventDate");
    if let Some(vault_id) = vault_id {
        found = found.eq("vaultId", Value::string(vault_id));
    }
    if !only.is_empty() {
        found = found.eq("subjectUserId", Value::string(only));
    }
    let mut told = BTreeSet::new();
    for row in found
        .order_by("eventDate", false)
        .order_by("vaultEventId", false)
        .list()?
        .iter()
    {
        let pair = (field(row, "vaultId"), field(row, "subjectUserId"));
        if field(row, "eventTypeEnumId") == CLOSED {
            told.insert(pair);
        } else {
            told.remove(&pair);
        }
    }
    Ok(told)
}

/// Tells the managers of a vault that the account of its member `user_id` closed, or opened again, with its event. Whether
/// it did: another cluster member may have told them meanwhile.
fn tell(facade: &EntityFacade, vault_id: &str, user_id: &str, is_closed: bool) -> Result<bool, LibError> {
    let vault = vault_row(facade, vault_id, true)?;
    let pair = (vault_id.to_string(), user_id.to_string());
    if told_closed(facade, Some(vault_id), user_id)?.contains(&pair) == is_closed {
        return Ok(false);
    }
    let rows = find(facade, MEMBER)?
        .eq("vaultId", Value::string(vault_id))
        .eq("keyVersion", Value::I64(int_field(&vault, "keyVersion")))
        .list()?;
    if !rows.iter().any(|row| field(row, "userId") == user_id) {
        return Ok(false);
    }
    let managers = open_managers(facade, rows.iter().filter(|row| field(row, "userId") != user_id))?;
    // a personal vault is its people's own: with no manager left to act, it is nobody else's to hear of
    if managers.is_empty() && field(&vault, "vaultKindEnumId") != OPERATIONAL {
        return Ok(false);
    }
    let name = crate::common::person_name(facade, user_id)?;
    let (title, tell) = if managers.is_empty() {
        let admins = vault_admins(facade)?;
        let label = [field(&vault, "vaultName"), vault_id.to_string()]
            .into_iter()
            .find(|label| !label.is_empty())
            .unwrap_or_default();
        let title = if is_closed {
            format!(
                "The account of {name}, a member of the vault {label}, was closed, and nobody with an open account \
                 manages that vault: open the account of one of its managers again, so that they can remove who left"
            )
        } else {
            format!("The account of {name}, a member of the vault {label}, is open again")
        };
        (title, admins)
    } else if is_closed {
        let title = format!(
            "The account of {name}, a member of a vault you manage, was closed. If it is still closed, remove them from \
             its members (`moqui vault remove`, or a personal vault's Members), which gives it a new key, and change \
             what they knew at its source"
        );
        (title, managers)
    } else {
        let title = format!(
            "The account of {name}, a member of a vault you manage, is open again: they need not be removed for its \
             closing"
        );
        (title, managers)
    };
    if tell.is_empty() {
        return Err(fail(
            "nobody with an open account manages the vault or holds VAULT_ADMIN",
        ));
    }
    events::write(
        facade,
        Event {
            kind: if is_closed { CLOSED } else { OPENED },
            vault_id: Some(vault_id),
            subject_user_id: Some(user_id),
            key_version: Some(int_field(&vault, "keyVersion")),
            ..Event::default()
        },
    )?;
    crate::recovery::tell_managers(tell, vault_id, user_id, &title)?;
    Ok(true)
}

/// The people of `members` (rows of a vault's current key version) whose account is open.
pub(crate) fn open_people<'a>(
    facade: &EntityFacade,
    members: impl Iterator<Item = &'a EntityValue>,
) -> Result<Vec<&'a EntityValue>, LibError> {
    let people: Vec<&EntityValue> = members
        .filter(|row| recovery_key_of(&field(row, "userId")).is_none())
        .collect();
    let closed = moqui_core::user::closed_accounts(facade, people.iter().map(|row| field(row, "userId")).collect())?;
    Ok(people
        .into_iter()
        .filter(|row| !closed.contains(&field(row, "userId")))
        .collect())
}

/// The managers among [`open_people`].
pub(crate) fn open_managers<'a>(
    facade: &EntityFacade,
    members: impl Iterator<Item = &'a EntityValue>,
) -> Result<BTreeSet<String>, LibError> {
    Ok(open_people(facade, members)?
        .into_iter()
        .filter(|row| field(row, "roleEnumId") == "VrManage")
        .map(|row| field(row, "userId"))
        .collect())
}

/// The users with an open account who hold `VAULT_ADMIN` through a group.
fn vault_admins(facade: &EntityFacade) -> Result<BTreeSet<String>, LibError> {
    let now = crate::common::now();
    let groups: Vec<Value> = find(facade, "moqui.security.UserGroupPermission")?
        .eq("userPermissionId", Value::string("VAULT_ADMIN"))
        .list()?
        .iter()
        .filter(|row| moqui_core::user::membership_open(row, &now))
        .map(|row| Value::string(field(row, "userGroupId")))
        .collect();
    if groups.is_empty() {
        return Ok(BTreeSet::new());
    }
    let users: BTreeSet<String> = find(facade, "moqui.security.UserGroupMember")?
        .condition(Condition::is_in("userGroupId", groups))
        .list()?
        .iter()
        .filter(|row| moqui_core::user::membership_open(row, &now))
        .map(|row| field(row, "userId"))
        .collect();
    let closed = moqui_core::user::closed_accounts(facade, users.clone())?;
    let mut admins = BTreeSet::new();
    for user_id in users {
        // the permission as it counts for them, a withheld one left out
        if !closed.contains(&user_id)
            && moqui_core::user::user_has_permission(&user_id, "VAULT_ADMIN").map_err(|err| fail(err.message()))?
        {
            admins.insert(user_id);
        }
    }
    Ok(admins)
}
