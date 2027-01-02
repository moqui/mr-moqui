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

//! Form submits, their answers, and what a field's change sets off: depends-on options and visible-when.

use std::collections::BTreeMap;

use super::{Intent, Overlay, Session, Submitted};
use crate::forms::{self, FocusKind, Scope};
use crate::link::{LinkCall, LinkError, TransitionOutcome};
use crate::model::{Choice, Widget};
use crate::nav::Location;
use crate::state::{Confirm, Purpose, Save, Then};

impl Session {
    // ---- forms ----

    pub(super) fn submit_form_of(&mut self, key: &str, then: Option<Then>, confirmed: bool) {
        let node = key.split('#').next().unwrap_or(key);
        if !confirmed {
            if let Some(Widget::Submit { confirm, .. }) = self.field_widget(node) {
                if !confirm.is_empty() {
                    let ask = Confirm::ask(confirm.clone(), Then::Submit(node.to_string()));
                    self.overlays.push(Overlay::Confirm(ask));
                    return;
                }
            }
        }
        let Some(form) = self
            .index
            .form_of(node)
            .map(|form| form.id.clone())
            .or_else(|| self.component_form(node))
        else {
            return;
        };
        // The browser posts the pressed button with its field name as both name and value (Java's submit macro), which a
        // transition tests to tell its buttons apart (a form with a Set Authorized and a Set Delivered button).
        let pressed = match (self.field_widget(node), self.index.fields.get(node)) {
            (Some(Widget::Submit { .. }), Some(field)) if !field.name.is_empty() => Some(field.name.clone()),
            _ => None,
        };
        self.submit_form_with(&form, then, pressed);
    }

    pub(super) fn submit_form(&mut self, form_id: &str, then: Option<Then>) {
        self.submit_form_with(form_id, then, None);
    }

    pub(super) fn submit_form_with(&mut self, form_id: &str, then: Option<Then>, pressed: Option<String>) {
        if self.lanes.busy(&Purpose::Transition) || self.together_is_waiting() {
            return;
        }
        let Some(form) = self.index.forms.get(form_id).cloned() else {
            return;
        };
        let values = |key: &str| self.edits.get(key).to_string();
        let marks = forms::check(&self.index, &form.fields, &values);
        if !marks.is_empty() {
            self.apply_marks(marks, true);
            return;
        }
        let mut fields = forms::posted(
            &self.index,
            &form.fields,
            &form.hidden,
            &values,
            form.exclude_empty_fields,
        );
        for id in &form.fields {
            if let Some(field) = self.index.fields.get(id).filter(|field| forms::is_merged(field)) {
                fields.insert(format!("{}_base", field.name), self.edits.original(id).to_string());
            }
        }
        if let Some(name) = &pressed {
            fields.insert(name.clone(), name.clone());
        }
        // A row action's form posts the selected rows as its list's selection parameter.
        if let Some(list) = &form.selection {
            match self.selection_parameters(list) {
                Some(selected) => fields.extend(selected),
                None => {
                    self.set_message(
                        "Select the rows first: Space selects a row, * all of them.".to_string(),
                        true,
                    );
                    return;
                }
            }
        }
        if form.transition_url.is_empty() {
            // A find form: the screen again, with the form's fields as its parameters, from the first page.
            let mut parameters = self.parameters().clone();
            for (name, value) in fields {
                if value.is_empty() {
                    parameters.remove(&name);
                } else {
                    parameters.insert(name, value);
                }
            }
            parameters.remove("pageIndex");
            self.reload_with(parameters);
            return;
        }
        if form.method.eq_ignore_ascii_case("get") {
            // A form that goes to a screen, not a transition: that screen, with the form's fields as its parameters.
            let mut location = Location::of_url(&form.transition_url);
            for (name, value) in fields {
                if value.is_empty() {
                    location.parameters.remove(&name);
                } else {
                    location.parameters.insert(name, value);
                }
            }
            self.request_level(&location.path, location.parameters, Intent::Navigate { history: true });
            return;
        }
        let save = || Save {
            form: form_id.to_string(),
            then: then.clone(),
            pressed: pressed.clone(),
        };
        if form.writes && !self.watch_may_save(&form, save) {
            return;
        }
        if form.writes {
            if let Some(by) = self.together_held(form_id) {
                self.set_message(format!("{by} is saving this form, save again in a moment"), true);
                return;
            }
        }
        // what was typed a moment ago is to be in the draft first
        if self.together_waits(form_id, save) {
            return;
        }
        let keys: Vec<String> = form
            .fields
            .iter()
            .filter_map(|id| self.index.fields.get(id))
            .flat_map(forms::field_keys)
            .collect();
        let sent = |key: &String| (key.clone(), self.edits.get(key).to_string());
        let stays_with = form.background_submit.then(|| keys.iter().map(sent).collect());
        self.submitted = Some(Submitted {
            form: form.id.clone(),
            keys,
            submit_message: form.submit_message.clone(),
            stays_with,
            background_hide_id: form.background_hide_id.clone(),
            background_reload_id: form.background_reload_id.clone(),
            then,
            sent_from: self.cursor_text(),
        });
        self.lanes.push(
            Purpose::Transition,
            LinkCall::Transition {
                url: form.transition_url.clone(),
                method: form.method.clone(),
                fields,
            },
        );
        self.together_saving(form_id);
    }

