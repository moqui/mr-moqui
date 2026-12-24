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

//! The rewrap of encrypted fields (plans/archive/Sealed-Secrets.md §3.2, §3.11): each stored value of an `encrypt="true"`
//! field, and each audit copy of one, moved to `v2` under the active field key version, with its blind index; the count
//! of values still in a format of Moqui Java; and the "v2 only" mark an entity gets once it holds none.
//!
//! The rewrap reads and writes the stored values themselves, not through a find or an update: nothing a caller sees
//! changes (the plaintext is the same, so a cached value stays right), no audit row or ECA rule runs, and
//! `lastUpdatedStamp` is kept. Each row is written only if its stored values are still the ones read
//! (compare-and-swap), so a write made meanwhile is never overwritten; a page of rows is one transaction. A rewrap that
//! stops (a restart) is started again from the first row: a value already in the current form is left as it is, so a
//! second run writes only what the first did not.

use std::sync::Arc;

use moqui_db::model::{blind_index_name, EntityDefinition};
use moqui_db::sql::{self, Condition, FieldRef, LimitOffset, OrderBy};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use super::crypto::{blind_index, is_v2, open_v2, seal_v2, FieldAd, FieldKeys, V2_PREFIX};
use super::exec::{execute_tx, query_tx};
use super::facade::EntityFacade;
use super::field_rw::{is_hex_ciphertext, open_audit_copy, seal_audit_copy, AuditSide, AUDIT_TOO_LONG};
use super::params::{entity_columns, map_row};
use super::value::FieldMap;

const AUDIT_ENTITY: &str = "moqui.entity.EntityAuditLog";

/// Rows read and written per page, each page one transaction.
pub const PAGE_SIZE: i64 = 500;

/// What a rewrap did for one entity, or for the audit copies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RewrapReport {
    pub entity_name: String,
    /// Rows written in the current form.
    pub rewrapped: u64,
    /// Rows left as they were: a value that does not open, one in a Java format of an entity marked "v2 only", or a row
    /// written by someone else meanwhile. Each is logged.
    pub skipped: u64,
    /// Values still in a format of Moqui Java once the rewrap is done.
    pub old_format_left: u64,
}

/// Where the "v2 only" mark of each entity is kept (plans/archive/Sealed-Secrets.md §3.2, No fallback): `seal.json`, set by
/// the framework's seal, so a writer of the database cannot clear it. An entity so marked has no value in a format of
/// Moqui Java: such a value read from it is refused, never read as Java's ciphertext or as plaintext.
pub trait V2OnlyStore: Send + Sync {
    /// Whether `entity` (a full name) is marked.
    fn is_v2_only(&self, entity: &str) -> bool;

    /// Mark `entity`; marking it again does nothing.
    ///
    /// # Errors
    ///
    /// The mark cannot be kept (sealed, no seal, the file cannot be written).
    fn mark_v2_only(&self, entity: &str) -> Result<(), Error>;
}

