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
//! The rows of a list that came again: what was typed in a row, or in a dialog of it, goes with the row's record, wherever
//! the row is now, as in the browser (`WebrootWatch.js`, `rowKey`). A row's fields are named by its place on the page where
//! the list has no `id-field`, so another one deleted, a sort or a page turned would leave the text in another record. What
//! was typed in one that is not shown any more is kept apart, for when it is, and is an unsaved edit until then.
//!
//! Which row is a record's is said by the list's key fields where it names them, else by the values the row posts. Where
//! others changed one of these, or rows post the same, what is left must say it beyond doubt: text put apart is told to the
//! user, and text in another record would be saved there.
//!
//! The list's cursor goes with its record too, as does the highlight of a board, a calendar or another view of the rows, so
//! that the next key acts on what the user has chosen; when the record is gone they stay at their place. The rows marked are
//! known by their ids, and the mark of one that is gone goes with it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::shell::MenuAct;
use super::{Overlay, Session};
use crate::forms::{FormInfo, Index, Scope};
use crate::model::{Cell, ListRow, Node, Widget};
use crate::state::{Purpose, Then};

/// What a row's record is known by, or an entry's of a `section-iterate`: what it repeats is as a row of a list here, under the
/// name it shares ([`Index::repeats`]), and the lists in its entries are one list ([`Index::repeated_lists`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Record {
    /// The values its forms post that they do not show, but those that are the screen's own, which all rows have.
    posted: BTreeMap<String, String>,
    /// Those of them that are the record's key, where the list says so.
    key: BTreeMap<String, String>,
    /// What its cells say, which tells rows apart that post the same.
    shown: Vec<String>,
    /// Nothing says which of the values are the key: it is the record that posts all of them. So for what a `section-iterate`
    /// repeats, whose screen names no key fields, and a list in it names what is a key in that one list.
    by_all: bool,
}

impl Record {
    fn of(index: &Index, list: &str, at: usize, screen: &BTreeMap<String, String>) -> Option<Self> {
        if let Some(id) = repeat_of(index, list, at) {
            return Some(Self::of_repeat(index, id, screen));
        }
        let in_entry = index.repeated_lists.contains_key(list);
        let (list, at) = own_row(index, list, at);
        let info = index.lists.get(list)?;
        let row = info.rows.get(at)?;
        let has_id = !row.id.is_empty() && row.id != at.to_string();
        if has_id && !in_entry {
            let id = BTreeMap::from([("id".to_string(), row.id.clone())]);
            return Some(Self {
                key: id.clone(),
                posted: id,
                ..Self::default()
            });
        }
        let mut posted = BTreeMap::new();
        for hidden in &row.hidden {
            posted.insert(bare(&hidden.name, at, info.multi), hidden.value.clone());
        }
        let named = |name: &String| posted.get(name).map(|value| (name.clone(), value.clone()));
        let mut key: BTreeMap<String, String> = info.key_fields.iter().filter_map(named).collect();
        if in_entry {
            key.clear();
            let mut all = Self {
                posted,
                ..Self::default()
            };
            if has_id {
                all.posts("id", &row.id);
            }
            all.leads_to(&info.transition_url);
            info.hidden
                .iter()
                .for_each(|hidden| all.posts(&hidden.name, &hidden.value));
            for node in row.cells.iter().flat_map(Cell::nodes) {
                match node {
                    Node::Field { name, w, .. } if matches!(w, Widget::Editable { .. }) => all.says(name, w),
                    _ => {}
                }
            }
            posted = all.posted;
        }
        for (number, id) in dialogs_of(index, list, at).iter().enumerate() {
            // the body of one that loads it says nothing of the row it is shown in
            if let Some(url) = index.dynamic.get(id).map(|info| &info.url) {
                posted.insert(format!("{number}.url"), url.clone());
                continue;
            }
            let scope = Scope::Dialog(id.clone());
            let within = index.order.iter().filter(|item| item.scope == scope);
            let nodes: BTreeSet<&String> = within.map(|item| &item.node).collect();
            let has_one = |form: &&FormInfo| form.fields.iter().any(|field| nodes.contains(field));
            for form in index.forms.values().filter(has_one) {
                for (name, value) in &form.hidden {
                    posted.insert(format!("{number}.{name}"), value.clone());
                }
                for field in form.fields.iter().filter_map(|id| index.fields.get(id)) {
                    if let Widget::Hidden { value } = &field.widget {
                        posted.insert(format!("{number}.{}", field.name), value.clone());
                    }
                }
            }
        }
        posted.retain(|name, value| !value.is_empty() && !is_passing(name) && screen.get(name) != Some(value));
        let mut shown = Vec::new();
        for cell in &row.cells {
            texts_of(cell, &mut shown);
        }
        Some(Self {
            posted,
            key,
            shown,
            by_all: in_entry,
        })
    }

