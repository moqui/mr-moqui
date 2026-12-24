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

//! What the tools entity screens read about the model, from `EntityFacadeImpl` and `EntityDefinition`: the entity
//! names, the entity list with its filters, the counts by package, one definition with its fields, relationships,
//! and dependents, the data source groups, the EECA rules, and the SQL runner's statement.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use moqui_db::model::{
    EntityDefinition, EntityModel, FilterEmpty, FilterParent, FilterParents, FilterThrough, MemberEntity, Relationship,
};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::exec::SqlSyntax;
use super::facade::EntityFacade;
use crate::driver::{ColumnOrigin, DbCancel, DbConnection};
use crate::transaction::{TransactionAttribute, TransactionManager};

/// `(?i).*filter.*`, as the Java list filters write it. The matcher has no inline flags, so the case is folded on both
/// sides when the filter has no escape. A filter that is not a pattern the matcher reads is a plain substring.
pub fn name_matches(name: &str, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let pattern = format!(".*{filter}.*");
    if let Ok(found) = moqui_lib::object::regex_full_match(name, &pattern) {
        if found {
            return true;
        }
        if !filter.contains('\\') {
            let folded = format!(".*{}.*", filter.to_lowercase());
            return moqui_lib::object::regex_full_match(&name.to_lowercase(), &folded).unwrap_or(false);
        }
        return false;
    }
    name.to_lowercase().contains(&filter.to_lowercase())
}

/// `isEntityDefined`: a full name, a short name, or a short alias of a defined entity, or a DB view entity. As Java's, a
/// `DataDocument.<id>` name is not one, though a find on it works.
pub fn is_entity_defined(facade: &EntityFacade, name: &str) -> bool {
    !name.is_empty()
        && (facade.with_model(|model| model.entity(name).is_ok())
            || (!name.starts_with("DataDocument.") && facade.with_entity(name, |_, _, _| Ok(())).is_ok()))
}

/// The full name of the entity named `name` (full, short, or a short alias) in the file model.
pub fn entity_full_name(facade: &EntityFacade, name: &str) -> Option<String> {
    facade.with_model(|model| model.entity(name).ok().map(|entity| entity.full_name.clone()))
}

/// `getAllEntityNames(filterRegexp)`: every full entity name, sorted.
pub fn all_entity_names(facade: &EntityFacade, filter: &str) -> Vec<String> {
    entity_names(facade, filter, false)
}

/// Limit the names offered for new references, keeping old references and full exports valid.
pub fn entity_names(facade: &EntityFacade, filter: &str, exclude_deprecated: bool) -> Vec<String> {
    facade.with_model(|model| {
        let names: BTreeSet<String> = model
            .entities()
            .iter()
            .filter(|entity| !exclude_deprecated || !entity.deprecated)
            .map(|entity| entity.full_name.clone())
            .filter(|name| name.contains('.') && name_matches(name, filter))
            .collect();
        names.into_iter().collect()
    })
}

fn text(value: &str) -> Value {
    Value::string(value)
}

/// `getAllEntitiesInfo`: one map for each entity (`entityName`, `package`, `isView`, `fullEntityName`, `tableName`),
/// ordered by `order_by` (a field, `-` for descending). A master-only list keeps the entities that have dependents, are
/// not a type, enumeration, or status entity, and have one primary key field.
pub fn all_entities_info(
    facade: &EntityFacade,
    order_by: &str,
    filter: &str,
    master_only: bool,
    exclude_views: bool,
) -> Vec<moqui_lib::object::ValueMap> {
    let names = all_entity_names(facade, filter);
    let mut rows: Vec<moqui_lib::object::ValueMap> = facade.with_model(|model| {
        names
            .iter()
            .filter_map(|name| model.entity_full(name))
            .filter(|entity| !(exclude_views && entity.is_view))
            .filter(|entity| {
                !master_only
                    || (entity.has_dependents
                        && !entity.full_name.ends_with("Type")
                        && entity.full_name != "moqui.basic.Enumeration"
                        && entity.full_name != "moqui.basic.StatusItem"
                        && entity.pk_field_names().len() <= 1)
            })
            .map(|entity| {
                let mut row = IndexMap::default();
                row.insert("entityName".to_string(), text(&entity.entity_name));
                row.insert("package".to_string(), text(&entity.package_name));
                row.insert("deprecated".to_string(), Value::Bool(entity.deprecated));
                row.insert("runtime".to_string(), Value::Bool(entity.runtime));
                row.insert("rebuilt".to_string(), Value::Bool(entity.rebuilt));
                row.insert(
                    "isView".to_string(),
                    text(if entity.is_view { "true" } else { "false" }),
                );
                row.insert("fullEntityName".to_string(), text(&entity.full_name));
                row.insert("tableName".to_string(), text(&entity.table_name));
                // the encrypted fields, for the secret access map (plans/archive/Sealed-Secrets.md §3.10)
                row.insert(
                    "encryptedFields".to_string(),
                    Value::List(
                        entity
                            .fields
                            .iter()
                            .filter(|field| field.encrypt)
                            .map(|field| text(&field.name))
                            .collect(),
                    ),
                );
                row
            })
            .collect()
    });
    order_rows(&mut rows, order_by);
    rows
}

/// Sort maps by one field as `CollectionUtilities.orderMapList` does: `-` descends, `^` and `+` are dropped.
fn order_rows(rows: &mut [moqui_lib::object::ValueMap], order_by: &str) {
    let mut field = order_by.trim();
    let descending = field.starts_with('-');
    field = field.trim_start_matches(['-', '+', '^']);
    if field.is_empty() {
        return;
    }
    rows.sort_by(|left, right| {
        let left = left
            .get(field)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        let right = right
            .get(field)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        if descending {
            right.cmp(&left)
        } else {
            left.cmp(&right)
        }
    });
}

