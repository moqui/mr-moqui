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

//! Reading a HEMP set (plans/Dev-HEMP.md §5, H18): the component picker's list, the story tree from a component's
//! summary stories through `detail` links across components to any depth, a story's rows with their sentences ("*When
//! all items are picked,* **Packer** packs the shipment."), the actors with the activities that name each, the
//! requirement statements and ideas, the business case, the experience stories, and the links of an item both ways.
//! The files are read directly (a worktree root is never indexed); the index answers only the tags in implementation
//! files.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::{self, registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde::Serialize;
use serde_json::{json, Value as Json};

use super::{child_text, outline_of, qualified, read_file, read_only_reason, scope, set_of, sets, Set};
use crate::tier::Tier;
use crate::workspace::{flag, json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_components), get_components)?;
    registry.service_function(moqui_core::service_location!(get_story_tree), get_story_tree)?;
    registry.service_function(moqui_core::service_location!(get_story), get_story)?;
    registry.service_function(moqui_core::service_location!(get_actors), get_actors)?;
    registry.service_function(moqui_core::service_location!(get_requirements), get_requirements)?;
    registry.service_function(moqui_core::service_location!(get_business_case), get_business_case)?;
    registry.service_function(
        moqui_core::service_location!(get_activity_objectives),
        get_activity_objectives,
    )?;
    registry.service_function(moqui_core::service_location!(get_experience), get_experience)?;
    registry.service_function(moqui_core::service_location!(get_activities), get_activities)?;
    registry.service_function(moqui_core::service_location!(get_links), get_links)
}

// ---------------------------------------------------------------------------------------------------------------------
// The sentence of an activity, and a story's rows.

/// `names` joined as a sentence names them: `A`, `A and B`, `A, B and C`.
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An activity's sentence as Coarchy renders it (§3), in Markdown and plain: "*When all items are picked,* **Packer**
/// packs the shipment." `names` are its actors' names as shown.
pub(crate) fn sentence(condition: &str, names: &[String], action: &str) -> (String, String) {
    let condition = condition.trim().trim_end_matches([',', '.']);
    let action = action.trim().trim_end_matches('.');
    let mut markdown = String::new();
    let mut plain = String::new();
    if !condition.is_empty() {
        markdown.push_str(&format!("*{condition},* "));
        plain.push_str(&format!("{condition}, "));
    }
    if !names.is_empty() {
        let bold: Vec<String> = names.iter().map(|name| format!("**{name}**")).collect();
        markdown.push_str(&joined(&bold));
        plain.push_str(&joined(names));
    }
    if !action.is_empty() {
        if !names.is_empty() {
            markdown.push(' ');
            plain.push(' ');
        }
        markdown.push_str(action);
        plain.push_str(action);
    }
    let (markdown, plain) = (markdown.trim().to_string(), plain.trim().to_string());
    if plain.is_empty() {
        (markdown, plain)
    } else {
        (format!("{markdown}."), format!("{plain}."))
    }
}

/// A row of a story: an activity, a paragraph break, a period's heading or a supporting document, in file order.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    /// What an operation names the row by: an activity's id, else `@` and its element path (`@3`, `@2.1`).
    pub key: String,
    /// `activity`, `break`, `period` or `supporting`.
    pub kind: String,
    pub id: String,
    /// The actor ids as written (`Packer other:Shipper`).
    pub actors: String,
    /// The actors' names as shown (`Packer and Shipper`).
    pub actor_names: String,
    pub condition: String,
    pub action: String,
    pub phase: String,
    /// The detailed story as written (`story/PackShipment`), and with its component.
    pub detail: String,
    pub detail_reference: String,
    pub removed: bool,
    pub was: String,
    /// "*condition,* **Actor** action." and the same without the marks.
    pub sentence: String,
    pub text: String,
    /// The period of a time flow it is under (a period row's own name).
    pub period: String,
    /// The activity an alternate flow it is in follows.
    pub after: String,
    /// 0 in the primary flow, 1 in an alternate flow.
    pub depth: u8,
    /// A live activity's derived state (§3.6, [`super::state::State::key`]) and its words; empty for any other row.
    pub state: String,
    pub state_text: String,
}

/// The key of a row without an id.
fn path_key(path: &[usize]) -> String {
    format!(
        "@{}",
        path.iter().map(ToString::to_string).collect::<Vec<_>>().join(".")
    )
}

/// The rows of a story's outline in file order; `name_of` gives an actor token's name as shown.
pub(crate) fn story_rows(outline: &OutlineNode, component: &str, name_of: &dyn Fn(&str) -> String) -> Vec<Row> {
    let mut rows = Vec::new();
    collect_rows(outline, component, name_of, "", "", 0, &mut rows);
    rows
}

