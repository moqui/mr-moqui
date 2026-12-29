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

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::driver::{DbCancel, DbConnection, DbDriver, DbRow};
use crate::testing::LogSubscriber;

use super::{PoolConfig, TransactionAttribute, TransactionManager};

struct Shared {
    connects: AtomicUsize,
    statements: AtomicUsize,
    fail_at: AtomicUsize,
    fail_test: AtomicBool,
    fail_connect: AtomicBool,
    log: Mutex<Vec<String>>,
    next_id: AtomicU64,
    cancels: Mutex<Vec<Arc<AtomicBool>>>,
    cancellers: AtomicUsize,
    closed: Mutex<HashSet<i64>>,
    /// Cancels still to stall, as one waiting on a host that does not answer, until `release`.
    stall_cancels: AtomicUsize,
    stalled: AtomicUsize,
    release: AtomicBool,
    read_timeouts: Mutex<Vec<Option<Duration>>>,
    /// Connects wait while set, as on a database slow to accept one; `connecting` counts those waiting.
    hold_connects: AtomicBool,
    connecting: AtomicUsize,
    /// The next connect panics, as a driver with a bug would.
    panic_connect: AtomicBool,
}

struct FakeDriver {
    shared: Arc<Shared>,
}

struct FakeConn {
    id: u64,
    shared: Arc<Shared>,
    cancelled: Arc<AtomicBool>,
    streaming: bool,
}

struct FlagCancel(Arc<AtomicBool>, Arc<Shared>);

impl FakeDriver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::new(Shared {
                connects: AtomicUsize::new(0),
                statements: AtomicUsize::new(0),
                fail_at: AtomicUsize::new(0),
                fail_test: AtomicBool::new(false),
                fail_connect: AtomicBool::new(false),
                log: Mutex::new(Vec::new()),
                next_id: AtomicU64::new(1),
                cancels: Mutex::new(Vec::new()),
                cancellers: AtomicUsize::new(0),
                closed: Mutex::new(HashSet::new()),
                stall_cancels: AtomicUsize::new(0),
                stalled: AtomicUsize::new(0),
                release: AtomicBool::new(false),
                read_timeouts: Mutex::new(Vec::new()),
                hold_connects: AtomicBool::new(false),
                connecting: AtomicUsize::new(0),
                panic_connect: AtomicBool::new(false),
            }),
        })
    }

    fn close(&self, id: i64) {
        self.shared.closed.lock().expect("closed").insert(id);
    }

    fn connects(&self) -> usize {
        self.shared.connects.load(Ordering::SeqCst)
    }

    fn events(&self) -> Vec<String> {
        self.shared.log.lock().expect("log").clone()
    }

    fn event_count(&self, prefix: &str) -> usize {
        self.events().iter().filter(|event| event.starts_with(prefix)).count()
    }

    fn any_cancelled(&self) -> bool {
        self.shared
            .cancels
            .lock()
            .expect("cancels")
            .iter()
            .any(|flag| flag.load(Ordering::SeqCst))
    }
}

impl FakeConn {
    fn touch(&mut self, event: &str) -> Result<(), Error> {
        let n = self.shared.statements.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.log.lock().expect("log").push(format!("sql:{event}"));
        let fail_at = self.shared.fail_at.load(Ordering::SeqCst);
        let fail_test = event == "SELECT 1" && self.shared.fail_test.load(Ordering::SeqCst);
        if fail_test || (fail_at > 0 && n == fail_at) {
            return Err(Error::new(format!("statement failed: {event}")));
        }
        Ok(())
    }

    fn mark(&self, event: &str) {
        self.shared
            .log
            .lock()
            .expect("log")
            .push(format!("{event}:{}", self.id));
    }
}

impl DbCancel for FlagCancel {
    fn cancel(&self) -> Result<(), Error> {
        let shared = &self.1;
        let stall = shared
            .stall_cancels
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
            .is_ok();
        if stall {
            shared.stalled.fetch_add(1, Ordering::SeqCst);
            let until = Instant::now() + Duration::from_secs(10);
            while !shared.release.load(Ordering::SeqCst) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
}

impl DbConnection for FakeConn {
    fn is_closed(&self) -> bool {
        self.shared
            .closed
            .lock()
            .expect("closed")
            .contains(&i64::try_from(self.id).unwrap_or(i64::MAX))
    }

    fn execute(&mut self, sql: &str, _params: &[Value]) -> Result<u64, Error> {
        self.touch(sql)?;
        Ok(1)
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.query_once(sql, params)
    }

    fn query_once(&mut self, sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.touch(sql)?;
        Ok(vec![DbRow {
            columns: vec![("id".into(), Value::I64(i64::try_from(self.id).unwrap_or(i64::MAX)))],
            origins: None,
        }])
    }

    fn open_stream(&mut self, sql: &str, _params: &[Value]) -> Result<(), Error> {
        self.touch(sql)?;
        self.streaming = true;
        Ok(())
    }

    fn finish_deferred(&mut self) -> Result<(), Error> {
        self.mark("finish");
        Ok(())
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        Ok(None)
    }

    fn close_stream(&mut self) -> Result<(), Error> {
        self.streaming = false;
        Ok(())
    }

    fn stream_open(&self) -> bool {
        self.streaming
    }

    fn begin(&mut self) -> Result<(), Error> {
        self.mark("begin");
        Ok(())
    }

    fn commit(&mut self) -> Result<(), Error> {
        self.mark("commit");
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), Error> {
        self.mark("rollback");
        Ok(())
    }

    fn savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.mark(&format!("savepoint:{name}"));
        Ok(())
    }

    fn rollback_to_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.mark(&format!("rollback_to:{name}"));
        Ok(())
    }

    fn release_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.mark(&format!("release:{name}"));
        Ok(())
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        self.shared.cancellers.fetch_add(1, Ordering::SeqCst);
        Box::new(FlagCancel(Arc::clone(&self.cancelled), Arc::clone(&self.shared)))
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> Result<(), Error> {
        self.shared.read_timeouts.lock().expect("read timeouts").push(timeout);
        Ok(())
    }

    fn set_statement_timeout(&mut self, remaining: Option<Duration>) -> Result<(), Error> {
        let ms = remaining.map(|duration| duration.as_millis()).unwrap_or(0);
        self.shared.log.lock().expect("log").push(format!("timeout:{ms}"));
        Ok(())
    }
}

/// Wait up to two seconds for `done`.
fn eventually(done: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while !done() {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

impl DbDriver for FakeDriver {
    fn connect(&self) -> Result<Box<dyn DbConnection>, Error> {
        // a held connect fails or not by `fail_connect` as it is when let go
        if self.shared.hold_connects.load(Ordering::SeqCst) {
            self.shared.connecting.fetch_add(1, Ordering::SeqCst);
            while self.shared.hold_connects.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.shared.connecting.fetch_sub(1, Ordering::SeqCst);
        }
        if self.shared.fail_connect.load(Ordering::SeqCst) {
            return Err(Error::new("connection refused"));
        }
        if self.shared.panic_connect.swap(false, Ordering::SeqCst) {
            panic!("the driver panicked in connect (test)");
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        self.shared.connects.fetch_add(1, Ordering::SeqCst);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.shared
            .cancels
            .lock()
            .expect("cancels")
            .push(Arc::clone(&cancelled));
        self.shared.log.lock().expect("log").push(format!("connect:{id}"));
        Ok(Box::new(FakeConn {
            id,
            shared: Arc::clone(&self.shared),
            cancelled,
            streaming: false,
        }))
    }
}

struct Clean<'a>(&'a TransactionManager);

impl Drop for Clean<'_> {
    fn drop(&mut self) {
        let _ = self.0.destroy_all_in_thread();
    }
}

fn harness(config: PoolConfig) -> (TransactionManager, Arc<FakeDriver>) {
    let driver = FakeDriver::new();
    let mgr = TransactionManager::new(Arc::clone(&driver) as Arc<dyn DbDriver>, config).expect("pool");
    (mgr, driver)
}

fn small() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 8,
        reserve: 2,
        acquire_timeout: Duration::from_secs(2),
        // The suite's older cases check out twice and expect the test query. Zero keeps that.
        test_after_idle: Duration::ZERO,
        ..Default::default()
    }
}

