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

//! The custom fields of a screen (docs/data/Custom-Fields.md, On screens).

use std::sync::{Arc, Mutex, PoisonError};

use crate::context::Error;
use crate::entity::custom_fields::{custom_field_access, custom_fields, CustomField, CustomFieldType, CustomFields};
use crate::script;
use moqui_db::json_field::{JsonKey, CUSTOM_FIELDS as FIELD};
use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::form::FormInstance;
use super::saved_finds::template_literal;
use super::sri::NodeLit;

/// What a custom field of a user or a party is a record of (`screen-facade/custom-field-record`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordType {
    pub field_type: CustomFieldType,
    pub entity_name: String,
    /// The text of a record, as a `display-entity` has it.
    pub text: String,
}

/// The `custom-field-record` elements of the merged conf's `screen-facade`; one with an unknown type or no entity is
/// logged and left out.
pub(super) fn record_types_of(facade: &MNode) -> Vec<RecordType> {
    let mut out = Vec::new();
    for element in facade.children_named("custom-field-record") {
        let text = |name: &str| element.attribute(name).unwrap_or_default();
        let field_type = CustomFieldType::from_enum_id(&text("type"))
            .filter(|kind| matches!(kind, CustomFieldType::User | CustomFieldType::Party));
        match field_type {
            Some(field_type) if !text("entity-name").is_empty() => out.push(RecordType {
                field_type,
                entity_name: text("entity-name"),
                text: text("text"),
            }),
            _ => tracing::error!(
                "screen-facade custom-field-record: type {:?} is not CftUser or CftParty, or has no entity-name; left out",
                text("type")
            ),
        }
    }
    out
}

/// The record a field of `field_type` names, when the conf says what it is.
#[must_use]
pub fn record_of(field_type: CustomFieldType) -> Option<RecordType> {
    let factory = crate::context::ExecutionContext::with_current(|ec| ec.factory().clone())?;
    super::ScreenFacade::of(&factory)
        .conf()
        .custom_field_records
        .iter()
        .find(|record| record.field_type == field_type)
        .cloned()
}

/// An `auto-fields-custom` element of a form, taken out of it when it is assembled: its fields are the ones defined for
/// the entity that the user of a render sees, so they are merged for each render ([`merged`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AutoFields {
    entity_name: String,
    /// `edit`, `display` or `find-display`; empty for the form's own default.
    field_type: String,
    /// The screen the fields are chosen for, a path under the apps root, expanded for each render; empty for the one
    /// rendered.
    screen_path: String,
    /// The transition that finds the users and parties of a drop-down.
    options_transition: String,
    /// The form's field the new ones go after.
    after: String,
    /// How many of them go on a line of a `field-layout`.
    per_row: usize,
    /// An expression that says whether there are any in this render; empty for always.
    condition: String,
    /// The fields that this render marks as required, and those it shows as text, by key or name in comma lists that are
    /// expanded.
    required: String,
    read_only: String,
    /// The input of the form that has the record's type, when it is not named as the entity's field.
    type_field: String,
}

pub(crate) const ELEMENT: &str = "auto-fields-custom";

/// Keep `element` on the form `assembled` until its instance is made, after the fields the form has now. One for the
/// same entity, of the form this one extends, is replaced.
pub(super) fn keep_element(assembled: &MNode, element: &MNode, entity_name: &str) {
    let copy = element.deep_copy();
    copy.set_attribute("entity-name", entity_name);
    if copy.attribute("after").is_none_or(|after| after.is_empty()) {
        if let Some(name) = assembled
            .children_named("field")
            .last()
            .and_then(|field| field.attribute("name"))
        {
            copy.set_attribute("after", name);
        }
    }
    assembled.remove_where(|child| child.has_name(ELEMENT) && child.attribute_is("entity-name", entity_name));
    assembled.append_node(copy);
}

/// The `auto-fields-custom` elements of an assembled form, removed from it.
pub(super) fn take_elements(form: &MNode) -> Vec<AutoFields> {
    let found: Vec<AutoFields> = form
        .children_named(ELEMENT)
        .iter()
        .map(|element| {
            let text = |name: &str| element.attribute(name).unwrap_or_default();
            AutoFields {
                entity_name: text("entity-name"),
                field_type: text("field-type"),
                screen_path: text("screen-path"),
                options_transition: text("options-transition"),
                after: text("after"),
                per_row: text("per-row").trim().parse().unwrap_or(1).clamp(1, 4),
                condition: text("condition"),
                required: text("required-fields"),
                read_only: text("read-only-fields"),
                type_field: text("type-field"),
            }
        })
        .collect();
    if !found.is_empty() {
        form.remove_where(|child| child.has_name(ELEMENT));
    }
    found
}