#[allow(clippy::too_many_arguments)]
fn collect_rows(
    parent: &OutlineNode,
    component: &str,
    name_of: &dyn Fn(&str) -> String,
    period: &str,
    after: &str,
    depth: u8,
    rows: &mut Vec<Row>,
) {
    for node in &parent.children {
        match node.name.as_str() {
            "activity" => rows.push(activity_row(node, component, name_of, period, after, depth)),
            "break" => rows.push(Row {
                key: path_key(&node.path),
                kind: "break".into(),
                period: period.into(),
                after: after.into(),
                depth,
                ..Row::default()
            }),
            "supporting" => {
                let file = node.attr("file").unwrap_or_default();
                rows.push(Row {
                    key: path_key(&node.path),
                    kind: "supporting".into(),
                    text: node
                        .attr("title")
                        .filter(|title| !title.is_empty())
                        .unwrap_or(file)
                        .to_string(),
                    detail: file.to_string(),
                    period: period.into(),
                    ..Row::default()
                });
            }
            "period" => {
                let name = node.attr("name").unwrap_or_default();
                rows.push(Row {
                    key: path_key(&node.path),
                    kind: "period".into(),
                    period: name.into(),
                    text: name.into(),
                    ..Row::default()
                });
                collect_rows(node, component, name_of, name, "", 0, rows);
            }
            "alternate" => {
                let after = node.attr("after").unwrap_or_default();
                collect_rows(node, component, name_of, period, after, depth + 1, rows);
            }
            _ => {}
        }
    }
}

fn activity_row(
    node: &OutlineNode,
    component: &str,
    name_of: &dyn Fn(&str) -> String,
    period: &str,
    after: &str,
    depth: u8,
) -> Row {
    let id = node.attr("id").unwrap_or_default().to_string();
    let actors = node
        .attr("actors")
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let names: Vec<String> = actors.split_whitespace().map(name_of).collect();
    let condition = child_text(node, "condition");
    let action = child_text(node, "action");
    let (markdown, plain) = sentence(&condition, &names, &action);
    let detail = node.attr("detail").unwrap_or_default().trim().to_string();
    Row {
        key: if id.is_empty() {
            path_key(&node.path)
        } else {
            id.clone()
        },
        kind: "activity".into(),
        detail_reference: qualified(&detail, component).map(|r| r.to_string()).unwrap_or_default(),
        detail,
        id,
        actor_names: joined(&names),
        actors,
        condition,
        action,
        phase: node.attr("phase").unwrap_or_default().to_string(),
        removed: node.attr("removed") == Some("true"),
        was: node.attr("was").unwrap_or_default().to_string(),
        sentence: markdown,
        text: plain,
        period: period.into(),
        after: after.into(),
        depth,
        ..Row::default()
    }
}

/// `rows` of the story `path` of `component` with each live activity's derived state set from `states`.
pub(crate) fn with_states(rows: &mut [Row], component: &str, path: &str, states: &super::state::States<'_>) {
    let story = super::file_ref(path);
    for row in rows
        .iter_mut()
        .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
    {
        let state = states.of(&format!("{component}:{story}#{}", row.id));
        row.state = state.key().to_string();
        row.state_text = state.text().to_string();
    }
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
            .any(|token| token == actor || token.rsplit(':').next() == Some(actor));
    let text_ok = filter.is_empty() || row.text.to_lowercase().contains(&filter.to_lowercase());
    actor_ok && text_ok
}

/// An Actor Definition as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActorDef {
    /// Its name without spaces.
    pub id: String,
    pub name: String,
    pub nature: String,
    pub description: String,
    pub removed: bool,
    pub was: String,
}

