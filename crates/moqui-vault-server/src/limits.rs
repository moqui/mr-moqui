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
//! - A new revision of an item first makes room by the item's own oldest ones; what a removal or a rotation waits for is
//!   never refused ([`Write`]).
//! - Only a write that adds is refused, after it is made and so with its transaction rolled back. What is stored stays
//!   readable and removable when a limit is lowered.
//! - Writes of one owner at the same moment may each pass before they see each other: the limit is passed by those few,
//!   and the next write is refused. No lock is held for it.

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::common::{
    fail, field, find, int_field, now_millis, DELIVERY, ITEM, ITEM_HISTORY, LEASE, OPERATIONAL, PERSONAL, VAULT,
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

/// What an item write asks room for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Write<'a> {
    New,
    /// A new revision of the item: its oldest earlier revisions past `vault@keep-revision-days` make room for it.
    Revision(&'a str),
    /// A write the vault's safety waits for: the first after a member was removed, which gives the item a key the
    /// removed one never had, or a rotation's value its source has already. Refused by no limit.
    Needed,
}

/// After an item of `vault` is written by `me`: refuses a new one when its owner's personal vaults now hold more items than
/// `vault@max-items`, and a new one or a new revision when they hold more than `vault@max-megabytes` of sealed items and
/// earlier revisions, once the item's oldest ones went.
pub(crate) fn check_items(facade: &EntityFacade, vault: &EntityValue, me: &str, write: Write) -> Result<(), LibError> {
    if field(vault, "vaultKindEnumId") == OPERATIONAL || write == Write::Needed {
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
    if let Some(most) = limit("max-items", 5000).filter(|_| write == Write::New) {
        if total(facade, OWNER_ITEMS, &owner, "itemCount")? > most {
            return Err(fail(format!(
                "{whose} hold {most} items, the most one person keeps here: {who} (reasonCode vaultLimit)"
            )));
        }
    }
    let Some(most) = limit("max-megabytes", 100) else {
        return Ok(());
    };
    let bytes = total(facade, OWNER_ITEMS, &owner, "totalBytes")?
        .saturating_add(total(facade, OWNER_HISTORY, &owner, "totalBytes")?)
        .saturating_add(unsized_bytes(facade, &owner)?);
    let mut over = bytes.saturating_sub(most.saturating_mul(MEGABYTE));
    if let Write::Revision(item_id) = write {
        if over > 0 {
            for row in earlier_revisions(facade, item_id)?.iter().rev() {
                if over <= 0 || !past_keep_days(row) {
                    break;
                }
                over = over.saturating_sub(int_field(row, "bodyBytes"));
                row.delete(facade)?;
            }
        }
    }
    if over > 0 {
        return Err(fail(format!(
            "{whose} hold {most} MB of items and their earlier versions, the most one person keeps here: {who} (an \
             item's earlier versions go with it) (reasonCode vaultLimit)"
        )));
    }
    Ok(())
}

/// The bytes of the bodies in an owner's personal vaults whose row has no `bodyBytes`, by their own length. Every write
/// stores it, so there is none but in data loaded by hand.
fn unsized_bytes(facade: &EntityFacade, owner: &str) -> Result<i64, LibError> {
    let vaults = find(facade, VAULT)?
        .eq("ownerUserId", Value::string(owner))
        .eq("vaultKindEnumId", Value::string(PERSONAL))
        .select_field("vaultId")
        .list()?;
    let ids: Vec<Value> = vaults
        .iter()
        .map(|vault| Value::string(field(vault, "vaultId")))
        .collect();
    let mut bytes = 0_i64;
    if ids.is_empty() {
        return Ok(bytes);
    }
    for (entity, key) in [(ITEM, "vaultItemId"), (ITEM_HISTORY, "vaultItemId,revision")] {
        let rows = find(facade, entity)?
            .condition(Condition::is_in("vaultId", ids.clone()))
            .eq("bodyBytes", Value::Null)
            .select_field(&format!("{key},bodyCipher"))
            .list()?;
        for row in rows.iter() {
            // two characters a byte
            let length = i64::try_from(field(row, "bodyCipher").len() / 2).unwrap_or(i64::MAX);
            bytes = bytes.saturating_add(length);
        }
    }
    Ok(bytes)
}

/// An item's earlier revisions, newest first, without their bodies.
fn earlier_revisions(facade: &EntityFacade, item_id: &str) -> Result<Vec<EntityValue>, LibError> {
    Ok(find(facade, ITEM_HISTORY)?
        .eq("vaultItemId", Value::string(item_id))
        .select_field("vaultItemId,revision,changedDate,bodyBytes")
        .order_by("revision", true)
        .list()?
        .into_values())
}

/// The days an earlier revision stays whatever the other limits say (`vault@keep-revision-days`).
fn keep_days() -> i64 {
    limit("keep-revision-days", 30).unwrap_or(0)
}

/// Whether an earlier revision was replaced longer ago than `vault@keep-revision-days`, so that it may go.
fn past_keep_days(row: &EntityValue) -> bool {
    let replaced = row
        .get("changedDate")
        .and_then(moqui_core::user::value_millis)
        .unwrap_or(0);
    replaced <= now_millis().saturating_sub(keep_days().saturating_mul(24 * 60 * 60 * 1000))
}

/// How many times `vault@max-revisions` an item keeps while none of them is old enough to go.
const REVISIONS_IN_KEEP_DAYS: i64 = 4;

/// Before an item's current revision is kept as history: deletes the oldest kept ones, so that at most
/// `vault@max-revisions` stay with it, but none replaced within `vault@keep-revision-days`, so nobody writes an earlier
/// value out of it at once. A write that would keep more than four times the number so is refused, unless it is
/// [`Write::Needed`]. Any vault's, an operational one too.
pub(crate) fn trim_history(facade: &EntityFacade, item_id: &str, write: Write) -> Result<(), LibError> {
    let Some(most) = limit("max-revisions", 50) else {
        return Ok(());
    };
    let earlier = earlier_revisions(facade, item_id)?;
    let mut stay = i64::try_from(earlier.len()).unwrap_or(i64::MAX);
    for row in earlier.iter().rev() {
        if stay < most || !past_keep_days(row) {
            break;
        }
        row.delete(facade)?;
        stay -= 1;
    }
    let more = most.saturating_mul(REVISIONS_IN_KEEP_DAYS);
    if stay >= more && write != Write::Needed {
        return Err(fail(format!(
            "The item was changed {stay} times in the last {} days, and each earlier version is kept that long: change it \
             again later, or make a new item of it",
            keep_days()
        )));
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
