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

//! An OpenDocument text: its headings, lists, links, tables, pictures, notes and text boxes, as [`super::docx`] keeps those of
//! a Word document; and a presentation, whose slides have the same in them, as [`super::pptx`] keeps those of PowerPoint.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::super::archive::{self, part, Package};
use super::super::office::{check_manifest, hidden_element, walk, Attrs, Dialect, Item, MOST_SPACES};
use super::super::Result;
use super::blocks::{Block, Html, Kind, Mark, Marks, Slides, Words};
use super::epub::located;
use super::odf_styles::{Counts, Style, Styles, LONGEST_NAME};
use super::{address, first_words, leading_heading, one_line, page, whole, without, words_of};
use super::{Converted, Kept, PartPictures, Pick};
use super::{COMMENTS, DELETED, EQUATIONS, HEADERS, HEADING_NUMBERS, HIDDEN, HIDDEN_SLIDES, NUMBERING, OBJECTS};
use super::{PICTURES_MISSING, SPEAKER_NOTES};
use crate::document::Document;

const CONTENT: &str = "content.xml";

/// Read a text, or a presentation whose slides are `called` so where they have no title.
pub(in crate::document) fn read(bytes: &[u8], called: Option<&str>, doc: &mut Document) -> Result<Converted> {
    let mut zip = archive::open(bytes, doc)?;
    let doc = &*doc;
    check_manifest(&mut zip, doc)?;
    let kept = RefCell::new(Kept::default());
    let mut styles = Styles::default();
    if zip.index_for_name("styles.xml").is_some() {
        let read = part(&mut zip, "styles.xml", doc).and_then(|data| read_styles(&data, &mut styles, doc));
        if without(read, &kept)? {
            kept.borrow_mut().note(HEADERS);
        }
    }
    let data = part(&mut zip, CONTENT, doc)?;
    let own_title = match part(&mut zip, "meta.xml", doc).and_then(|data| first_words(&data, "title", doc)) {
        Ok(title) => one_line(&title),
        Err("malformed") => String::new(),
        Err(reason) => return Err(reason),
    };
    let zip = RefCell::new(zip);
    let mut reader = Reader {
        kept: &kept,
        zip: &zip,
        doc,
        styles,
        in_body: false,
        slides: called.map(Slides::new),
        slide: 0,
        slide_title: Words::default(),
        spoken: None,
        title: String::new(),
        stories: vec![Story::default()],
        notes: Vec::new(),
        frames: Vec::new(),
        shown: 0,
        counts_by_id: HashMap::new(),
        counts_by_style: HashMap::new(),
        simpler: HashSet::new(),
        objects: HashMap::new(),
        depth: 0,
        skip: 0,
    };
    walk(&data, Dialect::Office, doc, |item| reader.item(&item))?;
    drop(data);
    let Reader {
        mut stories,
        notes,
        simpler,
        title: mut found,
        slides,
        ..
    } = reader;
    let mut html = stories.drain(..).next().unwrap_or_default().html;
    let is_text = slides.is_none();
    if let Some(mut slides) = slides {
        found = slides.title();
        html = slides.html;
    }
    html.notes(notes)?;
    for _ in simpler {
        kept.borrow_mut().note(NUMBERING);
    }
    let pictures = PartPictures::new(&zip, &kept, doc);
    let section = page(&html.finish(), Pick::All, &kept, &|at| {
        let found = located(&zip.borrow(), CONTENT, at);
        match found {
            Ok(at) => pictures.keep(&at),
            Err(_) => {
                kept.borrow_mut().note(PICTURES_MISSING);
                None
            }
        }
    })?;
    // a picture that no time was left for is not one the document lacks
    doc.check()?;
    // what a slide without a title is called is no title of all
    let heading = if is_text {
        leading_heading(&section.markdown)
    } else {
        String::new()
    };
    let titles = [found, heading, own_title];
    let title = titles.into_iter().find(|title| !title.is_empty()).unwrap_or_default();
    Ok(whole(
        if is_text { "odt" } else { "odp" },
        title,
        section,
        kept.into_inner(),
    ))
}

