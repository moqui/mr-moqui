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

//! SQL for `type="vector"` fields (docs/data/Vector-Search.md), Postgres with `pgvector` only. A vector field is four
//! columns the framework adds beside the entity's table: the vector, the stamp of the model it came from, the
//! `lastUpdatedStamp` of the row when it was embedded, and a hash of the embedded text. No entity select or write names
//! them; only the statements here do.

use moqui_lib::codec::fnv1a;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::condition::{Condition, FieldRef, Writer};
use super::ident::{physical_column_name, physical_name, quote_column, quote_ident, quote_physical_ident};
use super::statement::{select_head, where_clause};
use super::Statement;
use crate::dialect::Dialect;
use crate::model::{EntityDefinition, VectorField};

/// The name a nearest select gives its score column: the cosine similarity, 1 for the same direction.
pub const NEAREST_SCORE: &str = "nearestScore";
/// The entity field a framework-filled vector is compared with to know the row changed.
pub const VECTOR_STAMP_FIELD: &str = "lastUpdatedStamp";
/// The SQL type of the model stamp column and of the text hash column.
const MODEL_TYPE: &str = "VARCHAR(255)";
const HASH_TYPE: &str = "VARCHAR(32)";

/// Whether `dialect` can have vector fields at all: Postgres. Whether its database has `pgvector` is the facade's to
/// find out.
pub fn vector_dialect(dialect: &Dialect) -> bool {
    dialect
        .name
        .as_bytes()
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"postgres"))
}

/// The four columns of a vector field, each as the database stores its name (unquoted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorColumns {
    pub vector: String,
    pub model: String,
    pub at: String,
    pub hash: String,
}

impl VectorColumns {
    pub fn of(field: &VectorField, dialect: &Dialect) -> Self {
        let name = |suffix: &str| physical_column_name(dialect, &format!("{}{suffix}", field.column_name));
        Self {
            vector: name(""),
            model: name("_MODEL"),
            at: name("_AT"),
            hash: name("_HASH"),
        }
    }

    /// Refuse collisions after dialect rewriting, including hidden companion columns.
    pub fn check(&self, entity: &EntityDefinition, dialect: &Dialect) -> Result<(), Error> {
        let names = self.all();
        for (i, name) in names.iter().enumerate() {
            if name.len() > 63
                || names[..i].contains(name)
                || entity
                    .fields
                    .iter()
                    .any(|f| physical_column_name(dialect, &f.column_name) == *name)
                || entity
                    .vectors
                    .iter()
                    .filter(|v| Self::of(v, dialect).all().contains(name))
                    .count()
                    != 1
            {
                return Err(Error::new(format!(
                    "Unsafe or overlapping vector column {}.{name}",
                    entity.full_name
                )));
            }
        }
        Ok(())
    }

    pub fn all(&self) -> [&str; 4] {
        [&self.vector, &self.model, &self.at, &self.hash]
    }
}

/// The three indexes of a vector field: the nearest-neighbor index, the index of the rows that wait for the job
/// (framework-filled fields), and the index of the model stamps. The names do not depend on the vector's type, so a
/// changed profile finds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorIndexNames {
    pub nearest: String,
    pub pending: String,
    pub model: String,
}

impl VectorIndexNames {
    pub fn of(entity: &EntityDefinition, field: &VectorField, dialect: &Dialect) -> Self {
        let columns = VectorColumns::of(field, dialect);
        let hash = fnv1a(format!("{}.{}", entity.table_name, columns.vector).as_bytes());
        let name = |kind: &str| physical_name(dialect, &format!("vec_{kind}_{hash:016x}"));
        Self {
            nearest: name("hnsw"),
            pending: name("wait"),
            model: name("model"),
        }
    }
}

// Only columns created together for this field and fill mode may be rebuilt automatically.
fn owner(field: &VectorField) -> String {
    let kind = if field.framework_filled() {
        "derived"
    } else {
        "application"
    };
    format!("moqui-vector:{kind}:{:016x}", fnv1a(field.name.as_bytes()))
}

