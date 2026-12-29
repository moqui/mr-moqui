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

//! The checks of a screen's tools for agents (`agent-tool`, `agent-tool-include`, `agent-skill`;
//! docs/dev/JS-Screen-Scripts.md "Tools for agents"): each reads, an include names a tool that is there, a tool with a
//! `document` changes that one thing and neither deletes nor sends, and the screen keeps to its budget. Their scripts are
//! the expression lint's.
//!
//! What a script does is not known from its text, so a `document` tool is also held to its document as it runs
//! (`moqui_core::entity::fence::enter_document`). Here it is refused for what can be seen: the services it calls by a
//! literal name, those that a service written in XML calls in turn, and its own deletes. A script module it names by a
//! literal location is read too, but which of its functions the tool reaches is not known, so what is found there is a
//! warning.

use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::fence::Effect;
use moqui_core::screen::agent_tools::{self, AgentSkill, AgentTool};
use moqui_core::screen::{ScreenDef, ScreenFacade};
use moqui_lib::node::MNode;
use regex::Regex;

pub(crate) const DEFINITION: &str = "agent-tool.definition";
pub(crate) const INCLUDE: &str = "agent-tool.include";
pub(crate) const DOCUMENT: &str = "agent-tool.document";
pub(crate) const BUDGET: &str = "agent-tool.budget";

/// How deep a service's own calls are followed.
const DEPTH: usize = 4;

/// The verbs of a service that deletes a record, or tells someone something.
const ACTING_VERBS: &[&str] = &[
    "delete", "remove", "purge", "send", "resend", "email", "notify", "publish", "invite", "share",
];

