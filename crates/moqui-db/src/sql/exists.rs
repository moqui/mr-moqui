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

//! A condition on the record a key of the row names ([`Condition::Exists`]), written as a sub-select.

use std::sync::Arc;

use moqui_lib::error::Error;

use crate::dialect::Dialect;
use crate::model::{EntityDefinition, EntityModel};

use super::condition::{Column, Columns, Condition, FieldRef, Reads, Writer};
use super::ident::{quote_ident, quote_physical_ident};
use super::json::json_column;
use super::statement::{entity_column, write_table};

/// A record of another entity that fields of the row name, with the condition it meets: the one under a key the row holds,
/// or any that has the row's key in fields of its own. A row with one of the fields empty names none, so does not meet it.
#[derive(Clone)]
pub struct Exists {
    /// Has the entity's definition.
    model: Arc<EntityModel>,
    /// The other entity's full name.
    pub entity_name: String,
    /// Field of the row to field of the other entity: its whole primary key, or the fields that hold the row's key.
    pub keys: Vec<(FieldRef, String)>,
    /// On the other entity's fields.
    pub condition: Condition,
}

impl Exists {
    pub fn new(
        model: Arc<EntityModel>,
        entity_name: impl Into<String>,
        keys: Vec<(FieldRef, String)>,
        condition: Condition,
    ) -> Self {
        Self {
            model,
            entity_name: entity_name.into(),
            keys,
            condition,
        }
    }

    /// The other entity's definition.
    ///
    /// # Errors
    ///
    /// The model has no such entity.
    pub fn entity(&self) -> Result<&EntityDefinition, Error> {
        self.model.entity(&self.entity_name)
    }
}

impl std::fmt::Debug for Exists {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Exists")
            .field("entity_name", &self.entity_name)
            .field("keys", &self.keys)
            .field("condition", &self.condition)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Exists {
    fn eq(&self, other: &Self) -> bool {
        self.entity_name == other.entity_name && self.keys == other.keys && self.condition == other.condition
    }
}

impl From<Exists> for Condition {
    fn from(exists: Exists) -> Self {
        Self::Exists(Box::new(exists))
    }
}

impl Condition {
    /// Call `visit` on each [`Condition::Exists`] of the tree, and on those in its condition.
    pub fn visit_exists(&self, visit: &mut dyn FnMut(&Exists)) {
        match self {
            Self::And(list) | Self::Or(list) => {
                for child in list {
                    child.visit_exists(visit);
                }
            }
            Self::Not(inner) | Self::IgnoreCase(inner) | Self::OfMember(_, inner) => inner.visit_exists(visit),
            Self::Exists(exists) => {
                visit(exists);
                exists.condition.visit_exists(visit);
            }
            _ => {}
        }
    }

    /// The full names of the entities the condition reads beside the row's own, each once.
    #[must_use]
    pub fn exists_entities(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        self.visit_exists(&mut |exists| {
            if !names.contains(&exists.entity_name) {
                names.push(exists.entity_name.clone());
            }
        });
        names
    }
}

/// The column of `field` of the plain entity `entity`, or of a key of a json one, on the table the statement calls
/// `qualifier` (quoted).
pub(super) fn qualified_column(
    dialect: &Dialect,
    qualifier: &str,
    entity: &EntityDefinition,
    field: &FieldRef,
) -> Result<Column, Error> {
    if field.expr.is_some() {
        return entity_column(entity, dialect, field);
    }
    if let Some(key) = entity.json_key(&field.name)? {
        let document = qualified_column(dialect, qualifier, entity, &FieldRef::new(key.field()))?;
        return json_column(dialect, &document.sql, &key);
    }
    if entity.field(&field.name).is_none() {
        return Err(Error::new(format!(
            "invalid field name {} for entity {}",
            field.name, entity.full_name
        )));
    }
    let mut column = entity_column(entity, dialect, field)?;
    column.sql = format!("{qualifier}.{}", column.sql);
    Ok(column)
}

impl Writer<'_> {
    /// `EXISTS (SELECT 1 FROM table held_1 WHERE held_1.key = row.field AND condition)`. The other entity's table has an
    /// alias of its own at each depth, so a column of one is never read as the other's.
    pub(super) fn exists(&mut self, exists: &Exists, columns: &Columns<'_>) -> Result<(), Error> {
        let Reads { table, shadows, depth } = self.reads;
        let entity = exists.entity()?;
        if exists.keys.is_empty() {
            return Err(Error::new(format!("no key names a record of {}", exists.entity_name)));
        }
        let depth = depth + 1;
        let alias = quote_ident(self.dialect, &format!("held_{depth}"));
        self.push("EXISTS (SELECT 1 FROM ");
        write_table(self, entity, shadows)?;
        self.push(" ");
        self.push(&alias);
        for (index, (field, related)) in exists.keys.iter().enumerate() {
            self.push(if index == 0 { " WHERE " } else { " AND " });
            let key = qualified_column(self.dialect, &alias, entity, &FieldRef::new(related))?;
            self.push(&key.sql);
            self.push(" = ");
            if let Some(table) = table.filter(|_| field.entity_alias.is_none() && field.expr.is_none()) {
                self.push(&quote_physical_ident(self.dialect, table));
                self.push(".");
            }
            self.push(&columns(field)?.sql);
        }
        let dialect = self.dialect;
        let resolve = |field: &FieldRef| qualified_column(dialect, &alias, entity, field);
        let mut inner = Writer {
            reads: Reads {
                table: None,
                shadows,
                depth,
            },
            ..Writer::new(dialect)
        };
        inner.condition(&exists.condition, &resolve)?;
        let rendered = inner.finish();
        if !rendered.sql.is_empty() {
            self.push(" AND ");
            self.append(rendered);
        }
        self.push(")");
        Ok(())
    }
}

#[cfg(test)]
#[path = "exists_tests.rs"]
mod tests;
