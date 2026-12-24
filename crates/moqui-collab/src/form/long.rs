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

//! A longer text of a form, in which several people type at once. A page sends what it changed ([`Edit`]) in the text as it
//! had it (a version, or the text the page was made with), and it is put where that is now, after what the others did since.
//! The order here is that of all the pages of this server, and they show what it answers. Between the members of a cluster,
//! who each take edits at the same time, the text is a Yjs one (`yrs`), which comes to the same everywhere.

use std::collections::VecDeque;

use sha2::Digest;
use yrs::block::ClientID;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update};

use super::Version;

const TEXT: &str = "text";
/// The edits kept to find where one made in an earlier text belongs: a page sends the next when the last is answered.
const KEPT: usize = 200;

/// One change of a text, in UTF-16 units as the browser counts them: from `at`, `out` units are taken out and `put` is put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub out: usize,
    pub put: Vec<u16>,
}

impl Edit {
    /// What makes `new` of `old`; none when they are the same.
    fn between(old: &[u16], new: &[u16]) -> Option<Self> {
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
    fn over(self, other: &Self) -> Self {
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

    fn apply(&self, text: &mut Vec<u16>) -> Vec<u16> {
        text.splice(self.at..self.at + self.out, self.put.iter().copied())
            .collect()
    }
}

fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

struct Made {
    edit: Edit,
    /// What it took out, to find the text before it.
    gone: Vec<u16>,
    version: Version,
}

pub(super) struct LongText {
    doc: Doc,
    text: TextRef,
    now: Vec<u16>,
    /// What the text began with, by its hash: two members' texts are one only when they began with the same.
    seed: u64,
    /// The version before the first of `made`.
    first: Version,
    made: VecDeque<Made>,
}

impl std::fmt::Debug for LongText {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "LongText({} units, {} edits)", self.now.len(), self.made.len())
    }
}

fn hash(text: &str) -> u64 {
    let digest = sha2::Sha256::digest(text.as_bytes());
    digest.iter().take(8).fold(0, |hash, byte| hash << 8 | u64::from(*byte))
}

fn document(client: Option<u64>) -> (Doc, TextRef) {
    let mut options = Options {
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    };
    if let Some(client) = client {
        options.client_id = ClientID::new(client);
    }
    let doc = Doc::with_options(options);
    let text = doc.get_or_insert_text(TEXT);
    (doc, text)
}

impl LongText {
    /// A text that begins as `text`. Each member that begins one makes the same document of it, whose first text is put
    /// by a client all of them name alike.
    pub(super) fn new(text: &str, version: Version) -> Self {
        let seed = hash(text);
        let (begun, begins) = document(Some(seed & 0xFFFF_FFFF));
        begins.insert(&mut begun.transact_mut(), 0, text);
        let state = begun.transact().encode_state_as_update_v1(&StateVector::default());
        let mut made = Self::empty(seed, version);
        made.merge(&state, version);
        made.made.clear();
        made.first = version;
        made
    }

    fn empty(seed: u64, version: Version) -> Self {
        let (doc, text) = document(None);
        Self {
            doc,
            text,
            now: Vec::new(),
            seed,
            first: version,
            made: VecDeque::new(),
        }
    }

    /// The text of another member, of its whole state.
    pub(super) fn of_state(seed: u64, state: &[u8], version: Version) -> Option<Self> {
        let mut text = Self::empty(seed, version);
        text.merge(state, version)?;
        text.made.clear();
        text.first = version;
        Some(text)
    }

    pub(super) fn seed(&self) -> u64 {
        self.seed
    }

    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.now)
    }

    pub(super) fn state(&self) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(&StateVector::default())
    }

    /// The edits made since the text was at `version`.
    fn since(&self, version: Version) -> Option<usize> {
        if version == self.first {
            return Some(0);
        }
        let at = self.made.iter().rposition(|made| made.version == version)?;
        Some(at + 1)
    }

    /// The same for the latest time the text was `from`.
    fn since_text(&self, from: &[u16]) -> Option<usize> {
        let mut text = self.now.clone();
        for at in (0..=self.made.len()).rev() {
            if text == from {
                return Some(at);
            }
            if let Some(made) = at.checked_sub(1).map(|at| &self.made[at]) {
                let end = made.edit.at + made.edit.put.len();
                text.splice(made.edit.at..end, made.gone.iter().copied());
            }
        }
        None
    }

    /// Whether an edit made in the version `base` or in the text `from` can be made.
    pub(super) fn knows(&self, base: Option<Version>, from: Option<&str>) -> bool {
        base.and_then(|base| self.since(base)).is_some()
            || from.and_then(|from| self.since_text(&units(from))).is_some()
    }

    /// Make `edits`, the last in the text first, which were made in the text of the version `base` or in the text `from`.
    /// Answers what the other members are sent, and whether others changed the text since; none when they cannot be made:
    /// the text they were made in is not known any more, or one is not within it.
    pub(super) fn edit(
        &mut self,
        edits: Vec<Edit>,
        base: Option<Version>,
        from: Option<&str>,
        version: Version,
    ) -> Option<(Vec<u8>, bool)> {
        let since = base
            .and_then(|base| self.since(base))
            .or_else(|| self.since_text(&units(from?)))?;
        let merged = since < self.made.len();
        // checked in full before anything is made: each is before the one made last, so it is not moved by that
        let mut now = self.now.clone();
        let mut made = Vec::with_capacity(edits.len());
        let mut before = usize::MAX;
        for edit in edits {
            // no text is that long: the sums below stay within what they count with
            let end = edit.at.checked_add(edit.out)?;
            if end > super::MAX_VALUE.min(before) {
                return None;
            }
            before = edit.at;
            let others = self.made.iter().skip(since);
            let edit = others.fold(edit, |edit, made| edit.over(&made.edit));
            let end = edit.at + edit.out;
            let cuts = |at: usize| at > 0 && at < now.len() && is_high(now[at - 1]) && is_low(now[at]);
            if end > now.len() || cuts(edit.at) || cuts(end) {
                return None;
            }
            let put = String::from_utf16(&edit.put).ok()?;
            edit.apply(&mut now);
            made.push((edit, put));
        }
        let before = self.doc.transact().state_vector();
        {
            let mut change = self.doc.transact_mut();
            for (edit, put) in &made {
                let (at, out) = (u32::try_from(edit.at).ok()?, u32::try_from(edit.out).ok()?);
                if out > 0 {
                    self.text.remove_range(&mut change, at, out);
                }
                if !put.is_empty() {
                    self.text.insert(&mut change, at, put);
                }
            }
        }
        for (edit, _) in made {
            self.keep(edit, version);
        }
        Some((self.doc.transact().encode_state_as_update_v1(&before), merged))
    }

    /// Take what another member made of the text. None for what is no update of it, false when it builds on one that is not
    /// here.
    pub(super) fn merge(&mut self, update: &[u8], version: Version) -> Option<bool> {
        let update = Update::decode_v1(update).ok()?;
        self.doc.transact_mut().apply_update(update).ok()?;
        let new = units(&self.text.get_string(&self.doc.transact()));
        let edit = Edit::between(&self.now, &new).unwrap_or(Edit {
            at: 0,
            out: 0,
            put: Vec::new(),
        });
        self.keep(edit, version);
        Some(!self.doc.transact().has_missing_updates())
    }

    fn keep(&mut self, edit: Edit, version: Version) {
        let gone = edit.apply(&mut self.now);
        self.made.push_back(Made { edit, gone, version });
        if self.made.len() > KEPT {
            if let Some(old) = self.made.pop_front() {
                self.first = old.version;
            }
        }
    }
}
