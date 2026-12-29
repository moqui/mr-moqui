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

//! Condition tree and SQL text. No connection and no driver.
//!
//! Physical identifiers use the model's Java-style names, database folding and column
//! `name-replace` rules. Logical aliases are quoted verbatim. Postgres quotes with `"`;
//! MySQL quotes with backticks. Placeholders stay `?`.
//!
//! Every builder that writes a placeholder returns a [`Statement`] whose `params` are the values
//! for those placeholders, in order. Insert and update `SET` columns are the exception: the caller
//! binds those first, then the statement's params.

pub mod catalog;
mod condition;
mod exists;
mod ident;
mod json;
mod statement;
mod vector;
mod view;

use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, Value};

pub use condition::{
    comparison, render_condition, typed_value, CompareOp, Condition, FieldRef, LimitOffset, Nulls, OrderBy,
    CONTAINS_WORDS,
};
pub use exists::Exists;
pub use ident::{
    is_mysql, is_sqlite, legacy_name, physical_column_name, physical_name, quote_column, quote_ident,
    quote_physical_ident,
};
pub use json::{is_key_index_name, json_negation, key_index, KeyIndex, ORDERED_CHARS};
pub use statement::{
    add_column, count, count_with, create_fk_index, create_foreign_key, create_index, create_table, delete,
    drop_fts_index, field_sql_type, foreign_key_index_name, foreign_key_indexes, foreign_key_name, fts_column_name,
    fts_index_name, fts_index_sql, fts_old_index_name, index_applies, index_is_partial, index_is_unique, index_marks,
    insert, insert_if_missing, insert_or_update, insert_rows, online_create_index, online_drop_index,
    online_foreign_key, select, select_head, select_with, select_with_head, supports_insert_if_missing,
    supports_insert_rows, supports_upsert, update, Lock, SelectOptions, TableShadow,
};
pub use vector::{
    count_pending_vectors, select_nearest, select_pending_vectors, touch_vector, update_vector, vector_add_sql,
    vector_dialect, vector_drop_sql, vector_index_sql, vector_type_query, Nearest, PendingVectors, VectorColumns,
    VectorIndexNames, VectorWrite, NEAREST_SCORE, VECTOR_STAMP_FIELD,
};
pub use view::{count_view, select_view, select_view_with, view_members_read};

/// SQL text and the values for its placeholders, in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Value>,
}

/// What a find needs from the running framework to evaluate a view's `entity-condition` and the
/// `${}` in its SQL expressions. Core passes its execution context; tests use [`PlainValues`].
pub trait ConditionValues {
    /// What a `date-filter` without `valid-date` compares with.
    fn now(&self) -> Value;
    /// Expand `${}` in a definition value or SQL expression. Only called on text that has `${`.
    fn expand(&self, text: &str) -> Result<String, Error>;
    /// Convert definition text to a Java type, as Java `convertFieldString` does.
    fn convert(&self, text: &str, java_type: &str) -> Result<Value, Error>;
}

/// [`ConditionValues`] with a fixed now, plain conversion, and no expansion.
#[derive(Debug, Clone)]
pub struct PlainValues {
    pub now: Value,
}

impl ConditionValues for PlainValues {
    fn now(&self) -> Value {
        self.now.clone()
    }

    fn expand(&self, text: &str) -> Result<String, Error> {
        Err(Error::new(format!("no context to expand {text}")))
    }

    fn convert(&self, text: &str, java_type: &str) -> Result<Value, Error> {
        if text.is_empty() || text == "null" {
            return Ok(Value::Null);
        }
        let converted = basic_convert(&Value::string(text), java_type);
        Ok(converted.value)
    }
}

#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod tests;
