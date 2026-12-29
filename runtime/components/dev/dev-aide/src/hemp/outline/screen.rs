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

//! The hand-off of a Screen Outline to the screen builder (plans/archive/Dev-HEMP.md §7.2, §3.3, §3.4, H20): Create
//! screen makes the outline's screen in a component the user may write, a subscreen of a screen they pick, from a
//! gallery archetype with a box for each section and a form for each form or table element, and writes in one change
//! set the outline's `prototype` link and the screen's tag (the forms made too, each with its element's `implements`
//! link and tag); Finish makes the prototype the `implements`, once the screen is there; Link element records a form or
//! transition of the screen on an element, link and tag together. Each link and its tag are the shared helper's
//! ([`built::plan`], [`built::plan_removal`]), over the texts this module holds, so Create screen is one change set.

use std::collections::HashSet;
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{self, Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::ops::live;
use super::{builder_url, component_file, edit_of, name_of, nonempty, plain, save, screen_file};
use crate::hemp::built::{self, Built, Text};
use crate::hemp::changes::{self, FileChange};
use crate::hemp::links::{remove_link_text, LinkTarget};
use crate::hemp::{
    apply, attr, child, child_text, file_ref, find_set, name_of_title, outline_of, read_relative, set_of, Loaded, Set,
};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_screen_parents), get_screen_parents)?;
    registry.service_function(
        moqui_core::service_location!(create_outline_screen),
        create_outline_screen,
    )?;
    registry.service_function(
        moqui_core::service_location!(finish_outline_screen),
        finish_outline_screen,
    )?;
    registry.service_function(
        moqui_core::service_location!(link_outline_element),
        link_outline_element,
    )?;
    registry.service_function(
        moqui_core::service_location!(unlink_outline_element),
        unlink_outline_element,
    )
}

/// The most screen files the parent picker walks in a component.
const SCREEN_FILES_LIMIT: usize = 2000;

/// The most parents the picker offers at once.
const PARENTS_LIMIT: usize = 50;

/// The screen an outline's own link names: its `implements` link to a screen (the finished Screen), else its
/// `prototype` (the Functional Wireframe).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScreenLink {
    /// `prototype` or `implements`.
    pub kind: &'static str,
    /// The screen's index id (`screen:component://my-site/screen/MySite/Pack.xml`).
    pub artifact: String,
}

/// The screen link of an outline's root, [`ScreenLink`].
pub(crate) fn screen_link(outline: &OutlineNode) -> Option<ScreenLink> {
    let of = |kind: &'static str| {
        outline
            .children
            .iter()
            .filter(|link| link.name == "link" && link.attr("type").map(str::trim) == Some(kind))
            .filter_map(|link| link.attr("artifact").map(str::trim))
            .find(|artifact| screen_place(artifact).is_some())
            .map(|artifact| ScreenLink {
                kind,
                artifact: artifact.to_string(),
            })
    };
    of("implements").or_else(|| of("prototype"))
}

/// The component and the path in it of a screen's index id (`screen:component://my-site/screen/MySite/Pack.xml` is
/// `my-site` and `screen/MySite/Pack.xml`), `None` for another id.
pub(crate) fn screen_place(artifact: &str) -> Option<(&str, &str)> {
    let rest = artifact
        .strip_prefix("screen:")
        .or_else(|| artifact.strip_prefix("screen-extend:"))?;
    let (component, path) = rest.strip_prefix("component://")?.split_once('/')?;
    let safe = !component.is_empty()
        && path.ends_with(".xml")
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    safe.then_some((component, path))
}

/// Where an outline's screen is: none, its prototype, finished, or a link to a screen that is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScreenState {
    None,
    Prototype,
    Finished,
    Missing,
}

