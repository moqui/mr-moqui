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

//! One pool. Another database is another instance.
//!
//! Ordinary checkout never takes a reserve connection. It waits only when an ordinary connection
//! might be returned: one checked out, or one another checkout is opening or testing. If the only
//! idle connections are reserve and no ordinary connection can be opened or returned, it fails
//! without using [`PoolConfig::acquire_timeout`].
//! A parked client counts against `max`.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, wait_timeout};

use crate::driver::{application_name, application_name_generation, DbCancel, DbConnection, DbDriver, DbRow};

/// The idle-connection checkout test when the conf names none.
pub const DEFAULT_TEST_QUERY: &str = "SELECT 1";

/// Datasource pool settings. `reserve` sits inside `max`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolConfig {
    pub min: u32,
    pub max: u32,
    pub reserve: u32,
    /// `pool-time-wait`. Zero does not wait.
    pub acquire_timeout: Duration,
    /// `pool-time-idle`: an idle connection past this is closed at the next checkout or return,
    /// while more than `min` are open. `None` keeps idle connections.
    pub idle_timeout: Option<Duration>,
    /// Idle-connection test: `pool-test-query`, else the database's `default-test-query`.
    /// `None` is [`DEFAULT_TEST_QUERY`]. Newly connected clients need no test.
    pub test_query: Option<String>,
    /// An idle connection younger than this is handed out without the test query. Zero tests every reuse.
    /// A client [`DbConnection::is_closed`] already reports is discarded either way.
    pub test_after_idle: Duration,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            min: 5,
            max: 50,
            reserve: 8,
            acquire_timeout: Duration::from_secs(30),
            idle_timeout: None,
            test_query: None,
            test_after_idle: Duration::from_secs(1),
        }
    }
}

impl PoolConfig {
    fn test_sql(&self) -> &str {
        self.test_query
            .as_deref()
            .filter(|sql| !sql.trim().is_empty())
            .unwrap_or(DEFAULT_TEST_QUERY)
    }
}

/// Checked-out, parked, waiting, and idle counts. `checkouts` counts successful checkouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolStats {
    pub checked_out: u32,
    pub parked: u32,
    pub waiting: u32,
    pub ordinary_idle: u32,
    pub reserve_idle: u32,
    pub checkouts: u64,
}

/// Running totals of how checkouts waited, for measuring admission under load (`plans/archive/High-Level-Review.md` HL-022).
/// Every return or loss of a connection wakes all waiters; `woken` adds up how many each time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolCounters {
    /// Wakeups sent: a connection returned, discarded, or a connect or test that failed.
    pub notifies: u64,
    /// Waiters those wakeups reached, the waiters at each one added up.
    pub woken: u64,
    /// Times a checkout began to wait, a waiter woken with nothing to take counted again.
    pub waits: u64,
    /// Checkouts that waited at least once before they got a connection.
    pub waited_checkouts: u64,
    /// The most ordinary connections checked out or parked at once.
    pub ordinary_high: u32,
    /// The most reserve connections checked out at once.
    pub reserve_high: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Ordinary,
    Reserve,
}

struct State {
    ordinary_idle: Vec<Tracked>,
    reserve_idle: Vec<Tracked>,
    ordinary_out: u32,
    reserve_out: u32,
    parked: u32,
    waiting: u32,
    creating_ordinary: u32,
    creating_reserve: u32,
    testing_ordinary: u32,
    testing_reserve: u32,
    checkouts: u64,
    counters: PoolCounters,
    /// When a connection was last found dead (its server restarted, or a proxy or NAT dropped it). Every connection
    /// that went idle before then is tested before it is handed out, however recently: the others are likely dead too.
    lost_at: Option<Instant>,
}

impl State {
    fn total(&self) -> u32 {
        self.ordinary_idle.len() as u32
            + self.reserve_idle.len() as u32
            + self.ordinary_out
            + self.reserve_out
            + self.parked
            + self.creating_ordinary
            + self.creating_reserve
            + self.testing_ordinary
            + self.testing_reserve
    }

    fn ordinary_live(&self) -> u32 {
        self.ordinary_idle.len() as u32
            + self.ordinary_out
            + self.parked
            + self.creating_ordinary
            + self.testing_ordinary
    }

    fn reserve_live(&self) -> u32 {
        self.reserve_idle.len() as u32 + self.reserve_out + self.creating_reserve + self.testing_reserve
    }

