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

//! The untrusted parts of a tool's result ([`crate::prompt::untrusted`]) for a reader that gives some of it: a preview, a
//! page of an artifact, a text cut to a cap, a digest. [`Marked::of`] puts one character in place of each marker, so a cut
//! never falls inside one and [`Marked::lines`] can mark every line on its own; [`Marked::show`] writes the markers again
//! and closes what a cut left open. What the server itself said in the result stays outside them.

use crate::prompt;

/// In place of a closing marker: characters that no text has (Unicode's noncharacters).
const CLOSE: char = '\u{FDD0}';
/// In place of the opening marker of the first source; the next sources take the characters after it.
const OPEN: char = '\u{FDD1}';
const LAST: char = '\u{FDEF}';

const OPENING: &str = "<untrusted from=";
const CLOSING: &str = "</untrusted>";

/// A text whose markers are one character each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub text: String,
    /// Where the parts come from, each source once.
    sources: Vec<String>,
}

/// The source an opening marker at the start of `rest` names (its quotes escaped in a string of JSON), and the marker's
/// length.
fn opening(rest: &str) -> Option<(&str, usize)> {
    let quoted = rest.strip_prefix(OPENING)?.trim_start_matches('\\').strip_prefix('"')?;
    let (name, after) = quoted.split_once('"')?;
    let after = after.strip_prefix('>')?;
    Some((name.trim_end_matches('\\'), rest.len() - after.len()))
}

/// `body`, made of a [`Marked`] text, with a part that it leaves open closed: what the server says after it stands outside.
pub fn closed(mut body: String) -> String {
    let last = body.chars().rev().find(|ch| *ch == CLOSE || is_opening(*ch));
    if last.is_some_and(is_opening) {
        body.push(CLOSE);
    }
    body
}

/// The characters of `line` but for its markers: lines of one part that follow each other share theirs, and
/// [`Marked::within`] takes what the markers written again come to.
pub fn size(line: &str) -> usize {
    line.chars().filter(|ch| !(CLOSE..=LAST).contains(ch)).count()
}

fn is_opening(ch: char) -> bool {
    (OPEN..=LAST).contains(&ch)
}

impl Marked {
    pub fn of(text: &str) -> Self {
        let mut marked = Self::default();
        let mut open = false;
        let mut rest = text;
        while let Some(at) = rest.find(|ch: char| ch == '<' || (CLOSE..=LAST).contains(&ch)) {
            let (before, marker) = rest.split_at(at);
            marked.text.push_str(before);
            let found = if open { None } else { opening(marker) };
            if let Some((source, length)) = found {
                let source = marked.source(source);
                marked.text.push(source);
                open = true;
                rest = &marker[length..];
            } else if let Some(after) = marker.strip_prefix(CLOSING).filter(|_| open) {
                marked.text.push(CLOSE);
                open = false;
                rest = after;
            } else {
                let mut chars = marker.chars();
                marked.text.extend(chars.next().filter(|ch| *ch == '<'));
                rest = chars.as_str();
            }
        }
        marked.text.push_str(rest);
        marked
    }

    /// The character of `name`'s opening marker; past the last one the sources share it.
    fn source(&mut self, name: &str) -> char {
        let at = self
            .sources
            .iter()
            .position(|source| source == name)
            .unwrap_or_else(|| {
                self.sources.push(name.to_string());
                self.sources.len() - 1
            });
        u32::try_from(at)
            .ok()
            .and_then(|at| char::from_u32(u32::from(OPEN) + at))
            .filter(|ch| *ch <= LAST)
            .unwrap_or(LAST)
    }

    /// Whether the text has an untrusted part.
    pub fn any(&self) -> bool {
        !self.sources.is_empty()
    }

    /// `lines` of the text, each marked on its own: one that begins or ends inside a part has the marker there.
    pub fn lines(&self, lines: Vec<String>) -> Vec<String> {
        if !self.any() {
            return lines;
        }
        let mut open: Option<char> = None;
        lines
            .into_iter()
            .map(|line| {
                let mut out: String = open.into_iter().collect();
                for ch in line.chars() {
                    if is_opening(ch) {
                        open = Some(ch);
                    } else if ch == CLOSE {
                        open = None;
                    }
                }
                out.push_str(&line);
                out.extend(open.map(|_| CLOSE));
                out
            })
            .collect()
    }

