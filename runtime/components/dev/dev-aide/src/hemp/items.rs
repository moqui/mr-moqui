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

//! The operations of the HEMP files other than stories (plans/archive/Dev-HEMP.md §3, §5): the Actor Definitions (add,
//! edit, delete refused while an activity names the actor, as in Coarchy; rename is [`super::rename`]), the Requirement
//! Statements and Ideas to Incorporate (an idea's status), the Business Case (its narratives, and its objectives,
//! general with detailed ones under them, each with a priority of its own), the Experience Stories and their
//! paragraphs, and the delete (a tombstone, §3.2) and restore of any item. A file that is not there yet is made by the
//! first item put in it.

use std::collections::BTreeSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};

use super::changes::{self, FileChange};
use super::ids::new_id;
use super::read::{activities_naming, actors_of, Catalog};
use super::{apply, at_path, attr, child, esc, find_id, given, outline_of, read_file, says_already, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{text, Context};

// hemp: dev-aide:outline/Actors dev-aide:outline/Statements dev-aide:outline/BusinessCase dev-aide:outline/Experience
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(create_actor), create_actor)?;
    registry.service_function(moqui_core::service_location!(update_actor), update_actor)?;
    registry.service_function(moqui_core::service_location!(delete_actor), delete_actor)?;
    registry.service_function(moqui_core::service_location!(create_requirement), create_requirement)?;
    registry.service_function(moqui_core::service_location!(update_requirement), update_requirement)?;
    registry.service_function(
        moqui_core::service_location!(update_business_case),
        update_business_case,
    )?;
    registry.service_function(moqui_core::service_location!(set_narrative), set_narrative)?;
    registry.service_function(moqui_core::service_location!(remove_narrative), remove_narrative)?;
    registry.service_function(moqui_core::service_location!(create_objective), create_objective)?;
    registry.service_function(moqui_core::service_location!(update_objective), update_objective)?;
    registry.service_function(
        moqui_core::service_location!(create_experience_story),
        create_experience_story,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_experience_story),
        update_experience_story,
    )?;
    registry.service_function(
        moqui_core::service_location!(delete_experience_story),
        delete_experience_story,
    )?;
    registry.service_function(moqui_core::service_location!(create_paragraph), create_paragraph)?;
    registry.service_function(moqui_core::service_location!(update_paragraph), update_paragraph)?;
    registry.service_function(moqui_core::service_location!(delete_item), delete_item)?;
    registry.service_function(moqui_core::service_location!(restore_item), restore_item)
}

/// The natures of an actor (`mr-hemp.xsd`).
const NATURES: &[&str] = &["person", "system", "organization"];

/// The statuses of an idea.
const IDEA_STATUSES: &[&str] = &["open", "incorporated"];

/// The text of a new HEMP file of the root element `root`, with `attributes` (each name and value, written when not
/// empty).
pub(crate) fn new_file_text(root: &str, attributes: &[(&str, &str)]) -> String {
    let mut head = format!("<{root}");
    for (name, value) in attributes {
        if !value.is_empty() {
            head.push_str(&format!(" {name}=\"{}\"", attr(value)));
        }
    }
    // the root on one line: a continuation line's indent would be taken for the file's indent unit
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{head} xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-hemp.xsd\">\n</{root}>\n"
    )
}

/// `text` with the element at `path`'s child `name` set to `value`: its text set, added (first, or last with
/// `first` false) or removed for an empty value. What it says already is left as it is written ([`says_already`]).
pub(crate) fn set_child_text(
    text: &str,
    path: &[usize],
    name: &str,
    value: &str,
    first: bool,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = at_path(&outline, path).ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    let value = value.trim();
    let op = match (child(node, name), value.is_empty()) {
        (Some(element), true) => Op::Remove {
            at: Locator::Path(element.path.clone()),
        },
        (None, true) => return Ok(text.to_string()),
        (Some(_), false) if says_already(node, name, value) => return Ok(text.to_string()),
        (Some(element), false) => Op::SetText {
            at: Locator::Path(element.path.clone()),
            text: value.to_string(),
        },
        (None, false) => {
            let xml = format!("<{name}>{}</{name}>", esc(value));
            // after a description, which is first where it is
            match child(node, "description").filter(|_| name != "description" && first) {
                Some(description) => Op::Insert {
                    at: Locator::Path(description.path.clone()),
                    position: Position::After,
                    xml,
                },
                None => Op::Insert {
                    at: Locator::Path(node.path.clone()),
                    position: if first { Position::First } else { Position::Last },
                    xml,
                },
            }
        }
    };
    apply(text, &[op])
}

