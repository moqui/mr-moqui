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

//! Compare merged definitions on each server dialect, independently of the live-catalog check (§2 and F2).

use std::collections::{BTreeMap, BTreeSet};

use moqui_db::dialect::{Dialect, Dialects};
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_db::sql;
use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};

use super::Report;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    components: BTreeSet<String>,
    dialects: BTreeMap<String, Schema>,
}

#[derive(Serialize, Deserialize)]
struct Schema {
    dictionary: BTreeMap<String, DictionaryType>,
    storage: Storage,
    tables: BTreeMap<String, Table>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Storage {
    character_set: Option<String>,
    collate: Option<String>,
    table_engine: Option<String>,
    unique_where_not_null: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct DictionaryType {
    sql_type: String,
    java_type: String,
}

#[derive(Serialize, Deserialize)]
struct Table {
    group: String,
    physical_name: String,
    rebuilt: bool,
    runtime: bool,
    primary_key: Vec<String>,
    fields: BTreeMap<String, Column>,
    indexes: BTreeMap<String, Index>,
    generated_indexes: BTreeSet<String>,
    foreign_keys: BTreeSet<ForeignKey>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Column {
    column: String,
    field_type: String,
    required: bool,
    encrypted: bool,
    blind_index: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Index {
    unique: bool,
    columns: Vec<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct ForeignKey {
    name: String,
    target: String,
    ddl: String,
}

// Column names and types must follow the SQL generator, including name-replace and PostgreSQL folding.
fn table(model: &EntityModel, entity: &EntityDefinition, dialect: &Dialect) -> Result<Table, Error> {
    let fields: BTreeMap<_, _> = entity
        .fields
        .iter()
        .map(|field| {
            (
                field.name.clone(),
                Column {
                    column: sql::physical_column_name(dialect, &field.column_name),
                    field_type: field.field_type.clone(),
                    required: field.is_pk || field.not_null,
                    encrypted: field.encrypt,
                    blind_index: field.blind_index,
                },
            )
        })
        .collect();
    let mut indexes = BTreeMap::new();
    for index in entity.indexes.iter().filter(|_| dialect.use_indexes) {
        let columns = index
            .fields
            .iter()
            .map(|f| {
                fields
                    .get(f)
                    .map(|field| field.column.clone())
                    .ok_or_else(|| Error::new(format!("{}.{}: unknown index field {f}", entity.full_name, index.name)))
            })
            .collect::<Result<_, _>>()?;
        let name = sql::physical_name(dialect, &index.name);
        let definition = Index {
            unique: index.unique && dialect.use_indexes_unique,
            columns,
        };
        if indexes.insert(name, definition).is_some() {
            return Err(Error::new(format!(
                "{}: duplicate index {}",
                entity.full_name, index.name
            )));
        }
    }
    // Keep the generated DDL too. Full text search may add both a generated column and an index.
    let mut generated_indexes = BTreeSet::new();
    for field in entity.fields.iter().filter(|f| f.field_type == "text-fts") {
        generated_indexes.extend(sql::fts_index_sql(entity, field, dialect)?);
    }
    let mut foreign_keys = BTreeSet::new();
    for rel in &entity.relationships {
        if rel.is_auto_reverse || rel.relationship_type != "one" || rel.key_pairs.is_empty() {
            continue;
        }
        if dialect.use_indexes && dialect.use_foreign_key_indexes {
            generated_indexes.insert(sql::create_fk_index(entity, rel, dialect)?);
        }
        if !dialect.use_foreign_keys {
            continue;
        }
        let related = model.entity(&rel.related)?;
        let ddl = sql::create_foreign_key(entity, rel, related, dialect)?;
        foreign_keys.insert(ForeignKey {
            name: rel.name.clone(),
            target: related.full_name.clone(),
            ddl,
        });
    }
    Ok(Table {
        group: entity.group.as_deref().unwrap_or("transactional").into(),
        physical_name: sql::physical_name(dialect, &entity.table_name),
        rebuilt: entity.rebuilt,
        runtime: entity.runtime,
        primary_key: entity.pk_field_names().into_iter().map(String::from).collect(),
        fields,
        indexes,
        generated_indexes,
        foreign_keys,
    })
}

pub(super) fn snapshot(
    model: &EntityModel,
    components: BTreeSet<String>,
    profiles: &Dialects,
) -> Result<Snapshot, Error> {
    let mut dialects = BTreeMap::new();
    for name in ["postgres", "mysql8", "mysql"] {
        let dialect = profiles
            .get(name)
            .ok_or_else(|| Error::new(format!("missing database profile {name}")))?;
        let dictionary = model
            .dictionary_types()
            .iter()
            .map(|entry| {
                let sql_type = dialect.sql_type(&entry.type_name).unwrap_or(&entry.default_sql_type);
                (
                    entry.type_name.clone(),
                    DictionaryType {
                        sql_type: sql_type.to_string(),
                        java_type: entry.java_type.clone(),
                    },
                )
            })
            .collect();
        let mut tables = BTreeMap::new();
        let mut errors = Vec::new();
        for entity in model.entities() {
            if entity.is_view || entity.package_name == "moqui.test" {
                continue;
            }
            match table(model, entity, dialect) {
                Ok(definition) => {
                    tables.insert(entity.full_name.clone(), definition);
                }
                Err(err) => errors.push(err.to_string()),
            }
        }
        if !errors.is_empty() {
            return Err(Error::new(errors.join("\n")));
        }
        let storage = Storage {
            character_set: dialect.character_set.clone(),
            collate: dialect.collate.clone(),
            table_engine: dialect.table_engine.clone(),
            unique_where_not_null: dialect.use_indexes_unique_where_not_null,
        };
        dialects.insert(
            name.to_owned(),
            Schema {
                dictionary,
                storage,
                tables,
            },
        );
    }
    Ok(Snapshot { components, dialects })
}

pub(super) fn compare(previous: &Snapshot, current: &Snapshot) -> Report {
    let mut report = Report::default();
    let errors = &mut report.errors;
    if previous.components != current.components {
        errors.insert("different component set".to_string());
    }
    if !previous.dialects.keys().eq(current.dialects.keys()) {
        errors.insert("different dialects".to_string());
    }
    for (dialect, schema) in &current.dialects {
        let Some(old) = previous.dialects.get(dialect) else {
            continue;
        };
        if old.storage != schema.storage {
            errors.insert(format!("{dialect} table or unique index options changed"));
        }
        for (name, definition) in &old.dictionary {
            if schema.dictionary.get(name) != Some(definition) {
                errors.insert(format!(
                    "{dialect} dictionary {name}: removed or retyped from {} ({})",
                    definition.sql_type, definition.java_type
                ));
            }
        }
        for (name, before) in &old.tables {
            let label = format!("{dialect} {name}");
            let after = schema.tables.get(name);
            // A rebuilt table may be replaced under a fresh storage name. Old members still need the original.
            if before.rebuilt
                && !before.runtime
                && !schema
                    .tables
                    .values()
                    .any(|t| t.physical_name == before.physical_name && t.group == before.group)
            {
                continue;
            }
            let Some(after) = after else {
                errors.insert(format!("{label}: removed entity"));
                continue;
            };
            if before.group != after.group || before.physical_name != after.physical_name {
                errors.insert(format!("{label}: storage moved"));
            }
            if before.primary_key != after.primary_key {
                errors.insert(format!(
                    "{label}: ordered primary key {:?} -> {:?}",
                    before.primary_key, after.primary_key
                ));
            }
            for (field, column) in &before.fields {
                if after.fields.get(field) != Some(column) {
                    errors.insert(format!("{label}.{field}: removed or changed column"));
                }
            }
            for (field, column) in &after.fields {
                if column.required && !before.fields.contains_key(field) {
                    errors.insert(format!("{label}.{field}: new required column"));
                }
            }
            for (index, definition) in &before.indexes {
                if after.indexes.get(index) != Some(definition) {
                    errors.insert(format!("{label}.{index}: removed or changed index"));
                }
            }
            for (index, definition) in &after.indexes {
                if !before.indexes.contains_key(index) {
                    if definition.unique {
                        errors.insert(format!("{label}.{index}: new unique index"));
                    } else {
                        report
                            .review
                            .insert(format!("{label}.{index}: plan index creation on large tables"));
                    }
                }
            }
            for definition in before.foreign_keys.difference(&after.foreign_keys) {
                let key = &definition.name;
                errors.insert(format!("{label}.{key}: removed or changed foreign key"));
            }
            for ddl in before.generated_indexes.difference(&after.generated_indexes) {
                errors.insert(format!("{label}: removed or changed generated index {ddl}"));
            }
            for ddl in after.generated_indexes.difference(&before.generated_indexes) {
                report.review.insert(format!("{label}: plan generated index {ddl}"));
            }
        }
        for (name, after) in &schema.tables {
            for definition in &after.foreign_keys {
                let key = &definition.name;
                let unsafe_addition = match old.tables.get(name) {
                    Some(before) => !before.foreign_keys.contains(definition),
                    None => old.tables.contains_key(&definition.target),
                };
                if unsafe_addition {
                    errors.insert(format!(
                        "{dialect} {name}.{key}: new foreign key involves an existing table"
                    ));
                }
            }
        }
    }
    report
}
