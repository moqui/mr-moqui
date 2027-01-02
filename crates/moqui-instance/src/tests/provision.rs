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

//! M1's Tests column (plans/archive/Vault-Instances.md §6), against the fake engine on Docker and on Podman: a provision
//! deposits its items and puts no secret in any container's environment, labels or command; a provision that opens
//! items needs a lease or machine access; dependencies are made first. And what the review of M1 added: the database is
//! made from a one-shot on the server's network, a published port listens on loopback, a login goes only where its
//! item says, an existing user, database or volume is refused, a failed provision is undone and runs again, an
//! environment's approver group, and one action per lease.

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_lib::docker::fake::FakeEngine;
use moqui_lib::object::Value;
use moqui_vault_server::lease::{self, Ask, LeaseRegistry};
use serde_json::{json, Value as Json};
use sha2::Digest;

use super::{all_text, create, field_of, load, login, recorded_for, setup, sys, vault, Vault};
use crate::services::{create_instance, NewInstance};

const ITEM: &str = "moqui.security.vault.VaultItem";
const INSTANCE: &str = "moqui.server.instance.AppInstance";
const ACTION: &str = "moqui.server.instance.InstanceAction";

/// An environment with its operational vault, and a host that is the fake engine.
pub(super) struct Fleet {
    pub(super) engine: FakeEngine,
    pub(super) vault: Vault,
    pub(super) environment: String,
    pub(super) host: String,
}

pub(super) fn fleet(facade: &EntityFacade, tag: &str, engine: FakeEngine) -> Fleet {
    load(facade, "InstanceTypeData.xml");
    load(facade, "VaultTypeData.xml");
    let vault = vault(facade, tag);
    let environment = format!("env-{tag}");
    create(
        facade,
        "moqui.server.instance.InstanceEnvironment",
        json!({ "environmentId": environment, "environmentTypeEnumId": "IetDemo", "vaultId": vault.vault_id }),
    );
    let host = format!("host-{tag}");
    let address = engine.address();
    create(
        facade,
        "moqui.server.instance.InstanceHost",
        json!({ "instanceHostId": host, "hostTypeId": "docker", "hostProtocol": "http", "hostAddress": "127.0.0.1",
                "adminPort": address.port }),
    );
    Fleet {
        engine,
        vault,
        environment,
        host,
    }
}

impl Fleet {
    pub(super) fn instance(&self, facade: &EntityFacade, given: NewInstance) -> String {
        let given = NewInstance {
            environment_id: self.environment.clone(),
            instance_host_id: self.host.clone(),
            ..given
        };
        sys(|| create_instance(facade, &given)).unwrap()
    }

    /// The order in which the engine was asked to create each container, by name.
    fn created(&self) -> Vec<String> {
        self.engine
            .requests()
            .iter()
            .filter(|request| request.method == "POST" && request.path().ends_with("/containers/create"))
            .map(|request| {
                let body = request.json();
                body["name"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| request.target.split("name=").nth(1).map(str::to_string))
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Each secret file the engine was given, by container name and file name, with its value: archives put into a
    /// Docker container, Podman secrets mounted by a Podman one; removed containers too.
    pub(super) fn secret_files(&self) -> BTreeMap<(String, String), Vec<u8>> {
        let mut files = BTreeMap::new();
        let podman = self.engine.podman_secrets_ever();
        for container in self.engine.containers_ever().values() {
            for (_, file) in &container.files {
                if !file.directory {
                    let name = file.path.rsplit('/').next().unwrap_or_default().to_string();
                    files.insert((container.name.clone(), name), file.bytes.clone());
                }
            }
            for secret in container.body["secrets"].as_array().cloned().unwrap_or_default() {
                let source = secret["source"].as_str().unwrap_or_default();
                if let Some(value) = podman.get(source) {
                    let target = secret["target"].as_str().unwrap_or_default().to_string();
                    files.insert((container.name.clone(), target), value.clone());
                }
            }
        }
        files
    }

    /// The create body of the container named `name`.
    pub(super) fn body_of(&self, name: &str) -> Json {
        self.engine
            .containers_ever()
            .values()
            .find(|container| container.name == name)
            .map(|container| container.body.clone())
            .unwrap_or(Json::Null)
    }
}

fn deposited(facade: &EntityFacade, binding: &str) -> String {
    field_of(facade, ITEM, "bindingKey", binding, "itemKeyWrapEnumId")
}

fn actions(facade: &EntityFacade, instance_id: &str) -> Vec<(String, String)> {
    sys(|| {
        facade
            .find(ACTION)
            .unwrap()
            .eq("appInstanceId", Value::string(instance_id))
            .list()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    crate::common::field(row, "actionEnumId"),
                    crate::common::field(row, "statusId"),
                )
            })
            .collect()
    })
}

pub(super) fn set_row(facade: &EntityFacade, entity: &str, key: &str, id: &str, fields: &[(&str, &str)]) {
    if entity == INSTANCE {
        let values: Vec<(&str, Value)> = fields
            .iter()
            .map(|(name, value)| {
                let value = match *value {
                    "now" => moqui_core::user::now_value(),
                    "" => Value::Null,
                    other => Value::string(other),
                };
                (*name, value)
            })
            .collect();
        return super::set_instance(facade, id, &values);
    }
    sys(|| {
        let mut row = facade
            .find(entity)
            .unwrap()
            .eq(key, Value::string(id))
            .one()
            .unwrap()
            .unwrap();
        for (name, value) in fields {
            row.set(
                *name,
                if value.is_empty() {
                    Value::Null
                } else {
                    Value::string(*value)
                },
            );
        }
        row.update(facade).unwrap();
    });
}

/// A Postgres instance and an mr-moqui instance on it, made by one provision.
pub(super) fn pg_and_app(facade: &EntityFacade, fleet: &Fleet, tag: &str, app_image: &str) -> (String, String) {
    let pg = fleet.instance(
        facade,
        NewInstance {
            instance_image_id: "Postgres18".to_string(),
            instance_name: format!("pg-{tag}"),
            ..NewInstance::default()
        },
    );
    let app = fleet.instance(
        facade,
        NewInstance {
            instance_image_id: app_image.to_string(),
            instance_name: format!("app-{tag}"),
            host_name: format!("app-{tag}.example.test"),
            host_port: "28080".to_string(),
            database_instance_id: pg.clone(),
            ..NewInstance::default()
        },
    );
    (pg, app)
}

