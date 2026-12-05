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

//! The activity clipboard (plans/Dev-HEMP.md §5, H34): per user and in memory, as the edit buffers are
//! (`crate::buffers`), where Coarchy kept five entries in the database. Cut and Copy put a story's selected activities
//! on it, Paste puts them below a row of any story of any component; Copy to and Move to do the same in one step.
//!
//! A copy gets new ids and no links (§3.2): nothing names it yet, and it names no detailed story. A cut or a move keeps
//! the activity's id (a new one only when the target file has it) and its links, which are rewritten wherever they are,
//! and records where it was (`was`, a list after a second move); an activity moves with the alternate flows that follow
//! it. An actor the target component lacks is added to its `actors.xml`, as Coarchy adds one. The clipboard holds the
//! activities by reference, so a paste reads them as they are then.
//!
//! The content of a deleted activity is kept here too, for this user's Restore of its tombstone.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::{self, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::json;

use super::changes::{self, FileChange};
use super::ids::new_id;
use super::links::Remap;
use super::read::Catalog;
use super::story::{insert_rows, new_story_text, Fields};
use super::{apply, attr, find_id, ids_of, outline_of, require_file, set_of, story_path, written, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(cut_activities), cut_activities)?;
    registry.service_function(moqui_core::service_location!(copy_activities), copy_activities)?;
    registry.service_function(moqui_core::service_location!(get_clipboard), get_clipboard)?;
    registry.service_function(moqui_core::service_location!(clear_clipboard), clear_clipboard)?;
    registry.service_function(moqui_core::service_location!(paste_activities), paste_activities)?;
    registry.service_function(moqui_core::service_location!(copy_activities_to), copy_activities_to)?;
    registry.service_function(moqui_core::service_location!(move_activities_to), move_activities_to)
}

/// Whether activities move (keeping their ids and links) or are copied (new ids, no links).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Move,
    Copy,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Move => "cut",
            Self::Copy => "copy",
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The store: the clipboard and the deleted activities, by user.

/// How long a clipboard is kept since it was filled, as an edit buffer is.
const CLIPBOARD_LIFE: Duration = crate::buffers::BUFFER_LIFE;
/// How long a deleted activity's content is kept for Restore, and how many are kept for all users.
const DELETED_LIFE: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_DELETED: usize = 1000;

/// A user's clipboard: activities of one story, cut or copied.
#[derive(Clone, Debug)]
struct Entry {
    at: Instant,
    mode: Mode,
    root_id: String,
    component: String,
    /// The story's path under `hemp/`.
    path: String,
    ids: Vec<String>,
}

