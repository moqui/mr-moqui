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
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use moqui_db::dialect::Dialect;
use moqui_db::model::{AliasExpr, EntityDefinition, EntityModel, FieldAlias, MemberEntity};
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::super::find::FindValues;
use super::answer::{bytes_of, Answer, Cell, Cells, Field, Judging, Moment, Node, Outcomes, Place, Places, Term};
use super::column::Column;
use super::grounds::{Again, Ground, Readings};
use super::key::HashKey;
use super::times::{Times, Unsure, NOW_SPAN};

/// How deep the members of views that are views themselves are looked into: a list of a view that goes further is not watched.
const DEPTH: usize = 4;

/// The condition of a list, held once however many pages show it.
pub(super) struct List {
    pub(super) key: u64,
    /// The find's entity or view.
    pub(super) name: Arc<str>,
    /// The list's own condition, with a mark for each time in it that may be now ([`Unsure::Since`]); the view's own is not
    /// in it.
    pub(super) own: Option<Condition>,
    /// The user's entity filter, so that no time in it is taken for now without a word that it is ([`Unsure::Narrow`]).
    pub(super) filter: Option<Arc<Filter>>,
    /// When the first that holds it was made, and a little before.
    pub(super) since: Timestamp,
    /// For a find that a user's entity filter was made of ([`super::grounds`]): nobody is told of its rows.
    pub(super) ground: Option<Ground>,
    /// The entities of a list with no filter: told when some records of one of them changed, which ones is not known.
    pub(super) wide: Box<[u32]>,
    /// The rows of one of its entities are told to nobody ([`Made::is_untold`]), so its pages look by the clock too.
    pub(super) untold: bool,
    /// About how much memory it takes, its facets with it but not its filter.
    pub(super) bytes: usize,
}

/// The entity filter of a user for finds of one entity or view. It may name very many records, and all of the user's lists of
/// that entity have the same: it is held, and made ready for the rows, once for all of them.
pub(super) struct Filter {
    pub(super) key: u64,
    pub(super) condition: Condition,
    /// For each entity whose rows make those of the find.
    parts: Vec<Arc<OfRows>>,
    /// About how much memory it takes.
    pub(super) bytes: usize,
}

/// A filter as it is for the rows of one entity.
struct OfRows {
    /// Where the entity is in the find's view ([`Leaf::place`]).
    place: String,
    whole: Node,
    /// For an entity that may have no row: the part that is on its own rows, which hides them, with the fields it goes by, and
    /// the rest.
    hides: Option<Node>,
    hidden_by: Vec<Arc<str>>,
    others: Option<Node>,
    uses: Uses,
}

/// The find of a list, as it is made.
pub(super) struct ListFind<'a> {
    pub(super) name: &'a str,
    /// The find's own condition, and its user's entity filter, both as [`List`] holds them. For a ground a time that may have
    /// been now is taken widely in both ([`Unsure::Wide`]).
    pub(super) own: Option<Condition>,
    pub(super) filter: Option<Condition>,
    /// The fields it is in the order of.
    pub(super) order: Vec<&'a str>,
    /// For a distinct find or one of groups, the fields its rows show; with none of them all. A ground has its own.
    pub(super) distinct: Option<Vec<String>>,
    /// The members of its view that it reads; none where that is not known. The rows of another change nothing in it.
    pub(super) members: Option<BTreeSet<String>>,
    pub(super) now: Timestamp,
    /// For one that a filter is made of ([`List::ground`]), and what it is asked with where that is more than one find.
    pub(super) ground: Option<Again>,
    pub(super) readings: Option<Box<Readings>>,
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

    fn add_all(&mut self, other: &Self) {
        self.any |= other.any;
        for name in &other.names {
            if !self.names.contains(name) {
                self.names.push(Arc::clone(name));
            }
        }
    }

    fn bytes(&self) -> usize {
        self.names.len() * 40
    }
}

/// One entity whose rows a list is of, and what the list says of such a row.
pub(super) struct Facet {
    pub(super) list: Arc<List>,
    own: Option<Node>,
    /// What the joins of a view ask of the row: one that does not meet it is not there for the view.
    join: Option<Node>,
    filter: Option<Arc<OfRows>>,
    /// For an entity that may have no row where the view has one.
    missing: Option<Box<Missing>>,
    uses: Uses,
    /// The equalities it can be found by, and the one it is.
    pub(super) terms: Vec<Term>,
    found_by: OnceLock<usize>,
    /// The key fields of the entity and what the find knows them by; none when it does not.
    pub(super) keys: Option<Vec<(String, FieldRef)>>,
}