/// The actors of an `actors.xml` outline.
pub(crate) fn actors_of(outline: &OutlineNode) -> Vec<ActorDef> {
    outline
        .children
        .iter()
        .filter(|node| node.name == "actor")
        .filter_map(|node| {
            let name = node.attr("name")?.to_string();
            Some(ActorDef {
                id: hemp::actor_id(&name),
                name,
                nature: node.attr("nature").unwrap_or("person").to_string(),
                description: child_text(node, "description"),
                removed: node.attr("removed") == Some("true"),
                was: node.attr("was").unwrap_or_default().to_string(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The files of the sets in scope, read once a call.

/// The outlines read, by component and path: `None` for a file not there or that does not read.
type Outlines = HashMap<(String, String), Option<Rc<OutlineNode>>>;

/// The HEMP files of the sets a call reaches, each read and outlined once.
pub(crate) struct Catalog<'a> {
    context: &'a Context,
    pub sets: Vec<Set>,
    files: RefCell<Outlines>,
}

impl<'a> Catalog<'a> {
    pub(crate) fn new(context: &'a Context, of: &Set) -> Self {
        Self {
            context,
            sets: scope(context, of),
            files: RefCell::new(HashMap::new()),
        }
    }

    pub(crate) fn set(&self, component: &str) -> Option<&Set> {
        self.sets.iter().find(|set| set.component == component)
    }

    /// The outline of the file `path` (`story/X.xml`) of `component`, `None` when it is not there or does not read.
    pub(crate) fn outline(&self, component: &str, path: &str) -> Option<Rc<OutlineNode>> {
        let key = (component.to_string(), path.to_string());
        if let Some(found) = self.files.borrow().get(&key) {
            return found.clone();
        }
        let found = self
            .set(component)
            .and_then(|set| read_file(self.context, set, path).ok().flatten())
            .and_then(|loaded| outline_of(&loaded.text).ok())
            .map(Rc::new);
        self.files.borrow_mut().insert(key, found.clone());
        found
    }

    /// The name shown for the actor token `token` written in a file of `component` (`Packer`, `other:Packer`): its
    /// name in that component's `actors.xml`, else its id.
    pub(crate) fn actor_name(&self, component: &str, token: &str) -> String {
        let (owner, id) = token.split_once(':').unwrap_or((component, token));
        self.outline(owner, "actors.xml")
            .and_then(|actors| {
                actors_of(&actors)
                    .into_iter()
                    .find(|actor| actor.id == id)
                    .map(|actor| actor.name)
            })
            .unwrap_or_else(|| id.to_string())
    }

    /// The rows of the story `path` of `component`.
    pub(crate) fn rows(&self, component: &str, path: &str) -> Vec<Row> {
        self.outline(component, path)
            .map(|outline| story_rows(&outline, component, &|token| self.actor_name(component, token)))
            .unwrap_or_default()
    }

    /// The plain sentence of the activity `reference` (with its component), "removed" for a tombstone, `None` when it
    /// is not there.
    pub(crate) fn activity_text(&self, reference: &Reference) -> Option<String> {
        let component = reference.component.as_deref()?;
        let id = reference.id.as_deref()?;
        self.rows(component, &format!("{}.xml", reference.path))
            .into_iter()
            .find(|row| row.id == id)
            .map(|row| if row.removed { "removed".to_string() } else { row.text })
    }

    /// The title of the story `path` of `component`, its name when it has none.
    pub(crate) fn title(&self, component: &str, path: &str) -> String {
        self.outline(component, path)
            .and_then(|outline| outline.attr("title").map(str::to_string))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| super::file_ref(path).rsplit('/').next().unwrap_or(path).to_string())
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
        self.set(component)
            .map(|set| {
                super::names_in(set, "story")
                    .into_iter()
                    .map(|name| format!("story/{name}.xml"))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// An item's text for a list: its text, label, title or description.
pub(crate) fn item_text(node: &OutlineNode) -> String {
    if node.attr("removed") == Some("true") {
        return "removed".to_string();
    }
    let text = child_text(node, "text");
    if !text.is_empty() {
        return text;
    }
    node.attr("label")
        .or_else(|| node.attr("title"))
        .map(str::to_string)
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| child_text(node, "description"))
}

/// The links of an item as rows: type, the attribute and value as written, the reference with its component (for a
/// `ref`), and its target's summary.
fn link_rows(catalog: &Catalog<'_>, node: &OutlineNode, component: &str) -> Vec<Json> {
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
    all.sort_by_key(|set| (Some(&set.component) != default_site.as_ref(), !set.site, !set.indexed));
    let rows: Vec<Json> = all
        .iter()
        .map(|set| {
            let reason = read_only_reason(&context, set);
            json!({
                "component": set.component, "rootId": set.root_id, "path": set.relative(""), "site": set.site,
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
            "upstream": set.is_some_and(|set| !set.site),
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

/// `get#HempStory`: a story's rows in file order (§5, H34): each activity's id, actors, condition, action, phase,
/// detailed story, tombstone and earlier references, its sentence ("*condition,* **Actor** action."), the period of a
/// time flow and the activity an alternate flow follows, and its derived state (§3.6, [`super::state`]); breaks,
/// periods and supporting documents as rows of their own. `actor`, `text` and `state` filter the activities (and leave
/// the other rows out); tombstones are in `removedRows`, and
/// in `rows` too with `showRemoved`. Also the story's title and kind, its periods, the actors to filter by, and the
/// file's root, path and hash.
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
    let story = super::state::story_of_rows(&set.component, &path, &all);
    let (loaded_sets, existing) = super::state::load(&context, &catalog.sets, Some(&story));
    let states = super::state::States::new(&loaded_sets, existing.as_ref());
    with_states(&mut all, &set.component, &path, &states);
    let actor = text(parameters, "actor");
    let filter = text(parameters, "text");
    let show_removed = flag(parameters, "showRemoved");
    let rows: Vec<&Row> = all
        .iter()
        .filter(|row| show_removed || !row.removed)
        .filter(|row| passes(row, &actor, &filter))
        .filter(|row| {
            wanted.is_empty() || (row.kind == "activity" && wanted.iter().any(|state| state.key() == row.state))
        })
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
    for token in all.iter().flat_map(|row| row.actors.split_whitespace()) {
        if !actors.iter().any(|(id, _)| id == token) {
            actors.push((token.to_string(), catalog.actor_name(&set.component, token)));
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
    out.insert("rows".into(), json_value(&rows));
    out.insert("removedRows".into(), json_value(&removed));
    out.insert("periods".into(), json_value(&periods));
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

/// The activities of every story in scope that name the actor `id` of `component`: a token `id` in that component's
/// stories, `component:id` in another's. Each as reference, story, story title, id and sentence.
pub(crate) fn activities_naming(catalog: &Catalog<'_>, component: &str, id: &str) -> Vec<Json> {
    let mut found = Vec::new();
    for set in &catalog.sets {
        for path in catalog.stories(&set.component) {
            for row in catalog.rows(&set.component, &path) {
                if row.kind != "activity" || row.removed {
                    continue;
                }
                let names = row.actors.split_whitespace().any(|token| {
                    let (owner, name) = token.split_once(':').unwrap_or((&set.component, token));
                    owner == component && hemp::actor_id(name) == id
                });
                if names {
                    let story = super::file_ref(&path);
                    found.push(json!({
                        "reference": format!("{}:{story}#{}", set.component, row.id),
                        "component": set.component, "story": story,
                        "storyTitle": catalog.title(&set.component, &path), "id": row.id, "sentence": row.text,
                    }));
                }
            }
        }
    }
    found
}

/// `get#HempActors`: the Actor Definitions of a component (the glossary, §5): each actor's id, name, nature,
/// description, tombstone and earlier ids, and the activities of every story in scope that name it.
fn get_actors(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let rows: Vec<Json> = catalog
        .outline(&set.component, "actors.xml")
        .map(|outline| actors_of(&outline))
        .unwrap_or_default()
        .into_iter()
        .filter(|actor| show_removed || !actor.removed)
        .map(
            |super::read::ActorDef {
                 id,
                 name,
                 nature,
                 description,
                 removed,
                 was,
             }| {
                let activities = activities_naming(&catalog, &set.component, &id);
                json!({
                    "id": id, "name": name, "nature": nature, "description": description, "removed": removed,
                    "was": was, "reference": format!("{}:actors#{id}", set.component),
                    "activityCount": activities.len(), "activities": activities,
                })
            },
        )
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "actors.xml", &mut out);
    out.insert("actors".into(), json_value(&rows));
    Ok(out)
}

/// `get#HempRequirements`: the Requirement Statements and Ideas to Incorporate of a component, in file order: id, kind
/// (`requirement` or `idea`), text, an idea's status, tombstone, and the links with their activities' sentences.
fn get_requirements(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let rows: Vec<Json> = catalog
        .outline(&set.component, "requirements.xml")
        .map(|outline| {
            outline
                .children
                .iter()
                .filter(|node| matches!(node.name.as_str(), "requirement" | "idea"))
                .filter(|node| show_removed || node.attr("removed") != Some("true"))
                .map(|node| {
                    let id = node.attr("id").unwrap_or_default();
                    json!({
                        "id": id, "kind": node.name, "text": child_text(node, "text"),
                        "status": if node.name == "idea" { node.attr("status").unwrap_or("open") } else { "" },
                        "removed": node.attr("removed") == Some("true"),
                        "was": node.attr("was").unwrap_or_default(),
                        "reference": format!("{}:requirements#{id}", set.component),
                        "links": link_rows(&catalog, node, &set.component),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "requirements.xml", &mut out);
    out.insert("requirements".into(), json_value(&rows));
    Ok(out)
}

/// The objectives under `node` in file order, each with its depth and its parent's id.
fn objective_rows<'n>(
    node: &'n OutlineNode,
    depth: usize,
    parent: &str,
    into: &mut Vec<(&'n OutlineNode, usize, String)>,
) {
    for objective in node.children.iter().filter(|child| child.name == "objective") {
        into.push((objective, depth, parent.to_string()));
        objective_rows(objective, depth + 1, objective.attr("id").unwrap_or_default(), into);
    }
}

/// `get#HempBusinessCase`: the Business Case of a component (§5): its title and description, the narrative sections,
/// and the objectives, general ones with the detailed ones under them, each with its priority, tombstone, depth,
/// parent and the activities it links to with their sentences.
fn get_business_case(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "business-case.xml", &mut out);
    let outline = catalog.outline(&set.component, "business-case.xml");
    out.insert("exists".into(), Value::Bool(outline.is_some()));
    let Some(outline) = outline else {
        out.insert("narratives".into(), Value::List(Vec::new()));
        out.insert("objectives".into(), Value::List(Vec::new()));
        return Ok(out);
    };
    out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
    out.insert("description".into(), Value::string(child_text(&outline, "description")));
    let narratives: Vec<Json> = outline
        .children
        .iter()
        .filter(|node| node.name == "narrative")
        .map(|node| json!({"title": node.attr("title").unwrap_or_default(), "text": node.text.clone().unwrap_or_default()}))
        .collect();
    let mut found = Vec::new();
    objective_rows(&outline, 0, "", &mut found);
    let objectives: Vec<Json> = found
        .into_iter()
        .filter(|(node, ..)| show_removed || node.attr("removed") != Some("true"))
        .map(|(node, depth, parent)| {
            let id = node.attr("id").unwrap_or_default();
            json!({
                "id": id, "text": child_text(node, "text"), "priority": node.attr("priority").unwrap_or_default(),
                "removed": node.attr("removed") == Some("true"), "was": node.attr("was").unwrap_or_default(),
                "depth": depth, "parentId": parent, "reference": format!("{}:business-case#{id}", set.component),
                "links": link_rows(&catalog, node, &set.component),
            })
        })
        .collect();
    out.insert("narratives".into(), json_value(&narratives));
    out.insert("objectives".into(), json_value(&objectives));
    Ok(out)
}

/// `get#HempActivityObjectives`: the Objectives of an activity dialog (§5): every live objective of the component's
/// business case, with its depth and priority and whether it links to the activity `activity`.
fn get_activity_objectives(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let activity = qualified(&text(parameters, "activity"), &set.component)
        .filter(|activity| activity.id.is_some())
        .ok_or_else(|| LibError::new("name the activity by its reference (story/Name#id)"))?;
    let catalog = Catalog::new(&context, &set);
    let outline = catalog.outline(&set.component, "business-case.xml");
    let mut found = Vec::new();
    if let Some(outline) = &outline {
        objective_rows(outline, 0, "", &mut found);
    }
    let rows: Vec<Json> = found
        .into_iter()
        .filter(|(node, ..)| node.attr("removed") != Some("true"))
        .map(|(node, depth, parent)| {
            let linked = node.children.iter().any(|link| {
                link.name == "link"
                    && link.attr("type") == Some("objective")
                    && link
                        .attr("ref")
                        .and_then(|value| qualified(value, &set.component))
                        .as_ref()
                        == Some(&activity)
            });
            json!({
                "id": node.attr("id").unwrap_or_default(), "text": child_text(node, "text"),
                "priority": node.attr("priority").unwrap_or_default(), "depth": depth, "parentId": parent,
                "linked": linked,
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "business-case.xml", &mut out);
    out.insert("activity".into(), Value::string(activity.to_string()));
    out.insert(
        "activityText".into(),
        Value::string(catalog.activity_text(&activity).unwrap_or_default()),
    );
    out.insert(
        "linkedIds".into(),
        json_value(
            &rows
                .iter()
                .filter(|row| row["linked"] == json!(true))
                .map(|row| row["id"].clone())
                .collect::<Vec<_>>(),
        ),
    );
    out.insert("objectives".into(), json_value(&rows));
    Ok(out)
}

/// `get#HempExperience`: the Experience Stories of a component, one per actor (`stories`: actor, title, paragraph
/// count); with `actor`, that story's paragraphs too (id, text, tombstone, links).
fn get_experience(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let stories: Vec<Json> = super::names_in(&set, "experience")
        .into_iter()
        .map(|name| {
            let path = format!("experience/{name}.xml");
            let outline = catalog.outline(&set.component, &path);
            let actor = outline
                .as_ref()
                .and_then(|outline| outline.attr("actor").map(str::to_string))
                .unwrap_or_else(|| name.clone());
            json!({
                "name": name, "actor": actor, "actorName": catalog.actor_name(&set.component, &actor),
                "hash": hash_of(&context, &set, &path), "path": set.relative(&path),
                "title": outline.as_ref().and_then(|o| o.attr("title").map(str::to_string)).unwrap_or_default(),
                "paragraphCount": outline.as_ref().map_or(0, |o| o.children.iter()
                    .filter(|p| p.name == "paragraph" && p.attr("removed") != Some("true")).count()),
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("stories".into(), json_value(&stories));
    let actor = text(parameters, "actor");
    if !actor.is_empty() {
        let path = format!("experience/{actor}.xml");
        let outline = catalog
            .outline(&set.component, &path)
            .ok_or_else(|| LibError::new(format!("{}:experience/{actor} is not there", set.component)))?;
        let show_removed = flag(parameters, "showRemoved");
        let paragraphs: Vec<Json> = outline
            .children
            .iter()
            .filter(|node| node.name == "paragraph")
            .filter(|node| show_removed || node.attr("removed") != Some("true"))
            .map(|node| {
                let id = node.attr("id").unwrap_or_default();
                json!({
                    "id": id, "text": child_text(node, "text"), "removed": node.attr("removed") == Some("true"),
                    "reference": format!("{}:experience/{actor}#{id}", set.component),
                    "links": link_rows(&catalog, node, &set.component),
                })
            })
            .collect();
        out.insert("actor".into(), Value::string(&actor));
        out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
        out.insert("path".into(), Value::string(set.relative(&path)));
        out.insert("hash".into(), Value::string(hash_of(&context, &set, &path)));
        out.insert("paragraphs".into(), json_value(&paragraphs));
    }
    Ok(out)
}

/// The most activities `get#HempActivities` answers.
const MAX_ACTIVITIES: usize = 200;

/// An activity as a choice: its reference with its component, its story's title and its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActivityChoice {
    pub reference: String,
    pub component: String,
    pub story: String,
    pub story_title: String,
    pub id: String,
    pub sentence: String,
}

impl ActivityChoice {
    fn json(&self) -> Json {
        json!({
            "reference": self.reference, "component": self.component, "story": self.story,
            "storyTitle": self.story_title, "id": self.id, "sentence": self.sentence,
            "value": self.reference, "label": format!("{}: {}", self.story_title, self.sentence),
        })
    }
}

/// Whether an activity passes the search `needle` (lower case): in its story's title and sentence, or its reference
/// exactly.
pub(crate) fn activity_matches(choice: &ActivityChoice, needle: &str) -> bool {
    needle.is_empty()
        || choice.reference.to_lowercase() == needle
        || format!("{}: {}", choice.story_title, choice.sentence)
            .to_lowercase()
            .contains(needle)
}

/// The live activities of the stories of `set`, read from its files, in story and file order, those passing `needle`,
/// at most `limit` (`truncated` set when there were more).
fn activities_in_files(
    catalog: &Catalog<'_>,
    set: &Set,
    needle: &str,
    limit: usize,
    into: &mut Vec<ActivityChoice>,
    truncated: &mut bool,
) {
    for path in catalog.stories(&set.component) {
        let story = super::file_ref(&path).to_string();
        let title = catalog.title(&set.component, &path);
        for row in catalog.rows(&set.component, &path) {
            if row.kind != "activity" || row.removed || row.id.is_empty() {
                continue;
            }
            let choice = ActivityChoice {
                reference: format!("{}:{story}#{}", set.component, row.id),
                component: set.component.clone(),
                story: story.clone(),
                story_title: title.clone(),
                id: row.id.clone(),
                sentence: row.text.clone(),
            };
            if !activity_matches(&choice, needle) {
                continue;
            }
            if into.len() >= limit {
                *truncated = true;
                return;
            }
            into.push(choice);
        }
    }
}

/// The live activities of the indexed `components` from the artifact index whose sentence has `term` (any case), at
/// most `limit` and one more to tell it was cut, each with its sentence as the files show it; `None` when the index
/// cannot answer (not built, a query refused).
fn activities_in_index(
    context: &Context,
    catalog: &Catalog<'_>,
    components: &[String],
    term: &str,
    limit: usize,
) -> Option<Vec<ActivityChoice>> {
    use moqui_core::entity::Condition;
    if components.is_empty() || !moqui_devkit::index::is_built(&context.factory) {
        return None;
    }
    let mut conditions = vec![
        Condition::equals("artifactKind", Value::string("activity")),
        Condition::is_in(
            "component",
            components
                .iter()
                .map(|component| Value::string(component.as_str()))
                .collect(),
        ),
        Condition::not_equals("summary", Value::string(moqui_devkit::index::hemp::REMOVED_MARK)),
    ];
    // a `_` of the term matches any character here: the rows are matched exactly below
    let plain = term.trim().replace('%', "");
    if !plain.is_empty() {
        conditions.push(Condition::ignore_case(Condition::like(
            "summary",
            Value::string(format!("%{plain}%")),
        )));
    }
    let rows = context.facade.find("moqui.devtools.DevArtifact").and_then(|find| {
        find.disable_authz()
            .condition(Condition::and(conditions))
            .order_by("component", false)
            .order_by("filePath", false)
            .order_by("sequenceNum", false)
            .limit(i64::try_from(limit + 1).unwrap_or(i64::MAX))
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!("HEMP activities: the index was not read: {err}");
            return None;
        }
    };
    let needle = term.trim().to_lowercase();
    Some(
        rows.iter()
            .filter_map(|row| {
                let field = |name: &str| {
                    row.get(name)
                        .map(moqui_lib::object::to_plain_string)
                        .unwrap_or_default()
                };
                let reference = Reference::parse(&field("artifactName"))?;
                let component = reference.component.clone()?;
                let story = reference.file();
                Some(ActivityChoice {
                    reference: reference.to_string(),
                    story_title: catalog.title(&component, &format!("{}.xml", story.path)),
                    component,
                    story: story.path.clone(),
                    id: reference.id.clone().unwrap_or_default(),
                    // the sentence as the files show it (actors by name), the index's when the file does not read
                    sentence: catalog.activity_text(&reference).unwrap_or_else(|| field("summary")),
                })
            })
            .filter(|choice| choice.sentence.to_lowercase().contains(&needle) || activity_matches(choice, &needle))
            .collect(),
    )
}

/// `get#HempActivities`: the activities a link from a component may name (the activity pickers of §5 and §7): the live
/// activities of the stories of every set in scope (the component's own first), those whose story title or sentence has
/// `term` (any case), at most `limit` (30 by default, 200 at most) with `truncated` when there were more; from the
/// artifact index for the indexed sets when it is built (one query), and from the files for a worktree's sets and when
/// it is not. With `reference`, that one activity (the label of a picker's current value), none when it is not there.
fn get_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let limit = text(parameters, "limit")
        .trim()
        .parse::<usize>()
        .unwrap_or(30)
        .clamp(1, MAX_ACTIVITIES);
    let mut found: Vec<ActivityChoice> = Vec::new();
    let mut truncated = false;
    let asked = text(parameters, "reference");
    if !asked.trim().is_empty() {
        if let Some(reference) = qualified(&asked, &set.component).filter(|reference| reference.id.is_some()) {
            let component = reference.component.clone().unwrap_or_default();
            let path = format!("{}.xml", reference.path);
            if let Some(row) = catalog
                .rows(&component, &path)
                .into_iter()
                .find(|row| row.kind == "activity" && !row.removed && Some(&row.id) == reference.id.as_ref())
            {
                found.push(ActivityChoice {
                    reference: reference.to_string(),
                    component: component.clone(),
                    story: reference.path.clone(),
                    story_title: catalog.title(&component, &path),
                    id: row.id,
                    sentence: row.text,
                });
            }
        }
    } else {
        let term = text(parameters, "term");
        let needle = term.trim().to_lowercase();
        // the component's own set first, then the others in scope
        let mut sets: Vec<&Set> = catalog.sets.iter().collect();
        sets.sort_by_key(|other| other.component != set.component);
        let indexed: Vec<String> = sets
            .iter()
            .filter(|other| other.indexed)
            .map(|other| other.component.clone())
            .collect();
        let from_index = activities_in_index(&context, &catalog, &indexed, &term, limit);
        for other in sets {
            if found.len() >= limit {
                truncated = true;
                break;
            }
            match (&from_index, other.indexed) {
                (Some(rows), true) => {
                    for choice in rows.iter().filter(|choice| choice.component == other.component) {
                        if found.len() >= limit {
                            truncated = true;
                            break;
                        }
                        found.push(choice.clone());
                    }
                }
                _ => activities_in_files(&catalog, other, &needle, limit, &mut found, &mut truncated),
            }
        }
        if from_index.as_ref().is_some_and(|rows| rows.len() > limit) {
            truncated = true;
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert(
        "activities".into(),
        json_value(&found.iter().map(ActivityChoice::json).collect::<Vec<_>>()),
    );
    out.insert("truncated".into(), Value::Bool(truncated));
    Ok(out)
}

/// The id of the item a node is in: the nearest of it and its ancestors with an id (an actor's from its name), `None`
/// for the file.
fn owner_id(outline: &OutlineNode, path: &[usize]) -> Option<String> {
    for depth in (1..=path.len()).rev() {
        let node = super::at_path(outline, &path[..depth])?;
        if let Some(id) = node.attr("id") {
            return Some(id.to_string());
        }
        if node.name == "actor" {
            return node.attr("name").map(hemp::actor_id);
        }
    }
    None
}

/// The `hemp:` links of a board's text (Excalidraw JSON), each reference as written there (with its component).
fn board_references(text: &str) -> Vec<Reference> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\"hemp:") {
        rest = &rest[at + "\"hemp:".len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        if let Some(reference) = Reference::parse(&rest[..end]).filter(|reference| reference.component.is_some()) {
            found.push(reference);
        }
        rest = &rest[end..];
    }
    found
}

/// Every live link in the HEMP files and boards of the sets in scope that names a reference `matches` takes (with its
/// component): a `<link ref>`, an activity's `detail` and `actors`, a board's `hemp:` link; but in the files `skip`
/// takes (by component and path under `hemp/`). Each as type, from (the item or file it is under), its summary,
/// component, path and line. A tombstone's links are not counted: they are not its item's any more.
///
/// # Errors
///
/// Returns an error when a board cannot be read.
pub(crate) fn incoming_links(
    context: &Context,
    catalog: &Catalog<'_>,
    matches: &dyn Fn(&Reference) -> bool,
    skip: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<Json>, LibError> {
    let mut incoming: Vec<Json> = Vec::new();
    for other in &catalog.sets {
        for file in super::hemp_files(other) {
            if skip(&other.component, &file) {
                continue;
            }
            if file.ends_with(".excalidraw") {
                let Some(loaded) = read_file(context, other, &file)? else {
                    continue;
                };
                if board_references(&loaded.text).iter().any(matches) {
                    incoming.push(json!({
                        "type": "drawn", "from": format!("{}:{}", other.component, super::file_ref(&file)),
                        "summary": "", "component": other.component, "path": other.relative(&file),
                    }));
                }
                continue;
            }
            let Some(outline) = catalog.outline(&other.component, &file) else {
                continue;
            };
            let mut stack = vec![&*outline];
            while let Some(node) = stack.pop() {
                // a tombstone keeps its content, hidden: its links are not the item's links any more
                if node.attr("removed") == Some("true") {
                    continue;
                }
                stack.extend(node.children.iter());
                let mut named: Vec<(&str, Option<Reference>)> = Vec::new();
                if node.name == "link" {
                    named.push((
                        node.attr("type").unwrap_or_default(),
                        node.attr("ref").and_then(|value| qualified(value, &other.component)),
                    ));
                } else if node.name == "activity" {
                    named.push((
                        "detail",
                        node.attr("detail").and_then(|value| qualified(value, &other.component)),
                    ));
                    for token in node.attr("actors").unwrap_or_default().split_whitespace() {
                        let (owner, name) = token.split_once(':').unwrap_or((&other.component, token));
                        named.push((
                            "actors",
                            Some(Reference {
                                component: Some(owner.to_string()),
                                path: "actors".into(),
                                id: Some(hemp::actor_id(name)),
                            }),
                        ));
                    }
                }
                for (kind, reference) in named {
                    if !reference.as_ref().is_some_and(matches) {
                        continue;
                    }
                    let from = Reference {
                        component: Some(other.component.clone()),
                        path: super::file_ref(&file).to_string(),
                        id: owner_id(&outline, &node.path),
                    };
                    incoming.push(json!({
                        "type": kind, "from": from.to_string(), "summary": catalog.summary(&from),
                        "component": other.component, "path": other.relative(&file), "line": node.line,
                    }));
                }
            }
        }
    }
    Ok(incoming)
}

/// The implementation files whose tags name one of the HEMP items `index_ids` (their index ids), as `path:line`, from
/// the index for an indexed set when it is built; none otherwise (a worktree's tags are the check's to report).
pub(crate) fn tags_naming(context: &Context, set: &Set, index_ids: &[String]) -> Vec<String> {
    if !set.indexed || index_ids.is_empty() || !moqui_devkit::index::is_built(&context.factory) {
        return Vec::new();
    }
    use moqui_devkit::autodoc::source::{DbSource, DocIndex};
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    let ids: Vec<&str> = index_ids.iter().map(String::as_str).collect();
    match source.refs_of_type_ids(&ids, moqui_devkit::index::Direction::In, "hemp-tag") {
        Ok(entries) => entries
            .into_iter()
            .map(|entry| format!("{}:{}", entry.path, entry.line))
            .collect(),
        Err(err) => {
            tracing::error!("HEMP: the tags naming {} were not read: {err}", set.component);
            Vec::new()
        }
    }
}

/// `get#HempLinks`: the links of a HEMP item or file `reference` both ways (§3.3): `outgoing`, its own (an activity's
/// actors and detailed story, and its `<link>`s), `incoming`, every link in the HEMP files and boards of the sets in
/// scope that names it, and `tags`, the implementation files whose tag names it (from the index, for an indexed set).
fn get_links(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let (set, path, id) = super::links::item_of(&context, parameters)?;
    let target = Reference {
        component: Some(set.component.clone()),
        path: super::file_ref(&path).to_string(),
        id: id.clone(),
    };
    let catalog = Catalog::new(&context, &set);
    let mut outgoing: Vec<Json> = Vec::new();
    if let Some(outline) = catalog.outline(&set.component, &path) {
        let node = match &id {
            Some(id) => super::find_id(&outline, id),
            None => Some(&*outline),
        };
        if let Some(node) = node {
            if node.name == "activity" {
                for token in node.attr("actors").unwrap_or_default().split_whitespace() {
                    let (owner, name) = token.split_once(':').unwrap_or((&set.component, token));
                    outgoing.push(json!({
                        "type": "actors", "attribute": "actors", "target": token,
                        "reference": format!("{owner}:actors#{}", hemp::actor_id(name)),
                        "summary": catalog.actor_name(&set.component, token),
                    }));
                }
                if let Some(detail) = node.attr("detail").filter(|detail| !detail.trim().is_empty()) {
                    let reference = qualified(detail, &set.component);
                    outgoing.push(json!({
                        "type": "detail", "attribute": "detail", "target": detail,
                        "reference": reference.as_ref().map(ToString::to_string).unwrap_or_default(),
                        "summary": reference.as_ref().map(|r| catalog.summary(r)).unwrap_or_default(),
                    }));
                }
            }
            outgoing.extend(link_rows(&catalog, node, &set.component));
        }
    }
    let incoming = incoming_links(&context, &catalog, &|reference| reference == &target, &|_, _| false)?;
    let mut tags: Vec<Json> = Vec::new();
    if set.indexed && moqui_devkit::index::is_built(&context.factory) {
        use moqui_devkit::autodoc::source::{DbSource, DocIndex};
        let source = DbSource::new(std::sync::Arc::clone(&context.factory));
        let kind = match &id {
            Some(_) => catalog
                .outline(&set.component, &path)
                .and_then(|outline| super::links::kind_in(&outline, id.as_deref())),
            None => registry::file_of_path(&path).map(|file| file.kind),
        };
        if let Some(kind) = kind {
            let index_id = target.index_id(kind, &set.component);
            match source.refs_of_type(&index_id, moqui_devkit::index::Direction::In, "hemp-tag") {
                Ok(entries) => tags.extend(
                    entries
                        .into_iter()
                        .map(|entry| json!({"path": entry.path, "line": entry.line, "from": entry.from})),
                ),
                Err(err) => tracing::error!("HEMP links: the tags of {index_id} were not read: {err}"),
            }
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("reference".into(), Value::string(target.to_string()));
    out.insert("summary".into(), Value::string(catalog.summary(&target)));
    out.insert("outgoing".into(), json_value(&outgoing));
    out.insert("incoming".into(), json_value(&incoming));
    out.insert("tags".into(), json_value(&tags));
    Ok(out)
}