impl ScreenState {
    /// The state of `link` whose screen file `exists`.
    pub(crate) fn of(link: Option<&ScreenLink>, exists: bool) -> Self {
        match link {
            None => Self::None,
            Some(_) if !exists => Self::Missing,
            Some(link) if link.kind == "implements" => Self::Finished,
            Some(_) => Self::Prototype,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Prototype => "prototype",
            Self::Finished => "finished",
            Self::Missing => "missing",
        }
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::None => "no screen yet",
            Self::Prototype => "prototype",
            Self::Finished => "finished",
            Self::Missing => "missing",
        }
    }
}

/// A name for a form or a field from a label: its words joined with their first letters upper case (the first one lower
/// case with `lower`), letters and digits only, starting with a letter; `fallback` when nothing is left.
fn identifier(label: &str, lower: bool, fallback: &str) -> String {
    let name: String = name_of_title(label)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let name = if name.chars().next().is_some_and(|first| first.is_ascii_alphabetic()) {
        name
    } else {
        fallback.to_string()
    };
    if !lower {
        return name;
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => name,
    }
}

/// `name`, or it with a number after it, none of `taken`; the one returned is added to it.
fn unique(name: String, taken: &mut HashSet<String>) -> String {
    let mut candidate = name.clone();
    let mut number = 2;
    while taken.contains(&candidate) {
        candidate = format!("{name}{number}");
        number += 1;
    }
    taken.insert(candidate.clone());
    candidate
}

/// What Create screen puts in a new screen for an outline: a box for each live section with a placeholder for each of
/// its live elements, a form for a form element and a list for a table one, each with a field for each of the element's
/// live fields. Each XML to put at the end of the screen's widgets, and the forms made, by their element's id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Placeholders {
    pub sections: Vec<String>,
    pub forms: Vec<(String, String)>,
}

/// The [`Placeholders`] of `outline`, the form names in `taken` (the archetype's) left to them.
pub(crate) fn placeholders(outline: &OutlineNode, taken: &HashSet<String>) -> Placeholders {
    let mut taken = taken.clone();
    let mut out = Placeholders::default();
    let alive = |node: &&OutlineNode| node.attr("removed") != Some("true");
    for section in outline
        .children
        .iter()
        .filter(|node| node.name == "section")
        .filter(alive)
    {
        let mut body = String::new();
        for element in section
            .children
            .iter()
            .filter(|node| node.name == "element")
            .filter(alive)
        {
            let label = plain(element.attr("label").unwrap_or_default());
            let shows = plain(&child_text(element, "shows"));
            let described = if shows.is_empty() {
                label.clone()
            } else {
                format!("{label}: {shows}")
            };
            let fields: Vec<&OutlineNode> = element
                .children
                .iter()
                .filter(|node| node.name == "field")
                .filter(alive)
                .collect();
            let kind = element.attr("kind").unwrap_or("label");
            let form = match kind {
                "form" => Some(("form-single", "Form")),
                "table" => Some(("form-list", "List")),
                _ => None,
            };
            match form {
                Some((tag, suffix)) if !fields.is_empty() => {
                    let name = unique(format!("{}{suffix}", identifier(&label, false, "Outline")), &mut taken);
                    let mut field_names = HashSet::new();
                    let mut xml = if tag == "form-list" {
                        format!("<form-list name=\"{name}\" list=\"[]\" skip-form=\"true\" paginate=\"false\">")
                    } else {
                        format!("<form-single name=\"{name}\">")
                    };
                    for field in fields {
                        let title = plain(field.attr("label").unwrap_or_default());
                        let field_name = unique(identifier(&title, true, "field"), &mut field_names);
                        let widget = if tag == "form-list" {
                            "<display/>"
                        } else {
                            "<text-line/>"
                        };
                        xml.push_str(&format!(
                            "<field name=\"{field_name}\"><default-field title=\"{}\">{widget}</default-field></field>",
                            attr(&title)
                        ));
                    }
                    xml.push_str(&format!("</{tag}>"));
                    body.push_str(&xml);
                    out.forms
                        .push((element.attr("id").unwrap_or_default().to_string(), name));
                }
                _ => body.push_str(&match kind {
                    "link" => format!("<link url=\".\" text=\"{}\" link-type=\"anchor\"/>", attr(&label)),
                    "button" => format!("<link url=\".\" text=\"{}\"/>", attr(&label)),
                    _ => format!("<label type=\"p\" text=\"{}\"/>", attr(&described)),
                }),
            }
        }
        if body.is_empty() {
            body.push_str("<label type=\"p\" text=\"\" style=\"m-muted\"/>");
        }
        let title = plain(section.attr("title").unwrap_or_default());
        out.sections.push(format!(
            "<container-box><box-header title=\"{}\"/><box-body>{body}</box-body></container-box>",
            attr(&title)
        ));
    }
    out
}

