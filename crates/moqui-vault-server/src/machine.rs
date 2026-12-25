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

//! Machine access (plans/archive/Vault-Instances.md §3.8): an environment that needs unattended work holds the item keys of
//! the items its operations need, sealed by the vault crate's AEAD under the server's machine key with the environment,
//! vault and item ids as associated data, so a row moved to another environment or item does not open.
//!
//! - A holder of `VAULT_ADMIN` asks for it (`ask#VaultMachineAccess`): the server makes a lease for the grant, which a
//!   member with the approve role approves in their client as any lease. Once it opens on the member that asked
//!   ([`complete_grant`]), each item key is sealed under the machine key into a `VaultMachineAccess` row, with a
//!   `VeMachineGiven` event, and the lease ends.
//! - The machine key is the keyring's `vault-machine` key (Sealed-Secrets S1, HKDF of its active version with the
//!   label `vault-machine`, [`machine_key`]), under the root key like every keyring version. With no keyring (no seal)
//!   it is HKDF of `entity-facade@crypt-pass` with that label, read through the factory's secret handle. A row sealed
//!   under an earlier key (a version before a rotation of `vault-machine`, or the field pass before the keyring or
//!   before its rotation) still opens, and is sealed again under the active key at its next use.
//!   The column is not an entity `encrypt="true"` field, so no find, cache, export or sync decrypts it; only this code
//!   opens it.
//! - An operation of the environment uses it as a lease approved by "machine" ([`machine_lease`]). The environment is
//!   the operation's own: the provision, deploy and rotation operations (M1, M3, M5) pass the `InstanceEnvironment` of
//!   the instance they act on, never one a request names, so an environment reaches only the items it was given.
//! - The row keeps where the operations took the item, for a value that goes into a container (`places`): one that would
//!   take it to another Docker host or image repository does not run under machine access until a member approved a
//!   lease for it once, or gave machine access again ([`changed_place`], [`note_places`]).
//! - An item written with a new item key (decision (c) of §9, after a key-version change) leaves the sealed key stale:
//!   the row is marked stale at that write, and a lease under it is refused until machine access is given again.
//! - Revoking it deletes the sealed keys, ends the machine leases of the environment open on the vault, and names the
//!   items to rotate, since the server could have kept them (`revoke#VaultMachineAccess`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::framework_thread;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityFind};
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{Value, ValueMap};
use moqui_vault::lease::{Lease, LeaseItem};
use moqui_vault::rng::OsRng;
use moqui_vault::text::{hex, unhex};
use moqui_vault::vault::ItemRef;
use moqui_vault::Key32;

use crate::common::{
    authz_off, check_id, fail, field, find, has_permission, int_field, now, out, refused, required, text, user, value,
    vault_for, vault_row, Access, Out, Params, MACHINE_ACCESS,
};
use crate::events::{self, Event};
use crate::lease::{lease_json, registry, services::bindings_param, Ask, LeaseRegistry};

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, ask_vault_machine_access)?;
    moqui_core::rust_service!(map, list_vault_machine_access)?;
    moqui_core::rust_service!(map, revoke_vault_machine_access)?;
    Ok(())
}

/// The operation a grant's lease names.
const GRANT: &str = "machine-access";

const CRYPT_PASS: &str = "entity-facade@crypt-pass";
const CRYPT_PASS_OLD: &str = "entity-facade@crypt-pass-old";

/// The label of the machine key under a `vault-machine` version of the keyring, and of the key from the field pass
/// before the keyring.
const MACHINE_LABEL: &str = "vault-machine";

/// The server's machine key, to seal under: the keyring's active `vault-machine` version (plans/archive/Sealed-Secrets.md S1),
/// else, with no keyring (no seal), HKDF of the field pass, read through the factory's secret handle as the entity
/// facade's cipher is made from it.
pub(crate) fn machine_key() -> Result<Key32, LibError> {
    if let Some(keys) = moqui_core::seal::keyring::sealing_keys(moqui_core::seal::keyring::VAULT_MACHINE, MACHINE_LABEL)
        .map_err(|err| {
            fail(format!(
                "Machine access: the keyring's vault-machine key: {}",
                err.message()
            ))
        })?
    {
        return keys
            .into_iter()
            .next()
            .map(|(_, key)| key)
            .ok_or_else(|| fail("Machine access: the keyring gave no vault-machine key"));
    }
    let pass = crate::common::server_secret(CRYPT_PASS)?.ok_or_else(|| {
        fail("Machine access needs entity-facade@crypt-pass, which the first start generates into the seal's store")
    })?;
    Ok(moqui_vault::machine::machine_key_from_crypt_pass(pass.as_bytes()))
}

