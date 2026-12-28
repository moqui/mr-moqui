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

//! The HTML an office document is written as while it is read, for `moqui_lib::html_md` to make Markdown of: the words of a
//! paragraph with their marks, and the paragraphs, lists and tables of the document. An office file has no lists as HTML has
//! them, only paragraphs that say their level and number: those next to each other are made one here.

use std::rc::Rc;

use super::super::Result;
use super::{words_of, PAGE};

/// The levels a list has.
pub(super) const LEVELS: usize = 9;
/// The most HTML that is written: far more than a page of any document needs, as its Markdown is held to [`PAGE`].
const MOST: usize = 32 * PAGE;
/// The most cells there are in a page, each of which takes two bytes at least.
pub(super) const PAGE_CELLS: usize = PAGE / 2;
/// The most empty cells that one cell's count is written as.
const MOST_CELLS: usize = 256;
/// How often a cell or a row that shows nothing is repeated.
const MOST_EMPTY: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

impl Marks {
    fn write(self, html: &mut String, closes: bool) {
        let mut tags = [
            (self.bold, "strong>"),
            (self.italic, "em>"),
            (self.strike, "s>"),
            (self.code, "code>"),
        ];
        if closes {
            tags.reverse();
        }
        for (_, tag) in tags.iter().filter(|(on, _)| *on) {
            html.push_str(if closes { "</" } else { "<" });
            html.push_str(tag);
        }
    }
}

/// How many styles one is based on, one on the other.
pub(super) const MOST_BASES: usize = 32;

/// What a style makes of a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Plain,
    Title,
    Quote,
    Code,
    /// More of an item of a list, when it has no number of its own.
    More,
}

/// What a run or a style says of its words, where it says it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Look {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub strike: Option<bool>,
    pub hidden: Option<bool>,
}

impl Look {
    /// With what `base` says where this says nothing.
    pub fn or(self, base: Self) -> Self {
        Self {
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            strike: self.strike.or(base.strike),
            hidden: self.hidden.or(base.hidden),
        }
    }
}

/// The number of a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// It has none.
    None,
    Point,
    Number(u32),
}

/// Text as HTML has it, in an attribute too.
fn escape(text: &str, html: &mut String) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '"' => html.push_str("&quot;"),
            c => html.push(c),
        }
    }
}

/// The words of a paragraph, and what stands beside it.
#[derive(Default)]
pub(super) struct Words {
    html: String,
    marks: Marks,
    link: Option<Rc<str>>,
    shown: usize,
    /// Whether there is a word or a picture.
    is_some: bool,
    /// The text boxes that hang on the paragraph, which follow it.
    pub after: Html,
}

impl Words {
    pub fn is_empty(&self) -> bool {
        !self.is_some
    }

    pub fn html(&self) -> &str {
        &self.html
    }

    fn set(&mut self, marks: Marks, link: Option<&Rc<str>>) {
        let same_link = match (&self.link, link) {
            (None, None) => true,
            (Some(open), Some(link)) => Rc::ptr_eq(open, link),
            _ => false,
        };
        if same_link && self.marks == marks {
            return;
        }
        std::mem::take(&mut self.marks).write(&mut self.html, true);
        if !same_link {
            if self.link.take().is_some() {
                self.html.push_str("</a>");
            }
            if let Some(link) = link {
                self.html.push_str("<a href=\"");
                escape(link, &mut self.html);
                self.html.push_str("\">");
                self.link = Some(Rc::clone(link));
            }
        }
        marks.write(&mut self.html, false);
        self.marks = marks;
    }

    fn check(&self) -> Result {
        if self.html.len() > MOST || self.shown > PAGE {
            return Err("limit");
        }
        Ok(())
    }

    pub fn text(&mut self, text: &str, marks: Marks, link: Option<&Rc<str>>) -> Result {
        // a space of its own takes no mark, and shows no link
        if !text.trim().is_empty() {
            self.set(marks, link);
            self.is_some = true;
            self.shown += text.bytes().filter(|byte| *byte > b' ').count();
        }
        escape(text, &mut self.html);
        self.check()
    }

    /// More words, after a space.
    pub fn join(&mut self, mut other: Words) {
        self.set(Marks::default(), None);
        self.html.push(' ');
        other.set(Marks::default(), None);
        self.html.push_str(&other.html);
        self.shown += other.shown;
        self.is_some |= other.is_some;
    }

    /// The sign of the note with this number.
    pub fn note(&mut self, number: usize) -> Result {
        self.text(&format!("[{number}]"), Marks::default(), None)
    }

    pub fn line_break(&mut self) {
        self.html.push_str("<br>");
    }

