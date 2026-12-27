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

//! `org.moqui.devaide.OverviewServices.get#HempOverview`: the counts of the Overview's map (plans/archive/Dev-HEMP.md
//! §6, H8, H18), a card per artifact type of the book's diagram with its count, its coverage line and its split by
//! component.
//!
//! A component's `hemp/` files are read directly ([`read_set`]; a worktree root is never indexed), and the index only
//! answers the joins to what is built ([`Joins`]): whether a design's `implements`, `prototype` or `spec` link names an
//! artifact that is there, and how many entities, services, data files and specs the component has. For a site component
//! the counts follow its stories' `detail` links into other components, upstream ones included, with the split shown
//! ("41 activities, 12 upstream"); for any other component they are its own. What an activity's analysis, design,
//! implementation and review make it is the derived state ([`crate::hemp::state`], §3.6), the rule a story's rows show,
//! so the overlap and gap cards and the counts by state agree with them. It writes nothing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::Condition;
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::pin::{Said, PIN};
use moqui_devkit::hemp::{registry, Reference, HEMP_DIR};
use moqui_devkit::index::hemp::{page_location, written_page};
use moqui_lib::error::Error as LibError;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use serde::Serialize;

use crate::hemp::changed::Pins;
use crate::hemp::present;
use crate::hemp::results::{Results, StepCounts};
use crate::hemp::state::{State, States};
use crate::settings::Settings;
use crate::tier::{self, Tier};
use crate::workspace::{json_value, text};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_hemp_overview), get_hemp_overview)
}

/// The artifact index's table of artifacts, read for the joins only (bounded: an `IN` of the links' ids, and counts).
const ARTIFACT: &str = "moqui.devtools.DevArtifact";

/// The ids in one `IN` list.
const IN_CHUNK: usize = 500;

// ---------------------------------------------------------------------------------------------------------------------
// A component's HEMP set, as read from its files.

/// One activity of a story, by its reference with its component (`my-site:story/FulfilOrder#a7k2`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Activity {
    pub reference: String,
    /// Its actors' ids as written.
    pub actors: Vec<String>,
    /// The detailed story of a high-level activity, with its component (`mantle-usl:story/PackShipment`).
    pub detail: Option<String>,
    /// The pin of what it says (`moqui_devkit::hemp::pin`).
    pub pin: String,
}

/// The pins of an item's links to activities: each its activity, with its component, and the pin as written.
pub(crate) type LinkPins = Vec<(String, String)>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Story {
    /// `my-site:story/FulfilOrder`.
    pub reference: String,
    /// Its earlier references as written.
    pub was: String,
    /// Every activity of its file, the deleted ones too: its id and its earlier references as written
    /// ([`crate::hemp::present`]).
    pub known: Vec<(String, String)>,
    /// The live ones.
    pub activities: Vec<Activity>,
    /// The pages of the End User Documentation it or one of its live activities names (`documents`), by location.
    pub pages: Vec<String>,
}

/// A design or requirement item with the activities it links to and what was made for it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Item {
    /// The activities it names (`designs`, `objective`, `requires`, `incorporates`, `experience`, `analysed`, `tests`,
    /// `reviews`).
    pub activities: Vec<String>,
    /// The pins of those links that have one.
    pub pins: LinkPins,
    /// The index ids its `implements` links name.
    pub implements: Vec<String>,
    /// The index ids an overlap's `existing` links name: the upstream screens and services that support it.
    pub existing: Vec<String>,
    /// Its fields (an interface's) and how many of them have a `maps` link.
    pub fields: usize,
    pub mapped: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Outline {
    /// `my-site:outline/Pack`.
    pub reference: String,
    /// The activities its elements design.
    pub activities: Vec<String>,
    /// The pins of those links that have one.
    pub pins: LinkPins,
    pub prototypes: Vec<String>,
    pub implements: Vec<String>,
    pub fields: usize,
    pub mapped: usize,
    /// Its elements' `target` links: the Screen Flow's transitions.
    pub targets: usize,
    /// An image beside it (`outline/Pack.png`): an attached wireframe.
    pub image: bool,
    /// A layout sketch beside it (`outline/Pack.excalidraw`).
    pub sketch: bool,
    /// The pages of the End User Documentation it names (`documents`), by location.
    pub pages: Vec<String>,
}

/// A Graphic Design: the outlines it is for, with their component, and its style rules counted.
#[derive(Clone, Debug, Default)]
pub(crate) struct GraphicDesign {
    pub outlines: Vec<String>,
    pub rules: usize,
}

/// A Deployment and Migration Plan.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeploymentPlan {
    /// What does each of its migration items: the index ids its `implements` links name.
    pub migrations: Vec<Vec<String>>,
    pub steps: usize,
    /// The activities its steps serve, and the pins of those links that have one.
    pub activities: Vec<String>,
    pub pins: LinkPins,
}

/// An analysis item: an overlap (full or partial) or a gap (or no system interaction), with its activities. Which one
/// an activity named by several takes is the derived state's rule ([`crate::hemp::state`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Analysed {
    Overlap,
    Partial,
    Gap,
    NoSystem,
}

/// An Implementation Review item: the activities it reviews, the Business Analyst's mark (`supported`,
/// `not-supported`, `not-applicable`, or empty), the Expert User's acceptance, and when its round started (ISO-8601, ""
/// when not written), which decides the newest mark of an activity reviewed in two files.
#[derive(Clone, Debug, Default)]
pub(crate) struct Review {
    pub activities: Vec<String>,
    /// The pins of its links that have one.
    pub pins: LinkPins,
    pub support: String,
    pub accepted: bool,
    pub started: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Scenario {
    /// The story it tests, with its component.
    pub story: String,
    pub specs: Vec<String>,
    /// The references of its steps.
    pub steps: Vec<String>,
    /// The pins of its steps' links that have one.
    pub pins: LinkPins,
}

/// What the Overview reads of a component's `hemp/` set.
#[derive(Clone, Debug, Default)]
pub(crate) struct HempSet {
    pub component: String,
    /// Whether the component has a `hemp/` directory.
    pub present: bool,
    pub stories: Vec<Story>,
    /// Its actors' ids (`GroupManager`).
    pub actors: BTreeSet<String>,
    pub objectives: Vec<Item>,
    pub requirements: Vec<Item>,
    /// Ideas to incorporate, with whether each is marked incorporated.
    pub ideas: Vec<(bool, Item)>,
    /// Experience stories: each file's paragraphs' activities.
    pub experiences: Vec<Item>,
    pub analysis: Vec<(Analysed, Item)>,
    pub outlines: Vec<Outline>,
    pub statements: Vec<Item>,
    pub processes: Vec<Item>,
    pub interfaces: Vec<Item>,
    pub scenarios: Vec<Scenario>,
    /// The items of its review files in file order (rounds in order), each with its round's start: the newest mark of an
    /// activity is the item of the round that started last, the later one in file order of two that started together.
    pub reviews: Vec<Review>,
    pub graphic_designs: Vec<GraphicDesign>,
    pub deployments: Vec<DeploymentPlan>,
}

impl HempSet {
    /// The pins of every link of the set that has one.
    pub(crate) fn pins(&self) -> impl Iterator<Item = &(String, String)> {
        let items = self.analysis.iter().map(|(_, item)| item);
        items
            .chain(&self.statements)
            .chain(&self.processes)
            .chain(&self.interfaces)
            .flat_map(|item| &item.pins)
            .chain(self.outlines.iter().flat_map(|outline| &outline.pins))
            .chain(self.scenarios.iter().flat_map(|scenario| &scenario.pins))
            .chain(self.reviews.iter().flat_map(|review| &review.pins))
            .chain(self.deployments.iter().flat_map(|plan| &plan.pins))
    }

