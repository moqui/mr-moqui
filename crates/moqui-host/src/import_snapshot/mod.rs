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
    Converting, EntityTarget, Inputs, Journal, Mapper, Set,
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
    let (mut source, crypt, zones, password_hash_type) = options::source(&options.source, &options.snapshot)?;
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
        if crypt.is_some() && !facade.crypt_read_java() {
            return Err(Error::new(
                "The source settings give Java's crypt key, and this runtime does not read the formats of Moqui Java: \
                 set entity-facade@crypt-read-java to true for the import (moqui_conf__entity_facade__crypt_read_java=true)",
            ));
        }
        entity_facade::attach(&factory, facade.clone());
        let ec = factory.new_context();
        let _entered = ec.enter();
        let _authz = ec.require_authz();
        let operator = authenticate(&options.operator, &password)?;
        let connection = Reader::open(&source);
        source.password.zeroize();
        // a source in another zone than UTC is read as instants in its own; one in UTC is read as it is
        let named = |zone: &jiff::tz::TimeZone| zone.iana_name().unwrap_or("UTC").to_string();
        let (database, server) = (named(&zones.database), named(&zones.server));
        let mut reader = Converting::new(connection?, zones);
        // Java's password hash type, where the settings name one other than its default
        if let Some(kind) = &password_hash_type {
            reader = reader.with_password_hash_type(kind);
        }
        match snapshot::check_time_zone(&mut reader, options.page_size)? {
            0 => println!("time zone: the source has no audited date to compare with its column"),
            agreed => println!(
                "time zone: {agreed} audited dates of keys agree with their columns in {database} (server {server})"
            ),
        }
        let index = options.content_index.as_deref().map(options::read_index).transpose()?;
        let copies = options.content_index.as_deref().and_then(Path::parent);
        let (mut set, mapper) = options.set.prepare(Inputs {
            snapshot: &options.snapshot,
            target: &facade,
            source: &mut reader,
            page_size: options.page_size,
            crypt,
            owner_as_of: options.owner_as_of,
            content_index: copies.zip(index.as_deref()),
            key_maps: options.key_maps.as_deref(),
        })?;
        // the zones are part of what a row becomes: a journal of other zones is refused on resume
        set.revision = options::zoned(&set.revision, &database, &server);
        run_set(&options, &facade, &mut reader, &target, &operator, set, mapper)?;
        options.set.verify.map_or(Ok(()), |verify| verify(&facade))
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
    source: &mut Converting<Reader>,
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
    for remark in mapper.remarks() {
        println!("{remark}");
    }
    // the hour an autumn change repeats is two instants: each such value was read as the later, as Java read it
    let own = |table: &str| set.mappings.iter().any(|m| m.table.name == table);
    for (table, column, rows) in source.repeated().into_iter().filter(|(table, ..)| own(table)) {
        println!("time zone: {table}.{column} has {rows} rows in a repeated hour, read as its later instant");
    }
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