/// A pool of one ordinary and one reserve connection, none open yet.
fn one_reserve() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 2,
        reserve: 1,
        acquire_timeout: Duration::from_secs(5),
        ..Default::default()
    }
}

/// A reserve checkout on a thread of its own, its work one statement.
fn reserve_checkout(mgr: &TransactionManager) -> std::thread::JoinHandle<Result<(), Error>> {
    let mgr = mgr.clone();
    std::thread::spawn(move || mgr.with_reserve(|conn| conn.query_once("work", &[]).map(|_| ())))
}

fn conn_id(conn: &mut dyn DbConnection) -> Result<i64, Error> {
    let rows = conn.query_once("id", &[])?;
    match rows[0].get("id") {
        Some(Value::I64(id)) => Ok(*id),
        _ => Err(Error::new("id column missing")),
    }
}

fn position(events: &[String], needle: &str) -> usize {
    events.iter().position(|event| event.contains(needle)).expect(needle)
}

#[test]
fn manager_is_send_sync() {
    fn assert_bounds<T: Clone + Send + Sync>() {}
    assert_bounds::<TransactionManager>();
}

#[test]
fn begin_does_not_connect_and_commit_reuses_idle() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    assert_eq!(driver.connects(), 0);
    assert_eq!(mgr.stats().checkouts, 0);

    mgr.with_connection(|conn| conn.execute("one", &[])).expect("first");
    assert_eq!(driver.connects(), 1);
    assert_eq!(mgr.stats().checkouts, 1);

    mgr.with_connection(|conn| conn.execute("two", &[])).expect("second");
    assert_eq!(driver.connects(), 1);
    assert_eq!(mgr.stats().checkouts, 1);

    mgr.commit().expect("commit");
    assert_eq!(mgr.stats().checked_out, 0);
    assert_eq!(mgr.stats().ordinary_idle, 1);
    assert!(!mgr.in_transaction());

    assert!(mgr.begin(None).expect("second begin"));
    mgr.with_connection(|_| Ok(())).expect("reuse");
    assert_eq!(driver.connects(), 1);
    assert_eq!(mgr.stats().checkouts, 2);
    mgr.commit().expect("second commit");
}

#[test]
fn joined_begin_commit_does_not_commit_the_client() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let ran = Arc::new(AtomicUsize::new(0));
    assert!(mgr.begin(None).expect("outer"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    let ran_hook = Arc::clone(&ran);
    mgr.on_commit(move || {
        ran_hook.fetch_add(1, Ordering::SeqCst);
    })
    .expect("hook");
    assert!(!mgr.begin(None).expect("join"));
    mgr.commit().expect("inner commit");
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert!(mgr.in_transaction());
    mgr.commit().expect("outer commit");
    assert_eq!(driver.event_count("commit:"), 1);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert!(!mgr.in_transaction());
}

#[test]
fn force_new_parks_the_client_and_nests_to_the_thread_budget() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("outer"));
    let outer_id = mgr.with_connection(conn_id).expect("outer conn");
    assert!(mgr.force_new(None).expect("force"));
    assert_eq!(mgr.stats().parked, 1);
    assert_eq!(mgr.stats().ordinary_idle, 0);
    let inner_id = mgr.with_connection(conn_id).expect("inner conn");
    assert_ne!(outer_id, inner_id);
    assert_eq!(driver.connects(), 2);
    mgr.commit().expect("inner commit");
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.stats().checked_out, 1);
    let resumed = mgr.with_connection(conn_id).expect("resumed");
    assert_eq!(resumed, outer_id);
    assert_eq!(driver.connects(), 2);
    mgr.commit().expect("outer commit");

    // max 8 less reserve 2 is 6 ordinary connections: 5 parked and the innermost one.
    assert_eq!(mgr.park_budget(), 5);
    assert!(mgr.begin(None).expect("again"));
    for level in 1..=5 {
        mgr.with_connection(|_| Ok(())).expect("hold");
        assert!(mgr.force_new(None).expect("nested park"));
        assert_eq!(mgr.stats().parked, level);
    }
    // A frame that has not checked out parks nothing.
    assert!(mgr.force_new(None).expect("empty frame"));
    assert_eq!(mgr.stats().parked, 5);
    mgr.with_connection(|_| Ok(())).expect("innermost");
    let err = mgr.force_new(None).expect_err("over budget");
    assert!(err.to_string().contains("park budget"), "{err}");
    for _ in 0..7 {
        mgr.commit().expect("unwind");
    }
    assert!(!mgr.in_transaction());
    assert_eq!(mgr.stats().parked, 0);
}

#[test]
fn force_new_on_two_threads_at_once() {
    let (mgr, _) = harness(small());
    let parked = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let _clean = Clean(&mgr);
                assert!(mgr.begin(None).expect("outer"));
                mgr.with_connection(|_| Ok(())).expect("outer conn");
                assert!(mgr.force_new(None).expect("force"));
                // Both threads have a client parked before either begins a second level.
                parked.wait();
                mgr.with_connection(|_| Ok(())).expect("inner conn");
                assert!(mgr
                    .force_new(None)
                    .expect("second level while the other thread is parked"));
                mgr.with_connection(|_| Ok(())).expect("innermost conn");
                parked.wait();
                for _ in 0..3 {
                    mgr.commit().expect("commit");
                }
            });
        }
    });
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.stats().checked_out, 0);
}

#[test]
fn run_force_new_nests_three_levels_and_resumes_each() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let ids = mgr
        .run(TransactionAttribute::UseOrBegin, None, || {
            let outer = mgr.with_connection(conn_id)?;
            let (middle, inner) = mgr.run(TransactionAttribute::ForceNew, None, || {
                let middle = mgr.with_connection(conn_id)?;
                let inner = mgr.run(TransactionAttribute::ForceNew, None, || {
                    assert_eq!(mgr.stats().parked, 2);
                    mgr.with_connection(conn_id)
                })?;
                assert_eq!(mgr.with_connection(conn_id)?, middle);
                Ok((middle, inner))
            })?;
            assert_eq!(mgr.with_connection(conn_id)?, outer);
            Ok([outer, middle, inner])
        })
        .expect("nested");
    assert_ne!(ids[0], ids[1]);
    assert_ne!(ids[1], ids[2]);
    assert_eq!(driver.event_count("commit:"), 3);
    assert_eq!(mgr.stats().parked, 0);
}

#[test]
fn ordinary_checkout_fails_when_only_reserve_is_idle() {
    let (mgr, driver) = harness(PoolConfig {
        min: 0,
        max: 2,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    });
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("ordinary");
    mgr.with_reserve(|_| Ok(())).expect("reserve");
    assert_eq!(mgr.stats().reserve_idle, 1);
    assert_eq!(mgr.stats().ordinary_idle, 0);
    assert!(mgr.force_new(None).expect("park"));
    assert_eq!(mgr.stats().parked, 1);
    let started = Instant::now();
    let err = mgr.with_connection(|_| Ok(())).expect_err("ordinary must fail");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "waited {:?}",
        started.elapsed()
    );
    assert!(err.to_string().contains("reserve"), "{err}");
    assert_eq!(mgr.stats().reserve_idle, 1);
    assert_eq!(driver.connects(), 2);
}

