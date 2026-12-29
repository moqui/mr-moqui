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

//! The tools a screen defines for agents (docs/dev/JS-Screen-Scripts.md "Tools for agents"): `agent-tool`,
//! `agent-tool-include` and `agent-skill`, children of a `screen` and of a `screen-extend`.
//!
//! No request reaches a tool: it is no transition, so no path names it, and only [`run`] and [`preview`] run one, for a
//! call the agent runtime made. They come from the files of loaded components alone. A proposed screen, a screen under a
//! preview's overlay, and one with `ai-opt-out` on its path offer none.
//!
//! A tool runs as the current user, as a transition of its screen does: the screens of the path with their
//! always-actions, then the authorization of `<screen location>/<tool>` as an `AT_XML_SCREEN_TRANS`, then its actions or
//! its service, in one transaction. One that only reads (`authz-action="view"`) and every preview run in the read fence,
//! and one with a `document` in the fence of that document ([`fence::enter_document`]); the always-actions of those three
//! run in the read fence.
//!
//! What the page and the screen have is theirs. A tool's parameter that the page has a value for takes it, and one the
//! path's always-actions set takes theirs; neither is in the schema a model is given ([`screen_tools`]). What a call gives
//! is on the page before the always-actions run, as a request's parameters are, so a guard there sees it; a value that they
//! then change is refused, and so is a page's, so what was checked is what runs.
//!
//! A rollback takes back what a tool wrote to the database. It does not take back a change of an open document, so the
//! error of a call that made one says so ([`fence::live_changes`], [`RunError::stays`]).
//!
//! A tool with a `take-back` may answer an `inverse`, which is kept apart from its answer; [`take_back`] runs the script
//! with it, as the same call. Within a call and within its taking back, a change of an open document is Assist's own
//! ([`editor_key`]), so the user's undo never takes back Assist's work, nor the reverse.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use moqui_lib::node::MNode;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use super::definition::{Actions, Authentication, ScreenDef, Source};
use super::gate::{self, OriginGuard, RenderOrigin};
use super::render::{self, ActiveGuard, Frames, RenderState};
use super::url::ScreenUrlInfo;
use super::ScreenFacade;
use crate::context::{AgentOrigin, Authz, Error, ErrorKind, ExecutionContext, ExecutionContextFactory, Tarpit};
use crate::entity::fence::{self, Document};
use crate::script::{self, IsolatedContext};
use crate::service::call::{CallOptions, ToolService};
use crate::service::define::{ParamDef, ServiceDef};

/// The elements of a tool, its own or another screen's.
const TOOL: &str = "agent-tool";
const INCLUDE: &str = "agent-tool-include";
const SKILL: &str = "agent-skill";

/// The most tools a screen has, and the most characters its block takes: the skill text, and for each tool its name,
/// title, description and schema ([`ScreenTools::size`]). `moqui check` refuses a screen past either.
pub const MAX_TOOLS: usize = 8;
pub const MAX_CHARACTERS: usize = 4_000;

/// `agent-skill`: what an agent is told on the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSkill {
    pub text: String,
    /// The name of a skill file with the rest, loaded when it is needed.
    pub skill: Option<String>,
}

impl AgentSkill {
    /// The skill an `agent-skill` element gives; None for one with neither a text nor a skill file.
    pub fn read(node: &MNode) -> Option<Self> {
        let text = dedent(&node.text().unwrap_or_default());
        let skill = node
            .attribute("skill")
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty());
        (!text.is_empty() || skill.is_some()).then_some(Self { text, skill })
    }
}

/// The characters `skill` and `tools` take of a prompt ([`MAX_CHARACTERS`]), with every parameter of each tool.
///
/// # Errors
///
/// As [`AgentTool::parameter_names`].
pub fn screen_size(skill: Option<&AgentSkill>, tools: &[AgentTool]) -> Result<usize, Error> {
    let mut size = skill.map_or(0, |skill| skill.text.chars().count());
    for tool in tools {
        size += tool.size()?;
    }
    Ok(size)
}

/// An `agent-tool` of a screen.
#[derive(Clone, Debug)]
pub struct AgentTool {
    pub name: String,
    pub title: String,
    pub description: String,
    /// The parameter with the id of the one document it changes.
    pub document: Option<String>,
    /// The service that tells who sees that document (`org.moqui.agent.AgentServices.get#DocumentReaders`).
    pub readers: Option<String>,
    /// The parameter that takes Mermaid source, which the user's page turns into shapes before the tool runs.
    pub mermaid: Option<String>,
    /// The single service of one with a `service-call`.
    pub service: Option<String>,
    authz_action: Option<String>,
    /// Its own `in-parameters`; None takes the service's.
    parameters: Option<Arc<ServiceDef>>,
    /// Its script; None calls the service with the tool's parameters.
    actions: Option<Actions>,
    preview: Option<Actions>,
    /// Undoes a call by the `inverse` it answered.
    take_back: Option<Actions>,
}

impl AgentTool {
    /// The action it is authorized for: its `authz-action`, else its service's, else update.
    pub fn authz_action(&self) -> String {
        match (&self.authz_action, &self.service) {
            (Some(action), _) => action.clone(),
            (None, Some(service)) => crate::service::call::service_authz_action(service),
            (None, None) => "update".to_string(),
        }
    }

    /// It only reads, and runs in the read fence.
    pub fn read_only(&self) -> bool {
        self.authz_action() == "view"
    }

    pub fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    pub fn has_take_back(&self) -> bool {
        self.take_back.is_some()
    }

    /// The tool `node` defines, for the screen at `location`, or what is wrong with it: [`Self::read`], its scripts parsed.
    fn of(node: &MNode, location: &str) -> Result<Self, String> {
        let tool = Self::read(node, location)?;
        for (actions, part) in [
            (tool.actions.as_ref(), ""),
            (tool.preview.as_ref(), " preview"),
            (tool.take_back.as_ref(), " take-back"),
        ] {
            if let Some(actions) = actions {
                script::check_actions(&actions.xml)
                    .map_err(|err| format!("agent-tool {}{part}: {}", tool.name, err.message()))?;
            }
        }
        Ok(tool)
    }

