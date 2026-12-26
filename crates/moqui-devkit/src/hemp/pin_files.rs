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

//! The pins of the files of the sets loaded, for the command line (plans/Dev-HEMP.md §3.5): `moqui check --hemp --pin`
//! gives each link that has none its pin ([`missing`]), and `--repin` confirms the links of a design, an analysis, a
//! scenario or a review that changed since, or every one to an activity ([`changed_of`]). Both are read from the memory
//! index and written by [`write_plan`]: each file once, the pins alone, and none of a component the caller may not write.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use moqui_lib::error::Error;
use moqui_lib::xml_edit;

use super::pin::is_changed;
use super::{pinned, registry};
use crate::index::hemp::pin_of;
use crate::index::{exact_ids, ArtifactRow, MemoryIndex, RefRow};

/// A pin to write on a link: where the link is, the pin, and the references of its item and its activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinWrite {
    pub line: u32,
    pub column: u32,
    pub pin: String,
    pub from: String,
    pub to: String,
}

/// The pins to write in one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePins {
    pub component: String,
    pub pins: Vec<PinWrite>,
}

/// The pins to write, by the file's path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinPlan {
    pub files: BTreeMap<String, FilePins>,
    /// The links with no pin that get none: they name no activity that is there.
    pub no_activity: usize,
}

impl PinPlan {
    /// The pins of every file.
    #[must_use]
    pub fn count(&self) -> usize {
        self.files.values().map(|file| file.pins.len()).sum()
    }

    /// The pins of `other` too, each once.
    pub fn merge(&mut self, other: Self) {
        for (path, file) in other.files {
            let into = self.files.entry(path).or_default();
            into.component = file.component;
            for pin in file.pins {
                if !into.pins.contains(&pin) {
                    into.pins.push(pin);
                }
            }
        }
        self.no_activity += other.no_activity;
    }

    fn add(&mut self, path: &str, row: &RefRow, from: &ArtifactRow, to: &ArtifactRow, pin: &str) {
        let file = self.files.entry(path.to_string()).or_default();
        file.component.clone_from(&from.component);
        file.pins.push(PinWrite {
            line: row.line,
            column: row.column,
            pin: pin.to_string(),
            from: from.name.clone(),
            to: to.name.clone(),
        });
    }
}

/// The artifacts of the index by id.
fn by_id(index: &MemoryIndex) -> HashMap<&str, &ArtifactRow> {
    index
        .artifacts
        .iter()
        .map(|artifact| (artifact.id.as_str(), artifact))
        .collect()
}

/// The pins of the links of the sets of `components` that have none, each of what its activity says now.
#[must_use]
pub fn missing(index: &MemoryIndex, components: &[String]) -> PinPlan {
    let artifacts = by_id(index);
    let mut plan = PinPlan::default();
    for (path, row) in &index.refs {
        if row.pin.is_some() || !registry::is_pinned(&row.ref_type) {
            continue;
        }
        let Some(from) = artifacts
            .get(row.from.as_str())
            .filter(|from| components.contains(&from.component))
        else {
            continue;
        };
        let to = row.to_id.as_deref().and_then(|id| artifacts.get(id));
        match to.and_then(|to| Some((to, pin_of(to)?))) {
            Some((to, pin)) => plan.add(path, row, from, to, pin),
            None => plan.no_activity += 1,
        }
    }
    plan
}