    /// The entry that a repeated dialog or form is of: what its forms post and its links lead to.
    fn of_repeat(index: &Index, id: &String, screen: &BTreeMap<String, String>) -> Self {
        let mut record = Self::default();
        record.shown.extend(index.dialogs.get(id).cloned());
        // the body that it loads says nothing more
        if let Some(info) = index.dynamic.get(id) {
            record.leads_to(&info.url);
            return record.settle(screen);
        }
        let scope = Scope::Dialog(id.clone());
        let within = index.order.iter().filter(|item| item.scope == scope);
        let nodes: BTreeSet<&String> = within.map(|item| &item.node).collect();
        let mut fields: BTreeSet<&String> = nodes.iter().copied().chain([id]).collect();
        let is_its = |form: &&FormInfo| form.id == *id || form.fields.iter().any(|field| nodes.contains(field));
        for form in index.forms.values().filter(is_its) {
            record.leads_to(&form.transition_url);
            for (name, value) in &form.hidden {
                record.posts(name, value);
            }
            fields.extend(&form.fields);
        }
        for field in fields.into_iter().filter_map(|field| index.fields.get(field)) {
            record.says(&field.name, &field.widget);
        }
        for link in nodes.iter().filter_map(|node| index.links.get(*node)) {
            record.leads_to(&link.url);
        }
        record.settle(screen)
    }

    fn of_link(index: &Index, id: &str, screen: &BTreeMap<String, String>) -> Self {
        let mut record = Self::default();
        if let Some(link) = index.links.get(id) {
            record.leads_to(&link.url);
            record.shown = vec![link.text.clone(), link.confirm.clone()];
        }
        record.settle(screen)
    }

    /// What a field that is not typed in posts, and what another one shows as the page comes.
    fn says(&mut self, name: &str, widget: &Widget) {
        match widget {
            Widget::Hidden { value } => self.posts(name, value),
            Widget::Display { value: Some(value), .. } if is_id(name) || is_like_a_key(name) => self.posts(name, value),
            Widget::Editable { url, parameters, .. } => {
                self.leads_to(url);
                parameters.iter().for_each(|(name, value)| self.posts(name, value));
            }
            Widget::Submit { .. } | Widget::Reset { .. } => {}
            _ => self.shown.push(widget.value().to_string()),
        }
    }

    /// One more value under a name; the forms and links of one entry may each have their own.
    fn posts(&mut self, name: &str, value: &str) {
        let known = self.posted.entry(name.to_string()).or_default();
        if !known.split('\n').any(|one| one == value) {
            known.push('\n');
            known.push_str(value);
        }
    }

    fn leads_to(&mut self, url: &str) {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        self.posts("/", path);
        for (name, value) in crate::nav::query_parameters(query) {
            self.posts(&name, &value);
        }
    }

    /// Without what says nothing of the record.
    fn settle(mut self, screen: &BTreeMap<String, String>) -> Self {
        for value in self.posted.values_mut() {
            // in one order, as that of the forms and links is by their ids
            let mut each: Vec<&str> = value.split('\n').filter(|one| !one.is_empty()).collect();
            each.sort_unstable();
            *value = each.join("\n");
        }
        self.posted
            .retain(|name, value| !value.is_empty() && !is_passing(name) && screen.get(name) != Some(value));
        self.shown.sort_unstable();
        self.by_all = true;
        self
    }

    /// The row of `now` with this record, which was at `at` among the rows `before`. None when it is not there, or that
    /// cannot be said for sure.
    fn find(&self, at: Option<usize>, before: &[Self], now: &[Self]) -> Option<usize> {
        if self.by_all {
            return self.find_by_all(at, before, now, is_status);
        }
        let has_key = !self.key.is_empty();
        let posts_the_same = |row: &Self| {
            if has_key {
                row.key == self.key
            } else {
                row.posted == self.posted
            }
        };
        let there = places(now, posts_the_same);
        if there.is_empty() {
            return if has_key { None } else { self.find_changed(before, now) };
        }
        let says_which = has_key || !self.posted.is_empty();
        if says_which && there.len() == 1 && places(before, posts_the_same).len() <= 1 {
            return Some(there[0]);
        }
        let is_like = |row: &Self| posts_the_same(row) && row.shown == self.shown;
        let there = places(now, is_like);
        if there.len() == 1 && places(before, is_like).len() == 1 {
            return Some(there[0]);
        }
        // one that cannot be told from another stays where it is while nothing says that the rows are others
        at.filter(|at| before.len() == now.len() && now.get(*at).is_some_and(is_like))
    }