    /// `change` on every reference of the set to a story or an activity.
    pub(crate) fn each_reference(&mut self, change: &mut dyn FnMut(&mut String)) {
        for detail in self.stories.iter_mut().flat_map(|story| &mut story.activities) {
            detail.detail.iter_mut().for_each(&mut *change);
        }
        let items = [
            &mut self.objectives,
            &mut self.requirements,
            &mut self.experiences,
            &mut self.statements,
            &mut self.processes,
            &mut self.interfaces,
        ];
        let items = items
            .into_iter()
            .flatten()
            .chain(self.ideas.iter_mut().map(|(_, item)| item))
            .chain(self.analysis.iter_mut().map(|(_, item)| item))
            .map(|item| (&mut item.activities, &mut item.pins));
        let outlines = self
            .outlines
            .iter_mut()
            .map(|found| (&mut found.activities, &mut found.pins));
        let reviews = self
            .reviews
            .iter_mut()
            .map(|found| (&mut found.activities, &mut found.pins));
        let deployments = self
            .deployments
            .iter_mut()
            .map(|found| (&mut found.activities, &mut found.pins));
        for (activities, pins) in items.chain(outlines).chain(reviews).chain(deployments) {
            activities.iter_mut().for_each(&mut *change);
            pins.iter_mut().for_each(|(activity, _)| change(activity));
        }
        for scenario in &mut self.scenarios {
            change(&mut scenario.story);
            scenario.pins.iter_mut().for_each(|(activity, _)| change(activity));
        }
    }
}

/// The `.xml` files of a directory under `hemp/`, by name.
fn xml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "xml"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// The root of a HEMP file, or `None` (logged) when it cannot be read or parsed: one bad file leaves the others counted.
fn parse(path: &Path) -> Option<MNode> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| tracing::error!("HEMP overview: cannot read {}: {err}", path.display()))
        .ok()?;
    MNode::parse_text(&path.display().to_string(), &text)
        .map_err(|err| tracing::error!("HEMP overview: cannot parse {}: {err}", path.display()))
        .ok()
}

fn removed(node: &MNode) -> bool {
    node.attribute_is("removed", "true")
}

/// The `element` items under `node` at any depth (a story's alternates and periods, an outline's sections and elements,
/// a general objective's detailed ones), a tombstone left out with what is in it, as the index does.
fn items(node: &MNode, element: &str) -> Vec<MNode> {
    let mut found = Vec::new();
    for child in node.child_iter().filter(|child| !removed(child)) {
        let nested = items(&child, element);
        if child.has_name(element) {
            found.push(child);
        }
        found.extend(nested);
    }
    found
}

/// Every activity under `node`, the tombstones too: its id and its `was`, as written.
fn known_activities(node: &MNode, found: &mut Vec<(String, String)>) {
    for child in node.child_iter() {
        if child.has_name("activity") {
            found.extend(
                child
                    .attribute("id")
                    .map(|id| (id, child.attribute("was").unwrap_or_default())),
            );
        }
        known_activities(&child, found);
    }
}

/// The reference `text` written in a file of `component`, with its component.
fn qualified(text: &str, component: &str) -> Option<String> {
    Reference::parse(text).map(|reference| reference.qualified(component).to_string())
}

/// What the `<link>` children of `node` name: the HEMP refs of the activity-pointing types, the outlines of `styles`,
/// the pages of `documents`, and the index ids of `implements`, `existing`, `prototype` and `spec`.
struct Links {
    outlines: Vec<String>,
    pages: Vec<String>,
    activities: Vec<String>,
    pins: LinkPins,
    implements: Vec<String>,
    existing: Vec<String>,
    prototypes: Vec<String>,
    specs: Vec<String>,
    maps: usize,
    targets: usize,
}

fn links(node: &MNode, component: &str) -> Links {
    let mut out = Links {
        outlines: Vec::new(),
        pages: Vec::new(),
        activities: Vec::new(),
        pins: Vec::new(),
        implements: Vec::new(),
        existing: Vec::new(),
        prototypes: Vec::new(),
        specs: Vec::new(),
        maps: 0,
        targets: 0,
    };
    for link in node.named_iter("link") {
        let kind = link.attribute("type").unwrap_or_default();
        let artifact = link.attribute("artifact").map(|id| id.trim().to_string());
        match kind.as_str() {
            "objective" | "requires" | "incorporates" | "experience" | "analysed" | "designs" | "tests" | "reviews"
            | "serves" => {
                if let Some(reference) = link.attribute("ref").and_then(|text| qualified(&text, component)) {
                    if let Some(pin) = link.attribute(PIN).filter(|pin| !pin.trim().is_empty()) {
                        out.pins.push((reference.clone(), pin.trim().to_string()));
                    }
                    out.activities.push(reference);
                }
            }
            "styles" => out
                .outlines
                .extend(link.attribute("ref").and_then(|text| qualified(&text, component))),
            "documents" => out
                .pages
                .extend(link.attribute("file").and_then(|file| page_location(component, &file))),
            "implements" => out.implements.extend(artifact),
            "existing" => out.existing.extend(artifact),
            "prototype" => out.prototypes.extend(artifact),
            "spec" => out.specs.extend(artifact),
            "maps" => out.maps += 1,
            "target" => out.targets += 1,
            _ => {}
        }
    }
    out
}

/// The fields of `node` (an outline's or an interface's, any depth), and how many have a `maps` link.
fn fields(node: &MNode, component: &str) -> (usize, usize) {
    let all = items(node, "field");
    let mapped = all.iter().filter(|field| links(field, component).maps > 0).count();
    (all.len(), mapped)
}