/// Dependencies first, deposits, the database from a one-shot on the network, and no secret anywhere but in files.
fn provisions_on(engine: FakeEngine, tag: &str) {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, tag, engine);
    let (pg, app) = pg_and_app(&facade, &fleet, tag, "MoquiLocal");
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    // the preview: both instances, dependencies first, four items deposited, and no lease needed on this host
    let plan = crate::plan::build(&facade, &app).unwrap();
    let steps: Vec<String> = plan.steps.iter().map(crate::plan::Step::id).collect();
    assert_eq!(steps, [pg.clone(), app.clone()]);
    assert!(plan.lease_bindings.is_empty(), "{:?}", plan.lease_bindings);
    let preview = crate::plan::preview(&facade, &plan).unwrap();
    let Some(Value::List(deposits)) = preview.get("deposits") else {
        panic!("{preview:?}")
    };
    assert_eq!(deposits.len(), 4, "{deposits:?}");

    let outcome = crate::provision::provision(&facade, &registry, &app, None).unwrap();
    assert!(
        outcome.report.iter().any(|line| line.contains("deposited")),
        "{:?}",
        outcome.report
    );
    // dependencies are made first: the database's container, then the one-shot that makes the app's database on its
    // network, then the app's container
    let created = fleet.created();
    assert_eq!(created.len(), 3, "{created:?}");
    assert_eq!(created[0], format!("pg-{tag}"));
    assert!(created[1].starts_with(&format!("{app}-db-")), "{created:?}");
    assert_eq!(created[2], format!("app-{tag}"));
    // the one-shot ran on the server's network, with its logins as files, and is gone
    let shot = fleet.body_of(&created[1]);
    assert!(
        shot.to_string().contains(&format!("moqui-env_{tag}"))
            || shot.to_string().contains(&format!("moqui-env-{tag}")),
        "{shot}"
    );
    assert!(!fleet
        .engine
        .containers()
        .values()
        .any(|container| container.name == created[1]));
    // the credentials it made are deposited: wrapped to the deposit key, so the server cannot read them back
    for binding in [
        format!("AppInstance:{pg}:admin"),
        format!("AppInstance:{pg}:tls"),
        format!("AppInstance:{app}:dbPassword"),
        format!("AppInstance:{app}:ingestKey"),
    ] {
        assert_eq!(deposited(&facade, &binding), "VwDeposit", "{binding}");
    }
    let files = fleet.secret_files();
    let admin = files[&(format!("pg-{tag}"), "postgres-password".to_string())].clone();
    let pgpass = String::from_utf8(files[&(created[1].clone(), "pgpass".to_string())].clone()).unwrap();
    assert_eq!(
        pgpass,
        format!(
            "pg-{tag}:5432:*:postgres:{}\n",
            String::from_utf8(admin.clone()).unwrap()
        )
    );
    let statements = String::from_utf8(files[&(created[1].clone(), "make.sql".to_string())].clone()).unwrap();
    let database = format!("app_{tag}");
    assert!(
        statements.contains(&format!("CREATE DATABASE {database} OWNER {database}")),
        "{statements}"
    );
    assert!(statements.contains("SCRAM-SHA-256$4096:"), "{statements}");
    // no conf connection crossed a network to make it
    assert!(recorded_for(&format!("pg-{tag}:5432")).sql.is_empty());
    // the Postgres image reads its password through POSTGRES_PASSWORD_FILE; the app gets its pairing token as a file,
    // and its port is published on the host's loopback only
    assert!(fleet
        .body_of(&format!("pg-{tag}"))
        .to_string()
        .contains("POSTGRES_PASSWORD_FILE"));
    let app_body = fleet.body_of(&format!("app-{tag}")).to_string();
    assert!(
        app_body.contains("127.0.0.1") && app_body.contains("28080"),
        "{app_body}"
    );
    // the database serves TLS with the key it was made with, and its certificate, which is public, is on its row and is
    // what the app's datasource trusts alone: a client that does accepts it for the database's name, and for no other
    let pg_body = fleet.body_of(&format!("pg-{tag}")).to_string();
    assert!(
        pg_body.contains("ssl=on") && pg_body.contains("/run/secrets/tls.key"),
        "{pg_body}"
    );
    let certificate = field_of(&facade, INSTANCE, "appInstanceId", &pg, "tlsCertificate");
    assert!(certificate.starts_with("-----BEGIN CERTIFICATE-----"), "{certificate}");
    assert_eq!(
        files[&(format!("pg-{tag}"), crate::kinds::TLS_CERT_FILE.to_string())],
        certificate.as_bytes()
    );
    let key = String::from_utf8(files[&(format!("pg-{tag}"), "tls.key".to_string())].clone()).unwrap();
    assert!(key.starts_with("-----BEGIN PRIVATE KEY-----"));
    assert_eq!(
        files[&(format!("app-{tag}"), crate::kinds::DATABASE_CA_FILE.to_string())],
        certificate.as_bytes()
    );
    // the setting that names it, as Docker's create body has it (NAME=value) or Podman's (a map)
    let (setting, path) = (
        crate::kinds::DATABASE_CA_SETTING,
        format!("/run/secrets/{}", crate::kinds::DATABASE_CA_FILE),
    );
    assert!(
        app_body.contains(&format!("{setting}={path}")) || app_body.contains(&format!("\"{setting}\":\"{path}\"")),
        "{app_body}"
    );
    {
        use rustls::client::danger::ServerCertVerifier as _;
        use rustls::pki_types::pem::PemObject as _;
        use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
        let der = CertificateDer::from_pem_slice(certificate.as_bytes()).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(der.clone()).unwrap();
        let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier =
            rustls::client::WebPkiServerVerifier::builder_with_provider(std::sync::Arc::new(roots), provider)
                .build()
                .unwrap();
        let check = |name: &str| {
            verifier.verify_server_cert(
                &der,
                &[],
                &ServerName::try_from(name.to_string()).unwrap(),
                &[],
                UnixTime::now(),
            )
        };
        check(&format!("pg-{tag}")).unwrap();
        assert!(check("another-server").is_err());
    }
    let token = files[&(format!("app-{tag}"), crate::kinds::PAIRING_TOKEN_FILE.to_string())].clone();
    let hash = moqui_vault::text::hex(&sha2::Sha256::digest(&token));
    assert_eq!(
        field_of(&facade, INSTANCE, "appInstanceId", &app, "pairingTokenHash"),
        hash
    );
    // its bootstrap bundle waits in memory for its link (M2), with its database password, and is taken once
    assert!(crate::link::bundle_ready(&app));
    let bundle = crate::link::take_bundle(&app).unwrap();
    assert!(
        bundle
            .values
            .contains_key(moqui_core::seal::secrets::DATASOURCE_PASSWORD),
        "{:?}",
        bundle.values.keys()
    );
    assert!(crate::link::take_bundle(&app).is_none());
    // one that did not reach the instance waits again
    crate::link::put_back_bundle(&app, bundle);
    assert!(crate::link::bundle_ready(&app) && crate::link::take_bundle(&app).is_some());
    // no secret in any container's environment, labels or command, nor in any other request; none in a vault row
    let vault_rows = all_text(&facade, ITEM);
    for ((container, file), secret) in &files {
        assert!(
            fleet.engine.secret_outside_files(secret).is_empty(),
            "{container} {file}: {:?}",
            fleet.engine.secret_outside_files(secret)
        );
        let text = String::from_utf8_lossy(secret).to_string();
        assert!(!vault_rows.iter().any(|row| row.contains(&text)));
        assert!(!all_text(&facade, ACTION).iter().any(|row| row.contains(&text)));
    }
    for id in [&pg, &app] {
        assert_eq!(
            field_of(&facade, INSTANCE, "appInstanceId", id, "observedState"),
            "running"
        );
        assert!(!field_of(&facade, INSTANCE, "appInstanceId", id, "instanceUuid").is_empty());
    }
    assert_eq!(
        actions(&facade, &app),
        [("IatProvision".to_string(), "IasDone".to_string())]
    );
    // made already: a second provision is refused
    assert!(crate::provision::provision(&facade, &registry, &app, None).is_err());
}

