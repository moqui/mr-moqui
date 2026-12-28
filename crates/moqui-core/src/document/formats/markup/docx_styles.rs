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

//! What a Word document says of its paragraphs elsewhere: its styles, and the numbers of its lists.

use std::collections::{HashMap, HashSet};

use super::super::office::{walk, Attrs, Dialect, Item};
use super::super::Result;
use super::blocks::{Kind, Look, Mark, LEVELS, MOST_BASES};
use super::ooxml::is_on;
use crate::document::Document;

/// Read one of the properties of a run.
pub(super) fn read_look(look: &mut Look, name: &str, a: &Attrs) {
    let of = match name {
        "b" => &mut look.bold,
        "i" => &mut look.italic,
        "strike" | "dstrike" => &mut look.strike,
        "vanish" | "webHidden" | "specVanish" => &mut look.hidden,
        _ => return,
    };
    *of = Some(is_on(a, "w:val"));
}

/// The list a paragraph is an item of, as it or its style says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ListOf {
    /// `0` for none.
    pub number: Option<String>,
    pub level: Option<usize>,
}

impl ListOf {
    pub fn read(&mut self, name: &str, a: &Attrs) {
        match name {
            "numId" => self.number = Some(id(a, "w:val")),
            "ilvl" => self.level = level(a, "w:val"),
            _ => {}
        }
    }
}

/// An id that many a paragraph repeats: no file has a long one.
fn id(a: &Attrs, name: &str) -> String {
    a.get(name).filter(|id| id.len() <= 100).cloned().unwrap_or_default()
}

fn level(a: &Attrs, name: &str) -> Option<usize> {
    Some(a.get(name)?.parse::<usize>().ok()?.min(LEVELS - 1))
}

/// The level of a heading, from 1, that an outline level gives; none for the text itself.
pub(super) fn outline_level(a: &Attrs) -> Option<u8> {
    let level: u8 = a.get("w:val")?.parse().ok()?;
    (level < 9).then_some(level + 1)
}

#[derive(Clone, Debug, Default)]
pub(super) struct Style {
    pub look: Look,
    pub list: ListOf,
    /// The level of a heading, or none where the style says that it is none.
    pub outline: Option<Option<u8>>,
    kind: Option<Kind>,
    /// Whether it is for code within a line.
    pub is_code: bool,
}

impl Style {
    /// What it says by its name, which Word keeps in English.
    pub fn named(&mut self, name: &str) {
        let name = name.to_ascii_lowercase();
        let heading = name
            .strip_prefix("heading ")
            .and_then(|level| level.trim().parse::<u8>().ok())
            .filter(|level| (1..=9).contains(level));
        self.outline = self.outline.or(heading.map(Some));
        self.kind = match name.as_str() {
            "title" => Some(Kind::Title),
            "quote" | "intense quote" | "quotations" | "block quotation" | "block text" => Some(Kind::Quote),
            "html preformatted" | "preformatted text" | "source code" | "code" => Some(Kind::Code),
            _ if name == "list paragraph" || name.starts_with("list continue") => Some(Kind::More),
            _ => None,
        };
        self.is_code = matches!(
            name.as_str(),
            "html code" | "source text" | "verbatim char" | "code char"
        );
    }

    /// Take from the style this is based on what this does not say.
    pub fn based_on(&mut self, base: &Self) {
        self.look = self.look.or(base.look);
        self.outline = self.outline.or(base.outline);
        // what is based on the title is a line under it
        self.kind = self.kind.or(base.kind.filter(|kind| *kind != Kind::Title));
        self.list.number = self.list.number.take().or_else(|| base.list.number.clone());
        self.list.level = self.list.level.or(base.list.level);
    }

