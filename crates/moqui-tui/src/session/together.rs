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
//! A form is joined while it is on screen, and one in a dialog while that is open. What of a field is the user's own and what
//! is the others' is the room's to say ([`crate::together`]); here it is asked by all that treats edits as the user's: what
//! is lost by leaving, given up, saved, or asked about.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use super::watch::{text_of, Notice};
use super::{Overlay, Session, Timer};
use crate::forms::{self, FieldInfo, FormInfo, Scope};
use crate::keys::Action;
use crate::model::Widget;
use crate::state::{Confirm, Purpose, Save, TypedOver};
use crate::together::{moved, Kind, Room, Values, Written};
use crate::watch::Window;

/// The people named on the title line.
const NAMED: usize = 3;
/// A connection that is there again is given a moment before the rooms are joined again.
const AGAIN: Duration = Duration::from_millis(300);
/// A save waits this long for the answer that all that was typed is in the draft.
const SETTLES: Duration = Duration::from_millis(1500);
/// The bytes of a message on a form that the server reads (`MAX_FRAME` of moqui-host's notws/form.rs).
const MOST_SENT: usize = 128 * 1024;
/// A time so many milliseconds from now is the present one: it has no seconds, and the server's clock is not this one.
const PRESENT: i64 = 3 * 60 * 1000;

/// A form others may fill in with the user, by the key the server gave it.
#[derive(Clone, Debug, Default)]
struct Share {
    form: String,
    /// What it is edited together with: the record of the screen, entity and id.
    record: (String, String),
    /// It is on screen, not in a closed dialog.
    shown: bool,
    room: Room,
    /// What the fields showed as the save on its way was sent, by their ids.
    posted: BTreeMap<String, String>,
}

/// A save that waits until what was typed is in the draft.
#[derive(Clone, Debug)]
struct Waiting {
    save: Save,
    until: Instant,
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
    waiting: Option<Waiting>,
    /// That save goes now.
    going: bool,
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
        // before a form is left whose dialog was closed meanwhile
        self.together_go(now);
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
            let values = self.together_values(&share, &share.room.kinds());
            let mut say = Vec::new();
            let wanted = self.together.records.contains(&share.record);
            if !(share.shown && wanted) {
                // whoever stops has what the form shows as their own; who only closes its dialog did not type it
                let theirs = share.room.all_theirs(&values);
                say = share.room.leave(&values, now);
                if wanted && !theirs.is_empty() {
                    self.together_put_back(&mut share, &theirs);
                }
            } else if share.room.is_joined() {
                say = share.room.turn(&values, now);
                let form = self.index.forms.get(&share.form);
                let within = form.is_some_and(|form| form.fields.contains(&focus.0));
                say.extend(share.room.focus(if within { &focus.1 } else { "" }));
            } else if self.window != Window::Gone {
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
        let here = self.window != Window::Gone;
        let due = self
            .together
            .shares
            .values()
            .filter(|_| here)
            .filter_map(|share| share.room.due());
        // while another transition is on its way it goes with the answer to that
        let free = !self.lanes.busy(&Purpose::Transition);
        let waits = self.together.waiting.as_ref().filter(|_| free);
        match due.chain(waits.map(|waiting| waiting.until)).min() {
            Some(at) => self.set_timer(Timer::Together, at),
            None => {
                self.timers.remove(&Timer::Together);
            }
        }
        for message in out {
            self.together_say(message);
        }
    }