    /// The tool `node` defines without a look into its scripts, which `moqui check` reads on its own (text being
    /// written, a model's proposal). `location` names it in errors.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with it.
    pub fn read(node: &MNode, location: &str) -> Result<Self, String> {
        let text = |name: &str| node.attribute(name).map(|text| text.trim().to_string());
        let set = |name: &str| text(name).filter(|text| !text.is_empty());
        let name = set("name").ok_or("an agent-tool has no name")?;
        let fail = |what: &str| format!("agent-tool {name}: {what}");
        let plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.len() <= 64;
        if !plain {
            return Err(fail(
                "a name has letters, digits and _, starts with a letter and has at most 64 characters",
            ));
        }
        let call = node.first_named("service-call");
        let own_actions = node.first_named("actions");
        let (actions, service) = match (&own_actions, &call) {
            (Some(_), Some(_)) => return Err(fail("it has both actions and a service-call")),
            (None, None) => return Err(fail("it has neither actions nor a service-call")),
            (Some(actions), None) => (Some(actions_of(actions.children())), None),
            (None, Some(call)) => {
                let service = call
                    .attribute("name")
                    .filter(|text| !text.is_empty() && !text.contains("${"))
                    .ok_or_else(|| fail("its service-call has no plain name"))?;
                if ["async", "multi", "out-map", "ignore-error"]
                    .iter()
                    .any(|name| call.attribute(name).is_some_and(|text| !text.is_empty()))
                {
                    return Err(fail(
                        "its service-call is a plain one: no async, multi, out-map or ignore-error",
                    ));
                }
                // with an in-map or field-maps of its own it is a script whose answer is the service's results; an error
                // the service leaves ends it before that
                let maps = call
                    .attribute("in-map")
                    .is_some_and(|text| !matches!(text.as_str(), "" | "true" | "context"))
                    || !call.children().is_empty();
                let mapped = maps.then(|| {
                    let call = call.deep_copy();
                    call.set_attribute("out-map", ANSWER);
                    let answer = MNode::new("script");
                    answer.set_text(Some(format!("return {ANSWER};")));
                    actions_of(vec![call, answer])
                });
                (mapped, Some(service))
            }
        };
        let authz_action = set("authz-action");
        if let Some(action) = &authz_action {
            if !matches!(action.as_str(), "view" | "create" | "update" | "delete" | "all") {
                return Err(fail(&format!("{action} is no authz-action")));
            }
        }
        let preview = node
            .first_named("preview")
            .map(|preview| actions_of(preview.children()));
        let parameters = node
            .first_named("in-parameters")
            .map(|list| crate::service::define::tool_definition(&format!("{location}/{name}"), &list))
            .transpose()
            .map_err(|message| fail(&message))?
            .map(Arc::new);
        // a tool with actions and no in-parameters takes none
        let parameters = match (parameters, &service) {
            (None, None) => Some(Arc::new(
                crate::service::define::tool_definition(&format!("{location}/{name}"), &MNode::new("in-parameters"))
                    .map_err(|message| fail(&message))?,
            )),
            (parameters, _) => parameters,
        };
        let take_back = node.first_named("take-back").map(|part| actions_of(part.children()));
        let tool = Self {
            title: set("title").unwrap_or_else(|| name.replace('_', " ")),
            description: node
                .first_named("description")
                .and_then(|child| child.text())
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default(),
            document: set("document"),
            readers: set("readers"),
            mermaid: set("mermaid"),
            authz_action,
            service,
            parameters,
            actions,
            preview,
            take_back,
            name,
        };
        if tool.readers.is_some() && tool.document.is_none() {
            return Err(format!("agent-tool {}: readers is for a document", tool.name));
        }
        if let Some(name) = &tool.mermaid {
            let own = tool.parameters.as_ref();
            if !own.is_some_and(|def| def.in_params.iter().any(|param| param.name == *name)) {
                return Err(format!(
                    "agent-tool {}: mermaid names no parameter of it: {name}",
                    tool.name
                ));
            }
        }
        if tool.take_back.is_some() {
            if tool.read_only() {
                return Err(format!(
                    "agent-tool {}: one that only reads has nothing to take back",
                    tool.name
                ));
            }
            let own = tool.parameters.as_ref();
            if own.is_some_and(|def| def.in_params.iter().any(|param| param.name == INVERSE)) {
                return Err(format!(
                    "agent-tool {}: a parameter is named {INVERSE}, which its take-back has the call's under",
                    tool.name
                ));
            }
        }
        Ok(tool)
    }

    /// The names of its parameters: its own, or its service's.
    ///
    /// # Errors
    ///
    /// Returns an error when its service is not there, or an `auto-parameters` names no entity.
    pub fn parameter_names(&self) -> Result<Vec<String>, Error> {
        let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
        self.definition()?.parameter_names(facade.as_ref())
    }

    /// The characters its line and its parameters take of a prompt.
    fn size(&self) -> Result<usize, Error> {
        let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
        let schema = self.definition()?.input_schema(facade.as_ref())?;
        Ok(size_of(&self.name, &self.title, &self.description, &schema))
    }

    /// The tool's parameters as a service takes them: its own, or its service's.
    fn definition(&self) -> Result<ToolService, Error> {
        match (&self.parameters, &self.service) {
            (Some(def), _) => Ok(ToolService { def: Arc::clone(def) }),
            (None, Some(service)) => ToolService::of(service),
            (None, None) => Err(Error::new(format!(
                "the tool {} has no parameters and no service",
                self.name
            ))),
        }
    }
}

/// `children` as one `<actions>` script.
fn actions_of(children: Vec<MNode>) -> Actions {
    let wrapper = MNode::new("actions");
    for child in children {
        wrapper.append_node(child.deep_copy());
    }
    Actions::of(wrapper.write_string())
}

fn size_of(name: &str, title: &str, description: &str, schema: &Value) -> usize {
    [name, title, description]
        .iter()
        .map(|text| text.chars().count())
        .sum::<usize>()
        + moqui_lib::json::to_json(schema).to_string().chars().count()
}

/// The context name the results of a service tool with an in-map are left under, for its script to return.
const ANSWER: &str = "agentToolAnswer";

/// The key of a tool's answer, and the name in its `take-back`, of what undoes the call.
const INVERSE: &str = "inverse";

/// What a screen definition has for agents.
#[derive(Debug, Default)]
pub(super) struct Parts {
    pub skill: Option<AgentSkill>,
    pub tools: Vec<AgentTool>,
    /// The tools left out, each with why: logged when the screen loads, and `moqui check`'s to report.
    pub errors: Vec<String>,
}

