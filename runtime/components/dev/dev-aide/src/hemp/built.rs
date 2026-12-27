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

//! A built-for link and its tag, written together in one change set (plans/archive/Dev-HEMP.md §3.3, §3.4, H30): the
//! `<link type="implements|prototype|spec|code|documents" ...>` under a design item in its HEMP file, and the tag naming
//! the item in what was built from it: `<!-- hemp: <component>:<ref> -->` directly before the target element of an XML
//! file (the file's root element for a screen, a data file or a whole screen extension), or a line of its own in a code
//! file: `// hemp: <component>:<ref>`, `<!-- hemp: ... -->` in a `.qvue`, `.html`, XML include or documentation page,
//! `<#-- hemp: ... -->` in a `.fancy`, `/* hemp: ... */` in a style sheet. Every HEMP operation that records what was
//! built from a design goes through here, so a link never goes without its tag and the check (`hemp.untagged`,
//! `hemp.unlinked`) stays quiet.
//!
//! The API, from the most to the least the caller does:
//!
//! - [`link`] and [`unlink`]: a service's whole work. Given the design item ([`Design`]), the link type and what it
//!   names ([`Built`]), they find the target's file ([`locate`]: the index's row when it is built, else the target's
//!   location and the component's files), check the link against the registry ([`check_built`]: a type whose tag
//!   column says yes, an ECA rule with an `id`), refuse a target in a file the user may not write (the upstream lock,
//!   D17), and commit the HEMP file and the target file as one change set ([`super::changes::commit`]): both or
//!   neither, every file checked before any is written, and the first rolled back when the second fails. `read_at` is
//!   the HEMP file's hash as the screen read it ("" for none): a file changed since is refused.
//! - [`prepare`]: the same up to the change set, over a [`Files`] (the roots through [`ContextFiles`], or a test's), so
//!   a caller may add changes of its own before committing.
//! - [`plan`] and [`plan_removal`]: the two changes from two texts ([`Text`]) a caller already holds, maybe changed
//!   already in the same operation (Add to data model writes an `extend-entity` and then tags it in the one file).
//! - The text operations: [`tag_xml`], [`untag_xml`], [`tag_code`], [`untag_code`], and [`element_of`], which finds the
//!   element of an index id in an XML file.
//!
//! A usage link (`maps`, `existing`) never tags: it is written by `add#HempLink` in the HEMP file only, and
//! [`check_built`] refuses it here. A link that is there already is kept and its tag only ensured, so writing it twice
//! is writing it once.

use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::{self, registry, Reference};
use moqui_devkit::index::hemp::{code_location, in_code, line_comment, page_location, written_page};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{self, comments, Locator, Op, OutlineNode};

use super::changes::{self, FileChange};
use super::links::{add_link_text, has_link, kind_in, link_allowed, remove_link_text, LinkTarget};
use super::{outline_of, Loaded, Set};
use crate::tier::Tier;
use crate::workspace::{text, Context};

// ---------------------------------------------------------------------------------------------------------------------
// What a link names, and where.

/// What a built-for link names: an implementation artifact by its whole index id (`entity:mantle.party.Party`,
/// `field:mantle.party.Party.nickname`, `service:my.site.PackServices.pack#Shipment`, `seca:component://...#Named`), or a
/// file of the design's component by its path there (a `code` link: `src/pack.rs`; a `documents` link:
/// `docs/Packing.md`), of the framework's crates (`crate://moqui-host/src/smtp.rs`), or a page of another component
/// (`component://my-site/docs/Packing.md`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Built {
    Artifact(String),
    File(String),
}

impl Built {
    /// The target of the parameters `artifact` and `file`: exactly one of them.
    pub(crate) fn of(parameters: &Parameters) -> Result<Self, LibError> {
        let artifact = text(parameters, "artifact");
        let file = text(parameters, "file");
        match (artifact.trim(), file.trim()) {
            (artifact, "") if !artifact.is_empty() => Ok(Self::Artifact(artifact.to_string())),
            ("", file) if !file.is_empty() => Ok(Self::File(file.trim_start_matches('/').to_string())),
            _ => Err(LibError::new("a built-for link names one of artifact and file")),
        }
    }

    /// The link's target as a `<link>` writes it.
    pub(crate) fn target(&self) -> LinkTarget {
        match self {
            Self::Artifact(id) => LinkTarget::Artifact(id.clone()),
            Self::File(path) => LinkTarget::File(path.clone()),
        }
    }

    /// What it is called in a message.
    fn shown(&self) -> &str {
        match self {
            Self::Artifact(id) | Self::File(id) => id,
        }
    }
}

/// The file a target is in: its root, its path in the root, and the line of its element when the index gave one (an
/// element not found by its id is then found by its line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Located {
    pub root_id: String,
    pub relative: String,
    pub line: Option<usize>,
}

/// The design item a link is from: its set, its HEMP file's path under `hemp/` (`process/Reserve.xml`) and its id
/// (`None` for a link of the file itself, as a process outline's `implements`).
#[derive(Clone, Debug)]
pub(crate) struct Design<'a> {
    pub set: &'a Set,
    pub path: String,
    pub id: Option<String>,
}

impl Design<'_> {
    /// The item's reference with its component, as a tag writes it (`my-site:process/Reserve`,
    /// `my-site:data-statement/Party#d4kq2`).
    pub(crate) fn reference(&self) -> Reference {
        Reference {
            component: Some(self.set.component.clone()),
            path: super::file_ref(&self.path).to_string(),
            id: self.id.clone(),
        }
    }
}

