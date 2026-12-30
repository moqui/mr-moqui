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
//! A list a page shows, and the entities whose rows can put another row into it or take one out: its own, or for a view
//! those of the members that make its rows or that its condition names. For each there is a [`Facet`]: the list's condition
//! made ready for the rows of that entity ([`super::answer`]), where what only another member's row says is *perhaps*.
//!
//! The user's entity filter is judged apart from the list's own condition. Where the own one says perhaps the tab is told, as
//! it looks for itself. Where the filter does it is not: a user is never told of a row they may not see
//! ([`Stand::Ask`]).

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use moqui_db::dialect::Dialect;
use moqui_db::model::{AliasExpr, EntityDefinition, EntityModel, MemberEntity};
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::super::find::FindValues;
use super::answer::{with_now, Answer, Cells, Moment, Node, Outcomes, Place, Places, Term, NOW_SPAN};
use super::column::Column;
use super::key::HashKey;

/// How deep the members of views that are views themselves are looked into.
const DEPTH: usize = 3;

/// The condition of a list, held once however many pages show it.
pub(super) struct List {
    pub(super) key: u64,
    /// The find's entity or view.
    pub(super) name: Arc<str>,
    /// The list's own condition, with a mark for each now in it; the view's own is not in it.
    pub(super) own: Option<Condition>,
    /// The user's entity filter.
    pub(super) filter: Option<Condition>,
    /// When the first that holds it was made, and a little before.
    pub(super) since: Timestamp,
    /// Tells the lists there were at a write from those that came later.
    pub(super) serial: u64,
}

/// The find of a list, as it is made.
pub(super) struct ListFind<'a> {
    pub(super) name: &'a str,
    /// The find's own condition, and its user's entity filter.
    pub(super) own: Option<Condition>,
    pub(super) filter: Option<Condition>,
    /// The fields it is in the order of.
    pub(super) order: Vec<&'a str>,
    pub(super) now: Timestamp,
}

/// The fields of an entity that a list goes by.
#[derive(Default, Debug)]
struct Uses {
    /// Which ones is not known.
    any: bool,
    names: Vec<Arc<str>>,
}

impl Uses {
    fn add(&mut self, name: &str) {
        if !self.names.iter().any(|held| &**held == name) {
            self.names.push(Arc::from(name));
        }
    }

    fn is_empty(&self) -> bool {
        !self.any && self.names.is_empty()
    }
}

/// One entity whose rows a list is of, and what the list says of such a row.
pub(super) struct Facet {
    pub(super) list: Arc<List>,
    own: Option<Node>,
    filter: Option<Node>,
    uses: Uses,
    /// The equalities it can be found by, and the one it is.
    pub(super) terms: Vec<Term>,
    found_by: OnceLock<usize>,
    /// The key fields of the entity and the names the find knows them by; none when it does not.
    pub(super) keys: Option<Vec<(String, String)>>,
}

/// What a state of a row is to a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stand {
    /// Not in it, or hidden from its user.
    Out,
    /// In it or perhaps, and its user may see the row.
    In,
    /// In it or perhaps, if its user may see the row, which the values do not say.
    Ask,
}

impl Facet {
    pub(super) fn stand(&self, row: &dyn Cells, moment: &Moment) -> Stand {
        let judge = |node: &Option<Node>| {
            node.as_ref()
                .map_or(Answer::Yes, |node| node.judge(row, moment).answer())
        };
        if judge(&self.own) == Answer::No {
            return Stand::Out;
        }
        match judge(&self.filter) {
            Answer::Yes => Stand::In,
            Answer::No => Stand::Out,
            Answer::Perhaps => Stand::Ask,
        }
    }

    /// Whether an update of `fields` (none: which ones is not known) may move a row in or out of the list, or in it.
    pub(super) fn goes_by(&self, fields: Option<&[String]>) -> bool {
        self.uses.any
            || fields.is_none_or(|fields| {
                fields
                    .iter()
                    .any(|name| self.uses.names.iter().any(|held| **held == **name))
            })
    }

