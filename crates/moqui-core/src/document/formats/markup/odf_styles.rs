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

//! What an OpenDocument file says of its paragraphs, words and lists by the names of their styles, those it has for all its
//! text (`styles.xml`) and those a program wrote for a single paragraph.

use std::collections::{HashMap, HashSet};

use super::super::office::{Attrs, Item};
use super::blocks::{Kind, Look, Mark, MOST_BASES};

/// The levels a list has.
pub(super) const LEVELS: usize = 10;

#[derive(Clone, Debug, Default)]
pub(super) struct Style {
    pub look: Look,
    kind: Option<Kind>,
    /// Whether it is for code within a line.
    pub is_code: bool,
    /// The style of the lists its paragraphs are in.
    pub list: Option<String>,
}

impl Style {
    fn named(name: &str) -> Self {
        let kind = match name {
            "Title" => Some(Kind::Title),
            "Quotations" => Some(Kind::Quote),
            "Preformatted_20_Text" => Some(Kind::Code),
            _ => None,
        };
        Self {
            kind,
            is_code: name == "Source_20_Text",
            ..Self::default()
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or_default()
    }

    fn read(&mut self, a: &Attrs) {
        let value = |name: &str| a.get(name).map(String::as_str);
        if let Some(weight) = value("fo:font-weight") {
            self.look.bold = Some(weight == "bold" || weight.parse::<u32>().is_ok_and(|weight| weight >= 600));
        }
        if let Some(slant) = value("fo:font-style") {
            self.look.italic = Some(matches!(slant, "italic" | "oblique"));
        }
        if let Some(line) = value("style:text-line-through-style").or_else(|| value("style:text-line-through-type")) {
            self.look.strike = Some(line != "none");
        }
        if let Some(shown) = value("text:display") {
            self.look.hidden = Some(shown == "none");
        }
    }
}

/// How the items of one level of a list are numbered.
#[derive(Clone, Copy, Debug)]
enum Level {
    None,
    Point,
    /// From this number on, and whether Markdown writes the numbers as the document does.
    Numbers {
        start: u32,
        is_plain: bool,
    },
}

impl Level {
    fn of(name: &str, a: &Attrs) -> Self {
        if name != "list-level-style-number" {
            return Self::Point;
        }
        let value = |name: &str| a.get(name).map(String::as_str).unwrap_or_default();
        let format = value("style:num-format");
        if format.is_empty() {
            return Self::None;
        }
        let is_plain_sign = |text: &str| text.chars().all(|c| matches!(c, '.' | ')' | '(' | ':' | '-' | ' '));
        Self::Numbers {
            start: value("text:start-value").parse().unwrap_or(1),
            is_plain: format == "1"
                && matches!(value("text:display-levels"), "" | "1")
                && is_plain_sign(value("style:num-prefix"))
                && is_plain_sign(value("style:num-suffix")),
        }
    }
}

type Levels = [Option<Level>; LEVELS];

fn level_of(a: &Attrs) -> Option<usize> {
    let level: usize = a.get("text:level")?.parse().ok()?;
    (1..=LEVELS).contains(&level).then(|| level - 1)
}

#[derive(Default)]
pub(super) struct Styles {
    paragraphs: HashMap<String, Style>,
    words: HashMap<String, Style>,
    lists: HashMap<String, Levels>,
    /// The styles of slides that are hidden, and that of a slide which is read.
    hidden_slides: HashSet<String>,
    slide: Option<String>,
    /// What each paragraph or word style is based on, by its family and name.
    bases: HashMap<(bool, String), String>,
    /// Whether the headings of each level have numbers.
    pub numbered: [bool; LEVELS],
    /// The style and the list that are read: the first with its family, true for paragraphs.
    style: Option<(bool, String, Style)>,
    list: Option<(String, Levels)>,
}

impl Styles {
    /// One item of a part that has styles.
    pub fn item(&mut self, item: &Item<'_>) {
        match item {
            Item::Start("style", a) => self.begin(a),
            Item::Start("text-properties", a) => {
                if let Some((_, _, style)) = self.style.as_mut() {
                    style.read(a);
                }
            }
            Item::Start("drawing-page-properties", a)
                if a.get("presentation:visibility").is_some_and(|is| is == "hidden") =>
            {
                self.hidden_slides.extend(self.slide.take());
            }
            Item::End("style") => {
                if let Some((is_paragraph, name, style)) = self.style.take() {
                    let family = if is_paragraph {
                        &mut self.paragraphs
                    } else {
                        &mut self.words
                    };
                    family.insert(name, style);
                }
            }
            Item::Start("list-style", a) => {
                self.list = Some((a.get("style:name").cloned().unwrap_or_default(), Levels::default()));
            }
            Item::End("list-style") => self.lists.extend(self.list.take()),
            Item::Start(name, a) if name.starts_with("list-level-style-") => {
                if let (Some((_, levels)), Some(at)) = (self.list.as_mut(), level_of(a)) {
                    levels[at] = Some(Level::of(name, a));
                }
            }
            Item::Start("outline-level-style", a) => {
                if let Some(at) = level_of(a) {
                    self.numbered[at] = a.get("style:num-format").is_some_and(|format| !format.is_empty());
                }
            }
            _ => {}
        }
    }