/// `getAllEntityInfo(levels, excludeViewEntities)`: entity and view counts by the first `levels` parts of the name.
pub fn all_entity_info(facade: &EntityFacade, levels: usize, exclude_views: bool) -> Vec<moqui_lib::object::ValueMap> {
    let mut counts: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    facade.with_model(|model| {
        for name in all_entity_names(facade, "") {
            let Some(entity) = model.entity_full(&name) else {
                continue;
            };
            if exclude_views && entity.is_view {
                continue;
            }
            let entry = counts.entry(name_prefix(&name, levels)).or_default();
            if entity.is_view {
                entry.1 += 1;
            } else {
                entry.0 += 1;
            }
        }
    });
    counts
        .into_iter()
        .map(|(name, (entities, views))| {
            let mut row = IndexMap::default();
            row.insert("name".to_string(), Value::string(name));
            row.insert("entities".to_string(), Value::I64(entities));
            row.insert("viewEntities".to_string(), Value::I64(views));
            row
        })
        .collect()
}

/// The name up to the dot after `levels` parts, as the Java counts group it: `indexOf(".", last + 1)` each level, and
/// the whole name when the last search finds no dot. As in Java, a search after a miss starts over at the first dot.
pub fn name_prefix(name: &str, levels: usize) -> String {
    let mut last: Option<usize> = Some(0);
    for _ in 0..levels {
        let from = last.map_or(0, |at| at + 1);
        last = name.get(from..).and_then(|rest| rest.find('.')).map(|at| from + at);
    }
    last.and_then(|at| name.get(..at)).unwrap_or(name).to_string()
}

/// `getPrettyName(title, baseName)`: the entity name split at capitals, without the parts of `base_name`, then the title.
pub fn pretty_name(entity_name: &str, title: Option<&str>, base_name: Option<&str>) -> String {
    let split = |text: &str| -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        for ch in text.chars() {
            if ch.is_uppercase() || parts.is_empty() {
                parts.push(String::new());
            }
            if let Some(last) = parts.last_mut() {
                last.push(ch);
            }
        }
        parts
    };
    let base: BTreeSet<String> = base_name
        .map(|base| split(base).into_iter().collect())
        .unwrap_or_default();
    let mut pretty: Vec<String> = split(entity_name)
        .into_iter()
        .filter(|part| !base.contains(part))
        .collect();
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        let title_text = split(title).join(" ");
        if pretty.is_empty() {
            pretty.push(title_text);
        } else {
            pretty.push(format!("({title_text})"));
        }
    }
    if pretty.is_empty() {
        return moqui_lib::string::camel_case_to_pretty(entity_name);
    }
    pretty.join(" ")
}

/// Java's `RelationshipInfo.dependent` (`hasReverse`): the related entity has a `one` or `one-nofk` relationship back
/// to `entity` with the same title, whatever this relationship's type, so a one-to-one is a dependent too.
pub fn is_dependent(model: &EntityModel, entity: &EntityDefinition, relationship: &Relationship) -> bool {
    let Some(related) = model.entity_full(&relationship.related) else {
        return false;
    };
    let title = relationship.title.as_deref().filter(|title| !title.is_empty());
    related.relationships.iter().any(|back| {
        matches!(back.relationship_type.as_str(), "one" | "one-nofk")
            && back.title.as_deref().filter(|title| !title.is_empty()) == title
            && (back.related == entity.full_name || back.related_entity_name == entity.entity_name)
    })
}

/// The records that hold the entity's (`relationship@filter-through`), each `{entityName, through, empty}`; null when a
/// mark does not lead to one.
fn filter_parents(entity: &EntityDefinition) -> Value {
    let parents = match &entity.filter_parents {
        FilterParents::None => &[][..],
        FilterParents::Held(parents) => parents,
        FilterParents::Invalid => return Value::Null,
    };
    let row = |parent: &FilterParent| {
        let mut row = IndexMap::default();
        row.insert("entityName".to_string(), text(&parent.entity_name));
        let any = parent.through == FilterThrough::Any;
        row.insert("through".to_string(), text(if any { "any" } else { "all" }));
        let shared = parent.empty == FilterEmpty::Shared;
        row.insert("empty".to_string(), text(if shared { "shared" } else { "nobody" }));
        Value::Map(row)
    };
    Value::List(parents.iter().map(row).collect())
}

/// A member of a view: whether a row of the view may have none of it, whether an alias is computed over several, and
/// which of its fields the view has an alias of (none with a function, which no filter compares).
fn member_info(view: &EntityDefinition, member: &MemberEntity) -> Value {
    let alias = member.entity_alias.as_str();
    let mut row = IndexMap::default();
    row.insert("entityAlias".to_string(), text(alias));
    row.insert("entityName".to_string(), text(&member.entity_name));
    row.insert("optional".to_string(), Value::Bool(view.may_be_missing(member)));
    let of_member = || {
        view.aliases
            .iter()
            .filter(|field| field.entity_alias.as_deref() == Some(alias))
    };
    row.insert(
        "aggregated".to_string(),
        Value::Bool(of_member().any(|field| field.aggregates())),
    );
    let names = of_member()
        .filter(|field| field.function.is_none())
        .map(|field| text(field.field.as_deref().unwrap_or(&field.name)));
    row.insert("fieldNames".to_string(), Value::List(names.collect()));
    Value::Map(row)
}

fn relationship_info(model: &EntityModel, entity: &EntityDefinition, relationship: &Relationship) -> Value {
    let related_short = model.entity_full(&relationship.related).map_or_else(
        || relationship.related_entity_name.clone(),
        |related| related.entity_name.clone(),
    );
    let key_map: moqui_lib::object::ValueMap = relationship
        .key_pairs
        .iter()
        .map(|(field, related)| (field.clone(), Value::string(related)))
        .collect();
    let mut row = IndexMap::default();
    row.insert("type".to_string(), text(&relationship.relationship_type));
    row.insert(
        "isTypeOne".to_string(),
        Value::Bool(relationship.relationship_type.starts_with("one")),
    );
    row.insert(
        "title".to_string(),
        relationship.title.as_deref().map_or(Value::Null, text),
    );
    row.insert("relatedEntityName".to_string(), text(&relationship.related));
    row.insert("relationshipName".to_string(), text(&relationship.name));
    row.insert(
        "shortAlias".to_string(),
        relationship.short_alias.as_deref().map_or(Value::Null, text),
    );
    row.insert(
        "prettyName".to_string(),
        Value::string(pretty_name(
            &related_short,
            relationship.title.as_deref(),
            Some(&entity.entity_name),
        )),
    );
    row.insert("keyMap".to_string(), Value::Map(key_map));
    row.insert(
        "dependent".to_string(),
        Value::Bool(is_dependent(model, entity, relationship)),
    );
    row.insert("mutable".to_string(), Value::Bool(relationship.mutable));
    row.insert("isAutoReverse".to_string(), Value::Bool(relationship.is_auto_reverse));
    Value::Map(row)
}

