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

//! The words of a page found, each with the place it is at as an EPUB CFI.
//!
//! What is looked in is the page as it is shown, cleaned by [`super::clean`], so a place counts the same steps as the reader's.
//! Capitals, accents, the shape of quotes, soft hyphens and the kind and number of blanks make no difference. A line of its own
//! (a paragraph, a cell, a heading) is looked in alone, and a word that changes its look half way is still one.

use memchr::memmem::Finder;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::lists::INLINE;
use super::tree::{Space, Tree, What};

/// How much of what is around a find is given, in characters on each side.
const AROUND: usize = 60;
/// The most characters of one page that are looked in.
pub(super) const MOST_TEXT: usize = 8_000_000;
/// The most characters of the words of a find that are given: there may be any number between them that make no difference.
const MOST_WORDS: usize = 500;
/// The longest id that a CFI says beside a step, in characters. It only confirms the step, and is said with every find.
const MOST_ID: usize = 200;

/// A find in a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Hit {
    /// The CFI within the page: a range, `parent,start,end`.
    pub(super) at: String,
    pub(super) before: String,
    pub(super) words: String,
    pub(super) after: String,
}

impl Hit {
    /// The bytes it takes in an answer, about.
    pub(super) fn size(&self) -> usize {
        100 + self.at.len() + self.before.len() + self.words.len() + self.after.len()
    }
}

/// What may still be found.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Room {
    /// The finds to pass over, given before.
    pub(super) skip: usize,
    pub(super) finds: usize,
    /// By [`Hit::size`].
    pub(super) bytes: usize,
    /// Whether there was a find for which there was none.
    pub(super) is_full: bool,
}

impl Room {
    /// Take the room of `hit`; none when there is not enough.
    fn take(&mut self, hit: Hit) -> Option<Hit> {
        let left = self.finds.checked_sub(1).zip(self.bytes.checked_sub(hit.size()));
        self.is_full = left.is_none();
        (self.finds, self.bytes) = left?;
        Some(hit)
    }
}

/// A place in the text between two elements.
#[derive(Clone, Copy)]
struct Place {
    parent: usize,
    /// The step of the text in its parent, an odd number.
    step: usize,
    /// In UTF-16 units, as a browser counts.
    offset: usize,
}

/// One character as it is looked for.
struct Letter {
    /// Where it begins in the words that are looked in, and in those that are shown.
    folded: usize,
    shown: usize,
    place: Place,
    /// The units it takes in its text.
    units: usize,
}

/// The words of one line of its own.
#[derive(Default)]
struct Line {
    folded: String,
    shown: String,
    letters: Vec<Letter>,
}

/// `text` as it is looked for.
pub(super) fn folded(text: &str) -> String {
    let mut line = Line::default();
    let nowhere = Place {
        parent: 0,
        step: 1,
        offset: 0,
    };
    for c in text.trim().chars() {
        line.push(c, nowhere);
    }
    line.folded
}

/// The base letters of `c`, small; nothing for what makes no difference.
fn fold(c: char, out: &mut String) {
    let c = match c {
        '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{300}'..='\u{36f}' => return,
        '\u{2018}' | '\u{2019}' | '\u{201b}' | '\u{2bc}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201f}' => '"',
        '\u{2010}' | '\u{2011}' => '-',
        c => c,
    };
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
    } else if c < '\u{2000}' || ('\u{fb00}'..='\u{fb06}').contains(&c) {
        // the letters of alphabets with accents, and the joined ones of print
        let letters = std::iter::once(c)
            .nfkd()
            .filter(|c| !('\u{300}'..='\u{36f}').contains(c));
        out.extend(letters.flat_map(char::to_lowercase));
    } else {
        out.extend(c.to_lowercase());
    }
}

impl Line {
    fn push(&mut self, c: char, place: Place) {
        let (folded, shown) = (self.folded.len(), self.shown.len());
        if c.is_whitespace() {
            if self.folded.is_empty() || self.folded.ends_with(' ') {
                return;
            }
            self.folded.push(' ');
            self.shown.push(' ');
        } else {
            fold(c, &mut self.folded);
            self.shown.push(c);
        }
        self.letters.push(Letter {
            folded,
            shown,
            place,
            units: c.len_utf16(),
        });
    }

    /// The letter that has the byte `at` of the folded words.
    fn letter(&self, at: usize) -> Option<usize> {
        self.letters
            .partition_point(|letter| letter.folded <= at)
            .checked_sub(1)
    }