    /// It stands in the table under the hashes of the term `at`.
    pub(super) fn find_by(&self, at: usize) {
        // set once, as it is put there
        let _ = self.found_by.set(at);
    }

    pub(super) fn found_term(&self) -> Option<&Term> {
        self.terms.get(*self.found_by.get()?)
    }

    pub(super) fn found_by(&self) -> &[u64] {
        self.found_term().map_or(&[], |term| &term.hashes)
    }

    /// The names of the fields it goes by.
    pub(super) fn fields(&self) -> &[Arc<str>] {
        &self.uses.names
    }

    pub(super) fn goes_by_any(&self) -> bool {
        self.uses.any
    }
}

/// `condition` with its values in the types of the fields, and a mark for now ([`with_now`]), so that one list is known
/// again.
pub(super) fn typed(
    facade: &EntityFacade,
    name: &str,
    condition: Option<Condition>,
    now: Timestamp,
) -> Option<Condition> {
    let condition = condition?;
    let typed = cache::typed_condition(facade, name, Some(&condition)).unwrap_or(condition);
    Some(with_now(&typed, now))
}

/// The part of `own` that a list past the limit of those of an entity is judged by: one equality.
pub(super) fn narrowest(own: Option<&Condition>) -> Option<Condition> {
    fn equalities<'a>(condition: &'a Condition, out: &mut Vec<(usize, &'a Condition)>) {
        match condition {
            Condition::And(parts) => parts.iter().for_each(|part| equalities(part, out)),
            Condition::Equals(_, value) if !value.is_null() => out.push((1, condition)),
            Condition::In(_, values) => out.push((values.len(), condition)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    equalities(own?, &mut found);
    found
        .into_iter()
        .min_by_key(|(values, _)| *values)
        .map(|(_, condition)| condition.clone())
}

/// A member of a view, or of a view within it, whose rows are in a table.
struct Leaf<'a> {
    /// From the view of the find down: each view, and its member that has the rows.
    path: Vec<(&'a EntityDefinition, &'a MemberEntity)>,
    entity: &'a EntityDefinition,
}

fn leaves<'a>(
    model: &'a EntityModel,
    view: &'a EntityDefinition,
    path: &mut Vec<(&'a EntityDefinition, &'a MemberEntity)>,
    out: &mut Vec<Leaf<'a>>,
) {
    for member in &view.member_entities {
        let Ok(entity) = model.entity(&member.entity_name) else {
            continue;
        };
        path.push((view, member));
        if !entity.is_view {
            out.push(Leaf {
                path: path.clone(),
                entity,
            });
        } else if path.len() < DEPTH && !aggregates(entity) {
            leaves(model, entity, path, out);
        }
        path.pop();
    }
}

/// Whether the rows of `entity` are groups of others, which a list is not watched for.
fn aggregates(entity: &EntityDefinition) -> bool {
    entity.is_view
        && (entity.aliases.iter().any(moqui_db::model::FieldAlias::aggregates)
            || entity
                .entity_condition
                .as_ref()
                .is_some_and(|own| own.distinct || own.having.is_some()))
}

/// The fields of the find as they are in the rows of one entity.
struct Fields<'a> {
    key: HashKey,
    dialect: &'a Dialect,
    model: &'a EntityModel,
    leaf: &'a Leaf<'a>,
    /// For each view of the path, the fields of its other members that are equal to one of the member on it.
    equal: Vec<Vec<((String, String), String)>>,
    uses: RefCell<Uses>,
}

/// The names of one level of the path.
struct Level<'a> {
    fields: &'a Fields<'a>,
    /// The view of the path that the names are of; past the last, the entity itself.
    at: usize,
}

impl<'a> Fields<'a> {
    fn of(key: HashKey, dialect: &'a Dialect, model: &'a EntityModel, leaf: &'a Leaf<'a>) -> Self {
        let equal = leaf.path.iter().map(|(view, member)| equal_fields(model, view, member));
        Self {
            key,
            dialect,
            model,
            leaf,
            equal: equal.collect(),
            uses: RefCell::default(),
        }
    }