/// The non-view entities with an encrypted field, sorted.
#[must_use]
pub fn encrypted_entity_names(facade: &EntityFacade) -> Vec<String> {
    facade.with_model(|model| {
        let mut names: Vec<String> = model
            .entities()
            .iter()
            .filter(|entity| !entity.is_view && entity.fields.iter().any(|field| field.encrypt))
            .map(|entity| entity.full_name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    })
}

/// The number of values of `entity_name`'s encrypted fields still in a format of Moqui Java (not `v2`).
///
/// # Errors
///
/// An unknown entity, or the count cannot be read.
pub fn old_format_count(facade: &EntityFacade, entity_name: &str) -> Result<u64, Error> {
    if !facade.table_ready(entity_name) {
        return Ok(0);
    }
    let pattern = format!("{V2_PREFIX}%");
    let mut total = 0_u64;
    let fields: Vec<String> = facade.with_entity(entity_name, |entity, _, _| Ok(encrypted_names(entity)))?;
    for field in fields {
        let condition = Condition::and(vec![
            Condition::is_not_null(field.as_str()),
            Condition::NotLike(FieldRef::new(&field), Value::string(&pattern)),
        ]);
        let (statement, tx) = facade.with_group(entity_name, |entity, dialect, _, tx| {
            Ok((sql::count(entity, dialect, Some(&condition))?, tx.clone()))
        })?;
        let rows = query_tx(&tx, &statement.sql, &statement.params)?;
        total += rows
            .first()
            .and_then(|row| row.columns.first())
            .map_or(0, |(_, value)| count_of(value));
    }
    Ok(total)
}

/// The audited encrypted fields of the non-view entities, as (entity, field).
fn audited_encrypted_fields(facade: &EntityFacade) -> Vec<(String, String)> {
    facade.with_model(|model| {
        let mut out = Vec::new();
        for entity in model.entities() {
            if entity.is_view {
                continue;
            }
            for field in &entity.fields {
                if field.encrypt && field.enable_audit_log.is_some() {
                    out.push((entity.full_name.clone(), field.name.clone()));
                }
            }
        }
        out
    })
}

/// The condition of an audit copy of `field` of `entity` in `column` that is neither `v2` nor the marker of a copy too
/// long to keep.
fn old_audit_copy(entity: &str, field: &str, column: &str) -> Condition {
    let not_like = |prefix: &str| Condition::NotLike(FieldRef::new(column), Value::string(format!("{prefix}%")));
    Condition::and(vec![
        Condition::equals("changedEntityName", Value::string(entity)),
        Condition::equals("changedFieldName", Value::string(field)),
        Condition::is_not_null(column),
        not_like(V2_PREFIX),
        not_like(AUDIT_TOO_LONG),
    ])
}

/// The number of audit copies of encrypted fields still in a format of Moqui Java: neither `v2` nor the marker of a copy
/// too long to keep.
///
/// # Errors
///
/// The count cannot be read.
pub fn old_format_audit_count(facade: &EntityFacade) -> Result<u64, Error> {
    if !facade.table_ready(AUDIT_ENTITY) {
        return Ok(0);
    }
    let mut total = 0_u64;
    for (entity, field) in audited_encrypted_fields(facade) {
        for column in [AuditSide::Old.column(), AuditSide::New.column()] {
            let condition = old_audit_copy(&entity, &field, column);
            let (statement, tx) = facade.with_group(AUDIT_ENTITY, |audit, dialect, _, tx| {
                Ok((sql::count(audit, dialect, Some(&condition))?, tx.clone()))
            })?;
            let rows = query_tx(&tx, &statement.sql, &statement.params)?;
            total += rows
                .first()
                .and_then(|row| row.columns.first())
                .map_or(0, |(_, value)| count_of(value));
        }
    }
    Ok(total)
}

/// A stored value of an encrypted field that is not `v2` ([`first_old_value`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldValue {
    pub entity: String,
    pub field: String,
    /// It is a copy of the field's value in the audit log.
    pub audit_copy: bool,
    /// It has the form of Moqui Java's ciphertext (hex, or a colon in it, as a read tells them apart); else it is text
    /// that was never encrypted.
    pub java: bool,
}

/// The first value that is not `v2` in an encrypted field or in the audit log, for the check at the start of a server:
/// no table is read past it. An entity marked "v2 only" holds none a rewrap would move, so it is not read.
///
/// # Errors
///
/// None was found where it could be read, and a table could not be; each such table is logged and the rest go on.
pub fn first_old_value(facade: &EntityFacade) -> Result<Option<OldValue>, Error> {
    let mut unread = 0;
    let mut first = |table: &str, column: &str, condition: &Condition| {
        first_text(facade, table, column, condition).unwrap_or_else(|err| {
            tracing::error!(error = %err, "could not look for old-format values in {table}");
            unread += 1;
            None
        })
    };
    let found = |entity: &str, field: &str, audit_copy, stored: &str| OldValue {
        entity: entity.to_string(),
        field: field.to_string(),
        audit_copy,
        java: stored.contains(':') || is_hex_ciphertext(stored),
    };
    for name in encrypted_entity_names(facade) {
        if facade.is_v2_only(&name) {
            continue;
        }
        for field in facade.with_entity(&name, |entity, _, _| Ok(encrypted_names(entity)))? {
            let condition = Condition::and(vec![
                Condition::is_not_null(field.as_str()),
                Condition::NotLike(FieldRef::new(&field), Value::string(format!("{V2_PREFIX}%"))),
            ]);
            if let Some(stored) = first(&name, &field, &condition) {
                return Ok(Some(found(&name, &field, false, &stored)));
            }
        }
    }
    for (entity, field) in audited_encrypted_fields(facade) {
        for column in [AuditSide::Old.column(), AuditSide::New.column()] {
            if let Some(stored) = first(AUDIT_ENTITY, column, &old_audit_copy(&entity, &field, column)) {
                return Ok(Some(found(&entity, &field, true, &stored)));
            }
        }
    }
    match unread {
        0 => Ok(None),
        unread => Err(Error::new(format!("{unread} fields could not be read"))),
    }
}

