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

//! The `VaultEvent` rows (plans/archive/Vault-Instances.md §3.13): each change writes its event in the transaction of the
//! change, so a change whose event cannot be written does not happen (the service fails and rolls back); a lease's use
//! writes its event in a transaction of its own before the value is returned ([`write_alone`]), so a use whose event
//! cannot be written returns nothing (fail closed). An event names who acted, whom it was about and what changed, in
//! words, never a key or a value. `list#VaultEvents` shows a vault's events to its members, and a user's own events to
//! them.

use std::collections::BTreeMap;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::extension::RustServiceFn;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::common::{
    authz_off, fail, field, find, int, int_field, out, required, text, user, vault_for, Access, Out, Params, EVENT,
    ITEM, MEMBER, OPERATIONAL, SHARED_KEY,
};

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, list_vault_events)?;
    moqui_core::rust_service!(map, record_vault_item_use)?;
    Ok(())
}

/// One event to write.
#[derive(Debug, Default)]
pub(crate) struct Event<'a> {
    pub(crate) kind: &'a str,
    pub(crate) vault_id: Option<&'a str>,
    pub(crate) item_id: Option<&'a str>,
    pub(crate) subject_user_id: Option<&'a str>,
    pub(crate) personal_key_id: Option<&'a str>,
    pub(crate) key_version: Option<i64>,
    pub(crate) delivery_id: Option<&'a str>,
    pub(crate) lease_id: Option<&'a str>,
    /// Who acted when no user is signed in (the server ending a lease at its time limit or at a restart): none
    /// leaves the row's user empty.
    pub(crate) actor: Option<&'a str>,
    pub(crate) detail: Option<String>,
}

/// The details of as many events as it takes to name every one of `names` after `prefix`: a row holds 250 characters.
pub(crate) fn naming(prefix: &str, names: impl Iterator<Item = String>) -> Vec<String> {
    const MOST: usize = 250;
    let mut details: Vec<String> = Vec::new();
    for name in names {
        let room = MOST - prefix.chars().count();
        // a name longer than a row goes on in the next one
        let letters: Vec<char> = name.chars().collect();
        for (at, part) in letters.chunks(room).enumerate() {
            let part: String = part.iter().collect();
            match details.last_mut() {
                Some(last) if at == 0 && last.chars().count() + 2 + part.chars().count() <= MOST => {
                    last.push_str(", ");
                    last.push_str(&part);
                }
                _ => details.push(format!("{prefix}{part}")),
            }
        }
    }
    details
}

