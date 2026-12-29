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

//! Reading process stories (plans/archive/Dev-HEMP.md §3, H40): a story's rows with their sentences ("*When all items
//! are picked,* **Packer** packs the shipment."), what each step leads to, the actors, and the story or activity that
//! an earlier reference names. This is the one reader: Dev AIDE reads the sets of its roots with it, adding the derived
//! states and the links changed since, and a production server, which has no Dev AIDE, the sets of its loaded
//! components ([`components`], [`services`]). Where the files are is each one's own ([`StoryFiles`]); nothing here
//! writes one.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use moqui_lib::xml_edit::{self, OutlineNode};
use serde::Serialize;

use super::Reference;

pub mod components;
pub mod present;
pub mod services;

pub use present::Present;

// ---------------------------------------------------------------------------------------------------------------------
// The sentence of an activity, and a story's rows.

/// `names` joined as a sentence names them: `A`, `A and B`, `A, B and C`.
#[must_use]
pub fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An activity's sentence as Coarchy renders it (§3), in Markdown and plain: "*When all items are picked,* **Packer**
/// packs the shipment." `names` are its actors' names as shown.
#[must_use]
pub fn sentence(condition: &str, names: &[String], action: &str) -> (String, String) {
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
pub struct Row {
    /// What an operation names the row by: an activity's id, a break's key ([`breaks`]), else `@` and its element path
    /// (`@3`).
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
}

/// The breaks of a story in file order, each with its key. A break has no id: its key is `@b` and its number among them
/// (`@b1` the first), or for one in an alternate flow `@`, the activity that the flow follows and its number there
/// (`@a7k2.1`). So it stays when an activity, with its alternate flows, is moved past the break or the break's flow.
#[must_use]
pub fn breaks(outline: &OutlineNode) -> Vec<(String, &OutlineNode)> {
    let mut found = Vec::new();
    collect_breaks(outline, "", &mut found);
    let number = |at: usize, after: &str| found[..=at].iter().filter(|(other, _)| *other == after).count();
    let keyed = found.iter().enumerate();
    keyed
        .map(|(at, (after, node))| (break_key(after, number(at, after)), *node))
        .collect()
}

/// The breaks under `parent`, each with the activity that the alternate flow it is in follows.
fn collect_breaks<'a>(parent: &'a OutlineNode, after: &'a str, found: &mut Vec<(&'a str, &'a OutlineNode)>) {
    for node in &parent.children {
        match node.name.as_str() {
            "break" => found.push((after, node)),
            "period" => collect_breaks(node, after, found),
            "alternate" => collect_breaks(node, node.attr("after").unwrap_or_default(), found),
            _ => {}
        }
    }
}

/// The key of the break of this number, in the alternate flow of `after` or (empty) in none.
fn break_key(after: &str, number: usize) -> String {
    if after.is_empty() {
        format!("@b{number}")
    } else {
        format!("@{after}.{number}")
    }
}

/// The key of a row without an id.
fn path_key(path: &[usize]) -> String {
    format!(
        "@{}",
        path.iter().map(ToString::to_string).collect::<Vec<_>>().join(".")
    )
}

/// The key of the row of `node` ([`Row::key`]).
fn key_of(node: &OutlineNode) -> String {
    node.attr("id")
        .filter(|id| !id.is_empty())
        .map_or_else(|| path_key(&node.path), str::to_string)
}

/// The rows of a story's outline in file order; `name_of` gives an actor token's name as shown.
#[must_use]
pub fn story_rows(outline: &OutlineNode, component: &str, name_of: &dyn Fn(&str) -> String) -> Vec<Row> {
    let mut rows = Vec::new();
    collect_rows(outline, component, name_of, &Place::default(), &mut rows);
    rows
}

/// Where in a story the rows of an element are: the period, and the activity the alternate flow follows.
#[derive(Clone, Copy, Default)]
struct Place<'a> {
    period: &'a str,
    after: &'a str,
    depth: u8,
}