/// A service called by a literal name: `.name("a.b.C.verb#Noun")`, or its verb and noun apart.
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\.\s*name\(\s*["']([\w.#]+)["']\s*(?:,\s*["']([\w.]+)["']\s*)?\)"#).expect("a regex")
});
/// A delete of an entity value or of a find's rows: `.delete()` of a Map or a Set takes a key.
static DELETE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.\s*(?:(?:delete|deleteAll)\(\s*\)|deleteRelated\()").expect("a regex"));

/// A script module by a literal location.
static MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\.\s*resource\s*\.\s*script\(\s*["'](component://[\w./-]+\.js)["']\s*\)"#).expect("a regex")
});

/// The transitions every screen has, as `moqui_core::screen::Implicit`.
const IMPLICIT: [&str; 5] = [
    "actions",
    "formSelectColumns",
    "formSaveFind",
    "screenDoc",
    "scanResolve",
];

/// A problem of `node`: its rule and its detail, and whether it may be none (a warning).
pub(crate) struct Found {
    pub node: MNode,
    pub rule: &'static str,
    pub detail: String,
    pub maybe: bool,
}

impl Found {
    fn new(node: &MNode, rule: &'static str, detail: impl Into<String>) -> Self {
        Self {
            node: node.clone(),
            rule,
            detail: detail.into(),
            maybe: false,
        }
    }
}

/// The problems of the tools of `root`, a `screen` or a `screen-extend` as it is written. `base` is the location of the
/// screen a `screen-extend` extends.
pub(crate) fn problems(factory: &Arc<ExecutionContextFactory>, root: &MNode, base: Option<&str>) -> Vec<Found> {
    let mut found = Vec::new();
    let mut tools: Vec<AgentTool> = Vec::new();
    let mut transitions: BTreeSet<String> = root
        .child_iter()
        .filter(|node| matches!(node.name().as_str(), "transition" | "transition-include"))
        .filter_map(|node| node.attribute("name"))
        .chain(IMPLICIT.map(str::to_string))
        .collect();
    let mut set_by_screen = names_set(root);
    // a base screen that does not load is the extension's own problem (`--extensions`)
    let has_tools = root.child_iter().any(|node| node.name().starts_with("agent-tool"));
    let base = base
        .filter(|_| has_tools)
        .and_then(|base| ScreenFacade::of(factory).screen_def(factory, base).ok());
    if let Some(base) = &base {
        transitions.extend(base.transitions.iter().map(|transition| transition.name.clone()));
        set_by_screen.extend(base.pinned_names.iter().cloned());
    }
    let mut skills = 0;
    let mut first = None;
    for node in root.child_iter() {
        let tool = match node.name().as_str() {
            "agent-skill" => {
                skills += 1;
                if skills > 1 {
                    found.push(Found::new(&node, DEFINITION, "a screen has one agent-skill"));
                }
                first.get_or_insert_with(|| node.clone());
                continue;
            }
            "agent-tool" => match AgentTool::read(&node, "") {
                Ok(tool) => {
                    if let Some(fault) = document_fault(factory, &tool, &node, &set_by_screen) {
                        let (Fault::Is(why) | Fault::MayBe(why)) = &fault;
                        found.push(Found {
                            maybe: matches!(fault, Fault::MayBe(_)),
                            ..Found::new(&node, DOCUMENT, format!("agent-tool {}: {why}", tool.name))
                        });
                    }
                    tool
                }
                Err(message) => {
                    found.push(Found::new(&node, DEFINITION, message));
                    continue;
                }
            },
            "agent-tool-include" => match included(factory, &node) {
                Ok(tool) => {
                    // the rest of its document is checked where it is defined
                    if let Some(document) = tool.document.as_deref().filter(|name| set_by_screen.contains(*name)) {
                        found.push(Found::new(
                            &node,
                            DOCUMENT,
                            format!("agent-tool-include {}: {}", tool.name, set_document(document)),
                        ));
                    }
                    tool
                }
                Err(message) => {
                    found.push(Found::new(&node, INCLUDE, message));
                    continue;
                }
            },
            _ => continue,
        };
        first.get_or_insert_with(|| node.clone());
        let name = &tool.name;
        if tools.iter().any(|had| had.name == *name) {
            found.push(Found::new(&node, DEFINITION, format!("another tool is named {name}")));
            continue;
        }
        // one name in the artifact group would grant both
        if transitions.contains(name) {
            found.push(Found::new(
                &node,
                DEFINITION,
                format!("a transition is named {name} too, and one authorization names both"),
            ));
        }
        tools.push(tool);
    }
    if let Some(first) = first {
        let skill = root.first_named("agent-skill").and_then(|node| AgentSkill::read(&node));
        if let Some(why) = over_budget(skill.as_ref(), &tools) {
            found.push(Found::new(&first, BUDGET, why));
        }
    }
    found
}

/// What is past the budget of a screen's tools with every extension merged; None for a screen within it.
pub(crate) fn screen_over_budget(def: &ScreenDef) -> Option<String> {
    over_budget(def.agent_skill.as_ref(), &def.agent_tools)
}

fn over_budget(skill: Option<&AgentSkill>, tools: &[AgentTool]) -> Option<String> {
    if tools.len() > agent_tools::MAX_TOOLS {
        return Some(format!("{} agent tools", tools.len()));
    }
    // a service or an entity that is not there is the reference check's
    let size = agent_tools::screen_size(skill, tools).ok()?;
    (size > agent_tools::MAX_CHARACTERS).then(|| format!("the agent tools take {size} characters"))
}

fn included(factory: &Arc<ExecutionContextFactory>, node: &MNode) -> Result<AgentTool, String> {
    let name = node.attribute("name").unwrap_or_default();
    let location = node.attribute("location").unwrap_or_default();
    agent_tools::included(factory, &location, &name)
        .map_err(|why| format!("agent-tool-include {name} of {location}: {why}"))
}

/// The names a screen sets itself, which a call cannot give: its always-actions' `set` fields and its parameters with a
/// `from` or a `value`.
fn names_set(screen: &MNode) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = screen
        .child_iter()
        .filter(|node| node.has_name("parameter"))
        .filter(|node| {
            ["from", "value"]
                .iter()
                .any(|name| node.attribute(name).is_some_and(|text| !text.is_empty()))
        })
        .filter_map(|node| node.attribute("name"))
        .collect();
    let mut nodes: Vec<MNode> = screen.first_named("always-actions").into_iter().collect();
    while let Some(node) = nodes.pop() {
        if node.has_name("set") {
            names.extend(node.attribute("field"));
        }
        nodes.extend(node.child_iter());
    }
    names
}

fn set_document(document: &str) -> String {
    format!(
        "its document {document} is set by the screen as it runs, so nobody could be asked about it: take it from the page \
         or from the call"
    )
}

/// What is wrong with a `document` tool, or may be.
enum Fault {
    Is(String),
    MayBe(String),
}

