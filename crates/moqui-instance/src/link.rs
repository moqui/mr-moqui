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

//! The manager's rules of the manager link (plans/archive/Vault-Instances.md §4.4), on its rows; the link itself is the host's
//! (`moqui_host::manage_link`), which calls these.
//!
//! - **Pairing.** A provision gives a new mr-moqui instance a one-time token as a file (§4.2), and System › Instances
//!   makes a code for an instance the manager did not make ([`make_pairing_code`]). Either is kept only as its SHA-256
//!   on the instance's row, with when it stops working (15 minutes). [`pair`] takes it once: it must match that row's
//!   hash and be in time, and it is cleared as the instance's link key and bundle key are pinned on the row, so it
//!   works once, for that instance only.
//! - **Approvers.** At pairing the instance takes its environment's approvers' signing keys (the Ed25519 halves of
//!   their personal keys), version 1, and pins them; the row keeps what it was given. A changed set goes to it signed
//!   by an approver of the set it pinned ([`check_approver_update`], `moqui_vault::approvers`).
//! - **Calls.** Each call of the manager on an instance is checked against the instance's environment and the caller
//!   ([`check_caller`]): INSTANCE_ADMIN, and a member of the environment's approver group when it names one.
//! - **The bootstrap bundle.** A provision holds the new instance's bootstrap secrets in memory ([`hold_bundle`]), never
//!   in a row, until the instance takes them over the link sealed to the bundle key it pinned ([`take_bundle`]); a
//!   manager restart or the token's 15 minutes end them.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_vault::approvers::{Approver, ApproverSet};
use serde_json::json;
use sha2::Digest as _;
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

use crate::common::{
    authz_off, detail, fail, field, find, new_credential, one, require_instance_admin, Parts, APP_INSTANCE,
    ENVIRONMENT, INSTANCE_DETAIL, INSTANCE_PAIRING,
};

/// An instance the manager paired: its row, environment and approvers as pinned.
#[derive(Clone, Debug)]
pub struct Paired {
    pub app_instance_id: String,
    pub environment_id: String,
    pub approvers: ApproverSet,
}

/// An instance whose link key is pinned: what a link of that key is for.
#[derive(Clone, Debug)]
pub struct Linked {
    pub app_instance_id: String,
    pub environment_id: String,
    /// The hybrid key (`moqui_vault::hpke`) its bootstrap bundle is sealed to, pinned at pairing.
    pub bundle_key: Vec<u8>,
}

/// The manager's own link address and key fingerprint, which a provision gives a new mr-moqui instance in its settings
/// (`manage@url`, `manage@pin`; neither is a secret). The host sets them when it starts.
static MANAGER: Mutex<Option<(String, String)>> = Mutex::new(None);

/// Keep the manager's link URL and key fingerprint for the provisions of this process.
pub fn set_manager(url: &str, pin: &str) {
    *lock(&MANAGER) = Some((url.to_string(), pin.to_string()));
}

/// The manager's link URL and key fingerprint, once the host has set them and the URL is not empty.
#[must_use]
pub fn manager() -> Option<(String, String)> {
    lock(&MANAGER).clone().filter(|(url, _)| !url.is_empty())
}

/// The link server's deploy of a component on an instance, unsigned (M3, plans/archive/Vault-Instances.md §4.6): the manager's
/// own deploy, which the pinned link authorizes on the instance. The host installs it ([`install_link_deploy`]); it is
/// never a service's parameter, so only a deploy that passed [`crate::deploy`]'s gate, lease and approval sends one.
pub type LinkDeploy = fn(instance_id: &str, deploy: &str) -> Result<String, String>;

static LINK_DEPLOY: std::sync::OnceLock<LinkDeploy> = std::sync::OnceLock::new();

/// Install the link server's unsigned deploy: the host does, once.
pub fn install_link_deploy(deploy: LinkDeploy) {
    let _ = LINK_DEPLOY.set(deploy);
}

/// The unsigned deploy of `deploy` (the attestation's JSON shape) on the instance, over its link.
pub(crate) fn link_deploy(instance_id: &str, deploy: &str) -> Result<String, LibError> {
    let Some(send) = LINK_DEPLOY.get() else {
        return Err(fail(
            "This server takes no manager links: a deploy goes over an instance's link",
        ));
    };
    send(instance_id, deploy).map_err(|err| fail(format!("AppInstance {instance_id} refused the deploy: {err}")))
}

