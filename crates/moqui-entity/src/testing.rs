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

//! An in-memory SQL database for unit tests. It understands the statements the entity layer writes
//! for the framework entities: single-table inserts, updates, deletes, and selects (`DISTINCT` too) with `AND`,
//! `OR`, `IN`, `IS NULL`, `UPPER(...) LIKE UPPER(?)` (with `ESCAPE 'c'` too), ordering, and paging, view selects that join member tables on
//! equal columns, and the sequence refill.

pub mod json_fields;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::object::{compare_obj, Value};
use moqui_lib::sync::lock;

use crate::driver::{DbCancel, DbConnection, DbDriver, DbRow};
use crate::entity::{EntityFacade, EntityGroup};
use crate::transaction::{PoolConfig, TransactionManager};

/// Leaves the example component out of a boot of the repository runtime. It loads on a dev instance
/// (`runtime/components/dev/example`) and its `MoquiConf.xml` selects a tool factory that only a binary linking the
/// `example` crate has (the Dev `moqui` binary and the host integration tests); this crate's own tests cannot link it,
/// since `example` depends on this crate. Clears the property when dropped.
pub struct ExampleOff;

impl ExampleOff {
    pub fn new() -> Self {
        moqui_lib::env::set_property("example_disabled", "true");
        ExampleOff
    }
}

impl Default for ExampleOff {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ExampleOff {
    fn drop(&mut self) {
        moqui_lib::env::clear_property("example_disabled");
    }
}

type Row = BTreeMap<String, Value>;
type Tables = BTreeMap<String, Vec<Row>>;

/// Options for an in-memory facade.
#[derive(Default)]
pub struct Options {
    /// Entity ECAs run when true.
    pub entity_eca: bool,
    /// Data feeds run when true.
    pub data_feed: bool,
    /// Every statement is appended here when set.
    pub tape: Option<Arc<Mutex<Vec<String>>>>,
}

/// The rows a transaction wrote or read for update, held until it ends: another that wants one waits, then reads what was
/// committed. For a test of what threads do at the same moment.
struct RowLocks {
    keys: BTreeMap<String, String>,
    /// The connection that holds a row, by table and key.
    held: Mutex<BTreeMap<(String, String), u64>>,
    freed: std::sync::Condvar,
}

/// The longest a row is waited for: past it two transactions wait for each other.
const DEADLOCK: Duration = Duration::from_secs(10);

impl RowLocks {
    /// Hold `rows` of `table` for the connection `owner`, waiting for each.
    fn take(&self, owner: u64, table: &str, rows: &[Row]) -> Result<(), Error> {
        let Some(key) = self.keys.get(table) else {
            return Ok(());
        };
        let mut wanted: Vec<String> = rows
            .iter()
            .filter_map(|row| row.get(key))
            .map(moqui_lib::object::to_plain_string)
            .collect();
        wanted.sort();
        let until = std::time::Instant::now() + DEADLOCK;
        let mut held = lock(&self.held);
        for id in wanted {
            let at = (table.to_string(), id);
            while held.get(&at).is_some_and(|holder| *holder != owner) {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return Err(Error::new(format!("deadlock: {} {} was not let go", at.0, at.1)));
                }
                held = moqui_lib::sync::wait_timeout(&self.freed, held, left).0;
            }
            held.insert(at, owner);
        }
        Ok(())
    }

    fn free(&self, owner: u64) {
        lock(&self.held).retain(|_, holder| *holder != owner);
        self.freed.notify_all();
    }
}

static NEXT_CONNECTION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn open() -> EntityFacade {
    open_at(&framework_dir())
}

/// Seeds the framework's `StatusFlowTransition` rows, which the status check of an entity-auto update reads.
pub fn seed_status_flows(facade: &EntityFacade) {
    let entities = framework_dir().join("entity");
    for file in ["BasicEntities.xml", "ServiceEntities.xml"] {
        let text = std::fs::read_to_string(entities.join(file)).expect("read framework entities");
        for line in text
            .lines()
            .filter(|line| line.contains("<moqui.basic.StatusFlowTransition "))
        {
            let attribute = |name: &str| {
                let start = line.find(&format!(" {name}=\"")).expect("attribute") + name.len() + 3;
                line[start..].split('"').next().unwrap().to_string()
            };
            let mut row = facade.make_value("moqui.basic.StatusFlowTransition").expect("make");
            for name in ["statusFlowId", "statusId", "toStatusId"] {
                row.set(name, Value::string(attribute(name)));
            }
            // A transition can be listed twice across files; the first one wins.
            let _ = row.create(facade);
        }
    }
}