/// The names of the forms anywhere in a screen's outline.
fn form_names(node: &OutlineNode, found: &mut HashSet<String>) {
    if matches!(node.name.as_str(), "form-single" | "form-list") {
        if let Some(name) = node.attr("name") {
            found.insert(name.to_string());
        }
    }
    for item in &node.children {
        form_names(item, found);
    }
}

/// The element at `path` in a parsed text, by its child element indexes from the root.
fn doc_element(doc: &xml_edit::Doc<'_>, path: &[usize]) -> Option<usize> {
    let mut at = doc.root()?;
    for index in path {
        at = doc.elements(at).nth(*index)?;
    }
    Some(at)
}

/// The text of the screen Create screen makes, from `base` (an archetype's text or an empty screen) at `location`
/// (`component://my-site/screen/MySite/Pack.xml`), for the outline `outline`: the archetype's own tags left out, and
/// `outline`'s [`Placeholders`] at the end of its widgets. Also each element's id with the index id of the form made for
/// it; the tags and the links are [`with_prototype_text`]'s.
///
/// # Errors
///
/// Returns an error when `base` is no screen.
pub(crate) fn prototype_screen_text(
    base: &str,
    outline: &OutlineNode,
    location: &str,
) -> Result<(String, Vec<(String, String)>), LibError> {
    let screen = outline_of(base)?;
    if screen.name != "screen" {
        return Err(LibError::new("the archetype is no screen"));
    }
    let mut taken = HashSet::new();
    form_names(&screen, &mut taken);
    let made = placeholders(outline, &taken);
    // the archetype's own tags name the gallery's designs, not this outline's
    let mut current = without_tags(base)?;
    if !made.sections.is_empty() {
        if child(&screen, "widgets").is_none() {
            current = apply(
                &current,
                &[Op::Insert {
                    at: Locator::Path(Vec::new()),
                    position: Position::Last,
                    xml: "<widgets></widgets>".into(),
                }],
            )?;
        }
        let widgets = child(&outline_of(&current)?, "widgets")
            .map(|node| node.path.clone())
            .unwrap_or_default();
        let ops: Vec<Op> = made
            .sections
            .iter()
            .map(|xml| Op::Insert {
                at: Locator::Path(widgets.clone()),
                position: Position::Last,
                xml: xml.clone(),
            })
            .collect();
        current = apply(&current, &ops)?;
    }
    let tree = outline_of(&current)?;
    let forms = made
        .forms
        .iter()
        .map(|(element, form)| (element.clone(), format!("form:{location}#{form}")))
        .filter(|(_, form)| built::element_of(&tree, form, None).is_some())
        .collect();
    Ok((current, forms))
}

/// `text` with every HEMP tag taken out, each element's with its line: a gallery archetype copied into a new screen may
/// carry the tags of the gallery's own designs (the example's prototype screen does).
pub(crate) fn without_tags(text: &str) -> Result<String, LibError> {
    let doc = xml_edit::Doc::parse(text)?;
    let mut ops = Vec::new();
    let mut stack = vec![outline_of(text)?];
    while let Some(node) = stack.pop() {
        let tagged =
            doc_element(&doc, &node.path).is_some_and(|element| !xml_edit::comments::tags(&doc, element).is_empty());
        if tagged {
            ops.push(Op::RemoveTag {
                at: Locator::Path(node.path.clone()),
            });
        }
        stack.extend(node.children);
    }
    if ops.is_empty() {
        return Ok(text.to_string());
    }
    apply(text, &ops)
}