/// The names of the files in `dir` (the outlines' directory, read once for their images and sketches).
fn file_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a file of `stem` (`Pack`, `Pack-2`) with one of `extensions` is among `names` (the outlines' own rule,
/// [`crate::hemp::outline::images::beside`]).
fn beside(names: &[String], stem: &str, extensions: &[&str]) -> bool {
    names
        .iter()
        .any(|file| crate::hemp::outline::images::beside(stem, file, extensions))
}

fn story_of(root: &MNode, reference: String, component: &str) -> Story {
    let live = items(root, "activity");
    let pages = std::iter::once(root)
        .chain(&live)
        .flat_map(|node| links(node, component).pages)
        .collect();
    let activities = live
        .iter()
        .filter_map(|node| {
            let id = node.attribute("id")?;
            Some(Activity {
                reference: format!("{reference}#{id}"),
                actors: node
                    .attribute("actors")
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
                detail: node.attribute("detail").and_then(|text| qualified(&text, component)),
                pin: Said::of(node).pin(),
            })
        })
        .collect();
    let mut known = Vec::new();
    known_activities(root, &mut known);
    Story {
        reference,
        was: root.attribute("was").unwrap_or_default(),
        known,
        activities,
        pages,
    }
}

fn item_of(node: &MNode, component: &str) -> Item {
    let found = links(node, component);
    let (fields, mapped) = fields(node, component);
    Item {
        activities: found.activities,
        pins: found.pins,
        implements: found.implements,
        existing: found.existing,
        fields,
        mapped,
    }
}

/// The items of `element` in `root`, each with its own links and those of its children (an experience story's
/// paragraphs are one item for the file, a scenario's steps one for the scenario).
fn merged(root: &MNode, element: &str, component: &str) -> Item {
    let mut item = item_of(root, component);
    for child in items(root, element) {
        let found = links(&child, component);
        item.activities.extend(found.activities);
        item.pins.extend(found.pins);
    }
    item
}

/// Whether the page at the location `page`, which a design of `component` (in the directory `dir`) names, documents it:
/// a page of the component when its file is there, one of another component as written. The one rule of the Overview's
/// count and of the Documentation screen's.
pub(crate) fn page_there(page: &str, component: &str, dir: &Path) -> bool {
    let file = written_page(component, page);
    file.contains("://") || dir.join(file).is_file()
}

/// Reads the HEMP set of `component` from its directory `dir` (the component's), every file kind the Overview counts.
pub(crate) fn read_set(component: &str, dir: &Path) -> HempSet {
    read_set_with(component, dir, None)
}

/// [`read_set`], with `given` taken for the story of its reference instead of reading that file again (a service that
/// parsed the story for its rows already).
pub(crate) fn read_set_with(component: &str, component_dir: &Path, given: Option<&Story>) -> HempSet {
    let hemp = component_dir.join(HEMP_DIR);
    let mut set = HempSet {
        component: component.to_string(),
        present: hemp.is_dir(),
        ..HempSet::default()
    };
    if !set.present {
        return set;
    }
    let file_ref = |path: &Path, dir: &str| -> Option<String> {
        let name = path.file_stem()?.to_str()?;
        Some(format!("{component}:{dir}/{name}"))
    };
    if let Some(root) = Some(hemp.join("business-case.xml"))
        .filter(|path| path.is_file())
        .and_then(|path| parse(&path))
    {
        set.objectives = items(&root, "objective")
            .iter()
            .map(|node| item_of(node, component))
            .collect();
    }
    if let Some(root) = Some(hemp.join("actors.xml"))
        .filter(|path| path.is_file())
        .and_then(|path| parse(&path))
    {
        set.actors = items(&root, "actor")
            .iter()
            .filter_map(|node| node.attribute("name"))
            .map(|name| moqui_devkit::hemp::actor_id(&name))
            .collect();
    }
    if let Some(root) = Some(hemp.join("requirements.xml"))
        .filter(|path| path.is_file())
        .and_then(|path| parse(&path))
    {
        set.requirements = items(&root, "requirement")
            .iter()
            .map(|node| item_of(node, component))
            .collect();
        set.ideas = items(&root, "idea")
            .iter()
            .map(|node| (node.attribute_is("status", "incorporated"), item_of(node, component)))
            .collect();
    }
    let mut outline_files: Option<Vec<String>> = None;
    for (dir, kind) in registry::FILES.iter().filter_map(|file| match file.place {
        registry::Place::Dir(dir) if file.extension == "xml" => Some((dir, file.kind)),
        _ => None,
    }) {
        for path in xml_files(&hemp.join(dir)) {
            let Some(reference) = file_ref(&path, dir) else {
                continue;
            };
            if let Some(story) = given.filter(|story| kind == "story" && story.reference == reference) {
                set.stories.push(story.clone());
                continue;
            }
            let Some(root) = parse(&path) else {
                continue;
            };
            match kind {
                "story" => {
                    let mut story = story_of(&root, reference, component);
                    story.pages.retain(|page| page_there(page, component, component_dir));
                    set.stories.push(story);
                }
                "experience" => set.experiences.push(merged(&root, "paragraph", component)),
                "analysis" => {
                    for node in root.child_iter().filter(|node| !removed(node)) {
                        let analysed = match (node.name().as_str(), node.attribute("extent"), node.attribute("kind")) {
                            ("overlap", Some(extent), _) if extent == "partial" => Analysed::Partial,
                            ("overlap", _, _) => Analysed::Overlap,
                            ("gap", _, Some(kind)) if kind == "no-system-interaction" => Analysed::NoSystem,
                            ("gap", _, _) => Analysed::Gap,
                            _ => continue,
                        };
                        set.analysis.push((analysed, item_of(&node, component)));
                    }
                }
                "outline" => {
                    let own = links(&root, component);
                    let (fields, mapped) = fields(&root, component);
                    let mut outline = Outline {
                        reference,
                        pages: own.pages,
                        prototypes: own.prototypes,
                        implements: own.implements,
                        fields,
                        mapped,
                        ..Outline::default()
                    };
                    for element in items(&root, "element") {
                        let found = links(&element, component);
                        outline.activities.extend(found.activities);
                        outline.pins.extend(found.pins);
                        outline.targets += found.targets;
                    }
                    let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
                    let names = outline_files.get_or_insert_with(|| file_names(&hemp.join(dir)));
                    outline.image = beside(names, stem, crate::hemp::outline::images::IMAGE_EXTENSIONS);
                    outline.sketch = beside(names, stem, &["excalidraw"]);
                    outline.pages.retain(|page| page_there(page, component, component_dir));
                    set.outlines.push(outline);
                }
                "data-concept" => set
                    .statements
                    .extend(items(&root, "statement").iter().map(|node| item_of(node, component))),
                "process-outline" => set.processes.push(merged(&root, "step", component)),
                "interface" => set.interfaces.push(item_of(&root, component)),
                "scenario" => set.scenarios.push(Scenario {
                    story: root
                        .attribute("story")
                        .and_then(|text| qualified(&text, component))
                        .unwrap_or_default(),
                    specs: links(&root, component).specs,
                    steps: items(&root, "step")
                        .iter()
                        .filter_map(|step| Some(format!("{reference}#{}", step.attribute("id")?)))
                        .collect(),
                    pins: merged(&root, "step", component).pins,
                }),
                "review" => {
                    let rounds: Vec<MNode> = root
                        .child_iter()
                        .filter(|node| node.has_name(registry::ROUND))
                        .collect();
                    for (at, round) in rounds.iter().enumerate() {
                        // an earlier round is a record: its pins are compared with nothing
                        let last = at + 1 == rounds.len();
                        let started = round.attribute("started").unwrap_or_default();
                        set.reviews.extend(items(round, "item").iter().map(|node| {
                            let found = links(node, component);
                            Review {
                                activities: found.activities,
                                pins: if last { found.pins } else { Vec::new() },
                                support: node.attribute("support").unwrap_or_default(),
                                // an xs:boolean: "true" or "1"
                                accepted: matches!(
                                    node.attribute("accepted").as_deref().map(str::trim),
                                    Some("true" | "1")
                                ),
                                started: started.clone(),
                            }
                        }));
                    }
                }
                "graphic-design" => set.graphic_designs.push(GraphicDesign {
                    outlines: links(&root, component).outlines,
                    rules: items(&root, "rule").len(),
                }),
                "deployment-plan" => {
                    let steps = items(&root, "step");
                    let serves = merged(&root, "step", component);
                    set.deployments.push(DeploymentPlan {
                        migrations: items(&root, "migration")
                            .iter()
                            .map(|node| links(node, component).implements)
                            .collect(),
                        steps: steps.len(),
                        activities: serves.activities,
                        pins: serves.pins,
                    });
                }
                _ => {}
            }
        }
    }
    set
}

// ---------------------------------------------------------------------------------------------------------------------
// The joins to what is built.

/// What the counts ask of the artifact index.
pub(crate) trait Joins {
    /// Which of `ids` the index has; `None` when the index is not built here, so nothing can be verified.
    fn existing(&self, ids: &BTreeSet<String>) -> Option<BTreeSet<String>>;
    /// The component's entities and extensions, services, data files and specs; `None` when not built.
    fn built(&self, component: &str) -> Option<Built>;
    /// What the last runs of the specs say of a scenario's steps of `component` ([`crate::hemp::results`]).
    fn results(&self, _component: &str, _scenario: &Scenario) -> StepCounts {
        StepCounts::default()
    }
}

/// The implementation artifacts of a component, by the index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Built {
    pub entities: i64,
    pub services: i64,
    pub data_files: i64,
    pub specs: i64,
}