/// The path under the apps root of the screen that has `names` from the root screen.
pub(super) fn path_under_apps(names: &[String]) -> String {
    match names.split_first() {
        Some((first, rest)) if first == "apps" || first == "qapps" => rest.join("/"),
        _ => names.join("/"),
    }
}

/// `form` with the custom fields of its `auto-fields-custom` elements that the user sees on the screen at `path`, or on
/// any screen when it is not known, as `make` makes it of its element; `None` when there are none, and the form is as its
/// screen has it. A failure is logged, and the form goes without them.
///
/// A form-list is the same for all who see the same fields, so it is kept ([`MergedLists`]). A form-single is of its
/// record: the fields of its type, the defaults of a new one, an ended option it holds.
pub(super) fn merged(
    form: &FormInstance,
    path: Option<&str>,
    make: &dyn Fn(&MNode) -> Result<FormInstance, Error>,
) -> Result<Option<Arc<FormInstance>>, Error> {
    let mut shown = Vec::new();
    // the screen the fields of a form of one record are chosen for, which its transition is told
    let mut screen = None;
    for auto in &form.custom_fields {
        if !auto.condition.trim().is_empty() && !script::eval_condition(&auto.condition)? {
            continue;
        }
        let found = auto
            .path(path)
            .and_then(|path| Ok((shown_fields(auto, path.as_deref())?, path)));
        match found {
            Ok((fields, _)) if fields.shown.is_empty() => {}
            Ok((fields, path)) => {
                screen = screen.or(path);
                shown.push((auto, fields));
            }
            Err(err) => tracing::error!("Form {} has no custom fields of {}: {err}", form.name, auto.entity_name),
        }
    }
    if shown.is_empty() {
        return Ok(None);
    }
    if form.list {
        if let Some(kept) = form.merged_lists.get(&shown) {
            return Ok(Some(kept));
        }
    }
    let node = form.node()?;
    let mut inputs = Vec::new();
    for (auto, fields) in &shown {
        inputs.extend(add_fields(&node, auto, fields)?);
    }
    if !inputs.is_empty() {
        add_read_values(&node, inputs, screen.as_deref());
    }
    let made = Arc::new(make(&node)?);
    if form.list {
        form.merged_lists.put(shown, &made);
    }
    Ok(Some(made))
}

/// The fields of one element that a form shows, by their place in the definitions, each with whether the user may change
/// it.
#[derive(Debug)]
struct ShownFields {
    defined: Arc<CustomFields>,
    shown: Vec<(usize, bool)>,
}

impl ShownFields {
    fn is_as(&self, other: &Self) -> bool {
        // a change of a definition makes new ones
        Arc::ptr_eq(&self.defined, &other.defined) && self.shown == other.shown
    }

    fn iter(&self) -> impl Iterator<Item = (&CustomField, bool)> {
        self.shown
            .iter()
            .filter_map(|(at, may_change)| Some((self.defined.fields.get(*at)?, *may_change)))
    }
}

/// How many sets of fields a form-list is kept with: users in different groups, and the screens that include it.
const MERGED_LISTS: usize = 8;

/// A form-list with custom fields merged into it, by the fields: the last [`MERGED_LISTS`], the latest used at the end.
#[derive(Debug, Default)]
pub(crate) struct MergedLists(Mutex<Vec<(Vec<ShownFields>, Arc<FormInstance>)>>);

impl MergedLists {
    fn get(&self, shown: &[(&AutoFields, ShownFields)]) -> Option<Arc<FormInstance>> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = kept.iter().position(|(fields, _)| {
            fields.len() == shown.len() && fields.iter().zip(shown).all(|(kept, (_, now))| kept.is_as(now))
        })?;
        let found = kept.remove(at);
        let form = Arc::clone(&found.1);
        kept.push(found);
        Some(form)
    }

    fn put(&self, shown: Vec<(&AutoFields, ShownFields)>, form: &Arc<FormInstance>) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() >= MERGED_LISTS {
            kept.remove(0);
        }
        kept.push((shown.into_iter().map(|(_, fields)| fields).collect(), Arc::clone(form)));
    }
}

impl AutoFields {
    /// Whether every field is text, whoever may change it.
    fn shows_text(&self) -> bool {
        self.field_type.contains("display")
    }

    /// What this render says of the fields.
    fn marks(&self) -> Result<Marks, Error> {
        Ok(Marks {
            required: keys_in(&self.required)?,
            read_only: keys_in(&self.read_only)?,
        })
    }

    /// The screen the fields are chosen for: the element's own, else the one rendered.
    fn path(&self, rendered: Option<&str>) -> Result<Option<String>, Error> {
        let own = script::expand(&self.screen_path)?;
        let own = own.trim().trim_matches('/');
        Ok(Some(own)
            // an expression with no value is `null` in the text
            .filter(|path| !matches!(*path, "" | "null" | "undefined"))
            .or(rendered)
            .map(str::to_string))
    }
}

