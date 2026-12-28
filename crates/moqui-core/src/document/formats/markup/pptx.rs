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

//! A PowerPoint presentation: its slides in their order, each under its title, with the points of its text, tables and
//! pictures. Hidden slides and speaker notes are left out and counted, as are charts, SmartArt and embedded objects.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use super::super::archive::{self, part};
use super::super::office::{ordered, walk, Attrs, Dialect, Item};
use super::super::Result;
use super::blocks::{Block, Html, Marks, Slides, Words};
use super::ooxml::{equation_sign, is_on, title, Alternates, Named};
use super::{address, page, whole, without, Converted, Kept, PartPictures, Pick};
use super::{COMMENTS, EQUATIONS, HIDDEN, HIDDEN_SLIDES, NUMBERING, OBJECTS, PARTS_UNREAD};
use super::{PICTURES_MISSING, SPEAKER_NOTES};
use crate::document::Document;

/// The levels a point has.
const LEVELS: usize = 9;

pub(in crate::document) fn read(bytes: &[u8], called: &str, doc: &mut Document) -> Result<Converted> {
    let mut zip = archive::open(bytes, doc)?;
    let doc = &*doc;
    let kept = RefCell::new(Kept::default());
    let mut slides = Slides::new(called);
    let mut seen = HashSet::new();
    let mut is_read = false;
    for (at, path) in ordered(&mut zip, false, doc)?.into_iter().enumerate() {
        doc.check()?;
        let Some(path) = path.filter(|path| seen.insert(path.clone())) else {
            kept.borrow_mut().note(PARTS_UNREAD);
            continue;
        };
        let read = Named::by(&mut zip, &path, doc).and_then(|named| {
            let mut slide = Slide::new(&kept, &named);
            let data = part(&mut zip, &path, doc)?;
            walk(&data, Dialect::Office, doc, |item| slide.item(item))?;
            let Slide {
                title, html, is_hidden, ..
            } = slide;
            Ok(((!is_hidden).then_some((title, html)), named))
        });
        let (slide, named) = match read {
            Err("malformed") => {
                kept.borrow_mut().note(PARTS_UNREAD);
                continue;
            }
            read => read?,
        };
        is_read = true;
        let Some((title, html)) = slide else {
            kept.borrow_mut().note(HIDDEN_SLIDES);
            continue;
        };
        slides.add(at + 1, title, html)?;
        if let Some(name) = named.of_kind("notesSlide") {
            let read = part(&mut zip, &name, doc).and_then(|data| says_more(&data, doc));
            if without(read, &kept)? {
                kept.borrow_mut().note(SPEAKER_NOTES);
            }
        }
        if let Some(name) = named.of_kind("comments") {
            let read = part(&mut zip, &name, doc).and_then(|data| {
                walk(&data, Dialect::Office, doc, |item| {
                    if matches!(item, Item::Start("cm", _)) {
                        kept.borrow_mut().note(COMMENTS);
                    }
                    Ok(())
                })
            });
            without(read, &kept)?;
        }
    }
    if !is_read {
        return Err("malformed");
    }
    let mut found = slides.title();
    if found.is_empty() {
        found = title(&mut zip, doc)?;
    }
    let zip = RefCell::new(zip);
    let pictures = PartPictures::new(&zip, &kept, doc);
    let section = page(&slides.html.finish(), Pick::All, &kept, &|at| {
        if at.is_empty() {
            kept.borrow_mut().note(PICTURES_MISSING);
            return None;
        }
        pictures.keep(at)
    })?;
    // a picture that no time was left for is not one the slides lack
    doc.check()?;
    Ok(whole("pptx", found, section, kept.into_inner()))
}

/// What the master of the slides has a place for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    /// It is a box of its own.
    #[default]
    Free,
    Title,
    /// Its paragraphs are points where they say nothing else.
    Points,
    /// A date, a number or a footer, as every slide has it.
    Aside,
}

impl Place {
    fn of(a: &Attrs) -> Self {
        match a.get("type").map(String::as_str) {
            Some("title" | "ctrTitle") => Self::Title,
            Some("dt" | "ftr" | "sldNum" | "hdr" | "sldImg") => Self::Aside,
            Some("subTitle") => Self::Free,
            _ => Self::Points,
        }
    }
}

/// Whether the notes of a slide have words, its number and the like aside.
fn says_more(data: &[u8], doc: &Document) -> Result<bool> {
    let (mut place, mut in_text, mut found) = (Place::Free, false, false);
    walk(data, Dialect::Office, doc, |item| {
        match item {
            Item::Start("sp", _) => place = Place::Free,
            Item::Start("ph", a) => place = Place::of(a),
            Item::Start(name, _) => in_text = name == "t",
            Item::End(_) => in_text = false,
            Item::Text(text) => found |= in_text && place != Place::Aside && !text.trim().is_empty(),
        }
        Ok(())
    })?;
    Ok(found)
}

