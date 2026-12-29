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
//! The pins of a change set's links to activities (plans/archive/Dev-HEMP.md §3.3, `moqui_devkit::hemp::pin`): what
//! [`super::changes::commit`] does with every HEMP file it writes, so no operation writes a pin itself. A link the
//! change adds gets the pin of what its activity says once the change set is written, whatever pin it was given; a link
//! that was there keeps what it had, with none it gets none ([`pinned::settle`]). An operation that renames or moves
//! ([`Remap`]) goes through [`super::changes::commit_moved`], which renews each pin that matched its activity before and
//! whose activity says something else only because of the rename ([`renew`]): in the files of the change set and in every
//! other of the sets in reach. A pin that did not match stays, so its link is still "changed since".
//!
//! An agent's proposed change set gets the pins of the links it adds before the user is asked ([`added`],
//! `agent::propose`), kept with the proposal as [`LinkPin`]s and written with it ([`with_pins`]): what is approved is
//! what is written.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use moqui_devkit::hemp::pin::Said;
use moqui_devkit::hemp::pinned::{self, Before, Known, PinAt};
use moqui_devkit::hemp::{registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::xml_edit::OutlineNode;
use serde::{Deserialize, Serialize};

use super::changes::FileChange;
use super::links::{remapped_actors, Remap};
use super::present::Present;
use super::{file_ref, find_id, find_set, hemp_files, names_in, outline_of, read_only_reason, scope, sets, Set};
use crate::workspace::Context;

/// A HEMP file of a root, by its component and its path under `hemp/` (`outline/Pack.xml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub root_id: String,
    pub relative: String,
    pub component: String,
    pub path: String,
}

/// The HEMP files as they are on disk, for the pins: the roots' ([`Roots`]), or a test's.
pub(crate) trait Texts {
    /// The HEMP file at `relative` of a root, `None` when it is no XML file of a set.
    fn place(&self, root_id: &str, relative: &str) -> Option<Place>;
    /// Its text, `None` when it is not there or does not read.
    fn read(&self, place: &Place) -> Option<String>;
    /// The file `path` of `component`, as a file of the root `root_id` reaches it.
    fn locate(&self, root_id: &str, component: &str, path: &str) -> Option<Place>;
    /// The story files that a file of the root `root_id` reaches.
    fn stories(&self, root_id: &str) -> Vec<Place>;
}

/// The roots' files.
pub(crate) struct Roots<'a> {
    context: &'a Context,
    sets: Vec<Set>,
    /// The sets in reach of a root's files, by root.
    reach: RefCell<HashMap<String, Rc<Vec<Set>>>>,
}

impl<'a> Roots<'a> {
    pub(crate) fn new(context: &'a Context) -> Self {
        Self {
            context,
            sets: sets(context),
            reach: RefCell::new(HashMap::new()),
        }
    }

    /// The sets a file of the root `root_id` reaches.
    fn reached(&self, root_id: &str) -> Rc<Vec<Set>> {
        let mut reach = self.reach.borrow_mut();
        let found = reach.entry(root_id.to_string()).or_insert_with(|| {
            Rc::new(match self.sets.iter().find(|set| set.root_id == root_id) {
                Some(of) => scope(self.context, of),
                // the first file of a set in a root that had none: what is loaded
                None => self
                    .sets
                    .iter()
                    .filter(|set| set.has_hemp && set.indexed)
                    .cloned()
                    .collect(),
            })
        });
        Rc::clone(found)
    }
}

/// Where a file of `set` is, for its path in the set's root; `None` for one not under its `hemp/`.
fn in_set(set: &Set, relative: &str) -> Option<Place> {
    let path = relative.strip_prefix(&set.relative(""))?.strip_prefix('/')?;
    registry::file_of_path(path)
        .filter(|file| file.extension == "xml")
        .map(|_| Place {
            root_id: set.root_id.clone(),
            relative: relative.to_string(),
            component: set.component.clone(),
            path: path.to_string(),
        })
}

