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

//! The options of a drop-down, radio or check, and the label a transition gives for a value.

use indexmap::IndexMap;
use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::fields::node_parameters_checked;
use super::NodeLit;
use crate::context::Error;
use crate::screen::form;
use crate::screen::render::RenderState;
use crate::script::ContextFrame;
use crate::{l10n, script};

/// `sri.getFieldOptions(widget)`: the options of a drop-down, radio or check in order.
///
/// # Errors
///
/// Returns an error when an `entity-find` or `list-options` expression fails.
pub fn get_field_options(state: &RenderState, widget: &NodeLit) -> Result<Vec<(String, String)>, Error> {
    let field_name = widget.field().map_or("", |field| field.attr("name"));
    // A key given again keeps the place it was first given and takes the last label (plans/archive/High-Level-Review.md
    // HL-005): what `IndexMap::insert` does, without a scan of the options so far.
    let mut options: IndexMap<String, String> = IndexMap::default();
    let mut put = |key: String, text: String| {
        options.insert(key, text);
    };
    for child in &widget.children {
        match child.name.as_str() {
            "entity-options" => {
                let Some(find) = child.child("entity-find") else {
                    continue;
                };
                for item in find_list(find)? {
                    if let Some((key, text)) = field_option(field_name, child, &item)? {
                        put(key, text);
                    }
                }
            }
            "list-options" => {
                let list = script::eval_value(child.attr("list"))?;
                let has_key_or_text = !child.attr("key").is_empty() || !child.attr("text").is_empty();
                for item in script::value_items(&list).unwrap_or_default() {
                    if script::value_map(&item).is_some() {
                        if let Some((key, text)) = field_option(field_name, child, &item)? {
                            put(key, text);
                        }
                    } else if has_key_or_text {
                        let wrapped = Value::Map(IndexMap::from_iter([("entry".to_string(), item)]));
                        if let Some((key, text)) = field_option(field_name, child, &wrapped)? {
                            put(key, text);
                        }
                    } else {
                        let key = to_plain_string(&item);
                        let text = l10n::localize(&key)?;
                        put(key, text);
                    }
                }
            }
            "option" => {
                let mut key = child.attr("key").to_string();
                if key.contains("${") {
                    key = script::expand(&key)?;
                }
                let text = if child.attrs.contains_key("text") {
                    script::expand_localized(child.attr("text"))?
                } else {
                    l10n::localize(&key)?
                };
                put(key, text);
            }
            _ => {}
        }
    }
    if options.is_empty() {
        if let Some(dynamic) = widget.child("dynamic-options") {
            return dynamic_options(state, dynamic);
        }
    }
    Ok(options.into_iter().collect())
}

/// Render `transition`, the attribute as the screen writes it, as a test render from the root screen of `state`, with
/// `parameters`, as the widget's browser would ask for it. The caller checks its dependencies first and reads the response its own way.
fn render_transition(
    state: &RenderState,
    transition: &str,
    parameters: moqui_lib::object::ValueMap,
) -> Result<crate::screen::screen_test::TestRender, Error> {
    let url = crate::screen::urls::build_url(state, &crate::screen::urls::url_attribute(transition)?)?;
    let root = state
        .url_info
        .path_defs
        .first()
        .map(|def| def.location.clone())
        .ok_or_else(|| Error::new("no root screen"))?;
    let parameters: std::collections::BTreeMap<String, Value> = parameters.into_iter().collect();
    crate::screen::screen_test::ScreenTest::new(&state.factory)
        .root_screen(root)
        .render(&url.path_with_params(), parameters)
}

