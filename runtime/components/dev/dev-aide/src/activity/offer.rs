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

//! The activities Publish offers from what changed (plans/archive/Dev-HEMP.md §3.5, H21): for each changed hunk of a
//! file the index reads, the nearest artifact by line and the trace from it toward requirements to its activities (an
//! activity changed in a story file is its own); for a file the index has nothing of, its `hemp:` tags, or the
//! activities of a story file by line; and the files that gave none. Bounded: each artifact is traced once, at most
//! [`MAX_ARTIFACTS`] of them, each trace at most [`TRACE_LIMIT`] nodes, over at most [`MAX_FILES`] files.

// hemp: dev-aide:process/PublishSite
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use moqui_devkit::autodoc::source::DocIndex;
use moqui_devkit::hemp::trace::{trace_from, Toward};
use moqui_devkit::hemp::{Reference, HEMP_DIR};
use moqui_devkit::index::extract::ORIGIN_DERIVED;
use moqui_devkit::index::hemp::{is_doc_page, is_removed, tag_lines};
use moqui_devkit::index::ArtifactRow;
use moqui_lib::xml_edit::{self, OutlineNode};
use serde::Serialize;

/// The most changed files looked at.
pub(crate) const MAX_FILES: usize = 300;
/// The most artifacts traced, over every file.
pub(crate) const MAX_ARTIFACTS: usize = 60;
/// The most nodes of one trace.
pub(crate) const TRACE_LIMIT: usize = 200;
/// The most activities offered.
pub(crate) const MAX_OFFERED: usize = 50;
/// The most reasons kept for one activity.
const MAX_WHY: usize = 3;
/// How far up from the nearest artifact a trace that finds no activity goes (a form field, its form, the screen).
const MAX_UP: usize = 4;

/// The kind of an activity in the index.
const ACTIVITY: &str = "activity";
/// The kind of a story file in the index: a change to its title or description delivers no activity.
const STORY: &str = "story";

/// A changed file of a diff: its path in the root and the lines of its new side that changed (from 1, both ends in).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changed {
    pub path: String,
    pub ranges: Vec<(u32, u32)>,
    /// Every line: a new file, or one whose change has no hunk (a binary file, a mode).
    pub whole: bool,
    pub deleted: bool,
}

/// The files of `git diff -U0` with the ranges of their hunks on the new side; a hunk that only removes lines is the
/// line after which they were. A file with no hunk is whole when it is new or binary, and has no lines when only its
/// mode changed or it was deleted.
#[must_use]
pub(crate) fn parse_diff(out: &str) -> Vec<Changed> {
    let mut files: Vec<Changed> = Vec::new();
    // each file's: a change of mode, and a binary file
    let mut marks: Vec<(bool, bool)> = Vec::new();
    let mut old: Option<String> = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // the path from the header, until the +++ line names it (a change of mode alone has none)
            let path = rest.rfind(" b/").map(|at| unquote(&rest[at + 3..])).unwrap_or_default();
            files.push(Changed {
                path,
                ..Changed::default()
            });
            marks.push((false, false));
            old = None;
        } else if line.starts_with("deleted file mode ") {
            if let Some(file) = files.last_mut() {
                file.deleted = true;
            }
        } else if line.starts_with("old mode ") {
            if let Some(mark) = marks.last_mut() {
                mark.0 = true;
            }
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            if let Some(mark) = marks.last_mut() {
                mark.1 = true;
            }
        } else if let Some(rest) = line.strip_prefix("--- ") {
            old = (rest != "/dev/null").then(|| strip_side(rest));
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            let Some(file) = files.last_mut() else {
                continue;
            };
            if rest == "/dev/null" {
                file.deleted = true;
                if let Some(old) = old.take() {
                    file.path = old;
                }
            } else {
                file.path = strip_side(rest);
            }
        } else if let Some(rest) = line.strip_prefix("@@ ") {
            let Some(file) = files.last_mut() else {
                continue;
            };
            if let Some(range) = new_range(rest) {
                file.ranges.push(range);
            }
        }
    }
    for (file, (mode, binary)) in files.iter_mut().zip(marks) {
        file.whole = !file.deleted && file.ranges.is_empty() && (binary || !mode);
    }
    files.retain(|file| !file.path.is_empty());
    files
}

/// `a/path` or `b/path` of a `---`/`+++` line as the path, unquoted, without the tab git adds after a name with a
/// space.
fn strip_side(text: &str) -> String {
    let text = unquote(text.trim_end_matches('\t'));
    text.strip_prefix("a/")
        .or_else(|| text.strip_prefix("b/"))
        .unwrap_or(&text)
        .to_string()
}

/// A path git quoted (`"a\"b"`) without its quotes; any other as it is.
fn unquote(text: &str) -> String {
    match text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => text.to_string(),
    }
}