impl Texts for Roots<'_> {
    fn place(&self, root_id: &str, relative: &str) -> Option<Place> {
        self.sets
            .iter()
            .filter(|set| set.root_id == root_id)
            .find_map(|set| in_set(set, relative))
            .or_else(|| {
                // the first file of a component that has no set yet
                let component = self.context.root(root_id).ok()?.component_of(relative)?;
                in_set(&find_set(self.context, &component.name, root_id).ok()?, relative)
            })
    }

    fn read(&self, place: &Place) -> Option<String> {
        super::read_relative(self.context, &place.root_id, &place.relative)
            .map_err(|err| tracing::error!("HEMP pins: {}: {err}", place.relative))
            .ok()
            .flatten()
            .map(|loaded| loaded.text)
    }

    fn locate(&self, root_id: &str, component: &str, path: &str) -> Option<Place> {
        self.reached(root_id)
            .iter()
            .find(|set| set.component == component)
            .and_then(|set| in_set(set, &set.relative(path)))
    }

    fn stories(&self, root_id: &str) -> Vec<Place> {
        self.reached(root_id)
            .iter()
            .flat_map(|set| {
                names_in(set, "story")
                    .into_iter()
                    .filter_map(|name| in_set(set, &set.relative(&format!("story/{name}.xml"))))
            })
            .collect()
    }
}

/// The live activities of a story's outline, each with its id and its element.
fn activities(outline: &OutlineNode) -> Vec<(&str, &OutlineNode)> {
    let mut found = Vec::new();
    let mut stack = vec![outline];
    while let Some(node) = stack.pop() {
        if node.name == "activity" && node.attr("removed") != Some("true") {
            found.extend(node.attr("id").map(|id| (id, node)));
        }
        stack.extend(node.children.iter());
    }
    found
}

/// The pin of what each live activity of a story's outline says, by id.
pub(crate) fn pins_of(outline: &OutlineNode) -> HashMap<String, String> {
    activities(outline)
        .into_iter()
        .map(|(id, node)| (id.to_string(), Said::of_outline(node).pin()))
        .collect()
}

/// Stories by root and file, `None` for one that is not there.
type Stories = HashMap<(String, String), Option<Rc<OutlineNode>>>;

/// The activities that say something else after a change set only because it renamed an actor: by the reference each has
/// after it, the pin before and the pin after.
type Renamed = HashMap<Reference, (String, String)>;

/// A change set before it is written, over the files on disk.
struct ChangeSet<'a> {
    texts: &'a dyn Texts,
    changes: &'a [FileChange],
    remap: &'a Remap,
    /// The stories read, as they are after the change set.
    stories: RefCell<Stories>,
    /// The earlier references of the stories and activities in reach of a root after the change set, by root: read once
    /// a link names nothing.
    present: RefCell<HashMap<String, Rc<Present>>>,
    /// The links with a pin that the change set takes out of an item or a file: each its activity, where that is after
    /// it, and its pin.
    taken: OnceCell<Vec<(Reference, String)>>,
}

impl<'a> ChangeSet<'a> {
    fn new(texts: &'a dyn Texts, changes: &'a [FileChange], remap: &'a Remap) -> Self {
        Self {
            texts,
            changes,
            remap,
            stories: RefCell::new(HashMap::new()),
            present: RefCell::new(HashMap::new()),
            taken: OnceCell::new(),
        }
    }

    fn change_of(&self, place: &Place) -> Option<&FileChange> {
        self.changes
            .iter()
            .find(|change| change.root_id == place.root_id && change.relative == place.relative)
    }

    /// The file a change writes as it was: the file itself, or the one that is moved to it; `None` for a new file.
    fn before(&self, change: &FileChange, place: &Place) -> Option<(Place, String)> {
        let from = if change.base_hash.is_some() {
            place.clone()
        } else {
            let moved = self
                .changes
                .iter()
                .find(|other| other.moved_to.as_deref() == Some(change.relative.as_str()))?;
            self.texts.place(&moved.root_id, &moved.relative)?
        };
        let text = self.texts.read(&from)?;
        Some((from, text))
    }

    /// The story at `place` after the change set.
    fn story(&self, place: &Place) -> Option<Rc<OutlineNode>> {
        let key = (place.root_id.clone(), place.relative.clone());
        if let Some(found) = self.stories.borrow().get(&key) {
            return found.clone();
        }
        let text = match self.change_of(place) {
            Some(change) => change.text.clone(),
            None => self.texts.read(place),
        };
        let found = text.and_then(|text| outline_of(&text).ok()).map(Rc::new);
        self.stories.borrow_mut().insert(key, found.clone());
        found
    }

    /// The story that `reference` (with its component) names or is in, after the change set, as a file of the root
    /// `root_id` reaches it.
    fn story_of(&self, root_id: &str, reference: &Reference) -> Option<Rc<OutlineNode>> {
        let path = format!("{}.xml", reference.path);
        let place = self.texts.locate(root_id, reference.component.as_deref()?, &path)?;
        self.story(&place)
    }

