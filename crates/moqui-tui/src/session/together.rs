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
//! Forms filled in together, on the terminal's screens: which forms of a screen may be shared ([`FormInfo::co_edit`]), the
//! room of each while the user edits its record together ([`Room`]), and the others' values as they come into the fields.
//! A form is joined while it is on screen, and one in a dialog while that is open.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use super::watch::{text_of, Notice};
use super::{Overlay, Session, Timer};
use crate::forms::{self, FieldInfo, FormInfo, Scope};
use crate::keys::Action;
use crate::model::Widget;
use crate::state::{Confirm, Purpose, TypedOver};
use crate::together::{moved, Kind, Room, Values, Written};

/// The people named on the title line.
const NAMED: usize = 3;
/// A connection that is there again is given a moment before the rooms are joined again.
const AGAIN: Duration = Duration::from_millis(300);

/// A form others may fill in with the user, by the key the server gave it.
#[derive(Clone, Debug, Default)]
struct Share {
    form: String,
    /// What it is edited together with: the record of the screen, entity and id.
    record: (String, String),
    /// It is on screen, not in a closed dialog.
    shown: bool,
    room: Room,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Together {
    shares: BTreeMap<String, Share>,
    /// The records the user edits together with others, while the screen has a form of them.
    records: BTreeSet<(String, String)>,
    /// Fields asked for anew after another's change of a field they depend on: what they hold stays, as the other's value
    /// of them comes too.
    kept: BTreeSet<String>,
    /// The forms another saved, to be read again.
    reread: BTreeSet<String>,
}

impl Session {
    // ---- the loop's side ----

    /// Join and leave the rooms as the screen has it now, and send what is due. Called with each turn of the loop.
    pub(super) fn together_step(&mut self, now: Instant) {
        if !self.frames || !self.watches() {
            self.together = Together::default();
            self.timers.remove(&Timer::Together);
            return;
        }
        let mut out = self.together_forms(now);
        let focus = self
            .focus()
            .and_then(|item| self.index.fields.get(&item.node))
            .map(|field| (field.id.clone(), field.name.clone()))
            .unwrap_or_default();
        for key in self.together.shares.keys().cloned().collect::<Vec<_>>() {
            let Some(mut share) = self.together.shares.remove(&key) else {
                continue;
            };
            let values = self.together_values(&share, share.room.kinds());
            let mut say = Vec::new();
            if !(share.shown && self.together.records.contains(&share.record)) {
                say = share.room.leave(&values, now);
            } else if share.room.is_joined() {
                say = share.room.turn(&values, now);
                let form = self.index.forms.get(&share.form);
                let within = form.is_some_and(|form| form.fields.contains(&focus.0));
                say.extend(share.room.focus(if within { &focus.1 } else { "" }));
            } else {
                share.room.join(now);
                if let Some(join) = share.room.joins(now) {
                    // the server takes a screen's word on what its user may edit for a few minutes
                    self.watch_part_is_fresh(&share.form, now);
                    say.push(join);
                }
            }
            for message in &mut say {
                message["key"] = Json::from(key.as_str());
            }
            out.append(&mut say);
            self.together.shares.insert(key, share);
        }
        let joined: Vec<String> = self
            .together
            .shares
            .values()
            .filter(|share| share.room.is_joined())
            .map(|share| share.form.clone())
            .collect();
        self.watch_share(&joined);
        self.together_reread();
        let due = self.together.shares.values().filter_map(|share| share.room.due()).min();
        match due {
            Some(at) => self.set_timer(Timer::Together, at),
            None => {
                self.timers.remove(&Timer::Together);
            }
        }
        let tab = Json::from(self.watch_tab());
        for mut message in out {
            message["tab"] = tab.clone();
            self.frames_out.push(message);
        }
    }

