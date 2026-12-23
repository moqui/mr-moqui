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
//! condition, as Postgres row security holds one (`USING` and `WITH CHECK`): an update or a delete with the row as it is
//! stored, and a create, or an update of a field the condition reads, with the row as it will be stored. The condition is
//! the find's own ([`EntityHooks::write_filter`]); it is compared in memory with the row at hand, or with one read by
//! key when the write read none.
//!
//! [`EntityHooks::write_filter`]: crate::hooks::EntityHooks::write_filter

use std::collections::BTreeSet;
use std::sync::Arc;

use super::{
    cache, keys_conditions, Condition, EntityArtifact, EntityFacade, EntityValue, Error, FieldMap, RustOnlyEntityHits,
    Value,
};
use crate::hooks::{OutsideWrite, WriteCheck};

/// The condition a write is held to, and the fields it reads.
pub(super) struct WriteFilter {
    condition: Condition,
    fields: BTreeSet<String>,
}

impl WriteFilter {
    fn new(condition: Condition) -> Self {
        let mut fields = BTreeSet::new();
        condition_fields(&condition, &mut fields);
        Self { condition, fields }
    }

    /// Whether the row `field` gives the values of meets the condition; one that does not goes to
    /// [`EntityHooks::outside_write`](crate::hooks::EntityHooks::outside_write), whose error refuses the write.
    fn holds(
        &self,
        entity_name: &str,
        operation: &str,
        check: WriteCheck,
        field: impl Fn(&str) -> Option<Value>,
    ) -> Result<bool, Error> {
        let row: FieldMap = self
            .fields
            .iter()
            .filter_map(|name| Some((Arc::from(name.as_str()), field(name)?)))
            .collect();
        if cache::condition_matches(&self.condition, &row) {
            return Ok(true);
        }
        (crate::hooks::get().outside_write)(&OutsideWrite {
            entity_name,
            operation,
            check,
            row: &row,
        })?;
        Ok(false)
    }
}

impl EntityFacade {
    /// The condition a write of `entity_name` is held to, by the record that authorized the `AT_ENTITY` frame on top of
    /// the stack; `None` when no filter applies.
    pub(super) fn write_filter(&self, entity_name: &str) -> Option<WriteFilter> {
        let condition = (crate::hooks::get().write_filter)(entity_name)?;
        let typed = cache::typed_condition(self, entity_name, Some(&condition));
        Some(WriteFilter::new(typed.unwrap_or(condition)))
    }

    /// Hold one write to the user's entity filters. `plain` is its values after the field defaults and the run-before
    /// rules, `stored` the row an update read, and `columns` the fields an update writes.
    pub(super) fn check_write_filter(
        &self,
        entity_name: &str,
        operation: &str,
        plain: &FieldMap,
        stored: Option<&FieldMap>,
        columns: Option<&[String]>,
    ) -> Result<(), Error> {
        let Some(filter) = self.write_filter(entity_name) else {
            return Ok(());
        };
        let new = |name: &str| plain.get(name).cloned();
        if operation == "create" {
            filter.holds(entity_name, operation, WriteCheck::After, new)?;
            return Ok(());
        }
        let read = match stored {
            Some(_) => None,
            None => self.stored_row(entity_name, plain)?,
        };
        let old = |name: &str| match stored {
            Some(row) => row.get(name).cloned(),
            None => read.as_ref().and_then(|row| row.get(name).cloned()),
        };
        if stored.is_none() && read.is_none() {
            // no row: an update of it fails by itself and a delete removes nothing; an upsert creates it
            if operation == "upsert" {
                filter.holds(entity_name, operation, WriteCheck::After, new)?;
            }
            return Ok(());
        }
        if !filter.holds(entity_name, operation, WriteCheck::Before, old)? || operation == "delete" {
            return Ok(());
        }
        let writes = |name: &str| match columns {
            Some(columns) => columns.iter().any(|column| column == name),
            None => plain.contains_key(name),
        };
        if filter.fields.iter().any(|name| writes(name)) {
            let after = |name: &str| if writes(name) { new(name) } else { old(name) };
            filter.holds(entity_name, operation, WriteCheck::After, after)?;
        }
        Ok(())
    }

    /// Hold an update whose read found no row to the filters: they apply to that read too, so a row that is there and
    /// was left out of it is one the update is outside of, not one that does not exist.
    pub(super) fn check_unread_row(&self, entity_name: &str, keys: &FieldMap) -> Result<(), Error> {
        if !(crate::hooks::get().entity_filters_apply)(entity_name) {
            return Ok(());
        }
        let _artifact = EntityArtifact::push(self, entity_name, "update", RustOnlyEntityHits::WRITE_FILTER)?;
        let Some(filter) = self.write_filter(entity_name) else {
            return Ok(());
        };
        if let Some(row) = self.stored_row(entity_name, keys)? {
            filter.holds(entity_name, "update", WriteCheck::Unread, |name| row.get(name).cloned())?;
        }
        Ok(())
    }

    /// Hold the deletes of [`EntityFacade::delete_keys`] to the filters, with one read for each statement's rows. The find
    /// that gave the keys was filtered by the record that authorized its view, which need not be the one that authorizes
    /// the delete.
    pub(super) fn check_delete_filter(&self, entity_name: &str, keys: &[Arc<FieldMap>]) -> Result<(), Error> {
        let Some(filter) = self.write_filter(entity_name) else {
            return Ok(());
        };
        let (read, parts) = self.with_entity(entity_name, |entity, _, _| {
            let named = filter.fields.iter().filter(|name| entity.field(name).is_some());
            Ok((named.cloned().collect::<Vec<_>>(), keys_conditions(entity, keys)?))
        })?;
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
                filter.holds(entity_name, "delete", WriteCheck::Before, |name| row.get(name).cloned())?;
            }
        }
        Ok(())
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

/// The fields `condition` reads, by name.
fn condition_fields(condition: &Condition, fields: &mut BTreeSet<String>) {
    match condition {
        Condition::Equals(field, _)
        | Condition::NotEquals(field, _)
        | Condition::Less(field, _)
        | Condition::Greater(field, _)
        | Condition::LessEqual(field, _)
        | Condition::GreaterEqual(field, _)
        | Condition::Like(field, _)
        | Condition::NotLike(field, _)
        | Condition::Contains(field, _)
        | Condition::NotContains(field, _)
        | Condition::Begins(field, _)
        | Condition::In(field, _)
        | Condition::NotIn(field, _)
        | Condition::Between(field, _, _)
        | Condition::NotBetween(field, _, _)
        | Condition::IsNull(field)
        | Condition::IsNotNull(field) => {
            fields.insert(field.name.clone());
        }
        Condition::CompareFields(left, _, right) => {
            fields.insert(left.name.clone());
            fields.insert(right.name.clone());
        }
        Condition::And(parts) | Condition::Or(parts) => {
            for part in parts {
                condition_fields(part, fields);
            }
        }
        Condition::Not(inner) | Condition::IgnoreCase(inner) => condition_fields(inner, fields),
        // no filter map makes these
        Condition::Bound(..) | Condition::FullText(..) | Condition::Where(_) => {}
    }
}