/// Create the four columns as a unit. Never claim a column that existed before this statement.
pub fn vector_add_sql(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    vector_type: &str,
    stamp_type: &str,
) -> Result<Vec<String>, Error> {
    check_type(vector_type)?;
    let table = quote_physical_ident(dialect, &entity.table_name);
    let columns = VectorColumns::of(field, dialect);
    columns.check(entity, dialect)?;
    let additions = columns
        .all()
        .into_iter()
        .zip([vector_type, MODEL_TYPE, stamp_type, HASH_TYPE])
        .map(|(column, sql_type)| format!("ADD COLUMN {} {sql_type}", quote_ident(dialect, column)))
        .collect::<Vec<_>>();
    let mut statements = vec![format!("ALTER TABLE {table} {}", additions.join(", "))];
    let mark = owner(field);
    for column in columns.all() {
        statements.push(format!(
            "COMMENT ON COLUMN {table}.{} IS '{mark}'",
            quote_ident(dialect, column)
        ));
    }
    Ok(statements)
}

/// The statement that drops the four columns, and with them their indexes: how a field whose profile changed size or
/// representation starts over, since no stored vector can be kept.
pub fn vector_drop_sql(entity: &EntityDefinition, field: &VectorField, dialect: &Dialect) -> String {
    let table = quote_physical_ident(dialect, &entity.table_name);
    let columns = VectorColumns::of(field, dialect);
    let drops: Vec<String> = columns
        .all()
        .iter()
        .map(|column| format!("DROP COLUMN IF EXISTS {}", quote_ident(dialect, column)))
        .collect();
    format!("ALTER TABLE {table} {}", drops.join(", "))
}

/// The index statements of a vector field, each with its index name: the HNSW index with `operator_class`
/// (`halfvec_cosine_ops`) unless the field says `vector-index="none"`, and for a framework-filled field the index of
/// the waiting rows over the primary key. The stamp index is always there: a nearest find reads only the rows of its
/// model.
pub fn vector_index_sql(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    operator_class: &str,
) -> Result<Vec<(String, String)>, Error> {
    if !operator_class.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || operator_class.is_empty() {
        return Err(Error::new(format!("{operator_class} is not a vector operator class")));
    }
    let table = quote_physical_ident(dialect, &entity.table_name);
    let columns = VectorColumns::of(field, dialect);
    let names = VectorIndexNames::of(entity, field, dialect);
    let mut out = Vec::new();
    if field.index {
        out.push((
            names.nearest.clone(),
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {table} USING hnsw ({} {operator_class})",
                quote_ident(dialect, &names.nearest),
                quote_ident(dialect, &columns.vector)
            ),
        ));
    }
    if field.framework_filled() {
        let keys: Vec<String> = entity
            .fields
            .iter()
            .filter(|key| key.is_pk)
            .map(|key| quote_column(dialect, &key.column_name))
            .collect();
        out.push((
            names.pending.clone(),
            format!(
                "CREATE INDEX IF NOT EXISTS {} ON {table} ({}) WHERE {}",
                quote_ident(dialect, &names.pending),
                keys.join(", "),
                pending_predicate(entity, field, dialect)
            ),
        ));
    }
    out.push((
        names.model.clone(),
        format!(
            "CREATE INDEX IF NOT EXISTS {} ON {table} ({})",
            quote_ident(dialect, &names.model),
            quote_ident(dialect, &columns.model)
        ),
    ));
    Ok(out)
}

/// A row that waits for the job: never embedded, or written since. The same text in the index of the waiting rows and
/// in each statement that reads by it, so the planner takes the index.
fn pending_predicate(entity: &EntityDefinition, field: &VectorField, dialect: &Dialect) -> String {
    let columns = VectorColumns::of(field, dialect);
    let stamp = entity
        .field(VECTOR_STAMP_FIELD)
        .map_or_else(|| "LAST_UPDATED_STAMP".to_string(), |stamp| stamp.column_name.clone());
    format!(
        "({} IS DISTINCT FROM {} OR {} IS NULL)",
        quote_ident(dialect, &columns.at),
        quote_column(dialect, &stamp),
        quote_ident(dialect, &columns.model)
    )
}