    fn checked_out(&self) -> u32 {
        self.ordinary_out + self.reserve_out
    }

    /// Counts a wakeup of every waiter, sent once the lock is released.
    fn note_wake(&mut self) {
        self.counters.notifies += 1;
        self.counters.woken += u64::from(self.waiting);
    }
}

struct Inner {
    driver: Arc<dyn DbDriver>,
    config: PoolConfig,
    state: Mutex<State>,
    available: Condvar,
}

/// Shared pool. `connect` runs on checkout, not on construction.
#[derive(Clone)]
pub struct Pool {
    inner: Arc<Inner>,
}

enum Step {
    /// Idle long enough to run the test query, or the only way this pool checks a reused client.
    Test(Tracked),
    /// Returned recently and still open. No test query.
    Ready(Tracked),
    Connect,
    Wait,
    Fail(Error),
}

pub(super) struct PooledConn {
    tracked: Option<Tracked>,
    pool: Arc<Inner>,
    class: Class,
    parked: bool,
    discard: bool,
    /// The discarded client was dead: the others of the pool are suspect.
    lost: bool,
    timeout_armed: bool,
    read_timeout_armed: bool,
}

struct Tracked {
    conn: Box<dyn DbConnection>,
    in_tx: bool,
    /// When it last went back on an idle list.
    idle_since: Instant,
    /// The [`application_name_generation`] this session's name is from.
    name_generation: u64,
}

impl Tracked {
    /// `name_generation` is the one before the driver connected, which sent the name of then.
    fn new(conn: Box<dyn DbConnection>, name_generation: u64) -> Self {
        Self {
            conn,
            in_tx: false,
            idle_since: Instant::now(),
            name_generation,
        }
    }

    /// Give the server the process's application name when it changed since this session last did (a session opened
    /// before core knew the instance id). A failure is logged and the session used as it is.
    fn refresh_name(&mut self) {
        let generation = application_name_generation();
        if self.name_generation == generation {
            return;
        }
        self.name_generation = generation;
        if let Some(name) = application_name() {
            if let Err(err) = self.conn.set_application_name(&name) {
                tracing::warn!(error = %err, "Could not set the application name of a database session");
            }
        }
    }
}

/// Run a statement on a pooled connection, noting its shape for the census (plans/archive/Profiling3.md M2).
fn noted<T>(
    sql: &str,
    params: &[Value],
    kind: impl FnOnce() -> super::shapes::Kind,
    rows: impl FnOnce(&T) -> u64,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    if !super::shapes::enabled() {
        return body();
    }
    let before = crate::driver::thread_round_trips();
    let result = body();
    let waited = crate::driver::thread_round_trips() > before;
    let count = result.as_ref().map_or(0, rows);
    super::shapes::note(sql, params, kind(), waited, count);
    result
}

impl DbConnection for Tracked {
    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<u64, Error> {
        noted(
            sql,
            params,
            || super::shapes::Kind::of_sql(sql),
            |n| *n,
            || self.conn.execute(sql, params),
        )
    }

    fn execute_deferred(&mut self, sql: &str, params: Vec<Value>, zero_rows: Option<String>) -> Result<(), Error> {
        if super::shapes::enabled() {
            super::shapes::note(sql, &params, super::shapes::Kind::WriteSent, false, 0);
        }
        self.conn.execute_deferred(sql, params, zero_rows)
    }

    fn execute_deferred_update(&mut self, sql: &str, params: Vec<Value>, missing: String) -> Result<(), Error> {
        if super::shapes::enabled() {
            super::shapes::note(sql, &params, super::shapes::Kind::WriteSent, false, 0);
        }
        self.conn.execute_deferred_update(sql, params, missing)
    }

    fn execute_deferred_row(&mut self, sql: &str, params: Vec<Value>, key: u64) -> Result<(), Error> {
        if super::shapes::enabled() {
            super::shapes::note(sql, &params, super::shapes::Kind::WriteSent, false, 0);
        }
        self.conn.execute_deferred_row(sql, params, key)
    }

    fn finish_deferred(&mut self) -> Result<(), Error> {
        self.conn.finish_deferred()
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        let rows = |rows: &Vec<DbRow>| rows.len() as u64;
        noted(
            sql,
            params,
            || super::shapes::Kind::of_sql(sql),
            rows,
            || self.conn.query(sql, params),
        )
    }

