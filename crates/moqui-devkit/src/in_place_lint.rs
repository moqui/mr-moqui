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
//! A `parameter` with `value=""` is read as one with no value, which has the value of the context by its name, so an answer or
//! a link that was to take the parameter away keeps it ([`empty_parameters`]).
//!
//! The `key-fields` of a form-list are what the browser knows a row's record by after a save, so each is a field of the list that the
//! row posts and the user does not fill ([`key_fields`]).
//!
//! A bulk action (a form of a list's `row-selection`) whose field has the name of a `parameter` of its screen, where the
//! transition answers with the screen (`url="."` or none), has the list shown for the value typed: the answer's address takes
//! the screen's parameters from the request ([`across`]; mr-boss's Cases posted `assigneePartyId`, and then showed that
//! assignee's cases alone). A field the user does not fill (`hidden`, `display`) hands the page's own value on and is not read,
//! nor is one whose name the transition sets itself. The transition may be in another file (`transition-include`), the form
//! may have fields of another (`extends`), and the list may be in a section that another screen includes: its parameters and
//! transitions are then that screen's.
//!
//! Not read: a parameter of a screen above, a `screen-extend`, a `row-selection` that a list has from the list it extends,
//! fields of `auto-fields-service`, and names a transition takes from an `out-map` or from a script in a file of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use moqui_lib::node::MNode;
use regex::Regex;

/// How many files a name is followed through (`transition-include`, `extends`, `section-include`).
const MAX_DEPTH: usize = 6;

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

/// A name that a script assigns.
static ASSIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Za-z_]\w*)\s*=(?:[^=>]|$)").expect("the assigned name pattern"));

/// A script's write to the context: `put` with a name in quotes (its group), `put` with a name it works out, `putAll`,
/// `Object.assign(context, ...)`, `context[name] =`.
static CONTEXT_WRITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\bcontext\s*\.\s*put\s*\(\s*['"](\w+)['"]|\bcontext\s*\.\s*put(?:All)?\s*\(|\bcontext\s*\[[^\]]*\]\s*=[^=]|\bObject\.assign\(\s*(?:ec\.)?context\b"#,
    )
    .expect("the context write pattern")
});

/// A name in quotes, or a key of an object.
static NAMED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"['"]([A-Za-z_]\w*)['"]|\b([A-Za-z_]\w*)\s*:"#).expect("the named pattern"));

/// An expression that is a name, or that name with another value for when it has none.
static SAME_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^\s*(?:ec\.)?(?:context\.)?([A-Za-z_]\w*)\s*(?:(?:\|\||\?\?).*)?$").expect("the same name pattern")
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

/// The elements whose `parameter` is read from the context by its name when it has neither a `from` nor a `value`.
const WITH_PARAMETERS: &[&str] = &[
    "default-response",
    "conditional-response",
    "error-response",
    "link",
    "image",
    "dynamic-container",
    "dynamic-dialog",
];

/// The parameters of an answer or a link that are written with `value=""` and no `from`, as line and detail.
pub(crate) fn empty_parameters(root: &MNode) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for child in root.children() {
        let is_empty = child.has_name("parameter")
            && WITH_PARAMETERS.contains(&root.name().as_str())
            && child.attribute("value").is_some_and(|value| value.is_empty())
            && child.attribute("from").is_none_or(|from| from.is_empty());
        if is_empty {
            let name = child.attribute("name").unwrap_or_default();
            found.push((
                child.line(),
                format!(
                    "<{}> parameter {name}: value=\"\" is no value, so it is {name} from the context; from=\"null\" takes it away",
                    root.name()
                ),
            ));
        }
        found.extend(empty_parameters(&child));
    }
    found
}

/// A field of a form: its line, and whether the user fills it.
#[derive(Clone, Debug)]
struct Field {
    line: u32,
    filled: bool,
}

#[derive(Clone, Debug, Default)]
struct Form {
    name: String,
    line: u32,
    transition: Option<String>,
    extends: Option<String>,
    fields: BTreeMap<String, Field>,
    /// It may have fields that are not read here: `auto-fields-...`, or a form it extends that was not found.
    open: bool,
}

/// A `section-include`: the section's name, the file it is in, and the sections the include is in.
#[derive(Clone, Debug)]
struct SectionInclude {
    section: String,
    location: String,
    within: Vec<String>,
}