/// What the hashes of a row's fields, which another member of a cluster sends, say of a list.
#[derive(Default)]
pub(super) struct ByHash {
    /// The fields whose hashes say something.
    pub(super) fields: Vec<(Arc<str>, Column)>,
    /// Those of them by which it is said whether its user may see the row.
    pub(super) seen_by: Vec<Arc<str>>,
    /// That is not said by hashes alone.
    pub(super) asks: bool,
}

/// What a list says of an optional member of its view beside its rows: a row of another member that has none of it, or none
/// any more, may be in the list for that.
struct Missing {
    /// Whether a row without it can be in the list where one with it is not.
    counts: bool,
    /// The fields by which it is joined, those of the join's own condition among them.
    joins: Vec<Arc<str>>,
    /// The fields of the member it is joined from, each with the one of this that is equal; none for one within a view that
    /// is a member itself.
    from: Option<Vec<(FieldRef, String)>>,
}

/// What a state of a row is to a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    /// Not in it, or hidden from its user.
    Out,
    /// In it or perhaps, and its user may see the row.
    In,
    /// In it or perhaps, if its user may see the row, which the values do not say.
    Ask,
}

/// What is known of a row at one time.
pub(super) trait Version {
    /// The field `name`. With `sure` only a value that was read or written in the transaction of the write: one that was read
    /// before may be another one by now.
    fn cell(&self, name: &str, sure: bool) -> Cell<'_>;
}

/// A row that was written: before the first write of a transaction and after the last.
pub(super) struct Wrote<'a> {
    /// None for a row that was not there.
    pub(super) was: Option<&'a dyn Version>,
    pub(super) is: Option<&'a dyn Version>,
    /// The fields written; none when which ones is not known.
    pub(super) fields: Option<&'a [Arc<str>]>,
}

/// By what the database is asked whether the user may see a row ([`super::ask`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum By {
    /// The row by its key, with the whole condition of the list.
    Key,
    /// So with the user's filter alone: a row that was in the list for having none of the optional member has this one now.
    KeySeen,
    /// The row that this one was joined to, which has none now.
    Joined,
}

/// What is to be said of a row that was written to those who have a list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Verdict {
    /// They are told: it is or was in the list, or perhaps, and they may see it.
    pub(super) told: bool,
    /// The database is asked about it as it is.
    pub(super) ask: Option<By>,
    /// So about the row it was joined to.
    pub(super) ask_joined: bool,
    /// It may have been in the list, and nobody can say who might see it there.
    pub(super) silent: bool,
}

impl Verdict {
    /// Whether the row may have to do with the list at all.
    pub(super) fn is_any(self) -> bool {
        self.told || self.ask.is_some() || self.ask_joined || self.silent
    }
}

/// The cells of `version` for a condition.
struct Of<'a> {
    version: &'a dyn Version,
    sure: bool,
    /// The row is not there: it has no values but those of the row it was joined to.
    missing: bool,
}

impl Cells for Of<'_> {
    fn cell(&self, name: &str, joined: bool) -> Cell<'_> {
        if self.missing && !joined {
            return Cell::Value(&Value::Null);
        }
        self.version.cell(name, self.sure)
    }
}

