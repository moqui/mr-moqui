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

//! Vault items (plans/archive/Vault-Instances.md §3.2 to §3.4): each with its own item key, wrapped by the vault key, and its
//! body sealed whole, both made in the client.
//!
//! - A write is taken only at the vault's current key version, so after a removal a write at the old version is
//!   refused; an update names the item revision it was made from, and the revision before is kept as history.
//! - A personal vault's item holds no name, type or value in the clear: a write that gives one is refused. An
//!   operational item has its type, binding and name in the clear, the binding unique in its vault.
//! - Bodies go only to members. An operational item's body goes to no client here: a reveal is V2's, by role.

use std::collections::BTreeMap;

use moqui_core::entity::{Condition, EntityFacade, EntityFind, EntityValue};
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{Value, ValueMap};

use crate::common::{
    authz_off, bump_revision, check_hex, check_id, fail, field, find, id_has_history, id_not_available, int, int_field,
    now, out, refused, require_recent_auth, required, text, user, vault_for, Access, Out, Params, ITEM, ITEM_HISTORY,
    ITEM_PENDING, MAX_WRAP_HEX, OPERATIONAL,
};
use crate::events::{self, Event};
use crate::limits::Write;

/// The largest sealed body, in hex characters: the vault crate's 64 KiB item, padded and sealed, with room to spare.
const MAX_BODY_HEX: usize = 2 * (64 * 1024 + 1024);

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, create_vault_item)?;
    moqui_core::rust_service!(map, update_vault_item)?;
    moqui_core::rust_service!(map, list_vault_items)?;
    moqui_core::rust_service!(map, list_vault_item_history)?;
    moqui_core::rust_service!(map, delete_vault_item)?;
    moqui_core::rust_service!(map, set_vault_item_rotation)?;
    moqui_core::rust_service!(map, take_vault_deposit)?;
    Ok(())
}

/// The sealed key and body of a write, and its key version, which must be the vault's current one.
fn sealed_parts(params: &Params, vault: &EntityValue) -> Result<(String, String, i64), LibError> {
    let key_version = int(params, "keyVersion").ok_or_else(|| fail("keyVersion is required"))?;
    let current = int_field(vault, "keyVersion");
    if key_version != current {
        return Err(fail(format!(
            "The vault key changed (version {current}): open the vault again and write at the current version"
        )));
    }
    let wrapped = required(params, "wrappedItemKey")?;
    let body = required(params, "bodyCipher")?;
    if body.len() > MAX_BODY_HEX {
        return Err(fail("An item is at most 64 KiB"));
    }
    check_hex("wrappedItemKey", &wrapped, MAX_WRAP_HEX)?;
    moqui_vault::text::unhex(&body).map_err(refused)?;
    Ok((wrapped, body, key_version))
}

/// Sets a row's sealed body with its size, which the owner's total counts.
pub(crate) fn set_body(row: &mut EntityValue, body: String) {
    // two characters a byte
    row.set(
        "bodyBytes",
        Value::I64(i64::try_from(body.len() / 2).unwrap_or(i64::MAX)),
    );
    row.set("bodyCipher", Value::string(body));
}