/// The machine keys a row sealed before may be under, newest first: the keyring's versions that still decrypt after
/// the active one, then the keys of the field pass and of the pass before its rotation (rows sealed before the
/// keyring, or before a rotation of the pass).
fn earlier_machine_keys() -> Vec<Key32> {
    let mut out = Vec::new();
    match moqui_core::seal::keyring::sealing_keys(moqui_core::seal::keyring::VAULT_MACHINE, MACHINE_LABEL) {
        Ok(Some(keys)) => out.extend(keys.into_iter().skip(1).map(|(_, key)| key)),
        Ok(None) => {}
        Err(err) => tracing::error!("Machine access: the keyring's earlier vault-machine keys: {err}"),
    }
    for selector in [CRYPT_PASS, CRYPT_PASS_OLD] {
        // the shipped default of crypt-pass-old is the public default pass, which never sealed a row
        if let Ok(Some(pass)) = crate::common::server_secret(selector) {
            out.push(moqui_vault::machine::machine_key_from_crypt_pass(pass.as_bytes()));
        }
    }
    out
}

/// Asks for a grant's lease: the items an environment's operations need, by binding, approved as any lease. Its
/// statement to approve; [`complete_grant`] seals the keys once it opens.
pub fn ask_grant(
    registry: &LeaseRegistry,
    facade: &EntityFacade,
    environment_id: &str,
    vault_id: &str,
    bindings: &[String],
) -> Result<Lease, LibError> {
    check_id("environmentId", environment_id)?;
    registry.ask(
        facade,
        &Ask {
            vault_id,
            bindings,
            operation: &format!("{GRANT} for environment {environment_id}"),
            limit: None,
            environment_id: Some(environment_id),
        },
    )
}

/// Waits up to `timeout` for a grant's lease to open here, then seals each item key under the machine key for the
/// environment, writes the `VaultMachineAccess` rows and their events, and ends the lease.
pub fn complete_grant(
    registry: &LeaseRegistry,
    facade: &EntityFacade,
    lease_id: &str,
    timeout: Duration,
) -> Result<(), LibError> {
    /// The grant's lease ends however this returns: its keys never outlive the grant.
    struct EndLease<'a> {
        registry: &'a LeaseRegistry,
        facade: &'a EntityFacade,
        lease_id: &'a str,
    }
    impl Drop for EndLease<'_> {
        fn drop(&mut self) {
            if let Err(err) = self.registry.end(self.facade, self.lease_id) {
                self.registry.forget(self.lease_id);
                tracing::error!("Vault: the grant's lease {} was not marked ended: {err}", self.lease_id);
            }
        }
    }
    let _end = EndLease {
        registry,
        facade,
        lease_id,
    };
    // the environment and the vault as this member asked them, never read back from the row's unsigned columns
    let environment_id = registry
        .environment_of(lease_id)
        .ok_or_else(|| fail(format!("The lease {lease_id} grants no machine access")))?;
    let lease = registry
        .held_lease(lease_id)
        .ok_or_else(|| fail(format!("The lease {lease_id} has ended")))?;
    registry.wait_open(facade, lease_id, timeout)?;
    let _authz = authz_off();
    let machine_key = machine_key()?;
    let keys = registry.item_keys(lease_id)?;
    let tx = facade.transactions_for(MACHINE_ACCESS)?;
    tx.run(moqui_core::transaction::TransactionAttribute::UseOrBegin, None, || {
        // the vault's row is locked first, as a deletion, a removal and a write of an item lock it: what they did since the
        // approval is seen here, and what they do next finds the rows written here
        vault_row(facade, &lease.vault_id, true)?;
        let row = find(facade, crate::common::LEASE)?
            .eq("leaseId", Value::string(lease_id))
            .for_update(true)
            .one()?
            .filter(|row| field(row, "statusId") == crate::lease::OPEN)
            .ok_or_else(|| fail(format!("The lease {lease_id} has ended")))?;
        let approver = field(&row, "approvedByUserId");
        for (item_id, item_key) in &keys {
            require_unchanged(facade, &lease, item_id, item_key)?;
            let sealed = moqui_vault::machine::seal(
                &machine_key,
                &environment_id,
                &lease.vault_id,
                item_id,
                item_key,
                &mut OsRng,
            );
            let existing = find(facade, MACHINE_ACCESS)?
                .eq("environmentId", Value::string(&environment_id))
                .eq("vaultItemId", Value::string(item_id))
                .one()?;
            if let Some(existing) = existing {
                existing.delete(facade)?;
            }
            let mut access = facade.make_value(MACHINE_ACCESS)?;
            access.set("environmentId", Value::string(&environment_id));
            access.set("vaultItemId", Value::string(item_id));
            access.set("vaultId", Value::string(&lease.vault_id));
            access.set("sealedItemKey", Value::string(hex(&sealed)));
            access.set("grantedByUserId", Value::string(&approver));
            access.set("grantedDate", now());
            access.create(facade)?;
            events::write(
                facade,
                Event {
                    kind: "VeMachineGiven",
                    vault_id: Some(&lease.vault_id),
                    item_id: Some(item_id),
                    lease_id: Some(lease_id),
                    actor: Some(&approver),
                    detail: Some(format!("environment {environment_id}")),
                    ..Event::default()
                },
            )?;
        }
        Ok(())
    })
}

