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

//! What loads after the screen: a server-search drop-down's options as the user types, a display's value and a text
//! line's default from their transitions, and the bodies of dynamic dialogs and containers.
//!
//! A body is its own render, so its ids are given its container's id and `/` before them: they cannot meet the
//! screen's. It goes into the screen's node, and is kept by the container's id, so a reload of the screen (a page, a
//! sort, a save) shows the old body until the new one comes.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use super::{shell, Overlay, Session, Timer, SEARCH_MILLIS};
use crate::forms;
use crate::link::{LinkCall, LinkError};
use crate::model::{Node, ScreenModel, Widget};
use crate::state::Purpose;

/// A field whose value comes from a url: its id, the url, the url's fixed parameters, and the fields it depends on.
type ValueTarget = (String, String, BTreeMap<String, String>, BTreeMap<String, String>);

impl Session {
    // ---- dynamic dialogs and containers ----

    pub(super) fn request_fragment(&mut self, id: &str, url: &str) {
        self.lanes.push(
            Purpose::Fragment(id.to_string()),
            LinkCall::Fragment {
                url: url.to_string(),
                parameters: BTreeMap::new(),
            },
        );
    }

    /// F5 in a dialog with a body of its own reads that again too, when it is another by now.
    pub(super) fn reload_changed_bodies(&mut self) {
        for id in self.watch_changed_dialogs() {
            self.reread_body(&id);
        }
    }

    /// Where the body of a dialog or a container is read, one of the screen's or of the shell's.
    pub(super) fn body_url(&self, id: &str) -> Option<String> {
        let dynamic = self.index.dynamic.get(id).map(|info| &info.url);
        let extra = || self.extras.iter().find(|extra| extra.id == id).map(|extra| &extra.url);
        dynamic.or_else(extra).filter(|url| !url.is_empty()).cloned()
    }

    /// Read the body of an open dialog or a container again, with the focus where it is.
    pub(super) fn reread_body(&mut self, id: &str) {
        if let Some(url) = self.body_url(id) {
            self.rereading.insert(id.to_string());
            self.request_fragment(id, &url);
        }
    }

    pub(super) fn fragment_reply(&mut self, id: &str, result: Result<ScreenModel, LinkError>) {
        let again = self.rereading.remove(id);
        let mut nodes = match result {
            Ok(model) => model.c,
            Err(err) => vec![Node::Error {
                id: format!("{id}#error"),
                text: format!("This part did not load: {err}"),
            }],
        };
        crate::model::prefix_ids(&mut nodes, &format!("{id}/"));
        if self.loses_typed(id, &nodes) {
            // the text stays where it is, to be saved, copied or left; what the server says instead is said
            let mut said = Vec::new();
            crate::model::walk(&nodes, &mut |node| {
                if let Node::Error { text, .. } = node {
                    said.push(text.clone());
                }
            });
            if said.is_empty() {
                said.push("What you typed has no place in this part now: it is shown as it was.".to_string());
            }
            self.set_message(super::distinct_join(&said), true);
            if !again && self.dialogs_open().last() == Some(&id) {
                self.rebuild_focus();
                self.focus_first_in_scope();
            }
            return;
        }
        if self.extras.iter().any(|extra| extra.id == id) {
            let title = self
                .extras
                .iter()
                .find(|extra| extra.id == id)
                .map(|extra| extra.title.clone())
                .unwrap_or_default();
            self.set_extra(id, &title, nodes);
        } else {
            self.fragments.insert(id.to_string(), nodes);
            self.put_fragments();
            self.reindex(true);
        }
        // The dialog it fills has the focus.
        if again {
            self.rebuild_focus();
        } else if self.dialogs_open().last() == Some(&id) {
            self.rebuild_focus();
            // a keep-open dialog's body starts the next entry on its first field
            if self.index.keep_open.contains_key(id) {
                self.focus_first_field_in_scope(None);
            } else {
                self.focus_first_in_scope();
            }
        }
        // A body's own containers, trees and components load as the screen's do.
        self.load_parts(false, Some(id));
        // an editor in it that kept a text which was not saved after all goes by its field
        self.follow_editors();
    }

