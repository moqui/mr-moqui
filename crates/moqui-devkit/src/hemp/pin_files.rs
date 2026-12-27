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

//! The pins of the files of the sets loaded, for the command line (plans/archive/Dev-HEMP.md §3.5): `moqui check --hemp
//! --pin` gives each link that has none its pin ([`missing`]), and `--repin` confirms the links of a design, an
//! analysis, a scenario or a review that changed since, or every one to an activity, and renews those that an actor's
//! rename alone changed ([`changed_of`]). They are read from the memory index and written by [`write_plan`]: each file
//! once, the pins alone, and none of a component the caller may not write.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use moqui_lib::error::Error;
use moqui_lib::xml_edit::{self, OutlineNode};

use super::pin::{is_changed, Said};
use super::{pinned, registry, Reference};
use crate::index::hemp::{aliases_of, pin_of};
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

/// The new pins of the links to the activities of the actor `actor` that only its rename changed: each link whose pin is
/// that of the activity's sentence as it is with one of the actor's earlier ids (its `was`). An earlier id that another
/// actor has now is not one of them: the activity may have been given from that actor to this one. A rename in Dev AIDE
/// renews them itself; this is for one that came with a pull or a merge.
///
/// # Errors
///
/// Returns an error when the actor has no earlier id that is its own, or a story does not read.
fn renamed_actor(index: &MemoryIndex, actor: &ArtifactRow) -> Result<PinPlan, Error> {
    let id_of = |reference: &str| Reference::parse(reference).and_then(|reference| reference.id);
    let artifacts = by_id(index);
    let there = |reference: &str| {
        exact_ids(reference)
            .iter()
            .any(|id| artifacts.contains_key(id.as_str()))
    };
    let (taken, own): (Vec<&str>, Vec<&str>) = aliases_of(actor).into_iter().partition(|was| there(was));
    let was: Vec<String> = own.into_iter().filter_map(id_of).collect();
    let (Some(id), false) = (id_of(&actor.name), was.is_empty()) else {
        return Err(Error::new(if taken.is_empty() {
            format!("{} was not renamed: it has no was", actor.name)
        } else {
            format!(
                "{} is another actor now: confirm the activities or the designs instead",
                taken.join(", ")
            )
        }));
    };
    let mut stories = HashMap::new();
    // the pins each of its activities had with an earlier id
    let mut before: HashMap<&str, Vec<String>> = HashMap::new();
    for (path, row) in &index.refs {
        if row.ref_type != "hemp-actor" || row.to_id.as_deref() != Some(actor.id.as_str()) {
            continue;
        }
        if !stories.contains_key(path) {
            let text = std::fs::read_to_string(path).map_err(|err| Error::new(format!("{path}: {err}")))?;
            stories.insert(path, xml_edit::outline(&text)?);
        }
        let activity = artifacts.get(row.from.as_str()).and_then(|from| id_of(&from.name));
        let node = activity.and_then(|activity| activity_node(&stories[path], &activity));
        let Some(said) = node.map(Said::of_outline) else {
            continue;
        };
        let pins = was.iter().map(|was| {
            let with = |named: &String| if *named == id { was.clone() } else { named.clone() };
            Said {
                actors: said.actors.iter().map(with).collect(),
                ..said.clone()
            }
            .pin()
        });
        before.entry(row.from.as_str()).or_default().extend(pins);
    }
    let mut plan = PinPlan::default();
    for (path, row) in &index.refs {
        let (Some(pin), Some(to)) = (&row.pin, row.to_id.as_deref()) else {
            continue;
        };
        if !registry::is_pinned(&row.ref_type) || !before.get(to).is_some_and(|pins| pins.contains(pin)) {
            continue;
        }
        let from = artifacts.get(row.from.as_str());
        if let (Some(from), Some((to, now))) = (from, artifacts.get(to).and_then(|to| Some((to, pin_of(to)?)))) {
            if is_changed(Some(pin), Some(now)) {
                plan.add(path, row, from, to, now);
            }
        }
    }
    Ok(plan)
}

/// The activity `id` under `node`.
fn activity_node<'a>(node: &'a OutlineNode, id: &str) -> Option<&'a OutlineNode> {
    if node.name == "activity" && node.attr("id") == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|child| activity_node(child, id))
}

/// The new pins of the links that changed since and that `reference` confirms: of an activity, every link to it in the
/// sets of the index; of an actor, those to its activities that its rename alone changed ([`renamed_actor`]); of any
/// other HEMP item or file, its own and those of the items in it. A link with no pin is not among them: it is not known
/// to have changed.
///
/// # Errors
///
/// Returns an error when `reference` names nothing in the index, a story, whose activities are confirmed each, or an
/// actor that was not renamed or whose earlier id is another's now.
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
    if start.kind == "actor" {
        return renamed_actor(index, start);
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
