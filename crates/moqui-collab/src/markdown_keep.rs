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

//! A document's text written as its page's file writes it ([`as_written`]).
//!
//! A document has one way to write its markdown, and does not hold all that a file may: how the columns of a table are
//! aligned, the title of a link, front matter, where a paragraph is wrapped, the marks of a list. So the version saved from it
//! has each block that reads the same as one of the file as the file has it, and only the others as the document writes them.

use std::collections::HashSet;
use std::ops::Range;

use similar::{capture_diff_slices, Algorithm, DiffOp};

use super::rewrite::{alike, normal, text_of};
use super::*;

/// A block of a text that is in no other one.
struct Part {
    at: Range<usize>,
    /// What each node that a document has for it reads as.
    nodes: Vec<String>,
}

fn parts(markdown: &str) -> Vec<Part> {
    let mut places: Vec<(Range<usize>, usize)> = Vec::new();
    let mut blocks = Vec::new();
    let mut open = 0_usize;
    let mut events = Vec::new();
    let mut start = 0;
    for (event, at) in Parser::new_ext(markdown, options()).into_offset_iter() {
        if events.is_empty() {
            start = at.start;
        }
        match &event {
            Event::Start(_) => open += 1,
            Event::End(_) => open = open.saturating_sub(1),
            _ => {}
        }
        events.push(event);
        if open > 0 {
            continue;
        }
        let of = blocks_of(events.drain(..));
        if of.is_empty() {
            continue;
        }
        // with the indent of its first line, which is what makes some code
        let line = markdown[..start].rfind('\n').map_or(0, |at| at + 1);
        let start = if markdown[line..start].trim().is_empty() {
            line
        } else {
            start
        };
        let end = start + markdown[start..at.end].trim_end().len();
        places.push((start..end, of.len()));
        blocks.extend(of);
    }
    let doc = Doc::new();
    seed_blocks(&doc, &blocks);
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let txn = doc.transact();
    let mut nodes = children(&txn, &fragment)
        .into_iter()
        .map(|node| text_of(&txn, &node, 0));
    places
        .into_iter()
        .map(|(at, count)| Part {
            at,
            nodes: nodes.by_ref().take(count).collect(),
        })
        .collect()
}

/// A block as it is written.
struct Written {
    /// The one of the file that it stands for.
    of: Option<usize>,
    /// Those of the document's text that it is.
    own: Range<usize>,
    text: String,
    /// It is as the file has it.
    kept: bool,
}

/// `text`, the markdown of a document, with each block that says what one of `file` does as `file` writes it. What both of
/// them have reads the same as before, or `text` is answered as it is.
#[must_use]
pub fn as_written(file: &str, text: &str) -> String {
    if file == text {
        return text.to_string();
    }
    let wanted = normal(text);
    if normal(file) == wanted {
        return file.to_string();
    }
    let held = parts(file);
    let now = parts(text);
    let written = blocks_written(file, &held, text, &now);
    for apart in [false, true] {
        let out = put_together(file, &held, text, &now, &written, apart);
        if says(&parts(&out), text, &now) {
            return out;
        }
    }
    text.to_string()
}

/// Whether the blocks `written` say what those of `text` do. What a document has for a few texts reads as something else once
/// it is written (a space at the end of a paragraph): one that reads as `text` is written, or as the same after that, is the
/// same too.
fn says(written: &[Part], text: &str, now: &[Part]) -> bool {
    let mut read = written.iter().flat_map(|part| &part.nodes);
    let same = now.iter().all(|part| {
        let whole = (part.nodes.len() == 1).then(|| &text[part.at.clone()]);
        let same = |read: &String, node: &String| {
            read == node || Some(read.as_str()) == whole || normal(read).trim_end() == node.trim_end()
        };
        part.nodes
            .iter()
            .all(|node| read.next().is_some_and(|read| same(read, node)))
    });
    same && read.next().is_none()
}

