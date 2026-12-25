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

//! A provision (plans/archive/Vault-Instances.md §4.3, step 4), under a lease or the environment's machine access
//! ([`crate::actions::open_authority`]), each instance of the plan in order, dependencies first:
//!
//! 1. The credentials the kind makes (a database's admin password, an mr-moqui instance's database password and
//!    ingest key) are made here and deposited into the environment's vault: wrapped to its deposit key, so the server
//!    writes them and cannot read them back, with no lease ([`moqui_vault_server::deposit::deposit_item`]).
//! 2. The database and user on its database dependency, with the admin login (made just now and held in memory, or
//!    leased and checked against the server its own item names): from a one-shot client container on the server's
//!    network, or over verified TLS to a database host ([`crate::database`]). A user or database that is there already
//!    is refused.
//! 3. Its network, volumes and container, each secret a file under `/run/secrets` (an archive put before the start on
//!    Docker, Podman secrets on Podman), never in the container's environment, labels or command: the driver's check
//!    refuses that before anything is sent. A published port is bound to the host's loopback, never every address. A
//!    new mr-moqui instance's one-time pairing token is made after its image is pulled, as a file; its hash and its 15
//!    minutes are on the instance's row, for the manager link (M2).
//! 4. The container started and checked.
//!
//! **All or nothing.** A volume that is there already is refused before anything is made (its data would hold another
//! instance's credentials). When a step fails, what this provision made is undone in reverse: its containers and
//! volumes removed, a database and user it made on a server it did not make dropped, its deposits withdrawn (they are
//! still wrapped to the deposit key, so no member has taken them in), so the provision can run again. Each undo that
//! fails is logged and named in the report, and the rest go on.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::docker::{encode, ContainerSpec, DockerHost, Mount, MountKind, RestartPolicy, SecretFile, PULL_TIMEOUT};
use moqui_lib::error::Error as LibError;
use moqui_lib::http::Method;
use moqui_lib::object::Value;
use moqui_vault_server::deposit::{deposit_item, withdraw_item, Deposit};
use moqui_vault_server::lease::LeaseRegistry;
use serde_json::json;
use sha2::Digest;
use zeroize::Zeroizing;

use crate::actions::{self, Opened};
use crate::common::{
    connect_host, fail, field, leased, new_credential, new_item_id, now, one, rows, INSTANCE_DEPENDENCY,
    INSTANCE_DETAIL, INSTANCE_ENV, INSTANCE_HOST_CONFIG, INSTANCE_SECRET, INSTANCE_VOLUME,
};
use crate::database::{self, AdminLogin, OneShot, Server, EXIT_EXISTS, ONE_SHOT_WAIT};
use crate::kinds::{self, ContainerInput};
use crate::plan::{self, AdminSource, DatabaseUse, Plan, Reach, Step};

/// The label of a one-shot client container (a fake engine's one-shot exits as soon as it starts).
pub const ONE_SHOT_LABEL: &str = "moqui.one-shot";
/// The address a published port listens on: the host's loopback, never every address.
const PUBLISH_ON: &str = "127.0.0.1";

/// What an action did: its row, and its report.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub action_id: String,
    pub report: Vec<String>,
}

/// Provisions `instance_id` and the dependencies it needs that are not made yet, under the lease `lease_id` or the
/// environment's machine access when its plan opens vault items (see the module doc).
pub fn provision(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    instance_id: &str,
    lease_id: Option<&str>,
) -> Result<Outcome, LibError> {
    provision_as(facade, registry, instance_id, lease_id, may_pair())
}

/// Capture before a service disables authorization. Internal jobs inherit their existing
/// authority. An operator who provisions an ML helper also takes it under server management.
pub(crate) fn may_pair() -> bool {
    use moqui_core::context::ExecutionContext;
    ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false)
        || moqui_core::user::has_permission("ML_MODEL_ADMIN").unwrap_or(false)
}

pub(crate) fn check_helpers(plan: &Plan, may_pair: bool) -> Result<(), LibError> {
    if !may_pair
        && plan
            .steps
            .iter()
            .any(|step| field(&step.kind, "instanceKindId") == "ml-helper")
    {
        return Err(fail("Provisioning an ML helper needs the ML_MODEL_ADMIN permission"));
    }
    Ok(())
}

/// Check the actual plan again after a wait. A new dependency might have been added.
pub(crate) fn provision_as(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    instance_id: &str,
    lease_id: Option<&str>,
    may_pair: bool,
) -> Result<Outcome, LibError> {
    let plan = plan::build(facade, instance_id)?;
    check_helpers(&plan, may_pair)?;
    if plan.steps.is_empty() {
        return Err(fail(format!(
            "AppInstance {instance_id} has its container: it is provisioned"
        )));
    }
    let environment = plan::environment_of(facade, &plan::instance(facade, instance_id)?)?;
    actions::check_caller(&environment)?;
    let opened = match actions::open_authority(
        facade,
        registry,
        &plan.environment_id,
        &plan.vault_id,
        plan.machine_access,
        &plan.lease_bindings,
        &crate::plan::places(&plan.destinations),
        &plan.operation,
        lease_id,
    ) {
        Ok(opened) => opened,
        Err(err) => {
            actions::record(
                facade,
                instance_id,
                "provision",
                actions::REFUSED,
                lease_id,
                false,
                err.message(),
            )?;
            return Err(err);
        }
    };
    let action_id = actions::record(
        facade,
        instance_id,
        "provision",
        actions::RUNNING,
        opened.lease_id.as_deref(),
        opened.machine,
        "",
    )?;
    let mut report = Vec::new();
    let ran = match &opened.lease_id {
        Some(lease_id) => moqui_vault_server::lease::run_under(lease_id, || execute(facade, &plan, &mut report)),
        None => execute(facade, &plan, &mut report),
    };
    actions::end_lease(facade, registry, &opened);
    finish(facade, &action_id, &opened, ran, report)
}