/// `text` with the attribute `name` of the element at `path` set, or removed for an empty value.
pub(crate) fn set_attribute(text: &str, path: &[usize], name: &str, value: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = at_path(&outline, path).ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    let value = value.trim();
    if value.is_empty() {
        if node.attr(name).is_none() {
            return Ok(text.to_string());
        }
        return apply(
            text,
            &[Op::RemoveAttribute {
                at: Locator::Path(path.to_vec()),
                name: name.to_string(),
            }],
        );
    }
    apply(
        text,
        &[Op::SetAttribute {
            at: Locator::Path(path.to_vec()),
            name: name.to_string(),
            value: value.to_string(),
        }],
    )
}

/// `text` (a file of `root`, or a new one for `None`) with `xml` put in: below the item `after`, else at the end of the
/// item `parent` (the root for `None`).
pub(crate) fn add_item(
    text: Option<&str>,
    root: &str,
    root_attributes: &[(&str, &str)],
    parent: Option<&str>,
    after: Option<&str>,
    xml: &str,
) -> Result<String, LibError> {
    let text = text.map_or_else(|| new_file_text(root, root_attributes), str::to_string);
    let outline = outline_of(&text)?;
    if outline.name != root {
        return Err(LibError::new(format!("the file is a {}, not a {root}", outline.name)));
    }
    let (at, position) = match (after, parent) {
        (Some(after), _) => {
            let node = find_id(&outline, after).ok_or_else(|| LibError::new(format!("no item {after} in the file")))?;
            (node.path.clone(), Position::After)
        }
        (None, Some(parent)) => {
            let node =
                find_id(&outline, parent).ok_or_else(|| LibError::new(format!("no item {parent} in the file")))?;
            if node.attr("removed") == Some("true") {
                return Err(LibError::new(format!("{parent} is removed")));
            }
            (node.path.clone(), Position::Last)
        }
        (None, None) => (Vec::new(), Position::Last),
    };
    apply(
        &text,
        &[Op::Insert {
            at: Locator::Path(at),
            position,
            xml: xml.to_string(),
        }],
    )
}

/// An item's XML: `<element id=".." attrs..><text>..</text></element>`.
pub(crate) fn item_xml(element: &str, id: &str, attributes: &[(&str, &str)], body: &str) -> String {
    let mut xml = format!("<{element} id=\"{}\"", attr(id));
    for (name, value) in attributes {
        if !value.is_empty() {
            xml.push_str(&format!(" {name}=\"{}\"", attr(value)));
        }
    }
    if body.trim().is_empty() {
        xml.push_str("/>");
    } else {
        xml.push_str(&format!("><text>{}</text></{element}>", esc(body.trim())));
    }
    xml
}

/// The live item `id` of a file's outline.
pub(crate) fn live_item<'a>(outline: &'a OutlineNode, id: &str) -> Result<&'a OutlineNode, LibError> {
    let node = find_id(outline, id).ok_or_else(|| LibError::new(format!("there is no item {id} in the file")))?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!("{id} is removed: restore it first")));
    }
    Ok(node)
}

/// `text` with the item `id`'s `text` child set when `body` is given, and each of `attributes` given set (removed for
/// an empty value).
pub(crate) fn update_item_text(
    text: &str,
    id: &str,
    body: Option<&str>,
    attributes: &[(&str, Option<&str>)],
) -> Result<String, LibError> {
    let mut current = text.to_string();
    for (name, value) in attributes {
        if let Some(value) = value {
            let path = live_item(&outline_of(&current)?, id)?.path.clone();
            current = set_attribute(&current, &path, name, value)?;
        }
    }
    if let Some(body) = body {
        let outline = outline_of(&current)?;
        let node = live_item(&outline, id)?;
        // a review item's text is after its links; every other item's first
        let first = node.name != "item";
        current = set_child_text(&current, &node.path.clone(), "text", body, first)?;
    }
    Ok(current)
}

