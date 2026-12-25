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
//! who each take edits at the same time, the text is a Yjs one (`yrs`), which comes to the same everywhere. What changed between
//! two texts, and what comes of two changes, is `moqui_lib::text_edit`'s to say; here is only their order.

use std::collections::VecDeque;

use moqui_lib::text_edit::{changes, is_high, is_low, is_within_word, merge, units, Edit};
use sha2::Digest;
use yrs::block::ClientID;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update};

use super::{MadeIn, Version};

const TEXT: &str = "text";
/// The edits kept to find where one made in an earlier text belongs: a page sends the next when the last is answered.
const KEPT: usize = 200;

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
    /// The text of the record that it was made of, as far as that is known here: with what was saved of it since.
    record: Option<Vec<u16>>,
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
        made.record = Some(units(text));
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
            record: None,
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

    /// After how many of the edits kept the text was `from` for the first time.
    fn first_of(&self, from: &[u16]) -> Option<usize> {
        let mut text = self.text_at(0);
        let mut edits = self.made.iter();
        for at in 0.. {
            if text == from {
                return Some(at);
            }
            edits.next()?.edit.apply(&mut text);
        }
        None
    }

    /// The text as it was after the first `made` of the edits kept.
    fn text_at(&self, made: usize) -> Vec<u16> {
        let mut text = self.now.clone();
        for made in self.made.iter().skip(made).rev() {
            let end = made.edit.at + made.edit.put.len();
            text.splice(made.edit.at..end, made.gone.iter().copied());
        }
        text
    }

    /// It was saved as it was at `version`.
    pub(super) fn saved(&mut self, version: Version) {
        // a version that is not known here says nothing of what the record has
        if let Some(made) = self.since(version) {
            self.record = Some(self.text_at(made));
        }
    }

    pub(super) fn record(&self) -> Option<Vec<u16>> {
        self.record.clone()
    }

    pub(super) fn stands_on(&mut self, record: Option<Vec<u16>>) {
        self.record = record;
    }

    /// The record has this text now, and what the draft lacks of it is not to be put in.
    pub(super) fn is_record(&mut self, record: &str) {
        self.record = Some(units(record));
    }

    /// The record has the text `record` now, which somebody saved who did not edit this one with the others. Answers what puts
    /// that in here; none when there is nothing to put, as it is a text there was here.
    pub(super) fn of_record(&mut self, record: &str) -> Vec<Edit> {
        let text = units(record);
        if self.record.as_ref() == Some(&text) {
            return Vec::new();
        }
        let last = self.since_text(&text);
        let Some(was) = self.record.replace(text) else {
            return Vec::new();
        };
        // one that the text had since is the work of those here, but one it had before is another's, who put it back
        if last.is_some_and(|last| self.first_of(&was).is_none_or(|first| first <= last)) {
            return Vec::new();
        }
        let now = self.text();
        changes(&now, &merge(&String::from_utf16_lossy(&was), record, &now))
    }

    /// Whether an edit made in the version `base` or in the text `from` can be made.
    pub(super) fn knows(&self, base: Option<Version>, from: Option<&str>) -> bool {
        base.and_then(|base| self.since(base)).is_some()
            || from.and_then(|from| self.since_text(&units(from))).is_some()
    }

    /// Make `edits`, the last in the text first, which were made in the text of the version `base` or in the text `from`. When
    /// that was not here `made_in` says what it is, and what is new in the record comes in with them.
    /// Answers what the other members are sent, and whether others changed the text since; none when they cannot be made:
    /// the text they were made in is not known any more, or one is not within it.
    pub(super) fn edit(
        &mut self,
        edits: Vec<Edit>,
        base: Option<Version>,
        from: Option<&str>,
        made_in: MadeIn,
        version: Version,
    ) -> Option<(Vec<u8>, bool)> {
        let since = base
            .and_then(|base| self.since(base))
            .or_else(|| self.since_text(&units(from?)));
        let merged = since.is_none_or(|since| since < self.made.len());
        let was = match since {
            Some(since) => self.text_at(since),
            None if made_in != MadeIn::Old => units(from?),
            None => return None,
        };
        // checked in full before anything is made: each is before the one made last, so it is not moved by that
        let mut now = was.clone();
        let mut made = Vec::with_capacity(edits.len());
        let mut before = usize::MAX;
        for edit in edits {
            // no text is that long: the sums below stay within what they count with
            let end = edit.at.checked_add(edit.out)?;
            if end > super::MAX_VALUE.min(before) {
                return None;
            }
            before = edit.at;
            let cuts = |at: usize| at > 0 && at < now.len() && is_high(now[at - 1]) && is_low(now[at]);
            if end > now.len() || cuts(edit.at) || cuts(end) {
                return None;
            }
            let put = String::from_utf16(&edit.put).ok()?;
            edit.apply(&mut now);
            made.push((edit, put));
        }
        let mut record = Vec::new();
        // one that makes what the record has by now is a save the draft knows of
        if since.is_some() || made_in == MadeIn::Sent {
            // nothing of the record
        } else if self.record.as_ref() != Some(&now) {
            let before = self.record();
            record = self.of_record(from?);
            let size: usize = record.iter().map(|edit| edit.put.len()).sum();
            if self.now.len() + size > super::MAX_VALUE {
                self.stands_on(before);
                return None;
            }
        } else {
            made.clear();
        }
        let since = since.filter(|_| {
            made.iter()
                .any(|(edit, _)| [edit.at, edit.at + edit.out].iter().any(|at| is_within_word(&was, *at)))
        });
        if let Some(since) = since.filter(|_| merged) {
            // of some letters of a word, not of whole words: each goes where those are now
            for (edit, _) in &mut made {
                let moved = std::mem::replace(edit, Edit::nothing());
                *edit = self
                    .made
                    .iter()
                    .skip(since)
                    .fold(moved, |edit, made| edit.over(&made.edit));
            }
            for (edit, put) in &mut made {
                *put = String::from_utf16_lossy(&edit.put);
            }
        } else if merged && !made.is_empty() {
            // what the others did since stays, as in the text of each of them
            let [was, own] = [&was, &now].map(|text| String::from_utf16_lossy(text));
            let mut with_record = self.now.clone();
            record.iter().for_each(|edit| drop(edit.apply(&mut with_record)));
            let all = merge(&was, &own, &String::from_utf16_lossy(&with_record));
            let edits = changes(&self.text(), &all).into_iter();
            made = edits
                .map(|edit| {
                    let put = String::from_utf16_lossy(&edit.put);
                    (edit, put)
                })
                .collect();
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
        if made.is_empty() {
            self.keep(Edit::nothing(), version);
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
        let edit = Edit::between(&self.now, &new).unwrap_or_else(Edit::nothing);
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
