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

//! Client state with no screen in it: the request lanes, the edit buffers, and the confirmations.

use std::collections::{BTreeMap, BTreeSet};

use crate::link::LinkCall;
use crate::watch::TabAsk;

/// Why a request was sent. Each purpose has its own lane (section 3.6).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Purpose {
    /// The leaf level of the screen.
    Level,
    /// A parent level, by its path.
    Parent(String),
    Transition,
    /// The options of a drop-down, by field id.
    Options(String),
    Shell,
    /// A login, a code sent, and the first administrator created.
    Login,
    /// Whether the login dialog creates the first administrator, asked as it opens: a lane of its own, so a login typed
    /// while it is asked is not refused.
    AdminSetup,
    /// The body of a dynamic dialog or container, by node id.
    Fragment(String),
    /// A display's value from its value url, by field id.
    ValueUrl(String),
    /// The palette's search.
    Palette,
    /// The title line's counters.
    Counts,
    /// The title line's chips (`/shellIndicators`).
    Indicators,
    /// A record shown, kept as one the user last opened (`/apps/recentRecord`); its answer is not read.
    RecentRecord,
    /// The palette's Recent: the records the user last opened that they may still see (`/apps/recentRecords`).
    RecentRecords,
    /// The page before or after of the list a record walk is over (`[` or `]` past the page).
    WalkPage,
    /// A tree node's children, by tree id and node path.
    Tree(String),
    /// A user preference written (the drawer's state).
    Preference,
    /// The screen's documents for the help.
    Help,
    /// An export: a file to save, or text to read.
    Export,
    /// An authorized base64/MIME reporting export.
    ReportExport,
    /// The data of a component, by node id.
    Component(String),
    /// The menu data of the screen: its documents and saved finds.
    Menu,
    /// An Assist call, by its lane: one per call kind, a turn and a decision each their own.
    Assist(String),
    /// A quiet look whether a part of the screen changed (`session/watch.rs`).
    Watch,
    /// Who else has the screen's records open.
    WatchPeople,
    /// Who made the change the title line tells of.
    WatchName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub purpose: Purpose,
    pub call: LinkCall,
    /// The tab the request is of, while the session watches for changes ([`crate::ScreenLink::call_at`]).
    pub tab: Option<TabAsk>,
}

#[derive(Clone, Debug, Default)]
struct Lane {
    inflight: Option<u64>,
    pending: Option<Request>,
}

/// At most one request in flight per purpose, and only the newest one waiting. A held PgDn at key-repeat speed sends
/// one page request, keeps the latest as pending, and drops the ones between, so it never fills the server's request
/// queue. A late answer to a superseded request is dropped.
#[derive(Clone, Debug, Default)]
pub struct Lanes {
    next: u64,
    lanes: BTreeMap<Purpose, Lane>,
    outbox: Vec<Request>,
}

/// What to do with an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finished {
    /// The newest request of its purpose: apply it.
    Apply(Purpose),
    /// A newer request of its purpose was waiting and is now sent: drop this answer.
    Superseded,
    /// Not a request this session sent, or one already answered.
    Unknown,
}

impl Lanes {
    /// Queue a call. With one of its purpose in flight it waits, replacing any call waiting before it. A transition or
    /// a login never waits: a second one while one runs is refused, so a submit is never sent twice.
    /// Returns the id the call goes out under, or None when it was refused.
    pub fn push(&mut self, purpose: Purpose, call: LinkCall) -> Option<u64> {
        self.next += 1;
        let request = Request {
            id: self.next,
            purpose: purpose.clone(),
            call,
            tab: None,
        };
        let single = matches!(purpose, Purpose::Transition | Purpose::Login);
        let lane = self.lanes.entry(purpose).or_default();
        let id = request.id;
        if lane.inflight.is_some() {
            if single {
                return None;
            }
            lane.pending = Some(request);
            return Some(id);
        }
        lane.inflight = Some(id);
        self.outbox.push(request);
        Some(id)
    }