    /// The one of `now` that posts all that this one did, but for a value that `may_change` in a record with an id of its own.
    /// `at` when `now` is what `before` was.
    fn find_by_all(
        &self,
        at: Option<usize>,
        before: &[Self],
        now: &[Self],
        may_change: impl Fn(&str) -> bool,
    ) -> Option<usize> {
        let only = |which: &dyn Fn(&Self) -> bool| {
            let there = places(now, which);
            (there.len() == 1 && places(before, which).len() == 1).then(|| there[0])
        };
        // where all of them go to says nothing of one
        let says_which = self.posted.keys().any(|name| name != "/");
        let same = || only(&|row| row.posted == self.posted);
        let alike = || only(&|row| row.posted == self.posted && row.shown == self.shown);
        let steady = |row: &Self| -> Vec<(String, String)> {
            let kept = row.posted.iter().filter(|(name, _)| !may_change(name));
            kept.map(|(name, value)| (name.clone(), value.clone())).collect()
        };
        let own_id = |(name, value): &(String, String)| {
            is_id(name) && places(before, |row| row.posted.get(name) == Some(value)).len() == 1
        };
        let changed = || {
            let own = steady(self);
            own.iter()
                .any(own_id)
                .then(|| only(&|row| steady(row) == own))
                .flatten()
        };
        let found = says_which.then(same).flatten().or_else(alike);
        found.or_else(|| at.filter(|_| before == now)).or_else(changed)
    }

    /// The row whose posted values are not all what they were, as another changed one.
    fn find_changed(&self, before: &[Self], now: &[Self]) -> Option<usize> {
        let names = || self.posted.keys().filter(|name| !is_state(name));
        let has = |row: &Self, name: &str| row.posted.get(name) == self.posted.get(name);
        let own = |name: &&String| places(before, |row| has(row, name)).len() <= 1;
        // of a row that was alone nothing says which of the values are its own: then all are taken for it
        let mut says: Vec<&String> = names().collect();
        if before.len() > 1 {
            says = names().filter(own).collect();
            if says.iter().any(|name| is_id(name)) {
                // with those that others have too: an item is of its order, and is one of it
                says = names().filter(|name| is_id(name)).collect();
            }
        }
        let there = places(now, |row| says.iter().all(|name| has(row, name)));
        (!says.is_empty() && there.len() == 1).then(|| there[0])
    }
}

/// Where among `rows` those are that `which` picks.
fn places(rows: &[Record], which: impl Fn(&Record) -> bool) -> Vec<usize> {
    (0..rows.len()).filter(|at| which(&rows[*at])).collect()
}

/// The texts of a cell, but the values of its fields.
fn texts_of(cell: &Cell, texts: &mut Vec<String>) {
    match cell {
        Cell::Text(text) => texts.push(text.clone()),
        Cell::Stack(cells) => cells.iter().for_each(|cell| texts_of(cell, texts)),
        Cell::Node(node) => match &**node {
            Node::Text { text, .. } | Node::Link { text, .. } => texts.push(text.clone()),
            _ => {}
        },
    }
}

/// Whether a value names a record, and not something of it.
fn is_id(name: &str) -> bool {
    name.ends_with("Id") || name.ends_with("fromDate")
}

/// Whether a value is the state or the choice of a kind, which others change in a record that stays the same.
fn is_state(name: &str) -> bool {
    let name = name.rsplit('.').next().unwrap_or(name);
    name == "statusId" || name.ends_with("StatusId") || name.ends_with("EnumId")
}

/// Whether a value is the state of a record, which others change.
fn is_status(name: &str) -> bool {
    name == "statusId" || name.ends_with("StatusId")
}

/// Whether a value that is no id may still say which record it is, by its name.
fn is_like_a_key(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let parts = [
        "code", "date", "enum", "file", "index", "item", "key", "line", "name", "num", "part", "path", "pos", "row",
        "seq", "type",
    ];
    name == "/" || name == "id" || parts.iter().any(|part| name.contains(part))
}

/// Whether a value may be another one on the same button or link: what it does next.
fn is_of_act(name: &str) -> bool {
    is_status(name) || !(is_id(name) || is_like_a_key(name))
}

/// A name in a row of a form with all rows, without the row's number.
fn bare(name: &str, at: usize, multi: bool) -> String {
    let own = name.strip_suffix(&format!("_{at}")).filter(|_| multi);
    own.unwrap_or(name).to_string()
}

/// Whether a value says nothing of the record: a stamp, a key made for one save, where the list is.
fn is_passing(name: &str) -> bool {
    let name = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
    name.ends_with("stamp")
        || name.ends_with("version")
        || name.ends_with("revision")
        || name.contains("operationkey")
        || name.starts_with("moqui")
        || name.starts_with('_')
        || name == "pageindex"
        || name == "orderbyfield"
}

/// The list and the row of it that are meant: the lists that a `section-iterate` repeats are one, with the rows of each after
/// those of the one before.
fn own_row<'a>(index: &'a Index, name: &'a str, at: usize) -> (&'a str, usize) {
    let mut left = at;
    for id in index.repeated_lists.get(name).into_iter().flatten() {
        let count = index.lists.get(id).map_or(0, |list| list.rows.len());
        if left < count {
            return (id, left);
        }
        left -= count;
    }
    (name, at)
}