#[test]
fn a_provision_makes_dependencies_first_deposits_its_items_and_puts_no_secret_in_a_container_on_docker() {
    provisions_on(FakeEngine::docker(), "docker");
}

#[test]
fn a_provision_makes_dependencies_first_deposits_its_items_and_puts_no_secret_in_a_container_on_podman() {
    provisions_on(FakeEngine::podman(), "podman");
}

/// A fake engine has no listener for handover. Preserve the running instance and report a
/// recoverable pairing failure without exposing any of the three generated secrets.
#[test]
fn a_helper_provision_installs_private_files_and_survives_an_unavailable_manager() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "helper", FakeEngine::docker());
    let id = fleet.instance(
        &facade,
        NewInstance {
            instance_name: "helper-one".into(),
            instance_image_id: "MlHelperVulkan".into(),
            helper_gpu: "render:129:992".into(),
            ..NewInstance::default()
        },
    );
    login(&fleet.vault.maker.user);
    let mut services = BTreeMap::new();
    crate::register_services(&mut services).unwrap();
    let params = |id: &str| {
        BTreeMap::from([
            ("appInstanceId".to_string(), Value::string(id)),
            ("actionEnumId".to_string(), Value::string("IatProvision")),
        ])
    };
    let dependent = fleet.instance(
        &facade,
        NewInstance {
            instance_name: "needs-helper".into(),
            instance_image_id: "Postgres18".into(),
            ..NewInstance::default()
        },
    );
    create(
        &facade,
        crate::common::INSTANCE_DEPENDENCY,
        json!({
            "appInstanceId":dependent, "dependencyRole":"helper", "dependsOnInstanceId":id
        }),
    );
    for target in [&id, &dependent] {
        for service in [
            "request_instance_action",
            "provision_app_instance",
            "init_instance_container",
        ] {
            let run = services[format!("moqui_instance::services::{service}").as_str()];
            let refused = run(&params(target), &facade).unwrap_err();
            assert!(refused.message().contains("ML_MODEL_ADMIN"), "{refused}");
        }
    }
    assert!(fleet.engine.requests().is_empty());
    assert!(sys(crate::provision::may_pair), "internal jobs retain their authority");
    create(
        &facade,
        "moqui.security.UserGroupPermission",
        json!({"userGroupId":"IT_helper","userPermissionId":"ML_MODEL_ADMIN","fromDate":0}),
    );
    login(&fleet.vault.maker.user);
    let provision = services["moqui_instance::services::provision_app_instance"];
    let outcome = provision(&params(&id), &facade).unwrap();
    let report = moqui_lib::object::to_plain_string(&outcome["report"]);
    assert!(report.contains("pairing not confirmed"), "{report}");
    let body = fleet.body_of(&id);
    let host = &body["HostConfig"];
    assert_eq!(host["Devices"][0]["PathOnHost"], "/dev/dri/renderD129");
    assert_eq!(host["Mounts"].as_array().unwrap().len(), 2);
    let files = fleet.secret_files();
    for (secret, file) in [
        ("helper-admin", "helper-admin"),
        ("helper-inference", "helper-inference"),
        ("tls", "tls.key"),
    ] {
        assert_eq!(deposited(&facade, &format!("AppInstance:{id}:{secret}")), "VwDeposit");
        let value = std::str::from_utf8(&files[&(id.clone(), file.to_string())]).unwrap();
        assert!(!value.is_empty() && !report.contains(value) && !body.to_string().contains(value));
    }
    let certificate = field_of(&facade, INSTANCE, "appInstanceId", &id, "tlsCertificate");
    assert!(!certificate.is_empty());
    assert_eq!(files[&(id, "tls.crt".to_string())], certificate.as_bytes());
}

