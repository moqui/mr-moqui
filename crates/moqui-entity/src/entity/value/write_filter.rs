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

//! The user's entity filters on a write. Where a find of the entity would be filtered, a write is held to the same
//! conditions, as Postgres row security holds one (`USING` and `WITH CHECK`): an update or a delete with the row as it is
//! stored, and a create, or an update of a field they read, with the row as it will be stored. The conditions are the
//! find's own ([`EntityHooks::write_filter`]). The stored row is held to them in memory when the write read it, and else
//! by the statement itself, whose `WHERE` they join: nothing is read for it, and nothing can change between the check
//! and the write. A held write (a transaction cache, a simulation) has no statement, so its row is read by key.
//!
//! A stored row outside the filters is refused as one that is not there, with the same error: only the log says which.
//!
//! [`EntityHooks::write_filter`]: crate::hooks::EntityHooks::write_filter

use std::collections::BTreeSet;
use std::sync::Arc;

use super::{
    bind_columns, cache, delete, execute_own_tx, keys_conditions, pk_condition, present_columns, update, Condition,
    EntityArtifact, EntityFacade, EntityValue, Error, FieldMap, RustOnlyEntityHits, Value, STAMP,
};
use crate::hooks::{OutsideWrite, WriteCheck};
use crate::transaction::TransactionManager;

/// The conditions a write is held to, and the fields they read.
pub(in crate::entity) struct WriteFilter {
    conditions: Vec<(String, Condition)>,
    fields: BTreeSet<String>,
    refuse: bool,
}

impl WriteFilter {
    /// The rows of `keys` that meet the filters, for the statement that writes them.
    pub(in crate::entity) fn held_to(&self, keys: Condition) -> Condition {
        let mut parts = vec![keys];
        parts.extend(self.conditions.iter().map(|(_, condition)| condition.clone()));
        Condition::and(parts)
    }

    /// Whether a write outside the filters is refused, and not only logged.
    pub(in crate::entity) const fn refuses(&self) -> bool {
        self.refuse
    }
}

impl EntityFacade {
    /// The filters a write of `entity_name` is held to, by the record that authorized the `AT_ENTITY` frame on top of the
    /// stack; `None` when none applies.
    pub(in crate::entity) fn write_filter(&self, entity_name: &str) -> Option<WriteFilter> {
        let filters = (crate::hooks::get().write_filter)(entity_name)?;
        let mut fields = BTreeSet::new();
        let conditions = filters
            .conditions
            .into_iter()
            .map(|(id, condition)| {
                let condition = cache::typed_condition(self, entity_name, Some(&condition)).unwrap_or(condition);
                cache::condition_fields(&condition, &mut fields);
                (id, condition)
            })
            .collect();
        Some(WriteFilter {
            conditions,
            fields,
            refuse: filters.refuse,
        })
    }

    /// Hold `row` to the filters: true when it meets them. A row outside them goes to
    /// [`EntityHooks::outside_write`](crate::hooks::EntityHooks::outside_write) with every field `whole` gives: false when
    /// the write goes on for all that, else the error that refuses it. A stored row is then one that is not there.
    fn hold(
        &self,
        (entity_name, operation, check): (&str, &str, WriteCheck),
        filter: &WriteFilter,
        row: &FieldMap,
        whole: impl FnOnce() -> Result<Option<FieldMap>, Error>,
    ) -> Result<bool, Error> {
        let mut outside = Vec::new();
        for held in &filter.conditions {
            if !cache::meets(self, &held.1, row)? {
                outside.push(held);
            }
        }
        if outside.is_empty() {
            return Ok(true);
        }
        let whole = whole()?;
        let refusal = (crate::hooks::get().outside_write)(&OutsideWrite {
            entity_name,
            operation,
            check,
            outside: &outside,
            row: whole.as_ref().unwrap_or(row),
        });
        match refusal {
            Ok(()) => Ok(false),
            Err(err) if check == WriteCheck::After => Err(err.into()),
            Err(_) => Err(Error::new(self.missing_value(operation, entity_name, row))),
        }
    }