/// What one screen file has for the check.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bulk {
    parameters: BTreeSet<String>,
    /// The file's transitions that answer with the screen itself, each with the names it sets.
    here: BTreeMap<String, BTreeSet<String>>,
    /// The transitions included from another file, with its location.
    transition_includes: BTreeMap<String, String>,
    section_includes: Vec<SectionInclude>,
    /// The forms of the file by name, for the forms that extend them.
    forms: BTreeMap<String, Form>,
    /// The forms of the bulk actions, each with the sections it is in.
    actions: Vec<(Form, Vec<String>)>,
    /// The form-lists of the file with `key-fields`, each with these.
    keyed: Vec<(Form, Vec<String>)>,
}

/// What [`across`] reads of one screen file.
pub(crate) fn scan(root: &MNode) -> Bulk {
    let mut bulk = Bulk {
        parameters: root
            .children_named("parameter")
            .iter()
            .filter_map(|parameter| parameter.attribute("name"))
            .collect(),
        transition_includes: root
            .children_named("transition-include")
            .iter()
            .filter_map(|include| Some((include.attribute("name")?, include.attribute("location")?)))
            .collect(),
        ..Bulk::default()
    };
    for transition in root.children_named("transition") {
        if let (Some(name), true) = (transition.attribute("name"), answers_here(&transition)) {
            let mut names = BTreeSet::new();
            set_names(&transition, &mut names);
            bulk.here.insert(name, names);
        }
    }
    collect(root, &mut Vec::new(), &mut bulk);
    bulk
}

/// The files of the check, found by location.
struct Files<'a> {
    files: &'a [(&'a Path, &'a Bulk)],
    index: BTreeMap<&'a Path, usize>,
    components: BTreeMap<String, std::path::PathBuf>,
}

impl<'a> Files<'a> {
    fn of(files: &'a [(&'a Path, &'a Bulk)]) -> Self {
        Self {
            files,
            index: files.iter().enumerate().map(|(at, (path, _))| (*path, at)).collect(),
            components: crate::shortcut_lint::component_dirs(files.iter().map(|(path, _)| *path)),
        }
    }

    fn at(&self, location: &str) -> Option<usize> {
        let (component, inner) = location.strip_prefix("component://")?.split_once('/')?;
        self.index
            .get(self.components.get(component)?.join(inner).as_path())
            .copied()
    }

    /// The names that the transition of the screen at `at` sets, when it answers with the screen.
    fn answers(&self, at: usize, transition: &str, depth: usize) -> Option<&'a BTreeSet<String>> {
        let bulk = self.files[at].1;
        if let Some(names) = bulk.here.get(transition) {
            return Some(names);
        }
        let included = self.at(bulk.transition_includes.get(transition)?)?;
        (depth < MAX_DEPTH).then(|| self.answers(included, transition, depth + 1))?
    }

    /// The form of the file at `at` with the fields and the transition of the one it extends; those fields have its own line.
    fn whole(&self, at: usize, form: &Form, depth: usize) -> Form {
        let mut form = form.clone();
        let Some(extends) = form.extends.take() else {
            return form;
        };
        if depth >= MAX_DEPTH {
            form.open = true;
            return form;
        }
        let (at, name) = match extends.split_once('#') {
            Some((location, name)) => (self.at(location), name),
            None => (Some(at), extends.as_str()),
        };
        let Some((at, base)) = at.and_then(|at| Some((at, self.files[at].1.forms.get(name)?))) else {
            form.open = true;
            return form;
        };
        let base = self.whole(at, base, depth + 1);
        form.open |= base.open;
        form.transition = form.transition.or(base.transition);
        for (name, field) in base.fields {
            form.fields.entry(name).or_insert(Field {
                line: form.line,
                filled: field.filled,
            });
        }
        form
    }

    /// The bulk forms that the screen at `at` shows, with the file each is in: its own, and those of the sections it includes.
    fn actions(&self, at: usize) -> Vec<(usize, &'a Form)> {
        let mut found: Vec<(usize, &Form)> = self.files[at].1.actions.iter().map(|(form, _)| (at, form)).collect();
        let mut seen: BTreeSet<(usize, &str)> = BTreeSet::new();
        let mut open: Vec<&SectionInclude> = self.files[at].1.section_includes.iter().collect();
        while let Some(include) = open.pop() {
            let section = include.section.as_str();
            let Some(from) = self.at(&include.location) else {
                continue;
            };
            if from == at || !seen.insert((from, section)) {
                continue;
            }
            let bulk = self.files[from].1;
            let inside = |within: &[String]| within.iter().any(|name| name == section);
            found.extend(
                bulk.actions
                    .iter()
                    .filter(|(_, within)| inside(within))
                    .map(|(form, _)| (from, form)),
            );
            open.extend(bulk.section_includes.iter().filter(|include| inside(&include.within)));
        }
        found
    }
}

