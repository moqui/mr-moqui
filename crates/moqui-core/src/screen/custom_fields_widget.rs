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

//! `custom-fields` (docs/data/Custom-Fields.md, On screens): the custom fields of a record, where its screen puts them. As
//! an app home's widgets are ([`super::home_widgets`]), it is written as the widgets it stands for when a screen is read,
//! so every render mode draws it: a section with a form-single of the values and, for a user who may change one of them,
//! a dialog with the form that does. Both forms take their fields by `auto-fields-custom`, for each render.

use moqui_lib::node::MNode;

use super::custom_fields;
use super::home_widgets::{literal, name_attr, problem};
use crate::context::Error;

pub(super) const ELEMENT: &str = "custom-fields";

/// The section `element` stands for. With no field to show for the record it renders nothing.
///
/// # Errors
///
/// An `id` that is no name, or no `entity-name` or `record`.
pub(super) fn section(element: &MNode, location: &str) -> Result<MNode, Error> {
    let id = name_attr(element, "id", "CustomFields", location)?;
    let given = |name: &str| element.attribute(name).filter(|value| !value.trim().is_empty());
    let (Some(entity_name), Some(record)) = (given("entity-name"), given("record")) else {
        return Err(problem(element, location, "entity-name and record are required"));
    };
    let shows = |may_change: bool| {
        format!(
            "sri.hasCustomFields({}, {}, {}, {may_change})",
            literal(element, "entity-name"),
            literal(element, "record"),
            literal(element, "screen-path")
        )
    };
    let form = |parent: &MNode, name: &str| {
        let form = parent.append("form-single");
        form.set_attribute("name", format!("{id}{name}"));
        form.set_attribute("map", record.clone());
        form
    };
    let add_fields = |form: &MNode, field_type: &str| {
        let fields = form.append(custom_fields::ELEMENT);
        fields.set_attribute("entity-name", entity_name.clone());
        fields.set_attribute("field-type", field_type);
        for name in ["screen-path", "options-transition"] {
            if let Some(value) = given(name) {
                fields.set_attribute(name, value);
            }
        }
        fields
    };

    let section = MNode::new("section");
    section.set_attribute("name", id.clone());
    section.set_attribute("condition", shows(false));
    let container = section.append("widgets").append("container");
    container.set_attribute("id", id.clone());
    if let Some(style) = given("style") {
        container.set_attribute("style", style);
    }
    let values = form(&container, "Values");
    add_fields(&values, "display").set_attribute("per-row", "2");
    values.append("field-layout");

    let Some(transition) = given("transition") else {
        return Ok(section);
    };
    let mut condition = shows(true);
    if given("read-only").is_some() {
        condition = format!(
            "!['true', 'Y'].includes(ec.resource.expandNoL10n({}, '')) && {condition}",
            literal(element, "read-only")
        );
    }
    let dialog = container.append("container-dialog");
    dialog.set_attribute("id", format!("{id}Edit"));
    dialog.set_attribute("button-text", "Edit");
    dialog.set_attribute("icon", "sym_o_edit");
    dialog.set_attribute("type", "default");
    dialog.set_attribute("title", given("title").unwrap_or_else(|| "Custom fields".to_string()));
    dialog.set_attribute("width", "600");
    dialog.set_attribute("condition", condition);
    let edit = form(&dialog, "Form");
    edit.set_attribute("transition", transition);
    let key = edit.append("auto-fields-entity");
    key.set_attribute("entity-name", entity_name.clone());
    key.set_attribute("include", "pk");
    key.set_attribute("field-type", "hidden");
    // the form posts the record's lastUpdatedStamp of itself
    add_fields(&edit, "edit");
    let submit = edit.append("field");
    submit.set_attribute("name", "submitButton");
    let submit = submit.append("default-field");
    submit.set_attribute("title", "Save");
    submit.append("submit");
    Ok(section)
}
