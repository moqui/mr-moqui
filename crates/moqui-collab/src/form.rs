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
//! make a third number. In a longer text ([`LONG`]) what each typed is kept ([`Draft::edit`]). Each change has a version, so a save takes away what it saved and nothing typed after it, and
//! the members of a cluster that each keep the draft come to the same values whatever order they hear them in.

mod long;

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde_json::Value as Json;

use long::LongText;
pub use moqui_lib::text_edit::Edit;

/// The kind of a field with a longer text, several people's changes of which are merged.
pub const LONG: &str = "long";
/// The bytes of one value, as JSON.
pub const MAX_VALUE: usize = 64 * 1024;
/// The bytes of a draft's values together.
pub const MAX_DRAFT: usize = 512 * 1024;
/// The bytes the changes of a draft's longer texts take in all, which their documents hold on to.
const MAX_CHANGES: usize = 4 * 1024 * 1024;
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

impl Version {
    /// As another member knows it, who has steps of its own.
    #[must_use]
    pub fn elsewhere(self) -> Self {
        Self { step: u32::MAX, ..self }
    }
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
}

/// A change of a longer text that was made.
#[derive(Debug)]
pub struct Edited {
    pub entry: Entry,
    /// The text is not only the page's with its change: others changed it since.
    pub merged: bool,
    /// What the other members of a cluster are sent: the change, and what the text began with, of which the first of them
    /// is told in full.
    pub update: Vec<u8>,
    pub seed: u64,
    pub began: bool,
}

/// What the text is that a change was made in, when it is none the draft had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeIn {
    /// What the record has now.
    Record,
    /// What the record had, as far as the page knows, which may be older.
    Old,
    /// What the change that was sent just before made of it, which is not answered yet.
    Sent,
}

/// What came of an edit of a longer text that is not made.
#[derive(Debug, PartialEq, Eq)]
pub enum NotEdited {
    /// It would hold too much, or is no edit of the text.
    Refused,
    /// The text it was made in is not known: it is to be made again in the one there is.
    Unknown,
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

    /// Change a longer text: `edits`, the last in the text first, were made in the version `base` of it, or in the text
    /// `from`, which the page was made with and the record has now.
    ///
    /// # Errors
    ///
    /// An edit that is not made, and why.
    pub fn edit(
        &mut self,
        field: &str,
        edits: Vec<Edit>,
        base: Option<Version>,
        from: Option<&str>,
    ) -> Result<Edited, NotEdited> {
        self.edit_of(field, edits, (base, from), MadeIn::Record)
    }

    /// The same of a page that may have been read before the record was changed, or that says what it sent before.
    ///
    /// # Errors
    ///
    /// An edit that is not made, and why.
    pub fn edit_of(
        &mut self,
        field: &str,
        edits: Vec<Edit>,
        (base, from): (Option<Version>, Option<&str>),
        made_in: MadeIn,
    ) -> Result<Edited, NotEdited> {
        let old = made_in == MadeIn::Old;
        // with nothing unsaved in it, a text that is not what the record has now is an old one: it was saved since
        let unsaved = self.unsaved_in(field);
        let held = self.texts.get(field);
        if old && !unsaved && held.is_some_and(|text| !text.knows(base, from)) {
            return Err(NotEdited::Unknown);
        }
        let is_now =
            |text: &&LongText| unsaved || from.is_none_or(|from| made_in != MadeIn::Record || text.text() == from);
        let held = held.filter(is_now);
        let began = held.is_none();
        let held = held.map_or_else(|| from.unwrap_or_default().len(), |text| text.text().len());
        let bytes = |edit: &Edit| {
            let chars = char::decode_utf16(edit.put.iter().copied());
            chars.map(|ch| ch.map_or(3, char::len_utf8)).sum::<usize>()
        };
        let put = edits.iter().map(bytes).sum::<usize>();
        if put > 0
            && (held + put > MAX_VALUE
                || self.size_without(field) + held + put > MAX_DRAFT
                || self.changes + put > MAX_CHANGES)
        {
            return Err(NotEdited::Refused);
        }
        let version = self.next();
        let mut before = None;
        if began {
            let begins = from.ok_or(NotEdited::Unknown)?;
            before = self.begin(field, begins);
        }
        let text = self.texts.get_mut(field).ok_or(NotEdited::Unknown)?;
        let Some((update, merged)) = text.edit(edits, base, from, made_in, version) else {
            if began {
                self.texts.remove(field);
                self.texts.extend(before.map(|text| (field.to_string(), text)));
            }
            return Err(NotEdited::Unknown);
        };
        let entry = Entry {
            value: Some(Json::String(text.text())),
            version,
            kind: LONG.to_string(),
        };
        let seed = text.seed();
        self.changes += update.len();
        self.clock = version.clock;
        self.entries.insert(field.to_string(), entry.clone());
        Ok(Edited {
            entry,
            merged,
            update,
            seed,
            began,
        })
    }

