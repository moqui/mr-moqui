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

//! The comments of an XML text by the element they belong to, as they sit in the file: the comments before an element
//! (after its previous sibling), a comment that starts on the line an element ends on, and the comments after an
//! element's last child. The System › Conf screens show the default conf's comments beside its settings this way
//! (docs/tools/Component-Deploy.md, "Viewing and editing the conf").
//!
//! The comments directly before an element are its leading ones ([`leading`]), which the layer's remove and move
//! carry with it, and among them its HEMP tag ([`tag`], plans/Dev-HEMP.md §3.4), which `set-tag` and `remove-tag`
//! write.

use serde::Serialize;

use super::tokenize::{Doc, Kind};
use crate::error::Error;

/// The comments of one element.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ElementComments {
    /// The 1-based line of the element's `<`.
    pub line: usize,
    /// The comments between the previous sibling element (or the parent's start tag) and the element.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// A comment that starts on the line the element ends on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// The comments after the element's last child element.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trailing: Vec<String>,
}

impl ElementComments {
    fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty() && self.trailing.is_empty()
    }
}

/// The comments of `text` by element, in document order, for the elements that have any. The comments before the root
/// element are the root's.
///
/// # Errors
///
/// When `text` does not scan ([`Doc::parse`]).
pub fn element_comments(text: &str) -> Result<Vec<ElementComments>, Error> {
    let doc = Doc::parse(text)?;
    let lines = LineIndex::new(text);
    let mut out: Vec<ElementComments> = vec![ElementComments::default(); doc.nodes.len()];
    for (index, node) in doc.nodes.iter().enumerate() {
        if !matches!(node.kind, Kind::Element | Kind::Document) {
            continue;
        }
        let mut pending: Vec<String> = Vec::new();
        let mut previous: Option<usize> = None;
        for &child in &node.children {
            let child_node = &doc.nodes[child];
            match child_node.kind {
                Kind::Comment => {
                    let comment = comment_text(doc.slice(&child_node.span));
                    let ends_on_same_line = previous.is_some_and(|prev| {
                        let end = doc.nodes[prev].span.end.saturating_sub(1);
                        lines.line(end) == lines.line(child_node.span.start)
                    });
                    match previous {
                        Some(prev) if ends_on_same_line && pending.is_empty() => out[prev].after.push(comment),
                        _ => pending.push(comment),
                    }
                }
                Kind::Element => {
                    out[child].before.append(&mut pending);
                    previous = Some(child);
                }
                _ => {}
            }
        }
        if node.kind == Kind::Element {
            out[index].trailing.append(&mut pending);
        }
    }
    let mut found = Vec::new();
    for (index, mut comments) in out.into_iter().enumerate() {
        if doc.nodes[index].kind != Kind::Element || comments.is_empty() {
            continue;
        }
        comments.line = lines.line(doc.nodes[index].span.start);
        found.push(comments);
    }
    Ok(found)
}

/// The comments that lead element `element`, first to last, which the layer's operations treat as part of it (a
/// removed or moved element takes them along; an insert before it goes above them): each comment directly before the
/// next one or the element, with nothing between but whitespace holding at most one line break, and starting its own
/// line. So a blank line, text or any other node ends them, and a comment on the line its previous sibling ends on is
/// that sibling's (as [`element_comments`] reads it), not the next element's. The root element's are those before it
/// in the prolog.
#[must_use]
pub fn leading(doc: &Doc<'_>, element: usize) -> Vec<usize> {
    let Some(parent) = doc.nodes[element].parent else {
        return Vec::new();
    };
    let siblings = &doc.nodes[parent].children;
    let Some(mut at) = siblings.iter().position(|child| *child == element) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    while at > 0 {
        let mut previous = siblings[at - 1];
        if doc.nodes[previous].kind == Kind::Text {
            let gap = doc.slice(&doc.nodes[previous].span);
            if !gap.trim().is_empty() || gap.matches('\n').count() > 1 || at < 2 {
                break;
            }
            at -= 1;
            previous = siblings[at - 1];
        }
        let node = &doc.nodes[previous];
        if node.kind != Kind::Comment || !starts_line(doc.text, node.span.start) {
            break;
        }
        found.push(previous);
        at -= 1;
    }
    found.reverse();
    found
}

/// Where element `element` starts with its leading comments ([`leading`]).
#[must_use]
pub fn leading_start(doc: &Doc<'_>, element: usize) -> usize {
    leading(doc, element)
        .first()
        .map_or(doc.nodes[element].span.start, |comment| doc.nodes[*comment].span.start)
}

/// The prefix of a HEMP tag's text (plans/Dev-HEMP.md §3.4): a comment that is `hemp:` and one or more references.
pub const TAG_PREFIX: &str = "hemp:";

/// The leading comment of `element` that is its HEMP tag, the nearest the element when there are two.
#[must_use]
pub fn tag(doc: &Doc<'_>, element: usize) -> Option<usize> {
    leading(doc, element)
        .into_iter()
        .rev()
        .find(|comment| comment_text(doc.slice(&doc.nodes[*comment].span)).starts_with(TAG_PREFIX))
}

/// The references of `element`'s HEMP tag as written, or `None` when it has none.
#[must_use]
pub fn tag_refs(doc: &Doc<'_>, element: usize) -> Option<Vec<String>> {
    let comment = tag(doc, element)?;
    let text = comment_text(doc.slice(&doc.nodes[comment].span));
    Some(
        text[TAG_PREFIX.len()..]
            .split(|ch: char| ch.is_whitespace() || ch == ',')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Whether only whitespace is before byte `at` on its line.
fn starts_line(text: &str, at: usize) -> bool {
    let start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    text[start..at].trim().is_empty()
}

/// The text of a comment, `<!--` and `-->` taken off, its lines without their common indentation, trimmed.
fn comment_text(comment: &str) -> String {
    let inner = comment
        .strip_prefix("<!--")
        .and_then(|rest| rest.strip_suffix("-->"))
        .unwrap_or(comment);
    let lines: Vec<&str> = inner.lines().collect();
    // the first line follows `<!--`; the others are indented in the file
    let indent = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut text = String::new();
    for (at, line) in lines.iter().enumerate() {
        let line = if at == 0 {
            line.trim()
        } else {
            line.get(indent..).unwrap_or_else(|| line.trim_start()).trim_end()
        };
        if at > 0 {
            text.push('\n');
        }
        text.push_str(line);
    }
    text.trim().to_string()
}

/// The byte offsets where the lines of a text start, to find a line by offset.
struct LineIndex(Vec<usize>);

impl LineIndex {
    fn new(text: &str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        Self(starts)
    }

    /// The 1-based line of byte `at`.
    fn line(&self, at: usize) -> usize {
        self.0.partition_point(|start| *start <= at)
    }
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
