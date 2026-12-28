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

//! The words of one block as markdown, for [`super`]: pieces of text with their marks, as a page has them, written so that
//! each mark is read as one again. A mark in markdown neither begins nor ends beside a space, and beside a sign only when
//! what is on its other side is no letter, so spaces and signs at a mark's edge are written outside it.

use std::borrow::Cow;
use std::fmt::Write as _;

/// What is set on a piece of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Marks {
    pub(super) strike: bool,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) code: bool,
}

/// Those marks that have a begin and an end around other text, in the order they nest when they last as long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Strike,
    Bold,
    Italic,
}

impl Mark {
    const ALL: [Self; 3] = [Self::Strike, Self::Bold, Self::Italic];

    fn written(self) -> &'static str {
        match self {
            Self::Strike => "~~",
            Self::Bold => "**",
            Self::Italic => "*",
        }
    }
}

impl Marks {
    fn has(self, mark: Mark) -> bool {
        match mark {
            Mark::Strike => self.strike,
            Mark::Bold => self.bold,
            Mark::Italic => self.italic,
        }
    }

    fn both(self, other: Self) -> Self {
        Self {
            strike: self.strike && other.strike,
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            code: self.code && other.code,
        }
    }

    fn either(self, other: Self) -> Self {
        Self {
            strike: self.strike || other.strike,
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            code: self.code || other.code,
        }
    }

    fn without(self, other: Self) -> Self {
        Self {
            strike: self.strike && !other.strike,
            bold: self.bold && !other.bold,
            italic: self.italic && !other.italic,
            code: self.code && !other.code,
        }
    }

    const ALL: Self = Self {
        strike: true,
        bold: true,
        italic: true,
        code: true,
    };

    /// Whether any mark that is written around text is set.
    fn any(self) -> bool {
        self.strike || self.bold || self.italic
    }
}

/// A piece of a block as the page has it.
#[derive(Clone, Debug)]
pub(super) enum Piece {
    /// Words, a space at an edge kept. `link` is the place of its address in the block's list.
    Text {
        text: String,
        marks: Marks,
        link: Option<usize>,
    },
    /// An image, as markdown.
    Image {
        markdown: String,
        link: Option<usize>,
    },
    Break,
}

/// Where the block's words go, which says how a line break is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Paragraph,
    /// A line of its own: it has no break.
    Heading,
    /// A table's cell, with `<br>` for a break when the reader of the markdown is known to show one.
    Cell {
        breaks: bool,
    },
}

/// What is between two units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    None,
    Space,
    Break,
}

/// A stretch with the same marks and no space at its edges.
#[derive(Clone, Debug)]
struct Unit {
    /// What is before it.
    gap: Gap,
    /// The marks on that, which go on over it; those of a break do not matter.
    over: Marks,
    marks: Marks,
    link: Option<usize>,
    body: Body,
}

#[derive(Clone, Debug)]
enum Body {
    /// Words as they are, not escaped yet.
    Text(String),
    /// The words of code.
    Code(String),
    /// What is markdown already, and begins and ends with a sign: an image, a link.
    Solid(String),
}

/// The markdown of a block's pieces, with the addresses of its links; empty when they show nothing.
pub(super) fn written(pieces: &[Piece], links: &[String], place: Place) -> String {
    let units = with_links(units_of(pieces), links, place);
    let mut out = String::new();
    write_units(&mut out, units, place);
    out
}