/// The files a link is planned over: read, and asked whether the user may write one.
pub(crate) trait Files {
    /// The file at `relative` of the root `root_id` with the hash of its bytes, `None` when it is not there.
    fn read(&self, root_id: &str, relative: &str) -> Result<Option<Loaded>, LibError>;
    /// Why the user may not write the file (the upstream lock, a read only root, the view tier), `Ok` when they may.
    fn writable(&self, root_id: &str, relative: &str) -> Result<(), LibError>;
}

/// The roots' files, as the user of a service sees them.
pub(crate) struct ContextFiles<'a>(pub &'a Context);

impl Files for ContextFiles<'_> {
    fn read(&self, root_id: &str, relative: &str) -> Result<Option<Loaded>, LibError> {
        super::read_relative(self.0, root_id, relative)
    }

    fn writable(&self, root_id: &str, relative: &str) -> Result<(), LibError> {
        let root = self.0.root(root_id)?;
        self.0.may_write(root, relative)
    }
}

/// A file as a change set will write it: where it is, the hash it was read at (`None` for a file the operation makes)
/// and its text, maybe changed already by the same operation.
#[derive(Clone, Debug)]
pub(crate) struct Text {
    pub root_id: String,
    pub relative: String,
    pub base: Option<String>,
    pub text: String,
}

impl Text {
    /// The file as read.
    pub(crate) fn read(root_id: &str, relative: &str, loaded: &Loaded) -> Self {
        Self {
            root_id: root_id.to_string(),
            relative: relative.to_string(),
            base: Some(loaded.hash.clone()),
            text: loaded.text.clone(),
        }
    }