    /// The find dialog of a list: the list again with its header fields as parameters.
    pub(super) fn submit_find(&mut self, list_id: &str) {
        let Some(list) = self.list(list_id) else {
            return;
        };
        let mut ids = Vec::new();
        crate::model::walk(&list.header_fields, &mut |node| {
            if let crate::model::Node::Field { id, .. } = node {
                ids.push(id.clone());
            }
        });
        let values = |key: &str| self.edits.get(key).to_string();
        let marks = forms::check(&self.index, &ids, &values);
        if !marks.is_empty() {
            self.apply_marks(marks, true);
            return;
        }
        let fields = forms::posted(&self.index, &ids, &[], &values, false);
        let mut parameters = self.parameters().clone();
        for (name, value) in fields {
            if value.is_empty() || value == "N" && name.ends_with("_not") {
                parameters.remove(&name);
            } else {
                parameters.insert(name, value);
            }
        }
        parameters.remove("pageIndex");
        // a find field left empty leaves its operator and its case and not flags out too, so the URL holds only the
        // finds that are made
        let made = |base: &str, parameters: &BTreeMap<String, String>| {
            ["", "_from", "_thru", "_period", "_poffset"].iter().any(|end| {
                parameters
                    .get(&format!("{base}{end}"))
                    .is_some_and(|value| !value.is_empty())
            })
        };
        let flags: Vec<String> = parameters
            .keys()
            .filter(|key| {
                ["_op", "_ic", "_not"]
                    .iter()
                    .find_map(|end| key.strip_suffix(end))
                    .is_some_and(|base| !made(base, &parameters))
            })
            .cloned()
            .collect();
        for key in flags {
            parameters.remove(&key);
        }
        self.reload_with(parameters);
    }