    /// Where the activity `reference` names is after the change set, also by an earlier reference ([`Present`]).
    fn present(&self, root_id: &str, reference: &Reference) -> Reference {
        let there = self
            .story_of(root_id, reference)
            .is_some_and(|story| reference.id.as_deref().is_some_and(|id| find_id(&story, id).is_some()));
        if there {
            return reference.clone();
        }
        let known = self.present.borrow().get(root_id).cloned();
        let present = known.unwrap_or_else(|| {
            let mut present = Present::default();
            let written = self.changes.iter().filter(|change| change.text.is_some());
            let written = written.filter_map(|change| self.texts.place(&change.root_id, &change.relative));
            for place in written
                .filter(|place| place.path.starts_with("story/"))
                .chain(self.texts.stories(root_id))
            {
                if let Some(story) = self.story(&place) {
                    present.add_outline(&from_of(&place, None), &story);
                }
            }
            let present = Rc::new(present);
            self.present
                .borrow_mut()
                .insert(root_id.to_string(), Rc::clone(&present));
            present
        });
        present
            .of(&reference.to_string())
            .and_then(Reference::parse)
            .unwrap_or_else(|| reference.clone())
    }

    /// The pin of what `activity` says after the change set, as a file of the root `root_id` reaches it.
    fn now(&self, root_id: &str, activity: &Reference) -> Option<String> {
        let activity = self.present(root_id, activity);
        let story = self.story_of(root_id, &activity)?;
        find_id(&story, activity.id.as_deref()?)
            .filter(|node| node.name == "activity" && node.attr("removed") != Some("true"))
            .map(|node| Said::of_outline(node).pin())
    }

    /// Where what `reference` names is after the renames of the change set.
    fn moved(&self, reference: &Reference) -> Reference {
        self.remap.map(reference).unwrap_or_else(|| reference.clone())
    }

    /// The links that the change set takes out of an item or a file ([`pinned::taken`]).
    fn taken(&self) -> &[(Reference, String)] {
        self.taken.get_or_init(|| {
            let mut found = Vec::new();
            for change in self.changes {
                // a file that is moved is compared with what it is written as
                let moved = change.moved_to.as_deref();
                if moved.is_some_and(|to| {
                    self.changes
                        .iter()
                        .any(|other| other.relative == to && other.text.is_some())
                }) {
                    continue;
                }
                let Some(place) = self.texts.place(&change.root_id, &change.relative) else {
                    continue;
                };
                let links = |text: &str, component: &str| {
                    outline_of(text)
                        .map(|outline| pinned::links_of(&outline, component))
                        .unwrap_or_default()
                };
                let mut before = self
                    .before(change, &place)
                    .map(|(from, text)| links(&text, &from.component))
                    .unwrap_or_default();
                for link in &mut before {
                    link.target = self.moved(&link.target);
                }
                let after = change.text.as_deref().map(|text| links(text, &place.component));
                let same = |was: &Reference, now: &Reference| {
                    was == now || self.present(&place.root_id, was) == self.present(&place.root_id, now)
                };
                let gone = pinned::taken(before, &after.unwrap_or_default(), &same);
                found.extend(gone.into_iter().filter_map(|link| Some((link.target, link.pin?))));
            }
            found
        })
    }

    /// Whether the change set takes a link to `activity` with the pin `pin` out of an item or a file: a link with that
    /// pin elsewhere, in a file of the root `root_id`, is that one with its item's new id or in its new place.
    fn had(&self, root_id: &str, activity: &Reference, pin: &str) -> bool {
        self.taken()
            .iter()
            .any(|(to, had)| had == pin && self.present(root_id, to) == self.present(root_id, activity))
    }

