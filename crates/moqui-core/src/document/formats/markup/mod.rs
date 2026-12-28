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

//! A document made the Markdown of a page, with the pictures it has (plans/File-Opening.md). A file is read here as HTML, or
//! made such, and `moqui_lib::html_md` writes the Markdown. Nothing is fetched. What a page does not keep is counted by a
//! note, for the person who made it: a text is kept whole or the file is refused.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine as _;
use moqui_lib::html_md::{self, Options, Pick, Target};
use pulldown_cmark::{Event, Parser};

use super::super::{Document, Result};
use super::archive::{part, Package};
use super::office::{walk, Dialect, Item};
use crate::resource::blob::blob_id;
use crate::service::model_image;

mod blocks;
pub(in crate::document) mod docx;
mod docx_styles;
pub(in crate::document) mod epub;
pub(in crate::document) mod markdown;
pub(in crate::document) mod odf;
mod odf_styles;
mod ooxml;
pub(in crate::document) mod pptx;
pub(in crate::document) mod rtf;
mod rtf_tables;
pub(in crate::document::formats) mod word;

/// The most bytes of Markdown of one page.
pub(in crate::document) const PAGE: usize = 1024 * 1024;
/// The most of a book's chapters together, which a script is given at once.
pub(in crate::document) const ALL_PAGES: usize = 8 * PAGE;
/// The most characters of a title.
pub(in crate::document) const TITLE: usize = 200;
/// The most pictures, the most bytes of one, and of all.
pub(in crate::document) const PICTURES: usize = 200;
pub(in crate::document) const PICTURE: usize = 10 * 1024 * 1024;
pub(in crate::document) const ALL_PICTURES: usize = 32 * 1024 * 1024;
/// The longest side of a picture that is drawn again, as its own kind is not kept.
const SIDE: u32 = 2576;

/// Where a page's files are, seen from its text.
const ATTACHMENTS: &str = "_attachments/";
/// The schemes of a link that is kept.
const LINKS: [&str; 4] = ["http", "https", "mailto", "tel"];

/// The notes: what is counted of what a page does not have as the file has it.
pub(in crate::document) const PICTURES_MISSING: &str = "picturesMissing";
pub(in crate::document) const PICTURES_REFUSED: &str = "picturesRefused";
pub(in crate::document) const PICTURES_BEYOND: &str = "picturesBeyond";
pub(in crate::document) const PICTURES_ELSEWHERE: &str = "picturesElsewhere";
pub(in crate::document) const LINKS_AS_WORDS: &str = "linksAsWords";
pub(in crate::document) const PARTS_UNREAD: &str = "partsUnread";
pub(in crate::document) const CHARACTERS: &str = "characters";
pub(in crate::document) const CODE_PAGE: &str = "codePage";
pub(in crate::document) const ARTICLE: &str = "article";
pub(in crate::document) const HEADERS: &str = "headers";
pub(in crate::document) const COMMENTS: &str = "comments";
pub(in crate::document) const DELETED: &str = "deleted";
pub(in crate::document) const HIDDEN: &str = "hidden";
pub(in crate::document) const OBJECTS: &str = "objects";
pub(in crate::document) const EQUATIONS: &str = "equations";
pub(in crate::document) const NUMBERING: &str = "numbering";
pub(in crate::document) const HEADING_NUMBERS: &str = "headingNumbers";
pub(in crate::document) const SYMBOLS: &str = "symbols";
pub(in crate::document) const HIDDEN_SLIDES: &str = "hiddenSlides";
pub(in crate::document) const SPEAKER_NOTES: &str = "speakerNotes";

pub(in crate::document) type Notes = BTreeMap<&'static str, usize>;

/// A page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::document) struct Section {
    /// Empty when the file gives it none.
    pub title: String,
    pub markdown: String,
    /// The names of its pictures, each once.
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::document) struct Picture {
    /// Of `[a-z0-9._-]`, and its own among the pictures.
    pub filename: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::document) struct Converted {
    /// `html`, `md`, `txt`, `epub`, `docx`, `odt`, `pptx`, `odp`, `rtf`.
    pub format: String,
    /// Empty when the file gives it none.
    pub title: String,
    pub sections: Vec<Section>,
    pub pictures: Vec<Picture>,
    pub notes: Notes,
}

/// The pictures kept so far, and what is not kept.
#[derive(Default)]
struct Kept {
    pictures: Vec<Picture>,
    /// Where each content went, or that it is not kept.
    known: HashMap<String, Option<String>>,
    names: HashSet<String>,
    bytes: usize,
    notes: Notes,
}