/// Inspect all four columns, including their ownership. A partial or foreign set needs a manual migration.
pub fn vector_type_query(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    schema: Option<&str>,
) -> Statement {
    let columns = VectorColumns::of(field, dialect);
    let mut out = Writer::new(dialect);
    out.push("SELECT CASE WHEN count(*) = 4 AND bool_and(coalesce(col_description(a.attrelid,a.attnum), '') = ");
    out.bind(Value::string(owner(field)));
    out.push(") THEN max(format_type(a.atttypid, a.atttypmod)) FILTER (WHERE a.attname = ");
    out.bind(Value::string(&columns.vector));
    out.push(
        ") ELSE 'unowned' END AS column_type FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE NOT a.attisdropped AND a.attnum > 0 AND c.relname = ",
    );
    out.bind(Value::string(physical_name(dialect, &entity.table_name)));
    out.push(" AND a.attname IN (");
    for (i, column) in columns.all().iter().enumerate() {
        if i > 0 {
            out.push(", ");
        }
        out.bind(Value::string(*column));
    }
    out.push(")");
    match schema {
        Some(schema) => {
            out.push(" AND n.nspname = ");
            out.bind(Value::string(schema.to_string()));
        }
        None => out.push(" AND n.nspname = current_schema()"),
    }
    out.push(" HAVING count(*) > 0");
    out.finish()
}

/// What a nearest select asks for beside the find's own condition.
#[derive(Debug, Clone, PartialEq)]
pub struct Nearest<'a> {
    pub field: &'a VectorField,
    /// The profile's column type (`halfvec(1024)`), which the query vector is cast to.
    pub vector_type: &'a str,
    /// The query vector as a `pgvector` literal (`[0.1,0.2]`).
    pub literal: &'a str,
    /// The stamp of the profile's embedder: only rows embedded under it are compared. None compares every row that has
    /// a vector (an application-filled field whose rows carry no stamp).
    pub stamp: Option<&'a str>,
    /// The least cosine similarity a row may have.
    pub min_score: Option<f64>,
    pub limit: usize,
}

/// The entity's rows nearest to a vector, nearest first: the selected fields and [`NEAREST_SCORE`], filtered by
/// `condition` like any select. Rows without a vector, or with one of another model, are not compared.
pub fn select_nearest(
    entity: &EntityDefinition,
    dialect: &Dialect,
    fields: &[FieldRef],
    condition: Option<&Condition>,
    nearest: &Nearest<'_>,
) -> Result<Statement, Error> {
    if entity.is_view {
        return Err(Error::new(format!(
            "{} is a view-entity; a nearest find reads one entity's own table",
            entity.full_name
        )));
    }
    if !vector_dialect(dialect) {
        return Err(Error::new(format!(
            "vector fields need Postgres with pgvector; {} is on {}",
            entity.full_name, dialect.name
        )));
    }
    check_type(nearest.vector_type)?;
    let columns = VectorColumns::of(nearest.field, dialect);
    let vector = quote_ident(dialect, &columns.vector);
    let cast = format!(" AS {})", nearest.vector_type);

    let mut out = Writer::new(dialect);
    // the head names every field: `*` would read the vector too
    let head = select_head(entity, dialect, fields);
    let (list, from) = head
        .split_once(" FROM ")
        .ok_or_else(|| Error::new("select head has no FROM"))?;
    out.push(list);
    out.push(&format!(", (1 - ({vector} <=> CAST("));
    out.bind(Value::string(nearest.literal.to_string()));
    out.push(&cast);
    out.push(&format!("))::float8 AS {} FROM ", quote_ident(dialect, NEAREST_SCORE)));
    out.push(from);

    let before = out.sql.len();
    where_clause(&mut out, entity, condition, &[])?;
    out.push(if out.sql.len() == before { " WHERE " } else { " AND " });
    out.push(&format!("{vector} IS NOT NULL"));
    if let Some(stamp) = nearest.stamp {
        out.push(&format!(" AND {} = ", quote_ident(dialect, &columns.model)));
        out.bind(Value::string(stamp.to_string()));
    }
    if let Some(min_score) = nearest.min_score {
        out.push(&format!(" AND ({vector} <=> CAST("));
        out.bind(Value::string(nearest.literal.to_string()));
        out.push(&cast);
        out.push(") <= ");
        out.bind(Value::F64(1.0 - min_score));
    }
    out.push(&format!(" ORDER BY {vector} <=> CAST("));
    out.bind(Value::string(nearest.literal.to_string()));
    out.push(&cast);
    out.push(" LIMIT ");
    out.bind(Value::I64(i64::try_from(nearest.limit.max(1)).unwrap_or(i64::MAX)));
    Ok(out.finish())
}

/// Which rows a pending read is after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingVectors<'a> {
    /// Never embedded, or written since they were.
    Changed,
    /// Embedded from the row as it is, under another stamp than this one.
    OtherStamp(&'a str),
}