/// The keys of the fields that one render of a form of one record marks as required, and of those it shows as text.
#[derive(Debug, Default)]
struct Marks {
    required: Vec<String>,
    read_only: Vec<String>,
}

impl Marks {
    fn may_change(&self, field: &CustomField) -> bool {
        !self.read_only.contains(&field.key)
    }
}

/// The keys in a comma list, expanded, of keys or of names as a form has them.
fn keys_in(list: &str) -> Result<Vec<String>, Error> {
    if list.trim().is_empty() {
        return Ok(Vec::new());
    }
    let expanded = script::expand(list)?;
    Ok(expanded
        .split(',')
        .map(str::trim)
        .map(|name| {
            name.strip_prefix(FIELD)
                .and_then(|key| key.strip_prefix('.'))
                .unwrap_or(name)
        })
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .collect())
}

/// The fields of `auto` on the screen at `path`, or on any when there is none.
fn shown_fields(auto: &AutoFields, path: Option<&str>) -> Result<ShownFields, Error> {
    let facade = super::saved_finds::facade()?;
    let full_name = facade.with_entity(&auto.entity_name, |entity, _, _| Ok(entity.full_name.clone()))?;
    let Some(defined) = custom_fields(&facade, &full_name).map_err(|err| Error::new(err.to_string()))? else {
        return Ok(ShownFields {
            defined: Arc::default(),
            shown: Vec::new(),
        });
    };
    let access = custom_field_access(&facade, &full_name);
    let shown = defined
        .fields
        .iter()
        .enumerate()
        .filter(|(_, field)| {
            !field.ended() && path.is_none_or(|path| field.on_screen(path)) && access.may_see(&field.key)
        })
        .map(|(at, field)| (at, access.may_change(&field.key)))
        .collect();
    Ok(ShownFields { defined, shown })
}

/// What a form with inputs of custom fields posts beside them: the values it was opened with, and its screen.
const READ_FIELD: &str = "customFieldsRead";
const SCREEN_FIELD: &str = "customFieldsScreen";

/// A custom field that a form of one record posts.
struct Input {
    key: String,
    /// The value its record has, null for none; `None` in a form of a new record.
    started: Option<Value>,
}

/// Add the hidden fields that tell `store#CustomFieldValues` what each input started from, so it keeps what someone else
/// changed meanwhile, and the screen of the form, for the fields it asks for. A form of a new record has the screen alone.
fn add_read_values(form: &MNode, inputs: Vec<Input>, screen: Option<&str>) {
    let hidden = |name: &str, value: &str| {
        let field = form.append("field");
        field.set_attribute("name", name);
        let widget = field.append("default-field").append("hidden");
        widget.set_attribute("default-value", value);
        add_to_layout(form, "", name, 1, &mut None);
    };
    if let Some(screen) = screen.filter(|path| !path.is_empty()) {
        hidden(SCREEN_FIELD, &template_literal(screen));
    }
    let read: serde_json::Map<_, _> = inputs
        .into_iter()
        .filter_map(|input| Some((input.key, moqui_lib::json::to_json(&input.started?))))
        .collect();
    if read.is_empty() {
        return;
    }
    // nothing in it is run as a template, or taken for markup by a check of what is posted
    let text = serde_json::Value::Object(read).to_string();
    hidden(READ_FIELD, &text.replace('$', "\\u0024").replace('<', "\\u003c"));
}

/// Add the fields the form does not have of its own, and answer the ones it posts, its own too.
fn add_fields(form: &MNode, auto: &AutoFields, fields: &ShownFields) -> Result<Vec<Input>, Error> {
    let is_list = form.has_name("form-list");
    let record = if is_list {
        None
    } else {
        Some(Record::of(form, &auto.entity_name))
    };
    let mut after = auto.after.clone();
    let mut columns: Vec<String> = Vec::new();
    let mut line = None;
    let mut inputs = match &record {
        Some(record) => own_inputs(form, auto, fields, record)?,
        None => Vec::new(),
    };
    let marks = if is_list { Marks::default() } else { auto.marks()? };
    // the form's own columns, which it may leave to its fields
    let own_columns = is_list.then(|| super::form::list_column_fields(form, None));
    for (field, may_change) in fields.iter() {
        let name = field.name();
        if form
            .named_iter("field")
            .any(|own| own.attribute("name").is_some_and(|own| own == name))
        {
            continue;
        }
        let made = match &record {
            Some(record) => match single_field(auto, field, may_change, record, &marks) {
                Some(made) => {
                    if may_change && marks.may_change(field) && !auto.shows_text() {
                        inputs.push(record.input(field));
                    }
                    made
                }
                None => continue,
            },
            None => list_field(auto, field),
        };
        insert_after(form, &after, made);
        if is_list {
            if field.show_in_list {
                columns.push(name.clone());
            }
        } else {
            add_to_layout(form, &after, &name, auto.per_row, &mut line);
        }
        after = name;
    }
    if let Some(own_columns) = own_columns {
        add_columns(form, &auto.after, &own_columns, &columns);
    }
    Ok(inputs)
}

