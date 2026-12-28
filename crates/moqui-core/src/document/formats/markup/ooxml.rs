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

//! What the files of Word and PowerPoint have in common for a page: what their parts name, the ways one thing is drawn, and
//! the title of the file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::super::archive::{part, Package};
use super::super::office::{relations, walk, Attrs, Dialect, Item, Relation};
use super::{one_line, Kept, PARTS_UNREAD};
use crate::document::{Document, Result};

/// The longest address of a link that is kept: longer than any that leads to a page.
const LONGEST_ADDRESS: usize = 8 * 1024;

/// A switch, on by its name alone.
pub(super) fn is_on(attributes: &Attrs, name: &str) -> bool {
    !attributes
        .get(name)
        .is_some_and(|value| matches!(value.as_str(), "0" | "false" | "off"))
}

/// The address of a link, as each of its runs shares it.
pub(super) fn address(of: &str) -> Rc<str> {
    // one too long is none, and its words stay
    Rc::from(if of.len() > LONGEST_ADDRESS { "" } else { of })
}

/// What a part names by its ids.
pub(super) struct Named {
    source: String,
    relations: HashMap<String, Relation>,
}

impl Named {
    pub fn by(zip: &mut Package<'_>, source: &str, doc: &Document) -> Result<Self> {
        Ok(Self {
            source: source.to_string(),
            relations: relations(zip, source, doc)?
                .into_iter()
                .map(|relation| (relation.id.clone(), relation))
                .collect(),
        })
    }

    pub fn get(&self, id: Option<&String>) -> Option<&Relation> {
        self.relations.get(id?)
    }

    /// The part of this kind, the first by its name.
    pub fn of_kind(&self, kind: &str) -> Option<String> {
        let parts = self.relations.values().filter(|relation| relation.kind == kind);
        parts.filter_map(|relation| relation.part(&self.source).ok()).min()
    }

    /// The part an id leads to.
    pub fn part(&self, id: Option<&String>) -> Option<String> {
        self.get(id)?.part(&self.source).ok()
    }

    /// Where a picture is: the part, or its address on a website; empty when it is nowhere.
    pub fn picture(&self, embedded: Option<&String>, linked: Option<&String>) -> String {
        self.part(embedded)
            .or_else(|| self.part(linked))
            .or_else(|| self.get(linked).map(|relation| relation.target.clone()))
            .unwrap_or_default()
    }
}

/// The ways a file gives to draw one thing (`AlternateContent`), of which the first that shows something is taken.
#[derive(Default)]
pub(super) struct Alternates {
    open: Vec<Alternate>,
    /// How many words, pictures and other things were shown so far.
    pub shown: usize,
}

struct Alternate {
    before: usize,
    done: bool,
}

impl Alternates {
    /// An element starts. Whether it is another way for what was shown already.
    pub fn start(&mut self, name: &str) -> bool {
        match name {
            "AlternateContent" => self.open.push(Alternate {
                before: self.shown,
                done: false,
            }),
            "Choice" | "Fallback" => return self.open.last().is_some_and(|open| open.done),
            _ => {}
        }
        false
    }

    pub fn end(&mut self, name: &str) {
        match name {
            "AlternateContent" => {
                self.open.pop();
            }
            "Choice" => {
                if let Some(open) = self.open.last_mut() {
                    open.done |= self.shown > open.before;
                }
            }
            _ => {}
        }
    }
}

/// A part a page can do without: one that is damaged is counted, and there is nothing of it.
pub(super) fn without<T: Default>(read: Result<T>, kept: &RefCell<Kept>) -> Result<T> {
    match read {
        Err("malformed") => {
            kept.borrow_mut().note(PARTS_UNREAD);
            Ok(T::default())
        }
        read => read,
    }
}

/// The words of the first element of this name in a part.
pub(super) fn first_words(data: &[u8], name: &str, doc: &Document) -> Result<String> {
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

/// The title among the file's properties.
pub(super) fn title(zip: &mut Package<'_>, doc: &Document) -> Result<String> {
    let words = Named::by(zip, "", doc).and_then(|named| match named.of_kind("core-properties") {
        Some(name) => first_words(&part(zip, &name, doc)?, "title", doc),
        None => Ok(String::new()),
    });
    match words {
        Ok(title) => Ok(one_line(&title)),
        // the file's own name will do
        Err("malformed") => Ok(String::new()),
        Err(reason) => Err(reason),
    }
}