#[derive(Default)]
struct Store {
    clipboards: HashMap<String, Entry>,
    /// (user, root, path in the root, id) to the activity's XML and when it was deleted.
    deleted: HashMap<(String, String, String, String), (Instant, String)>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

fn user() -> String {
    moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()
}

/// Keep the content of the activity `id` of a story deleted by the current user, for its Restore.
pub(crate) fn remember_deleted(set: &Set, path: &str, id: &str, xml: String) {
    let now = Instant::now();
    let mut store = lock(store());
    store
        .deleted
        .retain(|_, (at, _)| now.saturating_duration_since(*at) < DELETED_LIFE);
    while store.deleted.len() >= MAX_DELETED {
        let Some(oldest) = store
            .deleted
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        store.deleted.remove(&oldest);
    }
    store.deleted.insert(
        (user(), set.root_id.clone(), set.relative(path), id.to_string()),
        (now, xml),
    );
}

/// The content the current user's Delete kept of the activity `id` of a story.
pub(crate) fn deleted(set: &Set, path: &str, id: &str) -> Option<String> {
    let store = lock(store());
    store
        .deleted
        .get(&(user(), set.root_id.clone(), set.relative(path), id.to_string()))
        .filter(|(at, _)| at.elapsed() < DELETED_LIFE)
        .map(|(_, xml)| xml.clone())
}

// ---------------------------------------------------------------------------------------------------------------------
// The selection and the moved rows, on texts.

/// The marker a same-file move puts on the rows it moves, to remove them after the moved copies went in.
const MARK: &str = "hemp-moving";

/// A selected activity's element path, and its alternate flows'.
pub(crate) type Selected = (Vec<usize>, Vec<Vec<usize>>);

/// The live activities `ids` of a story's outline in file order, each with the alternate flows after it (the
/// siblings that follow it whose `after` names it).
pub(crate) fn selected(outline: &OutlineNode, ids: &[String]) -> Result<Vec<Selected>, LibError> {
    if ids.is_empty() {
        return Err(LibError::new("select the activities"));
    }
    let mut found = Vec::new();
    for id in ids {
        let node = find_id(outline, id)
            .filter(|node| node.name == "activity")
            .ok_or_else(|| LibError::new(format!("there is no activity {id} in the story")))?;
        if node.attr("removed") == Some("true") {
            return Err(LibError::new(format!("activity {id} is removed")));
        }
        let parent_path = &node.path[..node.path.len().saturating_sub(1)];
        let parent = super::at_path(outline, parent_path).unwrap_or(outline);
        let index = node.path.last().copied().unwrap_or(0);
        let alternates: Vec<Vec<usize>> = parent
            .children
            .iter()
            .skip(index + 1)
            .take_while(|sibling| sibling.name == "alternate" && sibling.attr("after") == Some(id.as_str()))
            .map(|sibling| sibling.path.clone())
            .collect();
        found.push((node.path.clone(), alternates));
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// What a move or copy makes of the selected rows for the target: their XML, each id's new id, and the links to
/// rewrite.
#[derive(Debug, Default)]
pub(crate) struct Prepared {
    /// The rows as they go into the target, in order.
    pub xml: Vec<String>,
    /// The top-level activities' ids in the target, in order.
    pub ids: Vec<String>,
    /// Where each moved activity went (none for a copy, or a move within one file).
    pub remap: Remap,
    /// The index ids of the moved activities as they were, for their tags.
    pub index_ids: Vec<String>,
    /// The actor ids of the target's own component the rows name (those it may lack).
    pub actors: BTreeSet<String>,
}

/// Where a story is: its component and path under `hemp/` (`story/X.xml`).
#[derive(Clone, Debug)]
pub(crate) struct Place<'a> {
    pub component: &'a str,
    pub path: &'a str,
}

impl Place<'_> {
    fn reference(&self, id: Option<&str>) -> Reference {
        Reference {
            component: Some(self.component.to_string()),
            path: super::file_ref(self.path).to_string(),
            id: id.map(str::to_string),
        }
    }

    fn same_file(&self, other: &Place<'_>) -> bool {
        self.component == other.component && self.path == other.path
    }
}

/// An `actors` token of a row moving to a file of `to`: an actor of its own component stays bare (and is added to
/// `to`'s actors when it lacks it, as Coarchy adds one), one written with `to` as its component is bare there, and any
/// other keeps its component.
fn moved_actor(token: &str, to: &str) -> String {
    match token.split_once(':') {
        Some((owner, name)) if owner == to => name.to_string(),
        _ => token.to_string(),
    }
}

/// The rows of `selection` in the story `source` (at `from`) as they go to the story at `to`, whose ids are `taken`:
/// for a move, the activities with their alternate flows, each keeping its id (a new one when the target has it) and
/// recording where it was when the file changes; for a copy, the activities alone with new ids, no detailed story and
/// no earlier references.
pub(crate) fn prepare(
    source: &str,
    selection: &[Selected],
    from: &Place<'_>,
    to: &Place<'_>,
    taken: &mut HashSet<String>,
    mode: Mode,
) -> Result<Prepared, LibError> {
    let mut prepared = Prepared::default();
    let same_file = from.same_file(to);
    // each activity's id in the target, the alternate flows' first
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut new_id_of = |id: &str, taken: &mut HashSet<String>| -> Result<String, LibError> {
        let target = match mode {
            Mode::Move if same_file || !taken.contains(id) => id.to_string(),
            _ => new_id('a', taken)?,
        };
        taken.insert(target.clone());
        renamed.insert(id.to_string(), target.clone());
        Ok(target)
    };
    for (activity, alternates) in selection {
        let mut pieces = vec![activity.clone()];
        if mode == Mode::Move {
            pieces.extend(alternates.iter().cloned());
        }
        for path in pieces {
            let mut xml = super::element_xml(source, &path)?;
            let fragment = outline_of(&xml)?;
            // the activities of the piece: itself, or an alternate flow's
            let activities: Vec<&OutlineNode> = if fragment.name == "activity" {
                vec![&fragment]
            } else {
                fragment
                    .children
                    .iter()
                    .filter(|node| node.name == "activity")
                    .collect()
            };
            let mut ops = Vec::new();
            for node in activities {
                let Some(id) = node.attr("id") else { continue };
                let at = || Locator::Path(node.path.clone());
                let target = new_id_of(id, taken)?;
                if node.path.is_empty() {
                    prepared.ids.push(target.clone());
                }
                if target != id {
                    ops.push(Op::SetAttribute {
                        at: at(),
                        name: "id".into(),
                        value: target.clone(),
                    });
                }
                match mode {
                    Mode::Copy => {
                        for name in ["was", "detail"] {
                            if node.attr(name).is_some() {
                                ops.push(Op::RemoveAttribute {
                                    at: at(),
                                    name: name.into(),
                                });
                            }
                        }
                    }
                    Mode::Move if !same_file => {
                        let old = from.reference(Some(id));
                        let mut was: Vec<String> = node
                            .attr("was")
                            .unwrap_or_default()
                            .split_whitespace()
                            .map(|alias| {
                                // an alias is read in its file's component: one written bare names the old component
                                super::qualified(alias, from.component)
                                    .map_or_else(|| alias.to_string(), |r| written(&r, to.component))
                            })
                            .collect();
                        was.push(written(&old, to.component));
                        ops.push(Op::SetAttribute {
                            at: at(),
                            name: "was".into(),
                            value: was.join(" "),
                        });
                        if let Some(detail) = node.attr("detail") {
                            if let Some(reference) = super::qualified(detail, from.component) {
                                let moved = written(&reference, to.component);
                                if moved != detail {
                                    ops.push(Op::SetAttribute {
                                        at: at(),
                                        name: "detail".into(),
                                        value: moved,
                                    });
                                }
                            }
                        }
                        prepared.remap.add(old, to.reference(Some(&target)));
                        prepared
                            .index_ids
                            .push(format!("activity:{}", from.reference(Some(id))));
                    }
                    Mode::Move => {}
                }
                if let Some(actors) = node.attr("actors") {
                    let tokens: Vec<String> = actors
                        .split_whitespace()
                        .map(|token| moved_actor(token, to.component))
                        .collect();
                    for token in &tokens {
                        if !token.contains(':') {
                            prepared.actors.insert(hemp::actor_id(token));
                        }
                    }
                    let joined = tokens.join(" ");
                    if joined != actors {
                        ops.push(Op::SetAttribute {
                            at: at(),
                            name: "actors".into(),
                            value: joined,
                        });
                    }
                }
            }
            if !ops.is_empty() {
                xml = apply(&xml, &ops)?;
            }
            prepared.xml.push(xml);
        }
    }
    // an alternate flow follows its activity by its id in the target
    for xml in &mut prepared.xml {
        let fragment = outline_of(xml)?;
        if fragment.name != "alternate" {
            continue;
        }
        if let Some(target) = fragment.attr("after").and_then(|after| renamed.get(after)) {
            if Some(target.as_str()) != fragment.attr("after") {
                *xml = apply(
                    xml,
                    &[Op::SetAttribute {
                        at: Locator::Path(Vec::new()),
                        name: "after".into(),
                        value: target.clone(),
                    }],
                )?;
            }
        }
    }
    Ok(prepared)
}

/// `text` without the elements at `paths`, the latest first so the others' paths hold.
fn remove_paths(text: &str, mut paths: Vec<Vec<usize>>) -> Result<String, LibError> {
    paths.sort();
    paths.dedup();
    let ops: Vec<Op> = paths
        .into_iter()
        .rev()
        .map(|path| Op::Remove {
            at: Locator::Path(path),
        })
        .collect();
    apply(text, &ops)
}

/// Every path a selection covers: each activity and, for a move, its alternate flows.
fn covered(selection: &[Selected], mode: Mode) -> Vec<Vec<usize>> {
    selection
        .iter()
        .flat_map(|(activity, alternates)| {
            let mut paths = vec![activity.clone()];
            if mode == Mode::Move {
                paths.extend(alternates.iter().cloned());
            }
            paths
        })
        .collect()
}

/// A move within one story: the rows of `selection` (prepared as `xml`) put below the row `after` (else at the end, of
/// `period`), and taken from where they were. The row `after` may not be one of them.
pub(crate) fn move_within(
    text: &str,
    selection: &[Selected],
    xml: &[String],
    after: &str,
    period: &str,
) -> Result<String, LibError> {
    let paths = covered(selection, Mode::Move);
    if !after.is_empty() {
        let outline = outline_of(text)?;
        let anchor = super::story::row_node(&outline, after)?;
        if paths.iter().any(|path| anchor.path.starts_with(path)) {
            return Err(LibError::new(format!(
                "{after} is one of the rows moved: paste below another row"
            )));
        }
    }
    // marked first (no element moves), then the rows put in, then the marked ones removed
    let marks: Vec<Op> = paths
        .iter()
        .map(|path| Op::SetAttribute {
            at: Locator::Path(path.clone()),
            name: MARK.into(),
            value: "true".into(),
        })
        .collect();
    let marked = apply(text, &marks)?;
    let inserted = insert_rows(&marked, after, period, &xml.join("\n"))?;
    let outline = outline_of(&inserted)?;
    let mut found = Vec::new();
    let mut stack = vec![&outline];
    while let Some(node) = stack.pop() {
        if node.attr(MARK).is_some() {
            found.push(node.path.clone());
        } else {
            stack.extend(node.children.iter());
        }
    }
    remove_paths(&inserted, found)
}

/// What a split makes (§5): the story's new text, the detailed story's, the links to rewrite and the high-level
/// activity's id.
#[derive(Debug)]
pub(crate) struct Split {
    pub source: String,
    pub detailed: String,
    pub remap: Remap,
    pub index_ids: Vec<String>,
    pub high_level: String,
}

/// The run of activities `ids` of the story `text` (at `path` in `component`) made the detailed story `new_path` of
/// `title`: the run (its activities, their alternate flows and the breaks between them) moves there keeping its ids and
/// recording where it was, and a high-level activity of `fields` (its actors those of the run, its action the title,
/// when not given) takes its place with `detail` naming the new story.
///
/// # Errors
///
/// Returns an error when the activities are not a run of one flow: another row between them.
pub(crate) fn split_text(
    text: &str,
    component: &str,
    path: &str,
    new_path: &str,
    ids: &[String],
    title: &str,
    fields: &Fields,
) -> Result<Split, LibError> {
    let outline = outline_of(text)?;
    let selection = selected(&outline, ids)?;
    let first = &selection[0].0;
    let parent_path = first[..first.len() - 1].to_vec();
    if selection
        .iter()
        .any(|(activity, _)| activity[..activity.len() - 1] != parent_path[..])
    {
        return Err(LibError::new("the activities to split are a run of one flow"));
    }
    let parent = super::at_path(&outline, &parent_path).unwrap_or(&outline);
    let covered = covered(&selection, Mode::Move);
    let start = first.last().copied().unwrap_or(0);
    let end = covered
        .iter()
        .filter_map(|path| path.last().copied())
        .max()
        .unwrap_or(start);
    // every row of the run is selected, an alternate flow of one, or a break between them
    let mut run: Vec<Vec<usize>> = Vec::new();
    for node in parent.children.iter().take(end + 1).skip(start) {
        if !covered.contains(&node.path) && node.name != "break" {
            return Err(LibError::new(format!(
                "the activities to split are a run: {} is between them",
                node.attr("id")
                    .map_or_else(|| format!("a {}", node.name), |id| format!("activity {id}"))
            )));
        }
        run.push(node.path.clone());
    }
    let from = Place { component, path };
    let to = Place {
        component,
        path: new_path,
    };
    let mut taken = HashSet::new();
    let mut remap = Remap::default();
    let mut index_ids = Vec::new();
    let mut pieces = Vec::new();
    let mut actors: Vec<String> = Vec::new();
    for path in &run {
        let node = super::at_path(&outline, path).unwrap_or(&outline);
        if node.name == "break" {
            pieces.push("<break/>".to_string());
            continue;
        }
        if node.name == "activity" {
            for token in node.attr("actors").unwrap_or_default().split_whitespace() {
                if !actors.iter().any(|have| have == token) {
                    actors.push(token.to_string());
                }
            }
        }
        // a run's activity or alternate flow, prepared as a move to the new file (which has no ids yet)
        let single = if node.name == "activity" {
            vec![(path.clone(), Vec::new())]
        } else {
            Vec::new()
        };
        let prepared = if node.name == "activity" {
            prepare(text, &single, &from, &to, &mut taken, Mode::Move)?
        } else {
            prepare_alternate(text, path, &from, &to, &mut taken)?
        };
        pieces.extend(prepared.xml);
        index_ids.extend(prepared.index_ids);
        for (old, new) in prepared.remap.pairs() {
            remap.add(old.clone(), new.clone());
        }
    }
    let empty = new_story_text(title, false, "");
    let detailed = apply(
        &empty,
        &[Op::Insert {
            at: Locator::Path(Vec::new()),
            position: Position::Last,
            xml: pieces.join("\n"),
        }],
    )?;
    let high_level = new_id('a', &ids_of(&outline))?;
    let fields = Fields {
        actors: Some(
            fields
                .actors
                .clone()
                .filter(|actors| !actors.is_empty())
                .unwrap_or_else(|| actors.join(" ")),
        ),
        action: Some(
            fields
                .action
                .clone()
                .filter(|action| !action.is_empty())
                .unwrap_or_else(|| title.trim().to_string()),
        ),
        ..fields.clone()
    };
    let mut xml = super::story::activity_xml(&high_level, &fields);
    // the detail attribute after the id and actors
    let detail = format!(" detail=\"{}\"", attr(super::file_ref(new_path)));
    match xml.find(['>', '/']) {
        Some(at) => xml.insert_str(at, &detail),
        None => xml.push_str(&detail),
    }
    let (first_path, rest) = run.split_first().ok_or_else(|| LibError::new("nothing to split"))?;
    let mut ops: Vec<Op> = rest
        .iter()
        .rev()
        .map(|path| Op::Remove {
            at: Locator::Path(path.clone()),
        })
        .collect();
    ops.push(Op::Replace {
        at: Locator::Path(first_path.clone()),
        xml,
    });
    Ok(Split {
        source: apply(text, &ops)?,
        detailed,
        remap,
        index_ids,
        high_level,
    })
}

/// An alternate flow of a run moving to another file: its activities keep their ids and record where they were.
fn prepare_alternate(
    text: &str,
    path: &[usize],
    from: &Place<'_>,
    to: &Place<'_>,
    taken: &mut HashSet<String>,
) -> Result<Prepared, LibError> {
    let mut xml = super::element_xml(text, path)?;
    let fragment = outline_of(&xml)?;
    let mut prepared = Prepared::default();
    let mut ops = Vec::new();
    for node in fragment.children.iter().filter(|node| node.name == "activity") {
        let Some(id) = node.attr("id") else { continue };
        taken.insert(id.to_string());
        let old = from.reference(Some(id));
        let mut was: Vec<String> = node
            .attr("was")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        was.push(written(&old, to.component));
        ops.push(Op::SetAttribute {
            at: Locator::Path(node.path.clone()),
            name: "was".into(),
            value: was.join(" "),
        });
        prepared.remap.add(old, to.reference(Some(id)));
        prepared
            .index_ids
            .push(format!("activity:{}", from.reference(Some(id))));
    }
    if !ops.is_empty() {
        xml = apply(&xml, &ops)?;
    }
    prepared.xml.push(xml);
    Ok(prepared)
}

// ---------------------------------------------------------------------------------------------------------------------
// A transfer between stories, and the services.

/// The selected activities of a story moved or copied below the row `after` of another (or the same) story, else at
/// its end (of `period`): one change set of the source, the target, the target component's actors when it lacks one,
/// and, for a move to another file, every file whose links or tags name a moved activity.
#[allow(clippy::too_many_arguments)]
fn transfer(
    context: &Context,
    from_set: &Set,
    from_path: &str,
    ids: &[String],
    to_set: &Set,
    to_path: &str,
    after: &str,
    period: &str,
    mode: Mode,
) -> Result<Parameters, LibError> {
    let source = require_file(context, from_set, from_path)?;
    let source_outline = outline_of(&source.text)?;
    let selection = selected(&source_outline, ids)?;
    let from = Place {
        component: &from_set.component,
        path: from_path,
    };
    let to = Place {
        component: &to_set.component,
        path: to_path,
    };
    let same_file = from_set.root_id == to_set.root_id && from.same_file(&to);
    let mut changes = Vec::new();
    let prepared;
    if same_file {
        let mut taken = ids_of(&source_outline);
        prepared = prepare(&source.text, &selection, &from, &to, &mut taken, mode)?;
        let new = match mode {
            Mode::Move => move_within(&source.text, &selection, &prepared.xml, after, period)?,
            Mode::Copy => insert_rows(&source.text, after, period, &prepared.xml.join("\n"))?,
        };
        changes.push(FileChange::update(
            &from_set.root_id,
            &from_set.relative(from_path),
            &source.hash,
            new,
        ));
    } else {
        let target = require_file(context, to_set, to_path)?;
        let target_outline = outline_of(&target.text)?;
        if target_outline.name != "process-story" {
            return Err(LibError::new(format!("{to_path} is no process story")));
        }
        let mut taken = ids_of(&target_outline);
        prepared = prepare(&source.text, &selection, &from, &to, &mut taken, mode)?;
        let new_target = insert_rows(&target.text, after, period, &prepared.xml.join("\n"))?;
        if mode == Mode::Move {
            let new_source = remove_paths(&source.text, covered(&selection, Mode::Move))?;
            changes.push(FileChange::update(
                &from_set.root_id,
                &from_set.relative(from_path),
                &source.hash,
                new_source,
            ));
        }
        changes.push(FileChange::update(
            &to_set.root_id,
            &to_set.relative(to_path),
            &target.hash,
            new_target,
        ));
        if from_set.component != to_set.component {
            if let Some(actors) = super::items::added_actors(context, from_set, to_set, &prepared.actors)? {
                changes.push(actors);
            }
        }
    }
    let own: Vec<(String, String)> = changes
        .iter()
        .map(|change| (change.root_id.clone(), change.relative.clone()))
        .collect();
    let rewrites = super::links::rewrite_everywhere(context, from_set, &prepared.remap, &prepared.index_ids, &own)?;
    changes.extend(rewrites.changes);
    let mut out = changes::commit(context, changes)?;
    out.insert("ids".into(), json_value(&prepared.ids));
    out.insert("skipped".into(), json_value(&rewrites.skipped));
    Ok(out)
}

/// Put the selected activities of the parameters' story on the current user's clipboard.
fn fill(ec: &ExecutionContext, parameters: &Parameters, mode: Mode) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let path = story_path(&text(parameters, "story"))?;
    let loaded = require_file(&context, &set, &path)?;
    let ids = super::list(parameters, "activityIds");
    selected(&outline_of(&loaded.text)?, &ids)?;
    let user = user();
    if user.is_empty() {
        return Err(LibError::new("the clipboard is a signed-in user's"));
    }
    lock(store()).clipboards.insert(
        user,
        Entry {
            at: Instant::now(),
            mode,
            root_id: set.root_id.clone(),
            component: set.component.clone(),
            path,
            ids: ids.clone(),
        },
    );
    let mut out = Parameters::new();
    out.insert("count".into(), Value::I64(i64::try_from(ids.len()).unwrap_or(0)));
    out.insert("mode".into(), Value::string(mode.name()));
    Ok(out)
}