/// A picture's address, for what it says without the file.
#[derive(Debug, PartialEq, Eq)]
enum Address {
    /// It is the picture itself, which is at this address now, or is not kept.
    Data(Option<String>),
    /// It is on another site.
    Elsewhere(String),
    /// It is a place in or beside the file.
    Near,
}

impl Kept {
    fn note(&mut self, code: &'static str) {
        *self.notes.entry(code).or_default() += 1;
    }

    /// Note what is told once, however often it is.
    fn note_once(&mut self, code: &'static str) {
        self.notes.entry(code).or_insert(1);
    }

    fn link(&mut self, given: &str) -> Option<String> {
        let kept = html_md::absolute(given, &LINKS);
        if kept.is_none() {
            self.note(LINKS_AS_WORDS);
        }
        kept
    }

    fn address(&mut self, given: &str) -> Address {
        let given = given.trim();
        if given
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
        {
            let data = given[5..].split_once(',').and_then(|(kind, data)| {
                let coded = kind.trim_end().to_ascii_lowercase().ends_with(";base64");
                coded.then(|| data_of(data)).flatten()
            });
            return Address::Data(match data {
                Some(bytes) => self.add("picture", bytes),
                None => {
                    self.note(PICTURES_REFUSED);
                    None
                }
            });
        }
        match html_md::absolute(given, &["http", "https"]) {
            Some(address) => {
                self.note(PICTURES_ELSEWHERE);
                Address::Elsewhere(address)
            }
            None => Address::Near,
        }
    }

    /// Keep a picture under a name like `wanted`: its address in the page, or none when it is not one a page may have, or
    /// is past a limit.
    fn add(&mut self, wanted: &str, bytes: Vec<u8>) -> Option<String> {
        if bytes.len() > PICTURE {
            self.note(PICTURES_BEYOND);
            return None;
        }
        let id = blob_id(&bytes);
        if let Some(known) = self.known.get(&id) {
            return known.clone();
        }
        let address = self.add_new(wanted, bytes);
        self.known.insert(id, address.clone());
        address
    }

    fn add_new(&mut self, wanted: &str, bytes: Vec<u8>) -> Option<String> {
        // before it is drawn again, which takes time
        if self.pictures.len() >= PICTURES {
            self.note(PICTURES_BEYOND);
            return None;
        }
        let Some((bytes, content_type)) = shown(bytes) else {
            self.note(PICTURES_REFUSED);
            return None;
        };
        if self.bytes + bytes.len() > ALL_PICTURES {
            self.note(PICTURES_BEYOND);
            return None;
        }
        self.bytes += bytes.len();
        let extension = match content_type {
            "image/jpeg" => "jpg",
            other => other.trim_start_matches("image/"),
        };
        let stem = plain_name(wanted);
        let filename = (1..)
            .map(|n| match n {
                1 => format!("{stem}.{extension}"),
                n => format!("{stem}-{n}.{extension}"),
            })
            .find(|name| !self.names.contains(name))?;
        self.names.insert(filename.clone());
        let address = format!("{ATTACHMENTS}{filename}");
        self.pictures.push(Picture {
            filename,
            content_type,
            bytes,
        });
        Some(address)
    }
}

/// The pictures of a package's parts, each read once.
struct PartPictures<'a, 'z> {
    zip: &'a RefCell<Package<'z>>,
    kept: &'a RefCell<Kept>,
    doc: &'a Document,
    known: RefCell<HashMap<String, Option<String>>>,
}

impl<'a, 'z> PartPictures<'a, 'z> {
    fn new(zip: &'a RefCell<Package<'z>>, kept: &'a RefCell<Kept>, doc: &'a Document) -> Self {
        Self {
            zip,
            kept,
            doc,
            known: RefCell::default(),
        }
    }

    /// Keep the picture that is the part `at`: its address in the page.
    fn keep(&self, at: &str) -> Option<String> {
        if let Some(known) = self.known.borrow().get(at) {
            return known.clone();
        }
        let read = part(&mut self.zip.borrow_mut(), at, self.doc);
        let mut kept = self.kept.borrow_mut();
        let address = match read {
            Ok(bytes) => kept.add(at.rsplit('/').next().unwrap_or_default(), bytes),
            Err(reason) => {
                kept.note(if reason == "limit" {
                    PICTURES_BEYOND
                } else {
                    PICTURES_MISSING
                });
                None
            }
        };
        self.known.borrow_mut().insert(at.to_string(), address.clone());
        address
    }
}