/// The custom fields that the form has of its own and the user sees, whatever screens they are defined for. A widget that
/// shows a value posts it too. None of a form in which nothing can be changed.
fn own_inputs(form: &MNode, auto: &AutoFields, fields: &ShownFields, record: &Record) -> Result<Vec<Input>, Error> {
    let own: Vec<(&CustomField, bool)> = form
        .named_iter("field")
        .filter_map(|field| {
            let name = field.attribute("name")?;
            let found = fields.defined.field(name.strip_prefix(FIELD)?.strip_prefix('.')?)?;
            Some((found, record.inputs.contains(&name)))
        })
        .collect();
    if own.is_empty() || (auto.shows_text() && !own.iter().any(|(_, changes)| *changes)) {
        return Ok(Vec::new());
    }
    let facade = super::saved_finds::facade()?;
    let full_name = facade.with_entity(&auto.entity_name, |entity, _, _| Ok(entity.full_name.clone()))?;
    let access = custom_field_access(&facade, &full_name);
    Ok(own
        .into_iter()
        .filter(|(field, _)| access.may_see(&field.key))
        .map(|(field, _)| record.input(field))
        .collect())
}

fn insert_after(form: &MNode, after: &str, field: MNode) {
    let at = form
        .children()
        .iter()
        .position(|child| child.has_name("field") && child.attribute_is("name", after));
    match at {
        Some(index) => form.insert_node(index + 1, field),
        None => form.append_node(field),
    }
}

/// The record of a form-single: what its `map` holds.
struct Record {
    map: String,
    value: Value,
    /// The names of the fields the form lets the user change.
    inputs: Vec<String>,
    /// Whether it is one that is not stored yet: with no map, or with one that does not have the primary key of the entity,
    /// as a copy of a record or what a screen knows of a new one.
    is_new: bool,
}

impl Record {
    /// The record of `form`, whose custom fields are those of `entity_name`.
    fn of(form: &MNode, entity_name: &str) -> Self {
        let map = form
            .attribute("map")
            .filter(|map| !map.is_empty())
            .unwrap_or_else(|| "fieldValues".to_string());
        let value = script::eval_value(&map).unwrap_or(Value::Null);
        let inputs = form
            .named_iter("field")
            .filter(|field| {
                field
                    .first_named("default-field")
                    .and_then(|sub| sub.first_child())
                    .is_some_and(|widget| {
                        !matches!(
                            &*widget.name_rc(),
                            "display" | "display-entity" | "hidden" | "ignored" | "label"
                        )
                    })
            })
            .filter_map(|field| field.attribute("name"))
            .collect();
        let has =
            |name: &String| script::value_field(&value, name).is_some_and(|key| !moqui_lib::object::is_empty(&key));
        let is_new = is_nothing(&value)
            || super::form::entity_shape(entity_name).is_ok_and(|shape| !shape.pk_fields.iter().all(has));
        Self {
            map,
            value,
            inputs,
            is_new,
        }
    }

    fn input(&self, field: &CustomField) -> Input {
        Input {
            key: field.key.clone(),
            started: (!self.is_new).then(|| self.value_of(field).unwrap_or(Value::Null)),
        }
    }

    /// The record's value of `field`, when it has one.
    fn value_of(&self, field: &CustomField) -> Option<Value> {
        match script::value_field(&self.value, FIELD)? {
            Value::Map(entries) => entries.get(&field.key).filter(|value| !value.is_null()).cloned(),
            _ => None,
        }
    }

    /// Whether `field` is for the type of this record.
    fn has_type_of(&self, field: &CustomField) -> bool {
        field
            .type_field_name
            .as_deref()
            .is_none_or(|type_field| field.for_type(&self.text(type_field)))
    }

    fn text(&self, name: &str) -> String {
        script::value_field(&self.value, name)
            .filter(|value| !value.is_null())
            .or_else(|| script::context_value(name))
            .map(|value| to_plain_string(&value))
            .unwrap_or_default()
    }
}

/// Whether a form's or a widget's map is of no record at all.
fn is_nothing(record: &Value) -> bool {
    match record {
        Value::Null => true,
        Value::Map(entries) => entries.is_empty(),
        _ => false,
    }
}

/// The `field` element of a custom field, with what [`value_of`] reads its value by.
fn field_node(auto: &AutoFields, field: &CustomField) -> MNode {
    let node = MNode::new("field");
    node.set_attribute("name", field.name());
    node.set_attribute(KEY_ATTRIBUTE, format!("{}:{}", field.key, field.field_type.key_type()));
    node.set_attribute(ENTITY_ATTRIBUTE, auto.entity_name.clone());
    node
}