    /// `part`, made of this text, with its markers written again: lines of one part that follow each other share theirs,
    /// and what a cut left open is closed.
    pub fn show(&self, part: &str) -> String {
        if !self.any() {
            return part.to_string();
        }
        let mut out = String::with_capacity(part.len());
        let mut open: Option<char> = None;
        let mut rest = part;
        while let Some(ch) = rest.chars().next() {
            rest = &rest[ch.len_utf8()..];
            if is_opening(ch) {
                if open.is_some() {
                    out.push_str(CLOSING);
                }
                let at = u32::from(ch) - u32::from(OPEN);
                let source = usize::try_from(at).ok().and_then(|at| self.sources.get(at));
                out.push_str(&format!("{OPENING}\"{}\">", source.map_or("outside", String::as_str)));
                open = Some(ch);
            } else if ch == CLOSE {
                match open.and_then(|open| goes_on(rest, open)) {
                    Some((between, after)) => {
                        out.push_str(between);
                        rest = after;
                    }
                    None => {
                        out.push_str(CLOSING);
                        open = None;
                    }
                }
            } else {
                out.push(ch);
            }
        }
        if open.is_some() {
            out.push_str(CLOSING);
        }
        out
    }

    /// What `give` makes of the text in the room it gets, with the markers written again and at most `cap` characters
    /// with them (0 is no limit).
    pub fn within(&self, cap: usize, give: impl Fn(usize) -> String) -> String {
        let mut room = cap;
        loop {
            let shown = self.show(&give(room));
            let length = shown.chars().count();
            if cap == 0 || length <= cap || room <= 1 {
                return shown;
            }
            // less by what is over; where each line has marks of its own, in proportion
            let less = room.saturating_sub(length - cap).max(room.saturating_mul(cap) / length);
            room = less.clamp(1, room - 1);
        }
    }

    /// `body`, made of the text without its markers, as one untrusted part.
    pub fn as_one(&self, body: &str) -> String {
        prompt::untrusted(self.sources.first().map_or("outside", String::as_str), body)
    }

    /// The text without its markers.
    pub fn plain(&self) -> String {
        self.text.chars().filter(|ch| !(CLOSE..=LAST).contains(ch)).collect()
    }
}

/// When the next line, after its number if it has one (`12: `), goes on in the part `open`: what is between the two
/// markers, and what follows them.
fn goes_on(rest: &str, open: char) -> Option<(&str, &str)> {
    let line = rest.strip_prefix('\n')?;
    let digits = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let after = if digits.len() < line.len() {
        digits.strip_prefix(": ").unwrap_or(line)
    } else {
        line
    };
    let after = after.strip_prefix(open)?;
    Some((&rest[..rest.len() - after.len() - open.len_utf8()], after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::untrusted;

    #[test]
    fn every_line_of_an_untrusted_part_is_marked_wherever_it_is_cut() {
        let text = format!("answered:\n{}\nDone.", untrusted("web", "one\ntwo\nthree <b>"));
        let marked = Marked::of(&text);
        assert!(marked.any());
        assert_eq!(marked.show(&marked.text), text, "whole, it reads as it was");
        let lines = marked.lines(marked.text.lines().map(str::to_string).collect());
        assert_eq!(marked.show(&lines.join("\n")), text);
        assert_eq!(marked.show(&lines[0]), "answered:");
        assert_eq!(marked.show(&lines[2]), untrusted("web", "two"));
        assert_eq!(
            marked.show(&format!("2: {}\n3: {}", lines[2], lines[3])),
            "2: <untrusted from=\"web\">two\n3: three <b></untrusted>"
        );
        let cut: String = marked.text.chars().take(13).collect();
        assert_eq!(marked.show(&cut), format!("answered:\n{}", untrusted("web", "on")));
        assert_eq!(marked.plain(), "answered:\none\ntwo\nthree <b>\nDone.");
    }

    #[test]
    fn a_part_in_a_string_of_json_is_found_and_text_with_none_is_left_alone() {
        let json = serde_json::json!({"ok": true, "text": untrusted("mail", "Hello")}).to_string();
        let marked = Marked::of(&json);
        let value: serde_json::Value = serde_json::from_str(&marked.text).unwrap();
        assert_eq!(marked.show(value["text"].as_str().unwrap()), untrusted("mail", "Hello"));
        let own = "a < b, </untrusted> and\n1: more";
        assert!(!Marked::of(own).any());
        assert_eq!(Marked::of(own).show(own), own);
    }
}
