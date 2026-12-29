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

//! What `moqui lint --screens` says of a page shown again after a save (docs/ui/Qvt-Client.md, Pages updated in place).
//!
//! `update-in-place` on a screen that is server-static for qvt does nothing in the browser ([`static_screen`]).
//!
//! A bulk action (a form of a list's `row-selection`) whose field has the name of a `parameter` of its screen, where the
//! transition answers with the screen (`url="."`), has the list shown for the value typed: the answer's address takes the
//! screen's parameters from the request ([`scan`]; mr-boss's Cases posted `assigneePartyId`, and then showed that assignee's
//! cases alone). A field the user does not fill (`hidden`, `display`) hands the page's own value on and is not read, nor is
//! one whose name the transition sets itself. The transition may be in another file (`transition-include`, [`across`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use moqui_lib::node::MNode;

/// The widgets of a field that the user does not fill.
const NOT_FILLED: &[&str] = &[
    "hidden",
    "display",
    "display-entity",
    "ignored",
    "label",
    "link",
    "submit",
    "reset",
];

/// A name that a script assigns, or names in quotes (`ec.context.put('ownerPartyId', ...)`).
static SET_NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r#"\b([A-Za-z_]\w*)\s*=(?:[^=>]|$)|['"]([A-Za-z_]\w*)['"]"#).expect("the set name pattern")
});

/// The finding for `update-in-place` on a screen that is server-static for qvt.
pub(crate) fn static_screen(root: &MNode) -> Option<(u32, String)> {
    let modes = root.attribute("server-static")?;
    root.attribute("update-in-place")?;
    modes
        .split(',')
        .any(|mode| matches!(mode.trim(), "all" | "qvt"))
        .then(|| {
            (
                root.line(),
                format!(
                    "<{}> update-in-place has no effect in the browser with server-static=\"{modes}\": the template sent does not \
                     have the values",
                    root.name()
                ),
            )
        })
}

/// A field of a bulk action with the name of a parameter of its screen.
#[derive(Clone, Debug)]
pub(crate) struct BulkField {
    line: u32,
    form: String,
    field: String,
    transition: String,
}

impl BulkField {
    fn finding(&self) -> (u32, String) {
        let Self {
            line,
            form,
            field,
            transition,
        } = self;
        (
            *line,
            format!(
                "bulk action {form}: its field {field} is a parameter of the screen, which transition {transition} answers with \
                 (url=\".\"), so the list is then shown for the value typed; give the field a name of its own, such as \
                 to{}{}, and read that in the transition",
                field.get(..1).unwrap_or_default().to_uppercase(),
                field.get(1..).unwrap_or_default()
            ),
        )
    }
}

/// What one screen file has for the check.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bulk {
    /// The file's transitions that answer with the screen itself, each with the names it sets.
    here: BTreeMap<String, BTreeSet<String>>,
    /// The fields whose transition is included from another file, with its location.
    included: Vec<(BulkField, String)>,
}

/// The findings the file decides alone into `out`, and what [`across`] needs for the rest.
pub(crate) fn scan(root: &MNode, out: &mut Vec<(u32, String)>) -> Bulk {
    let mut bulk = Bulk::default();
    for transition in root.children_named("transition") {
        if let (Some(name), true) = (transition.attribute("name"), answers_here(&transition)) {
            let mut names = BTreeSet::new();
            set_names(&transition, &mut names);
            bulk.here.insert(name, names);
        }
    }
    let parameters: BTreeSet<String> = root
        .children_named("parameter")
        .iter()
        .filter_map(|parameter| parameter.attribute("name"))
        .collect();
    if parameters.is_empty() {
        return bulk;
    }
    let includes: BTreeMap<String, String> = root
        .children_named("transition-include")
        .iter()
        .filter_map(|include| Some((include.attribute("name")?, include.attribute("location")?)))
        .collect();
    let mut fields = Vec::new();
    bulk_fields(root, &parameters, &mut fields);
    for field in fields {
        if bulk.answers(&field) {
            out.push(field.finding());
        } else if let Some(location) = includes.get(&field.transition) {
            bulk.included.push((field, location.clone()));
        }
    }
    bulk
}

impl Bulk {
    /// Whether the field's transition is here, answers with the screen, and leaves the field's name as it was sent.
    fn answers(&self, field: &BulkField) -> bool {
        self.here
            .get(&field.transition)
            .is_some_and(|names| !names.contains(&field.field))
    }
}

/// The findings of the fields whose transition is in another file: (file index, line, detail).
pub(crate) fn across(files: &[(&Path, &Bulk)]) -> Vec<(usize, u32, String)> {
    let index: BTreeMap<&Path, &Bulk> = files.iter().copied().collect();
    let components = crate::shortcut_lint::component_dirs(files.iter().map(|(path, _)| *path));
    let mut out = Vec::new();
    for (at, (_, bulk)) in files.iter().enumerate() {
        for (field, location) in &bulk.included {
            let included = location
                .strip_prefix("component://")
                .and_then(|rest| rest.split_once('/'))
                .and_then(|(name, inner)| index.get(components.get(name)?.join(inner).as_path()));
            if included.is_some_and(|included| included.answers(field)) {
                let (line, detail) = field.finding();
                out.push((at, line, detail));
            }
        }
    }
    out
}

/// Whether a transition answers a request without errors with its own screen.
fn answers_here(transition: &MNode) -> bool {
    transition.child_iter().any(|response| {
        (response.has_name("default-response") || response.has_name("conditional-response"))
            && !response.attribute_is("url-type", "plain")
            && response
                .attribute("url")
                .is_some_and(|url| url == "." || url.starts_with(".?"))
    })
}

/// The names under a transition that it sets: a `set`, a script, and a response's parameter with a value of its own.
fn set_names(node: &MNode, names: &mut BTreeSet<String>) {
    for child in node.child_iter() {
        if child.has_name("set") {
            names.extend(child.attribute("field"));
        } else if child.has_name("script") {
            let text = child.text().unwrap_or_default();
            for found in SET_NAME.captures_iter(&text) {
                names.extend(
                    found
                        .get(1)
                        .or_else(|| found.get(2))
                        .map(|name| name.as_str().to_string()),
                );
            }
        } else if child.has_name("parameter")
            && (child.attribute("from").is_some() || child.attribute("value").is_some())
        {
            names.extend(child.attribute("name"));
        }
        set_names(&child, names);
    }
}

/// The fields the user fills in the forms of each `row-selection` that have the name of one of `parameters`.
fn bulk_fields(node: &MNode, parameters: &BTreeSet<String>, out: &mut Vec<BulkField>) {
    for child in node.child_iter() {
        if child.has_name("row-selection") {
            for action in child.children_named("action") {
                for form in action.children_named("form-single") {
                    form_fields(&form, parameters, out);
                }
            }
        }
        bulk_fields(&child, parameters, out);
    }
}

fn form_fields(form: &MNode, parameters: &BTreeSet<String>, out: &mut Vec<BulkField>) {
    for field in form.children_named("field") {
        let Some(name) = field.attribute("name").filter(|name| parameters.contains(name)) else {
            continue;
        };
        let filled = field.child_iter().any(|part| {
            part.child_iter()
                .any(|widget| !NOT_FILLED.contains(&widget.name().as_str()))
        });
        if filled {
            out.push(BulkField {
                line: field.line(),
                form: form.attribute("name").unwrap_or_default(),
                field: name,
                transition: form.attribute("transition").unwrap_or_default(),
            });
        }
    }
}

#[cfg(test)]
#[path = "in_place_lint_tests.rs"]
mod tests;