    /// The field of the entity that `name` of the view `at` of the path is, or of the entity past the last.
    fn resolve(&self, at: usize, field: &FieldRef) -> Option<(Arc<str>, Column)> {
        let whole = |name: &str| {
            // of a key of a document, the document
            name.split_once('.').map(|(document, _)| document.to_string())
        };
        let Some((view, member)) = self.leaf.path.get(at) else {
            if field.expr.is_some() {
                self.uses.borrow_mut().any = true;
                return None;
            }
            if self.leaf.entity.field(&field.name).is_none() {
                match whole(&field.name).filter(|name| self.leaf.entity.field(name).is_some()) {
                    Some(name) => self.uses.borrow_mut().add(&name),
                    None => self.uses.borrow_mut().any = true,
                }
                return None;
            }
            self.uses.borrow_mut().add(&field.name);
            let column = Column::of(self.key, self.leaf.entity, &field.name, self.dialect, self.model)?;
            return Some((Arc::from(field.name.as_str()), column));
        };
        let (of, name) = match &field.entity_alias {
            Some(of) => (of.clone(), field.name.clone()),
            None => {
                let Some(alias) = view.alias(&field.name) else {
                    match whole(&field.name).filter(|name| view.alias(name).is_some()) {
                        Some(name) => drop(self.resolve(at, &FieldRef::new(name))),
                        None => self.uses.borrow_mut().any = true,
                    }
                    return None;
                };
                match (&alias.expr, &alias.function, &alias.entity_alias) {
                    (AliasExpr::Column, None, Some(of)) => (of.clone(), alias.field_name().to_string()),
                    _ => {
                        if alias.entity_aliases_used().contains(&member.entity_alias.as_str()) {
                            self.uses.borrow_mut().any = true;
                        }
                        return None;
                    }
                }
            }
        };
        if of == member.entity_alias {
            return self.resolve(at + 1, &FieldRef::new(name));
        }
        let wanted = (of, name);
        let (_, own) = self.equal[at].iter().find(|(other, _)| *other == wanted)?;
        self.resolve(at + 1, &FieldRef::new(own.as_str()))
    }
}

impl Places for Level<'_> {
    fn place(&self, field: &FieldRef) -> Place {
        match self.fields.resolve(self.at, field) {
            Some((name, column)) => Place::Field(name, column),
            None => Place::Elsewhere,
        }
    }

    fn of_member(&self, entity_alias: &str, condition: &Condition) -> Node {
        let Some((view, member)) = self.fields.leaf.path.get(self.at) else {
            return Node::Is(Outcomes::ANY);
        };
        if member.entity_alias == entity_alias {
            let inner = Level {
                fields: self.fields,
                at: self.at + 1,
            };
            return Node::of(condition, &inner);
        }
        let Some(other) = view.member(entity_alias) else {
            return Node::Is(Outcomes::ANY);
        };
        // a row of an optional member that is hidden leaves the rows of the others, but for those joined through it
        let mut above = member.join_from_alias.as_deref();
        for _ in 0..view.member_entities.len() {
            if above == Some(entity_alias) {
                return Node::Is(Outcomes::EITHER);
            }
            above = above
                .and_then(|alias| view.member(alias))
                .and_then(|member| member.join_from_alias.as_deref());
        }
        Node::Is(if view.may_be_missing(other) {
            Outcomes::TRUE
        } else {
            Outcomes::EITHER
        })
    }
}

