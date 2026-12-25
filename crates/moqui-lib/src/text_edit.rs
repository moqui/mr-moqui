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
//! One change of a text that several people type in at once, in UTF-16 units as a browser counts them, and the same change
//! in the text another one made. The terminal client uses it; the server's own is in `moqui-collab` (`form/long.rs`) and the
//! browser's in `WebrootTogether.js`, and all of them must come to the same.

/// From `at`, `out` units are taken out and `put` is put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub out: usize,
    pub put: Vec<u16>,
}

impl Edit {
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

    /// Make the change in `text`.
    pub fn apply(&self, text: &mut Vec<u16>) {
        text.splice(self.at..self.at + self.out, self.put.iter().copied());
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

fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

#[must_use]
pub fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}
