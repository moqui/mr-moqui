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

//! The form defaults of Big-Reviews1 4.3 across the screen files ([`moqui_lib::form_defaults`], "How a default is
//! changed safely", plans/Big-Reviews1.md): `moqui lint --report-defaults` lists each site where the old answer and the
//! new differ, for the sweep that writes the old value where it must stay, and the screen lint counts the written values
//! equal to the default under both answers ([`written_defaults`]) and the form-list attributes that contradict each other
//! ([`contradictions`]). A file walk: nothing is rendered.
//!
//! A form-list that `extends` another takes that one's attributes and find fields first, as `moqui_core::screen::form`
//! assembles it, so an inherited `transition` or header field counts.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use moqui_lib::form_defaults as fd;
use moqui_lib::node::MNode;

use moqui_core::context::Error;

/// `extends` followed at most this deep, as the form assembly's limit.
const MAX_EXTENDS_DEPTH: usize = 8;

/// A site whose answer differs between the old defaults and the new.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultSite {
    pub path: PathBuf,
    pub line: u32,
    /// `element@attribute`, where the sweep would write the old value.
    pub attribute: &'static str,
    pub old: String,
    pub new: String,
}

/// What `moqui lint --report-defaults` finds.
#[derive(Clone, Debug, Default)]
pub struct DefaultsReport {
    /// The sites whose answer differs, by path and line.
    pub sites: Vec<DefaultSite>,
    /// The written values equal to the default under both answers, as (path, line, `element@attribute="value"`).
    pub written: Vec<(PathBuf, u32, String)>,
    /// Form-list fields whose number display is only in a `conditional-field`, which the new column rule leaves left.
    pub conditional_numbers: Vec<(PathBuf, u32)>,
    /// Files that do not parse, with the error; the walk goes on without them.
    pub unparsed: Vec<(PathBuf, String)>,
}

impl DefaultsReport {
    /// The report as text, paths relative to `base` where they are under it.
    #[must_use]
    pub fn render(&self, base: &Path) -> String {
        let shown = |path: &Path| path.strip_prefix(base).unwrap_or(path).display().to_string();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# The sites where the form defaults of Big-Reviews1 4.3 answer otherwise with the new defaults than with the old \
             (moqui_lib::form_defaults, in force: the {}), from moqui lint --report-defaults.",
            if fd::FORM_DEFAULTS_V2 { "new" } else { "old" }
        );
        let _ = writeln!(out, "# path:line<TAB>element@attribute<TAB>old<TAB>new");
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for site in &self.sites {
            *counts.entry(site.attribute).or_default() += 1;
        }
        for (attribute, count) in &counts {
            let _ = writeln!(out, "# {attribute}: {count}");
        }
        for site in &self.sites {
            let _ = writeln!(
                out,
                "{}:{}\t{}\t{}\t{}",
                shown(&site.path),
                site.line,
                site.attribute,
                site.old,
                site.new
            );
        }
        let _ = writeln!(
            out,
            "\n# Number displays only in a conditional-field, a column the new rule leaves left (field@align): {}",
            self.conditional_numbers.len()
        );
        for (path, line) in &self.conditional_numbers {
            let _ = writeln!(out, "{}:{line}", shown(path));
        }
        let _ = writeln!(
            out,
            "\n# Written values equal to the default under the old answers and the new: {}",
            self.written.len()
        );
        for (path, line, detail) in &self.written {
            let _ = writeln!(out, "{}:{line}\t{detail}", shown(path));
        }
        for (path, error) in &self.unparsed {
            let _ = writeln!(out, "\n# not read: {}: {error}", shown(path));
        }
        out
    }
}

