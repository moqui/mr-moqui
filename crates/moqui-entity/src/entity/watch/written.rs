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
//! The rows a transaction writes, as the lists that pages show see them ([`super::lists`]). Of each row the transaction keeps
//! what those lists are judged by: the fields' values as they were before its first write and as they are after the last. At
//! the commit each row is judged once by them. So a row that is made and moved on in one transaction is told of as it is in
//! the end, one that nobody could see at either time is told of to nobody, and a write alone costs no more than what is kept.
//!
//! A writer may have read a row a while before it writes it, when another transaction has changed it since. Such a value is not
//! sure: a list's own condition is judged by it, as its page looks for itself, but not what its user may see.
//!
//! How much judging a commit does is limited, however many lists there are and whatever they look for. Past the limits
//! ([`KEPT_BYTES`], [`STEPS`]) it is not known which lists its rows are of, as for one of very many rows ([`super::note`]).
//! What outlives the transaction (the ring) has hashes alone ([`Print`]).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use moqui_lib::object::Value;

use super::super::value::FieldMap;
use super::answer::{Cell, Judging};
use super::ask::WAITING_ROWS;
use super::column::{Column, NULL_HASH};
use super::facet::{By, Facet, List, Version, Wrote};
use super::index::ByKey;
use super::lists::{Lists, OfEntity};
use super::news::Change;
use super::plan::Plan;

/// The field every update writes.
pub(super) const STAMP: &str = "lastUpdatedStamp";
/// The memory that the values of the rows of one entity may take until the commit of their transaction.
const KEPT_BYTES: usize = 8 * 1_024 * 1_024;
/// A longer value is not kept: what a list says of it is not known.
const VALUE_BYTES: usize = 4 * 1_024;
/// The steps ([`Judging`]) of one commit for the rows of one entity, a few thousandths of a second, and of one row.
const STEPS: usize = 1_000_000;
const ROW_STEPS: usize = 50_000;
/// What it costs to name a row that is to be asked for.
const NAME_STEPS: usize = 16;

/// The row as it was before a write, as far as the write has it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Was<'a> {
    /// The row, read for the write.
    pub(crate) stored: Option<&'a FieldMap>,
    /// What each field set since the value was read held then; none for one that was not read.
    pub(crate) before: Option<&'a BTreeMap<Arc<str>, Option<Value>>>,
    /// The values are the caller's word and no read's: of a row that is deleted only the key is sure.
    pub(crate) unread: bool,
    /// The row was read in the transaction of the write, from the database that is written.
    pub(crate) sure: bool,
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

/// What is known of a field: its value, and whether that is sure; none for one that is not known.
type Known<'a> = Option<(&'a Value, bool)>;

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

    /// The field `name` of the row after the write, which had `values`: all of the row's for one that made it, else those the
    /// write had.
    fn after<'v>(&self, values: &'v FieldMap, name: &str) -> Known<'v> {
        match (self.operation, self.fields) {
            ("create", _) => Some((values.get(name).unwrap_or(&Value::Null), true)),
            // with SQL of its own, which is not known to have written anything but the key
            ("update", None) => None,
            ("update", _) if !self.wrote(name) => values.get(name).map(|value| (value, self.was.sure)),
            _ => values.get(name).map(|value| (value, true)),
        }
    }

    /// So before it.
    fn previous<'v>(&'v self, values: &'v FieldMap, name: &str) -> Known<'v> {
        let sure = self.was.sure;
        match self.operation {
            "update" if !self.wrote(name) => self.after(values, name),
            "update" => self.was.value(name).map(|value| (value, sure)),
            "delete" if !self.was.unread => match self.was.before.and_then(|before| before.get(name)) {
                Some(was) => was.as_ref().map(|value| (value, sure)),
                None => values.get(name).map(|value| (value, sure)),
            },
            _ => None,
        }
    }
}

/// What is kept of a field.
#[derive(Clone, Default)]
struct Held {
    /// None for one that is not known.
    value: Option<Value>,
    sure: bool,
    /// Written, and not known what: by SQL of the application's own, or a value too long to be kept. What a later write read of
    /// it may be from before that.
    lost: bool,
}

impl Held {
    /// The field `name` after `write`, which had `values`.
    fn after(write: &RowWrite<'_>, values: &FieldMap, name: &str) -> Self {
        let mut held = Self::of(write.after(values, name));
        held.lost = held.value.is_none() && write.wrote(name);
        held
    }