    /// The change that writes `new` over it.
    fn change(&self, new: String) -> FileChange {
        match &self.base {
            Some(base) => FileChange::update(&self.root_id, &self.relative, base, new),
            None => FileChange::create(&self.root_id, &self.relative, new),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The checks.

/// The registry's row of a built-for link of the type `link_type` from an item of the kind `from` to `built`, or why it
/// may not be written here: a type or target the registry does not allow ([`link_allowed`]), a usage link (`maps`,
/// `existing`: its tag column says no, and `add#HempLink` writes it in the HEMP file only), or an ECA rule without an
/// `id` ([`refuse_unnamed_eca`]).
///
/// # Errors
///
/// Returns the refusal.
pub(crate) fn check_built(link_type: &str, from: &str, built: &Built) -> Result<&'static registry::LinkType, LibError> {
    if let Built::Artifact(id) = built {
        refuse_row(id)?;
    }
    let link = link_allowed(link_type, from, &built.target())?;
    if link.tag != registry::Tag::Yes {
        return Err(LibError::new(format!(
            "a {link_type} link is not built for its target: it is written in the HEMP file only, with no tag \
             (add#HempLink)"
        )));
    }
    if let Built::Artifact(id) = built {
        refuse_unnamed_eca(id)?;
    }
    Ok(link)
}

/// Refuse an artifact that is a row, not a file's definition (plans/archive/Dev-HEMP.md §3.1: a job, a document, an
/// email or a DB form is in the database index only, so the server would resolve the link and `moqui check` call it
/// broken): a process a job runs names the job's service, and a data file names its file.
///
/// # Errors
///
/// Returns the refusal, saying what to name instead.
pub(crate) fn refuse_row(id: &str) -> Result<(), LibError> {
    let kind = id.split_once(':').map_or("", |(kind, _)| kind);
    if matches!(kind, "job" | "document" | "email" | "dbform") {
        return Err(LibError::new(format!(
            "{id} is a row, not a file's definition: name {}",
            if kind == "job" {
                "the service the job runs (service:...)"
            } else {
                "the service or the data file that defines it"
            }
        )));
    }
    Ok(())
}

/// Refuse an ECA rule (`seca:`, `eeca:`) named by an unnamed rule's key (plans/archive/Dev-HEMP.md §3.1): its key is
/// its target and event with an ordinal (`seca:component://c/service/A.secas.xml#a.B.run:post-service`), so removing
/// the rule before it moves the link to its neighbour. Only a rule with an `id` may be linked.
///
/// # Errors
///
/// Returns the refusal, naming the rule.
pub(crate) fn refuse_unnamed_eca(id: &str) -> Result<(), LibError> {
    let Some((kind, rest)) = id.split_once(':') else {
        return Ok(());
    };
    if !matches!(kind, "seca" | "eeca") {
        return Ok(());
    }
    let key = rest.rsplit_once('#').map_or("", |(_, key)| key);
    if key.is_empty() || key.contains(':') {
        return Err(LibError::new(format!(
            "{id} is an ECA rule with no id: give the rule an id (id=\"...\") and link it by that, since an unnamed \
             rule's key moves to its neighbour when a rule before it is removed"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The element of an index id in an XML file.

/// `package.entity-name` of an `entity`, `view-entity` or `extend-entity` element, as the index names it.
pub(crate) fn full_entity_name(node: &OutlineNode) -> Option<String> {
    let name = node.attr("entity-name").filter(|name| !name.is_empty())?;
    Some(match node.attr("package").filter(|package| !package.is_empty()) {
        Some(package) if !name.contains('.') => format!("{package}.{name}"),
        _ => name.to_string(),
    })
}

/// The elements of the entity `full` in an entities file's outline: its definition and its extensions there.
fn entity_elements<'a>(outline: &'a OutlineNode, full: &str, kinds: &[&str]) -> Vec<&'a OutlineNode> {
    outline
        .children
        .iter()
        .filter(|node| kinds.contains(&node.name.as_str()))
        .filter(|node| full_entity_name(node).as_deref() == Some(full))
        .collect()
}

/// The last segment of a dotted name.
fn short(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// Every element under `node`, depth first.
fn descendants(node: &OutlineNode) -> Vec<&OutlineNode> {
    let mut found = Vec::new();
    let mut stack: Vec<&OutlineNode> = node.children.iter().rev().collect();
    while let Some(at) = stack.pop() {
        found.push(at);
        stack.extend(at.children.iter().rev());
    }
    found
}

/// The HTTP methods a REST id may end with.
const METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];

/// The element of a REST id (`rest:/m/orders/{orderId}`, `rest:/m/orders:post`) in a `.rest.xml` file: its resources
/// and `id` segments from the root resource, then its method.
fn rest_element<'a>(outline: &'a OutlineNode, rest: &str) -> Option<&'a OutlineNode> {
    let (path, method) = match rest.rsplit_once(':') {
        Some((path, method)) if METHODS.contains(&method) => (path, Some(method)),
        _ => (rest, None),
    };
    let mut segments = path
        .trim_start_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty());
    let first = segments.next()?;
    if outline.name != "resource" || outline.attr("name") != Some(first) {
        return None;
    }
    let mut at = outline;
    for segment in segments {
        at = match segment.strip_prefix('{').and_then(|inner| inner.strip_suffix('}')) {
            Some(variable) => at
                .children
                .iter()
                .find(|child| child.name == "id" && child.attr("name") == Some(variable))?,
            None => at
                .children
                .iter()
                .find(|child| child.name == "resource" && child.attr("name") == Some(segment))?,
        };
    }
    match method {
        Some(method) => at.children.iter().find(|child| {
            child.name == "method" && child.attr("type").map(str::to_lowercase).as_deref() == Some(method)
        }),
        None => Some(at),
    }
}

/// The elements an artifact of the kind `kind` is defined by.
fn elements_of_kind(kind: &str) -> &'static [&'static str] {
    match kind {
        "entity" => &["entity", "view-entity"],
        "extend-entity" => &["extend-entity"],
        "field" => &["field", "alias"],
        "relationship" => &["relationship"],
        "service" => &["service"],
        "seca" => &["seca"],
        "eeca" => &["eeca"],
        "rest" => &["resource", "id", "method"],
        "form" => &["form-single", "form-list"],
        "transition" => &["transition"],
        _ => &[],
    }
}

/// The element of the implementation artifact `index_id` in an XML file's outline (§3.4: where its tag goes): the root
/// for a screen, a screen extension or a data file; the `entity`, `extend-entity`, `field`, `relationship`, `service`,
/// `seca`/`eeca` (by its `id`), REST resource or method, form or transition for the others. When it is not found by its
/// id and `line` is given (the index's line of the artifact), the element of its kind that starts on that line.
pub(crate) fn element_of<'a>(outline: &'a OutlineNode, index_id: &str, line: Option<usize>) -> Option<&'a OutlineNode> {
    let (kind, rest) = index_id.split_once(':')?;
    let found = match kind {
        "screen" | "screen-extend" | "data" => Some(outline),
        "entity" => entity_elements(outline, rest, &["entity", "view-entity"])
            .into_iter()
            .next(),
        "extend-entity" => {
            let full = rest.rsplit_once('#').map_or(rest, |(_, full)| full);
            entity_elements(outline, full, &["extend-entity"]).into_iter().next()
        }
        "field" => rest.rsplit_once('.').and_then(|(entity, field)| {
            entity_elements(outline, entity, &["entity", "view-entity", "extend-entity"])
                .into_iter()
                .flat_map(|element| element.children.iter())
                .find(|child| matches!(child.name.as_str(), "field" | "alias") && child.attr("name") == Some(field))
        }),
        "relationship" => rest.split_once('@').and_then(|(entity, key)| {
            let (title, related) = match key.split_once('#') {
                Some((title, related)) => (Some(title), related),
                None => (None, key),
            };
            entity_elements(outline, entity, &["entity", "view-entity", "extend-entity"])
                .into_iter()
                .flat_map(|element| element.children.iter())
                .find(|child| {
                    child.name == "relationship"
                        && child.attr("title").filter(|title| !title.is_empty()) == title
                        && child
                            .attr("related")
                            .or_else(|| child.attr("related-entity-name"))
                            .is_some_and(|name| short(name) == short(related))
                })
        }),
        "service" => {
            let (name, noun) = match rest.split_once('#') {
                Some((name, noun)) => (name, noun),
                None => (rest, ""),
            };
            let verb = short(name);
            outline.children.iter().find(|node| {
                node.name == "service"
                    && node.attr("verb") == Some(verb)
                    && node.attr("noun").unwrap_or_default() == noun
            })
        }
        "seca" | "eeca" => {
            let key = rest.rsplit_once('#').map(|(_, key)| key)?;
            outline
                .children
                .iter()
                .find(|node| node.name == kind && node.attr("id") == Some(key))
        }
        "rest" => rest_element(outline, rest),
        "form" => {
            let name = rest.rsplit_once('#').map(|(_, name)| name)?;
            descendants(outline).into_iter().find(|node| {
                matches!(node.name.as_str(), "form-single" | "form-list") && node.attr("name") == Some(name)
            })
        }
        "transition" => {
            let key = rest.rsplit_once('#').map(|(_, key)| key)?;
            let (name, method) = key.split_once(':').unwrap_or((key, "any"));
            descendants(outline).into_iter().find(|node| {
                node.name == "transition"
                    && node.attr("name") == Some(name)
                    && node.attr("method").unwrap_or("any") == method
            })
        }
        _ => None,
    };
    found.or_else(|| {
        let line = line.filter(|line| *line > 0)?;
        let names = elements_of_kind(kind);
        std::iter::once(outline)
            .chain(descendants(outline))
            .find(|node| node.line == line && names.contains(&node.name.as_str()))
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Tags on texts.

/// The element at `path` of a parsed document.
fn doc_element(doc: &xml_edit::Doc<'_>, path: &[usize]) -> Option<usize> {
    let mut at = doc.root()?;
    for index in path {
        at = doc.elements(at).nth(*index)?;
    }
    Some(at)
}

/// The references the tag of the element at `path` names, as written, empty when it has none.
fn tag_refs_at(text: &str, path: &[usize]) -> Result<Vec<String>, LibError> {
    let doc = xml_edit::Doc::parse(text)?;
    let element = doc_element(&doc, path).ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    Ok(comments::tag_refs(&doc, element).unwrap_or_default())
}

/// The element of `index_id` in an XML file's text, or why not.
fn tagged_element(text: &str, index_id: &str, line: Option<usize>) -> Result<Vec<usize>, LibError> {
    let outline = outline_of(text)?;
    let node = element_of(&outline, index_id, line).ok_or_else(|| {
        LibError::new(format!(
            "{index_id} is not defined in its file: its element was not found to tag"
        ))
    })?;
    if matches!(node.name.as_str(), "seca" | "eeca") && node.attr("id").is_none_or(str::is_empty) {
        return Err(LibError::new(format!(
            "{index_id} is an ECA rule with no id: give the rule an id and link it by that"
        )));
    }
    Ok(node.path.clone())
}

/// `text`, an XML file, with `reference` (with its component) in the tag of the element of `index_id`
/// ([`element_of`]): added to the references its tag names, or a tag made for it directly before it (before the root
/// element for a whole file). Unchanged when the tag names it already.
///
/// # Errors
///
/// Returns an error when the text does not parse or the element is not there.
pub(crate) fn tag_xml(text: &str, index_id: &str, reference: &str, line: Option<usize>) -> Result<String, LibError> {
    let path = tagged_element(text, index_id, line)?;
    let mut refs = tag_refs_at(text, &path)?;
    if refs.iter().any(|written| written == reference) {
        return Ok(text.to_string());
    }
    refs.push(reference.to_string());
    Ok(xml_edit::apply(
        text,
        &[Op::SetTag {
            at: Locator::Path(path),
            refs,
        }],
    )?
    .text)
}

/// `text`, an XML file, with `reference` taken out of the tag of the element of `index_id`, and the tag removed when it
/// names nothing else. Unchanged when the tag does not name it, or the element is gone.
///
/// # Errors
///
/// Returns an error when the text does not parse.
pub(crate) fn untag_xml(text: &str, index_id: &str, reference: &str, line: Option<usize>) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let Some(node) = element_of(&outline, index_id, line) else {
        return Ok(text.to_string());
    };
    let path = node.path.clone();
    let refs = tag_refs_at(text, &path)?;
    if !refs.iter().any(|written| written == reference) {
        return Ok(text.to_string());
    }
    let left: Vec<String> = refs.into_iter().filter(|written| written != reference).collect();
    let op = if left.is_empty() {
        Op::RemoveTag {
            at: Locator::Path(path),
        }
    } else {
        Op::SetTag {
            at: Locator::Path(path),
            refs: left,
        }
    };
    Ok(xml_edit::apply(text, &[op])?.text)
}

/// What opens the comment a file of this name writes its tag in: an HTML comment (`.qvue`, `.html`, an XML include, a
/// Markdown page), a template comment (`.fancy`, whose other text is printed), a style sheet's, else a line comment.
fn comment_open(file_name: &str) -> &'static str {
    let ends = |extension: &str| file_name.ends_with(extension);
    if ends(".fancy") {
        "<#--"
    } else if ends(".qvue") || ends(".html") || ends(".vue") || ends(".xml") || ends(".md") {
        "<!--"
    } else if ends(".css") {
        "/*"
    } else {
        "//"
    }
}