    /// Whether `nodes`, as the body `id`, would have no field any more for a text that is typed in one which is merged as it is
    /// saved, or in a code editor, in the body or in a dialog of it.
    pub(super) fn loses_typed(&self, id: &str, nodes: &[Node]) -> bool {
        let within = |key: &str, id: &str| key.strip_prefix(id).is_some_and(|rest| rest.starts_with('/'));
        let is_merged = |key: &str| self.index.fields.get(key).is_some_and(crate::forms::is_merged);
        let editors = self.index.components.values();
        let edited: Vec<String> = editors.filter_map(|info| self.editor_field(info)).collect();
        let typed: Vec<&String> = self
            .edits
            .dirty_keys()
            .filter(|key| within(key, id) && (is_merged(key) || edited.contains(key)))
            .collect();
        if typed.is_empty() {
            return false;
        }
        let mut ids = BTreeSet::new();
        crate::model::walk(nodes, &mut |node| {
            let has_place = matches!(
                node,
                Node::Field { .. } | Node::DynamicDialog { .. } | Node::DynamicContainer { .. }
            );
            if has_place {
                ids.insert(node.id());
            }
        });
        let has_place = |key: &&&String| ids.iter().any(|id| *id == key.as_str() || within(key, id));
        !typed.iter().all(|key| has_place(&key))
    }

    /// The kept bodies go into their nodes of the levels on screen.
    pub(super) fn put_fragments(&mut self) {
        let fragments = self.fragments.clone();
        for model in self.nav.models_mut() {
            for (id, nodes) in &fragments {
                if let Some(Node::DynamicDialog { c, .. } | Node::DynamicContainer { c, .. }) =
                    crate::model::find_mut(&mut model.c, id)
                {
                    c.clone_from(nodes);
                }
            }
        }
    }

    /// A dynamic dialog opens at once and asks for its body each time, as `m-dynamic-dialog` does.
    pub(super) fn open_dynamic(&mut self, id: &str) -> bool {
        let Some(info) = self.index.dynamic.get(id).cloned().filter(|info| info.dialog) else {
            return false;
        };
        self.rereading.remove(id);
        self.request_fragment(id, &info.url);
        true
    }

    /// After a save with a `background-reload-id`: the dynamic container it names loads again, and the screen does not.
    /// Returns false when it names none, so the screen is asked for again.
    pub(super) fn reload_container(&mut self, id: &str) -> bool {
        let Some(info) = self.index.dynamic.get(id).cloned().filter(|info| !info.dialog) else {
            return false;
        };
        self.request_fragment(id, &info.url);
        true
    }

    // ---- server search ----

    /// A server-search drop-down was typed in: ask for its options once the typing stops.
    pub(super) fn typed_search(&mut self, field: &str) {
        let delay = Duration::from_millis(SEARCH_MILLIS);
        self.set_timer(Timer::Suggest(field.to_string()), Instant::now() + delay);
    }

    /// A drop-down that searches at the server took a value from elsewhere: ask for its label when it is none of the choices.
    pub(super) fn search_label(&mut self, id: &str) {
        let value = self.edits.get(id).to_string();
        let search = matches!(
            self.field_widget(id),
            Some(Widget::DropDown {
                server_search: true,
                multiple: false,
                ..
            })
        );
        if !search || value.is_empty() || self.index.choices(id).iter().any(|choice| choice.value == value) {
            return;
        }
        let values = |key: &str| self.edits.get(key).to_string();
        let Some((url, mut parameters)) = self.index.option_query(id, &values) else {
            return;
        };
        label_parameters(&mut parameters, value);
        // kept over a reload, whose choices are those of the record's own value
        self.start_loads
            .entry(id.to_string())
            .or_insert_with(|| self.index.choices(id).to_vec());
        self.together_keep(id);
        self.lanes
            .push(Purpose::Options(id.to_string()), LinkCall::Options { url, parameters });
    }