    pub(super) fn transition_reply(&mut self, result: Result<TransitionOutcome, LinkError>) {
        let submitted = self.submitted.take();
        self.together_goes_on();
        let done = matches!(&result, Ok(outcome)
            if outcome.messages.errors.is_empty() && outcome.messages.validation_errors.is_empty());
        // the fields others fill in too: they keep what they show, which is of the draft
        let shared = submitted
            .as_ref()
            .map(|submitted| self.together_saved(&submitted.form, done))
            .unwrap_or_default();
        let mut outcome = match result {
            Ok(outcome) => outcome,
            Err(err) => {
                self.set_message(err.to_string(), true);
                return;
            }
        };
        self.place_refusals(submitted.as_ref(), &mut outcome.messages);
        let is_there = submitted
            .as_ref()
            .is_some_and(|done| done.sent_from == self.cursor_text());
        if !outcome.messages.validation_errors.is_empty() {
            let named: Vec<(String, String)> = outcome
                .messages
                .validation_errors
                .iter()
                .map(|err| {
                    let id = submitted
                        .as_ref()
                        .and_then(|done| self.index.forms.get(&done.form))
                        .and_then(|form| {
                            form.fields
                                .iter()
                                .find(|id| self.index.fields.get(*id).is_some_and(|field| field.name == err.field))
                        })
                        .cloned()
                        .unwrap_or_else(|| err.field.clone());
                    (id, err.message.clone())
                })
                .collect();
            // An error for a field the form does not show is on the message line, not lost.
            let unshown: Vec<String> = named
                .iter()
                .filter(|(id, _)| !self.index.fields.contains_key(id))
                .map(|(id, text)| format!("{id}: {text}"))
                .collect();
            // The error lines repeat each validation error (Java's toStringPretty, "Enter a name(for field Name"):
            // as the browser's placeFieldErrors, one that a field's mark already says is left out (an error for a
            // field not shown is on the line as `name: message` below).
            let placed: Vec<&str> = named.iter().map(|(_, text)| text.as_str()).collect();
            let mut line: Vec<String> = outcome
                .messages
                .errors
                .iter()
                .filter(|error| !placed.iter().any(|text| repeats_mark(error, text)))
                .cloned()
                .collect();
            // The line shows the first mark, unless the server sent a message or named a field this form does not show.
            let mut marks: Vec<(String, String)> = Vec::new();
            for (id, text) in named {
                match marks.iter_mut().find(|(other, _)| *other == id) {
                    Some((_, said)) if said.split("; ").any(|one| one == text) => {}
                    Some((_, said)) => *said = format!("{said}; {text}"),
                    None => marks.push((id, text)),
                }
            }
            self.apply_marks(marks, is_there);
            if is_there {
                self.select_refused(submitted.as_ref(), false);
            }
            line.extend(unshown);
            if !line.is_empty() {
                self.set_message(line.join("; "), true);
            }
            return;
        }
        if !outcome.messages.errors.is_empty() {
            // A service error with no field to mark. The edits stay for another try.
            self.set_message(outcome.messages.errors.join("; "), true);
            if is_there {
                self.select_refused(submitted.as_ref(), true);
            }
            return;
        }
        // A form with `background-submit` whose answer is this screen again, or none: the screen stays as it is, with what was
        // sent as the form's values. One filled in with others goes on as any form of theirs.
        let stays_with = submitted
            .as_ref()
            .filter(|done| done.then.is_none() && !self.together_goes_with(&done.form))
            .filter(|done| outcome.screen_url.is_empty() || self.is_here(&outcome, &done.form))
            .and_then(|done| done.stays_with.clone());
        if stays_with.is_none() {
            self.reload_parents();
        }
        // every message the transition sent, as errors are: a summary's details follow it (each 1099 vendor that
        // failed, after the count; ACC-UI-024), and the line and its history keep them all
        let text = Some(super::distinct_join(&outcome.messages.info))
            .filter(|text| !text.is_empty())
            .or_else(|| submitted.as_ref().map(|done| done.submit_message.clone()))
            .filter(|text| !text.is_empty())
            // A form saved; a link that posts (Run Job) did something, and saved nothing the user typed; a form whose
            // transition writes nothing (a find on the screen itself, a read-only transition) saved nothing to say.
            .unwrap_or_else(|| match &submitted {
                Some(done) if done.form.is_empty() => "Done".to_string(),
                Some(done) if self.index.forms.get(&done.form).is_some_and(|form| !form.writes) => String::new(),
                _ => "Saved".to_string(),
            });
        // The dialog the form was in, and whether it stays open (`keep-open`, plans/archive/MR-Upgrade-Framework.md F7) with the
        // names of the fields that keep what the user typed (`keep-values`).
        let dialog = submitted
            .as_ref()
            .and_then(|done| self.index.forms.get(&done.form))
            .and_then(|form| {
                self.index.order.iter().find_map(|item| match &item.scope {
                    Scope::Dialog(id) if form.fields.contains(&item.node) => Some(id.clone()),
                    _ => None,
                })
            });
        let keep = dialog
            .as_ref()
            .and_then(|id| self.index.keep_open.get(id).map(|names| (id.clone(), names.clone())));
        if let Some(done) = &submitted {
            let kept = keep
                .as_ref()
                .map(|(_, names)| self.kept_keys(&done.form, names))
                .unwrap_or_default();
            let stays = |key: &&String| kept.contains(key) || shared.contains(*key);
            let mut dropped: Vec<String> = done.keys.iter().filter(|key| !stays(key)).cloned().collect();
            if let Some(sent) = stays_with.clone().filter(|_| keep.is_none()) {
                for (key, value) in sent {
                    self.edits.saved_here(&key, value);
                }
                dropped.clear();
            }
            self.edits.drop_keys(&dropped);
            for key in &dropped {
                self.cursors.remove(key);
                self.field_edits.remove(key);
            }
            self.edits.clear_marks();
            if !done.background_hide_id.is_empty() && keep.as_ref().is_none_or(|(id, _)| id != &done.background_hide_id)
            {
                // as its author calls it: in the body of a container its id is after that one's
                let hide = done.background_hide_id.clone();
                let hides = |id: &str| {
                    id.strip_suffix(hide.as_str())
                        .is_some_and(|before| before.is_empty() || before.ends_with('/'))
                };
                self.overlays
                    .retain(|overlay| !matches!(overlay, Overlay::Dialog(id) if hides(id)));
            }
        }
        // A saved row's editor, and a row action's selection, are done with. So is the dialog the form was in: in the
        // browser the screen comes again and its dialogs are closed. A keep-open dialog stays, its form started again.
        self.overlays.retain(|overlay| !matches!(overlay, Overlay::Row(..)));
        if let Some(dialog) = dialog.as_ref().filter(|_| keep.is_none()) {
            self.overlays
                .retain(|overlay| overlay != &Overlay::Dialog(dialog.clone()));
        }
        if let Some(list) = submitted
            .as_ref()
            .and_then(|done| self.index.forms.get(&done.form))
            .and_then(|form| form.selection.clone())
        {
            self.selected.remove(&list);
        }
        self.drop_closed_extras();
        let then = submitted.as_ref().and_then(|done| done.then.clone());
        let reload_id = submitted
            .as_ref()
            .map(|done| done.background_reload_id.clone())
            .unwrap_or_default();
        // a form filled in with others goes on where the save comes back to its screen, with what was typed meanwhile
        let goes_on = submitted
            .as_ref()
            .is_some_and(|done| self.together_goes_with(&done.form) && self.is_here(&outcome, &done.form));
        match then {
            Some(Then::Navigate(url)) => self.navigate(&url, true),
            Some(Then::Quit) => self.quit = true,
            Some(Then::Back) => self.go_back_now(),
            // A form whose background-reload-id names a dynamic container on screen: that container loads again,
            // and the rest of the screen, with its edits, stays.
            _ if !reload_id.is_empty() && self.reload_container(&reload_id) => {}
            // `background-submit`: nothing else on the screen changed.
            _ if stays_with.is_some() => {}
            // This record again, in place, with what is typed elsewhere on it.
            _ if keep.is_none() && !goes_on && self.update_in_place(submitted.as_ref(), &outcome) => {}
            // A keep-open dialog stays on this screen: the screen again, so its list shows what was saved.
            _ if keep.is_none() && !outcome.screen_url.is_empty() && !goes_on => {
                let mut location = Location::of_url(&outcome.screen_url);
                location.parameters.extend(outcome.parameters.clone());
                self.focus_after_submit(submitted.as_ref(), &location.path);
                self.request_level(&location.path, location.parameters, Intent::Navigate { history: true });
            }
            // Staying here: the screen again, so it shows what was saved, as the web client does.
            _ => {
                if keep.is_none() {
                    let path = self.path().to_string();
                    self.focus_after_submit(submitted.as_ref(), &path);
                }
                self.reload();
            }
        }
        // A keep-open dynamic dialog asks for its body again (its form as new, focused when it comes).
        if let Some((id, _)) = &keep {
            self.open_dynamic(id);
        }
        self.rebuild_focus();
        // the first field of the dialog kept open (its focus-field first), for the next entry
        if keep.is_some() {
            let form = submitted.as_ref().map(|done| done.form.clone());
            self.focus_first_field_in_scope(form.as_deref());
        }
        if !text.is_empty() {
            self.set_message(text.clone(), false);
            // no screen is on its way that would take the message off the line
            if stays_with.is_none() {
                self.after_level = Some(text);
            }
        }
    }