fn pending_where(out: &mut Writer<'_>, entity: &EntityDefinition, field: &VectorField, which: PendingVectors<'_>) {
    let dialect = out.dialect;
    let columns = VectorColumns::of(field, dialect);
    let changed = pending_predicate(entity, field, dialect);
    match which {
        PendingVectors::Changed => {
            out.push(" WHERE ");
            out.push(&changed);
        }
        PendingVectors::OtherStamp(stamp) => {
            // `<` or `>` rather than `<>`, which the index of the stamps cannot answer
            let model = quote_ident(dialect, &columns.model);
            out.push(&format!(" WHERE ({model} < "));
            out.bind(Value::string(stamp.to_string()));
            out.push(&format!(" OR {model} > "));
            out.bind(Value::string(stamp.to_string()));
            out.push(&format!(") AND NOT {changed}"));
        }
    }
}

/// Up to `limit` rows of a framework-filled field that wait for the job: the primary key fields, the source fields and
/// `lastUpdatedStamp` under their field names, and the stored stamp and hash as `vectorModel` and `vectorHash`.
pub fn select_pending_vectors(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    which: PendingVectors<'_>,
    limit: usize,
) -> Result<Statement, Error> {
    if !field.framework_filled() {
        return Err(Error::new(format!(
            "{}.{} has no embed-from, so no row of it waits for the framework",
            entity.full_name, field.name
        )));
    }
    let columns = VectorColumns::of(field, dialect);
    let mut names: Vec<String> = entity
        .fields
        .iter()
        .filter(|key| key.is_pk)
        .map(|key| key.name.clone())
        .collect();
    for source in field.embed_from.iter().map(String::as_str).chain([VECTOR_STAMP_FIELD]) {
        if !names.iter().any(|name| name == source) {
            names.push(source.to_string());
        }
    }
    let mut out = Writer::new(dialect);
    out.push("SELECT ");
    for name in &names {
        let definition = entity
            .field(name)
            .ok_or_else(|| Error::new(format!("{} has no field {name}", entity.full_name)))?;
        out.push(&format!(
            "{} AS {}, ",
            quote_column(dialect, &definition.column_name),
            quote_ident(dialect, name)
        ));
    }
    out.push(&format!(
        "{} AS {}, {} AS {} FROM {}",
        quote_ident(dialect, &columns.model),
        quote_ident(dialect, "vectorModel"),
        quote_ident(dialect, &columns.hash),
        quote_ident(dialect, "vectorHash"),
        quote_physical_ident(dialect, &entity.table_name)
    ));
    pending_where(&mut out, entity, field, which);
    out.push(" LIMIT ");
    out.bind(Value::I64(i64::try_from(limit.max(1)).unwrap_or(i64::MAX)));
    Ok(out.finish())
}

/// How many rows wait, counted up to `cap`.
pub fn count_pending_vectors(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    which: PendingVectors<'_>,
    cap: u64,
) -> Statement {
    let mut out = Writer::new(dialect);
    out.push(&format!(
        "SELECT COUNT(*) AS pending FROM (SELECT 1 FROM {}",
        quote_physical_ident(dialect, &entity.table_name)
    ));
    pending_where(&mut out, entity, field, which);
    out.push(" LIMIT ");
    out.bind(Value::I64(i64::try_from(cap.max(1)).unwrap_or(i64::MAX)));
    out.push(") AS waiting");
    out.finish()
}

/// What one row's vector columns are set to.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorWrite<'a> {
    /// The vector as a `pgvector` literal; None stores no vector (the row has no text to embed).
    pub literal: Option<&'a str>,
    pub vector_type: &'a str,
    pub stamp: Option<&'a str>,
    pub hash: Option<&'a str>,
    /// The `lastUpdatedStamp` the row had when its text was read. With `guard`, the row is written only while it
    /// still has that stamp, so a vector of an older text never lands on a newer row.
    pub at: Value,
    pub guard: bool,
    pub scope: Option<&'a Condition>,
}

