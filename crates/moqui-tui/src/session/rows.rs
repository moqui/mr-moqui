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

use std::collections::{BTreeMap, BTreeSet};

use super::{Overlay, Session};
use crate::forms::{Index, Scope};
use crate::model::Node;

/// What a row's record is known by: the values its forms post that they do not show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Record(BTreeMap<String, String>);

impl Record {
    fn of(index: &Index, list: &str, at: usize) -> Option<Self> {
        let info = index.lists.get(list)?;
        let row = info.rows.get(at)?;
        if !row.id.is_empty() && row.id != at.to_string() {
            return Some(Self(BTreeMap::from([("id".to_string(), row.id.clone())])));
        }
        let mut values = BTreeMap::new();
        for hidden in &row.hidden {
            values.insert(bare(&hidden.name, at, info.multi), hidden.value.clone());
        }
        for (number, id) in dialogs_of(index, list, at).iter().enumerate() {
            // the body of one that loads it says nothing of the row it is shown in
            if let Some(url) = index.dynamic.get(id).map(|info| &info.url) {
                values.insert(format!("{number}.url"), url.clone());
                continue;
            }
            let forms = index.forms.values().filter(|form| {
                let within = |item: &crate::forms::FocusItem| item.scope == Scope::Dialog(id.clone());
                index
                    .order
                    .iter()
                    .any(|item| within(item) && form.fields.contains(&item.node))
            });
            for (name, value) in forms.flat_map(|form| &form.hidden) {
                values.insert(format!("{number}.{name}"), value.clone());
            }
        }
        values.retain(|name, value| !value.is_empty() && !is_passing(name));
        Some(Self(values))
    }

    /// Its ids alone, which stay when another changed a value the row shows.
    fn ids(&self) -> BTreeMap<&str, &str> {
        let ids = self
            .0
            .iter()
            .filter(|(name, _)| name.ends_with("Id") || name.ends_with("fromDate"));
        ids.map(|(name, value)| (name.as_str(), value.as_str())).collect()
    }

    /// The row of `now` with this record, which was at `at` among the rows `before`. None when it is not there.
    fn find(&self, at: Option<usize>, before: &[Self], now: &[Self]) -> Option<usize> {
        let one = |same: &dyn Fn(&Self) -> bool| {
            let places = |rows: &[Self]| -> Vec<usize> { (0..rows.len()).filter(|at| same(&rows[*at])).collect() };
            let there = places(now);
            (there.len() == 1 && places(before).len() <= 1).then(|| there[0])
        };
        if let Some(found) = one(&|row| row == self) {
            return Some(found);
        }
        let ids = self.ids();
        if let Some(found) = one(&|row| row.ids() == ids).filter(|_| !ids.is_empty()) {
            return Some(found);
        }
        // one that cannot be told from another stays where one like it is
        at.filter(|at| now.get(*at) == Some(self))
    }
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

/// A field with text typed in a row that is not shown now.
#[derive(Clone, Debug)]
pub(super) struct Apart {
    list: String,
    record: Record,
    /// Which of the row's fields it is ([`fields_of`]).
    field: String,
}

impl Session {
    /// The lists came again, `before` being what was on screen: the edits, the row's editor and its open dialogs go with
    /// their records.
    pub(super) fn follow_rows(&mut self, before: &Index) {
        let dirty: BTreeSet<String> = self
            .edits
            .dirty_keys()
            .map(|key| key.split('#').next().unwrap_or(key).to_string())
            .collect();
        self.rows_apart.retain(|key, _| dirty.contains(key));
        let mut moves = Vec::new();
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
            if rows.is_empty() || !self.index.lists.contains_key(list) {
                continue;
            }
            let was = records_of(before, list);
            let now = records_of(&self.index, list);
            for at in rows {
                let to = was[at].find(Some(at), &was, &now);
                moves.push((list, at, was[at].clone(), to));
                let ids = to.map(|to| dialogs_of(&self.index, list, to)).unwrap_or_default();
                for (number, id) in dialogs_of(before, list, at).iter().enumerate() {
                    dialogs.insert(id.clone(), ids.get(number).cloned());
                }
                self.overlays.retain_mut(|overlay| match overlay {
                    Overlay::Row(id, row) if id == list && *row == at => {
                        *row = to.unwrap_or(at);
                        to.is_some()
                    }
                    _ => true,
                });
            }
        }
        self.follow_dialogs(&dialogs);
        let mut keys = BTreeMap::new();
        let mut gone = Vec::new();
        for (list, at, record, to) in moves {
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
                let list = list.clone();
                let record = record.clone();
                self.rows_apart.insert(key.clone(), Apart { list, record, field });
                keys.insert(id, key);
            }
        }
        let back: Vec<(String, String)> = self
            .rows_apart
            .iter()
            .filter(|(key, _)| dirty.contains(*key))
            .filter_map(|(key, apart)| {
                let now = records_of(&self.index, &apart.list);
                let at = apart.record.find(None, &[], &now)?;
                let id = fields_of(&self.index, &apart.list, at).remove(&apart.field)?;
                Some((key.clone(), id))
            })
            .collect();
        for (key, id) in back {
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
        for id in keys.keys().chain(keys.values()) {
            self.cursors.remove(id);
            self.field_edits.remove(id);
        }
        if !texts.is_empty() {
            let text = texts.join(", ");
            self.set_message(
                format!("Typed in a row that is not shown now, and kept while you stay here: {text}"),
                true,
            );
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
        for (from, to) in &moved {
            self.rereading.remove(*from);
            let body = self.fragments.remove(*from);
            if let Some((to, mut body)) = to.as_ref().zip(body) {
                crate::model::rename_ids(&mut body, from, to);
                bodies.push((to.clone(), body));
            }
        }
        self.watch.rename_bodies(&moved);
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

fn records_of(index: &Index, list: &str) -> Vec<Record> {
    let rows = index.lists.get(list).map_or(0, |list| list.rows.len());
    (0..rows)
        .map(|at| Record::of(index, list, at).unwrap_or_default())
        .collect()
}