/// The first encrypted field that holds a value sealed under the key version `key_id`, as `entity.field`, or the audit
/// log's column that does (a copy of a field no longer audited too): the version cannot go while there is one.
///
/// # Errors
///
/// A table could not be read: whether it holds one is not known.
pub fn first_value_under(facade: &EntityFacade, key_id: &str) -> Result<Option<String>, Error> {
    let holds = |entity: &str, column: &str| {
        let under = Condition::Begins(FieldRef::new(column), Value::string(format!("{V2_PREFIX}{key_id}:")));
        first_text(facade, entity, column, &under).map(|found| found.is_some())
    };
    for name in encrypted_entity_names(facade) {
        for field in facade.with_entity(&name, |entity, _, _| Ok(encrypted_names(entity)))? {
            if holds(&name, &field)? {
                return Ok(Some(format!("{name}.{field}")));
            }
        }
    }
    for column in [AuditSide::Old.column(), AuditSide::New.column()] {
        if holds(AUDIT_ENTITY, column)? {
            return Ok(Some(format!("{AUDIT_ENTITY}.{column}")));
        }
    }
    Ok(None)
}

/// The stored text of `column` in one row of `entity_name` that meets `condition`, if there is one.
fn first_text(
    facade: &EntityFacade,
    entity_name: &str,
    column: &str,
    condition: &Condition,
) -> Result<Option<String>, Error> {
    if !facade.table_ready(entity_name) {
        return Ok(None);
    }
    let one = LimitOffset {
        limit: Some(1),
        offset: None,
    };
    let (statement, tx) = facade.with_group(entity_name, |entity, dialect, _, tx| {
        let statement = sql::select(entity, dialect, &[FieldRef::new(column)], Some(condition), &[], one)?;
        Ok((statement, tx.clone()))
    })?;
    let rows = query_tx(&tx, &statement.sql, &statement.params)?;
    Ok(rows
        .first()
        .and_then(|row| row.columns.first())
        .map(|(_, value)| to_plain_string(value)))
}

fn count_of(value: &Value) -> u64 {
    to_plain_string(value).parse().unwrap_or(0)
}

/// Rewrap every row of `entity_name` ([`rewrap_entity_in_pages`] with [`PAGE_SIZE`]).
///
/// # Errors
///
/// See [`rewrap_entity_in_pages`].
pub fn rewrap_entity(facade: &EntityFacade, entity_name: &str) -> Result<RewrapReport, Error> {
    rewrap_entity_in_pages(facade, entity_name, PAGE_SIZE)
}

