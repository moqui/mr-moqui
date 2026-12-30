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
//! The rows a transaction writes, as the lists that pages show see them ([`super::lists`]). Each write is judged as it is
//! made, where the row's values are at hand; what is kept of it until the commit is which lists the row was in before the
//! transaction and which it is in now. So a row that is made and moved on in one transaction is told of as it is in the end,
//! and one that nobody could see at either time is told of to nobody.
//!
//! A list that comes between a write and its commit is judged at the commit, by the values of the last writes, which the
//! transaction keeps for that and forgets then. What outlives it (the ring) has hashes alone ([`Print`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::super::value::FieldMap;
use super::answer::{Cell, Cells};
use super::column::{Column, NULL_HASH};
use super::facet::{Facet, Stand};
use super::index::ByKey;
use super::lists::{stand, Lists};
use super::news::Change;
use super::note::RowOf;
use super::plan::Plan;

/// The field every update writes.
pub(super) const STAMP: &str = "lastUpdatedStamp";
/// The writes of one entity whose values are kept until the commit of their transaction, for lists that come meanwhile.
const LATE: usize = 1_000;

/// The row as it was before a write, as far as the write has it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Was<'a> {
    /// The row, read for the write.
    pub(crate) stored: Option<&'a FieldMap>,
    /// What each field set since the value was read held then; none for one that was not read.
    pub(crate) before: Option<&'a BTreeMap<Arc<str>, Option<Value>>>,
    /// The values are the caller's word and no read's: of a row that is deleted only the key is sure.
    pub(crate) unread: bool,
}

impl<'a> Was<'a> {
    /// What a field that the write wrote held before; none when that is not known.
    fn value(&self, field: &str) -> Option<&'a Value> {
        match (self.stored, self.before) {
            (Some(stored), _) => stored.get(field),
            (None, before) => before?.get(field)?.as_ref(),
        }
    }
}

/// One write of a row.
#[derive(Clone, Copy)]
pub(crate) struct RowWrite<'a> {
    pub(crate) operation: &'a str,
    /// The fields an update wrote, when they are known.
    pub(crate) fields: Option<&'a [String]>,
    pub(crate) was: Was<'a>,
}

impl<'a> RowWrite<'a> {
    pub(crate) fn of(operation: &'a str, fields: Option<&'a [String]>) -> Self {
        Self {
            operation,
            fields,
            was: Was::default(),
        }
    }

    fn wrote(&self, field: &str) -> bool {
        self.fields.is_none_or(|fields| fields.iter().any(|name| name == field))
    }
}

/// The values of a write: all of the row's for one that made it, else those the write had.
struct After<'a> {
    write: RowWrite<'a>,
    plan: &'a Plan,
    values: &'a FieldMap,
}

fn known(value: Option<&Value>) -> Cell<'_> {
    value.map_or(Cell::Unknown, Cell::Value)
}

impl Cells for After<'_> {
    fn cell(&self, field: &str) -> Cell<'_> {
        match (self.write.operation, self.write.fields) {
            ("create", _) => Cell::Value(self.values.get(field).unwrap_or(&Value::Null)),
            // with SQL of its own, which is not known to have written anything but these
            ("update", None) if !self.plan.maker.has(field) => Cell::Unknown,
            _ => known(self.values.get(field)),
        }
    }
}

/// The row before a write.
struct Previous<'a>(After<'a>);

impl Cells for Previous<'_> {
    fn cell(&self, field: &str) -> Cell<'_> {
        let After { write, plan, values } = &self.0;
        let is_key = plan.maker.has(field);
        match write.operation {
            "update" if is_key || !write.wrote(field) => self.0.cell(field),
            "delete" if is_key || !write.was.unread => match write.was.before.and_then(|before| before.get(field)) {
                Some(was) => known(was.as_ref()),
                None => known(values.get(field)),
            },
            "update" => known(write.was.value(field)),
            _ if is_key => known(values.get(field)),
            _ => Cell::Unknown,
        }
    }
}

struct Hit {
    facet: Arc<Facet>,
    was: Stand,
    is: Stand,
}

/// The lists one row has to do with.
struct Row {
    hits: Vec<Hit>,
    change: Arc<Change>,
    /// Its values, for the question whether a user may see it.
    values: Arc<FieldMap>,
}

