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

//! `moqui operator end-links`: end what was given out (sessions, links, codes, invitations and, where asked, keys) for every
//! account at once, or count it, after a restore, for a copy of a database or in an incident (docs/security/Credentials.md,
//! "Ending access"). The work is `endAccessByOperator` of the framework's `admin/Identity.js`, which the service
//! `revoke#AllAccess` shares. On a serving server it runs there ([`serving`]); with none it runs in this process on the
//! runtime's database ([`stopped`]): a start with no listener, no job, no search and nothing sent out, refused while anything
//! else uses that database.

use std::path::Path;
use std::sync::Arc;

use moqui_core::context::{framework_thread, BootOptions, ExecutionContextFactory, Executor};
use moqui_core::entity::datasource::DatasourceKind;
use moqui_core::entity::{DdlConf, EntityFacade};
use moqui_core::script;
use moqui_lib::error::Error;
use serde_json::{json, Value};

use crate::db::{embedded, entity_db, entity_facade};

/// The stack of the thread the scripts run on, as a service worker's.
const STACK: usize = if cfg!(debug_assertions) { 8 } else { 2 } * 1024 * 1024;

/// Runs the script with `endLinksAsk` in the context and leaves its answer there as `endLinksAnswer`.
const ACTIONS: &str = "<actions><script>endLinksAnswer = \
    ec.resource.script('component://framework/service/org/moqui/admin/Identity.js')\
    .execute('endAccessByOperator', endLinksAsk)</script></actions>";

/// What a request asks: the kinds, whether to only count, and why.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    kinds: Vec<String>,
    dry_run: bool,
    reason: String,
}

impl Ask {
    /// The `kinds`, `dry_run` and `reason` of a request.
    ///
    /// # Errors
    ///
    /// No kind or no reason given.
    pub(super) fn of(request: &Value) -> Result<Self, Error> {
        let kinds: Vec<String> = request["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if kinds.is_empty() {
            return Err(Error::new("name the kinds to end"));
        }
        let reason = request["reason"].as_str().unwrap_or_default().trim().to_string();
        if reason.is_empty() {
            return Err(Error::new("give the reason: --reason TEXT"));
        }
        Ok(Self {
            kinds,
            dry_run: request["dry_run"] == Value::Bool(true),
            reason,
        })
    }

    fn parameters(&self, uid: u32) -> moqui_lib::object::Value {
        moqui_lib::json::from_json(&json!({
            "kindList": self.kinds,
            "countOnly": self.dry_run,
            "reason": self.reason,
            "uid": uid.to_string(),
        }))
    }
}

/// On the server that serves, for the operator `uid`.
///
/// # Errors
///
/// The run could not start; a kind that failed is named in the answer.
pub(super) fn serving(factory: &Arc<ExecutionContextFactory>, ask: &Ask, uid: u32) -> Result<Value, Error> {
    let (factory, ask) = (Arc::clone(factory), ask.clone());
    on_script_thread(move || end(&factory, &ask, uid))
}

/// `body` on a thread with the stack scripts need: a command's own thread declares none.
fn on_script_thread<T: Send + 'static>(body: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
    script::spawn_script_thread("moqui-end-links".to_string(), STACK, body)
        .map_err(|err| Error::new("could not start the thread of the command").with_source(err))?
        .join()
        .unwrap_or_else(|_| Err(Error::new("the command failed, see the log")))
}

/// The run itself, in a context of its own with no user.
fn end(factory: &Arc<ExecutionContextFactory>, ask: &Ask, uid: u32) -> Result<Value, Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    script::set_context_name("endLinksAsk", ask.parameters(uid))?;
    script::run_actions(ACTIONS)?;
    let answer = script::context_value("endLinksAnswer")
        .ok_or_else(|| Error::new("ending the links gave no answer, see the log"))?;
    Ok(json!({"ok": true, "dryRun": ask.dry_run, "ended": moqui_lib::json::to_json(&answer)}))
}

/// With no server running, on the database of the runtime at `runtime`.
///
/// # Errors
///
/// The database is not there, is used by something else, or does not open; the seal is not open; or as [`serving`].
pub(super) fn stopped(runtime: &Path, framework: &Path, ask: &Ask, uid: u32) -> Result<Value, Error> {
    crate::logging::install();
    let (runtime, framework, ask) = (runtime.to_path_buf(), framework.to_path_buf(), ask.clone());
    // as a framework thread, leaving the context runs none of the calls that were queued
    on_script_thread(framework_thread(move || {
        on_stopped(&runtime, &framework, ask.dry_run, |factory, _| end(factory, &ask, uid))
    }))
}

/// `moqui operator keyring-reset PURPOSE|all --accept` with no server running, as [`stopped`]: the way on where the server
/// does not start, as the database's keys and stored secrets are of a seal that is lost.
///
/// # Errors
///
/// As [`stopped`], or the reset is refused.
pub(super) fn reset_stopped(runtime: &Path, framework: &Path, purpose: String) -> Result<Value, Error> {
    crate::logging::install();
    let (runtime, framework) = (runtime.to_path_buf(), framework.to_path_buf());
    on_script_thread(framework_thread(move || {
        on_stopped(&runtime, &framework, false, |_, facade| {
            let ring = moqui_core::seal::keyring::ring()
                .filter(|ring| ring.keeper.is_unsealed())
                .ok_or_else(|| Error::new("this runtime's seal is not open"))?;
            super::commands::reset(&ring.keeper, facade, &purpose).map_err(|err| Error::new(err.to_string()))
        })
    }))
}

