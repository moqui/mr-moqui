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
//!
//! A snapshot keeps the logical model once (each entity's storage, ordered key, fields with their types and required
//! marks, indexes and relationships) and, for each server dialect, what turns it into tables there: the SQL type of each
//! dictionary type, the storage options and the options that decide which indexes and foreign keys are made and how
//! names are written. The comparison applies each dialect's options to both models, so a changed type map or option is
//! caught as well as a changed definition. An application snapshot may name the framework snapshot as its `base` and
//! hold only the entities that differ from it (the add-ons' own and the framework entities they extend).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use moqui_db::dialect::{Dialect, Dialects};
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};

use super::Report;

/// The format of a snapshot file. A file of another format is refused rather than misread.
const FORMAT: u32 = 2;
/// The dialects a snapshot covers.
const DIALECTS: [&str; 3] = ["postgres", "mysql8", "mysql"];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    format: u32,
    components: BTreeSet<String>,
    /// The file name of the snapshot whose entities this one leaves out where they are the same, beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    /// Each dictionary type's Java type, the same on every dialect.
    java_types: BTreeMap<String, String>,
    dialects: BTreeMap<String, DialectInfo>,
    entities: BTreeMap<String, Entity>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct DialectInfo {
    /// Each dictionary type's SQL type on this dialect (its own, else the dictionary's default).
    sql_types: BTreeMap<String, String>,
    storage: Storage,
    ddl: DdlOptions,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Storage {
    character_set: Option<String>,
    collate: Option<String>,
    table_engine: Option<String>,
    unique_where_not_null: bool,
}

/// The options that decide which indexes and foreign keys a table gets and how its names are written.
#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct DdlOptions {
    legacy_names: bool,
    name_replaces: Vec<(String, String)>,
    use_indexes: bool,
    use_indexes_unique: bool,
    use_foreign_keys: bool,
    use_foreign_key_indexes: bool,
    fts_ddl: bool,
    fts_style: Option<String>,
    fts_config: Option<String>,
    constraint_name_clip_length: Option<u32>,
    fk_style: Option<String>,
    use_fk_initially_deferred: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Entity {
    group: String,
    table: String,
    rebuilt: bool,
    runtime: bool,
    primary_key: Vec<String>,
    fields: BTreeMap<String, Column>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    indexes: BTreeMap<String, Index>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    relationships: BTreeSet<Relationship>,
    /// The `text-fts` fields, each with the generated column and index of the dialects that make them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    fts: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Column {
    column: String,
    #[serde(rename = "type")]
    field_type: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    required: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    encrypted: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    blind_index: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Index {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unique: bool,
    fields: Vec<String>,
}

/// A `one` relationship that makes a foreign key: its name, the related entity, the constraint name it gives and the
/// pairs of field names.
#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone)]
#[serde(deny_unknown_fields)]
struct Relationship {
    name: String,
    related: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fk_name: Option<String>,
    keys: Vec<(String, String)>,
}

fn entity(model: &EntityModel, entity: &EntityDefinition) -> Result<Entity, Error> {
    let fields: BTreeMap<_, _> = entity
        .fields
        .iter()
        .map(|field| {
            (
                field.name.clone(),
                Column {
                    column: field.column_name.clone(),
                    field_type: field.field_type.clone(),
                    required: field.is_pk || field.not_null,
                    encrypted: field.encrypt,
                    blind_index: field.blind_index,
                },
            )
        })
        .collect();
    let mut indexes = BTreeMap::new();
    for index in &entity.indexes {
        if let Some(f) = index.fields.iter().find(|f| !fields.contains_key(*f)) {
            return Err(Error::new(format!(
                "{}.{}: unknown index field {f}",
                entity.full_name, index.name
            )));
        }
        let definition = Index {
            unique: index.unique,
            fields: index.fields.clone(),
        };
        if indexes.insert(index.name.clone(), definition).is_some() {
            return Err(Error::new(format!(
                "{}: duplicate index {}",
                entity.full_name, index.name
            )));
        }
    }
    let mut relationships = BTreeSet::new();
    for rel in &entity.relationships {
        if rel.is_auto_reverse || rel.relationship_type != "one" || rel.key_pairs.is_empty() {
            continue;
        }
        let related = model.entity(&rel.related)?;
        relationships.insert(Relationship {
            name: rel.name.clone(),
            related: related.full_name.clone(),
            fk_name: rel.fk_name.clone(),
            keys: rel.key_pairs.iter().map(|(a, b)| (a.clone(), b.clone())).collect(),
        });
    }
    Ok(Entity {
        group: entity.group.as_deref().unwrap_or("transactional").into(),
        table: entity.table_name.clone(),
        rebuilt: entity.rebuilt,
        runtime: entity.runtime,
        primary_key: entity.pk_field_names().into_iter().map(String::from).collect(),
        fields,
        indexes,
        relationships,
        fts: entity
            .fields
            .iter()
            .filter(|f| f.field_type == "text-fts")
            .map(|f| f.name.clone())
            .collect(),
    })
}

fn dialect_info(model: &EntityModel, dialect: &Dialect) -> DialectInfo {
    DialectInfo {
        sql_types: model
            .dictionary_types()
            .iter()
            .map(|entry| {
                let sql = dialect.sql_type(&entry.type_name).unwrap_or(&entry.default_sql_type);
                (entry.type_name.clone(), sql.to_string())
            })
            .collect(),
        storage: Storage {
            character_set: dialect.character_set.clone(),
            collate: dialect.collate.clone(),
            table_engine: dialect.table_engine.clone(),
            unique_where_not_null: dialect.use_indexes_unique_where_not_null,
        },
        ddl: DdlOptions {
            legacy_names: dialect.legacy_names,
            name_replaces: dialect
                .name_replaces
                .iter()
                .map(|pair| (pair.original.clone(), pair.replace.clone()))
                .collect(),
            use_indexes: dialect.use_indexes,
            use_indexes_unique: dialect.use_indexes_unique,
            use_foreign_keys: dialect.use_foreign_keys,
            use_foreign_key_indexes: dialect.use_foreign_key_indexes,
            fts_ddl: dialect.fts_ddl,
            fts_style: dialect.fts_style.clone(),
            fts_config: dialect.fts_config.clone(),
            constraint_name_clip_length: dialect.constraint_name_clip_length,
            fk_style: dialect.fk_style.clone(),
            use_fk_initially_deferred: dialect.use_fk_initially_deferred,
        },
    }
}

pub(super) fn snapshot(
    model: &EntityModel,
    components: BTreeSet<String>,
    profiles: &Dialects,
) -> Result<Snapshot, Error> {
    let mut dialects = BTreeMap::new();
    for name in DIALECTS {
        let dialect = profiles
            .get(name)
            .ok_or_else(|| Error::new(format!("missing database profile {name}")))?;
        dialects.insert(name.to_owned(), dialect_info(model, dialect));
    }
    let mut entities = BTreeMap::new();
    let mut errors = Vec::new();
    for definition in model.entities() {
        if definition.is_view || definition.package_name == "moqui.test" {
            continue;
        }
        match entity(model, definition) {
            Ok(found) => {
                entities.insert(definition.full_name.clone(), found);
            }
            Err(err) => errors.push(err.to_string()),
        }
    }
    if !errors.is_empty() {
        return Err(Error::new(errors.join("\n")));
    }
    Ok(Snapshot {
        format: FORMAT,
        components,
        base: None,
        java_types: model
            .dictionary_types()
            .iter()
            .map(|entry| (entry.type_name.clone(), entry.java_type.clone()))
            .collect(),
        dialects,
        entities,
    })
}

impl Snapshot {
    /// Leave out the entities `base` holds alike, and name it (a file beside this one) for the comparison.
    pub(super) fn over(mut self, base: &Snapshot, name: &str) -> Result<Self, Error> {
        if base.dialects != self.dialects || base.java_types != self.java_types {
            return Err(Error::new(format!(
                "{name}: another dictionary or dialect options than this model's"
            )));
        }
        self.entities
            .retain(|entity, definition| base.entities.get(entity) != Some(definition));
        self.base = Some(name.to_owned());
        Ok(self)
    }

    /// Read a snapshot, with the entities of the base it names (beside it) where it leaves them out.
    pub(super) fn read(path: &Path) -> Result<Self, Error> {
        let mut snapshot: Snapshot = super::read(path)?;
        if snapshot.format != FORMAT {
            return Err(Error::new(format!(
                "{}: snapshot format {}, not {FORMAT}",
                path.display(),
                snapshot.format
            )));
        }
        if let Some(name) = snapshot.base.take() {
            if name.contains('/') || name.contains('\\') || name.starts_with('.') {
                return Err(Error::new(format!(
                    "{}: base {name} is not a file beside it",
                    path.display()
                )));
            }
            let base = Self::read(&path.with_file_name(&name))?;
            for (entity, definition) in base.entities {
                snapshot.entities.entry(entity).or_insert(definition);
            }
        }
        Ok(snapshot)
    }

    /// Compact JSON, one entity a line, so a release's file stays small and a diff names the entities that changed.
    pub(super) fn write(&self, file: &Path) -> Result<(), Error> {
        let mut out = String::new();
        out.push_str(&format!(
            "{{\"format\":{},\n\"components\":{},\n",
            self.format,
            json(&self.components)?
        ));
        if let Some(base) = &self.base {
            out.push_str(&format!("\"base\":{},\n", json(base)?));
        }
        out.push_str(&format!("\"java_types\":{},\n\"dialects\":{{", json(&self.java_types)?));
        for (i, (name, info)) in self.dialects.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            out.push_str(&format!("{}:{}", json(name)?, json(info)?));
        }
        out.push_str("},\n\"entities\":{");
        for (i, (name, entity)) in self.entities.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            out.push_str(&format!("{}:{}", json(name)?, json(entity)?));
        }
        out.push_str("}}\n");
        std::fs::File::create_new(file)
            .and_then(|mut f| f.write_all(out.as_bytes()))
            .map_err(|err| Error::new(format!("{}: {err}", file.display())))
    }
}

