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

//! Offline operator command. There is no service, job or HTTP endpoint for the snapshot writer.

mod fixture;
mod options;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use crate::db::{embedded, entity_db, entity_facade};
use moqui_core::context::{conf_env, BootOptions, ExecutionContextFactory, Executor};
use moqui_core::entity::{datasource, DdlConf, EntityFacade};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_tools::etl::snapshot::{
    self,
    source::{Reader, SnapshotSource},
    EntityTarget, Journal, Mapper, Set,
};
use options::Options;
use zeroize::Zeroize;

pub(super) fn dispatch(args: &[String]) -> Result<(), Error> {
    let options = options::parse(args)?;
    crate::logging::install();
    let (runtime, framework) = crate::runtime_framework_dirs();
    let cluster = runtime.join("db/embedded");
    crate::embedded_checksum::verify(&runtime)?;
    let _lock = offline(&cluster)?;
    let factory = ExecutionContextFactory::boot_with_options(
        &runtime,
        &framework,
        BootOptions {
            executor: Executor::Inline,
            hold_schedules: true,
            // Reject the runtime before opening its seal or running any extension.
            unseal: Some(Arc::new(|gate| {
                validate_target(gate.conf)?;
                moqui_core::seal::open_unattended(gate)
            })),
            ..Default::default()
        },
    )?;
    // No server startup, init_tools, scheduler, queue consumer, search or outgoing transport.
    let (mut source, crypt) = options::source(&options.source, &options.snapshot)?;
    if !options.create {
        options::private_file(&options.journal)?;
    }
    let password = options::password()?;
    let mut db_conf = entity_db::transactional_conf(&factory)?;
    entity_db::embedded_password(&factory, &mut db_conf, &cluster)?;
    let pool = crate::load_pool(&db_conf.pool);
    let install = embedded::shared_install_dir(&runtime, &cluster);
    let connections = pool.max + entity_facade::embedded_group_pool_max(&factory);
    let db = entity_db::open(db_conf, &cluster, &install, connections)?;
    let result = (|| {
        let target = target_id(&db)?;
        let facade = entity_facade::open_entity_facade_for_db(&factory, &db, pool)?;
        for group in facade.group_names() {
            facade.set_ddl_conf(
                &group,
                DdlConf {
                    startup_add_missing: false,
                    runtime_add_missing: false,
                    runtime_add_fks: false,
                },
            );
        }
        entity_facade::attach(&factory, facade.clone());
        let ec = factory.new_context();
        let _entered = ec.enter();
        let _authz = ec.require_authz();
        let operator = authenticate(&options.operator, &password)?;
        let connection = Reader::open(&source);
        source.password.zeroize();
        let mut reader = connection?;
        match options.set.as_str() {
            "fixture" => {
                let (set, mapper) = fixture::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-grants" => {
                let (set, mapper) = snapshot::grants::prepare(&options.snapshot, &facade);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-events" => {
                let (set, mapper) = snapshot::events::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-party-facts" => {
                let (set, mapper) = snapshot::events::party_facts(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-facility-links" => {
                let (set, mapper) = snapshot::periods::facilities(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-catalog-links" => {
                let (set, mapper) = snapshot::periods::catalog(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-store-links" => {
                let (set, mapper) = snapshot::periods::store_links(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-merchandising" => {
                let (set, mapper) = snapshot::periods::merchandising(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-work-links" => {
                let (set, mapper) = snapshot::periods::work_links(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-work-assignments" => {
                let (set, mapper) = snapshot::periods::work_assignments(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-asset-links" => {
                let (set, mapper) = snapshot::periods::asset_links(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-people" => {
                let (set, mapper) = snapshot::people::prepare(&options.snapshot, &facade);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-business-roles" => {
                let (set, mapper) = snapshot::periods::business_roles(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-marketing" => {
                let (set, mapper) = snapshot::marketing::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-invoices" => {
                let (set, mapper) = snapshot::invoices::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-notes" => {
                let (set, mapper) = snapshot::notes::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-content" => {
                let index = options.content_index.as_deref().map(options::read_index).transpose()?;
                let manifest = options
                    .content_index
                    .as_deref()
                    .and_then(Path::parent)
                    .zip(index.as_deref());
                let (set, mapper) = snapshot::content::prepare(&options.snapshot, &facade, manifest)?;
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-orders" => {
                let (set, mapper) = snapshot::orders::prepare(&options.snapshot, &mut reader, options.page_size)?;
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-payments" => {
                let (set, mapper) = snapshot::payments::prepare(&options.snapshot);
                let (set, mapper) = snapshot::orders::routed(set, mapper, &mut reader, options.page_size)?;
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-owners" => {
                let (set, mapper) = snapshot::owners::prepare(
                    &options.snapshot,
                    options.owner_as_of.ok_or_else(|| Error::new("Missing owner cutoff"))?,
                );
                let (set, mapper) = snapshot::orders::routed(set, mapper, &mut reader, options.page_size)?;
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-store-policies" => {
                let (set, mapper) = snapshot::periods::store_policies(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-party-contacts" => {
                let (set, mapper) = snapshot::periods::party_contacts(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-party-points" => {
                let (set, mapper) = snapshot::party_points::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-classifications" => {
                let (set, mapper) = snapshot::classifications::prepare(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-aliases" => {
                let (set, mapper) = snapshot::events::aliases(&options.snapshot);
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)
            }
            "java-proof" => {
                let (set, mapper) = snapshot::proof::prepare(&options.snapshot, &facade, crypt)?;
                snapshot::proof::check_reservations(&facade)?;
                run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)?;
                snapshot::proof::verify(&facade)
            }
            _ => Err(crate::usage::command_usage("import-snapshot")),
        }
    })();
    drop(factory);
    drop(db);
    result
}

/// EmbeddedCluster normally adopts live postmasters. A snapshot must have a stopped cluster to itself.
/// The lock also excludes a second importer while the first is starting PostgreSQL.
fn offline(cluster: &Path) -> Result<File, Error> {
    let data = cluster.join("data");
    if !data.join("PG_VERSION").is_file() || data.join("postmaster.pid").try_exists().unwrap_or(true) {
        return Err(Error::new(
            "Import requires a stopped, seeded embedded PostgreSQL target",
        ));
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(cluster.join(".snapshot-lock"))
        .map_err(|err| Error::new("Cannot open import lock").with_source(err))?;
    lock.try_lock()
        .map_err(|_| Error::new("Target already has an importer"))?;
    Ok(lock)
}

fn validate_target(conf: &moqui_lib::node::MNode) -> Result<(), Error> {
    if !matches!(
        conf_env::conf_attribute(conf, conf_env::PURPOSE).as_str(),
        "dev" | "test"
    ) || moqui_core::web::is_production()
    {
        return Err(Error::new("Snapshot import requires a dedicated dev or test runtime"));
    }
    if conf_env::conf_attribute(conf, "user-facade/login@history-store") != "false" {
        return Err(Error::new("Disable operator login history on the disposable target with moqui_conf__user_facade__login__history_store=false"));
    }
    for node in datasource::datasource_nodes(conf) {
        let group = datasource::datasource_attribute(&node, "group-name");
        if group.is_empty() || datasource::datasource_attribute(&node, "disabled") == "true" {
            continue;
        }
        if datasource::datasource_conf(conf, &group)?.kind != datasource::DatasourceKind::Embedded {
            return Err(Error::new(format!(
                "Snapshot target datasource {group} must be embedded"
            )));
        }
    }
    Ok(())
}

/// A database re-created with the same name must start its own checkpoints, but keep the shared key map.
fn target_id(db: &entity_db::EntityDb) -> Result<String, Error> {
    let mut conn = db.driver.connect()?;
    let rows = conn.query_once(
        "SELECT system_identifier::text || ':' || d.oid::text AS identity
        FROM pg_control_system() CROSS JOIN pg_database d
        WHERE d.datname = current_database() AND NOT EXISTS (
            SELECT FROM pg_stat_activity WHERE backend_type='client backend' AND pid<>pg_backend_pid()
        )",
        &[],
    )?;
    rows.first()
        .and_then(|r| r.get("identity"))
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| Error::new("Snapshot target is already in use or has no database identity"))
}

fn authenticate(username: &str, password: &str) -> Result<String, Error> {
    let refused = || Error::new("An active ADMIN operator must authenticate for snapshot import");
    moqui_core::user::with_client_ip("127.0.0.1", || moqui_core::user::login_user(username, password))
        .map_err(|_| refused())?;
    let id = moqui_core::user::current_user_id()?.ok_or_else(refused)?;
    if !moqui_core::user::is_in_group("ADMIN")? {
        return Err(refused());
    }
    Ok(id)
}

fn run_set(
    options: &Options,
    facade: &EntityFacade,
    source: &mut Reader,
    target: &str,
    operator: &str,
    set: Set,
    mut mapper: impl Mapper,
) -> Result<(), Error> {
    let entities = set.mappings.iter().map(|m| m.entity.as_str()).collect::<Vec<_>>();
    let diff = facade.compare_schema(&entities)?;
    if diff.checked == 0 || !diff.errors.is_empty() || !diff.tables.is_empty() {
        return Err(Error::new(format!(
            "Incompatible import target: {:?} {:?}",
            diff.errors, diff.tables
        )));
    }
    let mut journal = Journal::open(&options.journal, &set, target, operator, options.create)?;
    let mut pages = 0usize;
    snapshot::run(
        &set,
        source,
        &mut journal,
        &mut mapper,
        &mut EntityTarget { facade },
        options.page_size,
        |mapping| {
            pages += 1;
            if options.interrupt_after == Some(pages) {
                return Err(Error::new(format!(
                    "Requested interruption after writing {} page {pages}, before checkpoint",
                    mapping.name
                )));
            }
            Ok(())
        },
    )?;
    let mut unresolved = false;
    for mapping in &set.mappings {
        let t = &mapping.table;
        let table = source.table(&t.schema, &t.name, &t.columns, &t.key)?;
        let count = source.count(&table)?;
        let states = journal.counts(&mapping.name)?;
        println!("{} source={count} outcomes={states:?}", mapping.name);
        unresolved |= states.values().sum::<i64>() != count
            || states.keys().any(|s| !matches!(s.as_str(), "written" | "excluded"));
    }
    if unresolved {
        return Err(Error::new(
            "Incomplete snapshot import. Reconcile the journal and resume without --create",
        ));
    }
    Ok(())
}