    /// The requests to send now, in the order they were queued.
    pub fn take(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.outbox)
    }

    pub fn finish(&mut self, id: u64) -> Finished {
        let Some((purpose, lane)) = self.lanes.iter_mut().find(|(_, lane)| lane.inflight == Some(id)) else {
            return Finished::Unknown;
        };
        let purpose = purpose.clone();
        lane.inflight = None;
        if let Some(next) = lane.pending.take() {
            lane.inflight = Some(next.id);
            self.outbox.push(next);
            return Finished::Superseded;
        }
        Finished::Apply(purpose)
    }

    /// Drop what waits and forget what is in flight for `purpose`, so its answer is not applied.
    pub fn cancel(&mut self, purpose: &Purpose) {
        self.lanes.remove(purpose);
        self.outbox.retain(|request| &request.purpose != purpose);
    }

    pub fn busy(&self, purpose: &Purpose) -> bool {
        self.lanes.get(purpose).is_some_and(|lane| lane.inflight.is_some())
    }

    /// Whether a call of a purpose `which` picks is in flight or waits behind one.
    pub fn any_waiting(&self, which: impl Fn(&Purpose) -> bool) -> bool {
        self.lanes
            .iter()
            .any(|(purpose, lane)| (lane.inflight.is_some() || lane.pending.is_some()) && which(purpose))
    }

    /// A level, a transition, a login, a fragment or an export runs: the title line shows the spinner. The background
    /// calls (counters, suggestions) do not.
    pub fn any_busy(&self) -> bool {
        self.lanes.iter().any(|(purpose, lane)| {
            lane.inflight.is_some()
                && matches!(
                    purpose,
                    Purpose::Level | Purpose::Transition | Purpose::Login | Purpose::Fragment(_) | Purpose::Export
                )
        })
    }

    /// Requests in flight and waiting, for tests and the busy check.
    pub fn counts(&self) -> (usize, usize) {
        let inflight = self.lanes.values().filter(|lane| lane.inflight.is_some()).count();
        let pending = self.lanes.values().filter(|lane| lane.pending.is_some()).count();
        (inflight, pending)
    }
}

/// The edit buffers of every field on the screen, by key: a field id, or `id#part` for the parts of a find field
/// (`#from`, `#thru`, `#op`). `originals` are the values the server sent; a key is dirty while its buffer differs.
#[derive(Clone, Debug, Default)]
pub struct Edits {
    buffers: BTreeMap<String, String>,
    originals: BTreeMap<String, String>,
    dirty: BTreeSet<String>,
    marks: BTreeMap<String, String>,
    /// The values the client chose for the screen to start with ([`Self::set_start`]), by key: the server's value it
    /// replaced and the chosen one. A reload that keeps the edits keeps them while the server still sends that value.
    starts: BTreeMap<String, (String, String)>,
    /// The values saved while the screen stayed ([`Self::saved_here`]), as `starts`: the model still has the one before,
    /// until the screen comes again.
    saved: BTreeMap<String, (String, String)>,
}

impl Edits {
    pub fn get(&self, key: &str) -> &str {
        self.buffers.get(key).map(String::as_str).unwrap_or("")
    }

    pub fn set(&mut self, key: &str, value: String) {
        if self.originals.get(key).is_some_and(|original| original == &value) {
            self.dirty.remove(key);
        } else {
            self.dirty.insert(key.to_string());
        }
        self.buffers.insert(key.to_string(), value);
        self.marks.remove(key);
    }

    /// A value the screen starts with that the client chose (a drop-down's first choice): the buffer and its original,
    /// so it is not an edit. A dirty key keeps its edit.
    pub fn set_start(&mut self, key: &str, value: String) {
        if self.dirty.contains(key) {
            return;
        }
        let replaced = self.starts.get(key).map_or_else(
            || self.originals.get(key).cloned().unwrap_or_default(),
            |(replaced, _)| replaced.clone(),
        );
        self.starts.insert(key.to_string(), (replaced, value.clone()));
        self.originals.insert(key.to_string(), value.clone());
        self.buffers.insert(key.to_string(), value);
    }

    pub fn is_dirty(&self, key: &str) -> bool {
        self.dirty.contains(key)
    }

    /// The value the server sent for a key.
    pub fn original(&self, key: &str) -> &str {
        self.originals.get(key).map(String::as_str).unwrap_or("")
    }

    /// The keys typed in whose value is another in `fresh`, what the server sends now, than the one they were typed over:
    /// someone changed it meanwhile. Not one where the same was typed.
    pub fn changed_under(&self, fresh: &BTreeMap<String, String>) -> Vec<String> {
        let was = |key: &str| {
            let chosen = self.saved.get(key).or_else(|| self.starts.get(key));
            let chosen = chosen.map(|(replaced, _)| replaced);
            chosen.or_else(|| self.originals.get(key))
        };
        let changed = |key: &&String| {
            fresh
                .get(*key)
                .is_some_and(|now| was(key).is_some_and(|was| was != now) && self.get(key) != now)
        };
        self.dirty.iter().filter(changed).cloned().collect()
    }

    pub fn any_dirty(&self) -> bool {
        !self.dirty.is_empty()
    }