/// The joins of a running server: its index's rows, when they were built (the Overview never waits on a build).
pub(crate) struct IndexJoins<'a> {
    pub factory: &'a ExecutionContextFactory,
    /// The results of the specs, for a caller that shows them.
    pub ran: Option<Results<'a>>,
}

impl IndexJoins<'_> {
    fn ready(&self) -> bool {
        moqui_devkit::index::is_built(self.factory)
    }
}

impl Joins for IndexJoins<'_> {
    fn existing(&self, ids: &BTreeSet<String>) -> Option<BTreeSet<String>> {
        if !self.ready() {
            return None;
        }
        let facade = self.factory.entity()?;
        let mut found = BTreeSet::new();
        let ids: Vec<&String> = ids.iter().collect();
        for chunk in ids.chunks(IN_CHUNK) {
            let values: Vec<Value> = chunk.iter().map(|id| Value::string(id.as_str())).collect();
            let rows = facade.find(ARTIFACT).and_then(|find| {
                find.disable_authz()
                    .condition(Condition::is_in("devArtifactId", values))
                    .select_field("devArtifactId")
                    .list()
            });
            match rows {
                Ok(rows) => found.extend(
                    rows.iter()
                        .filter_map(|row| row.get("devArtifactId").map(moqui_lib::object::to_plain_string)),
                ),
                Err(err) => {
                    tracing::warn!("HEMP overview: the index's artifacts could not be read: {err}");
                    return None;
                }
            }
        }
        Some(found)
    }

    fn results(&self, component: &str, scenario: &Scenario) -> StepCounts {
        let components = self.factory.components();
        let found = components.iter().find(|loaded| loaded.name == component);
        let (Some(ran), Some(found)) = (&self.ran, found) else {
            return StepCounts::default();
        };
        StepCounts::of(&ran.of_steps(component, &found.location, &scenario.specs, &scenario.steps))
    }

    fn built(&self, component: &str) -> Option<Built> {
        if !self.ready() {
            return None;
        }
        let facade = self.factory.entity()?;
        let count = |condition: Condition| -> Option<i64> {
            facade
                .find(ARTIFACT)
                .and_then(|find| {
                    find.disable_authz()
                        .eq("component", Value::string(component))
                        .condition(condition)
                        .count()
                })
                .map_err(|err| tracing::warn!("HEMP overview: the index's counts could not be read: {err}"))
                .ok()
        };
        let kinds =
            |kinds: &[&str]| Condition::is_in("artifactKind", kinds.iter().map(|kind| Value::string(*kind)).collect());
        Some(Built {
            entities: count(kinds(&["entity", "extend-entity"]))?,
            services: count(kinds(&["service"]))?,
            data_files: count(kinds(&["data"]))?,
            // the regression specs: test/ and test/client/, not the acceptance suite or the security proofs. The rows
            // are the component's (component =), so a `_` of its name in the patterns matches only itself
            specs: count(Condition::and(vec![
                kinds(&["script"]),
                Condition::like(
                    "devArtifactId",
                    Value::string(format!("script:component://{component}/test/%.spec.js")),
                ),
                Condition::not_like(
                    "devArtifactId",
                    Value::string(format!("script:component://{component}/test/acceptance/%")),
                ),
                Condition::not_like(
                    "devArtifactId",
                    Value::string(format!("script:component://{component}/test/proofs/%")),
                ),
            ]))?,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The counts.

/// One component's part of a card's count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Part {
    pub component: String,
    pub count: usize,
    pub upstream: bool,
}

/// A card of the map (plans/archive/Dev-HEMP.md §6's table), by the artifact's name as the book spells it (H1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Card {
    pub name: String,
    /// Its count; `None` when it comes from the index and the index is not built yet.
    pub count: Option<usize>,
    pub count_text: String,
    /// Its coverage line's number, and the number it is out of when it is a part of a whole.
    pub coverage: Option<usize>,
    pub coverage_of: Option<usize>,
    pub coverage_text: String,
    /// The count by component, when more than one component has a part of it (the site's, H18).
    pub split: Vec<Part>,
    pub split_text: String,
    /// How many of the links to activities of what it counts are changed since ([`crate::hemp::changed`]; of the Process
    /// Story's, how many activities have such a link), and that in words, "" for none.
    pub changed: usize,
    pub changed_text: String,
}

/// The answer of [`count`].
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Overview {
    pub component: String,
    pub site: bool,
    /// The component has a `hemp/` set; without one the map shows zeros and "Start with a Process Story".
    pub has_hemp: bool,
    pub start_story: bool,
    /// The joins were answered by the index (false while it is being built).
    pub indexed: bool,
    /// The components whose stories the counts reached, the component's own first.
    pub reached: Vec<String>,
    /// The components a `detail` link names that are not loaded: their stories are not counted.
    pub not_loaded: Vec<String>,
    /// The process stories counted, upstream ones included (the Process Story card's words, and the Overview's total).
    pub stories: usize,
    pub activities: usize,
    pub upstream_activities: usize,
    pub cards: Vec<Card>,
    /// The counted activities by their derived state (§3.6, the story rows' `state`), least advanced first, only the
    /// states some activity has; and the same in words ("5 gap, 2 overlap").
    pub states: Vec<StateCount>,
    pub states_text: String,
    /// What the last runs of the counted scenarios' steps came to, the worst first ("1 failed, 5 passed"), "" when there is none.
    pub results_text: String,
    /// How many links to activities are changed since of every design, analysis, scenario and review counted, and that in
    /// words, "" for none.
    pub changed: usize,
    pub changed_text: String,
}

/// How many counted activities have a derived state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StateCount {
    pub state: String,
    pub state_text: String,
    pub count: usize,
}