/// `EntityDependents`: the text of the dependent tree, as `toString` writes it, and every descendant's name.
fn dependents(model: &EntityModel, entity: &EntityDefinition) -> (String, Vec<String>) {
    let mut text_out = String::new();
    let mut visited = BTreeSet::new();
    let mut all = BTreeSet::new();
    let mut ancestors = vec![entity.full_name.clone()];
    build_dependents(model, entity, 0, &mut text_out, &mut visited, &mut ancestors);
    // Java's `getAllDescendants`: every dependent reached, at any depth (the text stops at level 4).
    let mut pending = vec![entity.full_name.clone()];
    let mut walked = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if !walked.insert(name.clone()) {
            continue;
        }
        let Some(current) = model.entity_full(&name) else {
            continue;
        };
        for relationship in current
            .relationships
            .iter()
            .filter(|rel| is_dependent(model, current, rel))
        {
            all.insert(relationship.related.clone());
            pending.push(relationship.related.clone());
        }
    }
    (text_out, all.into_iter().collect())
}

fn build_dependents(
    model: &EntityModel,
    entity: &EntityDefinition,
    level: usize,
    out: &mut String,
    visited: &mut BTreeSet<String>,
    ancestors: &mut Vec<String>,
) {
    let indent = "- ".repeat(level + 1);
    for relationship in entity
        .relationships
        .iter()
        .filter(|rel| is_dependent(model, entity, rel))
    {
        let pairs: Vec<String> = relationship
            .key_pairs
            .iter()
            .map(|(field, related)| format!("{field}:{related}"))
            .collect();
        out.push_str(&format!("{indent}{} [{}]\n", relationship.name, pairs.join(", ")));
        let Some(related) = model.entity_full(&relationship.related) else {
            continue;
        };
        if ancestors.contains(&related.full_name) {
            continue;
        }
        if level < 4 && !visited.contains(&related.full_name) {
            ancestors.push(related.full_name.clone());
            build_dependents(model, related, level + 1, out, visited, ancestors);
            ancestors.pop();
            visited.insert(related.full_name.clone());
        } else if visited.contains(&related.full_name) {
            out.push_str(&format!("{indent}- Dependants already displayed\n"));
        } else {
            out.push_str(&format!("{indent}- Reached level limit\n"));
        }
    }
}

/// One entity as the tools screens read an `EntityDefinition`: the names, the flags of `entityInfo`, the fields, the
/// relationships, the master definitions, the dependents, and the entity element's attributes. `None` when the entity
/// is not defined. A DB view entity or `DataDocument.<id>` is one too.
pub fn definition_info(facade: &EntityFacade, name: &str) -> Option<moqui_lib::object::ValueMap> {
    let found = facade.with_entity(name, |entity, _, model| {
        let mut map = IndexMap::default();
        map.insert("fullEntityName".to_string(), text(&entity.full_name));
        map.insert("entityName".to_string(), text(&entity.entity_name));
        map.insert("packageName".to_string(), text(&entity.package_name));
        map.insert("isViewEntity".to_string(), Value::Bool(entity.is_view));
        map.insert("tableName".to_string(), text(&entity.table_name));
        map.insert(
            "groupName".to_string(),
            entity.group.as_deref().map_or(Value::Null, text),
        );
        map.insert(
            "shortAlias".to_string(),
            entity.short_alias.as_deref().map_or(Value::Null, text),
        );
        let needs_audit = needs_audit_log(entity);
        map.insert(
            "needsEncrypt".to_string(),
            Value::Bool(entity.fields.iter().any(|field| field.encrypt)),
        );
        map.insert("needsAuditLog".to_string(), Value::Bool(needs_audit));
        map.insert("createOnly".to_string(), Value::Bool(entity.create_only));
        map.insert("cache".to_string(), text(&entity.cache));
        map.insert(
            "pkFieldNames".to_string(),
            Value::List(entity.pk_field_names().into_iter().map(Value::string).collect()),
        );
        map.insert(
            "allFieldNames".to_string(),
            Value::List(entity.field_names().into_iter().map(Value::string).collect()),
        );
        let fields = entity
            .fields
            .iter()
            .map(|field| {
                let mut row = IndexMap::default();
                row.insert("name".to_string(), text(&field.name));
                row.insert("type".to_string(), text(&field.field_type));
                row.insert("columnName".to_string(), text(&field.column_name));
                row.insert("javaType".to_string(), text(&field.java_type));
                row.insert("isPk".to_string(), Value::Bool(field.is_pk));
                row.insert(
                    "enableAuditLog".to_string(),
                    text(field.enable_audit_log.as_deref().unwrap_or("false")),
                );
                row.insert("encrypt".to_string(), Value::Bool(field.encrypt));
                row.insert("aiOptOut".to_string(), Value::Bool(field.ai_opt_out));
                row.insert("deprecated".to_string(), Value::Bool(field.deprecated));
                row.insert("enableLocalization".to_string(), Value::Bool(field.enable_localization));
                row.insert(
                    "defaultStr".to_string(),
                    field.default_value.as_deref().map_or(Value::Null, text),
                );
                row.insert("createOnly".to_string(), Value::Bool(field.create_only));
                row.insert("notNull".to_string(), Value::Bool(field.not_null));
                Value::Map(row)
            })
            .collect();
        map.insert("fields".to_string(), Value::List(fields));
        map.insert(
            "relationships".to_string(),
            Value::List(
                entity
                    .relationships
                    .iter()
                    .map(|relationship| relationship_info(model, entity, relationship))
                    .collect(),
            ),
        );
        map.insert(
            "masterNames".to_string(),
            Value::List(
                entity
                    .masters
                    .iter()
                    .map(|master| Value::string(&master.name))
                    .collect(),
            ),
        );
        map.insert("filterParents".to_string(), filter_parents(entity));
        if entity.is_view {
            let members = entity.member_entities.iter();
            map.insert(
                "memberEntities".to_string(),
                Value::List(members.map(|member| member_info(entity, member)).collect()),
            );
        }
        let (tree, descendants) = dependents(model, entity);
        map.insert("dependentsText".to_string(), Value::string(tree));
        map.insert(
            "allDescendants".to_string(),
            Value::List(descendants.into_iter().map(Value::string).collect()),
        );
        let mut attributes = IndexMap::default();
        attributes.insert("entity-name".to_string(), text(&entity.entity_name));
        attributes.insert("package".to_string(), text(&entity.package_name));
        if let Some(group) = &entity.group {
            attributes.insert("group-name".to_string(), text(group));
        }
        if let Some(audit) = &entity.enable_audit_log {
            attributes.insert("enable-audit-log".to_string(), text(audit));
        }
        attributes.insert("cache".to_string(), text(&entity.cache));
        attributes.insert("use".to_string(), text(&entity.entity_use));
        for (name, marked) in [
            ("deprecated", entity.deprecated),
            ("rebuilt", entity.rebuilt),
            ("runtime", entity.runtime),
        ] {
            map.insert(name.to_string(), Value::Bool(marked));
            if marked {
                attributes.insert(name.to_string(), text("true"));
            }
        }
        if entity.has_dependents {
            attributes.insert("has-dependents".to_string(), text("true"));
        }
        map.insert("entityAttributes".to_string(), Value::Map(attributes));
        Ok(map)
    });
    found.ok()
}