/// `UPDATE table SET <the four columns> WHERE <primary key>`: writes no entity field, so the row's own stamp, its audit
/// log and its caches are untouched. `key` is the primary key by field name.
pub fn update_vector(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    key: &[(String, Value)],
    write: &VectorWrite<'_>,
) -> Result<Statement, Error> {
    check_type(write.vector_type)?;
    if key.is_empty() {
        return Err(Error::new("a vector write needs the row's primary key"));
    }
    let columns = VectorColumns::of(field, dialect);
    let mut out = Writer::new(dialect);
    out.push(&format!(
        "UPDATE {} SET {} = ",
        quote_physical_ident(dialect, &entity.table_name),
        quote_ident(dialect, &columns.vector)
    ));
    match write.literal {
        Some(literal) => {
            out.push("CAST(");
            out.bind(Value::string(literal.to_string()));
            out.push(&format!(" AS {})", write.vector_type));
        }
        None => out.push("NULL"),
    }
    let text = |value: Option<&str>| value.map_or(Value::Null, |value| Value::string(value.to_string()));
    out.push(&format!(", {} = ", quote_ident(dialect, &columns.model)));
    out.bind(text(write.stamp));
    out.push(&format!(", {} = ", quote_ident(dialect, &columns.hash)));
    out.bind(text(write.hash));
    out.push(&format!(", {} = ", quote_ident(dialect, &columns.at)));
    out.bind(write.at.clone());
    out.push(" WHERE ");
    for (index, (name, value)) in key.iter().enumerate() {
        let definition = entity
            .field(name)
            .filter(|definition| definition.is_pk)
            .ok_or_else(|| Error::new(format!("{} has no primary key field {name}", entity.full_name)))?;
        if index > 0 {
            out.push(" AND ");
        }
        out.push(&format!("{} = ", quote_column(dialect, &definition.column_name)));
        out.bind(value.clone());
    }
    if let Some(scope) = write.scope {
        let mut filter = Writer::reading(dialect, Some(&entity.table_name), &[]);
        filter.condition(scope, &|field| {
            Ok(super::statement::entity_column(entity, dialect, field))
        })?;
        let clause = filter.finish();
        if !clause.sql.is_empty() {
            out.push(" AND (");
            out.append(clause);
            out.push(")");
        }
    }
    if write.guard {
        let stamp = entity
            .field(VECTOR_STAMP_FIELD)
            .ok_or_else(|| Error::new(format!("{} has no {VECTOR_STAMP_FIELD}", entity.full_name)))?;
        out.push(&format!(
            " AND {} IS NOT DISTINCT FROM ",
            quote_column(dialect, &stamp.column_name)
        ));
        out.bind(write.at.clone());
    }
    Ok(out.finish())
}

/// `UPDATE table SET <the embedded-at column> = ? WHERE <primary key> AND <lastUpdatedStamp> = ?`: the row was written
/// since its vector was made, but the text the vector is of did not change, so only the mark moves.
pub fn touch_vector(
    entity: &EntityDefinition,
    field: &VectorField,
    dialect: &Dialect,
    key: &[(String, Value)],
    at: &Value,
) -> Result<Statement, Error> {
    if key.is_empty() {
        return Err(Error::new("a vector write needs the row's primary key"));
    }
    let columns = VectorColumns::of(field, dialect);
    let stamp = entity
        .field(VECTOR_STAMP_FIELD)
        .ok_or_else(|| Error::new(format!("{} has no {VECTOR_STAMP_FIELD}", entity.full_name)))?;
    let mut out = Writer::new(dialect);
    out.push(&format!(
        "UPDATE {} SET {} = ",
        quote_physical_ident(dialect, &entity.table_name),
        quote_ident(dialect, &columns.at)
    ));
    out.bind(at.clone());
    out.push(" WHERE ");
    for (name, value) in key {
        let definition = entity
            .field(name)
            .filter(|definition| definition.is_pk)
            .ok_or_else(|| Error::new(format!("{} has no primary key field {name}", entity.full_name)))?;
        out.push(&format!("{} = ", quote_column(dialect, &definition.column_name)));
        out.bind(value.clone());
        out.push(" AND ");
    }
    out.push(&format!(
        "{} IS NOT DISTINCT FROM ",
        quote_column(dialect, &stamp.column_name)
    ));
    out.bind(at.clone());
    Ok(out.finish())
}

/// A vector column type is this code's own text (`halfvec(1024)`, `vector(768)`), never a caller's; checked all the
/// same since it is written into the statement.
fn check_type(vector_type: &str) -> Result<(), Error> {
    let ok = vector_type
        .strip_suffix(')')
        .and_then(|rest| rest.split_once('('))
        .is_some_and(|(name, size)| {
            matches!(name, "halfvec" | "vector") && !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit())
        });
    if ok {
        Ok(())
    } else {
        Err(Error::new(format!("{vector_type} is not a vector column type")))
    }
}

#[cfg(test)]
#[path = "vector_tests.rs"]
mod tests;
