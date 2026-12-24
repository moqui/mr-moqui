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
//! make a third number. Each change has a version, so a save takes away what it saved and nothing typed after it, and
//! the members of a cluster that each keep the draft come to the same values whatever order they hear them in.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde_json::Value as Json;

/// The bytes of one value, as JSON.
pub const MAX_VALUE: usize = 64 * 1024;
/// The bytes of a draft's values together.
pub const MAX_DRAFT: usize = 512 * 1024;
/// The items of a value that is a list.
const MAX_ITEMS: usize = 1_000;

/// When a value was set: later by the clock, and of two set at one time the one of the higher member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub clock: u64,
    pub member: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}-{}", self.clock, self.member)
    }
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let (clock, member) = text.split_once('-').ok_or(())?;
        Ok(Self {
            clock: clock.parse().map_err(|_| ())?,
            member: member.parse().map_err(|_| ())?,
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
        }
    }

    /// Set a field. None when the draft would hold too much.
    pub fn set(&mut self, field: &str, value: Json, kind: &str) -> Option<Version> {
        let version = Version {
            clock: self.clock + 1,
            member: self.member,
        };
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
        let others = self.entries.iter().filter(|(name, _)| *name != field);
        let held: usize = others.filter_map(|(_, held)| held.value.as_ref()).map(size).sum();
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