/// A failed provision is undone, all of it: its containers and volumes removed, its deposits withdrawn; then it runs
/// again. A user or database there already on the server is refused and named, and undone the same way.
#[test]
fn a_failed_provision_is_undone_and_runs_again() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "retry", FakeEngine::docker());
    create(
        &facade,
        "moqui.server.instance.InstanceImage",
        json!({ "instanceImageId": "Broken", "instanceKindId": "mr-moqui", "imageName": "broken" }),
    );
    let (pg, app) = pg_and_app(&facade, &fleet, "retry", "Broken");
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let bindings = [
        format!("AppInstance:{pg}:admin"),
        format!("AppInstance:{app}:dbPassword"),
    ];
    let undone = |what: &str| {
        assert!(
            fleet.engine.containers().is_empty(),
            "{what}: {:?}",
            fleet.engine.containers()
        );
        assert!(
            fleet.engine.volumes().is_empty(),
            "{what}: {:?}",
            fleet.engine.volumes()
        );
        for binding in &bindings {
            assert!(deposited(&facade, binding).is_empty(), "{what}: {binding}");
        }
        for id in [&pg, &app] {
            assert!(
                field_of(&facade, INSTANCE, "appInstanceId", id, "instanceUuid").is_empty(),
                "{what}"
            );
        }
        assert!(sys(|| {
            facade
                .find("moqui.server.instance.AppInstanceSecret")
                .unwrap()
                .list()
                .unwrap()
                .iter()
                .all(|row| crate::common::field(row, "depositedDate").is_empty())
        }));
    };
    // the engine refuses the app's image: everything before it is undone
    let failed = crate::provision::provision(&facade, &registry, &app, None).unwrap_err();
    assert!(failed.message().contains("unwell"), "{failed}");
    undone("a refused image");
    let report = field_of(&facade, ACTION, "appInstanceId", &app, "report");
    assert!(report.contains("undone: deposit"), "{report}");

    // the user is there already on the server: refused, named, and undone
    set_row(
        &facade,
        INSTANCE,
        "appInstanceId",
        &app,
        &[("instanceImageId", "MoquiLocal")],
    );
    fleet.engine.one_shot(3, "moqui: user app_retry exists\n");
    let refused = crate::provision::provision(&facade, &registry, &app, None).unwrap_err();
    assert!(refused.message().contains("user app_retry exists"), "{refused}");
    assert!(refused.message().contains("databaseExists"), "{refused}");
    undone("an existing user");

    // and then it runs
    fleet
        .engine
        .one_shot(0, "moqui: made database app_retry and user app_retry\n");
    crate::provision::provision(&facade, &registry, &app, None).unwrap();
    for binding in &bindings {
        assert_eq!(deposited(&facade, binding), "VwDeposit");
    }
    assert_eq!(fleet.engine.containers().len(), 2);
}

/// A volume there already holds an earlier instance's data and credentials: the provision is refused before it makes
/// or deposits anything.
#[test]
fn a_volume_there_already_is_refused_before_anything_is_made() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "kept", FakeEngine::docker());
    let pg = fleet.instance(
        &facade,
        NewInstance {
            instance_image_id: "Postgres18".to_string(),
            instance_name: "pg-kept".to_string(),
            ..NewInstance::default()
        },
    );
    fleet.engine.host().create_volume("pg-kept-data", &[]).unwrap();
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let refused = crate::provision::provision(&facade, &registry, &pg, None).unwrap_err();
    assert!(refused.message().contains("volumeKept"), "{refused}");
    assert!(deposited(&facade, &format!("AppInstance:{pg}:admin")).is_empty());
    assert!(fleet.created().is_empty());
}

const ADMIN: &str = "a-database-host-admin-password";

/// An app on a database host, whose admin login is a vault item the provision must lease; the item names `item_host`.
fn on_database_host(facade: &EntityFacade, fleet: &mut Fleet, tag: &str, name: &str, item_host: &str) -> String {
    let database_host = format!("dbhost-{tag}");
    if field_of(
        facade,
        "moqui.server.instance.DatabaseHost",
        "databaseHostId",
        &database_host,
        "databaseHostId",
    )
    .is_empty()
    {
        create(
            facade,
            "moqui.server.instance.DatabaseHost",
            json!({ "databaseHostId": database_host, "instanceKindId": "postgres", "hostAddress": format!("{tag}.db.test"),
                    "hostPort": 5432 }),
        );
        fleet.vault.item(
            "database-credential",
            &format!("DatabaseHost:{database_host}:admin"),
            &json!({ "username": "dbadmin", "password": ADMIN, "host": item_host, "port": "5432" }),
        );
    }
    fleet.instance(
        facade,
        NewInstance {
            instance_image_id: "MoquiLocal".to_string(),
            instance_name: name.to_string(),
            database_host_id: database_host,
            ..NewInstance::default()
        },
    )
}

/// Asks the lease of a provision as its plan names it (with where each item goes) and has it approved.
fn approved_lease(facade: &EntityFacade, fleet: &mut Fleet, registry: &LeaseRegistry, app: &str) -> String {
    login(&fleet.vault.maker.user);
    let plan = crate::plan::build(facade, app).unwrap();
    let asked = registry
        .ask(
            facade,
            &Ask {
                vault_id: &fleet.vault.vault_id,
                bindings: &plan.lease_bindings,
                operation: &plan.operation,
                limit: Some(Duration::from_secs(600)),
                environment_id: None,
            },
        )
        .unwrap();
    fleet.vault.approve(&asked.lease_id);
    login(&fleet.vault.maker.user);
    asked.lease_id
}

