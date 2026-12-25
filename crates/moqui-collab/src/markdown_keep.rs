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

use super::rewrite::{alike, normal, pair, text_of};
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
    // where what the block has ends
    let mut last = 0;
    for (event, at) in Parser::new_ext(markdown, options()).into_offset_iter() {
        if events.is_empty() {
            (start, last) = (at.start, at.start);
        }
        last = match &event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_)) | Event::End(TagEnd::List(_) | TagEnd::BlockQuote(_)) => {
                last
            }
            Event::Start(Tag::Item) => at.start + markdown[at.clone()].find('\n').unwrap_or(at.len()),
            Event::End(TagEnd::Item) => last,
            _ => at.end.max(last),
        };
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
        // a list may be told to have some of the addresses of links that come after it
        let after = markdown.get(last..at.end).map_or("", str::trim_start);
        let end = if after.starts_with('[') {
            last.max(start)
        } else {
            at.end
        };
        let end = start + markdown[start..end].trim_end().len();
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

/// How much of a block is as the file has it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Form {
    File,
    /// All but the marks of its lists.
    Marks,
    Document,
}

/// A block as it is written.
struct Written {
    /// The one of the file that it stands for.
    of: Option<usize>,
    /// As the file has it, or as the document does where the file has none for it.
    text: String,
    /// Nobody changed it.
    kept: bool,
    /// The same with the marks of the document's lists.
    marks: Option<String>,
    document: String,
    form: Form,
    /// An empty line is before it, whatever the file has there.
    apart: bool,
}

impl Written {
    fn in_form(&self, form: Form) -> &str {
        match (form, &self.marks) {
            (Form::File, _) => &self.text,
            (Form::Marks, Some(marks)) => marks,
            _ => &self.document,
        }
    }
}

/// The file whose way of writing a text gets.
struct Source<'a> {
    file: &'a str,
    held: Vec<Part>,
    /// What each block of it reads as.
    read: Vec<String>,
    /// What is between its blocks and is none, which a block may need to be read: the addresses of links.
    addresses: String,
}

impl Source<'_> {
    fn block(&self, of: usize) -> &str {
        &self.file[self.held[of].at.clone()]
    }

    /// What is before the block `at`, and after the last.
    fn gap(&self, at: usize) -> &str {
        let from = at.checked_sub(1).map_or(0, |before| self.held[before].at.end);
        &self.file[from..self.held.get(at).map_or(self.file.len(), |part| part.at.start)]
    }

    /// `text` with the line ends of the file.
    fn with_ends(&self, text: &str) -> String {
        if self.file.contains("\r\n") {
            text.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            text.to_string()
        }
    }
}

/// `text`, the markdown of a document, with each block that says what one of `file` does as `file` writes it. What both of
/// them have reads the same as before, or `text` is answered as it is, with the line ends of `file`.
#[must_use]
pub fn as_written(file: &str, text: &str) -> String {
    if file == text {
        return text.to_string();
    }
    if normal(file) == normal(text) {
        return file.to_string();
    }
    let now = parts(text);
    let mut source = Source {
        file,
        held: parts(file),
        read: Vec::new(),
        addresses: String::new(),
    };
    for at in 0..=source.held.len() {
        let gap = source.gap(at).trim().to_string();
        if !gap.is_empty() {
            source.addresses.push_str("\n\n");
            source.addresses.push_str(&gap);
        }
    }
    let mut written = blocks_written(&mut source, text, &now);
    fit(&source, &mut written);
    let out = put_together(&source, &written);
    if says(&parts(&out), &now) {
        return out;
    }
    source.with_ends(text)
}

/// Whether the blocks `written` say what those of `now` do. What a document has for a few texts reads as something else once it
/// is written (a space at the end of a paragraph): one that is the same after that is the same too.
fn says(written: &[Part], now: &[Part]) -> bool {
    let mut read = written.iter().flat_map(|part| &part.nodes);
    let mut same = |node: &String| {
        read.next()
            .is_some_and(|read| read == node || normal(read) == normal(node))
    };
    now.iter().flat_map(|part| &part.nodes).all(&mut same) && read.next().is_none()
}