/// Writes an action's end and returns its outcome, or its error with what was done before it.
pub(crate) fn finish(
    facade: &EntityFacade,
    action_id: &str,
    _opened: &Opened,
    ran: Result<(), LibError>,
    mut report: Vec<String>,
) -> Result<Outcome, LibError> {
    match ran {
        Ok(()) => {
            actions::finish(facade, action_id, actions::DONE, &report.join("\n"))?;
            Ok(Outcome {
                action_id: action_id.to_string(),
                report,
            })
        }
        Err(err) => {
            report.push(format!("failed: {}", err.message()));
            actions::finish(facade, action_id, actions::FAILED, &report.join("\n"))?;
            Err(fail(format!("{} (action {action_id})", err.message())))
        }
    }
}

/// The admin login of a database server this provision made: its user and password, in memory only.
struct MadeAdmin {
    user: String,
    password: Zeroizing<String>,
}

/// What this provision made, to undo in reverse when a later step fails.
enum Made {
    Deposit {
        vault_id: String,
        item_id: String,
        binding: String,
        secret: EntityValue,
        /// When an earlier provision deposited it, which an undo puts back: a removed instance's database user is still
        /// there ([`crate::removal`]).
        before: Value,
    },
    Database {
        use_: Box<DatabaseUse>,
        admin: AdminLogin,
    },
    Volume {
        host: EntityValue,
        name: String,
    },
    Container {
        host: EntityValue,
        instance_id: String,
        container: String,
        /// The instance's desired state before this provision, which an undo puts back.
        desired: Value,
    },
}

fn execute(facade: &EntityFacade, plan: &Plan, report: &mut Vec<String>) -> Result<(), LibError> {
    preflight(facade, plan)?;
    let mut made: Vec<Made> = Vec::new();
    let mut helpers = Vec::new();
    let ran = (|| -> Result<(), LibError> {
        let mut made_admins: BTreeMap<String, MadeAdmin> = BTreeMap::new();
        let mut ingest_keys = Vec::new();
        for step in &plan.steps {
            let values = deposit_credentials(facade, plan, step, report, &mut made)?;
            if let Some(key) = values.get(crate::monitor::INGEST_SECRET) {
                ingest_keys.push((step.id(), key.clone()));
            }
            if let Some(admin) = values.get("admin") {
                let user = if field(&step.kind, "confName") == "postgres" {
                    "postgres"
                } else {
                    "root"
                };
                made_admins.insert(
                    step.id(),
                    MadeAdmin {
                        user: user.to_string(),
                        password: admin.clone(),
                    },
                );
            }
            if let Some(database) = &step.database {
                make_database(
                    step,
                    &database.as_made(facade)?,
                    &values,
                    &made_admins,
                    report,
                    &mut made,
                )?;
            }
            make_container(facade, plan, step, &values, report, &mut made)?;
            if field(&step.kind, "instanceKindId") == "ml-helper" {
                let bootstrap = values
                    .get("helper-admin")
                    .ok_or_else(|| fail("Missing helper-admin credential"))?;
                helpers.push((step, bootstrap.clone()));
            }
        }
        // step 6, register (§4.3, §4.8): each ingest key and scrape target, once every instance is up
        crate::monitor::register(facade, plan, &ingest_keys, report);
        Ok(())
    })();
    if ran.is_err() {
        undo(facade, made, report);
    } else {
        // A lost handover response may mean the server has already taken ownership. Never undo the
        // container or its persistent volumes after that point. Refresh or retry with the vaulted key.
        for (step, bootstrap) in helpers {
            let name = field(&step.instance, "instanceName");
            let host_port = field(&step.instance, "hostPort");
            let base = if !host_port.is_empty() && field(&step.host, "instanceHostId") == "LocalDocker" {
                format!("https://127.0.0.1:{host_port}")
            } else {
                format!("https://{name}:8090")
            };
            let paired = pair_helper(facade, step, &name, &base, &bootstrap);
            if let Err(error) = &paired {
                // in the log alone: the report is shown to whoever may see the instance
                tracing::error!("Instances: ML helper {name} was not paired: {error}");
            }
            if paired.is_ok() {
                report.push(format!("paired ML helper {name} at {base}"));
            } else {
                report.push(format!("ML helper {name} provisioned but pairing not confirmed. Check its health, sealed storage and connectivity. Refresh in Helpers or pair {base} with instance {} and the helper-admin vault item.", step.id()));
            }
        }
    }
    ran
}