/// Move every value of `entity_name`'s encrypted fields that is not `v2` under the active key version to it, with
/// its blind index, `page_size` rows a page in primary key order; then count what is left, and mark the entity "v2
/// only" when nothing is. A row that will not move is logged and the rest go on.
///
/// # Errors
///
/// No field key (encryption off, or sealed), an unknown entity, or a page that cannot be read.
pub fn rewrap_entity_in_pages(facade: &EntityFacade, entity_name: &str, page_size: i64) -> Result<RewrapReport, Error> {
    let Some(keys) = facade.field_keys()? else {
        return Err(Error::new(
            "field encryption is off (no entity-facade@crypt-pass): there is nothing to rewrap",
        ));
    };
    let (full_name, pk_names, fields, blind) = facade.with_entity(entity_name, |entity, _, _| {
        Ok((
            entity.full_name.clone(),
            entity
                .pk_field_names()
                .iter()
                .map(|name| (*name).to_string())
                .collect::<Vec<_>>(),
            encrypted_names(entity),
            entity
                .fields
                .iter()
                .filter(|field| field.blind_index)
                .map(|field| field.name.clone())
                .collect::<Vec<_>>(),
        ))
    })?;
    let mut report = RewrapReport {
        entity_name: full_name.clone(),
        ..RewrapReport::default()
    };
    if fields.is_empty() || pk_names.is_empty() || !facade.table_ready(&full_name) {
        return Ok(report);
    }
    let v2_only = facade.is_v2_only(&full_name);
    let selected: Vec<String> = pk_names
        .iter()
        .chain(fields.iter())
        .cloned()
        .chain(blind.iter().map(|name| blind_index_name(name)))
        .collect();
    let mut last: Option<FieldMap> = None;
    loop {
        let page = read_page(
            facade,
            &full_name,
            &pk_names,
            &fields,
            &selected,
            last.as_ref(),
            page_size,
        )?;
        let read = page.len();
        let mut writes: Vec<(FieldMap, FieldMap)> = Vec::new();
        for row in page {
            last = Some(row.clone());
            match moved_row(facade, &keys, &full_name, &pk_names, &fields, &blind, &row, v2_only) {
                Ok(Some(set)) => writes.push((row, set)),
                Ok(None) => {}
                Err(err) => {
                    report.skipped += 1;
                    tracing::error!(
                        error = %err,
                        "rewrap: {full_name} row {} left as it is",
                        pk_text(&pk_names, &row)
                    );
                }
            }
        }
        if !writes.is_empty() {
            let (written, lost) = write_page(facade, &full_name, &pk_names, writes)?;
            report.rewrapped += written;
            report.skipped += lost;
        }
        if i64::try_from(read).unwrap_or(i64::MAX) < page_size {
            break;
        }
    }
    report.old_format_left = old_format_count(facade, &full_name)?;
    if report.old_format_left == 0 && !v2_only {
        if let Err(err) = facade.mark_v2_only(&full_name) {
            tracing::warn!(error = %err, "rewrap: {full_name} holds only v2 values but could not be marked so");
        }
    }
    Ok(report)
}

fn encrypted_names(entity: &EntityDefinition) -> Vec<String> {
    entity
        .fields
        .iter()
        .filter(|field| field.encrypt)
        .map(|field| field.name.clone())
        .collect()
}

/// A page of stored rows: the key, the encrypted fields and their blind indexes, after `last` in key order.
fn read_page(
    facade: &EntityFacade,
    entity_name: &str,
    pk_names: &[String],
    fields: &[String],
    selected: &[String],
    last: Option<&FieldMap>,
    page_size: i64,
) -> Result<Vec<FieldMap>, Error> {
    let mut parts = vec![Condition::or(
        fields
            .iter()
            .map(|name| Condition::is_not_null(name.as_str()))
            .collect(),
    )];
    if let Some(last) = last {
        parts.push(key_after(pk_names, last));
    }
    let condition = Condition::and(parts);
    let order: Vec<OrderBy> = pk_names.iter().map(|name| OrderBy::asc(name.as_str())).collect();
    let page = LimitOffset {
        limit: Some(page_size),
        offset: None,
    };
    let (statement, columns, tx) = facade.with_group(entity_name, |entity, dialect, model, tx| {
        let refs: Vec<FieldRef> = selected.iter().map(FieldRef::new).collect();
        let statement = sql::select(entity, dialect, &refs, Some(&condition), &order, page)?;
        let mut columns = entity_columns(entity, model);
        columns.retain(|(name, _)| selected.iter().any(|wanted| wanted.as_str() == &**name));
        Ok((statement, columns, tx.clone()))
    })?;
    let rows = query_tx(&tx, &statement.sql, &statement.params)?;
    Ok(rows.into_iter().map(|row| map_row(&columns, row)).collect())
}

