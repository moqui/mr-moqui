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

//! A Word document: its headings and lists by their styles and numbers, its links, tables, pictures, notes and text boxes. What
//! a page has no place for is counted: headers and footers, comments, deleted and hidden text, charts and embedded objects.
//! The table of contents that Word wrote is left out without a word, as a page has its own.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::super::archive::{self, part, Package};
use super::super::office::{main_part, walk, Attrs, Dialect, Item};
use super::super::Result;
use super::blocks::{Block, Html, Kind, Look, Mark, Marks, Words};
use super::docx_styles::{outline_level, read_look, ListOf, Lists, Styles, LEVELS};
use super::ooxml::{is_on, title, Alternates, Named};
use super::{address, leading_heading, page, whole, without, words_of, Converted, Kept, PartPictures, Pick};
use super::{COMMENTS, DELETED, EQUATIONS, HEADERS, HEADING_NUMBERS, HIDDEN, NUMBERING, OBJECTS};
use super::{PARTS_UNREAD, PICTURES_MISSING, SYMBOLS};
use crate::document::Document;

pub(in crate::document) fn read(bytes: &[u8], doc: &mut Document) -> Result<Converted> {
    let mut zip = archive::open(bytes, doc)?;
    let doc = &*doc;
    let kept = RefCell::new(Kept::default());
    let main = main_part(&mut zip, "word/document.xml", doc)?;
    let named = Rc::new(Named::by(&mut zip, &main, doc)?);
    let other = |zip: &mut Package<'_>, kind: &str| named.of_kind(kind).map(|name| part(zip, &name, doc));
    let styles = match other(&mut zip, "styles") {
        Some(data) => without(data.and_then(|data| Styles::of(&data, doc)), &kept)?,
        None => Styles::default(),
    };
    let lists = match other(&mut zip, "numbering") {
        Some(data) => without(data.and_then(|data| Lists::of(&data, doc)), &kept)?,
        None => Lists::default(),
    };
    let mut reader = Reader {
        kept: &kept,
        styles: &styles,
        lists,
        named: Rc::clone(&named),
        title: String::new(),
        stories: vec![Story::default()],
        notes: HashMap::new(),
        noted: Vec::new(),
        numbers: HashMap::new(),
        headers: HashSet::new(),
        alternates: Alternates::default(),
        contents: Vec::new(),
        depth: 0,
        skip: 0,
    };
    let data = part(&mut zip, &main, doc)?;
    walk(&data, Dialect::Office, doc, |item| reader.item(item))?;
    drop(data);
    for kind in [FOOTNOTE, ENDNOTE] {
        if !reader.noted.iter().any(|(of, _)| *of == kind) {
            continue;
        }
        let Some(name) = named.of_kind(&format!("{kind}s")) else {
            continue;
        };
        reader.named = Rc::new(Named::by(&mut zip, &name, doc)?);
        let read = part(&mut zip, &name, doc).and_then(|data| {
            reader.begin_part();
            walk(&data, Dialect::Office, doc, |item| reader.item(item))
        });
        without(read, &kept)?;
    }
    let Reader {
        mut stories,
        mut notes,
        noted,
        headers,
        lists,
        title: found,
        ..
    } = reader;
    // a file that ends within a field has text that was not shown
    let body = stories.drain(..).next().unwrap_or_default();
    let mut html = body.end()?;
    let texts = noted.iter().map(|note| {
        notes.remove(note).unwrap_or_else(|| {
            kept.borrow_mut().note(PARTS_UNREAD);
            Html::default()
        })
    });
    html.notes(texts.collect())?;
    for id in headers {
        let Some(name) = named.part(Some(&id)) else { continue };
        let read = part(&mut zip, &name, doc).and_then(|data| has_words(&data, doc));
        if without(read, &kept)? {
            kept.borrow_mut().note(HEADERS);
            break;
        }
    }
    for _ in &lists.simpler {
        kept.borrow_mut().note(NUMBERING);
    }
    let own_title = title(&mut zip, doc)?;
    let zip = RefCell::new(zip);
    let pictures = PartPictures::new(&zip, &kept, doc);
    let section = page(&html.finish(), Pick::All, &kept, &|at| {
        if at.is_empty() {
            kept.borrow_mut().note(PICTURES_MISSING);
            return None;
        }
        pictures.keep(at)
    })?;
    // a picture that no time was left for is not one the document lacks
    doc.check()?;
    let titles = [found, leading_heading(&section.markdown), own_title];
    let title = titles.into_iter().find(|title| !title.is_empty()).unwrap_or_default();
    Ok(whole("docx", title, section, kept.into_inner()))
}