    /// The forms of the screen that may be shared. What answers is to be sent: the rooms of those that are gone are left.
    fn together_forms(&mut self, now: Instant) -> Vec<Json> {
        let about: Vec<(String, String)> = self
            .screen_records()
            .into_iter()
            .map(|(entity, id, _)| (entity, id))
            .collect();
        let mut found: BTreeMap<String, Share> = BTreeMap::new();
        for form in self.index.forms.values() {
            let mut parts = form.co_edit.splitn(3, ' ');
            let (Some(key), Some(entity), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let own = (entity.to_string(), id.to_string());
            // the form of an order's line, on the order's screen, is edited together with the order
            let record = if about.contains(&own) {
                own
            } else {
                about.last().cloned().unwrap_or(own)
            };
            let share = Share {
                form: form.id.clone(),
                record,
                shown: self.form_is_shown(form),
                room: Room::default(),
            };
            // of two that are one form of one record, the one on screen
            if share.shown || !found.contains_key(key) {
                found.insert(key.to_string(), share);
            }
        }
        let mut out = Vec::new();
        for (key, mut gone) in std::mem::take(&mut self.together.shares) {
            match found.get_mut(&key) {
                Some(share) => {
                    share.room = gone.room;
                    if share.form != gone.form {
                        share.room.remade(now);
                    }
                }
                None => {
                    // its fields are not here any more, so nothing of them is sent
                    for mut message in gone.room.leave(&Values::default(), now) {
                        message["key"] = Json::from(key.as_str());
                        out.push(message);
                    }
                }
            }
        }
        self.together
            .records
            .retain(|record| found.values().any(|share| share.record == *record));
        self.together.shares = found;
        out
    }

    fn form_is_shown(&self, form: &FormInfo) -> bool {
        let open = self.dialogs_open();
        self.index
            .order
            .iter()
            .filter(|item| form.fields.contains(&item.node))
            .any(|item| match &item.scope {
                Scope::Main => true,
                Scope::Dialog(id) => open.contains(&id.as_str()),
                Scope::Find(_) | Scope::Row(..) => false,
            })
    }

    /// The channel to the server is a new one.
    pub(super) fn together_lost(&mut self, now: Instant) {
        for share in self.together.shares.values_mut() {
            share.room.lost(now + AGAIN);
        }
    }

    /// The fields begin anew with the values of a screen gone to: what they show is not typed, and the draft comes again.
    pub(super) fn together_remade(&mut self) {
        let now = Instant::now();
        for share in self.together.shares.values_mut() {
            share.room.remade(now);
        }
    }

    // ---- what the server says ----

    /// A message for one of the forms.
    pub(super) fn together_push(&mut self, message: &Json) {
        let now = Instant::now();
        let key = text_of(message, "key");
        if text_of(message, "tab") != self.watch_tab() {
            return;
        }
        let Some(mut share) = self.together.shares.remove(&key) else {
            return;
        };
        let kinds = Room::kinds_of(message).unwrap_or_else(|| share.room.kinds().clone());
        let mut values = self.together_values(&share, &kinds);
        let stays = share.room.hear(message, &mut values, now);
        self.together_apply(&share, &kinds, values);
        if !stays {
            self.together.records.remove(&share.record);
        }
        // the screen another's save changed is read again by itself
        if text_of(message, "form") == "saved" && share.room.just_saved(now) {
            self.together.reread.insert(share.form.clone());
        }
        self.together.shares.insert(key, share);
    }

    /// Read the forms that another saved again, when no list of choices is open that the screen would close.
    fn together_reread(&mut self) {
        if self.together.reread.is_empty()
            || matches!(self.overlays.last(), Some(Overlay::DropDown(_) | Overlay::Find(_)))
        {
            return;
        }
        for form in std::mem::take(&mut self.together.reread) {
            if let Some(body) = self.form_body(&form) {
                self.reread_body(&body);
            }
        }
        self.reload();
        self.reload_parents();
    }

    // ---- values ----

    fn written(&self, field: &FieldInfo, kind: Kind) -> Written {
        let (format, options) = match &field.widget {
            Widget::DateTime { format, date_type, .. } => (forms::strftime(format, date_type), None),
            Widget::Check { .. } => (None, Some(self.index.choices(&field.id).to_vec())),
            _ => (None, None),
        };
        Written {
            kind,
            locale: self.shell.locale.clone(),
            format,
            options,
        }
    }

    /// The fields of a form that are shared, with their kinds.
    fn shared_fields<'a>(
        &'a self,
        share: &Share,
        kinds: &'a BTreeMap<String, Kind>,
    ) -> impl Iterator<Item = (&'a FieldInfo, Kind)> {
        let form = self.index.forms.get(&share.form);
        let fields = form.map(|form| form.fields.as_slice()).unwrap_or_default();
        fields
            .iter()
            .filter_map(|id| self.index.fields.get(id))
            .filter_map(|field| Some((field, *kinds.get(&field.name)?)))
    }