/// Each element of an outline with the index id of each form or transition its `implements` links name.
fn element_parts(outline: &OutlineNode) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut stack = vec![outline];
    while let Some(node) = stack.pop() {
        if node.name == "element" {
            if let Some(id) = node.attr("id") {
                for link in node.children.iter().filter(|link| link.name == "link") {
                    if let (Some("implements"), Some(part)) = (link.attr("type").map(str::trim), link.attr("artifact"))
                    {
                        found.push((id.to_string(), part.trim().to_string()));
                    }
                }
            }
        }
        stack.extend(node.children.iter());
    }
    found
}

/// The two changes of Create screen, in the order they are written (the screen first, so the outline's save finds its
/// tag): `screen`, the new screen's text (`base` none) at the screen `artifact`, with the tag naming the outline
/// (`reference`, with its component) and each form made for an element of `elements` tagged with that element; and
/// `outline`, a Screen Outline of `component`, with its `prototype` link to the screen and each element's `implements`
/// link to its form. Each link and its tag are [`built::plan`]'s, over the texts as this operation changes them. An old
/// link to a screen that is not there, `old`, is taken out first, with the elements' `implements` links into that
/// screen's forms and transitions, which went with it (a screen made again at the same path has new forms, linked
/// again); a link that is there already is kept.
///
/// # Errors
///
/// Returns an error when the outline still has a screen link, an element is not there, or a form is not in the screen.
pub(crate) fn with_prototype_text(
    outline: &Text,
    screen: &Text,
    component: &str,
    reference: &Reference,
    artifact: &str,
    old: Option<&ScreenLink>,
    elements: &[(String, String)],
) -> Result<Vec<FileChange>, LibError> {
    let mut hemp = outline.clone();
    if let Some(old) = old {
        hemp.text = remove_link_text(
            &hemp.text,
            component,
            None,
            old.kind,
            &LinkTarget::Artifact(old.artifact.clone()),
        )?;
        let location = old.artifact.split_once(':').map_or("", |(_, location)| location);
        let parts = [format!("form:{location}#"), format!("transition:{location}#")];
        let gone: Vec<(String, String)> = element_parts(&outline_of(&hemp.text)?)
            .into_iter()
            .filter(|(_, part)| parts.iter().any(|prefix| part.starts_with(prefix.as_str())))
            .collect();
        for (element, part) in gone {
            hemp.text = remove_link_text(
                &hemp.text,
                component,
                Some(&element),
                "implements",
                &LinkTarget::Artifact(part),
            )?;
        }
    }
    if let Some(link) = screen_link(&outline_of(&hemp.text)?) {
        return Err(LibError::new(format!(
            "the outline names its screen already: {}",
            link.artifact
        )));
    }
    let mut target = screen.clone();
    let planned = |hemp: &mut Text, target: &mut Text, id: Option<&str>, link_type: &str, built: Built| {
        let reference = Reference {
            id: id.map(str::to_string),
            ..reference.clone()
        };
        for change in built::plan(hemp, component, id, link_type, &built, target, None, &reference)? {
            let Some(new) = change.text else { continue };
            if change.relative == hemp.relative && change.root_id == hemp.root_id {
                hemp.text = new;
            } else {
                target.text = new;
            }
        }
        Ok::<(), LibError>(())
    };
    planned(
        &mut hemp,
        &mut target,
        None,
        "prototype",
        Built::Artifact(artifact.to_string()),
    )?;
    for (element, form) in elements {
        planned(
            &mut hemp,
            &mut target,
            Some(element),
            "implements",
            Built::Artifact(form.clone()),
        )?;
    }
    let written = |text: &Text| match &text.base {
        Some(base) => FileChange::update(&text.root_id, &text.relative, base, text.text.clone()),
        None => FileChange::create(&text.root_id, &text.relative, text.text.clone()),
    };
    let mut out = vec![written(&target)];
    if hemp.text != outline.text {
        out.push(written(&hemp));
    }
    Ok(out)
}