/// Read the `agent-*` children of a merged screen. A tool that does not read, and an include with no such tool, is left
/// out, not the screen. `merged` reads the screen of an include, with its extensions: only a tool defined there is taken,
/// not one it includes in turn, so screens may take from each other. With an overlay in place, when no tool is offered,
/// no include is read; its screen stays a source, which says whether proposed text reaches this one.
pub(super) fn of(
    screen: &MNode,
    location: &str,
    sources: &mut Vec<Source>,
    merged: impl Fn(&str, &mut Vec<Source>) -> Result<MNode, Error>,
) -> Parts {
    let mut parts = Parts {
        skill: screen.first_named(SKILL).and_then(|node| AgentSkill::read(&node)),
        ..Parts::default()
    };
    let mut screens: BTreeMap<String, Result<MNode, String>> = BTreeMap::new();
    for node in screen.child_iter() {
        let found = match &*node.name_rc() {
            TOOL => AgentTool::of(&node, location),
            INCLUDE => {
                let name = node.attribute("name").unwrap_or_default();
                let from = node.attribute("location").unwrap_or_default();
                if from.starts_with(COMPONENT) {
                    let other = screens.entry(from.clone()).or_insert_with(|| {
                        if super::overlay::active() {
                            sources.push(Source {
                                location: from.clone(),
                                modified: None,
                            });
                            return Err("not read for a preview".to_string());
                        }
                        merged(&from, sources).map_err(|err| err.message().to_string())
                    });
                    match other {
                        Ok(other) => defined(other, &name, &from),
                        Err(_) if super::overlay::active() => continue,
                        Err(why) => Err(why.clone()),
                    }
                    .map_err(|why| format!("agent-tool-include {name}: {from}: {why}"))
                } else {
                    Err(format!(
                        "agent-tool-include {name}: {from:?} is not a component:// location"
                    ))
                }
            }
            _ => continue,
        };
        let found = found.and_then(|tool| {
            if parts.tools.iter().any(|known| known.name == tool.name) {
                Err(format!("agent-tool {}: the screen has another of that name", tool.name))
            } else {
                Ok(tool)
            }
        });
        match found {
            Ok(tool) => parts.tools.push(tool),
            Err(message) => {
                tracing::error!("{location}: {message}; it is left out");
                parts.errors.push(message);
            }
        }
    }
    parts
}

/// The tool `name` that the merged `screen` at `location` defines itself.
fn defined(screen: &MNode, name: &str, location: &str) -> Result<AgentTool, String> {
    screen
        .child_iter()
        .find(|node| node.has_name(TOOL) && node.attribute_is("name", name))
        .ok_or_else(|| "it defines no such tool".to_string())
        .and_then(|node| AgentTool::of(&node, location))
}

/// The tool an `agent-tool-include` of `name` from the screen at `location` takes, for `moqui check`.
///
/// # Errors
///
/// Returns why there is none.
pub fn included(factory: &ExecutionContextFactory, location: &str, name: &str) -> Result<AgentTool, String> {
    if !location.starts_with(COMPONENT) {
        return Err("not a component:// location".to_string());
    }
    let screen = super::definition::merged_screen(factory, location, &mut Vec::new())
        .map_err(|err| err.message().to_string())?;
    defined(&screen, name, location)
}

/// Merge the `agent-*` children of a `screen-extend`: its skill replaces the screen's, and a tool or an include replaces
/// the one of its name, whichever of the two that is; others are added.
pub(super) fn merge_extend(screen: &MNode, extend: &MNode) {
    for child in extend.child_iter() {
        let kind = child.name();
        let skill = kind == SKILL;
        if !skill && kind != TOOL && kind != INCLUDE {
            continue;
        }
        let name = child.attribute("name").unwrap_or_default();
        let index = screen
            .children()
            .into_iter()
            .find(|had| match had.name().as_str() {
                SKILL => skill,
                TOOL | INCLUDE => !skill && had.attribute("name").unwrap_or_default() == name,
                _ => false,
            })
            .and_then(|had| screen.index_of(&had));
        match index {
            Some(index) => {
                let _ = screen.replace_child(index, child.deep_copy());
            }
            None => screen.append_node(child.deep_copy()),
        }
    }
}

/// `text` without the indent its lines share, and without blank lines around it. The first line may have lost its own, as the
/// text of an element is read without the space around it.
fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let indent = lines
        .iter()
        .skip(usize::from(text.starts_with(|c: char| !c.is_whitespace())))
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = lines
        .iter()
        .map(|line| {
            let own = line.len() - line.trim_start().len();
            line.get(own.min(indent)..)
                .unwrap_or_else(|| line.trim_start())
                .trim_end()
        })
        .collect();
    lines.join("\n").trim().to_string()
}

/// Where the screens whose tools are offered are.
const COMPONENT: &str = "component://";

/// What a screen offers an agent.
#[derive(Clone, Debug)]
pub struct ScreenTools {
    /// The location of the screen, the first part of each tool's artifact name.
    pub location: String,
    pub title: String,
    pub skill: Option<AgentSkill>,
    pub tools: Vec<ScreenTool>,
    /// The names of every parameter the tools declare, what the page or the screen has among them: two pages of the screen
    /// with the same values of these are one to its tools.
    pub parameters: BTreeSet<String>,
    /// The names of the parameters the screen declares itself.
    pub screen_parameters: BTreeSet<String>,
}

/// A tool as it is offered on a page.
#[derive(Clone, Debug)]
pub struct ScreenTool {
    pub name: String,
    pub title: String,
    pub description: String,
    /// The name it is authorized by, as an `AT_XML_SCREEN_TRANS`: `<screen location>/<tool>`.
    pub artifact: String,
    /// view, create, update, delete or all.
    pub authz_action: String,
    /// It reads (`view`): it runs at once, in the read fence. Any other needs the user's approval.
    pub read_only: bool,
    /// The parameter with the id of the one document it changes, which it is held to when it runs.
    pub document: Option<String>,
    /// The service that tells who sees that document.
    pub readers: Option<String>,
    /// The parameter whose Mermaid source the user's page turns into shapes first: the call then has it as
    /// `{source, shapes}`.
    pub mermaid: Option<String>,
    /// It can say what a call would change ([`preview`]).
    pub has_preview: bool,
    /// A call of it that answered an inverse can be undone ([`take_back`]).
    pub has_take_back: bool,
    /// The single service of one with a `service-call`.
    pub service: Option<String>,
    /// The JSON schema of what a call gives: without the parameters the page has a value for or the screen sets.
    pub input_schema: Value,
}

impl ScreenTools {
    /// The characters its block takes of a prompt, which [`MAX_CHARACTERS`] bounds.
    pub fn size(&self) -> usize {
        self.skill.as_ref().map_or(0, |skill| skill.text.chars().count())
            + self
                .tools
                .iter()
                .map(|tool| size_of(&tool.name, &tool.title, &tool.description, &tool.input_schema))
                .sum::<usize>()
    }
}