/// Each block of `text` as it is to be written.
fn blocks_written(source: &mut Source<'_>, text: &str, now: &[Part]) -> Vec<Written> {
    let nodes =
        |parts: &[Part]| -> HashSet<String> { parts.iter().flat_map(|part| part.nodes.iter().cloned()).collect() };
    let (of_file, of_text) = (nodes(&source.held), nodes(now));
    // one that reads back as something else than it is written as is known by that
    let known = |node: &String, others: &HashSet<String>| {
        if others.contains(node) {
            node.clone()
        } else {
            normal(node).trim_end_matches('\n').to_string()
        }
    };
    let read_of = |part: &Part| -> Vec<String> { part.nodes.iter().map(|node| known(node, &of_text)).collect() };
    let old: Vec<Vec<String>> = source.held.iter().map(read_of).collect();
    source.read = old.iter().map(|nodes| nodes.join("\n\n")).collect();
    let source = &*source;
    let old: Vec<String> = old.into_iter().flatten().collect();
    let new = now.iter().flat_map(|part| &part.nodes);
    let new: Vec<String> = new.map(|node| known(node, &of_file)).collect();
    // the node of the file that each node is
    let mut same: Vec<Option<usize>> = vec![None; new.len()];
    for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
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
    let (held_first, now_first) = (first_of(&source.held), first_of(now));
    let one = |of: Option<usize>, own: Range<usize>| {
        let document = &text[now[own.start].at.start..now[own.end - 1].at.end];
        Written {
            of,
            kept: of.is_some(),
            text: of.map_or(document, |of| source.block(of)).to_string(),
            marks: None,
            document: document.to_string(),
            form: Form::File,
            apart: false,
        }
    };
    let mut out: Vec<Written> = Vec::new();
    let mut at = 0;
    while at < now.len() {
        // a part of the file with all its nodes here, one after the other, and no more than whole parts
        let from = now_first[at];
        let found = same.get(from).copied().flatten().and_then(|node| {
            let of = held_first.binary_search(&node).ok()?;
            let end = from + source.held[of].nodes.len();
            let all = (from..end).all(|now| same.get(now).copied().flatten() == Some(node + now - from));
            let after = match now_first.binary_search(&end) {
                Ok(after) => after,
                Err(_) if end == new.len() => now.len(),
                Err(_) => return None,
            };
            all.then_some((of, after))
        });
        let (of, after) = found.map_or((None, at + 1), |(of, after)| (Some(of), after));
        out.push(one(of, at..after));
        at = after;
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
        let after = out.get(end).and_then(|one| one.of).unwrap_or(source.held.len());
        let is: Vec<&str> = out[from..end].iter().map(|one| one.document.as_str()).collect();
        let was: Vec<&str> = source.read[before..after].iter().map(String::as_str).collect();
        let pairs = pair(&was, &is);
        for (index, of) in pairs.into_iter().enumerate() {
            if let Some(of) = of.map(|of| before + of) {
                let one = &mut out[from + index];
                if let Some(text) = within(
                    source,
                    of,
                    &one.document,
                    &[ListMarks::File, ListMarks::Numbers, ListMarks::Document],
                ) {
                    one.text = text;
                }
                one.of = Some(of);
            }
        }
        from = end;
    }
    out
}

/// A line, or some, of a block that stand for one thing in it: an item, a paragraph or a row.
struct Piece<'a> {
    /// The quotes, lists and items it is in, and whether it is the first of an item.
    path: String,
    /// The marks and indents before its words in its first line.
    before: &'a str,
    /// Its lines, the first with those marks.
    lines: Vec<&'a str>,
    /// The lines after it that have nothing but the marks of a quote.
    blanks: Vec<&'a str>,
}

/// Where a piece begins, as the block is read.
struct Start {
    line: usize,
    path: String,
    item: bool,
    /// Where its words begin.
    words: Option<usize>,
    /// Of HTML, whose lines have indents of their own.
    html: bool,
}

/// Note that a piece begins in `line`: one line is of one piece, that of the innermost block.
fn begin(starts: &mut Vec<Start>, line: usize, path: &str, item: bool, words: Option<usize>) {
    match starts.last_mut() {
        Some(last) if last.line == line => {
            last.path = path.to_string();
            last.item |= item;
            last.words = last.words.or(words);
        }
        last => {
            let line = if last.is_none() { 0 } else { line };
            starts.push(Start {
                line,
                path: path.to_string(),
                item,
                words,
                html: false,
            });
        }
    }
}