/// `cut#HempActivities`: the selected activities on this user's clipboard, to move: they leave the story at Paste.
fn cut_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    fill(ec, parameters, Mode::Move)
}

/// `copy#HempActivities`: the selected activities on this user's clipboard, to copy.
fn copy_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    fill(ec, parameters, Mode::Copy)
}

/// The current user's clipboard while it is kept.
fn entry() -> Option<Entry> {
    let user = user();
    let mut store = lock(store());
    store.clipboards.retain(|_, entry| entry.at.elapsed() < CLIPBOARD_LIFE);
    store.clipboards.get(&user).cloned()
}

/// `get#HempClipboard`: this user's clipboard: `cut` or `copy`, the story, and each activity with its sentence as it is
/// now (an activity gone since is said).
fn get_clipboard(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut out = Parameters::new();
    let Some(entry) = entry() else {
        out.insert("mode".into(), Value::string(""));
        out.insert("items".into(), Value::List(Vec::new()));
        return Ok(out);
    };
    let set = super::find_set(&context, &entry.component, &entry.root_id)?;
    let catalog = Catalog::new(&context, &set);
    let story = super::file_ref(&entry.path).to_string();
    let items: Vec<serde_json::Value> = entry
        .ids
        .iter()
        .map(|id| {
            let reference = Reference {
                component: Some(entry.component.clone()),
                path: story.clone(),
                id: Some(id.clone()),
            };
            json!({
                "id": id, "reference": reference.to_string(),
                "sentence": catalog.activity_text(&reference).unwrap_or_else(|| "not there any more".into()),
            })
        })
        .collect();
    out.insert("mode".into(), Value::string(entry.mode.name()));
    out.insert("component".into(), Value::string(&entry.component));
    out.insert("rootId".into(), Value::string(&entry.root_id));
    out.insert("story".into(), Value::string(story.trim_start_matches("story/")));
    out.insert("items".into(), json_value(&items));
    Ok(out)
}