/// The last write of a row, for a list that comes before the commit.
struct Late {
    key: u64,
    values: Arc<FieldMap>,
    change: Arc<Change>,
    operation: Operation,
    /// The last list there was.
    serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Create,
    Update,
    /// An update that says not what it wrote.
    UpdateOfSome,
    Upsert,
    Delete,
}

impl Operation {
    fn of(write: &RowWrite<'_>) -> Self {
        match write.operation {
            "create" => Self::Create,
            "update" if write.fields.is_none() => Self::UpdateOfSome,
            "update" => Self::Update,
            "delete" => Self::Delete,
            _ => Self::Upsert,
        }
    }
}

/// The rows of one entity that a transaction wrote.
#[derive(Default)]
pub(super) struct Written {
    rows: ByKey<Row>,
    late: Vec<Late>,
}

/// A row that a list may have, if its user may see it, which only the database can say ([`super::ask`]).
pub(super) struct Ask {
    pub(super) facet: Arc<Facet>,
    pub(super) values: Arc<FieldMap>,
    pub(super) change: Arc<Change>,
}

/// What a commit says of lists.
#[derive(Default)]
pub(super) struct ListNews {
    /// The lists that are to be told, by their keys, each once.
    pub(super) told: Vec<(u64, Arc<Change>)>,
    pub(super) asks: Vec<Ask>,
    /// The rows written, by hashes, when the ring keeps them.
    pub(super) prints: Vec<Arc<Print>>,
    /// Rows that may have left a list, which its user may not have seen there.
    pub(super) silent: usize,
}