/// The longest address of a link that is kept: longer than any that leads to a page.
const LONGEST_ADDRESS: usize = 8 * 1024;

/// The address of a link, as each of its runs shares it.
fn address(of: &str) -> Rc<str> {
    // one too long is none, and its words stay
    Rc::from(if of.len() > LONGEST_ADDRESS { "" } else { of })
}

/// A part a page can do without: one that is damaged is counted, and there is nothing of it.
fn without<T: Default>(read: Result<T>, kept: &RefCell<Kept>) -> Result<T> {
    match read {
        Err("malformed") => {
            kept.borrow_mut().note(PARTS_UNREAD);
            Ok(T::default())
        }
        read => read,
    }
}

/// The words of the first element of this name in a part.
fn first_words(data: &[u8], name: &str, doc: &Document) -> Result<String> {
    let mut words: Option<String> = None;
    let mut inside = false;
    walk(data, Dialect::Office, doc, |item| {
        match item {
            Item::Start(tag, _) if tag == name && words.is_none() => {
                inside = true;
                words = Some(String::new());
            }
            Item::End(tag) if tag == name => inside = false,
            Item::Text(text) if inside => words.get_or_insert_default().push_str(text),
            _ => {}
        }
        Ok(())
    })?;
    Ok(words.unwrap_or_default())
}

/// The bytes of a `data:` address, whose padding and line breaks are as its writer left them.
fn data_of(data: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let mut data = crate::web::percent_decode_path(data).into_bytes();
    data.retain(|byte| !byte.is_ascii_whitespace());
    LENIENT.decode(data).ok().filter(|bytes| !bytes.is_empty())
}

/// The media type of a picture that a page keeps as it came, by its first bytes. Never an SVG, which can hold script.
pub(in crate::document) fn kept_type(bytes: &[u8]) -> Option<&'static str> {
    crate::screen::pdf::image_type(bytes)
        .filter(|kind| matches!(*kind, "image/png" | "image/jpeg" | "image/gif" | "image/webp"))
}

/// A picture as a page shows it: itself, or of a kind no browser shows a PNG or JPEG of it.
fn shown(bytes: Vec<u8>) -> Option<(Vec<u8>, &'static str)> {
    if let Some(kind) = kept_type(&bytes) {
        let whole = !cfg!(feature = "image") || model_image::size_of(&bytes).is_some();
        return whole.then_some((bytes, kind));
    }
    if !(bytes.starts_with(b"BM") || bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*")) {
        return None;
    }
    let drawn = model_image::render(&bytes, SIDE).ok()?;
    Some((drawn.bytes, drawn.media_type))
}

/// A file's name without its end, of `[a-z0-9-]` alone. One that is only its content's hash, as LibreOffice gives it, is none.
fn plain_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    if stem.len() >= 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return "picture".to_string();
    }
    let words = stem.split(|c: char| !c.is_ascii_alphanumeric());
    let plain = words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join("-");
    let plain: String = plain.to_ascii_lowercase().chars().take(60).collect();
    match plain.trim_end_matches('-') {
        "" => "picture".to_string(),
        plain => plain.to_string(),
    }
}

/// Whether a name is one that [`Kept::add`] may have given.
pub(in crate::document) fn is_picture_name(name: &str) -> bool {
    name.len() <= 80
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

/// A title as one line of a length a page's name may have.
fn one_line(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(TITLE).collect::<String>().trim_end().to_string()
}

/// The words of the heading a page begins with, pictures before it aside; empty when it begins with another text.
fn leading_heading(markdown: &str) -> String {
    let mut lines = markdown.lines().map(str::trim);
    let first = lines.find(|line| !line.is_empty() && !(line.starts_with("![") && line.ends_with(')')));
    let Some(heading) = first.filter(|line| line.starts_with('#')) else {
        return String::new();
    };
    let mut events = Parser::new(heading);
    if !matches!(events.next(), Some(Event::Start(pulldown_cmark::Tag::Heading { .. }))) {
        return String::new();
    }
    let words: String = events
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) => Some(text.into_string()),
            _ => None,
        })
        .collect();
    one_line(&words)
}