    fn query_once(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        let rows = |rows: &Vec<DbRow>| rows.len() as u64;
        noted(
            sql,
            params,
            || super::shapes::Kind::of_sql(sql),
            rows,
            || self.conn.query_once(sql, params),
        )
    }

    fn open_stream(&mut self, sql: &str, params: &[Value]) -> Result<(), Error> {
        noted(
            sql,
            params,
            || super::shapes::Kind::Stream,
            |()| 0,
            || self.conn.open_stream(sql, params),
        )
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        self.conn.next_row()
    }

    fn close_stream(&mut self) -> Result<(), Error> {
        self.conn.close_stream()
    }

    fn stream_open(&self) -> bool {
        self.conn.stream_open()
    }

    fn is_closed(&self) -> bool {
        self.conn.is_closed()
    }

    fn begin(&mut self) -> Result<(), Error> {
        noted(
            "BEGIN",
            &[],
            || super::shapes::Kind::Begin,
            |()| 0,
            || self.conn.begin(),
        )?;
        self.in_tx = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<(), Error> {
        noted(
            "COMMIT",
            &[],
            || super::shapes::Kind::Commit,
            |()| 0,
            || self.conn.commit(),
        )?;
        self.in_tx = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), Error> {
        noted(
            "ROLLBACK",
            &[],
            || super::shapes::Kind::Rollback,
            |()| 0,
            || self.conn.rollback(),
        )?;
        self.in_tx = false;
        Ok(())
    }

    fn savepoint(&mut self, name: &str) -> Result<(), Error> {
        if !super::shapes::enabled() {
            return self.conn.savepoint(name);
        }
        noted(
            &format!("SAVEPOINT {name}"),
            &[],
            || super::shapes::Kind::Savepoint,
            |()| 0,
            || self.conn.savepoint(name),
        )
    }

    fn savepoint_behind(&mut self, name: &str) -> Result<(), Error> {
        if !super::shapes::enabled() {
            return self.conn.savepoint_behind(name);
        }
        noted(
            &format!("SAVEPOINT {name}"),
            &[],
            || super::shapes::Kind::Savepoint,
            |()| 0,
            || self.conn.savepoint_behind(name),
        )
    }

    fn rollback_to_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.conn.rollback_to_savepoint(name)
    }

    fn release_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.conn.release_savepoint(name)
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        self.conn.canceller()
    }

    fn backend_id(&self) -> Option<i64> {
        self.conn.backend_id()
    }

    fn set_transaction_read_only(&mut self) -> Result<(), Error> {
        self.conn.set_transaction_read_only()
    }

    fn set_application_name(&mut self, name: &str) -> Result<(), Error> {
        self.conn.set_application_name(name)
    }

    fn returns_rows(&mut self, sql: &str) -> Result<Option<bool>, Error> {
        self.conn.returns_rows(sql)
    }

    fn set_statement_timeout(&mut self, remaining: Option<std::time::Duration>) -> Result<(), Error> {
        self.conn.set_statement_timeout(remaining)
    }

    fn set_read_timeout(&mut self, timeout: Option<std::time::Duration>) -> Result<(), Error> {
        self.conn.set_read_timeout(timeout)
    }
}

impl Pool {
    pub fn new(driver: Arc<dyn DbDriver>, config: PoolConfig) -> Result<Self, Error> {
        if config.max == 0 {
            return Err(Error::new("pool max must be greater than 0"));
        }
        if config.min > config.max {
            return Err(Error::new(format!(
                "pool min {} is greater than max {}",
                config.min, config.max
            )));
        }
        if config.reserve > config.max {
            return Err(Error::new(format!(
                "pool reserve {} is greater than max {}",
                config.reserve, config.max
            )));
        }
        Ok(Self {
            inner: Arc::new(Inner {
                driver,
                config,
                state: Mutex::new(State {
                    ordinary_idle: Vec::new(),
                    reserve_idle: Vec::new(),
                    ordinary_out: 0,
                    reserve_out: 0,
                    parked: 0,
                    waiting: 0,
                    creating_ordinary: 0,
                    creating_reserve: 0,
                    testing_ordinary: 0,
                    testing_reserve: 0,
                    checkouts: 0,
                    counters: PoolCounters::default(),
                    lost_at: None,
                }),
                available: Condvar::new(),
            }),
        })
    }

    pub fn config(&self) -> PoolConfig {
        self.inner.config.clone()
    }

    /// Errors when `(request_cap + service_cap) * 2 > max - reserve`.
    pub fn check_caps(&self, request_cap: u32, service_cap: u32) -> Result<(), Error> {
        self.check_caps_with(request_cap, service_cap, 0)
    }