/// The new side of a hunk header's `-a,b +c,d @@`: lines `c` to `c + d - 1`, or `c` alone when `d` is 0.
fn new_range(header: &str) -> Option<(u32, u32)> {
    let new = header.split_whitespace().find_map(|part| part.strip_prefix('+'))?;
    let (start, count) = match new.split_once(',') {
        Some((start, count)) => (start.parse::<u32>().ok()?, count.parse::<u32>().ok()?),
        None => (new.parse::<u32>().ok()?, 1),
    };
    let start = start.max(1);
    Some((start, start.saturating_add(count.saturating_sub(1))))
}

/// A changed file as the offer reads it: its path in the root, its path on disk (as the index names it), its changed
/// lines, and the component it is in (for a story file the index has nothing of).
#[derive(Clone, Debug, Default)]
pub(crate) struct Input {
    pub changed: Changed,
    pub file: PathBuf,
    pub component: String,
    /// The component's directory in the root, `/` separated, empty when the root is the component.
    pub component_dir: String,
}

/// What the offer asks: the index for the traces, every artifact of a file with its items (in file order, empty when
/// the index has none), and a file's text.
pub(crate) struct Sources<'a> {
    pub index: &'a dyn DocIndex,
    pub of_file: &'a dyn Fn(&Path) -> Vec<ArtifactRow>,
    pub read: &'a dyn Fn(&Path) -> Option<String>,
}

/// Why an activity was offered: the changed file and line, and what led from it to the activity (an artifact's id, or
/// `hemp: <reference>` for a tag).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Why {
    pub path: String,
    pub line: u32,
    pub artifact: String,
}

/// An activity offered, with its sentence when known and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Offered {
    pub reference: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sentence: String,
    pub why: Vec<Why>,
}

/// The offer: the activities, the changed files that gave none, and whether a bound left some out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Offer {
    pub activities: Vec<Offered>,
    pub unmatched: Vec<String>,
    pub files: usize,
    pub truncated: bool,
}

impl Offer {
    fn add(&mut self, reference: &str, sentence: &str, why: Why) {
        if let Some(offered) = self
            .activities
            .iter_mut()
            .find(|offered| offered.reference == reference)
        {
            if offered.sentence.is_empty() {
                offered.sentence = sentence.to_string();
            }
            if offered.why.len() < MAX_WHY && !offered.why.contains(&why) {
                offered.why.push(why);
            }
        } else if self.activities.len() < MAX_OFFERED {
            self.activities.push(Offered {
                reference: reference.to_string(),
                sentence: sentence.to_string(),
                why: vec![why],
            });
        } else {
            self.truncated = true;
        }
    }
}

/// An activity a trace reached: its reference and sentence.
type Found = Vec<(String, String)>;

/// The offer from `inputs` over `sources`.
pub(crate) fn offer(inputs: &[Input], sources: &Sources<'_>) -> Offer {
    let mut out = Offer {
        files: inputs.len(),
        truncated: inputs.len() > MAX_FILES,
        ..Offer::default()
    };
    let mut traced: HashMap<String, Found> = HashMap::new();
    for input in inputs.iter().take(MAX_FILES) {
        // past the cap of traces no file is looked at: the offer says it is partial
        if traced.len() >= MAX_ARTIFACTS {
            out.truncated = true;
            break;
        }
        let gave = !input.changed.deleted && {
            let rows: Vec<ArtifactRow> = (sources.of_file)(&input.file)
                .into_iter()
                .filter(|row| row.origin != ORIGIN_DERIVED)
                .collect();
            if rows.is_empty() {
                from_text(input, sources, &mut traced, &mut out)
            } else {
                from_rows(input, &rows, sources, &mut traced, &mut out)
            }
        };
        if !gave {
            out.unmatched.push(input.changed.path.clone());
        }
    }
    out
}

/// The artifacts nearest the changed lines: for each range those in it, and the last at or above its start (the first
/// of the file when none is above); for a whole file its top-level ones and its activities. Each once.
pub(crate) fn nearest<'a>(rows: &'a [ArtifactRow], changed: &Changed) -> Vec<(&'a ArtifactRow, u32)> {
    let mut found: Vec<(&ArtifactRow, u32)> = Vec::new();
    let mut take = |row: &'a ArtifactRow, line: u32| {
        if !found.iter().any(|(have, _)| have.id == row.id) {
            found.push((row, line));
        }
    };
    if changed.whole {
        for row in rows.iter().filter(|row| row.parent.is_none() || row.kind == ACTIVITY) {
            take(row, row.line.max(1));
        }
        return found;
    }
    for &(start, end) in &changed.ranges {
        // the last in file order at or above the start: an item on the same line as its parent is the deeper one
        let above = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.line <= start)
            .max_by_key(|(at, row)| (row.line, *at))
            .map(|(_, row)| row);
        match above {
            Some(row) => take(row, start),
            None => {
                if let Some(row) = rows.iter().min_by_key(|row| row.line) {
                    take(row, start);
                }
            }
        }
        for row in rows.iter().filter(|row| row.line > start && row.line <= end) {
            take(row, row.line);
        }
    }
    found
}