/// `text` with the item `id` left as its tombstone (§3.2): marked `removed="true"`, its content (text, links, an
/// actor's name, which is its id) kept and hidden, so Restore is undoing it. Refused while live items of its own are
/// under it (a general objective's detailed ones), which the index would no longer read.
pub(crate) fn tombstone_text(text: &str, id: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = if outline.name == "actors" {
        let node = actor_node(&outline, id)?;
        if node.attr("removed") == Some("true") {
            return Err(LibError::new(format!("{id} is removed already")));
        }
        node
    } else {
        live_item(&outline, id)?
    };
    if node
        .children
        .iter()
        .any(|child| child.attr("id").is_some() && child.attr("removed") != Some("true"))
    {
        return Err(LibError::new(format!(
            "{id} has items under it: delete or move them first"
        )));
    }
    apply(
        text,
        &[Op::SetAttribute {
            at: Locator::Path(node.path.clone()),
            name: "removed".into(),
            value: "true".into(),
        }],
    )
}

/// `text` with the tombstone `id` restored: its `removed` dropped, its content as it was kept.
pub(crate) fn restore_item_text(text: &str, id: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = if outline.name == "actors" {
        actor_node(&outline, id)?
    } else {
        find_id(&outline, id).ok_or_else(|| LibError::new(format!("there is no item {id} in the file")))?
    };
    if node.attr("removed") != Some("true") {
        return Err(LibError::new(format!("{id} is not removed")));
    }
    apply(
        text,
        &[Op::RemoveAttribute {
            at: Locator::Path(node.path.clone()),
            name: "removed".into(),
        }],
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// Actors.

/// The actor of id `id` (its name without spaces).
pub(crate) fn actor_node<'a>(outline: &'a OutlineNode, id: &str) -> Result<&'a OutlineNode, LibError> {
    outline
        .children
        .iter()
        .find(|node| node.name == "actor" && node.attr("name").map(hemp::actor_id).as_deref() == Some(id))
        .ok_or_else(|| LibError::new(format!("there is no actor {id}")))
}

/// Refuse `name` as the name a user gives an actor of `outline` (an `actors.xml`, none when it is not there yet): an
/// empty one, "System", which is no actor (`hemp.story.system-actor`), and one that differs from another actor's by
/// capitals and spaces only, a tombstone's too, which the message names. `own` is the id of the actor renamed, whose
/// own name may change so.
///
/// # Errors
///
/// Returns an error saying why the name is refused.
pub(crate) fn check_actor_name(outline: Option<&OutlineNode>, name: &str, own: Option<&str>) -> Result<(), LibError> {
    let id = hemp::actor_id(name);
    if id.is_empty() {
        return Err(LibError::new("an actor has a name"));
    }
    if id.eq_ignore_ascii_case("system") {
        return Err(LibError::new(
            "System is not an actor: a story does not name the system being built; what happens automatically is the \
             company's (\"Company automatically ...\"), and another system goes by its own name",
        ));
    }
    let id = id.to_lowercase();
    let other = outline.into_iter().flat_map(|outline| &outline.children).find(|node| {
        let other = node.attr("name").map(hemp::actor_id).unwrap_or_default();
        node.name == "actor" && Some(other.as_str()) != own && other.to_lowercase() == id
    });
    match other {
        Some(other) => Err(LibError::new(format!(
            "the actor \"{}\" is there already{}: the names of two actors differ by more than capitals and spaces",
            other.attr("name").unwrap_or_default().trim(),
            if other.attr("removed") == Some("true") {
                ", removed, and can be restored"
            } else {
                ""
            }
        ))),
        None => Ok(()),
    }
}

/// An actor's XML.
fn actor_xml(name: &str, nature: &str, description: &str) -> String {
    let nature = if nature.is_empty() || nature == "person" {
        String::new()
    } else {
        format!(" nature=\"{}\"", attr(nature))
    };
    if description.trim().is_empty() {
        format!("<actor name=\"{}\"{nature}/>", attr(name.trim()))
    } else {
        format!(
            "<actor name=\"{}\"{nature}><description>{}</description></actor>",
            attr(name.trim()),
            esc(description.trim())
        )
    }
}