    fn together_values(&self, share: &Share, kinds: &BTreeMap<String, Kind>) -> Values {
        let mut values = Values::default();
        for (field, kind) in self.shared_fields(share, kinds) {
            let written = self.written(field, kind);
            let shown = self.edits.get(&field.id);
            if let Some(value) = written.out(shown) {
                values.now.insert(field.name.clone(), value);
            }
            // a text a control put in (a default) is not the user's: each who has the form open got it
            let given = self.given_text.get(&field.id);
            let first = given.map_or_else(|| self.edits.original(&field.id), String::as_str);
            if let Some(value) = written.out(first) {
                values.first.insert(field.name.clone(), value);
            }
            let typed = self.edits.is_dirty(&field.id) && given.is_none_or(|given| given != shown);
            if typed && !share.room.is_theirs(&field.name) {
                values.typed.insert(field.name.clone());
            }
        }
        values
    }

    /// Put what came in the form, ask about what both typed, and let what was saved be what the fields came with.
    fn together_apply(&mut self, share: &Share, kinds: &BTreeMap<String, Kind>, values: Values) {
        let fields: BTreeMap<String, (String, Kind, Written)> = self
            .shared_fields(share, kinds)
            .map(|(field, kind)| (field.name.clone(), (field.id.clone(), kind, self.written(field, kind))))
            .collect();
        let mut asked = Vec::new();
        for (name, mine) in &values.asks {
            let Some((id, _, written)) = fields.get(name) else {
                continue;
            };
            let theirs = values.puts.get(name).and_then(|value| written.shown(value));
            if let (Some(mine), Some(theirs)) = (written.shown(mine), theirs) {
                asked.push(self.typed_over(id, &mine, &theirs, true));
            }
        }
        for (name, value) in &values.puts {
            if let Some((id, kind, written)) = fields.get(name) {
                if let Some(shown) = written.shown(value) {
                    self.put_theirs(id, *kind, shown);
                }
            }
        }
        for name in &values.saved {
            if let Some((id, _, _)) = fields.get(name) {
                self.edits.stands(id);
            }
        }
        // the last pushed is the first asked
        for field in asked.into_iter().rev() {
            self.ask_typed(field);
        }
    }