/// The link server's put-secret on an instance (`moqui operator secret put` over its link): a rotation's new value
/// (M5, plans/archive/Vault-Instances.md §4.7), from Rust, never a service's parameter. The host installs it
/// ([`install_link_put`]). An instance that is not linked now answers an error that starts `not linked`.
pub type LinkPut = fn(instance_id: &str, name: &str, value: &str) -> Result<(), String>;

static LINK_PUT: std::sync::OnceLock<LinkPut> = std::sync::OnceLock::new();

/// Install the link server's put-secret: the host does, once.
pub fn install_link_put(put: LinkPut) {
    let _ = LINK_PUT.set(put);
}

/// Put the secret `name` on the instance over its link: Err(None) when it is not linked now (SSH may take it), else
/// its refusal.
pub(crate) fn link_put(instance_id: &str, name: &str, value: &str) -> Result<(), Option<LibError>> {
    let Some(send) = LINK_PUT.get() else {
        return Err(None);
    };
    send(instance_id, name, value).map_err(|err| {
        if err.starts_with("not linked") {
            None
        } else {
            Some(fail(format!(
                "AppInstance {instance_id} refused the secret {name}: {err}"
            )))
        }
    })
}

/// Keep the schema hash an instance's link reported (`AppInstance.schemaHash`), which a deploy records before it and a
/// rollback compares (§4.6). An empty one (sealed) is not kept; a failure is logged.
pub fn note_schema(facade: &EntityFacade, instance_id: &str, schema_hash: &str) {
    if schema_hash.is_empty() {
        return;
    }
    let kept = (|| -> Result<(), LibError> {
        let _authz = authz_off();
        if let Some(row) = detail(facade, instance_id)? {
            if field(&row, "schemaHash") != schema_hash {
                let mut parts = Parts::new(instance_id);
                parts.set("schemaHash", Value::string(schema_hash));
                parts.store(facade)?;
            }
        }
        Ok(())
    })();
    if let Err(err) = kept {
        tracing::error!("Instances: the schema hash of AppInstance {instance_id} was not kept: {err}");
    }
}

fn sha256_hex(secret: &str) -> String {
    moqui_vault::text::hex(&sha2::Sha256::digest(secret.trim().as_bytes()))
}