#[test]
fn a_provision_that_opens_items_needs_a_lease_or_machine_access() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut fleet = fleet(&facade, "lease", FakeEngine::docker());
    let app = on_database_host(&facade, &mut fleet, "lease", "app-lease", "lease.db.test");
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let binding = "DatabaseHost:dbhost-lease:admin".to_string();
    let plan = crate::plan::build(&facade, &app).unwrap();
    assert_eq!(plan.lease_bindings, std::slice::from_ref(&binding));
    // the lease says where the login goes and which container is made where, which the approver reads
    let made = "provision AppInstance app-lease; DatabaseHost:dbhost-lease:admin to lease.db.test:5432, container \
                app-lease of ";
    assert!(plan.operation.starts_with(made), "{}", plan.operation);
    assert!(
        plan.operation.contains(" on InstanceHost host-lease at 127.0.0.1:"),
        "{}",
        plan.operation
    );

    // no lease, no machine access: refused, and nothing is deposited or sent to the host
    let refused = crate::provision::provision(&facade, &registry, &app, None).unwrap_err();
    assert!(refused.message().contains("leaseRequired"), "{refused}");
    assert!(deposited(&facade, &format!("AppInstance:{app}:dbPassword")).is_empty());
    assert!(fleet.engine.requests().is_empty(), "{:?}", fleet.engine.calls());
    assert_eq!(
        actions(&facade, &app),
        [("IatProvision".to_string(), "IasRefused".to_string())]
    );

    // a lease asked for another operation does not do, approved or not
    let other = registry
        .ask(
            &facade,
            &Ask {
                vault_id: &fleet.vault.vault_id,
                bindings: std::slice::from_ref(&binding),
                operation: "remove AppInstance app-lease",
                limit: Some(Duration::from_secs(600)),
                environment_id: None,
            },
        )
        .unwrap();
    fleet.vault.approve(&other.lease_id);
    login(&fleet.vault.maker.user);
    let refused = crate::provision::provision(&facade, &registry, &app, Some(&other.lease_id)).unwrap_err();
    assert!(
        refused.message().contains("not \"provision AppInstance app-lease;"),
        "{refused}"
    );

    // the provision's own lease: one action at a time under it, and it runs over verified TLS to the database host,
    // with the login its item names, and the lease ends with it
    let lease_id = approved_lease(&facade, &mut fleet, &registry, &app);
    let held = crate::actions::open_authority(
        &facade,
        &registry,
        &fleet.environment,
        &fleet.vault.vault_id,
        false,
        &plan.lease_bindings,
        &crate::plan::places(&plan.destinations),
        &plan.operation,
        Some(&lease_id),
    )
    .unwrap();
    let busy = crate::provision::provision(&facade, &registry, &app, Some(&lease_id)).unwrap_err();
    assert!(busy.message().contains("leaseBusy"), "{busy}");
    drop(held);
    crate::provision::provision(&facade, &registry, &app, Some(&lease_id)).unwrap();
    let recorded = recorded_for("lease.db.test:5432");
    assert_eq!((recorded.user.as_str(), recorded.password.as_str()), ("dbadmin", ADMIN));
    assert_eq!(recorded.ssl_mode, "verify-full");
    assert!(fleet.engine.secret_outside_files(ADMIN.as_bytes()).is_empty());
    assert_eq!(
        field_of(
            &facade,
            "moqui.security.vault.VaultLease",
            "leaseId",
            &lease_id,
            "statusId"
        ),
        "VlsEnded"
    );
    assert!(!registry.holds(&lease_id));
    assert_eq!(
        deposited(&facade, &format!("AppInstance:{app}:dbPassword")),
        "VwDeposit"
    );

    // machine access: the environment holds the item, and its operations run under a lease approved by "machine"
    let second = on_database_host(&facade, &mut fleet, "lease", "app-machine", "lease.db.test");
    login(&fleet.vault.maker.user);
    let grant = moqui_vault_server::machine::ask_grant(
        &registry,
        &facade,
        &fleet.environment,
        &fleet.vault.vault_id,
        std::slice::from_ref(&binding),
    )
    .unwrap();
    fleet.vault.approve(&grant.lease_id);
    login(&fleet.vault.maker.user);
    moqui_vault_server::machine::complete_grant(&registry, &facade, &grant.lease_id, Duration::from_secs(5)).unwrap();
    // given, but not turned on for the environment: still refused
    assert!(crate::provision::provision(&facade, &registry, &second, None).is_err());
    set_row(
        &facade,
        "moqui.server.instance.InstanceEnvironment",
        "environmentId",
        &fleet.environment,
        &[("machineAccess", "Y")],
    );
    let outcome = crate::provision::provision(&facade, &registry, &second, None).unwrap();
    let lease_id = field_of(&facade, ACTION, "instanceActionId", &outcome.action_id, "leaseId");
    assert_eq!(
        field_of(
            &facade,
            "moqui.security.vault.VaultLease",
            "leaseId",
            &lease_id,
            "machineAccess"
        ),
        "Y"
    );
    assert_eq!(
        field_of(&facade, ACTION, "instanceActionId", &outcome.action_id, "machineAccess"),
        "Y"
    );

    // an environment with an approver group takes actions only from its members
    set_row(
        &facade,
        "moqui.server.instance.InstanceEnvironment",
        "environmentId",
        &fleet.environment,
        &[("approverUserGroupId", "IT_LEASE_APPROVERS")],
    );
    let third = on_database_host(&facade, &mut fleet, "lease", "app-third", "lease.db.test");
    login(&fleet.vault.maker.user);
    let refused = crate::provision::provision(&facade, &registry, &third, None).unwrap_err();
    assert!(refused.message().contains("notEnvironmentMember"), "{refused}");
}

/// A login goes only where its item says: a database host whose row was pointed elsewhere, and a registry login of
/// another registry or for an image of another registry, are refused.
#[test]
fn a_login_goes_only_to_the_server_its_item_names() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut fleet = fleet(&facade, "dest", FakeEngine::docker());
    // the item names another server than the row: the row was changed after the item was made
    let app = on_database_host(&facade, &mut fleet, "dest", "app-dest", "real.db.example");
    let registry = lease::registry(ctx.factory());
    let lease_id = approved_lease(&facade, &mut fleet, &registry, &app);
    let refused = crate::provision::provision(&facade, &registry, &app, Some(&lease_id)).unwrap_err();
    assert!(refused.message().contains("destinationMismatch"), "{refused}");
    assert!(
        recorded_for("dest.db.test:5432").password.is_empty(),
        "no connection with the login"
    );
    assert!(
        deposited(&facade, &format!("AppInstance:{app}:dbPassword")).is_empty(),
        "undone"
    );

    // an image whose name pulls from another registry than its row's: refused before any lease
    create(
        &facade,
        "moqui.server.instance.InstanceImage",
        json!({ "instanceImageId": "Elsewhere", "instanceKindId": "mr-moqui", "imageName": "evil.example/moqui:1",
                "registryLocation": "registry.example.com", "registryLogin": "Y" }),
    );
    let pulled = fleet.instance(
        &facade,
        NewInstance {
            instance_image_id: "Elsewhere".to_string(),
            instance_name: "app-elsewhere".to_string(),
            ..NewInstance::default()
        },
    );
    let refused = crate::plan::build(&facade, &pulled).unwrap_err();
    assert!(refused.message().contains("registryMismatch"), "{refused}");

    // a registry login whose item is another registry's: refused at the pull, before the login is sent
    create(
        &facade,
        "moqui.server.instance.InstanceImage",
        json!({ "instanceImageId": "Private", "instanceKindId": "mr-moqui", "imageName": "registry.example.com/moqui:1",
                "registryLocation": "https://registry.example.com/", "registryLogin": "Y" }),
    );
    fleet.vault.item(
        "registry-login",
        "InstanceImage:Private:registry",
        &json!({ "registry": "other.example.com", "username": "puller", "password": "a-registry-token-value" }),
    );
    let private = fleet.instance(
        &facade,
        NewInstance {
            instance_image_id: "Private".to_string(),
            instance_name: "app-private".to_string(),
            ..NewInstance::default()
        },
    );
    let plan = crate::plan::build(&facade, &private).unwrap();
    assert!(
        plan.operation
            .contains("InstanceImage:Private:registry to registry.example.com"),
        "{}",
        plan.operation
    );
    let lease_id = approved_lease(&facade, &mut fleet, &registry, &private);
    let refused = crate::provision::provision(&facade, &registry, &private, Some(&lease_id)).unwrap_err();
    assert!(refused.message().contains("destinationMismatch"), "{refused}");
    assert!(fleet.engine.secret_outside_files(b"a-registry-token-value").is_empty());
    assert!(
        !fleet.engine.calls().iter().any(|call| call.contains("/images/create")),
        "{:?}",
        fleet.engine.calls()
    );
}

