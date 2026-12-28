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

//! An e-book: its chapters in the order they are read, each a page or all of them one.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use moqui_lib::html_md::Pick;

use super::super::archive::{self, part, safe, Package};
use super::super::office::{is_protected, resolve, walk, Dialect, Item};
use super::super::MEMBERS;
use super::{decoded, leading_heading, one_line, page, Converted, Kept, Section};
use super::{ALL_PAGES, PAGE, PARTS_UNREAD, PICTURES_BEYOND, PICTURES_MISSING};
use crate::document::{Document, Result};

/// What a book's package file names.
#[derive(Default)]
pub(in crate::document) struct Book {
    title: String,
    /// The part of each chapter, in the order of reading; none for one that is no page of the book.
    pub chapters: Vec<Option<String>>,
    /// The table of contents of EPUB 3, a page of links, and that of EPUB 2.
    nav: Option<String>,
    ncx: Option<String>,
}

/// The part an address in the part `base` names. An address has a space and other signs by their number.
fn located(zip: &Package<'_>, base: &str, address: &str) -> Result<String> {
    let address = address.split(['#', '?']).next().unwrap_or_default();
    let written = resolve(base, address);
    if !address.contains('%') || written.as_ref().is_ok_and(|name| zip.index_for_name(name).is_some()) {
        return written;
    }
    resolve(base, &crate::web::percent_decode_path(address))
}

impl Book {
    pub fn of(zip: &mut Package<'_>, doc: &Document) -> Result<Self> {
        if is_protected(zip, doc)? {
            return Err("encrypted");
        }
        let mut root = None;
        walk(&part(zip, "META-INF/container.xml", doc)?, Dialect::Book, doc, |item| {
            if let Item::Start("rootfile", a) = item {
                root = root.take().or_else(|| a.get("full-path").cloned());
            }
            Ok(())
        })?;
        let file = root.filter(|name| safe(name)).ok_or("malformed")?;
        let mut book = Self::default();
        let mut paths = HashMap::new();
        let mut spine = Vec::new();
        let mut title: Option<String> = None;
        let mut in_title = false;
        walk(&part(zip, &file, doc)?, Dialect::Book, doc, |item| {
            match item {
                Item::Start("title", _) if title.is_none() => {
                    in_title = true;
                    title = Some(String::new());
                }
                Item::Text(words) if in_title => title.get_or_insert_default().push_str(words),
                Item::End("title") => in_title = false,
                Item::Start("item", a) => {
                    let kind = a.get("media-type").map(String::as_str).unwrap_or_default();
                    let path = a
                        .get("href")
                        .ok_or("malformed")
                        .and_then(|href| located(zip, &file, href));
                    if matches!(kind, "application/xhtml+xml" | "text/html") {
                        let path = path?;
                        let of_contents = |a: &str| a.split_whitespace().any(|property| property == "nav");
                        if a.get("properties").is_some_and(|a| of_contents(a)) {
                            book.nav = Some(path.clone());
                        }
                        if paths.insert(a.get("id").ok_or("malformed")?.clone(), path).is_some() {
                            return Err("malformed");
                        }
                    } else if kind == "application/x-dtbncx+xml" {
                        book.ncx = path.ok();
                    }
                }
                Item::Start("itemref", a) => spine.push(a.get("idref").cloned().ok_or("malformed")?),
                _ => {}
            }
            if paths.len() > MEMBERS || spine.len() > MEMBERS {
                return Err("limit");
            }
            Ok(())
        })?;
        if spine.is_empty() {
            return Err("malformed");
        }
        book.title = one_line(&title.unwrap_or_default());
        book.chapters = spine.iter().map(|id| paths.get(id).cloned()).collect();
        Ok(book)
    }

    /// The title each part has in the table of contents: that of the first entry that leads to it.
    fn titles(&self, zip: &mut Package<'_>, doc: &Document) -> Result<HashMap<String, String>> {
        for (file, read) in [(&self.nav, nav_entries as Entries), (&self.ncx, ncx_entries as Entries)] {
            let Some(file) = file else { continue };
            let mut titles = HashMap::new();
            let found = part(zip, file, doc).and_then(|data| {
                read(&data, doc, &mut |address, title| {
                    let title = one_line(title);
                    if let Some(path) = located(zip, file, address).ok().filter(|_| !title.is_empty()) {
                        titles.entry(path).or_insert(title);
                    }
                })
            });
            match found {
                // a book is read without its contents
                Ok(()) | Err("malformed") if titles.is_empty() => {}
                Ok(()) | Err("malformed") => return Ok(titles),
                Err(reason) => return Err(reason),
            }
        }
        Ok(HashMap::new())
    }
}

type Entries = fn(&[u8], &Document, &mut dyn FnMut(&str, &str)) -> Result<()>;

