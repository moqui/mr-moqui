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
//! The links that are "changed since" (plans/archive/Dev-HEMP.md §3.3, `moqui_devkit::hemp::pin`): the activity a
//! design, an analysis, a test or a review was made from says something else than it did when the link was made or last
//! confirmed. It is a mark beside the derived state, which it never changes, and a link with no pin has none. A link
//! that names its activity by an earlier reference is one to where that is now ([`Catalog::present`],
//! [`super::present`]).
//!
//! - The marks of the lists: a file's own rows count the changed links of each item ([`Changed`]), a story's rows and the
//!   Overview's cards the changed links to each activity, over the sets loaded ([`Pins`]).
//! - `get#HempChangedLinks`: the dialog of an activity or an item, each changed link with what the activity says now and
//!   what it said, from the git history of its story ([`super::earlier`]), the words that differ marked ([`words`]).
//! - `confirm#HempLinks`: Still fits, the pins of the links shown made what their activities say now. Each is given with the
//!   pin the dialog showed, so what is confirmed is what was read.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::pin::{is_changed, Said};
use moqui_devkit::hemp::pinned::{self, PinAt, PinLink};
use moqui_devkit::hemp::{registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::changes::{self, FileChange};
use super::earlier::{self, Earlier};
use super::links::item_of;
use super::pins::{from_of, Place, Roots, Texts};
use super::read::Catalog;
use super::{file_ref, find_id, hemp_files, outline_of, read_file, read_only_reason, Set};
use crate::overview::HempSet;
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

// hemp: dev-aide:process/ConfirmLinks
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_changed_links), get_changed_links)?;
    registry.service_function(moqui_core::service_location!(confirm_links), confirm_links)
}

// ---------------------------------------------------------------------------------------------------------------------
// The marks of the lists.

/// What the activities of a call's stories say now, each story's pins read once.
#[derive(Default)]
pub(crate) struct Now(RefCell<HashMap<Reference, Rc<HashMap<String, String>>>>);

impl Now {
    /// The pin of what the live activity `activity` (with its component) says, `None` when it is not there.
    pub(crate) fn pin(&self, catalog: &Catalog<'_>, activity: &Reference) -> Option<String> {
        let activity = catalog.present(activity);
        let story = activity.file();
        let known = self.0.borrow().get(&story).cloned();
        let pins = known.unwrap_or_else(|| {
            let pins = story
                .component
                .as_deref()
                .and_then(|component| catalog.outline(component, &format!("{}.xml", story.path)))
                .map(|outline| super::pins::pins_of(&outline))
                .unwrap_or_default();
            let pins = Rc::new(pins);
            self.0.borrow_mut().insert(story, Rc::clone(&pins));
            pins
        });
        pins.get(activity.id.as_deref()?).cloned()
    }

    /// Whether `activity` says something else than the pin `written` of a link to it.
    pub(crate) fn differs(&self, catalog: &Catalog<'_>, written: Option<&str>, activity: &Reference) -> bool {
        written.is_some() && is_changed(written, self.pin(catalog, activity).as_deref())
    }

    /// The links of a HEMP file of `component` that are changed since, each with where its activity is now as its target;
    /// a record (a tombstone's, an earlier round's) is not one.
    pub(crate) fn changed(&self, catalog: &Catalog<'_>, outline: &OutlineNode, component: &str) -> Vec<PinLink> {
        pinned::links_of(outline, component)
            .into_iter()
            .filter(|link| !link.record && self.differs(catalog, link.pin.as_deref(), &link.target))
            .map(|link| PinLink {
                target: catalog.present(&link.target),
                ..link
            })
            .collect()
    }
}

/// How many links of a HEMP file are changed since, by the item each is from, and the activities they name.
#[derive(Debug, Default)]
pub(crate) struct Changed {
    items: HashMap<Option<String>, usize>,
    activities: BTreeSet<String>,
}

