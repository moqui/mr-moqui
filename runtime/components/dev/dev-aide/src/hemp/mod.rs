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

//! `org.moqui.devaide.HempServices`: the requirements work of plans/Dev-HEMP.md (P2, §5) over a component's `hemp/`
//! set. Reading a set ([`read`]), ids ([`ids`], §3.2), the story editor's operations ([`story`], H4, H34), the other
//! files' ([`items`]), links ([`links`], §3.3), the activity clipboard ([`clipboard`]), Rename and Move ([`rename`]),
//! the derived state of an activity ([`state`], §3.6, P3), the Existing System's overlaps and gaps ([`analysis`],
//! §7.1, P3), User Interface Design's Screen Outlines with Create screen and the Screen Flow ([`outline`], §7.2, P4),
//! and Technical Design (P4): a built-for link with its tag in one change set ([`built`], §3.4), the Data Statements
//! with Add to data model ([`statements`], §7.3), the Data Mapping ([`mapping`]), and the Process Outlines and System
//! Interfaces ([`process`], §7.4); the design items that name an implementation artifact, "Designed by" ([`designed`],
//! §6, P4); and Review (P5, §7.5): the Implementation Review's rounds and marks ([`review`]) and the High Level Test
//! Scenarios with Save as spec ([`scenario`]). A link to an activity keeps what the activity said ([`pins`]), and one
//! whose activity says something else now is marked, shown beside what it said, and confirmed ([`changed`]). And in
//! `org.moqui.devaide.HempArtifactServices` the last artifacts of the book's diagram (H38): the Graphic Design
//! ([`graphic`]), the Deployment and Migration Plan ([`deployment`]), both files of items under heads ([`sections`]),
//! and the End User Documentation ([`documentation`]), the pages of a component's `docs/`.
//!
//! Every service asks the tier first (§5): reading needs View; writing needs Extend for a site component, and the
//! Full tier with upstream editing on for any other ([`Context::may_write`]). A write is one operation per submit: the
//! service reads the file, applies the operation through the lossless XML layer and saves it through the save pipeline
//! ([`crate::workspace::save_text`]), so the audit, the lock, the problems and the reload log are the ones every save
//! has. An operation over several files is one change set ([`changes`]): every file is checked before any is written,
//! and a failure midway puts back the files written before it. The files are read directly (a worktree root is never
//! indexed); the index is used only for what it alone knows, the tags in implementation files.

mod analysis;
pub(crate) mod built;
pub(crate) mod changed;
pub(crate) mod changes;
mod clipboard;
mod deployment;
pub(crate) mod designed;
mod documentation;
mod earlier;
mod graphic;
mod ids;
mod items;
mod links;
mod mapping;
pub(crate) mod outline;
pub(crate) mod pins;
pub(crate) mod present;
mod process;
mod read;
mod rename;
mod review;
mod scenario;
mod sections;
pub(crate) mod state;
mod statements;
mod story;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use moqui_core::context::Error;
use moqui_core::native::{NativeRegistry, Parameters};
use moqui_devkit::hemp::{registry, Reference, HEMP_DIR};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{self, Op, OutlineNode};

use crate::roots::{Root, RootKind};
use crate::workspace::{text, Context};

// hemp: dev-aide:process/ChangeSetCommit
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    read::register(registry)?;
    story::register(registry)?;
    items::register(registry)?;
    links::register(registry)?;
    clipboard::register(registry)?;
    rename::register(registry)?;
    analysis::register(registry)?;
    built::register(registry)?;
    statements::register(registry)?;
    mapping::register(registry)?;
    process::register(registry)?;
    review::register(registry)?;
    scenario::register(registry)?;
    outline::register(registry)?;
    designed::register(registry)?;
    changed::register(registry)?;
    graphic::register(registry)?;
    deployment::register(registry)?;
    documentation::register(registry)
}

