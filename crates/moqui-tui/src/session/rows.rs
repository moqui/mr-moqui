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

use super::{Overlay, Session};
use crate::forms::{FormInfo, Index, Scope};
use crate::model::{Cell, ListRow, Node};
use crate::state::Purpose;

/// What a row's record is known by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Record {
    /// The values its forms post that they do not show, but those that are the screen's own, which all rows have.
    posted: BTreeMap<String, String>,
    /// Those of them that are the record's key, where the list says so.
    key: BTreeMap<String, String>,
    /// What its cells say, which tells rows apart that post the same.
    shown: Vec<String>,
}

impl Record {
    fn of(index: &Index, list: &str, at: usize, screen: &BTreeMap<String, String>) -> Option<Self> {
        let info = index.lists.get(list)?;
        let row = info.rows.get(at)?;
        if !row.id.is_empty() && row.id != at.to_string() {
            let id = BTreeMap::from([("id".to_string(), row.id.clone())]);
            return Some(Self {
                key: id.clone(),
                posted: id,
                shown: Vec::new(),
            });
        }
        let mut posted = BTreeMap::new();
        for hidden in &row.hidden {
            posted.insert(bare(&hidden.name, at, info.multi), hidden.value.clone());
        }
        let named = |name: &String| posted.get(name).map(|value| (name.clone(), value.clone()));
        let key = info.key_fields.iter().filter_map(named).collect();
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
            let forms = index.forms.values().filter(has_one);
            for (name, value) in forms.flat_map(|form| &form.hidden) {
                posted.insert(format!("{number}.{name}"), value.clone());
            }
        }
        posted.retain(|name, value| !value.is_empty() && !is_passing(name) && screen.get(name) != Some(value));
        let mut shown = Vec::new();
        for cell in &row.cells {
            texts_of(cell, &mut shown);
        }
        Some(Self { posted, key, shown })
    }

    /// The row of `now` with this record, which was at `at` among the rows `before`. None when it is not there, or that
    /// cannot be said for sure.
    fn find(&self, at: Option<usize>, before: &[Self], now: &[Self]) -> Option<usize> {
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
                says.retain(|name| is_id(name));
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

fn dialogs_of<'a>(index: &'a Index, list: &str, at: usize) -> &'a [String] {
    index
        .row_dialogs
        .get(&(list.to_string(), at))
        .map_or(&[], Vec::as_slice)
}

/// The fields of a row and of its dialogs, each by a name that is the same in every row.
fn fields_of(index: &Index, list: &str, at: usize) -> BTreeMap<String, String> {
    let multi = index.lists.get(list).is_some_and(|list| list.multi);
    let own = index.rows.get(&(list.to_string(), at)).map(|row| row.fields.clone());
    let mut places = vec![own.unwrap_or_default()];
    for id in dialogs_of(index, list, at) {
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
}

impl Session {
    /// The lists came again, `before` being what was on screen: the edits, the row's editor and its open dialogs go with
    /// their records, and the cursor.
    pub(super) fn follow_rows(&mut self, before: &Index) {
        self.follow_cursors(before);
        let dirty: BTreeSet<String> = self
            .edits
            .dirty_keys()
            .map(|key| key.split('#').next().unwrap_or(key).to_string())
            .collect();
        self.rows_apart.retain(|key, _| dirty.contains(key));
        let mut moves: Vec<Move<'_>> = Vec::new();
        let mut dialogs = BTreeMap::new();
        for list in before.lists.keys() {
            let rows: Vec<usize> = (0..before.lists[list].rows.len())
                .filter(|at| {
                    let is_open = |overlay: &Overlay| match overlay {
                        Overlay::Row(id, row) => id == list && row == at,
                        Overlay::Dialog(id) => dialogs_of(before, list, *at).contains(id),
                        _ => false,
                    };
                    self.overlays.iter().any(is_open)
                        || fields_of(before, list, *at).values().any(|id| dirty.contains(id))
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            let was: Arc<[Record]> = records_of(before, list, self.parameters()).into();
            let now = records_of(&self.index, list, self.parameters());
            let places: BTreeMap<usize, Option<usize>> = rows
                .into_iter()
                .map(|at| (at, was[at].find(Some(at), &was, &now)))
                .collect();
            for (at, to) in &places {
                let ids = to.map(|to| dialogs_of(&self.index, list, to)).unwrap_or_default();
                for (number, id) in dialogs_of(before, list, *at).iter().enumerate() {
                    dialogs.insert(id.clone(), ids.get(number).cloned());
                }
            }
            self.overlays.retain_mut(|overlay| match overlay {
                Overlay::Row(id, row) if id == list => match places.get(row) {
                    Some(Some(to)) => {
                        *row = *to;
                        true
                    }
                    Some(None) => false,
                    None => true,
                },
                _ => true,
            });
            moves.extend(places.into_iter().map(|(at, to)| (list, at, Arc::clone(&was), to)));
        }
        self.follow_dialogs(&dialogs);
        self.follow_focus(before, &moves);
        let mut keys = BTreeMap::new();
        let mut gone = Vec::new();
        for (list, at, among, to) in moves {
            let there = to.map(|to| fields_of(&self.index, list, to)).unwrap_or_default();
            for (field, id) in fields_of(before, list, at) {
                if !dirty.contains(&id) {
                    continue;
                }
                if let Some(new) = there.get(&field) {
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
                let id = fields_of(&self.index, &apart.list, at).remove(&apart.field)?;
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
        for (list, was) in &before.lists {
            let Some(now) = self.index.lists.get(list) else {
                continue;
            };
            if let Some(marked) = self
                .selected
                .get_mut(list)
                .filter(|_| was.paging.size == now.paging.size)
            {
                let has = |rows: &[ListRow], id: &String| rows.iter().any(|row| id == row.mark());
                marked.retain(|id| has(&now.rows, id) || !has(&was.rows, id));
            }
            // one the user has not been in is at its start
            let at = self.rows.get(list).copied();
            let Some(at) = at.or_else(|| (on == *list || !self.overlays.is_empty()).then_some(0)) else {
                continue;
            };
            if at >= was.rows.len() || was.rows == now.rows {
                continue;
            }
            let was = records_of(before, list, self.parameters());
            let now = records_of(&self.index, list, self.parameters());
            if let Some(to) = was[at].find(Some(at), &was, &now) {
                self.rows.insert(list.clone(), to);
            }
        }
    }

    /// The focus stays in the field it is in when its row is another's place now.
    fn follow_focus(&mut self, before: &Index, moves: &[Move<'_>]) {
        let on = self.focus_id().to_string();
        let (node, part) = on.split_at(on.find('#').unwrap_or(on.len()));
        for (list, at, _, to) in moves {
            let Some(to) = to.filter(|to| to != at) else { continue };
            let fields = fields_of(before, list, *at);
            let Some((field, _)) = fields.iter().find(|(_, id)| *id == node) else {
                continue;
            };
            if let Some(id) = fields_of(&self.index, list, to).remove(field) {
                self.focus[self.focus_at].key = format!("{id}{part}");
            }
            return;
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

/// The records of a list's rows. `screen`: the parameters of the screen.
fn records_of(index: &Index, list: &str, screen: &BTreeMap<String, String>) -> Vec<Record> {
    let rows = index.lists.get(list).map_or(0, |list| list.rows.len());
    (0..rows)
        .map(|at| Record::of(index, list, at, screen).unwrap_or_default())
        .collect()
}
