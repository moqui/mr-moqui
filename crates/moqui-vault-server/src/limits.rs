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

//! How much a user keeps in vaults, and has waiting there: the `vault` conf element's `max-` attributes, read at each
//! write.
//!
//! - A personal vault, its items and their earlier revisions count for the vault's owner, whoever wrote them. An
//!   operational vault counts for nobody: `VAULT_ADMIN` makes it, and only its managers and the server write it.
//! - Only a write that adds is refused, after it is made and so with its transaction rolled back. What is stored stays
//!   readable and removable when a limit is lowered.
//! - Writes of one owner at the same moment may each pass before they see each other: the limit is passed by those few,
//!   and the next write is refused. No lock is held for it.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::common::{
    fail, field, find, int_field, now_millis, DELIVERY, ITEM_HISTORY, LEASE, OPERATIONAL, PERSONAL, VAULT,
};

const OWNER_ITEMS: &str = "moqui.security.vault.VaultOwnerItems";
const OWNER_HISTORY: &str = "moqui.security.vault.VaultOwnerHistory";
const MEGABYTE: i64 = 1024 * 1024;

/// The limit `vault@{name}`, `default` when it is no number; `None` at 0, for no limit.
fn limit(name: &str, default: i64) -> Option<i64> {
    let given = moqui_core::context::conf_env::setting(&format!("vault@{name}"));
    let limit = given.parse::<i64>().ok().filter(|limit| *limit >= 0).unwrap_or(default);
    (limit > 0).then_some(limit)
}

/// After a vault is made: refuses when its owner now has more personal vaults than `vault@max-vaults`.
pub(crate) fn check_vaults(facade: &EntityFacade, vault: &EntityValue) -> Result<(), LibError> {
    let Some(most) = limit("max-vaults", 100).filter(|_| field(vault, "vaultKindEnumId") != OPERATIONAL) else {
        return Ok(());
    };
    let count = find(facade, VAULT)?
        .eq("ownerUserId", Value::string(field(vault, "ownerUserId")))
        .eq("vaultKindEnumId", Value::string(PERSONAL))
        .count()?;
    if count > most {
        return Err(fail(format!(
            "You have {most} vaults, the most one person keeps here: delete one you no longer need"
        )));
    }
    Ok(())
}

/// A total of the owner's items or earlier revisions, by a view that sums them.
fn total(facade: &EntityFacade, view: &str, owner: &str, name: &str) -> Result<i64, LibError> {
    Ok(find(facade, view)?
        .eq("ownerUserId", Value::string(owner))
        .eq("vaultKindEnumId", Value::string(PERSONAL))
        .select_field(name)
        .one()?
        .map_or(0, |row| int_field(&row, name)))
}

/// After an item of `vault` is written by `me`: refuses when its owner's personal vaults now hold more items than
/// `vault@max-items`, or more than `vault@max-megabytes` of sealed items and earlier revisions.
pub(crate) fn check_items(facade: &EntityFacade, vault: &EntityValue, me: &str) -> Result<(), LibError> {
    if field(vault, "vaultKindEnumId") == OPERATIONAL {
        return Ok(());
    }
    let owner = field(vault, "ownerUserId");
    let (whose, who) = if owner == me {
        ("Your vaults", "delete some you no longer need")
    } else {
        (
            "The vaults of this vault's owner",
            "delete some of this vault, or ask its owner to make room",
        )
    };
    if let Some(most) = limit("max-items", 5000) {
        if total(facade, OWNER_ITEMS, &owner, "itemCount")? > most {
            return Err(fail(format!(
                "{whose} hold {most} items, the most one person keeps here: {who}"
            )));
        }
    }
    if let Some(most) = limit("max-megabytes", 100) {
        let bytes = total(facade, OWNER_ITEMS, &owner, "totalBytes")?.saturating_add(total(
            facade,
            OWNER_HISTORY,
            &owner,
            "totalBytes",
        )?);
        if bytes > most.saturating_mul(MEGABYTE) {
            return Err(fail(format!(
                "{whose} hold {most} MB of items and their earlier versions, the most one person keeps here: {who} (an \
                 item's earlier versions go with it)"
            )));
        }
    }
    Ok(())
}

/// Before an item's current revision is kept as history: deletes the oldest kept ones, so that at most
/// `vault@max-revisions` stay with it. Any vault's, an operational one too.
pub(crate) fn trim_history(facade: &EntityFacade, item_id: &str) -> Result<(), LibError> {
    let Some(most) = limit("max-revisions", 50) else {
        return Ok(());
    };
    let kept = find(facade, ITEM_HISTORY)?
        .eq("vaultItemId", Value::string(item_id))
        .select_field("vaultItemId,revision")
        .order_by("revision", true)
        .list()?;
    let stay = usize::try_from(most - 1).unwrap_or(usize::MAX);
    for row in kept.iter().skip(stay) {
        row.delete(facade)?;
    }
    Ok(())
}

/// Before `sender` sends `recipient` a value: refuses when that many of theirs (`vault@max-unfiled-deliveries`) wait
/// there unfiled. An instance's shares are its manager's to send, and are not counted.
pub(crate) fn check_deliveries(facade: &EntityFacade, sender: &str, recipient: &str) -> Result<(), LibError> {
    let Some(most) = limit("max-unfiled-deliveries", 20) else {
        return Ok(());
    };
    let waiting = find(facade, DELIVERY)?
        .eq("recipientUserId", Value::string(recipient))
        .eq("senderKind", Value::string("user"))
        .eq("senderId", Value::string(sender))
        .eq("filedDate", Value::Null)
        .count()?;
    if waiting >= most {
        return Err(fail(format!(
            "{waiting} of your deliveries wait there unfiled, the most one person has with another: ask them to file \
             those first"
        )));
    }
    Ok(())
}

/// Before a person asks for a lease: refuses when that many of theirs (`vault@max-waiting-leases`) wait for an approval,
/// in any vault. One that was answered, revoked or ran out does not count; nor does a lease of machine access, which
/// waits for nobody, or one the server asks for with nobody signed in.
pub(crate) fn check_waiting_leases(facade: &EntityFacade, user_id: &str) -> Result<(), LibError> {
    let Some(most) = limit("max-waiting-leases", 20).filter(|_| !user_id.is_empty()) else {
        return Ok(());
    };
    let now = now_millis();
    let waiting = find(facade, LEASE)?
        .eq("requestedByUserId", Value::string(user_id))
        .eq("statusId", Value::string(crate::lease::REQUESTED))
        .select_field("leaseId,expireMillis")
        .list()?
        .iter()
        .filter(|row| int_field(row, "expireMillis") > now)
        .count();
    if i64::try_from(waiting).unwrap_or(i64::MAX) >= most {
        return Err(fail(format!(
            "{waiting} leases you asked for wait for an approval, the most one person has at once: revoke those you no \
             longer need, or ask an approver to answer them"
        )));
    }
    Ok(())
}
