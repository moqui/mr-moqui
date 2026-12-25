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

//! A co-edited document changed to another markdown text ([`rewrite`]), and two changes of one text made one ([`merge`]).
//!
//! The text is read into a document of its own, and the co-edited one is made like it node by node: a node whose markdown is
//! the same stays, one of the same kind is changed within, down to the words of a paragraph, and only the rest is taken out
//! and put in. So what a person types elsewhere at that moment stays, and so do their caret and what a browser keeps on a
//! node that markdown has no word for.

use std::collections::HashSet;
use std::ops::Range;

use similar::{capture_diff_slices, Algorithm, DiffOp};

use super::*;

/// Make the document's fragment what `markdown` says.
pub fn rewrite(doc: &Doc, markdown: &str) {
    let wanted = Doc::new();
    seed(&wanted, markdown);
    let from = wanted.get_or_insert_xml_fragment(FRAGMENT);
    let to = doc.get_or_insert_xml_fragment(FRAGMENT);
    let source = wanted.transact();
    let mut txn = doc.transact_mut();
    change_children(&mut txn, &to, &source, &from, 0);
}

/// `markdown` as a document of it would be written.
#[must_use]
pub fn normal(markdown: &str) -> String {
    let doc = Doc::new();
    seed(&doc, markdown);
    render(&doc).unwrap_or_else(|_| markdown.to_string())
}

fn whole<T: ReadTxn>(txn: &T) -> Page<'_, T> {
    Page {
        txn,
        left: Cell::new(Some(MAX_REPEATED)),
    }
}

/// The markdown of a node by itself, by which it is known. `depth` is its parent's.
pub(super) fn text_of<T: ReadTxn>(txn: &T, node: &XmlOut, depth: usize) -> String {
    let page = whole(txn);
    match node {
        XmlOut::Text(text) => render_text(&page, text),
        XmlOut::Element(node) => match node.tag().as_ref() {
            "listItem" => {
                let mut out = String::new();
                render_blocks_in(&page, node, "", &mut out, true, depth + 1);
                out
            }
            "tableRow" => {
                let cells = children(txn, node);
                cells
                    .iter()
                    .map(|cell| text_of(txn, cell, depth + 1) + "\u{1f}")
                    .collect()
            }
            tag @ ("tableHeader" | "tableCell") => {
                let parts = children(txn, node);
                let parts = parts.iter().map(|part| text_of(txn, part, depth + 1) + "\n");
                std::iter::once(format!("{tag}\u{1f}")).chain(parts).collect()
            }
            "hardBreak" => "\\\n".to_string(),
            tag => render_block(&page, node, tag, false, depth + 1).unwrap_or_default(),
        },
        XmlOut::Fragment(_) => String::new(),
    }
}

/// A child of the co-edited document's.
struct Known {
    at: u32,
    text: String,
    node: XmlOut,
}

/// Make the children of `to` those of `from`.
fn change_children<R: ReadTxn>(
    txn: &mut TransactionMut,
    to: &impl XmlFragment,
    source: &R,
    from: &impl XmlFragment,
    depth: usize,
) {
    let wanted: Vec<(String, XmlOut)> = children(source, from)
        .into_iter()
        .map(|node| (text_of(source, &node, depth), node))
        .collect();
    let known_texts: HashSet<&str> = wanted.iter().map(|(text, _)| text.as_str()).collect();
    let mut known: Vec<Known> = Vec::new();
    for (at, node) in children(txn, to).into_iter().enumerate() {
        let mut text = text_of(&*txn, &node, depth);
        // one that reads back as something else than it is written as is known by what it reads back as
        let block = !matches!(&node, XmlOut::Element(node) if matches!(node.tag().as_ref(),
            "listItem" | "tableRow" | "tableHeader" | "tableCell" | "hardBreak"));
        if block && !known_texts.contains(text.as_str()) {
            text = normal(&text).trim_end_matches('\n').to_string();
        }
        // an empty paragraph has no place in markdown: it stays where it is
        if text.trim().is_empty() && !known_texts.contains(text.as_str()) {
            continue;
        }
        let at = u32::try_from(at).unwrap_or(u32::MAX);
        known.push(Known { at, text, node });
    }
    let old: Vec<&str> = known.iter().map(|known| known.text.as_str()).collect();
    let new: Vec<&str> = wanted.iter().map(|(text, _)| text.as_str()).collect();
    // from the last to the first, so that a place found before is still one
    for op in capture_diff_slices(Algorithm::Myers, &old, &new).into_iter().rev() {
        if !matches!(op, DiffOp::Equal { .. }) {
            change_run(
                txn,
                to,
                (source, &wanted),
                &known,
                (op.old_range(), op.new_range()),
                depth,
            );
        }
    }
}

