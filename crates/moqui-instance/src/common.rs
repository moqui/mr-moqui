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

//! What the instance modules share: the entity names, a row's fields, the parameters, the INSTANCE_ADMIN check, the
//! credentials a provision makes, and a host's client with its key from the thread's lease.

use std::collections::BTreeMap;

use moqui_core::context::{AuthzGuard, ExecutionContext};
use moqui_core::entity::{EntityFacade, EntityFind, EntityValue};
use moqui_lib::docker::{DockerHost, HostAddress};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_vault::rng::{OsRng, Rng};
use zeroize::Zeroizing;

pub(crate) type Params = BTreeMap<String, Value>;
pub(crate) type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) const APP_INSTANCE: &str = "moqui.server.instance.AppInstance";
/// An instance with its observed, pairing and seal rows, for reads (K5: each is written on its own entity).
pub(crate) const INSTANCE_DETAIL: &str = "moqui.server.instance.AppInstanceDetail";
pub(crate) const INSTANCE_OBSERVED: &str = "moqui.server.instance.AppInstanceObserved";
pub(crate) const INSTANCE_PAIRING: &str = "moqui.server.instance.AppInstancePairing";
pub(crate) const INSTANCE_SEAL: &str = "moqui.server.instance.AppInstanceSeal";
pub(crate) const INSTANCE_ENV: &str = "moqui.server.instance.AppInstanceEnv";
pub(crate) const INSTANCE_SECRET: &str = "moqui.server.instance.AppInstanceSecret";
pub(crate) const INSTANCE_DEPENDENCY: &str = "moqui.server.instance.AppInstanceDependency";
pub(crate) const INSTANCE_VOLUME: &str = "moqui.server.instance.AppInstanceVolume";
pub(crate) const INSTANCE_HOST_CONFIG: &str = "moqui.server.instance.AppInstanceHostConfig";
pub(crate) const ACTION: &str = "moqui.server.instance.InstanceAction";
pub(crate) const ENVIRONMENT: &str = "moqui.server.instance.InstanceEnvironment";
/// A change of an environment that waits for another member of its approver group ([`crate::environments`]).
pub(crate) const ENVIRONMENT_CHANGE: &str = "moqui.server.instance.InstanceEnvironmentChange";
pub(crate) const HOST: &str = "moqui.server.instance.InstanceHost";
pub(crate) const HOST_TYPE: &str = "moqui.server.instance.InstanceHostType";
pub(crate) const IMAGE: &str = "moqui.server.instance.InstanceImage";
pub(crate) const KIND: &str = "moqui.server.instance.InstanceKind";
pub(crate) const KIND_ENV: &str = "moqui.server.instance.InstanceKindEnv";
pub(crate) const KIND_VOLUME: &str = "moqui.server.instance.InstanceKindVolume";
pub(crate) const KIND_HOST_CONFIG: &str = "moqui.server.instance.InstanceKindHostConfig";
pub(crate) const KIND_SECRET: &str = "moqui.server.instance.InstanceKindSecret";
pub(crate) const KIND_DEPENDENCY: &str = "moqui.server.instance.InstanceKindDependency";
pub(crate) const DATABASE_HOST: &str = "moqui.server.instance.DatabaseHost";

/// The permission every instance service asks, whatever calls it (plans/archive/Security-Review.md SEC-TLS-02).
pub(crate) const INSTANCE_ADMIN: &str = "INSTANCE_ADMIN";
/// The package a host type's services must be of: a row names the service, so it cannot name any other.
pub(crate) const SERVICE_PACKAGE: &str = "org.moqui.dev.InstanceServices.";

pub(crate) fn fail(text: impl Into<String>) -> LibError {
    LibError::new(text)
}

/// Authorization off while a service reads and writes the instance rows: each service checks its caller itself.
pub(crate) fn authz_off() -> Option<AuthzGuard> {
    ExecutionContext::with_current(ExecutionContext::disable_authz)
}

/// INSTANCE_ADMIN, or a caller that runs with authorization disabled (a job, the framework's own call).
pub(crate) fn require_instance_admin() -> Result<(), LibError> {
    let disabled = ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false);
    if disabled || moqui_core::user::has_permission(INSTANCE_ADMIN).unwrap_or(false) {
        return Ok(());
    }
    Err(fail(format!("Managed instances need the {INSTANCE_ADMIN} permission")))
}

pub(crate) fn find(facade: &EntityFacade, entity: &str) -> Result<EntityFind, LibError> {
    Ok(facade.find(entity)?.disable_authz())
}

