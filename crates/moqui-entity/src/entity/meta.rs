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

//! Check and create tables, columns, indexes, foreign keys, and text-fts indexes.
//! Runtime DDL uses a reserve connection.
//!
//! As in Java's `EntityDbMeta`, a statement that fails is logged and the check goes on with the next
//! statement and entity; only the legacy-name check stops the run.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use moqui_db::dialect::Dialect;
use moqui_db::sql::{
    add_column, create_fk_index, create_foreign_key, create_index, create_table, drop_fts_index, field_sql_type,
    foreign_key_index_name, foreign_key_indexes, foreign_key_name, fts_index_name, fts_index_sql, fts_old_index_name,
    index_applies, index_is_unique, is_key_index_name, is_mysql, is_sqlite, legacy_name, online_create_index,
    online_drop_index, online_foreign_key, physical_column_name, physical_name, quote_ident, vector_add_sql,
    vector_dialect, vector_drop_sql, vector_index_sql, vector_type_query,
};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, read, write};

use super::exec::{already_exists, execute_conn, execute_script, query_conn, query_tx};
use super::facade::EntityFacade;
use super::json_index::drop_if_invalid;
use crate::driver::DbConnection;
use crate::transaction::TransactionManager;

/// Database metadata for one facade.
pub struct EntityDbMeta<'a> {
    facade: &'a EntityFacade,
}

/// The DDL settings of one entity group's `<datasource>`, as Java's `EntityDbMeta` reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DdlConf {
    /// `startup-add-missing`: the startup check covers this group's tables. A group without it is left to the
    /// runtime check or the database.
    pub startup_add_missing: bool,
    /// `runtime-add-missing`: on an entity's first use, create its missing table or add its missing columns.
    pub runtime_add_missing: bool,
    /// `runtime-add-fks`: on that first use, also add the foreign keys of a table that was already there.
    pub runtime_add_fks: bool,
}

impl Default for DdlConf {
    fn default() -> Self {
        Self {
            startup_add_missing: true,
            runtime_add_missing: false,
            runtime_add_fks: true,
        }
    }
}

/// Java's `entityTablesExist` and `entityTablesChecked`, and the settings that use them.
#[derive(Default)]
pub(crate) struct TableState {
    conf: RwLock<HashMap<String, DdlConf>>,
    /// A find on a table that does not exist returns nothing, as Java. Off until the host turns it on, so a test
    /// driver that answers no metadata still runs its finds.
    find_check: AtomicBool,
    /// The facade reads the model alone, with no database: every table counts as absent.
    model_only: AtomicBool,
    exists: Mutex<HashMap<String, bool>>,
    checked: Mutex<HashSet<String>>,
    /// Serializes the runtime check, as Java's `synchronized internalCheckTable`.
    check_lock: Mutex<()>,
}

/// What an [`EntityFacade::check_tables_ddl`] did.
#[derive(Clone, Debug, Default)]
pub struct TableCheck {
    /// The DDL statements that ran.
    pub ddl: Vec<String>,
    /// The steps that failed, each logged with its statement: a table, column, index or foreign key not made.
    pub errors: usize,
}

/// What [`EntityFacade::check_tables_forced`] did: the statements that ran, the steps that failed, and the entities
/// not checked at all with why.
#[derive(Debug, Default)]
pub struct ForcedCheck {
    pub ddl: Vec<String>,
    pub errors: usize,
    pub failed: Vec<(String, String)>,
}

/// How long a DDL statement of [`EntityFacade::check_tables_ddl`] waits for its table's lock on Postgres.
const DDL_LOCK_TIMEOUT: &str = "5s";