    /// Hold one write to the user's entity filters. `plain` is its values after the field defaults and the run-before
    /// rules, `stored` the row an update read, `columns` the fields an update writes, and `by_key` whether a delete is of
    /// a value that was not read from the database. Out: the filters the write's statement holds the stored row to
    /// ([`WriteFilter::held_to`]), when nothing here did.
    pub(super) fn check_write_filter(
        &self,
        entity_name: &str,
        operation: &str,
        plain: &FieldMap,
        stored: Option<&FieldMap>,
        columns: Option<&[String]>,
        by_key: bool,
    ) -> Result<Option<WriteFilter>, Error> {
        let Some(filter) = self.write_filter(entity_name) else {
            return Ok(None);
        };
        let after = (entity_name, operation, WriteCheck::After);
        if operation == "create" {
            self.hold(after, &filter, plain, || Ok(None))?;
            return Ok(None);
        }
        let writes = |name: &str| match columns {
            Some(columns) => columns.iter().any(|column| column == name),
            None => plain.contains_key(name),
        };
        // the row as the write leaves it
        let written = |row: &FieldMap| {
            let mut new = row.clone();
            new.extend(
                plain
                    .iter()
                    .filter(|(name, _)| writes(name))
                    .map(|(name, value)| (name.clone(), value.clone())),
            );
            new
        };
        let changes = operation != "delete" && filter.fields.iter().any(|name| writes(name));
        if stored.is_none() && self.statement_holds(entity_name, operation)? {
            let keys = self.pk_map(entity_name, plain)?;
            let known = |name: &String| writes(name) || keys.contains_key(name.as_str());
            if !changes || filter.fields.iter().all(known) {
                if changes {
                    self.hold(after, &filter, plain, || {
                        let row = self.stored_row(entity_name, plain)?;
                        Ok(row.map(|row| written(row.fields())))
                    })?;
                }
                return Ok(Some(filter));
            }
        }
        let read = match stored {
            Some(_) => None,
            None => self.stored_row(entity_name, plain)?.map(EntityValue::into_fields),
        };
        let Some(row) = stored.or(read.as_ref()) else {
            return match operation {
                "upsert" => {
                    self.hold(after, &filter, plain, || Ok(None))?;
                    Ok(None)
                }
                "update" | "delete" if filter.refuse && (by_key || operation == "update") => {
                    Err(Error::new(self.missing_value(operation, entity_name, plain)))
                }
                _ => Ok((operation == "delete").then_some(filter)),
            };
        };
        let before = (entity_name, operation, WriteCheck::Before);
        if self.hold(before, &filter, row, || Ok(None))? && changes {
            self.hold(after, &filter, &written(row), || Ok(None))?;
        }
        Ok(None)
    }

    /// Whether the statement of a write can hold the row to the filters: one that runs now, as no simulation or
    /// transaction cache holds the write, and leaves nothing behind when it matches no row. A delete of an entity with an
    /// audit log writes that first, and an upsert creates the row.
    fn statement_holds(&self, entity_name: &str, operation: &str) -> Result<bool, Error> {
        Ok(operation != "upsert"
            && !self.sim_active()
            && !self.transactions_for(entity_name)?.transaction_cache_active()
            && !(operation == "delete"
                && self.with_entity(entity_name, |entity, _, _| {
                    Ok(entity.fields.iter().any(|field| field.enable_audit_log.is_some()))
                })?))
    }