fn pieces(block: &str) -> Vec<Piece<'_>> {
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let mut begins = Vec::with_capacity(lines.len());
    let mut length = 0;
    for line in &lines {
        begins.push(length);
        length += line.len();
    }
    // past the indent and the marks of quotes
    let past = |line: usize| {
        let marks = |text: &&str| text.len() - text.trim_start_matches([' ', '>']).len();
        begins.get(line).map(|at| at + lines.get(line).map_or(0, marks))
    };
    let mut starts: Vec<Start> = Vec::new();
    let mut path = String::new();
    // the line that is read
    let mut line = 0;
    for (event, at) in Parser::new_ext(block, options()).into_offset_iter() {
        if let Event::End(end) = &event {
            if *end == TagEnd::TableHead {
                // the row that tells how the columns are aligned
                begin(&mut starts, line + 1, &format!("{path}d"), false, past(line + 1));
            }
            if matches!(
                end,
                TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::Table
            ) {
                path.pop();
            }
            continue;
        }
        while begins.get(line + 1).is_some_and(|next| *next <= at.start) {
            line += 1;
        }
        let of = match &event {
            Event::Start(Tag::BlockQuote(_)) => Some('q'),
            Event::Start(Tag::List(None)) => Some('u'),
            Event::Start(Tag::List(Some(_))) => Some('o'),
            Event::Start(Tag::Item) => Some('i'),
            Event::Start(Tag::Table(_)) => Some('t'),
            _ => None,
        };
        if let Some(of) = of {
            path.push(of);
            begin(&mut starts, line, &path, of == 'i', None);
            continue;
        }
        let html = matches!(event, Event::Start(Tag::HtmlBlock));
        match &event {
            Event::Start(Tag::TableRow) => begin(&mut starts, line, &path, false, past(line)),
            Event::Rule
            | Event::Start(
                Tag::Paragraph | Tag::Heading { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::TableHead,
            ) => begin(&mut starts, line, &path, false, Some(at.start)),
            // the words of an item with no paragraph of its own
            _ => {
                if let Some(last) = starts.last_mut().filter(|last| last.line == line) {
                    // an escaped character is told to begin after its backslash
                    let escape = usize::from(block[..at.start].ends_with('\\'));
                    last.words = last.words.or(Some(at.start - escape));
                }
            }
        }
        if let Some(last) = starts.last_mut().filter(|_| html) {
            last.html = true;
        }
    }
    if starts.is_empty() {
        begin(&mut starts, 0, "", false, Some(0));
    }
    let next = starts.iter().skip(1).map(|start| start.line);
    let ends: Vec<usize> = next.chain([lines.len()]).collect();
    let piece = |(start, end): (Start, usize)| {
        let own = &lines[start.line.min(end)..end];
        let mut own: Vec<&str> = own.iter().map(|line| line.trim_end_matches(['\n', '\r'])).collect();
        let nothing = |line: &str| line.trim_matches([' ', '\t', '>']).is_empty();
        let kept = own.iter().rposition(|line| !nothing(line)).map_or(1, |last| last + 1);
        let blanks = own.split_off(kept.min(own.len()));
        let first = own.first().copied().unwrap_or_default();
        // an item with no words is all marks
        let mut words = start
            .words
            .zip(begins.get(start.line))
            .and_then(|(at, line)| at.checked_sub(*line));
        if start.html {
            // an indent of its own is not that of what it is in
            let marks = |line: &&str| line.len() - line.trim_start_matches([' ', '>']).len();
            let least = own.iter().skip(1).filter(|line| !nothing(line)).map(marks).min();
            words = words.map(|words| least.map_or(words, |least| least.min(words)));
        }
        let mut path = start.path;
        if start.item {
            path.push('!');
        }
        Piece {
            path,
            before: words.and_then(|words| first.get(..words)).unwrap_or(first),
            lines: own,
            blanks,
        }
    };
    starts.into_iter().zip(ends).map(piece).collect()
}