/// Take a pairing token or code once (see the module doc): the instance whose row holds its hash, in time, pins
/// `key_fingerprint` (its link key) and `bundle_key`, and the token is cleared. Refused: an unknown, used or expired
/// secret, a bundle key that is not one, and an instance whose environment is gone.
///
/// Once: the row is read for update in a transaction and its hash checked again under that lock, and this process
/// takes one pairing at a time, so two calls with one token never both pair.
pub fn pair(facade: &EntityFacade, secret: &str, key_fingerprint: &str, bundle_key: &[u8]) -> Result<Paired, LibError> {
    const UNKNOWN: &str =
        "the pairing token or code is unknown, used or expired: make a new code in System › Instances";
    static PAIRING: Mutex<()> = Mutex::new(());
    let _authz = authz_off();
    if secret.trim().is_empty() || moqui_vault::hpke::PublicKey::from_bytes(bundle_key).is_err() {
        return Err(fail(UNKNOWN));
    }
    let hash = sha256_hex(secret);
    let _one = lock(&PAIRING);
    let tx = facade.transactions_for(INSTANCE_PAIRING)?;
    let taken = tx.run(
        TransactionAttribute::UseOrBegin,
        None,
        || -> Result<Result<Paired, &'static str>, LibError> {
            let Some(mut row) = find(facade, INSTANCE_PAIRING)?
                .eq("pairingTokenHash", Value::string(&hash))
                .for_update(true)
                .one()?
            else {
                return Ok(Err(UNKNOWN));
            };
            // the row was found by its hash, under its lock; compared again in constant time, so a match is never decided
            // by the database's comparison alone, and a token another call took meanwhile is gone from it
            if !bool::from(field(&row, "pairingTokenHash").as_bytes().ct_eq(hash.as_bytes())) {
                return Ok(Err(UNKNOWN));
            }
            let expires = row
                .get("pairingTokenExpireDate")
                .and_then(moqui_core::user::value_millis)
                .unwrap_or(0);
            let id = field(&row, "appInstanceId");
            row.set("pairingTokenHash", Value::Null);
            row.set("pairingTokenExpireDate", Value::Null);
            if expires <= moqui_core::user::now_millis() {
                // spent either way: an expired token is cleared, so it is refused the same again
                row.update(facade)?;
                tracing::warn!("Manager link: an expired pairing token or code for AppInstance {id} was refused");
                return Ok(Err(UNKNOWN));
            }
            let Some(instance) = one(facade, APP_INSTANCE, "appInstanceId", &id)? else {
                row.update(facade)?;
                return Ok(Err(UNKNOWN));
            };
            if is_removed(&instance) {
                row.update(facade)?;
                tracing::warn!("Manager link: a pairing token or code for the removed AppInstance {id} was refused");
                return Ok(Err(UNKNOWN));
            }
            let environment_id = field(&instance, "environmentId");
            let approvers = approver_set(facade, &environment_id, 1)?;
            if approvers.approvers.is_empty() {
                // nothing for the instance to check its recovery holders' keys against, and no approver can sign a new
                // set: it pairs, and pairs again once the environment has approvers with personal keys
                tracing::warn!(
                "Manager link: AppInstance {id} pins no approver: its environment {environment_id} names no approver \
                 group, or none of its members has a personal key; pair it again once one does"
            );
            }
            row.set("linkKeyHash", Value::string(key_fingerprint));
            row.set("linkBundleKey", Value::string(moqui_vault::text::hex(bundle_key)));
            row.set("linkPairedDate", moqui_core::user::now_value());
            // the new key may link from wherever it is
            row.set("linkMoveDate", moqui_core::user::now_value());
            // a new link key: what the old one's links proved or offered is not this one's (M6)
            row.set("linkSignPublic", Value::Null);
            row.update(facade)?;
            let mut parts = Parts::new(&id);
            parts.set("linkState", Value::string("paired"));
            parts.set("linkMember", Value::Null);
            parts.set("approverSet", Value::string(approvers_json(&approvers)));
            for name in [
                "unsealProofKey",
                "unsealProofTrust",
                "recoverySetId",
                "unsealKeyPublic",
                "unsealKeySignature",
                "unsealKeyExpireMillis",
            ] {
                parts.set(name, Value::Null);
            }
            parts.store(facade)?;
            tell_key(facade, &id, key_fingerprint)?;
            tracing::info!("Manager link: AppInstance {id} paired with link key {key_fingerprint}");
            Ok(Ok(Paired {
                app_instance_id: id,
                environment_id,
                approvers,
            }))
        },
    )?;
    taken.map_err(fail)
}

/// A pairing code for `instance_id`, an instance the manager did not make (§4.4: an existing server being adopted):
/// shown once, kept as its hash, good for 15 minutes. INSTANCE_ADMIN and the environment's approver group.
pub fn make_pairing_code(facade: &EntityFacade, instance_id: &str) -> Result<Zeroizing<String>, LibError> {
    // the caller is checked under its own authorization: with it disabled, both checks would pass
    let row = instance(facade, instance_id)?;
    check_caller(facade, &row)?;
    if is_removed(&row) {
        return Err(fail(format!(
            "AppInstance {instance_id} is removed, and its link ended for good: no code pairs it (reasonCode removed)"
        )));
    }
    let _authz = authz_off();
    let code = new_credential();
    let expires = moqui_core::user::now_millis() + crate::kinds::PAIRING_TOKEN_MINUTES * 60 * 1000;
    let mut parts = Parts::new(instance_id);
    parts.set("pairingTokenHash", Value::string(sha256_hex(&code)));
    parts.set("pairingTokenExpireDate", moqui_core::user::stamp_value(expires));
    parts.store(facade)?;
    tracing::info!("Manager link: a pairing code was made for AppInstance {instance_id}");
    Ok(code)
}

/// Whether the instance is wanted removed: whoever still shows its link key holds a volume it left, so it is no link's.
pub(crate) fn is_removed(instance: &EntityValue) -> bool {
    field(instance, "desiredStateEnumId") == "IdsRemoved"
}

