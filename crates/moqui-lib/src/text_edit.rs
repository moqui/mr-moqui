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
//! The changes of a text that several people type in at once, in UTF-16 units as a browser counts them, and the text that
//! comes of what two of them did ([`merge`]). The server (`moqui-collab`, `form/long.rs`) and the terminal client use it; the
//! browser's is in `WebrootTogether.js`, and comes to the same.
//!
//! It is for a plain text, by its words, and never refuses: nobody can be asked while they type. A page's Markdown is merged by
//! its lines and refused where both changed the same (`moqui-collab`, `markdown_rewrite.rs`), as who saves it can be asked, and
//! half of one's words in the other's line could be other Markdown.

use std::time::{Duration, Instant};

/// The longest a comparison of two texts takes before the rest is taken for one change.
const COMPARE: Duration = Duration::from_millis(100);

/// From `at`, `out` units are taken out and `put` is put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub out: usize,
    pub put: Vec<u16>,
}

impl Edit {
    /// The change that changes nothing.
    #[must_use]
    pub const fn nothing() -> Self {
        Self {
            at: 0,
            out: 0,
            put: Vec::new(),
        }
    }

    /// What makes `new` of `old`; none when they are the same.
    #[must_use]
    pub fn between(old: &[u16], new: &[u16]) -> Option<Self> {
        if old == new {
            return None;
        }
        let most = old.len().min(new.len());
        let mut start = (0..most).take_while(|at| old[*at] == new[*at]).count();
        // not between the two halves of one character
        if start > 0 && is_high(old[start - 1]) {
            start -= 1;
        }
        let most = most - start;
        let mut end = (0..most)
            .take_while(|at| old[old.len() - 1 - at] == new[new.len() - 1 - at])
            .count();
        if end > 0 && is_low(old[old.len() - end]) {
            end -= 1;
        }
        Some(Self {
            at: start,
            out: old.len() - end - start,
            put: new[start..new.len() - end].to_vec(),
        })
    }

    /// The same change in the text `other` made of the one this was made in. What `other` put stays, and of two texts put
    /// at one place, with nothing taken out there, this comes after.
    #[must_use]
    pub fn over(self, other: &Self) -> Self {
        let (from, to) = (self.at, self.at + self.out);
        let (gone_from, gone_to) = (other.at, other.at + other.out);
        let put = other.put.len();
        if gone_to <= from {
            return Self {
                at: from - other.out + put,
                ..self
            };
        }
        if to <= gone_from {
            return self;
        }
        if from >= gone_from {
            return Self {
                at: gone_from + put,
                out: to.saturating_sub(gone_to),
                ..self
            };
        }
        if to <= gone_to {
            return Self {
                out: gone_from - from,
                ..self
            };
        }
        let mut all = self.put;
        all.extend_from_slice(&other.put);
        Self {
            at: from,
            out: gone_from - from + put + to - gone_to,
            put: all,
        }
    }

    /// Make the change in `text`. Answers what it took out.
    pub fn apply(&self, text: &mut Vec<u16>) -> Vec<u16> {
        text.splice(self.at..self.at + self.out, self.put.iter().copied())
            .collect()
    }

    /// Where the place `at` in a text is once this change was made in it: before what is put there.
    #[must_use]
    pub fn moved(&self, at: usize) -> usize {
        if at <= self.at {
            at
        } else if at >= self.at + self.out {
            at - self.out + self.put.len()
        } else {
            self.at + self.put.len()
        }
    }
}

/// Whether `unit` is the first half of a character of two.
#[must_use]
pub fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

/// Whether `unit` is the second half of a character of two.
#[must_use]
pub fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

#[must_use]
pub fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

// ---- by words ----

fn in_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_word(text: &str) -> bool {
    text.starts_with(in_word)
}

fn unit_in_word(unit: Option<&u16>) -> bool {
    unit.and_then(|unit| char::from_u32(u32::from(*unit)))
        .is_some_and(in_word)
}

/// Whether the place `at` in a text is within a word.
#[must_use]
pub fn is_within_word(text: &[u16], at: usize) -> bool {
    at > 0 && unit_in_word(text.get(at - 1)) && unit_in_word(text.get(at))
}

/// Whether a part of a text has some of a word and something else.
fn is_mixed(text: &[u16]) -> bool {
    let text = String::from_utf16_lossy(text);
    text.contains(in_word) && !text.chars().all(in_word)
}