/// [`definition_info`] with what an entity view shows besides (plans/archive/design-dev-aide.md 8.1, 8.3): each field's SQL
/// type in its group's database, the indexes, the master definitions with their details, and for a view entity its
/// members, its aliases as declared (not those `alias-all` made), its `alias-all`s and whether it has a condition.
pub fn entity_detail(facade: &EntityFacade, name: &str) -> Option<moqui_lib::object::ValueMap> {
    let mut map = definition_info(facade, name)?;
    let extra = facade.with_entity(name, |entity, dialect, model| {
        let mut extra = IndexMap::new();
        extra.insert("databaseName".to_string(), text(&dialect.name));
        extra.insert(
            "sqlTypes".to_string(),
            Value::Map(
                entity
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.name.clone(),
                            moqui_db::sql::field_sql_type(model, dialect, field).map_or(Value::Null, |sql| text(&sql)),
                        )
                    })
                    .collect(),
            ),
        );
        let list = |items: Vec<Value>| Value::List(items);
        extra.insert(
            "indexes".to_string(),
            list(
                entity
                    .indexes
                    .iter()
                    .map(|index| {
                        let mut row = IndexMap::default();
                        row.insert("name".to_string(), text(&index.name));
                        row.insert("unique".to_string(), Value::Bool(index.unique));
                        row.insert(
                            "fields".to_string(),
                            Value::List(index.fields.iter().map(Value::string).collect()),
                        );
                        Value::Map(row)
                    })
                    .collect(),
            ),
        );
        fn detail(of: &moqui_db::model::MasterDetail) -> Value {
            let mut row = IndexMap::default();
            row.insert("relationship".to_string(), text(&of.relationship));
            row.insert(
                "useMaster".to_string(),
                of.use_master.as_deref().map_or(Value::Null, text),
            );
            row.insert(
                "details".to_string(),
                Value::List(of.details.iter().map(detail).collect()),
            );
            Value::Map(row)
        }
        extra.insert(
            "masters".to_string(),
            list(
                entity
                    .masters
                    .iter()
                    .map(|master| {
                        let mut row = IndexMap::default();
                        row.insert("name".to_string(), text(&master.name));
                        row.insert(
                            "details".to_string(),
                            Value::List(master.details.iter().map(detail).collect()),
                        );
                        Value::Map(row)
                    })
                    .collect(),
            ),
        );
        if entity.is_view {
            extra.insert(
                "members".to_string(),
                list(
                    entity
                        .member_entities
                        .iter()
                        .map(|member| {
                            let mut row = IndexMap::default();
                            row.insert("entityAlias".to_string(), text(&member.entity_alias));
                            row.insert("entityName".to_string(), text(&member.entity_name));
                            row.insert(
                                "joinFromAlias".to_string(),
                                member.join_from_alias.as_deref().map_or(Value::Null, text),
                            );
                            row.insert("joinOptional".to_string(), Value::Bool(member.join_optional));
                            row.insert(
                                "relationship".to_string(),
                                member.relationship.as_deref().map_or(Value::Null, text),
                            );
                            row.insert(
                                "keyMaps".to_string(),
                                Value::List(
                                    member
                                        .key_map
                                        .iter()
                                        .map(|key| {
                                            let mut pair = IndexMap::default();
                                            pair.insert("fieldName".to_string(), text(&key.field_name));
                                            pair.insert(
                                                "related".to_string(),
                                                key.related.as_deref().map_or(Value::Null, text),
                                            );
                                            Value::Map(pair)
                                        })
                                        .collect(),
                                ),
                            );
                            Value::Map(row)
                        })
                        .collect(),
                ),
            );
            extra.insert(
                "aliases".to_string(),
                list(
                    entity
                        .aliases
                        .iter()
                        .filter(|alias| !alias.from_alias_all)
                        .map(|alias| {
                            let mut row = IndexMap::default();
                            row.insert("name".to_string(), text(&alias.name));
                            row.insert(
                                "entityAlias".to_string(),
                                alias.entity_alias.as_deref().map_or(Value::Null, text),
                            );
                            row.insert("field".to_string(), alias.field.as_deref().map_or(Value::Null, text));
                            row.insert(
                                "function".to_string(),
                                alias.function.as_deref().map_or(Value::Null, text),
                            );
                            row.insert(
                                "type".to_string(),
                                alias.field_type.as_deref().map_or(Value::Null, text),
                            );
                            Value::Map(row)
                        })
                        .collect(),
                ),
            );
            extra.insert(
                "aliasAlls".to_string(),
                list(
                    entity
                        .alias_alls
                        .iter()
                        .map(|all| {
                            let mut row = IndexMap::default();
                            row.insert("entityAlias".to_string(), text(&all.entity_alias));
                            row.insert("prefix".to_string(), all.prefix.as_deref().map_or(Value::Null, text));
                            row.insert(
                                "exclude".to_string(),
                                Value::List(all.exclude.iter().map(Value::string).collect()),
                            );
                            Value::Map(row)
                        })
                        .collect(),
                ),
            );
            extra.insert(
                "hasCondition".to_string(),
                Value::Bool(entity.entity_condition.is_some()),
            );
        }
        Ok(extra)
    });
    if let Ok(extra) = extra {
        map.extend(extra);
    }
    Some(map)
}