/// The instance whose pinned link key is `key_fingerprint`, or none: a key never paired, or revoked, or a removed
/// instance's.
pub fn linked(facade: &EntityFacade, key_fingerprint: &str) -> Result<Option<Linked>, LibError> {
    if key_fingerprint.is_empty() {
        return Ok(None);
    }
    let _authz = authz_off();
    let row = find(facade, INSTANCE_DETAIL)?
        .eq("linkKeyHash", Value::string(key_fingerprint))
        .one()?;
    Ok(row.filter(|row| !is_removed(row)).map(|row| Linked {
        app_instance_id: field(&row, "appInstanceId"),
        environment_id: field(&row, "environmentId"),
        bundle_key: moqui_vault::text::unhex(&field(&row, "linkBundleKey")).unwrap_or_default(),
    }))
}

/// Whether `key_fingerprint` is the link key pinned for `instance_id` now: no longer once the link was revoked, or the
/// instance paired again or was removed, on any cluster member.
pub fn is_pinned(facade: &EntityFacade, instance_id: &str, key_fingerprint: &str) -> Result<bool, LibError> {
    if key_fingerprint.is_empty() {
        return Ok(false);
    }
    let _authz = authz_off();
    let row = find(facade, INSTANCE_DETAIL)?
        .eq("appInstanceId", Value::string(instance_id))
        .select_field("linkKeyHash")
        .select_field("desiredStateEnumId")
        .one()?;
    Ok(row.is_some_and(|row| field(&row, "linkKeyHash") == key_fingerprint && !is_removed(&row)))
}

/// Tell this server and the other members of its cluster which link key `instance_id` has from the commit of the
/// running transaction on (empty: none), so each closes a link of another one (`moqui_core::notify::INSTANCE_LINK`). A
/// notice that cannot be sent is logged: a link's key is read again at its heartbeats and before each command.
fn tell_key(facade: &EntityFacade, instance_id: &str, key_fingerprint: &str) -> Result<(), LibError> {
    let message = moqui_core::notify::TopicMessage {
        origin_id: moqui_core::notify::origin_id().to_string(),
        message_id: String::new(),
        body: json!({ "appInstanceId": instance_id, "linkKeyHash": key_fingerprint }),
    };
    let (sender, id) = (facade.clone(), instance_id.to_string());
    let send = move || {
        if let Err(err) = moqui_core::cluster::publish(&sender, moqui_core::notify::INSTANCE_LINK, &message) {
            tracing::error!("Manager link: the change of AppInstance {id}'s link key was not told: {err}");
        }
    };
    let tx = facade.transactions_for(INSTANCE_PAIRING)?;
    if tx.in_transaction() {
        tx.on_commit(send)?;
    } else {
        send();
    }
    Ok(())
}

/// The fingerprints of every pinned link key which [`linked`] finds an instance by.
pub fn pinned_keys(facade: &EntityFacade) -> Result<Vec<String>, LibError> {
    let _authz = authz_off();
    let rows = find(facade, INSTANCE_DETAIL)?
        .select_field("linkKeyHash")
        .select_field("desiredStateEnumId")
        .list()?;
    Ok(rows
        .values()
        .iter()
        .filter(|row| !is_removed(row))
        .map(|row| field(row, "linkKeyHash"))
        .filter(|key| !key.is_empty())
        .collect())
}

/// The instance's row with its observed, pairing and seal fields (`AppInstanceDetail`, read only: an extension's
/// fields are written with [`crate::common::Parts`]), or an error naming it.
pub fn instance(facade: &EntityFacade, instance_id: &str) -> Result<EntityValue, LibError> {
    detail(facade, instance_id)?.ok_or_else(|| fail(format!("no AppInstance {instance_id}")))
}

/// The caller may call the manager link of `instance` (§4.4, Authorization): INSTANCE_ADMIN, and when the instance's
/// environment names an approver group, a member of it; a caller with authorization disabled (the framework's own
/// call, a job) passes, so a service checks its caller before it turns authorization off (the row reads here turn it
/// off for themselves).
pub fn check_caller(facade: &EntityFacade, instance: &EntityValue) -> Result<(), LibError> {
    require_instance_admin()?;
    let environment_id = field(instance, "environmentId");
    let Some(environment) = one(facade, ENVIRONMENT, "environmentId", &environment_id)? else {
        return Err(fail(format!(
            "AppInstance {} names no InstanceEnvironment",
            field(instance, "appInstanceId")
        )));
    };
    crate::actions::check_caller(&environment)
}