    /// The refusals whose codes name a field that the form shows are marks there, as validation errors are, and no more lines of
    /// the errors. One of another field (the form does not have it, its `visible-when` hides it, its box is closed) stays a line.
    fn place_refusals(&self, submitted: Option<&Submitted>, messages: &mut crate::model::Messages) {
        let refusals = std::mem::take(&mut messages.field_refusals);
        let Some(form) = submitted.and_then(|done| self.index.forms.get(&done.form)) else {
            return;
        };
        if refusals.is_empty() {
            return;
        }
        let mut lines: Vec<String> = messages
            .errors
            .iter()
            .flat_map(|text| text.lines())
            .map(str::to_string)
            .collect();
        for refusal in refusals {
            let is_shown = form.fields.iter().any(|id| {
                self.index
                    .fields
                    .get(id)
                    .is_some_and(|field| field.name == refusal.field)
                    && self.focus.iter().any(|item| item.node == *id)
            });
            let at = lines.iter().position(|line| line.trim() == refusal.message);
            if let Some(at) = at.filter(|_| is_shown) {
                lines.remove(at);
                messages.validation_errors.push(refusal);
            }
        }
        messages.errors = lines;
    }

    /// The focus, and the text of the field it is in.
    fn cursor_text(&self) -> (String, String) {
        let key = self.focus_id().to_string();
        let text = self.buffer(&key).to_string();
        (key, text)
    }