/// The SQL a find of all of a view entity's rows makes, at most `limit` of them, for the view-entity editor's Run
/// (plans/archive/design-dev-aide.md 8.3). Its parameters are the view's own condition values.
///
/// # Errors
///
/// Returns an error when the entity is not defined or not a view, or its SQL does not build.
pub fn view_sql(facade: &EntityFacade, name: &str, limit: i64) -> Result<String, Error> {
    facade.with_entity(name, |entity, dialect, model| {
        if !entity.is_view {
            return Err(Error::new(format!("{name} is not a view entity")));
        }
        let statement = moqui_db::sql::select_view(
            entity,
            model,
            dialect,
            &super::find::FindValues,
            None,
            &[],
            moqui_db::sql::LimitOffset {
                limit: Some(limit),
                offset: None,
            },
        )?;
        Ok(statement.sql)
    })
}

/// The field types of the entity model's dictionary, each with its Java type and its SQL type in the database of
/// `group` (the default group's when none), for an entity view's type picker.
pub fn field_types(facade: &EntityFacade, group: Option<&str>) -> Vec<moqui_lib::object::ValueMap> {
    let dialect = {
        let default_group = facade.inner.default_group.as_str();
        facade
            .inner
            .groups
            .get(group.unwrap_or(default_group))
            .or_else(|| facade.inner.groups.get(default_group))
            .map(|runtime| runtime.dialect.clone())
    };
    facade.with_model(|model| {
        model
            .dictionary_types()
            .iter()
            .map(|entry| {
                let mut row = IndexMap::default();
                row.insert("type".to_string(), text(&entry.type_name));
                row.insert("javaType".to_string(), text(&entry.java_type));
                let sql = dialect
                    .as_ref()
                    .and_then(|dialect| dialect.sql_type(&entry.type_name))
                    .unwrap_or(&entry.default_sql_type);
                row.insert("sqlType".to_string(), text(sql));
                row
            })
            .collect()
    })
}

/// The entity group names, sorted: `getDatasourceGroupNames`.
pub fn datasource_group_names(facade: &EntityFacade) -> Vec<String> {
    let mut names: Vec<String> = facade.inner.groups.keys().cloned().collect();
    names.sort();
    names
}

/// What one statement of the SQL runner gave: the columns and rows of a query, or the count of an update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SqlResult {
    pub columns: Vec<String>,
    /// Where each of `columns` comes from, as the driver told it (plans/archive/Tools-Database.md 9.5): empty when it
    /// did not, and with no rows. [`resolve_column_origins`] names the tables and columns.
    pub column_origins: Vec<Option<ColumnOrigin>>,
    pub records: Vec<Vec<Value>>,
    pub limit_reached: bool,
    /// For a statement that is not a query.
    pub rows_affected: Option<u64>,
}

/// How [`run_sql_with`] runs its statement. The default reads every row, in the caller's transaction or none, and
/// tells no one when the statement starts.
#[derive(Default)]
pub struct SqlRunOptions<'a> {
    /// A query reads at most this many rows; 0 reads them all.
    pub limit: usize,
    /// Run in a read-only transaction of its own, so the database refuses a write: Postgres
    /// `SET TRANSACTION READ ONLY`, MySQL `START TRANSACTION READ ONLY` (plans/archive/Tools-Database.md 8.2). A
    /// caller's transaction is suspended while it runs.
    pub read_only: bool,
    /// Called on the statement's connection just before the statement is sent, with what a cancel needs
    /// (plans/archive/Tools-Database.md 8.3).
    pub on_start: Option<&'a mut dyn FnMut(SqlStart)>,
    /// The values of the statement's `?` placeholders, bound by the driver, never pasted into the text (a SQL screen's
    /// `:name` parameters).
    pub params: &'a [Value],
    /// Close the statement's connection after it, instead of returning it to the pool (at the end of the caller's
    /// transaction, when there is one): a statement a user wrote may leave session state behind (`SET`, `SET ROLE`,
    /// `USE`, a temporary table, an advisory lock). A read-only run always does.
    pub discard_connection: bool,
}

/// The connection a [`run_sql_with`] statement runs on, as [`SqlRunOptions::on_start`] is handed it.
pub struct SqlStart {
    /// Cancels the statement from another thread.
    pub canceller: Box<dyn DbCancel>,
    /// The server's id of the session, for a cancel from another instance (`pg_cancel_backend`, `KILL QUERY`) and
    /// for the activity list: [`DbConnection::backend_id`].
    pub backend_id: Option<i64>,
}