/// A text file's text: as its byte order mark, `mime` or its own beginning say it is written, else UTF-8, else what a browser
/// takes such a page for.
fn decoded(bytes: &[u8], mime: &str, kept: &mut Kept) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let mark = |text: &str, before: &str| -> Option<&'static encoding_rs::Encoding> {
        let label = text.split_once(before)?.1.trim_start_matches(['"', '\'', ' ']);
        let end = label.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')));
        // what could be read this far is not written in UTF-16
        encoding_rs::Encoding::for_label(&label.as_bytes()[..end.unwrap_or(label.len())])
            .map(encoding_rs::Encoding::output_encoding)
    };
    let markup = head.trim_start().starts_with('<');
    let declared = mark(&mime.to_ascii_lowercase(), "charset=")
        .or_else(|| mark(&head, "charset=").filter(|_| markup))
        .or_else(|| mark(head.split_once("?>")?.0, "encoding=").filter(|_| head.starts_with("<?xml")));
    let (text, _, lost) = declared.unwrap_or(encoding_rs::UTF_8).decode(bytes);
    if !lost {
        return text.into_owned();
    }
    kept.note(CHARACTERS);
    if declared.is_some() {
        return text.into_owned();
    }
    encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()
}

/// [`decoded`] of a whole file, which is no text when it has a NUL.
fn text_of(bytes: &[u8], mime: &str, kept: &mut Kept) -> Result<String> {
    let text = decoded(bytes, mime, kept);
    if text.contains('\0') {
        return Err("unsupportedFormat");
    }
    Ok(text)
}

/// One page of HTML as Markdown. `near` keeps a picture that is in or beside the file, by its address.
fn page(html: &str, pick: Pick, kept: &RefCell<Kept>, near: &dyn Fn(&str) -> Option<String>) -> Result<Section> {
    let resolve = |given: &str, target: Target| {
        if target == Target::Link {
            return kept.borrow_mut().link(given);
        }
        let address = kept.borrow_mut().address(given);
        match address {
            Address::Data(address) => address,
            Address::Elsewhere(address) => Some(address),
            Address::Near => near(given),
        }
    };
    let options = Options {
        pick,
        most: PAGE,
        document: true,
        resolve: &resolve,
    };
    let converted = html_md::convert_with(html, options).ok_or("limit")?;
    let files = converted.images.iter().filter_map(|to| to.strip_prefix(ATTACHMENTS));
    Ok(Section {
        title: String::new(),
        files: files.map(str::to_string).collect(),
        markdown: converted.markdown,
    })
}

fn whole(format: &str, title: String, section: Section, kept: Kept) -> Converted {
    Converted {
        format: format.to_string(),
        title,
        sections: vec![section],
        pictures: kept.pictures,
        notes: kept.notes,
    }
}

/// An HTML file: its article when it has exactly one, else all of it.
pub(in crate::document) fn html(bytes: &[u8], mime: &str) -> Result<Converted> {
    let kept = RefCell::new(Kept::default());
    let html = text_of(bytes, mime, &mut kept.borrow_mut())?;
    let pick = match ["article", "main"].map(|name| html_md::count_elements(&html, name)) {
        [1, _] | [0, 1] => Pick::Article,
        _ => Pick::All,
    };
    if pick == Pick::Article {
        kept.borrow_mut().note(ARTICLE);
    }
    let section = page(&html, pick, &kept, &|_| {
        kept.borrow_mut().note(PICTURES_MISSING);
        None
    })?;
    let mut title = leading_heading(&section.markdown);
    if title.is_empty() {
        title = html_title(&html);
    }
    Ok(whole("html", title, section, kept.into_inner()))
}

/// The words of the first `<title>`.
fn html_title(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let words = || {
        let open = lower.find("<title")?;
        let start = open + lower[open..].find('>')? + 1;
        let end = start + lower[start..].find("</title")?;
        Some(&html[start..end])
    };
    words_of(words().unwrap_or_default())
}

/// The words of a small part of HTML, as a title.
fn words_of(html: &str) -> String {
    let words: String = html.chars().take(1_000).collect();
    let read = crate::screen::html_text::html_text(&words);
    one_line(
        &read
            .blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A plain text, each line of it a line.
pub(in crate::document) fn text(bytes: &[u8], mime: &str) -> Result<Converted> {
    let kept = RefCell::new(Kept::default());
    let text = text_of(bytes, mime, &mut kept.borrow_mut())?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    // each of these stays, so the work is not begun for a text that is no page anyhow
    if text.bytes().filter(|byte| *byte > b' ' && *byte != 0x7f).count() > PAGE {
        return Err("limit");
    }
    let mut html = String::with_capacity(text.len());
    let mut open = false;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            open = false;
            continue;
        }
        html.push_str(if open { "<br>" } else { "<p>" });
        open = true;
        html.push_str(&line.replace('&', "&amp;").replace('<', "&lt;"));
    }
    let section = page(&html, Pick::All, &kept, &|_| None)?;
    Ok(whole("txt", String::new(), section, kept.into_inner()))
}