    /// The record has the longer text `record` now, which was saved by one who did not edit it with the others: what they
    /// changed is put in the draft, once, however many tell of it. None when that is nothing.
    pub fn of_record(&mut self, field: &str, record: &str) -> Option<Edited> {
        if !self.unsaved_in(field) {
            return None;
        }
        let now = self.entries.get(field)?.version;
        let text = self.texts.get_mut(field)?;
        let (was, edits) = (text.record(), text.of_record(record));
        let edits = Some(edits).filter(|edits| !edits.is_empty())?;
        let edited = self.edit(field, edits, Some(now), None).ok();
        // too much for the draft: it is still to be put there when there is room
        if let Some(text) = self.texts.get_mut(field).filter(|_| edited.is_none()) {
            text.stands_on(was);
        }
        edited
    }

    /// The record has the longer text `record` now, which one who edits it with the others saved: nothing of it is put in the
    /// draft, which has it from them.
    pub fn is_record(&mut self, field: &str, record: &str) {
        if let Some(text) = self.texts.get_mut(field) {
            text.is_record(record);
        }
    }

    fn unsaved_in(&self, field: &str) -> bool {
        self.entries.get(field).is_some_and(|entry| entry.value.is_some())
    }

    /// Hold the longer text `field` as it is in the record, `from`. Answers the one held before.
    fn begin(&mut self, field: &str, from: &str) -> Option<LongText> {
        // a version of the one held before is none of this, unless it had this text
        let entry = self.entries.get(field);
        let entry = entry.filter(|entry| entry.value.as_ref().and_then(Json::as_str) == Some(from));
        let version = entry.map(|entry| entry.version).unwrap_or_default();
        self.texts.insert(field.to_string(), LongText::new(from, version))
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

    /// Take an edit another member made ([`Edited`]), at its `version` there; `from` when the text began with it.
    pub fn hear_edit(&mut self, field: &str, version: Version, seed: u64, from: Option<&str>, update: &[u8]) -> Heard {
        let own = self.entries.get(field).map(|entry| entry.version);
        if self.changes + update.len() > MAX_CHANGES * 2 {
            return Heard::Old;
        }
        let other = |text: &LongText| text.seed() != seed && !self.unsaved_in(field);
        if self.texts.get(field).is_none_or(other) {
            let Some(from) = from else { return Heard::Ask };
            self.begin(field, from);
        }
        let stepped = self.stepped(field, version);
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
        if text.merge(update, stepped) != Some(true) {
            return Heard::Ask;
        }
        let entry = Entry {
            value: Some(Json::String(text.text())),
            version: stepped,
            kind: LONG.to_string(),
        };
        self.changes += update.len();
        self.clock = self.clock.max(version.clock);
        self.entries.insert(field.to_string(), entry.clone());
        Heard::Taken(entry)
    }

    /// `version` of a field as another member saved it, to compare with those here: of a longer text without its steps.
    #[must_use]
    pub fn saved_elsewhere(&self, field: &str, version: Version) -> Version {
        if self.texts.contains_key(field) {
            version.elsewhere()
        } else {
            version
        }
    }

    /// The whole document of a longer text, for another member, and what it began with.
    #[must_use]
    pub fn document(&self, field: &str) -> Option<(u64, Vec<u8>)> {
        let text = self.texts.get(field)?;
        Some((text.seed(), text.state()))
    }

    /// Take the whole document of a longer text another member has, whose entry there is `entry`. None when nothing of it is
    /// new here.
    pub fn take_document(&mut self, field: &str, entry: &Entry, seed: u64, state: &[u8]) -> Option<Entry> {
        let own = self.entries.get(field).cloned();
        let stepped = self.stepped(field, entry.version);
        let later = stepped.step == 0;
        let before = self.texts.get(field).map(LongText::text);
        if self.changes + state.len() > MAX_CHANGES * 2 {
            return None;
        }
        match self.texts.get_mut(field) {
            Some(text) if text.seed() == seed => {
                text.merge(state, stepped)?;
            }
            _ if later => {
                let text = LongText::of_state(seed, state, stepped)?;
                self.texts.insert(field.to_string(), text);
            }
            _ => return None,
        }
        let now = self.texts.get(field)?.text();
        if !later && before.as_deref() == Some(now.as_str()) {
            return None;
        }
        // nothing unsaved is in it when there is none there, and none here that it lacks
        let saved = later
            && entry.value.is_none()
            && before.is_none_or(|before| before == now || own.is_none_or(|own| own.value.is_none()));
        let entry = Entry {
            value: (!saved).then_some(Json::String(now)),
            version: stepped,
            kind: LONG.to_string(),
        };
        self.changes += state.len();
        self.clock = self.clock.max(stepped.clock);
        self.entries.insert(field.to_string(), entry.clone());
        Some(entry)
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
            if let Some(text) = self.texts.get_mut(field) {
                text.saved(*version);
            }
            if let Some(entry) = self.entries.get_mut(field) {
                if entry.value.is_some() && entry.version <= *version {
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