/// Make the nodes `old` of `known` the nodes `new` of `wanted`.
fn change_run<R: ReadTxn>(
    txn: &mut TransactionMut,
    to: &impl XmlFragment,
    (source, wanted): (&R, &[(String, XmlOut)]),
    known: &[Known],
    (old, new): (Range<usize>, Range<usize>),
    depth: usize,
) {
    let pairs = pairs(known, wanted, old.clone(), new.clone());
    // where the next one goes: before the one that stays after it
    let place = |after: usize| {
        let before = || known.last().map_or(0, |last| last.at + 1);
        known.get(after).map_or_else(before, |known| known.at)
    };
    let mut after = old.end;
    for (index, pair) in new.zip(pairs).rev() {
        let (_, node) = &wanted[index];
        let Some(held) = pair else {
            copy(txn, to, place(after), source, node);
            continue;
        };
        for gone in (held + 1..after).rev() {
            to.remove_range(txn, known[gone].at, 1);
        }
        after = held;
        if let (XmlOut::Element(one), XmlOut::Element(other)) = (&known[held].node, node) {
            change_node(txn, one, source, other, depth + 1);
        }
    }
    for gone in (old.start..after).rev() {
        to.remove_range(txn, known[gone].at, 1);
    }
}

/// For each of `new` the one of `old` that becomes it: of the same kind, in the same order.
fn pairs(known: &[Known], wanted: &[(String, XmlOut)], old: Range<usize>, new: Range<usize>) -> Vec<Option<usize>> {
    let kind = |node: &XmlOut| match node {
        XmlOut::Element(node) => Some(node.tag().to_string()).filter(|tag| {
            matches!(
                tag.as_str(),
                "paragraph"
                    | "heading"
                    | "codeBlock"
                    | "blockquote"
                    | "bulletList"
                    | "orderedList"
                    | "listItem"
                    | "table"
                    | "tableRow"
                    | "tableHeader"
                    | "tableCell"
            )
        }),
        _ => None,
    };
    let same_kind = |held: usize, index: usize| {
        let kind_of = kind(&known[held].node);
        kind_of.is_some() && kind_of == kind(&wanted[index].1)
    };
    if old.len() == new.len() && old.clone().zip(new.clone()).all(|(held, index)| same_kind(held, index)) {
        return old.map(Some).collect();
    }
    let mut next = old.start;
    new.map(|index| {
        let found =
            (next..old.end).find(|held| same_kind(*held, index) && alike(&known[*held].text, &wanted[index].0))?;
        next = found + 1;
        Some(found)
    })
    .collect()
}