/// A checkout that finds its class's every connection still being opened by other checkouts waits for one to come
/// back, as it waits for one checked out, rather than failing as if the pool had none to give: a burst of checkouts on
/// a pool with no idle connections (a member starting, or after the idle ones closed) would otherwise fail all but
/// the first few.
#[test]
fn a_checkout_waits_for_a_connection_another_checkout_is_opening() {
    let (mgr, driver) = harness(one_reserve());
    driver.shared.hold_connects.store(true, Ordering::SeqCst);
    let opener = reserve_checkout(&mgr);
    assert!(eventually(|| driver.shared.connecting.load(Ordering::SeqCst) == 1));
    let second = reserve_checkout(&mgr);
    let waiting = eventually(|| mgr.stats().waiting == 1);
    driver.shared.hold_connects.store(false, Ordering::SeqCst);
    let (opened, second) = (opener.join().unwrap(), second.join().unwrap());
    opened.expect("the first checkout");
    second.expect("the second checkout gets the first's connection");
    assert!(waiting, "the second checkout waited");
    assert_eq!(driver.connects(), 1);
}

/// A checkout waiting for the one connection being opened, whose connect fails, is woken and tries its own, failing
/// with the connect's error at once rather than at its deadline.
#[test]
fn a_waiter_on_a_connect_that_fails_tries_its_own_at_once() {
    let (mgr, driver) = harness(one_reserve());
    driver.shared.hold_connects.store(true, Ordering::SeqCst);
    let opener = reserve_checkout(&mgr);
    assert!(eventually(|| driver.shared.connecting.load(Ordering::SeqCst) == 1));
    let second = reserve_checkout(&mgr);
    assert!(eventually(|| mgr.stats().waiting == 1), "the second checkout waits");
    driver.shared.fail_connect.store(true, Ordering::SeqCst);
    let failed_at = Instant::now();
    driver.shared.hold_connects.store(false, Ordering::SeqCst);
    let opened = opener.join().unwrap().expect_err("the held connect fails");
    let second = second
        .join()
        .unwrap()
        .expect_err("the second checkout's own connect fails too");
    assert!(
        failed_at.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        failed_at.elapsed()
    );
    assert!(opened.to_string().contains("connection refused"), "{opened}");
    assert!(second.to_string().contains("connection refused"), "{second}");
}

/// The failed connect of the only connection being opened, between a checkout's decision to wait and its wait (the
/// pool's lock let go between them), still wakes it: it looks again at once and opens its own connection, rather than
/// sleeping to its deadline on a wakeup sent before it waited.
#[test]
fn a_wakeup_before_a_checkout_starts_to_wait_is_not_lost() {
    let (mgr, driver) = harness(one_reserve());
    driver.shared.hold_connects.store(true, Ordering::SeqCst);
    let opener = reserve_checkout(&mgr);
    assert!(eventually(|| driver.shared.connecting.load(Ordering::SeqCst) == 1));
    let (in_gap, gap_reached) = std::sync::mpsc::channel();
    let (go_on, go) = std::sync::mpsc::channel::<()>();
    let waiter_mgr = mgr.clone();
    let waiter = std::thread::spawn(move || {
        super::pool::BEFORE_WAIT.with(|hook| {
            hook.set(Some(Box::new(move || {
                in_gap.send(()).unwrap();
                go.recv().unwrap();
            })))
        });
        let started = Instant::now();
        let result = waiter_mgr.with_reserve(|conn| conn.query_once("work", &[]).map(|_| ()));
        (result, started.elapsed())
    });
    gap_reached
        .recv_timeout(Duration::from_secs(2))
        .expect("the second checkout decided to wait");
    // the held connect fails while the waiter is between its decision and its wait: the wakeup reaches no waiter
    driver.shared.fail_connect.store(true, Ordering::SeqCst);
    driver.shared.hold_connects.store(false, Ordering::SeqCst);
    assert!(opener.join().unwrap().is_err());
    driver.shared.fail_connect.store(false, Ordering::SeqCst);
    go_on.send(()).unwrap();
    let (result, elapsed) = waiter.join().unwrap();
    result.expect("the second checkout opens its own connection");
    assert!(elapsed < Duration::from_secs(2), "waited {elapsed:?}");
}

/// A connect that panics gives its place back: the next checkout opens a connection at once, rather than waiting
/// to its deadline for one the pool counts as being opened.
#[test]
fn a_connect_that_panics_leaves_no_connection_counted_as_opening() {
    let (mgr, driver) = harness(one_reserve());
    driver.shared.panic_connect.store(true, Ordering::SeqCst);
    let panicked = reserve_checkout(&mgr).join();
    assert!(panicked.is_err(), "the connect panicked");
    let started = Instant::now();
    mgr.with_reserve(|conn| conn.query_once("work", &[]).map(|_| ()))
        .expect("a connection in its place");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        started.elapsed()
    );
    assert_eq!(driver.connects(), 1);
}

#[test]
fn check_caps_allows_40_and_rejects_80() {
    let (mgr, _) = harness(PoolConfig::default());
    assert!(mgr.check_caps(10, 10).is_ok());
    let err = mgr.check_caps(20, 20).expect_err("80 > 42");
    assert!(err.to_string().contains("80"), "{err}");
    assert!(err.to_string().contains("42"), "{err}");
}

#[test]
fn statement_error_marks_rollback_only_and_commit_rolls_back() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    driver.shared.fail_at.store(1, Ordering::SeqCst);
    assert!(mgr.begin(None).expect("begin"));
    let err = mgr.with_connection(|conn| conn.execute("boom", &[])).expect_err("boom");
    assert!(err.to_string().contains("boom"), "{err}");
    let next = mgr.with_connection(|_| Ok(())).expect_err("blocked");
    assert!(next.to_string().contains("rollback-only"), "{next}");
    let commit = mgr.commit().expect_err("rollback commit");
    assert!(commit.to_string().contains("rollback-only"), "{commit}");
    assert!(commit.to_string().contains("boom"), "{commit}");
    assert_eq!(driver.event_count("rollback:"), 1);
    assert_eq!(driver.event_count("commit:"), 0);
    assert!(!mgr.in_transaction());
}

#[test]
fn callbacks_run_cache_then_feed_then_commit_then_after() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let idle_at_after = Arc::new(AtomicBool::new(false));
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    mgr.on_cache_flush(|conn| conn.execute("cache-flush", &[]).map(|_| ()))
        .expect("cache");
    mgr.on_feed_insert(|conn| conn.execute("feed-insert", &[]).map(|_| ()))
        .expect("feed");
    let mgr2 = mgr.clone();
    let flag = Arc::clone(&idle_at_after);
    let log = Arc::clone(&driver.shared);
    mgr.on_commit(move || {
        let stats = mgr2.stats();
        flag.store(stats.checked_out == 0 && stats.ordinary_idle >= 1, Ordering::SeqCst);
        log.log.lock().expect("log").push("after-commit".to_string());
    })
    .expect("after");
    mgr.commit().expect("commit");
    let events = driver.events();
    let cache = position(&events, "sql:cache-flush");
    let feed = position(&events, "sql:feed-insert");
    let commit = position(&events, "commit:");
    let after = position(&events, "after-commit");
    assert!(cache < feed && feed < commit && commit < after, "{events:?}");
    assert!(idle_at_after.load(Ordering::SeqCst));
}

#[test]
fn destroy_all_in_thread_commits_open_and_parked_frames() {
    let (mgr, driver) = harness(small());
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("work");
    mgr.destroy_all_in_thread().expect("destroy");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 1);
    assert_eq!(mgr.stats().checked_out, 0);
    assert_eq!(mgr.stats().parked, 0);
    mgr.destroy_all_in_thread().expect("empty");

    assert!(mgr.begin(None).expect("outer"));
    mgr.with_connection(|_| Ok(())).expect("outer work");
    assert!(mgr.force_new(None).expect("inner"));
    mgr.with_connection(|_| Ok(())).expect("inner work");
    mgr.destroy_all_in_thread().expect("both");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 3);
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.stats().checked_out, 0);
}