    /// The connections left of `max - reserve` once `(request_cap + service_cap) * 2` are counted.
    pub fn spare_connections(&self, request_cap: u32, service_cap: u32) -> u32 {
        let demand = (u64::from(request_cap) + u64::from(service_cap)) * 2;
        let room = u64::from(self.inner.config.max - self.inner.config.reserve);
        u32::try_from(room.saturating_sub(demand)).unwrap_or(u32::MAX)
    }

    /// The workers more, each with a transaction at a time beside one it suspends and none while it waits for something
    /// else (a model's answer), that the pool serves beside the request and service workers: as many as leave a
    /// connection when every one of them holds its first and waits for its second. So somebody always goes on and gives
    /// its own back, though all may have to wait for a moment when all are busy at once.
    pub fn waiting_workers(&self, request_cap: u32, service_cap: u32) -> u32 {
        let firsts = u64::from(request_cap) + u64::from(service_cap) + 1;
        let room = u64::from(self.inner.config.max - self.inner.config.reserve);
        u32::try_from(room.saturating_sub(firsts)).unwrap_or(u32::MAX)
    }

    /// [`Self::check_caps`] with `single` more workers that hold one connection each: the agent pool's step jobs, which
    /// open only short transactions of their own and none across a model call.
    pub fn check_caps_with(&self, request_cap: u32, service_cap: u32, single: u32) -> Result<(), Error> {
        let demand = (u64::from(request_cap) + u64::from(service_cap)) * 2 + u64::from(single);
        let room = u64::from(self.inner.config.max - self.inner.config.reserve);
        if demand > room {
            let plus = if single > 0 {
                format!(" + {single}")
            } else {
                String::new()
            };
            return Err(Error::new(format!(
                "transaction caps exceed pool: ({request_cap} + {service_cap}) * 2{plus} = {demand} > max - reserve = {room}"
            )));
        }
        Ok(())
    }

    /// The configured `max`: every connection, the reserve among them.
    pub fn max(&self) -> u32 {
        self.inner.config.max
    }

    pub fn stats(&self) -> PoolStats {
        let state = lock(&self.inner.state);
        PoolStats {
            checked_out: state.checked_out(),
            parked: state.parked,
            waiting: state.waiting,
            ordinary_idle: state.ordinary_idle.len() as u32,
            reserve_idle: state.reserve_idle.len() as u32,
            checkouts: state.checkouts,
        }
    }

    /// The wait and wakeup totals since the pool was made.
    pub fn counters(&self) -> PoolCounters {
        lock(&self.inner.state).counters
    }

    pub(super) fn checkout_ordinary(&self) -> Result<PooledConn, Error> {
        self.acquire(Class::Ordinary, None)
    }

    /// [`Self::checkout_ordinary`], waiting no longer than `within` for a connection to come back.
    pub(super) fn checkout_ordinary_within(&self, within: Duration) -> Result<PooledConn, Error> {
        self.acquire(Class::Ordinary, Some(within))
    }

    pub(super) fn checkout_reserve(&self) -> Result<PooledConn, Error> {
        if self.inner.config.reserve == 0 {
            return Err(Error::new("pool has no reserve connections"));
        }
        self.acquire(Class::Reserve, None)
    }