/// Read the styles for all the text. Whether a header or a footer says anything.
fn read_styles(data: &[u8], styles: &mut Styles, doc: &Document) -> Result<bool> {
    let is_header = |name: &str| {
        let name = name.trim_end_matches("-left").trim_end_matches("-first");
        matches!(name, "header" | "footer")
    };
    // the styles a program wrote for a header or a footer have the names of others in the text
    let (mut in_styles, mut in_header, mut found) = (false, false, false);
    walk(data, Dialect::Office, doc, |item| {
        match &item {
            Item::Start("styles", _) => in_styles = true,
            Item::End("styles") => in_styles = false,
            Item::Start(name, _) if is_header(name) => in_header = true,
            Item::End(name) if is_header(name) => in_header = false,
            Item::Text(text) => found |= in_header && !text.trim().is_empty(),
            item if in_styles => styles.item(item),
            _ => {}
        }
        Ok(())
    })?;
    Ok(found)
}

struct Paragraph {
    words: Words,
    style: Style,
    heading: Option<u8>,
    /// Whether a heading has no number, though others of its level do.
    has_no_number: bool,
    /// The marks of the words that come, for each span that is open, and whether they are hidden.
    marks: Vec<(Marks, bool)>,
    is_hidden: bool,
}

/// A list that is open.
struct List {
    style: Rc<str>,
    /// Whether its open item has had a paragraph, which has the item's mark.
    is_begun: bool,
    /// The number its open item has by its own word.
    start: Option<u32>,
    /// Whether it goes on with the numbers of a list before it.
    goes_on: bool,
    id: Option<String>,
}

/// A table that is open: what its row and its cell repeat, and where they begin.
#[derive(Default)]
struct Table {
    /// Whether it is in a story of its own, which hangs on the paragraph its frame is in.
    is_apart: bool,
    row: (usize, (usize, usize)),
    cell: (usize, (usize, usize)),
}

/// A text with paragraphs of its own: the document, a text box or a note.
#[derive(Default)]
struct Story {
    html: Html,
    paragraph: Option<Paragraph>,
    link: Option<Rc<str>>,
    lists: Vec<List>,
    counts: Counts,
    tables: Vec<Table>,
    /// The number of the note whose text it is.
    note: Option<usize>,
    /// Whether its words are the title of a slide.
    is_title: bool,
}

/// A frame that is open. Of what it has the pictures are the last resort: one may stand for the table beside it.
#[derive(Default)]
struct Frame {
    depth: usize,
    title: String,
    description: String,
    /// Whether it is the place of a slide's title.
    is_title: bool,
    picture: Option<(String, bool)>,
    shown_before: usize,
    /// What the text that is read is: of the title, or of the description.
    reads: Option<bool>,
}

struct Reader<'a, 'z> {
    /// The slides of a presentation; a text has none.
    slides: Option<Slides<'a>>,
    /// The number of the slide that is read, and its title.
    slide: usize,
    slide_title: Words,
    /// In the speaker notes of a slide how deep they are, and whether they say anything.
    spoken: Option<(usize, bool)>,
    kept: &'a RefCell<Kept>,
    zip: &'a RefCell<Package<'z>>,
    doc: &'a Document,
    styles: Styles,
    in_body: bool,
    title: String,
    /// The text that is read, in those it is in.
    stories: Vec<Story>,
    notes: Vec<Html>,
    frames: Vec<Frame>,
    /// How many words, tables and other things were shown so far.
    shown: usize,
    /// The numbers of the lists that ended, for one that goes on with them.
    counts_by_id: HashMap<String, Counts>,
    counts_by_style: HashMap<Rc<str>, Counts>,
    /// The levels whose numbers are written plainer than the document has them.
    simpler: HashSet<(Rc<str>, usize)>,
    /// The words of the equations read so far; none for an object that is none.
    objects: HashMap<String, Option<Rc<str>>>,
    depth: usize,
    /// The depth of what is left out.
    skip: usize,
}