/// `text`, an outline, with its prototype finished: the `prototype` link made the `implements` link (§3.3).
///
/// # Errors
///
/// Returns an error when the outline has no prototype link.
pub(crate) fn finish_text(text: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let link = outline
        .children
        .iter()
        .find(|link| {
            link.name == "link"
                && link.attr("type").map(str::trim) == Some("prototype")
                && link
                    .attr("artifact")
                    .is_some_and(|artifact| screen_place(artifact).is_some())
        })
        .ok_or_else(|| LibError::new("the outline has no prototype screen to finish: Create screen first"))?;
    apply(
        text,
        &[Op::SetAttribute {
            at: Locator::Path(link.path.clone()),
            name: "type".into(),
            value: "implements".into(),
        }],
    )
}

/// The forms (anywhere) and transitions (of its own) of a screen's text at `location`, each its index id and a label
/// (`Form PackForm`, `Transition pack`), in file order.
pub(crate) fn screen_parts(text: &str, location: &str) -> Result<Vec<(String, String)>, LibError> {
    let screen = outline_of(text)?;
    let mut found = Vec::new();
    for item in &screen.children {
        if item.name == "transition" {
            if let Some(name) = item.attr("name") {
                let method = item.attr("method").unwrap_or("any").to_ascii_lowercase();
                found.push((
                    format!("transition:{location}#{name}:{method}"),
                    format!("Transition {name}"),
                ));
            }
        }
    }
    let mut stack = vec![&screen];
    let mut forms = Vec::new();
    while let Some(node) = stack.pop() {
        if matches!(node.name.as_str(), "form-single" | "form-list") {
            if let Some(name) = node.attr("name") {
                forms.push((node.path.clone(), name.to_string()));
            }
        }
        stack.extend(node.children.iter().rev());
    }
    forms.sort();
    found.extend(
        forms
            .into_iter()
            .map(|(_, name)| (format!("form:{location}#{name}"), format!("Form {name}"))),
    );
    Ok(found)
}

/// The screen files under `dir` (a component's directory) in its `screen/`, their paths in it, sorted.
fn screen_files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![(dir.join("screen"), "screen".to_string())];
    while let Some((at, relative)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = format!("{relative}/{name}");
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push((entry.path(), path));
            } else if name.ends_with(".xml") {
                found.push(path);
                if found.len() >= SCREEN_FILES_LIMIT {
                    found.sort();
                    return found;
                }
            }
        }
    }
    found.sort();
    found
}

/// The set a screen is made in: `targetComponent` (`component` or `component@rootId`), the outline's own set when it
/// names none or names its component.
fn target_set(context: &Context, parameters: &Parameters, of: &Set) -> Result<Set, LibError> {
    let asked = text(parameters, "targetComponent");
    let (component, root_id) = match asked.trim().split_once('@') {
        Some((component, root_id)) => (component.to_string(), root_id.to_string()),
        None => (asked.trim().to_string(), String::new()),
    };
    if component.is_empty() || (component == of.component && (root_id.is_empty() || root_id == of.root_id)) {
        return Ok(of.clone());
    }
    find_set(context, &component, &root_id)
}

/// The screen a new screen goes under, [`parent_of`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Parent {
    /// The component it is in, when that is not the one the new screen is made in.
    other: Option<String>,
    /// Its file in its component (`screen/MySite.xml`).
    path: String,
    /// The directory of the new screen in the component it is made in (`screen/MySite`).
    directory: String,
}