/// The words of a text, each other character on its own.
fn words(text: &str) -> Vec<&str> {
    let mut list = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        let next = chars.peek().copied();
        if in_word(ch) && next.is_some_and(|(_, next)| in_word(next)) {
            continue;
        }
        let end = next.map_or(text.len(), |(at, _)| at);
        list.push(&text[start..end]);
        start = end;
    }
    list
}

fn steps(old: &[&str], new: &[&str]) -> Vec<similar::DiffOp> {
    let until = Instant::now() + COMPARE;
    // by the words that are there once, so that each stays itself whatever was put around it
    similar::capture_diff_slices_deadline(similar::Algorithm::Patience, old, new, Some(until))
}

/// What makes `new` of `old`, by words, the last in the text first: each then stands where it says when those before it in
/// the list were made. What stayed between two changes is of neither, so it is there once when both sides changed around it.
#[must_use]
pub fn changes(old: &str, new: &str) -> Vec<Edit> {
    if old == new {
        return Vec::new();
    }
    let (from, to) = (words(old), words(new));
    let mut list: Vec<Edit> = Vec::new();
    let mut place = 0;
    // the step before was a change too, which this one is then a part of
    let mut going_on = false;
    let steps = steps(&from, &to);
    for (at, step) in steps.iter().enumerate() {
        let gone = units(&from[step.old_range()].concat());
        // words in the place of others are one change, of which a space is not what stayed
        let space = from[step.old_range()].iter().all(|text| text.trim().is_empty());
        let within = space && going_on && at + 1 < steps.len();
        if matches!(step, similar::DiffOp::Equal { .. }) && !within {
            place += gone.len();
            going_on = false;
            continue;
        }
        let put = units(&to[step.new_range()].concat());
        match list.last_mut().filter(|_| going_on) {
            Some(edit) => {
                edit.out += gone.len();
                edit.put.extend(put);
            }
            None => list.push(Edit {
                at: place,
                out: gone.len(),
                put,
            }),
        }
        place += gone.len();
        going_on = true;
    }
    let old = units(old);
    // within a word that got longer or shorter, only what was put in it or taken out; of a word in another's place nothing
    // is kept, nor of one in the place of two, or two such by two users would mix
    for edit in &mut list {
        if edit.out > 0 && !edit.put.is_empty() {
            let within = Edit::between(&old[edit.at..edit.at + edit.out], &edit.put);
            let is_one = |within: &Edit| {
                let gone = &old[edit.at + within.at..edit.at + within.at + within.out];
                (gone.is_empty() || within.put.is_empty()) && !(is_mixed(gone) || is_mixed(&within.put))
            };
            if let Some(within) = within.filter(is_one) {
                *edit = Edit {
                    at: edit.at + within.at,
                    ..within
                };
            }
        }
    }
    list.reverse();
    list
}

/// A word or another character of a text, with the space after it. The first may be the space that a text begins with.
#[derive(Clone, Copy)]
struct Piece<'a> {
    text: &'a str,
    space: &'a str,
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut list: Vec<Piece<'_>> = Vec::new();
    let mut at = 0;
    for word in words(text) {
        let (start, end) = (at, at + word.len());
        at = end;
        if !word.trim().is_empty() {
            list.push(Piece {
                text: word,
                space: &text[end..end],
            });
        } else if let Some(last) = list.last_mut() {
            last.space = &text[start - last.space.len()..end];
        } else {
            list.push(Piece { text: "", space: word });
        }
    }
    list
}