    /// Send the word of a room, which has its key. One the server would not read is answered here, as it answers a text that
    /// is too long.
    fn together_say(&mut self, mut message: Json) {
        message["tab"] = Json::from(self.watch_tab());
        if text_of(&message, "form") == "set" && message.to_string().len() > MOST_SENT {
            message["form"] = Json::from("ack");
            message["refused"] = Json::from(true);
            self.together_push(&message);
        } else {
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
                room: Room::new(),
                posted: BTreeMap::new(),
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
                    if share.form != gone.form {
                        // the same record's other form, whose fields hold nothing of the draft
                        let values = self.together_values(&gone, &gone.room.kinds());
                        let theirs = gone.room.all_theirs(&values);
                        self.together_put_back(&mut gone, &theirs);
                        gone.room.remade(now);
                    }
                    (share.room, share.posted) = (gone.room, gone.posted);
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

    /// The session is in no window any more: the rooms are left, with all that was typed. Or it is in one again, and comes
    /// back to them.
    pub(super) fn together_window(&mut self, now: Instant) {
        if self.window != Window::Gone {
            self.together_lost(now);
            return;
        }
        for key in self.together.shares.keys().cloned().collect::<Vec<_>>() {
            let Some(mut share) = self.together.shares.remove(&key) else {
                continue;
            };
            let values = self.together_values(&share, &share.room.kinds());
            let out = share.room.away(&values, now);
            self.together.shares.insert(key.clone(), share);
            for mut message in out {
                message["key"] = Json::from(key.as_str());
                self.together_say(message);
            }
        }
    }

    /// The fields begin anew with the values of a screen gone to: what they show is not typed, and the draft comes again.
    pub(super) fn together_remade(&mut self) {
        let now = Instant::now();
        self.together.reread.clear();
        for share in self.together.shares.values_mut() {
            share.room.remade(now);
        }
    }

    /// The screen is about to be read again: what the user changed until now is theirs.
    pub(super) fn together_before(&mut self) {
        self.together_each(|room, values| room.notice(values, Instant::now()));
    }

    /// The screen was read again, with the edits kept.
    pub(super) fn together_reread_values(&mut self) {
        self.together_each(|room, values| room.reread(values));
    }

    fn together_each(&mut self, act: impl Fn(&mut Room, &Values)) {
        for key in self.together.shares.keys().cloned().collect::<Vec<_>>() {
            if let Some(mut share) = self.together.shares.remove(&key) {
                let values = self.together_values(&share, &share.room.kinds());
                act(&mut share.room, &values);
                self.together.shares.insert(key, share);
            }
        }
    }

    /// These fields of a form show again what the screen came with.
    fn together_put_back(&mut self, share: &mut Share, names: &BTreeSet<String>) {
        let ids: Vec<String> = self
            .shared_fields(share, &share.room.kinds())
            .filter(|(field, _)| names.contains(&field.name))
            .map(|(field, _)| field.id.clone())
            .collect();
        self.edits.drop_keys(&ids);
        for id in &ids {
            self.cursors.remove(id);
            self.field_edits.remove(id);
        }
        let values = self.together_values(share, &share.room.kinds());
        share.room.reread(&values);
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
        let kinds = Room::kinds_of(message).unwrap_or_else(|| share.room.kinds());
        let mut values = self.together_values(&share, &kinds);
        let stays = share.room.hear(message, &mut values, now);
        // what others saved while the user was away the form stands on, and is read again as if it was now
        let saved = !values.saved.is_empty();
        self.together_apply(&share, &kinds, values);
        for mut message in share.room.answers() {
            message["key"] = Json::from(key.as_str());
            message["tab"] = Json::from(self.watch_tab());
            self.frames_out.push(message);
        }
        if !stays {
            self.together.records.remove(&share.record);
        }
        // the screen another's save changed is read again by itself
        let kind = text_of(message, "form");
        if (kind == "saved" && share.room.just_saved(now)) || (kind == "joined" && saved) {
            self.together.reread.insert(share.form.clone());
        }
        self.together.shares.insert(key, share);
        self.together_go(now);
    }

    /// Read the forms that another saved again, when no list of choices is open that the screen would close, and no other
    /// screen is on its way, which would not come then.
    fn together_reread(&mut self) {
        if self.together.reread.is_empty()
            || matches!(self.overlays.last(), Some(Overlay::DropDown(_) | Overlay::Find(_)))
            || self.lanes.busy(&Purpose::Level)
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
            mask: match &field.widget {
                Widget::TextLine { mask, .. } => mask.clone(),
                _ => String::new(),
            },
            options,
        }
    }

    /// Whether a date and time a field shows is the present one, give or take what clocks differ.
    pub(super) fn is_present(&self, field: &FieldInfo, value: &str) -> bool {
        let timed =
            matches!(&field.widget, Widget::DateTime { date_type, .. } if date_type != "date" && date_type != "time");
        let at = if timed && !value.is_empty() {
            self.written(field, Kind::Instant).out(value)
        } else {
            None
        };
        at.and_then(|at| at.as_i64())
            .is_some_and(|at| (jiff::Timestamp::now().as_millisecond() - at).abs() <= PRESENT)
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
            if self.edits.is_dirty(&field.id) && given.is_none_or(|given| given != shown) {
                values.edited.insert(field.name.clone());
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
        for name in &values.asks {
            let Some((id, _, written)) = fields.get(name) else {
                continue;
            };
            if let Some(theirs) = values.puts.get(name).and_then(|value| written.shown(value)) {
                asked.push(self.typed_over(id, self.edits.get(id), &theirs, true));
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
        for name in &values.passed {
            if let Some((id, posted)) = fields.get(name).and_then(|(id, ..)| Some((id, share.posted.get(id)?))) {
                self.edits.came_with(id, posted.clone());
            }
        }
        if let Some((id, ..)) = values.refused.first().and_then(|name| fields.get(name)) {
            let label = self.typed_over(id, "", "", false).label;
            self.set_message(
                format!("{label} is too long to edit together: the others do not see what you typed in it"),
                true,
            );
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
        self.search_label(id);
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

    /// The answer that comes for a field leaves its value alone.
    pub(super) fn together_keep(&mut self, field: &str) {
        self.together.kept.insert(field.to_string());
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

    /// Who is saving the form now, so it is not sent. A save that waited goes though another began one meanwhile: they
    /// have the same draft, and neither would go else.
    pub(super) fn together_held(&self, form: &str) -> Option<String> {
        if self.together.going {
            return None;
        }
        let by = self.share_of(form)?.room.saving_by(Instant::now())?;
        Some(self.name_of_mark(by))
    }

    /// The form is about to be sent. Whether that waits until the draft has all that was typed ([`Self::together_go`]).
    pub(super) fn together_waits(&mut self, form: &str, save: impl FnOnce() -> Save) -> bool {
        if self.together.going {
            return false;
        }
        if self
            .together
            .waiting
            .as_ref()
            .is_some_and(|waiting| waiting.save.form == form)
        {
            return true;
        }
        let now = Instant::now();
        self.together_save(form, |room, values| room.save(values, now));
        if self.share_of(form).is_none_or(|share| share.room.settled()) {
            return false;
        }
        let until = now + SETTLES;
        self.together.waiting = Some(Waiting { save: save(), until });
        self.set_timer(Timer::Together, until);
        true
    }

    /// Send the form that waits, when it need not any more: all is in the draft, no answer comes, or the form is left.
    fn together_go(&mut self, now: Instant) {
        let Some(waiting) = &self.together.waiting else {
            return;
        };
        let form = &waiting.save.form;
        let shown = self.index.forms.get(form).is_some_and(|form| self.form_is_shown(form));
        let settled = self.share_of(form).is_none_or(|share| share.room.settled());
        if settled || !shown || now >= waiting.until {
            self.together_go_now();
        }
    }

    /// Whether a save waits: it is as one on its way, so nothing else is submitted.
    pub(super) fn together_is_waiting(&self) -> bool {
        self.together.waiting.is_some() && !self.together.going
    }

    /// A transition was answered: a save that waited longer than that goes now.
    pub(super) fn together_goes_on(&mut self) {
        if self.together.waiting.is_some() {
            self.set_timer(Timer::Together, Instant::now());
        }
    }

    /// Send the form that waits, as the user goes to another screen.
    pub(super) fn together_go_now(&mut self) {
        if self.lanes.busy(&Purpose::Transition) {
            return;
        }
        let Some(waiting) = self.together.waiting.take() else {
            return;
        };
        let form = waiting.save.form.clone();
        self.together.going = true;
        self.save_anyway(waiting.save);
        self.together.going = false;
        // it was not sent after all: the others wait for it no more
        if !self.lanes.busy(&Purpose::Transition) {
            self.together_save(&form, |room, _| room.not_sent().into_iter().collect());
        }
    }

    /// The form is sent.
    pub(super) fn together_saving(&mut self, form: &str) {
        let fields = self.together_save(form, |room, values| {
            room.posted(values);
            Vec::new()
        });
        let posted = fields.into_iter().map(|id| {
            let text = self.edits.get(&id).to_string();
            (id, text)
        });
        let posted = posted.collect();
        if let Some(share) = self.together.shares.values_mut().find(|share| share.form == form) {
            share.posted = posted;
        }
    }

    /// The answer to that came. The fields that were shared, which keep what they show: what was typed in one since it was
    /// sent is not saved yet.
    pub(super) fn together_saved(&mut self, form: &str, ok: bool) -> BTreeSet<String> {
        self.together_save(form, |room, values| room.saved(ok, values).into_iter().collect())
    }

    fn together_save(&mut self, form: &str, say: impl FnOnce(&mut Room, &mut Values) -> Vec<Json>) -> BTreeSet<String> {
        // out of the room too, or without a connection: what was saved is told to the others later
        let found = self.together.shares.iter().find(|(_, share)| share.form == form);
        let Some((key, mut share)) = found.map(|(key, share)| (key.clone(), share.clone())) else {
            return BTreeSet::new();
        };
        let kinds = share.room.kinds();
        let mut values = self.together_values(&share, &kinds);
        let out = say(&mut share.room, &mut values);
        let fields = self
            .shared_fields(&share, &kinds)
            .map(|(field, _)| field.id.clone())
            .collect();
        self.together_apply(&share, &kinds, values);
        self.together.shares.insert(key.clone(), share);
        for mut message in out {
            message["key"] = Json::from(key.as_str());
            self.together_say(message);
        }
        fields
    }

    // ---- whose a value is ----

    /// The form that shares a field with others now, or did until the connection was lost, and the field's value there.
    fn shared_value(&self, info: &FieldInfo) -> Option<(&Share, Option<Json>)> {
        let form = info.form.as_ref()?;
        let share = self.together.shares.values().find(|share| share.form == *form)?;
        let kind = share.room.kind(&info.name)?;
        Some((share, self.written(info, kind).out(self.edits.get(&info.id))))
    }

    /// Whether the value a field shows is one that another put there.
    pub(super) fn is_anothers(&self, key: &str) -> bool {
        let node = key.split('#').next().unwrap_or(key);
        let shared = self
            .index
            .fields
            .get(node)
            .and_then(|info| Some((info, self.shared_value(info)?)));
        shared.is_some_and(|(info, (share, now))| share.room.is_theirs(&info.name, now.as_ref()))
    }

    /// Whether a screen that comes again with `fresh` for a field asks nothing about what it shows: another put that there,
    /// another's save in the room changed the screen, or the two values are one, written otherwise.
    pub(super) fn together_settled(&self, field: &str, fresh: &str) -> bool {
        let Some(info) = self.index.fields.get(field) else {
            return false;
        };
        let Some((share, now)) = self.shared_value(info) else {
            return false;
        };
        let same = share.room.kind(&info.name).is_some_and(|kind| {
            let written = self.written(info, kind);
            let was = written.out(self.edits.original(field));
            was.is_some() && was == written.out(fresh)
        });
        same || share.room.is_theirs(&info.name, now.as_ref())
            || (share.room.shares(&info.name) && share.room.just_saved(Instant::now()))
    }

    /// The fields that hold an edit of the user's own that is not saved. What another typed is theirs to save too.
    pub(super) fn own_edits(&self) -> impl Iterator<Item = &String> {
        self.edits.dirty_keys().filter(|key| !self.is_anothers(key))
    }

    pub(super) fn has_own_edits(&self) -> bool {
        self.own_edits().next().is_some()
    }

    /// Give the user's own edits up. The records they are in are edited together no more, and the draft keeps what it has:
    /// a longer text the user typed in holds the others' too, and to put the fields back in the room would take that from
    /// all. Answers whether there was one.
    pub(super) fn give_up_edits(&mut self) -> bool {
        self.together.waiting = None;
        let own: Vec<String> = self.own_edits().cloned().collect();
        let holds_own = |share: &Share| {
            let form = self.index.forms.get(&share.form);
            form.is_some_and(|form| {
                own.iter()
                    .any(|key| form.fields.iter().any(|id| key.split('#').next() == Some(id.as_str())))
            })
        };
        let left: BTreeSet<(String, String)> = self
            .together
            .shares
            .values()
            .filter(|share| holds_own(share))
            .map(|share| share.record.clone())
            .filter(|record| self.together.records.contains(record))
            .collect();
        let tab = Json::from(self.watch_tab());
        for (key, share) in &mut self.together.shares {
            if left.contains(&share.record) {
                if let Some(mut message) = share.room.quit() {
                    (message["key"], message["tab"]) = (Json::from(key.as_str()), tab.clone());
                    self.frames_out.push(message);
                }
            }
        }
        self.together.records.retain(|record| !left.contains(record));
        let kept: BTreeSet<String> = self
            .edits
            .dirty_keys()
            .filter(|key| self.is_anothers(key))
            .cloned()
            .collect();
        self.edits.reset_but(&kept);
        self.cursors.retain(|key, _| kept.contains(key));
        self.field_edits.retain(|key, _| kept.contains(key));
        !left.is_empty()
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