impl Facet {
    /// What is to be said of `row`. A part of the filter that the values do not say is never taken for a yes.
    pub(super) fn judge(&self, row: &Wrote<'_>, judging: &Judging) -> Verdict {
        let moment = Moment {
            since: self.list.since,
            judging,
        };
        let answer =
            |node: Option<&Node>, of: &Of<'_>| node.map_or(Answer::Yes, |node| node.judge(of, moment).answer());
        let (own, join, filter) = (self.own.as_ref(), self.join.as_ref(), self.filter.as_deref());
        // what a filter was made of is not to be missed for a value that is an old one
        let sure = self.list.ground.is_some();
        let stand = |version: Option<&dyn Version>| {
            let Some(version) = version else {
                return Stand::Out;
            };
            let of = |sure| Of {
                version,
                sure,
                missing: false,
            };
            if answer(own, &of(sure)) == Answer::No || answer(join, &of(sure)) == Answer::No {
                return Stand::Out;
            }
            match answer(filter.map(|filter| &filter.whole), &of(true)) {
                Answer::Yes => Stand::In,
                Answer::No => Stand::Out,
                Answer::Perhaps => Stand::Ask,
            }
        };
        let (was, is) = (stand(row.was), stand(row.is));
        let mut verdict = Verdict {
            told: was == Stand::In || is == Stand::In,
            ask: (is == Stand::Ask).then_some(By::Key),
            ask_joined: false,
            silent: was == Stand::Ask && is == Stand::Out,
        };
        let Some(missing) = self.missing.as_deref().filter(|_| !verdict.told) else {
            return verdict;
        };
        // it joins or not by the fields of its join, and its user has it or not by those that their filter hides it by
        let hidden_by = filter.map_or(&[][..], |filter| &filter.hidden_by[..]);
        let moves = |fields: &[Arc<str>]| {
            let mut names = missing.joins.iter().chain(hidden_by);
            names.any(|name| fields.contains(name))
        };
        let moved = row.was.is_none() || row.is.is_none() || row.fields.is_none_or(moves);
        if !moved || !(missing.counts || was == Stand::Ask) {
            return verdict;
        }
        // whether the row it is joined to may be in the list without it
        let lacks = |version: &dyn Version| {
            let with = Of {
                version,
                sure,
                missing: false,
            };
            let without = Of { missing: true, ..with };
            answer(join, &with) != Answer::No && answer(own, &without) != Answer::No
        };
        // a member that is hidden from the user is as one that is not there: it comes and goes unsaid
        let seen = |version: &dyn Version| {
            let with = Of {
                version,
                sure: true,
                missing: false,
            };
            let without = Of { missing: true, ..with };
            let hides = filter.and_then(|filter| filter.hides.as_ref());
            let others = filter.and_then(|filter| filter.others.as_ref());
            (answer(hides, &with), answer(others, &without))
        };
        if let Some(version) = row.is.filter(|version| missing.counts && lacks(*version)) {
            match seen(version) {
                (Answer::No, _) | (_, Answer::No) => {}
                (Answer::Yes, Answer::Yes) => verdict.told = true,
                _ => verdict.ask = Some(By::KeySeen),
            }
        }
        if let Some(version) = row.was.filter(|version| lacks(*version)) {
            let is_named = |from: &Vec<(FieldRef, String)>| {
                from.iter()
                    .all(|(_, name)| matches!(version.cell(name, true), Cell::Value(value) if !value.is_null()))
            };
            match seen(version) {
                (Answer::No, _) | (_, Answer::No) => {}
                (Answer::Yes, Answer::Yes) => verdict.told = true,
                (Answer::Yes, Answer::Perhaps) if missing.from.as_ref().is_some_and(is_named) => {
                    verdict.ask_joined = true;
                    verdict.silent = false;
                }
                _ => verdict.silent = true,
            }
        }
        verdict
    }

    /// Whether an update of `fields` (none: which ones is not known) may move a row in or out of the list, or in it.
    pub(super) fn goes_by(&self, fields: Option<&[Arc<str>]>) -> bool {
        self.uses.any || fields.is_none_or(|fields| fields.iter().any(|name| self.uses.names.contains(name)))
    }

    /// The fields whose values it is judged by, or that a question names a row by.
    pub(super) fn values(&self) -> Vec<Arc<str>> {
        let mut out = Vec::new();
        let filter = self.filter.as_deref().map(|filter| &filter.whole);
        for node in [self.own.as_ref(), self.join.as_ref(), filter].into_iter().flatten() {
            node.fields(&mut out);
        }
        if let Some(missing) = &self.missing {
            for name in &missing.joins {
                if !out.contains(name) {
                    out.push(Arc::clone(name));
                }
            }
        }
        out
    }