/// The screen files under `roots` (their `screen`, `template` and `screen-extend` directories) read for the old and the
/// new answers of each default.
///
/// # Errors
///
/// A root that cannot be read. A file that does not parse is listed in the report and skipped.
pub fn report_defaults(roots: &[PathBuf]) -> Result<DefaultsReport, Error> {
    let mut paths = Vec::new();
    for root in roots {
        crate::screen_lint::collect_screen_files(root, &mut paths)?;
    }
    paths.sort();
    paths.dedup();
    let mut report = DefaultsReport::default();
    let mut files: Vec<(PathBuf, MNode)> = Vec::new();
    for path in paths {
        match MNode::parse_file(&path) {
            Ok(root) if crate::screen_lint::lints_root(&root.name()) => files.push((path, root)),
            Ok(_) => {}
            Err(err) => report.unparsed.push((path, err.to_string())),
        }
    }
    let forms = FormIndex::of(&files);
    for (path, root) in &files {
        sites_of(path, root, &forms, &mut report.sites);
        for (line, detail) in written_defaults(root) {
            report.written.push((path.clone(), line, detail));
        }
        for line in conditional_numbers(root) {
            report.conditional_numbers.push((path.clone(), line));
        }
    }
    let mut qvue = Vec::new();
    for root in roots {
        collect_qvue(root, &mut qvue);
    }
    qvue.sort();
    qvue.dedup();
    for path in qvue {
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                for line in qvue_pickers(&text) {
                    report.sites.push(DefaultSite {
                        path: path.clone(),
                        line,
                        attribute: "m-drop-down@server-min-length",
                        old: fd::min_length(None, false).to_string(),
                        new: fd::min_length(None, true).to_string(),
                    });
                }
            }
            Err(err) => report.unparsed.push((path, err.to_string())),
        }
    }
    report
        .sites
        .sort_by(|one, other| (&one.path, one.line, one.attribute).cmp(&(&other.path, other.line, other.attribute)));
    Ok(report)
}

/// The `.qvue` files under `dir`, but in a build's or a library's directory.
fn collect_qvue(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || ["build", "target", "node_modules", "libs"].contains(&name.as_str()) {
            continue;
        }
        if path.is_dir() {
            collect_qvue(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "qvue") {
            out.push(path);
        }
    }
}

/// The lines of the hand-written server-search pickers in a `.qvue` text with no `server-min-length`: they take the
/// browser's own default (`serverMinLength`), which the new answers make 0 as the renderers do.
fn qvue_pickers(text: &str) -> Vec<u32> {
    let mut lines = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("<m-drop-down") {
        let start = from + found;
        let rest = &text[start..];
        // the tag ends at the first '>' outside a quoted value
        let mut quote = None;
        let end = rest
            .char_indices()
            .find(|&(_, ch)| match quote {
                Some(open) if ch == open => {
                    quote = None;
                    false
                }
                Some(_) => false,
                None if ch == '"' || ch == '\'' => {
                    quote = Some(ch);
                    false
                }
                None => ch == '>',
            })
            .map_or(rest.len(), |(at, _)| at);
        let tag = &rest[..end];
        let named = |name: &str| {
            tag.match_indices(name).any(|(at, _)| {
                let before = tag[..at].chars().last();
                let after = tag[at + name.len()..].chars().next();
                before.is_some_and(|ch| ch.is_whitespace() || ch == ':')
                    && after.is_none_or(|ch| ch.is_whitespace() || ch == '=' || ch == '/')
            })
        };
        if named("server-search") && !named("server-min-length") {
            lines.push(u32::try_from(text[..start].matches('\n').count() + 1).unwrap_or(u32::MAX));
        }
        from = start + end.max(1);
    }
    lines
}

/// The forms of the files by their location (`component://name/path`) and name, for `extends`.
struct FormIndex {
    by_location: HashMap<String, HashMap<String, (PathBuf, MNode)>>,
    location_of: HashMap<PathBuf, String>,
}

impl FormIndex {
    fn of(files: &[(PathBuf, MNode)]) -> Self {
        let mut index = Self {
            by_location: HashMap::new(),
            location_of: HashMap::new(),
        };
        for (path, root) in files {
            let location = component_location(path);
            let mut forms = HashMap::new();
            for form in descendants(root)
                .into_iter()
                .filter(|node| node.has_name("form-list") || node.has_name("form-single"))
            {
                if let Some(name) = form.attribute("name") {
                    forms.entry(name).or_insert_with(|| (path.clone(), form));
                }
            }
            index.location_of.insert(path.clone(), location.clone());
            index.by_location.insert(location, forms);
        }
        index
    }

    /// The form `extends` names from the file at `path` (`component://...#Name`, or `Name` in the same file), with its file.
    fn target(&self, path: &Path, extends: &str) -> Option<&(PathBuf, MNode)> {
        let here = self.location_of.get(path)?;
        let (location, name) = extends.split_once('#').unwrap_or((here.as_str(), extends));
        self.by_location.get(location)?.get(name)
    }