    /// A failed test drops its connection. Once as many have failed as were idle when the checkout began (a server
    /// restart leaves every idle connection dead), the idle list is passed over for a new connection.
    fn acquire(&self, class: Class, within: Option<Duration>) -> Result<PooledConn, Error> {
        let configured = self.inner.config.acquire_timeout;
        let timeout = within.map_or(configured, |within| within.min(configured));
        let mut failures = 0usize;
        let mut budget: Option<usize> = None;
        let mut failed_test: Option<Error> = None;
        let started = Instant::now();
        let mut waited = false;
        let result = loop {
            let (step, expired, notified) = {
                let mut state = lock(&self.inner.state);
                let mut expired = self.take_expired(&mut state);
                if budget.is_none() {
                    budget = Some(idle_len(&state, class));
                }
                let allowed = budget.unwrap_or(0);
                let skip_idle = allowed > 0 && failures >= allowed;
                let step = decide(&mut state, class, &self.inner.config, skip_idle, &mut expired);
                (step, expired, state.counters.notifies)
            };
            drop(expired);
            match step {
                Step::Ready(tracked) => break Ok(self.wrap(tracked, class)),
                Step::Test(tracked) => {
                    let in_flight = InFlight::new(&self.inner, class, true);
                    let tested = test_connection(tracked, self.inner.config.test_sql());
                    in_flight.disarm();
                    match tested {
                        Ok(tracked) => {
                            self.finish_test(class, true);
                            break Ok(self.wrap(tracked, class));
                        }
                        Err((tracked, err)) => {
                            self.finish_test(class, false);
                            drop(tracked);
                            failures += 1;
                            failed_test = Some(err);
                        }
                    }
                }
                Step::Connect => {
                    let in_flight = InFlight::new(&self.inner, class, false);
                    let name_generation = application_name_generation();
                    let connected = self.inner.driver.connect();
                    let tracked = match connected {
                        Ok(conn) => Tracked::new(conn, name_generation),
                        Err(err) => {
                            in_flight.disarm();
                            self.mark_creating(class, false);
                            self.inner.available.notify_all();
                            break Err(unavailable(err));
                        }
                    };
                    in_flight.disarm();
                    // A successful connect already established a live session. Let the caller's
                    // metadata query or application work be its first SQL, as on Java startup.
                    self.finish_create(class);
                    break Ok(self.wrap(tracked, class));
                }
                Step::Wait => {
                    waited = true;
                    #[cfg(test)]
                    if let Some(hook) = BEFORE_WAIT.with(std::cell::Cell::take) {
                        hook();
                    }
                    if !self.wait_for_return(started, timeout, notified).map_err(unavailable)? {
                        break Err(unavailable(Error::new("timed out waiting for a connection")));
                    }
                }
                Step::Fail(err) => break Err(unavailable(failed_test.take().unwrap_or(err))),
            }
        };
        if waited && result.is_ok() {
            lock(&self.inner.state).counters.waited_checkouts += 1;
        }
        result
    }