/// Whether a header or a footer says anything.
fn has_words(data: &[u8], doc: &Document) -> Result<bool> {
    let (mut inside, mut found) = (false, false);
    walk(data, Dialect::Office, doc, |item| {
        match item {
            Item::Start(name, _) => inside = name == "t",
            Item::End(_) => inside = false,
            Item::Text(text) => found |= inside && !text.trim().is_empty(),
        }
        Ok(())
    })?;
    Ok(found)
}

const FOOTNOTE: &str = "footnote";
const ENDNOTE: &str = "endnote";
/// A note, by what it is and its id.
type Note = (&'static str, String);

/// A field: what it is told to show, and what it shows.
#[derive(Default)]
struct Field {
    instruction: String,
    /// Whether what follows is what it shows.
    shows: bool,
    /// Whether the text at this place is not one of the page: a field's instruction, or a table of contents.
    hides: bool,
    link: Option<Rc<str>>,
}

#[derive(Default)]
struct Paragraph {
    words: Words,
    style: Option<String>,
    outline: Option<Option<u8>>,
    list: ListOf,
    /// Whether its end is deleted in a tracked change.
    is_deleted: bool,
    has_rule: bool,
}

#[derive(Default)]
struct Run {
    style: Option<String>,
    look: Look,
    /// What both say with the paragraph's style, once it is asked.
    marks: Option<(Marks, bool)>,
}

/// A table that is open. Its row and its cell are written when what is in them comes, after what they say of themselves.
#[derive(Default)]
struct Table {
    in_row: bool,
    /// The columns the open cell is over, until it is written.
    cell: Option<usize>,
    in_cell: bool,
    row_depth: usize,
    cell_depth: usize,
}

/// A text with paragraphs of its own: the document, a text box or a note.
#[derive(Default)]
struct Story {
    html: Html,
    paragraph: Option<Paragraph>,
    run: Option<Run>,
    link: Option<Rc<str>>,
    fields: Vec<Field>,
    tables: Vec<Table>,
    /// The alternative text of the picture that comes next.
    alternative: String,
    /// The id of a note's text.
    note: Option<Note>,
    in_text: bool,
    in_instruction: bool,
    /// Whether what comes is a paragraph's properties, and a run's or those of the paragraph's end.
    in_paragraph_properties: bool,
    in_run_properties: bool,
}

impl Story {
    fn hides(&self) -> bool {
        self.fields.last().is_some_and(|field| field.hides)
    }

    fn link(&self) -> Option<Rc<str>> {
        self.link
            .clone()
            .or_else(|| self.fields.last().and_then(|field| field.link.clone()))
    }

    /// The text ends. One that ends in a field that hides it may have lost words of the page.
    fn end(self) -> Result<Html> {
        if self.hides() {
            return Err("malformed");
        }
        Ok(self.html)
    }

    /// The row and the cell what comes is in are written.
    fn open_cell(&mut self) -> Result {
        let Some(table) = self.tables.last_mut() else {
            return Ok(());
        };
        if let Some(columns) = table.cell.take() {
            open_row(table, &mut self.html);
            self.html.begin_cell(columns, 1)?;
            table.in_cell = true;
        }
        Ok(())
    }
}

fn open_row(table: &mut Table, html: &mut Html) {
    if !std::mem::replace(&mut table.in_row, true) {
        html.begin_row();
    }
}

struct Reader<'a> {
    kept: &'a RefCell<Kept>,
    styles: &'a Styles,
    lists: Lists,
    /// What the part that is read names.
    named: Rc<Named>,
    title: String,
    /// The text that is read, in those it is in.
    stories: Vec<Story>,
    notes: HashMap<Note, Html>,
    /// The notes in the order the text names them, which is that of their numbers.
    noted: Vec<Note>,
    numbers: HashMap<Note, usize>,
    /// The ids of the headers and footers.
    headers: HashSet<String>,
    alternates: Alternates,
    /// The depths of the content controls that are open.
    contents: Vec<usize>,
    depth: usize,
    /// The depth of what is left out.
    skip: usize,
}

