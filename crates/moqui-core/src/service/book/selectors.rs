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

//! The selectors of a book's styles: those that stay, and which elements one may be of.
//!
//! **What stays** ([`selectors`]) is what books use: elements, classes, ids, the few attributes and pseudo-classes of [`PSEUDO`], within, under
//! or after another. Any other selector goes, and its rule with the last of them.
//!
//! **Which elements** ([`Index`]) is asked before a browser does, so the answer is no only for one that a selector cannot be of: what the
//! person does (`:hover`), the counts of `:nth-child()` and what stands before `+` are taken as they would match.

use std::collections::HashMap;

use super::tree::{Element, Tree};

/// The pseudo-classes and pseudo-elements that a selector may have; of the first those in brackets have what is in theirs.
pub(super) const PSEUDO: &str = "active any-link empty first-child first-of-type focus hover lang() last-child last-of-type link not() \
    nth-child() nth-last-child() nth-last-of-type() nth-of-type() only-child only-of-type root visited after before first-letter first-line \
    marker";
/// Those that are a part of an element, and end a selector.
const PARTS: &[&str] = &["after", "before", "first-letter", "first-line", "marker"];

/// An element whose first line or first letter is within another's has this, and so no look of its own there ([`super::looks`]).
pub(super) const WITHIN: &str = "data-moqui-within";

/// The compounds of a selector, and the attributes of one.
pub(super) const MOST_COMPOUNDS: usize = 8;
pub(super) const MOST_ATTRIBUTES: usize = 2;
/// An attribute, a pseudo-class and each compound of a long selector count as so many rules.
const DEAR: u64 = 5;

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') || byte >= 0x80
}