    /// A field takes another's value. The user stays where they are in a longer text.
    fn put_theirs(&mut self, id: &str, kind: Kind, shown: String) {
        let old = self.edits.get(id).to_string();
        if old == shown {
            return;
        }
        if kind == Kind::Long {
            let place = |at: usize| moved(&old, &shown, at);
            if let Some(cursor) = self.cursors.get_mut(id) {
                *cursor = place(*cursor);
            }
            if let Some(state) = self.field_edits.get_mut(id) {
                state.anchor = state.anchor.map(place);
            }
        } else {
            self.cursors.remove(id);
            if let Some(state) = self.field_edits.get_mut(id) {
                state.anchor = None;
            }
        }
        // an undo names places in the text as it was
        if let Some(state) = self.field_edits.get_mut(id) {
            state.history = crate::edit::History::default();
        }
        self.edits.set(id, shown);
        self.after_edit(id);
        let asked = |field: &&String| {
            self.lanes.busy(&Purpose::Options((*field).clone()))
                || self.lanes.busy(&Purpose::ValueUrl((*field).clone()))
        };
        let name = self
            .index
            .fields
            .get(id)
            .map(|field| field.name.clone())
            .unwrap_or_default();
        let follow: Vec<String> = self
            .index
            .fields
            .values()
            .filter(|field| forms::depends_on(field, &name))
            .map(|field| &field.id)
            .filter(asked)
            .cloned()
            .collect();
        self.together.kept.extend(follow);
        if self.focus_id() == id {
            self.follow_area_cursor(id);
        }
    }

    /// Whether the answer that came for a field leaves its value alone, as another's choice asked for it.
    pub(super) fn together_keeps(&mut self, field: &str) -> bool {
        self.together.kept.remove(field)
    }

    // ---- saves ----

    fn share_of(&self, form: &str) -> Option<&Share> {
        self.together
            .shares
            .values()
            .find(|share| share.form == form && share.room.is_joined())
    }

    /// Who is saving the form now, so it is not sent.
    pub(super) fn together_held(&self, form: &str) -> Option<String> {
        let by = self.share_of(form)?.room.saving_by(Instant::now())?;
        Some(self.name_of_mark(by))
    }

    /// The form is sent.
    pub(super) fn together_saving(&mut self, form: &str) {
        self.together_save(form, |room, values| room.save(values, Instant::now()));
    }

    /// The answer to that came. The fields that were shared, which keep what they show: what was typed in one since it was
    /// sent is not saved yet.
    pub(super) fn together_saved(&mut self, form: &str, ok: bool) -> BTreeSet<String> {
        self.together_save(form, |room, values| room.saved(ok, values).into_iter().collect())
    }

    fn together_save(&mut self, form: &str, say: impl FnOnce(&mut Room, &mut Values) -> Vec<Json>) -> BTreeSet<String> {
        let found = self
            .together
            .shares
            .iter()
            .find(|(_, share)| share.form == form && share.room.is_joined());
        let Some((key, mut share)) = found.map(|(key, share)| (key.clone(), share.clone())) else {
            return BTreeSet::new();
        };
        let kinds = share.room.kinds().clone();
        let mut values = self.together_values(&share, &kinds);
        for mut message in say(&mut share.room, &mut values) {
            message["key"] = Json::from(key.as_str());
            message["tab"] = Json::from(self.watch_tab());
            self.frames_out.push(message);
        }
        let fields = self
            .shared_fields(&share, &kinds)
            .map(|(field, _)| field.id.clone())
            .collect();
        self.together_apply(&share, &kinds, values);
        self.together.shares.insert(key, share);
        fields
    }

    /// Whether what a field shows is of the draft, so a screen that comes again asks nothing about it: another put it
    /// there, or another's save in the room changed the screen.
    pub(super) fn together_settled(&self, field: &str) -> bool {
        let Some(info) = self.index.fields.get(field) else {
            return false;
        };
        let share = info.form.as_ref().and_then(|form| self.share_of(form));
        share.is_some_and(|share| {
            share.room.is_theirs(&info.name) || (share.room.shares(&info.name) && share.room.just_saved(Instant::now()))
        })
    }

    /// Whether the screen holds an edit of the user's own that is not saved. What another typed is theirs to save too.
    pub(super) fn has_own_edits(&self) -> bool {
        self.edits.dirty_keys().any(|key| {
            let node = key.split('#').next().unwrap_or(key);
            let theirs = self.index.fields.get(node).and_then(|info| {
                let share = self.share_of(info.form.as_ref()?)?;
                Some(share.room.is_theirs(&info.name))
            });
            !theirs.unwrap_or(false)
        })
    }