const KEY_ATTRIBUTE: &str = "custom-key";
const ENTITY_ATTRIBUTE: &str = "custom-entity";

fn sub_field(node: &MNode, name: &str, field: &CustomField) -> MNode {
    let sub = node.append(name);
    sub.set_attribute("title", template_literal(&field.label));
    if let Some(help) = field.help.as_deref().filter(|help| !help.is_empty()) {
        sub.set_attribute("tooltip", template_literal(help));
    }
    sub
}

/// The field on a form of one record; `None` for one that is for another type of record.
fn single_field(
    auto: &AutoFields,
    field: &CustomField,
    may_change: bool,
    record: &Record,
    marks: &Marks,
) -> Option<MNode> {
    let edit = may_change && marks.may_change(field) && !auto.shows_text();
    // the types it is for: the form's own type field shows and hides it, else the record's type decides
    let mut when = None;
    if let Some(type_field) = field
        .type_field_name
        .as_deref()
        .filter(|_| !field.record_types.is_empty())
    {
        if edit && !auto.type_field.is_empty() {
            when = Some(auto.type_field.as_str());
        } else if edit && record.inputs.iter().any(|input| input == type_field) {
            when = Some(type_field);
        } else if !record.has_type_of(field) {
            return None;
        }
    }
    let node = field_node(auto, field);
    let sub = sub_field(&node, "default-field", field);
    if !edit {
        add_display(auto, &node, &sub, field, Some(record));
        return Some(node);
    }
    // a field made required after the record was made, which has no value of it, is not asked for with every other change
    let required = field.required && (record.is_new || record.value_of(field).is_some() || !record.has_type_of(field));
    add_input(&sub, auto, field, record, required);
    if let Some(type_field) = when {
        let types = field.record_types.join(",");
        let conditions: &[&str] = if required {
            &["visible-when", "require-when"]
        } else {
            &["visible-when"]
        };
        for name in conditions {
            let condition = sub.append(*name);
            condition.set_attribute("field", type_field);
            condition.set_attribute("value", types.clone());
        }
    } else if required {
        sub.set_attribute("required", "true");
    }
    // the save decides: another choice in the form may ask for other fields, so the browser holds no one up
    if marks.required.contains(&field.key) {
        sub.set_attribute("title", template_literal(&format!("{} *", field.label)));
    }
    Some(node)
}

fn add_input(sub: &MNode, auto: &AutoFields, field: &CustomField, record: &Record, required: bool) {
    // the default is for a new record: one that has no value is not given it by being opened
    let default = field
        .default_value
        .as_deref()
        .filter(|_| record.is_new)
        .map(template_literal);
    let set_default = |widget: &MNode, name: &str| {
        if let Some(default) = &default {
            widget.set_attribute(name, default.clone());
        }
    };
    match field.field_type {
        CustomFieldType::LongText => {
            let area = sub.append("text-area");
            area.set_attribute("rows", "3");
            area.set_attribute("autogrow", "true");
            if let Some(length) = field.max_length {
                area.set_attribute("maxlength", length.to_string());
            }
            set_default(&area, "default-value");
        }
        CustomFieldType::Date | CustomFieldType::DateTime => {
            let date = sub.append("date-time");
            date.set_attribute("type", date_type(field.field_type));
            set_default(&date, "default-value");
        }
        CustomFieldType::YesNo | CustomFieldType::Choice | CustomFieldType::Choices => {
            let drop = sub.append("drop-down");
            drop.set_attribute(
                "allow-empty",
                if required && default.is_none() { "false" } else { "true" },
            );
            if field.field_type == CustomFieldType::Choices {
                drop.set_attribute("allow-multiple", "true");
            }
            if required {
                // the user chooses: the first option is not the value of a record that has none
                drop.set_attribute("required-manual-select", "true");
            }
            set_default(&drop, "no-current-selected-key");
            add_options(&drop, field, Some(record));
        }
        CustomFieldType::User | CustomFieldType::Party if !auto.options_transition.is_empty() => {
            let drop = sub.append("drop-down");
            drop.set_attribute("allow-empty", "true");
            add_record_options(&drop, auto, field);
            if let Some(shown) = record_of(field.field_type) {
                // the record the value names, which the search has not found yet
                let current = drop.append("entity-options");
                current.set_attribute("text", shown.text.clone());
                let find = current.append("entity-find");
                find.set_attribute("entity-name", shown.entity_name.clone());
                find.set_attribute("cache", "true");
                if let Some(key) = single_key(&shown.entity_name) {
                    let condition = find.append("econdition");
                    condition.set_attribute("field-name", key);
                    condition.set_attribute("from", value_expression(field, Some(record)));
                }
            }
        }
        kind => {
            let line = sub.append("text-line");
            let number = matches!(kind, CustomFieldType::Integer | CustomFieldType::Decimal);
            line.set_attribute("size", if number { "10" } else { "30" });
            if let Some(length) = field.max_length.filter(|_| !number) {
                line.set_attribute("maxlength", length.to_string());
            }
            set_default(&line, "default-value");
        }
    }
}