impl Changed {
    pub(crate) fn of(now: &Now, catalog: &Catalog<'_>, outline: &OutlineNode, component: &str) -> Self {
        let mut found = Self::default();
        for link in now.changed(catalog, outline, component) {
            *found.items.entry(link.item).or_insert(0) += 1;
            found.activities.insert(link.target.to_string());
        }
        found
    }

    /// Those of the item `id`.
    pub(crate) fn item(&self, id: &str) -> usize {
        self.items.get(&Some(id.to_string())).copied().unwrap_or_default()
    }

    /// Those of the file and its items.
    pub(crate) fn all(&self) -> usize {
        self.items.values().sum()
    }

    /// The activities a changed link of the file names, each once.
    pub(crate) fn activities(&self) -> impl Iterator<Item = &String> {
        self.activities.iter()
    }
}

/// The pins of the sets loaded ([`HempSet`]), read with them: what each activity says now, and how many links to it are
/// changed since.
pub(crate) struct Pins<'a> {
    now: HashMap<&'a str, &'a str>,
    to: HashMap<&'a str, usize>,
}

impl<'a> Pins<'a> {
    pub(crate) fn new(sets: impl IntoIterator<Item = &'a HempSet> + Clone) -> Self {
        let mut pins = Self {
            now: sets
                .clone()
                .into_iter()
                .flat_map(|set| &set.stories)
                .flat_map(|story| &story.activities)
                .map(|activity| (activity.reference.as_str(), activity.pin.as_str()))
                .collect(),
            to: HashMap::new(),
        };
        for (activity, pin) in sets.into_iter().flat_map(HempSet::pins) {
            if pins.differs(activity, pin) {
                *pins.to.entry(activity.as_str()).or_insert(0) += 1;
            }
        }
        pins
    }

    fn differs(&self, activity: &str, pin: &str) -> bool {
        is_changed(Some(pin), self.now.get(activity).copied())
    }

    /// How many of `links` (each its activity and its pin) are changed since.
    pub(crate) fn changed(&self, links: &[(String, String)]) -> usize {
        links
            .iter()
            .filter(|(activity, pin)| self.differs(activity, pin))
            .count()
    }