fn first_word(sql: &str) -> String {
    sql.trim_start()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A statement whose first word reads rows: `SELECT`, `WITH`, `SHOW`, `VALUES`, `EXPLAIN`, `TABLE`, `DESCRIBE`.
#[must_use]
pub fn is_query(sql: &str) -> bool {
    matches!(
        first_word(sql).as_str(),
        "select" | "with" | "show" | "values" | "explain" | "table" | "describe" | "desc"
    )
}

/// A query a cursor can read, Postgres `DECLARE ... CURSOR FOR` taking only these. `SHOW`, `EXPLAIN` and `DESCRIBE`
/// give a few rows and are read whole, and so is a `WITH` that changes data (`WITH made AS (INSERT ... RETURNING ...)
/// SELECT ...`), which Postgres refuses in a cursor: one whose own words (not its text, quoted names or comments,
/// [`super::exec::blank_sql`]) have `INSERT`, `DELETE`, `MERGE`, or an `UPDATE` that is not a `FOR [NO KEY] UPDATE`
/// lock. Read whole, the rows past the limit are still dropped.
fn is_streamable(sql: &str, syntax: SqlSyntax) -> bool {
    match first_word(sql).as_str() {
        "select" | "values" | "table" => true,
        "with" => !changes_data(sql, syntax),
        _ => false,
    }
}

/// Whether the words of `sql` outside its text and comments name a statement that changes data.
fn changes_data(sql: &str, syntax: SqlSyntax) -> bool {
    let blank = super::exec::blank_sql(sql, syntax).to_ascii_lowercase();
    let words: Vec<&str> = blank
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().enumerate().any(|(at, word)| match *word {
        "insert" | "delete" | "merge" => true,
        "update" => !(at > 0 && matches!(words[at - 1], "for" | "key")),
        _ => false,
    })
}

/// How long the transaction a query is read in may run: the screen begins none, so Java's statement has no timeout.
const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3600);

/// Whether `sql` gives rows, as [`run_sql`] decides it: the database's description of the prepared statement (an
/// `INSERT ... RETURNING` gives rows), else its first word ([`is_query`]). For a confirmation that lists the
/// statements that may change data (plans/archive/Tools-Database.md 8.2). It is asked on a connection of its own, the
/// caller's transaction suspended, so a statement that does not prepare cannot abort the caller's transaction.
///
/// # Errors
///
/// Returns an error for an unknown group or when no connection can be had.
pub fn sql_gives_rows(facade: &EntityFacade, group: &str, sql: &str) -> Result<bool, Error> {
    let runtime = facade
        .inner
        .groups
        .get(group)
        .ok_or_else(|| Error::new(format!("no entity group named {group}")))?;
    sql_gives_rows_on(&runtime.transactions, sql)
}

/// [`sql_gives_rows`] on a transaction manager of a database no entity group uses (an external connection).
///
/// # Errors
///
/// When no connection can be had.
pub fn sql_gives_rows_on(tx: &TransactionManager, sql: &str) -> Result<bool, Error> {
    let sql = sql.trim().trim_end_matches(';');
    let described = tx.run(TransactionAttribute::IgnoreSuspend, None, || {
        tx.with_connection(|conn| conn.returns_rows(sql))
    })?;
    Ok(described.unwrap_or_else(|| is_query(sql)))
}

/// Run one statement on the group's connection, as the SQL runner does with JDBC: in the caller's transaction when
/// there is one, otherwise on its own connection. A query reads at most `limit` rows when `limit` is above 0, through
/// a cursor in the caller's transaction or one begun for it, and stops at the row past the limit. As JDBC, the
/// database tells a query from an update (an `INSERT ... RETURNING` gives rows); a driver that cannot tell leaves it
/// to the first word of the statement. A query with no rows has no column names, since the driver gives names by row.
///
/// # Errors
///
/// Returns an error for an unknown group or when the statement fails.
pub fn run_sql(facade: &EntityFacade, group: &str, sql: &str, limit: usize) -> Result<SqlResult, Error> {
    run_sql_with(
        facade,
        group,
        sql,
        SqlRunOptions {
            limit,
            ..SqlRunOptions::default()
        },
    )
}

/// [`run_sql`] with its [`SqlRunOptions`]: read only, and told when the statement starts.
///
/// A read-only run is a transaction of its own on a connection that is closed after it, not returned to the pool:
/// a statement may change its session (`SET search_path`, `set_config(…, false)`, a temporary table, a prepared
/// statement, an advisory lock), and no later borrower gets that session. Only a query runs read only, without the
/// calls that reach past the tables, and on Postgres it is the reader role's where the connection may take that role
/// ([`super::sql_read_only`], SEC-TLS-86): on MySQL and MariaDB DDL and a `CALL` that commits end the read-only
/// transaction before they run, and on Postgres a superuser's `COPY … TO PROGRAM` runs in one.
///
/// # Errors
///
/// Returns an error for an unknown group, when the statement fails (a write under `read_only` among them: the
/// database refuses it) or when it was cancelled.
pub fn run_sql_with(
    facade: &EntityFacade,
    group: &str,
    sql: &str,
    options: SqlRunOptions<'_>,
) -> Result<SqlResult, Error> {
    let runtime = facade
        .inner
        .groups
        .get(group)
        .ok_or_else(|| Error::new(format!("no entity group named {group}")))?;
    // Raw SQL in a transaction-cache frame sees the held rows only once they are written (plans/archive/TX-Cache.md D1).
    if !options.read_only {
        super::cache::flush_before_sql(facade, &runtime.transactions)?;
    }
    run_sql_on(&runtime.transactions, &runtime.dialect, sql, options)
}

/// [`run_sql_with`] on a transaction manager and dialect of a database no entity group uses (an external connection,
/// plans/archive/Tools-Database.md 4.3).
///
/// # Errors
///
/// As [`run_sql_with`].
pub fn run_sql_on(
    tx: &TransactionManager,
    dialect: &moqui_db::dialect::Dialect,
    sql: &str,
    mut options: SqlRunOptions<'_>,
) -> Result<SqlResult, Error> {
    let sql = sql.trim().trim_end_matches(';');
    // Raw SQL does not pass the write gate, so under the read fence only a plain query runs.
    super::fence::check_sql(sql)?;
    let syntax = SqlSyntax::of(dialect);
    if !options.read_only {
        return run_statement(tx, sql, syntax, &mut options);
    }
    if let Some(refusal) = super::sql_read_only::refusal(sql, syntax) {
        return Err(Error::new(refusal));
    }
    // Read only is set before any statement of the transaction, so it is one of its own.
    tx.run(TransactionAttribute::ForceNew, Some(QUERY_TIMEOUT), || {
        tx.with_connection(|conn| {
            conn.set_transaction_read_only()?;
            if syntax == SqlSyntax::Postgres {
                super::sql_read_only::reduce(conn)?;
            }
            Ok(())
        })?;
        tx.discard_connection_at_end()?;
        run_statement(tx, sql, syntax, &mut options)
    })
}

