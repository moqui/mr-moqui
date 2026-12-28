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

//! An RTF file made a page. Its text comes with all that is said of it in the same groups, so the words of a paragraph are
//! written as they come, and what the paragraph is when it ends. What a page has no place for is counted, as for a Word
//! document.

use std::cell::RefCell;

use super::super::rtf::{is_aside, is_equation_property, is_shown_with_star, walk, Item};
use super::super::Result;
use super::blocks::{Block, Html, Kind, Look, Mark, Marks, Words};
use super::docx_styles::{ListOf, Styles as NoStyles};
use super::ooxml::equation_sign;
use super::rtf_tables::{heading, read_look, ListTables, RowEnds, Styles, Table};
use super::word::{shown_sign, Fields};
use super::{leading_heading, one_line, page, whole, words_of, Converted, Kept, Pick, ATTACHMENTS};
use super::{CODE_PAGE, COMMENTS, DELETED, EQUATIONS, HEADERS, HEADING_NUMBERS, HIDDEN, NUMBERING, OBJECTS};
use super::{PICTURES_MISSING, SYMBOLS};
use crate::document::Document;

/// How deep tables may be in each other; one deeper is in the last.
const DEEPEST_TABLE: usize = 8;
/// The most bytes of a title, a list's sign or a picture's words that are looked at.
const SHORT: usize = 4_000;

pub(in crate::document) fn read(bytes: &[u8], doc: &mut Document) -> Result<Converted> {
    let mut reader = Reader::default();
    walk(bytes, doc, |_, item| reader.item(item))?;
    let Reader {
        story,
        notes,
        mut lists,
        title,
        own_title,
        mut kept,
        ..
    } = reader;
    let mut html = story.html;
    html.notes(notes)?;
    for _ in &lists.lists().simpler {
        kept.note(NUMBERING);
    }
    let kept = RefCell::new(kept);
    // the pictures are kept already: each address is the one it was given
    let section = page(&html.finish(), Pick::All, &kept, &|at| {
        at.starts_with(ATTACHMENTS).then(|| at.to_string())
    })?;
    let titles = [title, leading_heading(&section.markdown), one_line(&own_title)];
    let title = titles.into_iter().find(|title| !title.is_empty()).unwrap_or_default();
    Ok(whole("rtf", title, section, kept.into_inner()))
}

/// What the text of a group is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Page,
    /// Nothing of the page.
    Aside,
    Header,
    /// About the file, and its title there.
    Info,
    Title,
    Styles,
    Lists,
    /// What a field is told to show.
    Instruction,
    /// The number or the sign of a paragraph, as it is shown.
    Sign,
    /// A drawn shape or what a picture says of itself, with the name and the value of each property.
    Shape,
    PropertyName,
    PropertyValue,
    /// The bytes of a picture.
    Picture,
    EquationProperty,
    EquationSign,
}

/// What a group says of the text in it, and those in it until they say otherwise.
#[derive(Clone, Copy, Default)]
struct State {
    place: Place,
    look: Look,
    is_deleted: bool,
    character_style: i32,
    style: i32,
    /// The outline level the paragraph says it has, else that of its style.
    outline: Option<i32>,
    list: Option<i32>,
    level: usize,
    is_in_table: bool,
    /// How deep the table is in others, from 1.
    depth: Option<i32>,
    /// Whether the rows that are described are those of a table in a cell.
    is_of_inner_table: bool,
}

/// What ends with a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    Styles,
    Field,
    Instruction,
    Note,
    TextBox,
    Shape,
    Picture,
    Bracket,
}

/// A text with paragraphs of its own: the document, a text box or a note.
#[derive(Default)]
struct Story {
    html: Html,
    words: Words,
    fields: Fields,
    /// The tables that are open, one in the other.
    tables: Vec<Table>,
    /// The number or the sign that is shown before the paragraph.
    sign: Option<String>,
    /// The shapes that are open, and the picture in them.
    drawings: Vec<Drawing>,
    is_note: bool,
}