    /// The fewest characters a server-search drop-down needs before it asks for options: its `min-length`, else 1.
    pub(super) fn search_min_length(&self, field: &str) -> usize {
        match self.field_widget(field) {
            Some(Widget::DropDown {
                min_length: Some(min), ..
            }) => usize::try_from(*min).unwrap_or(1),
            _ => 1,
        }
    }

    /// The options of a server-search drop-down for the text typed in its list, sent as `term`.
    pub(super) fn request_suggestions(&mut self, field: &str) {
        let Some(Overlay::DropDown(drop)) = self.overlays.last() else {
            return;
        };
        if drop.field != field {
            return;
        }
        let term = drop.filter.clone();
        if term.chars().count() < self.search_min_length(field) {
            return;
        }
        if let Some((url, mut parameters)) = self.index.option_query(field, &|k| self.edits.get(k).to_string()) {
            parameters.insert("term".to_string(), term);
            parameters.insert("pageIndex".to_string(), "0".to_string());
            self.lanes.push(
                Purpose::Options(field.to_string()),
                LinkCall::Options { url, parameters },
            );
        }
    }

    /// A remote drop-down that depends on another field asks for its options as the screen comes, as the browser's does
    /// (`options-load-init`): one with no value, so it takes its first choice where the browser's would
    /// ([`forms::takes_first`], in `apply_choices`), unless it may be empty, is multiple or a search; and one with a
    /// value the screen could not label (the render's lookup needs the fields it depends on, which only the form has),
    /// a search asking for that value as its term, so the label shows before anything is searched. None whose fields it
    /// depends on are empty (unless `depends-optional`).
    pub(super) fn load_start_choices(&mut self) {
        let values = |key: &str| self.edits.get(key).to_string();
        let wanted: Vec<(String, String, BTreeMap<String, String>)> = self
            .index
            .fields
            .values()
            .filter_map(|field| {
                let Widget::DropDown {
                    options_url,
                    depends_on,
                    depends_optional,
                    multiple,
                    allow_empty,
                    server_search,
                    ..
                } = &field.widget
                else {
                    return None;
                };
                // asked once a screen gone to: a reload keeps what came (reindex)
                if options_url.is_empty()
                    || depends_on.is_empty()
                    || *multiple
                    || self.start_loads.contains_key(&field.id)
                {
                    return None;
                }
                let value = values(&field.id);
                let unlabelled = !value.is_empty()
                    && self
                        .index
                        .choices(&field.id)
                        .iter()
                        .find(|choice| choice.value == value)
                        .is_none_or(|choice| choice.label.is_empty() || choice.label == value);
                let first = value.is_empty() && !*allow_empty && !*server_search;
                let depends = *depends_optional
                    || depends_on.values().all(|name| {
                        self.index
                            .sibling(field, name)
                            .is_some_and(|other| !values(&other.id).is_empty())
                    });
                if !(first || unlabelled) || !depends {
                    return None;
                }
                let (url, mut parameters) = self.index.option_query(&field.id, &values)?;
                if *server_search {
                    label_parameters(&mut parameters, value);
                }
                Some((field.id.clone(), url, parameters))
            })
            .collect();
        for (field, url, parameters) in wanted {
            self.start_loads.insert(field.clone(), Vec::new());
            self.lanes
                .push(Purpose::Options(field), LinkCall::Options { url, parameters });
        }
    }

    // ---- value urls ----