fn dialogs_of<'a>(index: &'a Index, list: &str, at: usize) -> &'a [String] {
    if let Some(id) = repeat_of(index, list, at) {
        let is_dialog = index.dialogs.contains_key(id);
        return if is_dialog { std::slice::from_ref(id) } else { &[] };
    }
    let (list, at) = own_row(index, list, at);
    index
        .row_dialogs
        .get(&(list.to_string(), at))
        .map_or(&[], Vec::as_slice)
}

/// The fields of a row and of its dialogs, each by a name that is the same in every row.
fn fields_of(index: &Index, name: &str, at: usize) -> BTreeMap<String, String> {
    let repeat = repeat_of(index, name, at);
    let dialogs = dialogs_of(index, name, at);
    let (list, at) = own_row(index, name, at);
    let multi = index.lists.get(list).is_some_and(|list| list.multi);
    let own = if let Some(id) = repeat {
        let form = index.forms.get(id).map(|form| form.fields.clone());
        form.or_else(|| index.fields.contains_key(id).then(|| vec![id.clone()]))
    } else {
        index.rows.get(&(list.to_string(), at)).map(|row| row.fields.clone())
    };
    let mut places = vec![own.unwrap_or_default()];
    for id in dialogs {
        let mut seen = BTreeSet::new();
        let within = index
            .order
            .iter()
            .filter(|item| item.scope == Scope::Dialog(id.clone()));
        let nodes = within.map(|item| item.node.clone());
        places.push(nodes.filter(|node| seen.insert(node.clone())).collect());
    }
    let mut out = BTreeMap::new();
    for (place, ids) in places.into_iter().enumerate() {
        for id in ids {
            let Some(field) = index.fields.get(&id) else { continue };
            let name = format!("{place}.{}", bare(&field.name, at, multi));
            let number = (0..).find(|number| !out.contains_key(&format!("{name}.{number}")));
            out.insert(format!("{name}.{}", number.unwrap_or(0)), id);
        }
    }
    out
}

/// The dialog, the form or the value to edit of an entry of a `section-iterate`.
fn repeat_of<'a>(index: &'a Index, name: &str, at: usize) -> Option<&'a String> {
    index.repeats.get(name)?.get(at)
}

/// Where the record of the row or the entry at `at` is now. An entry that cannot be told from another is not taken for it, but
/// where all of them are what they were.
fn place_of(index: &Index, list: &str, at: usize, was: &[Record], now: &[Record]) -> Option<usize> {
    let is_repeat = index.repeats.contains_key(list) || index.repeated_lists.contains_key(list);
    was[at].find((!is_repeat || was == now).then_some(at), was, now)
}

/// The names by which rows are looked for: the lists, those in entries as one, and what entries have of their own.
fn names_of(index: &Index) -> impl Iterator<Item = &String> {
    let in_entry = |id: &&String| index.repeated_lists.values().any(|ids| ids.contains(id));
    let lists = index.lists.keys().filter(move |id| !in_entry(id));
    lists.chain(index.repeated_lists.keys()).chain(index.repeats.keys())
}

/// The dialogs of a row, which may be those of entries in it: what each is known by.
fn dialogs_in(index: &Index, list: &str, at: usize, screen: &BTreeMap<String, String>) -> Vec<Record> {
    let ids = dialogs_of(index, list, at).iter();
    ids.map(|id| Record::of_repeat(index, id, screen)).collect()
}

/// Which of the dialogs `now` in a row is the one at `number` among those `before`.
fn dialog_now(number: usize, before: &[Record], now: &[Record]) -> Option<usize> {
    before.get(number)?.find((before == now).then_some(number), before, now)
}

/// A field's name in a row ([`fields_of`]) as the dialog it is in is numbered now; None when that is gone.
fn field_now(field: &str, before: &[Record], now: &[Record]) -> Option<String> {
    let (place, name) = field.split_once('.')?;
    match place.parse::<usize>().ok()?.checked_sub(1) {
        None => Some(field.to_string()),
        Some(number) => Some(format!("{}.{name}", dialog_now(number, before, now)? + 1)),
    }
}

/// A row of a list that came again: the list, where the row was and among which, and where it is now.
type Move<'a> = (&'a String, usize, Arc<[Record]>, Option<usize>);

/// A field with text typed in a row that is not shown now.
#[derive(Clone, Debug)]
pub(super) struct Apart {
    list: String,
    record: Record,
    /// The rows it was among.
    among: Arc<[Record]>,
    /// Which of the row's fields it is ([`fields_of`]).
    field: String,
    /// The row's dialogs, of which the field may be in one.
    dialogs: Arc<[Record]>,
}

