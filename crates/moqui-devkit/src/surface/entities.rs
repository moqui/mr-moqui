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

//! `entities.txt`: one line for each entity, field, relationship, index, view member, alias and entity ECA rule a
//! component defines. A field its `extend-entity` adds to another component's entity says `extends=Y`.

use std::collections::BTreeSet;

use moqui_db::model::EntityModel;

use super::fact::Fact;
use super::owned::Owned;

/// The facts of the component's entities.
#[must_use]
pub fn facts(model: &EntityModel, owned: &Owned, notes: &mut Vec<String>) -> Vec<Fact> {
    let mut out = Vec::new();
    let entities: BTreeSet<&str> = owned.names("entity").collect();
    for full in &entities {
        let Ok(entity) = model.entity(full) else {
            notes.push(format!("entity {full} is in the index but not loaded"));
            continue;
        };
        out.push(
            Fact::new(["entity", full])
                .flag("view", entity.is_view)
                .with("use", &entity.entity_use)
                .flag("deprecated", entity.deprecated),
        );
        for alias in entity.aliases.iter().filter(|alias| !alias.from_alias_all) {
            out.push(
                Fact::new(["entity", full, "alias", &alias.name])
                    .with("member", alias.entity_alias.as_deref().unwrap_or_default())
                    .with("field", alias.field.as_deref().unwrap_or_default())
                    .with("function", alias.function.as_deref().unwrap_or_default()),
            );
        }
        for all in &entity.alias_alls {
            out.push(
                Fact::new(["entity", full, "alias-all", &all.entity_alias])
                    .with("prefix", all.prefix.as_deref().unwrap_or_default()),
            );
        }
    }
    for name in owned.names("field") {
        let Some((full, field_name)) = name.rsplit_once('.') else {
            continue;
        };
        let Ok(entity) = model.entity(full) else {
            notes.push(format!("field {name} is in the index but its entity is not loaded"));
            continue;
        };
        let Some(field) = entity.fields.iter().find(|field| field.name == field_name) else {
            continue;
        };
        out.push(
            Fact::new(["entity", full, "field", field_name])
                .with("type", &field.field_type)
                .flag("pk", field.is_pk)
                .flag("not-null", field.not_null)
                .with("default", field.default_value.as_deref().unwrap_or_default())
                .flag("encrypt", field.encrypt)
                .flag("extends", !entities.contains(full)),
        );
    }
    for name in owned.names("relationship") {
        let Some((full, key)) = name.split_once('@') else {
            continue;
        };
        let Ok(entity) = model.entity(full) else { continue };
        let Some(relationship) = entity
            .relationships
            .iter()
            .find(|relationship| !relationship.is_auto_reverse && relationship.name == key)
        else {
            continue;
        };
        let keys: Vec<String> = relationship
            .key_pairs
            .iter()
            .map(|(field, related)| {
                if field == related {
                    field.clone()
                } else {
                    format!("{field}:{related}")
                }
            })
            .collect();
        out.push(
            Fact::new(["entity", full, "relationship", key])
                .with("type", &relationship.relationship_type)
                .with("keys", keys.join(","))
                .with("short-alias", relationship.short_alias.as_deref().unwrap_or_default()),
        );
    }
    for name in owned.names("index") {
        let Some((full, index_name)) = name.split_once('@') else {
            continue;
        };
        let Ok(entity) = model.entity(full) else { continue };
        let Some(index) = entity.indexes.iter().find(|index| index.name == index_name) else {
            continue;
        };
        out.push(
            Fact::new(["entity", full, "index", index_name])
                .flag("unique", index.unique)
                .with("fields", index.fields.join(",")),
        );
    }
    for name in owned.names("view-member") {
        let Some((full, alias)) = name.split_once('@') else {
            continue;
        };
        let Ok(entity) = model.entity(full) else { continue };
        let Some(member) = entity
            .member_entities
            .iter()
            .find(|member| member.entity_alias == alias)
        else {
            continue;
        };
        let keys: Vec<String> = member
            .key_map
            .iter()
            .map(|key| match &key.related {
                Some(related) if related != &key.field_name => format!("{}:{related}", key.field_name),
                _ => key.field_name.clone(),
            })
            .collect();
        out.push(
            Fact::new(["entity", full, "member", alias])
                .with("entity", &member.entity_name)
                .with("join-from", member.join_from_alias.as_deref().unwrap_or_default())
                .flag("optional", member.join_optional)
                .with("keys", keys.join(",")),
        );
    }
    for (key, on) in owned.ecas.get("eeca").into_iter().flatten() {
        out.push(Fact::new(["eeca", key]).with("on", on));
    }
    out
}