/// `text` (an `actors.xml`, or a new one for `None`) with the actor `name` added; a name that a user gives is checked
/// by [`check_actor_name`] too.
///
/// # Errors
///
/// Returns an error when an actor of its id is there (a tombstone too), or the nature is none of the three.
pub(crate) fn add_actor_text(
    text: Option<&str>,
    name: &str,
    nature: &str,
    description: &str,
) -> Result<String, LibError> {
    let id = hemp::actor_id(name);
    if id.is_empty() {
        return Err(LibError::new("an actor has a name"));
    }
    if !nature.is_empty() && !NATURES.contains(&nature) {
        return Err(LibError::new(format!("an actor's nature is {}", NATURES.join(", "))));
    }
    if let Some(text) = text {
        if actor_node(&outline_of(text)?, &id).is_ok() {
            return Err(LibError::new(format!("an actor {id} is there already")));
        }
    }
    add_item(text, "actors", &[], None, None, &actor_xml(name, nature, description))
}

/// `text` with the actor `id`'s nature and description set when given.
pub(crate) fn update_actor_text(
    text: &str,
    id: &str,
    nature: Option<&str>,
    description: Option<&str>,
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(nature) = nature {
        if !nature.is_empty() && !NATURES.contains(&nature) {
            return Err(LibError::new(format!("an actor's nature is {}", NATURES.join(", "))));
        }
        let path = actor_node(&outline_of(&current)?, id)?.path.clone();
        // person is the default: not written
        current = set_attribute(&current, &path, "nature", if nature == "person" { "" } else { nature })?;
    }
    if let Some(description) = description {
        let path = actor_node(&outline_of(&current)?, id)?.path.clone();
        current = set_child_text(&current, &path, "description", description, true)?;
    }
    Ok(current)
}

/// The change that adds to `to`'s `actors.xml` each of `ids` it lacks (§5: as Coarchy adds one), its definition copied
/// from `from`'s when there is one; `None` when it lacks none.
pub(crate) fn added_actors(
    context: &Context,
    from: &Set,
    to: &Set,
    ids: &BTreeSet<String>,
) -> Result<Option<FileChange>, LibError> {
    let target = read_file(context, to, "actors.xml")?;
    let have: BTreeSet<String> = match &target {
        Some(loaded) => actors_of(&outline_of(&loaded.text)?)
            .into_iter()
            .map(|actor| actor.id)
            .collect(),
        None => BTreeSet::new(),
    };
    let missing: Vec<&String> = ids.iter().filter(|id| !have.contains(*id)).collect();
    if missing.is_empty() {
        return Ok(None);
    }
    let definitions = match read_file(context, from, "actors.xml")? {
        Some(loaded) => actors_of(&outline_of(&loaded.text)?),
        None => Vec::new(),
    };
    let mut text = target.as_ref().map(|loaded| loaded.text.clone());
    for id in missing {
        let (name, nature, description) = definitions.iter().find(|actor| actor.id == **id).map_or_else(
            || (id.clone(), String::new(), String::new()),
            |actor| (actor.name.clone(), actor.nature.clone(), actor.description.clone()),
        );
        text = Some(add_actor_text(text.as_deref(), &name, &nature, &description)?);
    }
    let text = text.unwrap_or_default();
    let relative = to.relative("actors.xml");
    Ok(Some(match target {
        Some(loaded) => FileChange::update(&to.root_id, &relative, &loaded.hash, text),
        None => FileChange::create(&to.root_id, &relative, text),
    }))
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// A file of the set to change: its text (`None` when it is not there yet) and how to save it.
pub(crate) struct Edit {
    pub set: Set,
    pub path: String,
    pub loaded: Option<super::Loaded>,
}

impl Edit {
    /// The file `path` under the `hemp/` of the parameters' set, refused when the parameter `hash` is given and it
    /// changed since.
    pub(crate) fn of(context: &Context, parameters: &Parameters, path: &str) -> Result<Self, LibError> {
        let set = set_of(context, parameters)?;
        let loaded = read_file(context, &set, path)?;
        if let Some(loaded) = &loaded {
            super::check_hash(
                parameters,
                "hash",
                loaded,
                &format!("{}:{}", set.component, super::file_ref(path)),
            )?;
        }
        Ok(Self {
            set,
            path: path.to_string(),
            loaded,
        })
    }

    pub(crate) fn text(&self) -> Option<&str> {
        self.loaded.as_ref().map(|loaded| loaded.text.as_str())
    }

    pub(crate) fn require(&self) -> Result<&str, LibError> {
        self.text().ok_or_else(|| {
            LibError::new(format!(
                "{}:{} is not there",
                self.set.component,
                super::file_ref(&self.path)
            ))
        })
    }

    pub(crate) fn save(&self, context: &Context, text: String) -> Result<Parameters, LibError> {
        let relative = self.set.relative(&self.path);
        let change = match &self.loaded {
            Some(loaded) => FileChange::update(&self.set.root_id, &relative, &loaded.hash, text),
            None => FileChange::create(&self.set.root_id, &relative, text),
        };
        changes::commit(context, vec![change])
    }

    /// [`Self::save`] of a text in which only the place of an item changed: each line keeps its line end.
    pub(crate) fn save_moved(&self, context: &Context, text: String) -> Result<Parameters, LibError> {
        let Some(loaded) = &self.loaded else {
            return self.save(context, text);
        };
        let relative = self.set.relative(&self.path);
        changes::commit(
            context,
            vec![FileChange::moved_in(&self.set.root_id, &relative, &loaded.hash, text)],
        )
    }

    /// A new id of the letter `prefix`, free in the file.
    pub(crate) fn new_id(&self, context: &Context, prefix: char) -> Result<String, LibError> {
        let taken = match self.text() {
            Some(text) => super::taken_ids(context, &self.set, &self.path, &outline_of(text)?),
            None => Default::default(),
        };
        new_id(prefix, &taken)
    }
}

/// An optional text parameter: `Some` when it was given.
pub(crate) fn opt(parameters: &Parameters, name: &str) -> Option<String> {
    given(parameters, name).then(|| text(parameters, name))
}

/// `create#HempActor`: an Actor Definition (name, nature, description) in the component's `actors.xml`, which is made
/// when it is not there; its name checked by [`check_actor_name`].
fn create_actor(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "actors.xml")?;
    let name = text(parameters, "name");
    check_actor_name(edit.text().map(outline_of).transpose()?.as_ref(), &name, None)?;
    let new = add_actor_text(
        edit.text(),
        &name,
        &text(parameters, "nature"),
        &text(parameters, "description"),
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("actorId".into(), Value::string(hemp::actor_id(&name)));
    Ok(out)
}

/// `update#HempActor`: an actor's nature and description; its name is changed by `rename#HempActor`.
fn update_actor(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "actors.xml")?;
    let new = update_actor_text(
        edit.require()?,
        &text(parameters, "actorId"),
        opt(parameters, "nature").as_deref(),
        opt(parameters, "description").as_deref(),
    )?;
    edit.save(&context, new)
}