#[test]
fn rollback_all_in_thread_rolls_back_open_joined_and_parked_frames() {
    let (mgr, driver) = harness(small());
    assert!(mgr.begin(None).expect("outer"));
    mgr.with_connection(|_| Ok(())).expect("outer work");
    assert!(!mgr.begin(None).expect("joined"));
    assert!(mgr.force_new(None).expect("inner"));
    mgr.with_connection(|_| Ok(())).expect("inner work");
    mgr.rollback_all_in_thread().expect("rollback all");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(driver.event_count("rollback:"), 2);
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.stats().checked_out, 0);
    mgr.rollback_all_in_thread().expect("empty");
}

#[test]
fn managers_do_not_share_a_stack() {
    let (first, _) = harness(small());
    let (second, _) = harness(small());
    let _clean_first = Clean(&first);
    let _clean_second = Clean(&second);
    assert!(first.begin(None).expect("first"));
    assert!(second.begin(None).expect("second"));
    first.commit().expect("first commit");
    assert!(second.in_transaction());
    second.commit().expect("second commit");
}

#[test]
fn reserve_work_does_not_take_the_enlisted_connection() {
    let (mgr, _) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    let enlisted = mgr.with_connection(conn_id).expect("enlist");
    let reserve = mgr
        .with_reserve(|conn| {
            let id = conn_id(conn)?;
            conn.begin()?;
            conn.execute("reserve-work", &[])?;
            conn.commit()?;
            Ok(id)
        })
        .expect("reserve");
    assert_ne!(enlisted, reserve);
    assert_eq!(mgr.stats().reserve_idle, 1);
    assert_eq!(mgr.with_connection(conn_id).expect("still enlisted"), enlisted);
}

/// A connection with a session lock never goes back to the pool, whether its work ends, fails or panics.
#[test]
fn reserve_work_with_session_state_closes_its_connection() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    mgr.with_reserve_closed_after(|conn| conn.execute("lock", &[]))
        .expect("reserve");
    let failed: Result<(), Error> = mgr.with_reserve_closed_after(|_| Err(Error::new("no")));
    assert!(failed.is_err());
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = mgr.with_reserve_closed_after(|_| -> Result<(), Error> { panic!("in the work") });
    }));
    assert!(panicked.is_err());
    let stats = mgr.stats();
    assert_eq!((stats.reserve_idle, stats.checked_out), (0, 0));
    assert_eq!(driver.connects(), 3);
}

#[test]
fn fresh_connections_run_application_sql_before_any_checkout_test() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    mgr.with_connection(|conn| conn.query_once("metadata-probe", &[]))
        .expect("ordinary connect");
    mgr.with_reserve(|conn| conn.query_once("reserve-metadata-probe", &[]))
        .expect("reserve connect");
    assert_eq!(driver.connects(), 2);
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);
    assert_eq!(driver.event_count("sql:metadata-probe"), 1);
    assert_eq!(driver.event_count("sql:reserve-metadata-probe"), 1);
    assert_eq!(mgr.stats().ordinary_idle, 1);
    assert_eq!(mgr.stats().reserve_idle, 1);
    assert_eq!(mgr.stats().checked_out, 0);

    mgr.with_connection(|_| Ok(())).expect("ordinary reuse");
    mgr.with_reserve(|_| Ok(())).expect("reserve reuse");
    assert_eq!(driver.connects(), 2);
    assert_eq!(driver.event_count("sql:SELECT 1"), 2);
}

#[test]
fn failed_checkout_test_discards_the_idle_connection_and_connects_anew() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("warm");
    assert_eq!(mgr.stats().ordinary_idle, 1);
    // As after a server restart: every idle connection fails its test, and the server takes new ones.
    driver.shared.fail_test.store(true, Ordering::SeqCst);
    mgr.with_connection(|conn| conn.query_once("after-restart", &[]))
        .expect("a new connection in place of the dead one");
    assert_eq!(driver.connects(), 2);
    assert_eq!(driver.event_count("sql:SELECT 1"), 1);
    assert_eq!(driver.event_count("sql:after-restart"), 1);
    assert_eq!(mgr.stats().ordinary_idle, 1);
    assert_eq!(mgr.stats().checked_out, 0);
}

/// A transaction of its own that waits no longer than asked for its connection: with none free its body does not run,
/// and the caller's transaction goes on.
#[test]
fn a_transaction_apart_waits_for_a_connection_no_longer_than_asked() {
    let (mgr, _driver) = harness(PoolConfig {
        max: 3,
        acquire_timeout: Duration::from_secs(20),
        ..one_reserve()
    });
    let _clean = Clean(&mgr);
    let wait = Duration::from_millis(20);
    mgr.begin(None).expect("begin");
    let own = mgr.with_connection(conn_id).expect("the caller's");
    let apart = mgr
        .run_apart(wait, || mgr.with_connection(conn_id))
        .expect("one is free");
    assert_ne!(own, apart);
    let began = Instant::now();
    std::thread::scope(|scope| {
        let (taken, wait_taken) = std::sync::mpsc::channel();
        let (done, wait_done) = std::sync::mpsc::channel::<()>();
        let holder = mgr.clone();
        scope.spawn(move || {
            holder.with_connection(|_| {
                taken.send(()).expect("taken");
                wait_done.recv().expect("done");
                Ok(())
            })
        });
        wait_taken.recv().expect("the other connection is held");
        let mut ran = false;
        let err = mgr
            .run_apart(wait, || {
                ran = true;
                Ok(())
            })
            .expect_err("none is free");
        assert_eq!(
            crate::error::ErrorKind::of(&err),
            crate::error::ErrorKind::Unavailable,
            "{err}"
        );
        assert!(!ran);
        done.send(()).expect("done");
    });
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(mgr.with_connection(conn_id).expect("the caller's again"), own);
    mgr.commit().expect("commit");
}

#[test]
fn a_checkout_the_database_cannot_serve_is_unavailable() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("warm");
    driver.shared.fail_test.store(true, Ordering::SeqCst);
    driver.shared.fail_connect.store(true, Ordering::SeqCst);
    let err = mgr.with_connection(|_| Ok(())).expect_err("server down");
    assert!(err.to_string().contains("connection refused"), "{err}");
    assert_eq!(
        crate::error::ErrorKind::of(&err),
        crate::error::ErrorKind::Unavailable,
        "{err}"
    );
    assert_eq!(mgr.stats().ordinary_idle, 0);
    assert_eq!(mgr.stats().checked_out, 0);
}