/// What opens the comment of the tag line `line`.
fn open_of(line: &str) -> &'static str {
    let line = line.trim_start();
    ["<#--", "<!--", "/*"]
        .into_iter()
        .find(|open| line.starts_with(open))
        .unwrap_or("//")
}

/// A tag line of the references `refs`, at `indent`, in the comment `open` opens.
fn tag_line(indent: &str, refs: &[String], open: &str) -> String {
    let close = match open {
        "//" => "",
        "/*" => " */",
        _ => " -->",
    };
    format!("{indent}{open} {}: {}{close}", hemp::HEMP_SCHEME, refs.join(" "))
}

/// The references of a line that is a tag on its own ([`line_comment`]), as written, or `None`.
fn line_refs(line: &str) -> Option<Vec<String>> {
    let rest = line_comment(line)?.trim().strip_prefix("hemp:")?;
    Some(
        rest.split(|ch: char| ch.is_whitespace() || ch == ',')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The index of the first line after a file's head (its blank lines and comments: a license block, `//!` docs, and an XML
/// declaration), where a tag of the whole file goes.
fn after_head(lines: &[&str]) -> usize {
    let mut in_block: Option<&str> = None;
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Some(end) = in_block {
            if trimmed.contains(end) {
                in_block = None;
            }
            continue;
        }
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("<?xml")
            || trimmed.starts_with("@charset")
        {
            continue;
        }
        for (open, close) in [("/*", "*/"), ("<!--", "-->"), ("<#--", "-->")] {
            if let Some(after) = trimmed.strip_prefix(open) {
                if !after.contains(close) {
                    in_block = Some(close);
                }
                break;
            }
        }
        let comment = ["/*", "<!--", "<#--"].iter().any(|open| trimmed.starts_with(open));
        if !comment {
            return at;
        }
    }
    lines.len()
}

/// The index of the line a page's tag goes before: the first after its front matter, a comment above its title (a license)
/// and its title (`# Packing`, or one underlined), and after a tag that is there; the page's first line when it has no
/// title. The title stays the page's first line, which what lists pages reads.
fn after_title(lines: &[&str]) -> usize {
    let mut at = 0;
    if lines.first().is_some_and(|line| line.trim_end() == "---") {
        if let Some(end) = lines.iter().skip(1).position(|line| line.trim_end() == "---") {
            at = end + 2;
        }
    }
    let written = |from: usize| (from..lines.len()).find(|at| !lines[*at].trim().is_empty());
    let Some(mut first) = written(at) else {
        return at;
    };
    if lines[first].trim_start().starts_with("<!--") && line_refs(lines[first]).is_none() {
        let end = (first..lines.len()).find(|at| lines[*at].contains("-->"));
        first = end.and_then(|end| written(end + 1)).unwrap_or(first);
    }
    let underlined = |line: &&str| {
        let line = line.trim_end();
        !line.is_empty() && (line.chars().all(|ch| ch == '=') || line.chars().all(|ch| ch == '-'))
    };
    let after = if lines[first].starts_with('#') {
        first + 1
    } else if lines.get(first + 1).is_some_and(underlined) && !lines[first].starts_with(['-', '<', '|']) {
        first + 2
    } else if line_refs(lines[first]).is_some() {
        first
    } else {
        written(at).unwrap_or(first)
    };
    match lines.get(after) {
        Some(line) if line_refs(line).is_some() => after + 1,
        _ => after,
    }
}

/// `text`, a Rust, JavaScript, style, `.qvue` or template file or a page named `file_name`, with a tag naming
/// `reference` (with its component): above the line `line` (1-based: the function it is for) at its indent, or with no
/// line after the file's head (a page's title, [`after_title`]); added to the tag line there when there is one.
/// Unchanged when a tag line of the file names it already. Every other line keeps its own end.
pub(crate) fn tag_code(text: &str, file_name: &str, reference: &str, line: Option<usize>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let page = file_name.ends_with(".md");
    let sample = if page { in_code(text) } else { Vec::new() };
    if lines
        .iter()
        .enumerate()
        .filter(|(at, _)| !sample.get(*at).copied().unwrap_or_default())
        .filter_map(|(_, line)| line_refs(line))
        .any(|refs| refs.iter().any(|written| written == reference))
    {
        return text.to_string();
    }
    let at = match line {
        Some(line) if line >= 1 && line <= lines.len() => line - 1,
        _ if page => after_title(&lines),
        _ => after_head(&lines),
    };
    // a tag line just above: the reference is added to it
    if at > 0 {
        if let Some(mut refs) = line_refs(lines[at - 1]) {
            refs.push(reference.to_string());
            let tag = retagged(lines[at - 1], &refs);
            return [&lines[..at - 1].concat(), &tag, &lines[at..].concat()]
                .map(String::as_str)
                .concat();
        }
    }
    let indent = lines.get(at).map_or("", |line| indent_of(line));
    let tag = tag_line(indent, &[reference.to_string()], comment_open(file_name));
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines[..at].concat();
    if out.is_empty() || out.ends_with('\n') {
        out.push_str(&tag);
        out.push_str(eol);
    } else {
        // after a last line with no end: the tag is the last line, with none either
        out.push_str(eol);
        out.push_str(&tag);
    }
    out + &lines[at..].concat()
}

/// The white space `line` starts with, without its end.
fn indent_of(line: &str) -> &str {
    let line = line.trim_end_matches(['\r', '\n']);
    &line[..line.len() - line.trim_start().len()]
}

/// The tag line `line` naming `refs` instead, with its own indent, comment and end.
fn retagged(line: &str, refs: &[String]) -> String {
    let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
    tag_line(indent_of(line), refs, open_of(line)) + end
}

/// `text`, a file named `file_name`, with `reference` taken out of every tag line naming it (a page's code samples are
/// no tags), and a line that then names nothing removed. Every other line keeps its own end.
pub(crate) fn untag_code(text: &str, file_name: &str, reference: &str) -> String {
    let sample = if file_name.ends_with(".md") {
        in_code(text)
    } else {
        Vec::new()
    };
    let mut changed = false;
    let mut out = String::with_capacity(text.len());
    for (at, line) in text.split_inclusive('\n').enumerate() {
        match line_refs(line).filter(|_| !sample.get(at).copied().unwrap_or_default()) {
            Some(refs) if refs.iter().any(|written| written == reference) => {
                changed = true;
                let left: Vec<String> = refs.into_iter().filter(|written| written != reference).collect();
                if !left.is_empty() {
                    out.push_str(&retagged(line, &left));
                }
            }
            _ => out.push_str(line),
        }
    }
    if changed && !text.ends_with('\n') {
        // the tag was the last line, with no end: the line before it is again
        let last = out
            .strip_suffix('\n')
            .map(|out| out.strip_suffix('\r').unwrap_or(out).len());
        out.truncate(last.unwrap_or(out.len()));
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// The change set.

/// The tag of `reference` put in `target`'s text: an XML file's element of the artifact, or a code file's line.
fn tagged(target: &Text, built: &Built, reference: &str, line: Option<usize>) -> Result<String, LibError> {
    let name = target.relative.rsplit('/').next().unwrap_or(&target.relative);
    match built {
        Built::Artifact(id) if name.ends_with(".xml") => tag_xml(&target.text, id, reference, line),
        _ => Ok(tag_code(&target.text, name, reference, line)),
    }
}

/// The two changes of a built-for link (its HEMP file, its target): `hemp`, a HEMP file of `component`, with the link of
/// `link_type` to `built` under the item `id` (the file's root for `None`; kept when it is there already), and `target`
/// with the tag naming `reference` (the item, with its component) on the element of the artifact, or on `line` of a
/// code file. A text that does not change is left out.
///
/// # Errors
///
/// Returns an error when the registry refuses the link ([`check_built`]), the item is not there or is removed, or the
/// target's element is not found.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    hemp: &Text,
    component: &str,
    id: Option<&str>,
    link_type: &str,
    built: &Built,
    target: &Text,
    line: Option<usize>,
    reference: &Reference,
) -> Result<Vec<FileChange>, LibError> {
    let outline = outline_of(&hemp.text)?;
    let from = kind_in(&outline, id).ok_or_else(|| {
        LibError::new(format!(
            "there is no item {} in {component}:{}",
            id.unwrap_or("(the file)"),
            super::file_ref(hemp.relative.rsplit("/hemp/").next().unwrap_or(&hemp.relative))
        ))
    })?;
    check_built(link_type, from, built)?;
    let new_hemp = if has_link(&outline, component, id, link_type, &built.target())? {
        hemp.text.clone()
    } else {
        add_link_text(&hemp.text, component, id, link_type, &built.target())?
    };
    let new_target = tagged(target, built, &reference.to_string(), line)?;
    let mut out = Vec::new();
    if new_hemp != hemp.text {
        out.push(hemp.change(new_hemp));
    }
    if new_target != target.text || target.base.is_none() {
        out.push(target.change(new_target));
    }
    Ok(out)
}

/// The changes that take a built-for link out with its tag: `hemp` without the link, and `target` (when it is still
/// there) without `reference` in the tag of the artifact's element or in its tag lines. A tag left behind, whose link,
/// item or file (`hemp` of `None`) is not there any more, is taken out alone.
///
/// # Errors
///
/// Returns an error when there is neither such a link nor such a tag.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_removal(
    hemp: Option<&Text>,
    component: &str,
    id: Option<&str>,
    link_type: &str,
    built: &Built,
    target: Option<&Text>,
    line: Option<usize>,
    reference: &Reference,
) -> Result<Vec<FileChange>, LibError> {
    let mut out = Vec::new();
    let mut no_link = not_there(component, &reference.path);
    if let Some(hemp) = hemp {
        // a file that does not read is no missing link
        outline_of(&hemp.text)?;
        match remove_link_text(&hemp.text, component, id, link_type, &built.target()) {
            Ok(text) => out.push(hemp.change(text)),
            Err(err) => no_link = err,
        }
    }
    if let Some(target) = target {
        let name = target.relative.rsplit('/').next().unwrap_or(&target.relative);
        let reference = reference.to_string();
        let new = match built {
            Built::Artifact(id) if name.ends_with(".xml") => untag_xml(&target.text, id, &reference, line)?,
            _ => untag_code(&target.text, name, &reference),
        };
        if new != target.text {
            out.push(target.change(new));
        }
    }
    if out.is_empty() {
        return Err(no_link);
    }
    Ok(out)
}

/// The error of a HEMP file that is not there: `file` of `component`, as a reference names it.
fn not_there(component: &str, file: &str) -> LibError {
    LibError::new(format!("{component}:{file} is not there"))
}

/// Refuse a target in a file the user may not write: a built-for link names what is built in a component the user can
/// write, and an upstream file is never tagged (§3.4: an overlap's screen, a mapped field are usage).
fn refuse_locked(files: &dyn Files, at: &Located, built: &Built) -> Result<(), LibError> {
    files.writable(&at.root_id, &at.relative).map_err(|why| {
        LibError::new(format!(
            "{} is in a file you may not write ({why}): a built-for link names what was built for the design, which \
             carries its tag; an upstream artifact the design uses is a usage link, or an extension in the site component",
            built.shown()
        ))
    })
}

/// The changes of a built-for link from `design` to `built`, at `at`: the HEMP file read (refused when `read_at` is
/// given and it changed since), the target refused when the user may not write its file, both texts planned
/// ([`plan`]).
///
/// # Errors
///
/// As [`plan`], and when a file is not there or the target's file is locked.
pub(crate) fn prepare(
    files: &dyn Files,
    design: &Design<'_>,
    link_type: &str,
    built: &Built,
    at: &Located,
    read_at: &str,
) -> Result<Vec<FileChange>, LibError> {
    let hemp = hemp_text(files, design, read_at)?;
    refuse_locked(files, at, built)?;
    let loaded = files
        .read(&at.root_id, &at.relative)?
        .ok_or_else(|| LibError::new(format!("{} is not there", at.relative)))?;
    let target = Text::read(&at.root_id, &at.relative, &loaded);
    plan(
        &hemp,
        &design.set.component,
        design.id.as_deref(),
        link_type,
        built,
        &target,
        at.line,
        &design.reference(),
    )
}

/// The HEMP file of `design`, refused when it is not there, or `read_at` is given and it changed since.
fn hemp_text(files: &dyn Files, design: &Design<'_>, read_at: &str) -> Result<Text, LibError> {
    hemp_text_if_there(files, design, read_at)?
        .ok_or_else(|| not_there(&design.set.component, super::file_ref(&design.path)))
}

/// The HEMP file of `design` when it is there, refused when `read_at` is given and it changed since.
fn hemp_text_if_there(files: &dyn Files, design: &Design<'_>, read_at: &str) -> Result<Option<Text>, LibError> {
    let relative = design.set.relative(&design.path);
    let Some(loaded) = files.read(&design.set.root_id, &relative)? else {
        return Ok(None);
    };
    super::check_read(
        read_at,
        &loaded,
        &format!("{}:{}", design.set.component, super::file_ref(&design.path)),
    )?;
    Ok(Some(Text::read(&design.set.root_id, &relative, &loaded)))
}

/// The changes that take out a built-for link and its tag ([`plan_removal`]); the tag is left when its file is gone or
/// may not be written (the check reports it then), and taken out alone when the HEMP file is gone.
///
/// # Errors
///
/// As [`plan_removal`], and when the HEMP file changed since `read_at`.
pub(crate) fn prepare_removal(
    files: &dyn Files,
    design: &Design<'_>,
    link_type: &str,
    built: &Built,
    at: Option<&Located>,
    read_at: &str,
) -> Result<Vec<FileChange>, LibError> {
    let hemp = hemp_text_if_there(files, design, read_at)?;
    let target = match at {
        Some(at) if files.writable(&at.root_id, &at.relative).is_ok() => files
            .read(&at.root_id, &at.relative)?
            .map(|loaded| Text::read(&at.root_id, &at.relative, &loaded)),
        _ => None,
    };
    plan_removal(
        hemp.as_ref(),
        &design.set.component,
        design.id.as_deref(),
        link_type,
        built,
        target.as_ref(),
        at.and_then(|at| at.line),
        &design.reference(),
    )
}

/// A built-for link from `design` to `built` and its tag, in one change set (the module's first entry); `line`, for a
/// code file, the line its tag goes above (the function it is for). The answer is the change set's (`saved`,
/// `problems`, `restart`) with `targetRootId` and `targetPath`, the target's file.
///
/// # Errors
///
/// As [`prepare`] and [`locate`], and when a file fails to save (the other is put back).
pub(crate) fn link(
    context: &Context,
    design: &Design<'_>,
    link_type: &str,
    built: &Built,
    line: Option<usize>,
    read_at: &str,
) -> Result<Parameters, LibError> {
    // what the registry refuses, before the target's file is looked for
    let files = ContextFiles(context);
    let hemp = hemp_text(&files, design, read_at)?;
    let from = kind_in(&outline_of(&hemp.text)?, design.id.as_deref()).ok_or_else(|| {
        LibError::new(format!(
            "there is no item {} in {}",
            design.id.as_deref().unwrap_or("(the file)"),
            design.reference()
        ))
    })?;
    check_built(link_type, from, built)?;
    let mut at = locate(context, design.set, built)?;
    if line.is_some() {
        at.line = line;
    }
    let changes = prepare(&files, design, link_type, built, &at, read_at)?;
    let mut out = commit_or_none(context, changes)?;
    out.insert("targetPath".into(), Value::string(&at.relative));
    out.insert("targetRootId".into(), Value::string(&at.root_id));
    Ok(out)
}

/// A built-for link from `design` to `built` taken out with its tag, or a tag left behind alone, in one change set.
///
/// # Errors
///
/// As [`prepare_removal`].
pub(crate) fn unlink(
    context: &Context,
    design: &Design<'_>,
    link_type: &str,
    built: &Built,
    read_at: &str,
) -> Result<Parameters, LibError> {
    // a target that cannot be found any more (removed, renamed) leaves only the link to take out
    let at = locate(context, design.set, built).ok();
    let changes = prepare_removal(&ContextFiles(context), design, link_type, built, at.as_ref(), read_at)?;
    commit_or_none(context, changes)
}

/// `changes` committed, or an empty answer when there are none.
pub(crate) fn commit_or_none(context: &Context, changes: Vec<FileChange>) -> Result<Parameters, LibError> {
    if changes.is_empty() {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    changes::commit(context, changes)
}

// ---------------------------------------------------------------------------------------------------------------------
// Finding the target's file.

/// The file `built` is in, for a link from a design of `set`: a `code` file in the set's component or in the
/// framework's crates; an artifact by the index's row when the index has it (its line too), moved to the set's root
/// when that root is a worktree of the row's; else, with no index or for a worktree's own artifact, by its location
/// (`component://...`) or the component's files (a service's file by its name, an entity's among the `entity/` files, a
/// REST resource among the `service/*.rest.xml`).
///
/// # Errors
///
/// Returns an error when the file is not found, or the index is built, the set is indexed and the index has no such
/// artifact.
pub(crate) fn locate(context: &Context, set: &Set, built: &Built) -> Result<Located, LibError> {
    let id = match built {
        Built::File(path) => {
            let path = path.trim_start_matches('/');
            // a page, of the design's own component by its path there
            let page = page_location(&set.component, path);
            let own = page.as_ref().map(|page| written_page(&set.component, page));
            let path = own.as_deref().unwrap_or(path);
            if page.is_none() && code_location(&set.component, path).is_none() {
                return Err(LibError::new(format!(
                    "{path} is not a path in the component, nor crate://<crate>/src/<path>.rs"
                )));
            }
            // the framework's Rust, or another component's page, in the root that has it
            if path.contains("://") {
                let found = moqui_devkit::index::location_file(&context.factory, path)
                    // the roots are real paths, a component's directory may be a link to one
                    .map(|file| std::fs::canonicalize(&file).unwrap_or(file))
                    .ok_or_else(|| LibError::new(format!("there is no file {path} here")))?;
                let (root, relative) = crate::roots::locate(&context.roots, &found)
                    .ok_or_else(|| LibError::new(format!("{path} is in no repository of the Workspace")))?;
                return Ok(Located {
                    root_id: own_root(context, set, root),
                    relative,
                    line: None,
                });
            }
            return Ok(Located {
                root_id: set.root_id.clone(),
                relative: in_component(&set.dir, path),
                line: None,
            });
        }
        Built::Artifact(id) => id,
    };
    if moqui_devkit::index::is_built(&context.factory) {
        match moqui_devkit::index::describe(&context.factory, id) {
            Ok(Some(row)) => {
                if let Some((root, relative)) = crate::roots::locate(&context.roots, Path::new(&row.path)) {
                    return Ok(Located {
                        root_id: own_root(context, set, root),
                        relative,
                        line: usize::try_from(row.line).ok().filter(|line| *line > 0),
                    });
                }
            }
            Ok(None) if set.indexed => {
                return Err(LibError::new(format!("there is no artifact {id} in the index")));
            }
            Ok(None) => {}
            Err(err) => tracing::error!("HEMP built-for link: the index could not be read for {id}: {err}"),
        }
    }
    search(context, set, id)
}

/// The root a design of `set` writes a file of `root` in: the set's own when that is a worktree of `root`.
fn own_root(context: &Context, set: &Set, root: &crate::roots::Root) -> String {
    match context.root(&set.root_id) {
        Ok(own) if own.worktree_of.as_deref() == Some(root.id.as_str()) => own.id.clone(),
        _ => root.id.clone(),
    }
}

/// `path` in the component whose directory in its root is `dir`.
fn in_component(dir: &str, path: &str) -> String {
    if dir.is_empty() {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    }
}

/// The directories of the components a design of `set` may name, in its root: its own first, then the root's others.
fn component_dirs(context: &Context, set: &Set) -> Vec<(String, String)> {
    let mut dirs = vec![(set.component.clone(), set.dir.clone())];
    if let Ok(root) = context.root(&set.root_id) {
        for component in &root.components {
            if component.name != set.component {
                dirs.push((component.name.clone(), component.path.clone()));
            }
        }
    }
    dirs
}

/// The most files a search of one component's directory collects and reads.
const SEARCH_LIMIT: usize = 2_000;

/// The file of the artifact `id` among the files of the components of `set`'s root, with no index row to go by.
fn search(context: &Context, set: &Set, id: &str) -> Result<Located, LibError> {
    let root = context.root(&set.root_id)?;
    let dirs = component_dirs(context, set);
    let found = |relative: String| Located {
        root_id: set.root_id.clone(),
        relative,
        line: None,
    };
    // a location names its component and its path
    if let Some(location) = id.split_once("component://").map(|(_, rest)| rest) {
        let location = location.split('#').next().unwrap_or(location);
        if let Some((component, path)) = location.split_once('/') {
            if let Some((_, dir)) = dirs.iter().find(|(name, _)| name == component) {
                let relative = in_component(dir, path);
                if root.path.join(&relative).is_file() {
                    return Ok(found(relative));
                }
            }
        }
        return Err(LibError::new(format!("the file of {id} is not in {}", root.label)));
    }
    let (kind, rest) = id.split_once(':').unwrap_or(("", id));
    if kind == "service" {
        let name = rest.split('#').next().unwrap_or(rest);
        if let Some((file, _verb)) = name.rsplit_once('.') {
            let path = format!("service/{}.xml", file.replace('.', "/"));
            for (_, dir) in &dirs {
                let relative = in_component(dir, &path);
                if root.path.join(&relative).is_file() {
                    return Ok(found(relative));
                }
            }
        }
        return Err(LibError::new(format!(
            "the service file of {id} is not in {}",
            root.label
        )));
    }
    let (subdir, suffix) = match kind {
        "entity" | "field" | "relationship" => ("entity", ".xml"),
        "rest" => ("service", ".rest.xml"),
        _ => {
            return Err(LibError::new(format!(
                "the file of {id} is not found without the artifact index"
            )))
        }
    };
    for (component, dir) in &dirs {
        let mut files = Vec::new();
        if collect(
            &root.path.join(in_component(dir, subdir)),
            suffix,
            SEARCH_LIMIT,
            &mut files,
        ) {
            tracing::warn!(
                "HEMP built-for link: {component} has over {SEARCH_LIMIT} {suffix} files; the rest were not searched"
            );
        }
        files.sort();
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if outline_of(&text).is_ok_and(|outline| element_of(&outline, id, None).is_some()) {
                if let Some((_, relative)) = crate::roots::locate(std::slice::from_ref(root), &file) {
                    return Ok(found(relative));
                }
            }
        }
    }
    Err(LibError::new(format!(
        "{id} is not defined in the files of {}",
        root.label
    )))
}

/// The files under `dir` whose names end with `suffix`, at most `limit`: the walk stops there and answers true.
fn collect(dir: &Path, suffix: &str, limit: usize, into: &mut Vec<std::path::PathBuf>) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path);
            } else if path.to_string_lossy().ends_with(suffix) {
                if into.len() >= limit {
                    return true;
                }
                into.push(path);
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(link_built), link_built)?;
    registry.service_function(moqui_core::service_location!(unlink_built), unlink_built)
}