/// The offer of a file the index reads: each nearest artifact, an activity as itself, anything else by its trace.
/// Whether it gave any activity.
fn from_rows(
    input: &Input,
    rows: &[ArtifactRow],
    sources: &Sources<'_>,
    traced: &mut HashMap<String, Found>,
    out: &mut Offer,
) -> bool {
    let mut gave = false;
    for (row, line) in nearest(rows, &input.changed) {
        let why = Why {
            path: input.changed.path.clone(),
            line,
            artifact: row.id.clone(),
        };
        if row.kind == ACTIVITY {
            if !is_removed(row) {
                out.add(&row.name, &row.summary, why);
                gave = true;
            }
            continue;
        }
        if row.kind == STORY || is_removed(row) {
            continue;
        }
        for (reference, sentence) in up_from(row, sources, traced, out) {
            out.add(&reference, &sentence, why.clone());
            gave = true;
        }
    }
    gave
}

/// The activities of the trace from `row` toward requirements, or from its parent's when it has none, up to
/// [`MAX_UP`] levels: a change to a form field delivers what its screen was built for when only the screen is tagged.
fn up_from(row: &ArtifactRow, sources: &Sources<'_>, traced: &mut HashMap<String, Found>, out: &mut Offer) -> Found {
    let mut current = row.clone();
    for _ in 0..=MAX_UP {
        let found = traced_activities(&current.id, sources, traced, out);
        if !found.is_empty() {
            return found;
        }
        let Some(parent) = current.parent.as_deref() else {
            break;
        };
        if traced.len() >= MAX_ARTIFACTS {
            out.truncated = true;
            break;
        }
        match sources.index.describe(parent) {
            Ok(Some(parent)) => current = parent,
            _ => break,
        }
    }
    Vec::new()
}

/// The activities the trace from `start` toward requirements reaches, each trace once (and none past
/// [`MAX_ARTIFACTS`]).
fn traced_activities(
    start: &str,
    sources: &Sources<'_>,
    traced: &mut HashMap<String, Found>,
    out: &mut Offer,
) -> Found {
    if let Some(found) = traced.get(start) {
        return found.clone();
    }
    if traced.len() >= MAX_ARTIFACTS {
        out.truncated = true;
        return Vec::new();
    }
    let found: Found = match trace_from(sources.index, &[start], Toward::Requirements, TRACE_LIMIT) {
        Ok(Some(trace)) => {
            if trace.truncated {
                out.truncated = true;
            }
            trace
                .nodes
                .iter()
                .filter(|node| node.kind == ACTIVITY && !node.removed)
                .map(|node| (node.name.clone(), node.summary.clone()))
                .collect()
        }
        Ok(None) => Vec::new(),
        Err(err) => {
            tracing::error!("Publish's activities: the trace from {start} failed: {err}");
            Vec::new()
        }
    };
    traced.insert(start.to_string(), found.clone());
    found
}

/// The offer of a file the index has nothing of (a new file not read yet, a worktree's, one it does not read): a story
/// file's activities by line, else the `hemp:` tags nearest the changed lines ([`nearest_tags`]), an activity's as
/// itself and any other by its trace.
fn from_text(input: &Input, sources: &Sources<'_>, traced: &mut HashMap<String, Found>, out: &mut Offer) -> bool {
    let Some(text) = (sources.read)(&input.file) else {
        return false;
    };
    let mut gave = false;
    if let Some(story) = story_name(input) {
        let Ok(outline) = xml_edit::outline(&text) else {
            return false;
        };
        let rows = story_activities(&outline, &input.component, &story);
        for (row, line) in nearest(&rows, &input.changed) {
            if row.kind == ACTIVITY {
                let why = Why {
                    path: input.changed.path.clone(),
                    line,
                    artifact: format!("{ACTIVITY}:{}", row.name),
                };
                out.add(&row.name, &row.summary, why);
                gave = true;
            }
        }
        return gave;
    }
    if !has_tags(input) {
        return false;
    }
    for (line, references) in nearest_tags(tag_lines(&input.changed.path, &text), &input.changed) {
        for reference in references {
            let written = reference.to_string();
            let why = Why {
                path: input.changed.path.clone(),
                line,
                artifact: format!("hemp: {written}"),
            };
            if is_activity(&reference) {
                out.add(&written, "", why);
                gave = true;
                continue;
            }
            for (activity, sentence) in traced_activities(&written, sources, traced, out) {
                out.add(&activity, &sentence, why.clone());
                gave = true;
            }
        }
    }
    gave
}