impl Reader<'_> {
    fn begin_part(&mut self) {
        // the text of the document stays below
        self.stories.truncate(1);
        self.alternates = Alternates::default();
        self.contents.clear();
        self.depth = 0;
        self.skip = 0;
    }

    fn note(&mut self, code: &'static str) {
        self.kept.borrow_mut().note(code);
    }

    fn item(&mut self, item: Item<'_>) -> Result {
        match item {
            Item::Start(name, a) => {
                self.depth += 1;
                if self.skip == 0 {
                    self.start(name, a)?;
                }
                Ok(())
            }
            Item::Text(text) if self.skip == 0 => self.text(text),
            Item::Text(_) => Ok(()),
            Item::End(name) => {
                if self.skip == 0 {
                    self.end(name)?;
                } else if self.skip == self.depth {
                    self.skip = 0;
                }
                self.depth -= 1;
                Ok(())
            }
        }
    }

    fn story(&mut self) -> &mut Story {
        if self.stories.is_empty() {
            self.stories.push(Story::default());
        }
        let last = self.stories.len() - 1;
        &mut self.stories[last]
    }

    fn skip_this(&mut self) {
        self.skip = self.depth;
    }

    fn start(&mut self, name: &str, a: &Attrs) -> Result {
        if self.alternates.start(name) || name.ends_with("Change") {
            self.skip_this();
            return Ok(());
        }
        let story = self.story();
        if story.in_paragraph_properties || story.in_run_properties {
            return self.property(name, a);
        }
        match name {
            "pPr" => story.in_paragraph_properties = true,
            "rPr" => story.in_run_properties = true,
            "p" => {
                self.end_paragraph()?;
                let story = self.story();
                story.open_cell()?;
                story.paragraph = Some(Paragraph::default());
            }
            "r" => story.run = Some(Run::default()),
            "t" => story.in_text = true,
            "instrText" => story.in_instruction = true,
            "tab" | "ptab" => self.words("\t")?,
            "noBreakHyphen" => self.words("-")?,
            "br" | "cr" => {
                if let (false, Some(paragraph)) = (story.hides(), story.paragraph.as_mut()) {
                    paragraph.words.line_break();
                }
            }
            "sym" => self.symbol(a)?,
            "hyperlink" => {
                let near = a.get("w:anchor").map(String::as_str).unwrap_or_default();
                let to = self
                    .named
                    .get(a.get("r:id"))
                    .map_or("", |relation| relation.target.as_str());
                let to = joined(to, a.get("w:docLocation").map_or(near, String::as_str));
                self.story().link = Some(address(&to));
            }
            "fldSimple" => {
                let instruction = a.get("w:instr").cloned().unwrap_or_default();
                self.begin_field(instruction);
                self.show_field();
            }
            "fldChar" => match a.get("w:fldCharType").map(String::as_str) {
                Some("begin") => self.begin_field(String::new()),
                Some("separate") => self.show_field(),
                Some("end") => {
                    story.fields.pop();
                }
                _ => {}
            },
            "footnoteReference" => self.note_sign(FOOTNOTE, a)?,
            "endnoteReference" => self.note_sign(ENDNOTE, a)?,
            // a line over the notes is one of them
            "footnote" | "endnote" if a.get("w:type").is_none_or(|kind| kind == "normal") => {
                let kind = if name == FOOTNOTE { FOOTNOTE } else { ENDNOTE };
                self.stories.push(Story {
                    note: Some((kind, a.get("w:id").cloned().unwrap_or_default())),
                    ..Story::default()
                });
            }
            "footnote" | "endnote" => self.skip_this(),
            "commentReference" => self.note(COMMENTS),
            "del" | "moveFrom" => {
                let row = story.tables.last().map(|table| table.row_depth);
                self.skip = match row {
                    // in the properties of a row, which is deleted then
                    Some(row) if row + 2 == self.depth => row,
                    _ => self.depth,
                };
                self.note(DELETED);
            }
            "sdt" => {
                let depth = self.depth;
                self.contents.retain(|open| *open < depth);
                self.contents.push(depth);
            }
            "docPartGallery" if a.get("w:val").is_some_and(|name| name == "Table of Contents") => {
                self.skip = self.contents.last().copied().unwrap_or(self.depth);
            }
            // the reading of a sign, beside it
            "rt" => self.skip_this(),
            "txbxContent" => {
                if story.hides() {
                    self.skip_this();
                } else {
                    self.stories.push(Story::default());
                }
            }
            "docPr" if a.contains_key("hidden") && is_on(a, "hidden") => {
                self.note(HIDDEN);
                self.skip = self.depth - 1;
            }
            "docPr" | "cNvPr" | "shape" => {
                let said = ["descr", "alt", "title"].iter().find_map(|name| a.get(*name));
                if let Some(said) = said.filter(|said| !said.trim().is_empty()) {
                    story.alternative.clone_from(said);
                }
            }
            "drawing" | "pict" => story.alternative.clear(),
            "blip" => self.picture(a.get("r:embed"), a.get("r:link"))?,
            "imagedata" => self.picture(a.get("r:id"), a.get("r:href"))?,
            "rect" if a.contains_key("o:hr") && is_on(a, "o:hr") => {
                if let Some(paragraph) = story.paragraph.as_mut() {
                    paragraph.has_rule = true;
                }
            }
            "chart" | "relIds" | "object" | "altChunk" | "subDoc" => {
                self.alternates.shown += 1;
                self.note(OBJECTS);
                self.skip_this();
            }
            "oMath" => self.note(EQUATIONS),
            // the parts of an equation stand under or over each other
            "den" => self.words("/")?,
            "sup" => self.words("^")?,
            "sub" => self.words("_")?,
            "d" => self.words("(")?,
            // the sign of a sum; an accent has no place of its own
            "chr" => {
                let sign = a.get("m:val").and_then(|sign| sign.chars().next());
                let is_accent = |sign: &char| matches!(sign, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}');
                if let Some(sign) = sign.filter(|sign| !is_accent(sign)) {
                    self.words(sign.encode_utf8(&mut [0; 4]))?;
                }
            }
            "headerReference" | "footerReference" => self.headers.extend(a.get("r:id").cloned()),
            _ => self.table_start(name, a)?,
        }
        Ok(())
    }

    fn table_start(&mut self, name: &str, a: &Attrs) -> Result {
        let depth = self.depth;
        let story = self.story();
        let count = |of: &str| {
            let count = a.get(of).and_then(|count| count.parse::<usize>().ok());
            count.unwrap_or_default()
        };
        match name {
            "tbl" => {
                story.open_cell()?;
                story.html.begin_table();
                story.tables.push(Table::default());
                return Ok(());
            }
            "tr" | "tc" | "gridBefore" | "gridSpan" | "vMerge" | "hMerge" => {}
            _ => return Ok(()),
        }
        let Some(table) = story.tables.last_mut() else {
            return Ok(());
        };
        match name {
            "tr" => {
                *table = Table {
                    row_depth: depth,
                    ..Table::default()
                };
            }
            "gridBefore" if count("w:val") > 0 => {
                open_row(table, &mut story.html);
                story.html.begin_cell(count("w:val"), 1)?;
                story.html.end_cell();
            }
            "tc" => {
                table.cell = Some(1);
                table.cell_depth = depth;
            }
            "gridSpan" if table.cell.is_some() => table.cell = Some(count("w:val")),
            // a cell that the one above or before reaches into, whose own text is not shown
            "vMerge" | "hMerge" if table.cell.is_some() && a.get("w:val").is_none_or(|kind| kind != "restart") => {
                let depth = table.cell_depth;
                story.open_cell()?;
                self.end_cell()?;
                self.skip = depth;
            }
            _ => {}
        }
        Ok(())
    }

    /// One of the properties of a paragraph, of its end or of a run.
    fn property(&mut self, name: &str, a: &Attrs) -> Result {
        let story = self.story();
        match (name, story.in_paragraph_properties, story.in_run_properties) {
            ("rPr", _, _) => story.in_run_properties = true,
            ("del" | "moveFrom", true, _) => {
                if let Some(paragraph) = story.paragraph.as_mut() {
                    paragraph.is_deleted = true;
                }
            }
            (_, true, false) => {
                if let Some(paragraph) = story.paragraph.as_mut() {
                    match name {
                        "pStyle" => paragraph.style = a.get("w:val").cloned(),
                        "outlineLvl" => paragraph.outline = Some(outline_level(a)),
                        _ => paragraph.list.read(name, a),
                    }
                }
                if matches!(name, "headerReference" | "footerReference") {
                    self.headers.extend(a.get("r:id").cloned());
                }
            }
            (_, false, true) => {
                if let Some(run) = story.run.as_mut() {
                    match name {
                        "rStyle" => run.style = a.get("w:val").cloned(),
                        _ => read_look(&mut run.look, name, a),
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &str) -> Result {
        self.alternates.end(name);
        let is_within = self.stories.len() > 1;
        let story = self.story();
        match name {
            "pPr" => story.in_paragraph_properties = false,
            "rPr" => story.in_run_properties = false,
            _ if story.in_paragraph_properties || story.in_run_properties => {}
            "p" => self.end_paragraph()?,
            "r" => story.run = None,
            "t" => story.in_text = false,
            "instrText" => story.in_instruction = false,
            "hyperlink" => story.link = None,
            "fldSimple" => {
                story.fields.pop();
            }
            "d" => self.words(")")?,
            "txbxContent" if is_within => {
                self.end_paragraph()?;
                let Some(ended) = self.stories.pop() else { return Ok(()) };
                let html = ended.end()?;
                let story = self.story();
                match story.paragraph.as_mut() {
                    Some(paragraph) => paragraph.words.after.append(html)?,
                    None => story.html.append(html)?,
                }
            }
            "footnote" | "endnote" if is_within => {
                self.end_paragraph()?;
                let Some(mut ended) = self.stories.pop() else {
                    return Ok(());
                };
                if let Some(note) = ended.note.take().filter(|note| self.numbers.contains_key(note)) {
                    self.notes.insert(note, ended.end()?);
                }
            }
            "tc" => {
                self.end_paragraph()?;
                self.story().open_cell()?;
                self.end_cell()?;
            }
            "tr" => {
                if let Some(table) = story.tables.last_mut() {
                    if std::mem::take(&mut table.in_row) {
                        story.html.end_row();
                    }
                }
            }
            "tbl" if story.tables.pop().is_some() => story.html.end_table(),
            _ => {}
        }
        Ok(())
    }

    fn end_cell(&mut self) -> Result {
        let story = self.story();
        if let Some(table) = story.tables.last_mut() {
            if std::mem::take(&mut table.in_cell) {
                story.html.end_cell();
            }
        }
        Ok(())
    }

    // ---------- words ----------

    fn text(&mut self, text: &str) -> Result {
        let story = self.story();
        if story.in_instruction {
            if let Some(field) = story.fields.last_mut().filter(|field| !field.shows) {
                field.instruction.push_str(text);
            }
            return Ok(());
        }
        if story.in_text {
            return self.words(text);
        }
        Ok(())
    }

    /// Words of the run that is open, with its marks.
    fn words(&mut self, text: &str) -> Result {
        let styles = self.styles;
        let story = self.story();
        if story.hides() {
            return Ok(());
        }
        let link = story.link();
        let (Some(paragraph), run) = (story.paragraph.as_mut(), story.run.as_mut()) else {
            return Ok(());
        };
        let (marks, is_hidden) = match run {
            Some(run) => {
                let known = run.marks.unwrap_or_else(|| marks(run, paragraph, styles));
                run.marks = Some(known);
                known
            }
            // a sign between the parts of an equation
            None => (Marks::default(), false),
        };
        if is_hidden {
            if !text.trim().is_empty() && !self.kept.borrow().notes.contains_key(HIDDEN) {
                self.note(HIDDEN);
            }
            return Ok(());
        }
        paragraph.words.text(text, marks, link.as_ref())?;
        if !text.trim().is_empty() {
            self.alternates.shown += 1;
        }
        Ok(())
    }

    /// A sign that is given by its place in a font.
    fn symbol(&mut self, a: &Attrs) -> Result {
        let value = |name: &str| a.get(name).map(String::as_str).unwrap_or_default();
        let sign = u32::from_str_radix(value("w:char"), 16).ok().and_then(char::from_u32);
        match sign.and_then(|sign| shown_sign(value("w:font"), sign)) {
            Some(sign) => self.words(sign.encode_utf8(&mut [0; 4])),
            None => {
                self.note(SYMBOLS);
                Ok(())
            }
        }
    }

    fn note_sign(&mut self, kind: &'static str, a: &Attrs) -> Result {
        let note = (kind, a.get("w:id").cloned().unwrap_or_default());
        let story = self.story();
        // a note in a note is of no file
        if story.hides() || story.note.is_some() || story.paragraph.is_none() {
            return Ok(());
        }
        let next = self.numbers.len() + 1;
        let number = *self.numbers.entry(note.clone()).or_insert(next);
        if number == next {
            self.noted.push(note);
        }
        self.alternates.shown += 1;
        match self.story().paragraph.as_mut() {
            Some(paragraph) => paragraph.words.note(number),
            None => Ok(()),
        }
    }

    fn picture(&mut self, embedded: Option<&String>, linked: Option<&String>) -> Result {
        if embedded.or(linked).is_none() {
            return Ok(());
        }
        let at = self.named.picture(embedded, linked);
        let story = self.story();
        let link = story.link();
        if story.hides() {
            return Ok(());
        }
        if let Some(paragraph) = story.paragraph.as_mut() {
            paragraph.words.picture(&at, &story.alternative, link.as_ref())?;
            self.alternates.shown += 1;
        }
        Ok(())
    }

    // ---------- fields ----------

    fn begin_field(&mut self, instruction: String) {
        self.story().fields.push(Field {
            instruction,
            hides: true,
            ..Field::default()
        });
    }

    fn show_field(&mut self) {
        let fields = &mut self.story().fields;
        let Some(mut field) = fields.pop() else { return };
        let around = fields.last();
        field.shows = true;
        field.hides = around.is_some_and(|field| field.hides) || field.is("TOC");
        field.link = match field.address() {
            Some(to) => Some(address(&to)),
            None => around.and_then(|field| field.link.clone()),
        };
        fields.push(field);
    }

    // ---------- paragraphs ----------

    fn end_paragraph(&mut self) -> Result {
        let styles = self.styles;
        let Some(mut paragraph) = self.story().paragraph.take() else {
            return Ok(());
        };
        let words = std::mem::take(&mut paragraph.words);
        let heading = paragraph.heading(styles);
        let style = styles.of_paragraph(paragraph.style.as_ref());
        let kind = style.map(|style| style.kind()).unwrap_or_default();
        let mark = if paragraph.is_deleted && words.is_empty() {
            (0, Mark::None)
        } else {
            let list = paragraph.list(styles);
            self.lists
                .next(&list, paragraph.style.as_ref(), heading.is_some(), styles)
        };
        let block = match (heading, kind, mark) {
            (Some(level), _, (_, mark)) => {
                if matches!(mark, Mark::Number(_)) && !words.is_empty() {
                    self.note(HEADING_NUMBERS);
                }
                Block::Heading(level)
            }
            (None, Kind::Title, _) => Block::Heading(1),
            (None, _, (level, Mark::Point)) => Block::Item { level, number: None },
            (None, _, (level, Mark::Number(number))) => Block::Item {
                level,
                number: Some(number),
            },
            (None, Kind::Quote, _) => Block::Quote,
            (None, Kind::Code, _) => Block::Code,
            // in the item before it, whatever its level is
            (None, Kind::More, _) => Block::More { level: LEVELS },
            (None, Kind::Plain, _) if paragraph.has_no_number() => Block::More { level: LEVELS },
            (None, Kind::Plain, _) => Block::Plain,
        };
        if kind == Kind::Title && self.title.is_empty() {
            self.title = words_of(words.html());
        }
        let html = &mut self.story().html;
        html.paragraph(block, words)?;
        if paragraph.has_rule {
            html.rule();
        }
        Ok(())
    }
}

impl Paragraph {
    fn heading(&self, styles: &Styles) -> Option<u8> {
        match self.outline {
            Some(outline) => outline,
            None => styles.of_paragraph(self.style.as_ref())?.heading(),
        }
    }

    /// Whether it says that it has no number, as a paragraph between the items of a list does.
    fn has_no_number(&self) -> bool {
        self.list.number.as_ref().is_some_and(|number| number == "0")
    }

    /// The list it is in, where it says nothing the one of its style.
    fn list(&self, styles: &Styles) -> ListOf {
        let of_style = styles.of_paragraph(self.style.as_ref()).map(|style| &style.list);
        match (&self.list.number, of_style) {
            (None, Some(list)) => ListOf {
                number: list.number.clone(),
                level: self.list.level.or(list.level),
            },
            _ => ListOf {
                number: self.list.number.clone(),
                level: self.list.level.or(Some(0)),
            },
        }
    }
}

/// The marks of a run, and whether it is hidden. A mark of the paragraph's style and one of the run's own style are each
/// other's opposite, as Word has them, and what the run itself says holds.
fn marks(run: &Run, paragraph: &Paragraph, styles: &Styles) -> (Marks, bool) {
    let of_paragraph = styles.of_paragraph(paragraph.style.as_ref());
    let of_run = styles.get(run.style.as_ref());
    let around = of_paragraph.map(|style| style.look).unwrap_or_default();
    let own = of_run.map(|style| style.look).unwrap_or_default();
    let of = |direct: Option<bool>, around: Option<bool>, own: Option<bool>| {
        direct.unwrap_or(around.unwrap_or_default() != own.unwrap_or_default())
    };
    let is_heading = paragraph.heading(styles).is_some();
    let kind = of_paragraph.map(|style| style.kind()).unwrap_or_default();
    // how a heading, a title or a quote looks is a matter of the page
    let around = if is_heading || !matches!(kind, Kind::Plain | Kind::More) {
        Look {
            hidden: around.hidden,
            ..Look::default()
        }
    } else {
        around
    };
    let marks = Marks {
        bold: of(run.look.bold, around.bold, own.bold) && !is_heading && kind != Kind::Title,
        italic: of(run.look.italic, around.italic, own.italic),
        strike: of(run.look.strike, around.strike, own.strike),
        code: of_run.is_some_and(|style| style.is_code),
    };
    let is_hidden = run.look.hidden.or(own.hidden).or(around.hidden).unwrap_or_default();
    (marks, is_hidden)
}

impl Field {
    fn is(&self, name: &str) -> bool {
        let first = self.instruction.split_whitespace().next();
        first.is_some_and(|first| first.eq_ignore_ascii_case(name))
    }

    /// Where it links to, when it is a link: `HYPERLINK "address" \l "place"`.
    fn address(&self) -> Option<String> {
        if !self.is("HYPERLINK") {
            return None;
        }
        let mut rest = self.instruction.trim_start().get("HYPERLINK".len()..)?;
        let (mut to, mut near) = (String::new(), String::new());
        let mut before = None;
        while let Some((word, after)) = word_of(rest) {
            rest = after;
            if word.starts_with('\\') && word.len() == 2 {
                before = word.chars().nth(1);
                continue;
            }
            match before.take() {
                Some('l') => near = word,
                // the text that is shown over it, and the window
                Some('o' | 't') => {}
                _ if to.is_empty() => to = word,
                _ => {}
            }
        }
        Some(joined(&to, &near))
    }
}

fn joined(to: &str, near: &str) -> String {
    if near.is_empty() || to.contains('#') {
        return to.to_string();
    }
    format!("{to}#{near}")
}

/// The first word of a field's instruction, one in quotes whole, and what follows it.
fn word_of(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let first = text.chars().next()?;
    if !matches!(first, '"' | '\u{201c}' | '\u{201d}') {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        return Some((text[..end].to_string(), &text[end..]));
    }
    let mut word = String::new();
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => {
                word.push(c);
                escaped = false;
            }
            '\\' => escaped = true,
            '"' | '\u{201c}' | '\u{201d}' => return Some((word, &text[at + c.len_utf8()..])),
            c => word.push(c),
        }
    }
    Some((word, ""))
}

/// A sign of a font as a sign that any font has. The fonts of signs alone are placed from U+F000 on.
fn shown_sign(font: &str, sign: char) -> Option<char> {
    let place = match u32::from(sign) {
        code @ 0xf000..=0xf0ff => code - 0xf000,
        code @ 0x20..=0xff => code,
        0xe000..=0xefff | 0xf100..=0xf8ff | 0..=0x1f => return None,
        _ => return Some(sign),
    };
    let known: &[(u32, char)] = match font.to_ascii_lowercase().as_str() {
        "wingdings" => &[
            (0x6c, '●'),
            (0x6e, '■'),
            (0x6f, '☐'),
            (0x71, '☐'),
            (0x76, '❖'),
            (0x9f, '•'),
            (0xa7, '▪'),
            (0xa8, '☐'),
            (0xd8, '➢'),
            (0xdf, '←'),
            (0xe0, '→'),
            (0xe1, '↑'),
            (0xe2, '↓'),
            (0xe8, '➔'),
            (0xf0, '⇨'),
            (0xfb, '✗'),
            (0xfc, '✓'),
            (0xfd, '☒'),
            (0xfe, '☑'),
        ],
        "wingdings 2" => &[
            (0x4f, '✗'),
            (0x50, '✓'),
            (0x51, '☒'),
            (0x52, '☑'),
            (0x53, '☒'),
            (0x54, '☒'),
            (0xa3, '☐'),
        ],
        "symbol" => &[
            (0x61, 'α'),
            (0x62, 'β'),
            (0x64, 'δ'),
            (0x6c, 'λ'),
            (0x6d, 'μ'),
            (0x70, 'π'),
            (0x73, 'σ'),
            (0x44, 'Δ'),
            (0x53, 'Σ'),
            (0x57, 'Ω'),
            (0xa3, '≤'),
            (0xae, '→'),
            (0xb0, '°'),
            (0xb1, '±'),
            (0xb3, '≥'),
            (0xb4, '×'),
            (0xb7, '•'),
            (0xb9, '≠'),
            (0xbb, '≈'),
            (0xd2, '®'),
            (0xd3, '©'),
            (0xd4, '™'),
        ],
        "webdings" | "wingdings 3" => &[],
        // a font of letters
        _ if u32::from(sign) < 0xf000 => return Some(sign),
        _ => &[],
    };
    known.iter().find(|(at, _)| *at == place).map(|(_, sign)| *sign)
}