    fn of(known: Known<'_>) -> Self {
        match known {
            Some((value, sure)) if size_of(value) <= VALUE_BYTES => Self {
                value: Some(value.clone()),
                sure,
                lost: false,
            },
            _ => Self::default(),
        }
    }

    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.value.as_ref().map_or(0, size_of)
    }
}

fn size_of(value: &Value) -> usize {
    match value {
        Value::String(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        // not compared
        Value::List(_) | Value::Map(_) | Value::Object(_) => usize::MAX,
        _ => 0,
    }
}

/// The fields that the writes of one row wrote.
#[derive(Clone, Debug, Default)]
struct Fields {
    /// Any may be among them.
    any: bool,
    names: Vec<Arc<str>>,
}

impl Fields {
    fn add(&mut self, write: &RowWrite<'_>, change: &Change) {
        let Some(fields) = write.fields.filter(|_| write.operation == "update") else {
            self.any = true;
            return;
        };
        if self.any {
            return;
        }
        for name in &change.fields {
            if !self.names.contains(name) {
                self.names.push(Arc::clone(name));
            }
        }
        // which a change does not name, as every update writes it
        if fields.iter().any(|name| name == STAMP) && !self.names.iter().any(|name| &**name == STAMP) {
            self.names.push(Arc::from(STAMP));
        }
    }

    /// None when any may be among them.
    fn names(&self) -> Option<&[Arc<str>]> {
        (!self.any).then_some(&self.names[..])
    }

    fn has(&self, field: &str) -> bool {
        self.any || self.names.iter().any(|name| &**name == field)
    }
}

/// A row, with what is kept of it.
struct Row {
    /// The transaction made it, or it is there no more.
    made: bool,
    gone: bool,
    fields: Fields,
    change: Arc<Change>,
    /// The values of the key's fields, in their order.
    keys: Vec<Value>,
    /// The fields that lists were judged by as it was first written, sorted, and what each held before and holds now.
    names: Arc<[Arc<str>]>,
    was: Vec<Held>,
    is: Vec<Held>,
}

/// The rows of one entity that a transaction wrote.
#[derive(Default)]
pub(super) struct Written {
    places: ByKey<usize>,
    rows: Vec<Row>,
    bytes: usize,
    /// There was more than is kept.
    is_over: bool,
}

/// Rows that a list may have, if its user may see them, which only the database can say ([`super::ask`]).
pub(super) struct Ask {
    pub(super) facet: Arc<Facet>,
    pub(super) by: By,
    /// The values each is named by, in the order of the fields that are asked for.
    pub(super) rows: Vec<Vec<Value>>,
    pub(super) change: Arc<Change>,
}

/// What a commit says of lists.
#[derive(Default)]
pub(super) struct ListNews {
    /// The lists that are to be told, by their keys, each once.
    pub(super) told: Vec<(u64, Arc<Change>)>,
    pub(super) asks: Vec<Ask>,
    /// The rows written, by hashes, when the ring keeps them.
    pub(super) prints: Vec<Print>,
    /// Rows of lists that nobody is told of: only the database could say that a user may see one, and it cannot be asked.
    pub(super) silent: usize,
    /// It was too much to be judged, from here on: which of the other lists have a row of it is not known.
    pub(super) is_wide: bool,
}

impl Written {
    /// Keep what the lists are judged by of a write of the row with the record key `key` and the values `values`.
    pub(super) fn add(
        &mut self,
        lists: &Lists,
        plan: &Plan,
        key: u64,
        values: &FieldMap,
        write: &RowWrite<'_>,
        change: &Arc<Change>,
    ) {
        if self.is_over {
            return;
        }
        if let Some(row) = self.places.get(&key).and_then(|at| self.rows.get_mut(*at)) {
            let before = row.held_bytes();
            row.write_again(values, write, change);
            self.bytes = (self.bytes + row.held_bytes()).saturating_sub(before);
        } else {
            let names = lists.values(plan.entity).unwrap_or_default();
            let mut keys = Vec::with_capacity(plan.maker.names().len());
            keys.extend(
                plan.maker
                    .names()
                    .map(|name| values.get(name).cloned().unwrap_or(Value::Null)),
            );
            let mut fields = Fields::default();
            fields.add(write, change);
            let row = Row {
                made: write.operation == "create",
                gone: write.operation == "delete",
                fields,
                change: Arc::clone(change),
                was: names
                    .iter()
                    .map(|name| Held::of(write.previous(values, name)))
                    .collect(),
                is: names.iter().map(|name| Held::after(write, values, name)).collect(),
                keys,
                names,
            };
            self.bytes += row.held_bytes();
            self.places.insert(key, self.rows.len());
            self.rows.push(row);
        }
        if self.bytes > KEPT_BYTES {
            *self = Self {
                is_over: true,
                ..Self::default()
            };
        }
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    /// The grounds ([`super::grounds`]) that a row written may be of, so that the database is to be asked again.
    pub(super) fn grounds(&self, lists: &Lists, plan: &Plan) -> Grounds {
        let Some(of) = lists.grounds_of(plan.entity) else {
            return Grounds::Of(Vec::new());
        };
        if self.is_over {
            return Grounds::All;
        }
        let judging = Judging::new(STEPS);
        let mut out: ByKey<Arc<List>> = ByKey::default();
        for row in &self.rows {
            if !row.each_state(plan, |wrote| {
                of.found(wrote, true, &judging, |facet| {
                    let list = &facet.list;
                    if !out.contains_key(&list.key) && facet.judge(wrote, &judging).is_any() {
                        out.insert(list.key, Arc::clone(list));
                    }
                });
                judging.steps() > 0
            }) {
                return Grounds::All;
            }
        }
        Grounds::Of(out.into_values().collect())
    }

    /// What is to be said at the commit.
    pub(super) fn finish(self, lists: &Lists, plan: &Plan) -> ListNews {
        let mut news = ListNews {
            is_wide: self.is_over,
            ..ListNews::default()
        };
        let of = lists.of(plan.entity);
        if lists.keeps_prints() {
            let hashed = of.as_ref().map(|of| of.hashed()).unwrap_or_default();
            let prints = self.rows.iter().map(|row| Print::of(plan, row, &hashed));
            news.prints = prints.collect();
        }
        if let Some(of) = of {
            self.judge(&of, plan, &mut news);
        }
        news
    }

    fn judge(&self, of: &OfEntity, plan: &Plan, news: &mut ListNews) {
        let judging = Judging::new(ROW_STEPS);
        let mut left = STEPS;
        let mut told: ByKey<Arc<Change>> = ByKey::default();
        let mut asks: HashMap<(usize, By), Ask> = HashMap::new();
        for row in &self.rows {
            if left == 0 {
                news.is_wide = true;
                break;
            }
            let steps = left.min(ROW_STEPS);
            judging.set_steps(steps);
            row.each_state(plan, |wrote| {
                of.found(wrote, false, &judging, |facet| {
                    let list = facet.list.key;
                    if told.contains_key(&list) {
                        return;
                    }
                    let verdict = facet.judge(wrote, &judging);
                    if verdict.told {
                        told.insert(list, Arc::clone(&row.change));
                        return;
                    }
                    news.silent += usize::from(verdict.silent);
                    let asked = verdict.ask.into_iter().chain(verdict.ask_joined.then_some(By::Joined));
                    for by in asked {
                        // more of them would not be kept
                        let place = (Arc::as_ptr(facet) as usize, by);
                        let is_full = asks.get(&place).is_some_and(|ask| ask.rows.len() >= WAITING_ROWS);
                        judging.takes(NAME_STEPS);
                        let Some(named) = (!is_full).then(|| row.named(plan, facet, by)).flatten() else {
                            news.silent += 1;
                            continue;
                        };
                        let ask = asks.entry(place).or_insert_with(|| Ask {
                            facet: Arc::clone(facet),
                            by,
                            rows: Vec::new(),
                            change: Arc::clone(&row.change),
                        });
                        ask.rows.push(named);
                    }
                });
                true
            });
            left = left.saturating_sub(steps - judging.steps());
        }
        news.asks = asks
            .into_values()
            .filter(|ask| !told.contains_key(&ask.facet.list.key))
            .collect();
        news.told = told.into_iter().collect();
    }
}

/// See [`Written::grounds`].
pub(super) enum Grounds {
    Of(Vec<Arc<List>>),
    All,
}

impl Row {
    /// About how much memory it takes.
    fn held_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.was.iter().chain(&self.is).map(Held::bytes).sum::<usize>()
    }

    /// Another write of it.
    fn write_again(&mut self, values: &FieldMap, write: &RowWrite<'_>, change: &Arc<Change>) {
        self.gone = write.operation == "delete";
        self.fields.add(write, change);
        self.change = Arc::clone(change);
        for (name, held) in self.names.iter().zip(&mut self.is) {
            // what it has by the write before is surer than what the writer read of it, maybe before that; and where it is not
            // known what that wrote, it is not until the field is written again
            let is_read = write.operation == "update" && write.fields.is_some() && !write.wrote(name);
            if !(is_read && (held.sure || held.lost)) {
                *held = Held::after(write, values, name);
            }
        }
    }

    /// `each` with the row as it was and is, unless nobody else ever saw it. True then, and else what that answers.
    fn each_state(&self, plan: &Plan, each: impl FnOnce(&Wrote<'_>) -> bool) -> bool {
        if self.made && self.gone {
            return true;
        }
        let state = |held| State { row: self, plan, held };
        let (was, is) = (state(&self.was), state(&self.is));
        each(&Wrote {
            was: (!self.made).then_some(&was),
            is: (!self.gone).then_some(&is),
            fields: self.fields.names(),
        })
    }

    /// The values that the database is asked for the row by.
    fn named(&self, plan: &Plan, facet: &Facet, by: By) -> Option<Vec<Value>> {
        let was = State {
            row: self,
            plan,
            held: &self.was,
        };
        let value = |name: &str| match was.cell(name, true) {
            Cell::Value(value) if !value.is_null() => Some(value.clone()),
            _ => None,
        };
        match by {
            By::Key | By::KeySeen => facet.keys.as_ref()?.iter().map(|(name, _)| value(name)).collect(),
            By::Joined => facet.joined_from()?.iter().map(|(_, name)| value(name)).collect(),
        }
    }
}

/// A row at one time.
struct State<'a> {
    row: &'a Row,
    plan: &'a Plan,
    held: &'a [Held],
}

impl Version for State<'_> {
    fn cell(&self, name: &str, sure: bool) -> Cell<'_> {
        if let Some(at) = self.plan.maker.names().position(|key| &**key == name) {
            return self.row.keys.get(at).map_or(Cell::Unknown, Cell::Value);
        }
        let at = self.row.names.binary_search_by(|held| (**held).cmp(name)).ok();
        let held = at.and_then(|at| self.held.get(at)).filter(|held| held.sure || !sure);
        held.and_then(|held| held.value.as_ref())
            .map_or(Cell::Unknown, Cell::Value)
    }
}