#[test]
fn an_action_asked_from_a_screen_waits_for_its_lease_then_runs() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut fleet = fleet(&facade, "request", FakeEngine::docker());
    let app = on_database_host(&facade, &mut fleet, "request", "app-request", "request.db.test");
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let requested = crate::actions::request(ctx.factory(), &facade, &registry, &app, "provision", false).unwrap();
    assert_eq!(requested.status, crate::actions::WAITING);
    let lease_id = requested.lease_id.clone().unwrap();
    fleet.vault.approve(&lease_id);
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let status = loop {
        let status = field_of(&facade, ACTION, "instanceActionId", &requested.action_id, "statusId");
        // a waiting action is running once its lease opens, then done
        let busy = status == crate::actions::WAITING || status == crate::actions::RUNNING;
        if !busy || std::time::Instant::now() > until {
            break status;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(status, crate::actions::DONE);
    assert!(!field_of(&facade, INSTANCE, "appInstanceId", &app, "instanceUuid").is_empty());
}

/// The thread that waits for a waiting action's lease reads the action and lease rows its request wrote, so it starts
/// once that request's transaction commits (InstanceDeploy found it starting at once, seeing neither row, and leaving
/// the action waiting for good); and it runs as the member who asked, signed in by their username.
#[test]
fn a_waiting_action_starts_once_its_request_commits_and_runs_as_who_asked() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut fleet = fleet(&facade, "commit", FakeEngine::docker());
    let app = on_database_host(&facade, &mut fleet, "commit", "app-commit", "commit.db.test");
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let tx = facade.transactions_for(ACTION).unwrap();
    assert!(tx.begin(None).unwrap());
    let requested = crate::actions::request(ctx.factory(), &facade, &registry, &app, "provision", false).unwrap();
    let lease_id = requested.lease_id.clone().unwrap();
    fleet.vault.approve(&lease_id);
    login(&fleet.vault.maker.user);
    let status = || field_of(&facade, ACTION, "instanceActionId", &requested.action_id, "statusId");
    std::thread::sleep(Duration::from_millis(500));
    // its lease is open, and nothing ran: the request has not committed
    assert_eq!(status(), crate::actions::WAITING);
    tx.commit().unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while (status() == crate::actions::WAITING || status() == crate::actions::RUNNING)
        && std::time::Instant::now() < until
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(status(), crate::actions::DONE);
    // the provision it ran is recorded as the maker's, so the thread signed in as them
    let ran: Vec<String> = sys(|| {
        facade
            .find(ACTION)
            .unwrap()
            .eq("appInstanceId", Value::string(&app))
            .list()
            .unwrap()
            .into_values()
            .into_iter()
            .filter(|row| crate::common::field(row, "instanceActionId") != requested.action_id)
            .map(|row| crate::common::field(&row, "userId"))
            .collect()
    });
    assert!(
        !ran.is_empty() && ran.iter().all(|user| *user == fleet.vault.maker.user),
        "{ran:?}"
    );
}

/// The instances of two environments share no network on a host, however alike the environments' ids are.
#[test]
fn an_environment_has_a_network_of_its_own() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "net.a", FakeEngine::docker());
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    create(
        &facade,
        "moqui.server.instance.InstanceEnvironment",
        json!({ "environmentId": "env-net_a", "environmentTypeEnumId": "IetDemo", "vaultId": fleet.vault.vault_id }),
    );
    let postgres = |environment: &str, name: &str| {
        let given = NewInstance {
            instance_image_id: "Postgres18".to_string(),
            instance_name: name.to_string(),
            environment_id: environment.to_string(),
            instance_host_id: fleet.host.clone(),
            ..NewInstance::default()
        };
        sys(|| create_instance(&facade, &given)).unwrap()
    };
    let network = |id: &str| field_of(&facade, INSTANCE, "appInstanceId", id, "networkName");
    let first = postgres("env-net.a", "pg-net1");
    let second = postgres("env-net_a", "pg-net2");
    assert_eq!(network(&first), "moqui-env_net_a");
    assert!(network(&second).starts_with("moqui-env_net_a-"), "{}", network(&second));
    let other = postgres("env-net.a", "pg-net3");
    assert_eq!(network(&other), network(&first));
    assert_eq!(network(&postgres("env-net_a", "pg-net4")), network(&second));
    for id in [&first, &second] {
        crate::provision::provision(&facade, &registry, id, None).unwrap();
    }
    assert!(fleet
        .engine
        .networks()
        .is_superset(&[network(&first), network(&second)].into()));
    // a network the host has already is taken only when it is the environment's own
    let third = postgres("env-net_a", "pg-net5");
    let taken = network(&first);
    super::set_instance(&facade, &third, &[("networkName", Value::string(&taken))]);
    let refused = crate::provision::provision(&facade, &registry, &third, None).unwrap_err();
    assert!(refused.message().contains("networkTaken"), "{refused}");
    // an environment stays on the network its instances have, also once the plain name is free
    super::set_instance(&facade, &third, &[("networkName", Value::string(network(&second)))]);
    for id in [&first, &other] {
        super::set_instance(&facade, id, &[("networkName", Value::string("moqui-elsewhere"))]);
    }
    assert_eq!(network(&postgres("env-net_a", "pg-net6")), network(&second));
}