pub(crate) fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The counted sets: the component's own whole, and for a site the stories its `detail` links reach in other components,
/// each other set's items counted only when they name a reached activity.
struct Counted {
    sets: Vec<HempSet>,
    /// The stories counted, by reference.
    stories: BTreeSet<String>,
    /// The activities counted, by reference.
    activities: BTreeSet<String>,
    not_loaded: BTreeSet<String>,
}

/// The component of a page's location (`component://my-site/docs/Packing.md`).
fn page_component(page: &str) -> &str {
    let rest = page.strip_prefix("component://").unwrap_or(page);
    rest.split('/').next().unwrap_or(rest)
}

/// The component of a qualified reference.
fn component_of(reference: &str) -> &str {
    reference.split_once(':').map_or("", |(component, _)| component)
}

fn reach(main: HempSet, follow: bool, load: &mut dyn FnMut(&str) -> Option<HempSet>) -> Counted {
    let mut counted = Counted {
        stories: main.stories.iter().map(|story| story.reference.clone()).collect(),
        activities: BTreeSet::new(),
        sets: Vec::new(),
        not_loaded: BTreeSet::new(),
    };
    let mut queue: VecDeque<String> = VecDeque::new();
    for story in &main.stories {
        for activity in &story.activities {
            counted.activities.insert(activity.reference.clone());
            if follow {
                queue.extend(activity.detail.clone());
            }
        }
    }
    let own = main.component.clone();
    counted.sets.push(main);
    // every walker keeps a visited set: a loop of detail links can arrive by a merge (§3.5)
    while let Some(target) = queue.pop_front() {
        let component = component_of(&target).to_string();
        if component == own || !counted.stories.insert(target.clone()) {
            continue;
        }
        if !counted.sets.iter().any(|set| set.component == component) {
            match load(&component) {
                Some(set) => counted.sets.push(set),
                None => {
                    counted.not_loaded.insert(component);
                    continue;
                }
            }
        }
        let Some(story) = counted
            .sets
            .iter()
            .find(|set| set.component == component)
            .and_then(|set| set.stories.iter().find(|story| story.reference == target))
        else {
            continue;
        };
        for activity in &story.activities {
            counted.activities.insert(activity.reference.clone());
            queue.extend(activity.detail.clone());
        }
    }
    counted
}

/// A card's count by component.
#[derive(Default)]
struct Tally<'a> {
    parts: BTreeMap<&'a str, usize>,
}

impl<'a> Tally<'a> {
    fn add(&mut self, component: &'a str, count: usize) {
        if count > 0 {
            *self.parts.entry(component).or_insert(0) += count;
        }
    }

    fn total(&self) -> usize {
        self.parts.values().sum()
    }
}

/// A coverage line: its number, what it is out of when it is a part of a whole, and its words.
struct Line {
    value: usize,
    of: Option<usize>,
    text: String,
}

fn line(value: usize, of: Option<usize>, text: String) -> Option<Line> {
    Some(Line { value, of, text })
}

/// Who the counts are for: the component asked about and the site components (the others are upstream).
struct Scope<'a> {
    own: &'a str,
    sites: &'a [String],
}

impl Scope<'_> {
    fn upstream(&self, component: &str) -> bool {
        !self.sites.iter().any(|site| site == component)
    }

    fn upstream_count(&self, tally: &Tally) -> usize {
        tally
            .parts
            .iter()
            .filter(|(component, _)| **component != self.own && self.upstream(component))
            .map(|(_, count)| count)
            .sum()
    }

    /// ", 12 upstream" for the part of `tally` in upstream components other than the component's own.
    fn upstream_note(&self, tally: &Tally) -> String {
        match self.upstream_count(tally) {
            0 => String::new(),
            count => format!(", {count} upstream"),
        }
    }

    /// A card counted from the HEMP files, with its split when another component has a part of it.
    /// Its count's words end with the part in upstream components ("41 activities, 12 upstream", H18).
    fn card(&self, name: &str, tally: &Tally, count_text: String, coverage: Option<Line>) -> Card {
        let count_text = format!("{count_text}{}", self.upstream_note(tally));
        let mut split: Vec<Part> = tally
            .parts
            .iter()
            .map(|(component, count)| Part {
                component: (*component).to_string(),
                count: *count,
                upstream: self.upstream(component),
            })
            .collect();
        split.sort_by_key(|part| part.component != self.own);
        if split.iter().all(|part| part.component == self.own) {
            split.clear();
        }
        let split_text = split
            .iter()
            .map(|part| format!("{} {}", part.component, part.count))
            .collect::<Vec<_>>()
            .join(", ");
        let (coverage, coverage_of, coverage_text) = match coverage {
            Some(Line { value, of, text }) => (Some(value), of, text),
            None => (None, None, String::new()),
        };
        Card {
            name: name.to_string(),
            count: Some(tally.total()),
            count_text,
            coverage,
            coverage_of,
            coverage_text,
            split,
            split_text,
            changed: 0,
            changed_text: String::new(),
        }
    }
}