/// By piece, which one of `others` each of `own` is, in the order both have.
fn same_as(own: &[Piece<'_>], others: &[Piece<'_>]) -> Vec<Option<usize>> {
    let texts = |list: &[Piece<'_>]| list.iter().map(|piece| piece.text.to_string()).collect::<Vec<_>>();
    let (one, two) = (texts(own), texts(others));
    let [one, two] = [&one, &two].map(|list| list.iter().map(String::as_str).collect::<Vec<_>>());
    let mut same = vec![None; own.len()];
    for step in steps(&two, &one) {
        if matches!(step, similar::DiffOp::Equal { .. }) {
            for (at, other) in step.new_range().zip(step.old_range()) {
                same[at] = Some(other);
            }
        }
    }
    same
}

/// Put a piece at the end of `all`. The words of two people are not to become one.
fn put(all: &mut String, text: &str, space: &str) {
    if all.ends_with(in_word) && is_word(text) {
        all.push(' ');
    }
    all.push_str(text);
    if !text.is_empty() || !all.ends_with(char::is_whitespace) {
        all.push_str(space);
    }
}

/// What two put at one place. When a good part of it is the same it is one text, of which each has some: that is there once.
/// Others come one's after the other's.
fn weave(all: &mut String, theirs: &[Piece<'_>], mine: &[Piece<'_>]) {
    let size = |list: &mut dyn Iterator<Item = &Piece<'_>>| list.map(|piece| piece.text.len()).sum::<usize>();
    let mut same = same_as(mine, theirs);
    let both = size(
        &mut mine
            .iter()
            .zip(&same)
            .filter(|(_, same)| same.is_some())
            .map(|(piece, _)| piece),
    );
    if both * 3 < size(&mut mine.iter()).min(size(&mut theirs.iter())) {
        same.fill(None);
    }
    let mut next = 0;
    for (at, piece) in mine.iter().enumerate() {
        let until = same[at..].iter().flatten().next().copied().unwrap_or(theirs.len());
        theirs[next..until]
            .iter()
            .for_each(|piece| put(all, piece.text, piece.space));
        next = until + usize::from(same[at].is_some());
        put(all, piece.text, piece.space);
    }
    theirs[next..]
        .iter()
        .for_each(|piece| put(all, piece.text, piece.space));
}

/// What two made of one piece of a text, `from`, as one: what either took out is gone, and what either put is there.
fn union(from: &str, theirs: &str, mine: &str) -> String {
    let (from, theirs, mine) = (pieces(from), pieces(theirs), pieces(mine));
    let (old_theirs, old_mine) = (same_as(&theirs, &from), same_as(&mine, &from));
    let mut all = String::new();
    let (mut new_theirs, mut new_mine) = (Vec::new(), Vec::new());
    let mut next = 0;
    for (piece, old) in mine.into_iter().zip(old_mine) {
        let Some(old) = old else {
            new_mine.push(piece);
            continue;
        };
        let Some(same) = old_theirs.iter().position(|one| *one == Some(old)) else {
            continue;
        };
        new_theirs.extend((next..same).filter(|at| old_theirs[*at].is_none()).map(|at| theirs[at]));
        next = same + 1;
        weave(
            &mut all,
            &std::mem::take(&mut new_theirs),
            &std::mem::take(&mut new_mine),
        );
        let space = if theirs[same].space == from[old].space {
            piece.space
        } else {
            theirs[same].space
        };
        put(&mut all, piece.text, space);
    }
    new_theirs.extend(
        (next..theirs.len())
            .filter(|at| old_theirs[*at].is_none())
            .map(|at| theirs[at]),
    );
    weave(&mut all, &new_theirs, &new_mine);
    all
}

/// The text `mine` and another's, both made of `base`, as one. Words that both put at one place are there once: the two may
/// know of each other what nobody told.
#[must_use]
pub fn merge(base: &str, mine: &str, theirs: &str) -> String {
    if mine == base || mine == theirs {
        return theirs.to_string();
    }
    if theirs == base {
        return mine.to_string();
    }
    let from = units(base);
    let mut all = units(theirs);
    let (mut own, mut others) = (changes(base, mine), changes(base, theirs));
    // the places from the last, each with all that the two changed there: nothing but a space stayed between
    while !own.is_empty() {
        let (mut here, mut there) = (Vec::new(), Vec::new());
        let mut start = usize::MAX;
        let mut end = 0;
        loop {
            let near = |edit: &Edit| {
                let between = from.get(edit.at + edit.out..start).unwrap_or_default();
                String::from_utf16_lossy(between).trim().is_empty()
            };
            let last = |list: &[Edit]| list.first().map(|edit| edit.at + edit.out);
            let from_own = last(&own) >= last(&others);
            let list = if from_own { &mut own } else { &mut others };
            if list.first().is_none_or(|edit| start != usize::MAX && !near(edit)) {
                break;
            }
            let edit = list.remove(0);
            end = end.max(edit.at + edit.out);
            start = start.min(edit.at);
            if from_own { &mut here } else { &mut there }.push(edit);
        }
        if here.is_empty() {
            continue;
        }
        let made = |edits: &[Edit]| {
            let mut text = from[start..end].to_vec();
            for edit in edits {
                let edit = Edit {
                    at: edit.at - start,
                    ..edit.clone()
                };
                edit.apply(&mut text);
            }
            text
        };
        let (their, my) = (made(&there), made(&here));
        let mut edit = Edit {
            // what they changed before moved it
            at: others.iter().fold(start, |at, edit| at + edit.put.len() - edit.out),
            out: their.len(),
            put: my,
        };
        if !there.is_empty() {
            let (before, next) = (
                edit.at.checked_sub(1).and_then(|at| all.get(at)),
                all.get(edit.at + edit.out),
            );
            // whether a word goes on from what is before it into a text put here, or from that into what is next
            let begins = |text: &[u16]| unit_in_word(before) && unit_in_word(text.first().or(next));
            let ends = |text: &[u16]| unit_in_word(text.last().or(before)) && unit_in_word(next);
            let (is_begun, is_ended) = (begins(&their) || begins(&edit.put), ends(&their) || ends(&edit.put));
            let [old, their, my] = [&from[start..end], &their, &edit.put].map(String::from_utf16_lossy);
            // what both put in one word stays in that
            let in_one = old.is_empty() && is_begun && !(their.clone() + &my).contains(char::is_whitespace);
            edit.put = units(&if in_one && their != my {
                their + &my
            } else {
                union(&old, &their, &my)
            });
            if begins(&edit.put) && !is_begun {
                edit.put.insert(0, u16::from(b' '));
            }
            if ends(&edit.put) && !is_ended {
                edit.put.push(u16::from(b' '));
            }
        }
        edit.apply(&mut all);
    }
    String::from_utf16_lossy(&all)
}

/// Where the place `at`, in characters, of the text `old` is in `new`.
#[must_use]
pub fn moved(old: &str, new: &str, at: usize) -> usize {
    let before: usize = old.chars().take(at).map(char::len_utf16).sum();
    let place = changes(old, new).iter().fold(before, |place, edit| edit.moved(place));
    let mut passed = 0;
    new.chars()
        .take_while(|ch| {
            passed += ch.len_utf16();
            passed <= place
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_make_the_new_text_and_two_sides_keep_both() {
        let texts = [
            "",
            "One two three.",
            "One 2 three, four.",
            "Öne 😀 two\nthree",
            "three two One",
        ];
        for old in texts {
            for new in texts {
                let mut text = units(old);
                for edit in changes(old, new) {
                    edit.apply(&mut text);
                }
                assert_eq!(String::from_utf16(&text).unwrap(), new, "{old:?}");
            }
        }
        let base = "The fence runs along the road.";
        let (mine, theirs) = ("The old fence runs along the road.", "The fence runs behind the barn.");
        assert_eq!(merge(base, mine, theirs), "The old fence runs behind the barn.");
        assert_eq!(merge(base, base, theirs), theirs);
        assert_eq!(merge(base, mine, base), mine);
        // two words in the place of one are both there, and none of a third is
        assert_eq!(merge("the wall", "the ball", "the well"), "the well ball");
        assert_eq!(merge("the wall", "the walls", "all the wall"), "all the walls");
        // two words that have the letters of the one in whose place they came are not letters put in that, or another's word
        // in the same place would get them; nor is it the other way
        for (old, new, edit) in [
            ("the a12 end", "the a18 b12 end", (4, 3, "a18 b12")),
            ("the a18 b12 end", "the a12 end", (4, 7, "a12")),
            ("the a12 end", "the a182 end", (6, 0, "8")),
        ] {
            let (at, out, put) = edit;
            let put = units(put);
            assert_eq!(changes(old, new), [Edit { at, out, put }], "{new}");
        }
        // and what two put in the place of some words is not mixed
        assert_eq!(merge("one two three", "a b three", "c d three"), "c d a b three");
        // the user stays after the same word, counted in characters
        assert_eq!(moved("a 😀 fence", "b c 😀 fence", 4), 6);
        assert_eq!(moved("fence", "", 3), 0);
    }

    #[test]
    fn what_both_have_is_there_once() {
        // each has some of what the two typed together, of which nobody knows any more, and what it typed since
        assert_eq!(merge("", "Pick up: 3 crates", "Pick up: 3 crates"), "Pick up: 3 crates");
        assert_eq!(
            merge("", "Pick up: crates", "Pick up: crates today"),
            "Pick up: crates today"
        );
        assert_eq!(
            merge("", "Pick up: crates now", "Pick up: crates"),
            "Pick up: crates now"
        );
        assert_eq!(merge("At 9.", "At 9. Call Joe", "At 9. Call Ann"), "At 9. Call Ann Joe");
        // and a word that either took out is gone
        assert_eq!(
            merge("Red green blue", "Red blue", "Red green blue pink"),
            "Red blue pink"
        );
    }
}