/// `delete#HempActor`: an actor left as its tombstone, refused while an activity of any story in scope names it (§5,
/// as in Coarchy), with the stories named.
fn delete_actor(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "actors.xml")?;
    let id = text(parameters, "actorId");
    let catalog = Catalog::new(&context, &edit.set);
    refuse_used(&id, &naming(&catalog, &edit.set.component, &id))?;
    let new = tombstone_text(edit.require()?, &id)?;
    edit.save(&context, new)
}

/// The activities and the steps of deployment plans in scope that name the actor `id` of `component`.
fn naming(catalog: &Catalog<'_>, component: &str, id: &str) -> Vec<serde_json::Value> {
    let mut found = activities_naming(catalog, component, id);
    found.extend(super::deployment::steps_naming(catalog, component, id));
    found
}

/// The refusal of deleting the actor `id` while `naming` (the activities and steps naming it) is not empty.
pub(crate) fn refuse_used(id: &str, naming: &[serde_json::Value]) -> Result<(), LibError> {
    if naming.is_empty() {
        return Ok(());
    }
    let mut stories: Vec<String> = naming
        .iter()
        .filter_map(|row| row["component"].as_str().zip(row["story"].as_str()))
        .map(|(component, story)| format!("{component}:{story}"))
        .collect();
    stories.dedup();
    Err(LibError::new(format!(
        "actor {id} is not deleted: {} {} it, in {}",
        naming.len(),
        match naming.iter().filter(|row| row["step"].as_bool() == Some(true)).count() {
            0 if naming.len() == 1 => "activity names",
            0 => "activities name",
            1 if naming.len() == 1 => "step of a deployment plan names",
            steps if steps == naming.len() => "steps of a deployment plan name",
            _ => "activities and steps of a deployment plan name",
        },
        stories.join(", ")
    )))
}