/// Refuses to seal the key of an item that is no longer the one the lease names, or that was written since under a new
/// key: the access would be stale as it is given.
fn require_unchanged(facade: &EntityFacade, lease: &Lease, item_id: &str, item_key: &Key32) -> Result<(), LibError> {
    let named = lease
        .items
        .iter()
        .find(|item| item.item_id == item_id)
        .ok_or_else(|| fail(format!("The lease does not name the item {item_id}")))?;
    let changed = || {
        fail(format!(
            "The item bound to {} was changed or deleted since the lease was asked for: ask for the machine access again",
            named.binding
        ))
    };
    let row = find(facade, crate::common::ITEM)?
        .eq("vaultItemId", Value::string(item_id))
        .one()?
        .ok_or_else(changed)?;
    let item = ItemRef {
        vault_id: &lease.vault_id,
        item_id,
        key_version: lease.key_version,
        label: Some(moqui_vault::names::ItemLabel {
            item_type: &named.item_type,
            binding: &named.binding,
            name: &named.name,
        }),
    };
    let same = field(&row, "vaultId") == lease.vault_id
        && field(&row, "bindingKey") == named.binding
        && int_field(&row, "keyVersion") == i64::try_from(lease.key_version).unwrap_or(-1);
    let sealed = moqui_vault::text::unhex(&field(&row, "bodyCipher")).map_err(refused)?;
    if !same || moqui_vault::vault::open_item_body(item_key, item, &sealed).is_err() {
        return Err(changed());
    }
    Ok(())
}

/// An environment's operation under its machine access (§3.8): a lease of the named items approved by "machine",
/// opened at once from the sealed keys. A binding the environment holds no access to is refused.
pub fn machine_lease(
    registry: &LeaseRegistry,
    facade: &EntityFacade,
    environment_id: &str,
    vault_id: &str,
    bindings: &[String],
    operation: &str,
) -> Result<Lease, LibError> {
    let machine_key = machine_key()?;
    let open_key = |item: &LeaseItem| -> Result<Key32, LibError> {
        let row = find(facade, MACHINE_ACCESS)?
            .eq("environmentId", Value::string(environment_id))
            .eq("vaultItemId", Value::string(&item.item_id))
            .one()?
            .ok_or_else(|| {
                fail(format!(
                    "Environment {environment_id} has no machine access to {}",
                    item.binding
                ))
            })?;
        if field(&row, "vaultId") != vault_id {
            return Err(fail(format!(
                "Environment {environment_id} has no machine access to {}",
                item.binding
            )));
        }
        if !field(&row, "staleDate").is_empty() {
            return Err(fail(format!(
                "Environment {environment_id}'s machine access to {} is stale: the item was written with a new item key; \
                 give machine access again (reasonCode machineAccessStale)",
                item.binding
            )));
        }
        let sealed = unhex(&field(&row, "sealedItemKey")).map_err(refused)?;
        match moqui_vault::machine::open(&machine_key, environment_id, vault_id, &item.item_id, &sealed) {
            Ok(key) => Ok(key),
            Err(err) => {
                // sealed under an earlier key (a keyring version before the rotation, or the field pass before the
                // keyring or its rotation): opened with it and sealed again under the active one
                let Some(key) = earlier_machine_keys().iter().find_map(|old| {
                    moqui_vault::machine::open(old, environment_id, vault_id, &item.item_id, &sealed).ok()
                }) else {
                    return Err(refused(err));
                };
                let resealed =
                    moqui_vault::machine::seal(&machine_key, environment_id, vault_id, &item.item_id, &key, &mut OsRng);
                let mut row = row.clone();
                row.set("sealedItemKey", Value::string(hex(&resealed)));
                row.update(facade)?;
                Ok(key)
            }
        }
    };
    let lease = registry.open_with_keys(
        facade,
        &Ask {
            vault_id,
            bindings,
            operation,
            limit: None,
            environment_id: Some(environment_id),
        },
        &open_key,
    )?;
    for item in &lease.items {
        events::write(
            facade,
            Event {
                kind: "VeMachineUsed",
                vault_id: Some(vault_id),
                item_id: Some(&item.item_id),
                lease_id: Some(&lease.lease_id),
                actor: Some("machine"),
                detail: Some(format!("environment {environment_id}: {operation}")),
                ..Event::default()
            },
        )?;
    }
    Ok(lease)
}