/// Each block of `text` as it is to be written.
fn blocks_written(file: &str, held: &[Part], text: &str, now: &[Part]) -> Vec<Written> {
    let known: HashSet<&str> = now.iter().flat_map(|part| &part.nodes).map(String::as_str).collect();
    let nodes_of = |part: &Part| -> Vec<String> {
        let read = |node: &String| {
            // one that reads back as something else than it is written as is known by that
            if known.contains(node.as_str()) {
                node.clone()
            } else {
                normal(node).trim_end_matches('\n').to_string()
            }
        };
        part.nodes.iter().map(read).collect()
    };
    let old: Vec<String> = held.iter().flat_map(nodes_of).collect();
    let new: Vec<&str> = now.iter().flat_map(|part| &part.nodes).map(String::as_str).collect();
    // the node of the file that each node is
    let mut same: Vec<Option<usize>> = vec![None; new.len()];
    let old_nodes: Vec<&str> = old.iter().map(String::as_str).collect();
    for op in capture_diff_slices(Algorithm::Myers, &old_nodes, &new) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for at in 0..len {
                same[new_index + at] = Some(old_index + at);
            }
        }
    }
    let first_of = |parts: &[Part]| -> Vec<usize> {
        let mut at = 0;
        let count = |part: &Part| {
            let first = at;
            at += part.nodes.len();
            first
        };
        parts.iter().map(count).collect()
    };
    let (held_first, now_first) = (first_of(held), first_of(now));
    let mut out: Vec<Written> = Vec::new();
    let mut at = 0;
    while at < now.len() {
        // a part of the file with all its nodes here, one after the other, and no more than whole parts
        let from = now_first[at];
        let found = same.get(from).copied().flatten().and_then(|node| {
            let of = held_first.binary_search(&node).ok()?;
            let end = from + held[of].nodes.len();
            let all = (from..end).all(|now| same.get(now).copied().flatten() == Some(node + now - from));
            let after = match now_first.binary_search(&end) {
                Ok(after) => after,
                Err(_) if end == new.len() => now.len(),
                Err(_) => return None,
            };
            all.then_some((of, after))
        });
        if let Some((of, after)) = found {
            out.push(Written {
                of: Some(of),
                own: at..after,
                text: file[held[of].at.clone()].to_string(),
                kept: true,
            });
            at = after;
        } else {
            out.push(Written {
                of: None,
                own: at..at + 1,
                text: text[now[at].at.clone()].to_string(),
                kept: false,
            });
            at += 1;
        }
    }
    // those between two that are kept become those of the file between them, as far as they are alike
    let mut from = 0;
    while from < out.len() {
        if out[from].kept {
            from += 1;
            continue;
        }
        let end = (from..out.len()).find(|at| out[*at].kept).unwrap_or(out.len());
        let before = from.checked_sub(1).and_then(|at| out[at].of).map_or(0, |of| of + 1);
        let after = out.get(end).and_then(|one| one.of).unwrap_or(held.len());
        let was: Vec<String> = held[before..after]
            .iter()
            .map(|part| nodes_of(part).join("\n\n"))
            .collect();
        let is: Vec<String> = out[from..end].iter().map(|one| one.text.clone()).collect();
        for (index, of) in pair(&was, &is).into_iter().enumerate() {
            if let Some(of) = of {
                let one = &mut out[from + index];
                one.text = within(&file[held[before + of].at.clone()], &was[of], &one.text);
                one.of = Some(before + of);
            }
        }
        from = end;
    }
    out
}

/// For each block of `is` the one of `was` that became it, in the same order.
fn pair(was: &[String], is: &[String]) -> Vec<Option<usize>> {
    if was.len() == is.len() {
        return (0..is.len()).map(Some).collect();
    }
    let mut next = 0;
    is.iter()
        .map(|text| {
            let found = (next..was.len()).find(|at| alike(&was[*at], text))?;
            next = found + 1;
            Some(found)
        })
        .collect()
}