/// An operational item's clear columns; a personal item has none.
fn clear_columns(
    params: &Params,
    operational: bool,
    facade: &EntityFacade,
) -> Result<Vec<(&'static str, String)>, LibError> {
    let given: Vec<(&'static str, String)> = ["vaultItemTypeId", "bindingKey", "itemName"]
        .into_iter()
        .map(|name| (name, text(params, name)))
        .collect();
    if !operational {
        if given.iter().any(|(_, given)| !given.is_empty()) {
            return Err(fail(
                "A personal vault's item keeps its type and name in its sealed body, never in the clear",
            ));
        }
        return Ok(Vec::new());
    }
    if given.iter().any(|(_, given)| given.is_empty()) {
        return Err(fail("An operational item has its type, binding and name"));
    }
    // a newline or an escape in a name could forge lines of an approver's prompt (the lease dialog, moqui vault approve)
    if given.iter().any(|(_, given)| crate::lease::has_control(given)) {
        return Err(fail("An item's type, binding and name have no control character"));
    }
    let type_id = &given[0].1;
    if find(facade, "moqui.security.vault.VaultItemType")?
        .eq("vaultItemTypeId", Value::string(type_id))
        .one()?
        .is_none()
    {
        return Err(fail(format!("No item type {type_id}")));
    }
    Ok(given)
}

fn item_row(facade: &EntityFacade, item_id: &str) -> Result<EntityValue, LibError> {
    find(facade, ITEM)?
        .eq("vaultItemId", Value::string(item_id))
        .one()?
        .ok_or_else(|| fail(format!("No item {item_id}")))
}

/// `create#VaultItem`: a new item at the vault's current key version, by a member who may write.
fn create_vault_item(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let vault_id = required(params, "vaultId")?;
    let mut vault = vault_for(facade, &vault_id, &me, Access::Write, true)?;
    let item_id = required(params, "vaultItemId")?;
    check_id("vaultItemId", &item_id)?;
    let taken = find(facade, ITEM)?
        .eq("vaultItemId", Value::string(&item_id))
        .one()?
        .is_some();
    if taken || id_has_history(facade, "vaultItemId", &item_id)? {
        return Err(id_not_available("Item", &item_id));
    }
    let (wrapped, body, key_version) = sealed_parts(params, &vault)?;
    let operational = field(&vault, "vaultKindEnumId") == OPERATIONAL;
    let clear = clear_columns(params, operational, facade)?;
    if let Some((_, binding)) = clear.iter().find(|(name, _)| *name == "bindingKey") {
        let taken = find(facade, ITEM)?
            .eq("vaultId", Value::string(&vault_id))
            .eq("bindingKey", Value::string(binding))
            .one()?;
        if taken.is_some() {
            return Err(fail(format!("The binding {binding} is taken in this vault")));
        }
    }
    let mut row = facade.make_value(ITEM)?;
    row.set("vaultItemId", Value::string(&item_id));
    row.set("vaultId", Value::string(&vault_id));
    row.set("itemKeyWrapEnumId", Value::string("VwVault"));
    row.set("wrappedItemKey", Value::string(wrapped));
    row.set("keyVersion", Value::I64(key_version));
    row.set("itemKeyVersion", Value::I64(key_version));
    set_body(&mut row, body);
    row.set("revision", Value::I64(1));
    for (name, given) in clear {
        row.set(name, Value::string(given));
    }
    row.set("createdDate", now());
    row.set("createdByUserId", Value::string(&me));
    row.set("lastModifiedDate", now());
    row.set("lastModifiedByUserId", Value::string(&me));
    row.set("rotatedDate", now());
    row.create(facade)?;
    crate::limits::check_items(facade, &vault, &me, Write::New)?;
    bump_revision(facade, &mut vault)?;
    events::write(
        facade,
        Event {
            kind: "VeItemCreated",
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            key_version: Some(key_version),
            ..Event::default()
        },
    )?;
    Ok(out([
        ("vaultItemId", Value::string(item_id)),
        ("revision", Value::I64(1)),
    ]))
}

/// `update#VaultItem`: a new revision of an item, at the vault's current key version, naming the revision it was made
/// from; the one before is kept as history.
fn update_vault_item(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let mut row = item_row(facade, &item_id)?;
    let vault_id = field(&row, "vaultId");
    vault_for(facade, &vault_id, &me, Access::Read, false).map_err(|_| fail(format!("No item {item_id}")))?;
    let mut vault = vault_for(facade, &vault_id, &me, Access::Write, true)?;
    let revision = int_field(&row, "revision");
    if int(params, "expectedRevision") != Some(revision) {
        return Err(fail(format!(
            "The item changed since you read it (revision {revision}): read it again"
        )));
    }
    let (wrapped, body, key_version) = sealed_parts(params, &vault)?;
    let operational = field(&vault, "vaultKindEnumId") == OPERATIONAL;
    // an operational item keeps its clear columns unless the write gives all three; a binding that changes must be
    // free in the vault
    let gives_clear = ["vaultItemTypeId", "bindingKey", "itemName"]
        .iter()
        .any(|name| !text(params, name).is_empty());
    let clear = if operational && !gives_clear {
        Vec::new()
    } else {
        clear_columns(params, operational, facade)?
    };
    if let Some((_, binding)) = clear.iter().find(|(name, _)| *name == "bindingKey") {
        let taken = find(facade, ITEM)?
            .eq("vaultId", Value::string(&vault_id))
            .eq("bindingKey", Value::string(binding))
            .one()?;
        if taken.is_some_and(|other| field(&other, "vaultItemId") != item_id) {
            return Err(fail(format!("The binding {binding} is taken in this vault")));
        }
    }
    let made_at = int_field(&row, "itemKeyVersion");
    // the first write after a member was removed always goes through: it takes the item from what they knew
    let write = if made_at < key_version {
        Write::Needed
    } else {
        Write::Revision(&item_id)
    };
    keep_history(facade, &row, Some(&me), write)?;
    // decision (c) of §9: an item key made before the vault's current key version (a rotation rewraps item keys, it does
    // not make new ones) is replaced at the item's first write after it
    let new_item_key = crate::common::flag(params, "newItemKey").unwrap_or(false);
    // an operational item's key is one the server made for a deposit, or may have opened under a lease
    if operational && !new_item_key {
        return Err(fail(
            "A write of an operational item has a new item key (newItemKey): take in a deposit with take#VaultDeposit",
        ));
    }
    if made_at < key_version && !new_item_key {
        return Err(fail(
            "The item's key was made before the vault's current key version: seal it with a new item key (newItemKey)",
        ));
    }
    if new_item_key {
        row.set("itemKeyVersion", Value::I64(key_version));
    }
    row.set("itemKeyWrapEnumId", Value::string("VwVault"));
    row.set("wrappedItemKey", Value::string(wrapped));
    row.set("depositSignature", Value::Null);
    row.set("depositOrigin", Value::Null);
    row.set("keyVersion", Value::I64(key_version));
    set_body(&mut row, body);
    row.set("revision", Value::I64(revision + 1));
    for (name, given) in clear {
        row.set(name, Value::string(given));
    }
    // a new item key (decision (c) of §9: the first write after a key-version change, or the writer's choice) leaves an
    // environment's sealed key of this item stale (§3.8): marked here, so a machine lease under it is refused clearly
    row.set("lastModifiedDate", now());
    row.set("lastModifiedByUserId", Value::string(&me));
    // a value the writer changed at its source by hand (a credential the manager cannot rotate, §4.7): its age starts
    // again; taking a deposit in, or a change of its notes, leaves it
    let rotated = crate::common::flag(params, "rotated").unwrap_or(false);
    if rotated {
        row.set("rotatedDate", now());
    }
    row.update(facade)?;
    crate::limits::check_items(facade, &vault, &me, write)?;
    let mut stale = std::collections::BTreeSet::new();
    if new_item_key {
        let access = find(facade, crate::common::MACHINE_ACCESS)?
            .eq("vaultItemId", Value::string(&item_id))
            .list()?;
        for granted in access.iter() {
            let mut granted = granted.clone();
            granted.set("staleDate", now());
            stale.insert(field(&granted, "environmentId"));
            granted.update(facade)?;
        }
    }
    bump_revision(facade, &mut vault)?;
    events::write(
        facade,
        Event {
            kind: "VeItemUpdated",
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            key_version: Some(key_version),
            detail: rotated.then(|| "marked rotated by hand: its value changed at its source".to_string()),
            ..Event::default()
        },
    )?;
    Ok(out([
        ("revision", Value::I64(revision + 1)),
        (
            "staleEnvironments",
            Value::List(stale.into_iter().map(Value::string).collect()),
        ),
    ]))
}

/// An item row for a member: its wrapped key and body (a personal vault's), or its clear columns and no body (an
/// operational vault's).
fn item_json(row: &EntityValue, operational: bool, names: &[&str]) -> Value {
    let mut map = ValueMap::default();
    for name in names {
        if operational && *name == "bodyCipher" {
            continue;
        }
        if let Some(given) = row.get(name) {
            map.insert(name.to_string(), given.clone());
        }
    }
    Value::Map(map)
}

/// Reads only what [`item_json`] answers: an operational item's body stays in the database.
fn selected(mut rows: EntityFind, operational: bool, names: &[&str]) -> EntityFind {
    for name in names {
        if !(operational && *name == "bodyCipher") {
            rows = rows.select_field(name);
        }
    }
    rows
}

const ITEM_FIELDS: &[&str] = &[
    "vaultItemId",
    "vaultId",
    "itemKeyWrapEnumId",
    "wrappedItemKey",
    "depositSignature",
    "depositOrigin",
    "keyVersion",
    "itemKeyVersion",
    "bodyCipher",
    "revision",
    "vaultItemTypeId",
    "bindingKey",
    "itemName",
    "createdDate",
    "createdByUserId",
    "lastModifiedDate",
    "lastModifiedByUserId",
];

/// An item's sealed body as stored; `None` for one that is not hex.
fn stored_body(facade: &EntityFacade, item_id: &str) -> Result<Option<Vec<u8>>, LibError> {
    let row = find(facade, ITEM)?
        .eq("vaultItemId", Value::string(item_id))
        .select_field("vaultItemId,bodyCipher")
        .one()?;
    Ok(row.and_then(|row| moqui_vault::text::unhex(&field(&row, "bodyCipher")).ok()))
}

/// The most characters of sealed bodies in one answer of `list#VaultItems`: a vault may hold more than a client should
/// take at once.
const LISTED_BODIES: i64 = 8 * 1024 * 1024;

/// The most items `list#VaultItems` takes by id.
const MAX_ASKED: usize = 100;

/// The ids of `rows` whose bodies one answer carries: the first of them up to `most` characters, and always one.
fn bodies_carried(rows: &[EntityValue], most: i64) -> Vec<String> {
    let mut carried = Vec::new();
    let mut total = 0_i64;
    for row in rows {
        // a row stored before its size was counted as the largest
        let size = match row.get("bodyBytes") {
            None | Some(Value::Null) => i64::try_from(MAX_BODY_HEX).unwrap_or(i64::MAX),
            Some(_) => int_field(row, "bodyBytes").saturating_mul(2),
        };
        total = total.saturating_add(size);
        if total > most && !carried.is_empty() {
            break;
        }
        carried.push(field(row, "vaultItemId"));
    }
    carried
}

/// `list#VaultItems`: a vault's items, to a member; with `itemIds`, those of them. The bodies of one answer have a limit:
/// a row past it says `bodyLeftOut`, and the client asks for those by id.
fn list_vault_items(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let vault_id = required(params, "vaultId")?;
    let vault = vault_for(facade, &vault_id, &me, Access::Read, false)?;
    let operational = field(&vault, "vaultKindEnumId") == OPERATIONAL;
    let asked = text(params, "itemIds");
    let asked: Vec<Value> = asked
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(Value::string)
        .collect();
    if asked.len() > MAX_ASKED {
        return Err(fail(format!("Ask for at most {MAX_ASKED} items by id")));
    }
    let light: Vec<&str> = ITEM_FIELDS
        .iter()
        .copied()
        .filter(|name| *name != "bodyCipher")
        .collect();
    let mut found = selected(find(facade, ITEM)?, operational, &light)
        .select_field("bodyBytes")
        .eq("vaultId", Value::string(&vault_id));
    if !asked.is_empty() {
        found = found.condition(Condition::is_in("vaultItemId", asked));
    }
    let rows: Vec<EntityValue> = found.order_by("createdDate", false).list()?.into_values();
    let carried = if operational {
        Vec::new()
    } else {
        bodies_carried(&rows, LISTED_BODIES)
    };
    // each row again with its body, so that the body and the key it is read with are of one revision
    let mut whole = BTreeMap::new();
    for ids in carried.chunks(500) {
        let ids = ids.iter().map(Value::string).collect();
        let read = selected(find(facade, ITEM)?, operational, ITEM_FIELDS)
            .eq("vaultId", Value::string(&vault_id))
            .condition(Condition::is_in("vaultItemId", ids))
            .list()?;
        for row in read.iter() {
            whole.insert(field(row, "vaultItemId"), item_json(row, operational, ITEM_FIELDS));
        }
    }
    let mut items = Vec::with_capacity(rows.len());
    for (at, row) in rows.iter().enumerate() {
        let item_id = field(row, "vaultItemId");
        if at < carried.len() {
            // one deleted meanwhile is left out
            items.extend(whole.remove(&item_id));
            continue;
        }
        let mut item = item_json(row, operational, &light);
        if let Value::Map(item) = &mut item {
            if !operational {
                item.insert("bodyLeftOut".to_string(), Value::Bool(true));
            }
            // a deposit's signature is over its body, which goes to no client: its hash, of the body as stored now
            if field(row, "itemKeyWrapEnumId") == "VwDeposit" {
                if let Some(body) = stored_body(facade, &item_id)? {
                    let hash = moqui_vault::vault::body_hash(&body);
                    item.insert("bodyHash".to_string(), Value::string(moqui_vault::text::hex(&hash)));
                }
            }
        }
        items.push(item);
    }
    Ok(out([
        ("itemList", Value::List(items)),
        ("keyVersion", Value::I64(int_field(&vault, "keyVersion"))),
    ]))
}

/// `list#VaultItemHistory`: an item's earlier revisions, to a member of its vault.
fn list_vault_item_history(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let row = item_row(facade, &item_id)?;
    let vault = vault_for(facade, &field(&row, "vaultId"), &me, Access::Read, false)
        .map_err(|_| fail(format!("No item {item_id}")))?;
    let operational = field(&vault, "vaultKindEnumId") == OPERATIONAL;
    let names = [
        "vaultItemId",
        "revision",
        "itemKeyWrapEnumId",
        "wrappedItemKey",
        "keyVersion",
        "bodyCipher",
        "vaultItemTypeId",
        "bindingKey",
        "itemName",
        "changedDate",
        "changedByUserId",
    ];
    let rows = selected(find(facade, ITEM_HISTORY)?, operational, &names)
        .eq("vaultItemId", Value::string(&item_id))
        .order_by("revision", true)
        .list()?;
    let history = rows.iter().map(|row| item_json(row, operational, &names)).collect();
    // a rotation's new value staged or kept (§4.7): wrapped to the deposit key, which a member opens to recover it
    let pending_names = [
        "vaultItemId",
        "pendingId",
        "itemKeyWrapEnumId",
        "wrappedItemKey",
        "keyVersion",
        "bodyCipher",
        "vaultItemTypeId",
        "bindingKey",
        "itemName",
        "expectedRevision",
        "createdDate",
        "keptDate",
        "keptReason",
    ];
    let pending = find(facade, ITEM_PENDING)?
        .eq("vaultItemId", Value::string(&item_id))
        .list()?
        .iter()
        .map(|row| item_json(row, operational, &pending_names))
        .collect();
    Ok(out([
        ("historyList", Value::List(history)),
        ("pendingList", Value::List(pending)),
    ]))
}

/// The operational items among `rows` whose key or value the server held, by machine access or a lease (`held`): each to
/// be rotated at its source, since deleting it here ends no copy.
pub(crate) fn rotate_at_source<'a>(
    rows: impl Iterator<Item = &'a EntityValue>,
    held: &std::collections::BTreeSet<String>,
) -> Value {
    Value::List(
        rows.filter(|row| held.contains(&field(row, "vaultItemId")))
            .map(|row| item_json(row, true, &["vaultItemId", "bindingKey", "itemName", "vaultItemTypeId"]))
            .collect(),
    )
}