/// The row of `entity` whose single key field `key` is `id`.
pub(crate) fn one(facade: &EntityFacade, entity: &str, key: &str, id: &str) -> Result<Option<EntityValue>, LibError> {
    if id.is_empty() {
        return Ok(None);
    }
    find(facade, entity)?.eq(key, Value::string(id)).one()
}

const OBSERVED_FIELDS: &[&str] = &[
    "observedState",
    "observedHealth",
    "observedDate",
    "sealState",
    "sealCheckedDate",
    "sealedSince",
    "clusterMembers",
    "linkState",
    "linkCheckedDate",
    "linkMember",
    "imageHash",
    "componentCommits",
    "schemaHash",
];
const PAIRING_FIELDS: &[&str] = &[
    "pairingTokenHash",
    "pairingTokenExpireDate",
    "linkKeyHash",
    "linkBundleKey",
    "linkPairedDate",
    "linkAddress",
    "linkMoveDate",
    "linkSignPublic",
    "sshAddress",
    "sshUser",
    "sshHostKey",
];
const SEAL_FIELDS: &[&str] = &[
    "approverSet",
    "bootstrapDate",
    "unsealProofKey",
    "unsealProofTrust",
    "recoverySetId",
    "sealBundleDate",
    "sealBundleHash",
    "unsealKeyPublic",
    "unsealKeySignature",
    "unsealKeyExpireMillis",
    "unsealAddresses",
];

/// The extension of AppInstance that holds `name` (K5), or none for a field of the instance's own row.
pub(crate) fn part_of(name: &str) -> Option<&'static str> {
    [
        (INSTANCE_OBSERVED, OBSERVED_FIELDS),
        (INSTANCE_PAIRING, PAIRING_FIELDS),
        (INSTANCE_SEAL, SEAL_FIELDS),
    ]
    .into_iter()
    .find(|(_, fields)| fields.contains(&name))
    .map(|(entity, _)| entity)
}

/// The instance `id` with its observed, pairing and seal fields (empty where it has none): read only.
pub(crate) fn detail(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, LibError> {
    one(facade, INSTANCE_DETAIL, "appInstanceId", id)
}

/// Fields of an instance's extensions, written together by [`Parts::store`]: each on the row of the extension that holds
/// it (made when the instance has none yet), so the monitor, the link and the sealed start never rewrite the
/// configuration row a person edits (D4).
pub(crate) struct Parts {
    instance_id: String,
    fields: Vec<(String, Value)>,
}

impl Parts {
    pub(crate) fn new(instance_id: &str) -> Self {
        Self {
            instance_id: instance_id.to_string(),
            fields: Vec::new(),
        }
    }

    /// Set a field of an extension; a name no extension holds makes [`Parts::store`] fail, naming it, rather than be
    /// dropped.
    pub(crate) fn set(&mut self, name: &str, value: Value) {
        self.fields.push((name.to_string(), value));
    }

    /// What was set for `name`, last set first.
    #[cfg(test)]
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.fields
            .iter()
            .rev()
            .find(|(set, _)| set == name)
            .map(|(_, value)| value)
    }

    /// Write what was set; nothing when nothing was.
    ///
    /// # Errors
    ///
    /// A field set that no extension holds (nothing is written then), or a failed read or write.
    pub(crate) fn store(self, facade: &EntityFacade) -> Result<(), LibError> {
        if let Some((name, _)) = self.fields.iter().find(|(name, _)| part_of(name).is_none()) {
            return Err(fail(format!(
                "{name} is not a field of an AppInstance extension (instance {})",
                self.instance_id
            )));
        }
        for entity in [INSTANCE_OBSERVED, INSTANCE_PAIRING, INSTANCE_SEAL] {
            let fields: Vec<&(String, Value)> = self
                .fields
                .iter()
                .filter(|(name, _)| part_of(name) == Some(entity))
                .collect();
            if fields.is_empty() {
                continue;
            }
            let mut row = match one(facade, entity, "appInstanceId", &self.instance_id)? {
                Some(row) => row,
                None => {
                    let mut made = facade.make_value(entity)?;
                    made.set("appInstanceId", Value::string(&self.instance_id));
                    made.create_if_missing(facade)?;
                    one(facade, entity, "appInstanceId", &self.instance_id)?
                        .ok_or_else(|| fail(format!("{entity} {} was not made", self.instance_id)))?
                }
            };
            for (name, value) in fields {
                row.set(name.as_str(), value.clone());
            }
            row.update(facade)?;
        }
        Ok(())
    }
}