    pub fn dirty_keys(&self) -> impl Iterator<Item = &String> {
        self.dirty.iter()
    }

    /// The keys of `merged` that are typed in go on from the text they were typed over: in `fresh` they have that, whatever
    /// the server sends now, as what they are saved with is told by it.
    pub fn go_on_from(&self, merged: impl IntoIterator<Item = String>, fresh: &mut BTreeMap<String, String>) {
        for key in merged {
            if let (true, Some(was)) = (self.dirty.contains(&key), self.originals.get(&key)) {
                fresh.insert(key, was.clone());
            }
        }
    }

    /// The values a new model sends. With `keep`, keys still dirty keep the user's text; every other key takes the
    /// model's value, which a reload may have changed.
    pub fn load(&mut self, fresh: BTreeMap<String, String>, keep: bool) {
        let old = std::mem::take(&mut self.buffers);
        let old_dirty = std::mem::take(&mut self.dirty);
        self.buffers.clone_from(&fresh);
        let was = std::mem::replace(&mut self.originals, fresh);
        if keep {
            // a start the client chose stays while the server still sends the value it replaced
            self.starts
                .retain(|key, (replaced, _)| self.originals.get(key).is_some_and(|value| value == replaced));
            self.saved
                .retain(|key, (replaced, _)| self.originals.get(key).is_some_and(|value| value == replaced));
            for (key, (_, value)) in self.starts.iter().chain(&self.saved) {
                self.originals.insert(key.clone(), value.clone());
                self.buffers.insert(key.clone(), value.clone());
            }
        } else {
            self.starts.clear();
            self.saved.clear();
        }
        if keep {
            for key in old_dirty {
                // one that is not shown now may be shown again
                if let (false, Some(was)) = (self.originals.contains_key(&key), was.get(&key)) {
                    self.originals.insert(key.clone(), was.clone());
                }
                if let Some(value) = old.get(&key) {
                    if self.originals.get(&key) != Some(value) {
                        self.buffers.insert(key.clone(), value.clone());
                        self.dirty.insert(key);
                    }
                }
            }
        } else {
            self.marks.clear();
        }
    }

    /// What a field was submitted with is saved and the screen stays: it is what the field came with, over a model that
    /// still has the value before. What was typed since stays an edit.
    pub fn saved_here(&mut self, key: &str, value: String) {
        let before = self.saved.remove(key).or_else(|| self.starts.get(key).cloned());
        let replaced = before.map_or_else(|| self.original(key).to_string(), |(replaced, _)| replaced);
        self.came_with(key, value.clone());
        self.saved.insert(key.to_string(), (replaced, value));
    }

    /// The screen comes again: what it sends is what was saved, or what another saved since.
    pub fn forget_saved(&mut self) {
        self.saved.clear();
    }

    /// What a field shows is saved: it is what the field came with, and no edit.
    pub fn stands(&mut self, key: &str) {
        self.dirty.remove(key);
        self.starts.remove(key);
        if let Some(value) = self.buffers.get(key) {
            self.originals.insert(key.to_string(), value.clone());
        }
    }

    /// Forget the edits of these keys, as after their form was saved.
    pub fn drop_keys<'a>(&mut self, keys: impl IntoIterator<Item = &'a String>) {
        for key in keys {
            self.dirty.remove(key);
            if let Some(original) = self.originals.get(key) {
                self.buffers.insert(key.clone(), original.clone());
            }
        }
    }

    /// The edits of these fields are of others now, by the fields' ids.
    pub fn rename(&mut self, ids: &BTreeMap<String, String>) {
        let new = |key: &str| {
            let (id, part) = key.split_at(key.find('#').unwrap_or(key.len()));
            ids.get(id).map(|to| format!("{to}{part}"))
        };
        fn renamed<T>(values: &mut BTreeMap<String, T>, new: impl Fn(&str) -> Option<String>) {
            let (moved, mut rest): (Vec<_>, BTreeMap<_, _>) = {
                let all = std::mem::take(values).into_iter();
                let (moved, rest): (Vec<_>, Vec<_>) = all.partition(|(key, _)| new(key).is_some());
                (moved, rest.into_iter().collect())
            };
            // one that was there is of a field that shows what the screen came with
            rest.extend(moved.into_iter().filter_map(|(key, value)| Some((new(&key)?, value))));
            *values = rest;
        }
        renamed(&mut self.buffers, new);
        renamed(&mut self.originals, new);
        renamed(&mut self.marks, new);
        renamed(&mut self.starts, new);
        renamed(&mut self.saved, new);
        let dirty = std::mem::take(&mut self.dirty).into_iter();
        self.dirty = dirty.map(|key| new(&key).unwrap_or(key)).collect();
    }

    /// Give up all edits but those of `kept`.
    pub fn reset_but(&mut self, kept: &BTreeSet<String>) {
        let given_up: Vec<String> = self.dirty.iter().filter(|key| !kept.contains(*key)).cloned().collect();
        self.drop_keys(&given_up);
        self.marks.clear();
    }

    /// What a field came with is this now, as it was saved; the user typed on, which stays an edit.
    pub fn came_with(&mut self, key: &str, value: String) {
        self.starts.remove(key);
        if self.buffers.get(key) == Some(&value) {
            self.dirty.remove(key);
        } else {
            self.dirty.insert(key.to_string());
        }
        self.originals.insert(key.to_string(), value);
    }

    pub fn mark(&self, key: &str) -> Option<&str> {
        self.marks.get(key).map(String::as_str)
    }

    pub fn marks(&self) -> &BTreeMap<String, String> {
        &self.marks
    }

    pub fn set_marks(&mut self, marks: impl IntoIterator<Item = (String, String)>) {
        self.marks = marks.into_iter().collect();
    }

    pub fn clear_marks(&mut self) {
        self.marks.clear();
    }
}