    /// After a refusal the text of the field the cursor is in is selected, so the correction is typed over it, as in the browser.
    /// With no field marked (`to_focus_field`) the cursor goes to the form's `focus-field` first. A text area's text, which may
    /// be long, is not selected.
    fn select_refused(&mut self, submitted: Option<&Submitted>, to_focus_field: bool) {
        let Some(form) = submitted.and_then(|done| self.index.forms.get(&done.form)) else {
            return;
        };
        let wanted = self.focus.iter().position(|item| item.node == form.focus_field);
        match wanted {
            Some(at) if to_focus_field => self.focus_at = at,
            _ if to_focus_field => return,
            _ => {}
        }
        let of_form = |item: &&crate::forms::FocusItem| {
            item.kind == FocusKind::Text && form.fields.contains(&item.node) && !self.is_anothers(&item.key)
        };
        let Some(key) = self.focus().filter(of_form).map(|item| item.key.clone()) else {
            return;
        };
        let end = self.buffer(&key).chars().count();
        if end == 0 || matches!(self.field_widget(&key), Some(Widget::TextArea { .. })) {
            return;
        }
        self.cursors.insert(key.clone(), end);
        self.field_edits.entry(key).or_default().anchor = Some(0);
    }

    /// The answer of a save that is the same record again, on a screen that is not opted out (`update-in-place="false"`): the
    /// screen is read again as F5 reads it, keeping the other edits, the rows picked and the focus. False when it is another
    /// screen or record, by the browser's rule (`moqui.inPlace.samePage`): another path that does not open this one by default,
    /// or a parameter with another value. One the answer names with nothing in it is taken away.
    fn update_in_place(&mut self, submitted: Option<&Submitted>, outcome: &TransitionOutcome) -> bool {
        if !self.model().screen.update_in_place || outcome.screen_url.is_empty() {
            return false;
        }
        let mut to = Location::of_url(&outcome.screen_url);
        to.parameters.extend(outcome.parameters.clone());
        let here = self.nav.location();
        let Some(conditional) = self.names_here(&to.path) else {
            return false;
        };
        let dialog = to.parameters.remove("_openDialog").filter(|name| !name.is_empty());
        let (named, gone): (BTreeMap<_, _>, BTreeMap<_, _>) =
            to.parameters.into_iter().partition(|(_, value)| !value.is_empty());
        let mut parameters = here.parameters;
        parameters.remove("_openDialog");
        let other =
            |(name, value): (&String, &String)| parameters.get(name).is_some_and(|now| !now.is_empty() && now != value);
        // a default that a condition chose may be another screen with other parameters than these
        let given = parameters.iter().filter(|(_, value)| !value.is_empty());
        if named.iter().any(other) || (conditional && !given.eq(named.iter())) {
            return false;
        }
        parameters.retain(|name, _| !gone.contains_key(name));
        parameters.extend(named);
        self.focus_after_submit(submitted, &here.path);
        self.dialog_after = dialog.map(|dialog| (here.path.clone(), dialog));
        // read from the root again, as what was saved may be in them
        self.trees.clear();
        self.request_level(&here.path, parameters, Intent::Reload);
        true
    }

