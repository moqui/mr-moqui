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

//! What is watched of an entity: whether its records are, how their keys are made, and the records one of its rows
//! belongs to. Worked out once per entity, with the cache's facts of it.

use std::sync::Arc;

use moqui_db::dialect::Dialect;
use moqui_db::model::{EntityDefinition, EntityModel, FilterParents, WatchUse};
use moqui_lib::error::Error;

use super::super::facade::EntityFacade;
use super::super::sensitive;
use super::super::value::FieldMap;
use super::key::KeyMaker;

/// In the name of a key field they say that who has the key may do something with it.
const SECRET_WORDS: [&str; 4] = ["token", "secret", "password", "loginkey"];

/// Each key field of an owner, and the row's field that holds it.
type OwnerFields = Vec<(Arc<str>, Arc<str>)>;

/// A record a row belongs to: its key, from the row's own fields.
#[derive(Clone)]
struct Owner {
    entity: u32,
    maker: KeyMaker,
    pairs: OwnerFields,
}

#[derive(Clone)]
pub(crate) struct Plan {
    /// The entity's number ([`super::Watches::number`]).
    pub(crate) entity: u32,
    pub(crate) maker: KeyMaker,
    /// Whether a new or deleted row is a change of the records it belongs to, and its viewers may be shown.
    pub(crate) full: bool,
    /// The key of a row may be sent to another member of the cluster, sealed: it is no secret, and generic access reads the
    /// entity.
    pub(crate) may_send_keys: bool,
    owners: Vec<Owner>,
}

impl Plan {
    /// The plan of `entity`, none when its records are not watched. A view has none: the records of its members are
    /// watched ([`super::read`]).
    pub(crate) fn of(
        facade: &EntityFacade,
        entity: &EntityDefinition,
        dialect: &Dialect,
        model: &EntityModel,
    ) -> Option<Self> {
        if entity.is_view || entity.watch_use() == WatchUse::Off {
            return None;
        }
        let watches = facade.watches();
        let key = watches.hash_key()?;
        let maker = KeyMaker::new(key, entity, dialect, model)?;
        let full = entity.watch_use() == WatchUse::Full;
        let mut owners = Vec::new();
        if full {
            for (name, pairs) in owners_of(entity, model) {
                let Some(owner) = model
                    .entity(&name)
                    .ok()
                    .filter(|owner| owner.watch_use() != WatchUse::Off)
                else {
                    continue;
                };
                if let Some(maker) = KeyMaker::new(key, owner, dialect, model) {
                    owners.push(Owner {
                        entity: watches.number(&owner.full_name),
                        maker,
                        pairs,
                    });
                }
            }
        }
        Some(Self {
            entity: watches.number(&entity.full_name),
            maker,
            full,
            may_send_keys: false,
            owners,
        })
    }

    /// Find out whether the keys of its rows may be sent; not while the entity is read for [`Self::of`].
    pub(crate) fn with_keys(self, facade: &EntityFacade, entity: &str) -> Self {
        let mut hidden = sensitive::secret_fields(facade, entity);
        hidden.extend(sensitive::encrypted_fields(facade, entity));
        let is_plain = |name: &Arc<str>| {
            let lower = name.to_ascii_lowercase();
            !hidden.iter().any(|field| **field == **name) && !SECRET_WORDS.iter().any(|word| lower.contains(word))
        };
        Self {
            may_send_keys: self.maker.names().all(is_plain) && !sensitive::is_restricted_entity_or_view(facade, entity),
            ..self
        }
    }

    /// Each record the row of `values` belongs to: its key and its entity's number.
    pub(crate) fn owner_keys<'a>(&'a self, values: &'a FieldMap) -> impl Iterator<Item = (u64, u32)> + 'a {
        self.owners.iter().filter_map(|owner| {
            let key = owner.maker.key_by(|name| {
                let (_, own) = owner.pairs.iter().find(|(field, _)| &**field == name)?;
                values.get(own)
            })?;
            Some((key, owner.entity))
        })
    }
}

/// The entities a row of `entity` belongs to, each with its key fields and the row's fields that hold them: those its
/// `filter-through` relationships name, and with none, the one whose whole key begins the entity's own (OrderHeader for
/// OrderItem, and not the Party of an OrderPartParty).
fn owners_of(entity: &EntityDefinition, model: &EntityModel) -> Vec<(String, OwnerFields)> {
    let shared = |pairs: &[(String, String)]| {
        pairs
            .iter()
            .map(|(own, related)| (Arc::from(related.as_str()), Arc::from(own.as_str())))
            .collect::<OwnerFields>()
    };
    if let FilterParents::Held(parents) = &entity.filter_parents {
        return parents
            .iter()
            .map(|parent| (parent.entity_name.clone(), shared(&parent.key_pairs)))
            .collect();
    }
    let own = entity.pk_field_names();
    let leading = entity.relationships.iter().find(|relationship| {
        let count = relationship.key_pairs.len();
        relationship.relationship_type.starts_with("one")
            && !relationship.is_auto_reverse
            && relationship.related != entity.full_name
            && count > 0
            && count < own.len()
            && relationship
                .key_pairs
                .iter()
                .all(|(field, _)| own[..count].contains(&field.as_str()))
            && model
                .entity(&relationship.related)
                .is_ok_and(|owner| owner.pk_field_names().len() == count)
    });
    leading
        .map(|relationship| (relationship.related.clone(), shared(&relationship.key_pairs)))
        .into_iter()
        .collect()
}

/// The key the record of `entity_name` with the key values in `values` is watched by; none when its records are not
/// watched, or a key value is missing.
///
/// # Errors
///
/// Returns an error when there is no such entity.
pub fn record_key(facade: &EntityFacade, entity_name: &str, values: &FieldMap) -> Result<Option<u64>, Error> {
    Ok(super::super::cache::watch_plan(facade, entity_name)?.and_then(|plan| plan.maker.key(values)))
}

/// A record whose viewers may be shown to each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownRecord {
    pub key: u64,
    /// The entity's full name.
    pub entity: Arc<str>,
    pub id: Arc<str>,
}

/// The record of `entity_name` with the key values in `values`; none for one that is not watched, or whose entity shows
/// nobody (`watch="changes"`).
#[must_use]
pub fn shown_record(facade: &EntityFacade, entity_name: &str, values: &FieldMap) -> Option<ShownRecord> {
    let plan = super::super::cache::watch_plan(facade, entity_name).ok().flatten()?;
    let key = plan.maker.key(values)?;
    plan.full.then(|| ShownRecord {
        key,
        entity: facade.watches().name(plan.entity),
        id: Arc::from(plan.maker.id_text(values).as_str()),
    })
}