/// A row that was written, without a value of it: for each field that a list of its entity can be found by, the keyed hash of
/// the field and its value. For a page whose rows came from a replica, which may be behind the commit; and what another
/// member of the cluster can be sent, whose lists are judged by the same function over the hashes.
#[derive(Debug)]
pub(super) struct Print {
    pub(super) entity: u32,
    made: bool,
    gone: bool,
    fields: Fields,
    change: Arc<Change>,
    /// The hash of each field that has one, with whether it is sure; one that is not here is not known.
    hashes: Vec<(Arc<str>, u64, bool)>,
}

impl Print {
    fn of(plan: &Plan, row: &Row, fields: &[(Arc<str>, Column)]) -> Self {
        let state = State {
            row,
            plan,
            held: if row.gone { &row.was } else { &row.is },
        };
        let hash = |(name, column): &(Arc<str>, Column)| {
            let hash = match state.cell(name, false) {
                Cell::Unknown => return None,
                Cell::Hash(hash) => hash,
                Cell::Value(value) if value.is_null() => NULL_HASH,
                Cell::Value(value) => column.hash(value)?,
            };
            let sure = !matches!(state.cell(name, true), Cell::Unknown);
            Some((Arc::clone(name), hash, sure))
        };
        Self {
            entity: plan.entity,
            made: row.made,
            gone: row.gone,
            fields: row.fields.clone(),
            change: Arc::clone(&row.change),
            hashes: fields.iter().filter_map(hash).collect(),
        }
    }

    pub(super) fn change(&self) -> &Arc<Change> {
        &self.change
    }

    /// Whether those who have the list of `facet` are told of the row.
    pub(super) fn tells(&self, facet: &Facet, judging: &Judging) -> bool {
        let state = |before| PrintState { print: self, before };
        let (was, is) = (state(true), state(false));
        let row = Wrote {
            was: (!self.made).then_some(&was),
            is: (!self.gone).then_some(&is),
            fields: self.fields.names(),
        };
        let is_update = !self.made && !self.gone;
        (!is_update || facet.goes_by(row.fields)) && facet.judge(&row, judging).told
    }
}

/// The row of a print as it is, or as it was before.
struct PrintState<'a> {
    print: &'a Print,
    before: bool,
}

impl Version for PrintState<'_> {
    fn cell(&self, name: &str, sure: bool) -> Cell<'_> {
        if self.before && !self.print.gone && self.print.fields.has(name) {
            return Cell::Unknown;
        }
        let held = self.print.hashes.iter().find(|(held, _, _)| &**held == name);
        held.filter(|(_, _, is_sure)| *is_sure || !sure)
            .map_or(Cell::Unknown, |(_, hash, _)| Cell::Hash(*hash))
    }
}
