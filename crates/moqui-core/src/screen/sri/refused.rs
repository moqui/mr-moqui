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

//! What a refused submit had, for the form it was typed in. The session keeps the inputs of a refused submit for the next
//! request, as Java does, and a form of that name shows them again. Unlike Java only where the form is of the same record: the
//! same name is in each row of a list, and on the page or in the dialog of another record that is opened next, where the
//! inputs, and the hidden key among them, would make the next save one of the record that was refused.

use std::collections::BTreeMap;

use moqui_lib::node::MNode;
use moqui_lib::object::to_plain_string;

use super::fields::own_field_value;
use super::forms::form_of;
use super::{node_parameters, NodeLit};
use crate::context::Error;
use crate::screen::render::RenderState;
use crate::user::kept;
use crate::{l10n, script, web};

/// The inputs that a form sends and nobody types.
const SENT_UNTYPED: [&str; 3] = ["hidden", "display", "display-entity"];

/// What the refused submit had for `field`, when its form is the one submitted, of the same record. Never of a field that
/// nobody types: its value is that of the record as it is now.
pub(super) fn value(field: &NodeLit) -> Option<String> {
    let form = field.parent.as_deref().filter(|form| form.name == "form-single")?;
    let had = web::saved_for_page().error_parameters;
    if had.get("moquiFormName").map(String::as_str) != Some(form.attr("name")) {
        return None;
    }
    let found = had.get(field.attr("name")).filter(|text| !text.is_empty())?;
    let same = crate::screen::with_current_render(|state| of_same_record(state, form, field.attr("name"), &had));
    match same {
        Some(Ok(true)) => Some(found.clone()),
        Some(Ok(false)) | None => None,
        Some(Err(err)) => {
            tracing::debug!("form {} does not get what was refused of it: {err}", form.attr("name"));
            None
        }
    }
}

/// Whether what the form sends of its record, and nobody types, is what the refused submit had, and `asked` is a field that
/// is typed. What the session never keeps, as a value named like a secret ([`kept::keeps`]), says nothing. In a row a form
/// that has nothing else of the kind cannot be told from that of another row.
fn of_same_record(
    state: &RenderState,
    form: &NodeLit,
    asked: &str,
    had: &BTreeMap<String, String>,
) -> Result<bool, Error> {
    let instance = form_of(state, form.attr("name"))?;
    let node = instance.shared_node()?;
    let posted = |name: &str| had.get(name).map_or("", String::as_str);
    let mut told = false;
    let mut sent = Vec::new();
    for field in node.named_iter("field") {
        let name = field.attribute("name").unwrap_or_default();
        sent.push(name.clone());
        let Some(widget) = untyped_widget(&field)? else {
            continue;
        };
        if name == asked {
            return Ok(false);
        }
        // a display sends its field's value without the default that it shows
        let default = widget
            .attribute("default-value")
            .filter(|_| widget.has_name("hidden"))
            .unwrap_or_default();
        if made_for_each_page(&name, &field.attribute("from").unwrap_or_default(), &default) {
            continue;
        }
        let own = own_text(form, &field, &default)?;
        if !had.contains_key(&name) && (!kept::keeps(&name) || own.len() > kept::VALUE) {
            continue;
        }
        if own != posted(&name) {
            return Ok(false);
        }
        told = true;
    }
    if let Some(hidden) = node.first_named("hidden-parameters") {
        for (name, value) in node_parameters(&lit(&hidden, None))? {
            if sent.contains(&name) || !had.contains_key(&name) {
                continue;
            }
            if to_plain_string(&value) != posted(&name) {
                return Ok(false);
            }
            told = true;
        }
    }
    if script::context_in_row() {
        return Ok(told);
    }
    // the record that the page's address names, where the form does not send that name itself
    let declared = state.url_info.path_defs.iter().flat_map(|def| &def.parameters);
    Ok(declared
        .filter(|parameter| !sent.contains(&parameter.name))
        .all(|parameter| {
            let here = web::parameter(&parameter.name).map_or_else(String::new, |value| to_plain_string(&value));
            here.is_empty() || had.get(&parameter.name).is_none_or(|there| *there == here)
        }))
}

/// The widget of a field that the form sends and nobody types, of the sub-field that shows.
fn untyped_widget(field: &MNode) -> Result<Option<MNode>, Error> {
    let mut shown = None;
    for sub in field.children_named("conditional-field") {
        if script::eval_condition(&sub.attribute("condition").unwrap_or_default())? {
            shown = Some(sub);
            break;
        }
    }
    let shown = shown.or_else(|| field.first_named("default-field"));
    Ok(shown.and_then(|sub| {
        sub.children().into_iter().find(|widget| {
            SENT_UNTYPED.iter().any(|name| widget.has_name(name))
                && widget.attribute("also-hidden").is_none_or(|sends| sends != "false")
                // asked for by the browser later, so the page does not have it
                && widget.attribute("dynamic-transition").is_none_or(|transition| transition.is_empty())
        })
    }))
}

/// A key or a time that each page has another of: it does not say which record the form is of. The names are those of
/// `moqui.isOneTime` in the browser (MoquiLib.js).
fn made_for_each_page(name: &str, from: &str, default: &str) -> bool {
    let base = name
        .rsplit_once('_')
        .filter(|(_, row)| !row.is_empty() && row.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(name, |(base, _)| base);
    name.to_ascii_lowercase().contains("operationkey")
        || ["operationId", "createFormKey", "bulkKey"]
            .iter()
            .any(|key| base.eq_ignore_ascii_case(key))
        || [from, default]
            .iter()
            .any(|text| text.contains("randomString") || text.contains("nowTimestamp"))
}

/// What the form sends of the record itself for `field`, as [`super::get_field_value_plain_string`] has it.
fn own_text(form: &NodeLit, field: &MNode, default: &str) -> Result<String, Error> {
    let value = own_field_value(&lit(field, Some(form)), "")?;
    if moqui_lib::object::is_empty(&value) && !default.is_empty() {
        return script::expand(default);
    }
    Ok(l10n::sent_text(&value))
}

fn lit(node: &MNode, parent: Option<&NodeLit>) -> NodeLit {
    NodeLit {
        name: node.name(),
        attrs: node.attributes().into_iter().collect(),
        text: node.text().unwrap_or_default(),
        children: node.children().iter().map(|child| lit(child, None)).collect(),
        parent: parent.map(|parent| Box::new(parent.clone())),
    }
}