/// A removal asks for the lock of the database user its provision made, and never waits for it: an approver opens the
/// lease of the server's admin login, or the environment's machine access does at once.
#[test]
fn a_removed_instances_database_user_is_locked() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let mut fleet = fleet(&facade, "lock", FakeEngine::docker());
    let app = on_database_host(&facade, &mut fleet, "lock", "app-lock", "lock.db.test");
    let second = on_database_host(&facade, &mut fleet, "lock", "app-lock2", "lock.db.test");
    let registry = lease::registry(ctx.factory());
    for id in [&app, &second] {
        let lease_id = approved_lease(&facade, &mut fleet, &registry, id);
        crate::provision::provision(&facade, &registry, id, Some(&lease_id)).unwrap();
    }
    let locked = |user: &str| {
        recorded_for("lock.db.test:5432")
            .sql
            .iter()
            .any(|sql| sql == &format!("ALTER ROLE {user} NOLOGIN"))
    };
    let lock_action = |id: &str| {
        let found: Vec<_> = sys(|| {
            crate::common::rows(&facade, ACTION, "appInstanceId", id)
                .unwrap()
                .into_iter()
                .filter(|row| crate::common::field(row, "actionEnumId") == "IatLockDatabase")
                .collect()
        });
        let row = found.first().expect("a lock was asked for");
        (
            crate::common::field(row, "instanceActionId"),
            crate::common::field(row, "leaseId"),
        )
    };
    // an instance that is there keeps its user
    let refused = crate::actions::request(ctx.factory(), &facade, &registry, &app, "lock-database", false).unwrap_err();
    assert!(refused.message().contains("is not removed"), "{refused}");

    let user = field_of(&facade, INSTANCE, "appInstanceId", &app, "databaseUser");
    let outcome = sys(|| crate::lifecycle::act(&facade, &registry, &app, "remove", None, false)).unwrap();
    assert_eq!(
        field_of(&facade, INSTANCE, "appInstanceId", &app, "desiredStateEnumId"),
        "IdsRemoved"
    );
    let (action, lease_id) = lock_action(&app);
    assert!(
        outcome.report.iter().any(|line| line.contains(&lease_id)),
        "{:?}",
        outcome.report
    );
    assert!(!locked(&user), "its lease is not open yet");
    fleet.vault.approve(&lease_id);
    login(&fleet.vault.maker.user);
    let status = || field_of(&facade, ACTION, "instanceActionId", &action, "statusId");
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while (status() == crate::actions::WAITING || status() == crate::actions::RUNNING)
        && std::time::Instant::now() < until
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(status(), crate::actions::DONE);
    assert!(locked(&user));

    // under machine access it is locked with the removal
    let binding = "DatabaseHost:dbhost-lock:admin".to_string();
    let grant = moqui_vault_server::machine::ask_grant(
        &registry,
        &facade,
        &fleet.environment,
        &fleet.vault.vault_id,
        std::slice::from_ref(&binding),
    )
    .unwrap();
    fleet.vault.approve(&grant.lease_id);
    login(&fleet.vault.maker.user);
    moqui_vault_server::machine::complete_grant(&registry, &facade, &grant.lease_id, Duration::from_secs(5)).unwrap();
    set_row(
        &facade,
        "moqui.server.instance.InstanceEnvironment",
        "environmentId",
        &fleet.environment,
        &[("machineAccess", "Y")],
    );
    let user = field_of(&facade, INSTANCE, "appInstanceId", &second, "databaseUser");
    sys(|| crate::lifecycle::act(&facade, &registry, &second, "remove", None, false)).unwrap();
    assert!(locked(&user));
    assert_eq!(
        field_of(&facade, ACTION, "instanceActionId", &lock_action(&second).0, "statusId"),
        crate::actions::DONE
    );
}

#[test]
fn stop_start_and_remove_go_through_the_host_type_and_the_reconcile_job_observes() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "life", FakeEngine::docker());
    let pg = fleet.instance(
        &facade,
        NewInstance {
            instance_image_id: "Postgres18".to_string(),
            instance_name: "pg-life".to_string(),
            ..NewInstance::default()
        },
    );
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    crate::provision::provision(&facade, &registry, &pg, None).unwrap();
    let container = field_of(&facade, INSTANCE, "appInstanceId", &pg, "instanceUuid");
    sys(|| crate::lifecycle::act(&facade, &registry, &pg, "stop", None, false)).unwrap();
    assert_eq!(fleet.engine.containers()[&container].status, "exited");
    assert_eq!(
        field_of(&facade, INSTANCE, "appInstanceId", &pg, "desiredStateEnumId"),
        "IdsStopped"
    );
    sys(|| crate::lifecycle::act(&facade, &registry, &pg, "start", None, false)).unwrap();
    assert_eq!(fleet.engine.containers()[&container].status, "running");
    // the job observes and changes nothing on the host
    let before = fleet.engine.calls().len();
    let done = sys(|| crate::reconcile::reconcile(&facade)).unwrap();
    assert_eq!(done.observed, 1);
    assert!(
        fleet.engine.calls()[before..]
            .iter()
            .all(|call| call.starts_with("GET ")),
        "{:?}",
        &fleet.engine.calls()[before..]
    );
    sys(|| crate::lifecycle::act(&facade, &registry, &pg, "remove", None, true)).unwrap();
    assert!(fleet.engine.removed().iter().any(|(id, _)| *id == container));
    assert!(fleet.engine.volumes().is_empty(), "{:?}", fleet.engine.volumes());
    assert!(field_of(&facade, INSTANCE, "appInstanceId", &pg, "instanceUuid").is_empty());
    assert_eq!(
        field_of(&facade, INSTANCE, "appInstanceId", &pg, "desiredStateEnumId"),
        "IdsRemoved"
    );
    let verbs: Vec<String> = actions(&facade, &pg).into_iter().map(|(verb, _)| verb).collect();
    for verb in ["IatProvision", "IatStop", "IatStart", "IatRemove"] {
        assert!(verbs.contains(&verb.to_string()), "{verbs:?}");
    }
}