thread_local! {
    static CHECKED_DEFERRED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FAILING_TABLES: std::cell::RefCell<Vec<(String, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While it lives, every statement this thread sends to an in-memory database that names the table fails, as a
/// database error would: for a test of what the code does when a read fails.
pub struct FailTable(String);

impl FailTable {
    /// `table` is the table's name as the SQL writes it (`agent_tool_policy`), matched without regard to case.
    pub fn new(table: &str) -> Self {
        Self::after(0, table)
    }

    /// The first `statements` that name the table go through.
    pub fn after(statements: usize, table: &str) -> Self {
        let table = table.to_ascii_lowercase();
        FAILING_TABLES.with(|tables| tables.borrow_mut().push((table.clone(), statements)));
        FailTable(table)
    }
}

impl Drop for FailTable {
    fn drop(&mut self) {
        FAILING_TABLES.with(|tables| {
            let mut tables = tables.borrow_mut();
            if let Some(at) = tables.iter().position(|(table, _)| *table == self.0) {
                tables.remove(at);
            }
        });
    }
}

fn failing_table(sql: &str) -> Option<String> {
    FAILING_TABLES.with(|tables| {
        let mut tables = tables.borrow_mut();
        if tables.is_empty() {
            return None;
        }
        let sql = sql.to_ascii_lowercase();
        let (table, before) = tables.iter_mut().find(|(table, _)| sql.contains(table.as_str()))?;
        if *before > 0 {
            *before -= 1;
            return None;
        }
        Some(table.clone())
    })
}

/// The deferred statements this thread sent with a check that they changed a row (an update of the transaction cache's
/// commit batch), so far.
pub fn checked_deferred() -> u64 {
    CHECKED_DEFERRED.with(std::cell::Cell::get)
}

/// A facade whose statements are recorded on `tape`.
pub fn open_with_tape(tape: Arc<Mutex<Vec<String>>>) -> EntityFacade {
    open_with(
        &framework_dir(),
        Options {
            tape: Some(tape),
            ..Options::default()
        },
    )
}

/// The same database over the entity files under `framework_dir`.
pub fn open_at(framework_dir: &std::path::Path) -> EntityFacade {
    open_with(framework_dir, Options::default())
}

pub fn open_with(framework_dir: &std::path::Path, options: Options) -> EntityFacade {
    open_group(framework_dir, options, false, None, CONNECTIONS)
}

/// [`open`] with a group whose transactions read one snapshot ([`EntityGroup::with_snapshot_reads`]).
pub fn open_snapshot_reads() -> EntityFacade {
    open_group(&framework_dir(), Options::default(), true, None, CONNECTIONS)
}

/// [`open`] with the rows of `tables` locked as Postgres locks them at read committed, each table named with its key
/// column ([`RowLocks`]), and a pool of `connections`. Elsewhere nothing is locked, and a transaction reads what there was
/// when it began.
pub fn open_with_row_locks(tables: &[(&str, &str)], connections: u32) -> EntityFacade {
    let locks = RowLocks {
        keys: tables
            .iter()
            .map(|(table, key)| ((*table).to_string(), (*key).to_string()))
            .collect(),
        held: Mutex::default(),
        freed: std::sync::Condvar::new(),
    };
    let options = Options::default();
    open_group(&framework_dir(), options, false, Some(locks), connections)
}

/// The connections of a pool: room for two service workers each two force-new levels deep, three ordinary ones apiece.
const CONNECTIONS: u32 = 8;

fn open_group(
    framework_dir: &std::path::Path,
    options: Options,
    snapshot_reads: bool,
    locks: Option<RowLocks>,
    connections: u32,
) -> EntityFacade {
    let driver: Arc<dyn DbDriver> = Arc::new(MemDriver {
        store: Arc::new(Mutex::new(BTreeMap::new())),
        whole: Arc::default(),
        tape: options.tape,
        locks: locks.map(Arc::new),
    });
    let transactions = TransactionManager::new(
        driver,
        PoolConfig {
            min: 0,
            max: connections,
            reserve: 2,
            acquire_timeout: Duration::from_secs(5),
            ..Default::default()
        },
    )
    .expect("memory pool");
    let groups = vec![EntityGroup::new("transactional", "postgres", transactions).with_snapshot_reads(snapshot_reads)];
    // Only the immutable definitions of the checkout's default fixture are common to the tests. Each facade
    // gets its own model slot (a relink replaces just that one), transactions, rows, sequences and caches.
    let facade = if framework_dir == self::framework_dir() {
        use moqui_db::model::EntityModel;
        static MODEL: std::sync::OnceLock<Arc<EntityModel>> = std::sync::OnceLock::new();
        let conf = moqui_lib::node::MNode::parse_file(framework_dir.join("conf/MoquiDefaultConf.xml")).expect("conf");
        EntityFacade::open_with_loader(framework_dir, &[], "transactional", groups, &conf, |paths| {
            let model = MODEL.get_or_init(|| Arc::new(EntityModel::load_paths(&conf, paths).expect("framework model")));
            Ok(Arc::clone(model))
        })
    } else {
        EntityFacade::open(framework_dir, "transactional", groups)
    }
    .expect("entity facade");
    facade.set_disable_audit_log(true);
    facade.set_disable_entity_eca(!options.entity_eca);
    facade.set_disable_fk_create(true);
    facade.set_disable_data_feed(!options.data_feed);
    facade
}

/// [`open`] with `conf` in place of the framework's `MoquiDefaultConf.xml`.
pub fn open_with_conf(conf: &moqui_lib::node::MNode) -> EntityFacade {
    let driver: Arc<dyn DbDriver> = Arc::new(MemDriver {
        store: Arc::new(Mutex::new(BTreeMap::new())),
        whole: Arc::default(),
        tape: None,
        locks: None,
    });
    let transactions = TransactionManager::new(
        driver,
        PoolConfig {
            min: 0,
            max: 4,
            reserve: 1,
            acquire_timeout: Duration::from_secs(5),
            ..Default::default()
        },
    )
    .expect("memory pool");
    let facade = EntityFacade::open_components_with_conf(
        &framework_dir(),
        &[],
        "transactional",
        vec![EntityGroup::new("transactional", "postgres", transactions)],
        conf,
    )
    .expect("entity facade");
    facade.set_disable_audit_log(true);
    facade.set_disable_entity_eca(true);
    facade.set_disable_fk_create(true);
    facade.set_disable_data_feed(true);
    facade
}

/// The `transactional` group and the `logging` group, each on its own database and transaction manager.
pub fn open_two_groups() -> EntityFacade {
    open_groups("logging")
}

/// The `transactional` group and `second`, each on its own database and transaction manager.
pub fn open_groups(second: &str) -> EntityFacade {
    open_groups_with_components(second, &[])
}

/// [`open_groups`] with the entities of the component `entity` directories `dirs` after the framework's.
pub fn open_groups_with_components(second: &str, dirs: &[PathBuf]) -> EntityFacade {
    let [facade] = open_members(second, dirs);
    facade
}

/// The tables of one database in memory, and the lock of its whole.
type Database = (Arc<Mutex<Tables>>, Arc<Mutex<()>>);

/// So the facades of several members of a cluster, all on the same databases.
pub fn open_members<const COUNT: usize>(second: &str, dirs: &[PathBuf]) -> [EntityFacade; COUNT] {
    let databases: [Database; 2] = std::array::from_fn(|_| (Arc::new(Mutex::new(BTreeMap::new())), Arc::default()));
    std::array::from_fn(|_| open_member(second, dirs, &databases))
}

fn open_member(second: &str, dirs: &[PathBuf], databases: &[Database; 2]) -> EntityFacade {
    let manager = |(store, whole): &Database| {
        let driver: Arc<dyn DbDriver> = Arc::new(MemDriver {
            store: Arc::clone(store),
            whole: Arc::clone(whole),
            tape: None,
            locks: None,
        });
        TransactionManager::new(
            driver,
            PoolConfig {
                min: 0,
                max: 4,
                reserve: 1,
                acquire_timeout: Duration::from_secs(5),
                ..Default::default()
            },
        )
        .expect("memory pool")
    };
    let facade = EntityFacade::open_components(
        &framework_dir(),
        dirs,
        "transactional",
        vec![
            EntityGroup::new("transactional", "postgres", manager(&databases[0])),
            EntityGroup::new(second, "postgres", manager(&databases[1])),
        ],
    )
    .expect("entity facade");
    facade.set_disable_audit_log(true);
    facade.set_disable_entity_eca(true);
    facade.set_disable_fk_create(true);
    facade.set_disable_data_feed(true);
    facade
}

pub fn framework_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework")
}

/// A log subscriber that keeps each event's fields as one line, for a test that checks what was logged.
pub struct LogSubscriber(pub Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for LogSubscriber {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visit = FieldVisit(String::new());
        event.record(&mut visit);
        self.0.lock().expect("lines").push(visit.0);
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

struct FieldVisit(String);

impl tracing::field::Visit for FieldVisit {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = write!(self.0, "{}={:?} ", field.name(), value);
    }
}

struct MemDriver {
    store: Arc<Mutex<Tables>>,
    /// Held while an autocommit statement reads and puts back its table, and while a commit replays its writes: each
    /// applies whole, as on a database. One per store, so tests on stores of their own do not wait on each other.
    whole: Arc<Mutex<()>>,
    tape: Option<Arc<Mutex<Vec<String>>>>,
    locks: Option<Arc<RowLocks>>,
}

struct MemConn {
    id: u64,
    locks: Option<Arc<RowLocks>>,
    store: Arc<Mutex<Tables>>,
    whole: Arc<Mutex<()>>,
    tape: Option<Arc<Mutex<Vec<String>>>>,
    local: Option<Tables>,
    dirty: BTreeSet<String>,
    /// Writes of this transaction, in order. Commit replays them onto the rows committed so far.
    changes: Vec<Change>,
    /// The rows of the open stream not read yet. The select runs whole when the stream opens.
    stream: Option<std::collections::VecDeque<DbRow>>,
    /// Statements sent without waiting since the last wait, as a pipelining driver has; the next call that waits
    /// counts one round trip for them and itself, and reports the first failure among them.
    sent: bool,
    deferred_error: Option<Error>,
}

/// One write. `key` is the WHERE equality columns, when every comparison in the condition is an equality.
struct Change {
    table: String,
    old: Option<Row>,
    new: Option<Row>,
    key: Option<Vec<String>>,
}

struct NoCancel;

impl DbCancel for NoCancel {
    fn cancel(&self) -> Result<(), Error> {
        Ok(())
    }
}

impl DbDriver for MemDriver {
    fn connect(&self) -> Result<Box<dyn DbConnection>, Error> {
        Ok(Box::new(MemConn {
            id: NEXT_CONNECTION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            locks: self.locks.clone(),
            store: Arc::clone(&self.store),
            whole: Arc::clone(&self.whole),
            tape: self.tape.clone(),
            local: None,
            dirty: BTreeSet::new(),
            changes: Vec::new(),
            stream: None,
            sent: false,
            deferred_error: None,
        }))
    }
}

impl DbConnection for MemConn {
    /// Nothing to set: it is not held to it.
    fn set_transaction_read_only(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<u64, Error> {
        self.wait()?;
        Ok(self.apply(sql, params)?.0)
    }

    fn execute_deferred(&mut self, sql: &str, params: Vec<Value>, zero_rows: Option<String>) -> Result<(), Error> {
        if zero_rows.is_some() {
            CHECKED_DEFERRED.with(|count| count.set(count.get() + 1));
        }
        if self.local.is_none() {
            return self.execute(sql, &params).and_then(|count| match zero_rows {
                Some(message) if count == 0 => Err(Error::new(message)),
                _ => Ok(()),
            });
        }
        self.sent = true;
        match self.apply(sql, &params) {
            Ok((0, _)) if zero_rows.is_some() => {
                self.deferred_error
                    .get_or_insert_with(|| Error::new(zero_rows.unwrap_or_default()));
            }
            Ok(_) => {}
            Err(err) => {
                self.deferred_error.get_or_insert(err);
            }
        }
        Ok(())
    }

    fn execute_deferred_row(&mut self, sql: &str, params: Vec<Value>, _key: u64) -> Result<(), Error> {
        self.execute_deferred(sql, params, None)
    }

    fn finish_deferred(&mut self) -> Result<(), Error> {
        if self.sent {
            self.wait()?;
        }
        Ok(())
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.wait()?;
        Ok(self.apply(sql, params)?.1)
    }

    fn query_once(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.query(sql, params)
    }

    fn open_stream(&mut self, sql: &str, params: &[Value]) -> Result<(), Error> {
        // one stream on a connection, as Postgres and SQLite have
        if self.stream.is_some() {
            return Err(Error::new("a stream is already open"));
        }
        let rows = self.apply(sql, params)?.1;
        self.stream = Some(rows.into());
        Ok(())
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        Ok(self.stream.as_mut().and_then(std::collections::VecDeque::pop_front))
    }

    fn close_stream(&mut self) -> Result<(), Error> {
        self.stream = None;
        Ok(())
    }

    fn stream_open(&self) -> bool {
        self.stream.is_some()
    }

    fn begin(&mut self) -> Result<(), Error> {
        if self.local.is_none() {
            let committed = lock(&self.store).clone();
            self.local = Some(committed);
            self.dirty.clear();
            self.changes.clear();
        }
        Ok(())
    }

    fn commit(&mut self) -> Result<(), Error> {
        if let Err(err) = self.wait() {
            self.local = None;
            self.dirty.clear();
            self.changes.clear();
            self.unlock();
            return Err(err);
        }
        let Some(local) = self.local.take() else {
            return Ok(());
        };
        let dirty = std::mem::take(&mut self.dirty);
        let changes = std::mem::take(&mut self.changes);
        let _whole = lock(&self.whole);
        let mut committed = lock(&self.store);
        for table in dirty {
            let current = committed.get(&table).cloned().unwrap_or_default();
            // A sequence is one row per name. Two refills of the same name keep the higher number.
            let merged = if table == "sequence_value_item" {
                let after = local.get(&table).cloned().unwrap_or_default();
                merge_sequence_rows(&after, current)
            } else {
                let mine: Vec<&Change> = changes.iter().filter(|change| change.table == table).collect();
                apply_changes(current, &mine)
            };
            committed.insert(table, merged);
        }
        drop(committed);
        self.unlock();
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), Error> {
        self.sent = false;
        self.deferred_error = None;
        self.local = None;
        self.dirty.clear();
        self.changes.clear();
        self.unlock();
        Ok(())
    }

    // savepoints are recorded on the tape, and otherwise kept by no one: a rolled-back statement here changed nothing
    fn savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.tape_note(&format!("SAVEPOINT {name}"));
        Ok(())
    }

    fn rollback_to_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.tape_note(&format!("ROLLBACK TO SAVEPOINT {name}"));
        Ok(())
    }

    fn release_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.tape_note(&format!("RELEASE SAVEPOINT {name}"));
        Ok(())
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        Box::new(NoCancel)
    }
}

impl Drop for MemConn {
    fn drop(&mut self) {
        self.unlock();
    }
}

impl MemConn {
    fn unlock(&self) {
        if let Some(locks) = &self.locks {
            locks.free(self.id);
        }
    }