/// `create#HempRequirement`: a Requirement Statement (`kind` requirement) or an Idea to Incorporate (`idea`, with its
/// `status`) in the component's `requirements.xml`, below the item `after` or at the end; the answer's `id` names it.
fn create_requirement(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "requirements.xml")?;
    let kind = match text(parameters, "kind").as_str() {
        "" | "requirement" => "requirement",
        "idea" => "idea",
        _ => return Err(LibError::new("a requirement's kind is requirement or idea")),
    };
    let status = text(parameters, "status");
    if kind == "idea" && !status.is_empty() && !IDEA_STATUSES.contains(&status.as_str()) {
        return Err(LibError::new("an idea's status is open or incorporated"));
    }
    let id = edit.new_id(&context, if kind == "idea" { 'i' } else { 'r' })?;
    let attributes: &[(&str, &str)] = if kind == "idea" && status == "incorporated" {
        &[("status", "incorporated")]
    } else {
        &[]
    };
    let after = text(parameters, "after");
    let new = add_item(
        edit.text(),
        "requirements",
        &[],
        None,
        Some(after.as_str()).filter(|after| !after.is_empty()),
        &item_xml(kind, &id, attributes, &text(parameters, "text")),
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `update#HempRequirement`: a requirement's or idea's text, and an idea's status, when given.
fn update_requirement(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "requirements.xml")?;
    let status = opt(parameters, "status");
    if let Some(status) = status.as_deref().filter(|status| !status.is_empty()) {
        if !IDEA_STATUSES.contains(&status) {
            return Err(LibError::new("an idea's status is open or incorporated"));
        }
    }
    let text_in = edit.require()?;
    let id = text(parameters, "itemId");
    if status.is_some() && find_id(&outline_of(text_in)?, &id).is_some_and(|node| node.name != "idea") {
        return Err(LibError::new("only an idea has a status"));
    }
    // open is the default: not written
    let status = status.map(|status| if status == "open" { String::new() } else { status });
    let new = update_item_text(
        text_in,
        &id,
        opt(parameters, "text").as_deref(),
        &[("status", status.as_deref())],
    )?;
    edit.save(&context, new)
}

/// `update#HempBusinessCase`: the business case's title and description, when given; the file is made when it is not
/// there.
fn update_business_case(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "business-case.xml")?;
    let mut current = edit
        .text()
        .map_or_else(|| new_file_text("business-case", &[]), str::to_string);
    if let Some(title) = opt(parameters, "title") {
        current = set_attribute(&current, &[], "title", &title)?;
    }
    if let Some(description) = opt(parameters, "description") {
        current = set_child_text(&current, &[], "description", &description, true)?;
    }
    edit.save(&context, current)
}

/// `text`, a business case, with the narrative `title`'s text set to `body` when given (left as it is when `None`, so a
/// rename alone keeps it) and its title to `new_title` when given: a narrative of that title made after the others when
/// there is none (empty when no body is given).
pub(crate) fn set_narrative_text(
    text: &str,
    title: &str,
    body: Option<&str>,
    new_title: Option<&str>,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    if title.trim().is_empty() {
        return Err(LibError::new("a narrative has a title"));
    }
    let narratives: Vec<&OutlineNode> = outline
        .children
        .iter()
        .filter(|node| node.name == "narrative")
        .collect();
    let mut current = match narratives.iter().find(|node| node.attr("title") == Some(title.trim())) {
        Some(_) if body.is_none() => text.to_string(),
        Some(node) => apply(
            text,
            &[Op::SetText {
                at: Locator::Path(node.path.clone()),
                text: body.unwrap_or_default().trim().to_string(),
            }],
        )?,
        None => {
            let xml = format!(
                "<narrative title=\"{}\">{}</narrative>",
                attr(title.trim()),
                esc(body.unwrap_or_default().trim())
            );
            let (at, position) = match (narratives.last(), child(&outline, "description")) {
                (Some(last), _) => (last.path.clone(), Position::After),
                (None, Some(description)) => (description.path.clone(), Position::After),
                (None, None) => (Vec::new(), Position::First),
            };
            apply(
                text,
                &[Op::Insert {
                    at: Locator::Path(at),
                    position,
                    xml,
                }],
            )?
        }
    };
    if let Some(new_title) = new_title
        .map(str::trim)
        .filter(|new_title| !new_title.is_empty() && *new_title != title.trim())
    {
        let outline = outline_of(&current)?;
        if outline
            .children
            .iter()
            .any(|node| node.name == "narrative" && node.attr("title") == Some(new_title))
        {
            return Err(LibError::new(format!("a narrative {new_title} is there already")));
        }
        let node = outline
            .children
            .iter()
            .find(|node| node.name == "narrative" && node.attr("title") == Some(title.trim()))
            .ok_or_else(|| LibError::new(format!("no narrative {title}")))?;
        current = set_attribute(&current, &node.path.clone(), "title", new_title)?;
    }
    Ok(current)
}