    /// Waits for any return, loss or failed connect: every one wakes all waiters, and whoever takes the lock first
    /// gets the connection, so a newer checkout can pass an older waiter. A pool sized by the startup check rarely
    /// waits, and then this costs nothing; over-committed, it woke about 12 waiters per returned connection and passed
    /// 64% of them (`transaction::load_tests`, HL-022). A fair pool, if over-commit proves common, would keep a FIFO of
    /// waiter tickets per class and hand a returned connection to the head ticket under the lock. A discard, failed
    /// test or failed connect (the HL-019 late-cancel and open-stream discards go through `discard_hold`) frees room
    /// to open a connection rather than an idle one, so it must pass the head ticket the right to connect, or that
    /// waiter sleeps to its deadline. A waiter that times out takes its ticket out, and if it was handed something as
    /// it timed out, passes that on to the next ticket.
    ///
    /// `notified` is the pool's wakeup count when the checkout decided to wait, read under that lock hold: a wakeup
    /// sent since (a return, or the failed connect of the only connection being opened, between that lock hold and
    /// this one) reached no waiter, so the checkout looks again at once instead of sleeping to its deadline. Every
    /// `notify_all` follows a [`State::note_wake`] under the lock.
    fn wait_for_return(&self, started: Instant, timeout: Duration, notified: u64) -> Result<bool, Error> {
        if timeout.is_zero() {
            return Ok(false);
        }
        if super::manager::single_threaded() {
            return Err(Error::new(
                "no connection is free, and no other thread can return one (inline executor)",
            ));
        }
        let deadline = started + timeout;
        let now = Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        let wait_started = Instant::now();
        {
            let mut state = lock(&self.inner.state);
            if state.counters.notifies != notified {
                return Ok(true);
            }
            state.waiting += 1;
            state.counters.waits += 1;
            publish(&state, Duration::ZERO);
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                state.waiting = state.waiting.saturating_sub(1);
                publish(&state, wait_started.elapsed());
                return Ok(false);
            }
            let (mut state, result) = wait_timeout(&self.inner.available, state, remaining);
            state.waiting = state.waiting.saturating_sub(1);
            publish(&state, wait_started.elapsed());
            if result.timed_out() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn wrap(&self, mut tracked: Tracked, class: Class) -> PooledConn {
        tracked.refresh_name();
        PooledConn {
            tracked: Some(tracked),
            pool: Arc::clone(&self.inner),
            class,
            parked: false,
            discard: false,
            lost: false,
            timeout_armed: false,
            read_timeout_armed: false,
        }
    }

    pub(super) fn park(&self, conn: &mut PooledConn) {
        if conn.parked || conn.class != Class::Ordinary {
            return;
        }
        let mut state = lock(&self.inner.state);
        state.ordinary_out = state.ordinary_out.saturating_sub(1);
        state.parked += 1;
        conn.parked = true;
        publish(&state, Duration::ZERO);
    }

    pub(super) fn unpark(&self, conn: &mut PooledConn) {
        if !conn.parked {
            return;
        }
        let mut state = lock(&self.inner.state);
        state.parked = state.parked.saturating_sub(1);
        state.ordinary_out += 1;
        conn.parked = false;
        publish(&state, Duration::ZERO);
    }

    /// A test that failed lost its connection.
    fn finish_test(&self, class: Class, handed_out: bool) {
        {
            let mut state = lock(&self.inner.state);
            adjust_testing(&mut state, class, false);
            if handed_out {
                hand_out(&mut state, class);
            } else {
                state.lost_at = Some(Instant::now());
                state.note_wake();
            }
            publish(&state, Duration::ZERO);
        }
        if !handed_out {
            self.inner.available.notify_all();
        }
    }

    fn mark_creating(&self, class: Class, starting: bool) {
        let mut state = lock(&self.inner.state);
        adjust_creating(&mut state, class, starting);
        if !starting {
            state.note_wake();
        }
        publish(&state, Duration::ZERO);
    }

    fn finish_create(&self, class: Class) {
        let mut state = lock(&self.inner.state);
        adjust_creating(&mut state, class, false);
        hand_out(&mut state, class);
        publish(&state, Duration::ZERO);
    }

    fn recycle(&self, mut tracked: Tracked, class: Class, parked: bool) {
        if tracked.in_tx {
            if let Err(err) = tracked.rollback() {
                tracing::debug!(error = %err, "rollback before returning a connection failed");
                let mut state = lock(&self.inner.state);
                release_hold(&mut state, class, parked);
                state.note_wake();
                publish(&state, Duration::ZERO);
                drop(state);
                self.inner.available.notify_all();
                return;
            }
        }
        tracked.idle_since = Instant::now();
        let mut state = lock(&self.inner.state);
        release_hold(&mut state, class, parked);
        match class {
            Class::Ordinary => state.ordinary_idle.push(tracked),
            Class::Reserve => state.reserve_idle.push(tracked),
        }
        let expired = self.take_expired(&mut state);
        state.note_wake();
        publish(&state, Duration::ZERO);
        drop(state);
        self.inner.available.notify_all();
        // Closing a client can block on its runtime, so it happens off the lock.
        drop(expired);
    }

    /// Idle connections past `idle_timeout`, while more than `min` stay open. The idle lists hand
    /// out from the end, so the oldest sit at the front.
    fn take_expired(&self, state: &mut State) -> Vec<Tracked> {
        let Some(timeout) = self.inner.config.idle_timeout else {
            return Vec::new();
        };
        let now = Instant::now();
        let mut closable = state.total().saturating_sub(self.inner.config.min) as usize;
        let mut expired = Vec::new();
        for list in [&mut state.ordinary_idle, &mut state.reserve_idle] {
            let stale = list
                .iter()
                .take_while(|tracked| now.duration_since(tracked.idle_since) >= timeout)
                .count()
                .min(closable);
            closable -= stale;
            expired.extend(list.drain(..stale));
        }
        expired
    }

    fn discard_hold(&self, class: Class, parked: bool, lost: bool) {
        let mut state = lock(&self.inner.state);
        release_hold(&mut state, class, parked);
        if lost {
            state.lost_at = Some(Instant::now());
        }
        state.note_wake();
        publish(&state, Duration::ZERO);
        drop(state);
        self.inner.available.notify_all();
    }
}

impl PooledConn {
    pub(super) fn conn(&mut self) -> &mut dyn DbConnection {
        self.tracked.as_mut().expect("pooled connection is empty")
    }

    pub(super) fn canceller(&self) -> Option<Box<dyn DbCancel>> {
        self.tracked.as_ref().map(|tracked| tracked.canceller())
    }

    pub(super) fn stream_open(&self) -> bool {
        self.tracked.as_ref().is_some_and(|tracked| tracked.stream_open())
    }

    pub(super) fn discard(&mut self) {
        self.discard = true;
        if let Some(tracked) = self.tracked.take() {
            self.lost = tracked.is_closed();
        }
    }