    /// Hold the rows `stmt` writes or reads for update, where rows are locked ([`RowLocks`]).
    fn lock_rows(&self, stmt: &Stmt, params: &[Value], for_update: bool) -> Result<(), Error> {
        let Some(locks) = &self.locks else {
            return Ok(());
        };
        let (table, pred, start) = match stmt {
            Stmt::Update { table, columns, pred } => (table, pred, columns.len()),
            Stmt::Delete { table, pred } => (table, pred, 0),
            Stmt::Select(query) if for_update => (&query.table, &query.pred, 0),
            _ => return Ok(()),
        };
        let mut rows = Vec::new();
        for row in self.read_table(table) {
            if keep(pred, &row, params, start)? {
                rows.push(row);
            }
        }
        locks.take(self.id, table, &rows)
    }

    fn tape_note(&self, sql: &str) {
        if let Some(tape) = &self.tape {
            lock(tape).push(sql.to_string());
        }
    }

    /// One waited round trip: the statements sent before it are answered too, and the first of them that failed is
    /// reported.
    fn wait(&mut self) -> Result<(), Error> {
        self.sent = false;
        crate::driver::note_round_trip();
        match self.deferred_error.take() {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn apply(&mut self, sql: &str, params: &[Value]) -> Result<(u64, Vec<DbRow>), Error> {
        let sql = sql.trim();
        // The pool checks out a connection with `SELECT 1`.
        if let Some(tape) = &self.tape {
            if !sql.eq_ignore_ascii_case("SELECT 1") {
                lock(tape).push(sql.to_string());
            }
        }
        if let Some(table) = failing_table(sql) {
            return Err(Error::new(format!("table {table} is failing for this test")));
        }
        if sql.eq_ignore_ascii_case("SELECT 1") {
            return Ok((
                1,
                vec![DbRow {
                    columns: vec![("1".into(), Value::I64(1))],
                    origins: None,
                }],
            ));
        }
        // it has no foreign keys: its catalog says so
        if sql == moqui_db::sql::catalog::POSTGRES_FOREIGN_KEYS {
            return Ok((0, Vec::new()));
        }
        // a sim's own schema: a test that only asks whether a sim is entered needs none of its tables
        if sql.starts_with("CREATE SCHEMA sim_") || sql.starts_with("DROP SCHEMA IF EXISTS sim_") {
            return Ok((0, Vec::new()));
        }
        // the refill of a bank; any other upsert of the table stores the row it is given
        if sql.contains("GREATEST") && sql.contains("sequence_value_item") {
            return self.sequence(params);
        }
        if sql.contains("xmin") && sql.contains("txid_current") {
            return self.xmin_rows(sql);
        }
        let mut stmt = parse(sql).map_err(|err| Error::new(format!("{err} sql={sql}")))?;
        self.read_related(&mut stmt, params)?;
        // an autocommit statement reads its table and puts it back: one at a time, as a database applies each
        // statement whole, so two conditional updates of one row (a claim) never both apply
        let whole = Arc::clone(&self.whole);
        let autocommit = self.local.is_none();
        let for_update = [" FOR UPDATE", " FOR NO KEY UPDATE"]
            .iter()
            .any(|lock| sql.contains(lock))
            && !sql.contains(" SKIP LOCKED");
        self.lock_rows(&stmt, params, for_update)?;
        let done = {
            let _whole = autocommit.then(|| lock(&whole));
            self.exec(stmt, params)
        };
        if autocommit {
            self.unlock();
        }
        done
    }

    /// The feed's "rows written by this transaction" query. Every row counts as written.
    fn xmin_rows(&self, sql: &str) -> Result<(u64, Vec<DbRow>), Error> {
        let Some(from_at) = sql.find(" FROM ") else {
            return Err(Error::new("xmin query has no table"));
        };
        let columns: Vec<_> = sql["SELECT ".len()..from_at]
            .split(", ")
            .map(|item| {
                let (column, alias) = item.split_once(" AS ").unwrap_or((item, item));
                (
                    column.trim_matches('"').to_string(),
                    alias.trim_matches('"').to_string(),
                )
            })
            .collect();
        let tail = sql[from_at + 6..].trim_start();
        let table = tail
            .strip_prefix('"')
            .and_then(|text| text.split('"').next())
            .unwrap_or("")
            .to_string();
        if table.is_empty() || columns.is_empty() {
            return Err(Error::new("xmin query is missing columns"));
        }
        let rows = self.read_table(&table);
        let projected: Vec<DbRow> = rows
            .iter()
            .map(|row| DbRow {
                columns: columns
                    .iter()
                    .map(|(column, alias)| (alias.as_str().into(), row.get(column).cloned().unwrap_or(Value::Null)))
                    .collect(),
                origins: None,
            })
            .collect();
        let count = u64::try_from(projected.len()).unwrap_or(u64::MAX);
        Ok((count, projected))
    }

    fn sequence(&mut self, params: &[Value]) -> Result<(u64, Vec<DbRow>), Error> {
        if params.len() < 4 {
            return Err(Error::new("sequence refill is missing parameters"));
        }
        let name = params[0].clone();
        let first_end = as_i64(&params[1])?;
        // With a lastUpdatedStamp column the stamp is the third insert value.
        let rest = &params[params.len() - 2..];
        let increment = as_i64(&rest[0])?;
        let hint_end = as_i64(&rest[1])?;
        let mut rows = self.read_table("sequence_value_item");
        let end = if let Some(row) = rows.iter_mut().find(|row| row.get("seq_name") == Some(&name)) {
            let old = row.get("seq_num").and_then(|value| as_i64(value).ok()).unwrap_or(0);
            let new_end = old.saturating_add(increment).max(hint_end);
            row.insert("seq_num".to_string(), Value::I64(new_end));
            new_end
        } else {
            let mut row = BTreeMap::new();
            row.insert("seq_name".to_string(), name);
            row.insert("seq_num".to_string(), Value::I64(first_end));
            rows.push(row);
            first_end
        };
        self.put_table("sequence_value_item", rows);
        Ok((
            1,
            vec![DbRow {
                columns: vec![("seq_num".into(), Value::I64(end))],
                origins: None,
            }],
        ))
    }

    fn exec(&mut self, stmt: Stmt, params: &[Value]) -> Result<(u64, Vec<DbRow>), Error> {
        match stmt {
            Stmt::Insert {
                table,
                columns,
                conflict: None,
                rows,
            } if rows > 1 => {
                let width = columns.len();
                if params.len() < width * rows {
                    return Err(Error::new("insert is missing a parameter"));
                }
                let added: Vec<BTreeMap<String, Value>> = params
                    .chunks(width)
                    .take(rows)
                    .map(|values| columns.iter().cloned().zip(values.iter().cloned()).collect())
                    .collect();
                self.insert_rows(table, added);
                Ok((u64::try_from(rows).unwrap_or(u64::MAX), Vec::new()))
            }
            Stmt::Insert {
                table,
                columns,
                conflict,
                ..
            } => {
                let mut row = BTreeMap::new();
                for (index, column) in columns.iter().enumerate() {
                    let value = params
                        .get(index)
                        .cloned()
                        .ok_or_else(|| Error::new("insert is missing a parameter"))?;
                    row.insert(column.clone(), value);
                }
                if let Some((keys, updates)) = conflict {
                    let mut rows = self.read_table(&table);
                    let same = rows
                        .iter()
                        .position(|other| keys.iter().all(|key| other.get(key) == row.get(key)));
                    if let Some(at) = same {
                        if updates.is_empty() {
                            return Ok((0, Vec::new()));
                        }
                        let old = rows[at].clone();
                        for column in &updates {
                            if let Some(value) = row.get(column) {
                                rows[at].insert(column.clone(), value.clone());
                            }
                        }
                        let new = rows[at].clone();
                        self.put_table(&table, rows);
                        self.record(Change {
                            table,
                            old: Some(old),
                            new: Some(new),
                            key: Some(keys),
                        });
                        return Ok((1, Vec::new()));
                    }
                }
                self.insert_rows(table, [row]);
                Ok((1, Vec::new()))
            }
            Stmt::Update { table, columns, pred } => {
                let values = columns
                    .iter()
                    .enumerate()
                    .map(|(index, _)| {
                        params
                            .get(index)
                            .cloned()
                            .ok_or_else(|| Error::new("update is missing a parameter"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let start = columns.len();
                let key = equality_key(&pred);
                let mut rows = self.read_table(&table);
                let mut count = 0_u64;
                let mut edits = Vec::new();
                for row in &mut rows {
                    if keep(&pred, row, params, start)? {
                        let old = row.clone();
                        for (column, value) in columns.iter().zip(&values) {
                            row.insert(column.clone(), value.clone());
                        }
                        edits.push((old, row.clone()));
                        count += 1;
                    }
                }
                self.put_table(&table, rows);
                for (old, new) in edits {
                    self.record(Change {
                        table: table.clone(),
                        old: Some(old),
                        new: Some(new),
                        key: key.clone(),
                    });
                }
                Ok((count, Vec::new()))
            }
            Stmt::Delete { table, pred } => {
                let key = equality_key(&pred);
                let rows = self.read_table(&table);
                let mut kept = Vec::new();
                let mut removed = Vec::new();
                for row in rows {
                    if keep(&pred, &row, params, 0)? {
                        removed.push(row);
                    } else {
                        kept.push(row);
                    }
                }
                self.put_table(&table, kept);
                let count = u64::try_from(removed.len()).unwrap_or(u64::MAX);
                for old in removed {
                    self.record(Change {
                        table: table.clone(),
                        old: Some(old),
                        new: None,
                        key: key.clone(),
                    });
                }
                Ok((count, Vec::new()))
            }
            Stmt::Select(query) => self.exec_select(&query, params),
        }
    }

    /// Read the rows each `EXISTS` of the statement looks in, with the statement's parameters in their order.
    fn read_related(&self, stmt: &mut Stmt, params: &[Value]) -> Result<(), Error> {
        let (table, pred, mut idx) = match stmt {
            Stmt::Insert { .. } => return Ok(()),
            Stmt::Update { table, columns, pred } => (&*table, pred, columns.len()),
            Stmt::Delete { table, pred } => (&*table, pred, 0),
            Stmt::Select(query) => {
                let query = &mut **query;
                let mut idx = shadow_slots(query.shadow.as_ref());
                for join in &mut query.joins {
                    idx += shadow_slots(join.shadow.as_ref());
                    if let Some(held) = &mut join.held {
                        self.read_exists(held, &query.table, params, &mut idx)?;
                    }
                }
                (&query.table, &mut query.pred, idx)
            }
        };
        match pred {
            Some(pred) => self.read_exists(pred, table, params, &mut idx),
            None => Ok(()),
        }
    }

    fn read_exists(&self, pred: &mut Pred, owner: &str, params: &[Value], idx: &mut usize) -> Result<(), Error> {
        match pred {
            Pred::And(parts) | Pred::Or(parts) => parts
                .iter_mut()
                .try_for_each(|part| self.read_exists(part, owner, params, idx)),
            Pred::Not(inner) => self.read_exists(inner, owner, params, idx),
            Pred::Exists(related) => {
                related.rows = self.read_source(&related.table, related.shadow.as_ref(), params, idx)?;
                related.owner = owner.to_string();
                self.read_exists(&mut related.pred, &related.alias, params, idx)
            }
            other => {
                *idx += count_slots(other);
                Ok(())
            }
        }
    }

    /// The rows of the select's table, and of each join, with every column also under `"ALIAS.column"`.
    /// The rows of a member source, its shadow applied with the parameters from `idx` on.
    fn read_source(
        &self,
        table: &str,
        shadow: Option<&ShadowSpec>,
        params: &[Value],
        idx: &mut usize,
    ) -> Result<Vec<Row>, Error> {
        let Some(shadow) = shadow else {
            return Ok(self.read_table(table));
        };
        let mut rows = Vec::new();
        for row in self.read_table(table) {
            if keep(&shadow.hidden, &row, params, *idx)? {
                rows.push(row);
            }
        }
        *idx += pred_slots(&shadow.hidden);
        for _ in 0..shadow.rows {
            let mut row = Row::new();
            for column in &shadow.columns {
                row.insert(column.clone(), take_param(params, idx)?.clone());
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// The joined rows of the query's sources, and the parameters their shadows took.
    fn select_rows(&self, query: &SelectQuery, params: &[Value]) -> Result<(Vec<Row>, usize), Error> {
        let qualified = |row: &Row, alias: &str, into: &mut Row| {
            for (column, value) in row {
                into.insert(format!("{alias}.{column}"), value.clone());
            }
        };
        let mut idx = 0;
        let mut rows: Vec<Row> = self
            .read_source(&query.table, query.shadow.as_ref(), params, &mut idx)?
            .into_iter()
            .map(|row| {
                let mut out = row.clone();
                qualified(&row, query.alias.as_deref().unwrap_or(&query.table), &mut out);
                out
            })
            .collect();
        for join in &query.joins {
            let right = self.read_source(&join.table, join.shadow.as_ref(), params, &mut idx)?;
            let prefix = format!("{}.", join.alias);
            let mut next = Vec::new();
            for left in rows {
                let mut found = false;
                for candidate in &right {
                    // Probe only the join keys. Qualifying every column for every pair allocated
                    // a quarter million temporary rows for one join of two 500-row fixtures.
                    let read = |name: &str| {
                        left.get(name)
                            .or_else(|| name.strip_prefix(&prefix).and_then(|column| candidate.get(column)))
                            .filter(|v| !v.is_null())
                    };
                    let matches = join
                        .on
                        .iter()
                        .all(|(one, two)| matches!((read(one), read(two)), (Some(a), Some(b)) if a == b));
                    if matches {
                        let mut merged = left.clone();
                        qualified(candidate, &join.alias, &mut merged);
                        if keep(&join.held, &merged, params, idx)? {
                            next.push(merged);
                            found = true;
                        }
                    }
                }
                if !found && join.outer {
                    next.push(left);
                }
            }
            rows = next;
            idx += pred_slots(&join.held);
        }
        Ok((rows, idx))
    }

    fn exec_select(&mut self, query: &SelectQuery, params: &[Value]) -> Result<(u64, Vec<DbRow>), Error> {
        let mut matched = Vec::new();
        let (rows, start) = self.select_rows(query, params)?;
        for row in rows {
            if keep(&query.pred, &row, params, start)? {
                matched.push(row);
            }
        }
        if query.count {
            let n = i64::try_from(matched.len()).unwrap_or(i64::MAX);
            return Ok((
                1,
                vec![DbRow {
                    columns: vec![("count".into(), Value::I64(n))],
                    origins: None,
                }],
            ));
        }
        if !query.group.is_empty() || query.columns.iter().any(|column| aggregate(column).is_some()) {
            matched = group_rows(matched, &query.group, &query.columns);
        }
        matched.sort_by(|left, right| sort_rows(left, right, &query.order));
        if query.distinct {
            let mut seen = Vec::new();
            matched.retain(|row| {
                let selected = project(row, &query.columns).columns;
                let first = !seen.contains(&selected);
                if first {
                    seen.push(selected);
                }
                first
            });
        }
        let mut idx = start + pred_slots(&query.pred);
        // The statement reads LIMIT then OFFSET, and the parameters follow that order.
        let take_n = if query.limit {
            Some(as_i64(take_param(params, &mut idx)?)?)
        } else {
            None
        };
        let skip = if query.offset {
            as_i64(take_param(params, &mut idx)?)?
        } else {
            0
        };
        let start = usize::try_from(skip.max(0)).unwrap_or(0);
        let window: Vec<Row> = match take_n {
            Some(limit) => {
                let len = usize::try_from(limit.max(0)).unwrap_or(0);
                matched.into_iter().skip(start).take(len).collect()
            }
            None => matched.into_iter().skip(start).collect(),
        };
        let projected: Vec<DbRow> = window
            .iter()
            .map(|row| {
                let mut out = project(row, &query.columns);
                for (column, name) in out.columns.iter_mut().zip(&query.names) {
                    column.0 = name.as_str().into();
                }
                out
            })
            .collect();
        let n = u64::try_from(projected.len()).unwrap_or(u64::MAX);
        Ok((n, projected))
    }

    /// A plain insert needs no copy of the rows already there. Copying the whole table at each
    /// insert made seeding a fixture quadratic even within one transaction.
    fn insert_rows(&mut self, table: String, rows: impl IntoIterator<Item = Row>) {
        let Some(local) = &mut self.local else {
            lock(&self.store).entry(table).or_default().extend(rows);
            return;
        };
        self.dirty.insert(table.clone());
        let stored = local.entry(table.clone()).or_default();
        for row in rows {
            stored.push(row.clone());
            self.changes.push(Change {
                table: table.clone(),
                old: None,
                new: Some(row),
                key: None,
            });
        }
    }

    fn read_table(&self, table: &str) -> Vec<Row> {
        // where rows are locked, each statement reads what is committed now, and what this transaction wrote
        if self.local.is_some() && self.locks.is_some() && table != "sequence_value_item" {
            let mine: Vec<&Change> = self.changes.iter().filter(|change| change.table == table).collect();
            let committed = lock(&self.store).get(table).cloned().unwrap_or_default();
            return apply_changes(committed, &mine);
        }
        if let Some(local) = &self.local {
            return local.get(table).cloned().unwrap_or_default();
        }
        lock(&self.store).get(table).cloned().unwrap_or_default()
    }

    fn put_table(&mut self, table: &str, rows: Vec<Row>) {
        if self.local.is_none() {
            lock(&self.store).insert(table.to_string(), rows);
            return;
        }
        if let Some(local) = self.local.as_mut() {
            local.insert(table.to_string(), rows);
        }
        self.dirty.insert(table.to_string());
    }

    /// An autocommit write already replaced the table. A transaction replays the change at commit.
    fn record(&mut self, change: Change) {
        if self.local.is_some() {
            self.changes.push(change);
        }
    }
}

/// Replay this transaction's writes onto the rows committed so far.
///
/// Replacing the whole table dropped another transaction's rows: both had copied the table, and the
/// later commit put the earlier copy back. A write finds its row by the equality columns of its WHERE,
/// so an update of one row keeps a concurrent update of another, and a delete removes the row even when
/// someone else has changed its other columns.
fn apply_changes(mut current: Vec<Row>, changes: &[&Change]) -> Vec<Row> {
    for change in changes {
        match (&change.old, &change.new) {
            (None, Some(new)) => current.push(new.clone()),
            (Some(old), None) => remove_keyed(&mut current, old, change.key.as_deref()),
            (Some(old), Some(new)) => update_keyed(&mut current, old, new, change.key.as_deref()),
            (None, None) => {}
        }
    }
    current
}

/// The one committed row whose equality columns match `old`, or none when that is not unique.
fn key_index(current: &[Row], old: &Row, key: Option<&[String]>) -> Option<usize> {
    let key = key?;
    let mut found = None;
    for (index, row) in current.iter().enumerate() {
        if key.iter().all(|column| row.get(column) == old.get(column)) {
            if found.is_some() {
                return None;
            }
            found = Some(index);
        }
    }
    found
}

fn remove_keyed(current: &mut Vec<Row>, old: &Row, key: Option<&[String]>) {
    let index = key_index(current, old, key).or_else(|| current.iter().position(|row| row == old));
    if let Some(index) = index {
        current.remove(index);
    }
}

fn update_keyed(current: &mut [Row], old: &Row, new: &Row, key: Option<&[String]>) {
    let index = key_index(current, old, key).or_else(|| current.iter().position(|row| row == old));
    let Some(index) = index else {
        return;
    };
    let row = &mut current[index];
    for (column, value) in new {
        if old.get(column) != Some(value) {
            row.insert(column.clone(), value.clone());
        }
    }
}

/// Sequence rows are one per `seq_name`. A concurrent refill keeps the higher `seq_num`.
fn merge_sequence_rows(after: &[Row], mut current: Vec<Row>) -> Vec<Row> {
    for row in after {
        let Some(name) = row.get("seq_name") else {
            continue;
        };
        if let Some(existing) = current.iter_mut().find(|item| item.get("seq_name") == Some(name)) {
            let ours = row.get("seq_num").and_then(|value| as_i64(value).ok()).unwrap_or(0);
            let theirs = existing
                .get("seq_num")
                .and_then(|value| as_i64(value).ok())
                .unwrap_or(0);
            if ours >= theirs {
                *existing = row.clone();
            }
        } else {
            current.push(row.clone());
        }
    }
    current
}

/// The columns of a condition that is only `column = ?` joined by AND, or a statement of several rows by their keys
/// (a bulk delete's chunk, plans/archive/High-Level-Review.md HL-033): `column IN (?, ...)`, or an OR of such ANDs on the same
/// columns. Anything else has no key.
fn equality_key(pred: &Option<Pred>) -> Option<Vec<String>> {
    let pred = pred.as_ref()?;
    let mut fields = Vec::new();
    let keyed = match pred {
        Pred::In {
            field, negated: false, ..
        } => {
            fields.push(field.clone());
            true
        }
        Pred::Or(parts) => {
            let mut each = parts.iter().map(|part| {
                let mut part_fields = Vec::new();
                equality_fields(part, &mut part_fields).then_some(part_fields)
            });
            match each.next().flatten() {
                Some(first) => {
                    fields = first;
                    each.all(|part| part.as_ref() == Some(&fields))
                }
                None => false,
            }
        }
        _ => equality_fields(pred, &mut fields),
    };
    (keyed && !fields.is_empty()).then_some(fields)
}

fn equality_fields(pred: &Pred, fields: &mut Vec<String>) -> bool {
    match pred {
        Pred::Cmp {
            field,
            op: Op::Eq,
            upper: false,
        } => {
            fields.push(field.clone());
            true
        }
        Pred::And(parts) => parts.iter().all(|part| equality_fields(part, fields)),
        _ => false,
    }
}

fn keep(pred: &Option<Pred>, row: &Row, params: &[Value], start: usize) -> Result<bool, Error> {
    let Some(pred) = pred else {
        return Ok(true);
    };
    let mut idx = start;
    eval_pred(pred, row, params, &mut idx)
}

fn pred_slots(pred: &Option<Pred>) -> usize {
    pred.as_ref().map(count_slots).unwrap_or(0)
}

fn shadow_slots(shadow: Option<&ShadowSpec>) -> usize {
    shadow.map_or(0, |shadow| {
        pred_slots(&shadow.hidden) + shadow.rows * shadow.columns.len()
    })
}

fn count_slots(pred: &Pred) -> usize {
    match pred {
        Pred::Cmp { .. } => 1,
        Pred::In { slots, .. } => *slots,
        Pred::IsNull { .. } | Pred::Fields { .. } => 0,
        Pred::And(parts) | Pred::Or(parts) => parts.iter().map(count_slots).sum(),
        Pred::Not(inner) => count_slots(inner),
        Pred::Exists(related) => shadow_slots(related.shadow.as_ref()) + count_slots(&related.pred),
    }
}

fn eval_pred(pred: &Pred, row: &Row, params: &[Value], idx: &mut usize) -> Result<bool, Error> {
    Ok(told(pred, row, params, idx)? == Some(true))
}

/// A predicate as SQL tells it: `None` where a comparison with a null is neither true nor false, which a `NOT` leaves so.
fn told(pred: &Pred, row: &Row, params: &[Value], idx: &mut usize) -> Result<Option<bool>, Error> {
    let known = |matched: bool, nulls: bool| (matched || !nulls).then_some(matched);
    match pred {
        Pred::Cmp { field, op, upper } => {
            let param = take_param(params, idx)?;
            let left = row.get(field).cloned().unwrap_or(Value::Null);
            if *upper {
                let fold = |value: &Value| match value {
                    Value::String(text) => Value::String(text.to_uppercase()),
                    other => other.clone(),
                };
                return Ok(known(
                    compare(&fold(&left), *op, &fold(param)),
                    left.is_null() || param.is_null(),
                ));
            }
            Ok(known(compare(&left, *op, param), left.is_null() || param.is_null()))
        }
        Pred::In { field, slots, negated } => {
            let left = row.get(field).cloned().unwrap_or(Value::Null);
            let (mut found, mut nulls) = (false, left.is_null());
            for _ in 0..*slots {
                let param = take_param(params, idx)?;
                nulls |= param.is_null();
                found |= !left.is_null() && !param.is_null() && compare(&left, Op::Eq, param);
            }
            Ok(known(found, nulls).map(|found| found != *negated))
        }
        Pred::IsNull { field, negated } => {
            let is_null = row.get(field).is_none_or(Value::is_null);
            Ok(Some(is_null != *negated))
        }
        Pred::Fields { field, op, other } => {
            let left = row.get(field).cloned().unwrap_or(Value::Null);
            let right = row.get(other).cloned().unwrap_or(Value::Null);
            let nulls = left.is_null() || right.is_null();
            Ok((!nulls).then(|| compare(&left, *op, &right)))
        }
        Pred::And(parts) => {
            let mut all = Some(true);
            for part in parts {
                match told(part, row, params, idx)? {
                    Some(false) => all = Some(false),
                    None => all = all.filter(|all| !all),
                    Some(true) => {}
                }
            }
            Ok(all)
        }
        Pred::Or(parts) => {
            let mut any = Some(false);
            for part in parts {
                match told(part, row, params, idx)? {
                    Some(true) => any = Some(true),
                    None => any = any.filter(|any| *any),
                    Some(false) => {}
                }
            }
            Ok(any)
        }
        Pred::Not(inner) => Ok(told(inner, row, params, idx)?.map(|matched| !matched)),
        Pred::Exists(related) => {
            *idx += shadow_slots(related.shadow.as_ref());
            let named = row.iter().map(|(column, value)| {
                let name = if column.contains('.') {
                    column.clone()
                } else {
                    format!("{}.{column}", related.owner)
                };
                (name, value.clone())
            });
            let mut both: Row = named.collect();
            let mut any = false;
            let own = format!("{}.", related.alias);
            for candidate in &related.rows {
                // a row has no name of a column it has no value of: that of the one before is not its
                both.retain(|name, _| !name.starts_with(&own));
                for (column, value) in candidate {
                    both.insert(format!("{}.{column}", related.alias), value.clone());
                }
                any = any || eval_pred(&related.pred, &both, params, &mut idx.clone())?;
            }
            *idx += count_slots(&related.pred);
            Ok(Some(any))
        }
    }
}

/// Two numbers of different kinds as one kind, as SQL compares numbers by value: a script's integer is an `I32` and a
/// `number-integer` column holds an `I64`.
fn same_kind_numbers(left: &Value, right: &Value) -> Option<(Value, Value)> {
    let integer = |value: &Value| match value {
        Value::I32(number) => Some(i64::from(*number)),
        Value::I64(number) => Some(*number),
        _ => None,
    };
    #[allow(clippy::cast_precision_loss)]
    let float = |value: &Value| match value {
        Value::F64(number) => Some(*number),
        other => integer(other).map(|number| number as f64),
    };
    if std::mem::discriminant(left) == std::mem::discriminant(right) {
        return None;
    }
    if let (Some(a), Some(b)) = (integer(left), integer(right)) {
        return Some((Value::I64(a), Value::I64(b)));
    }
    match (float(left), float(right)) {
        (Some(a), Some(b)) => Some((Value::F64(a), Value::F64(b))),
        _ => None,
    }
}

fn compare(left: &Value, op: Op, right: &Value) -> bool {
    // As SQL: an order comparison with a null is not true.
    if matches!(op, Op::Lt | Op::Gt | Op::Le | Op::Ge) && (left.is_null() || right.is_null()) {
        return false;
    }
    if let Some((left, right)) = same_kind_numbers(left, right) {
        return compare(&left, op, &right);
    }
    let ordering = cmp_values(left, right);
    // Numbers of two types (an `I32` condition value against an `I64` column, a decimal against an integer) are
    // compared by value, as the database compares them.
    let equal = match (numeric(left), numeric(right)) {
        (Some(a), Some(b)) => a == b,
        _ => left == right,
    };
    match op {
        Op::Eq => equal,
        Op::Ne => !equal,
        Op::Lt => ordering == std::cmp::Ordering::Less,
        Op::Gt => ordering == std::cmp::Ordering::Greater,
        Op::Le => ordering != std::cmp::Ordering::Greater,
        Op::Ge => ordering != std::cmp::Ordering::Less,
        Op::Like(escape) => like_matches(left, right, escape),
        Op::NotLike(escape) => !left.is_null() && !like_matches(left, right, escape),
    }
}

/// SQL `LIKE` with `%` and `_`, on text; the escape character, when there is one, makes the character after it literal.
fn like_matches(left: &Value, pattern: &Value, escape: Option<char>) -> bool {
    let (Some(text), Some(pattern)) = (left.as_str(), pattern.as_str()) else {
        return false;
    };
    fn walk(text: &[char], pattern: &[char], escape: Option<char>) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some((symbol, rest)) if Some(*symbol) == escape => match rest.split_first() {
                Some((literal, after)) => text
                    .split_first()
                    .is_some_and(|(first, tail)| first == literal && walk(tail, after, escape)),
                None => false,
            },
            Some(('%', rest)) => (0..=text.len()).any(|skip| walk(&text[skip..], rest, escape)),
            Some((symbol, rest)) => text
                .split_first()
                .is_some_and(|(first, tail)| (*symbol == '_' || symbol == first) && walk(tail, rest, escape)),
        }
    }
    walk(
        &text.chars().collect::<Vec<_>>(),
        &pattern.chars().collect::<Vec<_>>(),
        escape,
    )
}

fn cmp_values(left: &Value, right: &Value) -> std::cmp::Ordering {
    if left.is_null() && right.is_null() {
        return std::cmp::Ordering::Equal;
    }
    if left.is_null() {
        return std::cmp::Ordering::Greater;
    }
    if right.is_null() {
        return std::cmp::Ordering::Less;
    }
    if let (Some(a), Some(b)) = (numeric(left), numeric(right)) {
        return a.cmp(&b);
    }
    compare_obj(left, right).unwrap_or(std::cmp::Ordering::Equal)
}

/// A number value as a decimal, for comparing numbers of different types; text and other values are `None`.
fn numeric(value: &Value) -> Option<moqui_lib::format::Decimal> {
    use moqui_lib::format::Decimal;
    match value {
        Value::I32(number) => Some(Decimal::from(*number)),
        Value::I64(number) => Some(Decimal::from(*number)),
        Value::F64(number) => number.to_string().parse().ok(),
        Value::Decimal(number) => Some(*number),
        _ => None,
    }
}

/// Nulls sort last unless the key says first, in either direction, as the SQL is written.
fn sort_rows(left: &Row, right: &Row, order: &[OrderKey]) -> std::cmp::Ordering {
    for key in order {
        let read = |row: &Row| match row.get(&key.field).cloned().unwrap_or(Value::Null) {
            Value::String(text) if key.upper => Value::String(text.to_uppercase()),
            other => other,
        };
        let (left_value, right_value) = (read(left), read(right));
        let ordering = match (left_value.is_null(), right_value.is_null()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) if key.nulls_first => std::cmp::Ordering::Less,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) if key.nulls_first => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) if key.desc => cmp_values(&left_value, &right_value).reverse(),
            (false, false) => cmp_values(&left_value, &right_value),
        };
        if ordering != std::cmp::Ordering::Equal {
            return ordering;
        }
    }
    std::cmp::Ordering::Equal
}

/// One row per value of the `group` columns, its first row's columns and each aggregate column: `COUNT("field")` the
/// rows of the group whose field is not null, `MIN`, `MAX` and `SUM` of the field's values that are not null (null when
/// there are none). No group columns: one row of all, as `SELECT COUNT("x") FROM ...`.
fn group_rows(rows: Vec<Row>, group: &[String], columns: &[String]) -> Vec<Row> {
    let mut groups: Vec<(Vec<Value>, Vec<Row>)> = Vec::new();
    for row in rows {
        let key: Vec<Value> = group
            .iter()
            .map(|field| row.get(field).cloned().unwrap_or(Value::Null))
            .collect();
        match groups.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, members)) => members.push(row),
            None => groups.push((key, vec![row])),
        }
    }
    if groups.is_empty() && group.is_empty() {
        groups.push((Vec::new(), Vec::new()));
    }
    groups
        .into_iter()
        .map(|(_, members)| {
            let mut out = members.first().cloned().unwrap_or_default();
            for column in columns {
                let Some((function, field)) = aggregate(column) else {
                    continue;
                };
                let values = members
                    .iter()
                    .filter_map(|row| row.get(field).filter(|value| !value.is_null()));
                let value = match function {
                    "COUNT" => Value::I64(i64::try_from(values.count()).unwrap_or(i64::MAX)),
                    "MIN" => values
                        .min_by(|left, right| cmp_values(left, right))
                        .cloned()
                        .unwrap_or(Value::Null),
                    "MAX" => values
                        .max_by(|left, right| cmp_values(left, right))
                        .cloned()
                        .unwrap_or(Value::Null),
                    _ => values
                        .filter_map(numeric)
                        .reduce(|sum, value| sum + value)
                        .map_or(Value::Null, Value::Decimal),
                };
                out.insert(column.clone(), value);
            }
            out
        })
        .collect()
}

fn project(row: &Row, columns: &[String]) -> DbRow {
    DbRow {
        columns: columns
            .iter()
            .map(|name| (name.as_str().into(), column_value(row, name)))
            .collect(),
        origins: None,
    }
}

/// The value of a selected column: a `COALESCE` one's is the first of its fields that is not null.
fn column_value(row: &Row, column: &str) -> Value {
    let value = |field: &str| row.get(field).filter(|value| !value.is_null()).cloned();
    match column.strip_prefix("COALESCE ") {
        Some(fields) => fields.split(' ').find_map(value).unwrap_or(Value::Null),
        None => value(column).unwrap_or(Value::Null),
    }
}

fn take_param<'a>(params: &'a [Value], idx: &mut usize) -> Result<&'a Value, Error> {
    let value = params.get(*idx).ok_or_else(|| Error::new("sql parameter missing"))?;
    *idx += 1;
    Ok(value)
}