/// The pieces with the spaces and breaks between them taken out, and neighbours of the same marks as one.
fn units_of(pieces: &[Piece]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let (mut gap, mut over) = (Gap::None, Marks::ALL);
    for piece in pieces {
        match piece {
            Piece::Break => (gap, over) = (Gap::Break, Marks::ALL),
            Piece::Image { markdown, link } => {
                units.push(Unit {
                    gap,
                    over,
                    marks: Marks::default(),
                    link: *link,
                    body: Body::Solid(markdown.clone()),
                });
                (gap, over) = (Gap::None, Marks::ALL);
            }
            Piece::Text { text, marks, link } => {
                let words = text.trim();
                if text.starts_with(char::is_whitespace) && gap != Gap::Break {
                    (gap, over) = (Gap::Space, over.both(*marks));
                }
                if words.is_empty() {
                    continue;
                }
                match units.last_mut() {
                    Some(Unit {
                        marks: of,
                        link: to,
                        body: Body::Text(before),
                        ..
                    }) if *of == *marks && *to == *link && gap != Gap::Break && over.both(*marks) == *marks => {
                        if gap == Gap::Space {
                            before.push(' ');
                        }
                        before.push_str(words);
                    }
                    _ => units.push(Unit {
                        gap,
                        over,
                        marks: *marks,
                        link: *link,
                        body: Body::Text(words.to_string()),
                    }),
                }
                (gap, over) = if text.ends_with(char::is_whitespace) {
                    (Gap::Space, *marks)
                } else {
                    (Gap::None, Marks::ALL)
                };
            }
        }
    }
    units
}

/// Code and links as units of their own. The marks of a whole link are around it where they go on beside it, and else within.
fn with_links(units: Vec<Unit>, links: &[String], place: Place) -> Vec<Unit> {
    let mut out: Vec<Unit> = Vec::with_capacity(units.len());
    let mut units = units.into_iter().peekable();
    while let Some(first) = units.next() {
        let Some((link, href)) = first.link.and_then(|link| Some((link, links.get(link)?))) else {
            out.push(coded(first));
            continue;
        };
        let mut within = vec![first];
        while let Some(next) = units.next_if(|unit| unit.link == Some(link)) {
            within.push(next);
        }
        let of_all = within[1..]
            .iter()
            .fold(within[0].marks, |all, unit| all.both(unit.marks));
        let beside = out
            .last()
            .map(|unit| unit.marks)
            .unwrap_or_default()
            .either(units.peek().map(|unit| unit.marks).unwrap_or_default());
        let around = Marks {
            code: false,
            ..of_all.both(beside)
        };
        let (gap, over) = (within[0].gap, within[0].over);
        within[0].gap = Gap::None;
        let within = within
            .into_iter()
            .map(|mut unit| {
                unit.marks = unit.marks.without(around);
                coded(unit)
            })
            .collect();
        let mut text = "[".to_string();
        write_units(&mut text, within, place);
        text.push_str("](");
        text.push_str(&destination(href));
        text.push(')');
        out.push(Unit {
            gap,
            over,
            marks: around,
            link: None,
            body: Body::Solid(text),
        });
    }
    out
}

/// A unit of code as one, any other as it is.
fn coded(unit: Unit) -> Unit {
    match unit.body {
        Body::Text(text) if unit.marks.code => Unit {
            marks: Marks {
                code: false,
                ..unit.marks
            },
            body: Body::Code(text),
            ..unit
        },
        _ => unit,
    }
}

/// Code in its fence, which is longer than any in it.
fn write_code(out: &mut String, text: &str, place: Place) {
    let fence = "`".repeat(longest_run(text) + 1);
    // a mark of its own beside the fence is parted from it by a space, which is not shown
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    // within a table's row the bar ends the cell, in code too
    let text = if matches!(place, Place::Cell { .. }) {
        Cow::Owned(text.replace('|', "\\|"))
    } else {
        Cow::Borrowed(text)
    };
    let _ = write!(out, "{fence}{pad}{text}{pad}{fence}");
}