impl Session {
    /// The lists came again, `before` being what was on screen: the edits, the row's editor and its open dialogs go with
    /// their records, and the cursor.
    pub(super) fn follow_rows(&mut self, before: &Index) {
        self.close_questions(before);
        let on = self.focus_id().split('#').next().unwrap_or_default().to_string();
        self.follow_cursors(before);
        let dirty: BTreeSet<String> = self
            .edits
            .dirty_keys()
            .map(|key| key.split('#').next().unwrap_or(key).to_string())
            .collect();
        self.rows_apart.retain(|key, _| dirty.contains(key));
        let mut moves: Vec<Move<'_>> = Vec::new();
        let mut dialogs = BTreeMap::new();
        for list in names_of(before) {
            let is_repeat = before.repeats.contains_key(list);
            let rows: Vec<usize> = (0..count_of(before, list))
                .filter(|at| {
                    let is_open = |overlay: &Overlay| match overlay {
                        Overlay::Row(id, row) => (id.as_str(), *row) == own_row(before, list, *at),
                        Overlay::Dialog(id) => dialogs_of(before, list, *at).contains(id),
                        _ => false,
                    };
                    self.overlays.iter().any(is_open)
                        || fields_of(before, list, *at)
                            .values()
                            .any(|id| dirty.contains(id) || (is_repeat && *id == on))
                        || (is_repeat && dialogs_of(before, list, *at).contains(&on))
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            let was: Arc<[Record]> = records_of(before, list, self.parameters()).into();
            let now = records_of(&self.index, list, self.parameters());
            let places: BTreeMap<usize, Option<usize>> = rows
                .into_iter()
                .map(|at| (at, place_of(before, list, at, &was, &now)))
                .collect();
            for (at, to) in &places {
                let ids = to.map(|to| dialogs_of(&self.index, list, to)).unwrap_or_default();
                let own = self.dialogs_were_and_are(before, list, *at, *to);
                for (number, id) in dialogs_of(before, list, *at).iter().enumerate() {
                    let to = if is_repeat {
                        Some(0)
                    } else {
                        dialog_now(number, &own.0, &own.1)
                    };
                    dialogs.insert(id.clone(), to.and_then(|to| ids.get(to)).cloned());
                }
            }
            let row_now = |id: &str, row: usize| {
                let (_, to) = places.iter().find(|(at, _)| own_row(before, list, **at) == (id, row))?;
                Some(to.map(|to| own_row(&self.index, list, to)))
            };
            let mut open_rows = Vec::new();
            for overlay in &self.overlays {
                open_rows.push(match overlay {
                    Overlay::Row(id, row) => row_now(id, *row).map(|to| to.map(|(id, row)| (id.to_string(), row))),
                    _ => None,
                });
            }
            let mut open_rows = open_rows.into_iter();
            self.overlays.retain_mut(|overlay| match open_rows.next().flatten() {
                Some(Some((id, row))) => {
                    *overlay = Overlay::Row(id, row);
                    true
                }
                Some(None) => false,
                None => true,
            });
            moves.extend(places.into_iter().map(|(at, to)| (list, at, Arc::clone(&was), to)));
        }
        self.follow_dialogs(&dialogs);
        self.follow_entry(before, &on, &dialogs, &moves);
        let mut keys = BTreeMap::new();
        let mut gone = Vec::new();
        for (list, at, among, to) in moves {
            let there = to.map(|to| fields_of(&self.index, list, to)).unwrap_or_default();
            let is_repeat = before.repeats.contains_key(list);
            let (own, own_now) = self.dialogs_were_and_are(before, list, at, to);
            for (field, id) in fields_of(before, list, at) {
                if !dirty.contains(&id) {
                    continue;
                }
                let place = if is_repeat {
                    Some(field.clone())
                } else {
                    field_now(&field, &own, &own_now)
                };
                if let Some(new) = place.and_then(|field| there.get(&field)) {
                    keys.insert(id, new.clone());
                    continue;
                }
                // of no screen's id, and another for each
                let number = (0..).find(|number| !self.rows_apart.contains_key(&format!("\u{1}{number}")));
                let key = format!("\u{1}{}", number.unwrap_or(0));
                gone.extend(before.fields.get(&id).cloned());
                let apart = Apart {
                    list: list.clone(),
                    record: among[at].clone(),
                    among: Arc::clone(&among),
                    field,
                    dialogs: own.clone().into(),
                };
                self.rows_apart.insert(key.clone(), apart);
                keys.insert(id, key);
            }
        }
        let back: Vec<(String, String)> = self
            .rows_apart
            .iter()
            .filter(|(key, _)| dirty.contains(*key))
            .filter_map(|(key, apart)| {
                let now = records_of(&self.index, &apart.list, self.parameters());
                let at = apart.record.find(None, &apart.among, &now)?;
                let field = if self.index.repeats.contains_key(&apart.list) {
                    apart.field.clone()
                } else {
                    let own = dialogs_in(&self.index, &apart.list, at, self.parameters());
                    field_now(&apart.field, &apart.dialogs, &own)?
                };
                let id = fields_of(&self.index, &apart.list, at).remove(&field)?;
                Some((key.clone(), id))
            })
            .collect();
        for (key, id) in back {
            // what was typed there since is the later one: the other stays apart, as the user was told
            if keys.values().any(|to| *to == id) {
                continue;
            }
            self.rows_apart.remove(&key);
            keys.insert(key, id);
        }
        keys.retain(|from, to| from != to);
        if keys.is_empty() {
            return;
        }
        let texts: Vec<String> = gone
            .iter()
            .map(|field| {
                let title = if field.title.is_empty() {
                    &field.name
                } else {
                    &field.title
                };
                format!("{title} {}", self.edits.get(&field.id))
            })
            .collect();
        self.edits.rename(&keys);
        // the place in a text goes with it
        let ids: Vec<(String, String)> = keys.iter().map(|(from, to)| (from.clone(), to.clone())).collect();
        let places: Vec<_> = ids.iter().map(|(from, _)| self.cursors.remove(from)).collect();
        for id in keys.keys().chain(keys.values()) {
            self.cursors.remove(id);
            self.field_edits.remove(id);
        }
        for ((_, to), place) in ids.into_iter().zip(places) {
            self.cursors.extend(place.map(|place| (to, place)));
        }
        if !texts.is_empty() {
            let text = texts.join(", ");
            self.set_message(
                format!("Typed in a row that is not shown now, and kept while you stay here: {text}"),
                true,
            );
        }
    }

    /// The cursors and the marks of the lists go with their records, and the highlights of their other views. Not where other
    /// rows were asked for: the cursor is where the page or the order asked for puts it, and marks last over pages.
    fn follow_cursors(&mut self, before: &Index) {
        for (id, info) in &before.components {
            let now = self.index.components.get(id).filter(|now| now.name == info.name);
            let Some((now, state)) = now.zip(self.components.get_mut(id)) else {
                continue;
            };
            let component = crate::components::find(&now.name).filter(|_| now.props != info.props);
            if let Some(component) = component {
                let was = component.items(&info.props, state);
                crate::components::follow_item(component, &was, &now.props, state);
            }
        }
        if self.other_rows {
            return;
        }
        let on = self.focus_id().to_string();
        let mut cursors = Vec::new();
        for name in names_of(before).filter(|name| !before.repeats.contains_key(*name)) {
            if let Some(ids) = before.repeated_lists.get(name) {
                self.follow_lists(before, name, ids, &mut cursors);
                continue;
            }
            let Some((was, now)) = before.lists.get(name).zip(self.index.lists.get(name)) else {
                continue;
            };
            if let Some(marked) = self
                .selected
                .get_mut(name)
                .filter(|_| was.paging.size == now.paging.size)
            {
                let has = |rows: &[ListRow], id: &String| rows.iter().any(|row| id == row.mark());
                marked.retain(|id| has(&now.rows, id) || !has(&was.rows, id));
            }
            // one the user has not been in is at its start
            let at = self.rows.get(name).copied();
            let Some(at) = at.or_else(|| (on == *name || !self.overlays.is_empty()).then_some(0)) else {
                continue;
            };
            if at >= was.rows.len() || was.rows == now.rows {
                continue;
            }
            let was = records_of(before, name, self.parameters());
            let now = records_of(&self.index, name, self.parameters());
            if let Some(to) = was[at].find(Some(at), &was, &now) {
                cursors.push((name.clone(), to));
            }
        }
        self.rows.extend(cursors);
    }

    /// The same for the lists in the entries of a `section-iterate`, which have the number of their entry and may be of another now:
    /// `ids` were theirs. What is marked goes too, and the focus of a list that is in another entry.
    fn follow_lists(&mut self, before: &Index, name: &str, ids: &[String], cursors: &mut Vec<(String, usize)>) {
        let was = records_of(before, name, self.parameters());
        let now = records_of(&self.index, name, self.parameters());
        if was == now {
            return;
        }
        let on = self.focus_id().to_string();
        let at_rows: Vec<Option<usize>> = ids.iter().map(|id| self.rows.remove(id)).collect();
        let marks: Vec<_> = ids.iter().map(|id| self.selected.remove(id)).collect();
        let mut start = 0;
        for ((id, at), marked) in ids.iter().zip(at_rows).zip(marks) {
            let Some(list) = before.lists.get(id) else { continue };
            let to = |at: usize| {
                let to = place_of(before, name, start + at, &was, &now)?;
                let (id, row) = own_row(&self.index, name, to);
                Some((id.to_string(), row))
            };
            let at = at
                .or_else(|| (on == *id).then_some(0))
                .filter(|at| *at < list.rows.len());
            let place = at.and_then(to);
            let is_marked = |row: &ListRow| marked.as_ref().is_some_and(|marked| marked.contains(row.mark()));
            let marks_now: Vec<(String, usize)> = (0..list.rows.len())
                .filter(|at| is_marked(&list.rows[*at]))
                .filter_map(to)
                .collect();
            for (id, row) in marks_now {
                if let Some(row) = self.index.lists.get(&id).and_then(|list| list.rows.get(row)) {
                    self.selected.entry(id).or_default().insert(row.mark().clone());
                }
            }
            if let Some((to, row)) = place {
                if on == *id && to != *id {
                    if let Some(item) = self.focus.get_mut(self.focus_at) {
                        item.key.clone_from(&to);
                    }
                }
                cursors.push((to, row));
            }
            start += list.rows.len();
        }
    }

    /// The dialogs of a row before, and of the row where its record is now.
    fn dialogs_were_and_are(
        &self,
        before: &Index,
        list: &str,
        at: usize,
        to: Option<usize>,
    ) -> (Vec<Record>, Vec<Record>) {
        let now = to.map(|to| dialogs_in(&self.index, list, to, self.parameters()));
        (dialogs_in(before, list, at, self.parameters()), now.unwrap_or_default())
    }

    /// The focus goes with its row, or its entry of a `section-iterate`, and to no other's: `on` is the node that has it. A button
    /// or a link of an entry may say another thing to do now than before, as Go on where Pause was.
    fn follow_entry(
        &mut self,
        before: &Index,
        on: &str,
        dialogs: &BTreeMap<String, Option<String>>,
        moves: &[Move<'_>],
    ) {
        let to = if let Some(name) = name_of_link(before, on) {
            self.link_now(before, name, on, is_of_act)
        } else {
            let of = |name: &&String, at: usize| {
                let field = fields_of(before, name, at).into_iter().find(|(_, id)| id == on);
                field.map(|(field, _)| field).or_else(|| {
                    let is_dialog = dialogs_of(before, name, at).iter().any(|id| id == on);
                    is_dialog.then(String::new)
                })
            };
            let mut entries = before
                .repeats
                .iter()
                .flat_map(|(name, ids)| (0..ids.len()).map(move |at| (name, at)));
            if let Some((name, at, field)) = entries.find_map(|(name, at)| Some((name, at, of(&name, at)?))) {
                let was = records_of(before, name, self.parameters());
                let now = records_of(&self.index, name, self.parameters());
                let place = was[at].find_by_all(Some(at), &was, &now, is_of_act);
                place.and_then(|to| {
                    if field.is_empty() {
                        return dialogs_of(&self.index, name, to).first().cloned();
                    }
                    fields_of(&self.index, name, to).remove(&field)
                })
            } else if let Some(to) = dialogs.get(on) {
                to.clone()
            } else {
                let mut fields = moves.iter().filter_map(|(name, at, _, to)| {
                    let was = fields_of(before, name, *at);
                    let (field, _) = was.iter().find(|(_, id)| *id == on)?;
                    let (own, own_now) = self.dialogs_were_and_are(before, name, *at, *to);
                    let there = to.map(|to| fields_of(&self.index, name, to)).unwrap_or_default();
                    Some(field_now(field, &own, &own_now).and_then(|field| there.get(&field).cloned()))
                });
                let Some(to) = fields.next() else {
                    return;
                };
                to
            }
        };
        if to.as_deref() == Some(on) {
            return;
        }
        if let Some(item) = self.focus.get_mut(self.focus_at) {
            item.key = to.map_or_else(String::new, |to| item.key.replacen(on, &to, 1));
        }
    }

    /// The id that a repeated link has now, `name` being what it shares with the others; None when it is gone, or that cannot be
    /// said.
    fn link_now(&self, before: &Index, name: &str, id: &str, may_change: impl Fn(&str) -> bool) -> Option<String> {
        let ids = before.repeated_links.get(name)?;
        let at = ids.iter().position(|one| one == id)?;
        let none = Vec::new();
        let ids_now = self.index.repeated_links.get(name).unwrap_or(&none);
        let of = |index: &Index, ids: &[String]| -> Vec<Record> {
            ids.iter()
                .map(|id| Record::of_link(index, id, self.parameters()))
                .collect()
        };
        let (was, now) = (of(before, ids), of(&self.index, ids_now));
        let to = was[at].find_by_all(Some(at), &was, &now, may_change)?;
        ids_now.get(to).cloned()
    }

    /// Close the questions, menus and lists of choices that are open over the screen when what they were opened for has another
    /// place now: they know it by its id, which may be another record's.
    fn close_questions(&mut self, before: &Index) {
        let is_other = |id: &str| {
            let id = id.split('#').next().unwrap_or(id);
            if let Some(name) = name_of_link(before, id) {
                return self.link_now(before, name, id, is_status).as_deref() != Some(id);
            }
            // of a link in a row's dialog
            let within = before.order.iter().find(|item| item.node == id).map(|item| &item.scope);
            names_of(before).any(|list| {
                let is_it = |dialog: &String| dialog == id || matches!(within, Some(Scope::Dialog(of)) if of == dialog);
                let has = |at: &usize| {
                    dialogs_of(before, list, *at).iter().any(is_it)
                        || fields_of(before, list, *at).values().any(|field| field == id)
                };
                let Some(at) = (0..count_of(before, list)).find(has) else {
                    return false;
                };
                let was = records_of(before, list, self.parameters());
                let now = records_of(&self.index, list, self.parameters());
                if place_of(before, list, at, &was, &now) != Some(at) {
                    return true;
                }
                // in a dialog that is not the row's only one
                let (own, own_now) = self.dialogs_were_and_are(before, list, at, Some(at));
                let number = dialogs_of(before, list, at).iter().position(is_it);
                number.is_some_and(|number| {
                    !before.repeats.contains_key(list) && dialog_now(number, &own, &own_now) != Some(number)
                })
            })
        };
        let is_meant = |overlay: &Overlay| match overlay {
            Overlay::Confirm(confirm) => match (&confirm.then, &confirm.kind) {
                (Then::FollowLink(id) | Then::Submit(id), _) => !is_other(id),
                (Then::Save(save), _) => !save.pressed.as_ref().is_some_and(|id| is_other(id)),
                _ => true,
            },
            Overlay::Menu(menu) => menu.items.iter().all(|item| match &item.act {
                MenuAct::Link(id) | MenuAct::Dialog(id) => !is_other(id),
                _ => true,
            }),
            Overlay::DropDown(drop) => !is_other(&drop.field),
            Overlay::Picker(picker) => !is_other(&picker.key),
            Overlay::Editor(editor) => !is_other(&editor.field),
            _ => true,
        };
        let stay: Vec<bool> = self.overlays.iter().map(is_meant).collect();
        if stay.contains(&false) {
            let mut stay = stay.into_iter();
            self.overlays.retain(|_| stay.next().unwrap_or(true));
        }
    }

    /// The dialogs of rows have these ids now; one of a row that is gone is closed.
    fn follow_dialogs(&mut self, dialogs: &BTreeMap<String, Option<String>>) {
        let moved: BTreeMap<&String, &Option<String>> =
            dialogs.iter().filter(|(from, to)| Some(*from) != to.as_ref()).collect();
        if moved.is_empty() {
            return;
        }
        self.overlays.retain_mut(|overlay| match overlay {
            Overlay::Dialog(id) => match moved.get(id) {
                Some(Some(to)) => {
                    id.clone_from(to);
                    true
                }
                Some(None) => false,
                None => true,
            },
            _ => true,
        });
        let mut bodies = Vec::new();
        let mut asked = Vec::new();
        for (from, to) in &moved {
            // one on its way would come under the id it had
            let lane = Purpose::Fragment((*from).clone());
            if self.lanes.busy(&lane) {
                self.lanes.cancel(&lane);
                asked.extend(to.as_ref().map(|to| (to.clone(), self.rereading.contains(*from))));
            }
            self.rereading.remove(*from);
            let body = self.fragments.remove(*from);
            if let Some((to, mut body)) = to.as_ref().zip(body) {
                crate::model::rename_ids(&mut body, from, to);
                bodies.push((to.clone(), body));
            }
        }
        self.watch.rename_bodies(&moved);
        for (id, again) in asked {
            if again {
                self.reread_body(&id);
            } else if let Some(url) = self.body_url(&id) {
                self.request_fragment(&id, &url);
            }
        }
        if bodies.is_empty() {
            return;
        }
        for model in self.nav.models_mut() {
            for from in moved.keys() {
                if let Some(Node::DynamicDialog { c, .. }) = crate::model::find_mut(&mut model.c, from) {
                    c.clear();
                }
            }
        }
        self.fragments.extend(bodies);
        self.put_fragments();
        self.index = Index::with_extras(self.nav.models(), &self.extras);
    }
}

/// The name that a link shares with those of the other entries or rows, when its id is numbered.
fn name_of_link<'a>(index: &'a Index, id: &str) -> Option<&'a str> {
    let mut all = index.repeated_links.iter();
    let (name, _) = all.find(|(_, ids)| ids.iter().any(|one| one == id))?;
    Some(name)
}

/// How many rows a list has, or a `section-iterate` entries with this dialog or form.
fn count_of(index: &Index, list: &str) -> usize {
    let rows = |id: &String| index.lists.get(id).map_or(0, |list| list.rows.len());
    if let Some(ids) = index.repeated_lists.get(list) {
        return ids.iter().map(rows).sum();
    }
    index
        .repeats
        .get(list)
        .map_or_else(|| rows(&list.to_string()), Vec::len)
}

/// The records of a list's rows. `screen`: the parameters of the screen.
fn records_of(index: &Index, list: &str, screen: &BTreeMap<String, String>) -> Vec<Record> {
    (0..count_of(index, list))
        .map(|at| Record::of(index, list, at, screen).unwrap_or_default())
        .collect()
}