/// serde_json's compact form of a value.
fn json<T: Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|err| Error::new(err.to_string()))
}

/// What a dialect makes of an entity: its indexes (none without `use-indexes`; a unique one plain without
/// `use-indexes-unique`), its foreign keys and the indexes generated for them and for full-text fields.
struct Made<'a> {
    indexes: BTreeMap<&'a str, (bool, &'a [String])>,
    foreign_keys: BTreeSet<&'a Relationship>,
    generated: BTreeSet<String>,
}

fn made<'a>(entity: &'a Entity, ddl: &DdlOptions) -> Made<'a> {
    let indexes = if ddl.use_indexes {
        entity
            .indexes
            .iter()
            .map(|(name, index)| {
                (
                    name.as_str(),
                    (index.unique && ddl.use_indexes_unique, index.fields.as_slice()),
                )
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    let foreign_keys = if ddl.use_foreign_keys {
        entity.relationships.iter().collect()
    } else {
        BTreeSet::new()
    };
    let mut generated = BTreeSet::new();
    if ddl.use_indexes && ddl.use_foreign_key_indexes {
        generated.extend(
            entity
                .relationships
                .iter()
                .map(|rel| format!("foreign key index of {}", rel.name)),
        );
    }
    if ddl.fts_ddl {
        generated.extend(entity.fts.iter().map(|field| format!("full-text index of {field}")));
    }
    Made {
        indexes,
        foreign_keys,
        generated,
    }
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
    for (dialect, info) in &current.dialects {
        let Some(old) = previous.dialects.get(dialect) else {
            continue;
        };
        if old.storage != info.storage {
            errors.insert(format!("{dialect} table or unique index options changed"));
        }
        if old.ddl != info.ddl {
            errors.insert(format!("{dialect} naming, index or foreign key options changed"));
        }
        for (name, sql) in &old.sql_types {
            let java = previous.java_types.get(name).map_or("", String::as_str);
            if info.sql_types.get(name) != Some(sql) || current.java_types.get(name).map(String::as_str) != Some(java) {
                errors.insert(format!(
                    "{dialect} dictionary {name}: removed or retyped from {sql} ({java})"
                ));
            }
        }
        let ddl = &info.ddl;
        for (name, before) in &previous.entities {
            let label = format!("{dialect} {name}");
            let after = current.entities.get(name);
            // A rebuilt table may be replaced under a fresh storage name. Old members still need the original.
            if before.rebuilt
                && !before.runtime
                && !current
                    .entities
                    .values()
                    .any(|t| t.table == before.table && t.group == before.group)
            {
                continue;
            }
            let Some(after) = after else {
                errors.insert(format!("{label}: removed entity"));
                continue;
            };
            if before.group != after.group || before.table != after.table {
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
            let (was, now) = (made(before, &old.ddl), made(after, ddl));
            for (index, definition) in &was.indexes {
                if now.indexes.get(index) != Some(definition) {
                    errors.insert(format!("{label}.{index}: removed or changed index"));
                }
            }
            for (index, (unique, _)) in &now.indexes {
                if !was.indexes.contains_key(index) {
                    if *unique {
                        errors.insert(format!("{label}.{index}: new unique index"));
                    } else {
                        report
                            .review
                            .insert(format!("{label}.{index}: plan index creation on large tables"));
                    }
                }
            }
            for definition in was.foreign_keys.difference(&now.foreign_keys) {
                errors.insert(format!("{label}.{}: removed or changed foreign key", definition.name));
            }
            for index in was.generated.difference(&now.generated) {
                errors.insert(format!("{label}: removed or changed generated {index}"));
            }
            for index in now.generated.difference(&was.generated) {
                report.review.insert(format!("{label}: plan generated {index}"));
            }
        }
        if !ddl.use_foreign_keys {
            continue;
        }
        for (name, after) in &current.entities {
            for definition in &after.relationships {
                let unsafe_addition = match previous.entities.get(name) {
                    Some(before) => !made(before, &old.ddl).foreign_keys.contains(definition),
                    None => previous.entities.contains_key(&definition.related),
                };
                if unsafe_addition {
                    errors.insert(format!(
                        "{dialect} {name}.{}: new foreign key involves an existing table",
                        definition.name
                    ));
                }
            }
        }
    }
    report
}