/// A call of a tool of the screen at `path` under `root`.
#[derive(Clone, Debug)]
pub struct ToolCall<'a> {
    pub root: &'a str,
    pub path: &'a str,
    pub tool: &'a str,
    /// The page's parameters, of the page the tool was offered on.
    pub page: &'a BTreeMap<String, Value>,
    /// What the model gave.
    pub arguments: &'a BTreeMap<String, Value>,
    /// The values the path's screens set as the user was shown them ([`ToolAnswer::parameters`] of a preview), by the
    /// parameter's name: a run where they set another is refused.
    pub screen_values: Option<&'a BTreeMap<String, Value>>,
    /// Who calls: an agent's origin keeps the `ai-opt-out` parts of what the tool renders out of its answer.
    pub origin: RenderOrigin,
}

/// A call as [`check`] found it.
#[derive(Clone, Debug)]
pub struct CheckedCall {
    pub tool: ScreenTool,
    /// What was given, converted as the parameters say, without what is not a parameter.
    pub arguments: BTreeMap<String, Value>,
    /// The names of the arguments that the call did not give: the parameters' defaults, which a script of the screen that
    /// names them may replace ([`Self::may_set`]).
    pub defaults: BTreeSet<String>,
    /// What the tool takes from the page: its parameters that the page has a value for, which the call cannot give. With
    /// the arguments it is what the user is asked about.
    pub page_values: BTreeMap<String, Value>,
    /// The page's values of the parameters that the path's screens set as they run: each stands, or is replaced by the
    /// screen's, which is not known before the call runs.
    pub replaceable: BTreeMap<String, Value>,
    /// The parameters with no value here that the path's screens set as they run.
    pub by_screen: BTreeSet<String>,
    /// The parameters that the call does not give (with no value here, or a default) and that a script of the path's
    /// always-actions names, so it may set them.
    pub may_set: BTreeSet<String>,
    /// The document it changes: its parameter and the id there.
    pub document: Option<Document>,
}

/// What a tool or its preview answered.
#[derive(Clone, Debug)]
pub struct ToolAnswer {
    /// What its script returned, or its service's results.
    pub value: Value,
    /// What undoes the call ([`take_back`]): the `inverse` of the answer of a tool with a `take-back`, which is not in
    /// `value`.
    pub inverse: Option<Value>,
    /// The parameters it had, with what the path's screens set.
    pub parameters: BTreeMap<String, Value>,
    /// The messages it left for the user.
    pub messages: Vec<String>,
}

/// Why a call did not run, or failed.
#[derive(Debug)]
pub struct RunError {
    pub error: Error,
    /// What it changed stays though it failed (saved before the failure, or made in an open document), as the message
    /// says: the same call again may make the change twice.
    pub stays: bool,
}

impl From<Error> for RunError {
    fn from(error: Error) -> Self {
        Self { error, stays: false }
    }
}

impl std::ops::Deref for RunError {
    type Target = Error;

    fn deref(&self) -> &Error {
        &self.error
    }
}

/// Whether this thread works for an agent: a tool it called, a screen rendered for it. What is kept from AI
/// (`ai-opt-out`) is not read then.
#[must_use]
pub fn for_agent() -> bool {
    gate::rendering_for_agent()
}

/// Whose a change of an open document is, for the document's log and its undo: `assist:<user_id>` within a tool an agent
/// called and within its taking back, else the user's own.
#[must_use]
pub fn editor_key(user_id: &str) -> String {
    if for_agent() {
        format!("{ASSIST_EDITOR}{user_id}")
    } else {
        user_id.to_string()
    }
}

/// Run `body` as within a tool an agent called, for the tests of what an editor key is for.
#[cfg(any(test, feature = "test-support"))]
pub fn as_agent<T>(body: impl FnOnce() -> T) -> T {
    within_agent("test", body)
}

/// Source providers use the same AI exclusions as a tool on the originating screen.
/// Preserve any agent and run that the tool invocation already established.
pub(crate) fn within_agent<T>(agent_id: &str, body: impl FnOnce() -> T) -> T {
    if for_agent() {
        return body();
    }
    let agent = RenderOrigin::Agent {
        agent_id: agent_id.to_owned(),
        run_id: None,
    };
    let _origin = OriginGuard::install(agent, false);
    body()
}

/// How the editor key of an agent's changes starts; the user's id is the rest.
pub const ASSIST_EDITOR: &str = "assist:";

/// What the screen at `path` under `root` offers agents on a page with the parameters `page` (none: as from elsewhere),
/// of what the current user may run. Empty for a screen that offers nothing.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path is no screen, and the refusal of one the user may not reach.
pub fn screen_tools(
    factory: &Arc<ExecutionContextFactory>,
    root: &str,
    path: &str,
    page: &BTreeMap<String, Value>,
) -> Result<ScreenTools, Error> {
    let info = target(factory, root, path)?;
    let screen = &info.target_screen;
    let mut offered = ScreenTools {
        location: screen.location.clone(),
        title: crate::l10n::without_suffix(&screen.default_menu_title).to_string(),
        skill: None,
        tools: Vec::new(),
        parameters: BTreeSet::new(),
        screen_parameters: screen
            .parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect(),
    };
    if !path_offers(&info) {
        return Ok(offered);
    }
    offered.skill.clone_from(&screen.agent_skill);
    let page = page_parameters(&info, page);
    for tool in &screen.agent_tools {
        if !permitted(&info, tool) {
            continue;
        }
        // one whose service is gone is left out, the others stay
        match Shape::of(&info, tool, &page) {
            Ok(shape) => {
                offered.parameters.extend(shape.declared_names);
                offered.tools.push(shape.offered);
            }
            Err(err) => tracing::error!(
                "{}: agent-tool {} is not offered: {}",
                screen.location,
                tool.name,
                err.message()
            ),
        }
    }
    Ok(offered)
}

/// Check a call before it is proposed or run: the tool is offered to the user on that page, and the arguments are what
/// it takes. Nothing runs.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` for a tool the page does not offer, `ErrorKind::Unauthorized` for one the user may not
/// run, and `ErrorKind::Validation` for the arguments.
pub fn check(factory: &Arc<ExecutionContextFactory>, call: &ToolCall<'_>) -> Result<CheckedCall, Error> {
    let info = target(factory, call.root, call.path)?;
    Checked::of(&info, call).map(|checked| checked.call)
}

/// Run a call as the current user, in a transaction of its own: not inside another. Its errors roll it back and are the
/// error, which says so when the change was saved, or an open document changed, before it.
///
/// # Errors
///
/// As [`check`]; and what the always-actions, the authorization, the tool or its fence refused.
pub fn run(factory: &Arc<ExecutionContextFactory>, call: &ToolCall<'_>) -> Result<ToolAnswer, RunError> {
    let info = target(factory, call.root, call.path)?;
    let checked = Checked::of(&info, call)?;
    perform(factory, &info, call, &checked, Part::Call)
}