/// `delete#VaultItem`: an item and its history, by a member who may write. The leases that name it end and the machine
/// access to it goes in the same transaction, and an item the server held under either is answered to rotate at its
/// source (`rotateItems`).
fn delete_vault_item(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let row = item_row(facade, &item_id)?;
    let vault_id = field(&row, "vaultId");
    vault_for(facade, &vault_id, &me, Access::Read, false).map_err(|_| fail(format!("No item {item_id}")))?;
    let mut vault = vault_for(facade, &vault_id, &me, Access::Write, true)?;
    require_recent_auth()?;
    for entity in [ITEM_HISTORY, ITEM_PENDING] {
        let old = find(facade, entity)?
            .eq("vaultItemId", Value::string(&item_id))
            .list()?;
        for one in old.iter() {
            one.delete(facade)?;
        }
    }
    let mut held = crate::machine::delete_for_deleted(facade, &vault_id, Some(&item_id))?;
    held.extend(crate::lease::end_for_deleted(facade, &vault_id, Some(&item_id))?.into_keys());
    let rotate = rotate_at_source(std::iter::once(&row), &held);
    row.delete(facade)?;
    bump_revision(facade, &mut vault)?;
    events::write(
        facade,
        Event {
            kind: "VeItemDeleted",
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            ..Event::default()
        },
    )?;
    Ok(out([("vaultItemId", Value::string(item_id)), ("rotateItems", rotate)]))
}