/// Why `tool` may not be a `document` one; None for one that may, or that has no `document`.
fn document_fault(
    factory: &Arc<ExecutionContextFactory>,
    tool: &AgentTool,
    node: &MNode,
    set_by_screen: &BTreeSet<String>,
) -> Option<Fault> {
    let document = tool.document.as_deref()?;
    if tool.read_only() {
        return Some(Fault::Is(
            "a tool that only reads (authz-action view) has no document to change".to_string(),
        ));
    }
    // a leave once for the document is no leave to delete
    if tool.authz_action() == "delete" {
        return Some(Fault::Is(
            "a tool that deletes (authz-action delete) asks each time, so it has no document".to_string(),
        ));
    }
    if tool.readers.is_none() {
        return Some(Fault::Is(format!(
            "its document {document} has no readers, the service that tells who sees it, so nobody could be told what they \
             allow"
        )));
    }
    if set_by_screen.contains(document) {
        return Some(Fault::Is(set_document(document)));
    }
    // a service that is not there is the reference check's
    if tool
        .parameter_names()
        .is_ok_and(|names| !names.iter().any(|name| name == document))
    {
        return Some(Fault::Is(format!(
            "its document {document} is not one of its parameters"
        )));
    }
    // the preview changes nothing wherever it reaches
    let body = node
        .first_named("actions")
        .or_else(|| node.first_named("service-call"))?;
    let mut acts = Acts::default();
    acts.read(&body);
    if let Some(take_back) = node.first_named("take-back") {
        acts.read(&take_back);
    }
    if let Some(why) = acts.acting() {
        return Some(Fault::Is(why));
    }
    let own = |location: &&String| !location.starts_with("http:") && !location.starts_with("https:");
    acts.modules.iter().filter(own).find_map(|location| {
        let text = factory.resource().get(location).ok()?.read_text().ok()?;
        let mut module = Acts::default();
        module.script(&text);
        let why = module.acting()?;
        Some(Fault::MayBe(format!(
            "it calls {location}, where {why}: see that the tool does not reach that"
        )))
    })
}

/// What a body does that its text shows.
#[derive(Default)]
struct Acts {
    services: Vec<String>,
    deletes: Option<String>,
    modules: BTreeSet<String>,
}

impl Acts {
    /// That it deletes, sends or reaches another system, when it does.
    fn acting(&self) -> Option<String> {
        if let Some(delete) = &self.deletes {
            return Some(format!("it deletes ({delete})"));
        }
        let mut seen = BTreeSet::new();
        self.services
            .iter()
            .find_map(|service| acting(service, DEPTH, &mut seen))
            .map(|why| format!("it calls {why}"))
    }

    fn read(&mut self, node: &MNode) {
        let name = node.name();
        if name.starts_with("entity-delete") {
            self.deletes.get_or_insert(name);
        } else if matches!(name.as_str(), "service-call" | "service-group") {
            self.services
                .extend(node.attribute("name").filter(|name| crate::refs::is_literal(name)));
        }
        node.for_each_attribute(|attribute, value| {
            if matches!(attribute, "from" | "condition" | "in-map") {
                self.script(value);
            }
        });
        if let Some(text) = node.text() {
            self.script(&text);
        }
        for child in node.child_iter() {
            self.read(&child);
        }
    }

    fn script(&mut self, text: &str) {
        for call in CALL.captures_iter(text) {
            self.services.push(match call.get(2) {
                Some(noun) => format!("{}#{}", &call[1], noun.as_str()),
                None => call[1].to_string(),
            });
        }
        self.modules
            .extend(MODULE.captures_iter(text).map(|module| module[1].to_string()));
        if let Some(found) = DELETE.find(text) {
            self.deletes.get_or_insert(found.as_str().to_string());
        }
    }
}

/// The service `name`, or one it calls, that deletes, sends or reaches another system.
fn acting(name: &str, depth: usize, seen: &mut BTreeSet<String>) -> Option<String> {
    if depth == 0 || !seen.insert(name.to_string()) {
        return None;
    }
    let verb = name
        .split('#')
        .next()
        .unwrap_or(name)
        .rsplit('.')
        .next()
        .unwrap_or(name);
    if ACTING_VERBS.contains(&verb) {
        return Some(name.to_string());
    }
    let def = moqui_core::service::define::find(name)?;
    if let Some(effect @ (Effect::Mail | Effect::RemoteCall | Effect::Print)) = def.outside_effect {
        return Some(format!("{name} ({})", effect.as_str()));
    }
    let body = MNode::parse_text(name, &def.actions).ok()?;
    let mut acts = Acts::default();
    acts.read(&body);
    acts.services
        .iter()
        .find_map(|service| acting(service, depth - 1, seen))
        .map(|why| format!("{name}, which calls {why}"))
}