/// A picture or a shape that is read.
#[derive(Default)]
struct Drawing {
    /// The property that is read.
    name: String,
    /// What is said of the picture for who does not see it.
    alternative: String,
    bytes: Vec<u8>,
    half: Option<u8>,
    /// The address of the picture in a shape, or that it is not kept.
    picture: Option<Option<String>>,
}

#[derive(Default)]
struct Reader {
    kept: Kept,
    state: State,
    groups: Vec<(State, Option<Ends>)>,
    /// Whether what is named next is to be left out by who does not know it.
    is_starred: bool,
    styles: Styles,
    lists: ListTables,
    /// How far a list is that the file has no table for, with its level.
    counted: Option<(usize, u32)>,
    /// The words of the first paragraph that is a title, and the title among the file's properties.
    title: String,
    own_title: String,
    /// The text that is read, and those it is in.
    story: Story,
    around: Vec<Story>,
    notes: Vec<Html>,
    row: RowEnds,
    inner_row: RowEnds,
    cells: usize,
}

impl Story {
    /// Where the next paragraph goes.
    fn html(&mut self) -> &mut Html {
        match self.tables.last_mut() {
            Some(table) => &mut table.cell,
            None => &mut self.html,
        }
    }
}

impl Reader {
    fn item(&mut self, item: Item<'_>) -> Result {
        let is_starred = std::mem::take(&mut self.is_starred);
        // the tables ahead of the text are read apart, all but the end of their own group
        let is_within = self
            .groups
            .last()
            .is_some_and(|(around, _)| around.place == self.state.place);
        if !matches!(item, Item::Close) || is_within {
            match self.state.place {
                Place::Styles => self.styles.item(&item),
                Place::Lists => self.lists.item(&item),
                _ => {}
            }
        }
        match item {
            Item::Open => self.groups.push((self.state, None)),
            Item::Close => return self.close(),
            Item::Star => self.is_starred = true,
            Item::Word(word, number) => return self.word(word, number, is_starred),
            Item::Text(text) => return self.text(text),
            Item::Sign { font, sign } => return self.sign(font, sign),
            Item::Binary(data) => {
                if let (Place::Picture, Some(drawing)) = (self.state.place, self.story.drawings.last_mut()) {
                    drawing.bytes.extend_from_slice(data);
                }
            }
            Item::Guessed => self.kept.note_once(CODE_PAGE),
        }
        Ok(())
    }

    fn close(&mut self) -> Result {
        let Some((state, ends)) = self.groups.pop() else {
            return Ok(());
        };
        match ends {
            Some(Ends::Styles) => self.styles.end(),
            Some(Ends::Field) => self.story.fields.end(),
            Some(Ends::Instruction) => {
                let sign = self.story.fields.sign();
                self.story.fields.show();
                if let Some((font, sign)) = sign {
                    self.state = state;
                    self.shown_sign(&font, sign)?;
                }
            }
            Some(Ends::Bracket) => self.words(")")?,
            Some(Ends::Note) => {
                let html = self.end_story()?;
                self.notes.push(html);
            }
            Some(Ends::TextBox) => {
                let html = self.end_story()?;
                self.story.words.after.append(html)?;
            }
            Some(Ends::Shape) => {
                let drawing = self.story.drawings.pop().unwrap_or_default();
                if let Some(address) = drawing.picture {
                    self.picture(address, &drawing.alternative)?;
                }
            }
            Some(Ends::Picture) => self.end_picture()?,
            None => {}
        }
        if self.groups.is_empty() {
            self.end_paragraph()?;
            self.settle(0)?;
        }
        self.state = state;
        Ok(())
    }

    fn begin(&mut self, ends: Ends) {
        if let Some((_, open)) = self.groups.last_mut() {
            *open = Some(ends);
        }
    }

    fn begin_story(&mut self, ends: Ends) {
        self.begin(ends);
        let story = Story {
            is_note: ends == Ends::Note,
            ..Story::default()
        };
        self.around.push(std::mem::replace(&mut self.story, story));
        self.state = State::default();
    }

    fn end_story(&mut self) -> Result<Html> {
        self.end_paragraph()?;
        self.settle(0)?;
        let around = self.around.pop().unwrap_or_default();
        Ok(std::mem::replace(&mut self.story, around).html)
    }

    // ---------- words of the file ----------