/// `set#VaultItemRotation`: an operational item's own rotation age in days, over its type's (plans/archive/Vault-Instances.md
/// §4.7), by a manager of its vault; empty clears it, so the type's applies. An event, with no value.
fn set_vault_item_rotation(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let mut row = item_row(facade, &item_id)?;
    let vault_id = field(&row, "vaultId");
    vault_for(facade, &vault_id, &me, Access::Read, false).map_err(|_| fail(format!("No item {item_id}")))?;
    let mut vault = vault_for(facade, &vault_id, &me, Access::Manage, true)?;
    if field(&vault, "vaultKindEnumId") != OPERATIONAL {
        return Err(fail("A rotation age is an operational item's"));
    }
    let given = text(params, "rotationDays");
    let days = if given.is_empty() {
        None
    } else {
        Some(
            given
                .parse::<i64>()
                .ok()
                .filter(|days| (1..=3650).contains(days))
                .ok_or_else(|| fail("rotationDays is a whole number of days from 1 to 3650, or empty"))?,
        )
    };
    row.set("rotationDays", days.map_or(Value::Null, Value::I64));
    row.update(facade)?;
    bump_revision(facade, &mut vault)?;
    events::write(
        facade,
        Event {
            kind: "VeItemUpdated",
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            detail: Some(match days {
                Some(days) => format!("rotation age {days} days"),
                None => "rotation age of its type".to_string(),
            }),
            ..Event::default()
        },
    )?;
    Ok(out([("rotationDays", days.map_or(Value::Null, Value::I64))]))
}