    /// The attributes of `form` with those of the forms it extends under them, and whether a field of any has find
    /// widgets in its `header-field` (ScreenQvt's `headerForm`).
    fn merged(&self, path: &Path, form: &MNode, depth: usize) -> (HashMap<String, String>, bool) {
        let (mut attributes, mut finds) = match form.attribute("extends").filter(|text| !text.is_empty()) {
            Some(extends) if depth < MAX_EXTENDS_DEPTH && !extends.contains("${") => self
                .target(path, &extends)
                .map(|(other, node)| self.merged(other, node, depth + 1))
                .unwrap_or_default(),
            _ => Default::default(),
        };
        for (name, value) in form.attributes() {
            attributes.insert(name.to_string(), value.to_string());
        }
        finds |= form.children_named("field").iter().any(|field| {
            field
                .first_named("header-field")
                .is_some_and(|sub| sub.child_iter().next().is_some())
        });
        (attributes, finds)
    }
}

/// `component://<component>/<path>` of a file under a component directory (one with a `component.xml`), else its path.
fn component_location(path: &Path) -> String {
    let mut dir = path.parent();
    while let Some(current) = dir {
        if current.join("component.xml").is_file() {
            if let (Some(name), Ok(rest)) = (current.file_name(), path.strip_prefix(current)) {
                return format!("component://{}/{}", name.to_string_lossy(), rest.display());
            }
        }
        dir = current.parent();
    }
    path.display().to_string()
}

fn descendants(node: &MNode) -> Vec<MNode> {
    let mut out = Vec::new();
    let mut stack: Vec<MNode> = node.child_iter().collect();
    stack.reverse();
    while let Some(next) = stack.pop() {
        let mut children: Vec<MNode> = next.child_iter().collect();
        children.reverse();
        stack.extend(children);
        out.push(next);
    }
    out
}

/// A written attribute as the rules take it: `None` when unset or empty, and `Err` for an expression, whose answer only
/// a render knows.
fn literal(written: Option<&String>) -> Result<Option<&str>, ()> {
    match written.map(String::as_str).filter(|text| !text.is_empty()) {
        Some(text) if text.contains("${") => Err(()),
        other => Ok(other),
    }
}

fn yes(answer: bool) -> String {
    answer.to_string()
}

/// The sites of one file whose answer differs, the form-lists read with what they extend.
fn sites_of(path: &Path, root: &MNode, forms: &FormIndex, out: &mut Vec<DefaultSite>) {
    let mut push = |node: &MNode, attribute: &'static str, old: String, new: String| {
        if old != new {
            out.push(DefaultSite {
                path: path.to_path_buf(),
                line: node.line(),
                attribute,
                old,
                new,
            });
        }
    };
    for node in descendants(root) {
        match node.name().as_str() {
            "form-list" => {
                let (attributes, finds) = forms.merged(path, &node, 0);
                let transition = attributes.get("transition").is_some_and(|text| !text.is_empty());
                if let Ok(written) = literal(attributes.get("skip-form")) {
                    push(
                        &node,
                        "form-list@skip-form",
                        yes(fd::skip_form(written, transition, false)),
                        yes(fd::skip_form(written, transition, true)),
                    );
                }
                // the dialog is only for a list with find fields in a header it draws
                let header = finds && attributes.get("skip-header").map(String::as_str) != Some("true");
                if let (true, Ok(written)) = (header, literal(attributes.get("header-dialog"))) {
                    push(
                        &node,
                        "form-list@header-dialog",
                        yes(fd::header_dialog(written, false)),
                        yes(fd::header_dialog(written, true)),
                    );
                }
                for field in node.children_named("field") {
                    let number = fd::number_field(&field);
                    if let Ok(written) = literal(field.attribute("align").as_ref()) {
                        let answer = |v2| match fd::align(written, number, v2) {
                            align if align.is_empty() => "left".to_string(),
                            align => align,
                        };
                        push(&field, "field@align", answer(false), answer(true));
                    }
                }
            }
            "drop-down" => {
                let find = node.parent().is_some_and(|sub| sub.has_name("header-field"));
                let multiple = node.attribute_is("allow-multiple", "true");
                if let (false, Ok(written)) = (multiple, literal(node.attribute("allow-empty").as_ref())) {
                    push(
                        &node,
                        "drop-down@allow-empty",
                        yes(fd::allow_empty(written, find, false)),
                        yes(fd::allow_empty(written, find, true)),
                    );
                }
            }
            "dynamic-options" => {
                let written = node.attribute("server-search");
                let Ok(search) = literal(written.as_ref()) else {
                    continue;
                };
                let (old, new) = (fd::server_search(search, false), fd::server_search(search, true));
                push(&node, "dynamic-options@server-search", yes(old), yes(new));
                // the length matters where both search; where only the new does, the server-search site says it
                if let (true, true, Ok(written)) = (old, new, literal(node.attribute("min-length").as_ref())) {
                    push(
                        &node,
                        "dynamic-options@min-length",
                        fd::min_length(written, false).to_string(),
                        fd::min_length(written, true).to_string(),
                    );
                }
            }
            _ => {}
        }
    }
}