/// Whether one text is likely the other after an edit: a third of the shorter one begins or ends both.
pub(super) fn alike(one: &str, other: &str) -> bool {
    let start = one.bytes().zip(other.bytes()).take_while(|(a, b)| a == b).count();
    let end = one
        .bytes()
        .rev()
        .zip(other.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (start + end) * 3 >= one.len().min(other.len())
}

/// Make the element `to` what `from`, one of its kind, is.
fn change_node<R: ReadTxn>(
    txn: &mut TransactionMut,
    to: &XmlElementRef,
    source: &R,
    from: &XmlElementRef,
    depth: usize,
) {
    let tag = to.tag().to_string();
    match tag.as_str() {
        "heading" | "orderedList" => {
            let name = if tag == "heading" { "level" } else { "start" };
            let wanted = number_attribute(source, from, name).unwrap_or(1.0);
            if number_attribute(&*txn, to, name).unwrap_or(1.0) != wanted {
                to.insert_attribute(txn, name, Any::Number(yrs::Number::Float(wanted)));
            }
        }
        "codeBlock" => {
            let wanted = text_attribute(source, from, "language").unwrap_or_default();
            if text_attribute(&*txn, to, "language").unwrap_or_default() != wanted {
                if wanted.is_empty() {
                    to.remove_attribute(txn, &"language");
                } else {
                    to.insert_attribute(txn, "language", Any::String(Arc::from(wanted.as_str())));
                }
            }
        }
        _ => {}
    }
    if matches!(tag.as_str(), "paragraph" | "heading" | "codeBlock") {
        change_inlines(txn, to, source, from);
    } else {
        change_children(txn, to, source, from, depth);
    }
}

/// Make the words of the block `to` those of `from`.
fn change_inlines<R: ReadTxn>(txn: &mut TransactionMut, to: &XmlElementRef, source: &R, from: &XmlElementRef) {
    let (held, wanted) = (children(txn, to), children(source, from));
    let alternate = held.len() == wanted.len()
        && held.iter().zip(&wanted).all(|(one, other)| match (one, other) {
            (XmlOut::Text(_), XmlOut::Text(_)) => true,
            (XmlOut::Element(one), XmlOut::Element(other)) => {
                one.tag().as_ref() == "hardBreak" && other.tag().as_ref() == "hardBreak"
            }
            _ => false,
        });
    if alternate {
        let code = to.tag().as_ref() == "codeBlock";
        for (one, other) in held.iter().zip(&wanted) {
            if let (XmlOut::Text(one), XmlOut::Text(other)) = (one, other) {
                change_text(txn, one, source, other, code);
            }
        }
        return;
    }
    let count = to.len(txn);
    if count > 0 {
        to.remove_range(txn, 0, count);
    }
    for (at, node) in wanted.iter().enumerate() {
        copy(txn, to, u32::try_from(at).unwrap_or(u32::MAX), source, node);
    }
}

/// The runs of a text with their marks.
fn runs<T: ReadTxn>(txn: &T, text: &yrs::XmlTextRef) -> Vec<(Arc<str>, Marks)> {
    text.diff(txn, |_| ())
        .into_iter()
        .filter_map(|Diff { insert, attributes, .. }| match insert {
            Out::Any(Any::String(chunk)) => Some((chunk, marks_of(attributes.as_deref()))),
            _ => None,
        })
        .collect()
}

/// Words and what is between them, each with the number of its marks in `marks`.
fn words<'a>(runs: &'a [(Arc<str>, Marks)], marks: &mut Vec<Marks>) -> Vec<(&'a str, usize)> {
    let mut out = Vec::new();
    for (text, of) in runs {
        let number = marks.iter().position(|known| known == of).unwrap_or_else(|| {
            marks.push(of.clone());
            marks.len() - 1
        });
        let mut rest: &str = text;
        while let Some(first) = rest.chars().next() {
            let word = first.is_alphanumeric();
            let end = if word {
                rest.find(|ch: char| !ch.is_alphanumeric()).unwrap_or(rest.len())
            } else {
                first.len_utf8()
            };
            let (one, after) = rest.split_at(end);
            out.push((one, number));
            rest = after;
        }
    }
    out
}

/// Make one text the other, by the words that differ.
fn change_text<R: ReadTxn>(
    txn: &mut TransactionMut,
    to: &yrs::XmlTextRef,
    source: &R,
    from: &yrs::XmlTextRef,
    code: bool,
) {
    let (held, wanted) = (runs(&*txn, to), runs(source, from));
    let mut marks = Vec::new();
    let (old, new) = (words(&held, &mut marks), words(&wanted, &mut marks));
    // a document counts its texts in bytes (`Doc::new`)
    let mut starts = Vec::with_capacity(old.len() + 1);
    let mut length = 0_usize;
    for (word, _) in &old {
        starts.push(length);
        length += word.len();
    }
    starts.push(length);
    let place = |at: usize| u32::try_from(starts[at]).unwrap_or(u32::MAX);
    for op in capture_diff_slices(Algorithm::Myers, &old, &new).into_iter().rev() {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (gone, come) = (op.old_range(), op.new_range());
        let at = place(gone.start);
        if !gone.is_empty() {
            to.remove_range(txn, at, place(gone.end) - at);
        }
        let mut end = come.end;
        // the words of one kind of marks together, the last first, as each goes to the same place
        while end > come.start {
            let of = new[end - 1].1;
            let start = (come.start..end)
                .rev()
                .take_while(|index| new[*index].1 == of)
                .last()
                .unwrap_or(come.start);
            let text: String = new[start..end].iter().map(|(word, _)| *word).collect();
            if code {
                to.insert(txn, at, &text);
            } else {
                to.insert_with_attributes(txn, at, &text, mark_attributes(&marks[of]));
            }
            end = start;
        }
    }
}