fn collect_rows(
    parent: &OutlineNode,
    component: &str,
    name_of: &dyn Fn(&str) -> String,
    place: &Place<'_>,
    rows: &mut Vec<Row>,
) {
    let Place { period, after, depth } = *place;
    for node in &parent.children {
        match node.name.as_str() {
            "activity" => rows.push(activity_row(node, component, name_of, place)),
            "break" => rows.push(Row {
                key: break_key(
                    after,
                    rows.iter()
                        .filter(|row| row.kind == "break" && row.after == after)
                        .count()
                        + 1,
                ),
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
                let within = Place {
                    period: name,
                    ..Place::default()
                };
                collect_rows(node, component, name_of, &within, rows);
            }
            "alternate" => {
                let within = Place {
                    period,
                    after: node.attr("after").unwrap_or_default(),
                    depth: depth.saturating_add(1),
                };
                collect_rows(node, component, name_of, &within, rows);
            }
            _ => {}
        }
    }
}

fn activity_row(node: &OutlineNode, component: &str, name_of: &dyn Fn(&str) -> String, place: &Place<'_>) -> Row {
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
        key: key_of(node),
        kind: "activity".into(),
        detail_reference: Reference::parse(&detail)
            .map(|reference| reference.qualified(component).to_string())
            .unwrap_or_default(),
        detail,
        id,
        actor_names: joined(&names),
        actors,
        condition,
        action,
        phase: node.attr("phase").unwrap_or_default().to_string(),
        removed: is_removed(node),
        was: node.attr("was").unwrap_or_default().to_string(),
        sentence: markdown,
        text: plain,
        period: place.period.into(),
        after: place.after.into(),
        depth: place.depth,
    }
}

/// Whether `node` is a tombstone.
fn is_removed(node: &OutlineNode) -> bool {
    node.attr("removed") == Some("true")
}

/// The text of `node`'s first child named `name`, its whitespace made single spaces; empty when it has none.
#[must_use]
pub fn child_text(node: &OutlineNode, name: &str) -> String {
    node.children
        .iter()
        .find(|child| child.name == name)
        .and_then(|child| child.text.as_deref())
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// The element of `id` (an `id` attribute) anywhere under `node`, depth first.
#[must_use]
pub fn find_id<'a>(node: &'a OutlineNode, id: &str) -> Option<&'a OutlineNode> {
    if node.attr("id") == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|child| find_id(child, id))
}

/// Whether `name` may be a HEMP file's name: letters, digits, `-` and `_`, starting with a letter or digit.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
}

/// The name of the file `path` (`story/PackShipment.xml`, `PackShipment`).
#[must_use]
pub fn story_name(path: &str) -> &str {
    let name = path.strip_suffix(".xml").unwrap_or(path);
    name.rsplit('/').next().unwrap_or(name)
}

// ---------------------------------------------------------------------------------------------------------------------
// What a step leads to.

/// A step that another leads to.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Lead {
    /// The step's key ([`Row::key`]).
    pub key: String,
    /// The way into an alternate flow, or from its end back to where the flow goes on.
    pub alternate: bool,
}

/// What each live activity of a story leads to, by its key ([`Row::key`]): the next one in the order of the file. An
/// alternate flow leaves from the activity it follows and goes back to where that one's flow goes on. Breaks,
/// supporting documents and tombstones are passed over. A period starts by the clock, so the last activity of one leads
/// to nothing of the next. An alternate flow that follows a tombstone, or names no activity, leaves from the live
/// activity before it.
#[must_use]
pub fn leads(outline: &OutlineNode) -> BTreeMap<String, Vec<Lead>> {
    let mut found = BTreeMap::new();
    flow_leads(outline, None, &mut found);
    found
}