/// Keeps an item's revision as it is now in `VaultItemHistory`, with its wrapped key and body as they were, and
/// the oldest ones past the limits go ([`crate::limits::trim_history`]).
pub(crate) fn keep_history(
    facade: &EntityFacade,
    row: &EntityValue,
    by: Option<&str>,
    write: Write,
) -> Result<(), LibError> {
    crate::limits::trim_history(facade, &field(row, "vaultItemId"), write)?;
    let mut history = facade.make_value(ITEM_HISTORY)?;
    for name in [
        "vaultItemId",
        "revision",
        "vaultId",
        "itemKeyWrapEnumId",
        "wrappedItemKey",
        "keyVersion",
        "bodyCipher",
        "bodyBytes",
        "vaultItemTypeId",
        "bindingKey",
        "itemName",
    ] {
        if let Some(given) = row.get(name).cloned() {
            history.set(name, given);
        }
    }
    if field(row, "bodyBytes").is_empty() {
        // a row loaded by hand with no size: its earlier revision has one
        set_body(&mut history, field(row, "bodyCipher"));
    }
    history.set("changedDate", now());
    if let Some(by) = by {
        history.set("changedByUserId", Value::string(by));
    }
    history.create(facade)
}

/// What a member's client tells of who made a deposit (the vault crate's `deposit_origin`): proved by a lease key the
/// member checked, by one they have not checked, by another than the one they checked, or not by the server's.
const ORIGINS: [&str; 4] = ["proved", "unchecked", "otherKey", "refuted"];