impl EntityFacade {
    pub fn meta(&self) -> EntityDbMeta<'_> {
        EntityDbMeta { facade: self }
    }

    pub fn check_tables(&self, names: &[&str]) -> Result<(), Error> {
        self.meta().check(names)
    }

    pub fn check_all_tables(&self) -> Result<(), Error> {
        self.meta().check_all()
    }

    /// Check the tables of `names` whatever their groups' `startup-add-missing` and `runtime-add-missing` say, and
    /// answer the DDL statements that ran and the steps that failed: the check after an entity file changed or a
    /// component was added to a running server (plans/archive/design-dev-aide.md 8.2, plans/archive/Component-Deploy.md). Additive
    /// only, as every check is: a missing table is created, missing columns, indexes and foreign keys added. On
    /// Postgres a statement waits at most [`DDL_LOCK_TIMEOUT`] for its table's lock, so a long transaction on the
    /// table fails the step rather than queueing every query on the table behind it.
    pub fn check_tables_ddl(&self, names: &[&str]) -> Result<TableCheck, Error> {
        if self.inner.tables.model_only.load(Ordering::Relaxed) {
            return Ok(TableCheck::default());
        }
        DDL_LOG.with(|log| *log.borrow_mut() = Some(Vec::new()));
        let result = self.meta().run(names, true, false);
        let ran = DDL_LOG.with(|log| log.borrow_mut().take()).unwrap_or_default();
        result.map(|counts| TableCheck {
            ddl: ran,
            errors: counts.errors,
        })
    }

    /// The SQL of a change the table check never makes (plans/archive/design-dev-aide.md 8.2), for a developer to run on a
    /// dev database after reading it: `drop-column` (a `column` no field names), `change-type` (the column of `field`
    /// to the field's type now), `copy-column` (the data of `column` into the column of `field`, then `column`
    /// dropped: a renamed field keeping its data) and `recreate-table` (dropped and created again, its rows lost).
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown action, a field the entity does not have, or a change the database cannot make
    /// in place (a type change on SQLite).
    pub fn plan_ddl(&self, entity_name: &str, action: &str, field: &str, column: &str) -> Result<Vec<String>, Error> {
        self.with_entity(entity_name, |entity, dialect, model| {
            if entity.is_view {
                return Err(Error::new(format!("{entity_name} is a view entity and has no table")));
            }
            let table = quote_ident(dialect, &physical_name(dialect, &entity.table_name));
            let field_of = |name: &str| {
                entity
                    .fields
                    .iter()
                    .find(|have| have.name == name)
                    .ok_or_else(|| Error::new(format!("{entity_name} has no field {name}")))
            };
            let column_ident = |name: &str| quote_ident(dialect, &physical_column_name(dialect, name));
            let raw_column = |name: &str| {
                if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    return Err(Error::new(format!("{name:?} is not a column name")));
                }
                Ok(quote_ident(dialect, name))
            };
            match action {
                "drop-column" => Ok(vec![format!("ALTER TABLE {table} DROP COLUMN {}", raw_column(column)?)]),
                "change-type" => {
                    let field = field_of(field)?;
                    // The type create table and add column give it: the database's override, else the dictionary's.
                    let sql_type = field_sql_type(model, dialect, field)?;
                    let name = column_ident(&field.column_name);
                    if is_sqlite(dialect) {
                        return Err(Error::new(
                            "SQLite cannot change a column's type in place; recreate the table",
                        ));
                    }
                    Ok(vec![if is_mysql(dialect) {
                        format!("ALTER TABLE {table} MODIFY {name} {sql_type}")
                    } else if dialect.name.starts_with("postgres") {
                        format!("ALTER TABLE {table} ALTER COLUMN {name} TYPE {sql_type} USING {name}::{sql_type}")
                    } else {
                        format!("ALTER TABLE {table} ALTER COLUMN {name} {sql_type}")
                    }])
                }
                "copy-column" => {
                    let field = field_of(field)?;
                    let from = raw_column(column)?;
                    Ok(vec![
                        format!("UPDATE {table} SET {} = {from}", column_ident(&field.column_name)),
                        format!("ALTER TABLE {table} DROP COLUMN {from}"),
                    ])
                }
                "recreate-table" => Ok(vec![
                    format!("DROP TABLE {table}"),
                    create_table(entity, model, dialect)?,
                ]),
                other => Err(Error::new(format!("no DDL action {other}"))),
            }
        })
    }

    /// The table of an entity as its database names it (`example` on Postgres for `EXAMPLE`); `None` for an entity
    /// not defined or a view.
    #[must_use]
    pub fn with_entity_table(&self, entity_name: &str) -> Option<String> {
        self.with_entity(entity_name, |entity, dialect, _| {
            Ok((!entity.is_view).then(|| physical_name(dialect, &entity.table_name)))
        })
        .ok()
        .flatten()
    }

    /// The entity group an entity is in: its own, or the default group.
    #[must_use]
    pub fn group_of(&self, entity_name: &str) -> Option<String> {
        let default_group = self.inner.default_group.clone();
        self.with_entity(entity_name, |entity, _, _| {
            Ok(entity.group.clone().unwrap_or(default_group))
        })
        .ok()
    }

    /// The columns of an entity's table as the database has them, each with its SQL type, in their order; empty when
    /// there is no table. For the entity view's compare of fields and columns.
    pub fn table_columns(&self, entity_name: &str) -> Result<Vec<(String, String)>, Error> {
        if self.inner.tables.model_only.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let (dialect, table, tx) = self.with_group(entity_name, |entity, dialect, _, tx| {
            Ok((dialect.clone(), entity.table_name.clone(), tx.clone()))
        })?;
        let table = physical_name(&dialect, &table);
        let (sql, params) = if is_sqlite(&dialect) {
            (
                "SELECT name, type FROM pragma_table_info(?)".to_string(),
                vec![Value::string(&table)],
            )
        } else {
            (
                format!(
                    "SELECT column_name, data_type FROM information_schema.columns WHERE table_schema = {} AND {} ORDER BY ordinal_position",
                    schema_expr(&dialect),
                    table_predicate(&dialect)
                ),
                vec![Value::string(&table)],
            )
        };
        let rows = query_tx(&tx, &sql, &params)?;
        Ok(rows
            .iter()
            .map(|row| {
                let text = |at: usize| {
                    row.columns
                        .get(at)
                        .map(|(_, value)| moqui_lib::object::to_plain_string(value))
                        .unwrap_or_default()
                };
                (text(0), text(1))
            })
            .collect())
    }

    /// Whether the entity's table is in the database, asked of the database. A view asks of its members: true when
    /// any of them has a table, as Java's `tableExists`. The answer for a table is remembered.
    pub fn table_exists(&self, entity_name: &str) -> Result<bool, Error> {
        if self.inner.tables.model_only.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let (full_name, members) = view_members(self, entity_name)?;
        if let Some(members) = members {
            for member in members {
                if self.table_exists(&member)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        let (probe, tx) = self.with_group(entity_name, |entity, dialect, _, tx| {
            Ok((table_probe(dialect, &entity.table_name), tx.clone()))
        })?;
        let rows = query_tx(&tx, &probe.sql, &probe.params)?;
        let exists = rows.iter().any(|row| row_matches(&row.columns, &probe.table));
        lock(&self.inner.tables.exists).insert(full_name, exists);
        Ok(exists)
    }

    /// [`Self::table_exists`], from what is remembered when there is an answer.
    pub fn table_exists_cached(&self, entity_name: &str) -> Result<bool, Error> {
        let (full_name, members) = view_members(self, entity_name)?;
        if let Some(members) = members {
            for member in members {
                if self.table_exists_cached(&member)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if let Some(known) = lock(&self.inner.tables.exists).get(&full_name).copied() {
            return Ok(known);
        }
        self.table_exists(&full_name)
    }

    /// The DDL settings of `group`'s datasource.
    pub fn set_ddl_conf(&self, group: &str, conf: DdlConf) {
        write(&self.inner.tables.conf).insert(group.to_string(), conf);
    }

    /// Make a find on an entity whose table does not exist return nothing, as Java does, in place of a database
    /// error. The server turns this on; a test driver that answers no metadata leaves it off.
    pub fn set_find_table_check(&self, on: bool) {
        self.inner.tables.find_check.store(on, Ordering::Relaxed);
    }

    /// For a run that reads the entity model and no data (a lint or a type generation): every table counts as absent,
    /// so a find returns nothing and the database is never asked. Without it, each read fails as a database error, which
    /// callers such as the screen cache treat as a passing failure and try again.
    pub fn set_model_only(&self) {
        self.inner.tables.model_only.store(true, Ordering::Relaxed);
        self.inner.tables.find_check.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::set_model_only`] was called: this facade never asks a database.
    #[must_use]
    pub fn is_model_only(&self) -> bool {
        self.inner.tables.model_only.load(Ordering::Relaxed)
    }

    /// Forget what is known of the tables, as Java's `forceCheckExistingTables`, so the next use asks again.
    pub fn forget_tables(&self) {
        lock(&self.inner.tables.exists).clear();
        lock(&self.inner.tables.checked).clear();
    }

    /// Check the tables of `names` (view entities by their members), first forgetting what is known of the tables, as
    /// Java's `forceCheckExistingTables`. With `groups`, only the entities of those entity groups are checked. The
    /// names are checked together; when that fails (a view with a member that is not defined), each is checked on its
    /// own, and a name that fails is logged and listed in [`ForcedCheck::failed`] while the rest go on.
    pub fn check_tables_forced(&self, names: Vec<String>, groups: Option<&[String]>) -> ForcedCheck {
        let default_group = self.default_group().to_string();
        let mut failed: Vec<(String, String)> = Vec::new();
        let names: Vec<String> = match groups {
            None => names,
            Some(groups) => names
                .into_iter()
                .filter(|name| {
                    match self.with_entity(name, |entity, _, _| {
                        Ok(entity.group.clone().unwrap_or_else(|| default_group.clone()))
                    }) {
                        Ok(group) => groups.contains(&group),
                        Err(err) => {
                            failed.push((name.clone(), err.message().to_string()));
                            false
                        }
                    }
                })
                .collect(),
        };
        self.forget_tables();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut check = match self.check_tables_ddl(&refs) {
            Ok(check) => check,
            Err(err) => {
                tracing::warn!(
                    "Checking the tables together failed, checking each entity: {}",
                    err.message()
                );
                let mut each = TableCheck::default();
                for name in &names {
                    match self.check_tables_ddl(&[name.as_str()]) {
                        Ok(check) => {
                            each.ddl.extend(check.ddl);
                            each.errors += check.errors;
                        }
                        Err(err) => {
                            tracing::error!("Table check of entity {name} failed: {}", err.message());
                            failed.push((name.clone(), err.message().to_string()));
                        }
                    }
                }
                each
            }
        };
        ForcedCheck {
            ddl: std::mem::take(&mut check.ddl),
            errors: check.errors,
            failed,
        }
    }

    /// Before a find: the runtime check when the group adds missing tables at runtime, then whether there is a
    /// table to read. False only when the find check is on and the table is known not to exist.
    pub fn table_ready(&self, entity_name: &str) -> bool {
        self.check_table_runtime(entity_name);
        if !self.inner.tables.find_check.load(Ordering::Relaxed) {
            return true;
        }
        match self.table_exists_cached(entity_name) {
            Ok(exists) => {
                if !exists {
                    tracing::debug!("Table for entity {entity_name} does not exist, the find returns nothing");
                }
                exists
            }
            // Let the find run and report what is wrong.
            Err(err) => {
                tracing::warn!(error = %err, "Could not check whether the table of {entity_name} exists");
                true
            }
        }
    }

    /// Java's `checkTableRuntime`: when the entity's group has `runtime-add-missing`, check its table once (a view's
    /// member tables), creating it or adding missing columns. A failure is logged; the caller goes on.
    pub(crate) fn check_table_runtime(&self, entity_name: &str) {
        let state = &self.inner.tables;
        if state.model_only.load(Ordering::Relaxed) || lock(&state.checked).contains(entity_name) {
            return;
        }
        let found = self.with_entity(entity_name, |entity, _, _| {
            let members: Vec<String> = entity
                .member_entities
                .iter()
                .map(|member| member.entity_name.clone())
                .collect();
            Ok((entity.full_name.clone(), entity.group.clone(), entity.is_view, members))
        });
        let Ok((full_name, group, is_view, members)) = found else {
            return;
        };
        if is_view {
            for member in members {
                self.check_table_runtime(&member);
            }
            return;
        }
        let group = group.unwrap_or_else(|| self.inner.default_group.clone());
        let conf = read(&state.conf).get(&group).copied().unwrap_or_default();
        if !conf.runtime_add_missing {
            return;
        }
        let _serial = lock(&state.check_lock);
        if lock(&state.checked).contains(&full_name) {
            return;
        }
        if let Err(err) = self.meta().run(&[full_name.as_str()], conf.runtime_add_fks, false) {
            tracing::error!(error = %err, "Could not check the table of entity {full_name} at runtime");
        }
        // Checked even when it failed, as Java: the check is not repeated on every use.
        lock(&state.checked).insert(full_name);
    }
}

/// Warn of each foreign key relationship (`type="one"`) to an entity on another database, and each view-entity with a
/// member on another database than its own group's: no foreign key is made across databases (the relationship is
/// meant to be `one-nofk`, read with a query of its own), and a view's join runs on one connection, so it fails.
fn warn_cross_database(facade: &EntityFacade) {
    let model = facade.inner.model.model();
    for entity in model.entities() {
        let group = entity.group.as_deref();
        if entity.is_view {
            let elsewhere: Vec<&str> = entity
                .member_entities
                .iter()
                .filter_map(|member| model.entity(&member.entity_name).ok())
                .filter(|member| !facade.same_database(group, member.group.as_deref()))
                .map(|member| member.full_name.as_str())
                .collect();
            if !elsewhere.is_empty() {
                tracing::warn!(
                    "View-entity {} has members on another database ({}): a join cannot span databases",
                    entity.full_name,
                    elsewhere.join(", ")
                );
            }
            continue;
        }
        for relationship in &entity.relationships {
            if relationship.is_auto_reverse || relationship.relationship_type != "one" {
                continue;
            }
            let Ok(related) = model.entity(&relationship.related) else {
                continue;
            };
            if !related.is_view && !facade.same_database(group, related.group.as_deref()) {
                tracing::warn!(
                    "Relationship {} of entity {} is to {}, on another database: no foreign key is made there; make it one-nofk and read it with a query of its own",
                    relationship.name,
                    entity.full_name,
                    related.full_name
                );
            }
        }
    }
}

/// The entity's full name, and the member entity names when it is a view.
fn view_members(facade: &EntityFacade, entity_name: &str) -> Result<(String, Option<Vec<String>>), Error> {
    facade.with_entity(entity_name, |entity, _, _| {
        let members = entity.is_view.then(|| {
            entity
                .member_entities
                .iter()
                .map(|member| member.entity_name.clone())
                .collect()
        });
        Ok((entity.full_name.clone(), members))
    })
}

impl EntityDbMeta<'_> {
    /// Compare the tables of these entities with the database, as the table check would make them, and change
    /// nothing (plans/archive/Tools-Database.md 5.1). View-entities expand to their member entities; no names compares
    /// every entity. A database whose catalog cannot be read is an entry of [`super::SchemaDiff::errors`], and the
    /// others are compared.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown entity name.
    pub fn compare(&self, names: &[&str]) -> Result<super::SchemaDiff, Error> {
        super::meta_compare::compare(self.facade, names)
    }

    /// Create tables for these entities. View-entities expand to their member entities.
    pub fn check(&self, names: &[&str]) -> Result<(), Error> {
        self.run(names, true, true).map(|_| ())
    }

    /// Create every non-view entity.
    pub fn check_all(&self) -> Result<(), Error> {
        warn_cross_database(self.facade);
        let owned: Vec<String> = self
            .facade
            .inner
            .model
            .model()
            .entities()
            .iter()
            .filter(|entity| !entity.is_view)
            .map(|entity| entity.full_name.clone())
            .collect();
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        self.run(&refs, true, true).map(|_| ())
    }

    /// Check the tables of `names`. The foreign keys of a table that was already there are added when
    /// `fks_for_existing`; a new table always gets them, unless foreign key creation is off.
    /// With `startup`, a group whose datasource turns `startup-add-missing` off is left out.
    fn run(&self, names: &[&str], fks_for_existing: bool, startup: bool) -> Result<Counts, Error> {
        let concrete = expand(self.facade, names)?;
        let default_group = self.facade.inner.default_group.clone();
        let mut batches: HashMap<String, Batch> = HashMap::new();
        for name in concrete {
            let (group, tx, locks) = self.facade.with_group(&name, |entity, dialect, _, tx| {
                Ok((
                    entity.group.clone().unwrap_or_else(|| default_group.clone()),
                    tx.clone(),
                    startup && is_postgres(dialect),
                ))
            })?;
            match batches.entry(group) {
                std::collections::hash_map::Entry::Occupied(mut entry) => entry.get_mut().names.push(name),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(Batch {
                        tx,
                        names: vec![name],
                        locks,
                    });
                }
            }
        }
        // As Java's `shouldCreateFks`: the facade or load flag, or `entity-facade@disable-fk-create`.
        let skip_fk = super::fk::fk_create_disabled(self.facade)
            || (crate::hooks::get().conf_setting)("entity-facade", "disable-fk-create") == "true";
        let started = std::time::Instant::now();
        let mut totals = Counts::default();
        let mut groups: Vec<String> = batches.keys().cloned().collect();
        groups.sort();
        tracing::info!("Checking tables for entities in groups [{}]", groups.join(", "));
        for (group, batch) in batches {
            let facade = self.facade;
            let ddl = read(&facade.inner.tables.conf).get(&group).copied().unwrap_or_default();
            if startup && !ddl.startup_add_missing {
                tracing::info!("Not checking tables of group {group} at startup, startup-add-missing is off");
                continue;
            }
            let names = batch.names;
            let group_started = std::time::Instant::now();
            let check = |conn: &mut dyn DbConnection| {
                Ok(apply(facade, conn, &group, &names, skip_fk, fks_for_existing, startup))
            };
            // The outer error is the connection; the inner one is the legacy-name check, which stops the run.
            let counts = match if batch.locks {
                batch.tx.with_reserve_closed_after(check)
            } else {
                batch.tx.with_own_reserve(check)
            } {
                Ok(counts) => counts?,
                Err(err) => {
                    tracing::error!(error = %err, "Could not check tables for group {group}, no connection");
                    totals.errors += 1;
                    continue;
                }
            };
            tracing::info!(
                "Checked {} entities in group {group} in {:.3} seconds: {} tables created, {} already existed, {} columns added, {} indexes, {} full-text indexes, {} foreign keys, {} errors",
                names.len(),
                group_started.elapsed().as_secs_f64(),
                counts.tables_created,
                names.len().saturating_sub(counts.tables_created),
                counts.columns,
                counts.indexes,
                counts.fts,
                counts.fks,
                counts.errors
            );
            // Java's `entityTablesChecked` and `entityTablesExist`: a table that is there now is not checked again.
            {
                let mut exists = lock(&facade.inner.tables.exists);
                let mut checked = lock(&facade.inner.tables.checked);
                for name in names.iter().filter(|name| !counts.failed_tables.contains(name)) {
                    exists.insert(name.clone(), true);
                    checked.insert(name.clone());
                }
            }
            totals.add(&counts);
        }
        if totals.tables_created > 0 {
            tracing::info!("Created {} tables", totals.tables_created);
        } else {
            tracing::info!("No tables needed to be created");
        }
        if totals.errors > 0 {
            tracing::error!(
                "{} table check steps failed and were skipped, see the errors above",
                totals.errors
            );
        }
        tracing::info!(
            "Checked tables for all entities in {:.3} seconds",
            started.elapsed().as_secs_f64()
        );
        Ok(totals)
    }
}

#[derive(Default)]
struct Counts {
    tables_created: usize,
    columns: usize,
    indexes: usize,
    fts: usize,
    fks: usize,
    errors: usize,
    /// Entities left without a table.
    failed_tables: Vec<String>,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.tables_created += other.tables_created;
        self.columns += other.columns;
        self.indexes += other.indexes;
        self.fts += other.fts;
        self.fks += other.fks;
        self.errors += other.errors;
    }
}

struct Batch {
    tx: TransactionManager,
    names: Vec<String>,
    /// The check takes session locks ([`STARTUP_LOCK`]), so its connection is closed after it.
    locks: bool,
}

struct Probe {
    sql: String,
    params: Vec<Value>,
    table: String,
}

pub(crate) fn expand(facade: &EntityFacade, names: &[&str]) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for name in names {
        collect(facade, name, &mut out, &mut seen)?;
    }
    Ok(out)
}

fn collect(facade: &EntityFacade, name: &str, out: &mut Vec<String>, seen: &mut HashSet<String>) -> Result<(), Error> {
    let (is_view, full_name, members) = facade.with_entity(name, |entity, _, _| {
        let members = if entity.is_view {
            entity
                .member_entities
                .iter()
                .map(|member| member.entity_name.clone())
                .collect()
        } else {
            Vec::new()
        };
        Ok((entity.is_view, entity.full_name.clone(), members))
    })?;
    if is_view {
        for member in members {
            collect(facade, &member, out, seen)?;
        }
        return Ok(());
    }
    if seen.insert(full_name.clone()) {
        out.push(full_name);
    }
    Ok(())
}

fn apply(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    group: &str,
    names: &[String],
    skip_fk: bool,
    fks_for_existing: bool,
    startup: bool,
) -> Result<Counts, Error> {
    let dialect = names
        .first()
        .and_then(|name| facade.with_entity(name, |_, dialect, _| Ok(dialect.clone())).ok());
    // One member of a cluster checks at a time: two would make the same index, and one would take the other's
    // unfinished build for a failed one.
    if startup && dialect.as_ref().is_some_and(is_postgres) {
        let locked = lock_startup_check(conn);
        let result = apply_steps(facade, conn, group, names, skip_fk, fks_for_existing, locked);
        if locked {
            if let Err(err) = execute_conn(conn, &format!("SELECT pg_advisory_unlock({STARTUP_LOCK})"), &[]) {
                tracing::warn!(error = %err, "Could not release the table check's lock");
            }
        }
        return result;
    }
    let Some(dialect) = dialect.filter(|dialect| set_lock_timeout(conn, dialect)) else {
        return apply_steps(facade, conn, group, names, skip_fk, fks_for_existing, false);
    };
    let result = apply_steps(facade, conn, group, names, skip_fk, fks_for_existing, false);
    if let Err(err) = execute_conn(conn, "RESET lock_timeout", &[]) {
        tracing::warn!(error = %err, dialect = %dialect.name, "Could not reset the lock timeout after the table check");
    }
    result
}

/// On the reserve connection of a [`EntityFacade::check_tables_ddl`] on Postgres, a lock timeout for the check: its
/// statements run in autocommit, so the setting is the session's, and [`apply`] resets it after. True when it was set.
fn set_lock_timeout(conn: &mut dyn DbConnection, dialect: &Dialect) -> bool {
    let runtime_check = DDL_LOG.with(|log| log.borrow().is_some());
    if !runtime_check || !dialect.name.starts_with("postgres") {
        return false;
    }
    match execute_conn(conn, &format!("SET lock_timeout = '{DDL_LOCK_TIMEOUT}'"), &[]) {
        Ok(_) => true,
        Err(err) => {
            tracing::warn!(error = %err, "Could not set a lock timeout for the table check");
            false
        }
    }
}

/// An earlier optional definition named the same table with another primary key. Never add a second key
/// or create a unique hash index over conflicting rows. These checks run before the batch changes any table.
fn check_pairing_upgrade(conn: &mut dyn DbConnection, dialect: &Dialect, table_name: &str) -> Result<(), Error> {
    if !table_exists_conn(conn, dialect, table_name)? {
        return Ok(());
    }
    let columns = column_names(conn, dialect, table_name)?;
    let field = |key: &str| {
        columns
            .iter()
            .find(|name| name.replace('_', "").eq_ignore_ascii_case(key))
    };
    if field("pairingCodeId").is_some() || field("clientPairingCodeId").is_none() {
        return Err(Error::new(
            "ClientPairingCode needs an offline primary key migration. Reconcile pairingCodeId and clientPairingCodeId before starting writers",
        ));
    }
    if let Some(column) = field("codeHash") {
        let table = quote_ident(dialect, &physical_name(dialect, table_name));
        let hash = quote_ident(dialect, column);
        let sql = format!("SELECT 1 FROM {table} WHERE {hash} IS NOT NULL GROUP BY {hash} HAVING COUNT(*) > 1 LIMIT 1");
        if !query_conn(conn, &sql, &[])?.is_empty() {
            return Err(Error::new(
                "ClientPairingCode has duplicate code hashes. Reconcile them offline before creating the unique index",
            ));
        }
    }
    Ok(())
}

fn is_postgres(dialect: &Dialect) -> bool {
    dialect.name.starts_with("postgres")
}

/// The session advisory lock of the startup check, per schema.
const STARTUP_LOCK: &str = "hashtextextended('moqui.table_check.' || current_schema(), 0)";
/// How long a member waits for another's startup check before it goes on without the online forms.
const STARTUP_LOCK_WAIT: Duration = Duration::from_secs(600);
/// A table at least this size that was already there gets its indexes and foreign keys in the online forms. The plain
/// ones lock a smaller one only briefly, and wait for no other transaction of the database.
const ONLINE_TABLE_BYTES: i64 = 16 * 1024 * 1024;
/// How long one wait of an online statement may take: a concurrent build waits for every older transaction.
const ONLINE_LOCK_TIMEOUT: &str = "60s";

/// Take the startup check's lock, waiting for the member that has it. It is asked for again and again rather than
/// waited on: a waiting statement is a transaction the other member's concurrent build would wait for in turn. False
/// when it was not to be had.
fn lock_startup_check(conn: &mut dyn DbConnection) -> bool {
    let started = std::time::Instant::now();
    let sql = format!("SELECT pg_try_advisory_lock({STARTUP_LOCK}) AS locked");
    loop {
        match query_conn(conn, &sql, &[]) {
            Ok(rows) => match rows.first().and_then(|row| row.columns.first()).map(|(_, value)| value) {
                Some(Value::Bool(true)) => return true,
                Some(Value::Bool(false)) => {}
                // only a lock that is held is waited for, not a database that has no answer
                _ => {
                    tracing::warn!("The database gave no answer for the table check's lock, checking without it");
                    return false;
                }
            },
            Err(err) => {
                tracing::warn!(error = %err, "Could not take the table check's lock, checking without it");
                return false;
            }
        }
        if started.elapsed() > STARTUP_LOCK_WAIT {
            tracing::warn!(
                "Another server is still checking the tables after {} seconds, checking without its lock",
                STARTUP_LOCK_WAIT.as_secs()
            );
            return false;
        }
        if started.elapsed() < Duration::from_secs(1) {
            tracing::info!("Another server is checking the tables, waiting for it");
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// What the startup check does in the online forms on Postgres. Empty for any other check, whose caller may have a
/// transaction open that a concurrent build would wait for.
#[derive(Default)]
struct Online {
    /// The lower-case tables that were there before and are at least [`ONLINE_TABLE_BYTES`].
    tables: HashSet<String>,
    /// The lower-case foreign keys added `NOT VALID` and not validated yet.
    unvalidated: HashSet<String>,
}

impl Online {
    /// Read the large tables and the keys to validate, and drop the indexes a failed concurrent build left invalid, so
    /// that the check makes them again. One still being built is left.
    fn read(conn: &mut dyn DbConnection, dialect: &Dialect) -> Self {
        let names = |conn: &mut dyn DbConnection, sql: &str| -> Vec<Vec<String>> {
            match query_conn(conn, sql, &[]) {
                Ok(rows) => rows
                    .iter()
                    .map(|row| {
                        row.columns
                            .iter()
                            .filter_map(|(_, value)| value.as_str().map(str::to_string))
                            .collect()
                    })
                    .collect(),
                Err(err) => {
                    tracing::warn!(error = %err, "Could not read the catalog for the online table check");
                    Vec::new()
                }
            }
        };
        let invalid = names(
            conn,
            "SELECT t.relname, i.relname FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid \
             JOIN pg_class t ON t.oid = x.indrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
             WHERE NOT x.indisvalid AND t.relkind = 'r' AND n.nspname = current_schema() \
             AND NOT EXISTS (SELECT 1 FROM pg_stat_progress_create_index p WHERE p.index_relid = x.indexrelid)",
        );
        for row in &invalid {
            if let [table, index] = row.as_slice() {
                let drop = |conn: &mut dyn DbConnection| {
                    tracing::warn!("Index {index} of table {table} is invalid, from a build that failed; dropping it");
                    run_online(conn, &[online_drop_index(dialect, true, table, index)], index);
                };
                if is_key_index_name(index) {
                    drop_if_invalid(conn, table, index, drop);
                } else {
                    drop(conn);
                }
            }
        }
        let first = |rows: Vec<Vec<String>>| {
            rows.into_iter()
                .flatten()
                .map(|name| name.to_ascii_lowercase())
                .collect()
        };
        Self {
            tables: first(names(
                conn,
                &format!(
                    "SELECT c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = current_schema() AND c.relkind = 'r' \
                     AND pg_relation_size(c.oid) >= {ONLINE_TABLE_BYTES}"
                ),
            )),
            unvalidated: first(names(
                conn,
                "SELECT c.conname FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace \
                 WHERE c.contype = 'f' AND NOT c.convalidated AND n.nspname = current_schema()",
            )),
        }
    }

    fn has(&self, dialect: &Dialect, table: &str) -> bool {
        self.tables
            .contains(&physical_name(dialect, table).to_ascii_lowercase())
    }
}

/// Run online statements in order, each waiting at most [`ONLINE_LOCK_TIMEOUT`] for a lock. A failure is logged with
/// its statement, for an operator to run, and stops the rest.
fn run_online(conn: &mut dyn DbConnection, statements: &[String], what: &str) -> bool {
    if let Err(err) = execute_conn(conn, &format!("SET lock_timeout = '{ONLINE_LOCK_TIMEOUT}'"), &[]) {
        tracing::warn!(error = %err, "Could not set a lock timeout for {what}");
    }
    let mut done = true;
    for sql in statements {
        if let Err(err) = execute_conn(conn, sql, &[]) {
            tracing::error!(error = %err, sql = %sql, "Could not run the online statement for {what}; it is tried again at the next start, or can be run by hand");
            done = false;
            break;
        }
    }
    if let Err(err) = execute_conn(conn, "RESET lock_timeout", &[]) {
        tracing::warn!(error = %err, "Could not reset the lock timeout after {what}");
    }
    done
}

/// The steps of [`apply`]. `online` is the startup check's on Postgres, with its lock held: the large tables get their
/// indexes and foreign keys in the online forms.
fn apply_steps(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    group: &str,
    names: &[String],
    skip_fk: bool,
    fks_for_existing: bool,
    online: bool,
) -> Result<Counts, Error> {
    // One read of the schema's tables and columns for every probe below.
    let _catalog = names
        .first()
        .and_then(|name| facade.with_entity(name, |_, dialect, _| Ok(dialect.clone())).ok())
        .and_then(|dialect| CatalogScope::enter(conn, &dialect));
    // Detect old quoted Rust tables/columns before doing any DDL in this batch.
    // Never create an empty parallel table or add empty replacement columns over legacy data.
    for name in names {
        facade.with_entity(name, |entity, dialect, _| {
            if name == "moqui.security.ClientPairingCode" {
                check_pairing_upgrade(conn, dialect, &entity.table_name)?;
            }
            if dialect.legacy_names {
                return Ok(());
            }
            let table = physical_name(dialect, &entity.table_name);
            for old in [&entity.entity_name, &entity.table_name] {
                let old = legacy_name(dialect, old);
                if old != table && exact_table_exists(conn, dialect, &old)? {
                    return Err(legacy_schema_error(name));
                }
            }
            if table_exists_conn(conn, dialect, &entity.table_name)? {
                let present = column_names(conn, dialect, &entity.table_name)?;
                for field in &entity.fields {
                    let column = physical_column_name(dialect, &field.column_name);
                    if !has_name(dialect, &present, &column)
                        && [&field.name, &field.column_name]
                            .iter()
                            .any(|old| present.contains(&legacy_name(dialect, old)))
                    {
                        return Err(legacy_schema_error(name));
                    }
                }
            }
            Ok(())
        })?;
    }
    let mut counts = Counts::default();
    // Entities without a table after the create pass get no columns, indexes or foreign keys.
    let mut missing: HashSet<&str> = HashSet::new();
    let mut created: HashSet<&str> = HashSet::new();
    for name in names {
        let sql = facade.with_entity(name, |entity, dialect, model| {
            if table_exists_conn(conn, dialect, &entity.table_name)? {
                Ok(None)
            } else {
                let pks: Vec<&str> = entity
                    .fields
                    .iter()
                    .filter(|field| field.is_pk)
                    .map(|field| field.name.as_str())
                    .collect();
                tracing::info!("Creating table for {name} pks: [{}]", pks.join(", "));
                let columns: Vec<String> = entity
                    .fields
                    .iter()
                    .map(|field| physical_column_name(dialect, &field.column_name))
                    .collect();
                Ok(Some((
                    create_table(entity, model, dialect)?,
                    physical_name(dialect, &entity.table_name),
                    columns,
                )))
            }
        });
        match sql {
            Ok(Some((sql, table, columns))) => match execute_script(conn, &sql) {
                Ok(()) => {
                    catalog_note(&table, &columns);
                    note_ddl(&sql);
                    counts.tables_created += 1;
                    created.insert(name.as_str());
                    tracing::info!("Created table {table} for entity {name} in group {group}");
                }
                Err(err) => {
                    tracing::error!(error = %err, sql = %sql, "Could not create table {table} for entity {name}");
                    counts.errors += 1;
                    missing.insert(name.as_str());
                }
            },
            Ok(None) => tracing::debug!("Table for entity {name} already exists"),
            Err(err) => {
                tracing::error!(error = %err, "Could not check or create the table for entity {name}");
                counts.errors += 1;
                missing.insert(name.as_str());
            }
        }
    }
    // One read of the index and foreign key names the group has, so a check does not send a statement for each
    // one that is already there.
    let dialect = names
        .first()
        .and_then(|name| facade.with_entity(name, |_, dialect, _| Ok(dialect.clone())).ok());
    // before the names are read, so an index it drops is made again
    let online = match dialect.as_ref().filter(|_| online && created.len() < names.len()) {
        Some(dialect) => Online::read(conn, dialect),
        None => Online::default(),
    };
    let existing = dialect
        .as_ref()
        .map(|dialect| existing_constraints(conn, dialect))
        .unwrap_or_default();
    for name in names.iter().filter(|name| !missing.contains(name.as_str())) {
        ensure_columns(facade, conn, name, &mut counts);
        ensure_indexes(facade, conn, name, &existing, &online, &mut counts);
        ensure_fts(facade, conn, name, &existing, &mut counts);
        ensure_vector(facade, conn, group, name, &existing, &mut counts);
    }
    if !skip_fk {
        if counts.tables_created > 0 {
            tracing::info!("Tables were created, checking FKs for all entities in group {group}");
        }
        let fk_columns = dialect
            .as_ref()
            .map(|dialect| existing_fk_columns(conn, dialect))
            .unwrap_or_default();
        for name in names
            .iter()
            .filter(|name| !missing.contains(name.as_str()))
            .filter(|name| fks_for_existing || created.contains(name.as_str()))
        {
            ensure_fks(facade, conn, name, &existing, &fk_columns, &online, &mut counts);
        }
    } else {
        tracing::info!("Not checking foreign keys for group {group}, disable-fk-create is set");
    }
    counts.failed_tables = missing.into_iter().map(str::to_string).collect();
    Ok(counts)
}

/// The lower-case index and foreign key constraint names in the current schema. Empty when they cannot be read:
/// each statement then runs and an object that is there is skipped by its error.
fn existing_constraints(conn: &mut dyn DbConnection, dialect: &Dialect) -> HashSet<String> {
    let queries: Vec<String> = if is_sqlite(dialect) {
        vec!["SELECT name FROM sqlite_master WHERE type = 'index'".to_string()]
    } else if is_mysql(dialect) {
        vec![
            "SELECT DISTINCT index_name FROM information_schema.statistics WHERE table_schema = database()".to_string(),
            "SELECT constraint_name FROM information_schema.table_constraints WHERE constraint_schema = database() \
             AND constraint_type = 'FOREIGN KEY'"
                .to_string(),
        ]
    } else if dialect.name.starts_with("postgres") {
        vec![
            "SELECT i.relname FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid \
             JOIN pg_namespace n ON n.oid = i.relnamespace WHERE n.nspname = current_schema()"
                .to_string(),
            "SELECT constraint_name FROM information_schema.table_constraints WHERE constraint_schema = \
             current_schema() AND constraint_type = 'FOREIGN KEY'"
                .to_string(),
        ]
    } else {
        Vec::new()
    };
    let mut names = HashSet::new();
    for sql in queries {
        match query_conn(conn, &sql, &[]) {
            Ok(rows) => names.extend(rows.iter().filter_map(|row| {
                row.columns
                    .first()
                    .and_then(|(_, value)| value.as_str())
                    .map(str::to_ascii_lowercase)
            })),
            Err(err) => {
                tracing::debug!(error = %err, "Could not read the existing index and foreign key names");
                return HashSet::new();
            }
        }
    }
    names
}

/// The foreign key columns of each table in the current schema, keyed by the lower-case table and referenced table
/// names, as Java's `foreignKeyExists` reads `getImportedKeys`. Empty when they cannot be read: a key is then found by
/// its name only.
type FkColumns = HashMap<(String, String), HashSet<String>>;

fn existing_fk_columns(conn: &mut dyn DbConnection, dialect: &Dialect) -> FkColumns {
    let sql = if is_mysql(dialect) {
        "SELECT table_name, referenced_table_name, column_name FROM information_schema.key_column_usage \
         WHERE table_schema = database() AND referenced_table_name IS NOT NULL"
    } else if dialect.name.starts_with("postgres") {
        "SELECT cl.relname, rf.relname, a.attname FROM pg_constraint c \
         JOIN pg_class cl ON cl.oid = c.conrelid JOIN pg_namespace n ON n.oid = cl.relnamespace \
         JOIN pg_class rf ON rf.oid = c.confrelid \
         JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = ANY (c.conkey) \
         WHERE c.contype = 'f' AND n.nspname = current_schema()"
    } else {
        return FkColumns::new();
    };
    let rows = match query_conn(conn, sql, &[]) {
        Ok(rows) => rows,
        Err(err) => {
            tracing::debug!(error = %err, "Could not read the existing foreign key columns");
            return FkColumns::new();
        }
    };
    let mut columns = FkColumns::new();
    for row in rows {
        let text: Vec<String> = row
            .columns
            .iter()
            .filter_map(|(_, value)| value.as_str().map(str::to_ascii_lowercase))
            .collect();
        if let [table, referenced, column] = text.as_slice() {
            columns
                .entry((table.clone(), referenced.clone()))
                .or_default()
                .insert(column.clone());
        }
    }
    columns
}

/// Whether the table has foreign key columns to `related`'s table for every key field of `relationship`, whatever the
/// key's name, as Java's `foreignKeyExists`.
fn fk_columns_exist(
    fk_columns: &FkColumns,
    entity: &moqui_db::model::EntityDefinition,
    relationship: &moqui_db::model::Relationship,
    related: &moqui_db::model::EntityDefinition,
) -> bool {
    let key = (
        entity.table_name.to_ascii_lowercase(),
        related.table_name.to_ascii_lowercase(),
    );
    fk_columns.get(&key).is_some_and(|columns| {
        relationship.key_pairs.iter().all(|(field, _)| {
            let column = entity
                .field(field)
                .map_or(field.as_str(), |field| field.column_name.as_str());
            columns.contains(&column.to_ascii_lowercase())
        })
    })
}

fn ensure_columns(facade: &EntityFacade, conn: &mut dyn DbConnection, name: &str, counts: &mut Counts) {
    let statements = facade.with_entity(name, |entity, dialect, model| {
        let present = column_names(conn, dialect, &entity.table_name)?;
        let mut statements = Vec::new();
        for field in &entity.fields {
            if has_name(dialect, &present, &physical_column_name(dialect, &field.column_name)) {
                continue;
            }
            match add_column(entity, field, model, dialect) {
                Ok(sql) => statements.push((sql, field.column_name.clone())),
                Err(err) => {
                    tracing::error!(error = %err, "Could not build the column {} for entity {name}", field.column_name);
                    counts.errors += 1;
                }
            }
        }
        Ok(statements)
    });
    let Some(statements) = planned(statements, "columns", name, counts) else {
        return;
    };
    for (sql, column) in statements {
        if run_statement(conn, &sql, &format!("column {column} of entity {name}"), counts) {
            counts.columns += 1;
            tracing::info!("Added column {column} to the table of entity {name}");
        }
    }
}

fn ensure_indexes(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    name: &str,
    existing: &HashSet<String>,
    online: &Online,
    counts: &mut Counts,
) {
    let mut large = None;
    let statements = facade.with_entity(name, |entity, dialect, _| {
        if online.has(dialect, &entity.table_name) {
            large = Some((dialect.clone(), physical_name(dialect, &entity.table_name)));
        }
        let mut statements = Vec::new();
        // As Java's `createIndexes`: `use-indexes="false"` creates none, declared or for foreign keys.
        if !dialect.use_indexes {
            return Ok(statements);
        }
        for index in &entity.indexes {
            if existing.contains(&index.name.to_ascii_lowercase()) || !index_applies(index, dialect) {
                continue;
            }
            if index.fields.is_empty() {
                tracing::warn!("Index {} of entity {name} has no fields, not creating it", index.name);
                continue;
            }
            match create_index(entity, index, dialect) {
                Ok(sql) => {
                    if index.unique && dialect.use_indexes_unique && !index_is_unique(index, dialect) {
                        tracing::warn!(
                            "Index {} of entity {name} is made without unique: database {} has no partial indexes, so only the services keep its rule",
                            index.name,
                            dialect.name
                        );
                    }
                    statements.push((sql, index.name.clone(), index.name.clone()));
                }
                Err(err) => {
                    tracing::error!(error = %err, "Could not build index {} for entity {name}", index.name);
                    counts.errors += 1;
                }
            }
        }
        // Java creates an index on the keys of each foreign key; Postgres does not index them itself. Unlike Java's,
        // one that another index already covers is not made.
        for relationship in foreign_key_indexes(entity, dialect) {
            let index = foreign_key_index_name(entity, relationship, dialect);
            if existing.contains(&index.to_ascii_lowercase()) {
                continue;
            }
            match create_fk_index(entity, relationship, dialect) {
                Ok(sql) => statements.push((sql, index, format!("foreign key to {}", relationship.related))),
                Err(err) => {
                    tracing::error!(
                        error = %err,
                        "Could not build the foreign key index to {} for entity {name}",
                        relationship.related
                    );
                    counts.errors += 1;
                }
            }
        }
        Ok(statements)
    });
    let Some(statements) = planned(statements, "indexes", name, counts) else {
        return;
    };
    for (sql, index, label) in statements {
        let what = format!("index {label} of entity {name}");
        let made = if let Some((dialect, table)) = &large {
            tracing::info!("Building {what} concurrently, table {table} is large");
            let made = run_online(conn, &[online_create_index(&sql, true)], &what);
            if !made {
                counts.errors += 1;
                // what a failed build leaves is invalid: kept up by every write and used by no find
                run_online(conn, &[online_drop_index(dialect, true, table, &index)], &what);
            }
            made
        } else {
            run_statement(conn, &sql, &what, counts)
        };
        if made {
            counts.indexes += 1;
            tracing::info!("Created index {label} for entity {name}");
        }
    }
}

/// The full-text column and index of each `text-fts` field, as Java's `FtsDdl` (see [`fts_index_sql`]), skipped when
/// the index is there. A database this port set up before has an index of another name and shape on the field
/// ([`fts_old_index_name`]); it is dropped, so the field has one full-text index.
fn ensure_fts(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    name: &str,
    existing: &HashSet<String>,
    counts: &mut Counts,
) {
    let statements = facade.with_entity(name, |entity, dialect, _| {
        let mut statements = Vec::new();
        for field in entity.fields.iter().filter(|field| field.field_type == "text-fts") {
            let index = fts_index_name(entity, field, dialect).to_ascii_lowercase();
            let old = fts_old_index_name(entity, field, dialect);
            let drop_old = old.to_ascii_lowercase() != index && existing.contains(&old.to_ascii_lowercase());
            let mut planned = Vec::new();
            match fts_index_sql(entity, field, dialect) {
                Ok(sql) if sql.is_empty() => continue,
                Ok(_) if existing.contains(&index) => {}
                Ok(sql) => planned.extend(sql),
                Err(err) => {
                    tracing::error!(error = %err, "Could not build the full-text index on field {} of entity {name}", field.name);
                    counts.errors += 1;
                    continue;
                }
            }
            let creates = !planned.is_empty();
            if drop_old {
                planned.push(drop_fts_index(entity, &old, dialect));
            }
            if !planned.is_empty() {
                statements.push((planned, creates, field.name.clone()));
            }
        }
        Ok(statements)
    });
    let Some(statements) = planned(statements, "full-text indexes", name, counts) else {
        return;
    };
    for (sql, creates, field) in statements {
        let what = format!("full-text index on field {field} of entity {name}");
        // The column, then its index, then the old index: a statement runs only after the one before it.
        if sql.iter().all(|sql| run_statement(conn, sql, &what, counts)) && creates {
            counts.fts += 1;
            tracing::info!("Created full-text index on field {field} of entity {name}");
        }
    }
}

/// The columns and indexes of the entity's `type="vector"` fields (docs/data/Vector-Search.md): added where the
/// database is Postgres with `pgvector`, with the type of the field's embedding profile. A column of another type (the
/// profile's size or representation changed) is rebuilt only for framework-owned, derived vectors.
/// Application-filled columns need explicit migration. Without `pgvector` nothing is made and the field is marked as not available, which is no error: the feature
/// is absent there.
fn ensure_vector(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    group: &str,
    name: &str,
    existing: &HashSet<String>,
    counts: &mut Counts,
) {
    // (field, type query, add, drop, indexes with names, profile type): what each field needs, or why it has none
    type Plan = (
        String,
        Result<
            (
                moqui_db::sql::Statement,
                Vec<String>,
                Option<String>,
                Vec<(String, String)>,
                String,
            ),
            String,
        >,
    );
    let plans = facade.with_entity(name, |entity, dialect, model| {
        let mut plans: Vec<Plan> = Vec::new();
        if entity.vectors.is_empty() {
            return Ok((entity.full_name.clone(), true, plans));
        }
        if !vector_dialect(dialect) {
            for vector in &entity.vectors {
                plans.push((
                    vector.name.clone(),
                    Err(format!(
                        "its database is {}, and vector fields need Postgres with the pgvector extension",
                        dialect.name
                    )),
                ));
            }
            return Ok((entity.full_name.clone(), false, plans));
        }
        let stamp_type = EntityFacade::vector_stamp_type(entity, dialect, model);
        for vector in &entity.vectors {
            let Some(profile) = facade.embedding_profile(&vector.profile) else {
                plans.push((
                    vector.name.clone(),
                    Err(format!("embedding-profile {} is not in the conf", vector.profile)),
                ));
                continue;
            };
            let column_type = profile.column_type();
            let built = vector_add_sql(entity, vector, dialect, &column_type, &stamp_type).and_then(|add| {
                Ok((
                    vector_type_query(entity, vector, dialect, None),
                    add,
                    vector
                        .framework_filled()
                        .then(|| vector_drop_sql(entity, vector, dialect)),
                    vector_index_sql(entity, vector, dialect, &profile.operator_class())?,
                    column_type,
                ))
            });
            plans.push((vector.name.clone(), built.map_err(|err| err.message().to_string())));
        }
        Ok((entity.full_name.clone(), true, plans))
    });
    let Ok((full_name, postgres, plans)) = plans else {
        return;
    };
    if plans.is_empty() {
        return;
    }
    if !postgres {
        for (field, plan) in plans {
            if let Err(reason) = plan {
                facade.vector_problem(&full_name, &field, reason);
            }
        }
        return;
    }
    if facade.pgvector_of_group(conn, group, true).is_none() {
        tracing::warn!(
            "Entity {full_name} has vector fields, and the database of entity group {group} has no pgvector \
             extension: they are not available (docs/data/Vector-Search.md)"
        );
        for (field, _) in plans {
            facade.vector_problem(
                &full_name,
                &field,
                format!("the database of entity group {group} has no pgvector extension"),
            );
        }
        return;
    }
    for (field, plan) in plans {
        let (query, add, drop, indexes, column_type) = match plan {
            Ok(plan) => plan,
            Err(reason) => {
                tracing::error!("Vector field {field} of entity {full_name} is not available: {reason}");
                counts.errors += 1;
                facade.vector_problem(&full_name, &field, reason);
                continue;
            }
        };
        let what = format!("vector field {field} of entity {full_name}");
        let actual = match query_conn(conn, &query.sql, &query.params) {
            Ok(rows) => rows
                .first()
                .and_then(|row| row.columns.first())
                .map(|(_, value)| moqui_lib::object::to_plain_string(value)),
            Err(err) => {
                tracing::error!(error = %err, "Could not read the column of {what}");
                counts.errors += 1;
                facade.vector_problem(&full_name, &field, "its column could not be read".to_string());
                continue;
            }
        };
        let missing_index = indexes
            .iter()
            .any(|(index, _)| !existing.contains(&index.to_ascii_lowercase()));
        let mut statements: Vec<String> = Vec::new();
        match actual.as_deref() {
            Some(actual) if actual == column_type && !missing_index => {}
            Some(actual) if actual == column_type => {}
            Some(actual) if drop.is_none() || !(actual.starts_with("halfvec(") || actual.starts_with("vector(")) => {
                let reason = format!(
                    "Existing storage ({actual}) is incompatible with {column_type}. Explicit migration required"
                );
                tracing::error!("{what}: {reason}");
                facade.vector_problem(&full_name, &field, reason);
                continue;
            }
            Some(actual) => {
                tracing::warn!(
                    "The column of {what} is {actual} and its embedding profile says {column_type}: dropping its \
                     vectors, which are embedded again"
                );
                statements.extend(drop);
                statements.extend(add.iter().cloned());
            }
            None => statements.extend(add.iter().cloned()),
        }
        let adds = !statements.is_empty();
        if adds || missing_index {
            statements.extend(indexes.iter().map(|(_, sql)| sql.clone()));
        }
        // The columns, then their indexes: a statement runs only after the one before it.
        let mut ok = true;
        for sql in &statements {
            match execute_conn(conn, sql, &[]) {
                Ok(_) => note_ddl(sql),
                Err(err) => {
                    tracing::error!(error = %err, sql = %sql, "Could not create {what}");
                    counts.errors += 1;
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            if adds {
                counts.columns += 1;
                tracing::info!("Created the {column_type} column and indexes of {what}");
            }
            facade.vector_ready(&full_name, &field);
        } else {
            facade.vector_problem(
                &full_name,
                &field,
                "its columns could not be made; see the server log".to_string(),
            );
        }
    }
}

fn ensure_fks(
    facade: &EntityFacade,
    conn: &mut dyn DbConnection,
    name: &str,
    existing: &HashSet<String>,
    fk_columns: &FkColumns,
    online: &Online,
    counts: &mut Counts,
) {
    let statements = facade.with_entity(name, |entity, dialect, model| {
        let mut statements = Vec::new();
        let table = physical_name(dialect, &entity.table_name);
        let large = online.has(dialect, &entity.table_name);
        // SQLite cannot add a foreign key to an existing table, and the browser copy is not the authority.
        // `use-foreign-keys="false"` creates none, as Java.
        if is_sqlite(dialect) || !dialect.use_foreign_keys {
            return Ok(statements);
        }
        for relationship in &entity.relationships {
            if relationship.is_auto_reverse || relationship.relationship_type != "one" {
                continue;
            }
            let key = physical_name(dialect, &foreign_key_name(entity, relationship, dialect));
            if !relationship.key_pairs.is_empty() && existing.contains(&key.to_ascii_lowercase()) {
                if online.unvalidated.contains(&key.to_ascii_lowercase()) {
                    let [_, validate] = online_foreign_key("", dialect, &table, &key);
                    statements.push((vec![validate], relationship.related.clone(), true));
                }
                continue;
            }
            if relationship.key_pairs.is_empty() {
                tracing::warn!(
                    "Relationship {} of entity {name} has no key fields, not creating a foreign key",
                    relationship.name
                );
                continue;
            }
            let Ok(related) = model.entity(&relationship.related) else {
                tracing::error!(
                    "Relationship {} of entity {name} is to unknown entity {}, not creating a foreign key",
                    relationship.name,
                    relationship.related
                );
                counts.errors += 1;
                continue;
            };
            // No foreign key across databases: the startup check warns of the relationship ([`warn_cross_database`]).
            if !facade.same_database(entity.group.as_deref(), related.group.as_deref()) {
                continue;
            }
            // A key Java made under another name (MySQL's `name_fk`, P3-11) is the same key: its columns are there.
            if fk_columns_exist(fk_columns, entity, relationship, related) {
                continue;
            }
            match table_exists_conn(conn, dialect, &related.table_name) {
                Ok(true) if !related.is_view => {}
                Ok(_) => continue,
                Err(err) => {
                    tracing::error!(error = %err, "Could not check the table of {} for a foreign key of entity {name}", related.full_name);
                    counts.errors += 1;
                    continue;
                }
            }
            match create_foreign_key(entity, relationship, related, dialect) {
                Ok(sql) if large => {
                    let sql = online_foreign_key(&sql, dialect, &table, &key).to_vec();
                    statements.push((sql, relationship.related.clone(), true));
                }
                Ok(sql) => statements.push((vec![sql], relationship.related.clone(), false)),
                Err(err) => {
                    tracing::error!(error = %err, "Could not build the foreign key to {} for entity {name}", relationship.related);
                    counts.errors += 1;
                }
            }
        }
        Ok(statements)
    });
    let Some(statements) = planned(statements, "foreign keys", name, counts) else {
        return;
    };
    let mut created = 0;
    for (sql, related, online) in statements {
        let what = format!("foreign key to {related} for entity {name}");
        let made = if online {
            let made = run_online(conn, &sql, &what);
            counts.errors += usize::from(!made);
            made
        } else {
            sql.iter().all(|sql| run_statement(conn, sql, &what, counts))
        };
        created += usize::from(made);
    }
    if created > 0 {
        tracing::info!("Created {created} FKs for entity {name}");
    }
    counts.fks += created;
}

/// The statements planned for one entity, or `None` after logging why they could not be planned.
fn planned<T>(statements: Result<Vec<T>, Error>, what: &str, name: &str, counts: &mut Counts) -> Option<Vec<T>> {
    match statements {
        Ok(statements) => Some(statements),
        Err(err) => {
            tracing::error!(error = %err, "Could not check {what} for entity {name}");
            counts.errors += 1;
            None
        }
    }
}

/// Keep `sql` for a [`EntityFacade::check_tables_ddl`] running on this thread.
fn note_ddl(sql: &str) {
    DDL_LOG.with(|log| {
        if let Some(ran) = log.borrow_mut().as_mut() {
            ran.push(sql.trim().to_string());
        }
    });
}

/// True when the statement ran. An object that already exists is false; a failed statement is logged,
/// counted and false, as Java's `runSqlUpdate` does.
fn run_statement(conn: &mut dyn DbConnection, sql: &str, what: &str, counts: &mut Counts) -> bool {
    match execute_conn(conn, sql, &[]) {
        Ok(_) => {
            note_ddl(sql);
            true
        }
        Err(err) if already_exists(&err) => false,
        Err(err) => {
            tracing::error!(error = %err, sql = %sql, "Could not create {what}");
            counts.errors += 1;
            false
        }
    }
}

thread_local! {
    /// The DDL statements a [`EntityFacade::check_tables_ddl`] ran, while it runs.
    static DDL_LOG: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    /// The schema's tables and their columns, read once for a check of many entities. See [`CatalogScope`].
    static CATALOG: std::cell::RefCell<Option<HashMap<String, Vec<String>>>> = const { std::cell::RefCell::new(None) };
}

/// The schema's tables and columns, read in two queries, answering the table and column probes of one check in
/// place of a query for each entity. Not for SQLite, whose probes stay per table. Dropped at the end of the check.
struct CatalogScope;

impl CatalogScope {
    fn enter(conn: &mut dyn DbConnection, dialect: &Dialect) -> Option<Self> {
        if is_sqlite(dialect) {
            return None;
        }
        let schema = schema_expr(dialect);
        let mut tables: HashMap<String, Vec<String>> = HashMap::new();
        let read = (|| -> Result<(), Error> {
            let sql = format!("SELECT table_name FROM information_schema.tables WHERE table_schema = {schema}");
            for row in query_conn(conn, &sql, &[])? {
                if let Some(name) = row.columns.first().and_then(|(_, value)| value.as_str()) {
                    tables.entry(name.to_string()).or_default();
                }
            }
            let sql =
                format!("SELECT table_name, column_name FROM information_schema.columns WHERE table_schema = {schema}");
            for row in query_conn(conn, &sql, &[])? {
                let mut cells = row.columns.iter().map(|(_, value)| value.as_str());
                if let (Some(Some(table)), Some(Some(column))) = (cells.next(), cells.next()) {
                    tables.entry(table.to_string()).or_default().push(column.to_string());
                }
            }
            Ok(())
        })();
        match read {
            Ok(()) => {
                CATALOG.with(|slot| *slot.borrow_mut() = Some(tables));
                Some(Self)
            }
            Err(err) => {
                tracing::debug!(error = %err, "Could not read the schema catalog, checking each table");
                None
            }
        }
    }
}

impl Drop for CatalogScope {
    fn drop(&mut self) {
        CATALOG.with(|slot| *slot.borrow_mut() = None);
    }
}

/// The catalog's answer for `table`: `Some` with its columns when it has the table (exact or ignoring case), `Some(None)`
/// when it does not, `None` with no catalog in scope.
fn catalog_table(table: &str) -> Option<Option<Vec<String>>> {
    CATALOG.with(|slot| {
        slot.borrow().as_ref().map(|tables| {
            tables
                .get(table)
                .or_else(|| {
                    tables
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(table))
                        .map(|(_, columns)| columns)
                })
                .cloned()
        })
    })
}

/// Note a table or column this check made, so later probes see it.
fn catalog_note(table: &str, columns: &[String]) {
    CATALOG.with(|slot| {
        if let Some(tables) = slot.borrow_mut().as_mut() {
            tables
                .entry(table.to_string())
                .or_default()
                .extend(columns.iter().cloned());
        }
    });
}

pub(super) fn table_exists_conn(conn: &mut dyn DbConnection, dialect: &Dialect, table: &str) -> Result<bool, Error> {
    if let Some(found) = catalog_table(&physical_name(dialect, table)) {
        return Ok(found.is_some());
    }
    let probe = table_probe(dialect, table);
    let rows = query_conn(conn, &probe.sql, &probe.params)?;
    Ok(rows.iter().any(|row| row_matches(&row.columns, table)))
}

fn column_names(conn: &mut dyn DbConnection, dialect: &Dialect, table: &str) -> Result<Vec<String>, Error> {
    if let Some(found) = catalog_table(&physical_name(dialect, table)) {
        return Ok(found.unwrap_or_default());
    }
    let probe = column_probe(dialect, table);
    let rows = query_conn(conn, &probe.sql, &probe.params)?;
    let mut names = Vec::new();
    for row in rows {
        if let Some(Value::String(name)) = row.columns.first().map(|(_, value)| value) {
            names.push(name.clone());
        }
    }
    Ok(names)
}

fn table_probe(dialect: &Dialect, table: &str) -> Probe {
    let table = physical_name(dialect, table);
    let table = table.as_str();
    if is_sqlite(dialect) {
        return Probe {
            sql: "SELECT name FROM sqlite_master WHERE type = 'table' AND lower(name) = lower(?)".to_string(),
            params: vec![Value::string(table)],
            table: table.to_string(),
        };
    }
    Probe {
        sql: format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = {} AND {}",
            schema_expr(dialect),
            table_predicate(dialect)
        ),
        params: vec![Value::string(table)],
        table: table.to_string(),
    }
}

fn column_probe(dialect: &Dialect, table: &str) -> Probe {
    let table = physical_name(dialect, table);
    let table = table.as_str();
    if is_sqlite(dialect) {
        return Probe {
            sql: "SELECT name FROM pragma_table_info(?)".to_string(),
            params: vec![Value::string(table)],
            table: table.to_string(),
        };
    }
    Probe {
        sql: format!(
            "SELECT column_name FROM information_schema.columns WHERE table_schema = {} AND {}",
            schema_expr(dialect),
            table_predicate(dialect)
        ),
        params: vec![Value::string(table)],
        table: table.to_string(),
    }
}

fn table_predicate(dialect: &Dialect) -> &'static str {
    if dialect.name.starts_with("postgres") {
        "table_name = ?"
    } else {
        "lower(table_name) = lower(?)"
    }
}

fn legacy_schema_error(name: &str) -> Error {
    Error::new(format!(
        "legacy Rust SQL names detected for {name}; no automatic migration is performed. \
         Set entity_sql_name_style=legacy to keep the existing schema, or migrate it offline first"
    ))
}

fn exact_table_exists(conn: &mut dyn DbConnection, dialect: &Dialect, table: &str) -> Result<bool, Error> {
    let known = CATALOG.with(|slot| slot.borrow().as_ref().map(|tables| tables.contains_key(table)));
    if let Some(known) = known {
        return Ok(known);
    }
    let sql = if is_sqlite(dialect) {
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?".to_string()
    } else {
        format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = {} AND table_name = ?",
            schema_expr(dialect)
        )
    };
    Ok(query_conn(conn, &sql, &[Value::string(table)])?.iter().any(|row| {
        row.columns
            .first()
            .is_some_and(|(_, value)| value.as_str() == Some(table))
    }))
}

fn schema_expr(dialect: &Dialect) -> &'static str {
    if is_mysql(dialect) {
        "database()"
    } else {
        "current_schema()"
    }
}

fn row_matches(columns: &[(std::sync::Arc<str>, Value)], table: &str) -> bool {
    let Some(Value::String(name)) = columns.first().map(|(_, value)| value) else {
        return false;
    };
    name == table || name.eq_ignore_ascii_case(table)
}

fn has_name(dialect: &Dialect, names: &[String], want: &str) -> bool {
    names.iter().any(|name| name == want)
        || (!dialect.name.starts_with("postgres") && names.iter().any(|name| name.eq_ignore_ascii_case(want)))
}

#[cfg(test)]
#[path = "meta_tests.rs"]
mod tests;