/// A component's HEMP set: the component, the root it is in and its directory there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Set {
    pub component: String,
    pub root_id: String,
    pub root_path: PathBuf,
    /// The component's directory in the root, `/` separated; empty when the root is the component.
    pub dir: String,
    /// A site component (D17).
    pub site: bool,
    /// The instance's own work: a site component, or one in a root developed here (not upstream).
    pub own: bool,
    /// Its files are in the server's artifact index: a loaded component of a root that is no worktree.
    pub indexed: bool,
    /// It has a `hemp/` directory.
    pub has_hemp: bool,
}

impl Set {
    /// The path in the root of `path` under the set's `hemp/` (`story/FulfilOrder.xml`); `hemp/` itself for "".
    pub(crate) fn relative(&self, path: &str) -> String {
        let hemp = if self.dir.is_empty() {
            HEMP_DIR.to_string()
        } else {
            format!("{}/{HEMP_DIR}", self.dir)
        };
        if path.is_empty() {
            hemp
        } else {
            format!("{hemp}/{path}")
        }
    }

    pub(crate) fn hemp_dir(&self) -> PathBuf {
        self.root_path.join(self.relative(""))
    }

    pub(crate) fn component_dir(&self) -> PathBuf {
        if self.dir.is_empty() {
            self.root_path.clone()
        } else {
            self.root_path.join(&self.dir)
        }
    }
}

/// Every component that has a `hemp/` set, and every site component or one developed here (where a set may be
/// started), in the roots'
/// order: each loaded component, and in a plain root with no loaded component (an unloaded checkout, a test fixture)
/// the root itself or a directory of it that holds `hemp/`, named for its directory.
pub(crate) fn sets(context: &Context) -> Vec<Set> {
    let mut found = Vec::new();
    for root in &context.roots {
        if root.hosted_branch.is_some() || root.kind == RootKind::Hosted {
            continue;
        }
        if root.components.is_empty() {
            found.extend(unloaded_sets(root));
            continue;
        }
        for component in &root.components {
            let mut set = Set {
                component: component.name.clone(),
                root_id: root.id.clone(),
                root_path: root.path.clone(),
                dir: component.path.clone(),
                site: component.site,
                own: component.site || root.developed,
                indexed: root.worktree_of.is_none(),
                has_hemp: false,
            };
            set.has_hemp = set.hemp_dir().is_dir();
            if set.has_hemp || set.own {
                found.push(set);
            }
        }
    }
    found
}