impl Written {
    /// Judge a write of the row `row` with the record key `key`; `waits`, when it is not committed yet. Its last values are
    /// kept for that, and for the prints of the rows.
    pub(super) fn add(
        &mut self,
        lists: &Lists,
        plan: &Plan,
        (key, row): (u64, RowOf<'_>),
        write: &RowWrite<'_>,
        change: &Arc<Change>,
        waits: bool,
    ) {
        let mut serial = 0;
        if !lists.is_empty() {
            let after = After {
                write: *write,
                plan,
                values: row.values(),
            };
            serial = self.judge(lists, plan, (key, row), &after, change);
        }
        if (waits || lists.keeps_prints()) && self.late.len() < LATE {
            self.late.push(Late {
                key,
                values: row.shared(),
                change: Arc::clone(change),
                operation: Operation::of(write),
                serial,
            });
        }
    }

    fn judge(
        &mut self,
        lists: &Lists,
        plan: &Plan,
        (key, values): (u64, RowOf<'_>),
        after: &After<'_>,
        change: &Arc<Change>,
    ) -> u64 {
        let write = after.write;
        let previous = Previous(After { ..*after });
        let was: Option<&dyn Cells> = (write.operation != "create").then_some(&previous);
        let is: Option<&dyn Cells> = (write.operation != "delete").then_some(after);
        let states: Vec<&dyn Cells> = was.into_iter().chain(is).collect();
        let update = (write.operation == "update").then_some(write.fields);
        let row = self.rows.get_mut(&key);
        let is_known = row.is_some();
        let mut fresh = Vec::new();
        let mut hits = match row {
            Some(row) => {
                row.values = values.shared();
                row.change = Arc::clone(change);
                // out of each it may have left, unless it is found there again
                for hit in &mut row.hits {
                    if update.is_none_or(|fields| hit.facet.goes_by(fields)) {
                        hit.is = Stand::Out;
                    }
                }
                std::mem::take(&mut row.hits)
            }
            None => Vec::new(),
        };
        let serial = lists.found(plan.entity, &states, update, |facet| {
            let is = stand(facet, is);
            if is_known {
                if let Some(hit) = hits.iter_mut().find(|hit| Arc::ptr_eq(&hit.facet, facet)) {
                    hit.is = is;
                    return;
                }
            }
            let was = stand(facet, was);
            if (was, is) != (Stand::Out, Stand::Out) {
                fresh.push(Hit {
                    facet: Arc::clone(facet),
                    was,
                    is,
                });
            }
        });
        hits.append(&mut fresh);
        if let Some(row) = self.rows.get_mut(&key) {
            row.hits = hits;
        } else if !hits.is_empty() {
            self.rows.insert(
                key,
                Row {
                    hits,
                    change: Arc::clone(change),
                    values: values.shared(),
                },
            );
        }
        serial
    }

    /// What is to be said at the commit, with the lists that came since each write judged now.
    pub(super) fn finish(mut self, lists: &Lists, plan: &Plan) -> ListNews {
        let mut news = ListNews::default();
        if lists.is_empty() && !lists.keeps_prints() {
            return news;
        }
        let newest = lists.newest(plan.entity);
        let came = self.late.iter().any(|late| late.serial < newest);
        if came || lists.keeps_prints() {
            self.judge_late(lists, plan, &mut news);
        }
        let mut told = ByKey::default();
        for row in self.rows.into_values() {
            for hit in row.hits {
                let list = hit.facet.list.key;
                match (hit.was, hit.is) {
                    (Stand::In, _) | (_, Stand::In) => {
                        told.entry(list).or_insert_with(|| Arc::clone(&row.change));
                    }
                    (_, Stand::Ask) => news.asks.push(Ask {
                        facet: hit.facet,
                        values: Arc::clone(&row.values),
                        change: Arc::clone(&row.change),
                    }),
                    (Stand::Ask, _) => news.silent += 1,
                    (Stand::Out, Stand::Out) => {}
                }
            }
        }
        news.asks.retain(|ask| !told.contains_key(&ask.facet.list.key));
        news.told = told.into_iter().collect();
        news
    }

    /// Judge the last write of each row by the lists that came after it, and make the prints of the rows.
    fn judge_late(&mut self, lists: &Lists, plan: &Plan, news: &mut ListNews) {
        let hashed = lists.keeps_prints().then(|| lists.hashed(plan.entity));
        // of each row, whether the transaction made it and which fields it wrote
        let mut rows: ByKey<Fields> = ByKey::default();
        for late in &self.late {
            rows.entry(late.key).or_default().add(late);
        }
        for late in std::mem::take(&mut self.late).into_iter().rev() {
            let Some(fields) = rows.remove(&late.key) else {
                continue;
            };
            if fields.made {
                // a row that was not there before was in no list, whatever its first values were
                for hit in self.rows.get_mut(&late.key).into_iter().flat_map(|row| &mut row.hits) {
                    hit.was = Stand::Out;
                }
            }
            let now = LateState {
                late: &late,
                plan,
                changed: None,
            };
            let previous = LateState {
                changed: Some(&fields),
                ..now
            };
            let was: Option<&dyn Cells> = (!fields.made).then_some(&previous);
            let is: Option<&dyn Cells> = (late.operation != Operation::Delete).then_some(&now);
            if let Some(hashed) = &hashed {
                news.prints.push(Arc::new(Print::of(plan.entity, &late, hashed, &now)));
            }
            let states: Vec<&dyn Cells> = was.into_iter().chain(is).collect();
            let update = (late.operation != Operation::Delete && !fields.made).then_some(fields.names());
            let mut hits = Vec::new();
            lists.found(plan.entity, &states, update, |facet| {
                if facet.list.serial <= late.serial {
                    return;
                }
                let (was, is) = (stand(facet, was), stand(facet, is));
                if (was, is) != (Stand::Out, Stand::Out) {
                    hits.push(Hit {
                        facet: Arc::clone(facet),
                        was,
                        is,
                    });
                }
            });
            if hits.is_empty() {
                continue;
            }
            let row = self.rows.entry(late.key).or_insert_with(|| Row {
                hits: Vec::new(),
                change: Arc::clone(&late.change),
                values: Arc::clone(&late.values),
            });
            row.hits.append(&mut hits);
        }
    }
}

/// The fields that the writes of one row wrote.
#[derive(Default)]
struct Fields {
    /// The first of them made the row.
    made: bool,
    /// Any may be among them.
    any: bool,
    names: Vec<String>,
}

impl Fields {
    fn of(change: &Change, operation: Operation) -> Self {
        let mut names: Vec<String> = change.fields.iter().map(|name| name.to_string()).collect();
        // which a change does not name, as every update writes it
        names.push(STAMP.to_string());
        Self {
            made: operation == Operation::Create,
            any: matches!(operation, Operation::UpdateOfSome | Operation::Upsert),
            names,
        }
    }

    fn add(&mut self, late: &Late) {
        let more = Self::of(&late.change, late.operation);
        self.made |= more.made;
        self.any |= more.any;
        for name in more.names {
            if !self.names.contains(&name) {
                self.names.push(name);
            }
        }
    }

    /// None when any may be among them.
    fn names(&self) -> Option<&[String]> {
        (!self.any).then_some(&self.names[..])
    }

    fn has(&self, field: &str) -> bool {
        self.any || self.names.iter().any(|name| name == field)
    }
}

/// A row by the values of its last write: as it is, or with `changed` as it was before those fields were written.
#[derive(Clone, Copy)]
struct LateState<'a> {
    late: &'a Late,
    plan: &'a Plan,
    changed: Option<&'a Fields>,
}

impl Cells for LateState<'_> {
    fn cell(&self, field: &str) -> Cell<'_> {
        let value = self.late.values.get(field);
        if self.plan.maker.has(field) {
            return known(value);
        }
        match self.late.operation {
            _ if self.changed.is_some_and(|fields| fields.has(field)) => Cell::Unknown,
            Operation::Create => Cell::Value(value.unwrap_or(&Value::Null)),
            Operation::UpdateOfSome => Cell::Unknown,
            _ => known(value),
        }
    }
}