/// What a paragraph says of the sign before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sign {
    #[default]
    Unsaid,
    None,
    Point,
    Number {
        start: u32,
        is_plain: bool,
    },
}

#[derive(Default)]
struct Paragraph {
    words: Words,
    level: usize,
    sign: Sign,
}

#[derive(Default)]
struct Shape {
    place: Place,
    paragraphs: Vec<Paragraph>,
}

/// A slide while it is read.
struct Slide<'a> {
    kept: &'a RefCell<Kept>,
    named: &'a Named,
    is_hidden: bool,
    title: Words,
    html: Html,
    shape: Option<Shape>,
    paragraph: Option<Paragraph>,
    marks: Marks,
    link: Option<Rc<str>>,
    /// Whether what comes is a run's properties.
    in_properties: bool,
    in_text: bool,
    /// What the picture that comes next shows, and where it leads to.
    alternative: String,
    picture_link: Option<Rc<str>>,
    /// How far the numbers of the text are, at each level.
    counts: [Option<u32>; LEVELS],
    alternates: Alternates,
    depth: usize,
    /// The depth of what is left out.
    skip: usize,
}

impl<'a> Slide<'a> {
    fn new(kept: &'a RefCell<Kept>, named: &'a Named) -> Self {
        Self {
            kept,
            named,
            is_hidden: false,
            title: Words::default(),
            html: Html::default(),
            shape: None,
            paragraph: None,
            marks: Marks::default(),
            link: None,
            in_properties: false,
            in_text: false,
            alternative: String::new(),
            picture_link: None,
            counts: [None; LEVELS],
            alternates: Alternates::default(),
            depth: 0,
            skip: 0,
        }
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
            }
            Item::Text(text) => {
                if self.skip == 0 && self.in_text {
                    self.words(text)?;
                }
            }
            Item::End(name) => {
                if self.skip == 0 {
                    self.end(name)?;
                } else if self.skip == self.depth {
                    self.skip = 0;
                }
                self.depth -= 1;
            }
        }
        Ok(())
    }

    fn start(&mut self, name: &str, a: &Attrs) -> Result {
        if self.alternates.start(name) {
            self.skip = self.depth;
            return Ok(());
        }
        let is_so = |name: &str| a.contains_key(name) && is_on(a, name);
        let link = |slide: &Self| {
            let relation = slide.named.get(a.get("r:id"));
            relation.map(|relation| address(&relation.target))
        };
        match name {
            "sld" if self.depth != 1 => return Err("malformed"),
            "sld" => {
                self.is_hidden = a.contains_key("show") && !is_on(a, "show");
                if self.is_hidden {
                    self.skip = self.depth;
                }
            }
            _ if self.depth == 1 => return Err("malformed"),
            "sp" => {
                self.html.settle();
                self.counts = [None; LEVELS];
                self.shape = Some(Shape::default());
            }
            "ph" => {
                if let Some(shape) = self.shape.as_mut() {
                    shape.place = Place::of(a);
                }
            }
            "cNvPr" if is_so("hidden") => {
                self.kept.borrow_mut().note_once(HIDDEN);
                // the drawing whose properties' name this is
                self.skip = self.depth.saturating_sub(2).max(1);
                self.shape = None;
            }
            "cNvPr" => {
                let said = ["descr", "title"].iter().find_map(|name| a.get(*name));
                self.alternative = said.cloned().unwrap_or_default();
                self.picture_link = None;
            }
            "hlinkClick" if self.in_properties => self.link = link(self),
            "hlinkClick" if self.paragraph.is_none() => self.picture_link = link(self),
            "p" => self.paragraph = Some(Paragraph::default()),
            "pPr" => {
                if let Some(paragraph) = self.paragraph.as_mut() {
                    let level = a.get("lvl").and_then(|level| level.parse::<usize>().ok());
                    paragraph.level = level.unwrap_or_default().min(LEVELS - 1);
                }
            }
            "buNone" => self.sign(Sign::None),
            "buChar" => self.sign(Sign::Point),
            "buAutoNum" => self.sign(Sign::Number {
                start: a.get("startAt").and_then(|start| start.parse().ok()).unwrap_or(1),
                is_plain: a.get("type").is_none_or(|kind| kind.starts_with("arabic")),
            }),
            "buBlip" => {
                self.sign(Sign::Point);
                self.skip = self.depth;
            }
            "r" | "fld" => {
                self.marks = Marks::default();
                self.link = None;
            }
            "rPr" => {
                self.in_properties = true;
                self.marks = Marks {
                    bold: is_so("b"),
                    italic: is_so("i"),
                    strike: a.get("strike").is_some_and(|kind| kind != "noStrike"),
                    code: false,
                };
            }
            "t" => self.in_text = true,
            "br" => {
                if let Some(paragraph) = self.paragraph.as_mut() {
                    paragraph.words.line_break();
                }
            }
            "blip" if !self.in_properties => self.picture(a)?,
            "chart" | "relIds" | "oleObj" => {
                self.alternates.shown += 1;
                self.note(OBJECTS);
                self.skip = self.depth;
            }
            // the picture that stands for it is kept
            "videoFile" | "audioFile" | "quickTimeFile" => self.note(OBJECTS),
            "oMath" => self.note(EQUATIONS),
            // what is behind the slide, and how it moves
            "bg" | "timing" | "transition" => self.skip = self.depth,
            "tbl" => {
                self.html.begin_table();
                self.alternates.shown += 1;
            }
            "tr" => self.html.begin_row(),
            // the cell before it reaches over it
            "tc" if is_so("hMerge") => self.skip = self.depth,
            "tc" => {
                let columns = a.get("gridSpan").and_then(|count| count.parse().ok());
                self.html.begin_cell(columns.unwrap_or(1), 1)?;
                self.counts = [None; LEVELS];
                if is_so("vMerge") {
                    self.html.end_cell();
                    self.skip = self.depth;
                }
            }
            _ => {
                if let Some(sign) = equation_sign(name, a) {
                    self.words(sign.encode_utf8(&mut [0; 4]))?;
                }
            }
        }
        Ok(())
    }

    fn end(&mut self, name: &str) -> Result {
        self.alternates.end(name);
        match name {
            "sp" => self.end_shape()?,
            "p" => {
                let Some(paragraph) = self.paragraph.take() else {
                    return Ok(());
                };
                match self.shape.as_mut() {
                    Some(shape) => shape.paragraphs.push(paragraph),
                    None => self.write(paragraph)?,
                }
            }
            "r" | "fld" => {
                self.marks = Marks::default();
                self.link = None;
            }
            "rPr" => self.in_properties = false,
            "t" => self.in_text = false,
            "d" => self.words(")")?,
            "tbl" => self.html.end_table(),
            "tr" => self.html.end_row(),
            "tc" => self.html.end_cell(),
            _ => {}
        }
        Ok(())
    }

    fn sign(&mut self, sign: Sign) {
        if let Some(paragraph) = self.paragraph.as_mut() {
            paragraph.sign = sign;
        }
    }

    fn words(&mut self, text: &str) -> Result {
        let Some(paragraph) = self.paragraph.as_mut() else {
            return Ok(());
        };
        let is_title = self.shape.as_ref().is_some_and(|shape| shape.place == Place::Title);
        let marks = Marks {
            bold: self.marks.bold && !is_title,
            ..self.marks
        };
        self.alternates.shown += usize::from(!text.trim().is_empty());
        paragraph.words.text(text, marks, self.link.as_ref())
    }

    fn picture(&mut self, a: &Attrs) -> Result {
        let (embedded, linked) = (a.get("r:embed"), a.get("r:link"));
        if embedded.or(linked).is_none() {
            return Ok(());
        }
        let mut words = Words::default();
        let at = self.named.picture(embedded, linked);
        words.picture(&at, &self.alternative, self.picture_link.as_ref())?;
        self.alternates.shown += 1;
        self.html.paragraph(Block::Plain, words)
    }

    /// The text of a drawing ends: whether its paragraphs are points is known by how many it has.
    fn end_shape(&mut self) -> Result {
        let Some(shape) = self.shape.take() else { return Ok(()) };
        match shape.place {
            Place::Aside => {}
            Place::Title => {
                for paragraph in shape.paragraphs {
                    if !paragraph.words.is_empty() {
                        self.title.join(paragraph.words);
                    }
                }
            }
            Place::Free | Place::Points => {
                let several = shape
                    .paragraphs
                    .iter()
                    .filter(|paragraph| !paragraph.words.is_empty())
                    .count()
                    > 1;
                for mut paragraph in shape.paragraphs {
                    if shape.place == Place::Points && several && paragraph.sign == Sign::Unsaid {
                        paragraph.sign = Sign::Point;
                    }
                    self.write(paragraph)?;
                }
            }
        }
        Ok(())
    }

    fn write(&mut self, paragraph: Paragraph) -> Result {
        // no program numbers a line without words
        if paragraph.words.is_empty() {
            return Ok(());
        }
        let level = paragraph.level;
        self.counts[level + 1..].fill(None);
        let block = match paragraph.sign {
            Sign::Number { start, is_plain } => {
                let number = self.counts[level].map_or(start, |count| count.saturating_add(1));
                if self.counts[level].replace(number).is_none() && !is_plain {
                    self.note(NUMBERING);
                }
                Block::Item {
                    level,
                    number: Some(number),
                }
            }
            sign => {
                self.counts[level] = None;
                match sign {
                    Sign::Point => Block::Item { level, number: None },
                    _ => Block::Plain,
                }
            }
        };
        self.html.paragraph(block, paragraph.words)
    }
}