fn as_i64(value: &Value) -> Result<i64, Error> {
    match value {
        Value::I64(number) => Ok(*number),
        Value::I32(number) => Ok(i64::from(*number)),
        Value::String(text) => text.parse().map_err(|_| Error::new("parameter is not an integer")),
        _ => Err(Error::new("parameter is not an integer")),
    }
}

enum Stmt {
    Insert {
        table: String,
        columns: Vec<String>,
        /// `ON CONFLICT (columns) DO NOTHING`, or `DO UPDATE SET column = EXCLUDED.column, ...`: a row equal on the
        /// conflict columns is not inserted again, and gets the update columns' new values.
        conflict: Option<(Vec<String>, Vec<String>)>,
        /// The rows: a values list of `columns` each, bound one after another.
        rows: usize,
    },
    Update {
        table: String,
        columns: Vec<String>,
        pred: Option<Pred>,
    },
    Delete {
        table: String,
        pred: Option<Pred>,
    },
    Select(Box<SelectQuery>),
}

struct SelectQuery {
    count: bool,
    /// `SELECT DISTINCT`: rows whose selected columns are equal are returned once, the first in order.
    distinct: bool,
    columns: Vec<String>,
    /// The name each column is returned as.
    names: Vec<String>,
    table: String,
    /// `table` read through a shadow sub-select (`TableShadow`).
    shadow: Option<ShadowSpec>,
    /// The alias of `table` in a view select.
    alias: Option<String>,
    joins: Vec<Join>,
    pred: Option<Pred>,
    /// `GROUP BY` columns. With them, or with a `COUNT("field")` column, the matched rows are grouped: one row each.
    group: Vec<String>,
    order: Vec<OrderKey>,
    limit: bool,
    offset: bool,
}

