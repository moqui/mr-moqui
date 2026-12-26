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

//! The text of a move: the elements that move together taken from where they are in a HEMP file and put where they go,
//! every other byte of the file as it is. The lossless layer's own move ([`moqui_lib::xml_edit::Op::Move`]) lays an
//! element out anew at its place; here the lines of the moved elements stay as they are written (their text, their
//! line ends, a line indented less than its element), and only a move to another depth changes their indentation.
//!
//! An element takes its leading comments along ([`comments::leading`]), and the comment that follows it on its line. A
//! blank line and a comment that stands alone, between two items or in an element with no item, stay where they are. An
//! alternate flow that is left empty goes, and one is made for the first activity put under an activity; another element
//! that is left empty is written as one, as Dev AIDE writes a new one.
//!
//! So an item put back where it was gives the text it was taken from, byte for byte, but for a layout that is not Dev
//! AIDE's: items that share a line are set on lines of their own as they move, and an element left empty by the item
//! was written with a start and an end tag or with a space between them.

use std::ops::Range;

use moqui_lib::error::Error as LibError;
use moqui_lib::xml_edit::{comments, Doc, Kind};

use crate::hemp::attr;

/// The elements that move together: the children `run` of the element at `parent`, in the order of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unit {
    pub parent: Vec<usize>,
    pub run: Vec<usize>,
}

/// Where a unit goes, each element named by its path in the text before the move. None is an element of the unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    Before(Vec<usize>),
    After(Vec<usize>),
    /// Into the element, which has no element in it.
    In(Vec<usize>),
    /// Into a new alternate flow right after the activity.
    Alternate(Vec<usize>),
}

/// The widest an alternate flow of one activity is written on one line, as the lossless layer lays out a new one.
const LINE_WIDTH: usize = 100;

/// One replacement of the text.
struct Splice {
    range: Range<usize>,
    text: String,
}

// hemp: dev-aide:process/PlaceItem
/// `text` with `unit` put at `spot`.
///
/// # Errors
///
/// Returns an error when the text does not parse, a path names no element, or the text after the move would not hold
/// what the text before it did (a move never drops or changes anything: it is refused rather than written).
pub(crate) fn put(text: &str, unit: &Unit, spot: &Spot) -> Result<String, LibError> {
    let doc = Doc::parse(text)?;
    let parent = element_at(&doc, &unit.parent)?;
    let siblings: Vec<usize> = doc.elements(parent).collect();
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for index in &unit.run {
        let element = *siblings
            .get(*index)
            .ok_or_else(|| LibError::new(format!("no element {index} at {:?}", unit.parent)))?;
        let extent = extent(&doc, element);
        match groups.last_mut() {
            // what is between two of them goes with them
            Some(group) if last.is_some_and(|last| last + 1 == *index) => group.end = extent.end,
            _ => groups.push(extent),
        }
        last = Some(*index);
    }
    let mut edits = removal(&doc, parent, &groups);
    let insertion = insertion(&doc, &groups, spot)?;
    let at = insertion.range.start;
    // after an alternate flow that goes since it is left empty, in the space that goes with it, or right after it when it
    // begins a line that goes on: in its place
    let instead = edits.iter_mut().find(|edit| {
        let begins = text[line_start(text, edit.range.start)..edit.range.start]
            .trim()
            .is_empty();
        insertion.range.is_empty()
            && edit.range.start < at
            && (at < edit.range.end || at == edit.range.end && begins && !text[..at].ends_with('\n'))
            && text[at..edit.range.end].trim().is_empty()
    });
    match instead {
        Some(edit) => *edit = splice(edit.range.start..at, insertion.text.trim()),
        None => edits.push(insertion),
    }
    edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
    if edits.windows(2).any(|pair| pair[0].range.end > pair[1].range.start) {
        return Err(LibError::new("the place is in what moves"));
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for edit in edits {
        out.push_str(&text[at..edit.range.start]);
        out.push_str(&edit.text);
        at = edit.range.end;
    }
    out.push_str(&text[at..]);
    if census(&doc) != census(&Doc::parse(&out)?) {
        return Err(LibError::new(
            "the move would change what it moves; nothing was written",
        ));
    }
    Ok(out)
}

/// The element at `path`.
fn element_at(doc: &Doc<'_>, path: &[usize]) -> Result<usize, LibError> {
    let mut at = doc
        .root()
        .ok_or_else(|| LibError::new("the text has no root element"))?;
    for index in path {
        at = doc
            .elements(at)
            .nth(*index)
            .ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    }
    Ok(at)
}

/// Whether `node` is text of nothing but space.
fn blank(doc: &Doc<'_>, node: usize) -> bool {
    doc.nodes[node].kind == Kind::Text && doc.slice(&doc.nodes[node].span).trim().is_empty()
}

/// An element with the comments that are its own: those that lead it, and the first after it on the line it ends on.
fn extent(doc: &Doc<'_>, element: usize) -> Range<usize> {
    let mut end = doc.nodes[element].span.end;
    let siblings: &[usize] = doc.nodes[element]
        .parent
        .map_or(&[], |parent| doc.nodes[parent].children.as_slice());
    let after = siblings.iter().skip_while(|node| **node != element).skip(1);
    for node in after {
        let span = &doc.nodes[*node].span;
        if blank(doc, *node) && !doc.slice(span).contains('\n') {
            continue;
        }
        if doc.nodes[*node].kind == Kind::Comment {
            end = span.end;
        }
        break;
    }
    comments::leading_start(doc, element)..end
}

/// Where the line of `at` starts.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |found| found + 1)
}

