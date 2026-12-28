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

//! What several people typed into one form and nobody saved yet (docs/logic/Entity-Watch.md, Editing together). A field
//! has one value, the last one set: short values are not merged letter by letter, since two people's digits in one number
//! make a third number. In a longer text ([`LONG`]) what each typed is kept ([`Draft::line`], [`Draft::edit`]); it is unsaved
//! while it is another than the record's. Each change has a version, so a save takes away what it saved and nothing typed after
//! it, and the members of a cluster that each keep the draft come to the same values whatever order they hear them in.

mod long;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde_json::Value as Json;

use long::LongText;
pub use long::{Item, Line, Named};
use moqui_lib::text_edit::units;
pub use moqui_lib::text_edit::Edit;

/// The kind of a field with a longer text, several people's changes of which are merged.
pub const LONG: &str = "long";
/// The bytes of one value, as JSON.
pub const MAX_VALUE: usize = 64 * 1024;
/// The bytes of a draft's values together.
pub const MAX_DRAFT: usize = 512 * 1024;
/// The bytes the changes of a draft's longer texts take in all, which their documents hold on to.
const MAX_CHANGES: usize = 4 * 1024 * 1024;
/// The texts of one line.
pub const MAX_LINE: usize = 16;
/// The items of a value that is a list.
const MAX_ITEMS: usize = 1_000;