    pub(super) fn by_hash(&self) -> ByHash {
        let mut by = ByHash::default();
        // of what a filter is made of nobody is told
        if let Some(filter) = self.filter.as_deref().filter(|_| self.list.ground.is_none()) {
            by.asks = !filter.whole.hashed(&mut by.fields);
            by.seen_by = by.fields.iter().map(|(name, _)| Arc::clone(name)).collect();
        }
        for node in [&self.own, &self.join].into_iter().flatten() {
            node.hashed(&mut by.fields);
        }
        let of_terms = self.terms.iter().filter_map(|term| Some((&term.field, term.column?)));
        for (name, column) in of_terms.filter(|(_, column)| column.hashes()) {
            if !by.fields.iter().any(|(held, _)| held == name) {
                by.fields.push((Arc::clone(name), column));
            }
        }
        by
    }

    /// The fields of the member it is joined from, with those of this that are equal ([`By::Joined`]).
    pub(super) fn joined_from(&self) -> Option<&[(FieldRef, String)]> {
        self.missing.as_ref()?.from.as_deref()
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

impl Leaf<'_> {
    /// The members that lead to it, and its entity.
    fn place(&self) -> String {
        let members = self.path.iter().map(|(_, member)| member.entity_alias.as_str());
        let mut place: Vec<&str> = members.collect();
        place.push(&self.entity.full_name);
        place.join("/")
    }

    /// Whether a find that reads `members` of its view reads it.
    fn is_read(&self, members: Option<&BTreeSet<String>>) -> bool {
        let first = self.path.first();
        members.is_none_or(|read| first.is_none_or(|(_, member)| read.contains(&member.entity_alias)))
    }

    /// Whether the find may have a row that has none of it.
    fn may_be_missing(&self) -> bool {
        self.path.iter().any(|(view, member)| view.may_be_missing(member))
    }
}

/// Add the leaves of `view` to `out`; false when there are more of them than are looked for.
fn leaves<'a>(
    model: &'a EntityModel,
    view: &'a EntityDefinition,
    path: &mut Vec<(&'a EntityDefinition, &'a MemberEntity)>,
    out: &mut Vec<Leaf<'a>>,
) -> bool {
    let mut is_all = true;
    for member in &view.member_entities {
        let Ok(entity) = model.entity(&member.entity_name) else {
            is_all = false;
            continue;
        };
        path.push((view, member));
        if !entity.is_view {
            out.push(Leaf {
                path: path.clone(),
                entity,
            });
        } else if path.len() < DEPTH {
            is_all &= leaves(model, entity, path, out);
        } else {
            is_all = false;
        }
        path.pop();
    }
    is_all
}

/// Whether the rows of `entity` stand for groups of others: a row that is there twice is shown once, as by a distinct find. The
/// database groups them by the fields that are selected wherever the view has an aggregate, also when that is not selected.
pub(crate) fn groups(entity: &EntityDefinition) -> bool {
    entity.is_view
        && (entity.aliases.iter().any(FieldAlias::aggregates)
            || entity.entity_condition.as_ref().is_some_and(|own| own.distinct))
}

/// Whether `view` or a member of it leaves out groups by a condition of its own: asked for one row of a group, the database says
/// nothing of the whole.
fn leaves_out_groups(model: &EntityModel, view: &EntityDefinition, depth: usize) -> bool {
    let of_member = |member: &MemberEntity| {
        let entity = model.entity(&member.entity_name).ok().filter(|entity| entity.is_view);
        entity.is_some_and(|entity| depth < DEPTH && leaves_out_groups(model, entity, depth + 1))
    };
    let own = view.entity_condition.as_ref();
    own.is_some_and(|own| own.having.is_some()) || view.member_entities.iter().any(of_member)
}

