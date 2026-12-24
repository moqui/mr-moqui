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

//! The index of one key of a `type="json"` field (docs/data/Custom-Fields.md), made and dropped while the server runs
//! and the table is written to. A find needs none of them: one that cannot be made is logged and the finds go on.

use std::time::{Duration, Instant};

use moqui_db::json_field::JsonKey;
use moqui_db::sql::{is_mysql, is_sqlite, key_index, physical_name, KeyIndex};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use super::exec::{execute_conn, is_mysql_lock_timeout, query_conn};
use super::facade::EntityFacade;
use super::fence::{check_effect, Effect};
use crate::driver::DbConnection;

/// How long a change of an index waits in all: for another server's turn, and for the transactions that have used the
/// table. The time the database takes to build the index is not waiting.
const WAIT: Duration = Duration::from_secs(60);
/// The end of [`WAIT`], kept for dropping what a failed build left, which most often failed on such a transaction: what
/// it cannot drop, the next add or start does.
const CLEAN_UP: Duration = Duration::from_secs(5);
/// How many seconds one statement waits on MySQL and MariaDB, where every later query of the table waits behind it, and
/// the pause that lets them run before it is tried again.
const MYSQL_LOCK_SECONDS: u32 = 2;
const MYSQL_PAUSE: Duration = Duration::from_secs(1);
/// How often a server asks for the lock of an index another one is changing.
const TURN_POLL: Duration = Duration::from_millis(250);

/// What the database has of a key's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Nothing,
    /// The generated column of MySQL and MariaDB without its index.
    Column,
    /// What a failed concurrent build on Postgres left: kept up by every write and used by no find.
    Invalid,
    /// Another session is making it.
    Building,
    Ready,
}

impl EntityFacade {
    /// Make the index of the json key `key` (`customFields.severity`, `customFields.weight:number-decimal`) of
    /// `entity_name`, for its ranges, its order and (off Postgres, whose GIN index of the field has them) its equality.
    /// Finds and writes go on while it is made. A text key and a date key have the same index; a number key another one.
    ///
    /// True when the index is there now, at once when it was. One change of an index runs at a time, over every server of
    /// the database: a second caller waits for the first and finds what it made. When the database cannot make it, an
    /// error naming the field is logged and the answer is false; so it is when the wait for another server and for the
    /// transactions that have used the table comes to a minute ([`WAIT`]), and on a database with `use-indexes="false"`.
    /// What a failed build leaves is dropped, or when that must wait too, by the next add, which makes it again, or the
    /// next start.
    ///
    /// Its statements run on a connection of their own and wait for each open transaction that has used the table, on
    /// Postgres for each that holds a snapshot. The caller's would be one, so a call with a transaction open, a suspended
    /// one included, is refused: a service that changes an index has `transaction="ignore"`, and runs on commit of the
    /// one that asks for it.
    ///
    /// # Errors
    ///
    /// Returns an error with a transaction open, for an unknown entity, and for a name that is not a key of one of its
    /// json fields.
    pub fn add_json_key_index(&self, entity_name: &str, key: &str) -> Result<bool, Error> {
        self.key_index_change(entity_name, key, true)
    }

    /// Drop the index [`Self::add_json_key_index`] made for `key`. True when there is none now, at once when there was
    /// none.
    ///
    /// # Errors
    ///
    /// As [`Self::add_json_key_index`].
    pub fn drop_json_key_index(&self, entity_name: &str, key: &str) -> Result<bool, Error> {
        self.key_index_change(entity_name, key, false)
    }

    fn key_index_change(&self, entity_name: &str, key: &str, add: bool) -> Result<bool, Error> {
        let ends = Instant::now() + WAIT;
        let (index, name, target, tx) = self.with_group(entity_name, |entity, dialect, _, tx| {
            let key = json_key(entity, key)?;
            let target = Target {
                table: physical_name(dialect, &entity.table_name),
                family: Family::of(dialect),
                indexes: dialect.use_indexes,
            };
            let name = format!("{} of entity {}", key.name(), entity.full_name);
            Ok((key_index(entity, &key, dialect)?, name, target, tx.clone()))
        })?;
        check_effect(Effect::Sql, &format!("the index on {name}"))?;
        if tx.any_open() {
            return Err(Error::new(format!(
                "The index on {name} is not changed with a transaction open, which it would wait for: do it in a service \
                 with transaction=\"ignore\", registered to run on commit"
            )));
        }
        if add && !target.indexes {
            return Ok(false);
        }
        if !self.table_exists(entity_name)? {
            if !add {
                return Ok(true);
            }
            self.check_tables(&[entity_name])?;
        }
        let change = |conn: &mut dyn DbConnection| {
            if !target.take_turn(conn, &index.name, ends - CLEAN_UP)? {
                return Ok(false);
            }
            let done = target.change(conn, &index, &name, add, ends);
            target.end_turn(conn, &index.name);
            done
        };
        // the session has a lock and a lock timeout of its own; SQLite's has neither
        let done = match target.family {
            Family::Sqlite => tx.with_reserve(change),
            _ => tx.with_reserve_closed_after(change),
        };
        match done {
            Ok(true) => Ok(true),
            Ok(false) => {
                tracing::warn!("Another server is still changing the index on {name}");
                Ok(false)
            }
            Err(err) => {
                let change = if add { "make" } else { "drop" };
                tracing::error!(error = %err, "Could not {change} the index on {name}; finds work without it");
                Ok(false)
            }
        }
    }
}