/// The longest run of backticks in a text.
pub(super) fn longest_run(text: &str) -> usize {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// The marks that end and begin before a unit, and whether the letter on either side is written by its number.
#[derive(Clone, Debug, Default)]
struct Step {
    ends: Vec<Mark>,
    begins: Vec<Mark>,
    letter_before: bool,
    letter_after: bool,
}

/// The marks that are open.
#[derive(Clone, Default)]
struct Open {
    marks: Vec<Mark>,
    /// The place among them of the first whose stars were written in a row of three: those of a bold and an italic that began
    /// together, or of one that began where the other ended. A reader takes a later star within a word as the end of such a
    /// one.
    of_three: Option<usize>,
}

fn write_units(out: &mut String, units: Vec<Unit>, place: Place) {
    let mut units = with_signs_outside(units);
    let lasts = lasting(&units);
    let mut starred = vec![units.len(); units.len()];
    note_starred(&units, &mut starred, 0..units.len());
    let mut open = Open::default();
    let mut steps: Vec<Step> = Vec::with_capacity(units.len());
    let mut start = 0;
    while start < units.len() {
        let end = units[start + 1..]
            .iter()
            .position(|unit| unit.gap != Gap::None)
            .map_or(units.len(), |at| start + 1 + at);
        let opened = open.clone();
        if !steps_of_word(&units, (&lasts, &starred), start..end, &mut open, &mut steps) {
            // bold and italic that overlap within a word have no markdown: the bold stays
            for unit in &mut units[start..end] {
                unit.marks.italic = false;
            }
            open = opened;
            steps.truncate(start);
            note_starred(&units, &mut starred, start.saturating_sub(1)..end);
            steps_of_word(&units, (&lasts, &starred), start..end, &mut open, &mut steps);
        }
        start = end;
    }
    let mut code = String::new();
    for (at, (unit, step)) in units.iter().zip(&steps).enumerate() {
        for mark in &step.ends {
            out.push_str(mark.written());
        }
        match (unit.gap, place) {
            (Gap::None, _) => {}
            (Gap::Break, Place::Paragraph) => out.push_str("  \n"),
            (Gap::Break, Place::Cell { breaks: true }) => out.push_str("<br>"),
            _ => out.push(' '),
        }
        for mark in &step.begins {
            out.push_str(mark.written());
        }
        match &unit.body {
            Body::Code(text) => {
                code.push_str(text);
                // two of them side by side, with no mark between, would be read as one with a fence in it
                let goes_on = units.get(at + 1).is_some_and(|next| {
                    let begins = &steps[at + 1];
                    matches!(next.body, Body::Code(_))
                        && next.gap == Gap::None
                        && begins.ends.is_empty()
                        && begins.begins.is_empty()
                });
                if !goes_on {
                    write_code(out, &code, place);
                    code.clear();
                }
            }
            Body::Solid(markdown) => out.push_str(markdown),
            Body::Text(text) => {
                let next = units.get(at + 1).filter(|next| next.gap == Gap::None);
                let by_number = [
                    step.letter_after,
                    steps.get(at + 1).is_some_and(|next| next.letter_before),
                ];
                let before_link =
                    next.is_some_and(|next| matches!(&next.body, Body::Solid(text) if text.starts_with('[')));
                write_text(out, text, by_number, before_link);
            }
        }
    }
    for mark in open.marks.iter().rev() {
        out.push_str(mark.written());
    }
}

/// For each unit where the stretch of each mark that it is in ends.
fn lasting(units: &[Unit]) -> Vec<[usize; 3]> {
    let mut lasts = vec![[0; 3]; units.len()];
    let mut ends = [units.len(); 3];
    for (at, unit) in units.iter().enumerate().rev() {
        for (end, mark) in ends.iter_mut().zip(Mark::ALL) {
            if !unit.marks.has(mark) {
                *end = at;
            }
        }
        lasts[at] = ends;
    }
    lasts
}

/// For each unit of the range the next pair of units, from it on, with stars between them that are within a word or beside a
/// strike ([`has_stars_between`]), as the first of the two. What follows the range is noted already.
fn note_starred(units: &[Unit], starred: &mut [usize], range: std::ops::Range<usize>) {
    for at in range.rev() {
        starred[at] = match units.get(at + 1) {
            Some(next) if !has_stars_between(&units[at], next) => starred[at + 1],
            Some(_) => at,
            None => units.len(),
        };
    }
}

/// What ends and begins before each unit of a word (units with no space between them). False when stars that end marks
/// meet others so that they could be read with those: one place in a word, of three stars, is read as it is meant
/// (`**a***b*`).
fn steps_of_word(
    units: &[Unit],
    (lasts, stars_from): (&[[usize; 3]], &[usize]),
    word: std::ops::Range<usize>,
    open: &mut Open,
    steps: &mut Vec<Step>,
) -> bool {
    let first = word.start;
    // the places within the word with stars; and whether bold and italic began or ended together, or one ended where the other
    // began, whose stars could be read with those of another place
    let mut starred = 0;
    let mut together = false;
    let both = |marks: &[Mark]| marks.contains(&Mark::Bold) && marks.contains(&Mark::Italic);
    let has_italic = units[word.clone()].iter().any(|unit| unit.marks.italic);
    for at in word {
        let Unit { marks, over, .. } = units[at];
        let stays = |mark: &&Mark| marks.both(over).has(**mark);
        let mut kept = open.marks.iter().take_while(stays).count();
        let both_stay = |from: usize| kept > from + 1 && open.marks[from + 1] != Mark::Strike;
        if let Some(from) = open.of_three.filter(|from| at == first && !both_stay(*from)) {
            // the one that goes on ends at this space, and begins again, when there is such a star before its end
            open.of_three = None;
            let goes_on = open.marks[..kept].get(from);
            if goes_on.is_some_and(|mark| stars_from[at - 1] + 1 < lasts[at][*mark as usize]) {
                kept = from;
            }
        }
        let ends: Vec<Mark> = open.marks.drain(kept..).rev().collect();
        open.of_three = open.of_three.filter(|from| kept > *from);
        let mut begins: Vec<Mark> = Mark::ALL
            .into_iter()
            .filter(|mark| marks.has(*mark) && !open.marks.contains(mark))
            .collect();
        // what lasts longer is around what ends before it; the sort keeps the order of those that last as long
        begins.sort_by_key(|mark| std::cmp::Reverse(lasts[at][*mark as usize]));
        let (ending, beginning) = (stars(ends.iter().rev()), stars(begins.iter()));
        if at > first && ending > 0 && ending + beginning == 3 && beginning > 0 {
            open.of_three = Some(open.marks.len());
        } else if let Some(from) = begins.windows(2).position(|two| !two.contains(&Mark::Strike)) {
            open.of_three = Some(open.marks.len() + from);
        }
        open.marks.extend(&begins);
        if at == first {
            together = both(&open.marks);
        } else {
            let meet = ending > 0 && beginning > 0;
            together |= meet || both(&ends) || both(&begins);
            starred += usize::from(ends.iter().chain(&begins).any(|mark| *mark != Mark::Strike));
            if has_italic && ((meet && ending + beginning > 3) || (together && starred > 1)) {
                return false;
            }
        }
        steps.push(Step {
            ends,
            begins,
            ..Step::default()
        });
    }
    for at in first + 1..steps.len() {
        // a letter that is all of its unit is by number for the marks on both its sides
        let mut check = at;
        while check > first && letters_by_number(units, steps, check) {
            check -= 1;
        }
    }
    true
}

/// Whether stars are written between two units within a word, or beside a strike: where bold or italic begins or ends, or
/// where a strike does around one of the two within the other.
fn has_stars_between(before: &Unit, after: &Unit) -> bool {
    let (one, other) = (before.marks, after.marks);
    let strike = one.strike != other.strike;
    let stars = one.bold != other.bold || one.italic != other.italic || (strike && one.bold && one.italic);
    stars && (strike || after.gap == Gap::None)
}

/// How many stars the marks are written with, up to one that is written with others.
fn stars<'m>(marks: impl Iterator<Item = &'m Mark>) -> usize {
    let stars = marks.take_while(|mark| **mark != Mark::Strike);
    stars.map(|mark| mark.written().len()).sum()
}

