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

//! A record held as its parent is held: the entity filters of the record a marked relationship names
//! (`relationship@filter-through`, [`FilterParents`]), as conditions of the rows that name it.
//!
//! Each filter set is asked by itself. A filter of the set on the entity counts in place of its marks, but for one marked
//! `someRecordsOnly`, which counts beside them; one with no map leaves the entity without a rule. A set that has a rule
//! for neither the entity nor a parent does not hold it.

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_db::model::{
    EntityDefinition, EntityModel, FilterEmpty, FilterParent, FilterParents, FilterThrough, MemberEntity,
};
use moqui_db::sql::{Condition, Exists, FieldRef};

use super::maps::Maps;
use super::{
    false_constraint, filtered_through, join_conditions, member_aliases, single, Filter, FilterSet, MapOf, Purpose,
    Relation, DOCUMENT_PREFIX,
};
use crate::context::Error;
use crate::entity::EntityFacade;

/// What filter sets ask of the records of an entity.
struct Rule {
    /// None when a set has a rule that asks nothing of this user's finds.
    conditions: Vec<Condition>,
    /// Whether a set holds the records, and not some kinds of them only (`someRecordsOnly`).
    holds: bool,
}

/// The rules of the filter sets that apply to a find or a write.
pub(super) struct Rules<'a> {
    pub(super) facade: &'a EntityFacade,
    pub(super) model: Arc<EntityModel>,
    pub(super) purpose: Purpose,
    pub(super) maps: &'a mut Maps,
}

impl FilterSet {
    fn of<'s>(&'s self, entity_name: &str) -> impl Iterator<Item = &'s Filter> {
        let at = self.by_entity.get(entity_name).into_iter().flatten();
        at.map(|&at| self.filters[at].as_ref())
    }

    /// Whether the set says itself how the entity's records are held, so its marks do not count.
    fn rules(&self, entity_name: &str) -> bool {
        self.of(entity_name).any(|filter| !filter.some_records_only)
    }

    /// Whether the set names the entity, or one a mark leads to.
    pub(super) fn reaches(&self, model: &EntityModel, entity_name: &str) -> bool {
        if self.by_entity.contains_key(entity_name) {
            return true;
        }
        match model.entity(entity_name).map(|entity| &entity.filter_parents) {
            Ok(FilterParents::Held(parents)) => parents.iter().any(|parent| self.reaches(model, &parent.entity_name)),
            Ok(FilterParents::Invalid) => !self.filters.is_empty(),
            Ok(FilterParents::None) | Err(_) => false,
        }
    }

    /// Whether the set holds every record of the entity, by a filter on it or through its marks.
    pub(super) fn holds(&self, model: &EntityModel, entity_name: &str) -> bool {
        if self.rules(entity_name) {
            return self
                .of(entity_name)
                .any(|filter| !filter.some_records_only && !filter.filter_map.is_empty());
        }
        match model.entity(entity_name).map(|entity| &entity.filter_parents) {
            Ok(FilterParents::Held(parents)) => parents.iter().any(|parent| self.holds(model, &parent.entity_name)),
            Ok(FilterParents::Invalid) => !self.filters.is_empty(),
            Ok(FilterParents::None) | Err(_) => false,
        }
    }
}