/// The origin a client told; one that told none, or another word, has not looked.
pub(crate) fn origin_told(given: &str) -> &'static str {
    ORIGINS
        .into_iter()
        .find(|origin| *origin == given)
        .unwrap_or("unchecked")
}

/// `take#VaultDeposit`: a member who may write takes in an item the server deposited (a provision's, or a rotation's new
/// revision, §3.2, §4.7): its item key, which their client unwrapped with the deposit key's private half and wrapped by
/// the vault key (`deposit_adopt`), at the vault's current key version, naming the revision it was made from. The body
/// stays as it is, so no client sends one; the revision before is kept as history. A lease can name the item after
/// this. An event. `origin` is what the member's client found of who made it ([`ORIGINS`]): kept with the item until its
/// next write and in the event, for who approves a lease of it.
fn take_vault_deposit(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let item_id = required(params, "vaultItemId")?;
    let mut row = item_row(facade, &item_id)?;
    let vault_id = field(&row, "vaultId");
    vault_for(facade, &vault_id, &me, Access::Read, false).map_err(|_| fail(format!("No item {item_id}")))?;
    let mut vault = vault_for(facade, &vault_id, &me, Access::Write, true)?;
    if field(&row, "itemKeyWrapEnumId") != "VwDeposit" {
        return Err(fail(format!("Item {item_id} is not a deposit: it is taken in already")));
    }
    let revision = int_field(&row, "revision");
    if int(params, "expectedRevision") != Some(revision) {
        return Err(fail(format!(
            "The item changed since you read it (revision {revision}): read it again"
        )));
    }
    let current = int_field(&vault, "keyVersion");
    if int(params, "keyVersion") != Some(current) || int_field(&row, "keyVersion") != current {
        return Err(fail(format!(
            "The vault key changed (version {current}): open the vault again and take it in at the current version"
        )));
    }
    let wrapped = required(params, "wrappedItemKey")?;
    check_hex("wrappedItemKey", &wrapped, MAX_WRAP_HEX)?;
    let origin = origin_told(&text(params, "origin"));
    keep_history(facade, &row, Some(&me), Write::Needed)?;
    row.set("itemKeyWrapEnumId", Value::string("VwVault"));
    row.set("wrappedItemKey", Value::string(wrapped));
    row.set("depositSignature", Value::Null);
    row.set("depositOrigin", Value::string(origin));
    row.set("revision", Value::I64(revision + 1));
    row.set("lastModifiedDate", now());
    row.set("lastModifiedByUserId", Value::string(&me));
    row.update(facade)?;
    bump_revision(facade, &mut vault)?;
    events::write(
        facade,
        Event {
            kind: "VeItemUpdated",
            vault_id: Some(&vault_id),
            item_id: Some(&item_id),
            key_version: Some(current),
            detail: Some(format!(
                "{} taken in from the deposit key; who deposited it: {origin}",
                field(&row, "bindingKey")
            )),
            ..Event::default()
        },
    )?;
    Ok(out([("revision", Value::I64(revision + 1))]))
}

/// At each start (the vault extension's after-boot): an item written before rotation ages has no `rotatedDate`; it is
/// given the time of this start, so its age counts from the upgrade and not from when it was made, and the rotation
/// job does not find every older item due at once. Items written since set it themselves, so this changes rows once. A
/// failure is logged.
pub fn backfill_rotated_dates(factory: &moqui_core::context::ExecutionContextFactory) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let _authz = authz_off();
    let filled = (|| -> Result<usize, LibError> {
        let tx = facade.transactions_for(ITEM)?;
        tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            let mut filled = 0;
            for mut row in find(&facade, ITEM)?
                .eq("rotatedDate", Value::Null)
                .list()?
                .into_values()
            {
                row.set("rotatedDate", now());
                row.update(&facade)?;
                filled += 1;
            }
            Ok(filled)
        })
    })();
    match filled {
        Ok(0) => {}
        Ok(count) => tracing::info!("Vaults: {count} items written before rotation ages count their age from now"),
        Err(err) => tracing::error!("Vaults: the rotation dates of older items were not set: {err}"),
    }
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