    // ---- who and where ----

    /// Edit the record of the form the user is in, or of the screen's, together with others from now on, or no more.
    pub(super) fn toggle_together(&mut self) {
        let here = self
            .focus()
            .and_then(|item| self.index.form_of(&item.node))
            .map(|form| form.id.clone())
            .unwrap_or_default();
        let shares = self.together.shares.values();
        let found = shares
            .max_by_key(|share| (share.form == here, share.shown, !share.room.offers().is_empty()))
            .map(|share| (share.record.clone(), share.shown));
        let Some((record, shown)) = found else {
            self.set_message("No form here is edited together".to_string(), true);
            return;
        };
        if self.together.records.remove(&record) {
            self.set_message("What the form shows is yours alone now".to_string(), false);
            return;
        }
        self.together.records.insert(record);
        let text = if shown {
            "Others who have it open may join, and see what you type"
        } else {
            "Open the form to edit it together"
        };
        self.set_message(text.to_string(), false);
    }

    /// The others who are in a field, by the names this user may see.
    pub fn others_in(&self, field: &str) -> Vec<String> {
        let Some(info) = self.index.fields.get(field) else {
            return Vec::new();
        };
        let share = info.form.as_ref().and_then(|form| self.share_of(form));
        let peers = share.map(|share| share.room.peers()).unwrap_or_default();
        peers
            .iter()
            .filter(|(_, at)| *at == info.name)
            .map(|(mark, _)| self.name_of_mark(mark))
            .collect()
    }

    /// What the title line says of who edits together.
    pub(super) fn together_notice(&self) -> Option<Notice> {
        let named = |marks: &BTreeSet<&str>| {
            let names: Vec<String> = marks.iter().take(NAMED).map(|mark| self.name_of_mark(mark)).collect();
            let more = marks.len().saturating_sub(NAMED);
            let more = if more > 0 { format!(" +{more}") } else { String::new() };
            format!("{}{more}", names.join(", "))
        };
        let shares = || self.together.shares.values();
        if shares().any(|share| share.room.is_joined()) {
            let joined = shares().filter(|share| share.room.is_joined());
            let peers: BTreeSet<&str> = joined
                .flat_map(|share| share.room.peers())
                .map(|(mark, _)| mark.as_str())
                .collect();
            return Some(if peers.is_empty() {
                Notice {
                    text: "Editing together, nobody else yet".to_string(),
                    short: "Together".to_string(),
                    hint: String::new(),
                }
            } else {
                Notice {
                    text: format!("Editing with {}", named(&peers)),
                    short: format!("With {}", peers.len()),
                    hint: String::new(),
                }
            });
        }
        let offers: BTreeSet<&str> = shares()
            .filter(|share| !self.together.records.contains(&share.record))
            .flat_map(|share| share.room.offers())
            .map(String::as_str)
            .collect();
        if offers.is_empty() {
            return None;
        }
        let key = self.key_label(Action::Together);
        Some(Notice {
            text: format!("{} edits a form here, {key} joins", named(&offers)),
            short: format!("{key} joins"),
            hint: String::new(),
        })
    }

    /// How the user begins to edit with those who are at the record, when the screen has a form of it.
    pub(super) fn together_hint(&self) -> String {
        let any = self
            .together
            .shares
            .values()
            .any(|share| !self.together.records.contains(&share.record));
        if any {
            format!(", {} edits together", self.key_label(Action::Together))
        } else {
            String::new()
        }
    }
}

/// A question about a field both typed in.
impl Session {
    pub(super) fn ask_typed(&mut self, field: TypedOver) {
        // one still open for the field is asked with the newer value
        self.overlays.retain(|overlay| match overlay {
            Overlay::Confirm(confirm) => !confirm.is_about(&field.key),
            _ => true,
        });
        self.overlays.push(Overlay::Confirm(Confirm::changed(field)));
    }
}