    /// The activities whose words the renames alone changed. One the change set also says anew is not one of them: its
    /// links are to be read again.
    fn renamed(&self) -> Renamed {
        let mut found = Renamed::new();
        if self.remap.is_empty() {
            return found;
        }
        for change in self.changes {
            let Some(place) = self
                .texts
                .place(&change.root_id, &change.relative)
                .filter(|place| change.text.is_some() && place.path.starts_with("story/"))
            else {
                continue;
            };
            let Some((from, text)) = self.before(change, &place) else {
                continue;
            };
            let Ok(outline) = outline_of(&text) else {
                continue;
            };
            for (id, node) in activities(&outline) {
                let was = Reference {
                    component: Some(from.component.clone()),
                    path: file_ref(&from.path).to_string(),
                    id: Some(id.to_string()),
                };
                let to = self.remap.map(&was).unwrap_or(was);
                let before = Said::of_outline(node);
                let actors = remapped_actors(node.attr("actors").unwrap_or_default(), &from.component, self.remap);
                let after = Said {
                    actors: Said::new(&actors, "", "").actors,
                    ..before.clone()
                };
                if before == after {
                    continue;
                }
                let after = after.pin();
                if self.now(&place.root_id, &to).as_ref() == Some(&after) {
                    found.insert(to, (before.pin(), after));
                }
            }
        }
        found
    }

    /// The pins the change of the file `place` writes in its new text; none for a file that does not parse, before or
    /// after, which is logged: an operation is not refused for its pins.
    fn settled(&self, change: &FileChange, place: &Place, renamed: &Renamed) -> Vec<PinAt> {
        let Some(after) = &change.text else {
            return Vec::new();
        };
        let before = self.before(change, place);
        let known = Known {
            moved: &|from| self.moved(from),
            present: &|to| self.present(&place.root_id, to),
            had: &|to, pin| self.had(&place.root_id, to, pin),
            now: &|to| self.now(&place.root_id, to),
            renewed: &|to, pin| {
                renamed
                    .get(&self.present(&place.root_id, to))
                    .filter(|(was, _)| was == pin)
                    .map(|(_, now)| now.clone())
            },
        };
        let before = before.as_ref().map(|(from, text)| Before {
            component: &from.component,
            text,
        });
        pinned::settle(before, after, &place.component, &known).unwrap_or_else(|err| {
            tracing::error!("HEMP pins: the links of {} got none: {err}", change.relative);
            Vec::new()
        })
    }

    /// The pins of every file of the change set, by the change's place in it.
    fn pins(&self) -> Vec<(usize, Place, Vec<PinAt>)> {
        let renamed = self.renamed();
        self.changes
            .iter()
            .enumerate()
            .filter_map(|(at, change)| {
                let place = self.texts.place(&change.root_id, &change.relative)?;
                let pins = self.settled(change, &place, &renamed);
                (!pins.is_empty()).then_some((at, place, pins))
            })
            .collect()
    }
}

// hemp: dev-aide:process/ChangeSetCommit
/// `changes` with the pins of their links written, for a change set that moves what `remap` says.
///
/// # Errors
///
/// Returns an error when a pin cannot be written in a file's text.
pub(crate) fn settle(texts: &dyn Texts, changes: &mut [FileChange], remap: &Remap) -> Result<(), LibError> {
    let found = ChangeSet::new(texts, changes, remap).pins();
    for (at, _, pins) in found {
        if let Some(text) = &mut changes[at].text {
            *text = pinned::write(text, &pins)?;
        }
    }
    Ok(())
}

/// A file outside a change set with links whose pins a rename renews.
pub(crate) struct Renewal {
    pub place: Place,
    pub pins: Vec<PinAt>,
}

/// The files of `reach` not in `changes` with a pin the renames of `remap` renew ([`ChangeSet::renamed`]).
pub(crate) fn renewals(texts: &dyn Texts, changes: &[FileChange], remap: &Remap, reach: &[Place]) -> Vec<Renewal> {
    let set = ChangeSet::new(texts, changes, remap);
    let renamed = set.renamed();
    if renamed.is_empty() {
        return Vec::new();
    }
    let before: BTreeSet<&str> = renamed.values().map(|(was, _)| was.as_str()).collect();
    let mut found = Vec::new();
    for place in reach.iter().filter(|place| set.change_of(place).is_none()) {
        let Some(text) = texts
            .read(place)
            .filter(|text| before.iter().any(|pin| text.contains(pin)))
        else {
            continue;
        };
        let Ok(outline) = outline_of(&text) else {
            continue;
        };
        let pins: Vec<PinAt> = pinned::links_of(&outline, &place.component)
            .into_iter()
            .filter_map(|link| {
                let (was, now) = renamed.get(&set.present(&place.root_id, &link.target))?;
                (link.pin.as_ref() == Some(was)).then(|| (link.path, now.clone()))
            })
            .collect();
        if !pins.is_empty() {
            found.push(Renewal {
                place: place.clone(),
                pins,
            });
        }
    }
    found
}