/// The fields of bulk actions with the name of a parameter of their screen: (file index, line, detail). A form in a section that
/// several screens include is said once.
pub(crate) fn across(files: &[(&Path, &Bulk)]) -> Vec<(usize, u32, String)> {
    let files = Files::of(files);
    let mut found: BTreeMap<(usize, u32, String), String> = BTreeMap::new();
    for (at, (path, screen)) in files.files.iter().enumerate() {
        if screen.parameters.is_empty() {
            continue;
        }
        for (from, form) in files.actions(at) {
            let form = files.whole(from, form, 0);
            let Some(transition) = form.transition.as_deref() else {
                continue;
            };
            let Some(set) = files.answers(at, transition, 0) else {
                continue;
            };
            for (name, field) in &form.fields {
                if !field.filled || !screen.parameters.contains(name) || set.contains(name) {
                    continue;
                }
                let includer = (from != at).then(|| path.file_name().unwrap_or_default().to_string_lossy());
                found
                    .entry((from, field.line, name.clone()))
                    .or_insert_with(|| detail(&form.name, name, transition, includer.as_deref()));
            }
        }
    }
    found
        .into_iter()
        .map(|((at, line, _), detail)| (at, line, detail))
        .collect()
}

/// The names in a form-list's `key-fields` that do not tell which record a row is: one that is no field of the list or of one it
/// extends, and one the user fills. As (file index, line, detail).
pub(crate) fn key_fields(files: &[(&Path, &Bulk)]) -> Vec<(usize, u32, String)> {
    let files = Files::of(files);
    let mut found = Vec::new();
    for (at, (_, screen)) in files.files.iter().enumerate() {
        for (list, names) in &screen.keyed {
            let whole = files.whole(at, list, 0);
            for name in names {
                let why = match whole.fields.get(name) {
                    Some(field) if field.filled => "the user may change it; a key field is hidden or a display",
                    None if !whole.open => "it is no field of the list, so no row has it",
                    _ => continue,
                };
                found.push((
                    at,
                    list.line,
                    format!("form-list {} key-fields {name}: {why}", list.name),
                ));
            }
        }
    }
    found
}

fn detail(form: &str, field: &str, transition: &str, includer: Option<&str>) -> String {
    let screen = includer.map_or_else(
        || "the screen".to_string(),
        |name| format!("{name}, which includes the section"),
    );
    format!(
        "bulk action {form}: its field {field} is a parameter of {screen}, which transition {transition} answers with \
         (url=\".\"), so the list is then shown for the value typed; give the field a name of its own, such as to{}{}, and \
         read that in the transition",
        field.get(..1).unwrap_or_default().to_uppercase(),
        field.get(1..).unwrap_or_default()
    )
}

/// Whether a transition answers a request without errors with its own screen: `url="."`, a query alone, or no url.
fn answers_here(transition: &MNode) -> bool {
    transition.child_iter().any(|response| {
        (response.has_name("default-response") || response.has_name("conditional-response"))
            && !response.attribute_is("url-type", "plain")
            && response
                .attribute("type")
                .is_none_or(|kind| kind.is_empty() || kind == "url")
            && matches!(
                response
                    .attribute("url")
                    .unwrap_or_default()
                    .split('?')
                    .next()
                    .unwrap_or_default(),
                "" | "." | "./"
            )
    })
}

/// The names under a transition that it sets: a `set`, a script, and a response's parameter with a value of its own.
fn set_names(node: &MNode, names: &mut BTreeSet<String>) {
    for child in node.child_iter() {
        let set = if child.has_name("set") {
            child.attribute("field")
        } else if child.has_name("parameter")
            && (child.attribute("from").is_some() || child.attribute("value").is_some())
        {
            child.attribute("name")
        } else {
            None
        };
        if let Some(name) = set.filter(|name| !hands_on(&child, name)) {
            names.insert(name);
        }
        if child.has_name("script") {
            script_names(&child.text().unwrap_or_default(), names);
        }
        set_names(&child, names);
    }
}