/// The written values in `root` equal to the default under the old answers and the new alike, as (line,
/// `element@attribute="value"`): a value that says nothing before the flip or after, which can go. A value equal only to
/// the old default is left out: it is what keeps the old answer when the sweep turns the new ones on. Expressions are left
/// out, and a form-list's `skip-form` when it extends another, whose `transition` this file may not hold.
#[must_use]
pub fn written_defaults(root: &MNode) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut check = |node: &MNode, element: &str, attribute: &str, default: &dyn Fn(bool) -> String| {
        if let Some(written) = node
            .attribute(attribute)
            .filter(|text| !text.is_empty() && !text.contains("${"))
        {
            if written == default(false) && written == default(true) {
                out.push((node.line(), format!("{element}@{attribute}=\"{written}\"")));
            }
        }
    };
    for node in descendants(root) {
        match node.name().as_str() {
            "form-list" => {
                if node.attribute("extends").is_none_or(|text| text.is_empty()) {
                    let transition = node.attribute("transition").is_some_and(|text| !text.is_empty());
                    check(&node, "form-list", "skip-form", &|v2| {
                        yes(fd::skip_form(None, transition, v2))
                    });
                }
                check(&node, "form-list", "header-dialog", &|v2| {
                    yes(fd::header_dialog(None, v2))
                });
                for field in node.children_named("field") {
                    let number = fd::number_field(&field);
                    check(&field, "field", "align", &|v2| match fd::align(None, number, v2) {
                        align if align.is_empty() => "left".to_string(),
                        align => align,
                    });
                }
            }
            "drop-down" => {
                let find = node.parent().is_some_and(|sub| sub.has_name("header-field"));
                check(&node, "drop-down", "allow-empty", &|v2| {
                    yes(fd::allow_empty(None, find, v2))
                });
            }
            "dynamic-options" => {
                check(&node, "dynamic-options", "server-search", &|v2| {
                    yes(fd::server_search(None, v2))
                });
                check(&node, "dynamic-options", "min-length", &|v2| {
                    fd::min_length(None, v2).to_string()
                });
            }
            _ => {}
        }
    }
    out.sort();
    out
}

/// Form-list attributes that contradict each other (plans/big-reviews1/Framework.md, "How to prove a default flip",
/// step 3(b)), as (line, detail): `skip-form="true"` on a list with a `transition`, whose rows then post nowhere, and
/// `multi="true"` with `skip-form="true"`, which draws no form to post the rows in. A warning: an explicit `true` still
/// wins, and a list may mean it.
#[must_use]
pub fn contradictions(root: &MNode) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for node in descendants(root).into_iter().filter(|node| node.has_name("form-list")) {
        if !node.attribute_is("skip-form", "true") {
            continue;
        }
        let name = node.attribute("name").unwrap_or_default();
        if node.attribute("transition").is_some_and(|text| !text.is_empty()) {
            out.push((
                node.line(),
                format!("form-list {name}: skip-form=\"true\" with a transition, so its rows post nowhere"),
            ));
        }
        if node.attribute_is("multi", "true") {
            out.push((
                node.line(),
                format!("form-list {name}: multi=\"true\" with skip-form=\"true\", so no form posts its rows"),
            ));
        }
    }
    out
}

/// The form-list fields with no number display in their `default-field` and one in a `conditional-field`: the new
/// column rule ([`fd::number_field`]) leaves them left, for the sweep to read (an `align="right"` where meant).
fn conditional_numbers(root: &MNode) -> Vec<u32> {
    descendants(root)
        .into_iter()
        .filter(|node| node.has_name("form-list"))
        .flat_map(|list| list.children_named("field"))
        .filter(|field| {
            field.attribute("align").is_none_or(|text| text.is_empty())
                && !fd::number_field(field)
                && field
                    .children_named("conditional-field")
                    .iter()
                    .any(|sub| sub.child_iter().any(|widget| fd::number_display(&widget)))
        })
        .map(|field| field.line())
        .collect()
}

#[cfg(test)]
#[path = "form_defaults_tests.rs"]
mod tests;