    fn word(&mut self, word: &str, number: Option<i32>, is_starred: bool) -> Result {
        match self.state.place {
            Place::Aside | Place::Styles | Place::Lists => return Ok(()),
            Place::Info | Place::Title => {
                match word {
                    // the last one is in Unicode
                    "title" => {
                        self.own_title.clear();
                        self.state.place = Place::Title;
                    }
                    "upr" | "ud" => {}
                    _ => self.state.place = Place::Aside,
                }
                return Ok(());
            }
            Place::Shape | Place::PropertyName | Place::PropertyValue => {
                self.shape_word(word, is_starred);
                return Ok(());
            }
            Place::Picture => {
                match word {
                    "picprop" => self.state.place = Place::Shape,
                    _ if is_starred => self.state.place = Place::Aside,
                    _ => {}
                }
                return Ok(());
            }
            Place::EquationProperty | Place::EquationSign => {
                if word == "mchr" {
                    self.state.place = Place::EquationSign;
                }
                return Ok(());
            }
            Place::Header => {
                let has_no_words = matches!(
                    word,
                    "fldinst" | "pict" | "object" | "shpinst" | "do" | "annotation" | "footnote"
                );
                if has_no_words || is_starred || is_aside(word) {
                    self.state.place = Place::Aside;
                }
                return Ok(());
            }
            Place::Page | Place::Instruction | Place::Sign => {}
        }
        if self.destination(word, is_starred)? || self.state.place != Place::Page {
            return Ok(());
        }
        let is_on = number != Some(0);
        let state = &mut self.state;
        match word {
            "par" | "sect" => self.end_paragraph()?,
            "line" | "page" | "column" => {
                if !self.story.fields.hide() {
                    self.story.words.line_break();
                }
            }
            "tab" => self.words("\t")?,
            "pard" => {
                *state = State {
                    place: state.place,
                    look: state.look,
                    is_deleted: state.is_deleted,
                    character_style: state.character_style,
                    is_of_inner_table: state.is_of_inner_table,
                    ..State::default()
                }
            }
            "s" => state.style = number.unwrap_or_default(),
            "outlinelevel" => state.outline = number,
            "ls" => state.list = number,
            "ilvl" => {
                state.level = number
                    .and_then(|level| usize::try_from(level).ok())
                    .unwrap_or_default()
                    .min(8)
            }
            "intbl" => state.is_in_table = is_on,
            "itap" => state.depth = number,
            "plain" => {
                state.look = Look::default();
                state.is_deleted = false;
                state.character_style = 0;
            }
            "cs" => state.character_style = number.unwrap_or_default(),
            "deleted" => state.is_deleted = is_on,
            "trowd" | "trleft" | "cellx" => {
                let row = if state.is_of_inner_table {
                    &mut self.inner_row
                } else {
                    &mut self.row
                };
                row.read(word, number);
            }
            "cell" | "nestcell" => self.end_cell(word == "nestcell")?,
            "row" | "nestrow" => self.end_row(word == "nestrow")?,
            _ => read_look(&mut state.look, word, number),
        }
        Ok(())
    }