/// A line, or some, of a block that stand for one thing in it: an item, a paragraph or a row.
struct Piece<'a> {
    lines: Vec<&'a str>,
    /// Empty lines after them.
    blanks: usize,
}

fn pieces(block: &str) -> Vec<Piece<'_>> {
    let mut starts = vec![0];
    for (event, at) in Parser::new_ext(block, options()).into_offset_iter() {
        let starts_one = match event {
            Event::Start(tag) => !matches!(
                tag,
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
                    | Tag::TableCell
            ),
            _ => event == Event::Rule,
        };
        if starts_one {
            starts.push(block[..at.start].matches('\n').count());
        }
    }
    starts.sort_unstable();
    starts.dedup();
    let lines: Vec<&str> = block.lines().collect();
    let ends = starts[1..].iter().copied().chain([lines.len()]);
    let piece = |(from, to): (&usize, usize)| {
        let mut lines = lines[*from..to].to_vec();
        let blanks = lines.iter().rev().take_while(|line| line.trim().is_empty()).count();
        lines.truncate(lines.len() - blanks);
        Piece { lines, blanks }
    };
    starts.iter().zip(ends).map(piece).collect()
}

/// How a line begins: its indent, the kind of its mark when it begins an item, and what is before its words in all.
fn beginning(line: &str) -> ((usize, char), &str) {
    let words = line.trim_start_matches(' ');
    let indent = line.len() - words.len();
    let digits = words.bytes().take_while(u8::is_ascii_digit).count();
    let mark = words.chars().nth(digits).filter(|mark| {
        let known = if digits > 0 {
            matches!(mark, '.' | ')')
        } else {
            matches!(mark, '-' | '*' | '+')
        };
        known && words[digits + 1..].starts_with(' ')
    });
    let Some(_) = mark else {
        return ((indent, ' '), &line[..indent]);
    };
    let rest = words[digits + 1..].trim_start_matches(' ');
    let kind = if digits > 0 { '1' } else { '-' };
    ((indent, kind), &line[..line.len() - rest.len()])
}