/// The rows whose key sorts after `last`'s: `p1 > v1 OR (p1 = v1 AND p2 > v2) OR ...`.
fn key_after(pk_names: &[String], last: &FieldMap) -> Condition {
    let value = |name: &String| last.get(name.as_str()).cloned().unwrap_or(Value::Null);
    let mut options = Vec::with_capacity(pk_names.len());
    for (index, name) in pk_names.iter().enumerate() {
        let mut parts: Vec<Condition> = pk_names[..index]
            .iter()
            .map(|before| Condition::equals(before.as_str(), value(before)))
            .collect();
        parts.push(Condition::greater(name.as_str(), value(name)));
        options.push(Condition::and(parts));
    }
    Condition::or(options)
}

fn pk_text(pk_names: &[String], row: &FieldMap) -> String {
    pk_names
        .iter()
        .map(|name| row.get(name.as_str()).map(to_plain_string).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("::")
}

/// The values to write for `row`: each encrypted field not `v2` under the active key, sealed again, and each blind
/// index not under it, made again; `None` when the row is current.
#[allow(clippy::too_many_arguments)]
fn moved_row(
    facade: &EntityFacade,
    keys: &FieldKeys,
    entity: &str,
    pk_names: &[String],
    fields: &[String],
    blind: &[String],
    row: &FieldMap,
    v2_only: bool,
) -> Result<Option<FieldMap>, Error> {
    let pk: Vec<String> = pk_names
        .iter()
        .map(|name| {
            row.get(name.as_str())
                .map(super::field_rw::audit_value_text)
                .unwrap_or_default()
        })
        .collect();
    let current = format!("{V2_PREFIX}{}:", keys.active_id());
    let mut set = FieldMap::new();
    for field in fields {
        let Some(stored) = row.get(field.as_str()).and_then(Value::as_str) else {
            continue;
        };
        let is_blind = blind.iter().any(|name| name == field);
        let index_name = blind_index_name(field);
        let index_current = !is_blind
            || row
                .get(index_name.as_str())
                .and_then(Value::as_str)
                .is_some_and(|index| index.starts_with(&format!("{}:", keys.active_id())));
        if stored.starts_with(&current) && index_current {
            continue;
        }
        let ad = FieldAd { entity, field, pk: &pk };
        let plain = if is_v2(stored) {
            open_v2(keys, &ad, stored)?
        } else {
            old_plain(facade, entity, field, stored, v2_only)?
        };
        if !stored.starts_with(&current) {
            set.insert(Arc::from(field.as_str()), Value::string(seal_v2(keys, &ad, &plain)));
        }
        if is_blind {
            let index = blind_index(keys, entity, field, &plain);
            set.insert(Arc::from(index_name.as_str()), Value::string(index));
        }
    }
    Ok((!set.is_empty()).then_some(set))
}

/// The text of a value in a format of Moqui Java, while a migration reads those (`crypt-read-java`); refused for an entity
/// marked "v2 only", where only a writer of the database could have put it.
fn old_plain(facade: &EntityFacade, entity: &str, field: &str, stored: &str, v2_only: bool) -> Result<String, Error> {
    if v2_only {
        return Err(Error::new(format!(
            "field {field} of {entity} holds a value that is not v2, and the entity is marked v2 only: a writer of the \
             database put it there"
        )));
    }
    match facade.java_plain(stored) {
        Ok(plain) => Ok(plain),
        // plaintext stored by a migration is moved only while the migration asks for it (crypt-read-plain); text that may
        // be Java's hex ciphertext only once Java's formats are tried too, or the rewrap would seal the ciphertext as
        // if it were the value
        Err(_)
            if facade.crypt_read_plain()
                && !stored.contains(':')
                && (facade.crypt_read_java() || !is_hex_ciphertext(stored)) =>
        {
            Ok(stored.to_string())
        }
        Err(err) => Err(err),
    }
}

/// The savepoint each row of a page is written under.
const ROW_SAVEPOINT: &str = "moqui_rewrap_row";

/// Write each row's new values if its stored values are still the ones read; one transaction for the page, each row
/// under a savepoint of its own, so a row whose write fails is rolled back alone and the page's other rows are kept (on
/// Postgres a failed statement would otherwise abort the transaction, and its commit roll back the rows counted
/// written). Gives the rows written and those another writer changed meanwhile or that failed; a page whose commit
/// fails gives an error, and its rows are counted by no one.
fn write_page(
    facade: &EntityFacade,
    entity_name: &str,
    pk_names: &[String],
    writes: Vec<(FieldMap, FieldMap)>,
) -> Result<(u64, u64), Error> {
    let tx = facade.transactions_for(entity_name)?;
    let scope = tx.scope(None)?;
    let mut written = 0_u64;
    let mut lost = 0_u64;
    for (row, set) in writes {
        let mut checks: Vec<Condition> = pk_names
            .iter()
            .map(|name| Condition::equals(name.as_str(), row.get(name.as_str()).cloned().unwrap_or(Value::Null)))
            .collect();
        for name in set.keys() {
            checks.push(match row.get(&**name).filter(|value| !value.is_null()) {
                Some(value) => Condition::equals(&**name, value.clone()),
                None => Condition::is_null(&**name),
            });
        }
        let condition = Condition::and(checks);
        let columns: Vec<&str> = set.keys().map(|name| &**name).collect();
        let statement = facade.with_group(entity_name, |entity, dialect, _, _| {
            sql::update(entity, dialect, &columns, Some(&condition))
        })?;
        let params: Vec<Value> = set.values().cloned().chain(statement.params.iter().cloned()).collect();
        tx.with_connection(|conn| conn.savepoint(ROW_SAVEPOINT))?;
        match execute_tx(&tx, &statement.sql, &params) {
            Ok(changed) => {
                tx.with_connection(|conn| conn.release_savepoint(ROW_SAVEPOINT))?;
                if changed == 0 {
                    lost += 1;
                    tracing::info!(
                        "rewrap: {entity_name} row {} changed meanwhile; left to its writer",
                        pk_text(pk_names, &row)
                    );
                } else {
                    written += 1;
                }
            }
            Err(err) => {
                lost += 1;
                tracing::error!(error = %err, "rewrap: {entity_name} row {} not written", pk_text(pk_names, &row));
                // the row's write alone is undone; a rollback that fails leaves the page's transaction unusable
                tx.with_connection(|conn| conn.rollback_to_savepoint(ROW_SAVEPOINT))?;
            }
        }
    }
    scope.commit()?;
    Ok((written, lost))
}

/// Move each audit copy of an encrypted field to `v2` bound to its own audit row under the active key: a copy in a
/// format of Moqui Java, one under an earlier key version, and one bound to the live row's key (written before the
/// audit row's key was its associated data). A marker of a copy too long to keep is left as it is.
///
/// # Errors
///
/// No field key, or a page that cannot be read.
pub fn rewrap_audit_copies(facade: &EntityFacade, page_size: i64) -> Result<RewrapReport, Error> {
    let Some(keys) = facade.field_keys()? else {
        return Err(Error::new(
            "field encryption is off (no entity-facade@crypt-pass): there is nothing to rewrap",
        ));
    };
    let mut report = RewrapReport {
        entity_name: AUDIT_ENTITY.to_string(),
        ..RewrapReport::default()
    };
    if !facade.table_ready(AUDIT_ENTITY) {
        return Ok(report);
    }
    let audited = audited_encrypted_fields(facade);
    let pk_names = vec!["auditHistorySeqId".to_string()];
    let columns = ["oldValueText".to_string(), "newValueText".to_string()];
    let selected: Vec<String> = [
        "auditHistorySeqId",
        "oldValueText",
        "newValueText",
        "pkPrimaryValue",
        "pkSecondaryValue",
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect();
    let current = format!("{V2_PREFIX}{}:", keys.active_id());
    for (entity, field) in audited {
        let mut last: Option<FieldMap> = None;
        loop {
            let mut parts = vec![
                Condition::equals("changedEntityName", Value::string(&entity)),
                Condition::equals("changedFieldName", Value::string(&field)),
            ];
            if let Some(last) = &last {
                parts.push(key_after(&pk_names, last));
            }
            let condition = Condition::and(parts);
            let (statement, row_columns, tx) = facade.with_group(AUDIT_ENTITY, |audit, dialect, model, tx| {
                let refs: Vec<FieldRef> = selected.iter().map(FieldRef::new).collect();
                let order = [OrderBy::asc("auditHistorySeqId")];
                let page = LimitOffset {
                    limit: Some(page_size),
                    offset: None,
                };
                let statement = sql::select(audit, dialect, &refs, Some(&condition), &order, page)?;
                let mut row_columns = entity_columns(audit, model);
                row_columns.retain(|(name, _)| selected.iter().any(|wanted| wanted.as_str() == &**name));
                Ok((statement, row_columns, tx.clone()))
            })?;
            let rows: Vec<FieldMap> = query_tx(&tx, &statement.sql, &statement.params)?
                .into_iter()
                .map(|row| map_row(&row_columns, row))
                .collect();
            let read = rows.len();
            let mut writes = Vec::new();
            for row in rows {
                last = Some(row.clone());
                let audit_id = row.get("auditHistorySeqId").map(to_plain_string).unwrap_or_default();
                let live_pk: Vec<String> = ["pkPrimaryValue", "pkSecondaryValue"]
                    .iter()
                    .filter_map(|name| row.get(*name).filter(|value| !value.is_null()).map(to_plain_string))
                    .collect();
                let mut set = FieldMap::new();
                let mut failed = false;
                for (column, side) in columns.iter().zip([AuditSide::Old, AuditSide::New]) {
                    let Some(stored) = row.get(column.as_str()).and_then(Value::as_str) else {
                        continue;
                    };
                    if stored.starts_with(AUDIT_TOO_LONG) {
                        continue;
                    }
                    let opened = if is_v2(stored) {
                        let bound_here = stored.starts_with(&current)
                            && open_audit_copy(facade, &entity, &field, &audit_id, side, &[], stored).is_ok();
                        if bound_here {
                            continue;
                        }
                        open_audit_copy(facade, &entity, &field, &audit_id, side, &live_pk, stored)
                    } else {
                        old_plain(facade, &entity, &field, stored, false)
                    };
                    match opened.and_then(|plain| seal_audit_copy(facade, &entity, &field, &audit_id, side, &plain)) {
                        Ok(sealed) => {
                            set.insert(Arc::from(column.as_str()), Value::string(sealed));
                        }
                        Err(err) => {
                            failed = true;
                            tracing::error!(
                                error = %err,
                                "rewrap: audit row {audit_id} of {entity}.{field} left as it is"
                            );
                        }
                    }
                }
                if failed {
                    report.skipped += 1;
                }
                if !set.is_empty() {
                    writes.push((row, set));
                }
            }
            if !writes.is_empty() {
                let (written, lost) = write_page(facade, AUDIT_ENTITY, &pk_names, writes)?;
                report.rewrapped += written;
                report.skipped += lost;
            }
            if i64::try_from(read).unwrap_or(i64::MAX) < page_size {
                break;
            }
        }
    }
    Ok(report)
}

/// Rewrap every entity with an encrypted field whose name `filter` matches (all when empty, as
/// [`super::info::all_entity_names`] matches), then the audit copies; one entity that fails is logged and the rest go
/// on.
#[must_use]
pub fn rewrap_all(facade: &EntityFacade, filter: &str) -> Vec<RewrapReport> {
    let mut reports = Vec::new();
    let wanted = super::info::all_entity_names(facade, filter);
    for name in encrypted_entity_names(facade) {
        if !wanted.contains(&name) {
            continue;
        }
        match rewrap_entity(facade, &name) {
            Ok(report) => reports.push(report),
            Err(err) => tracing::error!(error = %err, "rewrap: {name} not rewrapped"),
        }
    }
    match rewrap_audit_copies(facade, PAGE_SIZE) {
        Ok(report) => reports.push(report),
        Err(err) => tracing::error!(error = %err, "rewrap: the audit copies not rewrapped"),
    }
    reports
}

#[cfg(test)]
#[path = "rewrap_tests.rs"]
mod tests;