/// The field's value in an expression: of the form's record, or of a list's row ([`fill_row`]).
fn value_expression(field: &CustomField, record: Option<&Record>) -> String {
    let key = &field.key;
    match record {
        Some(record) => format!("(({})?.{FIELD}?.{key} || '')", record.map),
        None => format!("(ec.context['{FIELD}.{key}'] || '')"),
    }
}

/// The options a record may be given: those that have not ended, and an ended one while the record has it.
fn add_options(drop: &MNode, field: &CustomField, record: Option<&Record>) {
    if field.field_type == CustomFieldType::YesNo {
        for (key, text) in YES_NO {
            let option = drop.append("option");
            option.set_attribute("key", key);
            option.set_attribute("text", text);
        }
        return;
    }
    let held: Vec<String> = record
        .and_then(|record| record.value_of(field))
        .map(|value| items_of(&value))
        .unwrap_or_default();
    for option in &field.options {
        // a list's find takes the ended ones too, as records have them
        if option.ended() && record.is_some() && !held.contains(&option.value) {
            continue;
        }
        let node = drop.append("option");
        node.set_attribute("key", template_literal(&option.value));
        node.set_attribute("text", template_literal(&option.label));
    }
}

/// The options of a user or party field, found by the screen's transition as the user types.
fn add_record_options(drop: &MNode, auto: &AutoFields, field: &CustomField) {
    let options = drop.append("dynamic-options");
    options.set_attribute("transition", auto.options_transition.clone());
    options.set_attribute("server-search", "true");
    options.set_attribute("min-length", "0");
    options.set_attribute(
        "parameter-map",
        format!(
            "{{customFieldId: '{}', type: '{}'}}",
            field.id.replace(['\\', '\''], ""),
            field.field_type.enum_id()
        ),
    );
}

const YES_NO: [(&str, &str); 2] = [("Y", "Yes"), ("N", "No")];

fn date_type(kind: CustomFieldType) -> &'static str {
    if kind == CustomFieldType::Date {
        "date"
    } else {
        "timestamp"
    }
}

fn single_key(entity_name: &str) -> Option<String> {
    let shape = super::form::entity_shape(entity_name).ok()?;
    shape.pk_fields.first().cloned()
}

/// The value as text: a list's by its labels, a user or party by its name, a link as one.
fn add_display(auto: &AutoFields, node: &MNode, sub: &MNode, field: &CustomField, record: Option<&Record>) {
    match field.field_type {
        CustomFieldType::User | CustomFieldType::Party => {
            if let Some(record) = record_of(field.field_type) {
                let display = sub.append("display-entity");
                display.set_attribute("entity-name", record.entity_name);
                if !record.text.is_empty() {
                    display.set_attribute("text", record.text);
                }
                display.set_attribute("also-hidden", "false");
                return;
            }
        }
        CustomFieldType::Link if record.is_none_or(|record| record.value_of(field).is_some()) => {
            let link = sub.append("link");
            let value = value_expression(field, record);
            link.set_attribute("condition", value.clone());
            let value = format!("${{{value}}}");
            link.set_attribute("url", value.clone());
            link.set_attribute("url-type", "plain");
            link.set_attribute("link-type", "anchor");
            link.set_attribute("target-window", "_blank");
            link.set_attribute("text", value);
            return;
        }
        CustomFieldType::YesNo | CustomFieldType::Choice | CustomFieldType::Choices => {
            let display = sub.append("display");
            let value = value_expression(field, record);
            let of = format!("'{}', '{}'", auto.entity_name.replace(['\\', '\''], ""), field.key);
            display.set_attribute("text", format!("${{sri.customFieldText({of}, {value})}}"));
            display.set_attribute("also-hidden", "false");
            return;
        }
        CustomFieldType::Integer | CustomFieldType::Decimal if record.is_none() => {
            node.set_attribute("align", "right");
        }
        _ => {}
    }
    sub.append("display").set_attribute("also-hidden", "false");
}