/// How the manager reaches `instance` (§4.4): its environment's transport, `link`, `ssh` or `both` (the link, and SSH
/// while it is down); `link` when the environment names none.
pub fn transport(facade: &EntityFacade, instance: &EntityValue) -> Result<&'static str, LibError> {
    let _authz = authz_off();
    let environment = one(facade, ENVIRONMENT, "environmentId", &field(instance, "environmentId"))?;
    Ok(match environment.map(|row| field(&row, "transportEnumId")).as_deref() {
        Some("ItrSsh") => "ssh",
        Some("ItrBoth") => "both",
        _ => "link",
    })
}

/// The environment's approvers now: each member of its approver group with an active personal key, as set `version`.
pub fn approver_set(facade: &EntityFacade, environment_id: &str, version: u64) -> Result<ApproverSet, LibError> {
    let _authz = authz_off();
    let group = one(facade, ENVIRONMENT, "environmentId", environment_id)?
        .map(|environment| field(&environment, "approverUserGroupId"))
        .unwrap_or_default();
    let mut approvers = Vec::new();
    if !group.is_empty() {
        let now = moqui_core::user::now_value();
        let members = find(facade, "moqui.security.UserGroupMember")?
            .eq("userGroupId", Value::string(&group))
            .list()?
            .into_values();
        for member in members {
            if !moqui_core::user::membership_open(&member, &now) {
                continue;
            }
            let user_id = field(&member, "userId");
            let key = find(facade, "moqui.security.vault.VaultPersonalKey")?
                .eq("userId", Value::string(&user_id))
                .eq("statusId", Value::string("VpkActive"))
                .one()?;
            let Some(key) = key else { continue };
            match moqui_vault::text::unhex(&field(&key, "verifyPublic"))
                .ok()
                .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
            {
                Some(verify_public) => approvers.push(Approver { user_id, verify_public }),
                None => tracing::error!(
                    "Manager link: the personal key of approver {user_id} has no signing key; it is left out"
                ),
            }
        }
    }
    Ok(ApproverSet { version, approvers }.sorted())
}

/// The approver set as the instance's row keeps it.
#[must_use]
pub fn approvers_json(set: &ApproverSet) -> String {
    json!({
        "version": set.version,
        "approvers": set.approvers.iter().map(|approver| json!({
            "userId": approver.user_id,
            "verifyPublic": moqui_vault::text::hex(&approver.verify_public),
        })).collect::<Vec<_>>(),
    })
    .to_string()
}