/// The full name of `name` when a find of its rows makes a list that can be watched: of an entity whose records are watched, or of a
/// view that has a member of which they are.
pub(super) fn listed_name(facade: &EntityFacade, name: &str) -> Option<Arc<str>> {
    let found = facade.with_entity(name, |entity, _, model| {
        let (leaves, _) = leaves_of(model, entity);
        let names: Vec<String> = leaves.iter().map(|leaf| leaf.entity.full_name.clone()).collect();
        Ok((Arc::<str>::from(&*entity.full_name), names))
    });
    let (full_name, entities) = found.ok()?;
    let is_watched = |entity: &String| matches!(cache::watch_plan(facade, entity), Ok(Some(_)));
    entities.iter().any(is_watched).then_some(full_name)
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

    /// The field of the entity that `name` of the view `at` of the path is, or of the entity past the last. None for one that
    /// is not of it, and for one whose values are not compared here: encrypted, or a document.
    fn resolve(&self, at: usize, field: &FieldRef) -> Option<(Field, Column)> {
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
            let of_it = Field {
                name: Arc::from(field.name.as_str()),
                joined: false,
            };
            return column.is_compared().then_some((of_it, column));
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
        let (field, column) = self.resolve(at + 1, &FieldRef::new(own.as_str()))?;
        Some((Field { joined: true, ..field }, column))
    }

    /// [`Self::resolve`] for a field that the rows show: of a sum or another function the field that it goes by is noted too.
    fn shown(&self, at: usize, name: &str) -> Option<(Field, Column)> {
        let of_member = self.leaf.path.get(at).and_then(|(view, member)| {
            let of_it = |alias: &&FieldAlias| alias.entity_alias.as_ref() == Some(&member.entity_alias);
            let alias = view.alias(name).filter(of_it)?;
            matches!(alias.expr, AliasExpr::Column).then_some(alias)
        });
        let Some(alias) = of_member else {
            return self.resolve(at, &FieldRef::new(name));
        };
        let field = self.shown(at + 1, alias.field_name());
        field.filter(|_| alias.function.is_none())
    }

    /// `make`, and whether something in it is of this entity in a way that is not known.
    fn unknown_in<T>(&self, make: impl FnOnce() -> T) -> (T, bool) {
        let before = std::mem::take(&mut self.uses.borrow_mut().any);
        let made = make();
        let is_unknown = std::mem::replace(&mut self.uses.borrow_mut().any, before);
        self.uses.borrow_mut().any |= is_unknown;
        (made, is_unknown)
    }
}

impl Places for Level<'_> {
    fn place(&self, field: &FieldRef) -> Place {
        match self.fields.resolve(self.at, field) {
            Some((field, column)) => Place::Field(field, column),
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
    join: Option<Node>,
    filter: Option<Arc<OfRows>>,
    missing: Option<Box<Missing>>,
    uses: Uses,
    pub(super) terms: Vec<Term>,
    keys: Option<Vec<(String, FieldRef)>>,
}

impl Made {
    /// Whether its rows are never told: whether the user may see one is the filter's to say, and the database cannot be asked,
    /// as nothing of the find names a row of a sum.
    pub(super) fn is_untold(&self) -> bool {
        self.filter.is_some() && self.keys.is_none()
    }

    /// About how much memory its facet takes, without the filter.
    pub(super) fn bytes(&self) -> usize {
        let nodes = [&self.own, &self.join].into_iter().flatten().map(Node::bytes);
        let terms = self
            .terms
            .iter()
            .map(|term| std::mem::size_of::<Term>() + term.hashes.len() * 8);
        let of_missing = |missing: &Missing| {
            let from = missing.from.as_ref().map_or(0, |from| from.len() * KEY_BYTES);
            std::mem::size_of::<Missing>() + missing.joins.len() * 16 + from
        };
        nodes.chain(terms).sum::<usize>()
            + std::mem::size_of::<Facet>()
            + self.missing.as_deref().map_or(0, of_missing)
            + self.uses.bytes()
            + self.keys.as_ref().map_or(0, |keys| keys.len() * KEY_BYTES)
            + FACET_BYTES
    }

    pub(super) fn of_list(self, list: &Arc<List>) -> Facet {
        Facet {
            list: Arc::clone(list),
            own: self.own,
            join: self.join,
            filter: self.filter,
            missing: self.missing,
            uses: self.uses,
            terms: self.terms,
            found_by: OnceLock::new(),
            keys: self.keys,
        }
    }
}

/// A field of a key, with its name.
const KEY_BYTES: usize = 130;
/// What a facet takes in the tables and in small allocations, beside what [`Made::bytes`] counts.
const FACET_BYTES: usize = 600;

/// Each entity whose rows can change the list of `find`; none where one of them is not known, as nobody would be told of its
/// rows. `own` is the condition it is judged by; the fields of the find's whole one count for an update. `filter` is the
/// find's, made ready.
///
/// # Errors
///
/// The entity is not there, or the condition of its view cannot be made.
pub(super) fn made(
    facade: &EntityFacade,
    key: HashKey,
    find: &ListFind<'_>,
    own: Option<&Condition>,
    filter: Option<&Filter>,
) -> Result<Option<Vec<Made>>, Error> {
    facade.with_entity(find.name, |entity, dialect, model| {
        let (found, is_all) = leaves_of(model, entity);
        // what a ground answers is asked for whole
        if !is_all || (find.ground.is_none() && leaves_out_groups(model, entity, 1)) {
            return Ok(None);
        }
        let mut out = Vec::new();
        for leaf in found.iter().filter(|leaf| leaf.is_read(find.members.as_ref())) {
            let part = match filter {
                None => None,
                Some(filter) => match filter.part(&leaf.place()) {
                    Some(part) => Some(part),
                    // its entities were defined anew since: a row is never judged without the filter
                    None => return Ok(None),
                },
            };
            out.extend(made_of(
                &Fields::of(key, dialect, model, leaf),
                entity,
                find,
                own,
                part,
            )?);
        }
        Ok(Some(out))
    })
}

/// The entities whose rows make those of `entity`, and whether they are all.
fn leaves_of<'a>(model: &'a EntityModel, entity: &'a EntityDefinition) -> (Vec<Leaf<'a>>, bool) {
    if entity.is_view {
        let mut found = Vec::new();
        let is_all = leaves(model, entity, &mut Vec::new(), &mut found);
        return (found, is_all);
    }
    let path = Vec::new();
    (vec![Leaf { path, entity }], true)
}