/// The changes that renew the pins of the files in reach of `of` that `changes`, a change set that moves what `remap`
/// says, does not write itself; a file the user may not write is named in `skipped`, and its links are "changed since".
///
/// # Errors
///
/// Returns an error when a file is not there any more or a pin cannot be written.
pub(crate) fn renew(
    context: &Context,
    of: &Set,
    changes: &[FileChange],
    remap: &Remap,
    skipped: &mut Vec<String>,
) -> Result<Vec<FileChange>, LibError> {
    if remap.is_empty() {
        return Ok(Vec::new());
    }
    let texts = Roots::new(context);
    let sets = scope(context, of);
    let reach: Vec<Place> = sets
        .iter()
        .flat_map(|set| {
            hemp_files(set)
                .into_iter()
                .filter_map(|path| in_set(set, &set.relative(&path)))
        })
        .collect();
    let mut found = Vec::new();
    for renewal in renewals(&texts, changes, remap, &reach) {
        let Place {
            root_id,
            relative,
            component,
            ..
        } = &renewal.place;
        let writable = sets
            .iter()
            .find(|set| set.root_id == *root_id && set.component == *component)
            .is_some_and(|set| read_only_reason(context, set).is_none());
        if !writable {
            skipped.push(format!("{component}:{relative}: read only"));
            continue;
        }
        let loaded = super::read_relative(context, root_id, relative)?
            .ok_or_else(|| LibError::new(format!("{relative} is not there any more")))?;
        let text = pinned::write(&loaded.text, &renewal.pins)?;
        found.push(FileChange::update(root_id, relative, &loaded.hash, text));
    }
    Ok(found)
}

/// A pin of a link, by what the link is and not by its place in the text: the item it is from (with its component), its
/// type and the activity it names (with its component).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPin {
    pub from: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub to: String,
    /// The pin it was written with, which this one takes the place of; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub was: String,
    /// Empty to take off the pin it was written with: there is no such activity.
    pub pin: String,
}

/// The pins that `changes` would get, by the change's place in it: for a change set that is written later, by
/// [`with_pins`].
pub(crate) fn added(texts: &dyn Texts, changes: &[FileChange]) -> Vec<(usize, Vec<LinkPin>)> {
    let remap = Remap::default();
    let set = ChangeSet::new(texts, changes, &remap);
    let mut found = Vec::new();
    for (at, place, pins) in set.pins() {
        let Some(outline) = changes[at].text.as_deref().and_then(|text| outline_of(text).ok()) else {
            continue;
        };
        let links = pinned::links_of(&outline, &place.component);
        let pins: Vec<LinkPin> = pins
            .into_iter()
            .filter_map(|(path, pin)| {
                let link = links.iter().find(|link| link.path == path)?;
                Some(LinkPin {
                    from: from_of(&place, link.item.as_deref()).to_string(),
                    kind: link.name.to_string(),
                    to: link.target.to_string(),
                    was: link.pin.clone().unwrap_or_default(),
                    pin,
                })
            })
            .collect();
        if !pins.is_empty() {
            found.push((at, pins));
        }
    }
    found
}

/// The reference of the item `item` (`None`: the file) of the file `place`, with its component.
pub(crate) fn from_of(place: &Place, item: Option<&str>) -> Reference {
    Reference {
        component: Some(place.component.clone()),
        path: file_ref(&place.path).to_string(),
        id: item.map(str::to_string),
    }
}

/// `text`, a HEMP file, with each of `pins` written on its link where that has what it was proposed with, no pin or
/// another's: a link that is gone, or that got a pin since, is left.
///
/// # Errors
///
/// Returns an error when the text does not parse.
pub(crate) fn with_pins(text: &str, pins: &[LinkPin]) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let mut found: Vec<PinAt> = Vec::new();
    for pin in pins {
        let (Some(from), Some(to)) = (Reference::parse(&pin.from), Reference::parse(&pin.to)) else {
            continue;
        };
        let component = from.component.clone().unwrap_or_default();
        let link = pinned::links_of(&outline, &component).into_iter().find(|link| {
            link.pin.as_deref().unwrap_or_default() == pin.was
                && link.item == from.id
                && link.name == pin.kind
                && link.target == to
                && !found.iter().any(|(path, _)| *path == link.path)
        });
        found.extend(link.map(|link| (link.path, pin.pin.clone())));
    }
    if found.is_empty() {
        return Ok(text.to_string());
    }
    pinned::write(text, &found)
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