    /// A word that says what the text of its group is. Whether it is one.
    fn destination(&mut self, word: &str, is_starred: bool) -> Result<bool> {
        let is_hidden = self.story.fields.hide();
        match word {
            "info" => self.state.place = Place::Info,
            "stylesheet" => {
                self.begin(Ends::Styles);
                self.state.place = Place::Styles;
            }
            "listtable" | "listoverridetable" => self.state.place = Place::Lists,
            "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr" | "footerf" => {
                self.state.place = Place::Header;
            }
            "annotation" => {
                self.kept.note(COMMENTS);
                self.state.place = Place::Aside;
            }
            "object" => {
                self.kept.note(OBJECTS);
                self.state.place = Place::Aside;
            }
            "field" => {
                self.story.fields.begin(String::new());
                self.begin(Ends::Field);
            }
            "fldinst" if self.story.fields.is_told() => self.state.place = Place::Aside,
            "fldinst" => {
                self.begin(Ends::Instruction);
                self.state.place = Place::Instruction;
            }
            // a sign is shown already
            "fldrslt" if self.story.fields.is_sign() => self.state.place = Place::Aside,
            "fldrslt" => self.story.fields.show(),
            // a note in a note is of no file, and one of a hidden text is hidden with it
            "footnote" if is_hidden || self.is_in_note() || self.state.place != Place::Page => {
                self.state.place = Place::Aside;
            }
            "footnote" => {
                self.story.words.note(self.notes.len() + 1)?;
                self.begin_story(Ends::Note);
            }
            "listtext" | "pntext" => {
                self.story.sign = Some(String::new());
                self.state.place = Place::Sign;
            }
            "shpinst" | "do" if self.state.place == Place::Page => self.begin_shape(),
            "pict" if self.state.place == Place::Page => self.begin_picture(),
            "pict" | "shpinst" | "do" => self.state.place = Place::Aside,
            "mmath" => self.kept.note(EQUATIONS),
            "mden" | "msup" | "msub" | "md" => {
                let sign = word
                    .strip_prefix('m')
                    .and_then(|name| equation_sign(name, &Default::default()));
                if let Some(sign) = sign {
                    self.words(sign.encode_utf8(&mut [0; 4]))?;
                }
                if word == "md" {
                    self.begin(Ends::Bracket);
                }
            }
            "nesttableprops" => self.state.is_of_inner_table = true,
            _ if is_equation_property(word) => self.state.place = Place::EquationProperty,
            _ if is_aside(word) || (is_starred && !is_shown_with_star(word)) => self.state.place = Place::Aside,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn is_in_note(&self) -> bool {
        self.story.is_note || self.around.iter().any(|story| story.is_note)
    }

    /// A word of a drawn shape, or of what a picture says of itself.
    fn shape_word(&mut self, word: &str, is_starred: bool) {
        match word {
            "sn" => {
                if let Some(drawing) = self.story.drawings.last_mut() {
                    drawing.name.clear();
                }
                self.state.place = Place::PropertyName;
            }
            "sv" => self.state.place = Place::PropertyValue,
            "shptxt" | "dptxbxtext" if self.state.place == Place::Shape && !self.story.fields.hide() => {
                self.begin_story(Ends::TextBox);
            }
            "pict" => self.begin_picture(),
            // one of a group of shapes
            "shpinst" => self.begin_shape(),
            _ if is_aside(word) || (is_starred && word != "shppict") => {
                self.state.place = Place::Aside;
            }
            _ => {}
        }
    }

    // ---------- text ----------

    fn text(&mut self, text: &str) -> Result {
        let short = |to: &mut String| {
            if to.len() + text.len() <= SHORT {
                to.push_str(text);
            }
        };
        match self.state.place {
            Place::Page => return self.words(text),
            Place::Header if !text.trim().is_empty() => self.kept.note_once(HEADERS),
            Place::Title => short(&mut self.own_title),
            Place::Instruction => self.story.fields.write(text),
            Place::Sign => short(self.story.sign.get_or_insert_default()),
            Place::EquationSign => {
                // an accent has no place of its own
                let is_accent = |sign: char| matches!(sign, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}');
                return if text.contains(is_accent) {
                    Ok(())
                } else {
                    self.words(text)
                };
            }
            Place::PropertyName | Place::PropertyValue | Place::Picture => {
                let Some(drawing) = self.story.drawings.last_mut() else {
                    return Ok(());
                };
                match self.state.place {
                    Place::PropertyName => short(&mut drawing.name),
                    Place::PropertyValue if drawing.name == "wzDescription" => short(&mut drawing.alternative),
                    Place::Picture => drawing.hex(text),
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn sign(&mut self, font: &str, sign: char) -> Result {
        match self.state.place {
            Place::Page => self.shown_sign(font, sign),
            Place::Sign => self.text("\u{2022}"),
            _ => self.text(sign.encode_utf8(&mut [0; 4])),
        }
    }

    fn shown_sign(&mut self, font: &str, sign: char) -> Result {
        match shown_sign(font, sign) {
            Some(sign) => self.words(sign.encode_utf8(&mut [0; 4])),
            None => {
                if !self.is_left_out(false) {
                    self.kept.note(SYMBOLS);
                }
                Ok(())
            }
        }
    }

    /// Whether text at this place is none of the page, which is told when there is some.
    fn is_left_out(&mut self, is_blank: bool) -> bool {
        if self.story.fields.hide() {
            return true;
        }
        for (is_so, note) in [
            (self.state.is_deleted, DELETED),
            (self.state.look.hidden.unwrap_or_default(), HIDDEN),
        ] {
            if is_so {
                if !is_blank {
                    self.kept.note_once(note);
                }
                return true;
            }
        }
        false
    }

    /// Words of the paragraph that is open.
    fn words(&mut self, text: &str) -> Result {
        if self.is_left_out(text.trim().is_empty()) {
            return Ok(());
        }
        let is_control = |c: char| c.is_control() && c != '\t';
        let cleaned: String;
        let text = if text.contains(is_control) {
            cleaned = text.replace(is_control, "");
            &cleaned
        } else {
            text
        };
        let marks = self.marks();
        let link = self.story.fields.link();
        self.story.words.text(text, marks, link.as_ref())
    }

    /// The marks of what comes. A file says with each paragraph again how its style looks, and how a heading, a title or a
    /// quote looks is a matter of the page.
    fn marks(&self) -> Marks {
        let state = &self.state;
        let style = self.styles.get(state.style);
        let kind = style.map(|style| style.kind()).unwrap_or_default();
        let is_heading = self.heading().is_some();
        let around = style
            .filter(|_| is_heading || !matches!(kind, Kind::Plain | Kind::More))
            .map(|style| style.look)
            .unwrap_or_default();
        let of = |own: Option<bool>, around: Option<bool>| own.unwrap_or_default() && !around.unwrap_or_default();
        Marks {
            bold: of(state.look.bold, around.bold) && !is_heading && kind != Kind::Title,
            italic: of(state.look.italic, around.italic),
            strike: of(state.look.strike, around.strike),
            code: state.character_style != 0
                && self
                    .styles
                    .get(state.character_style)
                    .is_some_and(|style| style.is_code),
        }
    }

    fn heading(&self) -> Option<u8> {
        match self.state.outline {
            Some(level) => heading(Some(level)),
            None => self.styles.get(self.state.style)?.heading(),
        }
    }

    // ---------- pictures ----------

    fn begin_shape(&mut self) {
        self.begin(Ends::Shape);
        self.story.drawings.push(Drawing::default());
        self.state.place = Place::Shape;
    }

    fn begin_picture(&mut self) {
        self.begin(Ends::Picture);
        self.story.drawings.push(Drawing::default());
        self.state.place = Place::Picture;
    }

    fn end_picture(&mut self) -> Result {
        let drawing = self.story.drawings.pop().unwrap_or_default();
        if self.is_left_out(true) {
            return Ok(());
        }
        let address = if drawing.bytes.is_empty() {
            self.kept.note(PICTURES_MISSING);
            None
        } else {
            self.kept.add("picture", drawing.bytes)
        };
        // in a shape, which says later what it is of
        if let Some(shape) = self.story.drawings.last_mut() {
            if shape.alternative.is_empty() {
                shape.alternative = drawing.alternative;
            }
            shape.picture = Some(address);
            return Ok(());
        }
        self.picture(address, &drawing.alternative)
    }

    fn picture(&mut self, address: Option<String>, alternative: &str) -> Result {
        let link = self.story.fields.link();
        // one that is not kept has its words in its place
        self.story
            .words
            .picture(address.as_deref().unwrap_or_default(), alternative, link.as_ref())
    }

    // ---------- paragraphs and tables ----------

    /// How deep in tables the paragraph is.
    fn table_depth(&self) -> usize {
        let depth = self.state.depth.map(|depth| usize::try_from(depth).unwrap_or_default());
        depth.unwrap_or(usize::from(self.state.is_in_table)).min(DEEPEST_TABLE)
    }

    fn end_paragraph(&mut self) -> Result {
        self.paragraph_at(self.table_depth())
    }

    /// The paragraph ends, in a cell of a table that is this deep in others.
    fn paragraph_at(&mut self, depth: usize) -> Result {
        let words = std::mem::take(&mut self.story.words);
        let sign = self.story.sign.take();
        let heading = self.heading();
        let mark = self.mark(sign, heading.is_some());
        if words.is_empty() && words.after.is_empty() && depth > 0 {
            return Ok(());
        }
        self.settle(depth)?;
        let kind = self
            .styles
            .get(self.state.style)
            .map(|style| style.kind())
            .unwrap_or_default();
        if heading.is_some() && matches!(mark.1, Mark::Number(_)) && !words.is_empty() {
            self.kept.note(HEADING_NUMBERS);
        }
        if kind == Kind::Title && self.title.is_empty() {
            self.title = words_of(words.html());
        }
        let block = Block::of(heading, kind, mark, self.state.list == Some(0));
        self.story.html().paragraph(block, words)
    }

    /// The level and the number of the paragraph, by the file's lists, else by the sign that is shown before it.
    fn mark(&mut self, sign: Option<String>, is_heading: bool) -> (usize, Mark) {
        let list = ListOf {
            number: self.state.list.map(|number| number.to_string()),
            level: Some(self.state.level),
        };
        if self.lists.lists().know(&list) {
            self.counted = None;
            return self.lists.lists().next(&list, None, is_heading, &NoStyles::default());
        }
        let level = self.state.level;
        let sign = sign.unwrap_or_default();
        let sign = sign.trim();
        if sign.is_empty() {
            self.counted = None;
            return (level, Mark::None);
        }
        let is_dot = |c: char| matches!(c, '.' | ')' | '(' | ':');
        let bare = sign.trim_matches(is_dot);
        if let Some(number) = bare
            .parse()
            .ok()
            .filter(|_| bare.bytes().all(|byte| byte.is_ascii_digit()))
        {
            self.counted = Some((level, number));
            return (level, Mark::Number(number));
        }
        // a letter alone is the sign of a point in some fonts
        let has_number = bare.contains(|c: char| c.is_ascii_digit()) || (bare != sign && bare.len() <= 6);
        if !has_number || !bare.contains(char::is_alphanumeric) {
            self.counted = None;
            return (level, Mark::Point);
        }
        let before = self.counted.filter(|(at, _)| *at == level).map(|(_, number)| number);
        if before.is_none() && !is_heading {
            self.kept.note(NUMBERING);
        }
        let number = before.unwrap_or_default().saturating_add(1);
        self.counted = Some((level, number));
        (level, Mark::Number(number))
    }

    /// Have as many tables open as this, one in the other.
    fn settle(&mut self, depth: usize) -> Result {
        while self.story.tables.len() > depth {
            let Some(table) = self.story.tables.pop() else { break };
            let row = if self.story.tables.is_empty() {
                &mut self.row
            } else {
                &mut self.inner_row
            };
            table.write(self.story.html(), row, &mut self.cells)?;
        }
        while self.story.tables.len() < depth {
            self.story.tables.push(Table::default());
        }
        Ok(())
    }

    fn end_cell(&mut self, is_inner: bool) -> Result {
        let depth = if is_inner { self.table_depth().max(2) } else { 1 };
        self.paragraph_at(depth)?;
        self.settle(depth)?;
        match self.story.tables.last_mut() {
            Some(table) => table.end_cell(&mut self.cells),
            None => Ok(()),
        }
    }

    fn end_row(&mut self, is_inner: bool) -> Result {
        let depth = if is_inner { self.table_depth().max(2) } else { 1 };
        // words after the last cell are of none: they are the row's last one
        self.paragraph_at(depth)?;
        self.settle(depth)?;
        let row = if is_inner { &mut self.inner_row } else { &mut self.row };
        match self.story.tables.last_mut() {
            Some(table) => table.end_row(row, &mut self.cells),
            None => Ok(()),
        }
    }
}

impl Drawing {
    /// Bytes of a picture, each as two digits.
    fn hex(&mut self, digits: &str) {
        for digit in digits.chars().filter_map(|digit| digit.to_digit(16)) {
            let digit = digit as u8;
            match self.half.take() {
                Some(high) => self.bytes.push(high << 4 | digit),
                None => self.half = Some(digit),
            }
        }
    }
}