/// The fields of the other members of `view` that hold what a field of `member` does wherever that has a row, each with that
/// field: by the join it is joined on itself, and by that of a member joined from it that is always there.
fn equal_fields(
    model: &EntityModel,
    view: &EntityDefinition,
    member: &MemberEntity,
) -> Vec<((String, String), String)> {
    let joins: Vec<(&MemberEntity, Vec<(String, String)>)> = view
        .member_entities
        .iter()
        .map(|member| (member, model.join_pairs(member)))
        .collect();
    let mut out: Vec<((String, String), String)> = Vec::new();
    let mut own: Vec<&String> = Vec::new();
    for (joined, pairs) in &joins {
        if joined.entity_alias == member.entity_alias {
            own.extend(pairs.iter().map(|(_, field)| field));
        } else if joined.join_from_alias.as_deref() == Some(member.entity_alias.as_str()) {
            own.extend(pairs.iter().map(|(field, _)| field));
        }
    }
    for field in own {
        let mut queue = vec![(member.entity_alias.clone(), field.clone())];
        while let Some((alias, name)) = queue.pop() {
            for (joined, pairs) in &joins {
                for (from_field, member_field) in pairs {
                    let next = if joined.entity_alias == alias && *member_field == name {
                        joined.join_from_alias.clone().map(|from| (from, from_field.clone()))
                    } else if joined.join_from_alias.as_deref() == Some(alias.as_str())
                        && *from_field == name
                        && !joined.join_optional
                    {
                        Some((joined.entity_alias.clone(), member_field.clone()))
                    } else {
                        None
                    };
                    let Some(next) = next.filter(|(of, _)| *of != member.entity_alias) else {
                        continue;
                    };
                    if !out.iter().any(|(other, _)| *other == next) {
                        out.push((next.clone(), field.clone()));
                        queue.push(next);
                    }
                }
            }
        }
    }
    out
}

/// Whether one row the member is joined from may have several of it, by the fields it is joined on; the first member of a view
/// makes the rows.
fn makes_rows(model: &EntityModel, view: &EntityDefinition, member: &MemberEntity) -> bool {
    if view
        .member_entities
        .first()
        .is_some_and(|first| first.entity_alias == member.entity_alias)
    {
        return true;
    }
    let pairs = model.join_pairs(member);
    let Ok(entity) = model.entity(&member.entity_name) else {
        return true;
    };
    let key: Vec<&str> = if entity.is_view {
        let of_first = entity.aliases.iter().filter(|alias| alias.is_pk);
        of_first.map(|alias| alias.name.as_str()).collect()
    } else {
        entity.pk_field_names()
    };
    key.is_empty() || !key.iter().all(|key| pairs.iter().any(|(_, field)| field == key))
}

/// A facet of a list still to be given it, with the full name of the entity.
pub(super) struct Made {
    pub(super) entity: String,
    own: Option<Node>,
    filter: Option<Node>,
    uses: Uses,
    keys: Option<Vec<(String, String)>>,
}

impl Made {
    pub(super) fn of_list(self, list: &Arc<List>) -> Facet {
        let mut terms = Vec::new();
        for node in [&self.own, &self.filter].into_iter().flatten() {
            node.terms(&mut terms);
        }
        terms.shrink_to_fit();
        Facet {
            list: Arc::clone(list),
            own: self.own,
            filter: self.filter,
            uses: self.uses,
            terms,
            found_by: OnceLock::new(),
            keys: self.keys,
        }
    }
}

