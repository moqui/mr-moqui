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

//! `org.moqui.dev.DatabaseServices`, the Rust services of the Tools database screens.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::datasource::{datasource_conf, DatasourceKind};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::rust_service;

use crate::{capabilities, DbRef, NOT_AVAILABLE};

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_capabilities)?;
    rust_service!(map, reset_query_stats)?;
    rust_service!(map, check_tables)?;
    // ---- SQL (plans/archive/Tools-Database.md §8): crate::sql_service ----
    crate::sql_service::register(map)?;
    // ---- the data grid (plans/archive/Tools-Database.md §9): crate::grid_service ----
    crate::grid_service::register(map)?;
    // ---- external databases (plans/archive/Tools-Database.md §4.3): crate::ext ----
    crate::ext::register(map)?;
    // ---- settings (plans/archive/Tools-Database.md §4.4): crate::settings ----
    crate::settings::register(map)?;
    // ---------- Schema and jobs (plans/archive/Tools-Database.md §5, §6, §7.3, §7.4) ----------
    crate::register_schema_and_jobs(map)?;
    Ok(())
}

/// The Tools app's root screen: its own authorization (`TOOLS_APP`) decides who may use these services, whatever
/// screen or service calls them.
pub(crate) const TOOLS_SCREEN: &str = "component://tools/screen/Tools.xml";

/// Whether the current user may view the Tools app; when not, an error is added.
pub fn may_view_tools() -> bool {
    match moqui_core::user::authorize_own("AT_XML_SCREEN", TOOLS_SCREEN, "view") {
        Ok(()) => true,
        Err(err) => {
            tracing::info!(error = %err, "Refused a Tools database service");
            add_error("Not authorized for the Tools app");
            false
        }
    }
}

pub(crate) fn text(parameters: &BTreeMap<String, Value>, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

pub(crate) fn flag(parameters: &BTreeMap<String, Value>, key: &str) -> bool {
    match parameters.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(value) => matches!(to_plain_string(value).as_str(), "true" | "Y"),
        None => false,
    }
}

pub(crate) fn add_error(message: impl Into<String>) {
    let message = message.into();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
}

/// Whether `group`'s database is on the embedded cluster this process runs, from the merged conf: its own datasource,
/// else the transactional one, whose database a group without a datasource shares.
pub(crate) fn group_is_embedded(group: &str) -> bool {
    let Some(text) = ExecutionContext::with_current(|ec| ec.factory().conf_text()) else {
        return false;
    };
    let conf = match moqui_lib::node::MNode::parse_shared("moqui-conf", &text) {
        Ok(conf) => conf,
        Err(err) => {
            tracing::warn!(error = %err, "Could not read the conf to tell whether group {group} is embedded");
            return false;
        }
    };
    datasource_conf(&conf, group)
        .or_else(|_| datasource_conf(&conf, "transactional"))
        .is_ok_and(|ds| ds.kind == DatasourceKind::Embedded)
}

/// `get#Capabilities`: what the database `db` allows the Tools screens and why the rest is not available, probed once
/// and kept five minutes (`refresh` probes again). Out: see [`capabilities::Capabilities::to_out`].
fn get_capabilities(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !may_view_tools() {
        return Ok(BTreeMap::new());
    }
    let db = match DbRef::parse(&text(parameters, "db"), facade.default_group()) {
        Ok(db) => db,
        Err(message) => {
            add_error(message);
            return Ok(BTreeMap::new());
        }
    };
    match db {
        DbRef::External(id) => {
            // the external Postgres, MySQL or MariaDB column of §4.1, through the gate
            let Some(group) = crate::ext::external_group(facade, &id) else {
                add_error(NOT_AVAILABLE);
                return Ok(BTreeMap::new());
            };
            let caps = capabilities::group_capabilities(facade, &group, || false, flag(parameters, "refresh"));
            Ok(caps.to_out())
        }
        DbRef::Group(group) => {
            if !facade.group_names().contains(&group) {
                add_error(format!("no entity group named {group}"));
                return Ok(BTreeMap::new());
            }
            let caps = capabilities::group_capabilities(
                facade,
                &group,
                || group_is_embedded(&group),
                flag(parameters, "refresh"),
            );
            Ok(caps.to_out())
        }
    }
}

