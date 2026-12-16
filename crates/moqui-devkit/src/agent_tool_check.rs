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
//! literal name, those that a service written in XML calls in turn, and its own deletes.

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

/// A problem of `node`: its rule and its detail.
pub(crate) type Found = (MNode, &'static str, String);

/// The problems of the tools of `root`, a `screen` or a `screen-extend` as it is written.
pub(crate) fn problems(factory: &Arc<ExecutionContextFactory>, root: &MNode) -> Vec<Found> {
    let mut found = Vec::new();
    let mut tools: Vec<AgentTool> = Vec::new();
    let transitions: BTreeSet<String> = root
        .child_iter()
        .filter(|node| matches!(node.name().as_str(), "transition" | "transition-include"))
        .filter_map(|node| node.attribute("name"))
        .collect();
    let mut skills = 0;
    let mut first = None;
    for node in root.child_iter() {
        let tool = match node.name().as_str() {
            "agent-skill" => {
                skills += 1;
                if skills > 1 {
                    found.push((node.clone(), DEFINITION, "a screen has one agent-skill".to_string()));
                }
                first.get_or_insert_with(|| node.clone());
                continue;
            }
            "agent-tool" => match AgentTool::read(&node, "") {
                Ok(tool) => {
                    if let Some(why) = document_fault(&tool, &node) {
                        found.push((node.clone(), DOCUMENT, format!("agent-tool {}: {why}", tool.name)));
                    }
                    tool
                }
                Err(message) => {
                    found.push((node.clone(), DEFINITION, message));
                    continue;
                }
            },
            "agent-tool-include" => match included(factory, &node) {
                Ok(tool) => tool,
                Err(message) => {
                    found.push((node.clone(), INCLUDE, message));
                    continue;
                }
            },
            _ => continue,
        };
        first.get_or_insert_with(|| node.clone());
        let name = &tool.name;
        if tools.iter().any(|had| had.name == *name) {
            found.push((node.clone(), DEFINITION, format!("another tool is named {name}")));
            continue;
        }
        // one name in the artifact group would grant both
        if transitions.contains(name) {
            found.push((
                node.clone(),
                DEFINITION,
                format!("a transition is named {name} too, and one authorization names both"),
            ));
        }
        tools.push(tool);
    }
    if let Some(first) = first {
        let skill = root.first_named("agent-skill").and_then(|node| AgentSkill::read(&node));
        if let Some(why) = over_budget(skill.as_ref(), &tools) {
            found.push((first, BUDGET, why));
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
    let failed = |why: &str| format!("agent-tool-include {name} of {location}: {why}");
    if !location.starts_with("component://") {
        return Err(failed("not a component:// location"));
    }
    let def = ScreenFacade::of(factory)
        .screen_def(factory, &location)
        .map_err(|err| failed(err.message()))?;
    def.agent_tools
        .iter()
        .find(|tool| tool.name == name)
        .cloned()
        .ok_or_else(|| failed("no such tool"))
}

/// Why `tool` may not be a `document` one; None for one that may, or that has no `document`.
fn document_fault(tool: &AgentTool, node: &MNode) -> Option<String> {
    let document = tool.document.as_deref()?;
    if tool.read_only() {
        return Some("a tool that only reads (authz-action view) has no document to change".to_string());
    }
    // a service that is not there is the reference check's
    if tool
        .parameter_names()
        .is_ok_and(|names| !names.iter().any(|name| name == document))
    {
        return Some(format!("its document {document} is not one of its parameters"));
    }
    // the preview changes nothing wherever it reaches
    let body = node
        .first_named("actions")
        .or_else(|| node.first_named("service-call"))?;
    let mut acts = Acts::default();
    acts.read(&body);
    if let Some(delete) = acts.deletes {
        return Some(format!("it deletes ({delete})"));
    }
    let mut seen = BTreeSet::new();
    acts.services
        .iter()
        .find_map(|service| acting(service, DEPTH, &mut seen))
        .map(|why| format!("it calls {why}"))
}

/// What a body does that its text shows.
#[derive(Default)]
struct Acts {
    services: Vec<String>,
    deletes: Option<String>,
}

impl Acts {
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