    /// Close the client when it is given back instead of returning it to the pool; it stays usable until then.
    pub(super) fn discard_on_return(&mut self) {
        self.discard = true;
    }

    /// False after [`Self::discard`] took the client.
    pub(super) fn live(&self) -> bool {
        self.tracked.is_some()
    }

    /// Sets the statement timeout once. Returning the connection to the pool clears it, so a
    /// later borrower never inherits it.
    pub(super) fn arm_statement_timeout(&mut self, remaining: std::time::Duration) -> Result<(), Error> {
        if self.timeout_armed {
            return Ok(());
        }
        self.conn().set_statement_timeout(Some(remaining))?;
        self.timeout_armed = true;
        Ok(())
    }

    /// Sets the longest read once, as the statement timeout. Returning the connection clears it.
    pub(super) fn arm_read_timeout(&mut self, timeout: std::time::Duration) -> Result<(), Error> {
        if self.read_timeout_armed {
            return Ok(());
        }
        self.conn().set_read_timeout(Some(timeout))?;
        self.read_timeout_armed = true;
        Ok(())
    }
}

impl Drop for PooledConn {
    fn drop(&mut self) {
        if self.timeout_armed && !self.discard {
            if let Some(tracked) = self.tracked.as_mut() {
                if let Err(err) = tracked.set_statement_timeout(None) {
                    tracing::warn!(error = %err, "could not clear statement timeout; discarding connection");
                    self.discard = true;
                }
            }
        }
        if self.read_timeout_armed && !self.discard {
            if let Some(tracked) = self.tracked.as_mut() {
                if let Err(err) = tracked.set_read_timeout(None) {
                    tracing::warn!(error = %err, "could not clear the read timeout; discarding connection");
                    self.discard = true;
                }
            }
        }
        // A connection back with a stream open would hand its cursor, or its buffered rows, to the next borrower
        // (plans/archive/High-Level-Review.md HL-003).
        if !self.discard && self.stream_open() {
            tracing::warn!("a connection came back to the pool with a stream open; discarding it");
            self.discard();
        }
        let Some(tracked) = self.tracked.take() else {
            if self.discard {
                self.pool_discard();
            }
            return;
        };
        if self.discard {
            drop(tracked);
            self.pool_discard();
            return;
        }
        Pool {
            inner: Arc::clone(&self.pool),
        }
        .recycle(tracked, self.class, self.parked);
    }
}

impl PooledConn {
    fn pool_discard(&self) {
        Pool {
            inner: Arc::clone(&self.pool),
        }
        .discard_hold(self.class, self.parked, self.lost);
    }
}

fn idle_len(state: &State, class: Class) -> usize {
    match class {
        Class::Ordinary => state.ordinary_idle.len(),
        Class::Reserve => state.reserve_idle.len(),
    }
}

/// A checkout that found no connection it could use: the database cannot take the work now, a 503 to a web client.
/// The message stays the cause's.
fn unavailable(cause: Error) -> Error {
    let message = cause.message().to_string();
    Error::from(crate::error::Error::of_kind(crate::error::ErrorKind::Unavailable, message).with_source(cause))
}

/// A client the driver already reports closed goes to `closed`, for the caller to drop off the lock. With `skip_idle`,
/// after failed tests, only a new connection will do.
fn decide(state: &mut State, class: Class, config: &PoolConfig, skip_idle: bool, closed: &mut Vec<Tracked>) -> Step {
    if !skip_idle {
        while let Some(tracked) = pop_idle(state, class) {
            // A client the driver already knows is dead is not worth a test query. Off the idle list, it no longer
            // counts toward the pool, so another can be opened in its place.
            if tracked.is_closed() {
                closed.push(tracked);
                state.lost_at = Some(Instant::now());
                continue;
            }
            let suspect = state.lost_at.is_some_and(|lost_at| tracked.idle_since <= lost_at);
            if suspect || tracked.idle_since.elapsed() >= config.test_after_idle {
                adjust_testing(state, class, true);
                return Step::Test(tracked);
            }
            // Handed out now, as `finish_test` does after a test.
            hand_out(state, class);
            return Step::Ready(tracked);
        }
    }
    if can_create(state, class, config) {
        adjust_creating(state, class, true);
        return Step::Connect;
    }
    if skip_idle {
        return Step::Fail(Error::new("connection test failed"));
    }
    if might_return(state, class) {
        return Step::Wait;
    }
    if class == Class::Ordinary && !state.reserve_idle.is_empty() {
        return Step::Fail(Error::new("only reserve connections are idle"));
    }
    Step::Fail(Error::new("no connection available"))
}

fn pop_idle(state: &mut State, class: Class) -> Option<Tracked> {
    match class {
        Class::Ordinary => state.ordinary_idle.pop(),
        Class::Reserve => state.reserve_idle.pop(),
    }
}

fn can_create(state: &State, class: Class, config: &PoolConfig) -> bool {
    if state.total() >= config.max {
        return false;
    }
    match class {
        Class::Ordinary => state.ordinary_live() < config.max.saturating_sub(config.reserve),
        Class::Reserve => state.reserve_live() < config.reserve,
    }
}

/// A client of this class can come back to the idle list: one checked out, or one another checkout is opening or
/// testing (it is handed out and returned, or its failure wakes the waiters). A parked client does not: the thread
/// that parked it cannot return it while blocked in checkout.
fn might_return(state: &State, class: Class) -> bool {
    match class {
        Class::Ordinary => state.ordinary_out + state.creating_ordinary + state.testing_ordinary > 0,
        Class::Reserve => state.reserve_out + state.creating_reserve + state.testing_reserve > 0,
    }
}

/// A checkout's connect or test in flight, counted in `creating_*` or `testing_*`: if it unwinds (a driver that
/// panics) before it is disarmed, the count is lowered and the waiters woken, or the pool would count for good a
/// connection that never comes back, and wait for it.
struct InFlight<'a> {
    inner: &'a Inner,
    class: Class,
    testing: bool,
    armed: bool,
}