/// An aggregate column, `COUNT("field")`, `MIN`, `MAX` or `SUM`, is kept as the function, a space and the field.
const AGGREGATES: [&str; 4] = ["COUNT", "MIN", "MAX", "SUM"];

/// The function and field of an aggregate column.
fn aggregate(column: &str) -> Option<(&str, &str)> {
    let (function, field) = column.split_once(' ')?;
    AGGREGATES.contains(&function).then_some((function, field))
}

enum Pred {
    /// `"field" op ?`, or with `upper` `UPPER("field") op UPPER(?)`, a comparison that ignores case.
    Cmp {
        field: String,
        op: Op,
        upper: bool,
    },
    /// `IN (?, ...)` with `slots` placeholders, or `NOT IN` when `negated`. An empty list is false.
    /// A null never matches either, as in SQL.
    In {
        field: String,
        slots: usize,
        negated: bool,
    },
    IsNull {
        field: String,
        negated: bool,
    },
    /// `"field" op "other"`, two columns compared (a view's `econdition` with `to-field-name`). A null never matches.
    Fields {
        field: String,
        op: Op,
        other: String,
    },
    And(Vec<Pred>),
    Or(Vec<Pred>),
    Not(Box<Pred>),
    Exists(Box<Related>),
}

/// `EXISTS (SELECT 1 FROM "table" "alias" WHERE ...)`, whose condition names the columns of the row asked by its table's
/// name or alias.
struct Related {
    table: String,
    shadow: Option<ShadowSpec>,
    alias: String,
    pred: Pred,
    /// What the statement calls the row asked, for the columns the row has under their own names.
    owner: String,
    /// The table's rows, read before the statement runs ([`MemConn::read_related`]).
    rows: Vec<Row>,
}