    fn begin(&mut self, a: &Attrs) {
        let is_paragraph = match a.get("style:family").map(String::as_str) {
            Some("paragraph") => true,
            Some("text") => false,
            Some("drawing-page") => {
                self.slide = a.get("style:name").cloned();
                return;
            }
            _ => return,
        };
        let name = a.get("style:name").cloned().unwrap_or_default();
        if let Some(base) = a.get("style:parent-style-name") {
            self.bases.insert((is_paragraph, name.clone()), base.clone());
        }
        let mut style = Style::named(&name);
        style.list = a
            .get("style:list-style-name")
            .filter(|name| name.len() <= LONGEST_NAME)
            .cloned();
        self.style = Some((is_paragraph, name, style));
    }

    /// Put into each style what those it is based on say, once all are read.
    pub fn settle(&mut self) {
        for is_paragraph in [true, false] {
            let family = if is_paragraph { &self.paragraphs } else { &self.words };
            let whole = family
                .keys()
                .map(|name| (name.clone(), self.with_bases(is_paragraph, name)))
                .collect();
            *(if is_paragraph {
                &mut self.paragraphs
            } else {
                &mut self.words
            }) = whole;
        }
    }

    fn with_bases(&self, is_paragraph: bool, name: &str) -> Style {
        let family = if is_paragraph { &self.paragraphs } else { &self.words };
        let mut whole = family.get(name).cloned().unwrap_or_default();
        let mut at = (is_paragraph, name.to_string());
        for _ in 0..MOST_BASES {
            let Some(base) = self.bases.get(&at) else { break };
            // a base that is not in the file is one all programs know
            let known = family.get(base).cloned().unwrap_or_else(|| Style::named(base));
            whole.look = whole.look.or(known.look);
            whole.kind = whole.kind.or(known.kind);
            whole.is_code |= known.is_code;
            whole.list = whole.list.or(known.list);
            at.1.clone_from(base);
        }
        whole
    }

    /// Whether slides of this style are hidden.
    pub fn hides(&self, name: &str) -> bool {
        self.hidden_slides.contains(name)
    }

    pub fn paragraph(&self, name: &str) -> Style {
        self.paragraphs.get(name).cloned().unwrap_or_else(|| Style::named(name))
    }

    pub fn words(&self, name: &str) -> Style {
        self.words.get(name).cloned().unwrap_or_else(|| Style::named(name))
    }

    /// The mark of the next item at the level `at` of a list of the style `list`, whose numbers so far are `counts`, and
    /// whether Markdown writes it plainer than the document.
    pub fn mark(&self, list: &str, at: usize, start: Option<u32>, counts: &mut Counts) -> (Mark, bool) {
        let at = at.min(LEVELS - 1);
        counts[at + 1..].fill(None);
        match self.lists.get(list).and_then(|levels| levels[at]) {
            Some(Level::None) => (Mark::None, false),
            Some(Level::Numbers { start: first, is_plain }) => {
                let next = start.unwrap_or_else(|| counts[at].map_or(first, |count| count.saturating_add(1)));
                counts[at] = Some(next);
                (Mark::Number(next), !is_plain)
            }
            Some(Level::Point) | None => (Mark::Point, false),
        }
    }
}

/// The longest name of a style that others repeat: no file has a longer one.
pub(super) const LONGEST_NAME: usize = 200;

/// How far the numbers of a list are, at each level.
pub(super) type Counts = [Option<u32>; LEVELS];