/// A row that was written, without a value of it: for each field that a list of its entity can be found by, the keyed hash of
/// the field and its value. For a page whose rows came from a replica, which may be behind the commit; and what another
/// member of the cluster can be sent, whose lists are judged by the same function over the hashes.
#[derive(Debug)]
pub(super) struct Print {
    pub(super) entity: u32,
    operation: Operation,
    change: Arc<Change>,
    /// The hash of each field that has one; one that is not here is not known.
    hashes: Vec<(Arc<str>, u64)>,
}

impl Print {
    fn of(entity: u32, late: &Late, fields: &[(Arc<str>, Column)], row: &dyn Cells) -> Self {
        let hash = |(name, column): &(Arc<str>, Column)| {
            let hash = match row.cell(name) {
                Cell::Unknown => return None,
                Cell::Hash(hash) => hash,
                Cell::Value(value) if value.is_null() => NULL_HASH,
                Cell::Value(value) => column.hash(value)?,
            };
            Some((Arc::clone(name), hash))
        };
        Self {
            entity,
            operation: late.operation,
            change: Arc::clone(&late.change),
            hashes: fields.iter().filter_map(hash).collect(),
        }
    }

    pub(super) fn change(&self) -> &Arc<Change> {
        &self.change
    }

    /// What the write may have done to the row in the list of `facet`.
    pub(super) fn stand(&self, facet: &Facet) -> Stand {
        let fields = Fields::of(&self.change, self.operation);
        if self.operation == Operation::Update && !facet.goes_by(fields.names()) {
            return Stand::Out;
        }
        let now = PrintState {
            print: self,
            changed: None,
        };
        let previous = PrintState {
            print: self,
            changed: Some(&fields),
        };
        let was = stand(facet, (self.operation != Operation::Create).then_some(&previous));
        let is = stand(facet, (self.operation != Operation::Delete).then_some(&now));
        match (was, is) {
            (Stand::In, _) | (_, Stand::In) => Stand::In,
            (Stand::Out, Stand::Out) => Stand::Out,
            _ => Stand::Ask,
        }
    }
}

/// The row of a print as it is, or with `changed` as it was before those fields were written.
struct PrintState<'a> {
    print: &'a Print,
    changed: Option<&'a Fields>,
}

impl Cells for PrintState<'_> {
    fn cell(&self, field: &str) -> Cell<'_> {
        if self.print.operation != Operation::Delete && self.changed.is_some_and(|fields| fields.has(field)) {
            return Cell::Unknown;
        }
        let held = self.print.hashes.iter().find(|(name, _)| &**name == field);
        held.map_or(Cell::Unknown, |(_, hash)| Cell::Hash(*hash))
    }
}