/// Write the fields set on `row`, an instance read with its extensions (`AppInstanceDetail`, [`detail`]): an
/// extension's on its row, the instance's own on the instance's; nothing when none was set.
pub(crate) fn store_detail(facade: &EntityFacade, row: &EntityValue) -> Result<(), LibError> {
    let id = field(row, "appInstanceId");
    let mut parts = Parts::new(&id);
    let mut own: Option<EntityValue> = None;
    for (name, value) in row.fields() {
        let name: &str = &name[..];
        if name == "appInstanceId" || !row.is_field_modified(name) {
            continue;
        }
        if part_of(name).is_some() {
            parts.set(name, value.clone());
        } else {
            if own.is_none() {
                own = Some(
                    one(facade, APP_INSTANCE, "appInstanceId", &id)?
                        .ok_or_else(|| fail(format!("No AppInstance {id}")))?,
                );
            }
            if let Some(own) = own.as_mut() {
                own.set(name, value.clone());
            }
        }
    }
    if let Some(own) = own {
        own.update(facade)?;
    }
    parts.store(facade)
}

/// The rows of `entity` whose `key` is `id`.
pub(crate) fn rows(facade: &EntityFacade, entity: &str, key: &str, id: &str) -> Result<Vec<EntityValue>, LibError> {
    Ok(find(facade, entity)?.eq(key, Value::string(id)).list()?.into_values())
}

pub(crate) fn field(row: &EntityValue, name: &str) -> String {
    row.get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

pub(crate) fn text(params: &Params, name: &str) -> String {
    params
        .get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub(crate) fn required(params: &Params, name: &str) -> Result<String, LibError> {
    let value = text(params, name);
    if value.is_empty() {
        return Err(fail(format!("{name} is required")));
    }
    Ok(value)
}

pub(crate) fn now() -> Value {
    moqui_core::user::now_value()
}

pub(crate) fn out<const N: usize>(pairs: [(&str, Value); N]) -> BTreeMap<String, Value> {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect()
}

/// A credential the manager makes: 32 letters and digits from the OS's randomness, about 190 bits, with no quote or
/// backslash (MySQL's default mode reads a backslash as an escape) and nothing a shell or a URL would read. Zeroized
/// when dropped.
pub(crate) fn new_credential() -> Zeroizing<String> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = Zeroizing::new(String::with_capacity(32));
    let mut bytes = Zeroizing::new([0_u8; 64]);
    OsRng.fill(&mut bytes[..]);
    // rejection sampling: 62 letters, so a byte of 248 or more is skipped and the choice stays uniform
    for byte in bytes.iter() {
        if out.len() == 32 {
            break;
        }
        if *byte < 248 {
            out.push(char::from(ALPHABET[usize::from(*byte % 62)]));
        }
    }
    while out.len() < 32 {
        let mut one = [0_u8; 1];
        OsRng.fill(&mut one);
        if one[0] < 248 {
            out.push(char::from(ALPHABET[usize::from(one[0] % 62)]));
        }
    }
    out
}

/// A new vault item id for a deposit: random, as a client's are.
pub(crate) fn new_item_id() -> String {
    let mut bytes = [0_u8; 10];
    OsRng.fill(&mut bytes);
    format!("item-{}", moqui_vault::text::hex(&bytes))
}

/// The value of a field of the item bound to `binding` in the lease the thread runs under (`ec.vault.leased`); each use
/// is a `VeLeaseUsed` event, written before the value comes back. Zeroized when dropped.
pub(crate) fn leased(binding: &str, field_name: &str) -> Result<Zeroizing<String>, LibError> {
    let value = moqui_core::vault_hooks::leased(binding, Some(field_name))?;
    Ok(Zeroizing::new(to_plain_string(&value)))
}

/// The binding of a host's TLS client key.
pub(crate) fn host_key_binding(host_id: &str) -> String {
    format!("InstanceHost:{host_id}:tlsClientKey")
}

/// Whether a host is reached with a client key, which is then a vault item: https with a client certificate.
pub(crate) fn host_needs_key(host: &EntityValue) -> bool {
    field(host, "hostProtocol").eq_ignore_ascii_case("https") && !field(host, "tlsClientCert").is_empty()
}

/// The client of an `InstanceHost` row; its client key, when it has one, from the thread's lease.
pub(crate) fn connect_host(host: &EntityValue) -> Result<DockerHost, LibError> {
    let opt = |name: &str| Some(field(host, name)).filter(|value| !value.is_empty());
    let key = if host_needs_key(host) {
        Some(leased(&host_key_binding(&field(host, "instanceHostId")), "privateKey")?)
    } else {
        None
    };
    let address = HostAddress {
        protocol: opt("hostProtocol"),
        address: opt("hostAddress"),
        port: opt("adminPort"),
        tls_ca_cert: opt("tlsCaCert"),
        tls_client_cert: opt("tlsClientCert"),
        tls_client_key: key.as_ref().map(|key| key.to_string()),
    };
    DockerHost::connect(&address, Some(2375))
}