/// The field of a list: a column, and with a definition that says so a condition of its find.
fn list_field(auto: &AutoFields, field: &CustomField) -> MNode {
    let node = field_node(auto, field);
    let header = sub_field(&node, "header-field", field);
    match field.field_type {
        // no order says anything of these
        CustomFieldType::Choices | CustomFieldType::LongText => {}
        CustomFieldType::Text | CustomFieldType::Link => header.set_attribute("show-order-by", "case-insensitive"),
        _ => header.set_attribute("show-order-by", "true"),
    }
    if field.is_filter && auto.field_type != "display" {
        match field.field_type {
            CustomFieldType::Integer | CustomFieldType::Decimal => {
                header.append("range-find").set_attribute("size", "10");
            }
            CustomFieldType::Date => header.append("date-find").set_attribute("type", "date"),
            CustomFieldType::DateTime => header.append("date-period").set_attribute("time", "true"),
            CustomFieldType::YesNo | CustomFieldType::Choice | CustomFieldType::Choices => {
                let drop = header.append("drop-down");
                drop.set_attribute("allow-empty", "true");
                add_options(&drop, field, None);
            }
            CustomFieldType::User | CustomFieldType::Party if !auto.options_transition.is_empty() => {
                let drop = header.append("drop-down");
                drop.set_attribute("allow-empty", "true");
                add_record_options(&drop, auto, field);
            }
            CustomFieldType::User | CustomFieldType::Party => {
                header.append("text-line").set_attribute("size", "20");
            }
            CustomFieldType::Text | CustomFieldType::LongText | CustomFieldType::Link => {
                let find = header.append("text-find");
                find.set_attribute("size", "30");
                find.set_attribute("hide-options", "true");
            }
        }
    }
    let sub = node.append("default-field");
    sub.set_attribute("title", template_literal(&field.label));
    add_display(auto, &node, &sub, field, None);
    node
}

/// A `field-ref` for the new field in the form's `field-layout`, on a line of its own below the one that has the field it
/// goes after; else last. With `per_row` over one it shares `line`, the `field-row` of the new fields before it, while
/// that has room. A layout with `fields-not-referenced` shows it there.
fn add_to_layout(form: &MNode, after: &str, name: &str, per_row: usize, line: &mut Option<MNode>) {
    let Some(layout) = form.first_named("field-layout") else {
        return;
    };
    if descendant(&layout, &|node| node.has_name("fields-not-referenced")).is_some() {
        return;
    }
    let mut reference = MNode::new("field-ref");
    reference.set_attribute("name", name);
    if per_row > 1 {
        if let Some(line) = line.as_ref().filter(|line| line.child_count() < per_row) {
            line.append_node(reference);
            return;
        }
        let row = MNode::new("field-row");
        row.append_node(reference);
        *line = Some(row.clone());
        reference = row;
    }
    let anchor = descendant(&layout, &|node| {
        node.has_name("field-ref") && node.attribute_is("name", after)
    });
    let Some(mut anchor) = anchor else {
        layout.append_node(reference);
        return;
    };
    // out of a row, which has as many fields as it was laid out for
    while let Some(parent) = anchor.parent() {
        if !matches!(&*parent.name_rc(), "field-row" | "field-row-big") {
            break;
        }
        anchor = parent;
    }
    match anchor
        .parent()
        .and_then(|parent| Some((parent.index_of(&anchor)?, parent)))
    {
        Some((index, parent)) => parent.insert_node(index + 1, reference),
        None => layout.append_node(reference),
    }
}

fn descendant(node: &MNode, found: &dyn Fn(&MNode) -> bool) -> Option<MNode> {
    node.child_iter().find_map(|child| {
        if found(&child) {
            Some(child)
        } else {
            descendant(&child, found)
        }
    })
}

/// Columns for the custom fields shown in lists, after the column of the field `after`, else last. Fields that are not
/// columns can be chosen by the user, so a list that leaves its columns to its fields gets `columns` of them. A `columns`
/// of a type (a phone's) is as its screen has it.
fn add_columns(form: &MNode, after: &str, own: &[(String, Option<String>)], added: &[String]) {
    let untyped = form
        .children_named("columns")
        .into_iter()
        .find(|columns| columns.attribute("type").is_none_or(|kind| kind.is_empty()));
    let (parent, element) = if let Some(columns) = untyped {
        (columns, "column")
    } else if form.first_named("form-list-column").is_some() {
        (form.clone(), "form-list-column")
    } else {
        let columns = form.append("columns");
        for (name, _) in own {
            columns
                .append("column")
                .append("field-ref")
                .set_attribute("name", name.clone());
        }
        (columns, "column")
    };
    let holds = |column: &MNode, name: &str| {
        column.has_name(element)
            && column
                .children_named("field-ref")
                .iter()
                .any(|reference| reference.attribute_is("name", name))
    };
    let children = parent.children();
    let first = children
        .iter()
        .position(|column| holds(column, after))
        .or_else(|| children.iter().rposition(|column| column.has_name(element)))
        .map_or(parent.child_count(), |index| index + 1);
    for (at, name) in added.iter().enumerate() {
        let column = MNode::new(element);
        column.append("field-ref").set_attribute("name", name.clone());
        parent.insert_node(first + at, column);
    }
}