/// A drawing that may have words in it.
fn is_shape(name: &str) -> bool {
    matches!(
        name,
        "text-box"
            | "custom-shape"
            | "rect"
            | "ellipse"
            | "circle"
            | "line"
            | "polyline"
            | "polygon"
            | "regular-polygon"
            | "path"
            | "connector"
            | "caption"
            | "measure"
    )
}

fn count(a: &Attrs, name: &str) -> usize {
    a.get(name).and_then(|count| count.parse().ok()).unwrap_or(1).max(1)
}

impl Reader<'_, '_> {
    fn note(&mut self, code: &'static str) {
        self.kept.borrow_mut().note(code);
    }

    fn story(&mut self) -> &mut Story {
        if self.stories.is_empty() {
            self.stories.push(Story::default());
        }
        let last = self.stories.len() - 1;
        &mut self.stories[last]
    }

    fn item(&mut self, item: &Item<'_>) -> Result {
        if !self.in_body {
            if matches!(item, Item::Start("body", _)) {
                self.in_body = true;
                self.styles.settle();
            } else {
                self.styles.item(item);
            }
            return Ok(());
        }
        if let Some((from, says)) = self.spoken.as_mut() {
            match item {
                Item::Start(..) => self.depth += 1,
                Item::Text(text) => *says |= !text.trim().is_empty(),
                Item::End(_) => {
                    let (is_end, says) = (*from == self.depth, *says);
                    self.depth = self.depth.saturating_sub(1);
                    if is_end {
                        self.spoken = None;
                        if says {
                            self.note(SPEAKER_NOTES);
                        }
                    }
                }
            }
            return Ok(());
        }
        match item {
            Item::Start(name, a) => {
                self.depth += 1;
                if self.skip == 0 {
                    self.start(name, a)?;
                }
            }
            Item::Text(text) if self.skip == 0 => {
                match self.frames.last_mut().and_then(|frame| Some((frame.reads?, frame))) {
                    Some((true, frame)) => frame.title.push_str(text),
                    Some((false, frame)) => frame.description.push_str(text),
                    None => self.words(text)?,
                }
            }
            Item::Text(_) => {}
            Item::End(name) => {
                if self.skip == 0 {
                    self.end(name)?;
                } else if self.skip == self.depth {
                    self.skip = 0;
                }
                self.depth = self.depth.saturating_sub(1);
            }
        }
        Ok(())
    }

    fn skip_this(&mut self) {
        self.skip = self.depth;
    }