/// Write the letters beside the marks before the unit at `at` by number where the marks are read as they are meant only so: a
/// number ends with a sign. True when that is all of the unit before, so that the marks before it are looked at again.
fn letters_by_number(units: &[Unit], steps: &mut [Step], at: usize) -> bool {
    let step = &steps[at];
    let all: Vec<(Mark, bool)> = (step.ends.iter().map(|mark| (*mark, false)))
        .chain(step.begins.iter().map(|mark| (*mark, true)))
        .collect();
    let same = |one: Mark, other: Mark| (one == Mark::Strike) == (other == Mark::Strike);
    let (left, right) = (
        edge(units, steps, at - 1, Side::End),
        edge(units, steps, at, Side::Start),
    );
    let (mut before, mut after) = (false, false);
    let runs: Vec<&[(Mark, bool)]> = all.chunk_by(|one, other| same(one.0, other.0)).collect();
    for (index, run) in runs.iter().enumerate() {
        // a run beside another has its mark there, which is a sign
        let left = if index == 0 { left } else { Edge::Sign };
        let mut right = if index + 1 == runs.len() { right } else { Edge::Sign };
        let has_end = run.iter().any(|(_, begins)| !begins);
        let has_begin = run.iter().any(|(_, begins)| *begins);
        if has_end && left != Edge::Letter && right != Edge::Sign {
            after = true;
            right = Edge::Sign;
        }
        if has_begin && right != Edge::Letter && left != Edge::Sign {
            before = true;
            after |= has_end && right != Edge::Sign;
        }
    }
    steps[at].letter_before |= before;
    steps[at].letter_after |= after;
    before && units[at - 1].body.is_one_letter()
}