#[test]
fn idle_connections_past_the_idle_time_close_down_to_min() {
    let config = PoolConfig {
        idle_timeout: Some(Duration::from_millis(30)),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("warm");
    std::thread::sleep(Duration::from_millis(60));
    mgr.with_connection(|_| Ok(())).expect("after idle");
    assert_eq!(driver.connects(), 2, "the stale client was closed and a new one opened");
    assert_eq!(mgr.stats().ordinary_idle, 1);

    let kept = PoolConfig {
        min: 1,
        idle_timeout: Some(Duration::from_millis(30)),
        ..small()
    };
    let (mgr, driver) = harness(kept);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("warm");
    std::thread::sleep(Duration::from_millis(60));
    mgr.with_connection(|_| Ok(())).expect("after idle");
    assert_eq!(driver.connects(), 1, "min keeps the one client");
}

#[test]
fn idle_checkout_runs_the_configured_test_query() {
    let config = PoolConfig {
        test_query: Some("SELECT 42".to_string()),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("connect");
    assert_eq!(driver.event_count("sql:SELECT 42"), 0);
    mgr.with_connection(|_| Ok(())).expect("reuse");
    assert_eq!(driver.event_count("sql:SELECT 42"), 1);
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);
}

#[test]
fn a_connection_returned_recently_skips_the_test_query() {
    let config = PoolConfig {
        test_after_idle: Duration::from_secs(60),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("connect");
    mgr.with_connection(|_| Ok(())).expect("reuse");
    assert_eq!(driver.connects(), 1);
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);

    let later = PoolConfig {
        test_after_idle: Duration::from_millis(20),
        ..small()
    };
    let (mgr, driver) = harness(later);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("connect");
    std::thread::sleep(Duration::from_millis(40));
    mgr.with_connection(|_| Ok(())).expect("reuse after the window");
    assert_eq!(driver.event_count("sql:SELECT 1"), 1);
}

/// A proxy or NAT that drops connections tells the client nothing until it writes, so a recently returned connection
/// can be dead too. Once one is found dead, the others that were idle by then are tested whatever their age.
#[test]
fn a_lost_connection_makes_the_recent_idle_ones_suspect() {
    let config = PoolConfig {
        test_after_idle: Duration::from_secs(60),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| mgr.with_connection(|_| Ok(())))
        .expect("two connections");
    assert_eq!(mgr.stats().ordinary_idle, 2);
    // The outer client (1) went back last, so it is handed out first. Its statement finds it dead.
    let err = mgr
        .with_connection(|_| -> Result<(), Error> {
            driver.close(1);
            Err(Error::new("connection reset"))
        })
        .expect_err("dead");
    assert!(err.to_string().contains("connection reset"), "{err}");
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);
    mgr.with_connection(|_| Ok(())).expect("the other, tested");
    assert_eq!(driver.event_count("sql:SELECT 1"), 1);
    // Once tested and returned, it is recent again.
    mgr.with_connection(|_| Ok(())).expect("untested");
    assert_eq!(driver.event_count("sql:SELECT 1"), 1);
}

#[test]
fn a_connection_handed_out_without_a_test_counts_as_checked_out() {
    let config = PoolConfig {
        test_after_idle: Duration::from_secs(60),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    mgr.with_connection(|_| Ok(())).expect("connect");
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(()))
        .expect("enlist the idle client untested");
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);
    assert_eq!(mgr.stats().checked_out, 1);
    assert_eq!(mgr.stats().checkouts, 2);
    mgr.commit().expect("commit");
    assert_eq!(mgr.stats().checked_out, 0);
    assert_eq!(mgr.stats().ordinary_idle, 1);
}

#[test]
fn a_closed_idle_connection_is_discarded_without_a_test_query() {
    let config = PoolConfig {
        test_after_idle: Duration::from_secs(60),
        ..small()
    };
    let (mgr, driver) = harness(config);
    let _clean = Clean(&mgr);
    let id = mgr.with_connection(conn_id).expect("connect");
    driver.close(id);
    mgr.with_connection(|_| Ok(())).expect("replace");
    assert_eq!(
        driver.connects(),
        2,
        "the closed client was dropped and a new one opened"
    );
    assert_eq!(driver.event_count("sql:SELECT 1"), 0);
}

#[test]
fn poll_deadline_marks_rollback_only_and_cancels() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(Some(Duration::ZERO)).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    mgr.poll_deadline().expect("poll");
    assert!(driver.any_cancelled());
    let blocked = mgr.with_connection(|_| Ok(())).expect_err("blocked");
    assert!(blocked.to_string().contains("rollback-only"), "{blocked}");
    let err = mgr.commit().expect_err("deadline commit");
    assert!(err.to_string().contains("deadline"), "{err}");
    assert_eq!(driver.event_count("rollback:"), 1);
    assert_eq!(driver.event_count("commit:"), 0);
}

/// A deadline cancel that stalls (its host does not answer) holds neither the other cancels already due nor the
/// timer's later passes (plans/archive/High-Level-Review.md HL-019).
#[test]
fn a_stalled_cancel_holds_neither_other_cancels_nor_later_passes() {
    let (first, first_driver) = harness(small());
    let (second, second_driver) = harness(small());
    let (third, third_driver) = harness(small());
    let _clean = (Clean(&first), Clean(&second), Clean(&third));
    first_driver.shared.stall_cancels.store(1, Ordering::SeqCst);
    assert!(first.begin(Some(Duration::from_millis(100))).expect("begin"));
    first.with_connection(|_| Ok(())).expect("enlist");
    assert!(second.begin(Some(Duration::from_millis(100))).expect("begin"));
    second.with_connection(|_| Ok(())).expect("enlist");
    assert!(
        eventually(|| first_driver.shared.stalled.load(Ordering::SeqCst) == 1),
        "the first cancel started"
    );
    assert!(eventually(|| second_driver.any_cancelled()), "the second cancel went");
    // a later pass, the first cancel still stalled
    assert!(third.begin(Some(Duration::from_millis(50))).expect("begin"));
    third.with_connection(|_| Ok(())).expect("enlist");
    assert!(eventually(|| third_driver.any_cancelled()), "a later pass cancelled");
    assert!(!first_driver.any_cancelled(), "still stalled");
    first_driver.shared.release.store(true, Ordering::SeqCst);
    assert!(eventually(|| first_driver.any_cancelled()));
}

/// A connection whose canceller the timer took is closed when its transaction ends, not handed to the next borrower,
/// whose statement the late cancel would otherwise stop (plans/archive/High-Level-Review.md HL-019).
#[test]
fn a_late_cancel_never_reaches_the_next_borrowers_statement() {
    let (mgr, driver) = harness(PoolConfig {
        min: 0,
        max: 1,
        reserve: 0,
        acquire_timeout: Duration::from_secs(2),
        test_after_idle: Duration::ZERO,
        ..Default::default()
    });
    let _clean = Clean(&mgr);
    driver.shared.stall_cancels.store(1, Ordering::SeqCst);
    assert!(mgr.begin(Some(Duration::from_millis(50))).expect("begin"));
    let first = mgr.with_connection(conn_id).expect("enlist");
    assert!(
        eventually(|| driver.shared.stalled.load(Ordering::SeqCst) == 1),
        "the cancel is on its way"
    );
    assert!(mgr.commit().expect_err("deadline").to_string().contains("deadline"));
    assert!(mgr.begin(None).expect("begin"));
    let second = mgr.with_connection(conn_id).expect("the next borrower");
    assert_ne!(first, second, "a new connection, not the one the cancel names");
    assert_eq!(driver.connects(), 2);
    driver.shared.release.store(true, Ordering::SeqCst);
    let cancels = driver.shared.cancels.lock().expect("cancels").clone();
    assert!(eventually(|| cancels[0].load(Ordering::SeqCst)));
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        !cancels[1].load(Ordering::SeqCst),
        "the late cancel reached only the closed connection"
    );
    mgr.commit().expect("commit");
    // an ordinary end returns its connection
    assert!(mgr.begin(None).expect("begin"));
    assert_eq!(mgr.with_connection(conn_id).expect("reuse"), second);
    mgr.commit().expect("commit");
    assert_eq!(driver.connects(), 2);
}

/// A connection joining a transaction gets a read timeout of the remaining time plus a margin, cleared when it goes
/// back to the pool.
#[test]
fn a_transaction_connection_reads_within_its_remaining_time_and_a_margin() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(Some(Duration::from_secs(5))).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    mgr.with_connection(|_| Ok(())).expect("again");
    mgr.commit().expect("commit");
    let timeouts = driver.shared.read_timeouts.lock().expect("read timeouts").clone();
    assert_eq!(timeouts.len(), 2, "{timeouts:?}");
    let armed = timeouts[0].expect("armed");
    assert!(
        armed > Duration::from_secs(15) && armed <= Duration::from_secs(20),
        "{armed:?}"
    );
    assert_eq!(timeouts[1], None);
}