    /// A field changed: a display whose value url depends on it asks again, and a text line or text area whose default does.
    pub(super) fn refresh_values(&mut self, name: &str) {
        let targets: Vec<ValueTarget> = self
            .index
            .fields
            .values()
            .filter_map(|field| match &field.widget {
                Widget::Display {
                    value_url,
                    value_parameters,
                    depends_on,
                    ..
                } if !value_url.is_empty()
                    && depends_on
                        .values()
                        .any(|dep| forms::names_field(dep, name, &field.name)) =>
                {
                    Some((
                        field.id.clone(),
                        value_url.clone(),
                        value_parameters.clone(),
                        depends_on.clone(),
                    ))
                }
                Widget::TextLine {
                    default_url,
                    default_parameters,
                    depends_on,
                    ..
                }
                | Widget::TextArea {
                    default_url,
                    default_parameters,
                    depends_on,
                    ..
                } if !default_url.is_empty()
                    && depends_on
                        .values()
                        .any(|dep| forms::names_field(dep, name, &field.name)) =>
                {
                    Some((
                        field.id.clone(),
                        default_url.clone(),
                        default_parameters.clone(),
                        depends_on.clone(),
                    ))
                }
                _ => None,
            })
            .collect();
        for (id, url, fixed, depends) in targets {
            let Some(target) = self.index.fields.get(&id) else {
                continue;
            };
            let mut parameters = fixed;
            let mut all = true;
            for (parameter, other) in &depends {
                let value = self
                    .index
                    .sibling(target, other)
                    .map(|field| self.edits.get(&field.id).to_string())
                    .unwrap_or_default();
                all &= !value.is_empty();
                parameters.insert(parameter.clone(), value);
            }
            if !all {
                // Not every field it depends on has a value: a display empties, a default waits.
                if matches!(self.field_widget(&id), Some(Widget::Display { .. })) {
                    self.shown_text.insert(id.clone(), String::new());
                }
                continue;
            }
            self.lanes.push(
                Purpose::ValueUrl(id),
                LinkCall::Json {
                    url,
                    method: "post".to_string(),
                    parameters,
                },
            );
        }
    }

    /// A value url's answer: a list or `{options}` whose first entry has `label` and `value`, an object with them, or
    /// plain text. A display shows the label and posts the value; a text line takes the text as its value; a text area
    /// does when it is empty or still has the text it was given before.
    pub(super) fn value_reply(&mut self, field: &str, result: Result<serde_json::Value, LinkError>) {
        let value = match result {
            Ok(value) => value,
            Err(err) => {
                self.set_message(format!("A value did not load: {err}"), true);
                return;
            }
        };
        let first = match &value {
            serde_json::Value::Array(items) => items.first().cloned(),
            serde_json::Value::Object(map) => match map.get("options") {
                Some(serde_json::Value::Array(items)) => items.first().cloned(),
                _ => Some(value.clone()),
            },
            other => Some(other.clone()),
        }
        .unwrap_or_default();
        let (label, plain) = match &first {
            serde_json::Value::String(text) => (text.clone(), text.clone()),
            serde_json::Value::Number(number) => (number.to_string(), number.to_string()),
            object => {
                let label = shell::json_text(object, "label");
                let plain = shell::json_text(object, "value");
                (
                    if label.is_empty() { plain.clone() } else { label },
                    if plain.is_empty() {
                        shell::json_text(object, "label")
                    } else {
                        plain
                    },
                )
            }
        };
        match self.field_widget(field).cloned() {
            Some(Widget::Display { value: posted, .. }) => {
                self.shown_text
                    .insert(field.to_string(), crate::model::clean_text(&label));
                if posted.is_some() {
                    self.edits.set(field, crate::model::clean_text(&plain));
                }
            }
            // another chose what it depends on, and their text of it comes too
            Some(Widget::TextLine { .. } | Widget::TextArea { .. }) if self.together_keeps(field) => {}
            Some(Widget::TextLine { .. }) if !plain.is_empty() => {
                self.set_buffer(field, crate::model::clean_text(&plain));
            }
            Some(Widget::TextArea { .. }) => {
                let now = self.edits.get(field).to_string();
                if now.is_empty() || self.given_text.get(field) == Some(&now) {
                    let text = crate::model::clean_text(&plain);
                    self.given_text.insert(field.to_string(), text.clone());
                    if text != now {
                        self.set_buffer(field, text);
                    }
                }
            }
            _ => {}
        }
    }
}

/// What a search is asked for the label of `value`: with it as the term and as the selected value, as the server's own
/// render asks (`getFieldTransitionValue`), since some choices find a value by its term and others give the selected one.
fn label_parameters(parameters: &mut BTreeMap<String, String>, value: String) {
    parameters.insert("term".to_string(), value.clone());
    parameters.insert("selected".to_string(), value);
    parameters.insert("pageIndex".to_string(), "0".to_string());
}