/// The sets of a plain root with no loaded component: the root itself when it holds `hemp/`, else each directory of
/// it that does, named for its directory.
fn unloaded_sets(root: &Root) -> Vec<Set> {
    let make = |name: String, dir: String| Set {
        component: name,
        root_id: root.id.clone(),
        root_path: root.path.clone(),
        dir,
        site: false,
        own: root.developed,
        indexed: false,
        has_hemp: true,
    };
    if root.path.join(HEMP_DIR).is_dir() {
        let name = root
            .path
            .file_name()
            .map_or_else(|| root.id.clone(), |name| name.to_string_lossy().into_owned());
        return vec![make(name, String::new())];
    }
    let Ok(entries) = std::fs::read_dir(&root.path) else {
        return Vec::new();
    };
    let mut found: Vec<Set> = entries
        .flatten()
        .filter(|entry| entry.path().join(HEMP_DIR).is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .map(|name| make(name.clone(), name))
        .collect();
    found.sort_by(|a, b| a.component.cmp(&b.component));
    found
}

/// The sets a reference from `of` reaches (its own root's first, so a worktree's component stands for the loaded one
/// of its name), each component once, only those with a `hemp/` set.
pub(crate) fn scope(context: &Context, of: &Set) -> Vec<Set> {
    let all = sets(context);
    let mut seen = HashSet::new();
    let mut scope = Vec::new();
    let own = all.iter().filter(|set| set.root_id == of.root_id);
    let loaded = all.iter().filter(|set| set.root_id != of.root_id && set.indexed);
    for set in own.chain(loaded) {
        if set.has_hemp && seen.insert(set.component.clone()) {
            scope.push(set.clone());
        }
    }
    scope
}

/// The set of `component` (the default site component when empty), in `root_id` when given, else a loaded one.
///
/// # Errors
///
/// Returns an error when there is no such component.
pub(crate) fn find_set(context: &Context, component: &str, root_id: &str) -> Result<Set, LibError> {
    let component = if component.is_empty() {
        context
            .settings
            .default_site()
            .ok_or_else(|| LibError::new("name the component: there is no site component"))?
            .to_string()
    } else {
        component.to_string()
    };
    let all = sets(context);
    let mut matching = all.iter().filter(|set| set.component == component);
    let found = if root_id.is_empty() {
        let candidates: Vec<&Set> = matching.collect();
        candidates
            .iter()
            .find(|set| set.indexed)
            .or_else(|| candidates.first())
            .copied()
    } else {
        matching.find(|set| set.root_id == root_id)
    };
    if let Some(set) = found {
        return Ok(set.clone());
    }
    // a loaded component with no set yet and not a site's: a set may be started there by one who may write it
    for root in &context.roots {
        if !root_id.is_empty() && root.id != root_id {
            continue;
        }
        if let Some(loaded) = root.components.iter().find(|loaded| loaded.name == component) {
            let set = Set {
                component: component.clone(),
                root_id: root.id.clone(),
                root_path: root.path.clone(),
                dir: loaded.path.clone(),
                site: loaded.site,
                own: loaded.site || root.developed,
                indexed: root.worktree_of.is_none(),
                has_hemp: false,
            };
            return Ok(set);
        }
    }
    Err(LibError::new(format!("no component {component} with a HEMP set")))
}

/// The set of the service's `component` and `rootId` parameters.
pub(crate) fn set_of(context: &Context, parameters: &Parameters) -> Result<Set, LibError> {
    find_set(context, &text(parameters, "component"), &text(parameters, "rootId"))
}

/// Why the current user may not write the set's files, or `None` when they may (the upstream lock, D17).
pub(crate) fn read_only_reason(context: &Context, set: &Set) -> Option<String> {
    let root = context.root(&set.root_id).ok()?;
    context
        .may_write(root, &set.relative(""))
        .err()
        .map(|err| err.to_string())
}

/// A file as read: its text and the hash of its bytes, which a save checks.
#[derive(Clone, Debug)]
pub(crate) struct Loaded {
    pub text: String,
    pub hash: String,
}

/// The file at `relative` in the root of `set` (the root's path), or `None` when it is not there.
pub(crate) fn read_relative(context: &Context, root_id: &str, relative: &str) -> Result<Option<Loaded>, LibError> {
    let root = context.root(root_id)?;
    let resolved = context.resolve(root, relative)?;
    match std::fs::read(&resolved.path) {
        Ok(bytes) => {
            // never rewritten lossily: a file that is not UTF-8 text is refused, not read with replacements
            let text =
                String::from_utf8(bytes.clone()).map_err(|_| LibError::new(format!("{relative} is not UTF-8 text")))?;
            Ok(Some(Loaded {
                hash: crate::workspace::sha256(&bytes),
                text: text.trim_start_matches('\u{feff}').to_string(),
            }))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(LibError::new(format!("{relative}: {err}"))),
    }
}

/// Refuse a write to `loaded` (the file `what`) when the parameter `name` (the hash the screen read it at) is given
/// and the file changed since: an operation names rows as the screen showed them, so it never applies to a newer text.
pub(crate) fn check_hash(parameters: &Parameters, name: &str, loaded: &Loaded, what: &str) -> Result<(), LibError> {
    check_read(&text(parameters, name), loaded, what)
}

/// [`check_hash`] of a hash given as `read_at` (empty: not checked).
pub(crate) fn check_read(read_at: &str, loaded: &Loaded, what: &str) -> Result<(), LibError> {
    if !read_at.trim().is_empty() && read_at.trim() != loaded.hash {
        return Err(LibError::new(format!("{what} changed since it was read; reload")));
    }
    Ok(())
}

/// The set's file at `path` under `hemp/`, or `None`.
pub(crate) fn read_file(context: &Context, set: &Set, path: &str) -> Result<Option<Loaded>, LibError> {
    read_relative(context, &set.root_id, &set.relative(path))
}

/// The set's file at `path` under `hemp/`.
///
/// # Errors
///
/// Returns an error naming it when it is not there.
pub(crate) fn require_file(context: &Context, set: &Set, path: &str) -> Result<Loaded, LibError> {
    read_file(context, set, path)?
        .ok_or_else(|| LibError::new(format!("{}:{} is not there", set.component, file_ref(path))))
}

/// The paths under the set's `hemp/` of its files of every kind, sorted: XML files and boards, never `supporting/` or
/// an image.
pub(crate) fn hemp_files(set: &Set) -> Vec<String> {
    let dir = set.hemp_dir();
    let mut found = Vec::new();
    let mut stack = vec![(dir, String::new())];
    while let Some((at, relative)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                // a kind's directory only: `story/`, never `story/sub/` or `supporting/`
                if relative.is_empty() && !registry::UNREAD_DIRS.contains(&name.as_str()) {
                    stack.push((entry.path(), path));
                }
            } else if registry::file_of_path(&path).is_some() {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The files of a directory kind under `hemp/` (`story`), by name without `.xml`, sorted.
pub(crate) fn names_in(set: &Set, dir: &str) -> Vec<String> {
    hemp_files(set)
        .into_iter()
        .filter_map(|path| {
            path.strip_prefix(&format!("{dir}/"))
                .and_then(|name| name.strip_suffix(".xml"))
                .map(str::to_string)
        })
        .collect()
}

/// A path under `hemp/` (`story/FulfilOrder.xml`) as a file reference's path (`story/FulfilOrder`).
pub(crate) fn file_ref(path: &str) -> &str {
    path.strip_suffix(".xml").unwrap_or(path)
}

/// A story's path under `hemp/` from a name, a reference's path or a path (`FulfilOrder`, `story/FulfilOrder`,
/// `story/FulfilOrder.xml`).
pub(crate) fn story_path(name: &str) -> Result<String, LibError> {
    let name = name.trim();
    let name = name.strip_suffix(".xml").unwrap_or(name);
    let name = name.strip_prefix("story/").unwrap_or(name);
    if !valid_name(name) {
        return Err(LibError::new(format!(
            "{name} is no story name: letters, digits, - and _"
        )));
    }
    Ok(format!("story/{name}.xml"))
}

/// Whether `name` may be a HEMP file's name: letters, digits, `-` and `_`, starting with a letter or digit.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
}

/// Why `name` may not be a Screen Outline's name, or `None`: one ending in `-` and digits (`Pack-2`) would be read as a
/// numbered state of the outline before it, whose images and layout sketches are named so (`Pack-2.png` beside
/// `Pack.xml`, H20, H25).
pub(crate) fn outline_name_refusal(name: &str) -> Option<String> {
    image_name_refusal(name, "outline")
}

/// [`outline_name_refusal`] for a file that is a `what` (`graphic design`), with images beside it.
pub(crate) fn image_name_refusal(name: &str, what: &str) -> Option<String> {
    let (stem, number) = name.rsplit_once('-')?;
    (!stem.is_empty() && !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())).then(|| {
        format!(
            "{name} is no {what} name: one ending in - and a number is read as another state of {stem}, \
             as its images are named ({stem}-{number}.png)"
        )
    })
}

/// A file's name from its title, as a story's file name is (§3.2): its words with their first letters upper case,
/// every other character left out (`Fulfil order` is `FulfilOrder`).
pub(crate) fn name_of_title(title: &str) -> String {
    title
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// Text: the XML of a HEMP file through the lossless layer.

/// The outline of a HEMP file's text.
pub(crate) fn outline_of(text: &str) -> Result<OutlineNode, LibError> {
    xml_edit::outline(text)
}

/// `ops` applied to `text`, in order.
pub(crate) fn apply(text: &str, ops: &[Op]) -> Result<String, LibError> {
    Ok(xml_edit::apply(text, ops)?.text)
}

/// The element of `id` (an `id` attribute) anywhere under `node`, depth first.
pub(crate) fn find_id<'a>(node: &'a OutlineNode, id: &str) -> Option<&'a OutlineNode> {
    if node.attr("id") == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|child| find_id(child, id))
}