#[test]
fn savepoint_forwards_and_errors_without_a_connection() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let missing = mgr.savepoint("s").expect_err("no conn");
    assert!(missing.to_string().contains("no connection enlisted"), "{missing}");
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    mgr.savepoint("s").expect("savepoint");
    mgr.rollback_to_savepoint("s").expect("rollback to");
    mgr.release_savepoint("s").expect("release");
    let events = driver.events().join(" ");
    assert!(events.contains("savepoint:s"), "{events}");
    assert!(events.contains("rollback_to:s"), "{events}");
    assert!(events.contains("release:s"), "{events}");
}

#[test]
fn open_stream_reuses_the_enlisted_connection() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|conn| conn.open_stream("stream", &[]))
        .expect("open");
    assert_eq!(driver.connects(), 1);
    mgr.with_connection(|conn| {
        assert!(conn.stream_open());
        Ok(())
    })
    .expect("reuse");
    assert_eq!(driver.connects(), 1);
    assert_eq!(mgr.stats().checkouts, 1);
    // a nested transaction runs on another connection while the stream waits on the parked one, as a Java cursor
    // waits while a requires-new service runs
    assert!(mgr.force_new(None).expect("force new beside the stream"));
    mgr.with_connection(|conn| {
        assert!(!conn.stream_open(), "the new frame has a connection of its own");
        Ok(())
    })
    .expect("nested");
    assert_eq!(driver.connects(), 2);
    // the commit resumes the frame it suspended
    mgr.commit().expect("commit nested");
    mgr.with_connection(|conn| {
        assert!(conn.stream_open(), "the stream is still open on the resumed frame");
        Ok(())
    })
    .expect("resumed");
}

#[test]
fn rollback_info_is_logged_on_commit() {
    let (mgr, _) = harness(small());
    let _clean = Clean(&mgr);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let subscriber = LogSubscriber(Arc::clone(&lines));
    tracing::subscriber::with_default(subscriber, || {
        assert!(mgr.begin(None).expect("begin"));
        mgr.set_rollback_only("boom-cause").expect("mark");
        let err = mgr.commit().expect_err("rollback commit");
        assert!(err.to_string().contains("rollback-only"), "{err}");
        assert!(err.to_string().contains("boom-cause"), "{err}");
    });
    let text = lines.lock().expect("lines").join("\n");
    assert!(text.contains("boom-cause"), "{text}");
    assert!(text.contains("callsite="), "{text}");
    assert!(text.contains("error="), "{text}");
}

#[test]
fn the_deadline_canceller_is_installed_once_per_frame() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    for _ in 0..5 {
        mgr.with_connection(|_| Ok(())).expect("statement");
    }
    assert_eq!(driver.shared.cancellers.load(Ordering::SeqCst), 1);
    mgr.commit().expect("commit");
    assert!(mgr.begin(None).expect("begin again"));
    mgr.with_connection(|_| Ok(())).expect("enlist again");
    mgr.with_connection(|_| Ok(())).expect("statement");
    assert_eq!(driver.shared.cancellers.load(Ordering::SeqCst), 2);
    mgr.commit().expect("commit again");
}

#[test]
fn deadline_timer_cancels_without_poll() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(Some(Duration::from_millis(80))).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    std::thread::sleep(Duration::from_millis(400));
    let blocked = mgr.with_connection(|_| Ok(())).expect_err("blocked");
    assert!(blocked.to_string().contains("rollback-only"), "{blocked}");
    assert!(blocked.to_string().contains("deadline"), "{blocked}");
    assert!(driver.any_cancelled());
    let err = mgr.commit().expect_err("deadline commit");
    assert!(err.to_string().contains("deadline"), "{err}");
}

#[test]
fn run_ignore_joins_ignore_suspend_suspends_and_cache_follows_the_attribute() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    // Nothing in place: ignore begins nothing.
    mgr.run(TransactionAttribute::Ignore, None, || {
        assert!(!mgr.in_transaction());
        Ok(())
    })
    .expect("ignore alone");
    assert!(mgr.begin(None).expect("begin"));
    let enlisted = mgr.with_connection(conn_id).expect("enlist");
    // In place: ignore runs inside it, on the same connection, as Java.
    mgr.run(TransactionAttribute::Ignore, None, || {
        assert!(mgr.in_transaction());
        assert_eq!(mgr.with_connection(conn_id)?, enlisted);
        Ok(())
    })
    .expect("ignore joins");
    mgr.run(TransactionAttribute::IgnoreSuspend, None, || {
        assert!(!mgr.in_transaction());
        assert!(!mgr.transaction_cache_active());
        Ok(())
    })
    .expect("ignore suspend");
    assert_eq!(mgr.with_connection(conn_id).expect("resumed"), enlisted);
    mgr.commit().expect("commit");

    // An error under ignore marks the transaction in place rollback-only.
    assert!(mgr.begin(None).expect("begin"));
    let failed = mgr.run(TransactionAttribute::Ignore, None, || -> Result<(), Error> {
        Err(Error::new("body failed"))
    });
    assert!(failed.is_err());
    let err = mgr.commit().expect_err("rollback-only commit");
    assert!(err.to_string().contains("body failed"), "{err}");

    mgr.run(TransactionAttribute::UseOrBegin, None, || {
        assert!(!mgr.transaction_cache_active());
        Ok(())
    })
    .expect("plain");
    mgr.run(TransactionAttribute::Cache, None, || {
        assert!(mgr.transaction_cache_active());
        Ok(())
    })
    .expect("cache");
    mgr.run(TransactionAttribute::ForceCache, None, || {
        assert!(mgr.transaction_cache_active());
        Ok(())
    })
    .expect("force cache");

    // use-transaction-cache="false" keeps it off even for the cache attribute.
    mgr.set_use_transaction_cache(false);
    mgr.run(TransactionAttribute::Cache, None, || {
        assert!(!mgr.transaction_cache_active());
        Ok(())
    })
    .expect("cache off");
    assert!(!mgr.in_transaction());
    assert!(driver.event_count("commit:") >= 1);
}

#[test]
fn run_rolls_back_a_begun_frame_when_the_body_panics() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = mgr.run(TransactionAttribute::UseOrBegin, None, || -> Result<(), Error> {
            mgr.with_connection(|_| Ok(()))?;
            panic!("service body failed");
        });
    }));
    assert!(outcome.is_err());
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(driver.event_count("rollback:"), 1);
}

#[test]
fn cache_attribute_on_a_joined_frame_keeps_the_cache_for_that_frame() {
    let (mgr, _) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    assert!(!mgr.transaction_cache_active());
    mgr.run(TransactionAttribute::Cache, None, || {
        assert!(mgr.transaction_cache_active());
        // A force-new frame has its own setting.
        mgr.run(TransactionAttribute::ForceNew, None, || {
            assert!(!mgr.transaction_cache_active());
            Ok(())
        })?;
        assert!(mgr.transaction_cache_active());
        Ok(())
    })
    .expect("cache");
    // As Java initTransactionCache: the cache stays on until this frame ends.
    assert!(mgr.transaction_cache_active());
    mgr.commit().expect("commit");
    assert!(mgr.begin(None).expect("next"));
    assert!(!mgr.transaction_cache_active());
    mgr.commit().expect("next commit");
}

#[test]
fn statement_timeout_is_sent_only_when_enabled() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(Some(Duration::from_secs(5))).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("plain");
    assert!(!driver.events().iter().any(|event| event.starts_with("timeout:")));
    mgr.commit().expect("commit");

    mgr.set_use_statement_timeout(true);
    assert!(mgr.begin(Some(Duration::from_secs(5))).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("limited");
    let timeouts: Vec<_> = driver
        .events()
        .into_iter()
        .filter(|event| event.starts_with("timeout:"))
        .collect();
    assert_eq!(timeouts.len(), 1, "{timeouts:?}");
    let ms: u128 = timeouts[0].trim_start_matches("timeout:").parse().expect("ms");
    assert!(ms > 1_000 && ms <= 5_000, "{ms}");
    mgr.with_connection(|_| Ok(())).expect("second statement");
    let armed = driver
        .events()
        .into_iter()
        .filter(|event| event.starts_with("timeout:"))
        .count();
    assert_eq!(armed, 1, "armed once per enlist");
    mgr.commit().expect("commit");
    let last = driver
        .events()
        .into_iter()
        .rfind(|event| event.starts_with("timeout:"))
        .expect("cleared");
    assert_eq!(last, "timeout:0", "returned connection has no timeout");
}