/// The environment's `VaultMachineAccess` row to the item bound to `binding` in the vault, if it has one.
fn access_to(
    facade: &EntityFacade,
    environment_id: &str,
    vault_id: &str,
    binding: &str,
) -> Result<Option<moqui_core::entity::EntityValue>, LibError> {
    let Some(item) = find(facade, crate::common::ITEM)?
        .eq("vaultId", Value::string(vault_id))
        .eq("bindingKey", Value::string(binding))
        .one()?
    else {
        return Ok(None);
    };
    find(facade, MACHINE_ACCESS)?
        .eq("environmentId", Value::string(environment_id))
        .eq("vaultItemId", Value::string(field(&item, "vaultItemId")))
        .one()
}

/// The kind of a place, its first word.
fn kind_of(place: &str) -> &str {
    place.split_whitespace().next().unwrap_or_default()
}

/// The first of `places` (a binding and where its value goes now) that is none of those the environment's operations
/// took the item to ([`note_places`]), in words that name both; none when every item goes where one went, or none of the
/// kind was kept yet.
pub fn changed_place(
    facade: &EntityFacade,
    environment_id: &str,
    vault_id: &str,
    places: &[(String, String)],
) -> Result<Option<String>, LibError> {
    let _authz = authz_off();
    for (binding, place) in places {
        let Some(access) = access_to(facade, environment_id, vault_id, binding)? else {
            continue;
        };
        let kept = field(&access, "places");
        let mut of_kind = kept.lines().filter(|line| kind_of(line) == kind_of(place)).peekable();
        let Some(first) = of_kind.peek().copied() else {
            continue;
        };
        if !of_kind.any(|line| line == place) {
            return Ok(Some(format!("{binding} went to {first}, and would go to {place} now")));
        }
    }
    Ok(None)
}

/// Keeps `places` with the environment's machine access to their items, for [`changed_place`]: those of an operation an
/// approver's lease opened the items for, or the first ones. An item it has no access to is passed over.
pub fn note_places(
    facade: &EntityFacade,
    environment_id: &str,
    vault_id: &str,
    places: &[(String, String)],
) -> Result<(), LibError> {
    let _authz = authz_off();
    for (binding, place) in places {
        let Some(mut access) = access_to(facade, environment_id, vault_id, binding)? else {
            continue;
        };
        let kept = field(&access, "places");
        if kept.lines().any(|line| line == place) {
            continue;
        }
        let mut lines: Vec<&str> = kept.lines().collect();
        lines.push(place);
        access.set("places", Value::string(lines.join("\n")));
        access.update(facade)?;
    }
    Ok(())
}