/// What stands before the lines after the first of a piece that has `before` in that.
fn under(before: &str) -> String {
    let kept = |ch| if matches!(ch, '>' | '\t') { ch } else { ' ' };
    before.chars().map(kept).collect()
}

impl Piece<'_> {
    /// Its words, line by line, with none of the marks and indents before them.
    fn words(&self) -> Vec<&str> {
        let under = under(self.before);
        let mut lines = self.lines.iter();
        let first = lines.next().map(|line| &line[self.before.len()..]);
        let rest = lines.map(|line| {
            let same = |(one, other): &(u8, u8)| one == other;
            &line[line.bytes().zip(under.bytes()).take_while(same).count()..]
        });
        first.into_iter().chain(rest).collect()
    }
}

/// Whose marks and numbers the lists of a block have.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListMarks {
    /// The file's, with its number where all the items have one.
    File,
    /// The file's, with the document's numbers.
    Numbers,
    Document,
}

/// Where the numbers in the marks `before` a piece are.
fn numbers(before: &str) -> Vec<Range<usize>> {
    let bytes = before.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let end = at + bytes[at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        if end > at {
            out.push(at..end);
        }
        at = end + 1;
    }
    out
}

/// The marks `file` of a piece, that read as `was`, for one that the document has `now` before it.
fn marks_for(file: &str, was: &str, now: &str, marks: ListMarks) -> String {
    let mut out = file.to_string();
    if marks == ListMarks::Document {
        let is_mark = |(_, ch): &(usize, char)| matches!(ch, '-' | '*' | '+' | '.' | ')');
        let own: Vec<(usize, char)> = now.char_indices().filter(is_mark).collect();
        let held: Vec<(usize, char)> = file.char_indices().filter(is_mark).collect();
        if own.len() == held.len() {
            for ((at, _), (_, mark)) in held.into_iter().zip(own) {
                out.replace_range(at..=at, &mark.to_string());
            }
        }
    }
    let (held, read, wanted) = (numbers(file), numbers(was), numbers(now));
    if held.len() == wanted.len() && held.len() == read.len() {
        for index in (0..held.len()).rev() {
            // a list may have one number for all its items
            let counts = was[read[index].clone()] == file[held[index].clone()];
            if counts || marks != ListMarks::File {
                out.replace_range(held[index].clone(), &now[wanted[index].clone()]);
            }
        }
    }
    out
}