#[test]
fn lock_track_warns_only_for_overlapping_transactions() {
    let (mgr, _) = harness(small());
    let _clean = Clean(&mgr);
    mgr.set_use_lock_track(true);

    let sequential = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(LogSubscriber(Arc::clone(&sequential)), || {
        for _ in 0..2 {
            assert!(mgr.begin(None).expect("begin"));
            mgr.note_entity_lock("moqui.test.TestEntity", "T1");
            mgr.note_entity_lock("moqui.test.TestEntity", "T1");
            mgr.commit().expect("commit");
        }
    });
    let text = sequential.lock().expect("lines").join("\n");
    assert!(!text.contains("same entity primary key"), "{text}");

    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(LogSubscriber(Arc::clone(&lines)), || {
        assert!(mgr.begin(None).expect("begin"));
        mgr.note_entity_lock("moqui.test.TestEntity", "T1");
        let other = mgr.clone();
        let other_lines = Arc::clone(&lines);
        std::thread::spawn(move || {
            tracing::subscriber::with_default(LogSubscriber(other_lines), || {
                assert!(other.begin(None).expect("begin"));
                other.note_entity_lock("moqui.test.TestEntity", "T1");
                other.commit().expect("commit");
            });
        })
        .join()
        .expect("join");
        mgr.commit().expect("commit");
    });
    let text = lines.lock().expect("lines").join("\n");
    assert!(text.contains("same entity primary key"), "{text}");
}

#[test]
fn joined_rollback_marks_the_frame_rollback_only_and_gives_the_join_back() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("outer"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    assert!(!mgr.begin(None).expect("join"));
    mgr.rollback().expect("joined rollback");
    assert!(mgr.in_transaction(), "the owner's frame is still in place");
    assert_eq!(driver.event_count("rollback:"), 0);
    let err = mgr.commit().expect_err("owner commit");
    assert!(err.to_string().contains("rollback-only"), "{err}");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("rollback:"), 1);
    assert_eq!(driver.event_count("commit:"), 0);
}

#[test]
fn a_dropped_scope_rolls_back_or_poisons_and_a_committed_one_ends_its_frame() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    {
        let scope = mgr.scope(None).expect("scope");
        assert!(scope.began());
        mgr.with_connection(|_| Ok(())).expect("enlist");
    }
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("rollback:"), 1);

    let outer = mgr.scope(None).expect("outer");
    mgr.with_connection(|_| Ok(())).expect("enlist");
    let joined = mgr.scope(None).expect("joined");
    assert!(!joined.began());
    joined.commit().expect("joined commit");
    assert!(mgr.in_transaction());
    {
        let _dropped = mgr.scope(None).expect("joined again");
    }
    assert!(mgr.in_transaction(), "a dropped joined scope only gives its join back");
    let err = outer.commit().expect_err("poisoned");
    assert!(err.to_string().contains("rollback-only"), "{err}");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 0);

    let scope = mgr.scope(None).expect("again");
    mgr.with_connection(|_| Ok(())).expect("enlist");
    scope.commit().expect("commit");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 1);
}

#[test]
fn run_rolls_back_when_the_body_leaves_a_join_open() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let result = mgr.run(TransactionAttribute::UseOrBegin, None, || {
        mgr.with_connection(|_| Ok(()))?;
        // A joined begin the body never ends.
        assert!(!mgr.begin(None)?);
        Ok(())
    });
    let err = result.expect_err("out of order");
    assert!(err.to_string().contains("rollback-only"), "{err}");
    assert!(!mgr.in_transaction(), "no frame is left behind");
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(driver.event_count("rollback:"), 1);
}

#[test]
fn run_rolls_back_a_frame_the_body_began_and_left_open() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let result = mgr.run(TransactionAttribute::UseOrBegin, None, || {
        mgr.with_connection(|_| Ok(()))?;
        assert!(mgr.force_new(None)?);
        mgr.with_connection(|_| Ok(()))?;
        Ok(())
    });
    assert!(result.is_err());
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(driver.event_count("rollback:"), 2);
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.stats().checked_out, 0);
}

#[test]
fn ignore_suspend_stays_suspended_after_a_nested_transaction() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("outer"));
    let outer = mgr.with_connection(conn_id).expect("outer conn");
    mgr.run(TransactionAttribute::IgnoreSuspend, None, || {
        mgr.run(TransactionAttribute::UseOrBegin, None, || {
            mgr.with_connection(|_| Ok(()))
        })?;
        assert!(!mgr.in_transaction(), "the outer transaction stays suspended");
        assert_eq!(mgr.stats().parked, 1);
        let direct = mgr.with_connection(|conn| {
            conn.execute("direct", &[])?;
            conn_id(conn)
        })?;
        assert_ne!(direct, outer, "the direct write does not join the outer transaction");
        mgr.run(TransactionAttribute::ForceNew, None, || mgr.with_connection(|_| Ok(())))?;
        assert!(!mgr.in_transaction());
        Ok(())
    })
    .expect("ignore suspend");
    assert!(mgr.in_transaction(), "resumed at the end");
    assert_eq!(mgr.stats().parked, 0);
    assert_eq!(mgr.with_connection(conn_id).expect("resumed"), outer);
    mgr.commit().expect("outer commit");
    assert_eq!(driver.event_count("commit:"), 3);
}

#[test]
fn a_panicking_commit_hook_rolls_back_and_ends_the_frame() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    let token = mgr.frame_token().expect("token");
    mgr.on_cache_flush(|_| panic!("flush hook failed")).expect("hook");
    let err = mgr.commit().expect_err("hook panic");
    assert!(err.to_string().contains("flush hook failed"), "{err}");
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("rollback:"), 1);
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(mgr.stats().checked_out, 0);
    assert!(!super::manager::deadline_registered(token));
}

#[test]
fn a_panicking_after_commit_hook_does_not_skip_the_rest() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    assert!(mgr.begin(None).expect("begin"));
    mgr.with_connection(|_| Ok(())).expect("enlist");
    mgr.on_commit(|| panic!("after-commit hook failed")).expect("hook");
    let counter = ran.clone();
    mgr.on_commit(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    })
    .expect("hook");
    mgr.commit()
        .expect("the commit succeeded, whatever a hook after it does");
    assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!mgr.in_transaction());
    assert_eq!(driver.event_count("commit:"), 1);
}

#[test]
fn deadline_slots_leave_with_their_frames() {
    let (mgr, _) = harness(small());
    let _clean = Clean(&mgr);
    assert!(mgr.begin(None).expect("begin"));
    let token = mgr.frame_token().expect("token");
    assert!(super::manager::deadline_registered(token));
    mgr.commit().expect("commit");
    assert!(!super::manager::deadline_registered(token));

    // A thread that ends with its frame still on the stack.
    let other = mgr.clone();
    let token = std::thread::spawn(move || {
        assert!(other.begin(None).expect("begin"));
        other.frame_token().expect("token")
    })
    .join()
    .expect("join");
    assert!(!super::manager::deadline_registered(token));
}