#[derive(Clone, Copy)]
enum Op {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    /// `LIKE`, with the `ESCAPE` character when the statement gives one.
    Like(Option<char>),
    NotLike(Option<char>),
}

/// A member table joined on equal columns, `ON "A"."x" = "B"."x" AND ...`, and on `held`, an `EXISTS` after them.
struct Join {
    table: String,
    shadow: Option<ShadowSpec>,
    alias: String,
    outer: bool,
    on: Vec<(String, String)>,
    held: Option<Pred>,
}

/// A member table read as a transaction sees it (moqui-db `TableShadow`): `(SELECT "c", ... FROM "table" WHERE NOT
/// (...) UNION ALL SELECT CAST(? AS type), ...)`. The table's rows but those `hidden` matches, then `rows` rows of
/// `columns.len()` parameters each, the hidden condition's parameters first.
struct ShadowSpec {
    columns: Vec<String>,
    hidden: Option<Pred>,
    rows: usize,
}

struct OrderKey {
    field: String,
    desc: bool,
    nulls_first: bool,
    upper: bool,
}

fn parse(sql: &str) -> Result<Stmt, Error> {
    let mut cur = Cur { sql, i: 0 };
    let stmt = if cur.eat_keyword("INSERT") {
        parse_insert(&mut cur)?
    } else if cur.eat_keyword("UPDATE") {
        parse_update(&mut cur)?
    } else if cur.eat_keyword("DELETE") {
        parse_delete(&mut cur)?
    } else if cur.eat_keyword("SELECT") {
        parse_select(&mut cur)?
    } else {
        return Err(cur.fail("unsupported sql"));
    };
    Ok(stmt)
}