/// The design item of the `reference` parameter (`process/Reserve`, `data-statement/Party#d4kq2`, with or without its
/// component), and its set.
fn design_of(context: &Context, parameters: &Parameters) -> Result<(Set, String, Option<String>), LibError> {
    super::links::item_of(context, parameters)
}

// hemp: dev-aide:outline/DataStatements dev-aide:outline/ProcessOutlines dev-aide:outline/SystemInterfaces
// hemp: dev-aide:process/BuiltForLink
/// `link#HempBuilt`: a built-for link of `type` (implements, prototype, spec, code) from the design item `reference` to
/// `artifact` (an exact index id) or `file` (a code file of the component, with `line`, the line its tag goes above),
/// and its tag in the target, in one change set ([`link`]).
fn link_built(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = design_of(&context, parameters)?;
    let built = Built::of(parameters)?;
    let design = Design { set: &set, path, id };
    let line = text(parameters, "line")
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|line| *line > 0);
    link(
        &context,
        &design,
        &text(parameters, "type"),
        &built,
        line,
        &text(parameters, "hash"),
    )
}

/// `unlink#HempBuilt`: a built-for link taken out with its tag (left when its file is gone or locked), in one change
/// set ([`unlink`]).
fn unlink_built(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = design_of(&context, parameters)?;
    let built = Built::of(parameters)?;
    let design = Design { set: &set, path, id };
    unlink(
        &context,
        &design,
        &text(parameters, "type"),
        &built,
        &text(parameters, "hash"),
    )
}

#[cfg(test)]
#[path = "built_tests.rs"]
mod tests;
