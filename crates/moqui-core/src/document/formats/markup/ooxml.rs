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

use std::collections::HashMap;

use super::super::archive::{part, Package};
use super::super::office::{relations, Attrs, Relation};
use super::{first_words, one_line};
use crate::document::{Document, Result};

/// A switch, on by its name alone.
pub(super) fn is_on(attributes: &Attrs, name: &str) -> bool {
    !attributes
        .get(name)
        .is_some_and(|value| matches!(value.as_str(), "0" | "false" | "off"))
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

/// The sign that stands for the place of an equation's part, which is under, over or between others, where the part starts.
pub(super) fn equation_sign(name: &str, a: &Attrs) -> Option<char> {
    match name {
        "den" => Some('/'),
        "sup" => Some('^'),
        "sub" => Some('_'),
        "d" => Some('('),
        // the sign of a sum; an accent has no place of its own
        "chr" => {
            let is_accent = |sign: &char| matches!(sign, '\u{300}'..='\u{36f}' | '\u{20d0}'..='\u{20ff}');
            a.get("m:val")?.chars().next().filter(|sign| !is_accent(sign))
        }
        _ => None,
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