/// `text`, what the block `of` of the file is now: each item, paragraph and row of it that nobody changed as the file has it, and
/// the others with the marks and indents that it has. By the first of `ways` that reads as `text` does; None when none does.
fn within(source: &Source<'_>, of: usize, text: &str, ways: &[ListMarks]) -> Option<String> {
    let (old, read, new) = (pieces(source.block(of)), pieces(&source.read[of]), pieces(text));
    if old.len() != read.len() || old.iter().zip(&read).any(|(one, other)| one.path != other.path) {
        return None;
    }
    let key = |piece: &Piece<'_>| (piece.path.clone(), piece.words().join("\n"));
    let keys = |pieces: &[Piece<'_>]| -> Vec<(String, String)> { pieces.iter().map(key).collect() };
    let (was, is) = (keys(&read), keys(&new));
    // the piece of the file that each one is, or was before it changed
    let mut from: Vec<Option<(usize, bool)>> = vec![None; new.len()];
    for op in capture_diff_slices(Algorithm::Myers, &was, &is) {
        let (gone, come) = (op.old_range(), op.new_range());
        if gone.len() == come.len() {
            for (held, index) in gone.zip(come) {
                if was[held].0 == is[index].0 {
                    from[index] = Some((held, was[held].1 == is[index].1));
                }
            }
            continue;
        }
        let mut next = gone.start;
        for index in come {
            let alike = |held: &usize| was[*held].0 == is[index].0 && alike(&was[*held].1, &is[index].1);
            if let Some(held) = (next..gone.end).find(alike) {
                from[index] = Some((held, false));
                next = held + 1;
            }
        }
    }
    let wanted = parse(text);
    let says = |out: &String| {
        let out = format!("{out}{}", source.addresses);
        parse(&out) == wanted || normal(&out) == normal(text)
    };
    ways.iter()
        .map(|marks| lines_within((&old, &read, &new), &from, *marks))
        .find(says)
}

/// The lines of [`within`], by one way.
fn lines_within(
    (old, read, new): (&[Piece<'_>], &[Piece<'_>], &[Piece<'_>]),
    from: &[Option<(usize, bool)>],
    marks: ListMarks,
) -> String {
    let mut out: Vec<String> = Vec::new();
    // the items whose marks are longer than in the file: their path, where, and how much further right what is in them is
    let mut longer: Vec<(&str, usize, usize)> = Vec::new();
    let further = |line: &mut String, at: usize, by: usize| {
        let marks = line.get(..at).map(|marks| marks.trim_matches([' ', '>']));
        if marks == Some("") && line.len() > at {
            line.insert_str(at, &" ".repeat(by));
        }
    };
    for (index, piece) in new.iter().enumerate() {
        longer.retain(|(path, ..)| piece.path != **path && piece.path.starts_with(path.trim_end_matches('!')));
        // of one that is new, the marks that others of its kind have
        let style = from[index].map(|(held, _)| held).or_else(|| {
            let near = index.checked_sub(1).and_then(|before| from[before]);
            let near = near.map_or(0, |(held, _)| held);
            let same = |at: &usize| old[*at].path == piece.path;
            (0..=near).rev().find(same).or_else(|| (near..old.len()).find(same))
        });
        let held = style.map(|held| old[held].before);
        let before = style.map_or_else(
            || piece.before.to_string(),
            |held| marks_for(old[held].before, read[held].before, piece.before, marks),
        );
        let mut lines: Vec<String> = match from[index] {
            Some((held, true)) => {
                let words = old[held].before.len();
                let line = |(at, line): (usize, &&str)| match at {
                    0 => format!("{before}{}", &line[words..]),
                    _ => (*line).to_string(),
                };
                old[held].lines.iter().enumerate().map(line).collect()
            }
            _ => {
                let under = under(&before);
                let line = |(at, words): (usize, &str)| match (at, words.is_empty()) {
                    (0, _) => format!("{before}{words}"),
                    (_, true) => under.trim_end().to_string(),
                    _ => format!("{under}{words}"),
                };
                piece.words().into_iter().enumerate().map(line).collect()
            }
        };
        for line in &mut lines {
            longer.iter().for_each(|(_, at, by)| further(line, *at, *by));
        }
        if let Some(held) = held.filter(|held| held.len() < before.len()) {
            let at = numbers(held).first().map_or(0, |number| number.start);
            let by = before.len() - held.len();
            if matches!(from[index], Some((_, true))) {
                lines.iter_mut().skip(1).for_each(|line| further(line, at, by));
            }
            longer.push((&piece.path, at, by));
        }
        out.extend(lines);
        out.extend(blanks_after(old, new, from, index));
    }
    out.join("\n").trim_end().to_string()
}

/// The empty lines after the piece `index` of `new`: those of the file where the same follows, or else as many as it has between
/// two of the kind, but one where the document has one and it none.
fn blanks_after(old: &[Piece<'_>], new: &[Piece<'_>], from: &[Option<(usize, bool)>], index: usize) -> Vec<String> {
    let lines = |lines: &[&str]| lines.iter().map(|line| (*line).to_string()).collect::<Vec<_>>();
    let Some(next) = new.get(index + 1) else {
        return Vec::new();
    };
    let held = |at: usize| from.get(at).copied().flatten().map(|(held, _)| held);
    let (this, after) = (held(index), held(index + 1));
    if let Some(this) = this.filter(|this| after == Some(this + 1)) {
        return lines(&old[this].blanks);
    }
    let of_kind = |at: &usize| old[*at].path == new[index].path && old[*at + 1].path == next.path;
    let near = this.or(after).unwrap_or_default();
    let pairs = 0..old.len().saturating_sub(1);
    let like = pairs.clone().rev().filter(|at| *at <= near).find(of_kind);
    match like.or_else(|| pairs.clone().find(of_kind)).map(|at| &old[at].blanks) {
        Some(blanks) if !blanks.is_empty() || new[index].blanks.is_empty() => lines(blanks),
        _ => lines(&new[index].blanks),
    }
}

/// Two blocks that were not beside each other in the file, or one of which is another now, may read as one there, or as something
/// else: a list as more of the one before it, code by its indent as a part of the last item. As little as tells them apart is
/// then written as the document has it.
fn fit(source: &Source<'_>, written: &mut [Written]) {
    // what costs least first
    const WAYS: [(Form, Form); 9] = [
        (Form::File, Form::File),
        (Form::File, Form::Marks),
        (Form::Marks, Form::File),
        (Form::Marks, Form::Marks),
        (Form::File, Form::Document),
        (Form::Document, Form::File),
        (Form::Marks, Form::Document),
        (Form::Document, Form::Marks),
        (Form::Document, Form::Document),
    ];
    let as_file = |one: &Written| one.kept && one.form == Form::File;
    let mut open: Vec<usize> = (1..written.len()).rev().collect();
    while let Some(at) = open.pop() {
        let beside = follows(written, at);
        if as_file(&written[at - 1]) && as_file(&written[at]) && beside && !written[at].apart {
            continue;
        }
        let (present, empty) = ((written[at - 1].form, written[at].form), written[at].apart);
        let told_apart = |written: &[Written], way: (Form, Form), empty: bool| {
            let of = written[at].of.filter(|_| beside && !empty);
            let gap = of.map_or("\n\n", |of| source.gap(of));
            tell_apart(written[at - 1].in_form(way.0), gap, written[at].in_form(way.1))
        };
        if told_apart(written, present, empty) {
            continue;
        }
        for one in &mut written[at - 1..=at] {
            if let Some(of) = one.of.filter(|_| one.marks.is_none()) {
                one.marks = within(source, of, &one.document, &[ListMarks::Document]);
            }
        }
        // a form is never given back, so this ends
        let mut ways = WAYS
            .into_iter()
            .filter(|(one, other)| *one >= present.0 && *other >= present.1)
            .flat_map(|way| [(way, empty), (way, true)]);
        let found = ways.find(|(way, empty)| told_apart(written, *way, *empty));
        let (way, empty) = found.unwrap_or(((Form::Document, Form::Document), true));
        (written[at - 1].form, written[at].form, written[at].apart) = (way.0, way.1, empty);
        if way.1 != present.1 && at + 1 < written.len() {
            open.push(at + 1);
        }
        if way.0 != present.0 && at > 1 {
            open.push(at - 1);
        }
    }
}

/// Whether the block `at` follows the one before it in the file too.
fn follows(written: &[Written], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|before| written[before].of);
    before.is_some_and(|before| written[at].of == Some(before + 1))
}

/// Whether `one` and `other` read the same with `gap` between them as each by itself.
fn tell_apart(one: &str, gap: &str, other: &str) -> bool {
    let addresses = gap.trim();
    let mut both = parse(&format!("{one}\n\n{addresses}"));
    both.extend(parse(&format!("{addresses}\n\n{other}")));
    parse(&format!("{one}{gap}{other}")) == both
}

/// The blocks one after the other, with what the file has between two that follow each other there.
fn put_together(source: &Source<'_>, written: &[Written]) -> String {
    let line = if source.file.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::new();
    let mut gaps = 0;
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
            let between = source.gap(at).trim();
            if !between.is_empty() {
                blank(out);
                out.push_str(between);
            }
        }
        *gaps = upto.max(*gaps);
    };
    for (at, one) in written.iter().enumerate() {
        let as_file = if at == 0 {
            one.of == Some(0)
        } else {
            follows(written, at)
        };
        match one.of {
            Some(of) if as_file && gaps == of && !one.apart => {
                out.push_str(source.gap(of));
                gaps = of + 1;
            }
            of => {
                rest(&mut out, &mut gaps, of.map_or(0, |of| of + 1));
                blank(&mut out);
            }
        }
        if one.kept && one.form == Form::File {
            out.push_str(&one.text);
        } else {
            out.push_str(&source.with_ends(one.in_form(one.form)));
        }
    }
    let held = source.held.len();
    if gaps == held
        && written
            .last()
            .is_some_and(|last| last.of.map(|of| of + 1) == Some(held))
    {
        out.push_str(source.gap(held));
    } else {
        rest(&mut out, &mut gaps, held + 1);
        if !out.is_empty() {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
#[path = "markdown_keep_tests.rs"]
mod tests;