    pub fn picture(&mut self, source: &str, alternative: &str, link: Option<&Rc<str>>) -> Result {
        self.set(Marks::default(), link);
        self.is_some = true;
        self.html.push_str("<img src=\"");
        escape(source, &mut self.html);
        self.html.push_str("\" alt=\"");
        escape(alternative, &mut self.html);
        self.html.push_str("\">");
        self.check()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Plain,
    Heading(u8),
    Quote,
    /// A line of a preformatted text.
    Code,
    /// An item of a list, with its number when it has one.
    Item {
        level: usize,
        number: Option<u32>,
    },
    /// More of the item of this level, or of the last one; where there is none a paragraph.
    More {
        level: usize,
    },
}

impl Block {
    /// What a paragraph of Word is, by the level of its heading, its style and its number. `follows` is one that says it has no
    /// number, as a paragraph between the items of a list does.
    pub fn of(heading: Option<u8>, kind: Kind, (level, mark): (usize, Mark), follows: bool) -> Self {
        match (heading, kind, mark) {
            (Some(level), _, _) => Block::Heading(level),
            (None, Kind::Title, _) => Block::Heading(1),
            (None, _, Mark::Point) => Block::Item { level, number: None },
            (None, _, Mark::Number(number)) => Block::Item {
                level,
                number: Some(number),
            },
            (None, Kind::Quote, _) => Block::Quote,
            (None, Kind::Code, _) => Block::Code,
            // in the item before it, whatever its level is
            (None, Kind::More, _) => Block::More { level: LEVELS },
            (None, Kind::Plain, _) if follows => Block::More { level: LEVELS },
            (None, Kind::Plain, _) => Block::Plain,
        }
    }
}

/// What paragraphs next to each other are together in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Group {
    #[default]
    None,
    Quote,
    Code,
}

struct List {
    level: usize,
    /// The number of its next item; none when it is a list of points.
    next: Option<u32>,
}

/// The paragraphs, lists and tables written so far.
#[derive(Default)]
pub(super) struct Html {
    out: String,
    shown: usize,
    group: Group,
    lists: Vec<List>,
    /// How many cells are open.
    cells: usize,
}

impl Html {
    /// What a cell holds, for one that is written before its table is.
    pub fn of_cell() -> Self {
        Self {
            cells: 1,
            ..Self::default()
        }
    }

    pub fn paragraph(&mut self, block: Block, mut words: Words) -> Result {
        words.set(Marks::default(), None);
        if words.is_empty() {
            // an empty line of a preformatted text is a line of it
            if (block, self.group) == (Block::Code, Group::Code) {
                self.out.push('\n');
            }
        } else {
            self.begin(block);
            self.out.push_str(&words.html);
            self.out.push_str(match block {
                Block::Heading(1) => "</h1>",
                Block::Heading(2) => "</h2>",
                Block::Heading(3) => "</h3>",
                Block::Heading(4) => "</h4>",
                Block::Heading(5) => "</h5>",
                Block::Heading(_) => "</h6>",
                Block::Code => "\n",
                _ => "</p>",
            });
            self.shown += words.shown;
        }
        if !words.after.is_empty() {
            self.append(words.after)?;
        }
        self.check()
    }

    fn check(&self) -> Result {
        if self.out.len() > MOST || self.shown > PAGE {
            return Err("limit");
        }
        Ok(())
    }

    fn begin(&mut self, block: Block) {
        self.gather(match block {
            Block::Quote => Group::Quote,
            Block::Code => Group::Code,
            _ => Group::None,
        });
        match block {
            // a cell has no lists in Markdown, so the sign is a word of it
            Block::Item { number, .. } if self.cells > 0 => {
                self.out.push_str("<p>");
                match number {
                    Some(number) => self.out.push_str(&format!("{number}. ")),
                    None => self.out.push_str("\u{2022} "),
                }
            }
            Block::Item { level, number } => {
                self.item(level, number);
                self.out.push_str("<p>");
            }
            Block::More { level } => {
                self.end_lists(level + 1);
                self.out.push_str("<p>");
            }
            Block::Heading(level) => {
                self.end_lists(0);
                self.out.push_str(&format!("<h{}>", level.clamp(1, 6)));
            }
            Block::Plain | Block::Quote => {
                self.end_lists(0);
                self.out.push_str("<p>");
            }
            Block::Code => self.end_lists(0),
        }
    }

    fn gather(&mut self, group: Group) {
        if self.group == group {
            return;
        }
        self.out.push_str(match self.group {
            Group::None => "",
            Group::Quote => "</blockquote>",
            Group::Code => "</pre>",
        });
        if group != Group::None {
            self.end_lists(0);
        }
        self.out.push_str(match group {
            Group::None => "",
            Group::Quote => "<blockquote>",
            Group::Code => "<pre>",
        });
        self.group = group;
    }