    fn find(&self, finder: &Finder<'_>, tree: &Tree, room: &mut Room, out: &mut Vec<Hit>) {
        for at in finder.find_iter(self.folded.as_bytes()) {
            if room.is_full {
                return;
            }
            let (Some(first), Some(last)) = (self.letter(at), self.letter(at + finder.needle().len() - 1)) else {
                continue;
            };
            if room.skip > 0 {
                room.skip -= 1;
                continue;
            }
            let shown = |letter: usize| self.letters.get(letter).map_or(self.shown.len(), |letter| letter.shown);
            let words = |from: usize, to: usize| self.shown.get(shown(from)..shown(to)).unwrap_or_default().to_string();
            let (start, end) = (&self.letters[first], &self.letters[last]);
            let end = Place {
                offset: end.place.offset + end.units,
                ..end.place
            };
            out.extend(room.take(Hit {
                at: range(tree, start.place, end),
                before: words(first.saturating_sub(AROUND), first),
                words: words(first, (last + 1).min(first + MOST_WORDS)),
                after: words(last + 1, (last + 1).saturating_add(AROUND)),
            }));
        }
    }
}

/// The finds of `query`, which is [`folded`], in the page, as many as there is `room` for.
pub(super) fn find(tree: &Tree, query: &str, room: &mut Room) -> Vec<Hit> {
    let mut out = Vec::new();
    let Some(root) = tree.root().filter(|_| !query.is_empty()) else {
        return out;
    };
    let finder = Finder::new(query);
    let mut line = Line::default();
    let mut left = MOST_TEXT;
    enum Next {
        Element(usize),
        Text(usize, Place),
        /// A line ends here.
        Break,
    }
    let mut next = vec![Next::Element(root)];
    while let Some(one) = next.pop() {
        match one {
            Next::Break => {
                line.find(&finder, tree, room, &mut out);
                line = Line::default();
            }
            Next::Text(id, mut place) => {
                let What::Text(text) = &tree.nodes[id].what else {
                    continue;
                };
                for c in text.chars().take(left) {
                    line.push(c, place);
                    place.offset += c.len_utf16();
                }
                left = left.saturating_sub(text.chars().count());
            }
            Next::Element(id) => {
                let Some(element) = tree.element(id) else { continue };
                let name = element.name.as_str();
                // not shown as words of the page, or beside them
                let is_aside = match element.space {
                    Space::Math => name == "annotation",
                    _ => ["head", "style", "rt", "rp", "title", "desc"].contains(&name),
                };
                if is_aside {
                    continue;
                }
                if name == "br" {
                    line.push(
                        ' ',
                        Place {
                            parent: id,
                            step: 1,
                            offset: 0,
                        },
                    );
                    continue;
                }
                let is_block = element.space != Space::Math && !INLINE.contains(&name);
                if is_block {
                    next.push(Next::Break);
                }
                let mut inner = Vec::new();
                let (mut step, mut offset) = (1, 0);
                for child in &tree.nodes[id].children {
                    match &tree.nodes[*child].what {
                        What::Element(_) => {
                            (step, offset) = (step + 2, 0);
                            inner.push(Next::Element(*child));
                        }
                        What::Text(text) => {
                            inner.push(Next::Text(
                                *child,
                                Place {
                                    parent: id,
                                    step,
                                    offset,
                                },
                            ));
                            offset += text.encode_utf16().count();
                        }
                        What::Nothing => {}
                    }
                }
                if is_block {
                    inner.insert(0, Next::Break);
                }
                next.extend(inner.into_iter().rev());
            }
        }
        if room.is_full || left == 0 {
            break;
        }
    }
    line.find(&finder, tree, room, &mut out);
    out
}

/// The steps from the root to the element `id`, the root's own left out, each with the element's id.
fn steps(tree: &Tree, mut id: usize) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(parent) = tree.nodes[id].parent.filter(|parent| *parent != 0) {
        let before = tree.elements(parent).take_while(|(child, _)| *child != id).count();
        let mut step = format!("/{}", 2 * (before + 1));
        if let Some(id) = tree.element(id).and_then(|element| element.attr("id")) {
            step.push_str(&said(id));
        }
        out.push(step);
        id = parent;
    }
    out.reverse();
    out
}

/// An id as a CFI says it beside a step; nothing for a long one, which a CFI may leave out.
pub(super) fn said(id: &str) -> String {
    if id.is_empty() || id.chars().nth(MOST_ID).is_some() {
        return String::new();
    }
    let mut out = String::from("[");
    for c in id.chars() {
        if "^[](),;=".contains(c) {
            out.push('^');
        }
        out.push(c);
    }
    out.push(']');
    out
}

fn range(tree: &Tree, start: Place, end: Place) -> String {
    let (from, to) = (steps(tree, start.parent), steps(tree, end.parent));
    let common = from.iter().zip(&to).take_while(|(from, to)| from == to).count();
    let rest = |steps: &[String], place: Place| format!("{}/{}:{}", steps[common..].concat(), place.step, place.offset);
    format!("{},{},{}", from[..common].concat(), rest(&from, start), rest(&to, end))
}