/// `clear#HempClipboard`: this user's clipboard emptied.
fn clear_clipboard(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    Context::of(ec, Tier::View)?;
    lock(store()).clipboards.remove(&user());
    Ok(Parameters::new())
}

/// `paste#HempActivities`: this user's clipboard put below the row `after` of the story (else at its end, of
/// `period`): copies with new ids and no links, or the cut activities moved with their ids and links (the clipboard
/// emptied then); the answer's `ids` name them in the story.
fn paste_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let entry = entry().ok_or_else(|| LibError::new("the clipboard is empty"))?;
    let from_set = super::find_set(&context, &entry.component, &entry.root_id)?;
    let to_set = set_of(&context, parameters)?;
    let to_path = story_path(&text(parameters, "story"))?;
    let out = transfer(
        &context,
        &from_set,
        &entry.path,
        &entry.ids,
        &to_set,
        &to_path,
        &text(parameters, "after"),
        &text(parameters, "period"),
        entry.mode,
    )?;
    if entry.mode == Mode::Move {
        lock(store()).clipboards.remove(&user());
    }
    Ok(out)
}

/// The target story of Copy to and Move to: `toComponent` (else the story's own) and `toStory`.
fn target(context: &Context, parameters: &Parameters, from: &Set) -> Result<(Set, String), LibError> {
    let component = text(parameters, "toComponent");
    let set = if component.is_empty() {
        from.clone()
    } else {
        super::find_set(context, &component, &text(parameters, "toRootId"))?
    };
    Ok((set, story_path(&text(parameters, "toStory"))?))
}

/// `copyTo#HempActivities`: the selected activities copied to another story, of this or another component, below its
/// row `after` (else at its end).
fn copy_activities_to(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    to(ec, parameters, Mode::Copy)
}

/// `moveTo#HempActivities`: the selected activities moved to another story, of this or another component, below its
/// row `after` (else at its end), keeping their ids and links.
fn move_activities_to(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    to(ec, parameters, Mode::Move)
}

fn to(ec: &ExecutionContext, parameters: &Parameters, mode: Mode) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let from_set = set_of(&context, parameters)?;
    let from_path = story_path(&text(parameters, "story"))?;
    let (to_set, to_path) = target(&context, parameters, &from_set)?;
    transfer(
        &context,
        &from_set,
        &from_path,
        &super::list(parameters, "activityIds"),
        &to_set,
        &to_path,
        &text(parameters, "after"),
        &text(parameters, "period"),
        mode,
    )
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