/// Undo a call that ran, by the `inverse` it answered: the tool's `take-back`, checked, authorized and held to its document
/// as the call was. What someone changed since is the script's to leave out, and to say in a message.
///
/// # Errors
///
/// As [`run`]; and `ErrorKind::NotFound` for a tool with no `take-back`.
pub fn take_back(
    factory: &Arc<ExecutionContextFactory>,
    call: &ToolCall<'_>,
    inverse: &Value,
) -> Result<ToolAnswer, RunError> {
    let info = target(factory, call.root, call.path)?;
    let checked = Checked::of(&info, call)?;
    if checked.tool.take_back.is_none() {
        return Err(Error::of_kind(
            ErrorKind::NotFound,
            format!("the tool {} takes nothing back", call.tool),
        )
        .into());
    }
    perform(factory, &info, call, &checked, Part::TakeBack(inverse))
}

/// What a call would change, as the tool's `preview` says, in the read fence; None for a tool without one.
///
/// # Errors
///
/// As [`run`].
pub fn preview(factory: &Arc<ExecutionContextFactory>, call: &ToolCall<'_>) -> Result<Option<ToolAnswer>, Error> {
    let info = target(factory, call.root, call.path)?;
    let checked = Checked::of(&info, call)?;
    if checked.tool.preview.is_none() {
        return Ok(None);
    }
    perform(factory, &info, call, &checked, Part::Preview)
        .map(Some)
        .map_err(|failed| failed.error)
}

/// The screen at `path`, which the user may reach as a request would.
fn target(factory: &Arc<ExecutionContextFactory>, root: &str, path: &str) -> Result<Arc<ScreenUrlInfo>, Error> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0)?;
    if info.target_transition_name.is_some() || info.file_resource.is_some() {
        return Err(Error::of_kind(ErrorKind::NotFound, format!("{path} is not a screen")));
    }
    render::check_web_settings(&info)?;
    crate::user::device::check_route(&info)?;
    render::check_authentication(&info)?;
    render::path_items_available(&info, info.path_defs.len())?;
    Ok(info)
}

/// Whether the tools of `def` are offered at all: a component's screen, as its files are.
pub(super) fn offers(def: &ScreenDef) -> bool {
    !super::overlay::active() && !def.proposed && !def.ai_opt_out && def.location.starts_with(COMPONENT)
}

/// [`offers`] of the path's screen, and no screen above it kept from agents.
fn path_offers(info: &ScreenUrlInfo) -> bool {
    offers(&info.target_screen) && !info.path_defs.iter().any(|def| def.ai_opt_out)
}

/// Whether the current user may run `tool`, asked of a stack of its own: its frame, and its service's under it, as they
/// are when it runs.
fn permitted(info: &ScreenUrlInfo, tool: &AgentTool) -> bool {
    let target = &info.target_screen;
    let mut frames = Frames::check();
    info.path_defs
        .iter()
        .try_for_each(|def| frames.push_screen(def, false))
        .and_then(|()| {
            frames.push(
                "AT_XML_SCREEN_TRANS",
                &format!("{}/{}", target.location, tool.name),
                &tool.authz_action(),
                Authz::required_if(target.authentication == Authentication::Required),
                Tarpit::Skip,
            )
        })
        .and_then(|()| match tool.service.as_deref() {
            Some(service) => super::urls::service_check(target, service),
            None => Ok(()),
        })
        .is_ok()
}

/// The page's parameters, with those of the path's own tail under them.
fn page_parameters(info: &ScreenUrlInfo, given: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    let mut page: BTreeMap<String, Value> = info
        .inline_parameters
        .iter()
        .map(|(name, value)| (name.clone(), Value::string(value)))
        .collect();
    page.extend(given.iter().map(|(name, value)| (name.clone(), value.clone())));
    page.remove("context");
    page
}

/// A tool's parameters on a page.
struct Shape {
    offered: ScreenTool,
    /// Every parameter it declares, the screen's among them, and their names.
    declared: ToolService,
    declared_names: BTreeSet<String>,
    /// The same without the screen's: what a call may give.
    given: ToolService,
    given_names: BTreeSet<String>,
    /// The names the path's screens set themselves, whatever the page or the call has under them.
    pinned: BTreeSet<String>,
}

/// The names the always-actions and the parameters of the path's screens set.
fn pinned_names(info: &ScreenUrlInfo) -> BTreeSet<String> {
    info.path_defs
        .iter()
        .flat_map(|def| def.pinned_names.iter().cloned())
        .collect()
}

impl Shape {
    fn of(info: &ScreenUrlInfo, tool: &AgentTool, page: &BTreeMap<String, Value>) -> Result<Self, Error> {
        let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
        // the screen's to set, or with a value on the page
        let pinned = pinned_names(info);
        let mut screen_names = pinned.clone();
        screen_names.extend(
            page.iter()
                .filter(|(_, value)| !is_empty(value))
                .map(|(name, _)| name.clone()),
        );
        let declared = tool.definition()?;
        let given = declared.without(&screen_names, facade.as_ref())?;
        let mut input_schema = declared.input_schema(facade.as_ref())?;
        let mut declared_names = BTreeSet::new();
        let mut given_names = BTreeSet::new();
        if let Value::Map(schema) = &mut input_schema {
            // by the schema, since an entity-auto service declares no parameters: they are its entity's fields
            if let Some(Value::Map(properties)) = schema.get_mut("properties") {
                declared_names.extend(properties.keys().cloned());
                properties.retain(|name, _| !screen_names.contains(name));
                given_names.extend(properties.keys().cloned());
            }
            if let Some(Value::List(required)) = schema.get_mut("required") {
                required.retain(|name| given_names.contains(&to_plain_string(name)));
            }
        }
        let location = &info.target_screen.location;
        Ok(Self {
            offered: ScreenTool {
                name: tool.name.clone(),
                title: tool.title.clone(),
                description: tool.description.clone(),
                artifact: format!("{location}/{}", tool.name),
                authz_action: tool.authz_action(),
                read_only: tool.read_only(),
                document: tool.document.clone(),
                readers: tool.readers.clone(),
                mermaid: tool.mermaid.clone(),
                has_preview: tool.has_preview(),
                has_take_back: tool.has_take_back(),
                service: tool.service.clone(),
                input_schema,
            },
            declared,
            declared_names,
            given,
            given_names,
            pinned,
        })
    }
}

