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

//! Reading a HEMP set (plans/archive/Dev-HEMP.md §5, H18): the component picker's list, the story tree from a
//! component's summary stories through `detail` links across components to any depth, a story's rows with their
//! sentences ("*When all items are picked,* **Packer** packs the shipment."), the actors with the activities that name
//! each, the requirement statements and ideas, the business case, the experience stories, and the links of an item both
//! ways. The files are read directly (a worktree root is never indexed); the index answers only the tags in
//! implementation files. The single files' views are [`files`], the activity pickers' read [`activities`], the links
//! [`links`].
//!
//! What a story says is read by [`moqui_devkit::hemp::story`], which a server without Dev AIDE reads its loaded
//! components' stories with. Here is what is Dev AIDE's: the sets of its roots, worktrees among them ([`Catalog`]), and
//! what it adds to a row ([`Row`]).

use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::pin::PIN;
use moqui_devkit::hemp::story::{self, Stories, StoryFiles};
use moqui_devkit::hemp::{self, registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde::Serialize;
use serde_json::{json, Value as Json};

pub(crate) mod activities;
mod files;
mod links;

pub(crate) use files::activities_naming;
#[cfg(test)]
pub(crate) use links::file_tags;
pub(crate) use links::{incoming_links, tagged_references, tags_naming};
pub(crate) use moqui_devkit::hemp::story::{actors_of, ActorDef};

use super::{child_text, outline_of, qualified, read_file, read_only_reason, scope, set_of, sets, Set};
use crate::tier::Tier;
use crate::workspace::{flag, json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_components), get_components)?;
    registry.service_function(moqui_core::service_location!(get_story_tree), get_story_tree)?;
    registry.service_function(moqui_core::service_location!(get_story), get_story)?;
    files::register(registry)?;
    activities::register(registry)?;
    links::register(registry)
}

// ---------------------------------------------------------------------------------------------------------------------
// A story's rows.

/// A row of a story as read ([`story::Row`]), with what Dev AIDE adds to a live activity.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    #[serde(flatten)]
    pub read: story::Row,
    /// A live activity's derived state (§3.6, [`super::state::State::key`]) and its words; empty for any other row.
    pub state: String,
    pub state_text: String,
    /// How many links to a live activity are changed since ([`super::changed`]).
    pub changed: usize,
    /// The steps a live activity leads to ([`story::leads`]).
    pub leads: Vec<story::Lead>,
    /// The pages its `documents` links name, as written.
    pub pages: Vec<String>,
}

impl Deref for Row {
    type Target = story::Row;

    fn deref(&self) -> &story::Row {
        &self.read
    }
}

/// The rows of a story's outline in file order; `name_of` gives an actor token's name as shown.
pub(crate) fn story_rows(outline: &OutlineNode, component: &str, name_of: &dyn Fn(&str) -> String) -> Vec<Row> {
    story::story_rows(outline, component, name_of)
        .into_iter()
        .map(|read| Row { read, ..Row::default() })
        .collect()
}

/// `rows` of the story `path` of `component` with each live activity's derived state set from `states`, and how many
/// links to it are changed since from `pins`.
pub(crate) fn with_states(
    rows: &mut [Row],
    component: &str,
    path: &str,
    states: &super::state::States<'_>,
    pins: &super::changed::Pins<'_>,
) {
    let story = super::file_ref(path);
    for row in rows
        .iter_mut()
        .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
    {
        let reference = format!("{component}:{story}#{}", row.id);
        row.changed = pins.to(&reference);
        let state = states.of(&reference);
        row.state = state.key().to_string();
        row.state_text = state.text().to_string();
    }
}

/// The pages that the `documents` links of `node` name, as written.
fn pages_of(node: &OutlineNode) -> Vec<String> {
    node.children
        .iter()
        .filter(|link| link.name == "link" && link.attr("type") == Some("documents"))
        .filter_map(|link| link.attr("file"))
        .map(str::to_string)
        .collect()
}

/// The states of the parameter `state` (keys or words, a list or separated by commas), none for no filter.
///
/// # Errors
///
/// Returns an error naming a value that is no state.
pub(crate) fn state_filter(parameters: &Parameters) -> Result<Vec<super::state::State>, LibError> {
    let raw = match parameters.get("state") {
        Some(Value::List(_)) => super::list(parameters, "state"),
        _ => text(parameters, "state")
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
    };
    raw.iter()
        .map(|value| {
            super::state::State::parse(value).ok_or_else(|| {
                LibError::new(format!(
                    "{value} is no state: {}",
                    super::state::State::ALL.map(super::state::State::key).join(", ")
                ))
            })
        })
        .collect()
}

