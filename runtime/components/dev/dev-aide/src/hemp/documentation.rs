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

//! The End User Documentation (plans/archive/Dev-HEMP.md H38): the Markdown pages of a component's `docs/`
//! (`moqui_devkit::index::hemp::is_doc_page`: at any depth, but plans), and the `documents` links that name them from a
//! story, an activity or an outline, each with its tag in the page. A link and its tag are written together by
//! `link#HempBuilt` and taken out by `unlink#HempBuilt` ([`super::built`]), as code's are. Here are the reading, each
//! page with what it documents and the stories and outlines with no page, and a new page made from a story or an
//! outline, its steps or sections as headings. A page's text is written in the Workspace's editor.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_devkit::index::hemp::{in_code, page_location, tag_lines, written_page, DOCS_DIR};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use super::built::{self, Built, Text};
use super::changes;
use super::read::{header, Catalog, Row};
use super::{outline_of, require_file, set_of, Set};
use crate::overview::page_there;
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

// hemp: dev-aide:outline/Documentation
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_documentation), get_documentation)?;
    registry.service_function(moqui_core::service_location!(create_page), create_page)
}

/// The directories under `hemp/` of what a page documents.
const DOCUMENTED: &[(&str, &str)] = &[("story", "story"), ("outline", "outline")];

/// A page of a component's documentation.
struct Page {
    /// Its path in the component (`docs/screen/Packing.md`).
    file: String,
    title: String,
    /// What its tags name.
    tags: Vec<Reference>,
}