#[cfg(test)]
thread_local! {
    /// The tests' fault switch: while set on a thread, every event write there fails, as a database that refuses the
    /// row would.
    pub(crate) static FAIL_WRITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Writes `event` as the signed-in user (or the event's actor when none is), in the caller's transaction.
pub(crate) fn write(facade: &EntityFacade, event: Event) -> Result<(), LibError> {
    #[cfg(test)]
    if FAIL_WRITES.with(std::cell::Cell::get) {
        return Err(crate::common::fail("The vault event could not be written (test fault)"));
    }
    let actor = user().ok().or_else(|| event.actor.map(str::to_string));
    let mut row = facade.make_value(EVENT)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("eventTypeEnumId", Value::string(event.kind));
    if let Some(actor) = actor {
        row.set("userId", Value::string(actor));
    }
    let optional = [
        ("vaultId", event.vault_id),
        ("vaultItemId", event.item_id),
        ("subjectUserId", event.subject_user_id),
        ("personalKeyId", event.personal_key_id),
        ("vaultDeliveryId", event.delivery_id),
        ("leaseId", event.lease_id),
    ];
    for (name, given) in optional {
        if let Some(given) = given {
            row.set(name, Value::string(given));
        }
    }
    if let Some(version) = event.key_version {
        row.set("keyVersion", Value::I64(version));
    }
    if let Some(detail) = event.detail {
        row.set("detail", Value::string(detail));
    }
    row.set("eventDate", crate::common::now());
    row.create(facade)?;
    Ok(())
}

/// Writes `event` in a transaction of its own, committed before this returns: a lease's use, whose value goes back
/// only once its event is kept (§3.13, fail closed).
pub(crate) fn write_alone(facade: &EntityFacade, event: Event) -> Result<(), LibError> {
    let _authz = authz_off();
    let tx = facade.transactions_for(EVENT)?;
    tx.run(TransactionAttribute::ForceNew, None, || write(facade, event))
}

fn event_json(row: &EntityValue) -> Value {
    // the answer's names, which clients read, and the stored field of each (the key names of K3 differ)
    let names = [
        ("vaultEventId", "vaultEventId"),
        ("eventTypeEnumId", "eventTypeEnumId"),
        ("vaultId", "vaultId"),
        ("vaultItemId", "vaultItemId"),
        ("userId", "userId"),
        ("subjectUserId", "subjectUserId"),
        ("personalKeyId", "personalKeyId"),
        ("keyVersion", "keyVersion"),
        ("deliveryId", "vaultDeliveryId"),
        ("leaseId", "leaseId"),
        ("detail", "detail"),
        ("eventDate", "eventDate"),
    ];
    let map: moqui_lib::object::ValueMap = names
        .iter()
        .filter_map(|(wire, field)| row.get(field).map(|value| (wire.to_string(), value.clone())))
        .collect();
    Value::Map(map)
}

/// `list#VaultEvents`: a vault's events, newest first, to a member of it (or a single-secret vault's owner); with no
/// vault, the events the caller made or that were about them.
fn list_vault_events(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let vault_id = text(params, "vaultId");
    let limit = int(params, "limit")
        .filter(|limit| (1..=1000).contains(limit))
        .unwrap_or(200);
    let rows: Vec<EntityValue> = if vault_id.is_empty() {
        let mut rows = Vec::new();
        for name in ["userId", "subjectUserId"] {
            let found = find(facade, EVENT)?
                .eq(name, Value::string(&me))
                .order_by("eventDate", true)
                .order_by("vaultEventId", true)
                .limit(limit)
                .list()?;
            rows.extend(found.into_values());
        }
        rows.sort_by_key(|row| std::cmp::Reverse((field(row, "eventDate"), field(row, "vaultEventId"))));
        rows.dedup_by_key(|row| field(row, "vaultEventId"));
        rows.truncate(usize::try_from(limit).unwrap_or(200));
        rows
    } else {
        vault_for(facade, &vault_id, &me, Access::Read, false)?;
        find(facade, EVENT)?
            .eq("vaultId", Value::string(&vault_id))
            .order_by("eventDate", true)
            .order_by("vaultEventId", true)
            .limit(limit)
            .list()?
            .into_values()
    };
    Ok(out([("eventList", Value::List(rows.iter().map(event_json).collect()))]))
}

/// The uses a member's client records of an item (plans/archive/Autofill-Tools.md §3.4), with the words of their event.
const USES: [(&str, &str); 2] = [("VeItemFill", "filled"), ("VeItemCopy", "copied")];

/// The longest URI an event of use keeps, in characters.
const USE_URI_MAX: usize = 2000;

/// `record#VaultItemUse`: a member's client filled an item into a site, or copied one of its values, from a vault
/// others share (an operational vault, or a shared-key vault with another member): a `VeItemFill` or `VeItemCopy`
/// event with the item and the item's own URI that matched (never the page's URL). A vault the user holds alone is
/// refused: its use is not sent (D8). An operational item's value reaches a client by `reveal#VaultItem`, which writes
/// its own event; this one says what was done with it.
fn record_vault_item_use(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let kind = required(params, "useEnumId")?;
    let Some((kind, verb)) = USES.iter().find(|(use_kind, _)| *use_kind == kind).copied() else {
        return Err(fail("A use is VeItemFill or VeItemCopy"));
    };
    let not_found = || fail(format!("No item {item_id}"));
    let row = find(facade, ITEM)?
        .eq("vaultItemId", Value::string(&item_id))
        .one()?
        .ok_or_else(not_found)?;
    let vault_id = field(&row, "vaultId");
    let vault = vault_for(facade, &vault_id, &me, Access::Read, false).map_err(|_| not_found())?;
    let shared = field(&vault, "vaultKindEnumId") == OPERATIONAL
        || (field(&vault, "lockEnumId") == SHARED_KEY
            && others_hold(facade, &vault_id, int_field(&vault, "keyVersion"), &me)?);
    if !shared {
        return Err(fail("The use of a vault only you hold is not recorded"));
    }
    let uri: String = text(params, "uri")
        .chars()
        .filter(|c| !c.is_control())
        .take(USE_URI_MAX)
        .collect();
    let detail = if uri.is_empty() {
        format!("Item {verb}")
    } else {
        format!("Item {verb} for {uri}")
    };
    write(
        facade,
        Event {
            kind,
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            detail: Some(detail),
            ..Event::default()
        },
    )?;
    Ok(out([]))
}

/// Whether a member other than `me` (not a recovery key) holds the vault's current key version.
fn others_hold(facade: &EntityFacade, vault_id: &str, key_version: i64, me: &str) -> Result<bool, LibError> {
    let rows = find(facade, MEMBER)?
        .eq("vaultId", Value::string(vault_id))
        .eq("keyVersion", Value::I64(key_version))
        .list()?;
    let other = rows.iter().any(|row| {
        let user_id = field(row, "userId");
        user_id != me && moqui_vault::keyversion::recovery_key_of(&user_id).is_none()
    });
    Ok(other)
}