/// Whether `row` passes the filters: an actor id (a token naming it, with or without a component) and a text (in its
/// sentence, any case). A row that is no activity passes only with no filter.
pub(crate) fn passes(row: &Row, actor: &str, filter: &str) -> bool {
    if actor.is_empty() && filter.is_empty() {
        return true;
    }
    if row.kind != "activity" {
        return false;
    }
    let actor_ok = actor.is_empty()
        || row
            .actors
            .split_whitespace()
            .any(|named| named == actor || named.rsplit(':').next() == Some(actor));
    let text_ok = filter.is_empty() || row.text.to_lowercase().contains(&filter.to_lowercase());
    actor_ok && text_ok
}

// ---------------------------------------------------------------------------------------------------------------------
// The files of the sets in scope, read once a call.

/// The HEMP files of the sets a call reaches, each read and outlined once.
pub(crate) struct Catalog<'a> {
    context: &'a Context,
    pub sets: Vec<Set>,
    read: Stories,
}

impl StoryFiles for Catalog<'_> {
    fn components(&self) -> Vec<String> {
        self.sets.iter().map(|set| set.component.clone()).collect()
    }

    fn stories(&self, component: &str) -> Vec<String> {
        self.set(component)
            .map(|set| {
                super::names_in(set, "story")
                    .into_iter()
                    .map(|name| format!("story/{name}.xml"))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn text(&self, component: &str, path: &str) -> Option<String> {
        let loaded = read_file(self.context, self.set(component)?, path).ok().flatten()?;
        Some(loaded.text)
    }
}

impl<'a> Catalog<'a> {
    pub(crate) fn new(context: &'a Context, of: &Set) -> Self {
        Self {
            context,
            sets: scope(context, of),
            read: Stories::default(),
        }
    }

    /// Where the story or the activity `reference` (with its component) is: itself, or the one that was there before a
    /// move or a rename ([`super::present`]). What names nothing stays as it is.
    pub(crate) fn present(&self, reference: &Reference) -> Reference {
        self.read.present(self, reference)
    }

    pub(crate) fn set(&self, component: &str) -> Option<&Set> {
        self.sets.iter().find(|set| set.component == component)
    }

    /// The outline of the file `path` (`story/X.xml`) of `component`, `None` when it is not there or does not read.
    pub(crate) fn outline(&self, component: &str, path: &str) -> Option<Rc<OutlineNode>> {
        self.read.outline(self, component, path)
    }

    /// The name shown for the actor token `token` written in a file of `component` (`Packer`, `other:Packer`): its
    /// name in that component's `actors.xml`, else its id.
    pub(crate) fn actor_name(&self, component: &str, token: &str) -> String {
        self.read.actor_name(self, component, token)
    }

    /// [`Catalog::present`] of the reference `written` (with its component), as text; as it is when it is none.
    pub(crate) fn present_text(&self, written: &str) -> String {
        Reference::parse(written).map_or_else(|| written.to_string(), |named| self.present(&named).to_string())
    }

    /// The rows of the story `path` of `component`.
    pub(crate) fn rows(&self, component: &str, path: &str) -> Vec<Row> {
        self.outline(component, path)
            .map(|outline| story_rows(&outline, component, &|token| self.actor_name(component, token)))
            .unwrap_or_default()
    }

    /// The plain sentence of the activity `reference` (with its component), "removed" for a tombstone, `None` when it
    /// is not there. An earlier reference is that of the activity's present one.
    pub(crate) fn activity_text(&self, reference: &Reference) -> Option<String> {
        let reference = &self.present(reference);
        let component = reference.component.as_deref()?;
        let id = reference.id.as_deref()?;
        self.rows(component, &format!("{}.xml", reference.path))
            .into_iter()
            .find(|row| row.id == id)
            .map(|row| {
                if row.removed {
                    "removed".to_string()
                } else {
                    row.read.text
                }
            })
    }

    /// The title of the story `path` of `component`, its name when it has none.
    pub(crate) fn title(&self, component: &str, path: &str) -> String {
        self.read.title(self, component, path)
    }

    /// The summary of a HEMP item or file for a list: an activity's sentence, an actor's name, an item's text or label,
    /// a file's title.
    pub(crate) fn summary(&self, reference: &Reference) -> String {
        let Some(component) = reference.component.as_deref() else {
            return String::new();
        };
        let path = format!("{}.xml", reference.path);
        let Some(id) = reference.id.as_deref() else {
            return self.title(component, &path);
        };
        if reference.path == "actors" {
            return self.actor_name(component, id);
        }
        if reference.dir() == Some("story") {
            return self.activity_text(reference).unwrap_or_default();
        }
        self.outline(component, &path)
            .and_then(|outline| super::find_id(&outline, id).map(item_text))
            .unwrap_or_default()
    }

    /// The stories of `component`, by path (`story/X.xml`).
    pub(crate) fn stories(&self, component: &str) -> Vec<String> {
        StoryFiles::stories(self, component)
    }
}

/// An item's text for a list: its text, label, title or description, and the title first where an item has both (a style
/// rule, an environment, a migration item), as in the index.
pub(crate) fn item_text(node: &OutlineNode) -> String {
    if node.attr("removed") == Some("true") {
        return "removed".to_string();
    }
    let text = child_text(node, "text");
    let named = matches!(node.name.as_str(), "rule" | "environment" | "migration") && node.attr("title").is_some();
    if !text.is_empty() && !named {
        return text;
    }
    node.attr("label")
        .or_else(|| node.attr("title"))
        .map(str::to_string)
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| child_text(node, "description"))
}

/// The links of an item as rows: type, the attribute and value as written, the reference with its component (for a
/// `ref`), its target's summary, and whether that is an activity changed since.
pub(crate) fn link_rows(catalog: &Catalog<'_>, node: &OutlineNode, component: &str) -> Vec<Json> {
    let now = super::changed::Now::default();
    node.children
        .iter()
        .filter(|link| link.name == "link")
        .map(|link| {
            let kind = link.attr("type").unwrap_or_default();
            let (attribute, value) = ["ref", "artifact", "file"]
                .iter()
                .find_map(|name| link.attr(name).map(|value| (*name, value.to_string())))
                .unwrap_or(("", String::new()));
            let reference = (attribute == "ref").then(|| qualified(&value, component)).flatten();
            json!({
                "type": kind, "attribute": attribute, "target": value,
                "reference": reference.as_ref().map(ToString::to_string).unwrap_or_default(),
                "summary": reference.as_ref().map(|r| catalog.summary(r)).unwrap_or_default(),
                "changed": reference.as_ref().is_some_and(|r| now.differs(catalog, link.attr(PIN), r)),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// The answer's common part: the set's component, root and whether it is read only, and why.
pub(crate) fn header(context: &Context, set: &Set, out: &mut Parameters) {
    let reason = read_only_reason(context, set);
    out.insert("component".into(), Value::string(&set.component));
    out.insert("rootId".into(), Value::string(&set.root_id));
    out.insert("readOnly".into(), Value::Bool(reason.is_some()));
    out.insert("readOnlyReason".into(), Value::string(reason.unwrap_or_default()));
}

/// The hash of the set's file `path` under `hemp/` as read now, "" when it is not there or cannot be read: what a
/// screen gives back with a write, so a file changed since is refused (`check_hash`).
pub(crate) fn hash_of(context: &Context, set: &Set, path: &str) -> String {
    match read_file(context, set, path) {
        Ok(Some(loaded)) => loaded.hash,
        Ok(None) => String::new(),
        Err(err) => {
            tracing::error!("HEMP: {}:{path} was not read for its hash: {err}", set.component);
            String::new()
        }
    }
}

/// The answer's `path` and `hash` of the set's file `path` under `hemp/`.
fn file_parts(context: &Context, set: &Set, path: &str, out: &mut Parameters) {
    out.insert("path".into(), Value::string(set.relative(path)));
    out.insert("hash".into(), Value::string(hash_of(context, set, path)));
}

/// `get#HempComponents`: the component picker's list (§4, D17): every component with a `hemp/` set and every site
/// component, the site components first, each with its root, whether it has a set, and whether it is read only (an
/// upstream component, for one who may not edit upstream) and why.
fn get_components(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut all = sets(&context);
    let default_site = context.settings.default_site().map(str::to_string);
    all.sort_by_key(|set| (Some(&set.component) != default_site.as_ref(), !set.own, !set.indexed));
    let rows: Vec<Json> = all
        .iter()
        .map(|set| {
            let reason = read_only_reason(&context, set);
            json!({
                "component": set.component, "rootId": set.root_id, "path": set.relative(""), "site": set.site,
                "developed": set.own && !set.site,
                "hasHemp": set.has_hemp, "indexed": set.indexed, "readOnly": reason.is_some(),
                "readOnlyReason": reason.unwrap_or_default(),
                "label": if set.indexed { set.component.clone() } else { format!("{} ({})", set.component, set.root_id) },
            })
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("components".into(), json_value(&rows));
    out.insert("siteComponent".into(), Value::string(default_site.unwrap_or_default()));
    Ok(out)
}

/// A story of the tree: where it is and how it was reached.
struct TreeWalk<'c, 'a> {
    catalog: &'c Catalog<'a>,
    rows: Vec<Json>,
    /// The stories already shown: a story reached twice is shown once more, not expanded (H18's visited set).
    shown: HashSet<String>,
}

impl TreeWalk<'_, '_> {
    /// The story `reference` (a file reference with its component) at `depth`, reached from `parent`'s activity
    /// `activity`, and its detailed stories under it; `on_way` the stories above it, for a loop.
    fn story(
        &mut self,
        reference: &Reference,
        depth: usize,
        parent: Option<(&Reference, &Row)>,
        on_way: &mut Vec<String>,
    ) {
        let key = reference.to_string();
        let component = reference.component.clone().unwrap_or_default();
        let path = format!("{}.xml", reference.path);
        let outline = self.catalog.outline(&component, &path);
        let in_scope = self.catalog.set(&component).is_some();
        let looped = on_way.contains(&key);
        let repeated = !looped && self.shown.contains(&key);
        let set = self.catalog.set(&component);
        self.rows.push(json!({
            "reference": key, "component": component, "path": reference.path, "name": reference.name(),
            "rootId": set.map(|set| set.root_id.clone()).unwrap_or_default(),
            "title": if outline.is_some() { self.catalog.title(&component, &path) } else { reference.name().to_string() },
            "kind": outline.as_ref().and_then(|o| o.attr("kind").map(str::to_string)).unwrap_or_else(|| "story".into()),
            "depth": depth,
            "parent": parent.map(|(story, _)| story.to_string()).unwrap_or_default(),
            "activityId": parent.map(|(_, row)| row.id.clone()).unwrap_or_default(),
            "activity": parent.map(|(_, row)| row.text.clone()).unwrap_or_default(),
            "upstream": set.is_some_and(|set| !set.own),
            "missing": in_scope && outline.is_none(),
            "notLoaded": !in_scope,
            "repeated": repeated,
            "loop": looped,
        }));
        if looped || repeated || outline.is_none() {
            return;
        }
        self.shown.insert(key.clone());
        on_way.push(key);
        for row in self.catalog.rows(&component, &path) {
            if row.kind != "activity" || row.removed || row.detail_reference.is_empty() {
                continue;
            }
            let Some(detail) = Reference::parse(&row.detail_reference) else {
                continue;
            };
            self.story(&detail.file(), depth + 1, Some((reference, &row)), on_way);
        }
        on_way.pop();
    }
}

// hemp: dev-aide:outline/StoryFind
/// `get#HempStoryTree`: the stories of a component as the tree their `detail` links make (H18, §5): from each summary
/// story (a story no other story of the component details) through its high-level activities to the detailed stories,
/// in any component, to any depth; a story reached twice is shown again as `repeated` and not expanded, one that leads
/// back to itself as a `loop`, one not there as `missing`, and one in a component not loaded as `notLoaded`. A row per
/// story, with its depth, the story and activity it was reached from, and whether it is upstream. Time flows come
/// after the stories.
fn get_story_tree(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let stories = catalog.stories(&set.component);
    let detailed: HashSet<String> = stories
        .iter()
        .flat_map(|path| catalog.rows(&set.component, path))
        .filter(|row| row.kind == "activity" && !row.removed)
        .filter_map(|row| Reference::parse(&row.detail_reference).map(|r| r.file().to_string()))
        .collect();
    let mut roots: Vec<(bool, String, Reference)> = stories
        .iter()
        .map(|path| Reference {
            component: Some(set.component.clone()),
            path: super::file_ref(path).to_string(),
            id: None,
        })
        .filter(|reference| !detailed.contains(&reference.to_string()))
        .map(|reference| {
            let path = format!("{}.xml", reference.path);
            let time_flow = catalog
                .outline(&set.component, &path)
                .is_some_and(|outline| outline.attr("kind") == Some("time-flow"));
            (time_flow, catalog.title(&set.component, &path), reference)
        })
        .collect();
    roots.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut walk = TreeWalk {
        catalog: &catalog,
        rows: Vec::new(),
        shown: HashSet::new(),
    };
    for (_, _, reference) in &roots {
        walk.story(reference, 0, None, &mut Vec::new());
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("stories".into(), json_value(&walk.rows));
    Ok(out)
}

// hemp: dev-aide:outline/StoryEditor dev-aide:outline/StoryView
/// `get#HempStory`: a story's rows in file order (§5, H34): each activity's id, actors, condition, action, phase,
/// detailed story, tombstone and earlier references, its sentence ("*condition,* **Actor** action."), the period of a
/// time flow and the activity an alternate flow follows, and its derived state (§3.6, [`super::state`]); breaks,
/// periods and supporting documents as rows of their own; and how many links to it are changed since (`changed`,
/// [`super::changed`]), the steps it leads to and the pages that document it. `actor`, `text`, `state` and `changedOnly` filter the activities (and leave the other rows
/// out); tombstones are in `removedRows`, and in `rows` too with `showRemoved`. Also the story's title and kind, its
/// periods, the actors to filter by, and the file's root, path and hash.
fn get_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let path = super::story_path(&text(parameters, "story"))?;
    let loaded = super::require_file(&context, &set, &path)?;
    let outline = outline_of(&loaded.text)?;
    if outline.name != "process-story" {
        return Err(LibError::new(format!("{path} is no process story")));
    }
    let wanted = state_filter(parameters)?;
    let catalog = Catalog::new(&context, &set);
    let mut all = story_rows(&outline, &set.component, &|token| {
        catalog.actor_name(&set.component, token)
    });
    // the story parsed once: its rows are what the state reads of it
    let story = super::state::story_of_rows(&set.component, &path, outline.attr("was").unwrap_or_default(), &all);
    let (loaded_sets, existing) = super::state::load(&context, &catalog.sets, Some(&story));
    let states = super::state::States::new(&loaded_sets, existing.as_ref());
    let pins = super::changed::Pins::new(&loaded_sets);
    with_states(&mut all, &set.component, &path, &states, &pins);
    let mut leads = story::leads(&outline);
    for row in all.iter_mut().filter(|row| row.kind == "activity" && !row.removed) {
        row.leads = leads.remove(&row.read.key).unwrap_or_default();
        row.pages = super::find_id(&outline, &row.read.id).map(pages_of).unwrap_or_default();
    }
    let actor = text(parameters, "actor");
    let filter = text(parameters, "text");
    let show_removed = flag(parameters, "showRemoved");
    let changed_only = flag(parameters, "changedOnly");
    let rows: Vec<&Row> = all
        .iter()
        .filter(|row| show_removed || !row.removed)
        .filter(|row| passes(row, &actor, &filter))
        .filter(|row| {
            wanted.is_empty() || (row.kind == "activity" && wanted.iter().any(|state| state.key() == row.state))
        })
        .filter(|row| !changed_only || row.changed > 0)
        .collect();
    let removed: Vec<&Row> = all.iter().filter(|row| row.removed).collect();
    let periods: Vec<&str> = all
        .iter()
        .filter(|row| row.kind == "period")
        .map(|row| row.period.as_str())
        .collect();
    let mut actors: Vec<(String, String)> = catalog
        .outline(&set.component, "actors.xml")
        .map(|outline| {
            actors_of(&outline)
                .into_iter()
                .filter(|actor| !actor.removed)
                .map(|actor| (actor.id, actor.name))
                .collect()
        })
        .unwrap_or_default();
    for named in all.iter().flat_map(|row| row.actors.split_whitespace()) {
        if !actors.iter().any(|(id, _)| id == named) {
            actors.push((named.to_string(), catalog.actor_name(&set.component, named)));
        }
    }
    let reference = Reference {
        component: Some(set.component.clone()),
        path: super::file_ref(&path).to_string(),
        id: None,
    };
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("reference".into(), Value::string(reference.to_string()));
    out.insert("story".into(), Value::string(reference.name()));
    out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
    out.insert("kind".into(), Value::string(outline.attr("kind").unwrap_or("story")));
    out.insert("description".into(), Value::string(child_text(&outline, "description")));
    out.insert("path".into(), Value::string(set.relative(&path)));
    out.insert("hash".into(), Value::string(&loaded.hash));
    // the component's actors.xml as read, for a New actor of the editor
    out.insert(
        "actorsHash".into(),
        Value::string(hash_of(&context, &set, "actors.xml")),
    );
    out.insert("rows".into(), json_value(&rows));
    out.insert("removedRows".into(), json_value(&removed));
    out.insert("periods".into(), json_value(&periods));
    out.insert("pages".into(), json_value(&pages_of(&outline)));
    out.insert(
        "actors".into(),
        json_value(
            &actors
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name}))
                .collect::<Vec<_>>(),
        ),
    );
    Ok(out)
}
