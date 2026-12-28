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

//! Grading a surface change (docs/tools/Dev-AIDE.md, "The surface lock"): each fact of the old and the new file of one kind is the same, a
//! minor change (an addition that breaks no caller, which needs a reason) or a significant one (which needs the
//! owner's approval). A fact is told by its key ([`super::fact::parse`]): one only in the new file was added, one
//! only in the old was removed, and one in both with other attributes was changed. A rename is a removal and an
//! addition, so it is significant.

use std::collections::BTreeMap;

use super::fact::parse;

/// How much a change matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Same,
    Minor,
    Significant,
}

impl Grade {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Minor => "minor",
            Self::Significant => "significant",
        }
    }
}

/// What happened to a fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Removed,
    Changed,
}

/// One changed fact and its grade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graded {
    /// The surface file: `entities.txt`, `services.txt`, ...
    pub file: String,
    pub key: String,
    pub change: Change,
    pub grade: Grade,
    pub old: Option<String>,
    pub new: Option<String>,
}

impl Graded {
    /// One line for a report: `significant removed services.txt service a.B.do#It in x type=String`.
    #[must_use]
    pub fn line(&self) -> String {
        let change = match self.change {
            Change::Added => "added",
            Change::Removed => "removed",
            Change::Changed => "changed",
        };
        let shown = match (&self.old, &self.new) {
            (Some(old), Some(new)) => format!("{old} -> {new}"),
            (Some(line), None) | (None, Some(line)) => line.clone(),
            (None, None) => self.key.clone(),
        };
        format!("{} {change} {} {shown}", self.grade.name(), self.file)
    }
}

fn facts(text: &str) -> BTreeMap<String, (String, BTreeMap<String, String>)> {
    let mut out = BTreeMap::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let parsed = parse(line);
        out.entry(parsed.key).or_insert((line.to_string(), parsed.attributes));
    }
    out
}

fn yes(attributes: &BTreeMap<String, String>, name: &str) -> bool {
    attributes.get(name).is_some_and(|value| value == "Y")
}

/// The grade of an added fact of `file` (B4.2): an addition is minor, but for a required in parameter, a pk field, a
/// not-null field and anything in `authz.txt`.
fn added(file: &str, key: &str, attributes: &BTreeMap<String, String>) -> Grade {
    if file == "authz.txt" {
        return Grade::Significant;
    }
    let words: Vec<&str> = key.split(' ').collect();
    let required_in = words.first() == Some(&"service")
        && words.get(2) == Some(&"in")
        && yes(attributes, "required")
        && !attributes.contains_key("default");
    let strict_field = words.first() == Some(&"entity")
        && words.get(2) == Some(&"field")
        && (yes(attributes, "pk") || yes(attributes, "not-null"));
    if required_in || strict_field {
        Grade::Significant
    } else {
        Grade::Minor
    }
}

/// The attributes that may go from the old value to the new one and break no caller: a required parameter made
/// optional, a not-null field made nullable.
fn relaxed(name: &str, old: Option<&String>, new: Option<&String>) -> bool {
    matches!(
        (name, old.map(String::as_str), new.map(String::as_str)),
        ("required" | "not-null", Some("Y"), Some("N") | None)
    )
}

/// The grade of a fact of `file` whose attributes changed: significant, but when each change only relaxes it.
fn changed(file: &str, old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Grade {
    if file == "authz.txt" {
        return Grade::Significant;
    }
    let mut names: Vec<&String> = old.keys().chain(new.keys()).collect();
    names.sort();
    names.dedup();
    let all_relaxed = names
        .iter()
        .filter(|name| old.get(**name) != new.get(**name))
        .all(|name| relaxed(name, old.get(*name), new.get(*name)));
    if all_relaxed {
        Grade::Minor
    } else {
        Grade::Significant
    }
}

/// Grade every fact that differs between the `old` and `new` text of surface file `file`, by key.
#[must_use]
pub fn grade(file: &str, old: &str, new: &str) -> Vec<Graded> {
    let (old, new) = (facts(old), facts(new));
    let mut out = Vec::new();
    for (key, (line, attributes)) in &new {
        match old.get(key) {
            None => out.push(Graded {
                file: file.to_string(),
                key: key.clone(),
                change: Change::Added,
                grade: added(file, key, attributes),
                old: None,
                new: Some(line.clone()),
            }),
            Some((old_line, old_attributes)) if old_attributes != attributes => out.push(Graded {
                file: file.to_string(),
                key: key.clone(),
                change: Change::Changed,
                grade: changed(file, old_attributes, attributes),
                old: Some(old_line.clone()),
                new: Some(line.clone()),
            }),
            Some(_) => {}
        }
    }
    for (key, (line, _)) in &old {
        if !new.contains_key(key) {
            out.push(Graded {
                file: file.to_string(),
                key: key.clone(),
                change: Change::Removed,
                grade: Grade::Significant,
                old: Some(line.clone()),
                new: None,
            });
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The grade of a whole change: its most significant fact's, `Same` when nothing changed.
#[must_use]
pub fn overall(graded: &[Graded]) -> Grade {
    graded.iter().map(|fact| fact.grade).max().unwrap_or(Grade::Same)
}

#[cfg(test)]
#[path = "grade_tests.rs"]
mod tests;