/// The most of a table check's DDL kept in its audit row; the server log has every statement.
const MAX_AUDITED_DDL: usize = 64 * 1024;

/// `check#Tables`: the table check of `entityNames` (every entity when empty) of the entity groups `groupNames` (all
/// when empty), which forgets what is known of the tables and creates or extends the tables, indexes and keys
/// (`EntityFacade::check_tables_forced`). It runs DDL, so it needs `DATABASE_ADMIN` as the planned jobs of the same
/// screens do, and writes a `DbaTableCheck` audit row with the statements that ran (SEC-TLS-99). Out: `ddl`,
/// `errors`, `failed` (`{entityName, error}`).
fn check_tables(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !may_view_tools() || !crate::group_db::require_admin("Checking the tables runs DDL: it") {
        return Ok(BTreeMap::new());
    }
    let mut names = crate::group_db::list(parameters, "entityNames");
    if names.is_empty() {
        names = facade.with_model(|model| model.entities().iter().map(|entity| entity.full_name.clone()).collect());
    }
    let groups = crate::group_db::list(parameters, "groupNames");
    let entities = names.len();
    let check = facade.check_tables_forced(names, (!groups.is_empty()).then_some(groups.as_slice()));
    audit_table_check(facade, &groups, entities, &check);
    let failed = check
        .failed
        .into_iter()
        .map(|(name, error)| {
            let mut row = indexmap::IndexMap::default();
            row.insert("entityName".to_string(), Value::String(name));
            row.insert("error".to_string(), Value::String(error));
            Value::Map(row)
        })
        .collect();
    Ok(BTreeMap::from([
        (
            "ddl".to_string(),
            Value::List(check.ddl.into_iter().map(Value::String).collect()),
        ),
        (
            "errors".to_string(),
            Value::I64(i64::try_from(check.errors).unwrap_or(i64::MAX)),
        ),
        ("failed".to_string(), Value::List(failed)),
    ]))
}

/// The `DbaTableCheck` audit row of a table check of `entities` entity names in `groups` (all when empty), with the
/// statements that ran: `check#Tables` writes it, and so does a script's `ec.entity.checkTables`
/// (`moqui_core::extension::TableCheckAudit`).
pub(crate) fn audit_table_check(
    facade: &EntityFacade,
    groups: &[String],
    entities: usize,
    check: &moqui_core::entity::ForcedCheck,
) {
    let mut statements = check.ddl.join(";\n");
    if statements.len() > MAX_AUDITED_DDL {
        let mut end = MAX_AUDITED_DDL;
        while !statements.is_char_boundary(end) {
            end -= 1;
        }
        statements.truncate(end);
    }
    crate::audit::record(
        facade,
        &crate::audit::AuditEntry {
            action: "DbaTableCheck",
            db: (groups.len() == 1).then(|| format!("group:{}", groups[0])),
            statement_text: (!statements.is_empty()).then_some(statements),
            is_change: !check.ddl.is_empty(),
            rows_affected: i64::try_from(check.ddl.len()).ok(),
            detail_json: Some(
                serde_json::json!({
                    "groups": groups,
                    "entities": entities,
                    "statements": check.ddl.len(),
                    "errors": check.errors,
                    "failed": check.failed.len(),
                })
                .to_string(),
            ),
            ..crate::audit::AuditEntry::default()
        },
    );
}

moqui_core::extension::submit! {
    moqui_core::extension::TableCheckAudit { record: audit_table_check }
}

/// `reset#QueryStats`: forget the entity facade's statement stats of this instance (`ec.entity.clearQueryStats()`),
/// with the `DATABASE_ADMIN` permission, and write a `DbaStatsReset` audit row.
fn reset_query_stats(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !may_view_tools() {
        return Ok(BTreeMap::new());
    }
    if !moqui_core::user::has_permission("DATABASE_ADMIN").unwrap_or(false) {
        add_error("Resetting statement stats needs the DATABASE_ADMIN permission");
        return Ok(BTreeMap::new());
    }
    moqui_core::entity::query_stats::clear();
    crate::audit::record(
        facade,
        &crate::audit::AuditEntry {
            action: "DbaStatsReset",
            is_change: true,
            detail_json: Some(r#"{"stats":"entity-facade"}"#.to_string()),
            ..crate::audit::AuditEntry::default()
        },
    );
    Ok(BTreeMap::new())
}