/// `moqui_core::vault_hooks::machine_run`: `body` under a machine lease of `bindings` for the environment, on the entered
/// factory's registry, ended when `body` returns. The vault is the one the environment's machine access to those items
/// is in; a binding it holds no access to is refused, naming what to give.
pub(crate) fn hook_machine_run(
    environment_id: &str,
    bindings: &[String],
    operation: &str,
    body: &mut dyn FnMut() -> Result<(), LibError>,
) -> Result<(), LibError> {
    let factory = factory()?;
    let facade = factory.entity().ok_or_else(|| fail("No entity facade is installed"))?;
    let registry = registry(&factory);
    let vault_id = {
        let _authz = authz_off();
        let mut vault_id: Option<String> = None;
        for binding in bindings {
            let mut found = None;
            for access in find(&facade, MACHINE_ACCESS)?
                .eq("environmentId", Value::string(environment_id))
                .list()?
                .iter()
            {
                let item = find(&facade, crate::common::ITEM)?
                    .eq("vaultItemId", Value::string(field(access, "vaultItemId")))
                    .one()?;
                if item.is_some_and(|item| field(&item, "bindingKey") == *binding) {
                    found = Some(field(access, "vaultId"));
                    break;
                }
            }
            let Some(found) = found else {
                return Err(fail(format!(
                    "Environment {environment_id} has no machine access to {binding}: give it in System › Vaults \
                     (reasonCode machineAccessMissing)"
                )));
            };
            if vault_id.as_ref().is_some_and(|vault_id| *vault_id != found) {
                return Err(fail("A machine lease is of one vault: these items are in two"));
            }
            vault_id = Some(found);
        }
        vault_id.ok_or_else(|| fail("A machine lease names at least one item"))?
    };
    let lease = {
        let _authz = authz_off();
        machine_lease(&registry, &facade, environment_id, &vault_id, bindings, operation)?
    };
    let ran = crate::lease::run_under(&lease.lease_id, body);
    if let Err(err) = registry.end(&facade, &lease.lease_id) {
        registry.forget(&lease.lease_id);
        tracing::error!(
            "Vault: the machine lease {} was not marked ended: {err}",
            lease.lease_id
        );
    }
    ran
}

fn factory() -> Result<Arc<ExecutionContextFactory>, LibError> {
    moqui_core::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| fail("No execution context is entered"))
}

/// `ask#VaultMachineAccess`: a holder of `VAULT_ADMIN` asks to give an environment machine access to named items. The
/// grant's lease to approve; once an approver approves it, the member that asked seals the keys and ends the lease.
fn ask_vault_machine_access(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    user()?;
    if !has_permission("VAULT_ADMIN")? {
        return Err(fail("Giving machine access needs the VAULT_ADMIN permission"));
    }
    let environment_id = required(params, "environmentId")?;
    let vault_id = required(params, "vaultId")?;
    let bindings = bindings_param(params)?;
    let factory = factory()?;
    let registry = registry(&factory);
    let lease = ask_grant(&registry, facade, &environment_id, &vault_id, &bindings)?;
    let limit = Duration::from_millis(u64::try_from(lease.expires_at - crate::common::now_millis()).unwrap_or(0));
    let lease_id = lease.lease_id.clone();
    // the grant completes on this member once the lease opens: a thread of its own waits for it (the lease's row
    // wakes it at its approval, or its poll finds it)
    let spawned = std::thread::Builder::new()
        .name(format!("vault-grant-{lease_id}"))
        .spawn(framework_thread(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            let Some(facade) = factory.entity() else {
                return;
            };
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                complete_grant(&registry, &facade, &lease_id, limit)
            }));
            match ran {
                Ok(Ok(())) => tracing::info!("Vault: machine access given under lease {lease_id}"),
                Ok(Err(err)) => tracing::warn!("Vault: machine access under lease {lease_id} was not given: {err}"),
                Err(_) => tracing::error!("Vault: machine access under lease {lease_id} failed"),
            }
        }));
    if let Err(err) = spawned {
        return Err(fail(format!("The grant could not wait for its approval: {err}")));
    }
    Ok(out([
        ("leaseId", Value::string(&lease.lease_id)),
        ("lease", value(&lease_json(&lease))),
    ]))
}