    fn start(&mut self, name: &str, a: &Attrs) -> Result {
        let value = |name: &str| a.get(name).map(String::as_str);
        match name {
            "hidden-text" | "hidden-paragraph" => {
                if value("text:is-hidden") != Some("false") {
                    if let (true, Some(paragraph)) = (name == "hidden-paragraph", &mut self.story().paragraph) {
                        paragraph.is_hidden = true;
                    }
                    self.kept.borrow_mut().note_once(HIDDEN);
                    self.skip_this();
                }
                return Ok(());
            }
            "page" if self.slides.is_some() => {
                self.slide += 1;
                let is_hidden = value("presentation:visibility") == Some("hidden");
                if is_hidden || value("draw:style-name").is_some_and(|name| self.styles.hides(name)) {
                    self.note(HIDDEN_SLIDES);
                    self.skip_this();
                } else {
                    self.stories.push(Story::default());
                }
                return Ok(());
            }
            _ if hidden_element("odt", name, a) => {
                self.kept.borrow_mut().note_once(HIDDEN);
                self.skip_this();
                return Ok(());
            }
            _ => {}
        }
        match name {
            "p" | "h" => self.begin_paragraph(name == "h", a)?,
            "span" => {
                let style = self.styles.words(value("text:style-name").unwrap_or_default());
                if let Some(paragraph) = self.story().paragraph.as_mut() {
                    paragraph.span(&style);
                }
            }
            "a" => self.story().link = Some(address(value("xlink:href").unwrap_or_default())),
            "s" => self.words(&" ".repeat(count(a, "text:c").min(MOST_SPACES)))?,
            "tab" => self.words("\t")?,
            "line-break" => {
                if let Some(paragraph) = self.story().paragraph.as_mut() {
                    paragraph.words.line_break();
                }
            }
            "list" => self.begin_list(a),
            "list-item" | "list-header" => {
                if let Some(list) = self.story().lists.last_mut() {
                    list.is_begun = name == "list-header";
                    list.start = value("text:start-value").and_then(|start| start.parse().ok());
                }
            }
            "note-body" => {
                self.notes.push(Html::default());
                let number = self.notes.len();
                self.shown += 1;
                if let Some(paragraph) = self.story().paragraph.as_mut() {
                    paragraph.words.note(number)?;
                }
                self.stories.push(Story {
                    note: Some(number - 1),
                    ..Story::default()
                });
            }
            // what every slide has
            _ if matches!(
                value("presentation:class"),
                Some("header" | "footer" | "date-time" | "page-number")
            ) =>
            {
                self.skip_this();
            }
            "notes" => self.spoken = Some((self.depth, false)),
            "frame" => self.frames.push(Frame {
                depth: self.depth,
                shown_before: self.shown,
                is_title: value("presentation:class") == Some("title"),
                ..Frame::default()
            }),
            // the frame's own, not that of a shape or a group in it
            "svg:title" | "svg:desc" => match self.frames.last_mut().filter(|frame| frame.depth + 1 == self.depth) {
                Some(frame) => frame.reads = Some(name == "svg:title"),
                None => self.skip_this(),
            },
            "image" => {
                self.image(value("xlink:href").unwrap_or_default(), value("draw:mime-type"));
                self.skip_this();
            }
            "object" | "object-ole" => {
                self.object(value("xlink:href").unwrap_or_default())?;
                self.skip_this();
            }
            "plugin" | "applet" | "floating-frame" => {
                self.note(OBJECTS);
                self.skip_this();
            }
            _ if is_shape(name) => {
                let is_title = name == "text-box" && self.frames.last().is_some_and(|frame| frame.is_title);
                self.stories.push(Story {
                    is_title,
                    ..Story::default()
                });
            }
            "table" | "table-row" | "table-cell" | "covered-table-cell" => self.table_start(name, a)?,
            "annotation" => {
                self.note(COMMENTS);
                self.skip_this();
            }
            "deletion" => {
                self.note(DELETED);
                self.skip_this();
            }
            // who changed it, the number of a note, how a sign is read, and what the program wrote: a page has its own contents
            "change-info" | "note-citation" | "ruby-text" | "script" | "forms" | "table-of-content"
            | "illustration-index" | "table-index" | "object-index" => self.skip_this(),
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &str) -> Result {
        let is_within = self.stories.len() > 1;
        match name {
            "p" | "h" => self.end_paragraph()?,
            "span" => {
                if let Some(paragraph) = self.story().paragraph.as_mut() {
                    // the first is the paragraph's own
                    if paragraph.marks.len() > 1 {
                        paragraph.marks.pop();
                    }
                }
            }
            "a" => self.story().link = None,
            "list" => self.end_list(),
            "note-body" if is_within => {
                self.end_paragraph()?;
                let ended = self.stories.pop().unwrap_or_default();
                if let Some(note) = ended.note.and_then(|note| self.notes.get_mut(note)) {
                    *note = ended.html;
                }
            }
            _ if is_shape(name) && is_within => {
                self.end_beside()?;
            }
            "svg:title" | "svg:desc" => {
                if let Some(frame) = self.frames.last_mut() {
                    frame.reads = None;
                }
            }
            "frame" => self.end_frame()?,
            "page" if self.slides.is_some() && is_within => {
                self.end_paragraph()?;
                let ended = self.stories.pop().unwrap_or_default();
                let title = std::mem::take(&mut self.slide_title);
                if let Some(slides) = self.slides.as_mut() {
                    slides.add(self.slide, title, ended.html)?;
                }
            }
            "table-cell" => {
                self.end_paragraph()?;
                let story = self.story();
                if let Some(table) = story.tables.last() {
                    story.html.end_cell();
                    story.html.repeat(table.cell.1, table.cell.0)?;
                }
            }
            "table-row" => {
                let story = self.story();
                if let Some(table) = story.tables.last() {
                    story.html.end_row();
                    story.html.repeat(table.row.1, table.row.0)?;
                }
            }
            "table" => {
                let story = self.story();
                let ended = story.tables.pop();
                if ended.is_some() {
                    story.html.end_table();
                }
                if ended.is_some_and(|table| table.is_apart) && is_within {
                    self.end_beside()?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// End the story of a text box, a shape or a table in a paragraph, which follows that paragraph.
    fn end_beside(&mut self) -> Result {
        self.end_paragraph()?;
        let ended = self.stories.pop().unwrap_or_default();
        let story = self.story();
        match story.paragraph.as_mut() {
            Some(paragraph) => paragraph.words.after.append(ended.html),
            None => story.html.append(ended.html),
        }
    }

    fn table_start(&mut self, name: &str, a: &Attrs) -> Result {
        self.shown += 1;
        if name == "table" {
            // a frame may have a table right in it, and the words after the frame are of the paragraph still
            let is_apart = self.story().paragraph.is_some();
            if is_apart {
                self.stories.push(Story::default());
            }
            let story = self.story();
            story.html.begin_table();
            story.tables.push(Table {
                is_apart,
                ..Table::default()
            });
            return Ok(());
        }
        let story = self.story();
        let Some(table) = story.tables.last_mut() else {
            self.skip_this();
            return Ok(());
        };
        match name {
            "table-row" => {
                table.row = (count(a, "table:number-rows-repeated"), story.html.place());
                story.html.begin_row();
            }
            "table-cell" => {
                table.cell = (count(a, "table:number-columns-repeated"), story.html.place());
                let columns = count(a, "table:number-columns-spanned");
                story.html.begin_cell(columns, count(a, "table:number-rows-spanned"))?;
            }
            // the cell that reaches into it was written over it
            _ => self.skip_this(),
        }
        Ok(())
    }

    // ---------- lists ----------

    fn begin_list(&mut self, a: &Attrs) {
        let named = a.get("text:style-name").filter(|name| name.len() <= LONGEST_NAME);
        let continues = a.get("text:continue-list");
        let mut goes_on = continues.is_some() || a.get("text:continue-numbering").is_some_and(|on| on == "true");
        let last = self.stories.len().saturating_sub(1);
        let Some(story) = self.stories.get_mut(last) else {
            return;
        };
        let level = story.lists.len();
        let style: Rc<str> = match (named, story.lists.last()) {
            (Some(name), _) => Rc::from(name.as_str()),
            (None, Some(around)) => Rc::clone(&around.style),
            (None, None) => Rc::from(""),
        };
        match story.lists.last() {
            None => {
                let before = continues
                    .and_then(|id| self.counts_by_id.get(id))
                    .or_else(|| self.counts_by_style.get(&style));
                story.counts = before.copied().filter(|_| goes_on).unwrap_or_default();
            }
            Some(around) => {
                // a list that goes on at a deeper level is written in items that have no text
                goes_on |= around.goes_on && !around.is_begun;
                if let (false, Some(counts)) = (goes_on, story.counts.get_mut(level..)) {
                    counts.fill(None);
                }
            }
        }
        story.lists.push(List {
            style,
            is_begun: false,
            start: None,
            goes_on,
            id: a.get("xml:id").cloned(),
        });
    }

    fn end_list(&mut self) {
        let story = self.story();
        let (ended, counts) = (story.lists.pop(), story.counts);
        if let (true, Some(list)) = (story.lists.is_empty(), ended) {
            if let Some(id) = list.id {
                self.counts_by_id.insert(id, counts);
            }
            self.counts_by_style.insert(list.style, counts);
        }
    }

    // ---------- paragraphs and words ----------

    fn begin_paragraph(&mut self, is_heading: bool, a: &Attrs) -> Result {
        self.end_paragraph()?;
        let name = a.get("text:style-name").map(String::as_str).unwrap_or_default();
        let style = self.styles.paragraph(name);
        let level = || {
            a.get("text:outline-level")
                .and_then(|level| level.parse().ok())
                .unwrap_or(1)
        };
        let heading = is_heading.then(level);
        let look = style.look;
        // how a heading, a title or a quote looks is a matter of the page
        let is_plain = heading.is_none() && style.kind() == Kind::Plain;
        let marks = Marks {
            bold: is_plain && look.bold.unwrap_or_default(),
            italic: is_plain && look.italic.unwrap_or_default(),
            strike: is_plain && look.strike.unwrap_or_default(),
            code: false,
        };
        self.story().paragraph = Some(Paragraph {
            words: Words::default(),
            style,
            heading,
            has_no_number: a.get("text:is-list-header").is_some_and(|is| is == "true"),
            marks: vec![(marks, look.hidden.unwrap_or_default())],
            is_hidden: false,
        });
        Ok(())
    }

    fn words(&mut self, text: &str) -> Result {
        let story = self.story();
        let Some(paragraph) = story.paragraph.as_mut() else {
            return Ok(());
        };
        let (marks, is_hidden) = paragraph.marks.last().copied().unwrap_or_default();
        let is_blank = text.trim().is_empty();
        if !is_hidden {
            paragraph.words.text(text, marks, story.link.as_ref())?;
            self.shown += usize::from(!is_blank);
        } else if !is_blank {
            self.kept.borrow_mut().note_once(HIDDEN);
        }
        Ok(())
    }

    fn end_paragraph(&mut self) -> Result {
        let Some(paragraph) = self.story().paragraph.take() else {
            return Ok(());
        };
        let mut words = paragraph.words;
        if paragraph.is_hidden {
            words = Words::default();
        }
        if self.story().is_title {
            if !words.is_empty() {
                self.slide_title.join(words);
            }
            return Ok(());
        }
        let kind = paragraph.style.kind();
        let item = self.item_of(&paragraph.style);
        let block = match (paragraph.heading, kind, item) {
            (Some(level), _, item) => {
                let is_numbered = usize::from(level)
                    .checked_sub(1)
                    .and_then(|at| self.styles.numbered.get(at))
                    .is_some_and(|numbered| *numbered && !paragraph.has_no_number);
                let is_item = matches!(item, Some(Block::Item { number: Some(_), .. }));
                if (is_numbered || is_item) && !words.is_empty() {
                    self.note(HEADING_NUMBERS);
                }
                Block::Heading(level)
            }
            (None, Kind::Title, _) => Block::Heading(1),
            (None, _, Some(item)) => item,
            (None, Kind::Quote, None) => Block::Quote,
            (None, Kind::Code, None) => Block::Code,
            (None, Kind::Plain | Kind::More, None) => Block::Plain,
        };
        if kind == Kind::Title && self.title.is_empty() {
            self.title = words_of(words.html());
        }
        self.story().html.paragraph(block, words)
    }

    /// What a paragraph is in the list it is in: the first of an item has its mark.
    fn item_of(&mut self, style: &Style) -> Option<Block> {
        let last = self.stories.len().checked_sub(1)?;
        let story = self.stories.get_mut(last)?;
        let level = story.lists.len().checked_sub(1)?;
        let list = story.lists.last_mut()?;
        if std::mem::replace(&mut list.is_begun, true) {
            return Some(Block::More { level });
        }
        let name = match (&*list.style, &style.list) {
            ("", Some(name)) => Rc::from(name.as_str()),
            _ => Rc::clone(&list.style),
        };
        let (mark, is_simpler) = self.styles.mark(&name, level, list.start.take(), &mut story.counts);
        if is_simpler {
            self.simpler.insert((name, level));
        }
        Some(match mark {
            Mark::None => Block::More { level },
            Mark::Point => Block::Item { level, number: None },
            Mark::Number(number) => Block::Item {
                level,
                number: Some(number),
            },
        })
    }

    // ---------- pictures and objects ----------

    /// One of the pictures of a frame, which are the same in other formats: the first that a page may have is taken.
    fn image(&mut self, at: &str, mime: Option<&str>) {
        let end = at.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        let is_good = matches!(end.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
            || matches!(mime, Some("image/png" | "image/jpeg" | "image/gif" | "image/webp"));
        let Some(frame) = self.frames.last_mut() else { return };
        if frame.picture.as_ref().is_none_or(|(_, before)| is_good && !before) {
            frame.picture = Some((at.to_string(), is_good));
        }
    }

    fn end_frame(&mut self) -> Result {
        let Some(frame) = self.frames.pop() else { return Ok(()) };
        let Some((at, _)) = frame.picture.filter(|_| self.shown == frame.shown_before) else {
            return Ok(());
        };
        self.shown += 1;
        let said = [&frame.description, &frame.title];
        let said = said.into_iter().find(|said| !said.trim().is_empty());
        let said = said.map(String::as_str).unwrap_or_default();
        let story = self.story();
        if let Some(paragraph) = story.paragraph.as_mut() {
            return paragraph.words.picture(&at, said, story.link.as_ref());
        }
        let mut words = Words::default();
        words.picture(&at, said, story.link.as_ref())?;
        story.html.paragraph(Block::Plain, words)
    }

    /// An embedded object: an equation is its words, and all others are left out.
    fn object(&mut self, at: &str) -> Result {
        self.shown += 1;
        let words = match self.objects.get(at) {
            Some(known) => known.clone(),
            None => {
                let words = self.equation(at)?.map(Rc::from);
                self.objects.insert(at.to_string(), words.clone());
                words
            }
        };
        let Some(words) = words else {
            self.note(OBJECTS);
            return Ok(());
        };
        self.note(EQUATIONS);
        let story = self.story();
        if let Some(paragraph) = story.paragraph.as_mut() {
            return paragraph.words.text(&words, Marks::default(), None);
        }
        let mut paragraph = Words::default();
        paragraph.text(&words, Marks::default(), None)?;
        story.html.paragraph(Block::Plain, paragraph)
    }

    /// The words of an object that is an equation: as they were typed where it says them so.
    fn equation(&mut self, at: &str) -> Result<Option<String>> {
        let Ok(at) = located(&self.zip.borrow(), CONTENT, &format!("{at}/{CONTENT}")) else {
            return Ok(None);
        };
        let data = match part(&mut self.zip.borrow_mut(), &at, self.doc) {
            Err("malformed") => return Ok(None),
            data => data?,
        };
        let (mut root, mut in_typed) = (None, false);
        let (mut typed, mut shown) = (String::new(), String::new());
        let read = walk(&data, Dialect::Office, self.doc, |item| {
            match item {
                Item::Start(name, _) => {
                    let is_equation = *root.get_or_insert(name == "math");
                    if !is_equation {
                        return Err("malformed");
                    }
                    in_typed |= name == "annotation";
                }
                Item::End("annotation") => in_typed = false,
                Item::Text(text) if in_typed => typed.push_str(text),
                Item::Text(text) => shown.push_str(text),
                Item::End(_) => {}
            }
            Ok(())
        });
        match read {
            Ok(()) => Ok([typed, shown].into_iter().find(|words| !words.trim().is_empty())),
            Err("malformed") => Ok(None),
            Err(reason) => Err(reason),
        }
    }
}

impl Paragraph {
    fn span(&mut self, style: &Style) {
        let (around, is_hidden) = self.marks.last().copied().unwrap_or_default();
        let look = style.look;
        let marks = Marks {
            bold: look.bold.unwrap_or(around.bold) && self.heading.is_none() && self.style.kind() != Kind::Title,
            italic: look.italic.unwrap_or(around.italic),
            strike: look.strike.unwrap_or(around.strike),
            code: around.code || style.is_code,
        };
        self.marks.push((marks, look.hidden.unwrap_or(is_hidden)));
    }
}