    /// None when the path of an answer is not the screen shown: neither its own, nor one above it that opens it by default. Else
    /// whether a condition had a part in that default.
    fn names_here(&self, path: &str) -> Option<bool> {
        let terminal = super::shell::terminal_url(path);
        let is = |here: &str| path == here || terminal == here;
        if is(self.path()) {
            return Some(false);
        }
        let opened_from = &self.model().screen.opened_from;
        opened_from
            .iter()
            .find(|from| is(&from.path))
            .map(|from| from.conditional)
    }

    /// Whether the screen an answer names is the one shown, or the one of the container or dialog the form is in.
    fn is_here(&self, outcome: &TransitionOutcome, form: &str) -> bool {
        let mut to = Location::of_url(&outcome.screen_url);
        to.parameters.extend(outcome.parameters.clone());
        // one named with nothing in it is as one that is not there
        let same = |here: &Location| {
            let is = |(name, value): (&String, &String)| {
                here.parameters.get(name).map_or(value.is_empty(), |now| now == value)
            };
            to.parameters.iter().all(is)
        };
        let body_is =
            |body: &Location| (to.path == body.path || super::shell::terminal_url(&to.path) == body.path) && same(body);
        let body = self.form_body(form).and_then(|id| self.index.dynamic.get(&id));
        (self.names_here(&to.path).is_some() && same(&self.nav.location()))
            || body.is_some_and(|body| body_is(&Location::of_url(&body.url)))
    }

    /// A form submitted whose answer is `path`: when that is this screen and the form has a `focus-field`, the cursor
    /// goes back to that field when the screen arrives (the entry row, plans/archive/MR-Upgrade-Framework.md); else nothing.
    fn focus_after_submit(&mut self, submitted: Option<&Submitted>, path: &str) {
        let terminal_path = super::shell::terminal_url(path);
        let here = path == self.path() || terminal_path == self.path();
        self.focus_after = submitted
            .and_then(|done| self.index.forms.get(&done.form))
            .filter(|form| here && !form.focus_field.is_empty())
            .map(|form| (self.path().to_string(), form.focus_field.clone()));
    }

    /// The edit keys of the fields of a form whose names are among `names` (a keep-open dialog's `keep-values`).
    fn kept_keys(&self, form: &str, names: &[String]) -> Vec<String> {
        let Some(form) = self.index.forms.get(form) else {
            return Vec::new();
        };
        form.fields
            .iter()
            .filter_map(|id| self.index.fields.get(id))
            .filter(|field| names.contains(&field.name))
            .flat_map(forms::field_keys)
            .collect()
    }

    pub(super) fn reset_form(&mut self, key: &str) {
        let Some(form) = self.index.form_of(key).cloned() else {
            return;
        };
        let keys: Vec<String> = form
            .fields
            .iter()
            .filter_map(|id| self.index.fields.get(id))
            .flat_map(forms::field_keys)
            // what another typed here is not the user's to take back
            .filter(|key| !self.is_anothers(key))
            .collect();
        self.edits.drop_keys(&keys);
        for key in &keys {
            self.cursors.remove(key);
            self.field_edits.remove(key);
        }
    }

    /// Mark the fields and say the first; `to_first` puts the cursor in it, which one who has gone on meanwhile keeps where it is.
    pub(super) fn apply_marks(&mut self, marks: Vec<(String, String)>, to_first: bool) {
        let first = marks.first().map(|(id, _)| id.clone());
        self.edits.set_marks(marks);
        if let Some(id) = first {
            let at = self.focus.iter().position(|item| item.key == id || item.node == id);
            if let Some(at) = at.filter(|_| to_first) {
                self.focus_at = at;
            }
            if let Some(text) = self.edits.mark(&id) {
                let text = text.to_string();
                self.set_message(text, true);
            }
        }
    }