/// When a value was set: later by the clock, and of two set at one time the one of the higher member. A step is of a longer
/// text on one member alone, which took in an earlier change of another's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub clock: u64,
    pub member: u32,
    pub step: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}-{}", self.clock, self.member)?;
        if self.step > 0 {
            write!(out, "-{}", self.step)?;
        }
        Ok(())
    }
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let (clock, member) = text.split_once('-').ok_or(())?;
        let (member, step) = member.split_once('-').unwrap_or((member, "0"));
        Ok(Self {
            clock: clock.parse().map_err(|_| ())?,
            member: member.parse().map_err(|_| ())?,
            step: step.parse().map_err(|_| ())?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// None once it was saved.
    pub value: Option<Json>,
    pub version: Version,
    /// How the value is written, which those who take it write it the same way.
    pub kind: String,
}

/// The unsaved values of one form.
#[derive(Debug)]
pub struct Draft {
    member: u32,
    clock: u64,
    entries: BTreeMap<String, Entry>,
    texts: BTreeMap<String, LongText>,
    /// The bytes of the changes made to `texts`.
    changes: usize,
    /// The longer texts that another member's draft was to be asked for.
    sought: BTreeSet<String>,
}

/// What came of a longer text that a page sent.
#[derive(Debug)]
pub struct Edited {
    pub entry: Entry,
    /// The text there is now, saved or not.
    pub text: String,
    /// It is another than before, or is not saved any more: the others are to have it.
    pub changed: bool,
    /// The record has all of it, which it had not before.
    pub saved: bool,
    /// The text is not only the page's with its change: others changed it since.
    pub merged: bool,
    /// What the other members of a cluster are sent: the change, what the text began with, of which the first of them is told
    /// in full, and what was learned of the pages' texts.
    pub update: Vec<u8>,
    pub seed: u64,
    pub began: Option<String>,
    pub news: Json,
}

/// What came of a longer text that is not taken.
#[derive(Debug, PartialEq, Eq)]
pub enum NotEdited {
    /// It would hold too much, or is no edit of the text.
    Refused,
    /// The version it was made in is not here any more: the page is to send its line.
    Again,
    /// The page has it from another member of the cluster, whose draft is to be asked for first. Said once for each text.
    Elsewhere,
}

/// What another member's edit of a longer text led to.
#[derive(Debug)]
pub enum Heard {
    Taken(Entry),
    /// The text is not here, or another one: the member is to be asked for its draft.
    Ask,
    /// Another text is here, and the later one.
    Old,
}

/// Whether a value may be in a draft: a text, a number, a switch, nothing, or a list of texts, of no more than
/// [`MAX_VALUE`].
#[must_use]
pub fn allowed(value: &Json) -> bool {
    let plain = |value: &Json| !matches!(value, Json::Array(_) | Json::Object(_));
    match value {
        Json::Object(_) => false,
        Json::Array(items) => {
            items.len() <= MAX_ITEMS
                && items.iter().all(|item| plain(item) && size(item) <= MAX_VALUE)
                && size(value) <= MAX_VALUE
        }
        _ => size(value) <= MAX_VALUE,
    }
}

fn size(value: &Json) -> usize {
    match value {
        Json::String(text) => text.len(),
        Json::Array(items) => items.iter().map(|item| size(item) + 3).sum(),
        _ => 8,
    }
}

/// `text` with the edits, the last in it first. None when one is not within it.
#[must_use]
pub fn edited(text: &str, edits: &[Edit]) -> Option<String> {
    let now = long::edited(&units(text), edits)?;
    (now.len() <= MAX_VALUE).then(|| String::from_utf16_lossy(&now))
}

impl Draft {
    /// A draft kept by the cluster's member `member` (any number of its own; one alone may be 0).
    #[must_use]
    pub fn new(member: u32) -> Self {
        Self {
            member,
            clock: 0,
            entries: BTreeMap::new(),
            texts: BTreeMap::new(),
            changes: 0,
            sought: BTreeSet::new(),
        }
    }

    /// The same draft with versions after `clock`: those of a draft made later are then later than any of this one.
    #[must_use]
    pub fn begun_at(mut self, clock: u64) -> Self {
        self.clock = self.clock.max(clock);
        self
    }

    fn next(&self) -> Version {
        Version {
            clock: self.clock + 1,
            member: self.member,
            step: 0,
        }
    }

    /// The bytes of the values but that of `field`.
    fn size_without(&self, field: &str) -> usize {
        let others = self.entries.iter().filter(|(name, _)| *name != field);
        others.filter_map(|(_, held)| held.value.as_ref()).map(size).sum()
    }

    /// Whether the draft can hold `text` in the longer text `field`, with `put` bytes that are new.
    fn has_room(&self, field: &str, text: usize, put: usize) -> bool {
        put == 0
            || (text <= MAX_VALUE && self.size_without(field) + text <= MAX_DRAFT && self.changes + put <= MAX_CHANGES)
    }

    /// Change a longer text: `edits`, the last in the text first, were made in the version `base` of it, by a page whose text
    /// of the number `no` that is.
    ///
    /// # Errors
    ///
    /// An edit that is not made, and why.
    pub fn edit(
        &mut self,
        field: &str,
        edits: Vec<Edit>,
        base: Version,
        (tab, no): (&str, u64),
    ) -> Result<Edited, NotEdited> {
        let held = self.texts.get(field).ok_or(NotEdited::Again)?;
        let put = edits.iter().map(|edit| String::from_utf16_lossy(&edit.put).len()).sum();
        if !self.has_room(field, held.text().len() + put, put) {
            return Err(NotEdited::Refused);
        }
        let version = self.next();
        let text = self.texts.get_mut(field).ok_or(NotEdited::Again)?;
        let made = text.edit(edits, base, version, (tab, no));
        let (update, merged) = made.ok_or(NotEdited::Again)?;
        self.came(field, Some(update), merged, version)
    }

    /// Take the text of a page with those it was made of, and what the page read in the record. What of them is here already
    /// comes in no more; what somebody saved who does not fill in the form with those here is put in the text, once.
    ///
    /// # Errors
    ///
    /// A text that is not taken: it is too much, or another member's is to be asked for.
    pub fn line(&mut self, field: &str, line: &Line) -> Result<Edited, NotEdited> {
        let (Some(first), Some(last)) = (line.items.first(), line.items.last()) else {
            return Err(NotEdited::Refused);
        };
        if line.items.len() > MAX_LINE || line.items.iter().any(|item| item.text.len() > MAX_VALUE) {
            return Err(NotEdited::Refused);
        }
        let version = self.next();
        let reads = line.record();
        if reads.is_none() && line.items.len() == 1 && !self.texts.contains_key(field) {
            // nobody has anything to say of it
            return Ok(Edited {
                entry: Entry {
                    value: None,
                    version: Version::default(),
                    kind: LONG.to_string(),
                },
                text: first.text.clone(),
                changed: false,
                saved: false,
                merged: false,
                update: Vec::new(),
                seed: 0,
                began: None,
                news: Json::Null,
            });
        }
        // one that begins here beside that member's own would end one of the two, with what was typed in it
        let is_others = |item: &Item| matches!(item.name, Named::Draft(version) if version.member != self.member);
        if !self.texts.contains_key(field) && line.items.iter().any(is_others) && self.sought.insert(field.to_string())
        {
            return Err(NotEdited::Elsewhere);
        }
        let begun = |mut text: LongText| {
            text.passes(line, version);
            text
        };
        let (held, is_other) = match self.texts.remove(field) {
            None => {
                // what the page read last, when nobody knows what the record has now
                let read = line.items.iter().rfind(|item| item.name == Named::Read);
                let begins = reads.unwrap_or(&read.unwrap_or(first).text);
                (begun(LongText::new(begins, reads.is_some(), version)), false)
            }
            // with nothing unsaved in it the record is all there is. Every member that reads it begins with the same
            Some(held) if !self.unsaved_in(field) => match reads.filter(|reads| held.is_new(reads, line)) {
                Some(reads) => (begun(held.anew(reads, true, version)), true),
                None => (held, false),
            },
            Some(held) => (held, false),
        };
        let before = held.text();
        let new = reads.filter(|reads| held.is_new(reads, line));
        let with_record = |now: String| match new {
            Some(record) => held.with_record(record, line, now),
            None => now,
        };
        // what the page made of a text of the draft goes in that, before what the record has
        let now = if held.knows(line) {
            with_record(held.with(line, before.clone(), new))
        } else {
            held.with(line, with_record(before.clone()), new)
        };
        let put = now.len().saturating_sub(before.len());
        let fits = self.has_room(field, now.len(), put);
        let held = self.texts.entry(field.to_string()).or_insert(held);
        if !fits {
            self.came(field, is_other.then(Vec::new), false, version)?;
            return Err(NotEdited::Refused);
        }
        let is_new = new.is_some();
        if let Some(reads) = reads {
            held.reads(reads, line, is_new, version);
        }
        held.has(line, version);
        let mut update = (now != before).then(|| held.becomes(&now, version)).flatten();
        if is_other {
            update.get_or_insert_default();
        }
        self.came(field, update, now != last.text, version)
    }

    /// The text of a field is another by `update`, or what is known of it is.
    fn came(
        &mut self,
        field: &str,
        update: Option<Vec<u8>>,
        merged: bool,
        version: Version,
    ) -> Result<Edited, NotEdited> {
        let was_unsaved = self.unsaved_in(field);
        let entry = self.entries.get(field).cloned();
        let text = self.texts.get_mut(field).ok_or(NotEdited::Again)?;
        let unsaved = !text.is_saved();
        // one that is not saved any more is told anew
        let changed = update.is_some() || (unsaved && !was_unsaved);
        if update.is_none() && changed {
            text.becomes(&text.text(), version);
        }
        let entry = Entry {
            value: unsaved.then(|| Json::String(text.text())),
            version: entry.filter(|_| !changed).map_or(version, |entry| entry.version),
            kind: LONG.to_string(),
        };
        let update = update.unwrap_or_default();
        self.changes += update.len();
        self.clock = self.clock.max(entry.version.clock);
        let edited = Edited {
            entry: entry.clone(),
            text: text.text(),
            changed,
            saved: was_unsaved && !unsaved,
            merged,
            update,
            seed: text.seed(),
            began: text.began(),
            news: text.news(),
        };
        self.entries.insert(field.to_string(), entry);
        Ok(edited)
    }

    /// The text of a longer one, saved or not.
    #[must_use]
    pub fn text(&self, field: &str) -> Option<String> {
        self.texts.get(field).map(LongText::text)
    }

    fn unsaved_in(&self, field: &str) -> bool {
        self.entries.get(field).is_some_and(|entry| entry.value.is_some())
    }

    /// The version of a longer text that took in what another member made at `heard`.
    fn stepped(&self, field: &str, heard: Version) -> Version {
        match self.entries.get(field).map(|entry| entry.version) {
            Some(own) if (own.clock, own.member) >= (heard.clock, heard.member) => Version {
                step: own.step + 1,
                ..own
            },
            _ => Version { step: 0, ..heard },
        }
    }

    /// Take an edit another member made ([`Edited`]), at its `version` there; `from` when the text began with it, and what
    /// that member learned of the pages' texts.
    pub fn hear_edit(
        &mut self,
        field: &str,
        version: Version,
        (seed, from): (u64, Option<&str>),
        update: &[u8],
        news: &Json,
    ) -> Heard {
        let own = self.entries.get(field).map(|entry| entry.version);
        if self.changes + update.len() > MAX_CHANGES * 2 {
            return Heard::Old;
        }
        let stepped = self.stepped(field, version);
        let unsaved = self.unsaved_in(field);
        match (self.texts.remove(field), from) {
            (Some(text), _) if text.seed() == seed || unsaved => drop(self.texts.insert(field.to_string(), text)),
            (Some(text), Some(from)) => {
                let text = text.anew(from, false, stepped);
                self.texts.insert(field.to_string(), text);
            }
            (None, Some(from)) => drop(
                self.texts
                    .insert(field.to_string(), LongText::new(from, false, stepped)),
            ),
            (text, None) => {
                self.texts.extend(text.map(|text| (field.to_string(), text)));
                return Heard::Ask;
            }
        }
        let Some(text) = self.texts.get_mut(field) else {
            return Heard::Ask;
        };
        if text.seed() != seed {
            return if own.is_none_or(|own| own < version) {
                Heard::Ask
            } else {
                Heard::Old
            };
        }
        // one that builds on an edit that did not arrive waits for the whole text
        if !update.is_empty() && text.merge(update, stepped) != Some(true) {
            return Heard::Ask;
        }
        // they were told
        text.began();
        text.learn(news);
        self.changes += update.len();
        self.clock = self.clock.max(version.clock);
        Heard::Taken(self.heard(field, stepped))
    }

    /// The entry of a longer text that another member's change came into.
    fn heard(&mut self, field: &str, version: Version) -> Entry {
        let text = self.texts.get(field).filter(|text| !text.is_saved());
        let entry = Entry {
            value: text.map(|text| Json::String(text.text())),
            version,
            kind: LONG.to_string(),
        };
        self.entries.insert(field.to_string(), entry.clone());
        entry
    }

    /// `version` of a field as another member saved it, to compare with those here. Of a longer text the one it has here, when
    /// the record has all of that.
    #[must_use]
    pub fn saved_elsewhere(&self, field: &str, version: Version) -> Option<Version> {
        let Some(text) = self.texts.get(field) else {
            return Some(version);
        };
        let entry = self.entries.get(field).filter(|_| text.is_saved())?;
        Some(entry.version)
    }

    /// The whole document of a longer text, for another member: what it began with, and what is known of the pages' texts.
    #[must_use]
    pub fn document(&self, field: &str) -> Option<(u64, Vec<u8>, Json)> {
        let text = self.texts.get(field)?;
        Some((text.seed(), text.state(), text.known()))
    }

    /// Take the whole document of a longer text another member has, whose entry there is `entry`. None when nothing of it is
    /// new here.
    pub fn take_document(
        &mut self,
        field: &str,
        entry: &Entry,
        (seed, state, known): (u64, &[u8], &Json),
    ) -> Option<Entry> {
        let stepped = self.stepped(field, entry.version);
        let later = stepped.step == 0;
        let before = self.texts.get(field).map(LongText::text);
        if self.changes + state.len() > MAX_CHANGES * 2 {
            return None;
        }
        match self.texts.get_mut(field) {
            Some(text) if text.seed() == seed => {
                text.merge(state, stepped)?;
                text.learn(known);
            }
            _ if later => {
                let text = LongText::of_state(seed, state, known, stepped)?;
                self.texts.insert(field.to_string(), text);
            }
            _ => return None,
        }
        if !later && before == self.text(field) {
            return None;
        }
        self.changes += state.len();
        self.clock = self.clock.max(stepped.clock);
        Some(self.heard(field, stepped))
    }

    /// Set a field. None when the draft would hold too much.
    pub fn set(&mut self, field: &str, value: Json, kind: &str) -> Option<Version> {
        let version = self.next();
        let entry = Entry {
            value: Some(value),
            version,
            kind: kind.to_string(),
        };
        self.take(field, entry).then_some(version)
    }

    /// Take what another member set or saved. False when it is older than what is here, or the draft would hold too much.
    pub fn take(&mut self, field: &str, entry: Entry) -> bool {
        if self
            .entries
            .get(field)
            .is_some_and(|held| held.version >= entry.version)
        {
            return false;
        }
        let held = self.size_without(field);
        if held + entry.value.as_ref().map_or(0, size) > MAX_DRAFT {
            return false;
        }
        self.clock = self.clock.max(entry.version.clock);
        self.entries.insert(field.to_string(), entry);
        true
    }

    /// The fields in `saved` were saved as they were at those versions. Answers those that hold nothing unsaved now: a
    /// later value of a field stays.
    pub fn saved(&mut self, saved: &[(String, Version)]) -> Vec<String> {
        let mut done = Vec::new();
        for (field, version) in saved {
            // of a longer text the record says that
            let is_saved = self.texts.get(field).map(LongText::is_saved);
            if let Some(entry) = self.entries.get_mut(field) {
                if entry.value.is_some() && is_saved.unwrap_or(entry.version <= *version) {
                    entry.value = None;
                    done.push(field.clone());
                }
            }
        }
        done
    }

    /// Everything known of the fields, those saved too.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries.iter().map(|(field, entry)| (field.as_str(), entry))
    }

    /// The unsaved values.
    pub fn unsaved(&self) -> impl Iterator<Item = (&str, &Json, &Entry)> {
        self.entries()
            .filter_map(|(field, entry)| Some((field, entry.value.as_ref()?, entry)))
    }
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