/// Wait for the TLS listener under the same engine health check used for digest deployments. Only
/// the secret-bearing service input gets the bootstrap value. Neither its result nor errors enter the report.
fn pair_helper(facade: &EntityFacade, step: &Step, name: &str, base: &str, bootstrap: &str) -> Result<(), LibError> {
    if moqui_core::transaction::thread_in_transaction() {
        return Err(fail("Cannot pair a helper inside a transaction"));
    }
    let instance = plan::instance(facade, &step.id())?;
    let container = field(&instance, "instanceUuid");
    let host = connect_host(&step.host)?;
    let started = Instant::now();
    loop {
        let info = host
            .inspect(&container)?
            .ok_or_else(|| fail("Helper container disappeared"))?;
        if !info.running || info.health.as_deref() == Some("unhealthy") {
            return Err(fail("Helper container did not start"));
        }
        if info.health.as_deref() != Some("starting")
            && (info.health.is_some() || started.elapsed() > Duration::from_secs(2))
        {
            break;
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err(fail("Helper container is still starting"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let parameters = BTreeMap::from([
        ("operation".to_string(), Value::string("pair")),
        ("helperId".to_string(), Value::string(name)),
        ("description".to_string(), Value::string(name)),
        ("baseUrl".to_string(), Value::string(base)),
        ("adminPassword".to_string(), Value::string(bootstrap)),
        ("appInstanceId".to_string(), Value::string(step.id())),
    ]);
    crate::lifecycle::call_inside("org.moqui.agent.MlHelperServices.manage#MlHelper", &parameters)?;
    Ok(())
}

/// What is refused before anything is made: a volume that is there already (an earlier instance's data, with its own
/// credentials), and a credential that is in the vault already (a removed instance's, or an earlier provision's that was
/// not undone).
fn preflight(facade: &EntityFacade, plan: &Plan) -> Result<(), LibError> {
    for step in &plan.steps {
        let id = step.id();
        for secret in step.secrets.iter().filter(|secret| field(secret, "generated") == "Y") {
            let binding = field(secret, "bindingKey");
            // the item a member deleted is no more in the way, whenever it was deposited
            let kept = crate::common::find(facade, "moqui.security.vault.VaultItem")?
                .eq("vaultId", Value::string(&plan.vault_id))
                .eq("bindingKey", Value::string(&binding))
                .one()?
                .is_some();
            if kept {
                return Err(fail(format!(
                    "AppInstance {id}: {binding} is in vault {} already, of this instance before it was removed or of a \
                     provision that was not undone, and may be the only way to what is left of it. When that is not needed \
                     any more, delete the item in your vault client and provision again; or make a new instance with \
                     another id and name (reasonCode depositKept)",
                    plan.vault_id
                )));
            }
        }
        let volumes = rows(facade, INSTANCE_VOLUME, "appInstanceId", &id)?;
        if volumes.is_empty() {
            continue;
        }
        let host = connect_host(&step.host)?;
        for volume in volumes {
            let name = field(&volume, "volumeName");
            if host.inspect_volume(&name)?.is_some() {
                return Err(fail(format!(
                    "AppInstance {id}: the volume {name} is on its host already, kept when this instance was removed or \
                     left by another, with that one's data and credentials, which a provision does not take. Recover by \
                     hand what you need of it, remove the volume on the host and provision again; or make a new instance \
                     with another id and name (reasonCode volumeKept)"
                )));
            }
        }
    }
    Ok(())
}

/// Undoes what this provision made, last first; a failure is logged and reported, and the rest go on.
fn undo(facade: &EntityFacade, made: Vec<Made>, report: &mut Vec<String>) {
    for thing in made.into_iter().rev() {
        let (what, done) = match thing {
            Made::Container {
                host,
                instance_id,
                container,
                desired,
            } => {
                let done = connect_host(&host)
                    .and_then(|host| host.remove_container(&container, true))
                    .and_then(|()| {
                        crate::link::drop_bundle(&instance_id);
                        let mut row = plan::instance(facade, &instance_id)?;
                        for name in ["instanceUuid", "pairingTokenHash", "pairingTokenExpireDate"] {
                            row.set(name, Value::Null);
                        }
                        row.set("desiredStateEnumId", desired);
                        row.set("observedState", Value::string("missing"));
                        crate::common::store_detail(facade, &row)?;
                        Ok(())
                    });
                (
                    format!("container {}", container.chars().take(12).collect::<String>()),
                    done,
                )
            }
            Made::Volume { host, name } => {
                let done = connect_host(&host).and_then(|host| host.remove_volume(&name));
                (format!("volume {name}"), done)
            }
            Made::Database { use_, admin } => {
                let done = drop_on(&use_, &admin);
                (
                    format!("database {} and user {} on {}", use_.database, use_.user, use_.on),
                    done,
                )
            }
            Made::Deposit {
                vault_id,
                item_id,
                binding,
                mut secret,
                before,
            } => {
                let done = withdraw_item(facade, &vault_id, &item_id, &binding).and_then(|()| {
                    secret.set("depositedDate", before);
                    secret.update(facade)?;
                    Ok(())
                });
                (format!("deposit {binding}"), done)
            }
        };
        match done {
            Ok(()) => report.push(format!("undone: {what}")),
            Err(err) => {
                tracing::error!("Instances: {what} was not undone: {err}");
                report.push(format!("not undone: {what}: {}", err.message()));
            }
        }
    }
}

/// Recovery copies of the two replacement credentials, separate from the one-time files put
/// into a container. A retry recognizes an existing deposit for this same random key generation,
/// including when a member has taken it in. No vault read lease is required or granted.
pub(crate) fn deposit_helper_keys(
    facade: &EntityFacade,
    keeper: &moqui_core::seal::Keeper,
    vault: &str,
    id: &str,
    base: &str,
) -> Result<Vec<Value>, LibError> {
    use moqui_core::seal::secrets::{helper_key_name, row_value};
    let mut bindings = Vec::with_capacity(2);
    for purpose in ["admin", "inference"] {
        let handle = helper_key_name(id, base, purpose);
        let key = row_value(keeper, facade, &handle)
            .map_err(|_| fail("Could not open the pending helper credential"))?
            .ok_or_else(|| fail(format!("Missing sealed helper {purpose} key")))?;
        let generation = moqui_lib::codec::hex_encode(&sha2::Sha256::digest(key.as_bytes())[..16]);
        let binding = format!("MlHelper:{id}:{purpose}:{generation}");
        let name = format!("ML helper {id} {purpose}");
        let existing = crate::common::find(facade, "moqui.security.vault.VaultItem")?
            .eq("vaultId", Value::string(vault))
            .eq("bindingKey", Value::string(&binding))
            .one()?;
        if let Some(item) = existing {
            if field(&item, "vaultItemTypeId") != "api-key" || field(&item, "itemName") != name {
                return Err(fail("The helper recovery binding is occupied by a different item"));
            }
        } else {
            let body = Zeroizing::new(
                json!({
                    "v": 1, "type": "api-key", "name": name,
                    "fields": { "keyId": format!("{id}-{purpose}"), "secret": key.as_str() }
                })
                .to_string(),
            );
            deposit_item(
                facade,
                &Deposit {
                    vault_id: vault,
                    item_id: &new_item_id(),
                    item_type: "api-key",
                    binding: &binding,
                    name: &name,
                    body: body.as_bytes(),
                },
            )?;
        }
        bindings.push(Value::string(binding));
    }
    Ok(bindings)
}

/// Makes each credential the instance's kind generates and deposits it into the environment's vault; the values, by
/// secret name, for this provision only.
fn deposit_credentials(
    facade: &EntityFacade,
    plan: &Plan,
    step: &Step,
    report: &mut Vec<String>,
    made: &mut Vec<Made>,
) -> Result<BTreeMap<String, Zeroizing<String>>, LibError> {
    let id = step.id();
    let kind = field(&step.kind, "instanceKindId");
    let name = field(&step.instance, "instanceName");
    let mut values = BTreeMap::new();
    for secret in step.secrets.iter().filter(|secret| field(secret, "generated") == "Y") {
        let secret_name = field(secret, "secretName");
        let binding = field(secret, "bindingKey");
        let item_type = field(secret, "vaultItemTypeId");
        let field_name = Some(field(secret, "fieldName"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "password".to_string());
        let mut fields = serde_json::Map::new();
        let value = if secret_name == crate::monitor::INGEST_SECRET {
            crate::monitor::new_ingest_key()
        } else if item_type == "tls-key-pair" {
            // a database's TLS: the key is the item's (and its file); the certificate, public, goes on the instance's
            // row too, whence its own file and its clients' come (parts)
            let (key, certificate) = kinds::instance_key_pair(&name, kind == "ml-helper")?;
            fields.insert("certificate".to_string(), json!(certificate));
            let mut row = one(facade, crate::common::APP_INSTANCE, "appInstanceId", &id)?
                .ok_or_else(|| fail(format!("No AppInstance {id}")))?;
            row.set("tlsCertificate", Value::string(&certificate));
            row.update(facade)?;
            key
        } else {
            kinds::credential_for(&kind)
        };
        match (item_type.as_str(), secret_name.as_str()) {
            ("database-credential", "admin") => {
                let user = if field(&step.kind, "confName") == "postgres" {
                    "postgres"
                } else {
                    "root"
                };
                // the server as its clients on the network reach it, which a later lease of this login is checked against
                fields.insert("host".to_string(), json!(name));
                fields.insert("port".to_string(), json!(field(&step.kind, "containerPort")));
                fields.insert("username".to_string(), json!(user));
            }
            ("database-credential", _) => {
                if let Some(database) = &step.database {
                    // what the instance's container uses: the server's name on the network, or the host's address
                    fields.insert("host".to_string(), json!(database.container_host));
                    fields.insert("port".to_string(), json!(database.container_port));
                    fields.insert("database".to_string(), json!(database.database));
                    fields.insert("username".to_string(), json!(database.user));
                }
            }
            ("login", _) => {
                fields.insert("username".to_string(), json!("admin"));
            }
            ("api-key", _) => {
                fields.insert("keyId".to_string(), json!(format!("{name}-{secret_name}")));
            }
            _ => {}
        }
        fields.insert(field_name, json!(value.as_str()));
        let body = Zeroizing::new(
            json!({ "v": 1, "type": item_type, "name": format!("{name} {secret_name}"), "fields": fields }).to_string(),
        );
        let item_id = new_item_id();
        deposit_item(
            facade,
            &Deposit {
                vault_id: &plan.vault_id,
                item_id: &item_id,
                item_type: &item_type,
                binding: &binding,
                name: &format!("{name} {secret_name}"),
                body: body.as_bytes(),
            },
        )
        .map_err(|err| fail(format!("AppInstance {id}: depositing {binding}: {}", err.message())))?;
        let mut row = secret.clone();
        row.set("depositedDate", now());
        row.update(facade)?;
        made.push(Made::Deposit {
            vault_id: plan.vault_id.clone(),
            item_id,
            binding: binding.clone(),
            secret: row,
            before: secret.get("depositedDate").cloned().unwrap_or(Value::Null),
        });
        report.push(format!("deposited {binding} into vault {}", plan.vault_id));
        values.insert(secret_name, value);
    }
    Ok(values)
}

/// A leased database admin login, refused when the item's own server is not the one the row names (the row was
/// changed, or the item is another server's): the login goes only where its item says.
pub(crate) fn leased_admin(database: &DatabaseUse, binding: &str) -> Result<AdminLogin, LibError> {
    leased_login(binding, &database.expect_host, &database.expect_port)
}

/// The login of the item bound to `binding` in the thread's lease, refused unless the item names the server
/// `expect_host:expect_port` where it is used (reasonCode destinationMismatch).
pub(crate) fn leased_login(binding: &str, expect_host: &str, expect_port: &str) -> Result<AdminLogin, LibError> {
    let host = leased(binding, "host").unwrap_or_default();
    let port = leased(binding, "port").unwrap_or_default();
    if host.as_str() != expect_host || port.as_str() != expect_port {
        return Err(fail(format!(
            "{binding} names the server {}:{}, not {expect_host}:{expect_port} where it would be used: the login goes \
             only to its own server (reasonCode destinationMismatch)",
            host.as_str(),
            port.as_str(),
        )));
    }
    Ok(AdminLogin {
        user: leased(binding, "username")?.to_string(),
        password: leased(binding, "password")?,
    })
}

fn admin_of(database: &DatabaseUse, made_admins: &BTreeMap<String, MadeAdmin>) -> Result<AdminLogin, LibError> {
    match &database.admin {
        AdminSource::Made(other) => {
            let made = made_admins
                .get(other)
                .ok_or_else(|| fail(format!("AppInstance {other} made no admin login")))?;
            Ok(AdminLogin {
                user: made.user.clone(),
                password: made.password.clone(),
            })
        }
        AdminSource::Leased(binding) => leased_admin(database, binding),
    }
}

/// Makes the step's database and user on its database dependency with the admin login.
fn make_database(
    step: &Step,
    database: &DatabaseUse,
    values: &BTreeMap<String, Zeroizing<String>>,
    made_admins: &BTreeMap<String, MadeAdmin>,
    report: &mut Vec<String>,
    made: &mut Vec<Made>,
) -> Result<(), LibError> {
    let password = values.get(&database.password_secret).ok_or_else(|| {
        fail(format!(
            "The database user {}'s password is not made by this provision: its kind names no {} secret",
            database.user, database.password_secret
        ))
    })?;
    let admin = admin_of(database, made_admins)?;
    report.extend(create_on(database, &admin, password, &step.id())?);
    // a server made by this provision goes with the rest on a failure; one made before keeps nothing of this one
    if !database.made_here {
        made.push(Made::Database {
            use_: Box::new(database.clone()),
            admin,
        });
    }
    Ok(())
}

/// `create#Database`: the user and the database on the server, from a one-shot on its network or over verified TLS;
/// refused, naming what was found, when either is there. The report's lines.
pub(crate) fn create_on(
    database: &DatabaseUse,
    admin: &AdminLogin,
    password: &str,
    for_instance: &str,
) -> Result<Vec<String>, LibError> {
    let mut report = Vec::new();
    match &database.reach {
        Reach::Network {
            host,
            network,
            image,
            server,
            port,
            certificate,
        } => {
            let shot = database::one_shot_make(
                Server {
                    conf_name: &database.conf_name,
                    host: server,
                    port,
                    certificate,
                },
                admin,
                &database.database,
                &database.user,
                password,
            )?;
            let (exit, lines) = run_one_shot(host, network, &image.reference, for_instance, shot)?;
            report.extend(lines.iter().cloned());
            if exit == EXIT_EXISTS {
                return Err(fail(format!(
                    "On {}: {}; a removed instance leaves its database and user there, and a provision makes its own and \
                     takes none that is there. When its data is not needed any more, drop both on the server and provision \
                     again; or make a new instance with another id and name (reasonCode databaseExists)",
                    database.on,
                    lines.join("; ").replace("moqui: ", "")
                )));
            }
            if exit != 0 {
                return Err(fail(format!(
                    "Making database {} and user {} on {} failed (exit {exit}): {}",
                    database.database,
                    database.user,
                    database.on,
                    lines.join("; ")
                )));
            }
        }
        Reach::Direct { host, port } => {
            database::create_direct(
                &database::Direct {
                    conf_name: &database.conf_name,
                    host,
                    port,
                    admin,
                },
                &database.database,
                &database.user,
                password,
            )?;
            report.push(format!(
                "made database {} and user {} on {}",
                database.database, database.user, database.on
            ));
        }
    }
    Ok(report)
}

/// Drops a database and user this provision made, under the lease it ran under.
pub(crate) fn drop_on(database: &DatabaseUse, admin: &AdminLogin) -> Result<(), LibError> {
    match &database.reach {
        Reach::Network {
            host,
            network,
            image,
            server,
            port,
            certificate,
        } => {
            let shot = database::one_shot_drop(
                Server {
                    conf_name: &database.conf_name,
                    host: server,
                    port,
                    certificate,
                },
                admin,
                &database.database,
                &database.user,
            )?;
            let (exit, lines) = run_one_shot(host, network, &image.reference, server, shot)?;
            if exit != 0 {
                return Err(fail(format!("exit {exit}: {}", lines.join("; "))));
            }
            Ok(())
        }
        Reach::Direct { host, port } => database::drop_direct(
            &database::Direct {
                conf_name: &database.conf_name,
                host,
                port,
                admin,
            },
            &database.database,
            &database.user,
        ),
    }
}

/// Locks the database's user on its server, for the removed instance `for_instance`.
pub(crate) fn lock_on(database: &DatabaseUse, admin: &AdminLogin, for_instance: &str) -> Result<(), LibError> {
    match &database.reach {
        Reach::Network {
            host,
            network,
            image,
            server,
            port,
            certificate,
        } => {
            let server = Server {
                conf_name: &database.conf_name,
                host: server,
                port,
                certificate,
            };
            let shot = database::one_shot_lock(server, admin, &database.user)?;
            match run_one_shot(host, network, &image.reference, for_instance, shot)? {
                (0, _) => Ok(()),
                (exit, lines) => Err(fail(format!("exit {exit}: {}", lines.join("; ")))),
            }
        }
        Reach::Direct { host, port } => database::lock_direct(
            &database::Direct {
                conf_name: &database.conf_name,
                host,
                port,
                admin,
            },
            &database.user,
        ),
    }
}

/// `check#Database`: whether the admin login connects, and whether the database and the user are there.
pub(crate) fn check_on(
    database: &DatabaseUse,
    admin: &AdminLogin,
    for_instance: &str,
) -> Result<database::DatabaseFound, LibError> {
    match &database.reach {
        Reach::Network {
            host,
            network,
            image,
            server,
            port,
            certificate,
        } => {
            let shot = database::one_shot_check(
                Server {
                    conf_name: &database.conf_name,
                    host: server,
                    port,
                    certificate,
                },
                admin,
                &database.database,
                &database.user,
            )?;
            let (exit, lines) = run_one_shot(host, network, &image.reference, for_instance, shot)?;
            let count = |what: &str| {
                lines
                    .iter()
                    .find_map(|line| line.strip_prefix(&format!("moqui: {what} ")))
                    .is_some_and(|count| count.trim() != "0")
            };
            Ok(database::DatabaseFound {
                connected: exit == 0,
                database_exists: count("database"),
                user_exists: count("user"),
            })
        }
        Reach::Direct { host, port } => database::check_direct(
            &database::Direct {
                conf_name: &database.conf_name,
                host,
                port,
                admin,
            },
            &database.database,
            &database.user,
        ),
    }
}

/// Runs a one-shot client container on a database server's network to its end, and removes it: its exit code and the
/// `moqui:` lines of its logs (nothing else of them is kept).
pub(crate) fn run_one_shot(
    host_row: &EntityValue,
    network: &str,
    image: &str,
    for_instance: &str,
    shot: OneShot,
) -> Result<(i64, Vec<String>), LibError> {
    let host = connect_host(host_row)?;
    let wait = shot.wait.unwrap_or(ONE_SHOT_WAIT);
    let mut tag = [0_u8; 4];
    moqui_vault::rng::Rng::fill(&mut moqui_vault::rng::OsRng, &mut tag);
    let name = format!("{for_instance}-db-{}", moqui_vault::text::hex(&tag));
    let spec = ContainerSpec {
        name: name.clone(),
        image: image.to_string(),
        pull: true,
        entrypoint: shot.entrypoint,
        cmd: shot.cmd,
        labels: vec![
            (ONE_SHOT_LABEL.to_string(), "true".to_string()),
            ("moqui.instance".to_string(), for_instance.to_string()),
        ],
        network: Some(network.to_string()).filter(|network| !network.is_empty()),
        mounts: shot
            .mounts
            .into_iter()
            .map(|(source, target)| Mount {
                kind: MountKind::Volume,
                source,
                target,
                read_only: false,
            })
            .collect(),
        restart: RestartPolicy::No,
        secrets: shot
            .files
            .into_iter()
            .map(|(file, bytes)| SecretFile::new(file, bytes, 0, 0))
            .collect(),
        ..ContainerSpec::default()
    };
    let container = host.create_spec(&spec)?;
    let ran = (|| -> Result<(i64, Vec<String>), LibError> {
        host.start(&container)?;
        let until = Instant::now() + wait;
        let info = loop {
            let info = host
                .inspect(&container)?
                .ok_or_else(|| fail(format!("the one-shot {name} is gone")))?;
            if !info.running && info.status != "created" {
                break info;
            }
            if Instant::now() > until {
                return Err(fail(format!("the one-shot {name} did not end in {}s", wait.as_secs())));
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        let logs = host.logs(&container, 200).unwrap_or_default();
        let lines = logs
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("moqui:"))
            .map(str::to_string)
            .collect();
        Ok((info.exit_code.unwrap_or(-1), lines))
    })();
    if let Err(err) = host.remove_container(&container, true) {
        tracing::error!("Instances: the one-shot {name} was not removed: {err}");
    }
    ran
}

/// Pulls an image with the registry login of the lease (`X-Registry-Auth`, which the engine passes to the registry),
/// after checking that the item's own registry is the image's.
pub(crate) fn pull_with_login(host: &DockerHost, image: &EntityValue) -> Result<(), LibError> {
    pull_with_login_ref(host, image, &field(image, "imageName"))
}

/// Pulls `reference` (the image's name, or a digest of its repository a rollback recorded) with the registry login of
/// the `InstanceImage` row `image`, refused unless the reference pulls from that row's registry.
pub(crate) fn pull_with_login_ref(host: &DockerHost, image: &EntityValue, reference: &str) -> Result<(), LibError> {
    use base64::Engine as _;
    let image_id = field(image, "instanceImageId");
    let binding = format!("InstanceImage:{image_id}:registry");
    plan::check_registry(image)?;
    if plan::image_registry(reference) != plan::registry_name(&field(image, "registryLocation")) {
        return Err(fail(format!(
            "{reference} pulls from {}, not InstanceImage {image_id}'s registry: its login goes only there (reasonCode \
             registryMismatch)",
            plan::image_registry(reference)
        )));
    }
    let registry = plan::registry_name(&leased(&binding, "registry").unwrap_or_default());
    let location = plan::registry_name(&field(image, "registryLocation"));
    if registry != location {
        return Err(fail(format!(
            "{binding} is a login of {registry:?}, not {location}, which the image pulls from: the login goes only to \
             its own registry (reasonCode destinationMismatch)"
        )));
    }
    let user = leased(&binding, "username")?;
    let password = leased(&binding, "password")?;
    let auth = Zeroizing::new(
        json!({ "username": user.as_str(), "password": password.as_str(), "serveraddress": location }).to_string(),
    );
    let header = Zeroizing::new(base64::engine::general_purpose::URL_SAFE.encode(auth.as_bytes()));
    let name = reference.to_string();
    // a digest is pulled whole; a name by its repository and tag
    let target = if name.contains('@') {
        format!("/images/create?fromImage={}", encode(&name))
    } else {
        let (repository, tag) = match name.rsplit_once(':') {
            Some((repository, tag)) if !tag.contains('/') => (repository.to_string(), tag.to_string()),
            _ => (name.clone(), "latest".to_string()),
        };
        format!("/images/create?fromImage={}&tag={}", encode(&repository), encode(&tag))
    };
    let response = host
        .client()
        .request(Method::Post, host.url(&target))
        .header("X-Registry-Auth", header.as_str())
        .timeout(PULL_TIMEOUT)
        .allow_in_sim(true)
        .send(false)?;
    if response.status() >= 300 {
        return Err(DockerHost::problem(&format!("pulling image {name}"), &response));
    }
    if let Some(line) = response.body().lines().rev().find(|line| line.contains("\"error\"")) {
        return Err(fail(format!("pulling image {name}: {line}")));
    }
    Ok(())
}

/// Whether an engine's refusal says the network is there already.
fn already_there(err: &LibError) -> bool {
    let message = err.message().to_ascii_lowercase();
    message.contains("409") || message.contains("already exists")
}

/// What an instance's container is made of, from its rows: its settings (never a secret), its volumes (mount point and
/// name), its host config, and its secret files, each a value this provision made (`values`, by secret name) or else
/// leased by its binding from the lease the thread runs under.
pub(crate) struct Parts {
    pub(crate) env: Vec<(String, String)>,
    pub(crate) volumes: Vec<(String, String)>,
    pub(crate) host_config: BTreeMap<String, String>,
    pub(crate) secrets: Vec<(String, Option<String>, Zeroizing<Vec<u8>>)>,
    /// This server's model store, for its local helper in a container.
    pub(crate) models: Option<String>,
}

pub(crate) fn parts(
    facade: &EntityFacade,
    id: &str,
    values: &BTreeMap<String, Zeroizing<String>>,
) -> Result<Parts, LibError> {
    let volumes = rows(facade, INSTANCE_VOLUME, "appInstanceId", id)?
        .iter()
        .map(|volume| (field(volume, "mountPoint"), field(volume, "volumeName")))
        .collect();
    let env: Vec<(String, String)> = rows(facade, INSTANCE_ENV, "appInstanceId", id)?
        .iter()
        .map(|row| (field(row, "envName"), field(row, "envValue")))
        .filter(|(name, _)| !name.is_empty())
        .collect();
    let host_config: BTreeMap<String, String> = rows(facade, INSTANCE_HOST_CONFIG, "appInstanceId", id)?
        .iter()
        .map(|row| (field(row, "hostConfigName"), field(row, "hostConfigValue")))
        .collect();
    let models = (host_config.get("ModelStore").map(String::as_str) == Some("server"))
        .then(kinds::server_models)
        .transpose()?;
    let mut secrets = Vec::new();
    for secret in rows(facade, INSTANCE_SECRET, "appInstanceId", id)? {
        let file = field(&secret, "fileName");
        if file.is_empty() {
            continue;
        }
        let secret_name = field(&secret, "secretName");
        let value = match values.get(&secret_name) {
            Some(value) => value.clone(),
            None => leased(&field(&secret, "bindingKey"), &secret_field(&secret))?,
        };
        let setting = Some(field(&secret, "envName")).filter(|setting| !setting.is_empty());
        secrets.push((file, setting, Zeroizing::new(value.as_bytes().to_vec())));
    }
    // the certificates, which are public and on the rows: a database instance's own, beside its key, and the one of an
    // instance's database instance, which its datasource trusts alone (and checks the name against)
    let certificate_of = |instance_id: &str| -> Result<String, LibError> {
        Ok(one(facade, INSTANCE_DETAIL, "appInstanceId", instance_id)?
            .map(|row| field(&row, "tlsCertificate"))
            .unwrap_or_default())
    };
    let own = certificate_of(id)?;
    if !own.is_empty() {
        secrets.push((kinds::TLS_CERT_FILE.to_string(), None, Zeroizing::new(own.into_bytes())));
    }
    let database = rows(facade, INSTANCE_DEPENDENCY, "appInstanceId", id)?
        .into_iter()
        .find(|dependency| field(dependency, "dependencyRole") == "database")
        .map(|dependency| field(&dependency, "dependsOnInstanceId"))
        .filter(|other| !other.is_empty());
    if let Some(other) = database {
        let trusted = certificate_of(&other)?;
        if !trusted.is_empty() {
            secrets.push((
                kinds::DATABASE_CA_FILE.to_string(),
                Some(kinds::DATABASE_CA_SETTING.to_string()),
                Zeroizing::new(trusted.into_bytes()),
            ));
        }
    }
    Ok(Parts {
        env,
        volumes,
        host_config,
        secrets,
        models,
    })
}

/// The field of its item a secret file holds.
pub(crate) fn secret_field(secret: &EntityValue) -> String {
    Some(field(secret, "fieldName"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "password".to_string())
}

/// An mr-moqui instance's settings of where it dials and the key it pins (§4.4): settings, not secrets. False when this
/// manager's link has no address.
pub(crate) fn link_settings(env: &mut Vec<(String, String)>) -> bool {
    let Some((url, pin)) = crate::link::manager() else {
        return false;
    };
    env.retain(|(name, _)| name != "moqui_conf__manage__url" && name != "moqui_conf__manage__pin");
    env.push(("moqui_conf__manage__url".to_string(), url));
    env.push(("moqui_conf__manage__pin".to_string(), pin));
    true
}

/// The container a deploy replaces a made instance's with (plans/archive/Vault-Instances.md §4.6, step 6): from `image`, with
/// the instance's volumes, settings and secret files (each leased by its binding), its network and published port; no
/// pairing token, since it is paired.
pub(crate) fn replacement_spec(
    facade: &EntityFacade,
    instance: &EntityValue,
    kind: &EntityValue,
    image: &str,
) -> Result<ContainerSpec, LibError> {
    let id = field(instance, "appInstanceId");
    let Parts {
        mut env,
        volumes,
        host_config,
        secrets,
        models,
    } = parts(facade, &id, &BTreeMap::new())?;
    if field(kind, "instanceKindId") == "mr-moqui" {
        link_settings(&mut env);
        // the version it reports, so Monitor's Releases sees the new one (M4's monitor::version_of names it so)
        // its Monitor identity, with the version of the image it now runs, so Monitor's Releases sees it (§4.8)
        let mut next = instance.clone();
        next.set("imageHash", Value::string(image));
        let identity = crate::monitor::identity_of(&field(instance, "environmentId"), &next);
        env.retain(|(name, _)| !identity.iter().any(|(given, _)| given == name));
        env.extend(identity);
    }
    let port = |name: &str, row: &EntityValue| field(row, name).parse::<u16>().ok();
    kinds::container_spec(ContainerInput {
        kind: field(kind, "instanceKindId"),
        name: field(instance, "instanceName"),
        image: image.to_string(),
        pull: false,
        env,
        volumes,
        host_config,
        labels: vec![
            ("moqui.instance".to_string(), id.clone()),
            ("moqui.environment".to_string(), field(instance, "environmentId")),
        ],
        network: Some(field(instance, "networkName")).filter(|network| !network.is_empty()),
        container_port: port("containerPort", kind),
        host_port: port("hostPort", instance),
        host_ip: Some(PUBLISH_ON.to_string()),
        run_as: Some(field(kind, "runAsUser")).filter(|run_as| !run_as.is_empty()),
        secrets,
        models,
    })
}

/// Makes the step's network, volumes and container (secrets as files), starts it and records what its host says.
fn make_container(
    facade: &EntityFacade,
    plan: &Plan,
    step: &Step,
    values: &BTreeMap<String, Zeroizing<String>>,
    report: &mut Vec<String>,
    made: &mut Vec<Made>,
) -> Result<(), LibError> {
    let id = step.id();
    let host = connect_host(&step.host)?;
    let host_id = field(&step.host, "instanceHostId");
    let image = field(&step.image, "imageName");
    // the image first: a pairing token made before a long pull would spend its minutes waiting
    if field(&step.image, "registryLogin") == "Y" {
        pull_with_login(&host, &step.image)?;
    } else if host.image_volumes(&image)?.is_none() {
        host.pull(&image)?;
    }
    let labels = vec![
        ("moqui.instance".to_string(), id.clone()),
        ("moqui.environment".to_string(), plan.environment_id.clone()),
    ];
    let network = Some(field(&step.instance, "networkName")).filter(|network| !network.is_empty());
    if let Some(network) = &network {
        let label_map = json!({ "moqui.environment": plan.environment_id });
        match host.create_network(network, &label_map, false) {
            Ok(()) => report.push(format!("network {network} on host {host_id}")),
            Err(err) if already_there(&err) => {
                // one with no such label was made by hand, for this environment
                let labels = host.network_labels(network)?.unwrap_or_default();
                let owner = labels.get("moqui.environment").map_or("", String::as_str);
                if !owner.is_empty() && owner != plan.environment_id {
                    return Err(fail(format!(
                        "The network {network} on host {host_id} is environment {owner}'s, and AppInstance {id} is of \
                         environment {}: the instances of two environments share none. Make the instance on another \
                         host, or remove the network once nothing is on it (reasonCode networkTaken)",
                        plan.environment_id
                    )));
                }
            }
            Err(err) => return Err(err),
        }
    }
    let Parts {
        mut env,
        volumes,
        host_config,
        mut secrets,
        models,
    } = parts(facade, &id, values)?;
    for (_, name) in &volumes {
        host.create_volume(name, &labels)?;
        made.push(Made::Volume {
            host: step.host.clone(),
            name: name.clone(),
        });
        report.push(format!("volume {name} on host {host_id}"));
    }
    let mut instance = step.instance.clone();
    if field(&step.kind, "instanceKindId") == "mr-moqui" {
        // the one-time pairing token (§4.2): a file, as the other secrets are; only its hash is kept
        let token = new_credential();
        let hash = moqui_vault::text::hex(&sha2::Sha256::digest(token.as_bytes()));
        instance.set("pairingTokenHash", Value::string(hash));
        let expires = moqui_core::user::now_millis() + kinds::PAIRING_TOKEN_MINUTES * 60 * 1000;
        instance.set("pairingTokenExpireDate", moqui_core::user::stamp_value(expires));
        secrets.push((
            kinds::PAIRING_TOKEN_FILE.to_string(),
            None,
            Zeroizing::new(token.as_bytes().to_vec()),
        ));
        // its Monitor identity (§4.8): its instance id, environment and the manager's OTLP address, settings too
        env.extend(crate::monitor::identity_env(facade, plan, step));
        if !link_settings(&mut env) {
            report.push(format!(
                "AppInstance {id}: this manager's link has no address (manage@link-url), so the instance does not \
                 dial it; pair it with a code from System › Instances"
            ));
        }
        // its first start makes its seal with the environment's method (§4.5, M6): an automatic one (the manager's
        // transit, the default, or tpm) by itself; passphrase and shamir wait for `moqui operator init` on its socket
        match crate::transit::environment_method(facade, &step.instance)?.as_str() {
            method @ ("transit" | "tpm") => env.push(("moqui_conf__seal__method".to_string(), method.to_string())),
            method => report.push(format!(
                "AppInstance {id}: its environment's unseal method is {method}: its first start waits sealed for \
                 `moqui operator init` on its operator socket"
            )),
        }
        // its bootstrap secrets wait in memory for its link, sealed to its key when it takes them (§4.5)
        let mut bundle = crate::link::BundleValues::new();
        if let Some(password) = values.get("dbPassword") {
            bundle.insert(
                moqui_core::seal::secrets::DATASOURCE_PASSWORD.to_string(),
                password.clone(),
            );
        }
        crate::link::hold_bundle(&id, bundle, expires);
    }
    let port = |name: &str, row: &EntityValue| field(row, name).parse::<u16>().ok();
    let spec = kinds::container_spec(ContainerInput {
        kind: field(&step.kind, "instanceKindId"),
        name: field(&step.instance, "instanceName"),
        image,
        pull: false,
        env,
        volumes,
        host_config,
        labels,
        network,
        container_port: port("containerPort", &step.kind),
        host_port: port("hostPort", &step.instance),
        host_ip: Some(PUBLISH_ON.to_string()),
        run_as: Some(field(&step.kind, "runAsUser")).filter(|run_as| !run_as.is_empty()),
        secrets,
        models,
    })?;
    let container = host.create_spec(&spec)?;
    made.push(Made::Container {
        host: step.host.clone(),
        instance_id: id.clone(),
        container: container.clone(),
        desired: instance.get("desiredStateEnumId").cloned().unwrap_or(Value::Null),
    });
    // whatever a container before it left pinned: this one pairs with the link key it makes
    crate::link::forget_pinned(facade, &id)?;
    crate::lifecycle::took_container(&mut instance, &container);
    instance.set("desiredStateEnumId", Value::string("IdsRunning"));
    crate::common::store_detail(facade, &instance)?;
    report.push(format!(
        "container {} ({}) on host {host_id}, with {} secret files",
        spec.name,
        container.chars().take(12).collect::<String>(),
        spec.secrets.len()
    ));
    host.start(&container)?;
    let info = host.inspect(&container)?;
    crate::lifecycle::observe(facade, &id, info.as_ref())?;
    match info {
        Some(info) if info.running => report.push(format!("container {} started", spec.name)),
        Some(info) => {
            return Err(fail(format!(
                "container {} is {} after its start",
                spec.name, info.status
            )))
        }
        None => return Err(fail(format!("container {} is gone after its start", spec.name))),
    }
    Ok(())
}