/// A removal that stopped once the container was gone is finished by asking for it again. What it kept is named when the
/// instance is provisioned again, which takes none of it, pins nothing of the old container, and leaves it removed when it
/// fails.
#[test]
fn a_removed_instance_is_provisioned_again_as_a_new_one() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "again", FakeEngine::docker());
    create(
        &facade,
        "moqui.server.instance.InstanceImage",
        json!({ "instanceImageId": "BrokenPg", "instanceKindId": "postgres", "imageName": "broken" }),
    );
    let pg = fleet.instance(
        &facade,
        NewInstance {
            instance_image_id: "Postgres18".to_string(),
            instance_name: "pg-again".to_string(),
            ..NewInstance::default()
        },
    );
    login(&fleet.vault.maker.user);
    let registry = lease::registry(ctx.factory());
    let of = |name: &str| field_of(&facade, INSTANCE, "appInstanceId", &pg, name);
    crate::provision::provision(&facade, &registry, &pg, None).unwrap();

    // as a removal that failed after the container went leaves it
    let container = of("instanceUuid");
    fleet.engine.host().remove_container(&container, false).unwrap();
    super::set_instance(
        &facade,
        &pg,
        &[("instanceUuid", Value::Null), ("linkKeyHash", Value::string("fp-old"))],
    );
    sys(|| crate::lifecycle::act(&facade, &registry, &pg, "remove", None, false)).unwrap();
    assert_eq!(
        (of("desiredStateEnumId"), of("linkKeyHash")),
        ("IdsRemoved".into(), String::new())
    );

    let refused = || {
        let refused = crate::provision::provision(&facade, &registry, &pg, None).unwrap_err();
        assert_eq!(of("desiredStateEnumId"), "IdsRemoved");
        refused.message().to_string()
    };
    assert!(refused().contains("depositKept"), "{}", refused());
    sys(|| {
        for item in crate::common::rows(
            &facade,
            "moqui.security.vault.VaultItem",
            "vaultId",
            &fleet.vault.vault_id,
        )
        .unwrap()
        {
            item.delete(&facade).unwrap();
        }
    });
    assert!(refused().contains("volumeKept"), "{}", refused());
    for (volume, _) in fleet.engine.volumes() {
        fleet.engine.host().remove_volume(&volume).unwrap();
    }
    set_row(
        &facade,
        INSTANCE,
        "appInstanceId",
        &pg,
        &[("instanceImageId", "BrokenPg")],
    );
    // what the removed one deposited stays noted: by it the database user it left is found
    let deposited_at = || {
        let secret = "moqui.server.instance.AppInstanceSecret";
        field_of(&facade, secret, "appInstanceId", &pg, "depositedDate")
    };
    let before = deposited_at();
    assert!(!before.is_empty());
    assert!(refused().contains("unwell"), "{}", refused());
    assert_eq!(deposited_at(), before);

    set_row(
        &facade,
        INSTANCE,
        "appInstanceId",
        &pg,
        &[("instanceImageId", "Postgres18")],
    );
    super::set_instance(&facade, &pg, &[("linkKeyHash", Value::string("fp-old"))]);
    crate::provision::provision(&facade, &registry, &pg, None).unwrap();
    assert_eq!(
        (of("desiredStateEnumId"), of("linkKeyHash")),
        ("IdsRunning".into(), String::new())
    );
}

/// An action whose lease is over, with nothing left that waits for it, is marked failed by the reconcile job, and one
/// whose lease has time goes on waiting.
#[test]
fn an_action_that_nothing_waits_for_any_more_is_marked_failed() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let fleet = fleet(&facade, "left", FakeEngine::docker());
    let now = moqui_core::user::now_millis();
    let waiting = |lease: &str, expires: i64| {
        create(
            &facade,
            "moqui.security.vault.VaultLease",
            json!({ "leaseId": lease, "vaultId": fleet.vault.vault_id, "expireMillis": expires }),
        );
        create(
            &facade,
            ACTION,
            json!({ "instanceActionId": format!("A-{lease}"), "appInstanceId": "any", "actionEnumId": "IatLockDatabase",
                    "statusId": crate::actions::WAITING, "leaseId": lease, "startDate": now }),
        );
    };
    waiting("lease-over", now - 3_600_000);
    waiting("lease-open", now + 3_600_000);
    sys(|| crate::reconcile::reconcile(&facade)).unwrap();
    let of = |lease: &str, name: &str| field_of(&facade, ACTION, "instanceActionId", &format!("A-{lease}"), name);
    assert_eq!(of("lease-over", "statusId"), crate::actions::FAILED);
    assert!(of("lease-over", "report").contains("Ask for the action again"));
    assert!(!of("lease-over", "endDate").is_empty());
    assert_eq!(of("lease-open", "statusId"), crate::actions::WAITING);
}

#[test]
fn helper_recovery_is_internal_bound_to_the_environment_and_retries_partial_deposits() {
    use crate::services::deposit_ml_helper_recovery;
    use moqui_core::seal::{file, secrets, Keeper, Mode, SealConf};
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    let dir = std::env::temp_dir().join(super::new_id("moqui-helper-recovery"));
    std::fs::create_dir(&dir).unwrap();
    let keeper = Keeper::open(&file::path_in(&dir), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    ctx.factory().set_seal_keeper(std::sync::Arc::new(keeper));
    let fleet = fleet(&facade, "recover", FakeEngine::docker());
    login(&fleet.vault.maker.user);
    let id = "worker";
    let base = "https://worker:8090";
    let entity = "moqui.llm.LlmHelper";
    create(
        &facade,
        entity,
        json!({"helperId":id,"baseUrl":base,"environmentId":fleet.environment,"state":"pairing"}),
    );
    let mut p = BTreeMap::from([
        ("helperId".to_string(), Value::string(id)),
        ("environmentId".to_string(), Value::string(&fleet.environment)),
    ]);
    assert!(deposit_ml_helper_recovery(&p, &facade).is_err());
    let pending = |params: &BTreeMap<String, Value>| sys(|| deposit_ml_helper_recovery(params, &facade));
    let admin = secrets::random_password().unwrap();
    let infer = secrets::random_password().unwrap();
    secrets::put_named(&secrets::helper_key_name(id, base, "admin"), &admin).unwrap();
    assert!(pending(&p).is_err());
    secrets::put_named(&secrets::helper_key_name(id, base, "inference"), &infer).unwrap();
    let answer = pending(&p).unwrap();
    assert_eq!(answer, pending(&p).unwrap());
    let Some(Value::List(bindings)) = answer.get("recoveryBindings") else {
        panic!("missing bindings")
    };
    assert_eq!(bindings.len(), 2);
    for binding in bindings {
        let binding = moqui_lib::object::to_plain_string(binding);
        assert_eq!(deposited(&facade, &binding), "VwDeposit");
        let cipher = field_of(&facade, ITEM, "bindingKey", &binding, "bodyCipher");
        for key in [&admin, &infer] {
            assert!(!binding.contains(key.as_str()) && !cipher.contains(key.as_str()));
        }
    }
    p.insert("appInstanceId".to_string(), Value::string("elsewhere"));
    assert!(pending(&p).is_err());
    p.remove("appInstanceId");
    p.insert("environmentId".to_string(), Value::string("elsewhere"));
    assert!(pending(&p).is_err());
    p.insert("environmentId".to_string(), Value::string(&fleet.environment));
    set_row(&facade, entity, "helperId", id, &[("state", "ready")]);
    assert!(pending(&p).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