/// Two linked managers, `content` first in commit order and `default` last, on drivers that share one event log, so
/// the order of statements across the two shows. Connection ids are distinct across both.
fn linked_pair() -> (TransactionManager, TransactionManager, Arc<FakeDriver>) {
    let driver = FakeDriver::new();
    let other = Arc::new(FakeDriver {
        shared: Arc::clone(&driver.shared),
    });
    let content = TransactionManager::new(Arc::clone(&driver) as Arc<dyn DbDriver>, small()).expect("pool");
    let default = TransactionManager::new(other as Arc<dyn DbDriver>, small()).expect("pool");
    TransactionManager::link(&[content.clone(), default.clone()]);
    (content, default, driver)
}

#[test]
fn linked_managers_begin_together_and_commit_in_link_order() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    assert!(content.in_transaction() && default.in_transaction());
    assert_eq!(driver.connects(), 0);
    let content_id = content.with_connection(conn_id).expect("content write");
    let default_id = default.with_connection(conn_id).expect("default write");
    default.commit().expect("commit");
    let events = driver.events();
    assert!(position(&events, &format!("commit:{content_id}")) < position(&events, &format!("commit:{default_id}")));
    assert!(!content.in_transaction() && !default.in_transaction());
    assert_eq!(content.stats().checked_out + default.stats().checked_out, 0);
}

#[test]
fn a_linked_manager_the_transaction_does_not_touch_checks_out_nothing() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    default
        .with_connection(|conn| conn.execute("business", &[]))
        .expect("write");
    default.commit().expect("commit");
    assert_eq!(driver.connects(), 1);
    assert_eq!(content.stats().checkouts, 0);
    assert_eq!(driver.event_count("commit:"), 1);
}

#[test]
fn a_rollback_on_either_linked_manager_rolls_back_both() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(content.begin(None).expect("begin on the content manager"));
    let content_id = content.with_connection(conn_id).expect("content write");
    let default_id = default.with_connection(conn_id).expect("default write");
    content.rollback().expect("rollback");
    let events = driver.events();
    assert!(events.contains(&format!("rollback:{content_id}")));
    assert!(events.contains(&format!("rollback:{default_id}")));
    assert_eq!(driver.event_count("commit:"), 0);
    assert!(!content.in_transaction() && !default.in_transaction());
}

#[test]
fn a_failed_statement_on_a_linked_manager_rolls_back_all_of_them() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    let default_id = default.with_connection(conn_id).expect("default write");
    driver
        .shared
        .fail_at
        .store(driver.shared.statements.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
    content
        .with_connection(|conn| conn.execute("content write", &[]))
        .expect_err("the content statement fails");
    assert!(
        default.is_rollback_only(),
        "the default manager sees the linked frame's mark"
    );
    default
        .with_connection(|conn| conn.execute("after", &[]))
        .expect_err("a statement after the mark fails, as on one database");
    let err = default.commit().expect_err("commit rolls back");
    assert!(err.to_string().contains("rollback-only"), "{err}");
    assert!(driver.events().contains(&format!("rollback:{default_id}")));
    assert_eq!(driver.event_count("commit:"), 0);
    assert!(!content.in_transaction() && !default.in_transaction());
}

#[test]
fn a_failed_commit_on_a_linked_manager_rolls_back_the_ones_after_it() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    let content_id = content.with_connection(conn_id).expect("content write");
    let default_id = default.with_connection(conn_id).expect("default write");
    content
        .on_cache_flush(|_| Err(Error::new("flush failed")))
        .expect("hook");
    let rolled_back = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&rolled_back);
    default
        .on_rollback(move || flag.store(true, Ordering::SeqCst))
        .expect("hook");
    default.commit().expect_err("the content commit fails");
    let events = driver.events();
    assert!(events.contains(&format!("rollback:{content_id}")));
    assert!(events.contains(&format!("rollback:{default_id}")));
    assert_eq!(driver.event_count("commit:"), 0);
    assert!(rolled_back.load(Ordering::SeqCst));
    assert!(!content.in_transaction() && !default.in_transaction());
}

#[test]
fn linked_managers_join_force_new_and_resume_together() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    default
        .run(TransactionAttribute::UseOrBegin, None, || {
            let outer_content = content.with_connection(conn_id)?;
            let outer_default = default.with_connection(conn_id)?;
            // a begin on the other manager joins
            assert!(!content.begin(None)?);
            content.commit()?;
            assert!(content.in_transaction() && default.in_transaction());
            content.run(TransactionAttribute::ForceNew, None, || {
                assert_eq!(content.stats().parked, 1);
                assert_eq!(default.stats().parked, 1);
                assert_ne!(default.with_connection(conn_id)?, outer_default);
                assert_ne!(content.with_connection(conn_id)?, outer_content);
                Ok(())
            })?;
            assert_eq!(content.stats().parked + default.stats().parked, 0);
            assert_eq!(content.with_connection(conn_id)?, outer_content);
            assert_eq!(default.with_connection(conn_id)?, outer_default);
            Ok(())
        })
        .expect("nested");
    assert_eq!(driver.event_count("commit:"), 4);
    assert!(!content.in_transaction() && !default.in_transaction());
}

#[test]
fn after_hooks_run_once_every_linked_frame_has_ended() {
    let (content, default, _driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    content
        .with_connection(|conn| conn.execute("content write", &[]))
        .expect("write");
    default
        .with_connection(|conn| conn.execute("default write", &[]))
        .expect("write");
    let seen = Arc::new(Mutex::new(None));
    let (record, other) = (Arc::clone(&seen), default.clone());
    content
        .on_commit(move || *record.lock().expect("seen") = Some(other.in_transaction()))
        .expect("hook");
    default.commit().expect("commit");
    assert_eq!(*seen.lock().expect("seen"), Some(false));
}

#[test]
fn rollback_all_in_thread_ends_the_linked_frames() {
    let (content, default, driver) = linked_pair();
    assert!(default.begin(None).expect("outer"));
    content
        .with_connection(|conn| conn.execute("content write", &[]))
        .expect("write");
    assert!(content.force_new(None).expect("force new"));
    default.rollback_all_in_thread().expect("cleanup");
    assert!(!content.in_transaction() && !default.in_transaction());
    assert_eq!(driver.event_count("commit:"), 0);
    assert_eq!(content.stats().parked + content.stats().checked_out, 0);
    content.rollback_all_in_thread().expect("nothing left");
}

#[test]
fn link_with_one_member_unlinks() {
    let (content, default, _driver) = linked_pair();
    assert_eq!(content.linked().len(), 1);
    assert!(content.linked()[0].shares_stack(&default));
    TransactionManager::link(&[content.clone(), content.clone()]);
    assert!(content.linked().is_empty());
    let _clean = (Clean(&default), Clean(&content));
    assert!(content.begin(None).expect("begin"));
    assert!(!default.in_transaction());
    content.commit().expect("commit");
}

#[test]
fn finish_deferred_waits_on_each_linked_connection() {
    let (content, default, driver) = linked_pair();
    let _clean = (Clean(&default), Clean(&content));
    assert!(default.begin(None).expect("begin"));
    let content_id = content.with_connection(conn_id).expect("content write");
    let default_id = default.with_connection(conn_id).expect("default write");
    default.finish_deferred().expect("finish");
    let events = driver.events();
    assert!(events.contains(&format!("finish:{content_id}")), "{events:?}");
    assert!(events.contains(&format!("finish:{default_id}")), "{events:?}");
    default.commit().expect("commit");
}

/// plans/archive/High-Level-Review.md HL-003: a connection that comes back with a stream open is not handed to the next
/// borrower, who would read the old cursor's rows.
#[test]
fn a_connection_returned_with_an_open_stream_is_discarded() {
    let (mgr, driver) = harness(small());
    let _clean = Clean(&mgr);
    mgr.with_connection(|conn| conn.open_stream("stream", &[]))
        .expect("open");
    mgr.with_connection(|conn| {
        assert!(!conn.stream_open(), "the next borrower gets a fresh connection");
        Ok(())
    })
    .expect("borrow");
    assert_eq!(driver.connects(), 2);
}