/// The parent that `asked` names for a screen made in the component `target`: the path of a screen file in it
/// (`screen/MySite.xml`), or the location of one of another component (`component://mr-boss/screen/Sales.xml`).
fn parent_of(asked: &str, target: &str) -> Result<Parent, LibError> {
    let asked = asked.trim();
    let (component, path) = match asked.strip_prefix("component://") {
        Some(rest) => rest.split_once('/').unwrap_or((rest, "")),
        None => (target, asked.trim_start_matches('/')),
    };
    let directory = path
        .strip_suffix(".xml")
        .filter(|directory| directory.starts_with("screen/"))
        .filter(|directory| {
            !directory
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        })
        .ok_or_else(|| LibError::new("pick the screen it is a subscreen of: a screen file of a component"))?;
    Ok(Parent {
        other: (component != target).then(|| component.to_string()),
        path: path.to_string(),
        directory: directory.to_string(),
    })
}

/// The parents offered for `term`, as [`parent_of`] takes them: those of `own`, the screen files of the component the
/// new screen is made in, whose path has it, and after them those of the `others` (each component with its screen files)
/// whose location has it. [`PARENTS_LIMIT`] at most in all.
fn parent_options(
    own: Vec<String>,
    others: impl Iterator<Item = (String, Vec<String>)>,
    term: &str,
) -> Vec<(String, String)> {
    let term = term.trim().to_lowercase();
    let has = |path: &str| term.is_empty() || path.to_lowercase().contains(&term);
    let own = own
        .into_iter()
        .filter(|path| has(path))
        .map(|path| (path.clone(), path));
    let others = others
        .flat_map(|(component, paths)| paths.into_iter().map(move |path| format!("{component}/{path}")))
        .filter(|path| has(path))
        .map(|path| (format!("component://{path}"), path));
    own.chain(others).take(PARENTS_LIMIT).collect()
}

/// `get#HempScreenParents`: the screens a new screen may be made a subscreen of: [`parent_options`] of the component
/// `targetComponent` (the outline's set's when none) and the loaded ones, the last loaded first, since the applications
/// come after what they build on.
fn get_screen_parents(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let of = set_of(&context, parameters)?;
    let target = target_set(&context, parameters, &of)?;
    let components = context.factory.components();
    let others = components
        .iter()
        .rev()
        .filter(|component| component.name != target.component)
        .map(|component| (component.name.clone(), screen_files(&component.location)));
    let options: Vec<Json> = parent_options(screen_files(&target.component_dir()), others, &text(parameters, "term"))
        .into_iter()
        .map(|(value, label)| json!({"value": value, "label": label}))
        .collect();
    let mut out = Parameters::new();
    out.insert("options".into(), json_value(&options));
    out.insert("component".into(), Value::string(&target.component));
    Ok(out)
}