/// A canceller that cancels only while its statement runs: one kept past the statement must not cancel the next
/// statement on the pooled connection. [`Running`] disarms it, under the lock a cancel holds while it is sent.
struct StatementCancel {
    inner: Box<dyn DbCancel>,
    armed: Arc<Mutex<bool>>,
}

impl DbCancel for StatementCancel {
    fn cancel(&self) -> Result<(), Error> {
        let armed = lock(&self.armed);
        if !*armed {
            return Ok(());
        }
        self.inner.cancel()
    }
}

/// While a statement runs: dropped (before its connection is released) it disarms the [`StatementCancel`] handed out.
struct Running(Option<Arc<Mutex<bool>>>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(armed) = &self.0 {
            *lock(armed) = false;
        }
    }
}

/// Tell [`SqlRunOptions::on_start`] of the connection the statement is about to run on. Keep the answer while the
/// statement runs.
#[must_use]
fn started(conn: &dyn DbConnection, on_start: &mut Option<&mut dyn FnMut(SqlStart)>) -> Running {
    let Some(on_start) = on_start else {
        return Running(None);
    };
    let armed = Arc::new(Mutex::new(true));
    on_start(SqlStart {
        canceller: Box::new(StatementCancel {
            inner: conn.canceller(),
            armed: Arc::clone(&armed),
        }),
        backend_id: conn.backend_id(),
    });
    Running(Some(armed))
}

/// The connection a statement of [`run_statement`] runs on: closed after it when [`SqlRunOptions::discard_connection`].
fn statement_conn<T>(
    tx: &TransactionManager,
    discard: bool,
    body: impl FnOnce(&mut dyn crate::driver::DbConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    if discard {
        tx.with_connection_closed_after(body)
    } else {
        tx.with_connection(body)
    }
}

fn run_statement(
    tx: &TransactionManager,
    sql: &str,
    syntax: SqlSyntax,
    options: &mut SqlRunOptions<'_>,
) -> Result<SqlResult, Error> {
    let limit = options.limit;
    let params = options.params;
    let discard = options.discard_connection;
    let on_start = &mut options.on_start;
    // As JDBC's `execute`, the database says whether the statement gives rows; the first word when it cannot.
    let gives_rows = tx
        .with_connection(|conn| conn.returns_rows(sql))?
        .unwrap_or_else(|| is_query(sql));
    if !gives_rows {
        let count = statement_conn(tx, discard, |conn| {
            let _running = started(conn, on_start);
            conn.execute(sql, params)
        })?;
        return Ok(SqlResult {
            rows_affected: Some(count),
            ..SqlResult::default()
        });
    }
    let mut result = SqlResult::default();
    let mut add = |row: crate::driver::DbRow| {
        if limit > 0 && result.records.len() >= limit {
            result.limit_reached = true;
            return false;
        }
        if result.columns.is_empty() {
            result.columns = row.columns.iter().map(|(name, _)| name.to_string()).collect();
            result.column_origins = row.origins.as_deref().map(<[_]>::to_vec).unwrap_or_default();
        }
        result
            .records
            .push(row.columns.into_iter().map(|(_, value)| value).collect());
        true
    };
    if !is_streamable(sql, syntax) {
        let rows = statement_conn(tx, discard, |conn| {
            let _running = started(conn, on_start);
            conn.query_once(sql, params)
        })?;
        for row in rows {
            if !add(row) {
                break;
            }
        }
        return Ok(result);
    }
    tx.run(TransactionAttribute::UseOrBegin, Some(QUERY_TIMEOUT), || {
        statement_conn(tx, discard, |conn| {
            let _running = started(conn, on_start);
            // A find's cursor already open on the caller's connection keeps it; this query is read whole.
            if conn.stream_open() {
                for row in conn.query_once(sql, params)? {
                    if !add(row) {
                        break;
                    }
                }
                return Ok(());
            }
            conn.open_stream(sql, params)?;
            let read = (|| {
                while let Some(row) = conn.next_row()? {
                    if !add(row) {
                        break;
                    }
                }
                Ok(())
            })();
            let closed = conn.close_stream();
            read.and(closed)
        })
    })?;
    Ok(result)
}

/// A table or view a Postgres result column comes from, by its oid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    pub schema: String,
    pub name: String,
    /// A table (`relkind` `r` or `p`), not a view or other relation: a view's columns name the view, not the table
    /// under it, so its rows are not edited through it (plans/archive/Tools-Database.md 9.5).
    pub is_table: bool,
    /// Its columns' names by attribute number.
    pub columns: BTreeMap<i16, String>,
}

/// The relations of these Postgres table oids (from [`ColumnOrigin::Postgres`]), read in one catalog query; an oid
/// that names nothing (a table dropped since) is left out.
///
/// # Errors
///
/// Returns an error for an unknown group or when the catalog query fails.
pub fn table_names_of_oids(facade: &EntityFacade, group: &str, oids: &[u32]) -> Result<BTreeMap<u32, Relation>, Error> {
    let runtime = facade
        .inner
        .groups
        .get(group)
        .ok_or_else(|| Error::new(format!("no entity group named {group}")))?;
    let mut relations = BTreeMap::new();
    let Some(sql) = moqui_db::sql::catalog::pg_relations_of_oids(oids) else {
        return Ok(relations);
    };
    for row in super::exec::query_tx(&runtime.transactions, &sql, &[])? {
        let text = |name: &str| row.get(name).map(cell_text).unwrap_or_default();
        let Ok(oid) = text("oid").parse::<u32>() else {
            continue;
        };
        let relation = relations.entry(oid).or_insert_with(|| Relation {
            schema: text("schema_name"),
            name: text("table_name"),
            is_table: matches!(text("kind").as_str(), "r" | "p"),
            columns: BTreeMap::new(),
        });
        if let Ok(number) = text("column_number").parse::<i16>() {
            relation.columns.insert(number, text("column_name"));
        }
    }
    Ok(relations)
}