/// Each entity whose rows can change the list of `find`. None for a list that is not watched: of groups. `own` is the
/// condition it is judged by; the fields of the find's whole one count for an update.
///
/// # Errors
///
/// The entity is not there, or the condition of its view cannot be made.
pub(super) fn made(
    facade: &EntityFacade,
    key: HashKey,
    find: &ListFind<'_>,
    own: Option<&Condition>,
) -> Result<Vec<Made>, Error> {
    facade.with_entity(find.name, |entity, dialect, model| {
        if aggregates(entity) {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        if entity.is_view {
            leaves(model, entity, &mut Vec::new(), &mut found);
        } else {
            found.push(Leaf {
                path: Vec::new(),
                entity,
            });
        }
        let mut out = Vec::new();
        for leaf in &found {
            out.extend(made_of(&Fields::of(key, dialect, model, leaf), entity, find, own)?);
        }
        Ok(out)
    })
}

fn made_of(
    fields: &Fields<'_>,
    entity: &EntityDefinition,
    find: &ListFind<'_>,
    own: Option<&Condition>,
) -> Result<Option<Made>, Error> {
    let (model, leaf) = (fields.model, fields.leaf);
    let top = Level { fields, at: 0 };
    let mut nodes: Vec<Node> = own.map(|own| Node::of(own, &top)).into_iter().collect();
    let narrowed = find.own.as_ref().filter(|whole| Some(*whole) != own);
    if let Some(whole) = narrowed {
        // for the fields it goes by
        drop(Node::of(whole, &top));
    }
    for (at, (view, member)) in leaf.path.iter().enumerate() {
        let level = Level { fields, at };
        let of_view = view.entity_condition.as_ref().map(|own| (&own.conditions, None));
        let of_join = member
            .entity_condition
            .as_ref()
            .map(|own| (&own.conditions, Some(*member)));
        for (conditions, joined) in of_view.into_iter().chain(of_join) {
            if let Some(condition) = conditions.build(view, model, joined, &FindValues)? {
                nodes.push(Node::of(&with_now(&condition, find.now), &level));
            }
        }
    }
    let filter = find.filter.as_ref().map(|filter| Node::of(filter, &top));
    for name in &find.order {
        fields.resolve(0, &FieldRef::new(*name));
    }
    let makes = leaf.path.iter().all(|(view, member)| makes_rows(model, view, member));
    if !makes && fields.uses.borrow().is_empty() {
        return Ok(None);
    }
    // which rows it is joined to are the list's too
    for (at, (view, member)) in leaf.path.iter().enumerate() {
        for joined in &view.member_entities {
            for (from, field) in model.join_pairs(joined) {
                if joined.entity_alias == member.entity_alias {
                    fields.resolve(at + 1, &FieldRef::new(field));
                } else if joined.join_from_alias.as_deref() == Some(member.entity_alias.as_str()) {
                    fields.resolve(at + 1, &FieldRef::new(from));
                }
            }
        }
    }
    if narrowed.is_some() {
        // it stands for other lists too, which go by fields of their own
        fields.uses.borrow_mut().any = true;
    }
    let keys = keys_of(model, entity, leaf);
    // held for as long as the page is
    let own = if nodes.len() > 1 {
        nodes.shrink_to_fit();
        Some(Node::And(nodes))
    } else {
        nodes.pop()
    };
    let mut uses = fields.uses.take();
    uses.names.shrink_to_fit();
    Ok(Some(Made {
        entity: leaf.entity.full_name.clone(),
        own,
        filter,
        uses,
        keys,
    }))
}

/// The key fields of the leaf's entity, each with the name the find knows it by.
fn keys_of(model: &EntityModel, entity: &EntityDefinition, leaf: &Leaf<'_>) -> Option<Vec<(String, String)>> {
    let Some((view, member)) = leaf.path.first() else {
        let own = entity.pk_field_names().into_iter();
        return Some(own.map(|name| (name.to_string(), name.to_string())).collect());
    };
    let keys = model.member_keys(view).into_iter().find(|key| {
        key.entity_alias == member.entity_alias
            && key.entity_name == leaf.entity.full_name
            && key.nested == (leaf.path.len() > 1)
    })?;
    // of a member that may not be there, one by a field of another one says nothing of whether it is
    let itself = keys.fields.iter().any(|(_, name)| {
        view.alias(name)
            .is_some_and(|alias| alias.entity_alias.as_deref() == Some(member.entity_alias.as_str()))
    });
    (itself || !view.may_be_missing(member)).then_some(keys.fields)
}

/// The earliest that a find made at `now` may have been given as now.
pub(super) fn first_now(now: Timestamp) -> Timestamp {
    now - NOW_SPAN
}

/// `condition` made ready for the rows of the entity `name`.
#[cfg(test)]
pub(super) fn node(facade: &EntityFacade, name: &str, condition: &Condition) -> Node {
    let key = facade.watches().hash_key().unwrap();
    let made = facade.with_entity(name, |entity, dialect, model| {
        let leaf = Leaf {
            path: Vec::new(),
            entity,
        };
        let fields = Fields::of(key, dialect, model, &leaf);
        Ok(Node::of(condition, &Level { fields: &fields, at: 0 }))
    });
    made.unwrap()
}