// hemp: dev-aide:outline/Outlines dev-aide:process/BuiltForLink
/// `create#HempOutlineScreen`: Create screen (§7.2, H20): the outline's screen made as a subscreen of `parentPath` (a
/// screen file of the component, `screen/MySite.xml`; the new one is `screen/MySite/<name>.xml`) in `targetComponent`
/// (the outline's own component by default); a parent in another component is its location
/// (`component://mr-boss/screen/Sales.xml`), and the new screen, at the same path in this one, is mounted by its
/// `screen-extend` of the parent, as `create#Subscreen` does. Refused where the parent has a subscreen of that name
/// from another place ([`crate::screens::check_name_free`]). It is made from the gallery's `archetype` (an empty screen
/// for none) titled `menuTitle` (the outline's title by default), with a box for each section and a form for each form
/// or table element; in one change set with the outline's `prototype` link to it, the screen's tag naming the outline,
/// and each form's `implements` link and tag. Refused while the outline's screen is there; a link to one that is gone
/// is replaced. Answers the screen's root, path, index id and the screen builder's url.
fn create_outline_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let name = name_of(&path).to_string();
    let old = screen_link(&outline);
    if let Some(old) = &old {
        if screen_file(&context, &set, &old.artifact).is_some_and(|place| place.2) {
            return Err(LibError::new(format!(
                "{name} has its screen already: {}",
                old.artifact
            )));
        }
    }
    let target = target_set(&context, parameters, &set)?;
    let parent = parent_of(&text(parameters, "parentPath"), &target.component)?;
    let screen_name = nonempty(parameters, "name").unwrap_or_else(|| identifier(&name, false, "Outline"));
    if !crate::screens::valid_screen_name(&screen_name) {
        return Err(LibError::new("a screen name is letters, digits and _"));
    }
    let in_component = format!("{}/{screen_name}.xml", parent.directory);
    let here = |path: &str| {
        component_file(&context, &target, &target.component, path)
            .ok_or_else(|| LibError::new(format!("{} is not there", target.component)))
    };
    let (root_id, relative) = here(&in_component)?;
    let parent_there = match &parent.other {
        Some(other) => context
            .factory
            .components()
            .iter()
            .any(|component| component.name == *other && component.location.join(&parent.path).is_file()),
        None => {
            let (parent_root, parent_relative) = here(&parent.path)?;
            context
                .root(&parent_root)
                .and_then(|root| context.resolve(root, &parent_relative))
                .is_ok_and(|resolved| resolved.path.is_file())
        }
    };
    if !parent_there {
        return Err(LibError::new(format!(
            "{} is no screen of {}",
            parent.path,
            parent.other.as_deref().unwrap_or(&target.component)
        )));
    }
    let location = format!("component://{}/{in_component}", target.component);
    let parent_location = format!(
        "component://{}/{}",
        parent.other.as_deref().unwrap_or(&target.component),
        parent.path
    );
    match &parent.other {
        Some(_) => crate::screens::check_name_free(&context, &parent_location, &screen_name, &location)?,
        None => crate::screens::check_own_name_free(
            &context,
            &target.component_dir().join(&parent.path),
            &parent_location,
            &screen_name,
            &location,
        )?,
    }
    let artifact = format!("screen:{location}");
    let title = nonempty(parameters, "menuTitle")
        .or_else(|| outline.attr("title").map(str::to_string))
        .unwrap_or_else(|| screen_name.clone());
    let base = crate::screens::archetype_text(&context, &text(parameters, "archetype"), &title)?;
    let reference = Reference {
        component: Some(set.component.clone()),
        path: file_ref(&path).to_string(),
        id: None,
    };
    let (screen_text, forms) = prototype_screen_text(&base, &outline, &location)?;
    let screen = Text {
        root_id: root_id.clone(),
        relative: relative.clone(),
        base: None,
        text: screen_text,
    };
    let outline_file = Text::read(&set.root_id, &set.relative(&path), &loaded);
    let mut writes = with_prototype_text(
        &outline_file,
        &screen,
        &set.component,
        &reference,
        &artifact,
        old.as_ref(),
        &forms,
    )?;
    if parent.other.is_some() {
        // this component's screen-extend of the parent mounts the new screen under it
        let (extend_root, extend_path) = here(&moqui_core::screen::screen_extend_path(
            &target.component_dir(),
            &parent_location,
        ))?;
        let extend = read_relative(&context, &extend_root, &extend_path)?;
        let mounted = crate::screens::mounted_text(
            extend.as_ref().map(|loaded| loaded.text.as_str()),
            &screen_name,
            &location,
            &title,
        )?;
        writes.push(match &extend {
            Some(loaded) => FileChange::update(&extend_root, &extend_path, &loaded.hash, mounted),
            None => FileChange::create(&extend_root, &extend_path, mounted),
        });
    }
    let mut out = changes::commit(&context, writes)?;
    out.insert("rootId".into(), Value::string(&root_id));
    out.insert("path".into(), Value::string(&relative));
    out.insert("artifact".into(), Value::string(&artifact));
    out.insert("builderUrl".into(), Value::string(builder_url(&root_id, &relative)));
    Ok(out)
}