/// Whether a `set` or `parameter` gives `name` the value it was sent with (`from="name"`, `from="name || null"`).
fn hands_on(node: &MNode, name: &str) -> bool {
    node.attribute("from").is_some_and(|from| {
        SAME_NAME
            .captures(&from)
            .is_some_and(|found| found.get(1).is_some_and(|same| same.as_str() == name))
    }) || node.attribute("value").is_some_and(|value| {
        value
            .strip_prefix("${")
            .and_then(|rest| rest.strip_suffix('}'))
            .is_some_and(|inner| inner.trim() == name)
    })
}

/// The names a script sets in the context. One it declares for itself (`const`, `let`, `var`) or sets on another object is not.
fn script_names(text: &str, names: &mut BTreeSet<String>) {
    for name in ASSIGNED.captures_iter(text).filter_map(|found| found.get(1)) {
        let before = text[..name.start()].trim_end();
        let word = |word: &str| {
            before
                .strip_suffix(word)
                .is_some_and(|rest| !rest.ends_with(|last: char| last.is_alphanumeric() || last == '_' || last == '.'))
        };
        let of_the_context = match before.strip_suffix('.') {
            Some(object) => object.trim_end().ends_with("context"),
            None => !["const", "let", "var"].into_iter().any(word),
        };
        if of_the_context {
            names.insert(name.as_str().to_string());
        }
    }
    let mut worked_out = false;
    for write in CONTEXT_WRITE.captures_iter(text) {
        match write.get(1) {
            Some(name) => {
                names.insert(name.as_str().to_string());
            }
            None => worked_out = true,
        }
    }
    if worked_out {
        names.extend(
            NAMED
                .captures_iter(text)
                .filter_map(|found| Some(found.get(1).or_else(|| found.get(2))?.as_str().to_string())),
        );
    }
}

/// The forms, the bulk actions and the section includes below `node`, which is in the sections `within`.
fn collect(node: &MNode, within: &mut Vec<String>, bulk: &mut Bulk) {
    for child in node.child_iter() {
        let section = (child.has_name("section") || child.has_name("section-iterate"))
            .then(|| child.attribute("name"))
            .flatten();
        if child.has_name("form-single") {
            let form = form_of(&child);
            bulk.forms.insert(form.name.clone(), form);
        } else if child.has_name("form-list") {
            let form = form_of(&child);
            let keys: Vec<String> = child
                .attribute("key-fields")
                .unwrap_or_default()
                .split(',')
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect();
            if !keys.is_empty() {
                bulk.keyed.push((form.clone(), keys));
            }
            bulk.forms.entry(form.name.clone()).or_insert(form);
        } else if child.has_name("section-include") {
            let location = child.attribute("location").unwrap_or_default();
            let (location, section) = match location.split_once('#') {
                Some((location, section)) => (location.to_string(), section.to_string()),
                None => (location, child.attribute("name").unwrap_or_default()),
            };
            bulk.section_includes.push(SectionInclude {
                section,
                location,
                within: within.clone(),
            });
        } else if child.has_name("row-selection") {
            for action in child.children_named("action") {
                for form in action.children_named("form-single") {
                    bulk.actions.push((form_of(&form), within.clone()));
                }
            }
        }
        let inside = section.is_some();
        within.extend(section);
        collect(&child, within, bulk);
        if inside {
            within.pop();
        }
    }
}

fn form_of(form: &MNode) -> Form {
    Form {
        name: form.attribute("name").unwrap_or_default(),
        line: form.line(),
        transition: form.attribute("transition").filter(|name| !name.is_empty()),
        extends: form.attribute("extends").filter(|name| !name.is_empty()),
        open: form.child_iter().any(|child| child.name().starts_with("auto-fields")),
        fields: form
            .children_named("field")
            .iter()
            .filter_map(|field| {
                // the row's own parts: not those of a list's head, or of its first and last rows
                let filled = field
                    .child_iter()
                    .filter(|part| part.has_name("default-field") || part.has_name("conditional-field"))
                    .any(|part| {
                        part.child_iter()
                            .any(|widget| !NOT_FILLED.contains(&widget.name().as_str()))
                    });
                Some((
                    field.attribute("name")?,
                    Field {
                        line: field.line(),
                        filled,
                    },
                ))
            })
            .collect(),
    }
}

#[cfg(test)]
#[path = "in_place_lint_tests.rs"]
mod tests;