/// A result column's table column, named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSource {
    pub schema: String,
    pub table: String,
    pub column: String,
    /// The relation is a table, not a view ([`Relation::is_table`]).
    pub is_table: bool,
}

/// Name the tables and columns of `origins` (a [`SqlResult::column_origins`]): on Postgres by the oids, in one
/// catalog query; on MySQL from the names the server sent, with one query of the tables' types. A column with no
/// origin, or whose table is gone, is `None`.
///
/// # Errors
///
/// Returns an error for an unknown group or when a catalog query fails.
pub fn resolve_column_origins(
    facade: &EntityFacade,
    group: &str,
    origins: &[Option<ColumnOrigin>],
) -> Result<Vec<Option<ColumnSource>>, Error> {
    let mut oids: Vec<u32> = Vec::new();
    let mut mysql_tables: BTreeSet<(String, String)> = BTreeSet::new();
    for origin in origins.iter().flatten() {
        match origin {
            ColumnOrigin::Postgres { table_oid, .. } => oids.push(*table_oid),
            ColumnOrigin::Mysql { schema, table, .. } => {
                mysql_tables.insert((schema.to_string(), table.to_string()));
            }
        }
    }
    let relations = if oids.is_empty() {
        BTreeMap::new()
    } else {
        table_names_of_oids(facade, group, &oids)?
    };
    let mysql_kinds = mysql_table_kinds(facade, group, &mysql_tables)?;
    Ok(origins
        .iter()
        .map(|origin| match origin.as_ref()? {
            ColumnOrigin::Postgres { table_oid, column } => {
                let relation = relations.get(table_oid)?;
                Some(ColumnSource {
                    schema: relation.schema.clone(),
                    table: relation.name.clone(),
                    column: relation.columns.get(column)?.clone(),
                    is_table: relation.is_table,
                })
            }
            ColumnOrigin::Mysql { schema, table, column } => Some(ColumnSource {
                schema: schema.to_string(),
                table: table.to_string(),
                column: column.to_string(),
                is_table: mysql_kinds
                    .get(&(schema.to_string(), table.to_string()))
                    .copied()
                    .unwrap_or(false),
            }),
        })
        .collect())
}

/// Whether each MySQL table is a base table, from `information_schema.TABLES`.
fn mysql_table_kinds(
    facade: &EntityFacade,
    group: &str,
    tables: &BTreeSet<(String, String)>,
) -> Result<BTreeMap<(String, String), bool>, Error> {
    let mut kinds = BTreeMap::new();
    if tables.is_empty() {
        return Ok(kinds);
    }
    let runtime = facade
        .inner
        .groups
        .get(group)
        .ok_or_else(|| Error::new(format!("no entity group named {group}")))?;
    let (sql, params) = moqui_db::sql::catalog::mysql_table_types(tables.iter().map(|(s, t)| (s.as_str(), t.as_str())));
    for row in super::exec::query_tx(&runtime.transactions, &sql, &params)? {
        let text = |at: usize| {
            row.columns
                .get(at)
                .map(|(_, value)| cell_text(value))
                .unwrap_or_default()
        };
        kinds.insert((text(0), text(1)), text(2) == "BASE TABLE");
    }
    Ok(kinds)
}

/// A catalog cell as text: a MySQL server may send `information_schema` text as bytes.
pub(crate) fn cell_text(value: &Value) -> String {
    match value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        other => moqui_lib::object::to_plain_string(other),
    }
}

/// Java's `EntityInfo.needsAuditLog`: a field (with the entity's attribute as its default) says `true` or `update`.
fn needs_audit_log(entity: &EntityDefinition) -> bool {
    entity.fields.iter().any(|field| {
        field
            .enable_audit_log
            .as_deref()
            .is_some_and(|flag| matches!(flag, "true" | "update"))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn needs_audit_log_is_a_field_with_true_or_update() {
        use moqui_db::model::{EntityDefinition, FieldDefinition};
        let entity = |entity_flag: Option<&str>, field_flag: Option<&str>| EntityDefinition {
            enable_audit_log: entity_flag.map(str::to_string),
            fields: vec![FieldDefinition {
                name: "f".to_string(),
                enable_audit_log: field_flag.or(entity_flag).map(str::to_string),
                ..FieldDefinition::default()
            }],
            ..EntityDefinition::default()
        };
        assert!(super::needs_audit_log(&entity(None, Some("true"))));
        assert!(super::needs_audit_log(&entity(Some("update"), None)));
        assert!(!super::needs_audit_log(&entity(Some("false"), None)));
        assert!(!super::needs_audit_log(&entity(Some("yes"), None)));
        assert!(!super::needs_audit_log(&entity(Some("true"), Some("false"))));
    }

    #[test]
    fn names_group_by_the_leading_parts() {
        assert_eq!(super::name_prefix("moqui.basic.Enumeration", 2), "moqui.basic");
        assert_eq!(super::name_prefix("moqui.basic.Enumeration", 1), "moqui");
        // A miss starts the next search over, as Java does.
        assert_eq!(super::name_prefix("moqui.Thing", 3), "moqui");
        assert_eq!(super::name_prefix("moqui.Thing", 2), "moqui.Thing");
    }

    #[test]
    fn pretty_names_drop_the_base_parts_and_add_the_title() {
        assert_eq!(super::pretty_name("StatusItem", None, None), "Status Item");
        assert_eq!(
            super::pretty_name("StatusItem", Some("PrintJob"), Some("PrintJob")),
            "Status Item (Print Job)"
        );
        assert_eq!(super::pretty_name("UserGroupMember", None, Some("UserGroup")), "Member");
    }

    #[test]
    fn filters_fold_case_as_the_java_pattern_does() {
        assert!(super::name_matches("moqui.basic.Enumeration", "enum"));
        assert!(super::name_matches("moqui.basic.Enumeration", "basic\\.E"));
        assert!(!super::name_matches("moqui.basic.Enumeration", "status"));
        assert!(super::name_matches("anything", ""));
    }
}