/// What a confirmation does when it is answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    Navigate(String),
    Back,
    Quit,
    /// Submit the form holding this field or button.
    Submit(String),
    /// Run a transition link by its node id.
    FollowLink(String),
    /// Turn on Auto-approve, now that the user read what it is.
    AssistAuto,
    /// Approve the plan of this approval and go on in Auto-approve, likewise.
    AssistPlanAuto(String),
    /// Let the call this approval denied through, once.
    AssistAllow(String),
    /// Undo this call of a screen's tool.
    AssistBack(String),
    /// End the leave to change documents without asking.
    AssistGrants,
    /// Submit a form though the screen changed since it was read.
    Save(Box<Save>),
    /// Only close: an Esc that leaves the form's edits.
    Nothing,
}

/// A submit held back by a question: the form's id, what comes after it and the button that was pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub form: String,
    pub then: Option<Then>,
    pub pressed: Option<String>,
}

/// A field that was typed in and whose value another changed meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedOver {
    pub key: String,
    /// Its title.
    pub label: String,
    /// The value typed and the one the server has now, as the field shows them.
    pub mine: String,
    pub theirs: String,
    /// In a form filled in together the field shows the other's value until this one, as it was typed, is kept.
    pub draft: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    /// Unsaved edits: Stay, Discard or Save, starting at Stay.
    Leave,
    /// A `confirmation` on a button or link: No or Yes, starting at No.
    Ask(String),
    /// An Assist approval: its summary and "Field: current → proposed" lines; Approve, Edit in screen (when offered)
    /// or Reject.
    Approval(AssistApproval),
    /// A field typed in that another changed: Keep mine or Take theirs, starting at Keep mine.
    Changed(TypedOver),
    /// A save of a form on a screen that changed since it was read: Cancel, Read it first or Save anyway, starting at Read
    /// it first.
    Stale,
    /// The answer of a worker, whole, and what its manager gets of it ([`crate::assist::workers::CHOICES`]).
    Answer(crate::assist::workers::Answer),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistApproval {
    pub approval_id: String,
    pub lines: Vec<String>,
    pub can_edit: bool,
    /// A plan's choices ([`crate::assist::plan::choices`]), in place of the usual ones.
    pub plan: Option<&'static [&'static str]>,
    /// What the choice Details adds to the lines.
    pub details: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub kind: ConfirmKind,
    pub then: Then,
    pub at: usize,
    /// The first line of an approval shown, when its box is too small for all, and how many were shown so far.
    pub from: usize,
    pub seen: usize,
}

impl Confirm {
    pub fn leave(then: Then) -> Self {
        Self {
            kind: ConfirmKind::Leave,
            then,
            at: 0,
            from: 0,
            seen: 0,
        }
    }

    pub fn ask(text: String, then: Then) -> Self {
        Self {
            kind: ConfirmKind::Ask(text),
            then,
            at: 0,
            from: 0,
            seen: 0,
        }
    }

    pub fn changed(field: TypedOver) -> Self {
        Self {
            kind: ConfirmKind::Changed(field),
            then: Then::Nothing,
            at: 0,
            from: 0,
            seen: 0,
        }
    }

    /// Whether it asks about what was typed in the field `key`.
    pub fn is_about(&self, key: &str) -> bool {
        matches!(&self.kind, ConfirmKind::Changed(field) if field.key == key)
    }