/// The whole lines of `range`, when nothing else is on them.
fn own_lines(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let start = line_start(text, range.start);
    let end = range.end + text[range.end..].find('\n')? + 1;
    (text[start..range.start].trim().is_empty() && text[range.end..end].trim().is_empty()).then_some(start..end)
}

/// The indentation of the element: the space before it on its line, else its parent's and one unit more.
fn indent_of(doc: &Doc<'_>, element: usize) -> String {
    let start = comments::leading_start(doc, element);
    let before = &doc.text[line_start(doc.text, start)..start];
    if before.trim().is_empty() {
        return before.to_string();
    }
    match doc.nodes[element].parent.filter(|parent| *parent != 0) {
        Some(parent) => format!("{}{}", indent_of(doc, parent), unit_of(doc, parent)),
        None => String::new(),
    }
}

/// How much deeper the elements in `element` are than it: what an element in it, or it in its parent, is indented more,
/// else four spaces.
fn unit_of(doc: &Doc<'_>, element: usize) -> String {
    let own = |node: usize| {
        let start = comments::leading_start(doc, node);
        let before = &doc.text[line_start(doc.text, start)..start];
        before.trim().is_empty().then_some(before)
    };
    let deeper = |outer: usize, inner: usize| {
        own(inner)?
            .strip_prefix(own(outer)?)
            .filter(|more| !more.is_empty())
            .map(str::to_string)
    };
    let inner = doc.elements(element).next().and_then(|inner| deeper(element, inner));
    let outer = doc.nodes[element]
        .parent
        .filter(|parent| *parent != 0)
        .and_then(|parent| deeper(parent, element));
    inner.or(outer).unwrap_or_else(|| "    ".to_string())
}