fn json_key(entity: &moqui_db::model::EntityDefinition, key: &str) -> Result<JsonKey, Error> {
    if entity.is_view {
        return Err(Error::new(format!(
            "{} is a view entity: the index of a json key is its member entity's",
            entity.full_name
        )));
    }
    entity.json_key(key)?.ok_or_else(|| {
        let shown: String = key.chars().take(100).collect();
        Error::new(format!(
            "{shown:?} is not a key of a json field of {}",
            entity.full_name
        ))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Postgres,
    MySql,
    Sqlite,
}

impl Family {
    /// Of the databases [`key_index`] has statements for.
    fn of(dialect: &moqui_db::dialect::Dialect) -> Self {
        if is_mysql(dialect) {
            Self::MySql
        } else if is_sqlite(dialect) {
            Self::Sqlite
        } else {
            Self::Postgres
        }
    }
}

struct Target {
    table: String,
    family: Family,
    indexes: bool,
}

impl Target {
    /// The session lock two servers changing the index `name` take in turn, as Postgres and MySQL name it.
    fn turn(&self) -> Option<&'static str> {
        match self.family {
            Family::Postgres => Some("hashtextextended('moqui.json_index.' || current_schema() || '.' || ?, 0)"),
            // at most 64 characters, and one name space for all databases of the server
            Family::MySql => Some("CONCAT('moqui.', MD5(CONCAT(DATABASE(), '.', ?)))"),
            Family::Sqlite => None,
        }
    }

    /// Take the index's lock, asking for it again and again rather than waiting on it: a waiting statement is a
    /// transaction the other server's concurrent build would wait for in turn. False when another still has it at `until`.
    fn take_turn(&self, conn: &mut dyn DbConnection, name: &str, until: Instant) -> Result<bool, Error> {
        let Some(lock) = self.turn() else {
            return Ok(true);
        };
        let sql = match self.family {
            Family::Postgres => format!("SELECT CASE WHEN pg_try_advisory_lock({lock}) THEN 1 ELSE 0 END AS locked"),
            _ => format!("SELECT GET_LOCK({lock}, 0) AS locked"),
        };
        loop {
            let rows = query_conn(conn, &sql, &[Value::string(name)])?;
            let locked = rows.first().and_then(|row| row.columns.first()).map(|(_, value)| value);
            match locked.map(to_plain_string).as_deref() {
                Some("1") => return Ok(true),
                Some("0") if Instant::now() < until => std::thread::sleep(TURN_POLL),
                Some("0") => return Ok(false),
                _ => return Err(Error::new("the database gave no answer for the lock of the index")),
            }
        }
    }

    /// Give the lock back now: the end of the session, which the caller closes, would a moment later.
    fn end_turn(&self, conn: &mut dyn DbConnection, name: &str) {
        let Some(lock) = self.turn() else {
            return;
        };
        let sql = match self.family {
            Family::Postgres => format!("SELECT pg_advisory_unlock({lock})"),
            _ => format!("SELECT RELEASE_LOCK({lock})"),
        };
        if let Err(err) = query_conn(conn, &sql, &[Value::string(name)]) {
            tracing::warn!(error = %err, "Could not release the lock of the index {name}");
        }
    }

    /// Run `statements` in order, none of them waiting for a lock past `until`.
    fn run(&self, conn: &mut dyn DbConnection, statements: &[String], until: Instant) -> Result<(), Error> {
        for sql in statements {
            self.run_one(conn, sql, until)
                .map_err(|err| Error::new(format!("{}, running {sql}", err.message())))?;
        }
        Ok(())
    }

    fn run_one(&self, conn: &mut dyn DbConnection, sql: &str, until: Instant) -> Result<(), Error> {
        let wait = match self.family {
            // it holds up nobody while it waits
            Family::Postgres => {
                let left = until.saturating_duration_since(Instant::now()).as_millis().max(1);
                format!("SET lock_timeout = '{left}ms'")
            }
            Family::MySql => format!("SET SESSION lock_wait_timeout = {MYSQL_LOCK_SECONDS}"),
            Family::Sqlite => return execute_conn(conn, sql, &[]).map(|_| ()),
        };
        execute_conn(conn, &wait, &[])?;
        loop {
            match execute_conn(conn, sql, &[]) {
                Err(err)
                    if self.family == Family::MySql
                        && is_mysql_lock_timeout(&err)
                        && Instant::now() + MYSQL_PAUSE < until =>
                {
                    std::thread::sleep(MYSQL_PAUSE);
                }
                done => return done.map(|_| ()),
            }
        }
    }

    /// Run what is left to do for the index of `what`, waiting until `ends` at most. False when another session is making
    /// it.
    fn change(
        &self,
        conn: &mut dyn DbConnection,
        index: &KeyIndex,
        what: &str,
        add: bool,
        ends: Instant,
    ) -> Result<bool, Error> {
        let until = ends - CLEAN_UP;
        let mut found = self.find(conn, &index.name)?;
        if found == Found::Building {
            return Ok(false);
        }
        if add && found == Found::Invalid {
            tracing::warn!("The index on {what} is invalid, from a build that failed; making it again");
            self.run(conn, &index.drop, until)?;
            found = Found::Nothing;
        }
        // MySQL: the column first when made, last when dropped
        let (create, drop) = match found {
            Found::Column => (&index.create[1..], &index.drop[1..]),
            Found::Nothing => (&index.create[..], &[][..]),
            _ => (&[][..], &index.drop[..]),
        };
        let made = self.run(conn, if add { create } else { drop }, until);
        if made.is_err() && add {
            let left = match self.find(conn, &index.name) {
                // made by someone who takes no turn, such as an operator
                Ok(Found::Ready) => return Ok(true),
                Ok(Found::Invalid) => &index.drop[..],
                Ok(Found::Column) => &index.drop[1..],
                _ => &[][..],
            };
            // what a failed build leaves goes, so that writes do not keep it up
            if let Err(err) = self.run(conn, left, ends) {
                tracing::warn!(
                    error = %err,
                    "Could not drop what the failed index on {what} left; the next add makes it again"
                );
            }
        }
        made.map(|()| true)
    }

    fn find(&self, conn: &mut dyn DbConnection, name: &str) -> Result<Found, Error> {
        let sql = match self.family {
            Family::Postgres => {
                "SELECT CASE WHEN x.indisvalid THEN 'ready' WHEN EXISTS (SELECT 1 FROM pg_stat_progress_create_index p \
                 WHERE p.index_relid = x.indexrelid) THEN 'building' ELSE 'invalid' END AS state FROM pg_index x \
                 JOIN pg_class i ON i.oid = x.indexrelid JOIN pg_class t ON t.oid = x.indrelid \
                 JOIN pg_namespace n ON n.oid = t.relnamespace \
                 WHERE n.nspname = current_schema() AND t.relname = ? AND i.relname = ?"
            }
            Family::MySql => {
                "SELECT CASE WHEN EXISTS (SELECT 1 FROM information_schema.statistics s WHERE s.table_schema = \
                 c.table_schema AND s.table_name = c.table_name AND s.index_name = c.column_name) THEN 'ready' \
                 ELSE 'column' END AS state FROM information_schema.columns c \
                 WHERE c.table_schema = database() AND c.table_name = ? AND c.column_name = ?"
            }
            Family::Sqlite => {
                "SELECT 'ready' AS state FROM sqlite_master WHERE type = 'index' AND tbl_name = ? COLLATE NOCASE \
                 AND name = ? COLLATE NOCASE"
            }
        };
        let rows = query_conn(conn, sql, &[Value::string(&self.table), Value::string(name)])?;
        let state = rows
            .first()
            .and_then(|row| row.columns.first())
            .and_then(|(_, value)| value.as_str());
        Ok(match state {
            None => Found::Nothing,
            Some("column") => Found::Column,
            Some("building") => Found::Building,
            Some("invalid") => Found::Invalid,
            Some(_) => Found::Ready,
        })
    }
}

/// Run `drop` for the index `name` of `table`, a json key's on Postgres that a failed build left invalid, unless another
/// server is at it, which made it good or is about to. For the check of the tables at a start, on a connection that is
/// closed after it.
pub(super) fn drop_if_invalid(
    conn: &mut dyn DbConnection,
    table: &str,
    name: &str,
    drop: impl FnOnce(&mut dyn DbConnection),
) {
    let target = Target {
        table: table.to_string(),
        family: Family::Postgres,
        indexes: true,
    };
    match target.take_turn(conn, name, Instant::now()) {
        Ok(true) => {
            if matches!(target.find(conn, name), Ok(Found::Invalid)) {
                drop(conn);
            }
            target.end_turn(conn, name);
        }
        Ok(false) => {}
        Err(err) => tracing::warn!(error = %err, "Could not take the lock of the invalid index {name}"),
    }
}

#[cfg(test)]
#[path = "json_index_tests.rs"]
mod tests;