/// `text`, what a block of a file is now that read as `was`: each item, paragraph and row of it that nobody changed as `file` has
/// it, and the others with the marks and indents that `file` has.
fn within(file: &str, was: &str, text: &str) -> String {
    let (old, read, new) = (pieces(file), pieces(was), pieces(text));
    if old.len() != read.len() {
        return text.to_string();
    }
    let mut styles: Vec<((usize, char), &str, &str)> = Vec::new();
    for (old, read) in old.iter().zip(&read) {
        if let (Some(old), Some(read)) = (old.lines.first(), read.lines.first()) {
            let (kind, before) = beginning(read);
            if !styles.iter().any(|(known, ..)| *known == kind) {
                styles.push((kind, before, beginning(old).1));
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    let put = |out: &mut Vec<String>, piece: &Piece<'_>, blanks: usize| {
        let style = piece.lines.first().and_then(|line| {
            let (kind, before) = beginning(line);
            styles
                .iter()
                .find(|(known, ..)| *known == kind)
                .map(|(.., as_file)| (before, *as_file))
        });
        for (index, line) in piece.lines.iter().enumerate() {
            let styled = style.and_then(|(before, as_file)| {
                if index == 0 {
                    // an item keeps the number it has now
                    let number = |of: &str| of.trim_start().bytes().take_while(u8::is_ascii_digit).count();
                    let (own, theirs) = (number(before), number(as_file));
                    let at = as_file.len() - as_file.trim_start().len();
                    let from = before.len() - before.trim_start().len();
                    let mark = format!(
                        "{}{}{}",
                        &as_file[..at],
                        &before[from..from + own],
                        &as_file[at + theirs..]
                    );
                    return Some(format!("{mark}{}", &line[before.len()..]));
                }
                let rest = line.strip_prefix(" ".repeat(before.len()).as_str())?;
                Some(format!("{}{rest}", " ".repeat(as_file.len())))
            });
            out.push(styled.unwrap_or_else(|| (*line).to_string()));
        }
        out.extend(std::iter::repeat_n(String::new(), blanks));
    };
    let of = |pieces: &[Piece<'_>]| pieces.iter().map(|piece| piece.lines.join("\n")).collect::<Vec<_>>();
    for op in capture_diff_slices(Algorithm::Myers, &of(&read), &of(&new)) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for at in 0..len {
                let (as_file, now) = (&old[old_index + at], &new[new_index + at]);
                // the empty lines are the file's where the same one follows
                let follows = old_index + at + 1 < old.len() && at + 1 < len;
                out.extend(as_file.lines.iter().map(|line| (*line).to_string()));
                let blanks = if follows { as_file.blanks } else { now.blanks };
                out.extend(std::iter::repeat_n(String::new(), blanks));
            }
        } else {
            for piece in &new[op.new_range()] {
                put(&mut out, piece, piece.blanks);
            }
        }
    }
    let out = out.join("\n");
    let out = out.trim_end();
    if normal(out) == normal(text) {
        out.to_string()
    } else {
        text.to_string()
    }
}

/// The blocks one after the other, with what `file` has between two that follow each other there. With `apart`, the ones
/// beside one that is not kept are as the document writes them: two lists would else be one.
fn put_together(file: &str, held: &[Part], text: &str, now: &[Part], written: &[Written], apart: bool) -> String {
    let returns = file.contains("\r\n");
    let ours = |text: &str| {
        if returns {
            text.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            text.to_string()
        }
    };
    let line = if returns { "\r\n" } else { "\n" };
    // what is before each block of the file, and after the last
    let gap = |at: usize| {
        let from = at.checked_sub(1).map_or(0, |before| held[before].at.end);
        &file[from..held.get(at).map_or(file.len(), |part| part.at.start)]
    };
    let mut out = String::new();
    let mut gaps = 0;
    let mut last: Option<usize> = None;
    let blank = |out: &mut String| {
        if !out.is_empty() {
            out.truncate(out.trim_end_matches(['\n', '\r']).len());
            out.push_str(line);
            out.push_str(line);
        }
    };
    // what is between blocks and is none, such as the addresses of links: it stays, wherever its blocks went
    let rest = |out: &mut String, gaps: &mut usize, upto: usize| {
        for at in *gaps..upto {
            let between = gap(at).trim();
            if !between.is_empty() {
                blank(out);
                out.push_str(between);
            }
        }
        *gaps = upto.max(*gaps);
    };
    for (index, one) in written.iter().enumerate() {
        let beside = |at: Option<usize>| at.and_then(|at| written.get(at)).is_some_and(|other| !other.kept);
        let content = if one.kept && !(apart && (beside(index.checked_sub(1)) || beside(Some(index + 1)))) {
            one.text.clone()
        } else if one.kept {
            ours(&text[now[one.own.start].at.start..now[one.own.end - 1].at.end])
        } else {
            ours(&one.text)
        };
        if let Some(of) = one.of {
            let follows = last.map_or(of == 0 && out.is_empty(), |last| last + 1 == of);
            if follows && gaps == of && !apart {
                out.push_str(gap(of));
                gaps = of + 1;
            } else {
                rest(&mut out, &mut gaps, of + 1);
                blank(&mut out);
            }
            last = Some(of);
        } else {
            blank(&mut out);
            last = None;
        }
        out.push_str(&content);
    }
    if last.is_some_and(|last| last + 1 == held.len()) && gaps == held.len() {
        out.push_str(gap(held.len()));
    } else {
        rest(&mut out, &mut gaps, held.len() + 1);
        if !out.is_empty() {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
#[path = "markdown_keep_tests.rs"]
mod tests;