impl Shape {
    /// What is wrong with the shape of a given value: a list or a map where the parameter is one value. A service's check
    /// lets it through, and a guard that compares text would take `["X"]` for `X`.
    fn misshapen(&self, given: &BTreeMap<String, Value>) -> Option<String> {
        let params = &self.given.def.in_params;
        given.iter().find_map(|(name, value)| {
            match params.iter().find(|param| param.name == *name) {
                Some(param) => misshapen(param, value, name),
                // an entity-auto service declares none: a field of its entity is one value, a related record a map or a list
                None => {
                    let Value::Map(schema) = &self.offered.input_schema else {
                        return None;
                    };
                    let Some(Value::Map(properties)) = schema.get("properties") else {
                        return None;
                    };
                    let kind = match properties.get(name) {
                        Some(Value::Map(property)) => property.get("type").map(to_plain_string),
                        _ => None,
                    };
                    let one = matches!(kind.as_deref(), Some("string" | "integer" | "number" | "boolean"));
                    (one && many(value)).then(|| one_value(name))
                }
            }
        })
    }
}

/// [`Shape::misshapen`] of one parameter, at `path`, and of those nested in it. A list or a map given as its text is not
/// looked into by a service's check, which passes it on or splits it at its commas.
fn misshapen(param: &ParamDef, value: &Value, path: &str) -> Option<String> {
    const ONE: [&str; 18] = [
        "string",
        "charsequence",
        "character",
        "char",
        "integer",
        "int",
        "long",
        "short",
        "byte",
        "biginteger",
        "float",
        "double",
        "bigdecimal",
        "number",
        "boolean",
        "date",
        "time",
        "timestamp",
    ];
    const MAPS: [&str; 4] = ["map", "hashmap", "linkedhashmap", "treemap"];
    const LISTS: [&str; 7] = [
        "list",
        "arraylist",
        "collection",
        "set",
        "hashset",
        "treeset",
        "linkedhashset",
    ];
    let kind = param
        .java_type
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = kind.as_str();
    // a parameter with no type is a String
    if kind.is_empty() || ONE.contains(&kind) {
        return many(value).then(|| one_value(path));
    }
    match value {
        // a List's first nested parameter is its item
        Value::List(items) if !MAPS.contains(&kind) => {
            let item = param.children.first()?;
            items
                .iter()
                .find_map(|value| misshapen(item, value, &format!("an item of {path}")))
        }
        Value::Map(map) if !LISTS.contains(&kind) => param
            .children
            .iter()
            .find_map(|child| misshapen(child, map.get(&child.name)?, &format!("{path}.{}", child.name))),
        _ if is_empty(value) => None,
        _ if MAPS.contains(&kind) => Some(format!("{path} takes an object, not a list, a value or its text")),
        Value::Map(_) => Some(format!("{path} takes a list, not an object")),
        Value::String(text) if LISTS.contains(&kind) && text.trim_start().starts_with(['[', '{']) => {
            Some(format!("{path} takes a list, not its text"))
        }
        _ => None,
    }
}

fn many(value: &Value) -> bool {
    matches!(value, Value::List(_) | Value::Map(_))
}

fn one_value(path: &str) -> String {
    format!("{path} takes one value, not a list or a map")
}

/// A call ready to run.
struct Checked {
    tool: AgentTool,
    call: CheckedCall,
    shape: Shape,
    /// The page's parameters, with the arguments.
    page: BTreeMap<String, Value>,
}

