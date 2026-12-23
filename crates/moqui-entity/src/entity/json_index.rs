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

use moqui_db::json_field::JsonKey;
use moqui_db::sql::{is_mysql, is_sqlite, key_index, physical_name, KeyIndex};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::exec::{execute_conn, query_conn};
use super::facade::EntityFacade;
use super::fence::{check_effect, Effect};
use crate::driver::DbConnection;

/// How many seconds a statement waits for the table's lock: a concurrent build on Postgres waits for every transaction
/// that wrote to the table.
const LOCK_SECONDS: u32 = 60;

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
    /// True when the index is there now, at once when it was. When the database cannot make it, an error naming the
    /// field is logged and the answer is false; so it is when another server is making it, and on a database
    /// with `use-indexes="false"`.
    ///
    /// Its statements run on a connection of their own and wait for each transaction that wrote to the table, so call
    /// it when the caller's transaction has no write to `entity_name`.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown entity, and for a name that is not a key of one of its json fields.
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
        if add && !target.indexes {
            return Ok(false);
        }
        if !self.table_exists(entity_name)? {
            if !add {
                return Ok(true);
            }
            self.check_tables(&[entity_name])?;
        }
        let done = tx.with_reserve(|conn| {
            target.lock_wait(conn, true);
            let done = target.change(conn, &index, add);
            target.lock_wait(conn, false);
            done
        });
        match done {
            Ok(true) => Ok(true),
            Ok(false) => {
                tracing::warn!("The index on {name} is being made by another server");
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
    /// Set how long this connection's statements wait for a lock, or put it back.
    fn lock_wait(&self, conn: &mut dyn DbConnection, limit: bool) {
        let sql = match (self.family, limit) {
            (Family::Postgres, true) => format!("SET lock_timeout = '{LOCK_SECONDS}s'"),
            (Family::Postgres, false) => "RESET lock_timeout".to_string(),
            (Family::MySql, true) => format!("SET SESSION lock_wait_timeout = {LOCK_SECONDS}"),
            (Family::MySql, false) => "SET SESSION lock_wait_timeout = DEFAULT".to_string(),
            (Family::Sqlite, _) => return,
        };
        if let Err(err) = execute_conn(conn, &sql, &[]) {
            tracing::warn!(error = %err, "Could not set the lock wait of a json key's index");
        }
    }

    /// Run what is left to do. False when another session is making the index.
    fn change(&self, conn: &mut dyn DbConnection, index: &KeyIndex, add: bool) -> Result<bool, Error> {
        let mut found = self.find(conn, &index.name)?;
        if found == Found::Building {
            return Ok(false);
        }
        if add && found == Found::Invalid {
            run(conn, &index.drop)?;
            found = Found::Nothing;
        }
        // MySQL: the column first when made, last when dropped
        let (create, drop) = match found {
            Found::Column => (&index.create[1..], &index.drop[1..]),
            Found::Nothing => (&index.create[..], &[][..]),
            _ => (&[][..], &index.drop[..]),
        };
        let made = run(conn, if add { create } else { drop });
        if made.is_err() && add {
            // what a failed build leaves goes, so that writes do not keep it up
            let left = match self.find(conn, &index.name) {
                Ok(Found::Invalid | Found::Ready) => &index.drop[..],
                Ok(Found::Column) => &index.drop[1..],
                _ => &[][..],
            };
            if let Err(err) = run(conn, left) {
                tracing::warn!(error = %err, "Could not drop what the failed index {} left", index.name);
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

fn run(conn: &mut dyn DbConnection, statements: &[String]) -> Result<(), Error> {
    for sql in statements {
        execute_conn(conn, sql, &[]).map_err(|err| Error::new(format!("{}, running {sql}", err.message())))?;
    }
    Ok(())
}