/// `set#HempNarrative`: a narrative section of the business case (an origin story, the mission, the vision), by its
/// title: its text set (Markdown) when `text` is given, made when there is none, and retitled to `newTitle` when given;
/// a rename alone leaves the text as it is.
fn set_narrative(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "business-case.xml")?;
    let current = edit
        .text()
        .map_or_else(|| new_file_text("business-case", &[]), str::to_string);
    let new = set_narrative_text(
        &current,
        &text(parameters, "title"),
        opt(parameters, "text").as_deref(),
        opt(parameters, "newTitle").as_deref(),
    )?;
    edit.save(&context, new)
}

/// `remove#HempNarrative`: a narrative section taken out (a narrative is no item: nothing links to it).
fn remove_narrative(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "business-case.xml")?;
    let current = edit.require()?;
    let title = text(parameters, "title");
    let outline = outline_of(current)?;
    let node = outline
        .children
        .iter()
        .find(|node| node.name == "narrative" && node.attr("title") == Some(title.as_str()))
        .ok_or_else(|| LibError::new(format!("no narrative {title}")))?;
    let new = apply(
        current,
        &[Op::Remove {
            at: Locator::Path(node.path.clone()),
        }],
    )?;
    edit.save(&context, new)
}

/// `create#HempObjective`: an objective of the business case: a general one at the top, or a detailed one under the
/// objective `parentId`, below the objective `after` when given; with its `priority` (high, medium, low or a number, a
/// value of its own). The answer's `id` names it.
fn create_objective(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "business-case.xml")?;
    let id = edit.new_id(&context, 'o')?;
    let parent = text(parameters, "parentId");
    let after = text(parameters, "after");
    let new = add_item(
        edit.text(),
        "business-case",
        &[],
        Some(parent.as_str()).filter(|parent| !parent.is_empty()),
        Some(after.as_str()).filter(|after| !after.is_empty()),
        &item_xml(
            "objective",
            &id,
            &[("priority", text(parameters, "priority").trim())],
            &text(parameters, "text"),
        ),
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `update#HempObjective`: an objective's text and priority, when given.
fn update_objective(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = Edit::of(&context, parameters, "business-case.xml")?;
    let new = update_item_text(
        edit.require()?,
        &text(parameters, "itemId"),
        opt(parameters, "text").as_deref(),
        &[("priority", opt(parameters, "priority").as_deref())],
    )?;
    edit.save(&context, new)
}

/// `create#HempExperienceStory`: an actor's Experience Story, `experience/<actor>.xml` named for the actor's id (and
/// renamed with it), with its `title`.
fn create_experience_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let actor = hemp::actor_id(&text(parameters, "actor"));
    if !super::valid_name(&actor) {
        return Err(LibError::new("name the actor of the experience story by its id"));
    }
    let path = format!("experience/{actor}.xml");
    let edit = Edit::of(&context, parameters, &path)?;
    if edit.loaded.is_some() {
        return Err(LibError::new(format!(
            "{}:experience/{actor} is there already",
            edit.set.component
        )));
    }
    let new = new_file_text(
        "experience-story",
        &[("actor", &actor), ("title", text(parameters, "title").trim())],
    );
    let mut out = edit.save(&context, new)?;
    out.insert(
        "reference".into(),
        Value::string(format!("{}:experience/{actor}", edit.set.component)),
    );
    Ok(out)
}

/// `update#HempExperienceStory`: an experience story's title; its name, its actor's id, stays (it is renamed with the
/// actor).
fn update_experience_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = experience_edit(&context, parameters)?;
    let new = set_attribute(edit.require()?, &[], "title", &text(parameters, "title"))?;
    if new == edit.require()? {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    edit.save(&context, new)
}

