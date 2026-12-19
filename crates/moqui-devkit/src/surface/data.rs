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

//! `authz.txt` and `seed.txt`: the records of a component's XML data files that are behavior. `authz.txt` has the
//! artifact groups, their members and authorizations (`moqui.security.ArtifactGroup`, `ArtifactGroupMember`,
//! `ArtifactAuthz`) of every file but demo and test data; `seed.txt` the enumerations, status items, status flows and
//! their transitions and every `*Type` record of `seed` and `seed-initial` files. A record is read as the loader reads
//! it: by an entity's name or short alias at the top, by a relationship's short alias or name inside a record, with
//! the parent's keys given to the related record. One line a record: its entity, its primary key values joined by a
//! comma, then every other field it sets.

use std::collections::BTreeMap;

use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_lib::node::MNode;

use super::fact::Fact;

const AUTHZ: [&str; 3] = [
    "moqui.security.ArtifactGroup",
    "moqui.security.ArtifactGroupMember",
    "moqui.security.ArtifactAuthz",
];

const SEED: [&str; 4] = [
    "moqui.basic.Enumeration",
    "moqui.basic.StatusItem",
    "moqui.basic.StatusFlow",
    "moqui.basic.StatusFlowTransition",
];

/// The data types whose authorizations count: demo and test data hold none of the component's own.
fn authz_type(file_type: &str) -> bool {
    !file_type.split(',').all(|kind| matches!(kind.trim(), "demo" | "test"))
}

fn seed_type(file_type: &str) -> bool {
    file_type
        .split(',')
        .any(|kind| matches!(kind.trim(), "seed" | "seed-initial"))
}

fn is_seed_entity(full: &str) -> bool {
    SEED.contains(&full) || full.ends_with("Type")
}

/// One record: its entity's full name and its fields.
struct Record {
    entity: String,
    fields: BTreeMap<String, String>,
}

/// The records of `node` (of entity `entity`) and the ones inside it, with `inherited` keys from its parent.
fn records(
    model: &EntityModel,
    entity: &EntityDefinition,
    node: &MNode,
    inherited: &BTreeMap<String, String>,
    out: &mut Vec<Record>,
) {
    let mut fields = inherited.clone();
    for (name, value) in node.attributes() {
        if entity.fields.iter().any(|field| field.name == name) {
            fields.insert(name, value);
        }
    }
    let mut nested = Vec::new();
    for child in node.child_iter() {
        let key = child.name();
        if entity.fields.iter().any(|field| field.name == key) {
            fields.insert(key, child.text().unwrap_or_default().trim().to_string());
            continue;
        }
        let relationship = entity
            .relationships
            .iter()
            .find(|relationship| relationship.short_alias.as_deref() == Some(key.as_str()) || relationship.name == key);
        if let Some(relationship) = relationship {
            nested.push((relationship, child));
        }
    }
    for (relationship, child) in nested {
        let Ok(related) = model.entity(&relationship.related) else {
            continue;
        };
        let keys: BTreeMap<String, String> = relationship
            .key_pairs
            .iter()
            .filter_map(|(field, related_field)| Some((related_field.clone(), fields.get(field)?.clone())))
            .collect();
        records(model, related, &child, &keys, out);
    }
    out.push(Record {
        entity: entity.full_name.clone(),
        fields,
    });
}

fn fact_of(prefix: &str, model: &EntityModel, record: &Record) -> Option<Fact> {
    let entity = model.entity(&record.entity).ok()?;
    let pk: Vec<&str> = entity
        .fields
        .iter()
        .filter(|field| field.is_pk)
        .map(|field| record.fields.get(&field.name).map_or("", String::as_str))
        .collect();
    let mut fact = Fact::new([prefix, &record.entity, &pk.join(",")]);
    for (name, value) in &record.fields {
        let is_pk = entity.fields.iter().any(|field| field.is_pk && &field.name == name);
        if !is_pk && name != "lastUpdatedStamp" {
            fact = fact.with(name, value);
        }
    }
    Some(fact)
}

/// The data roots of a file: the file's root, or the `seed-data` blocks of an entity file. Each with its data type.
fn blocks(root: &MNode) -> Vec<(String, MNode)> {
    match root.name().as_str() {
        "entity-facade-xml" => vec![(root.attribute("type").unwrap_or_default(), root.clone())],
        "entities" => root
            .child_iter()
            .flat_map(|entity| {
                entity
                    .child_iter()
                    .filter(|child| child.name() == "seed-data")
                    .collect::<Vec<_>>()
            })
            .map(|block| ("seed".to_string(), block))
            .collect(),
        _ => Vec::new(),
    }
}

/// The `authz.txt` and `seed.txt` facts of one XML file, whose root is `root`.
#[must_use]
pub fn facts(model: &EntityModel, root: &MNode) -> (Vec<Fact>, Vec<Fact>) {
    let (mut authz, mut seed) = (Vec::new(), Vec::new());
    for (file_type, block) in blocks(root) {
        let mut found = Vec::new();
        for child in block.child_iter() {
            if let Ok(entity) = model.entity(&child.name()) {
                records(model, entity, &child, &BTreeMap::new(), &mut found);
            }
        }
        for record in &found {
            if AUTHZ.contains(&record.entity.as_str()) && authz_type(&file_type) {
                authz.extend(fact_of("authz", model, record));
            } else if is_seed_entity(&record.entity) && seed_type(&file_type) {
                seed.extend(fact_of("seed", model, record));
            }
        }
    }
    (authz, seed)
}