/// The tags of a file nearest its changed lines: for each range the last tag at or above its start and those in it; for
/// a whole file every tag. A change above the first tag has none. Each tag line once, in file order.
pub(crate) fn nearest_tags<T>(tags: Vec<(u32, T)>, changed: &Changed) -> Vec<(u32, T)> {
    if changed.whole {
        return tags;
    }
    let lines: Vec<u32> = tags.iter().map(|(line, _)| *line).collect();
    let mut keep = vec![false; tags.len()];
    for &(start, end) in &changed.ranges {
        if let Some(at) = lines.iter().rposition(|line| *line <= start) {
            keep[at] = true;
        }
        for (at, line) in lines.iter().enumerate() {
            if *line > start && *line <= end {
                keep[at] = true;
            }
        }
    }
    tags.into_iter()
        .zip(keep)
        .filter_map(|(tag, kept)| kept.then_some(tag))
        .collect()
}

/// Whether `reference` names an activity: an item of a story file.
fn is_activity(reference: &Reference) -> bool {
    reference.component.is_some() && reference.dir() == Some("story") && reference.id.is_some()
}

/// The story's name when the input is a story file of its component's `hemp/` (`hemp/story/FulfilOrder.xml`).
fn story_name(input: &Input) -> Option<String> {
    let name = in_component(input)?
        .strip_prefix(HEMP_DIR)?
        .strip_prefix("/story/")?
        .strip_suffix(".xml")?;
    (!name.is_empty()).then(|| name.to_string())
}

/// The input's path in its component, `None` for a file of none.
fn in_component(input: &Input) -> Option<&str> {
    let path = input.changed.path.as_str();
    if input.component.is_empty() {
        None
    } else if input.component_dir.is_empty() {
        Some(path)
    } else {
        path.strip_prefix(&input.component_dir)?.strip_prefix('/')
    }
}

/// Whether the index reads the tags of the input's kind of file: of the Markdown files only a component's pages.
fn has_tags(input: &Input) -> bool {
    !input.changed.path.ends_with(".md") || in_component(input).is_some_and(is_doc_page)
}

/// The story file's activities, a row for the story and one for each live activity (any depth, an alternate flow's
/// too), with their lines, as the index would have them.
fn story_activities(outline: &OutlineNode, component: &str, story: &str) -> Vec<ArtifactRow> {
    let file = format!("{component}:story/{story}");
    let mut rows = vec![row(
        format!("{STORY}:{file}"),
        STORY,
        file.clone(),
        outline.line,
        String::new(),
        None,
    )];
    let mut stack: Vec<&OutlineNode> = outline.children.iter().rev().collect();
    while let Some(node) = stack.pop() {
        stack.extend(node.children.iter().rev());
        if node.name != ACTIVITY || node.attr("removed") == Some("true") {
            continue;
        }
        let Some(id) = node.attr("id") else {
            continue;
        };
        let sentence = sentence_of(node);
        rows.push(row(
            format!("{ACTIVITY}:{file}#{id}"),
            ACTIVITY,
            format!("{file}#{id}"),
            node.line,
            sentence,
            Some(format!("{STORY}:{file}")),
        ));
    }
    rows
}

/// An activity's sentence as the index writes it: its condition, its actors and its action (`Packer packs it`).
fn sentence_of(node: &OutlineNode) -> String {
    let text = |name: &str| {
        node.children
            .iter()
            .find(|child| child.name == name)
            .and_then(|child| child.text.clone())
            .unwrap_or_default()
    };
    let actors: Vec<&str> = node
        .attr("actors")
        .unwrap_or_default()
        .split_whitespace()
        .map(|actor| actor.rsplit(':').next().unwrap_or(actor))
        .collect();
    let actors = match actors.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let condition = text("condition");
    let condition = condition.trim_end_matches([',', '.']);
    let action = text("action");
    let parts = [actors.as_str(), action.trim_end_matches('.')].join(" ");
    let sentence = if condition.is_empty() {
        parts.trim().to_string()
    } else {
        format!("{condition}, {}", parts.trim())
    };
    if sentence.is_empty() {
        sentence
    } else {
        format!("{sentence}.")
    }
}

/// A row of a story file read here, as the index would make it.
fn row(id: String, kind: &str, name: String, line: usize, summary: String, parent: Option<String>) -> ArtifactRow {
    ArtifactRow {
        id,
        kind: kind.to_string(),
        short_name: name.clone(),
        name,
        component: String::new(),
        path: String::new(),
        line: u32::try_from(line).unwrap_or(1),
        column: 1,
        summary,
        parent,
        origin: String::new(),
        marks: String::new(),
    }
}

#[cfg(test)]
#[path = "offer_tests.rs"]
mod tests;