impl Checked {
    fn of(info: &ScreenUrlInfo, call: &ToolCall<'_>) -> Result<Self, Error> {
        let screen = &info.target_screen;
        let tool = screen
            .agent_tools
            .iter()
            .find(|tool| tool.name == call.tool && path_offers(info))
            .ok_or_else(|| {
                Error::of_kind(
                    ErrorKind::NotFound,
                    format!("the screen {} has no tool {}", call.path, call.tool),
                )
            })?;
        if !permitted(info, tool) {
            return Err(Error::of_kind(
                ErrorKind::Unauthorized,
                format!("you may not use the tool {} of {}", tool.name, call.path),
            ));
        }
        let mut page = page_parameters(info, call.page);
        let shape = Shape::of(info, tool, &page)?;
        for (name, value) in call.arguments {
            if shape.declared_names.contains(name) && shape.pinned.contains(name) {
                let shown = page.get(name).filter(|shown| !is_empty(shown));
                if shown.is_some_and(|shown| same(shown, value)) {
                    continue;
                }
                let page = shown.map_or_else(String::new, |shown| {
                    format!(" (the page has {})", to_plain_string(shown))
                });
                return Err(Error::of_kind(
                    ErrorKind::Validation,
                    format!("{name} is set by the screen itself{page}: leave it out"),
                ));
            }
            let shown = page
                .get(name)
                .filter(|shown| !is_empty(shown) && !shape.pinned.contains(name));
            if let Some(shown) = shown.filter(|shown| !same(shown, value)) {
                let shown = to_plain_string(shown);
                let message = if is_empty(value) {
                    format!("{name} is the page's, {shown}, and cannot be emptied here: leave it out")
                } else {
                    format!(
                        "{name} is the page's, {shown}: open the page of {} to work there",
                        to_plain_string(value)
                    )
                };
                return Err(Error::of_kind(ErrorKind::Validation, message));
            }
        }
        let given: BTreeMap<String, Value> = call
            .arguments
            .iter()
            .filter(|(name, _)| shape.given_names.contains(*name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if let Some(fault) = shape.misshapen(&given) {
            return Err(Error::of_kind(ErrorKind::Validation, fault));
        }
        let arguments = shape.given.clean(&given)?;
        let defaults: BTreeSet<String> = arguments
            .iter()
            .filter(|(name, value)| !is_empty(value) && given.get(*name).is_none_or(is_empty))
            .map(|(name, _)| name.clone())
            .collect();
        let (replaceable, page_values): (BTreeMap<String, Value>, BTreeMap<String, Value>) = shape
            .declared_names
            .iter()
            .filter_map(|name| page.get(name).map(|value| (name.clone(), value.clone())))
            .filter(|(_, value)| !is_empty(value))
            .partition(|(name, _)| shape.pinned.contains(name));
        let open = |name: &&String| {
            !page_values.contains_key(*name)
                && !replaceable.contains_key(*name)
                && (defaults.contains(*name)
                    || arguments
                        .get(*name)
                        .is_none_or(|value| value.is_null() && !call.arguments.contains_key(*name)))
        };
        let (by_screen, others): (BTreeSet<String>, BTreeSet<String>) = shape
            .declared_names
            .iter()
            .filter(open)
            .cloned()
            .partition(|name| shape.pinned.contains(name));
        let may_set = others
            .into_iter()
            .filter(|name| {
                info.path_defs
                    .iter()
                    .filter_map(|def| def.always_actions.as_ref())
                    .any(|actions| names_word(&actions.xml, name))
            })
            .collect();
        page.extend(arguments.iter().map(|(name, value)| (name.clone(), value.clone())));
        let document = match &tool.document {
            Some(field) if !tool.read_only() => {
                let id = arguments
                    .get(field)
                    .or_else(|| page_values.get(field))
                    .map(to_plain_string)
                    .unwrap_or_default();
                if id.is_empty() {
                    return Err(Error::of_kind(
                        ErrorKind::Validation,
                        format!("the tool {} needs {field}, the document it changes", tool.name),
                    ));
                }
                Some(Document::new(field, id))
            }
            _ => None,
        };
        Ok(Self {
            tool: tool.clone(),
            call: CheckedCall {
                tool: shape.offered.clone(),
                arguments,
                defaults,
                page_values,
                replaceable,
                by_screen,
                may_set,
                document,
            },
            shape,
            page,
        })
    }
}

/// The errors of the message facade set aside while a tool runs, and put back after it.
struct OwnErrors;

impl OwnErrors {
    fn begin() -> Self {
        ExecutionContext::with_current(|ec| ec.message().push_errors());
        Self
    }

    /// The errors the tool left, as one.
    fn left(&self) -> Option<Error> {
        ExecutionContext::with_current(|ec| {
            let message = ec.message();
            let texts = message.errors_text();
            (!texts.is_empty()).then(|| {
                let kind = message
                    .kind_since(crate::context::ErrorMark::default())
                    .unwrap_or(ErrorKind::Validation);
                Error::of_kind(kind, texts.join("\n"))
            })
        })
        .flatten()
    }
}

impl Drop for OwnErrors {
    fn drop(&mut self) {
        ExecutionContext::with_current(|ec| {
            ec.message().clear_errors();
            ec.message().pop_errors();
        });
    }
}

/// The context works for the agent while its tool runs or tells what it would do, so that a service keeps from it what it
/// keeps from any agent (`ec.user.agentId`: the rooms of `find#AgentHiddenRooms`), also where a person's own request asks:
/// the preview of a call its user edited. A run's own context says so already and stays as it is.
struct WorksFor(Option<AgentOrigin>);

impl WorksFor {
    fn begin(origin: &RenderOrigin) -> Option<Self> {
        let RenderOrigin::Agent { agent_id, run_id } = origin else {
            return None;
        };
        ExecutionContext::with_current(|ec| {
            if agent_id.is_empty() || ec.agent_origin().is_some() {
                return None;
            }
            let before = ec.carried_origin();
            ec.set_agent_origin(Some(AgentOrigin {
                agent_id: agent_id.clone(),
                run_id: run_id.clone(),
                withheld: None,
                floor_scope: None,
                mesh_session: None,
            }));
            Some(Self(before))
        })
        .flatten()
    }
}

impl Drop for WorksFor {
    fn drop(&mut self) {
        ExecutionContext::with_current(|ec| ec.set_agent_origin(self.0.take()));
    }
}

/// Which of a tool's scripts runs.
#[derive(Clone, Copy)]
enum Part<'a> {
    Call,
    Preview,
    TakeBack(&'a Value),
}

fn perform(
    factory: &Arc<ExecutionContextFactory>,
    info: &Arc<ScreenUrlInfo>,
    call: &ToolCall<'_>,
    checked: &Checked,
    part: Part<'_>,
) -> Result<ToolAnswer, RunError> {
    let Checked {
        tool,
        call: checked,
        shape,
        page,
    } = checked;
    let (actions, what) = match part {
        Part::Call => (tool.actions.as_ref(), "tool"),
        Part::Preview => (tool.preview.as_ref(), "preview of"),
        Part::TakeBack(_) => (tool.take_back.as_ref(), "take-back of"),
    };
    let preview = matches!(part, Part::Preview);
    let label = format!("the {what} {} of {}", tool.name, call.path);
    refuse_in_transaction(&label)?;
    let _origin = OriginGuard::install(call.origin.clone(), true);
    // not a taking back, which is its user's
    let _works_for = (!matches!(part, Part::TakeBack(_))).then(|| WorksFor::begin(&call.origin));
    let errors = OwnErrors::begin();
    let messages_before = ExecutionContext::with_current(|ec| ec.message().messages().len()).unwrap_or(0);
    let _context = IsolatedContext::push();
    // what the path's always-actions set for the user ends with the tool
    let _user = ExecutionContext::with_current(ExecutionContext::keep_user_context);
    let _suite = super::suites::enter_page(info, None);
    let _frames = render::push_request_values(page, info, None)?;
    let _web = crate::web::install_with(page.clone(), String::new());
    let facade = ScreenFacade::of(factory);
    let mode = render::DEFAULT_MODE.to_string();
    let (content_type, encoding) = render::output_type(&facade, info, &mode);
    let state = Rc::new(RenderState::new(
        factory,
        &facade,
        Arc::clone(info),
        mode,
        content_type,
        encoding,
    ));
    let _active = ActiveGuard::install(Rc::clone(&state));
    let only_reads = preview || tool.read_only();
    let live_before = fence::live_changes();
    // set when the transaction has nothing left against its commit
    let to_commit = std::cell::Cell::new(false);
    let had = std::cell::RefCell::new(BTreeMap::new());
    // held past the commit, whose hooks run on this thread
    let body = if only_reads {
        Some(fence::enter(label.clone()))
    } else {
        checked
            .document
            .clone()
            .map(|document| fence::enter_document(label.clone(), document))
    };
    let refused = || {
        let violation = body.as_ref()?.violations().into_iter().next()?;
        Some(Error::new(format!(
            "{} {} is not for {label}",
            fence::FENCE_ERROR,
            violation.describe()
        )))
    };
    let ran = render::in_transaction(true, info.transaction_timeout, || {
        // a screen's always-actions write nothing for a tool that may not, and are refused on their own account
        let around = body.is_some().then(|| fence::enter(label.clone()));
        let mut frames = Frames::default();
        render::enter_path(info, &state, &mut frames, false)?;
        let screen = &info.target_screen;
        frames.push(
            "AT_XML_SCREEN_TRANS",
            &checked.tool.artifact,
            &checked.tool.authz_action,
            Authz::required_if(screen.authentication == Authentication::Required),
            if preview { Tarpit::Skip } else { Tarpit::Count },
        )?;
        frames.hit_detail(Some("agent-tool"), true);
        // an error of the path's always-actions (a record-scope guard) refuses the tool
        if render::screen_has_error() {
            return Ok(Value::Null);
        }
        for parameter in &screen.parameters {
            if let Some(value) = render::parameter_value(parameter)? {
                script::set_context_name(&parameter.name, value)?;
            }
        }
        let parameters = tool_parameters(shape, checked)?;
        if let Some(document) = &checked.document {
            let now = parameters.get(&document.field).map(to_plain_string).unwrap_or_default();
            if now != document.id {
                return Err(changed_by_screen(&document.field));
            }
        }
        if !tool.read_only() {
            held_to_shown(checked, call, &parameters, matches!(part, Part::Call))?;
        }
        had.borrow_mut().clone_from(&parameters);
        for name in &shape.declared_names {
            script::set_context_name(name, parameters.get(name).cloned().unwrap_or(Value::Null))?;
        }
        if let Part::TakeBack(inverse) = part {
            script::set_context_name(INVERSE, inverse.clone())?;
        }
        drop(around);
        let value = match (actions, &tool.service) {
            (Some(actions), _) => actions.run_value()?,
            (None, Some(service)) => {
                let results = crate::service::call::sync_with(service, &parameters, &CallOptions::default())?;
                Value::Map(results.into_iter().collect())
            }
            (None, None) => Value::Null,
        };
        // what the fence refused is the answer, though the script caught it, and rolls the rest back
        if let Some(error) = refused() {
            return Err(error);
        }
        to_commit.set(!render::screen_has_error());
        Ok(value)
    });
    let saved = ran.is_ok() && to_commit.get() && !only_reads;
    // and what a hook of the commit tried
    let value = ran.and_then(|value| errors.left().or_else(refused).map_or(Ok(value), Err));
    let mut value = value.map_err(|error| {
        let stays = if saved {
            "What the call changed was saved before this"
        } else if fence::live_changes() != live_before {
            "The open document was changed before this"
        } else {
            return RunError::from(error);
        };
        let message = format!(
            "{}\n{stays}, and that stays: read it before you try again.",
            error.message()
        );
        RunError {
            error: error.with_message(message),
            stays: true,
        }
    })?;
    let inverse = match &mut value {
        Value::Map(map) if tool.has_take_back() && matches!(part, Part::Call) => {
            map.shift_remove(INVERSE).filter(|inverse| !is_empty(inverse))
        }
        _ => None,
    };
    let messages = ExecutionContext::with_current(|ec| {
        ec.message()
            .messages()
            .get(messages_before..)
            .map(<[String]>::to_vec)
            .unwrap_or_default()
    })
    .unwrap_or_default();
    Ok(ToolAnswer {
        value,
        inverse,
        parameters: had.into_inner(),
        messages,
    })
}

/// Refuse a run inside a transaction in place: it would not commit at the run's end, and its hooks, which the run's
/// fence must hold, would run after that fence is gone.
fn refuse_in_transaction(label: &str) -> Result<(), Error> {
    let open = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .and_then(|facade| facade.transactions_for(crate::service::semaphore_entity_name()).ok())
        .is_some_and(|tx| tx.in_transaction());
    if open {
        return Err(Error::new(format!(
            "{label} is not run inside an open transaction: it has one of its own, whose commit it waits for"
        )));
    }
    Ok(())
}

/// The tool's parameters as it runs, read after the always-actions: what was given, an empty value too, and the page's
/// values, neither of which they may have changed; and the screen's own values of the others, which also win over a
/// default. One with none of these is not there.
fn tool_parameters(shape: &Shape, checked: &CheckedCall) -> Result<BTreeMap<String, Value>, Error> {
    let mut parameters = BTreeMap::new();
    for name in &shape.declared_names {
        let now = script::context_value(name).filter(|value| !is_empty(value));
        let shown = checked.arguments.get(name).filter(|_| !checked.defaults.contains(name));
        let value = match shown.or_else(|| checked.page_values.get(name)) {
            Some(shown) => {
                let kept = match &now {
                    Some(now) => same(shown, now),
                    None => is_empty(shown),
                };
                if !kept && is_empty(shown) {
                    return Err(Error::of_kind(
                        ErrorKind::Validation,
                        format!("the screen sets {name} itself, so it cannot be given empty: leave it out"),
                    ));
                }
                if !kept {
                    return Err(changed_by_screen(name));
                }
                Some(shown.clone())
            }
            None => now.or_else(|| checked.arguments.get(name).cloned()),
        };
        parameters.extend(value.map(|value| (name.clone(), value)));
    }
    shape.declared.clean(&parameters)
}

/// Refuse a write whose parameters are not what its user could be shown: a value that the path's screens set under a name
/// nothing said they set, and in a `run` one that is not the value they set when the user was asked. No value is in the
/// refusal, which the agent reads: one may be a secret that its card hides.
fn held_to_shown(
    checked: &CheckedCall,
    call: &ToolCall<'_>,
    parameters: &BTreeMap<String, Value>,
    run: bool,
) -> Result<(), Error> {
    let refused = |message: String| Err(Error::of_kind(ErrorKind::Validation, message));
    for (name, value) in parameters.iter().filter(|(_, value)| !is_empty(value)) {
        let known = checked
            .arguments
            .get(name)
            .is_some_and(|given| !given.is_null() && (!checked.defaults.contains(name) || same(given, value)))
            || checked.page_values.contains_key(name)
            || checked.replaceable.contains_key(name)
            || checked.by_screen.contains(name)
            || checked.may_set.contains(name);
        if !known {
            return refused(format!(
                "the screen sets {name}, which its always-actions do not name, so nobody could be asked about it"
            ));
        }
    }
    for (name, shown) in call.screen_values.into_iter().flatten().filter(|_| run) {
        let now = parameters.get(name).unwrap_or(&Value::Null);
        if !same(shown, now) && !(is_empty(shown) && is_empty(now)) {
            return refused(format!(
                "the screen sets {name} to another value than the user was asked about"
            ));
        }
    }
    Ok(())
}

/// Whether `text` has `name` as a word of its own.
fn names_word(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    text.match_indices(name).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(word) && !text[at + name.len()..].chars().next().is_some_and(word)
    })
}

/// The refusal of a call whose parameter the screen set to another value than it was checked with.
fn changed_by_screen(name: &str) -> Error {
    Error::of_kind(
        ErrorKind::Validation,
        format!("the screen sets {name} itself, to another value than this call was checked with"),
    )
}

/// Whether two values are the same to a script, whatever each is held as.
fn same(left: &Value, right: &Value) -> bool {
    left == right
        || to_plain_string(left) == to_plain_string(right)
        || moqui_lib::json::to_json(left) == moqui_lib::json::to_json(right)
}