fn parse_insert(cur: &mut Cur) -> Result<Stmt, Error> {
    cur.expect_keyword("INTO")?;
    let table = cur.quoted()?;
    cur.expect_symbol(b'(')?;
    let mut columns = Vec::new();
    loop {
        columns.push(cur.quoted()?);
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    cur.expect_symbol(b')')?;
    cur.expect_keyword("VALUES")?;
    // one values list a row, `(?, ?), (?, ?)` for several (moqui-db `insert_rows`)
    let mut rows = 0;
    loop {
        cur.expect_symbol(b'(')?;
        for index in 0..columns.len() {
            if index > 0 {
                cur.expect_symbol(b',')?;
            }
            cur.expect_symbol(b'?')?;
        }
        cur.expect_symbol(b')')?;
        rows += 1;
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    let conflict = if cur.eat_keyword("ON") {
        cur.expect_keyword("CONFLICT")?;
        cur.expect_symbol(b'(')?;
        let mut keys = Vec::new();
        loop {
            keys.push(cur.quoted()?);
            if !cur.eat_symbol(b',') {
                break;
            }
        }
        cur.expect_symbol(b')')?;
        cur.expect_keyword("DO")?;
        let mut updates = Vec::new();
        if !cur.eat_keyword("NOTHING") {
            cur.expect_keyword("UPDATE")?;
            cur.expect_keyword("SET")?;
            loop {
                let column = cur.quoted()?;
                cur.expect_symbol(b'=')?;
                cur.expect_keyword("EXCLUDED")?;
                cur.expect_symbol(b'.')?;
                if cur.quoted()? != column {
                    return Err(cur.fail("an upsert sets a column from its own excluded value"));
                }
                updates.push(column);
                if !cur.eat_symbol(b',') {
                    break;
                }
            }
        }
        Some((keys, updates))
    } else {
        None
    };
    cur.expect_end()?;
    if rows > 1 && conflict.is_some() {
        return Err(cur.fail("an upsert of several rows"));
    }
    Ok(Stmt::Insert {
        table,
        columns,
        conflict,
        rows,
    })
}

fn parse_update(cur: &mut Cur) -> Result<Stmt, Error> {
    let table = cur.quoted()?;
    cur.expect_keyword("SET")?;
    let mut columns = Vec::new();
    loop {
        columns.push(cur.quoted()?);
        cur.expect_symbol(b'=')?;
        cur.expect_symbol(b'?')?;
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    let pred = if cur.eat_keyword("WHERE") {
        Some(parse_or(cur)?)
    } else {
        None
    };
    cur.expect_end()?;
    Ok(Stmt::Update { table, columns, pred })
}

fn parse_delete(cur: &mut Cur) -> Result<Stmt, Error> {
    cur.expect_keyword("FROM")?;
    let table = cur.quoted()?;
    let pred = if cur.eat_keyword("WHERE") {
        Some(parse_or(cur)?)
    } else {
        None
    };
    cur.expect_end()?;
    Ok(Stmt::Delete { table, pred })
}

fn parse_select(cur: &mut Cur) -> Result<Stmt, Error> {
    let distinct = cur.eat_keyword("DISTINCT");
    let start = cur.i;
    let count = if cur.eat_keyword("COUNT") && cur.eat_symbol(b'(') && cur.eat_symbol(b'*') {
        cur.expect_symbol(b')')?;
        true
    } else {
        // a column that counts a field: parse_columns reads it
        cur.i = start;
        false
    };
    let (columns, names): (Vec<String>, Vec<String>) = if count {
        (Vec::new(), Vec::new())
    } else {
        parse_columns(cur)?.into_iter().unzip()
    };
    cur.expect_keyword("FROM")?;
    // A view of several members joins them in parentheses: FROM ("A" "X" INNER JOIN "B" "Y" ON ...). A member may be
    // a shadow sub-select, FROM ((SELECT ...) "X" ...).
    let mut joined = false;
    let (table, shadow) = if cur.eat_symbol(b'(') {
        if cur.peek_keyword("SELECT") {
            parse_shadow(cur)?
        } else {
            joined = true;
            parse_source(cur)?
        }
    } else {
        parse_source(cur)?
    };
    // A view select aliases its member table: FROM "Product" "PROD".
    cur.skip();
    let alias = if cur.peek_symbol(b'"') {
        Some(cur.quoted_part()?)
    } else {
        None
    };
    let mut joins = Vec::new();
    if joined {
        while !cur.eat_symbol(b')') {
            let outer = if cur.eat_keyword("LEFT") {
                cur.expect_keyword("OUTER")?;
                true
            } else {
                cur.expect_keyword("INNER")?;
                false
            };
            cur.expect_keyword("JOIN")?;
            let (table, shadow) = parse_source(cur)?;
            let alias = cur.quoted_part()?;
            cur.expect_keyword("ON")?;
            let mut on = Vec::new();
            let mut held = None;
            loop {
                if cur.peek_keyword("EXISTS") {
                    held = Some(parse_and(cur)?);
                    break;
                }
                let left = cur.quoted()?;
                cur.expect_symbol(b'=')?;
                on.push((left, cur.quoted()?));
                if !cur.eat_keyword("AND") {
                    break;
                }
            }
            joins.push(Join {
                table,
                shadow,
                alias,
                outer,
                on,
                held,
            });
        }
    }
    let pred = if cur.eat_keyword("WHERE") {
        Some(parse_or(cur)?)
    } else {
        None
    };
    let mut group = Vec::new();
    if cur.eat_keyword("GROUP") {
        cur.expect_keyword("BY")?;
        loop {
            group.push(cur.quoted()?);
            if !cur.eat_symbol(b',') {
                break;
            }
        }
    }
    let order = if cur.eat_keyword("ORDER") {
        cur.expect_keyword("BY")?;
        // `ORDER BY 1` sorts by the first column.
        if cur.eat_symbol(b'1') {
            columns
                .first()
                .map(|field| OrderKey {
                    field: field.clone(),
                    desc: false,
                    nulls_first: false,
                    upper: false,
                })
                .into_iter()
                .collect()
        } else {
            parse_order(cur)?
        }
    } else {
        Vec::new()
    };
    let limit = if cur.eat_keyword("LIMIT") {
        cur.expect_symbol(b'?')?;
        true
    } else {
        false
    };
    let offset = if cur.eat_keyword("OFFSET") {
        cur.expect_symbol(b'?')?;
        true
    } else {
        false
    };
    // One connection at a time holds the store, so a row lock has nothing more to do, and no row is held by another.
    if cur.eat_keyword("FOR") {
        // FOR NO KEY UPDATE locks as FOR UPDATE here
        if cur.eat_keyword("NO") && !cur.eat_keyword("KEY") {
            return Err(cur.fail("unexpected sql"));
        }
        if !cur.eat_keyword("UPDATE") {
            return Err(cur.fail("unexpected sql"));
        }
        if cur.eat_keyword("SKIP") && !cur.eat_keyword("LOCKED") {
            return Err(cur.fail("unexpected sql"));
        }
    }
    cur.expect_end()?;
    // as Postgres refuses it: the order of rows made one by DISTINCT would be undefined
    if distinct && order.iter().any(|key| !columns.contains(&key.field)) {
        return Err(cur.fail("for SELECT DISTINCT, ORDER BY expressions must appear in select list"));
    }
    Ok(Stmt::Select(Box::new(SelectQuery {
        count,
        distinct,
        columns,
        names,
        table,
        shadow,
        alias,
        joins,
        pred,
        group,
        order,
        limit,
        offset,
    })))
}

/// A member source: a quoted table, or a shadow sub-select of one.
fn parse_source(cur: &mut Cur) -> Result<(String, Option<ShadowSpec>), Error> {
    if cur.eat_symbol(b'(') {
        return parse_shadow(cur);
    }
    Ok((cur.quoted_part()?, None))
}

/// The rest of a shadow sub-select after its `(`, to its `)`.
fn parse_shadow(cur: &mut Cur) -> Result<(String, Option<ShadowSpec>), Error> {
    cur.expect_keyword("SELECT")?;
    let mut columns = Vec::new();
    loop {
        columns.push(cur.quoted_part()?);
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    cur.expect_keyword("FROM")?;
    let table = cur.quoted_part()?;
    let hidden = if cur.eat_keyword("WHERE") {
        Some(parse_or(cur)?)
    } else {
        None
    };
    let mut rows = 0;
    while cur.eat_keyword("UNION") {
        cur.expect_keyword("ALL")?;
        cur.expect_keyword("SELECT")?;
        for at in 0..columns.len() {
            if at > 0 {
                cur.expect_symbol(b',')?;
            }
            cur.expect_keyword("CAST")?;
            cur.expect_symbol(b'(')?;
            cur.expect_symbol(b'?')?;
            cur.expect_keyword("AS")?;
            // the type, to the cast's own `)`: NUMERIC(20,0) has one of its own
            let mut depth = 0;
            loop {
                cur.skip();
                let Some(&byte) = cur.sql.as_bytes().get(cur.i) else {
                    return Err(cur.fail("unexpected end in a cast"));
                };
                cur.i += 1;
                match byte {
                    b'(' => depth += 1,
                    b')' if depth == 0 => break,
                    b')' => depth -= 1,
                    _ => {}
                }
            }
        }
        rows += 1;
    }
    cur.expect_symbol(b')')?;
    Ok((table, Some(ShadowSpec { columns, hidden, rows })))
}

/// Each column and the name it is returned as: the `AS` alias, or its own without the table alias, as a database
/// labels `"I"."code"` as `code`.
fn parse_columns(cur: &mut Cur) -> Result<Vec<(String, String)>, Error> {
    let mut columns = Vec::new();
    loop {
        if cur.peek_keyword("FROM") {
            break;
        }
        let function = AGGREGATES.into_iter().find(|function| cur.eat_keyword(function));
        let column = match function {
            Some(function) => {
                cur.expect_symbol(b'(')?;
                let field = cur.quoted()?;
                cur.expect_symbol(b')')?;
                format!("{function} {field}")
            }
            None if cur.eat_keyword("COALESCE") => {
                // kept as the word and its fields, with a space before each
                cur.expect_symbol(b'(')?;
                let mut column = format!("COALESCE {}", cur.quoted()?);
                while cur.eat_symbol(b',') {
                    column.push(' ');
                    column.push_str(&cur.quoted()?);
                }
                cur.expect_symbol(b')')?;
                column
            }
            None => cur.quoted()?,
        };
        let name = if cur.eat_keyword("AS") {
            cur.quoted()?
        } else {
            column.rsplit('.').next().unwrap_or(&column).to_string()
        };
        columns.push((column, name));
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    if columns.is_empty() {
        return Err(cur.fail("select has no columns"));
    }
    Ok(columns)
}

fn parse_order(cur: &mut Cur) -> Result<Vec<OrderKey>, Error> {
    let mut order = Vec::new();
    loop {
        let upper = cur.eat_keyword("UPPER") || cur.eat_keyword("LOWER");
        if upper {
            cur.expect_symbol(b'(')?;
        }
        let field = cur.quoted()?;
        if upper {
            cur.expect_symbol(b')')?;
        }
        let desc = if cur.eat_keyword("DESC") {
            true
        } else if cur.eat_keyword("ASC") {
            false
        } else {
            return Err(cur.fail("expected ASC or DESC"));
        };
        let nulls_first = if cur.eat_keyword("NULLS") {
            if cur.eat_keyword("FIRST") {
                true
            } else {
                cur.expect_keyword("LAST")?;
                false
            }
        } else {
            false
        };
        order.push(OrderKey {
            field,
            desc,
            nulls_first,
            upper,
        });
        if !cur.eat_symbol(b',') {
            break;
        }
    }
    Ok(order)
}

fn parse_or(cur: &mut Cur) -> Result<Pred, Error> {
    let mut parts = vec![parse_and(cur)?];
    while cur.eat_keyword("OR") {
        parts.push(parse_and(cur)?);
    }
    Ok(fold(parts, false))
}

fn parse_and(cur: &mut Cur) -> Result<Pred, Error> {
    let mut parts = vec![parse_primary(cur)?];
    while cur.eat_keyword("AND") {
        parts.push(parse_primary(cur)?);
    }
    Ok(fold(parts, true))
}

fn parse_primary(cur: &mut Cur) -> Result<Pred, Error> {
    if cur.eat_keyword("NOT") {
        cur.expect_symbol(b'(')?;
        let pred = parse_or(cur)?;
        cur.expect_symbol(b')')?;
        return Ok(Pred::Not(Box::new(pred)));
    }
    if cur.eat_symbol(b'(') {
        let pred = parse_or(cur)?;
        cur.expect_symbol(b')')?;
        return Ok(pred);
    }
    // `1 = 0` and `1 = 1`, what a list with nothing in it renders
    if cur.eat_symbol(b'1') {
        cur.expect_symbol(b'=')?;
        if cur.eat_symbol(b'1') {
            return Ok(Pred::And(Vec::new()));
        }
        cur.expect_symbol(b'0')?;
        return Ok(Pred::Or(Vec::new()));
    }
    if cur.eat_keyword("EXISTS") {
        cur.expect_symbol(b'(')?;
        cur.expect_keyword("SELECT")?;
        cur.expect_symbol(b'1')?;
        cur.expect_keyword("FROM")?;
        let (table, shadow) = parse_source(cur)?;
        let alias = cur.quoted_part()?;
        cur.expect_keyword("WHERE")?;
        let pred = parse_or(cur)?;
        cur.expect_symbol(b')')?;
        return Ok(Pred::Exists(Box::new(Related {
            table,
            shadow,
            alias,
            pred,
            owner: String::new(),
            rows: Vec::new(),
        })));
    }
    let upper = cur.eat_keyword("UPPER") || cur.eat_keyword("LOWER");
    if upper {
        cur.expect_symbol(b'(')?;
    }
    let field = cur.quoted()?;
    if upper {
        cur.expect_symbol(b')')?;
    }
    if cur.eat_keyword("IS") {
        let negated = cur.eat_keyword("NOT");
        cur.expect_keyword("NULL")?;
        return Ok(Pred::IsNull { field, negated });
    }
    let negated = cur.eat_keyword("NOT");
    if !negated && !upper {
        let start = cur.i;
        if let Some(op) = cur.eat_op() {
            if cur.peek_symbol(b'"') {
                let other = cur.quoted()?;
                return Ok(Pred::Fields { field, op, other });
            }
        }
        cur.i = start;
    }
    if cur.eat_keyword("LIKE") {
        expect_slot(cur, upper)?;
        let escape = if cur.eat_keyword("ESCAPE") {
            Some(cur.char_literal()?)
        } else {
            None
        };
        return Ok(Pred::Cmp {
            field,
            op: if negated { Op::NotLike(escape) } else { Op::Like(escape) },
            upper,
        });
    }
    if cur.eat_keyword("IN") {
        cur.expect_symbol(b'(')?;
        let mut slots = 0;
        while !cur.eat_symbol(b')') {
            cur.expect_symbol(b'?')?;
            slots += 1;
            cur.eat_symbol(b',');
        }
        return Ok(Pred::In { field, slots, negated });
    }
    if cur.eat_keyword("BETWEEN") {
        expect_slot(cur, upper)?;
        cur.expect_keyword("AND")?;
        expect_slot(cur, upper)?;
        let bound = |op| Pred::Cmp {
            field: field.clone(),
            op,
            upper,
        };
        let within = Pred::And(vec![bound(Op::Ge), bound(Op::Le)]);
        return Ok(if negated { Pred::Not(Box::new(within)) } else { within });
    }
    if negated {
        return Err(cur.fail("expected LIKE, IN or BETWEEN after NOT"));
    }
    let Some(op) = cur.eat_op() else {
        return Err(cur.fail("expected comparison"));
    };
    expect_slot(cur, upper)?;
    Ok(Pred::Cmp { field, op, upper })
}

/// The `?` of a comparison, inside `UPPER(...)` or `LOWER(...)` when the field was, or alone when the condition
/// folded the value itself.
fn expect_slot(cur: &mut Cur, upper: bool) -> Result<(), Error> {
    if upper && (cur.eat_keyword("UPPER") || cur.eat_keyword("LOWER")) {
        cur.expect_symbol(b'(')?;
        cur.expect_symbol(b'?')?;
        return cur.expect_symbol(b')');
    }
    cur.expect_symbol(b'?')
}

fn fold(mut parts: Vec<Pred>, and: bool) -> Pred {
    if parts.len() == 1 {
        return parts.remove(0);
    }
    if and {
        Pred::And(parts)
    } else {
        Pred::Or(parts)
    }
}

struct Cur<'a> {
    sql: &'a str,
    i: usize,
}

impl Cur<'_> {
    fn skip(&mut self) {
        while self.i < self.sql.len() && self.sql.as_bytes()[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat_keyword(&mut self, word: &str) -> bool {
        self.skip();
        let rest = &self.sql[self.i..];
        if rest.len() < word.len() || !rest.starts_with(word) {
            return false;
        }
        let end = self.i + word.len();
        if end < self.sql.len() {
            let next = self.sql.as_bytes()[end];
            if next.is_ascii_alphanumeric() || next == b'_' {
                return false;
            }
        }
        self.i = end;
        true
    }

    fn peek_keyword(&mut self, word: &str) -> bool {
        let saved = self.i;
        let found = self.eat_keyword(word);
        self.i = saved;
        found
    }

    fn eat_symbol(&mut self, symbol: u8) -> bool {
        self.skip();
        if self.i < self.sql.len() && self.sql.as_bytes()[self.i] == symbol {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn eat_op(&mut self) -> Option<Op> {
        self.skip();
        let rest = &self.sql[self.i..];
        let (op, len) = if rest.starts_with("<>") {
            (Op::Ne, 2)
        } else if rest.starts_with("<=") {
            (Op::Le, 2)
        } else if rest.starts_with(">=") {
            (Op::Ge, 2)
        } else if rest.starts_with('<') {
            (Op::Lt, 1)
        } else if rest.starts_with('>') {
            (Op::Gt, 1)
        } else if rest.starts_with('=') {
            (Op::Eq, 1)
        } else {
            return None;
        };
        self.i += len;
        Some(op)
    }

    fn peek_symbol(&mut self, symbol: u8) -> bool {
        self.skip();
        self.i < self.sql.len() && self.sql.as_bytes()[self.i] == symbol
    }

    /// A quoted name, or `"ALIAS"."name"`, which a select's rows also carry under `"ALIAS.name"`.
    fn quoted(&mut self) -> Result<String, Error> {
        let first = self.quoted_part()?;
        if self.i < self.sql.len() && self.sql.as_bytes()[self.i] == b'.' {
            self.i += 1;
            return Ok(format!("{first}.{}", self.quoted_part()?));
        }
        Ok(first)
    }

    fn quoted_part(&mut self) -> Result<String, Error> {
        if !self.eat_symbol(b'"') {
            return Err(self.fail("expected identifier"));
        }
        let start = self.i;
        while self.i < self.sql.len() && self.sql.as_bytes()[self.i] != b'"' {
            self.i += 1;
        }
        if self.i >= self.sql.len() {
            return Err(self.fail("unterminated identifier"));
        }
        let name = self.sql[start..self.i].to_string();
        self.i += 1;
        Ok(name)
    }

    /// A one-character string literal, `'!'`.
    fn char_literal(&mut self) -> Result<char, Error> {
        self.expect_symbol(b'\'')?;
        let mut chars = self.sql[self.i..].chars();
        match (chars.next(), chars.next()) {
            (Some(ch), Some('\'')) => {
                self.i += ch.len_utf8() + 1;
                Ok(ch)
            }
            _ => Err(self.fail("expected one character in quotes")),
        }
    }

    fn expect_keyword(&mut self, word: &str) -> Result<(), Error> {
        if self.eat_keyword(word) {
            Ok(())
        } else {
            Err(self.fail(&format!("expected {word}")))
        }
    }

    fn expect_symbol(&mut self, symbol: u8) -> Result<(), Error> {
        if self.eat_symbol(symbol) {
            Ok(())
        } else {
            Err(self.fail(&format!("expected {}", char::from(symbol))))
        }
    }

    fn expect_end(&mut self) -> Result<(), Error> {
        self.skip();
        if self.i == self.sql.len() {
            Ok(())
        } else {
            Err(self.fail("unexpected sql"))
        }
    }

    fn fail(&self, message: &str) -> Error {
        let rest: String = self.sql[self.i..].chars().take(160).collect();
        Error::new(format!("{message} at '{rest}'"))
    }
}

#[cfg(test)]
#[path = "testing_tests.rs"]
mod tests;