/// The element at `path` under `root`.
pub(crate) fn at_path<'a>(root: &'a OutlineNode, path: &[usize]) -> Option<&'a OutlineNode> {
    let mut at = root;
    for index in path {
        at = at.children.get(*index)?;
    }
    Some(at)
}

/// The text of `node`'s first child named `name`, its whitespace made single spaces; empty when it has none.
pub(crate) fn child_text(node: &OutlineNode, name: &str) -> String {
    node.children
        .iter()
        .find(|child| child.name == name)
        .and_then(|child| child.text.as_deref())
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// Whether `node`'s child `name` says `value` already, as the file has it or as a screen shows it ([`child_text`]): a save
/// that sends it back leaves the file's own line breaks and its CDATA as they are. A value with other line breaks than
/// the file's is a change.
pub(crate) fn says_already(node: &OutlineNode, name: &str, value: &str) -> bool {
    let value = value.trim();
    child(node, name).is_some_and(|child| child.text.as_deref() == Some(value)) || child_text(node, name) == value
}

/// Sentences joined into one line, as `joinSentences` in `HempScreens.js` does: a sentence that ends with its own stop
/// (`.`, `!`, `?`) is followed by a space, any other text by "; ", and empty ones are skipped, so that a list of
/// activity sentences never reads "budgets.; Business Analyst ...".
pub(crate) fn join_sentences<S: AsRef<str>>(texts: impl IntoIterator<Item = S>) -> String {
    let mut out = String::new();
    for text in texts {
        let text = text.as_ref().trim();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(if out.ends_with(['.', '!', '?']) { " " } else { "; " });
        }
        out.push_str(text);
    }
    out
}