impl Filter {
    /// `condition`, the filter of finds of `name`, made ready.
    ///
    /// # Errors
    ///
    /// The entity is not there.
    pub(super) fn made(
        facade: &EntityFacade,
        key: HashKey,
        (number, name, condition): (u64, &str, &Condition),
    ) -> Result<Self, Error> {
        facade.with_entity(name, |entity, dialect, model| {
            let (found, _) = leaves_of(model, entity);
            let parts: Vec<Arc<OfRows>> = found
                .iter()
                .map(|leaf| Arc::new(OfRows::made(&Fields::of(key, dialect, model, leaf), condition)))
                .collect();
            let of_parts = parts.iter().map(|part| part.bytes()).sum::<usize>();
            Ok(Self {
                key: number,
                condition: condition.clone(),
                parts,
                bytes: std::mem::size_of::<Self>() + bytes_of(condition) + of_parts,
            })
        })
    }

    fn part(&self, place: &str) -> Option<&Arc<OfRows>> {
        self.parts.iter().find(|part| part.place == place)
    }
}

impl OfRows {
    fn made(fields: &Fields<'_>, condition: &Condition) -> Self {
        let whole = Node::of(condition, &Level { fields, at: 0 });
        let (hides, others) = if fields.leaf.may_be_missing() {
            parts_of(fields, condition)
        } else {
            (None, None)
        };
        let mut hidden_by = Vec::new();
        if let Some(hides) = &hides {
            hides.fields(&mut hidden_by);
        }
        let mut uses = fields.uses.take();
        uses.names.shrink_to_fit();
        Self {
            place: fields.leaf.place(),
            whole,
            hides,
            hidden_by,
            others,
            uses,
        }
    }

    fn bytes(&self) -> usize {
        let parts = [&self.hides, &self.others].into_iter().flatten();
        std::mem::size_of::<Self>()
            + self.place.len()
            + self.uses.bytes()
            + self.hidden_by.len() * std::mem::size_of::<Arc<str>>()
            + parts.chain([&self.whole]).map(Node::bytes).sum::<usize>()
    }
}

/// One node of all of `nodes`, held for as long as the page is.
fn all_of(mut nodes: Vec<Node>) -> Option<Node> {
    if nodes.len() > 1 {
        nodes.shrink_to_fit();
        return Some(Node::And(nodes));
    }
    nodes.pop()
}