    /// How many links to `activity` are changed since.
    pub(crate) fn to(&self, activity: &str) -> usize {
        self.to.get(activity).copied().unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The words that differ.

/// A run of a sentence's words: whether the other sentence does not have them there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Part {
    pub text: String,
    pub changed: bool,
}

/// The most words of the two sentences compared, one times the other: past it all of both is marked.
const MOST_COMPARED: usize = 1_000_000;

/// The sentences `was` and `now` by runs of words, each run marked that is not in the longest run of words, in order,
/// that both have.
pub(crate) fn words(was: &str, now: &str) -> (Vec<Part>, Vec<Part>) {
    let (a, b): (Vec<&str>, Vec<&str>) = (was.split_whitespace().collect(), now.split_whitespace().collect());
    let mut same = (vec![false; a.len()], vec![false; b.len()]);
    if a.len().saturating_mul(b.len()) <= MOST_COMPARED {
        // the length of the longest common run of words from each pair of places on
        let mut longest = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                longest[i][j] = if a[i] == b[j] {
                    longest[i + 1][j + 1] + 1
                } else {
                    longest[i + 1][j].max(longest[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                (same.0[i], same.1[j]) = (true, true);
                (i, j) = (i + 1, j + 1);
            } else if longest[i + 1][j] >= longest[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    (parts(&a, &same.0), parts(&b, &same.1))
}

fn parts(words: &[&str], same: &[bool]) -> Vec<Part> {
    let mut found: Vec<Part> = Vec::new();
    for (word, same) in words.iter().zip(same) {
        match found.last_mut().filter(|part| part.changed != *same) {
            Some(part) => {
                part.text.push(' ');
                part.text.push_str(word);
            }
            None => found.push(Part {
                text: (*word).to_string(),
                changed: !same,
            }),
        }
    }
    found
}

// ---------------------------------------------------------------------------------------------------------------------
// The dialog.

/// A changed link with the file it is in.
struct Found {
    place: Place,
    link: PinLink,
}

/// The changed links of what `reference` names: to it, in every set in reach, when it is an activity; else its own, a
/// file's with its items'.
fn changed_links(catalog: &Catalog<'_>, now: &Now, set: &Set, path: &str, id: Option<&str>) -> Vec<Found> {
    let in_file = |set: &Set, path: &str, wanted: &dyn Fn(&PinLink) -> bool| -> Vec<Found> {
        let Some(outline) = catalog.outline(&set.component, path) else {
            return Vec::new();
        };
        now.changed(catalog, &outline, &set.component)
            .into_iter()
            .filter(|link| wanted(link))
            .map(|link| Found {
                place: Place {
                    root_id: set.root_id.clone(),
                    relative: set.relative(path),
                    component: set.component.clone(),
                    path: path.to_string(),
                },
                link,
            })
            .collect()
    };
    let is_activity = registry::file_of_path(path).is_some_and(|file| file.kind == "story");
    if !is_activity {
        return in_file(set, path, &|link| id.is_none() || link.item.as_deref() == id);
    }
    let activity = Reference {
        component: Some(set.component.clone()),
        path: file_ref(path).to_string(),
        id: id.map(str::to_string),
    };
    catalog
        .sets
        .iter()
        .flat_map(|other| hemp_files(other).into_iter().map(move |path| (other, path)))
        .filter(|(_, path)| path.ends_with(".xml") && !path.starts_with("story/"))
        .flat_map(|(other, path)| in_file(other, &path, &|link| link.target == activity))
        .collect()
}

/// The words of a kind of item (`outline-element` is `outline element`).
fn kind_text(kind: &str) -> String {
    kind.replace('-', " ")
}

/// What the activity `activity` says now, `None` when it is not there.
fn said_now(catalog: &Catalog<'_>, activity: &Reference) -> Option<Said> {
    catalog
        .outline(activity.component.as_deref()?, &format!("{}.xml", activity.path))
        .and_then(|outline| find_id(&outline, activity.id.as_deref()?).map(Said::of_outline))
}

/// `said` as a sentence with its actors' names (`Group Manager`), as the story's rows show it; `story` is the activity's
/// reference, whose component's actors they are. An actor of an earlier sentence that is gone since keeps its id.
fn sentence(catalog: &Catalog<'_>, story: &Reference, said: &Said) -> String {
    let component = story.component.as_deref().unwrap_or_default();
    Said {
        actors: said
            .actors
            .iter()
            .map(|actor| catalog.actor_name(component, actor))
            .collect(),
        ..said.clone()
    }
    .sentence()
}

// hemp: dev-aide:outline/ChangedLinks
/// `get#HempChangedLinks`: the links that are changed since of `reference`: to it when it is an activity (in every set in
/// reach), its own when it is a design, an analysis, a scenario or a review, or an item of one. Each with the item it is
/// from, the activity, its sentence now (`now`, `nowParts`) and as it was when the link was made or last confirmed (`was`,
/// `wasParts`, `wasDate`, `wasCommit`; empty when no version of its story's file that was read says it), the words that
/// differ marked, `seen` (the pin of what it says now, which `confirm#HempLinks` takes back), and whether the user may
/// write its file.
fn get_changed_links(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let (set, path, id) = item_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let now = Now::default();
    let found = changed_links(&catalog, &now, &set, &path, id.as_deref());
    // the pins wanted of each activity, looked for in one reading of its story's history
    let mut wanted: BTreeMap<String, (Reference, BTreeSet<String>)> = BTreeMap::new();
    for Found { link, .. } in &found {
        if let Some(pin) = &link.pin {
            wanted
                .entry(link.target.to_string())
                .or_insert_with(|| (link.target.clone(), BTreeSet::new()))
                .1
                .insert(pin.clone());
        }
    }
    let texts = Roots::new(&context);
    let locate = |story: &Reference| {
        texts.locate(
            &set.root_id,
            story.component.as_deref()?,
            &format!("{}.xml", story.path),
        )
    };
    let history = earlier::Git::new(&context);
    let earlier: HashMap<String, BTreeMap<String, Earlier>> = wanted
        .into_iter()
        .map(|(key, (activity, pins))| {
            // as it is now: where it was, also when the rename or the move is not committed yet
            let story = activity
                .component
                .as_deref()
                .and_then(|component| catalog.outline(component, &format!("{}.xml", activity.path)));
            let said = earlier::find(
                &history,
                &locate,
                &activity,
                story.as_deref(),
                &pins,
                earlier::MOST_VERSIONS,
            );
            (key, said)
        })
        .collect();
    let mut writable: HashMap<String, bool> = HashMap::new();
    let rows: Vec<Json> = found
        .iter()
        .map(|Found { place, link }| {
            let to = link.target.to_string();
            let from = from_of(place, link.item.as_deref());
            let was = link
                .pin
                .as_ref()
                .and_then(|pin| earlier.get(&to).and_then(|said| said.get(pin)));
            let said = |said: &Said| sentence(&catalog, &link.target, said);
            let was_text = was.map(|was| said(&was.said)).unwrap_or_default();
            let now_text = said_now(&catalog, &link.target).as_ref().map(said).unwrap_or_default();
            // with no old sentence there is nothing to mark
            let (was_parts, now_parts) = if was_text.is_empty() {
                (Vec::new(), words(&now_text, &now_text).1)
            } else {
                words(&was_text, &now_text)
            };
            let may_write = *writable.entry(place.component.clone()).or_insert_with(|| {
                catalog
                    .set(&place.component)
                    .is_some_and(|set| read_only_reason(&context, set).is_none())
            });
            json!({
                "from": from.to_string(), "fromKind": link.from_kind, "fromKindText": kind_text(link.from_kind),
                "fromText": catalog.summary(&from),
                "fileTitle": catalog.title(&place.component, &place.path),
                "type": link.name, "to": to, "seen": now.pin(&catalog, &link.target).unwrap_or_default(),
                "now": now_text, "nowParts": now_parts, "was": was_text, "wasParts": was_parts,
                "wasDate": was.map(|was| was.version.date.clone()).unwrap_or_default(),
                "wasCommit": was.map(|was| was.version.commit.clone()).unwrap_or_default(),
                "readOnly": !may_write,
            })
        })
        .collect();
    let reference = Reference {
        component: Some(set.component.clone()),
        path: file_ref(&path).to_string(),
        id,
    };
    let mut out = Parameters::new();
    super::read::header(&context, &set, &mut out);
    out.insert("summary".into(), Value::string(catalog.summary(&reference)));
    out.insert("reference".into(), Value::string(reference.to_string()));
    out.insert("links".into(), json_value(&rows));
    Ok(out)
}

/// A link that Still fits names: the item it is from, its type, its activity, and the pin of what that said when it was
/// shown.
#[derive(Clone, Debug, Deserialize)]
struct Confirmed {
    from: String,
    #[serde(rename = "type")]
    kind: String,
    to: String,
    seen: String,
}

/// The links of the parameters: `links` (a list of them, or its JSON text), else the one of `from`, `type`, `to` and
/// `seen`.
fn confirmed_of(parameters: &Parameters) -> Result<Vec<Confirmed>, LibError> {
    let given = match parameters.get("links") {
        Some(value @ Value::List(_)) => moqui_lib::json::to_json(value),
        _ => match text(parameters, "links") {
            text if text.trim().is_empty() => json!([{
                "from": self::text(parameters, "from"), "type": self::text(parameters, "type"),
                "to": self::text(parameters, "to"), "seen": self::text(parameters, "seen"),
            }]),
            text => {
                serde_json::from_str(&text).map_err(|err| LibError::new(format!("the links do not read: {err}")))?
            }
        },
    };
    serde_json::from_value(given).map_err(|err| LibError::new(format!("the links do not read: {err}")))
}

/// A link to confirm: the item or file it is from, what was sent for it, and the activity it names.
type ToConfirm = (Reference, Confirmed, Reference);

/// The pins that confirm `links` in `text`, a file of `component`: of each that is there and changed since, made `seen`.
/// One that is gone, or that someone confirmed meanwhile, is left. `present` is where the activity of a reference is now.
fn confirmed_pins(
    text: &str,
    component: &str,
    links: &[ToConfirm],
    present: &dyn Fn(&Reference) -> Reference,
) -> Result<Vec<PinAt>, LibError> {
    let outline = outline_of(text)?;
    let there = pinned::links_of(&outline, component);
    Ok(there
        .into_iter()
        .filter(|link| !link.record)
        .filter_map(|link| {
            let to = present(&link.target);
            let (_, confirmed, _) = links.iter().find(|(from, confirmed, named)| {
                link.item == from.id && link.name == confirmed.kind && present(named) == to
            })?;
            is_changed(link.pin.as_deref(), Some(&confirmed.seen)).then(|| (link.path, confirmed.seen.clone()))
        })
        .collect())
}

// hemp: dev-aide:process/ConfirmLinks
/// `confirm#HempLinks`: Still fits: each of the links given (`links`, or one by `from`, `type`, `to`, `seen`) that is
/// changed since gets the pin of what its activity says now, in one change set. Refused, with nothing written, when an
/// activity no longer says what was shown (`seen`). With `links`, the files the user may not write are left and named in
/// `skipped`; `confirmed` is how many links were.
fn confirm_links(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let links = confirmed_of(parameters)?;
    let one = links.len() == 1;
    let root_id = text(parameters, "rootId");
    let mut files: BTreeMap<(String, String), Vec<ToConfirm>> = BTreeMap::new();
    for link in links {
        let part = |written: &str| {
            Reference::parse(written)
                .filter(|reference| reference.component.is_some())
                .ok_or_else(|| LibError::new(format!("{written} is no HEMP reference with its component")))
        };
        let (from, to) = (part(&link.from)?, part(&link.to)?);
        let key = (from.component.clone().unwrap_or_default(), format!("{}.xml", from.path));
        files.entry(key).or_default().push((from, link, to));
    }
    let of = match files.keys().next() {
        Some((component, _)) => {
            super::find_set(&context, component, &root_id).or_else(|_| super::find_set(&context, component, ""))?
        }
        None => return Err(LibError::new("name the links that still fit")),
    };
    let catalog = Catalog::new(&context, &of);
    let now = Now::default();
    let mut changes = Vec::new();
    let mut skipped = Vec::new();
    let mut confirmed = 0;
    for ((component, path), links) in &files {
        let set = catalog
            .set(component)
            .ok_or_else(|| LibError::new(format!("no component {component} with a HEMP set")))?;
        if let Some(reason) = read_only_reason(&context, set) {
            if one {
                return Err(LibError::new(reason));
            }
            skipped.push(format!("{component}:{}: read only", file_ref(path)));
            continue;
        }
        for (_, link, to) in links {
            if now.pin(&catalog, to).as_deref() != Some(link.seen.as_str()) {
                return Err(LibError::new(format!(
                    "{to} was changed since it was shown: read it again; nothing was written"
                )));
            }
        }
        let loaded = read_file(&context, set, path)?
            .ok_or_else(|| LibError::new(format!("{component}:{} is not there", file_ref(path))))?;
        let pins = confirmed_pins(&loaded.text, component, links, &|to| catalog.present(to))?;
        if pins.is_empty() {
            continue;
        }
        confirmed += pins.len();
        let text = pinned::write(&loaded.text, &pins)?;
        changes.push(FileChange::update(
            &set.root_id,
            &set.relative(path),
            &loaded.hash,
            text,
        ));
    }
    let mut out = if changes.is_empty() {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        out
    } else {
        changes::commit(&context, changes)?
    };
    out.insert(
        "confirmed".into(),
        Value::I64(i64::try_from(confirmed).unwrap_or_default()),
    );
    out.insert("skipped".into(), json_value(&skipped));
    Ok(out)
}

#[cfg(test)]
#[path = "changed_tests.rs"]
mod tests;