/// The first child of `node` named `name`.
pub(crate) fn child<'a>(node: &'a OutlineNode, name: &str) -> Option<&'a OutlineNode> {
    node.children.iter().find(|child| child.name == name)
}

/// `value` as an attribute's text in double quotes.
pub(crate) fn attr(value: &str) -> String {
    crate::workspace::xml_attr(value).replace('>', "&gt;")
}

/// `value` as an element's text.
pub(crate) fn esc(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The text of the element at `path` (from its `<` to its end), with the indent of its first line taken off the lines
/// after it, for putting it elsewhere.
pub(crate) fn element_xml(text: &str, path: &[usize]) -> Result<String, LibError> {
    let doc = xml_edit::Doc::parse(text)?;
    let mut at = doc
        .root()
        .ok_or_else(|| LibError::new("the text has no root element"))?;
    for index in path {
        at = doc
            .elements(at)
            .nth(*index)
            .ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    }
    let span = doc.nodes[at].span.clone();
    let line_start = text[..span.start].rfind('\n').map_or(0, |found| found + 1);
    let indent: String = text[line_start..span.start]
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();
    let body = &text[span];
    if indent.is_empty() {
        return Ok(body.to_string());
    }
    Ok(body
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            if index == 0 {
                line
            } else {
                line.strip_prefix(indent.as_str()).unwrap_or(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The ids a new item of the file `path` (under the set's `hemp/`) may not take: those written in it (`outline`), and
/// for an indexed set those the index's aliases name in it, the items moved out of it whose old links still resolve
/// through their `was` (§3.2). An index that does not read leaves only the written ones.
pub(crate) fn taken_ids(context: &Context, set: &Set, path: &str, outline: &OutlineNode) -> HashSet<String> {
    let mut taken = ids_of(outline);
    if !set.indexed || !moqui_devkit::index::is_built(&context.factory) {
        return taken;
    }
    let prefix = format!("{}:{}#", set.component, file_ref(path));
    let rows = context.facade.find("moqui.devtools.DevArtifact").and_then(|find| {
        find.condition(moqui_core::entity::Condition::like(
            "marks",
            // a `_` in a name matches any character: the tokens are compared exactly below
            Value::string(format!("%{prefix}%")),
        ))
        .select_field("marks")
        .list()
    });
    match rows {
        Ok(rows) => {
            for row in rows.iter() {
                let marks = row
                    .get("marks")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default();
                for token in marks.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';') {
                    if let Some(id) = token.strip_prefix(&prefix) {
                        let id: String = id.chars().take_while(|ch| ch.is_ascii_alphanumeric()).collect();
                        if !id.is_empty() {
                            taken.insert(id);
                        }
                    }
                }
            }
        }
        Err(err) => tracing::error!("HEMP ids: the index's aliases of {prefix} were not read: {err}"),
    }
    taken
}

/// The ids written in a file's text: every `id` attribute.
pub(crate) fn ids_of(node: &OutlineNode) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        if let Some(id) = at.attr("id") {
            found.insert(id.to_string());
        }
        stack.extend(at.children.iter());
    }
    found
}

/// A reference written in a file of `component`, read with its component (`story/X#a1` in `my-site` is
/// `my-site:story/X#a1`).
pub(crate) fn qualified(written: &str, component: &str) -> Option<Reference> {
    Reference::parse(written).map(|reference| reference.qualified(component))
}

/// How a file of `component` writes `reference`: without the component when it is that component's (§3.1).
pub(crate) fn written(reference: &Reference, component: &str) -> String {
    if reference.component.as_deref() == Some(component) {
        Reference {
            component: None,
            ..reference.clone()
        }
        .to_string()
    } else {
        reference.to_string()
    }
}

/// A list parameter: a list, its JSON text, or text separated by commas or whitespace.
pub(crate) fn list(parameters: &Parameters, name: &str) -> Vec<String> {
    match parameters.get(name) {
        Some(Value::List(items)) => items
            .iter()
            .map(moqui_lib::object::to_plain_string)
            .filter(|item| !item.trim().is_empty())
            .map(|item| item.trim().to_string())
            .collect(),
        Some(value) => {
            let raw = moqui_lib::object::to_plain_string(value);
            let raw = raw.trim();
            if raw.starts_with('[') {
                if let Ok(items) = serde_json::from_str::<Vec<String>>(raw) {
                    return items.into_iter().filter(|item| !item.trim().is_empty()).collect();
                }
            }
            raw.split(|ch: char| ch == ',' || ch.is_whitespace())
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        }
        None => Vec::new(),
    }
}

/// Whether the parameter `name` was given (a form's empty field included), so an update sets or clears only what it
/// was given.
pub(crate) fn given(parameters: &Parameters, name: &str) -> bool {
    parameters.get(name).is_some_and(|value| !matches!(value, Value::Null))
}

/// `value` for a url's query: every byte but the unreserved characters and `/` percent-encoded.
pub(crate) fn query_value(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Whether `path` is in a `hemp/` directory of one of `sets`.
pub(crate) fn in_hemp_dir(sets: &[Set], path: &Path) -> bool {
    sets.iter().any(|set| path.starts_with(set.hemp_dir()))
}

#[cfg(test)]
mod tests;