/// The approver set pinned on an instance's row; an empty set at version 0 when there is none or it does not read.
#[must_use]
pub fn pinned_approvers(row: &EntityValue) -> ApproverSet {
    let text = field(row, "approverSet");
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let approvers = parsed["approvers"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|approver| {
                    let key = moqui_vault::text::unhex(approver["verifyPublic"].as_str()?).ok()?;
                    Some(Approver {
                        user_id: approver["userId"].as_str()?.to_string(),
                        verify_public: <[u8; 32]>::try_from(key.as_slice()).ok()?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    ApproverSet {
        version: parsed["version"].as_u64().unwrap_or(0),
        approvers,
    }
}

/// A changed approver set for `instance_id`, signed by `signer`: checked against the set its row pinned, as the
/// instance checks it, before it is sent (the instance's own check is the one that protects it).
pub fn check_approver_update(
    facade: &EntityFacade,
    instance_id: &str,
    set: &ApproverSet,
    signer: &[u8],
    signature: &[u8],
) -> Result<(), LibError> {
    let row = instance(facade, instance_id)?;
    check_caller(facade, &row)?;
    set.verify_update(
        instance_id,
        &field(&row, "linkKeyHash"),
        &pinned_approvers(&row),
        signer,
        signature,
    )
    .map_err(|err| {
        fail(format!(
            "the approver set for AppInstance {instance_id} is refused: {err}"
        ))
    })
}

/// Keep `set` as the approvers `instance_id` pinned, once it took it.
pub fn store_approvers(facade: &EntityFacade, instance_id: &str, set: &ApproverSet) -> Result<(), LibError> {
    let _authz = authz_off();
    instance(facade, instance_id)?;
    let mut parts = Parts::new(instance_id);
    parts.set("approverSet", Value::string(approvers_json(set)));
    parts.store(facade)
}

/// [`note_state`] of a link that is up with the key `key_fingerprint`; false, and nothing written, when that key is no
/// longer pinned for the instance (a revoke, a pairing or a removal since). A row that does not read is logged and the link goes on:
/// its key is asked again at the next call.
pub fn note_linked(
    facade: &EntityFacade,
    instance_id: &str,
    key_fingerprint: &str,
    seal_state: &str,
    address: &str,
) -> bool {
    let _authz = authz_off();
    let noted = facade.transactions_for(INSTANCE_PAIRING).and_then(|tx| {
        tx.run(TransactionAttribute::UseOrBegin, None, || -> Result<bool, LibError> {
            // under the lock a revoke and a pairing take, so "linked" is never written over theirs
            let pinned = find(facade, INSTANCE_PAIRING)?
                .eq("appInstanceId", Value::string(instance_id))
                .for_update(true)
                .one()?
                .is_some_and(|row| field(&row, "linkKeyHash") == key_fingerprint)
                && !is_removed(&instance(facade, instance_id)?);
            if pinned {
                note_state(facade, instance_id, "linked", Some(seal_state), address);
            }
            Ok(pinned)
        })
    });
    noted.unwrap_or_else(|err| {
        tracing::error!("Manager link: the link state of AppInstance {instance_id} was not written: {err}");
        true
    })
}

/// Write what the link says of `instance_id`: its link state (linked, down, revoked), with the cluster member that holds
/// it while it is linked (this one), its seal state when known, and when; a failure is logged, since the link goes on
/// either way.
pub(crate) fn note_state(
    facade: &EntityFacade,
    instance_id: &str,
    link_state: &str,
    seal_state: Option<&str>,
    address: &str,
) {
    let _authz = authz_off();
    let written = (|| -> Result<(), LibError> {
        let row = instance(facade, instance_id)?;
        let mut parts = Parts::new(instance_id);
        parts.set("linkState", Value::string(link_state));
        parts.set("linkCheckedDate", moqui_core::user::now_value());
        let holder = (link_state == "linked").then(|| moqui_core::cluster::member_id(facade));
        parts.set("linkMember", holder.flatten().map_or(Value::Null, Value::string));
        if !address.is_empty() {
            parts.set("linkAddress", Value::string(address));
        }
        // Monitor (§4.8): since when it is sealed, and an unseal with whether its address is new
        let unsealed =
            seal_state.and_then(|seal_state| crate::monitor::note_seal(&row, &mut parts, seal_state, address));
        if let Some(seal_state) = seal_state {
            parts.set("sealState", Value::string(seal_state));
            parts.set("sealCheckedDate", moqui_core::user::now_value());
        }
        parts.store(facade)?;
        if let Some(new_address) = unsealed {
            crate::monitor::count_unseal(instance_id, &field(&row, "environmentId"), new_address);
        }
        Ok(())
    })();
    if let Err(err) = written {
        tracing::error!("Manager link: the link state of AppInstance {instance_id} was not written: {err}");
    }
    crate::monitor::mark_changed();
}

/// Write that `instance_id`'s link is down, the one its holder last noted at `noted_at` (epoch millis); false when the
/// row is no longer that link's (another cluster member noted a newer one, it paired again or was revoked), and is left
/// as it is.
pub fn note_down(facade: &EntityFacade, instance_id: &str, noted_at: i64) -> bool {
    let own = {
        let _authz = authz_off();
        instance(facade, instance_id).map(|row| {
            let state = field(&row, "linkState");
            let checked = row.get("linkCheckedDate").and_then(moqui_core::user::value_millis);
            state == "unknown" || (state == "linked" && checked.is_none_or(|checked| checked <= noted_at))
        })
    };
    // a row that did not read: the write below says why
    let own = own.unwrap_or(true);
    if own {
        note_state(facade, instance_id, "down", None, "");
    }
    own
}

/// Where an instance last linked from, as its row says: written by whichever cluster member holds its link, so it holds
/// on every member and over a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastLink {
    /// The address, when it has linked.
    pub address: Option<IpAddr>,
    /// Milliseconds since that link went down (or its state was lost with a restart), or since the last heartbeat of
    /// the cluster member that held it, when that one is gone; none while the row says it is up.
    pub down_millis: Option<i64>,
    /// Its next link may come from a new address: an operator confirmed the move, or it paired, in the last
    /// `manage@address-confirm-hours`.
    pub move_allowed: bool,
}

/// [`LastLink`] of `instance_id`.
pub fn last_link(facade: &EntityFacade, instance_id: &str) -> Result<LastLink, LibError> {
    let _authz = authz_off();
    let row = instance(facade, instance_id)?;
    let now = moqui_core::user::now_millis();
    let down_millis = if field(&row, "linkState") == "linked" {
        let holder = field(&row, "linkMember");
        if holder.is_empty() {
            None
        } else {
            moqui_core::cluster::member_gone_millis(facade, &holder)?
        }
    } else {
        let since = row.get("linkCheckedDate").and_then(moqui_core::user::value_millis);
        Some(since.map_or(i64::MAX, |since| now.saturating_sub(since).max(0)))
    };
    let confirmed = row.get("linkMoveDate").and_then(moqui_core::user::value_millis);
    Ok(LastLink {
        address: field(&row, "linkAddress").parse().ok(),
        down_millis,
        move_allowed: confirmed.is_some_and(|given| move_open(given, now, confirm_hours())),
    })
}

/// The hours an unused confirmation of a move holds, `manage@address-confirm-hours`: 24, or for one that is no number;
/// 0 for no end.
fn confirm_hours() -> i64 {
    moqui_core::context::conf_env::setting("manage@address-confirm-hours")
        .trim()
        .parse::<u32>()
        .map_or(24, i64::from)
}

/// Whether a confirmation given at `given` still holds at `now` (epoch millis) when it holds for `hours`.
pub(crate) fn move_open(given: i64, now: i64, hours: i64) -> bool {
    hours == 0 || now.saturating_sub(given) < hours * 3_600_000
}

/// Let `instance_id`'s next link come from a new address, on whichever member it reaches (`allowed`), until the
/// confirmation's end ([`confirm_hours`]), or take that back once a link used it.
pub fn allow_move(facade: &EntityFacade, instance_id: &str, allowed: bool) -> Result<(), LibError> {
    let _authz = authz_off();
    instance(facade, instance_id)?;
    let mut parts = Parts::new(instance_id);
    let when = if allowed {
        moqui_core::user::now_value()
    } else {
        Value::Null
    };
    parts.set("linkMoveDate", when);
    parts.store(facade)
}

/// Note that `instance_id` took its bootstrap bundle.
pub fn note_bootstrap(facade: &EntityFacade, instance_id: &str) -> Result<(), LibError> {
    let _authz = authz_off();
    instance(facade, instance_id)?;
    let mut parts = Parts::new(instance_id);
    parts.set("bootstrapDate", moqui_core::user::now_value());
    parts.store(facade)
}

/// What the manager pinned of a container's link and unseal, of the instance's extensions: its link key, bundle key and
/// proof key, and what a link of that key offered.
const PINNED: &[&str] = &[
    "linkKeyHash",
    "linkBundleKey",
    "linkMoveDate",
    "linkSignPublic",
    "unsealProofKey",
    "unsealProofTrust",
    "unsealKeyPublic",
    "unsealKeySignature",
    "unsealKeyExpireMillis",
];

/// Forgets what was pinned of an instance's container: a new one has a link key of its own, so the old key, which is in
/// a volume the old one left and in each copy of it, is never this instance's again.
pub(crate) fn forget_pinned(facade: &EntityFacade, instance_id: &str) -> Result<(), LibError> {
    let mut parts = Parts::new(instance_id);
    for name in PINNED {
        parts.set(name, Value::Null);
    }
    parts.store(facade)
}

/// Writes that `instance_id` is wanted removed, and closes what was open for it: a pairing token or code not used yet,
/// its link on the member that holds one (at the commit), its bootstrap bundle and the shares that wait for it. Its link
/// key and proof key are forgotten ([`forget_pinned`]).
pub(crate) fn close_removed(facade: &EntityFacade, instance_id: &str) -> Result<(), LibError> {
    let _authz = authz_off();
    let tx = facade.transactions_for(INSTANCE_PAIRING)?;
    tx.run(TransactionAttribute::UseOrBegin, None, || -> Result<(), LibError> {
        // the pairing's row first, as a pairing and a link's note take it
        let pairing = find(facade, INSTANCE_PAIRING)?
            .eq("appInstanceId", Value::string(instance_id))
            .for_update(true)
            .one()?;
        let mut own = crate::plan::own(facade, instance_id)?;
        own.set("desiredStateEnumId", Value::string("IdsRemoved"));
        own.update(facade)?;
        let Some(pairing) = pairing else {
            return Ok(());
        };
        let mut parts = Parts::new(instance_id);
        parts.set("pairingTokenHash", Value::Null);
        parts.set("pairingTokenExpireDate", Value::Null);
        if !field(&pairing, "linkKeyHash").is_empty() {
            parts.set("linkState", Value::string("down"));
            parts.set("linkMember", Value::Null);
            parts.set("linkCheckedDate", moqui_core::user::now_value());
        }
        parts.store(facade)?;
        forget_pinned(facade, instance_id)?;
        tell_key(facade, instance_id, "")
    })?;
    drop_bundle(instance_id);
    crate::shares::drop_relay(facade, instance_id);
    Ok(())
}

/// Revoke `instance_id`'s link: its link key is no longer pinned, so a link of it is refused until it pairs again with
/// a new code, and at the commit the member that holds one closes it ([`tell_key`]). INSTANCE_ADMIN and the environment's
/// group.
pub fn revoke(facade: &EntityFacade, instance_id: &str) -> Result<(), LibError> {
    let row = instance(facade, instance_id)?;
    check_caller(facade, &row)?;
    let _authz = authz_off();
    // a pairing token or code not yet used would pair it again
    let mut parts = Parts::new(instance_id);
    parts.set("pairingTokenHash", Value::Null);
    parts.set("pairingTokenExpireDate", Value::Null);
    parts.set("linkKeyHash", Value::Null);
    parts.set("linkBundleKey", Value::Null);
    parts.set("linkMoveDate", Value::Null);
    parts.set("linkState", Value::string("revoked"));
    parts.set("linkMember", Value::Null);
    parts.set("linkCheckedDate", moqui_core::user::now_value());
    let tx = facade.transactions_for(INSTANCE_PAIRING)?;
    tx.run(TransactionAttribute::UseOrBegin, None, || -> Result<(), LibError> {
        // the pairing's row first, as a pairing and a link's note take it
        find(facade, INSTANCE_PAIRING)?
            .eq("appInstanceId", Value::string(instance_id))
            .for_update(true)
            .one()?;
        parts.store(facade)?;
        tell_key(facade, instance_id, "")
    })?;
    drop_bundle(instance_id);
    // its transit refuses it from now on (the key is not pinned), and no share waits for it (M6)
    crate::shares::drop_relay(facade, instance_id);
    tracing::warn!("Manager link: the link of AppInstance {instance_id} was revoked");
    Ok(())
}

/// The bootstrap secrets of an instance, by secret name (`entity-facade/datasource[transactional]@password`): what its
/// boot needs before its database opens (Sealed-Secrets S4, `moqui_core::seal::secrets::is_bootstrap`).
pub type BundleValues = BTreeMap<String, Zeroizing<String>>;

struct Held {
    values: BundleValues,
    until: i64,
}

static BUNDLES: LazyLock<Mutex<BTreeMap<String, Held>>> = LazyLock::new(Mutex::default);

/// Hold `values` for `instance_id` until it takes them or `until` (epoch millis) passes: in memory only.
pub fn hold_bundle(instance_id: &str, values: BundleValues, until: i64) {
    lock(&BUNDLES).insert(instance_id.to_string(), Held { values, until });
}

/// Whether a bundle waits for `instance_id`.
#[must_use]
pub fn bundle_ready(instance_id: &str) -> bool {
    let now = moqui_core::user::now_millis();
    lock(&BUNDLES).get(instance_id).is_some_and(|held| held.until > now)
}

/// A bundle taken for its instance, with the time it is held until ([`put_back_bundle`]).
pub struct TakenBundle {
    pub values: BundleValues,
    until: i64,
}

/// The bundle held for `instance_id`, once: none when there is none or its time passed.
#[must_use]
pub fn take_bundle(instance_id: &str) -> Option<TakenBundle> {
    let Held { values, until } = lock(&BUNDLES).remove(instance_id)?;
    (until > moqui_core::user::now_millis()).then_some(TakenBundle { values, until })
}

/// Hold `taken` again, until the time it had: it did not reach `instance_id`. One held for it meanwhile stays.
pub fn put_back_bundle(instance_id: &str, taken: TakenBundle) {
    lock(&BUNDLES).entry(instance_id.to_string()).or_insert(Held {
        values: taken.values,
        until: taken.until,
    });
}

/// Forget the bundle held for `instance_id` (its provision was undone, or its link revoked).
pub fn drop_bundle(instance_id: &str) {
    lock(&BUNDLES).remove(instance_id);
}