/// Put a copy of `node` at `at` of `to`.
fn copy<R: ReadTxn>(txn: &mut TransactionMut, to: &impl XmlFragment, at: u32, source: &R, node: &XmlOut) {
    match node {
        XmlOut::Text(text) => {
            let target = to.insert(txn, at, XmlTextPrelim::new(""));
            for (chunk, marks) in runs(source, text) {
                let end = target.len(txn);
                target.insert_with_attributes(txn, end, &chunk, mark_attributes(&marks));
            }
        }
        XmlOut::Element(node) => {
            let target = to.insert(txn, at, XmlElementPrelim::empty(node.tag().as_ref()));
            for (name, value) in node.attributes(source) {
                if let Out::Any(value) = value {
                    target.insert_attribute(txn, name, value);
                }
            }
            let code = node.tag().as_ref() == "codeBlock";
            for (index, child) in children(source, node).iter().enumerate() {
                match child {
                    XmlOut::Text(text) if code => {
                        target.push_back(txn, XmlTextPrelim::new(text.get_string(source)));
                    }
                    child => copy(txn, &target, u32::try_from(index).unwrap_or(u32::MAX), source, child),
                }
            }
        }
        XmlOut::Fragment(_) => {}
    }
}

/// Two changes of one text made one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    /// What `theirs` changed where `ours` did too, as `ours` has it: left as that.
    pub refused: Vec<String>,
}

/// One stretch of lines changed: those of the base, and those in their place.
type Change = (Range<usize>, Range<usize>);

fn changes(base: &[&str], text: &[&str]) -> Vec<Change> {
    capture_diff_slices(Algorithm::Myers, base, text)
        .into_iter()
        .filter(|op| !matches!(op, DiffOp::Equal { .. }))
        .map(|op| (op.old_range(), op.new_range()))
        .collect()
}

/// `ours` with what `theirs` changed of `base`, by lines, as a document is written: a paragraph, an item or a row each. What
/// both put in at one place stays, ours first; what both changed in the same lines is as `ours` has it, and told.
#[must_use]
pub fn merge(base: &str, ours: &str, theirs: &str) -> Merged {
    merge_lines(base, ours, theirs, false)
}

/// `ours` with what `theirs` changed of `base`, where nobody can be asked: what both changed in the same lines is there as each
/// has it, ours first. With no `base` known, all that either has is there.
#[must_use]
pub fn merge_both(base: Option<&str>, ours: &str, theirs: &str) -> String {
    if let Some(base) = base {
        return merge_lines(base, ours, theirs, true).text;
    }
    let (ours, theirs): (Vec<&str>, Vec<&str>) = (ours.lines().collect(), theirs.lines().collect());
    // by the lines that say something, each with the empty ones before it
    let ends = |lines: &[&str]| -> Vec<usize> {
        let lines = lines.iter().enumerate().filter(|(_, line)| !line.trim().is_empty());
        lines.map(|(at, _)| at + 1).collect()
    };
    let (our_ends, their_ends) = (ends(&ours), ends(&theirs));
    let of = |lines: &[&'_ str], ends: &[usize]| -> Vec<String> {
        ends.iter().map(|end| lines[end - 1].to_string()).collect()
    };
    let stretch = |ends: &[usize], at: Range<usize>| {
        let from = at.start.checked_sub(1).map_or(0, |before| ends[before]);
        from..at.end.checked_sub(1).map_or(from, |last| ends[last].max(from))
    };
    let mut out = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &of(&ours, &our_ends), &of(&theirs, &their_ends)) {
        let own = &ours[stretch(&our_ends, op.old_range())];
        out.extend(own);
        if !matches!(op, DiffOp::Equal { .. }) {
            put_beside(&mut out, &theirs[stretch(&their_ends, op.new_range())], own);
        }
    }
    out.join("\n") + "\n"
}