/// `sri.hasCustomFields(entityName, record, screenPath, mayChange)`: whether the user sees, or for `may_change` may change,
/// a custom field of the record that the expression `map` gives, on the screen at `screen_path` or `active`.
pub(super) fn has_custom_fields(
    entity_name: &str,
    map: &str,
    screen_path: &str,
    active: &str,
    may_change: bool,
) -> Result<bool, Error> {
    let value = script::eval_value(map).unwrap_or(Value::Null);
    if is_nothing(&value) {
        return Ok(false);
    }
    let record = Record {
        map: map.to_string(),
        value,
        inputs: Vec::new(),
        is_new: false,
    };
    let auto = AutoFields {
        entity_name: entity_name.to_string(),
        field_type: "display".to_string(),
        screen_path: screen_path.to_string(),
        per_row: 1,
        ..AutoFields::default()
    };
    let fields = shown_fields(&auto, auto.path(Some(active))?.as_deref())?;
    let found = fields
        .iter()
        .any(|(field, may)| (may || !may_change) && record.has_type_of(field));
    Ok(found)
}

/// The name a find selects a form's field by: a custom field's with its type.
pub(super) fn select_name(field: &MNode, name: String) -> String {
    match field.attribute(KEY_ATTRIBUTE) {
        Some(key) if !key.is_empty() => format!("{FIELD}.{key}"),
        _ => name,
    }
}

/// The value of a custom field in the record of a form-single, as the type of its definition. `None` for a field that is
/// not one, or that the record has no value of.
pub(super) fn value_of(field: &NodeLit, record: &Value) -> Option<Value> {
    let key = JsonKey::of(FIELD, field.attr(KEY_ATTRIBUTE)).ok()?;
    match script::value_field(record, FIELD)? {
        Value::Map(entries) => typed(&key, entries.get(key.key())?),
        _ => None,
    }
}

fn typed(key: &JsonKey, value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::List(_) => Some(value.clone()),
        other => Some(key.selected(other)),
    }
}

/// The custom fields of a form-list: the name of each one's field, and its key with the type of its definition.
pub(super) fn keys_of(form: &MNode) -> Vec<(String, JsonKey)> {
    if !form.has_name("form-list") {
        return Vec::new();
    }
    form.named_iter("field")
        .filter_map(|field| {
            let key = field.attribute(KEY_ATTRIBUTE)?;
            Some((field.attribute("name")?, JsonKey::of(FIELD, &key).ok()?))
        })
        .collect()
}

/// Give a list's row the value of each of its custom fields by the field's name: a find selected it, or the row has the
/// whole `customFields`. One it has no value of is null there, as a find option of the same name is in the context.
pub(super) fn fill_row(keys: &[(String, JsonKey)], row: &mut ValueMap) {
    for (name, key) in keys {
        let value = match (row.get(name), row.get(FIELD)) {
            (Some(own), _) if !own.is_null() => typed(key, own),
            (_, Some(Value::Map(entries))) => entries.get(key.key()).and_then(|value| typed(key, value)),
            _ => None,
        };
        row.insert(name.clone(), value.unwrap_or(Value::Null));
    }
}

/// The values of a list field: its list, the JSON text a find selects of one, or the one value.
fn items_of(value: &Value) -> Vec<String> {
    match value {
        Value::Null => Vec::new(),
        Value::List(items) => items.iter().map(to_plain_string).collect(),
        other => {
            let text = to_plain_string(other);
            if text.starts_with('[') {
                if let Ok(items) = serde_json::from_str::<Vec<String>>(&text) {
                    return items;
                }
            }
            vec![text]
        }
    }
}

/// `sri.customFieldText(entityName, key, value)`: the value of a list or yes/no field as people read it, the labels of its
/// options. A value with no option is itself.
pub fn custom_field_text(entity_name: &str, key: &str, value: &Value) -> String {
    let localized = |text: &str| crate::l10n::localize(text).unwrap_or_else(|_| text.to_string());
    let defined = super::saved_finds::facade()
        .ok()
        .and_then(|facade| {
            let full_name = facade
                .with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))
                .ok()?;
            custom_fields(&facade, &full_name).ok()
        })
        .flatten();
    let field = defined.as_ref().and_then(|defined| defined.field(key));
    let label = |item: String| {
        let found = match field {
            Some(field) if field.field_type == CustomFieldType::YesNo => YES_NO
                .iter()
                .find(|(key, _)| *key == item)
                .map(|(_, text)| localized(text)),
            Some(field) => field
                .options
                .iter()
                .find(|option| option.value == item)
                .map(|option| localized(&option.label)),
            None => None,
        };
        found.unwrap_or(item)
    };
    items_of(value).into_iter().map(label).collect::<Vec<_>>().join(", ")
}