/// The fields of the entity that the rows of a distinct find or of groups show, when those do not have its key: with it a row
/// names its record, and a change of that is told as of any record that is shown.
fn shown_without_key(fields: &Fields<'_>, entity: &EntityDefinition, selected: &[String]) -> Uses {
    let of_view = || {
        let view = fields.leaf.path.first().map(|(view, _)| &view.aliases);
        view.into_iter().flatten().map(|alias| alias.name.as_str()).collect()
    };
    let selected: Vec<&str> = if selected.is_empty() {
        of_view()
    } else {
        selected.iter().map(String::as_str).collect()
    };
    let before = fields.uses.take();
    let own: Vec<Field> = selected
        .iter()
        .filter_map(|name| fields.shown(0, name))
        .map(|(field, _)| field)
        .filter(|field| !field.joined)
        .collect();
    let shown = fields.uses.replace(before);
    let has = |key: &&str| own.iter().any(|field| *field.name == **key);
    if entity.pk_field_names().iter().all(has) {
        Uses::default()
    } else {
        shown
    }
}

fn made_of(
    fields: &Fields<'_>,
    entity: &EntityDefinition,
    find: &ListFind<'_>,
    own: Option<&Condition>,
    filter: Option<&Arc<OfRows>>,
) -> Result<Option<Made>, Error> {
    let (model, leaf) = (fields.model, fields.leaf);
    let top = Level { fields, at: 0 };
    let ((mut owns, mut joins), is_unknown) = fields.unknown_in(|| {
        let owns: Vec<Node> = own.map(|own| Node::of(own, &top)).into_iter().collect();
        (owns, Vec::new())
    });
    let narrowed = find.own.as_ref().filter(|whole| Some(*whole) != own);
    if let Some(whole) = narrowed {
        // for the fields it goes by
        drop(Node::of(whole, &top));
    }
    // the find makes these conditions itself, whenever it is made: any time of the last minute may be now
    let times = Times::of(Vec::new(), find.now, find.now);
    for (at, (view, member)) in leaf.path.iter().enumerate() {
        let level = Level { fields, at };
        let of_view = view.entity_condition.as_ref().map(|own| (&own.conditions, None));
        let of_join = member
            .entity_condition
            .as_ref()
            .map(|own| (&own.conditions, Some(*member)));
        for (conditions, joined) in of_view.into_iter().chain(of_join) {
            if let Some(condition) = conditions.build(view, model, joined, &FindValues)? {
                let node = Node::of(&times.marked(&condition, Unsure::Since), &level);
                // the condition of a view that is a member itself is one of whether the member is there
                if at == 0 && joined.is_none() {
                    owns.push(node);
                } else {
                    joins.push(node);
                }
            }
        }
    }
    if let Some(filter) = filter {
        fields.uses.borrow_mut().add_all(&filter.uses);
    }
    for name in &find.order {
        fields.resolve(0, &FieldRef::new(*name));
    }
    if let Some(selected) = &find.distinct {
        let shown = shown_without_key(fields, entity, selected);
        fields.uses.borrow_mut().add_all(&shown);
    }
    if let Some(again) = &find.ground {
        // what is read of its rows makes the filter
        if again.selected.is_empty() && !again.counts {
            fields.uses.borrow_mut().any = true;
        }
        for name in &again.selected {
            fields.resolve(0, &FieldRef::new(name.as_str()));
        }
        for order in &again.order {
            fields.resolve(0, &order.field);
        }
    }
    let makes = leaf.path.iter().all(|(view, member)| makes_rows(model, view, member));
    if !makes && find.ground.is_none() && fields.uses.borrow().is_empty() {
        return Ok(None);
    }
    let mut joined_by = Vec::new();
    for join in &joins {
        join.fields(&mut joined_by);
    }
    // which rows it is joined to are the list's too
    for (at, (view, member)) in leaf.path.iter().enumerate() {
        for joined in &view.member_entities {
            for (from, field) in model.join_pairs(joined) {
                if joined.entity_alias == member.entity_alias {
                    let own = fields.resolve(at + 1, &FieldRef::new(field));
                    joined_by.extend(own.map(|(field, _)| field.name));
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
    let (own, join) = (all_of(owns), all_of(joins));
    let missing = leaf.may_be_missing().then(|| {
        joined_by.sort_unstable();
        joined_by.dedup();
        Box::new(Missing {
            counts: is_unknown || own.as_ref().is_some_and(may_lack),
            joins: joined_by,
            from: joined_from(model, leaf),
        })
    });
    // a row that is not there meets none of those the entity's own fields are asked for
    let only_joined = missing.as_deref().is_some_and(|missing: &Missing| missing.counts);
    let mut terms = Vec::new();
    let of_filter = filter.map(|filter| &filter.whole);
    for (node, only_joined) in [(own.as_ref(), only_joined), (join.as_ref(), false), (of_filter, false)] {
        if let Some(node) = node {
            node.terms(only_joined, &mut terms);
        }
    }
    terms.shrink_to_fit();
    let keys = keys_of(model, entity, leaf);
    let mut uses = fields.uses.take();
    uses.names.shrink_to_fit();
    Ok(Some(Made {
        entity: leaf.entity.full_name.clone(),
        own,
        join,
        filter: filter.cloned(),
        missing,
        uses,
        terms,
        keys,
    }))
}

/// Whether a row that has none of the entity may meet `own`, which asks something of the entity's own fields.
fn may_lack(own: &Node) -> bool {
    struct Nothing;
    impl Cells for Nothing {
        fn cell(&self, _: &str, joined: bool) -> Cell<'_> {
            if joined {
                Cell::Unknown
            } else {
                Cell::Value(&Value::Null)
            }
        }
    }
    let judging = Judging::new(usize::MAX);
    let moment = Moment {
        since: Timestamp::UNIX_EPOCH,
        judging: &judging,
    };
    own.names_own() && own.judge(&Nothing, moment).answer() != Answer::No
}

/// The parts of the filter `filter` that ask something of the entity's own rows, and the others. One of which that is not known
/// is among the first.
fn parts_of(fields: &Fields<'_>, filter: &Condition) -> (Option<Node>, Option<Node>) {
    fn parts<'c>(condition: &'c Condition, out: &mut Vec<&'c Condition>) {
        match condition {
            Condition::And(all) => all.iter().for_each(|part| parts(part, out)),
            one => out.push(one),
        }
    }
    let member = fields.leaf.path.first().map(|(_, member)| member.entity_alias.as_str());
    let mut all = Vec::new();
    parts(filter, &mut all);
    let (mut hides, mut others) = (Vec::new(), Vec::new());
    for part in all {
        let (node, is_unknown) = fields.unknown_in(|| Node::of(part, &Level { fields, at: 0 }));
        let is_its = matches!(part, Condition::OfMember(alias, _) if Some(alias.as_str()) == member);
        if is_its || is_unknown || node.names_own() {
            hides.push(node);
        } else {
            others.push(node);
        }
    }
    (all_of(hides), all_of(others))
}

/// The fields of the member that the leaf's is joined from, each with the leaf's own that is equal.
fn joined_from(model: &EntityModel, leaf: &Leaf<'_>) -> Option<Vec<(FieldRef, String)>> {
    let [(_, member)] = leaf.path.as_slice() else {
        return None;
    };
    let from = member.join_from_alias.as_deref()?;
    let pairs: Vec<(FieldRef, String)> = model
        .join_pairs(member)
        .into_iter()
        .map(|(field, own)| (FieldRef::aliased(from, field), own))
        .collect();
    (!pairs.is_empty()).then_some(pairs)
}

/// The key fields of the leaf's entity, each with what the find knows it by.
fn keys_of(model: &EntityModel, entity: &EntityDefinition, leaf: &Leaf<'_>) -> Option<Vec<(String, FieldRef)>> {
    let own = || leaf.entity.pk_field_names().into_iter().map(str::to_string);
    let Some((view, member)) = leaf.path.first() else {
        let own = entity.pk_field_names().into_iter();
        return Some(own.map(|name| (name.to_string(), FieldRef::new(name))).collect());
    };
    if leaf.path.len() == 1 {
        let named = |name: String| {
            let of_member = FieldRef::aliased(member.entity_alias.as_str(), name.as_str());
            (name, of_member)
        };
        return Some(own().map(named).collect());
    }
    let keys = model.member_keys(view).into_iter().find(|key| {
        key.entity_alias == member.entity_alias && key.entity_name == leaf.entity.full_name && key.nested
    })?;
    // of a member that may not be there, one by a field of another one says nothing of whether it is
    let itself = keys.fields.iter().any(|(_, name)| {
        view.alias(name)
            .is_some_and(|alias| alias.entity_alias.as_deref() == Some(member.entity_alias.as_str()))
    });
    let fields = keys
        .fields
        .into_iter()
        .map(|(field, name)| (field, FieldRef::new(name)));
    (itself || !view.may_be_missing(member)).then(|| fields.collect())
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