    /// The form to save as the user leaves: the first with an edit of their own, not one that only others typed in.
    pub(super) fn first_dirty_form(&self) -> Option<String> {
        let form = |key: &String| {
            let node = key.split('#').next().unwrap_or(key);
            self.index.form_of(node).map(|form| form.id.clone())
        };
        self.own_edits().find_map(form)
    }

    /// After a field changed: drop-downs that depend on it fetch their options, and fields shown by its value appear.
    pub(super) fn after_edit(&mut self, key: &str) {
        let node = key.split('#').next().unwrap_or(key).to_string();
        let Some(name) = self.index.fields.get(&node).map(|field| field.name.clone()) else {
            return;
        };
        for target in self.index.dependents(&name) {
            if let Some((url, params)) = self.index.option_query(&target, &|k| self.edits.get(k).to_string()) {
                self.lanes.push(
                    Purpose::Options(target),
                    LinkCall::Options {
                        url,
                        parameters: params,
                    },
                );
            }
        }
        if self.index.watched_by(&name) {
            self.rebuild_focus();
        }
        self.refresh_values(&name);
    }

    pub(super) fn apply_choices(&mut self, field: &str, choices: Vec<Choice>) {
        // another chose what these options depend on, and their choice of this one comes too
        let kept = self.together_keeps(field);
        let value = self.buffer(field).to_string();
        let multiple = matches!(self.field_widget(field), Some(Widget::DropDown { multiple: true, .. }));
        let combo = matches!(self.field_widget(field), Some(Widget::DropDown { combo: true, .. }));
        let search = matches!(
            self.field_widget(field),
            Some(Widget::DropDown {
                server_search: true,
                ..
            })
        );
        let known = choices.iter().any(|choice| choice.value == value);
        // A search's answer is the matches for what was typed: the value chosen before stays, with its label. The answer
        // for another's choice has only that, and the user may go back to what the field came with.
        let mut choices = choices;
        if search {
            let original = kept.then(|| self.edits.original(field).to_string());
            for stays in original.into_iter().chain([value]).filter(|value| !value.is_empty()) {
                let choice = self.index.choices(field).iter().find(|choice| choice.value == stays);
                if let Some(choice) = choice.filter(|_| !choices.iter().any(|choice| choice.value == stays)) {
                    choices.insert(0, choice.clone());
                }
            }
        } else if !value.is_empty() && !combo && !multiple && !known && !kept {
            // a value the options do not hold goes: an edit after an edit, else where the screen starts (a start load
            // leaves the screen unchanged)
            if self.edits.is_dirty(field) {
                self.edits.set(field, String::new());
            } else {
                self.edits.set_start(field, String::new());
            }
        }
        // A drop-down left with no value takes the first choice where the browser's does (forms::takes_first): a value
        // the screen starts with when the user has not touched it, else an edit as the choice that emptied it was.
        let first = (!search && !kept && self.buffer(field).is_empty())
            .then(|| {
                self.field_widget(field)
                    .and_then(|widget| forms::takes_first(widget, &choices))
            })
            .flatten();
        if let Some(kept) = self.start_loads.get_mut(field) {
            kept.clone_from(&choices);
        }
        self.index.set_choices(field, choices);
        self.relabel_typed_over(field);
        if let Some(first) = first {
            if self.edits.is_dirty(field) {
                self.edits.set(field, first);
            } else {
                self.edits.set_start(field, first);
            }
            self.after_edit(field);
        }
        if let Some(Overlay::DropDown(drop)) = self.overlays.last_mut() {
            if drop.field == field {
                drop.at = drop.at.min(self.index.choices(field).len().saturating_sub(1));
            }
        }
    }
}

/// Whether an errors line only repeats a validation error's message: the message itself, or its pretty form, the
/// message followed by `(` and the field, form and service names (Java's `ValidationError.toStringPretty`).
fn repeats_mark(error: &str, message: &str) -> bool {
    let error = error.trim();
    let message = message.trim();
    !message.is_empty()
        && (error == message
            || error
                .strip_prefix(message)
                .is_some_and(|rest| rest.trim_start().starts_with('(')))
}