/// The options of a `dynamic-options` element, from its transition called as a test render with the
/// `depends-on` values as parameters. It gives no options while a `depends-on` field is empty, and
/// none with `server-search`, where the browser asks as the user types. The transition's JSON is a
/// list of maps, or a map with an `options` list, each with the value and label fields.
fn dynamic_options(state: &RenderState, node: &NodeLit) -> Result<Vec<(String, String)>, Error> {
    let written = node.attr("server-search");
    if moqui_lib::form_defaults::server_search(Some(written), crate::screen::defaults::v2()) {
        return Ok(Vec::new());
    }
    let field = |name: &str, default: &'static str| {
        let given = node.attr(name);
        if given.is_empty() {
            default.to_string()
        } else {
            given.to_string()
        }
    };
    let (label_field, value_field) = (field("label-field", "label"), field("value-field", "value"));
    let (parameters, has_all_depends) = node_parameters_checked(node)?;
    if !has_all_depends {
        return Ok(Vec::new());
    }
    let rendered = render_transition(state, node.attr("transition"), parameters)?;
    let json = rendered.json_value()?;
    let list = match &json {
        Value::List(items) => items.clone(),
        Value::Map(entries) => match entries.get("options") {
            Some(Value::List(items)) => items.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut options: IndexMap<String, String> = IndexMap::default();
    for entry in &list {
        let Value::Map(entry) = entry else {
            continue;
        };
        let value = entry.get(&value_field).map(to_plain_string).unwrap_or_default();
        let label = entry.get(&label_field).map(to_plain_string).unwrap_or_default();
        if !value.is_empty() && !label.is_empty() {
            options.insert(value, label);
        }
    }
    Ok(options.into_iter().collect())
}

/// Run an `entity-find` element as actions and return the rows.
fn find_list(find: &NodeLit) -> Result<Vec<Value>, Error> {
    const LIST: &str = "fieldOptionList__";
    let mut find = find.clone();
    find.attrs.insert("list".to_string(), LIST.to_string());
    let xml = format!("<actions>{}</actions>", find.to_xml());
    let (ran, list) = {
        let _frame = ContextFrame::push();
        (script::run_actions(&xml), script::context_value(LIST))
    };
    ran?;
    Ok(list.and_then(|value| script::value_items(&value)).unwrap_or_default())
}

/// `ScreenForm.addFieldOption`: the key and text of one option, or None when it has no key.
fn field_option(field_name: &str, option: &NodeLit, item: &Value) -> Result<Option<(String, String)>, Error> {
    let _frame = ContextFrame::push();
    field_option_in(field_name, option, item)
}

fn field_option_in(field_name: &str, option: &NodeLit, item: &Value) -> Result<Option<(String, String)>, Error> {
    let fields = script::value_map(item).unwrap_or_default();
    script::put_context_all(&fields);
    let entity_name = script::value_entity_name(item);
    let mut key = None;
    let key_attr = option.attr("key");
    if key_attr.is_empty() {
        if let Some(entity_name) = &entity_name {
            let shape = form::entity_shape(entity_name)?;
            if let Some(first) = shape.pk_fields.first() {
                key = fields.get(first).map(to_plain_string);
            }
        }
    } else {
        let expanded = script::expand(key_attr)?;
        key = Some(expanded).filter(|text| text != "null");
    }
    if key.is_none() {
        key = script::context_value(field_name).map(|value| to_plain_string(&value));
    }
    let Some(key) = key else {
        return Ok(None);
    };
    let text_attr = option.attr("text");
    let text = if text_attr.is_empty() {
        let has_description = match &entity_name {
            Some(name) => form::entity_shape(name)?
                .fields
                .iter()
                .any(|(field, _, _)| field == "description"),
            None => true,
        };
        match fields.get("description").filter(|_| has_description) {
            Some(description) if !description.is_null() => to_plain_string(description),
            _ => l10n::localize(&key)?,
        }
    } else {
        let expanded = script::expand_localized(text_attr)?;
        if expanded == "null" {
            l10n::localize(&key)?
        } else {
            expanded
        }
    };
    Ok(Some((key, text)))
}

/// `sri.getFieldTransitionValue(transition, node, term, labelField, alwaysGet)`: the label a transition gives for a
/// value, as the widget's options would show it, by a test render of the transition with the node's parameters and the
/// value as both `term` and `selected`, as the browser's widget asks for the same: some transitions find a value by what
/// is searched, others give the selected one beside what they find. Of the options it answers only the one of that value
/// counts. A `display` takes the first, as in the browser: its transition works out the value too, from what it depends on.
/// None with no term (unless `alwaysGet`), while a `depends-on` field is empty, or when no option has the value.
///
/// # Errors
///
/// Returns an error when the transition cannot be rendered.
pub fn field_transition_value(
    state: &RenderState,
    transition: &str,
    node: &NodeLit,
    term: &str,
    label_field: &str,
    always_get: bool,
) -> Result<Option<String>, Error> {
    if !always_get && term.is_empty() {
        return Ok(None);
    }
    let label_field = if label_field.is_empty() { "label" } else { label_field };
    let (mut parameters, has_all_depends) = node_parameters_checked(node)?;
    if !has_all_depends {
        return Ok(None);
    }
    parameters.insert("term".to_string(), Value::string(term));
    parameters.insert("selected".to_string(), Value::string(term));
    let rendered = render_transition(state, transition, parameters)?;
    let answer = Answer {
        value: term,
        value_field: Some(node.attr("value-field"))
            .filter(|name| !name.is_empty())
            .unwrap_or("value"),
        label_field,
        any: node.name == "display",
    };
    Ok(match rendered.json_value() {
        Ok(Value::List(items)) => answer.label_among(&items),
        Ok(Value::Map(entries)) => match entries.get("options") {
            Some(Value::List(items)) if !items.is_empty() => answer.label_among(items),
            _ => answer.label_of_one(&entries),
        },
        Ok(Value::Null) => None,
        Ok(other) => Some(to_plain_string(&other)),
        Err(_) => Some(rendered.text()),
    })
}

/// What [`field_transition_value`] looks for in the options a transition answers.
struct Answer<'a> {
    value: &'a str,
    value_field: &'a str,
    label_field: &'a str,
    /// The first option counts, whatever its value.
    any: bool,
}

impl Answer<'_> {
    /// The label of the option of the value; with no value to look for, the first one's. An option without a value has its
    /// label for one, and one without a label its value, as in the browser (`m-drop-down` `processOptionList`).
    fn label_among(&self, items: &[Value]) -> Option<String> {
        items.iter().find_map(|item| {
            let (value, label) = match item {
                Value::Map(entry) => self.value_and_label(entry),
                other => (None, Some(to_plain_string(other))),
            };
            let is_it = self.any
                || self.value.is_empty()
                || value.as_ref().or(label.as_ref()).is_some_and(|it| it == self.value);
            is_it.then(|| label.or(value)).flatten()
        })
    }

    /// The label of an answer that is one option and not a list: it is of the value unless it names another.
    fn label_of_one(&self, entry: &ValueMap) -> Option<String> {
        let (value, label) = self.value_and_label(entry);
        let is_it = self.any || self.value.is_empty() || value.is_none_or(|value| value == self.value);
        label.filter(|_| is_it)
    }

    fn value_and_label(&self, entry: &ValueMap) -> (Option<String>, Option<String>) {
        let text = |name: &str| entry.get(name).map(to_plain_string).filter(|text| !text.is_empty());
        (text(self.value_field), text(self.label_field))
    }
}