impl Rules<'_> {
    /// What `sets` ask of the rows of `entity` through its marks, with the names of the entities they lead to; `None` when
    /// nothing.
    pub(super) fn of_rows(
        &mut self,
        sets: &[&FilterSet],
        entity: &EntityDefinition,
    ) -> Result<Option<(String, Condition)>, Error> {
        if entity.filter_parents == FilterParents::None {
            return Ok(None);
        }
        let sets = unruled(sets, entity);
        let rule = self.through(&sets, entity, &[])?;
        Ok(named(entity, rule))
    }

    /// What `sets` ask of the rows of each member of a view through the marks of its entity. `filtered` has the entities
    /// a filter of the find holds.
    pub(super) fn of_members(
        &mut self,
        sets: &[&FilterSet],
        view: &EntityDefinition,
        filtered: &BTreeSet<&str>,
    ) -> Result<Vec<(String, Condition)>, Error> {
        let model = Arc::clone(&self.model);
        let mut held = Vec::new();
        for member in &view.member_entities {
            let Ok(entity) = model.entity(&member.entity_name) else {
                continue;
            };
            if entity.is_view || entity.filter_parents == FilterParents::None {
                continue;
            }
            if filtered_through(view, member, filtered) {
                continue;
            }
            let sets = unruled(sets, entity);
            let mut carried: Vec<&FilterParent> = Vec::new();
            if let FilterParents::Held(parents) = &entity.filter_parents {
                for parent in parents {
                    if let Some(carrier) = carrier(&model, view, member, parent) {
                        carried.push(parent);
                        held.extend(self.left_out(&sets, view, carrier, filtered)?);
                    }
                }
            }
            let rule = self.through(&sets, entity, &carried)?;
            held.extend(
                named(entity, rule).map(|(name, condition)| (name, of_member(&model, view, member, condition))),
            );
        }
        Ok(held)
    }

    /// What `sets` ask of the records of `entity`, on its own fields; `None` when none has a rule for them.
    fn of_records(&mut self, sets: &[&FilterSet], entity: &EntityDefinition) -> Result<Option<Rule>, Error> {
        let mut rule: Option<Rule> = None;
        for set in sets {
            for filter in set.of(&entity.full_name).filter(|filter| !filter.filter_map.is_empty()) {
                let condition = self.of_filter(filter, entity, Relation::Direct)?;
                let rule = rule.get_or_insert(Rule {
                    conditions: Vec::new(),
                    holds: false,
                });
                rule.conditions.extend(condition);
                rule.holds |= !filter.some_records_only;
            }
        }
        let through = self.through(&unruled(sets, entity), entity, &[])?;
        Ok(match (rule, through) {
            (Some(mut rule), Some(through)) => {
                rule.conditions.extend(through.conditions);
                rule.holds |= through.holds;
                Some(rule)
            }
            (rule, through) => rule.or(through),
        })
    }

    fn of_filter(
        &mut self,
        filter: &Filter,
        entity: &EntityDefinition,
        relation: Relation<'_>,
    ) -> Result<Option<Condition>, Error> {
        let map = self.maps.of(self.facade, filter)?;
        Ok(MapOf::new(&self.model, filter, map, self.purpose)?.condition(entity, relation, false)?)
    }

    /// What `sets`, none of which has a rule for `entity` itself, ask of its rows through its marks. A parent in `carried`
    /// is held where the find reads it.
    fn through(
        &mut self,
        sets: &[&FilterSet],
        entity: &EntityDefinition,
        carried: &[&FilterParent],
    ) -> Result<Option<Rule>, Error> {
        if sets.is_empty() {
            return Ok(None);
        }
        let parents = match &entity.filter_parents {
            FilterParents::None => return Ok(None),
            FilterParents::Invalid => {
                return Ok(Some(Rule {
                    conditions: vec![false_constraint()],
                    holds: true,
                }))
            }
            FilterParents::Held(parents) => parents,
        };
        let model = Arc::clone(&self.model);
        let mut rule = Rule {
            conditions: Vec::new(),
            holds: false,
        };
        let mut ruled = false;
        for parent in parents.iter().filter(|parent| parent.through != FilterThrough::Any) {
            if carried.contains(&parent) {
                continue;
            }
            let Some(of_parent) = self.of_records(sets, model.entity(&parent.entity_name)?)? else {
                continue;
            };
            ruled = true;
            rule.holds |= of_parent.holds;
            if !of_parent.conditions.is_empty() {
                rule.conditions.push(self.names_one(parent, of_parent));
            }
        }
        let any: Vec<&FilterParent> = parents
            .iter()
            .filter(|parent| parent.through == FilterThrough::Any)
            .collect();
        for set in sets.iter().filter(|_| !any.is_empty()) {
            let is_held = |parent: &&&FilterParent| set.holds(&model, &parent.entity_name);
            if any.iter().filter(is_held).any(|parent| carried.contains(parent)) {
                continue;
            }
            // a parent the set does not hold admits nobody, unless the set holds none of them
            let mut admits = Vec::new();
            let mut asks = false;
            for parent in any.iter().filter(is_held) {
                let Some(of_parent) = self.of_records(&[*set], model.entity(&parent.entity_name)?)? else {
                    continue;
                };
                asks |= !of_parent.conditions.is_empty();
                admits.push(if of_parent.conditions.is_empty() {
                    let keys = parent.key_pairs.iter();
                    Condition::and(keys.map(|(field, _)| Condition::is_not_null(field.as_str())).collect())
                } else {
                    self.record(parent, of_parent)
                });
            }
            if admits.is_empty() {
                continue;
            }
            ruled = true;
            rule.holds = true;
            if !asks && admits.len() == any.len() {
                continue;
            }
            if self.purpose == Purpose::Find && any.iter().all(|parent| parent.empty == FilterEmpty::Shared) {
                admits.push(names_none(any.iter().copied()));
            }
            rule.conditions.extend(join_conditions(admits, true));
        }
        Ok(ruled.then_some(rule))
    }

    /// The row names a record of `parent` that is held as `rule` says, or none where that is enough.
    fn names_one(&self, parent: &FilterParent, rule: Rule) -> Condition {
        let holds = rule.holds;
        let record = self.record(parent, rule);
        if !holds {
            // what holds back some kinds of the records holds back no row that names none
            let mut parts: Vec<Condition> = parent
                .key_pairs
                .iter()
                .map(|(field, _)| Condition::is_null(field.as_str()))
                .collect();
            parts.push(record);
            return Condition::or(parts);
        }
        if parent.empty == FilterEmpty::Shared && self.purpose == Purpose::Find {
            return Condition::or(vec![names_none(std::iter::once(parent)), record]);
        }
        record
    }

    fn record(&self, parent: &FilterParent, rule: Rule) -> Condition {
        let keys = parent
            .key_pairs
            .iter()
            .map(|(field, related)| (FieldRef::new(field.as_str()), related.clone()))
            .collect();
        Exists::new(
            Arc::clone(&self.model),
            parent.entity_name.as_str(),
            keys,
            single(rule.conditions),
        )
        .into()
    }

    /// The filters of `sets` on the entity of `carrier` that the view's aliases do not apply to it in full, by its own
    /// columns. The rows joined to a member are held as it is only when it is held itself.
    fn left_out(
        &mut self,
        sets: &[&FilterSet],
        view: &EntityDefinition,
        carrier: &MemberEntity,
        filtered: &BTreeSet<&str>,
    ) -> Result<Vec<(String, Condition)>, Error> {
        let mut held = Vec::new();
        if view.full_name.starts_with(DOCUMENT_PREFIX) || filtered_through(view, carrier, filtered) {
            return Ok(held);
        }
        let model = Arc::clone(&self.model);
        let entity = model.entity(&carrier.entity_name)?;
        for set in sets {
            for filter in set.of(&entity.full_name).filter(|filter| !filter.filter_map.is_empty()) {
                let fields = MapOf::new(&model, filter, self.maps.of(self.facade, filter)?, self.purpose)?.fields();
                let alias = Some(carrier.entity_alias.as_str());
                if fields
                    .iter()
                    .all(|field| !member_aliases(view, &entity.full_name, field, alias).is_empty())
                {
                    continue;
                }
                if let Some(condition) = self.of_filter(filter, entity, Relation::Direct)? {
                    held.push((
                        filter.id.clone(),
                        Condition::of_member(&carrier.entity_alias, condition),
                    ));
                }
            }
        }
        Ok(held)
    }
}