/// The leads of the activities right under `parent`, a flow that goes on to `back` (the key of a step of the flow it
/// leaves from) when it ends.
fn flow_leads(parent: &OutlineNode, back: Option<&str>, found: &mut BTreeMap<String, Vec<Lead>>) {
    let live = |node: &OutlineNode| node.name == "activity" && !is_removed(node);
    let next_after = |index: usize| parent.children[index + 1..].iter().find(|node| live(node)).map(key_of);
    let mut before: Option<usize> = None;
    for (index, node) in parent.children.iter().enumerate() {
        match node.name.as_str() {
            "activity" if live(node) => {
                let next = match (next_after(index), back) {
                    (Some(key), _) => Some(Lead { key, alternate: false }),
                    (None, Some(back)) => Some(Lead {
                        key: back.to_string(),
                        alternate: true,
                    }),
                    (None, None) => None,
                };
                // the alternate flows that follow it may be read already: they come after where the flow goes on
                found.entry(key_of(node)).or_default().splice(0..0, next);
                before = Some(index);
            }
            "period" => {
                flow_leads(node, None, found);
                before = None;
            }
            "alternate" => {
                let named = node.attr("after").unwrap_or_default();
                let from = parent
                    .children
                    .iter()
                    .position(|other| live(other) && !named.is_empty() && other.attr("id") == Some(named))
                    .or(before);
                let goes_on = next_after(from.unwrap_or(index));
                if let (Some(from), Some(first)) = (from, node.children.iter().find(|child| live(child))) {
                    found.entry(key_of(&parent.children[from])).or_default().push(Lead {
                        key: key_of(first),
                        alternate: true,
                    });
                }
                flow_leads(node, goes_on.as_deref().or(back), found);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Actors.

/// An Actor Definition as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorDef {
    /// Its name without spaces.
    pub id: String,
    pub name: String,
    pub nature: String,
    pub description: String,
    pub removed: bool,
    pub was: String,
}

/// The actors of an `actors.xml` outline.
#[must_use]
pub fn actors_of(outline: &OutlineNode) -> Vec<ActorDef> {
    outline
        .children
        .iter()
        .filter(|node| node.name == "actor")
        .filter_map(|node| {
            let name = node.attr("name")?.to_string();
            Some(ActorDef {
                id: super::actor_id(&name),
                name,
                nature: node.attr("nature").unwrap_or("person").to_string(),
                description: child_text(node, "description"),
                removed: is_removed(node),
                was: node.attr("was").unwrap_or_default().to_string(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The files of some components' sets, each read once.

/// Where the files of the `hemp/` sets read together are.
pub trait StoryFiles {
    /// The components read, each once; a reference to another one's story names nothing.
    fn components(&self) -> Vec<String>;

    /// The stories of `component`, by path under its `hemp/` (`story/PackShipment.xml`), sorted.
    fn stories(&self, component: &str) -> Vec<String>;

    /// The text of the file `path` under the `hemp/` of `component`, `None` when it is not there or cannot be read.
    fn text(&self, component: &str, path: &str) -> Option<String>;
}

/// The outlines read, by component and path: `None` for a file not there or that does not read.
type Outlines = HashMap<(String, String), Option<Rc<OutlineNode>>>;

/// The HEMP files that one call reads, each read and outlined once, and what the stories in them say. The files are
/// given with each question ([`StoryFiles`]), the same ones each time.
#[derive(Debug, Default)]
pub struct Stories {
    files: RefCell<Outlines>,
    /// The earlier references of the stories and activities, read once a reference names nothing.
    present: OnceCell<Present>,
}

impl Stories {
    /// The outline of the file `path` (`story/X.xml`) of `component`, `None` when it is not there or does not read.
    pub fn outline(&self, files: &dyn StoryFiles, component: &str, path: &str) -> Option<Rc<OutlineNode>> {
        let key = (component.to_string(), path.to_string());
        if let Some(found) = self.files.borrow().get(&key) {
            return found.clone();
        }
        let found = files
            .text(component, path)
            .and_then(|text| xml_edit::outline(&text).ok())
            .map(Rc::new);
        self.files.borrow_mut().insert(key, found.clone());
        found
    }

    /// The name shown for the actor token `token` written in a file of `component` (`Packer`, `other:Packer`): its
    /// name in that component's `actors.xml`, else its id.
    pub fn actor_name(&self, files: &dyn StoryFiles, component: &str, token: &str) -> String {
        let (owner, id) = token.split_once(':').unwrap_or((component, token));
        self.outline(files, owner, "actors.xml")
            .and_then(|actors| {
                actors_of(&actors)
                    .into_iter()
                    .find(|actor| actor.id == id)
                    .map(|actor| actor.name)
            })
            .unwrap_or_else(|| id.to_string())
    }

    /// The rows of the story `path` of `component`.
    pub fn rows(&self, files: &dyn StoryFiles, component: &str, path: &str) -> Vec<Row> {
        self.outline(files, component, path)
            .map(|outline| story_rows(&outline, component, &|token| self.actor_name(files, component, token)))
            .unwrap_or_default()
    }

    /// The title of the file `path` of `component`, its name when it has none.
    pub fn title(&self, files: &dyn StoryFiles, component: &str, path: &str) -> String {
        self.outline(files, component, path)
            .and_then(|outline| outline.attr("title").map(str::to_string))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| story_name(path).to_string())
    }

    /// Where the story or the activity `reference` (with its component) is: itself, or the one that was there before a
    /// move or a rename ([`Present`]). What names nothing stays as it is.
    pub fn present(&self, files: &dyn StoryFiles, reference: &Reference) -> Reference {
        let there = || {
            let outline = self.outline(
                files,
                reference.component.as_deref()?,
                &format!("{}.xml", reference.path),
            )?;
            match reference.id.as_deref() {
                Some(id) => find_id(&outline, id).map(|_| ()),
                None => Some(()),
            }
        };
        if reference.dir() != Some("story") || there().is_some() {
            return reference.clone();
        }
        let present = self.present.get_or_init(|| {
            let mut present = Present::default();
            for component in files.components() {
                for path in files.stories(&component) {
                    let story = Reference {
                        component: Some(component.clone()),
                        path: path.strip_suffix(".xml").unwrap_or(&path).to_string(),
                        id: None,
                    };
                    if let Some(outline) = self.outline(files, &component, &path) {
                        present.add_outline(&story, &outline);
                    }
                }
            }
            present
        });
        present
            .of(&reference.to_string())
            .and_then(Reference::parse)
            .unwrap_or_else(|| reference.clone())
    }
}

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