    /// End the lists of `level` and deeper.
    fn end_lists(&mut self, level: usize) {
        while let Some(list) = self.lists.pop_if(|list| list.level >= level) {
            self.out.push_str(if list.next.is_some() {
                "</li></ol>"
            } else {
                "</li></ul>"
            });
        }
    }

    fn item(&mut self, level: usize, number: Option<u32>) {
        self.end_lists(level + 1);
        // a list goes on as long as its numbers do
        if self
            .lists
            .last()
            .is_some_and(|list| list.level == level && list.next != number)
        {
            self.end_lists(level);
        }
        let next = number.map(|number| number.saturating_add(1));
        match self.lists.last_mut().filter(|list| list.level == level) {
            Some(list) => {
                list.next = next;
                self.out.push_str("</li><li>");
            }
            None => {
                self.lists.push(List { level, next });
                match number {
                    Some(number) => self.out.push_str(&format!("<ol start=\"{number}\"><li>")),
                    None => self.out.push_str("<ul><li>"),
                }
            }
        }
    }

    /// End all that is open but the tables, so that a list that follows is another.
    pub fn settle(&mut self) {
        self.gather(Group::None);
        self.end_lists(0);
    }

    pub fn rule(&mut self) {
        self.settle();
        self.out.push_str("<hr>");
    }

    pub fn begin_table(&mut self) {
        self.settle();
        self.out.push_str("<table>");
    }

    pub fn end_table(&mut self) {
        self.out.push_str("</table>");
    }

    pub fn begin_row(&mut self) {
        self.out.push_str("<tr>");
    }

    pub fn end_row(&mut self) {
        self.out.push_str("</tr>");
    }

    pub fn begin_cell(&mut self, columns: usize, rows: usize) -> Result {
        self.cells += 1;
        self.out.push_str("<td");
        for (name, count) in [("colspan", columns), ("rowspan", rows)] {
            if count > 1 {
                self.out.push_str(&format!(" {name}=\"{}\"", count.min(MOST_CELLS)));
            }
        }
        self.out.push('>');
        self.check()
    }

    pub fn end_cell(&mut self) {
        self.settle();
        self.cells = self.cells.saturating_sub(1);
        self.out.push_str("</td>");
    }

    pub fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    /// The place of what comes next, for [`Html::repeat`].
    pub fn place(&self) -> (usize, usize) {
        (self.out.len(), self.shown)
    }

    /// What was written from `place` on is there this many times, but not so often when it shows nothing.
    pub fn repeat(&mut self, place: (usize, usize), times: usize) -> Result {
        let (from, shown) = (place.0.min(self.out.len()), self.shown - place.1);
        let more = if shown == 0 { times.min(MOST_EMPTY) } else { times }.saturating_sub(1);
        if (self.out.len() - from).saturating_mul(more) > MOST {
            return Err("limit");
        }
        let written = self.out[from..].repeat(more);
        self.out.push_str(&written);
        self.shown += shown * more;
        self.check()
    }

    /// What was written apart from this follows it, in the item or the cell that is open.
    pub fn append(&mut self, other: Html) -> Result {
        self.gather(Group::None);
        self.shown += other.shown;
        self.out.push_str(&other.finish());
        self.check()
    }

    /// The notes of a document, in the order of their numbers, after its text.
    pub fn notes(&mut self, notes: Vec<Html>) -> Result {
        if notes.is_empty() {
            return Ok(());
        }
        self.rule();
        self.out.push_str("<ol>");
        for note in notes {
            self.out.push_str("<li>");
            self.append(note)?;
            self.out.push_str("</li>");
        }
        self.out.push_str("</ol>");
        Ok(())
    }

    pub fn finish(mut self) -> String {
        self.settle();
        self.out
    }
}

/// The slides of a presentation, each under its title.
pub(super) struct Slides<'a> {
    /// What a slide without a title is called, with `${number}`.
    called: &'a str,
    pub html: Html,
    /// The title of the first slide; none before it is there, or when it has none.
    title: Option<String>,
}

impl<'a> Slides<'a> {
    pub fn new(called: &'a str) -> Self {
        Self {
            called,
            html: Html::default(),
            title: None,
        }
    }

    pub fn add(&mut self, number: usize, mut title: Words, slide: Html) -> Result {
        self.title.get_or_insert_with(|| words_of(title.html()));
        if title.is_empty() {
            let called = self.called.replace("${number}", &number.to_string());
            title.text(&called, Marks::default(), None)?;
        }
        self.html.paragraph(Block::Heading(2), title)?;
        self.html.append(slide)
    }

    /// The title of the presentation, that of its first slide.
    pub fn title(&mut self) -> String {
        self.title.take().unwrap_or_default()
    }
}