/// What is at the edge of the unit at `at` as it is written.
fn edge(units: &[Unit], steps: &[Step], at: usize, side: Side) -> Edge {
    let start = steps[at].letter_after;
    let end = steps.get(at + 1).is_some_and(|step| step.letter_before);
    let one = units[at].body.is_one_letter();
    let by_number = match side {
        Side::Start => start || (one && end),
        Side::End => end || (one && start),
    };
    if by_number {
        Edge::Sign
    } else {
        units[at].body.edge(side)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Start,
    End,
}

/// What is at the edge of a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Letter,
    Sign,
    /// Neither for certain, as readers differ on what a sign is.
    Other,
}

impl Edge {
    fn of(c: char) -> Self {
        if c.is_alphanumeric() {
            Self::Letter
        } else if c.is_ascii_punctuation() {
            Self::Sign
        } else {
            Self::Other
        }
    }
}

impl Body {
    fn is_one_letter(&self) -> bool {
        matches!(self, Self::Text(text) if text.chars().nth(1).is_none())
    }

    fn edge(&self, side: Side) -> Edge {
        match self {
            Self::Code(_) | Self::Solid(_) => Edge::Sign,
            Self::Text(text) => {
                let edge = match side {
                    Side::Start => text.chars().next(),
                    Side::End => text.chars().next_back(),
                };
                edge.map_or(Edge::Other, Edge::of)
            }
        }
    }
}

/// Whether a sign is written outside a mark at whose edge it is: those of ASCII, and the quotes, dashes and full stops of
/// other scripts.
fn is_movable(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
}