/// The end of the string that begins at `from`.
pub(super) fn past_string(text: &[u8], from: usize) -> usize {
    let mut at = from + 1;
    while at < text.len() && text[at] != text[from] {
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(text.len())
}

/// The end of the name that begins at `from`, an escape in it with the character after it.
fn past_name(text: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < text.len() && (is_word(text[at]) || text[at] == b'\\') {
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    at.min(text.len())
}

/// The end of what is in the brackets that begin at `from`, past the last of them.
fn past_brackets(text: &[u8], from: usize) -> Option<usize> {
    let (mut at, mut depth) = (from, 0_usize);
    while at < text.len() {
        match text[at] {
            b'"' | b'\'' => {
                at = past_string(text, at);
                continue;
            }
            b'\\' => at += 1,
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// Whether `text` is an attribute as books ask for one: that it is there, or what it is. Of the kinds of `epub:type` one of its words.
fn is_attribute(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut end = past_name(bytes, 0);
    let mut name = &text[..end];
    if bytes.get(end) == Some(&b'|') && bytes.get(end + 1) != Some(&b'=') {
        let from = end + 1;
        end = past_name(bytes, from);
        name = &text[from..end];
    }
    let rest = text[end..].trim();
    if name.is_empty() || rest.is_empty() {
        return !name.is_empty();
    }
    let value = rest
        .strip_prefix('=')
        .or_else(|| rest.strip_prefix("~=").filter(|_| name.eq_ignore_ascii_case("type")));
    let Some(value) = value.map(|value| value.trim().as_bytes()) else {
        return false;
    };
    let end = match value.first() {
        Some(b'"' | b'\'') => past_string(value, 0),
        _ => past_name(value, 0),
    };
    !value.is_empty() && end == value.len()
}

/// What a compound counts as, in rules; none for one that does not stay.
fn weight(text: &str, is_in_not: bool) -> Option<u64> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut weight = 1;
    let mut attributes = 0;
    let mut is_done = false;
    // the element, after its namespace if it says one
    for _ in 0..2 {
        at = if bytes.get(at) == Some(&b'*') {
            at + 1
        } else {
            past_name(bytes, at)
        };
        if bytes.get(at) != Some(&b'|') {
            break;
        }
        at += 1;
    }
    while at < bytes.len() {
        // nothing is of a part of an element
        if is_done {
            return None;
        }
        let from = at + 1;
        match bytes[at] {
            b'.' | b'#' => {
                at = past_name(bytes, from);
                if at == from {
                    return None;
                }
            }
            b'[' => {
                at = past_brackets(bytes, at)?;
                attributes += 1;
                if attributes > MOST_ATTRIBUTES || !is_attribute(text.get(from..at - 1)?) {
                    return None;
                }
                weight += DEAR;
            }
            b':' => {
                let from = if bytes.get(from) == Some(&b':') { from + 1 } else { from };
                at = past_name(bytes, from);
                let name = text.get(from..at)?.to_ascii_lowercase();
                let name = name
                    .strip_prefix("-webkit-")
                    .or_else(|| name.strip_prefix("-moz-"))
                    .unwrap_or(&name);
                is_done = PARTS.contains(&name);
                if is_done && is_in_not {
                    return None;
                }
                if bytes.get(at) == Some(&b'(') {
                    let from = at + 1;
                    at = past_brackets(bytes, at)?;
                    let inner = text.get(from..at - 1)?.trim();
                    let is_known = PSEUDO.split(' ').any(|known| known.strip_suffix("()") == Some(name));
                    let is_so = match name {
                        "not" => !is_in_not && !inner.is_empty() && self::weight(inner, true).is_some(),
                        "lang" => inner.bytes().all(|byte| is_word(byte) || b"\"', *".contains(&byte)),
                        _ => {
                            let inner = inner.replace("/**/", "").to_ascii_lowercase();
                            inner
                                .bytes()
                                .all(|byte| byte.is_ascii_digit() || b"+-n evod".contains(&byte))
                        }
                    };
                    if !is_known || !is_so {
                        return None;
                    }
                } else if !PSEUDO.split(' ').any(|known| known == name) {
                    return None;
                }
                weight += DEAR;
            }
            _ => return None,
        }
    }
    (at > 0).then_some(weight)
}

/// The selectors of `head`, a list as [`super::css`] writes one, that stay, and how many rules they are to a browser.
pub(super) fn selectors(head: &str) -> Option<(String, u64)> {
    let mut kept = Vec::new();
    let mut count = 0;
    for selector in split(head, b',') {
        let selector = trimmed(selector);
        let steps = steps(selector);
        if steps.is_empty() || steps.len() > MOST_COMPOUNDS || selector.len() > 1000 {
            continue;
        }
        let weights: Option<Vec<u64>> = steps.iter().map(|(_, compound)| weight(compound, false)).collect();
        let Some(weights) = weights else { continue };
        // a part is only of the last
        let has_part = |compound: &str| {
            PARTS
                .iter()
                .any(|part| compound.to_ascii_lowercase().ends_with(&format!(":{part}")))
        };
        if steps.iter().rev().skip(1).any(|(_, compound)| has_part(compound)) {
            continue;
        }
        let sum: u64 = weights.iter().sum();
        count += if steps.len() > 3 { 2 * DEAR * sum } else { sum };
        kept.push(within(selector));
    }
    (!kept.is_empty()).then(|| (kept.join(","), count))
}

/// The selector of a first line or a first letter, for those elements alone that are not within another's ([`WITHIN`]).
fn within(selector: &str) -> String {
    let lower = selector.to_ascii_lowercase();
    let part = ["::first-line", "::first-letter", ":first-line", ":first-letter"]
        .iter()
        .find_map(|part| lower.strip_suffix(part));
    match part {
        Some(before) if !before.ends_with(&format!(":not([{WITHIN}])")) => {
            format!(
                "{}:not([{WITHIN}]){}",
                &selector[..before.len()],
                &selector[before.len()..]
            )
        }
        _ => selector.to_string(),
    }
}

/// `selector` with no blank at either end but one that an escape is of: without it the escape would be of what is written next.
fn trimmed(selector: &str) -> &str {
    let short = selector.trim();
    let slashes = short.bytes().rev().take_while(|byte| *byte == b'\\').count();
    if slashes % 2 == 1 {
        let from = selector.trim_start();
        from.get(..=short.len()).unwrap_or(short)
    } else {
        short
    }
}

/// The parts of `text` between those of `mark` that are in no string and no brackets.
pub(super) fn split(text: &str, mark: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut parts, mut from, mut at, mut depth) = (Vec::new(), 0, 0, 0_usize);
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                at = past_string(bytes, at);
                continue;
            }
            b'\\' => at += 1,
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            byte if byte == mark && depth == 0 => {
                parts.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(text.get(from..).unwrap_or_default());
    parts
}

/// The compounds of one selector, each with how it stands to the one before: within it (a blank), under it (`>`) or after it (`+`, `~`).
fn steps(selector: &str) -> Vec<(u8, &str)> {
    let bytes = selector.as_bytes();
    let (mut steps, mut from, mut at, mut how) = (Vec::new(), 0, 0, b' ');
    let mut close = |from: usize, at: usize, how: &mut u8| {
        if at > from {
            steps.push((*how, &selector[from..at]));
            *how = b' ';
        }
    };
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => {
                at = past_brackets(bytes, at).unwrap_or(bytes.len());
                continue;
            }
            b'\\' => at = (at + 1).min(bytes.len() - 1),
            byte if matches!(byte, b' ' | b'>' | b'+' | b'~') => {
                close(from, at, &mut how);
                from = at + 1;
                if byte != b' ' {
                    how = byte;
                }
            }
            _ => {}
        }
        at += 1;
    }
    close(from, bytes.len(), &mut how);
    steps
}

/// Whether each selector of the list `head` says the name of its element, and `is_one` is so of all of them.
pub(super) fn are_of(head: &str, is_one: fn(&str) -> bool) -> bool {
    split(head, b',').into_iter().all(|selector| {
        let steps = steps(trimmed(selector));
        let last = steps.last().map_or("", |(_, last)| last);
        let end = last.find([':', '[', '.', '#']).unwrap_or(last.len());
        let name = last[..end].rsplit('|').next().unwrap_or_default();
        // of a part of an element it says nothing
        is_one(&name.to_ascii_lowercase()) && !last.contains(':')
    })
}

/// Whether a compound may be of the element: by its name, its id, its classes and its attributes.
fn may_be(compound: &str, element: &Element) -> bool {
    // a name with an escape may be any
    if compound.contains('\\') {
        return true;
    }
    let end = compound.find([':', '[']).unwrap_or(compound.len());
    let (mut at, plain) = (0, &compound[..end]);
    while at < plain.len() {
        let from = at;
        at = plain[from + 1..]
            .find(['.', '#'])
            .map_or(plain.len(), |next| from + 1 + next);
        let part = &plain[from..at];
        let is_so = match part.as_bytes()[0] {
            b'.' => element
                .attr("class")
                .is_some_and(|names| names.split_ascii_whitespace().any(|name| name == &part[1..])),
            b'#' => element.attr("id") == Some(&part[1..]),
            // after its namespace, if it says one
            _ => {
                matches!(part.rsplit('|').next(), Some(name) if name == "*" || name.eq_ignore_ascii_case(&element.name))
            }
        };
        if !is_so {
            return false;
        }
    }
    true
}

/// The compounds of a selector, each with how it stands to the one before.
type Steps = Vec<(u8, String)>;

/// Selectors by the elements that they may be of.
pub(super) struct Index<T> {
    /// By a class (`.a`), an id (`#a`) or the name (`p`) in the last compound of each; `*` for any element.
    by: HashMap<String, Vec<(Steps, T)>>,
}

impl<T> Default for Index<T> {
    fn default() -> Self {
        Self { by: HashMap::new() }
    }
}

impl<T: Clone> Index<T> {
    /// Add each selector of the list `head`.
    pub(super) fn add(&mut self, head: &str, of: &T) {
        for selector in split(head, b',') {
            let steps = steps(trimmed(selector));
            let Some((_, last)) = steps.last() else { continue };
            let end = last.find([':', '[']).unwrap_or(last.len());
            let plain = &last[..end];
            let from = plain.find(['.', '#']).unwrap_or(plain.len());
            let key = if last.contains('\\') {
                "*".to_string()
            } else if from < plain.len() {
                let to = plain[from + 1..]
                    .find(['.', '#'])
                    .map_or(plain.len(), |next| from + 1 + next);
                plain[from..to].to_string()
            } else {
                match plain.rsplit('|').next() {
                    Some("") | None => "*".to_string(),
                    Some(name) => name.to_ascii_lowercase(),
                }
            };
            let steps = steps
                .into_iter()
                .map(|(how, compound)| (how, compound.to_string()))
                .collect();
            self.by.entry(key).or_default().push((steps, of.clone()));
        }
    }

    /// What the selectors that may be of the element `id` are of. Each look at one takes one from `room`; none when that is over.
    pub(super) fn of(&self, tree: &Tree, id: usize, room: &mut u64) -> Option<Vec<T>> {
        let mut found = Vec::new();
        let Some(element) = tree.element(id).filter(|_| !self.by.is_empty()) else {
            return Some(found);
        };
        let mut keys = vec!["*".to_string(), element.name.to_ascii_lowercase()];
        keys.extend(element.attr("id").map(|id| format!("#{id}")));
        if let Some(names) = element.attr("class") {
            let mut names: Vec<String> = names.split_ascii_whitespace().map(|name| format!(".{name}")).collect();
            names.sort_unstable();
            names.dedup();
            keys.extend(names);
        }
        for (steps, of) in keys.iter().filter_map(|key| self.by.get(key)).flatten() {
            *room = room.checked_sub(1)?;
            if is_of(steps, tree, id, room)? {
                found.push(of.clone());
            }
        }
        Some(found)
    }
}

/// Whether the selector may be of the element `id`; none when the `room` for looks is over.
fn is_of(steps: &[(u8, String)], tree: &Tree, id: usize, room: &mut u64) -> Option<bool> {
    let Some(((how, last), before)) = steps.split_last() else {
        return Some(true);
    };
    if !tree.element(id).is_some_and(|element| may_be(last, element)) {
        return Some(false);
    }
    // what it is within, from the inside; one that stands before another says nothing of that one. The nearest that may be one is it, as
    // that leaves the most for the others.
    let mut left = Vec::new();
    let mut to_next = *how;
    for (how, compound) in before.iter().rev() {
        if matches!(to_next, b' ' | b'>') {
            left.push(compound);
        }
        to_next = *how;
    }
    let mut left = left.into_iter().peekable();
    let mut above = tree.nodes[id].parent;
    while let Some((compound, id)) = left.peek().zip(above) {
        *room = room.checked_sub(1)?;
        if tree.element(id).is_some_and(|element| may_be(compound, element)) {
            left.next();
        }
        above = tree.nodes[id].parent;
    }
    Some(left.peek().is_none())
}