    /// Run the statement of an update or a delete held to `filter`, as [`EntityFacade::finish_write`] runs one with none:
    /// `prepared` is the values it writes, `values` the same as they were given, and `guard` the version the row must have.
    /// Out: the rows it wrote, 0 when there is no such row; `None` when there is one outside the filters and the write goes
    /// on without them, as the conf only logs it.
    ///
    /// The statement is not kept in the statement cache: its text varies with the filters' values.
    pub(super) fn execute_held(
        &self,
        tx: &TransactionManager,
        (entity_name, operation): (&str, &str),
        prepared: &FieldMap,
        values: &FieldMap,
        guard: Option<&Value>,
        filter: &WriteFilter,
    ) -> Result<Option<u64>, Error> {
        let (sql, params) = self.with_group(entity_name, |entity, dialect, _, _| {
            let mut keys = pk_condition(entity, prepared)?;
            if let Some(stamp) = guard {
                keys = Condition::and(vec![keys, Condition::equals(STAMP, stamp.clone())]);
            }
            let condition = filter.held_to(keys);
            if operation == "delete" {
                let statement = delete(entity, dialect, Some(&condition))?;
                return Ok((statement.sql, statement.params));
            }
            let columns = present_columns(entity, prepared, true, true);
            let statement = update(entity, dialect, &columns, Some(&condition))?;
            let mut params = bind_columns(&columns, prepared);
            params.extend(statement.params);
            Ok((statement.sql, params))
        })?;
        let rows = execute_own_tx(tx, &sql, &params)?;
        if rows > 0 {
            return Ok(Some(rows));
        }
        let Some(row) = self.stored_row(entity_name, values)? else {
            return Ok(Some(0));
        };
        let before = (entity_name, operation, WriteCheck::Before);
        if self.hold(before, filter, row.fields(), || Ok(None))? {
            // the row meets the filters by now, or is one the statement does not change, which MySQL counts as none
            return execute_own_tx(tx, &sql, &params).map(Some);
        }
        Ok(None)
    }

    /// Hold an update whose read found no row to the filters: they apply to that read too, so a row that is there and
    /// was left out of it is one the update is outside of. Refused, both that and a row that is not there are the
    /// same error.
    pub(super) fn check_unread_row(&self, entity_name: &str, keys: &FieldMap) -> Result<(), Error> {
        if !(crate::hooks::get().entity_filters_apply)(entity_name) {
            return Ok(());
        }
        let _artifact = EntityArtifact::push(self, entity_name, "update", RustOnlyEntityHits::WRITE_FILTER)?;
        let Some(filter) = self.write_filter(entity_name) else {
            return Ok(());
        };
        if let Some(row) = self.stored_row(entity_name, keys)? {
            let unread = (entity_name, "update", WriteCheck::Unread);
            self.hold(unread, &filter, row.fields(), || Ok(None))?;
        }
        if filter.refuse {
            return Err(Error::new(self.missing_update(entity_name, keys)));
        }
        Ok(())
    }

    /// The statements of [`EntityFacade::delete_keys`], held to `filter`, left some of the rows of `keys`. Out: whether
    /// one of them is outside the filters and is deleted for all that, by the same statements without them. The find that
    /// gave the keys was filtered by the record that authorized its view, which need not be the one that authorizes the
    /// delete; a row that is gone was deleted by another transaction since.
    pub(super) fn undeleted_rows(
        &self,
        entity_name: &str,
        filter: &WriteFilter,
        keys: &[Arc<FieldMap>],
    ) -> Result<bool, Error> {
        let (read, parts) = self.with_entity(entity_name, |entity, _, _| {
            let named = filter.fields.iter().filter(|name| entity.field(name).is_some());
            let mut read: BTreeSet<String> = named.cloned().collect();
            read.extend(entity.pk_field_names().into_iter().map(str::to_string));
            Ok((read, keys_conditions(entity, keys)?))
        })?;
        let mut allowed = false;
        for part in parts {
            let mut find = self.find(entity_name)?.use_cache(false).disable_authz().condition(part);
            for name in &read {
                find = find.select_field(name);
            }
            let rows = {
                let _hits = RustOnlyEntityHits::enter(RustOnlyEntityHits::WRITE_FILTER);
                find.list()?
            };
            for row in rows.values() {
                let before = (entity_name, "delete", WriteCheck::Before);
                allowed |= !self.hold(before, filter, row.fields(), || Ok(None))?;
            }
        }
        Ok(allowed)
    }

    /// The row of the key in `values` as it is stored, or held in the transaction, whatever the user may see of it.
    fn stored_row(&self, entity_name: &str, values: &FieldMap) -> Result<Option<EntityValue>, Error> {
        let _hits = RustOnlyEntityHits::enter(RustOnlyEntityHits::WRITE_FILTER);
        let _raw = super::super::field_rw::RawReadGuard::enter();
        let mut find = self.find(entity_name)?.use_cache(false).disable_authz();
        for (field, value) in self.pk_map(entity_name, values)? {
            find = find.eq(&field, value);
        }
        find.one_internal("refresh")
    }
}