/// The files under `dir` that are pages, by their path in the component, whose directory is `component`.
fn page_files(component: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![DOCS_DIR.to_string()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(component.join(&at)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = format!("{at}/{}", entry.file_name().to_string_lossy());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path);
            } else if moqui_devkit::index::hemp::is_doc_page(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The title of a page's text: its first heading (`# Packing`, or one underlined with `=`), else its file's name.
pub(crate) fn page_title(file: &str, text: &str) -> String {
    let code = in_code(text);
    let lines: Vec<&str> = text.lines().collect();
    let heading = lines.iter().enumerate().find_map(|(at, line)| {
        if code.get(at).copied().unwrap_or_default() {
            return None;
        }
        let marks = line.chars().take_while(|ch| *ch == '#').count();
        if (1..=6).contains(&marks) && line[marks..].starts_with(' ') {
            return Some(line[marks..].trim().trim_end_matches('#').trim());
        }
        let under = lines.get(at + 1).map(|next| next.trim_end()).unwrap_or_default();
        (!line.trim().is_empty() && under.len() >= 3 && under.chars().all(|ch| ch == '=')).then(|| line.trim())
    });
    let name = || {
        let name = file.rsplit('/').next().unwrap_or(file);
        name.strip_suffix(".md").unwrap_or(name)
    };
    heading
        .filter(|title| !title.is_empty())
        .unwrap_or_else(name)
        .to_string()
}

/// The pages of the component in `dir`; one that does not read is logged and named by its file.
fn pages(dir: &Path) -> Vec<Page> {
    page_files(dir)
        .into_iter()
        .map(|file| {
            let text = std::fs::read_to_string(dir.join(&file)).unwrap_or_else(|err| {
                tracing::error!("HEMP documentation: {} does not read: {err}", dir.join(&file).display());
                String::new()
            });
            Page {
                title: page_title(&file, &text),
                tags: tag_lines(&file, &text).into_iter().flat_map(|(_, refs)| refs).collect(),
                file,
            }
        })
        .collect()
}

/// The pages the live items of a story or an outline of `component` name, by location, each with the item (the file's
/// own with no id).
fn documented(outline: &OutlineNode, component: &str) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let mut stack = vec![(outline, None)];
    while let Some((node, id)) = stack.pop() {
        for child in &node.children {
            if child.attr("removed") == Some("true") {
                continue;
            }
            if child.name == "link" && child.attr("type") == Some("documents") {
                let page = child.attr("file").and_then(|file| page_location(component, file));
                found.extend(page.map(|page| (page, id.clone())));
            } else {
                stack.push((child, child.attr("id").map(str::to_string).or_else(|| id.clone())));
            }
        }
    }
    found
}

/// What a page documents: whether a link names the page, and whether the page's tag names it.
#[derive(Clone, Copy, Debug, Default)]
struct Names {
    linked: bool,
    tagged: bool,
}

/// `get#HempDocumentation`: the pages of a component's documentation, each with the stories, activities and outlines it
/// documents, of any set in scope (by their links and by the page's tags, and where one lacks the other); the pages its
/// designs name that are not there; and its stories and outlines with no page, a story having one when it or one of its
/// activities does. A page that is not there is none ([`page_there`]): its design is counted and listed with no page.
fn get_documentation(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let mut by_page: BTreeMap<String, BTreeMap<Reference, Names>> = BTreeMap::new();
    let (mut without, mut counts) = (Vec::new(), Vec::new());
    for of in &catalog.sets {
        let set_dir = of.component_dir();
        for (dir, kind) in DOCUMENTED {
            let (mut all, mut with) = (0, 0);
            for name in super::names_in(of, dir) {
                let Some(outline) = catalog.outline(&of.component, &format!("{dir}/{name}.xml")) else {
                    continue;
                };
                let reference = |id: Option<String>| Reference {
                    component: Some(of.component.clone()),
                    path: format!("{dir}/{name}"),
                    id,
                };
                let named = documented(&outline, &of.component);
                let has_page = named.iter().any(|(page, _)| page_there(page, &of.component, &set_dir));
                all += 1;
                with += usize::from(has_page);
                if of.component == set.component && !has_page {
                    let file = reference(None);
                    without.push(json!({"reference": file.to_string(), "kind": kind, "name": name,
                        "title": catalog.summary(&file)}));
                }
                for (page, id) in named {
                    by_page
                        .entry(page)
                        .or_default()
                        .entry(reference(id))
                        .or_default()
                        .linked = true;
                }
            }
            if of.component == set.component {
                counts.push((*kind, all, with));
            }
        }
    }
    let read = pages(&set.component_dir());
    let location = |file: &str| format!("component://{}/{file}", set.component);
    for page in &read {
        for tag in &page.tags {
            let names = by_page.entry(location(&page.file)).or_default();
            names.entry(catalog.present(tag)).or_default().tagged = true;
        }
    }
    let row = |file: &str, title: &str, missing: bool| {
        let documents: Vec<Json> = by_page
            .get(&location(file))
            .into_iter()
            .flatten()
            .map(|(reference, names)| {
                let kind = match (reference.dir(), &reference.id) {
                    (Some("story"), Some(_)) => "activity",
                    (Some(dir), _) => dir,
                    (None, _) => "",
                };
                json!({"reference": reference.to_string(), "kind": kind, "summary": catalog.summary(reference),
                    "linked": names.linked, "tagged": names.tagged || missing})
            })
            .collect();
        json!({
            "file": file, "title": title, "missing": missing, "rootId": set.root_id,
            "path": in_component(&set, file), "documentsCount": documents.len(),
            "documentsText": super::join_sentences(documents.iter().filter_map(|row| row["summary"].as_str())),
            "documents": documents,
        })
    };
    let there: BTreeSet<String> = read.iter().map(|page| location(&page.file)).collect();
    let mut rows: Vec<Json> = read.iter().map(|page| row(&page.file, &page.title, false)).collect();
    // a page of this component that a design names and that is gone
    for page in by_page.keys().filter(|page| !there.contains(*page)) {
        let file = written_page(&set.component, page);
        if !file.contains("://") {
            rows.push(row(&file, &file, true));
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert(
        "path".into(),
        Value::string(in_component(&set, &format!("{DOCS_DIR}/"))),
    );
    out.insert("pages".into(), json_value(&rows));
    out.insert("without".into(), json_value(&without));
    for (kind, all, with) in counts {
        out.insert(format!("{kind}Count"), json_value(&all));
        out.insert(format!("{kind}Documented"), json_value(&with));
    }
    Ok(out)
}

/// The path in its root of `file`, a path in the component of `set`.
fn in_component(set: &Set, file: &str) -> String {
    if set.dir.is_empty() {
        file.to_string()
    } else {
        format!("{}/{file}", set.dir)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// A new page.

/// The longest heading, in characters: a longer sentence is cut at a word, and stands whole below its heading.
const HEADING: usize = 90;

/// `text` as a heading of `level` and what follows it: a blank line, and the sentence whole when the heading was cut.
fn heading(level: usize, text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short = text.trim_end_matches('.');
    let marks = "#".repeat(level);
    if short.chars().count() <= HEADING {
        return format!("{marks} {short}\n\n");
    }
    let mut cut = String::new();
    for word in short.split(' ') {
        if cut.chars().count() + word.chars().count() + 1 > HEADING - 4 {
            break;
        }
        if !cut.is_empty() {
            cut.push(' ');
        }
        cut.push_str(word);
    }
    format!("{marks} {} ...\n\n{text}\n\n", cut.trim_end_matches([',', ';', ':']))
}

/// The text of a new page of the title `title`: a heading for each of `parts` (its level and its text).
fn new_page_text(title: &str, parts: &[(usize, String)]) -> String {
    let mut text = format!("# {}\n\n", title.split_whitespace().collect::<Vec<_>>().join(" "));
    for (level, part) in parts {
        text.push_str(&heading(*level, part));
    }
    format!("{}\n", text.trim_end())
}

/// The headings of a page made from a story: its live activities in order, those of a time flow under their period's and
/// those of an alternate flow a level below the steps it goes with.
fn story_parts(rows: &[Row]) -> Vec<(usize, String)> {
    rows.iter()
        .filter(|row| !row.removed)
        .filter_map(|row| match row.kind.as_str() {
            "period" => Some((2, row.text.clone())),
            "activity" => {
                let above = usize::from(!row.period.is_empty()) + usize::from(row.depth);
                Some((2 + above, row.text.clone()))
            }
            _ => None,
        })
        .filter(|(_, text)| !text.trim().is_empty())
        .collect()
}

/// The headings of a page made from an outline: its live sections, those with a title.
fn outline_parts(outline: &OutlineNode) -> Vec<(usize, String)> {
    outline
        .children
        .iter()
        .filter(|node| node.name == "section" && node.attr("removed") != Some("true"))
        .filter_map(|node| node.attr("title"))
        .filter(|title| !title.trim().is_empty())
        .map(|title| (2, title.to_string()))
        .collect()
}

/// The path in its component of the page `asked` for, `docs/` and `.md` added where they are left out, or
/// `docs/<name>.md` when none is.
///
/// # Errors
///
/// Returns an error when it is no page.
fn page_file(asked: &str, name: &str) -> Result<String, LibError> {
    let asked = asked.trim().trim_start_matches('/');
    let mut file = if asked.is_empty() { name } else { asked }.to_string();
    if !file.starts_with(&format!("{DOCS_DIR}/")) {
        file = format!("{DOCS_DIR}/{file}");
    }
    if !file.ends_with(".md") {
        file.push_str(".md");
    }
    page_location("", &file).ok_or_else(|| {
        LibError::new(format!(
            "{file} is not a page: a Markdown file of the component's docs/, but plans"
        ))
    })?;
    Ok(file)
}

/// `create#HempPage`: a page made from the story or the outline `reference`: titled as it is (or `title`), its steps or
/// its sections as headings, at `file` (`docs/<Name>.md` when none is given), with the `documents` link and its tag, in
/// one change set. Refused when the file is there: that page is linked instead.
fn create_page(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = super::links::item_of(&context, parameters)?;
    let reference = Reference {
        component: Some(set.component.clone()),
        path: super::file_ref(&path).to_string(),
        id: None,
    };
    if id.is_some() || !matches!(reference.dir(), Some("story" | "outline")) {
        return Err(LibError::new(
            "a page is made from a story or an outline: story/Name, outline/Name",
        ));
    }
    let loaded = require_file(&context, &set, &path)?;
    super::check_hash(parameters, "hash", &loaded, &reference.to_string())?;
    let outline = outline_of(&loaded.text)?;
    let catalog = Catalog::new(&context, &set);
    let parts = if reference.dir() == Some("story") {
        story_parts(&catalog.rows(&set.component, &path))
    } else {
        outline_parts(&outline)
    };
    let title = match text(parameters, "title") {
        title if title.trim().is_empty() => catalog.title(&set.component, &path),
        title => title,
    };
    let file = page_file(&text(parameters, "file"), reference.name())?;
    let relative = in_component(&set, &file);
    if super::read_relative(&context, &set.root_id, &relative)?.is_some() {
        return Err(LibError::new(format!(
            "{file} is there already: link it to {reference}"
        )));
    }
    let changes = built::plan(
        &Text::read(&set.root_id, &set.relative(&path), &loaded),
        &set.component,
        None,
        "documents",
        &Built::File(file.clone()),
        &Text {
            root_id: set.root_id.clone(),
            relative: relative.clone(),
            base: None,
            text: new_page_text(&title, &parts),
        },
        None,
        &reference,
    )?;
    let mut out = changes::commit(&context, changes)?;
    out.insert("file".into(), Value::string(file));
    out.insert("rootId".into(), Value::string(&set.root_id));
    out.insert("path".into(), Value::string(relative));
    Ok(out)
}

#[cfg(test)]
#[path = "documentation_tests.rs"]
mod tests;