/// `delete#HempExperienceStory`: an actor's whole experience story removed; refused while a live link of another file
/// or a tag names it or one of its paragraphs, naming where (the story's own links, to activities, go with it).
fn delete_experience_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = experience_edit(&context, parameters)?;
    let loaded = edit
        .loaded
        .as_ref()
        .ok_or_else(|| LibError::new("the experience story is not there"))?;
    let file = hemp::Reference {
        component: Some(edit.set.component.clone()),
        path: super::file_ref(&edit.path).to_string(),
        id: None,
    };
    let catalog = Catalog::new(&context, &edit.set);
    let path = edit.path.clone();
    let component = edit.set.component.clone();
    let naming = super::read::incoming_links(
        &context,
        &catalog,
        &|reference| reference.file() == file,
        &|owner, other| owner == component && other == path,
    )?;
    let ids = super::story::gone_ids(&[(file.clone(), loaded.text.clone())])?;
    let tags = super::read::tags_naming(&context, &edit.set, &ids);
    super::story::refuse_named(&file.to_string(), &naming, &tags)?;
    changes::commit(
        &context,
        vec![FileChange::remove(
            &edit.set.root_id,
            &edit.set.relative(&edit.path),
            &loaded.hash,
            None,
        )],
    )
}

/// The experience story of the parameters' `actor`.
fn experience_edit(context: &Context, parameters: &Parameters) -> Result<Edit, LibError> {
    let actor = hemp::actor_id(&text(parameters, "actor"));
    if !super::valid_name(&actor) {
        return Err(LibError::new("name the actor of the experience story by its id"));
    }
    let edit = Edit::of(context, parameters, &format!("experience/{actor}.xml"))?;
    edit.require()?;
    Ok(edit)
}

/// `create#HempParagraph`: a paragraph of an actor's experience story, below the paragraph `after` or at the end; the
/// answer's `id` names it.
fn create_paragraph(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = experience_edit(&context, parameters)?;
    let id = edit.new_id(&context, 'p')?;
    let after = text(parameters, "after");
    let new = add_item(
        edit.text(),
        "experience-story",
        &[],
        None,
        Some(after.as_str()).filter(|after| !after.is_empty()),
        &item_xml("paragraph", &id, &[], &text(parameters, "text")),
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `update#HempParagraph`: a paragraph's text.
fn update_paragraph(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = experience_edit(&context, parameters)?;
    let new = update_item_text(
        edit.require()?,
        &text(parameters, "itemId"),
        opt(parameters, "text").as_deref(),
        &[],
    )?;
    edit.save(&context, new)
}

/// `delete#HempItem`: any HEMP item (`reference`, `story/X#a1` or `my-site:requirements#r2k9`) left as its tombstone
/// (§3.2): marked removed with its content kept, so a link, a review or a trailer resolves to "removed" and Restore is
/// undoing it. An actor is refused while an activity names it.
fn delete_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = super::links::item_of(&context, parameters)?;
    let id = id.ok_or_else(|| LibError::new("name the item by its reference with its id"))?;
    if path == "actors.xml" {
        let catalog = Catalog::new(&context, &set);
        refuse_used(&id, &naming(&catalog, &set.component, &id))?;
    }
    let loaded = item_file(&context, parameters, &set, &path)?;
    let new = tombstone_text(&loaded.text, &id)?;
    changes::commit(
        &context,
        vec![FileChange::update(
            &set.root_id,
            &set.relative(&path),
            &loaded.hash,
            new,
        )],
    )
}

/// The file of an item named by reference, refused when it changed since the screen read it (`hash`).
fn item_file(context: &Context, parameters: &Parameters, set: &Set, path: &str) -> Result<super::Loaded, LibError> {
    let loaded = super::require_file(context, set, path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, super::file_ref(path)),
    )?;
    Ok(loaded)
}

/// `restore#HempItem`: a tombstone made an item again: its `removed` dropped, its content as it was.
fn restore_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = super::links::item_of(&context, parameters)?;
    let id = id.ok_or_else(|| LibError::new("name the item by its reference with its id"))?;
    let loaded = item_file(&context, parameters, &set, &path)?;
    let new = if outline_of(&loaded.text)?.name == "process-story" {
        super::story::restore_text(&loaded.text, &id)?
    } else {
        restore_item_text(&loaded.text, &id)?
    };
    changes::commit(
        &context,
        vec![FileChange::update(
            &set.root_id,
            &set.relative(&path),
            &loaded.hash,
            new,
        )],
    )
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