impl<'a> InFlight<'a> {
    fn new(inner: &'a Inner, class: Class, testing: bool) -> Self {
        Self {
            inner,
            class,
            testing,
            armed: true,
        }
    }

    /// The connect or test ended without a panic; its own path lowers the count.
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        {
            let mut state = lock(&self.inner.state);
            if self.testing {
                adjust_testing(&mut state, self.class, false);
            } else {
                adjust_creating(&mut state, self.class, false);
            }
            state.note_wake();
            publish(&state, Duration::ZERO);
        }
        self.inner.available.notify_all();
    }
}

#[cfg(test)]
thread_local! {
    /// A test's hook run on this thread when a checkout has decided to wait and let the pool's lock go, before it
    /// waits: the gap a wakeup can fall into.
    pub(super) static BEFORE_WAIT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn test_connection(mut tracked: Tracked, sql: &str) -> Result<Tracked, (Tracked, Error)> {
    match tracked.query_once(sql, &[]) {
        Ok(_) => Ok(tracked),
        Err(err) => {
            let err = Error::new("connection test failed").with_source(err);
            Err((tracked, err))
        }
    }
}

fn adjust_testing(state: &mut State, class: Class, starting: bool) {
    let slot = match class {
        Class::Ordinary => &mut state.testing_ordinary,
        Class::Reserve => &mut state.testing_reserve,
    };
    if starting {
        *slot += 1;
    } else {
        *slot = slot.saturating_sub(1);
    }
}

fn adjust_creating(state: &mut State, class: Class, starting: bool) {
    let slot = match class {
        Class::Ordinary => &mut state.creating_ordinary,
        Class::Reserve => &mut state.creating_reserve,
    };
    if starting {
        *slot += 1;
    } else {
        *slot = slot.saturating_sub(1);
    }
}

fn hand_out(state: &mut State, class: Class) {
    match class {
        Class::Ordinary => {
            state.ordinary_out += 1;
            let held = state.ordinary_out + state.parked;
            state.counters.ordinary_high = state.counters.ordinary_high.max(held);
        }
        Class::Reserve => {
            state.reserve_out += 1;
            state.counters.reserve_high = state.counters.reserve_high.max(state.reserve_out);
        }
    }
    state.checkouts += 1;
}

fn release_hold(state: &mut State, class: Class, parked: bool) {
    if parked {
        state.parked = state.parked.saturating_sub(1);
        return;
    }
    match class {
        Class::Ordinary => state.ordinary_out = state.ordinary_out.saturating_sub(1),
        Class::Reserve => state.reserve_out = state.reserve_out.saturating_sub(1),
    }
}

fn publish(state: &State, wait: Duration) {
    tracing::debug!(
        target: "moqui.pool",
        checked_out = state.checked_out(),
        parked = state.parked,
        waiting = state.waiting,
        wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
        "pool gauges"
    );
}
