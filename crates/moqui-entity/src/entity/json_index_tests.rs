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

use std::collections::VecDeque;

use super::*;
use crate::driver::{DbCancel, DbRow};

/// A connection that answers each statement from a script and keeps what it was sent. A query gives the next state (an
/// empty one no row); a statement with one of `fails` in it fails with that error, once for each entry.
#[derive(Default)]
struct Scripted {
    sent: Vec<String>,
    states: VecDeque<Value>,
    fails: VecDeque<(&'static str, &'static str)>,
    slow: Duration,
}

impl DbConnection for Scripted {
    fn execute(&mut self, sql: &str, _params: &[Value]) -> Result<u64, Error> {
        self.sent.push(sql.to_string());
        std::thread::sleep(self.slow);
        match self.fails.front() {
            Some((part, message)) if sql.contains(part) => {
                let message = *message;
                self.fails.pop_front();
                Err(Error::new(message))
            }
            _ => Ok(0),
        }
    }

    fn query(&mut self, sql: &str, _params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.sent.push(sql.to_string());
        let state = self.states.pop_front().unwrap_or(Value::Null);
        Ok(vec![DbRow {
            columns: vec![("state".into(), state)],
            origins: None,
        }])
    }

    fn query_once(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        self.query(sql, params)
    }

    fn open_stream(&mut self, _sql: &str, _params: &[Value]) -> Result<(), Error> {
        unimplemented!()
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        unimplemented!()
    }

    fn close_stream(&mut self) -> Result<(), Error> {
        unimplemented!()
    }

    fn stream_open(&self) -> bool {
        false
    }

    fn begin(&mut self) -> Result<(), Error> {
        unimplemented!()
    }

    fn commit(&mut self) -> Result<(), Error> {
        unimplemented!()
    }

    fn rollback(&mut self) -> Result<(), Error> {
        unimplemented!()
    }

    fn savepoint(&mut self, _name: &str) -> Result<(), Error> {
        unimplemented!()
    }

    fn rollback_to_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        unimplemented!()
    }

    fn release_savepoint(&mut self, _name: &str) -> Result<(), Error> {
        unimplemented!()
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        unimplemented!()
    }
}

fn target(family: Family) -> Target {
    Target {
        table: "test_custom".to_string(),
        family,
        indexes: true,
    }
}

const TIMEOUT: &str = "ERROR 1205 (HY000): Lock wait timeout exceeded; try restarting transaction";

/// Every query of a table waits behind a statement that waits for it on MySQL, so one wait is short, and the statement
/// is run again after a pause until its time is up. Another failure is not tried again.
#[test]
fn a_statement_on_mysql_waits_a_moment_at_a_time() {
    let mysql = target(Family::MySql);
    let sql = ["ALTER TABLE a".to_string(), "ALTER TABLE b".to_string()];
    let soon = |millis: u64| Instant::now() + Duration::from_millis(millis);
    let mut conn = Scripted::default();
    conn.fails.push_back(("ALTER TABLE a", TIMEOUT));
    let began = Instant::now();
    mysql.run(&mut conn, &sql, soon(1500)).unwrap();
    assert!(began.elapsed() >= MYSQL_PAUSE);
    let wait = "SET SESSION lock_wait_timeout = 2";
    assert_eq!(
        conn.sent,
        [wait, "ALTER TABLE a", "ALTER TABLE a", wait, "ALTER TABLE b"]
    );

    let mut conn = Scripted::default();
    conn.fails.push_back(("ALTER TABLE a", TIMEOUT));
    let err = mysql.run(&mut conn, &sql, soon(500)).unwrap_err();
    assert!(err.message().contains("running ALTER TABLE a"), "{err}");
    assert_eq!(conn.sent.len(), 2, "no time for another try");

    let mut conn = Scripted::default();
    conn.fails
        .push_back(("ALTER TABLE a", "ERROR 1142 (42000): ALTER command denied"));
    assert!(mysql.run(&mut conn, &sql, soon(5000)).is_err());
    assert_eq!(conn.sent.len(), 2, "another failure");
}

/// The statements of a change have one time to wait in between them: each has what the ones before it left.
#[test]
fn a_statement_on_postgres_waits_for_what_is_left_of_the_time() {
    let postgres = target(Family::Postgres);
    let mut conn = Scripted {
        slow: Duration::from_millis(20),
        ..Default::default()
    };
    let sql = ["DROP INDEX a".to_string(), "CREATE INDEX a".to_string()];
    postgres
        .run(&mut conn, &sql, Instant::now() + Duration::from_secs(10))
        .unwrap();
    postgres.run(&mut conn, &sql[..1], Instant::now()).unwrap();
    let waits: Vec<u64> = conn
        .sent
        .iter()
        .filter_map(|sql| {
            sql.strip_prefix("SET lock_timeout = '")?
                .strip_suffix("ms'")?
                .parse()
                .ok()
        })
        .collect();
    assert_eq!(waits.len(), 3, "{:?}", conn.sent);
    assert!(waits[0] <= 10_000 && waits[1] <= waits[0] - 40, "{waits:?}");
    // zero would be no limit at all
    assert_eq!(waits[2], 1);
}

/// The check of the tables at a start drops an invalid index of a json key in the key's turn, and only when it is still
/// invalid then: another server may be at it, or have made it good since the check listed it.
#[test]
fn an_invalid_index_of_a_key_is_dropped_in_its_turn() {
    let dropped = |states: Vec<Value>| {
        let mut conn = Scripted {
            states: states.into(),
            ..Default::default()
        };
        let mut dropped = false;
        drop_if_invalid(&mut conn, "test_custom", "jk_severity_0123456789abcdef", |_| {
            dropped = true
        });
        let unlocked = conn.sent.iter().any(|sql| sql.contains("pg_advisory_unlock"));
        (dropped, unlocked)
    };
    let state = |state: &str| Value::string(state);
    assert_eq!(dropped(vec![Value::I64(1), state("invalid")]), (true, true));
    assert_eq!(dropped(vec![Value::I64(1), state("ready")]), (false, true), "made good");
    assert_eq!(
        dropped(vec![Value::I64(1), state("building")]),
        (false, true),
        "being built"
    );
    assert_eq!(dropped(vec![Value::I64(0)]), (false, false), "another's turn");
}