    pub fn stale(save: Save) -> Self {
        Self {
            kind: ConfirmKind::Stale,
            then: Then::Save(Box::new(save)),
            at: 1,
            from: 0,
            seen: 0,
        }
    }

    pub fn choices(&self) -> &'static [&'static str] {
        match &self.kind {
            ConfirmKind::Leave => &["Stay", "Discard", "Save"],
            ConfirmKind::Ask(_) => &["No", "Yes"],
            ConfirmKind::Changed(_) => &["Keep mine", "Take theirs"],
            ConfirmKind::Stale => &["Cancel", "Read it first", "Save anyway"],
            ConfirmKind::Approval(card) if card.plan.is_some() => card.plan.unwrap_or_default(),
            ConfirmKind::Approval(card) => match (card.can_edit, card.details.is_empty()) {
                (true, true) => &["Approve", "Edit in screen", "Reject"],
                (true, false) => &["Approve", "Edit in screen", "Reject", "Details"],
                (false, true) => &["Approve", "Reject"],
                (false, false) => &["Approve", "Reject", "Details"],
            },
            ConfirmKind::Answer(_) => crate::assist::workers::CHOICES,
        }
    }

    /// The columns a box with the widest choice on a line of its own takes.
    pub fn least_width(&self) -> usize {
        let widest = self.choices().iter().map(|choice| crate::layout::display_width(choice));
        widest.max().unwrap_or(0) + 8
    }

    pub fn choice(&self) -> &'static str {
        self.choices().get(self.at).copied().unwrap_or("Stay")
    }

    pub fn move_by(&mut self, delta: isize) {
        let len = self.choices().len() as isize;
        self.at = (self.at as isize + delta).rem_euclid(len) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(n: u32) -> LinkCall {
        LinkCall::Options {
            url: "/states".to_string(),
            parameters: BTreeMap::from([("n".to_string(), n.to_string())]),
        }
    }

    #[test]
    fn a_held_key_sends_one_request_and_keeps_only_the_newest() {
        let mut lanes = Lanes::default();
        for n in 0..20 {
            lanes.push(Purpose::Level, options(n));
        }
        let sent = lanes.take();
        assert_eq!(sent.len(), 1);
        assert_eq!(lanes.counts(), (1, 1));
        assert_eq!(lanes.finish(sent[0].id), Finished::Superseded);
        let next = lanes.take();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].call, options(19));
        assert_eq!(lanes.finish(next[0].id), Finished::Apply(Purpose::Level));
        assert_eq!(lanes.counts(), (0, 0));
        assert_eq!(lanes.finish(next[0].id), Finished::Unknown);
    }

    #[test]
    fn a_second_submit_while_one_runs_is_refused() {
        let mut lanes = Lanes::default();
        assert!(lanes.push(Purpose::Transition, options(1)).is_some());
        assert!(lanes.push(Purpose::Transition, options(2)).is_none());
        assert_eq!(lanes.take().len(), 1);
        assert!(lanes.any_busy());
    }

    /// Only what was typed over a value that is another now is asked about.
    #[test]
    fn a_field_typed_in_whose_value_changed_is_found() {
        let values = |one: &[(&str, &str)]| -> BTreeMap<String, String> {
            one.iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };
        let mut edits = Edits::default();
        edits.load(
            values(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4"), ("e", "")]),
            false,
        );
        // a first choice the client made is typed over the server's value
        edits.set_start("e", "first".to_string());
        for key in ["a", "b", "c", "e"] {
            edits.set(key, "typed".to_string());
        }
        let fresh = values(&[("a", "9"), ("b", "2"), ("c", "typed"), ("d", "9"), ("e", "")]);
        assert_eq!(edits.changed_under(&fresh), vec!["a".to_string()]);
        // gone from the screen: nothing to ask
        assert!(edits.changed_under(&BTreeMap::new()).is_empty());
    }

    #[test]
    fn edits_keep_dirty_text_across_a_reload() {
        let mut edits = Edits::default();
        edits.load(
            BTreeMap::from([("a".into(), "1".into()), ("b".into(), "2".into())]),
            false,
        );
        edits.set("a", "9".to_string());
        assert!(edits.is_dirty("a"));
        edits.load(
            BTreeMap::from([("a".into(), "1".into()), ("b".into(), "3".into())]),
            true,
        );
        assert_eq!(edits.get("a"), "9");
        assert_eq!(edits.get("b"), "3");
        edits.set("a", "1".to_string());
        assert!(!edits.any_dirty());
    }
}