/// Those of `sets` with no rule of their own for the entity.
fn unruled<'s>(sets: &[&'s FilterSet], entity: &EntityDefinition) -> Vec<&'s FilterSet> {
    let mut sets = sets.to_vec();
    sets.retain(|set| !set.rules(&entity.full_name));
    sets
}

/// The rule's condition, with a name for the log in the place of the filter's id.
fn named(entity: &EntityDefinition, rule: Option<Rule>) -> Option<(String, Condition)> {
    let conditions = rule
        .map(|rule| rule.conditions)
        .filter(|conditions| !conditions.is_empty())?;
    let parents: Vec<&str> = match &entity.filter_parents {
        FilterParents::Held(parents) => parents.iter().map(|parent| parent.entity_name.as_str()).collect(),
        FilterParents::None | FilterParents::Invalid => Vec::new(),
    };
    Some((format!("through {}", parents.join(" ")), single(conditions)))
}

/// Every field that names a record of `parents` is empty.
fn names_none<'p>(parents: impl Iterator<Item = &'p FilterParent>) -> Condition {
    let fields: BTreeSet<&str> = parents
        .flat_map(|parent| parent.key_pairs.iter().map(|(field, _)| field.as_str()))
        .collect();
    Condition::and(fields.into_iter().map(Condition::is_null).collect())
}

/// `condition`, on the fields of the member's entity, in a find of the view. In a data document's view a record with none
/// of an optional member's stays, and one whose member is outside the condition does not, as with a filter on the member
/// itself (`document_conditions`).
fn of_member(model: &EntityModel, view: &EntityDefinition, member: &MemberEntity, condition: Condition) -> Condition {
    let alias = member.entity_alias.as_str();
    if !view.full_name.starts_with(DOCUMENT_PREFIX) {
        return Condition::of_member(alias, condition);
    }
    let held = condition.map_fields(&mut |field: FieldRef| FieldRef::aliased(alias, field.name));
    super::or_no_member(model, member, held)
}

/// The member of the view that has the record `parent` names for each row of `member`: the one `member` is joined from by
/// the mark's fields, or one joined from it by them, where the view has no row without either.
fn carrier<'v>(
    model: &EntityModel,
    view: &'v EntityDefinition,
    member: &MemberEntity,
    parent: &FilterParent,
) -> Option<&'v MemberEntity> {
    let joined_by = |of: &MemberEntity, own_field_first: bool| {
        parent.key_pairs.iter().all(|(field, related)| {
            model.join_pairs(of).iter().any(|(from, to)| {
                if own_field_first {
                    from == field && to == related
                } else {
                    from == related && to == field
                }
            })
        })
    };
    let is_parent = |other: &&MemberEntity| {
        other.entity_name == parent.entity_name
            && other.entity_alias != member.entity_alias
            && !other.sub_select.is_on()
    };
    if let Some(from) = member.join_from_alias.as_deref().and_then(|alias| view.member(alias)) {
        if is_parent(&from) && joined_by(member, false) {
            return Some(from);
        }
    }
    let joined_from_it = |other: &&MemberEntity| {
        !view.may_be_missing(other)
            && other.join_from_alias.as_deref() == Some(member.entity_alias.as_str())
            && joined_by(other, true)
    };
    view.member_entities.iter().filter(is_parent).find(joined_from_it)
}

#[cfg(test)]
#[path = "through_tests.rs"]
mod tests;