/// The links changed since of what each card counts.
#[derive(Default)]
struct ChangedLinks(BTreeMap<&'static str, usize>);

/// Where the reviews' links are counted: they have no card, and are in the total only.
const REVIEWS: &str = "Implementation Review";

/// The card of the deployment plans, whose steps' links are counted.
const DEPLOYMENT: &str = "Deployment and Migration Plan";

/// `count` links in words, "" for none.
fn changed_text(count: usize) -> String {
    match count {
        0 => String::new(),
        count => format!("{} changed since", plural(count, "link", "links")),
    }
}

impl ChangedLinks {
    /// The links of every card but the Process Story, which counts the activities they name, and the reviews'.
    fn total(&self) -> usize {
        let links = self.0.iter().filter(|(card, _)| **card != "Process Story");
        links.map(|(_, count)| count).sum()
    }

    fn add(&mut self, card: &'static str, count: usize) {
        *self.0.entry(card).or_insert(0) += count;
    }

    /// Put on each of `cards` how many are changed since, in words too.
    fn mark(&self, cards: &mut [Card]) {
        for card in cards {
            card.changed = self.0.get(card.name.as_str()).copied().unwrap_or_default();
            card.changed_text = match card.changed {
                0 => String::new(),
                count if card.name == "Process Story" => {
                    format!("{} changed since", plural(count, "activity", "activities"))
                }
                count => changed_text(count),
            };
        }
    }
}

/// A card counted by the index: `None` while the index is being built.
fn index_card(name: &str, value: Option<i64>, one: &str, many: &str) -> Card {
    let count = value.map(|value| usize::try_from(value).unwrap_or(0));
    Card {
        name: name.to_string(),
        count,
        count_text: count.map_or_else(
            || "counted once the index is built".to_string(),
            |count| plural(count, one, many),
        ),
        ..Card::default()
    }
}

/// Counts the map's cards for `main` (read with [`read_set`]). With `follow` (a site component) the `detail` links are
/// followed into other components, which `load` reads; `sites` are the site components, the others upstream. `others`
/// are the other loaded components with a `hemp/` set: the derived state reads every set loaded, as a story's rows do
/// (an item of any of them may name a counted activity), while the cards count only the sets reached.
pub(crate) fn count(
    main: HempSet,
    follow: bool,
    sites: &[String],
    others: &[String],
    load: &dyn Fn(&str) -> Option<HempSet>,
    joins: &dyn Joins,
) -> Overview {
    let own = main.component.clone();
    let has_hemp = main.present;
    // every set is read first: a link of any of them may name a story or an activity of another by an earlier reference
    let mut unreached: Vec<HempSet> = std::iter::once(main)
        .chain(others.iter().filter(|name| **name != own).filter_map(|name| load(name)))
        .collect();
    present::resolve(&mut unreached);
    let main = unreached.remove(0);
    let counted = reach(
        main,
        follow,
        &mut |component| match unreached.iter().position(|set| set.component == component) {
            Some(at) => Some(unreached.remove(at)),
            None => load(component),
        },
    );
    let scope = Scope { own: &own, sites };
    let activities = &counted.activities;
    let names = |links: &[String]| links.iter().any(|reference| activities.contains(reference));
    // the items of a set that count: all of the component's own; another's only when they name a counted activity
    let counts = |set: &HempSet, links: &[String]| set.component == own || names(links);

    // the joins: every index id a design names, asked at once
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for set in &counted.sets {
        for outline in &set.outlines {
            ids.extend(outline.prototypes.iter().chain(&outline.implements).cloned());
        }
        for item in set.statements.iter().chain(&set.processes).chain(&set.interfaces) {
            ids.extend(item.implements.iter().cloned());
        }
        for scenario in &set.scenarios {
            ids.extend(scenario.specs.iter().cloned());
        }
        for plan in &set.deployments {
            ids.extend(plan.migrations.iter().flatten().cloned());
        }
    }
    ids.extend(States::ids(counted.sets.iter().chain(&unreached)));
    let existing = joins.existing(&ids);
    let states = States::new(counted.sets.iter().chain(&unreached), existing.as_ref());
    let pins = Pins::new(counted.sets.iter().chain(&unreached));
    let mut changed = ChangedLinks::default();
    changed.add(
        "Process Story",
        activities.iter().filter(|activity| pins.to(activity) > 0).count(),
    );
    for set in &counted.sets {
        let mut add = |card: &'static str, activities: &[String], links: &LinkPins| {
            if counts(set, activities) {
                changed.add(card, pins.changed(links));
            }
        };
        for (kind, item) in &set.analysis {
            let card = match kind {
                Analysed::Overlap | Analysed::Partial => "Overlap Description",
                Analysed::Gap | Analysed::NoSystem => "Gap Description",
            };
            add(card, &item.activities, &item.pins);
        }
        for outline in &set.outlines {
            add("Screen Outline", &outline.activities, &outline.pins);
        }
        for (card, items) in [
            ("Data Statement", &set.statements),
            ("Process Outline", &set.processes),
            ("System Interface", &set.interfaces),
        ] {
            for item in items {
                add(card, &item.activities, &item.pins);
            }
        }
        for review in &set.reviews {
            add(REVIEWS, &review.activities, &review.pins);
        }
        for plan in &set.deployments {
            add(DEPLOYMENT, &plan.activities, &plan.pins);
        }
        for scenario in &set.scenarios {
            if set.component == own || counted.stories.contains(&scenario.story) {
                changed.add("High Level Test Scenario", pins.changed(&scenario.pins));
            }
        }
    }
    // without the index a link cannot be verified: it counts as written
    let found = |id: &String| existing.as_ref().is_none_or(|found| found.contains(id));
    let made = |links: &[String]| links.iter().any(found);

    let mut cards = Vec::new();

    // the stories and activities, and the actors
    let mut stories = Tally::default();
    let mut acts = Tally::default();
    let mut unacted = 0;
    let mut actors = Tally::default();
    for set in &counted.sets {
        let mut named: BTreeSet<&str> = BTreeSet::new();
        for story in set
            .stories
            .iter()
            .filter(|story| counted.stories.contains(&story.reference))
        {
            stories.add(&set.component, 1);
            acts.add(&set.component, story.activities.len());
            for activity in &story.activities {
                if activity.actors.is_empty() || !activity.actors.iter().all(|actor| set.actors.contains(actor)) {
                    unacted += 1;
                }
                named.extend(
                    activity
                        .actors
                        .iter()
                        .filter(|actor| set.actors.contains(*actor))
                        .map(String::as_str),
                );
            }
        }
        // another component's actors count when a counted activity names them
        let actor_count = if set.component == own {
            set.actors.len()
        } else {
            named.len()
        };
        actors.add(&set.component, actor_count);
    }
    let total = acts.total();

    // the requirements
    let mut objectives = Tally::default();
    let mut served: BTreeSet<&str> = BTreeSet::new();
    let mut requirements = Tally::default();
    let mut open_ideas = 0;
    let mut experiences = Tally::default();
    for set in &counted.sets {
        for item in set.objectives.iter().filter(|item| counts(set, &item.activities)) {
            objectives.add(&set.component, 1);
            served.extend(
                item.activities
                    .iter()
                    .filter(|reference| activities.contains(*reference))
                    .map(String::as_str),
            );
        }
        let count = |items: &[Item]| items.iter().filter(|item| counts(set, &item.activities)).count();
        requirements.add(&set.component, count(&set.requirements));
        experiences.add(&set.component, count(&set.experiences));
        open_ideas += set
            .ideas
            .iter()
            .filter(|(done, item)| !done && counts(set, &item.activities))
            .count();
    }
    cards.push(scope.card(
        "Business Case",
        &objectives,
        plural(objectives.total(), "objective", "objectives"),
        line(
            served.len(),
            Some(total),
            format!("{} of {total} activities linked to an objective", served.len()),
        ),
    ));
    cards.push(scope.card(
        "Requirement Statement",
        &requirements,
        plural(requirements.total(), "statement", "statements"),
        line(
            open_ideas,
            None,
            format!("{} not yet incorporated", plural(open_ideas, "idea", "ideas")),
        ),
    ));
    cards.push(scope.card(
        "Experience Story",
        &experiences,
        plural(experiences.total(), "story", "stories"),
        None,
    ));
    cards.push(scope.card(
        "Process Story",
        &acts,
        format!(
            "{}, {}",
            plural(stories.total(), "story", "stories"),
            plural(total, "activity", "activities")
        ),
        line(
            unacted,
            Some(total),
            format!(
                "{} without an actor definition",
                plural(unacted, "activity", "activities")
            ),
        ),
    ));
    cards.push(scope.card(
        "Actor Definition",
        &actors,
        plural(actors.total(), "actor", "actors"),
        None,
    ));

    // the overlaps and gaps: each activity's own analysis, by the derived state's rule (a component no analysis names
    // has every activity a gap; of several items naming one, the partial overlap, then the gap, then the overlap)
    let mut overlaps = Tally::default();
    let mut partial = 0;
    let mut gaps = Tally::default();
    let mut no_system = 0;
    let mut not_analysed = 0;
    let mut gap_activities: BTreeSet<&str> = BTreeSet::new();
    let mut by_state: BTreeMap<State, usize> = BTreeMap::new();
    for reference in activities {
        let component = component_of(reference);
        *by_state.entry(states.of(reference)).or_insert(0) += 1;
        match states.analysis(reference).map(|(kind, _)| kind) {
            Some(Analysed::Overlap) => overlaps.add(component, 1),
            Some(Analysed::Partial) => {
                overlaps.add(component, 1);
                partial += 1;
                gap_activities.insert(reference);
            }
            Some(Analysed::Gap) => {
                gaps.add(component, 1);
                gap_activities.insert(reference);
            }
            Some(Analysed::NoSystem) => no_system += 1,
            None => not_analysed += 1,
        }
    }
    let not_analysed_line = || {
        line(
            not_analysed,
            Some(total),
            format!("{} not analysed", plural(not_analysed, "activity", "activities")),
        )
    };
    let partial_note = if partial > 0 {
        format!(" ({partial} partial)")
    } else {
        String::new()
    };
    cards.push(scope.card(
        "Overlap Description",
        &overlaps,
        format!("{}{partial_note}", plural(overlaps.total(), "activity", "activities")),
        not_analysed_line(),
    ));
    let no_system_note = if no_system > 0 {
        format!(", {no_system} with no system interaction")
    } else {
        String::new()
    };
    cards.push(scope.card(
        "Gap Description",
        &gaps,
        format!("{}{no_system_note}", plural(gaps.total(), "activity", "activities")),
        not_analysed_line(),
    ));

    // the designs
    let mut outlines = Tally::default();
    let mut outlined: BTreeSet<&str> = BTreeSet::new();
    let mut wireframes = Tally::default();
    let mut sketch_only = 0;
    let mut targets = Tally::default();
    let mut screens = Tally::default();
    let mut statements = Tally::default();
    let mut statements_made = 0;
    let mut mapped = Tally::default();
    let mut unmapped = 0;
    let mut processes = Tally::default();
    let mut processes_made = 0;
    let mut interfaces = Tally::default();
    let mut interfaces_made = 0;
    for set in &counted.sets {
        let component = set.component.as_str();
        for outline in set.outlines.iter().filter(|outline| counts(set, &outline.activities)) {
            outlines.add(component, 1);
            outlined.extend(
                outline
                    .activities
                    .iter()
                    .map(String::as_str)
                    .filter(|reference| gap_activities.contains(reference)),
            );
            if made(&outline.prototypes) || outline.image {
                wireframes.add(component, 1);
            } else if outline.sketch {
                sketch_only += 1;
            }
            if made(&outline.implements) {
                screens.add(component, 1);
            }
            targets.add(component, outline.targets);
            mapped.add(component, outline.mapped);
            unmapped += outline.fields.saturating_sub(outline.mapped);
        }
        for item in set.statements.iter().filter(|item| counts(set, &item.activities)) {
            statements.add(component, 1);
            statements_made += usize::from(made(&item.implements));
        }
        for item in set.processes.iter().filter(|item| counts(set, &item.activities)) {
            processes.add(component, 1);
            processes_made += usize::from(made(&item.implements));
        }
        for item in set.interfaces.iter().filter(|item| counts(set, &item.activities)) {
            interfaces.add(component, 1);
            interfaces_made += usize::from(made(&item.implements));
            mapped.add(component, item.mapped);
            unmapped += item.fields.saturating_sub(item.mapped);
        }
    }
    let gap_total = gap_activities.len();
    cards.push(scope.card(
        "Screen Outline",
        &outlines,
        plural(outlines.total(), "outline", "outlines"),
        line(
            outlined.len(),
            Some(gap_total),
            format!("{} of {gap_total} gap activities in an outline", outlined.len()),
        ),
    ));
    cards.push(scope.card(
        "Functional Wireframe",
        &wireframes,
        plural(wireframes.total(), "prototype or image", "prototypes or images"),
        line(
            sketch_only,
            None,
            format!(
                "{} with only a layout sketch",
                plural(sketch_only, "outline", "outlines")
            ),
        ),
    ));
    cards.push(scope.card(
        "Screen Flow Diagram",
        &targets,
        format!("derived: {}", plural(targets.total(), "transition", "transitions")),
        None,
    ));
    let statement_total = statements.total();
    cards.push(scope.card(
        "Data Statement",
        &statements,
        plural(statement_total, "statement", "statements"),
        line(
            statements_made,
            Some(statement_total),
            format!("{statements_made} of {statement_total} with something made in the model"),
        ),
    ));
    let built = joins.built(&own);
    cards.push(index_card(
        "Data Model",
        built.map(|built| built.entities),
        "entity or extension",
        "entities and extensions",
    ));
    cards.push(scope.card(
        "Data Mapping",
        &mapped,
        plural(mapped.total(), "field mapped", "fields mapped"),
        line(
            unmapped,
            None,
            format!("{} without a mapping", plural(unmapped, "field", "fields")),
        ),
    ));
    cards.push(index_card(
        "Initial Data",
        built.map(|built| built.data_files),
        "data file",
        "data files",
    ));
    let process_total = processes.total();
    cards.push(scope.card(
        "Process Outline",
        &processes,
        plural(process_total, "process outline", "process outlines"),
        line(
            processes_made,
            Some(process_total),
            format!("{processes_made} of {process_total} with a service"),
        ),
    ));
    let interface_total = interfaces.total();
    cards.push(scope.card(
        "System Interface",
        &interfaces,
        plural(interface_total, "interface", "interfaces"),
        line(
            interfaces_made,
            Some(interface_total),
            format!("{interfaces_made} of {interface_total} with a service"),
        ),
    ));

    // what is built, and the tests
    cards.push(scope.card(
        "Screen",
        &screens,
        format!(
            "{} of {} finished",
            screens.total(),
            plural(outlines.total(), "outline", "outlines")
        ),
        None,
    ));
    cards.push(index_card(
        "Service & API",
        built.map(|built| built.services),
        "service",
        "services",
    ));
    let mut scenarios = Tally::default();
    let mut steps_ran = StepCounts::default();
    let mut tested: BTreeSet<&str> = BTreeSet::new();
    for set in &counted.sets {
        for scenario in &set.scenarios {
            let reached = counted.stories.contains(&scenario.story);
            if set.component != own && !reached {
                continue;
            }
            scenarios.add(&set.component, 1);
            steps_ran.join(&joins.results(&set.component, scenario));
            if reached {
                tested.insert(scenario.story.as_str());
            }
        }
    }
    let story_total = stories.total();
    cards.push(scope.card(
        "High Level Test Scenario",
        &scenarios,
        plural(scenarios.total(), "scenario", "scenarios"),
        line(
            tested.len(),
            Some(story_total),
            match steps_ran.text() {
                ran if ran.is_empty() => format!("{} of {story_total} stories with one", tested.len()),
                // what the last runs say, beside the counts: no state is made of it (H39)
                ran => format!("{} of {story_total} stories with one; steps: {ran}", tested.len()),
            },
        ),
    ));
    // the component's regression specs, with no coverage line: a scenario's spec is in the acceptance suite (§7.5,
    // amended 2026-12-05), so "specs a scenario names" would always read 0 (§6, amended 2026-12-05)
    cards.push(index_card(
        "Low Level (Task) Test Scenario",
        built.map(|built| built.specs),
        "spec",
        "specs",
    ));

    // the last artifacts of the diagram (H38): an outline counts for them when its card counts it
    let mut designs = Tally::default();
    let mut rules = 0;
    let mut styled: BTreeSet<&str> = BTreeSet::new();
    let mut pages: BTreeMap<&str, &str> = BTreeMap::new();
    let mut documented_stories = 0;
    let mut documented_outlines = 0;
    let mut plans = Tally::default();
    let (mut steps, mut migrations, mut migrated) = (0, 0, 0);
    let counted_outlines: BTreeSet<&str> = counted
        .sets
        .iter()
        .flat_map(|set| set.outlines.iter().filter(|outline| counts(set, &outline.activities)))
        .map(|outline| outline.reference.as_str())
        .collect();
    for set in &counted.sets {
        let component = set.component.as_str();
        for design in &set.graphic_designs {
            let mut of = design
                .outlines
                .iter()
                .map(String::as_str)
                .filter(|outline| counted_outlines.contains(outline))
                .peekable();
            if set.component == own || of.peek().is_some() {
                designs.add(component, 1);
                rules += design.rules;
                styled.extend(of);
            }
        }
        let of_stories = set
            .stories
            .iter()
            .filter(|story| counted.stories.contains(&story.reference))
            .map(|story| (&story.pages, true));
        let of_outlines = set
            .outlines
            .iter()
            .filter(|outline| counted_outlines.contains(outline.reference.as_str()))
            .map(|outline| (&outline.pages, false));
        for (named, story) in of_stories.chain(of_outlines).filter(|(named, _)| !named.is_empty()) {
            // a page is its own component's, whichever design names it
            pages.extend(named.iter().map(|page| (page.as_str(), page_component(page))));
            documented_stories += usize::from(story);
            documented_outlines += usize::from(!story);
        }
        for plan in set.deployments.iter().filter(|plan| counts(set, &plan.activities)) {
            plans.add(component, 1);
            steps += plan.steps;
            migrations += plan.migrations.len();
            migrated += plan.migrations.iter().filter(|implements| made(implements)).count();
        }
    }
    let outline_total = outlines.total();
    cards.push(scope.card(
        "Graphic Design",
        &designs,
        format!(
            "{}, {}",
            plural(designs.total(), "design", "designs"),
            plural(rules, "style rule", "style rules")
        ),
        line(
            styled.len(),
            Some(outline_total),
            format!("{} of {outline_total} outlines with one", styled.len()),
        ),
    ));
    let mut documentation = Tally::default();
    for component in pages.values() {
        documentation.add(component, 1);
    }
    cards.push(scope.card(
        "End User Documentation",
        &documentation,
        format!("{} linked", plural(documentation.total(), "page", "pages")),
        line(
            documented_stories,
            Some(story_total),
            format!(
                "{documented_stories} of {story_total} stories and {documented_outlines} of {outline_total} outlines \
                 with a page"
            ),
        ),
    ));
    cards.push(scope.card(
        DEPLOYMENT,
        &plans,
        format!(
            "{}, {}",
            plural(plans.total(), "plan", "plans"),
            plural(steps, "step", "steps")
        ),
        line(
            migrated,
            Some(migrations),
            format!("{migrated} of {migrations} migration items with a service or data file"),
        ),
    ));

    changed.mark(&mut cards);

    Overview {
        component: own.clone(),
        site: follow,
        has_hemp,
        start_story: total == 0,
        indexed: existing.is_some(),
        reached: counted.sets.iter().map(|set| set.component.clone()).collect(),
        not_loaded: counted.not_loaded.iter().cloned().collect(),
        stories: story_total,
        activities: total,
        upstream_activities: scope.upstream_count(&acts),
        cards,
        changed: changed.total(),
        changed_text: changed_text(changed.total()),
        results_text: steps_ran.ran_text(),
        states_text: by_state
            .iter()
            .map(|(state, count)| format!("{count} {}", state.text()))
            .collect::<Vec<_>>()
            .join(", "),
        states: by_state
            .into_iter()
            .map(|(state, count)| StateCount {
                state: state.key().to_string(),
                state_text: state.text().to_string(),
                count,
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The service.

/// The components of `factory` with a `hemp/` set, in load order.
fn hemp_components(factory: &ExecutionContextFactory) -> Vec<String> {
    factory
        .components()
        .iter()
        .filter(|component| component.location.join(HEMP_DIR).is_dir())
        .map(|component| component.name.clone())
        .collect()
}

/// The instance's own work by component: the site components (the default one first), then those in a root
/// developed here. Its stories' detail links are followed, and its parts are not counted upstream.
pub(crate) fn own_components(sites: &[String], roots: &[crate::roots::Root]) -> Vec<String> {
    let mut own = sites.to_vec();
    for component in roots
        .iter()
        .filter(|root| root.developed)
        .flat_map(|root| root.components.iter())
    {
        if !own.contains(&component.name) {
            own.push(component.name.clone());
        }
    }
    own
}

// hemp: dev-aide:outline/Overview dev-aide:process/DerivedState
/// `get#HempOverview`: the map's counts for `component`, the site component by default (else the first with a
/// `hemp/` set), with the components a picker offers.
fn get_hemp_overview(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    tier::require(Tier::View)?;
    let factory = ec.factory();
    let facade = factory.entity();
    let settings = Settings::of(factory, facade.as_ref());
    let components = factory.components();
    let location = |name: &str| {
        components
            .iter()
            .find(|component| component.name == name)
            .map(|component| component.location.clone())
    };
    let with_hemp = hemp_components(factory);
    // the instance's own work: the site components, then the components of the roots developed here (not upstream)
    let own = own_components(
        &settings.site_components,
        &crate::roots::roots(factory, &settings, facade.as_ref())?,
    );
    let asked = text(parameters, "component");
    let name = if asked.is_empty() {
        own.iter()
            .find(|name| location(name).is_some())
            .cloned()
            .or_else(|| with_hemp.first().cloned())
            .unwrap_or_default()
    } else {
        asked
    };
    let main = match location(&name) {
        Some(dir) => read_set(&name, &dir),
        None if name.is_empty() => HempSet::default(),
        None => return Err(LibError::new(format!("no component {name} is loaded"))),
    };
    let follow = own.contains(&name);
    let load = |component: &str| location(component).map(|dir| read_set(component, &dir));
    let joins = IndexJoins {
        factory,
        ran: Some(Results::new(ec)),
    };
    let overview = count(main, follow, &own, &with_hemp, &load, &joins);
    // the picker: the components with a hemp/ set, and the one shown when it has none
    let mut offered = with_hemp;
    if !name.is_empty() && !offered.contains(&name) {
        offered.insert(0, name);
    }
    let picker: Vec<serde_json::Value> = offered
        .iter()
        .map(|component| {
            serde_json::json!({ "value": component, "label": component,
                "site": settings.site_components.contains(component) })
        })
        .collect();
    let mut out = Parameters::new();
    if let serde_json::Value::Object(map) = serde_json::to_value(&overview).unwrap_or(serde_json::Value::Null) {
        for (key, value) in map {
            out.insert(key, moqui_lib::json::from_json(&value));
        }
    }
    out.insert("components".into(), json_value(&picker));
    Ok(out)
}

#[cfg(test)]
#[path = "overview_tests.rs"]
mod tests;