/// `work` on the database of a stopped server; with `reads` it only counts.
fn on_stopped(
    runtime: &Path,
    framework: &Path,
    reads: bool,
    work: impl FnOnce(&Arc<ExecutionContextFactory>, &EntityFacade) -> Result<Value, Error>,
) -> Result<Value, Error> {
    crate::embedded_checksum::verify(runtime)?;
    // no thread for calls or jobs; the seal opens as for `moqui load`: by itself, or asked for at the terminal
    let factory = ExecutionContextFactory::boot_with_options(
        runtime,
        framework,
        BootOptions {
            executor: Executor::Inline,
            hold_schedules: true,
            ..BootOptions::default()
        },
    )?;
    crate::log_files_attached(&factory);
    let cluster = runtime.join("db/embedded");
    let conf = entity_db::transactional_conf(&factory)?;
    let _lock = match conf.kind {
        DatasourceKind::Embedded => Some(stopped_cluster(&cluster)?),
        _ => None,
    };
    let passwords = entity_db::embedded_passwords(&factory, &conf, &cluster)?;
    let pool = crate::load_pool(&conf.pool);
    let install = embedded::shared_install_dir(runtime, &cluster);
    let connections = pool.max + entity_facade::embedded_group_pool_max(&factory);
    let db = entity_db::open(conf, &cluster, passwords, &install, connections)?;
    let answer = on_database(&factory, &db, pool, reads, work);
    let left = factory.service_pools().pending();
    if left > 0 {
        tracing::info!("{left} calls that a server would have run after the change were not run: nothing is sent out");
    }
    drop(factory);
    drop(db);
    answer
}

fn on_database(
    factory: &Arc<ExecutionContextFactory>,
    db: &entity_db::EntityDb,
    pool: moqui_core::transaction::PoolConfig,
    reads: bool,
    work: impl FnOnce(&Arc<ExecutionContextFactory>, &EntityFacade) -> Result<Value, Error>,
) -> Result<Value, Error> {
    alone(db)?;
    let facade = entity_facade::open_entity_facade_for_db(factory, db, pool)?;
    entity_facade::attach(factory, facade.clone());
    let merged = moqui_lib::node::MNode::parse_shared("moqui-conf", &factory.conf_text()).ok();
    entity_facade::apply_datasource_conf(&facade, &db.conf, merged.as_ref());
    if reads {
        // counting makes no table either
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
    }
    // a server that lost its connection, or one of a cluster, still says that it lives; the embedded database had none when
    // this process started it
    if !db.is_embedded() {
        let live = moqui_core::cluster::live_member_count(factory, &facade)
            .map_err(|err| Error::new("could not read whether a server uses this database").with_source(err))?;
        if live > 0 {
            return Err(Error::new(format!(
                "{live} server(s) used this database within the last minutes: send the command to one of them \
                 (--socket), or stop them and wait three minutes"
            )));
        }
    }
    work(factory, &facade)
}

/// The embedded cluster of a stopped server, kept to this process while it works on it: a server started meanwhile, another
/// such command and `moqui import-snapshot` are refused. A cluster that is not there is not made, and one with a
/// `postmaster.pid` is not opened, also when its process seems gone: which processes live is not known for sure from
/// another container.
fn stopped_cluster(cluster: &Path) -> Result<embedded::OfflineLock, Error> {
    let data = cluster.join("data");
    if !data.join("PG_VERSION").is_file() {
        return Err(Error::new(format!(
            "there is no database in {}: run this in the directory of the runtime",
            data.display()
        )));
    }
    let lock = embedded::lock_offline(cluster)?;
    if data.join("postmaster.pid").try_exists().unwrap_or(true) {
        return Err(Error::new(format!(
            "the database in {} is in use: send the command to its server (--socket), or stop the server first. If none \
             runs (it ended without stopping its database), start and stop it once",
            data.display()
        )));
    }
    Ok(lock)
}

/// Refuse a database that another program is connected to as the same user, as a server is. Asked a few times, since the
/// server may still be closing a connection of this process.
fn alone(db: &entity_db::EntityDb) -> Result<(), Error> {
    let sql = if db.is_postgres() {
        "SELECT CAST(count(*) AS bigint) AS others FROM pg_stat_activity WHERE datname = current_database() AND \
         usename = current_user AND pid <> pg_backend_pid()"
    } else {
        "SELECT COUNT(*) AS others FROM information_schema.processlist WHERE db = DATABASE() AND \
         user = SUBSTRING_INDEX(CURRENT_USER(), '@', 1) AND id <> CONNECTION_ID()"
    };
    let mut others = 0;
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        let rows = db.driver.connect()?.query_once(sql, &[])?;
        others = rows
            .first()
            .and_then(|row| row.get("others"))
            .and_then(|count| moqui_lib::json::to_json(count).as_i64())
            .ok_or_else(|| Error::new("could not read whether anything else uses this database"))?;
        if others == 0 {
            return Ok(());
        }
    }
    Err(Error::new(format!(
        "{others} other connection(s) use this database as the same user: send the command to its server (--socket), or stop \
         every server and tool that uses it first"
    )))
}

#[cfg(test)]
#[path = "end_links_tests.rs"]
mod tests;