fn nav_entries(data: &[u8], doc: &Document, found: &mut dyn FnMut(&str, &str)) -> Result<()> {
    let (mut in_contents, mut address, mut title) = (false, None, String::new());
    walk(data, Dialect::Book, doc, |item| {
        match item {
            Item::Start("nav", a) => {
                in_contents = a
                    .get("epub:type")
                    .is_some_and(|kinds| kinds.split_whitespace().any(|kind| kind == "toc"));
            }
            Item::End("nav") => in_contents = false,
            Item::Start("a", a) if in_contents => {
                address = a.get("href").cloned();
                title.clear();
            }
            Item::Text(words) if address.is_some() => title.push_str(words),
            Item::End("a") => {
                if let Some(address) = address.take() {
                    found(&address, &title);
                }
            }
            _ => {}
        }
        Ok(())
    })
}

fn ncx_entries(data: &[u8], doc: &Document, found: &mut dyn FnMut(&str, &str)) -> Result<()> {
    let (mut in_map, mut in_text, mut title) = (false, false, String::new());
    walk(data, Dialect::Book, doc, |item| {
        match item {
            Item::Start("navMap", _) => in_map = true,
            Item::End("navMap") => in_map = false,
            Item::Start("text", _) => {
                in_text = in_map;
                title.clear();
            }
            Item::Text(words) if in_text => title.push_str(words),
            Item::End("text") => in_text = false,
            Item::Start("content", a) if in_map => {
                if let Some(address) = a.get("src") {
                    found(address, &title);
                }
            }
            _ => {}
        }
        Ok(())
    })
}

/// A book as one page, or with `split` as a page for each chapter: a part that neither the contents nor a heading of its own
/// names goes on with the one before it. The first page has no title when nothing names it.
pub(in crate::document) fn read(bytes: &[u8], split: bool, doc: &mut Document) -> Result<Converted> {
    let mut zip = archive::open(bytes, doc)?;
    let doc = &*doc;
    let book = Book::of(&mut zip, doc)?;
    let titles = book.titles(&mut zip, doc)?;
    let zip = RefCell::new(zip);
    let kept = RefCell::new(Kept::default());
    let pictures: RefCell<HashMap<String, Option<String>>> = RefCell::default();
    let mut seen = HashSet::new();
    let mut sections: Vec<Section> = Vec::new();
    for path in book.chapters {
        doc.check()?;
        let Some(path) = path else {
            kept.borrow_mut().note(PARTS_UNREAD);
            continue;
        };
        // the contents are links into the book
        if !seen.insert(path.clone()) || book.nav.as_ref() == Some(&path) {
            continue;
        }
        let html = match part(&mut zip.borrow_mut(), &path, doc) {
            Ok(data) => decoded(&data, "", &mut kept.borrow_mut()),
            Err("malformed") => {
                kept.borrow_mut().note(PARTS_UNREAD);
                continue;
            }
            Err(reason) => return Err(reason),
        };
        let near = |address: &str| {
            let Ok(at) = located(&zip.borrow(), &path, address) else {
                kept.borrow_mut().note(PICTURES_MISSING);
                return None;
            };
            if let Some(known) = pictures.borrow().get(&at) {
                return known.clone();
            }
            let read = part(&mut zip.borrow_mut(), &at, doc);
            let mut kept = kept.borrow_mut();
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
            pictures.borrow_mut().insert(at, address.clone());
            address
        };
        let mut section = page(&html, Pick::All, &kept, &near)?;
        // a picture that no time was left for is not one the book lacks
        doc.check()?;
        if section.markdown.is_empty() {
            continue;
        }
        if split {
            section.title = titles
                .get(&path)
                .cloned()
                .unwrap_or_else(|| leading_heading(&section.markdown));
        }
        match sections.last_mut() {
            Some(before) if section.title.is_empty() => {
                before.markdown.push('\n');
                before.markdown.push_str(&section.markdown);
                for file in section.files {
                    if !before.files.contains(&file) {
                        before.files.push(file);
                    }
                }
            }
            _ => sections.push(section),
        }
        let too_long = sections.last().is_some_and(|section| section.markdown.len() > PAGE);
        if too_long || sections.iter().map(|section| section.markdown.len()).sum::<usize>() > ALL_PAGES {
            return Err("limit");
        }
    }
    let kept = kept.into_inner();
    if sections.is_empty() {
        if kept.notes.contains_key(PARTS_UNREAD) {
            return Err("malformed");
        }
        sections.push(Section::default());
    }
    let title = match book.title.as_str() {
        "" => leading_heading(&sections[0].markdown),
        title => title.to_string(),
    };
    Ok(Converted {
        format: "epub".to_string(),
        title,
        sections,
        pictures: kept.pictures,
        notes: kept.notes,
    })
}