/// The new pins of the links that changed since and that `reference` confirms: of an activity, every link to it in the
/// sets of the index; of any other HEMP item or file, its own and those of the items in it. A link with no pin is not
/// among them: it is not known to have changed.
///
/// # Errors
///
/// Returns an error when `reference` names nothing in the index, or a story, whose activities are confirmed each.
pub fn changed_of(index: &MemoryIndex, reference: &str) -> Result<PinPlan, Error> {
    let artifacts = by_id(index);
    let start = exact_ids(reference)
        .iter()
        .find_map(|id| artifacts.get(id.as_str()).copied())
        .filter(|artifact| crate::index::hemp::is_hemp_kind(&artifact.kind))
        .ok_or_else(|| {
            Error::new(format!(
                "{reference} names no HEMP item: give its reference with its component \
                 (my-site:outline/Pack#e3m9, my-site:story/FulfilOrder#a7k2)"
            ))
        })?;
    if start.kind == "story" {
        return Err(Error::new(format!(
            "{reference} is a story: name one of its activities ({reference}#...), or the design to confirm"
        )));
    }
    // a file's artifacts are in file order, so a parent is before its children
    let mut own: HashSet<&str> = HashSet::from([start.id.as_str()]);
    if start.kind != "activity" {
        for artifact in &index.artifacts {
            if artifact.parent.as_deref().is_some_and(|parent| own.contains(parent)) {
                own.insert(&artifact.id);
            }
        }
    }
    let mut plan = PinPlan::default();
    for (path, row) in &index.refs {
        if row.pin.is_none() || !registry::is_pinned(&row.ref_type) {
            continue;
        }
        let near = if start.kind == "activity" {
            row.to_id.as_deref()
        } else {
            Some(row.from.as_str())
        };
        if !near.is_some_and(|id| own.contains(id)) {
            continue;
        }
        let from = artifacts.get(row.from.as_str());
        let to = row.to_id.as_deref().and_then(|id| artifacts.get(id));
        if let (Some(from), Some((to, pin))) = (from, to.and_then(|to| Some((to, pin_of(to)?)))) {
            if is_changed(row.pin.as_deref(), Some(pin)) {
                plan.add(path, row, from, to, pin);
            }
        }
    }
    Ok(plan)
}

/// What [`write_plan`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinReport {
    /// Each file written, with its pins.
    pub written: Vec<(String, FilePins)>,
    /// The components not written because they are read only, with how many links of each were to be pinned.
    pub read_only: BTreeMap<String, usize>,
    /// The files that were not written, each with why: the others are.
    pub failed: Vec<(String, String)>,
}

/// Write `plan`: each file once, its pins alone; none of a component that is not `writable`.
#[must_use]
pub fn write_plan(plan: &PinPlan, writable: &dyn Fn(&str) -> bool) -> PinReport {
    let mut report = PinReport::default();
    for (path, file) in &plan.files {
        if !writable(&file.component) {
            *report.read_only.entry(file.component.clone()).or_default() += file.pins.len();
            continue;
        }
        match write_file(Path::new(path), file) {
            Ok(()) => report.written.push((path.clone(), file.clone())),
            Err(err) => report.failed.push((path.clone(), err.to_string())),
        }
    }
    report
}

/// `text`, a HEMP file as the index read it, with the pins of `file` written.
///
/// # Errors
///
/// Returns an error when the text does not parse, or has no link to its activity where one of the pins goes (the file
/// changed since it was read).
pub fn pinned_text(text: &str, file: &FilePins) -> Result<String, Error> {
    let links = pinned::links_of(&xml_edit::outline(text)?, &file.component);
    let mut pins = Vec::with_capacity(file.pins.len());
    for pin in &file.pins {
        let link = links
            .iter()
            .find(|link| (link.line, link.column) == (pin.line as usize, pin.column as usize))
            .ok_or_else(|| {
                Error::new(format!(
                    "no link of {} at line {}: the file changed",
                    pin.from, pin.line
                ))
            })?;
        pins.push((link.path.clone(), pin.pin.clone()));
    }
    pinned::write(text, &pins)
}

fn write_file(path: &Path, file: &FilePins) -> Result<(), Error> {
    let failed = |err: std::io::Error| Error::new(err.to_string());
    let text = std::fs::read_to_string(path).map_err(failed)?;
    crate::deploy::conf_edit::write_replacing(path, &pinned_text(&text, file)?).map_err(failed)
}

#[cfg(test)]
#[path = "pin_files_tests.rs"]
mod tests;