/// Put `piece` after what is in `out`, but for the lines that `there` has: a block of its own, or a row beside a row.
fn put_beside<'a>(out: &mut Vec<&'a str>, piece: &[&'a str], there: &[&str]) {
    let row = |line: Option<&&str>| line.is_some_and(|line| line.starts_with('|'));
    let blank = |line: &&&str| line.trim().is_empty();
    let piece = piece.iter().filter(|line| blank(line) || !there.contains(line));
    let mut piece: Vec<&str> = piece.skip_while(blank).copied().collect();
    piece.truncate(piece.len() - piece.iter().rev().take_while(|line| blank(line)).count());
    if !piece.is_empty() && !(row(out.last()) && row(piece.first())) {
        out.push("");
    }
    out.extend(piece);
}

/// The lines `all` of `base` with `changes` made, those of `text`.
fn stretch<'a>(base: &[&'a str], all: &Range<usize>, changes: &[Change], text: &[&'a str]) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut at = all.start;
    for (was, now) in changes {
        lines.extend(&base[at..was.start]);
        lines.extend(&text[now.clone()]);
        at = was.end;
    }
    lines.extend(&base[at..all.end]);
    lines
}

fn merge_lines(base: &str, ours: &str, theirs: &str, both: bool) -> Merged {
    let lines = |text| str::lines(text).collect::<Vec<&str>>();
    let (base, ours, theirs) = (lines(base), lines(ours), lines(theirs));
    let (mine, others) = (changes(&base, &ours), changes(&base, &theirs));
    let mut out: Vec<&str> = Vec::new();
    let mut refused = Vec::new();
    let (mut at, mut next, mut other) = (0, 0, 0);
    let meet = |one: &Change, two: &Change| {
        let ((one, _), (two, _)) = (one, two);
        one.start < two.end && two.start < one.end
            // one puts in where the other changes lines on both sides of it
            || (one.is_empty() && two.start < one.start && one.start < two.end)
            || (two.is_empty() && one.start < two.start && two.start < one.end)
    };
    while let (Some(one), Some(two)) = (mine.get(next), others.get(other)) {
        if meet(one, two) {
            // all of either that meet, as one
            let (first, second) = (next, other);
            let mut all = one.0.start.min(two.0.start)..one.0.end.max(two.0.end);
            (next, other) = (next + 1, other + 1);
            loop {
                if mine.get(next).is_some_and(|more| more.0.start < all.end) {
                    all.end = all.end.max(mine[next].0.end);
                    next += 1;
                } else if others.get(other).is_some_and(|more| more.0.start < all.end) {
                    all.end = all.end.max(others[other].0.end);
                    other += 1;
                } else {
                    break;
                }
            }
            out.extend(&base[at..all.start]);
            let as_ours = stretch(&base, &all, &mine[first..next], &ours);
            let as_theirs = stretch(&base, &all, &others[second..other], &theirs);
            let told = (as_ours != as_theirs).then(|| as_ours.join("\n"));
            out.extend(&as_ours);
            if let Some(told) = told {
                if both {
                    for (_, now) in &others[second..other] {
                        put_beside(&mut out, &theirs[now.clone()], &as_ours);
                    }
                } else {
                    refused.push(told);
                }
            }
            at = all.end;
        } else if (one.0.start, one.0.end) <= (two.0.start, two.0.end) {
            // the same put in by both is one
            if one.0 == two.0 && ours[one.1.clone()] == theirs[two.1.clone()] {
                other += 1;
            }
            out.extend(&base[at..one.0.start]);
            out.extend(&ours[one.1.clone()]);
            (at, next) = (one.0.end, next + 1);
        } else {
            out.extend(&base[at..two.0.start]);
            out.extend(&theirs[two.1.clone()]);
            (at, other) = (two.0.end, other + 1);
        }
    }
    for (was, now) in &mine[next..] {
        out.extend(&base[at..was.start]);
        out.extend(&ours[now.clone()]);
        at = was.end;
    }
    for (was, now) in &others[other..] {
        out.extend(&base[at..was.start]);
        out.extend(&theirs[now.clone()]);
        at = was.end;
    }
    out.extend(&base[at..]);
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    Merged { text, refused }
}

#[cfg(test)]
#[path = "markdown_rewrite_tests.rs"]
mod tests;