/// `list#VaultMachineAccess`: a vault's machine access to its members, or an environment's to a holder of
/// `VAULT_ADMIN`: which items, for which environment, given by whom and when; never a sealed key.
fn list_vault_machine_access(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    let me = user()?;
    let vault_id = text(params, "vaultId");
    let environment_id = text(params, "environmentId");
    let mut found = find(facade, MACHINE_ACCESS)?;
    if !vault_id.is_empty() {
        vault_for(facade, &vault_id, &me, Access::Read, false)?;
        found = found.eq("vaultId", Value::string(&vault_id));
    } else if !has_permission("VAULT_ADMIN")? {
        return Err(fail("Name a vault you are a member of"));
    }
    if !environment_id.is_empty() {
        found = found.eq("environmentId", Value::string(&environment_id));
    }
    let rows = found.list()?;
    let mut listed = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        let mut map = ValueMap::default();
        for name in [
            "environmentId",
            "vaultItemId",
            "vaultId",
            "grantedByUserId",
            "grantedDate",
            "staleDate",
        ] {
            if let Some(given) = row.get(name) {
                map.insert(name.to_string(), given.clone());
            }
        }
        if let Some(item) = find(facade, crate::common::ITEM)?
            .eq("vaultItemId", Value::string(field(row, "vaultItemId")))
            .one()?
        {
            map.insert("bindingKey".to_string(), Value::string(field(&item, "bindingKey")));
            map.insert("itemName".to_string(), Value::string(field(&item, "itemName")));
        }
        listed.push(Value::Map(map));
    }
    Ok(out([("accessList", Value::List(listed))]))
}

/// Deletes the machine access rows of `found`, each with its event; the ids of their items, once each, which are to be
/// rotated at their source, since the server could have kept their keys.
fn delete_access(facade: &EntityFacade, found: EntityFind, why: &str) -> Result<BTreeSet<String>, LibError> {
    let mut items = BTreeSet::new();
    for row in found.list()?.iter() {
        let (vault_id, item_id) = (field(row, "vaultId"), field(row, "vaultItemId"));
        row.delete(facade)?;
        events::write(
            facade,
            Event {
                kind: "VeMachineRevoked",
                vault_id: Some(&vault_id),
                item_id: Some(&item_id),
                detail: Some(format!("environment {}{why}", field(row, "environmentId"))),
                ..Event::default()
            },
        )?;
        items.insert(item_id);
    }
    Ok(items)
}

/// The machine access to a deleted vault, or to one deleted item of it, deleted in the caller's transaction whatever its
/// environment; the ids of the items it gave.
pub(crate) fn delete_for_deleted(
    facade: &EntityFacade,
    vault_id: &str,
    item_id: Option<&str>,
) -> Result<BTreeSet<String>, LibError> {
    let mut found = find(facade, MACHINE_ACCESS)?.eq("vaultId", Value::string(vault_id));
    if let Some(item_id) = item_id {
        found = found.eq("vaultItemId", Value::string(item_id));
    }
    delete_access(facade, found, ": what it opened was deleted")
}

/// `revoke#VaultMachineAccess`: a holder of `VAULT_ADMIN` deletes an environment's sealed keys of a vault (or of one
/// item), with an event each. The items to rotate at their source, since the server could have kept them.
fn revoke_vault_machine_access(params: &Params, facade: &EntityFacade) -> Out {
    let _authz = authz_off();
    user()?;
    if !has_permission("VAULT_ADMIN")? {
        return Err(fail("Revoking machine access needs the VAULT_ADMIN permission"));
    }
    let environment_id = required(params, "environmentId")?;
    let vault_id = required(params, "vaultId")?;
    // locked: a grant being completed, or a machine lease being opened, comes before this and is seen, or after it
    vault_row(facade, &vault_id, true)?;
    let item_id = text(params, "vaultItemId");
    let mut found = find(facade, MACHINE_ACCESS)?
        .eq("environmentId", Value::string(&environment_id))
        .eq("vaultId", Value::string(&vault_id));
    if !item_id.is_empty() {
        found = found.eq("vaultItemId", Value::string(&item_id));
    }
    let rotate: Vec<Value> = delete_access(facade, found, "")?
        .into_iter()
        .map(Value::string)
        .collect();
    // the machine leases of the environment open on the vault end too: the server forgets their keys
    let open = find(facade, crate::common::LEASE)?
        .eq("vaultId", Value::string(&vault_id))
        .eq("environmentId", Value::string(&environment_id))
        .eq("machineAccess", Value::string("Y"))
        .eq("statusId", Value::string(crate::lease::OPEN))
        .list()?;
    for lease in open.iter() {
        let lease_id = field(lease, "leaseId");
        crate::lease::mark_ended(
            facade,
            &lease_id,
            crate::lease::REVOKED,
            None,
            "its machine access was revoked",
        )?;
        crate::lease::tell_member(facade, &lease_id, &field(lease, "clusterMemberId"), "revoked");
    }
    Ok(out([
        ("revokedCount", Value::I64(rotate.len() as i64)),
        ("rotateItemIds", Value::List(rotate)),
    ]))
}