/// The line end the text has at or after `at`, else its first, else a line feed.
fn eol(text: &str, at: usize) -> &'static str {
    let ends = |from: usize| text[from..].find('\n').map(|found| from + found);
    match ends(at).or_else(|| ends(0)) {
        Some(end) if text[..end].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// The edits that take `groups` out of `parent`, and what stays of it when nothing is left in it.
fn removal(doc: &Doc<'_>, parent: usize, groups: &[Range<usize>]) -> Vec<Splice> {
    let node = &doc.nodes[parent];
    let gone = |child: &usize| {
        let span = &doc.nodes[*child].span;
        blank(doc, *child)
            || groups
                .iter()
                .any(|group| group.start <= span.start && span.end <= group.end)
    };
    if node.parent != Some(0) && node.children.iter().all(gone) {
        let own = extent(doc, parent);
        if doc.name(parent) != "alternate" {
            // `<period name="daily">...</period>` is `<period name="daily"/>`
            let open = doc.text[..node.start_tag.end - 1].trim_end().len();
            return vec![splice(open..node.span.end, "/>")];
        }
        if own == node.span {
            return vec![taken_out(doc.text, &own)];
        }
        // one with a comment of its own stays for it
    }
    groups.iter().map(|group| taken_out(doc.text, group)).collect()
}

fn splice(range: Range<usize>, text: impl Into<String>) -> Splice {
    Splice {
        range,
        text: text.into(),
    }
}

/// The edit that takes out `range`: its whole lines, else it and the space that set it apart on its line, or the line
/// break before it when only the end tag of what it is in follows on its line.
fn taken_out(text: &str, range: &Range<usize>) -> Splice {
    if let Some(lines) = own_lines(text, range) {
        return splice(lines, "");
    }
    let line = line_start(text, range.start);
    let before = &text[line..range.start];
    let apart = before.trim_end_matches([' ', '\t']).len();
    if apart == 0 && line > 0 && text[range.end..].trim_start_matches([' ', '\t']).starts_with("</") {
        let end = text[..line - 1].trim_end_matches('\r').len();
        return splice(end..range.end, "");
    }
    if apart > 0 && apart < before.len() {
        return splice(line + apart..range.end, "");
    }
    // first on its line, or right after what is before it: the space after it goes
    let spaces = text[range.end..].len() - text[range.end..].trim_start_matches([' ', '\t']).len();
    splice(range.start..range.end + spaces, "")
}

/// A piece of what moves at the indentation `indent`: from its first character on, no indentation before it and no line
/// end after it. A line that starts in a CDATA section stays as it is.
fn piece(doc: &Doc<'_>, group: &Range<usize>, indent: &str) -> String {
    let text = doc.text;
    let body = &text[group.clone()];
    // something is before it on its line: the line it ends on is indented as it is
    let shared = !text[line_start(text, group.start)..group.start].trim().is_empty();
    let line = if shared {
        line_start(text, group.end).max(line_start(text, group.start))
    } else {
        line_start(text, group.start)
    };
    let old: String = text[line..]
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();
    if old == indent {
        return body.to_string();
    }
    let in_cdata = |at: usize| {
        doc.nodes
            .iter()
            .any(|node| node.kind == Kind::CData && node.span.start < at && at < node.span.end)
    };
    let mut out = String::with_capacity(body.len() + 32);
    let mut at = group.start;
    for (index, line) in body.split_inclusive('\n').enumerate() {
        match line.strip_prefix(old.as_str()) {
            Some(rest) if index > 0 && !line.trim().is_empty() && !in_cdata(at) => {
                out.push_str(indent);
                out.push_str(rest);
            }
            _ => out.push_str(line),
        }
        at += line.len();
    }
    out
}

/// The edit that puts `groups` at `spot`.
fn insertion(doc: &Doc<'_>, groups: &[Range<usize>], spot: &Spot) -> Result<Splice, LibError> {
    match spot {
        Spot::Before(path) => {
            let target = element_at(doc, path)?;
            let start = extent(doc, target).start;
            let line = line_start(doc.text, start);
            let indent = indent_of(doc, target);
            if doc.text[line..start].trim().is_empty() {
                return Ok(splice(
                    line..line,
                    whole_lines(doc, groups, &indent, eol(doc.text, start)),
                ));
            }
            let pieces: Vec<String> = groups.iter().map(|group| piece(doc, group, &indent)).collect();
            Ok(splice(start..start, format!("{} ", pieces.join(" "))))
        }
        Spot::After(path) => {
            let target = element_at(doc, path)?;
            Ok(after(doc, target, |indent, eol| whole_lines(doc, groups, indent, eol)))
        }
        Spot::Alternate(path) => {
            let activity = element_at(doc, path)?;
            let id = doc
                .attr(activity, "id")
                .ok_or_else(|| LibError::new("the activity has no id"))?;
            let deeper = unit_of(doc, doc.nodes[activity].parent.unwrap_or(activity));
            Ok(after(doc, activity, |indent, eol| {
                let open = format!(
                    "<alternate after=\"{}\">",
                    attr(&moqui_lib::xml_edit::outline::unescape(id))
                );
                if let [group] = groups {
                    let body = piece(doc, group, indent);
                    let whole = format!("{open}{body}</alternate>");
                    if !body.contains('\n') && whole.len() <= LINE_WIDTH {
                        return format!("{indent}{whole}{eol}");
                    }
                }
                let body = whole_lines(doc, groups, &format!("{indent}{deeper}"), eol);
                format!("{indent}{open}{eol}{body}{indent}</alternate>{eol}")
            }))
        }
        Spot::In(path) => {
            let target = element_at(doc, path)?;
            let node = &doc.nodes[target];
            let eol = eol(doc.text, node.span.start);
            let indent = indent_of(doc, target);
            let body = whole_lines(doc, groups, &format!("{indent}{}", unit_of(doc, target)), eol);
            if node.self_closing {
                let open = doc.text[..node.start_tag.end - 2].trim_end().len();
                let name = doc.name(target);
                return Ok(splice(
                    open..node.start_tag.end,
                    format!(">{eol}{body}{indent}</{name}>"),
                ));
            }
            let content = doc.slice(&node.content);
            let only_comments = node
                .children
                .iter()
                .all(|child| doc.nodes[*child].kind == Kind::Comment || blank(doc, *child));
            if !only_comments {
                return Err(LibError::new(format!("<{}> holds a text", doc.name(target))));
            }
            // before its comments, so that none of them leads the item and goes along when it moves again
            let first_line = content.find('\n').map(|found| found + 1);
            Ok(match first_line.filter(|end| content[..*end].trim().is_empty()) {
                Some(end) => splice(node.content.start + end..node.content.start + end, body),
                None if content.trim().is_empty() => splice(node.content.clone(), format!("{eol}{body}{indent}")),
                None => splice(node.content.start..node.content.start, format!("{eol}{body}")),
            })
        }
    }
}

/// The edit that puts lines after the element `target`, given its indentation and line end.
fn after(doc: &Doc<'_>, target: usize, lines: impl Fn(&str, &str) -> String) -> Splice {
    let end = extent(doc, target).end;
    let indent = indent_of(doc, target);
    let eol = eol(doc.text, end);
    let body = lines(&indent, eol);
    let rest = doc.text[end..].find('\n').map(|found| end + found + 1);
    match rest {
        Some(next) if doc.text[end..next].trim().is_empty() => splice(next..next, body),
        // something is after it on its line: a line of its own between the two
        _ => splice(end..end, format!("{eol}{}", body.trim_end_matches(['\r', '\n']))),
    }
}

/// `groups` as whole lines at the indentation `indent`: those that are whole lines at that indentation already, as they
/// are.
fn whole_lines(doc: &Doc<'_>, groups: &[Range<usize>], indent: &str, eol: &str) -> String {
    groups
        .iter()
        .map(|group| match own_lines(doc.text, group) {
            Some(lines) => format!(
                "{indent}{}{}",
                piece(doc, group, indent),
                &doc.text[group.end..lines.end]
            ),
            None => format!("{indent}{}{eol}", piece(doc, group, indent)),
        })
        .collect()
}

/// What a text holds, in no order: each element's start tag, each text, CDATA section and comment, its spaces and line
/// ends made one space. A move changes the order alone, and may make or take an alternate flow, so none is counted.
fn census(doc: &Doc<'_>) -> Vec<String> {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found: Vec<String> = doc
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, node)| match node.kind {
            Kind::Document => false,
            Kind::Element => doc.name(*index) != "alternate",
            _ => true,
        })
        .map(|(_, node)| match node.kind {
            Kind::Element => words(doc.slice(&node.start_tag).trim_end_matches('>').trim_end_matches('/')),
            _ => words(doc.slice(&node.span)),
        })
        .filter(|text| !text.is_empty())
        .collect();
    found.sort_unstable();
    found
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