    /// The level of the heading its paragraphs are.
    pub fn heading(&self) -> Option<u8> {
        self.outline.flatten()
    }

    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct Styles {
    by_id: HashMap<String, Style>,
    /// What each is based on.
    bases: HashMap<String, String>,
    /// The paragraph style of one that names none.
    usual: Option<String>,
}

impl Styles {
    pub fn of(data: &[u8], doc: &Document) -> Result<Self> {
        let mut styles = Self::default();
        let mut open: Option<(String, Style)> = None;
        let mut named = String::new();
        // a table style's words are for rows and columns of it, and a change's are what was before it
        let mut aside = 0usize;
        walk(data, Dialect::Office, doc, |item| {
            match item {
                Item::Start(name, _) if aside > 0 || name == "tblStylePr" || name.ends_with("Change") => aside += 1,
                Item::End(_) if aside > 0 => aside -= 1,
                Item::Start("style", a) => {
                    let id = a.get("w:styleId").cloned().unwrap_or_default();
                    let is_usual = a.contains_key("w:default") && is_on(a, "w:default");
                    if is_usual && a.get("w:type").is_some_and(|kind| kind == "paragraph") {
                        styles.usual = Some(id.clone());
                    }
                    open = Some((id, Style::default()));
                }
                Item::End("style") => {
                    if let Some((id, mut style)) = open.take() {
                        style.named(&std::mem::take(&mut named));
                        styles.by_id.insert(id, style);
                    }
                }
                Item::Start(name, a) => {
                    let Some((id, style)) = open.as_mut() else {
                        return Ok(());
                    };
                    match name {
                        "name" => named = a.get("w:val").cloned().unwrap_or_default(),
                        "basedOn" => {
                            styles
                                .bases
                                .insert(id.clone(), a.get("w:val").cloned().unwrap_or_default());
                        }
                        "outlineLvl" => style.outline = Some(outline_level(a)),
                        _ => {
                            read_look(&mut style.look, name, a);
                            style.list.read(name, a);
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        let whole: Vec<(String, Style)> = styles
            .by_id
            .keys()
            .map(|id| (id.clone(), styles.with_bases(id)))
            .collect();
        styles.by_id = whole.into_iter().collect();
        Ok(styles)
    }

    fn with_bases(&self, id: &str) -> Style {
        let mut whole = self.by_id.get(id).cloned().unwrap_or_default();
        let mut at = id;
        for _ in 0..MOST_BASES {
            let Some((id, base)) = self.bases.get(at).and_then(|id| self.by_id.get_key_value(id)) else {
                break;
            };
            whole.based_on(base);
            at = id;
        }
        whole
    }

    pub fn get(&self, id: Option<&String>) -> Option<&Style> {
        self.by_id.get(id?)
    }

    pub fn of_paragraph(&self, id: Option<&String>) -> Option<&Style> {
        self.get(id.or(self.usual.as_ref()))
    }
}

/// How the items of one level of a list are numbered.
#[derive(Clone, Debug)]
pub(super) struct Level {
    pub format: String,
    pub text: String,
    pub start: u32,
    /// The paragraph style whose paragraphs are items of this level.
    style: Option<String>,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            format: "decimal".to_string(),
            text: String::new(),
            start: 1,
            style: None,
        }
    }
}

impl Level {
    fn read(&mut self, name: &str, a: &Attrs) {
        let Some(value) = a.get("w:val") else { return };
        match name {
            "numFmt" => self.format.clone_from(value),
            "lvlText" => self.text.clone_from(value),
            "start" => self.start = value.parse().unwrap_or(1),
            "pStyle" => self.style = Some(value.clone()),
            _ => {}
        }
    }

    /// Whether Markdown writes its numbers as the document does: a plain number, a dot or a bracket after it.
    fn is_plain(&self, at: usize) -> bool {
        self.format == "decimal"
            && self
                .text
                .trim_matches(|c: char| matches!(c, '.' | ')' | '(' | ':' | '-') || c.is_whitespace())
                == format!("%{}", at + 1)
    }
}

fn level_of(a: &Attrs) -> usize {
    level(a, "w:ilvl").unwrap_or_default()
}

/// The numbers that lists share (`abstractNum`).
#[derive(Default)]
pub(super) struct Shared {
    pub levels: HashMap<usize, Level>,
    /// The numbering style whose list this is.
    style: Option<String>,
}

/// A list (`num`): those it shares its numbers with, and what is its own.
#[derive(Default)]
pub(super) struct Own {
    pub shared: String,
    pub levels: HashMap<usize, Level>,
    pub starts: HashMap<usize, u32>,
}

/// The lists of a document, and how far their numbers are.
#[derive(Default)]
pub(super) struct Lists {
    pub shared: HashMap<String, Shared>,
    pub own: HashMap<String, Own>,
    counts: HashMap<String, [Option<u32>; LEVELS]>,
    /// The lists that begin at a number of their own, once they have begun.
    begun: HashSet<(String, usize)>,
    /// The levels whose numbers are written plainer than the document has them.
    pub simpler: HashSet<(String, usize)>,
}

impl Lists {
    pub fn of(data: &[u8], doc: &Document) -> Result<Self> {
        let mut lists = Self::default();
        let mut shared: Option<(String, Shared)> = None;
        let mut own: Option<(String, Own)> = None;
        let mut open: Option<(usize, Level)> = None;
        let mut over = 0;
        walk(data, Dialect::Office, doc, |item| {
            match item {
                Item::Start("abstractNum", a) => shared = Some((id(a, "w:abstractNumId"), Shared::default())),
                Item::End("abstractNum") => lists.shared.extend(shared.take()),
                Item::Start("num", a) => own = Some((id(a, "w:numId"), Own::default())),
                Item::End("num") => lists.own.extend(own.take()),
                Item::Start("lvl", a) => open = Some((level_of(a), Level::default())),
                Item::End("lvl") => {
                    let levels = match (own.as_mut(), shared.as_mut()) {
                        (Some((_, own)), _) => &mut own.levels,
                        (None, Some((_, shared))) => &mut shared.levels,
                        (None, None) => return Ok(()),
                    };
                    levels.extend(open.take());
                }
                Item::Start("lvlOverride", a) => over = level_of(a),
                Item::Start("abstractNumId", a) => {
                    if let Some((_, own)) = own.as_mut() {
                        own.shared = id(a, "w:val");
                    }
                }
                Item::Start("startOverride", a) => {
                    let start = a.get("w:val").and_then(|start| start.parse().ok());
                    if let (Some((_, own)), Some(start)) = (own.as_mut(), start) {
                        own.starts.insert(over, start);
                    }
                }
                Item::Start("numStyleLink", a) => {
                    if let Some((_, shared)) = shared.as_mut() {
                        shared.style = a.get("w:val").cloned();
                    }
                }
                Item::Start(name, a) => {
                    if let Some((_, level)) = open.as_mut() {
                        level.read(name, a);
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        Ok(lists)
    }

    /// Whether there is such a list, with this level.
    pub fn know(&self, list: &ListOf) -> bool {
        let own = list.number.as_ref().and_then(|number| self.own.get(number));
        own.zip(list.level).is_some_and(|(own, at)| {
            let shared = self.shared.get(&own.shared);
            own.levels.contains_key(&at) || shared.is_some_and(|shared| shared.levels.contains_key(&at))
        })
    }

    /// The next number of the list, for a paragraph of the style `style` and one that `is_heading` or not.
    pub fn next(&mut self, list: &ListOf, style: Option<&String>, is_heading: bool, styles: &Styles) -> (usize, Mark) {
        let none = (0, Mark::None);
        let Some(number) = list.number.as_ref().filter(|number| *number != "0") else {
            return none;
        };
        let Some(own) = self.own.get(number) else { return none };
        // a list may be that of a numbering style, whose own list has the levels
        let linked = self.shared.get(&own.shared).and_then(|shared| {
            let style = shared.style.as_ref().filter(|_| shared.levels.is_empty())?;
            self.own.get(styles.get(Some(style))?.list.number.as_ref()?)
        });
        let shared_id = linked.map_or(&own.shared, |linked| &linked.shared);
        let shared = self.shared.get(shared_id);
        let at = list.level.unwrap_or_else(|| {
            let levels = shared.into_iter().flat_map(|shared| &shared.levels);
            let of_style = |level: &Level| level.style.is_some() && level.style.as_ref() == style;
            levels
                .filter(|(_, level)| of_style(level))
                .map(|(at, _)| *at)
                .min()
                .unwrap_or_default()
        });
        let level = own
            .levels
            .get(&at)
            .or_else(|| shared.and_then(|shared| shared.levels.get(&at)));
        let counts = self.counts.entry(shared_id.clone()).or_default();
        counts[at + 1..].fill(None);
        let Some(level) = level else { return (at, Mark::None) };
        match level.format.as_str() {
            "none" => return (at, Mark::None),
            "bullet" => return (at, Mark::Point),
            _ => {}
        }
        let begins = own
            .starts
            .get(&at)
            .filter(|_| self.begun.insert((number.clone(), at)))
            .copied();
        let next = begins.unwrap_or_else(|| counts[at].map_or(level.start, |count| count.saturating_add(1)));
        counts[at] = Some(next);
        if !is_heading && !level.is_plain(at) {
            self.simpler.insert((shared_id.clone(), at));
        }
        (at, Mark::Number(next))
    }
}