/// The units with a sign at the edge of a mark taken out of it, where a letter follows or goes before: `**Note:**text` ends no
/// bold, and `**Note**:text` does.
fn with_signs_outside(units: Vec<Unit>) -> Vec<Unit> {
    let mut out: Vec<Unit> = Vec::with_capacity(units.len());
    for mut unit in units {
        let Some(before) = out.last_mut().filter(|_| unit.gap == Gap::None) else {
            out.push(unit);
            continue;
        };
        let marks = before.marks.both(unit.marks);
        let mut moved = None;
        // a space that was beside the sign is then at the mark's edge, so it is taken out too
        let mut space_before = false;
        if before.marks.without(unit.marks).any() && unit.body.edge(Side::Start) != Edge::Sign {
            if let Body::Text(text) = &mut before.body {
                if text.ends_with(is_movable) {
                    moved = text.pop();
                    space_before = text.ends_with(' ');
                    text.truncate(text.trim_end().len());
                }
            }
        }
        if moved.is_none() && unit.marks.without(before.marks).any() && before.body.edge(Side::End) != Edge::Sign {
            if let Body::Text(text) = &mut unit.body {
                if text.starts_with(is_movable) {
                    moved = Some(text.remove(0));
                    if text.starts_with(' ') {
                        *text = text.trim_start().to_string();
                        (unit.gap, unit.over) = (Gap::Space, unit.marks);
                    }
                }
            }
        }
        if let Some(sign) = moved {
            let (mut gap, mut over) = if space_before {
                (Gap::Space, before.marks)
            } else {
                (Gap::None, Marks::ALL)
            };
            if before.is_empty() {
                (gap, over) = (before.gap, before.over);
                out.pop();
            }
            out.push(Unit {
                gap,
                over,
                marks,
                link: None,
                body: Body::Text(sign.to_string()),
            });
        }
        if !unit.is_empty() {
            out.push(unit);
        }
    }
    out
}

impl Unit {
    fn is_empty(&self) -> bool {
        matches!(&self.body, Body::Text(text) if text.is_empty())
    }
}

/// Text with the marks of markdown in it escaped, so it is shown as it is; its first and last letter by its number where
/// `by_number` says so.
fn write_text(out: &mut String, text: &str, by_number: [bool; 2], before_link: bool) {
    let last = text.char_indices().next_back().map_or(0, |(at, _)| at);
    for (at, c) in text.char_indices() {
        if (at == 0 && by_number[0]) || (at == last && by_number[1]) {
            let _ = write!(out, "&#{};", u32::from(c));
            continue;
        }
        let marks = matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~')
            || (c == '&' && names_character(&text[at + 1..]))
            || (c == '!' && at == last && before_link);
        if marks {
            out.push('\\');
        }
        out.push(c);
    }
}

/// `text` escaped as the words of a block.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    write_text(&mut out, text, [false; 2], false);
    out
}

/// Whether what follows a `&` makes it the name of a character; a number is no matter, as its `#` is escaped.
fn names_character(rest: &str) -> bool {
    let length = rest.bytes().take(32).take_while(u8::is_ascii_alphanumeric).count();
    length > 0 && rest.as_bytes().get(length) == Some(&b';')
}

/// A paragraph's line with a mark at its start escaped that would begin a block: a list's, or the underline of a heading or a
/// rule.
pub(super) fn line_start(line: &str) -> String {
    let after = |at: usize| line[at..].chars().next();
    let ends = |at: usize| after(at).is_none_or(char::is_whitespace);
    let only = |of: &[char]| line.chars().all(|c| of.contains(&c) || c.is_whitespace());
    let escaped = match after(0) {
        Some('-') => ends(1) || only(&['-', ':']),
        Some('+') => ends(1),
        Some('=') => only(&['=']),
        Some(':') => only(&['-', ':']),
        _ => false,
    };
    if escaped {
        return format!("\\{line}");
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let mark = line.as_bytes().get(digits);
    if (1..=9).contains(&digits) && matches!(mark, Some(b'.' | b')')) && ends(digits + 1) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_string()
}

/// A URL as a link's or an image's destination: what would end it, or a table's cell, percent-encoded. `Url` has done so
/// for most of an `http` URL, and for nearly nothing of a `mailto` one.
pub(super) fn destination(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        if matches!(c, ' ' | '(' | ')' | '<' | '>' | '\\' | '|' | '`' | '"') || c.is_ascii_control() {
            let _ = write!(out, "%{:02X}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}