/// `finish#HempOutlineScreen`: Finish (§3.3): the outline's prototype made its `implements`, once its screen is there;
/// the screen's tag already names the outline.
fn finish_outline_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let link = screen_link(&outline)
        .filter(|link| link.kind == "prototype")
        .ok_or_else(|| LibError::new("the outline has no prototype screen to finish: Create screen first"))?;
    if !screen_file(&context, &set, &link.artifact).is_some_and(|place| place.2) {
        return Err(LibError::new(format!(
            "its screen {} is not there: Create screen makes it again",
            link.artifact
        )));
    }
    let new = finish_text(&loaded.text)?;
    save(&context, &set, &path, &loaded, new)
}

/// The outline's screen and its text, for an element's link to a form or transition of it, and the screen's location.
fn screen_of(
    context: &Context,
    set: &Set,
    outline: &OutlineNode,
) -> Result<(String, String, Loaded, String), LibError> {
    let link =
        screen_link(outline).ok_or_else(|| LibError::new("the outline has no screen yet: Create screen first"))?;
    let (root_id, relative, exists) = screen_file(context, set, &link.artifact)
        .ok_or_else(|| LibError::new(format!("{} is in no component here", link.artifact)))?;
    let screen = (if exists {
        read_relative(context, &root_id, &relative)?
    } else {
        None
    })
    .ok_or_else(|| LibError::new(format!("its screen {} is not there", link.artifact)))?;
    let location = link
        .artifact
        .split_once(':')
        .map_or(String::new(), |(_, location)| location.to_string());
    Ok((root_id, relative, screen, location))
}

/// Link element and its undoing: the element `itemId`'s `implements` link to the form or transition `artifact` of the
/// outline's screen, with the reference of the element in that part's tag, added (`add`) or taken out, in one change
/// set.
fn element_part(ec: &ExecutionContext, parameters: &Parameters, add: bool) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let id = text(parameters, "itemId");
    live(&outline, &id, "element")?;
    let part = text(parameters, "artifact").trim().to_string();
    let (root_id, relative, screen, location) = screen_of(&context, &set, &outline)?;
    crate::hemp::check_read(&text(parameters, "screenHash"), &screen, &relative)?;
    if add
        && !screen_parts(&screen.text, &location)?
            .iter()
            .any(|(value, _)| *value == part)
    {
        return Err(LibError::new(format!(
            "{part} is no form or transition of the outline's screen"
        )));
    }
    let hemp = Text::read(&set.root_id, &set.relative(&path), &loaded);
    let target = Text::read(&root_id, &relative, &screen);
    let reference = Reference {
        component: Some(set.component.clone()),
        path: file_ref(&path).to_string(),
        id: Some(id.clone()),
    };
    let built = Built::Artifact(part);
    let mut writes = if add {
        built::plan(
            &hemp,
            &set.component,
            Some(&id),
            "implements",
            &built,
            &target,
            None,
            &reference,
        )?
    } else {
        built::plan_removal(
            Some(&hemp),
            &set.component,
            Some(&id),
            "implements",
            &built,
            Some(&target),
            None,
            &reference,
        )?
    };
    // the screen first, so the outline's save finds its tag
    writes.sort_by_key(|change| change.relative == hemp.relative);
    built::commit_or_none(&context, writes)
}

// hemp: dev-aide:outline/Outlines
/// `link#HempOutlineElement`: Link element (§3.3, §3.4): the form or transition of the outline's screen made for an
/// element (`artifact`, its index id), as the element's optional `implements` link and the element's reference in its
/// tag, in one change set.
fn link_outline_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    element_part(ec, parameters, true)
}

/// `unlink#HempOutlineElement`: an element's `implements` link to a form or transition taken out, and its reference out
/// of that part's tag (the tag out when it names nothing else), in one change set.
fn unlink_outline_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    element_part(ec, parameters, false)
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
