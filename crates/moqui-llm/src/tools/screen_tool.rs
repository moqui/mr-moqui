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

//! The tools a screen defines for agents ([`moqui_core::screen::agent_tools`]), as entries of the catalog that `run_tool`
//! runs under the tool's own name.
//!
//! A screen's tool works on a page: a screen's path with its parameters, the [`ScreenBinding`] it was offered for. The
//! pages an agent was told the tools of are kept with the conversation ([`offer`], [`offered`]), so a call is of the page the
//! agent knew, wherever the user went since. `screen` names another page.
//!
//! A read (`authz-action="view"`) runs at once. A write is an approval of its own kind ([`TargetKind::ScreenTool`]): its
//! arguments are the page, the tool and what the call gives it, and its card shows what the tool's `preview` says it would
//! change, else what the sim shows where it can run it. A tool held to one document asks once for it in a conversation
//! ([`crate::approval::grant`]). As it begins, the call is checked again, and one whose page, defaults or document are not
//! what the card showed, or whose document someone new from outside sees, runs nothing. One that its user edited, and that
//! then comes to something else than their edit, is shown again before it runs.
//!
//! The run and the preview make their own transaction and fence, so nothing here wraps them, and the read fence that
//! `run_tool` is called under is lifted for an approved write.
//!
//! What undoes a call (the `inverse` of a tool with a `take-back`) is kept with it, for its user to run once
//! ([`take_back`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_db::sql::Condition;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};

use super::catalog::{self, Catalog, Entry, Target};
use super::format::ToolError;
use super::lazy;
use super::{Classification, ToolInput, ToolOutcome, ToolPolicy, ToolResult};
use crate::approval::grant::DocumentAsk;
use crate::approval::{
    self, audience, ApprovalRequest, ApprovalStatus, ApprovalView, ChangeRow, PreviewMode, Requested, Resumed,
    TargetKind,
};
use crate::run::context::TurnContext;
use crate::run::{self, in_tx, quietly, waits, CONVERSATION, TOOL_CALL};
use crate::text_of;
use moqui_core::context::{Error as ContextError, ErrorKind, ExecutionContextFactory};
use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_core::screen::agent_tools::{self, CheckedCall, RunError, ScreenTool, ScreenTools, ToolAnswer, ToolCall};
use moqui_core::screen::agent_words::Words;
use moqui_core::screen::RenderOrigin;
use moqui_lib::error::Error;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::Value;

#[path = "screen_tool_said.rs"]
mod said;

/// The most pages kept for a conversation, the last told ones.
const OFFERS: usize = 12;
/// The most bytes of what undoes a call that are kept with it.
const INVERSE_MAX: usize = 256 * 1024;
/// The most characters of a preview, and of a value, that the card shows.
const PREVIEW_CHARS: usize = 4_000;
pub(super) const VALUE_CHARS: usize = 2_000;
/// In place of a secret-named value on a card.
pub(super) const HIDDEN: &str = "(hidden)";

/// The page a screen's tools are offered on and work on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenBinding {
    /// The screen's path from the webroot (`/apps/...`), with no query.
    pub path: String,
    /// The page's parameters.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
}

impl ScreenBinding {
    /// The page at `path`, its query's parameters under `parameters`; None for what is no plain path from the root. The path
    /// is kept as a URL has it, each name encoded once however it came, as a screen's path is read: what follows a
    /// screen that takes any path below it is text of anyone's.
    pub fn new(path: &str, parameters: &BTreeMap<String, String>) -> Option<Self> {
        let (bare, query) = path.split_once('?').unwrap_or((path, ""));
        let decode = moqui_core::web::percent_decode;
        let mut all: BTreeMap<String, String> = query
            .split(['&', '#'])
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (decode(name), decode(value)))
            .collect();
        all.extend(parameters.iter().map(|(name, value)| (name.clone(), value.clone())));
        all.retain(|name, value| !name.is_empty() && !value.is_empty());
        let mut encoded = String::new();
        for name in crate::assist::state::session_path(bare)?.split('/') {
            if name.is_empty() || name == "." {
                continue;
            }
            encoded.push('/');
            encoded.push_str(&path_name(name)?);
        }
        Some(Self {
            path: encoded,
            parameters: all,
        })
    }

    /// Whether `other` is the same page to tools that declare the parameters `takes`: another page of a list, or a
    /// parameter that is the screen's own, makes no other document.
    pub fn same(&self, other: &Self, takes: &BTreeSet<String>) -> bool {
        self.path == other.path
            && takes
                .iter()
                .all(|name| self.parameters.get(name) == other.parameters.get(name))
    }

    /// The path with its parameters as a query, as `run_tool` takes it in `screen`.
    pub fn url(&self) -> String {
        crate::screen::ScreenState {
            path: self.path.clone(),
            parameters: self.parameters.clone(),
            ..Default::default()
        }
        .url()
    }

    /// The parameters as a tool's call has them.
    pub(super) fn page(&self) -> BTreeMap<String, Value> {
        self.parameters
            .iter()
            .map(|(name, value)| (name.clone(), Value::string(value)))
            .collect()
    }

    /// What the page offers the current user.
    ///
    /// # Errors
    ///
    /// As [`agent_tools::screen_tools`].
    pub fn tools(&self, factory: &Arc<ExecutionContextFactory>) -> Result<ScreenTools, ContextError> {
        agent_tools::screen_tools(factory, &crate::screen::root_screen(factory), &self.path, &self.page())
    }
}

/// A name of a path as it came, encoded once, so that a screen's path reads the same from it; None for `..`.
fn path_name(name: &str) -> Option<String> {
    // a parameter of the page (`~name=value`), told by its marks as they are written and its value decoded after: only
    // what a URL cannot hold is encoded
    if name.starts_with('~') {
        let kept = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~:@!$'()*+,;=%".contains(&byte);
        return Some(name.bytes().fold(String::new(), |mut out, byte| {
            if kept(byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
            out
        }));
    }
    // what is a mark only when it is written plain stays encoded
    let name = moqui_core::web::percent_decode_path(name);
    Some(match name.as_str() {
        ".." => return None,
        "." => "%2E".to_string(),
        _ => {
            let encoded = moqui_core::screen::encode_path_name(&name);
            match encoded.strip_prefix('~') {
                Some(rest) => format!("%7E{rest}"),
                None => encoded,
            }
        }
    })
}

/// A page whose tools the agent of a conversation was told of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    #[serde(flatten)]
    pub binding: ScreenBinding,
    /// The names of its tools then.
    pub tools: Vec<String>,
    /// The names of the parameters they declare.
    #[serde(default)]
    pub takes: BTreeSet<String>,
}

/// The pages whose tools the conversation's agent was told of, the last told last. A value that does not read is logged
/// and is none.
///
/// # Errors
///
/// Returns an error when the conversation cannot be read.
pub fn offered(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<Offer>, Error> {
    let row = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    Ok(offers_of(row.as_ref(), conversation_id))
}

fn offers_of(row: Option<&EntityValue>, conversation_id: &str) -> Vec<Offer> {
    let Some(text) = row.and_then(|row| text_of(row, "screenToolsJson")) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::error!("the screen tools of conversation {conversation_id} do not read: {error}");
        Vec::new()
    })
}

/// Keep that the conversation's agent is told of the tools `tools` of the page `binding`, now: a call that names a tool and
/// no page is of the last page told that has it. `takes` is the parameters they declare: a page with the same values of those
/// ([`ScreenBinding::same`]) takes the place of the one told before. Call it wherever the agent is told, the first time
/// and later.
///
/// # Errors
///
/// Returns an error when the conversation cannot be read or written.
pub fn offer(
    facade: &EntityFacade,
    conversation_id: &str,
    binding: &ScreenBinding,
    tools: Vec<String>,
    takes: BTreeSet<String>,
) -> Result<(), Error> {
    let _lifted = fence::lift();
    quietly(|| {
        in_tx(facade, || {
            let Some(mut row) = facade
                .find(CONVERSATION)?
                .eq("conversationId", Value::string(conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?
            else {
                return Ok(());
            };
            let mut offers = offers_of(Some(&row), conversation_id);
            let before = offers.clone();
            offers.retain(|offer| !offer.binding.same(binding, &takes));
            offers.push(Offer {
                binding: binding.clone(),
                tools,
                takes,
            });
            let extra = offers.len().saturating_sub(OFFERS);
            offers.drain(..extra);
            if offers == before {
                return Ok(());
            }
            let text = serde_json::to_string(&offers).map_err(|error| Error::new(error.to_string()))?;
            row.set("screenToolsJson", Value::string(text));
            row.update(facade)
        })
    })
}

/// What a catalog entry of a screen's tool runs.
#[derive(Clone, Debug)]
pub struct ScreenTarget {
    pub binding: ScreenBinding,
    /// The location and the title of its screen.
    pub location: String,
    pub screen_title: String,
    pub tool: ScreenTool,
}

/// The class of a screen's tool, by the action it is authorized for.
fn class_of(tool: &ScreenTool) -> Classification {
    match tool.authz_action.as_str() {
        "view" => Classification::Read,
        "delete" => Classification::Destructive,
        _ => Classification::Write,
    }
}

/// The tools of the page `binding` as catalog entries, each marked with whether `policy` offers its name in its class and
/// `role_groups` permit it as a transition of its screen. Those the user may not run are not among them.
///
/// # Errors
///
/// Why the page is not one the user may open.
pub fn entries(
    factory: &Arc<ExecutionContextFactory>,
    binding: &ScreenBinding,
    policy: &ToolPolicy,
    role_groups: &[String],
) -> Result<Vec<Entry>, ContextError> {
    let offered = binding.tools(factory)?;
    let (location, screen_title) = (offered.location, offered.title);
    Ok(offered
        .tools
        .into_iter()
        .filter(|tool| {
            // the policy and the rules of approval go by the name, which is the other tool's
            let taken =
                super::registered().iter().any(|known| known.spec().name == tool.name) || catalog::reserved(&tool.name);
            if taken {
                tracing::error!(
                    "{location}: agent-tool {} has the name of another tool, so it is left out",
                    tool.name
                );
            }
            !taken
        })
        .map(|tool| {
            let classification = class_of(&tool);
            let refusal = catalog::policy_refusal(policy, &tool.name, classification).or_else(|| {
                catalog::role_refusal(role_groups, "AT_XML_SCREEN_TRANS", &tool.artifact, &tool.authz_action)
            });
            Entry {
                name: tool.name.clone(),
                title: tool.title.clone(),
                description: tool.description.clone(),
                classification,
                allowed: refusal.is_none(),
                refusal,
                target: Target::ScreenTool(Box::new(ScreenTarget {
                    binding: binding.clone(),
                    location: location.clone(),
                    screen_title: screen_title.clone(),
                    tool,
                })),
            }
        })
        .collect())
}

impl Catalog {
    /// This catalog with the tools of `pages`, the first of a name staying: give the last told page first. A page that is
    /// gone, or that the user may no longer open, has none.
    #[must_use]
    pub fn with_screens<'a>(
        mut self,
        factory: &Arc<ExecutionContextFactory>,
        pages: impl IntoIterator<Item = &'a ScreenBinding>,
        policy: &ToolPolicy,
        role_groups: &[String],
    ) -> Self {
        for page in pages {
            match entries(factory, page, policy, role_groups) {
                Ok(found) => {
                    for entry in found {
                        if !self.entries.iter().any(|had| had.name == entry.name) {
                            self.entries.push(entry);
                        }
                    }
                }
                Err(error) => tracing::debug!("the page {} offers no tools now: {}", page.url(), error.message()),
            }
        }
        self.settled()
    }

    /// This catalog, of no page's tools, with those of the page `screen` that a call of `names` names: they are the ones
    /// meant, whatever else has their names.
    ///
    /// # Errors
    ///
    /// Why the page has no tools for this user, unless the names are all of other tools, which need no page.
    pub(crate) fn with_page(
        mut self,
        factory: &Arc<ExecutionContextFactory>,
        screen: &str,
        names: &[String],
        policy: &ToolPolicy,
        role_groups: &[String],
    ) -> Result<Self, ToolError> {
        let found = match ScreenBinding::new(screen, &BTreeMap::new()) {
            Some(page) => {
                entries(factory, &page, policy, role_groups).map_err(|error| super::format::cut(error.message(), 300))
            }
            None => Err("it is no path from the root".to_string()),
        };
        let why = match found {
            Ok(found) if !found.is_empty() => {
                self.entries
                    .retain(|had| !found.iter().any(|entry| entry.name == had.name));
                self.entries.extend(found);
                return Ok(self.settled());
            }
            Ok(_) => "its screen offers none that you may use".to_string(),
            Err(why) => why,
        };
        if names.iter().all(|name| self.get(name).is_some()) {
            return Ok(self);
        }
        Err(ToolError::new(
            "no_screen",
            format!("There is no page {screen} with tools for you: {why}. Use a path a tool returned."),
        ))
    }
}

/// The catalog of `ctx` for a call of `names`: with the tools of the page `screen` and none of the told pages', else
/// [`lazy::catalog_of`].
///
/// # Errors
///
/// As [`Catalog::with_page`].
pub(super) fn catalog_at(
    ctx: &TurnContext<'_>,
    facade: &EntityFacade,
    screen: Option<&str>,
    names: &[String],
) -> Result<Catalog, ToolError> {
    let Some(screen) = screen.map(str::trim).filter(|screen| !screen.is_empty()) else {
        return lazy::catalog_of(ctx, facade);
    };
    let policy = lazy::policy_of(ctx, facade)?;
    lazy::without_screens(ctx, facade, &policy).with_page(&factory()?, screen, names, &policy, &ctx.agent.role_groups())
}

/// The pages whose tools the agent of the run was told of, the last told first.
pub(super) fn pages_of(ctx: &TurnContext<'_>, facade: &EntityFacade) -> Vec<ScreenBinding> {
    let Some(run) = ctx.run else {
        return Vec::new();
    };
    quietly(|| offered(facade, &run.conversation_id))
        .unwrap_or_else(|error| {
            tracing::error!(
                "the screen tools of conversation {} could not be read: {error}",
                run.conversation_id
            );
            Vec::new()
        })
        .into_iter()
        .rev()
        .map(|offer| offer.binding)
        .collect()
}

fn factory() -> Result<Arc<ExecutionContextFactory>, ToolError> {
    super::apps::factory().map_err(|error| ToolError::new("unavailable", error.to_string()))
}

/// The arguments of an approval of a screen's tool: exactly what runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Held {
    #[serde(flatten)]
    binding: ScreenBinding,
    tool: String,
    /// What the call gives, converted; the parameters' defaults are left out, as the screen may replace those.
    arguments: Map<String, Json>,
}

impl Held {
    fn of(args: &Json) -> Result<Self, Error> {
        serde_json::from_value(args.clone())
            .map_err(|error| Error::new(format!("the held call does not read: {error}")))
    }

    /// Run `body` with the call, as `agent_id`'s.
    fn with<T>(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        agent_id: &str,
        run_id: Option<&str>,
        body: impl FnOnce(&ToolCall<'_>) -> T,
    ) -> T {
        let root = crate::screen::root_screen(factory);
        let arguments = self
            .arguments
            .iter()
            .map(|(name, value)| (name.clone(), from_json(value)))
            .collect();
        body(&ToolCall {
            root: &root,
            path: &self.binding.path,
            tool: &self.tool,
            page: &self.binding.page(),
            arguments: &arguments,
            screen_values: None,
            origin: RenderOrigin::Agent {
                agent_id: agent_id.to_string(),
                run_id: run_id.map(str::to_string),
            },
        })
    }
}

/// Run the call an approval holds, as the current user: for its preview in the sim, which fences it.
pub(crate) fn run_held(
    factory: &Arc<ExecutionContextFactory>,
    args: &Json,
    agent_id: &str,
    run_id: Option<&str>,
) -> Result<ToolAnswer, RunError> {
    let held = Held::of(args).map_err(|error| ContextError::new(error.to_string()))?;
    held.with(factory, agent_id, run_id, |call| agent_tools::run(factory, call))
}

/// Whether the current user may make the call an approval holds themselves.
pub(crate) fn may_run(factory: &Arc<ExecutionContextFactory>, args: &Json) -> Result<(), ContextError> {
    let held = Held::of(args).map_err(|error| ContextError::new(error.to_string()))?;
    held.with(factory, "", None, |call| agent_tools::check(factory, call))
        .map(|_| ())
}

fn json_map(values: &BTreeMap<String, Value>) -> Map<String, Json> {
    values
        .iter()
        .map(|(name, value)| (name.clone(), to_json(value)))
        .collect()
}

/// What the call gives, without the defaults.
fn given(checked: &CheckedCall) -> Map<String, Json> {
    let mut given = json_map(&checked.arguments);
    given.retain(|name, _| !checked.defaults.contains(name));
    given
}

/// What the card shows that is not the call's: compared again before the call runs.
fn around(checked: &CheckedCall) -> Json {
    let mut defaults = json_map(&checked.arguments);
    defaults.retain(|name, _| checked.defaults.contains(name));
    json!({"defaults": defaults, "pageValues": json_map(&checked.page_values),
        "replaceable": json_map(&checked.replaceable), "byScreen": checked.by_screen, "maySet": checked.may_set, "document": checked.document.as_ref().map(|document| &document.id),
        "authzAction": checked.tool.authz_action, "service": checked.tool.service})
}

/// What tells a secret on a card and in an answer: a name that says it is one, of a parameter that the tool does not declare
/// (an `issueKey` it declares is an id), and a value shaped like one, whatever its name.
struct Secrets {
    /// The names the tool declares.
    declared: BTreeSet<String>,
    redact_keys: Vec<String>,
}

impl Secrets {
    fn of(factory: &ExecutionContextFactory, checked: Option<&CheckedCall>) -> Self {
        let declared = checked.map_or_else(BTreeSet::new, |checked| {
            let values = [&checked.arguments, &checked.page_values, &checked.replaceable];
            let names = values.into_iter().flat_map(BTreeMap::keys);
            names
                .chain(&checked.by_screen)
                .chain(&checked.may_set)
                .cloned()
                .collect()
        });
        Self {
            declared,
            redact_keys: crate::facade(factory).conf().content_log.redact_keys.clone(),
        }
    }

    fn named(&self, name: &str) -> bool {
        !self.declared.contains(name) && crate::assist::state::secret_field(name, &self.redact_keys)
    }

    /// `text` with what is shaped like a secret taken out.
    fn out_of(&self, text: &str) -> String {
        super::title::without_secrets(text, &self.redact_keys)
    }

    fn hides(&self, name: &str, value: &str) -> bool {
        self.named(name) || self.out_of(value) != value
    }

    /// The value of `name` on a card: what is approved, less what is shaped like a secret in it.
    fn shown(&self, name: &str, value: &Value) -> String {
        if self.named(name) {
            return HIDDEN.to_string();
        }
        super::format::cut(&self.out_of(&lazy::plain(&to_json(value))), VALUE_CHARS)
    }

    /// The page as its card has it: the path, and the parameters, a secret one marked.
    fn page(&self, page: &ScreenBinding) -> Json {
        let parameters: Map<String, Json> = page
            .parameters
            .iter()
            .map(|(name, value)| {
                let shown = if self.hides(name, value) { HIDDEN } else { value };
                (name.clone(), json!(super::format::cut(shown, VALUE_CHARS)))
            })
            .collect();
        json!({"path": page.path, "parameters": parameters})
    }

    /// The page's address as the agent is told it, without the secret ones.
    fn address(&self, page: &ScreenBinding) -> String {
        let mut page = page.clone();
        page.parameters.retain(|name, value| !self.hides(name, value));
        page.url()
    }

    /// The text of an error for the agent.
    fn error(&self, text: &str) -> String {
        super::format::cut(&self.out_of(without_trace(text)), 600)
    }
}

/// An error's words without the trace of the script that threw it, which is in the log: an agent can do nothing with it.
fn without_trace(text: &str) -> &str {
    let words = text.split("\n    at ").next().unwrap_or(text);
    words.strip_prefix("Error: ").unwrap_or(words)
}

/// What the path's screens set of the tool's parameters, as `preview` ran with them: those the call does not give and that
/// are not the page's alone. The run is held to them ([`ToolCall::screen_values`]).
fn screen_values(checked: &CheckedCall, ran: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    checked
        .by_screen
        .iter()
        .chain(&checked.may_set)
        .chain(checked.replaceable.keys())
        .chain(&checked.defaults)
        .map(|name| (name.clone(), ran.get(name).cloned().unwrap_or(Value::Null)))
        .collect()
}

/// Whether the card of `view` had no words of a preview.
fn shown_hash_is_none(view: &ApprovalView) -> bool {
    view.snapshot["screenTool"]["previewHash"].is_null()
}

/// The rows of the card, each saying where its value comes from (`origin`): what the call gives, the defaults, the page's
/// values, what the path's screens set (`set`, when the preview told it), and what the page has that is no parameter of the
/// tool, which the screens may still go by. With a preview that says `all`, what the call gives and the page's own values
/// are folded; what the screen adds or sets, and a value that is hidden, never is. A value of more than [`VALUE_CHARS`]
/// characters is cut in its row, with how many more there are.
fn rows(
    checked: &CheckedCall,
    set: Option<&BTreeMap<String, Value>>,
    page: &ScreenBinding,
    secrets: &Secrets,
    all: bool,
) -> Vec<ChangeRow> {
    let row = |name: &String, value: &Value, origin: &str| {
        let hidden = secrets.hides(name, &lazy::plain(&to_json(value)));
        ChangeRow {
            field: name.clone(),
            label: crate::prompt::one_line(name, 100),
            current: String::new(),
            proposed: secrets.shown(name, value),
            origin: origin.to_string(),
            folded: all && !hidden && matches!(origin, "" | "page" | "pageOnly"),
            more: false,
        }
    };
    // the value the screen set, when that is known: the origin is the screen's where it is not the one it stood at
    let told = |name: &String, stood: &Value, origin: &str, unknown: &str| match set.and_then(|set| set.get(name)) {
        Some(now) if to_json(now) == to_json(stood) => row(name, now, origin),
        Some(now) => row(name, now, "screen"),
        None => row(name, stood, unknown),
    };
    let mut rows = Vec::new();
    for (name, value) in &checked.arguments {
        if !checked.defaults.contains(name) {
            if !value.is_null() || !checked.may_set.contains(name) && !checked.by_screen.contains(name) {
                rows.push(row(name, value, ""));
            }
            continue;
        }
        let unknown = if checked.may_set.contains(name) {
            "defaultOrScreen"
        } else {
            "default"
        };
        rows.push(told(name, value, "default", unknown));
    }
    rows.extend(checked.page_values.iter().map(|(name, value)| row(name, value, "page")));
    rows.extend(
        checked
            .replaceable
            .iter()
            .map(|(name, value)| told(name, value, "page", "replaceable")),
    );
    for name in &checked.by_screen {
        let now = set.and_then(|set| set.get(name)).unwrap_or(&Value::Null);
        rows.push(row(name, now, "screen"));
    }
    for name in checked.may_set.difference(&checked.defaults) {
        // a script that names it and, as the preview ran, set nothing
        match set.map(|set| set.get(name).filter(|value| !moqui_lib::object::is_empty(value))) {
            Some(Some(now)) => rows.push(row(name, now, "screen")),
            Some(None) => {}
            None => rows.push(row(name, &Value::Null, "maybeScreen")),
        }
    }
    let own: Vec<String> = rows.iter().map(|row| row.field.clone()).collect();
    rows.extend(
        page.parameters
            .iter()
            .filter(|(name, _)| !own.contains(name))
            .map(|(name, value)| row(name, &Value::string(value), "pageOnly")),
    );
    rows
}

/// What a card has of the `screenTool` of an approval's snapshot: not what the server alone checks the call against, whose
/// values a row may hide.
pub(crate) fn card(snapshot: &Json) -> Json {
    let mut card = snapshot.clone();
    if let Some(card) = card.as_object_mut() {
        for key in ["around", "screenValues", "previewHash"] {
            card.remove(key);
        }
    }
    card
}

/// Why the edited arguments `args` of the approval `view` may not be approved: the call they make is not valid, or changes
/// another document than its card names.
pub(crate) fn check_edit(
    factory: &Arc<ExecutionContextFactory>,
    view: &ApprovalView,
    args: &Json,
) -> Result<(), String> {
    let held = Held::of(args).map_err(|error| error.to_string())?;
    let checked = moqui_core::user::as_user(&view.user_id, || {
        held.with(factory, &view.agent_id, Some(&view.run_id), |call| {
            agent_tools::check(factory, call)
        })
    })
    .ok_or("the edited call could not be checked")?
    .map_err(|error| {
        format!(
            "the edited call is not valid: {}",
            super::format::cut(error.message(), 600)
        )
    })?;
    let (field, id) = (&view.snapshot["document"]["field"], &view.snapshot["document"]["id"]);
    let now = checked.document.map_or(Json::Null, |document| json!(document.id));
    if now == *id {
        return Ok(());
    }
    Err(format!(
        "an edit may not change which document the agent writes ({} {}); reject it and say which one you mean",
        lazy::plain(field),
        lazy::plain(id)
    ))
}

/// What a tool's preview says, whole (empty when it answers nothing), and the parameters it had.
struct Previewed {
    words: Words,
    ran: BTreeMap<String, Value>,
}

fn preview_of(
    factory: &Arc<ExecutionContextFactory>,
    held: &Held,
    (agent_id, run_id): (&str, Option<&str>),
) -> Result<Option<Previewed>, ContextError> {
    let shown = held.with(factory, agent_id, run_id, |call| agent_tools::preview(factory, call))?;
    Ok(shown.map(|shown| {
        let words = Words::of(&shown.value).unwrap_or_else(|| Words {
            text: match &shown.value {
                value if moqui_lib::object::is_empty(value) => String::new(),
                other => {
                    serde_json::to_string_pretty(&lazy::strip_nulls(&lazy::plain_json(other, 0))).unwrap_or_default()
                }
            },
            tells: Vec::new(),
        });
        Previewed {
            words,
            ran: shown.parameters,
        }
    }))
}

/// `get#PageState`: what the page of the user shows (`path`, `shown`), as their tab last told the conversation whose agent
/// runs this tool; neither when no agent's run calls it, or no page follows it. A tool asks it for what only the browser
/// holds, such as the rows with changes not saved.
pub(crate) fn page_state(facade: &EntityFacade) -> Result<BTreeMap<String, Value>, Error> {
    match moqui_core::screen::gate::current_origin() {
        Some(RenderOrigin::Agent {
            run_id: Some(run_id), ..
        }) => page_state_of(facade, &run_id),
        _ => Ok(BTreeMap::new()),
    }
}

/// What the page shows that follows the conversation of `run_id`; nothing when none follows it, whose last word may be of a
/// page long gone.
pub(crate) fn page_state_of(facade: &EntityFacade, run_id: &str) -> Result<BTreeMap<String, Value>, Error> {
    let mut out = BTreeMap::new();
    let kept = quietly(|| {
        let Some(run) = facade
            .find(run::RUN)?
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        facade
            .find(run::CONVERSATION)?
            .eq(
                "conversationId",
                run.get("conversationId").cloned().unwrap_or(Value::Null),
            )
            .eq("userId", run.get("userId").cloned().unwrap_or(Value::Null))
            .disable_authz()
            .one()
    })?;
    let follows = kept.filter(|row| crate::text_of(row, "clientId").is_some());
    let text = follows.and_then(|row| crate::text_of(&row, "pageStateJson"));
    if let Some(Json::Object(state)) = text.and_then(|text| serde_json::from_str(&text).ok()) {
        out.extend(state.iter().map(|(name, value)| (name.clone(), from_json(value))));
    }
    Ok(out)
}

/// What a preview is compared by: a cut text does not say all that changed.
fn preview_hash(text: &str) -> String {
    moqui_lib::json::canonical_sha256(&json!(text))
}

/// Run a call of a screen's tool: a read now, a write through its approval.
pub(super) fn run(ctx: &mut TurnContext<'_>, entry: &Entry, target: &ScreenTarget, parameters: &Json) -> ToolOutcome {
    if !entry.classification.is_read() {
        if let Some(refused) = approval::mode::refuse(ctx) {
            return refused;
        }
    }
    if let Some((_, source)) = mermaid_of(target, parameters) {
        let asked = lazy::facade().map(|facade| super::page::ask_shapes(ctx, &facade, &source));
        match asked {
            Ok(Some(pause)) => return pause,
            // the tool says what else it takes
            Ok(None) => {}
            Err(error) => return error.outcome(),
        }
    }
    match begin(ctx, entry, target, parameters, None) {
        Ok(outcome) => outcome,
        Err(error) => error.outcome(),
    }
}

/// The Mermaid source of a call that the user's page turns into shapes first, and its parameter.
fn mermaid_of(target: &ScreenTarget, parameters: &Json) -> Option<(String, String)> {
    let name = target.tool.mermaid.clone()?;
    let source = parameters.get(&name)?.as_str()?.trim().to_string();
    (!source.is_empty()).then_some((name, source))
}

/// Go on with a call whose Mermaid source the user's page was asked to turn into shapes: with them, or say why none came.
pub(super) fn with_shapes(
    ctx: &mut TurnContext<'_>,
    entry: &Entry,
    target: &ScreenTarget,
    parameters: &Json,
    input: &ToolInput,
) -> ToolOutcome {
    let ended = waits::Ended::of(input);
    let shapes = match ended.as_ref().map_or(Err("no answer came from it".to_string()), shapes_of) {
        Ok(shapes) => shapes,
        Err(why) => {
            return ToolError::new(
                "mermaid",
                format!(
                    "Nothing was drawn and the user was not asked: their page did not turn the Mermaid into shapes: {why}. Put \
                     the source right, or call {} without it, as its other parameters say.",
                    entry.name
                ),
            )
            .outcome()
        }
    };
    match begin(ctx, entry, target, parameters, Some(shapes)) {
        Ok(outcome) => outcome,
        Err(error) => error.outcome(),
    }
}

/// The shapes that the user's page answered, or why there are none.
fn shapes_of(ended: &waits::Ended) -> Result<&Json, String> {
    match ended.why {
        waits::Why::Over => {}
        waits::Why::Message => return Err("the user wrote first, so read that before you go on".to_string()),
        waits::Why::Time | waits::Why::Lost => {
            return Err(format!(
                "it did not answer in {} seconds (its tab is closed, out of sight or of an older version)",
                waits::PAGE_WAIT.as_secs()
            ))
        }
    }
    let found = &ended.found;
    let detail = found["detail"].as_str().unwrap_or_default();
    match (&found["shapes"], found["problem"].as_str()) {
        (shapes @ Json::Array(_), None) => Ok(shapes),
        (_, Some("mermaid")) => Err(format!(
            "the source does not read as a diagram it can draw ({})",
            crate::prompt::untrusted("page", detail)
        )),
        (_, Some("changed" | "elsewhere")) => Err("the user went on to another page or tab meanwhile".to_string()),
        (Json::String(_), None) => Err("the diagram is too large, so draw a part of it".to_string()),
        _ => Err("it could not".to_string()),
    }
}

fn begin(
    ctx: &mut TurnContext<'_>,
    entry: &Entry,
    target: &ScreenTarget,
    parameters: &Json,
    shapes: Option<&Json>,
) -> Result<ToolOutcome, ToolError> {
    let factory = factory()?;
    let schema = to_json(&target.tool.input_schema);
    let repaired = super::repair::repair(parameters, &schema);
    let mut args = repaired.args;
    let resolved = lazy::resolve_dates(ctx, &mut args, &schema);
    let unfit = |problem: &str| {
        ToolError::new(
            "arguments",
            format!(
                "The parameters of {} do not fit: {problem}. Fix them and call run_tool again.",
                entry.name
            ),
        )
    };
    super::schema::check_arguments(&args, &schema).map_err(|problem| unfit(&problem))?;
    // a name the page or the screen has a value for is not in the schema: the check says so, where a repair would drop it
    let mut arguments = args.as_object().cloned().unwrap_or_default();
    for name in &repaired.ignored {
        if let Some(value) = parameters.get(name) {
            arguments.insert(name.clone(), value.clone());
        }
    }
    // the model gives the text, as the schema has it, and the tool gets what the page made of it
    if let (Some((name, source)), Some(shapes)) = (mermaid_of(target, parameters), shapes) {
        arguments.insert(name, json!({"source": source, "shapes": shapes}));
    }
    let mut held = Held {
        binding: target.binding.clone(),
        tool: entry.name.clone(),
        arguments,
    };
    let (agent_id, run_id) = whose(ctx);
    let checked = held
        .with(&factory, &agent_id, run_id.as_deref(), |call| {
            agent_tools::check(&factory, call)
        })
        .map_err(|error| refused_by_check(entry, &error, &Secrets::of(&factory, None)))?;
    held.arguments = given(&checked);
    let ignored: Vec<String> = repaired
        .ignored
        .into_iter()
        .filter(|name| !checked.page_values.contains_key(name) && !checked.replaceable.contains_key(name))
        .collect();
    lazy::claim(ctx, entry)?;
    let answer = Answer {
        tool: entry.name.clone(),
        page: Secrets::of(&factory, Some(&checked)).address(&target.binding),
        ignored,
        resolved,
        ..Answer::default()
    };
    if entry.classification.is_read() {
        let ran = held.with(&factory, &agent_id, run_id.as_deref(), |call| {
            agent_tools::run(&factory, call)
        });
        return Ok(answer.outcome(ran));
    }
    lazy::set_write_rule(ctx, entry)?;
    ask(ctx, entry, target, &held, &checked, answer, false)
}

/// Ask for a write, as the user's approval stands: run it when they gave it already. With `again` they edited the call,
/// which then says something else than they saw: it asks whatever they allowed.
fn ask(
    ctx: &mut TurnContext<'_>,
    entry: &Entry,
    target: &ScreenTarget,
    held: &Held,
    checked: &CheckedCall,
    mut answer: Answer,
    again: bool,
) -> Result<ToolOutcome, ToolError> {
    let factory = factory()?;
    let facade = lazy::facade()?;
    let secrets = Secrets::of(&factory, Some(checked));
    let (agent_id, run_id) = whose(ctx);
    let document = checked.document.as_ref().map(|document| {
        let audience = audience::of(
            &facade,
            &ctx.user.user_id,
            &document.field,
            &document.id,
            checked.tool.readers.as_deref(),
        );
        // with no title the card's row of its id, which is not folded, says which
        let title = audience
            .title
            .clone()
            .unwrap_or_else(|| format!("a document of {}", target.screen_title));
        DocumentAsk {
            screen_location: target.location.clone(),
            field: document.field.clone(),
            id: document.id.clone(),
            title,
            audience,
        }
    });
    // a change the user already allowed shows no card
    let covered = document
        .as_ref()
        .is_some_and(|document| !again && approval::granted(ctx, document, entry.classification));
    let preview = if covered || !checked.tool.has_preview {
        None
    } else {
        preview_of(&factory, held, (&agent_id, run_id.as_deref())).map_err(|error| {
            ToolError::new(
                "preview",
                format!(
                    "{} could not say what it would change: {}. So nothing was asked; fix the call.",
                    entry.name,
                    secrets.error(error.message())
                ),
            )
        })?
    };
    let set = preview.as_ref().map(|shown| screen_values(checked, &shown.ran));
    let hash = preview.as_ref().map(|shown| preview_hash(&shown.words.text));
    // one that says nothing is none, and one that is cut, or has a secret taken out, does not say all
    let words = preview.map(|shown| shown.words).filter(|words| !words.text.is_empty());
    let preview = (words.as_ref()).map(|words| super::format::cut(&secrets.out_of(&words.text), PREVIEW_CHARS));
    let words = words.filter(|words| preview.as_ref() == Some(&words.text));
    let says_all = words.is_some();
    answer.document = document.as_ref().map(named);
    let label = if entry.title.is_empty() {
        &entry.name
    } else {
        &entry.title
    };
    let mut changes = rows(checked, set.as_ref(), &target.binding, &secrets, says_all);
    for row in changes.iter_mut().filter(|row| row.folded) {
        match document.as_ref().filter(|document| row.field == document.field) {
            // its title says which it is
            Some(document) => row.folded = document.audience.title.is_some(),
            None => {
                let value = checked.arguments.get(&row.field).filter(|_| row.origin.is_empty());
                let told = |value| {
                    words
                        .as_ref()
                        .is_some_and(|words| words.tell(&row.field, &to_json(value)))
                };
                row.more = value.is_some_and(|value| !told(value));
            }
        }
    }
    // the card has the Mermaid text, not the shapes it came to, which the preview counts
    for row in changes
        .iter_mut()
        .filter(|row| target.tool.mermaid.as_ref() == Some(&row.field))
    {
        if let Some(source) = held
            .arguments
            .get(&row.field)
            .and_then(|value| value["source"].as_str())
        {
            row.proposed = super::format::cut(source, VALUE_CHARS);
        }
    }
    let summary = match &document {
        Some(document) => format!("{label}: {}", document.title),
        None => label.clone(),
    };
    let facts = json!({"tool": entry.name, "description": entry.description, "screen": target.screen_title,
        "service": checked.tool.service, "document": answer.document, "preview": preview,
        "outsideReaders": document.as_ref().map(|document| document.audience.outside.len())});
    let mut snapshot = json!({"tool": entry.name, "title": label, "page": secrets.page(&target.binding),
        "screen": target.screen_title, "preview": preview, "previewHash": hash,
        "screenValues": set.as_ref().map(json_map), "around": around(checked)});
    if again {
        snapshot["again"] = json!(true);
    }
    let request = ApprovalRequest {
        target_kind: TargetKind::ScreenTool,
        target_name: checked.tool.artifact.clone(),
        classification: entry.classification,
        args: serde_json::to_value(held).map_err(|error| ToolError::new("unavailable", error.to_string()))?,
        summary,
        changes,
        snapshot,
        preview: PreviewMode::OnDemand,
        always_asks: again,
        document,
        facts,
        ..ApprovalRequest::default()
    };
    Ok(match approval::request(ctx, &request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Refused(why) => ToolError::new("not_allowed", why).outcome(),
        Requested::Denied(why) => ToolOutcome::Failed(why),
        Requested::Approved(grant) => match quietly(|| approval::load(&facade, &grant.approval_id)).ok().flatten() {
            Some(view) => execute(ctx, &factory, &facade, &view, answer)?,
            None => ToolOutcome::Failed("the approval could not be read, so nothing ran".to_string()),
        },
    })
}

/// The agent and the run a call is of.
fn whose(ctx: &TurnContext<'_>) -> (String, Option<String>) {
    (ctx.agent.agent_id.clone(), ctx.run.map(|run| run.run_id.clone()))
}

/// A document in the answer: its name and its id.
fn named(document: &DocumentAsk) -> String {
    format!("{} ({} {})", document.title, document.field, document.id)
}

fn refused_by_check(entry: &Entry, error: &ContextError, secrets: &Secrets) -> ToolError {
    let message = secrets.error(error.message());
    match error.kind() {
        ErrorKind::Unauthorized => ToolError::new(
            "not_allowed",
            format!("{message}. That is the answer about permission; do not try another way."),
        ),
        _ => ToolError::new(
            "arguments",
            format!(
                "The call of {} cannot run: {message}. Fix it and call run_tool again.",
                entry.name
            ),
        ),
    }
}

/// Go on with a call that waited for its approval, `view`.
pub(super) fn resume(ctx: &mut TurnContext<'_>, view: &ApprovalView) -> ToolOutcome {
    match approval::resumed(view) {
        Ok(Resumed::Approved) => {
            let ran = factory()
                .and_then(|factory| Ok((factory, lazy::facade()?)))
                .and_then(|(factory, facade)| execute(ctx, &factory, &facade, view, Answer::default()));
            ran.unwrap_or_else(|error| error.outcome())
        }
        Ok(Resumed::Waiting(pause)) => ToolOutcome::Pause(pause),
        Ok(Resumed::Done(text) | Resumed::HandedOff(text)) => ToolOutcome::text(text),
        Err(error) => ToolOutcome::Failed(format!("the approval could not be read: {error}")),
    }
}

/// Run an approved call: the tool still offered to the user and the agent on that page, what the card showed still so, its
/// document still seen by the same people outside, the hash checked as the approval begins; then the call, with the fence
/// lifted, and its result recorded on the approval.
fn execute(
    ctx: &mut TurnContext<'_>,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    view: &ApprovalView,
    mut answer: Answer,
) -> Result<ToolOutcome, ToolError> {
    let held = Held::of(&view.args).map_err(|error| ToolError::new("unavailable", error.to_string()))?;
    answer.tool.clone_from(&held.tool);
    let secrets = Secrets::of(factory, None);
    answer.page = secrets.address(&held.binding);
    let name = held.tool.clone();
    let policy = lazy::policy_of(ctx, facade)?;
    let found = entries(factory, &held.binding, &policy, &ctx.agent.role_groups())
        .map_err(|error| super::format::cut(error.message(), 300))
        .and_then(|entries| {
            let entry = Catalog { entries }
                .settled()
                .get(&name)
                .cloned()
                .ok_or_else(|| format!("{} no longer has it", answer.page))?;
            match &entry.refusal {
                Some(why) if !entry.allowed => Err(why.clone()),
                _ => Ok(entry),
            }
        });
    let entry = match found {
        Ok(entry) => entry,
        Err(why) => {
            return Ok(lazy::refuse_approved(
                ctx,
                view,
                &name,
                &format!("it cannot run now: {why}"),
            ))
        }
    };
    lazy::set_write_rule(ctx, &entry)?;
    let (agent_id, run_id) = whose(ctx);
    let checked = match held.with(factory, &agent_id, run_id.as_deref(), |call| {
        agent_tools::check(factory, call)
    }) {
        Ok(checked) => checked,
        Err(error) => {
            let why = format!("the call is not valid: {}", secrets.error(error.message()));
            return Ok(lazy::refuse_approved(ctx, view, &name, &why));
        }
    };
    let secrets = Secrets::of(factory, Some(&checked));
    answer.page = secrets.address(&held.binding);
    let edited = view.snapshot["edited"] == json!(true);
    let shown = &view.snapshot["screenTool"]["around"];
    let mut now = around(&checked);
    if edited {
        // the user's own values: a default they gave a value for, or took one from, is no change behind their back
        for key in ["defaults", "maySet"] {
            now[key].clone_from(&shown[key]);
        }
    }
    if now["document"] != shown["document"] && edited {
        let why = "an edit may not change which document it writes; propose it for the other document anew";
        return Ok(lazy::refuse_approved(ctx, view, &name, why));
    }
    if now != *shown {
        approval::conflict(ctx, &view.approval_id, &json!({"tool": "changed"}));
        return Ok(ToolOutcome::text(format!(
            "The tool {name} or what its page gives it changed after the user was asked, so nothing ran. Propose the call \
             anew if it is still wanted."
        )));
    }
    if moqui_lib::json::canonical(&Json::Object(given(&checked)))
        != moqui_lib::json::canonical(&Json::Object(held.arguments.clone()))
    {
        let why = "checking its parameters changes them, so they are not exactly what was approved";
        return Ok(lazy::refuse_approved(ctx, view, &name, why));
    }
    let document: Option<DocumentAsk> = serde_json::from_value(view.snapshot["document"].clone()).ok().flatten();
    // what the user approved is what the preview said: of an open document it changes as others work there, and the leave is
    // for the document
    let shown_hash = view.snapshot["screenTool"]["previewHash"].as_str();
    if let Some(shown_hash) = shown_hash.filter(|_| !edited && document.is_none()) {
        let now = preview_of(factory, &held, (&agent_id, run_id.as_deref()));
        let same = matches!(&now, Ok(Some(now)) if preview_hash(&now.words.text) == shown_hash);
        if !same {
            approval::conflict(ctx, &view.approval_id, &json!({"preview": "changed"}));
            let now = match now {
                Ok(Some(now)) if !now.words.text.is_empty() => {
                    format!("it now says: {}", secrets.error(&now.words.text))
                }
                Ok(_) => "it says nothing now".to_string(),
                Err(error) => secrets.error(error.message()),
            };
            return Ok(ToolOutcome::text(format!(
                "What {name} would change is not what the user approved any more, so nothing ran ({now}). Propose the \
                 call anew if it is still wanted."
            )));
        }
    }
    // the run is held to what the card showed the screen to set; an edit may give a value for one
    let screen = &view.snapshot["screenTool"]["screenValues"];
    let mut set: BTreeMap<String, Value> = screen
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), from_json(value)))
        .collect();
    if edited {
        // a value the edit takes out leaves the parameter to a script of the screen, which the card had no row for
        let had = shown["maySet"].as_array().cloned().unwrap_or_default();
        for name in checked.may_set.iter().filter(|name| !had.contains(&json!(name))) {
            let stands = checked.arguments.get(name).cloned().unwrap_or(Value::Null);
            set.entry(name.clone()).or_insert(stands);
        }
        set.retain(|name, _| !held.arguments.contains_key(name));
    }
    if let Some(document) = &document {
        let seen = audience::of(
            facade,
            &ctx.user.user_id,
            &document.field,
            &document.id,
            checked.tool.readers.as_deref(),
        );
        let new: Vec<&str> = seen
            .newly_outside(&document.audience)
            .iter()
            .map(|one| one.name.as_str())
            .collect();
        if !new.is_empty() || (seen.unknown && !document.audience.unknown) {
            let who = if new.is_empty() {
                "who sees it can no longer be told".to_string()
            } else {
                format!("now seen by {}", new.join(", "))
            };
            approval::conflict(ctx, &view.approval_id, &json!({"readers": new}));
            return Ok(ToolOutcome::text(format!(
                "After the user was asked, {} came to others outside ({who}), so nothing ran. Propose the call anew if it \
                 is still wanted: the user is asked again.",
                named(document)
            )));
        }
        answer.document = Some(named(document));
    }
    // the user edited the call and saw no words of what it comes to now: when those say more than the edit, they are asked
    // again, and what they allowed of the document waits for that
    if edited && !shown_hash_is_none(view) {
        let again = match preview_of(factory, &held, (&agent_id, run_id.as_deref())) {
            Ok(now) => {
                let text = now.as_ref().map(|now| now.words.text.as_str()).unwrap_or_default();
                let values = now.as_ref().map(|now| json_map(&screen_values(&checked, &now.ran)));
                !said::is_the_edit(
                    view,
                    &json_map(&checked.arguments),
                    &secrets.out_of(text),
                    values.as_ref(),
                )
            }
            Err(error) => {
                let why = format!(
                    "it could not say what the edited call would change: {}",
                    secrets.error(error.message())
                );
                return Ok(lazy::refuse_approved(ctx, view, &name, &why));
            }
        };
        if again {
            let Target::ScreenTool(target) = &entry.target else {
                return Ok(lazy::refuse_approved(ctx, view, &name, "it is no tool of a screen now"));
            };
            approval::conflict(ctx, &view.approval_id, &json!({"preview": "edited"}));
            return ask(ctx, &entry, target, &held, &checked, answer, true);
        }
    }
    if edited {
        approval::edited_grant(ctx, facade, view);
    }
    let grant = match approval::begin(ctx, &view.approval_id, &view.args) {
        Ok(grant) => grant,
        Err(why) => return Ok(ToolOutcome::text(why)),
    };
    let ran = {
        let _lifted = fence::lift();
        held.with(factory, &agent_id, run_id.as_deref(), |call| {
            let call = ToolCall {
                screen_values: Some(&set),
                ..call.clone()
            };
            agent_tools::run(factory, &call)
        })
    };
    let result = match &ran {
        Ok(ran) => json!({"ok": true, "result": lazy::strip_nulls(&lazy::plain_json(&ran.value, 0))}),
        Err(failed) => json!({"ok": false, "error": without_trace(failed.message()), "stays": failed.stays}),
    };
    approval::finish(ctx, &grant.approval_id, ran.is_ok(), &result);
    if let Some(inverse) = ran.as_ref().ok().and_then(|ran| ran.inverse.as_ref()) {
        if keep_inverse(ctx, facade, &name, &lazy::plain_json(inverse, 0)) {
            ctx.events.emit(
                "approval.takeBack",
                json!({"approvalId": grant.approval_id, "toolCallId": ctx.call.tool_call_id, "takeBack": "open"}),
            );
        }
    }
    let by_user = view.decision_channel.as_deref() != Some(approval::Channel::Grant.as_str());
    let mut line = match (&ran, by_user) {
        (Ok(_), true) => format!("The user approved {name}, and it ran."),
        (Ok(_), false) => format!("The user allowed changes of this document, and {name} ran."),
        (Err(failed), by_user) => {
            let came = if by_user {
                format!("The user approved {name}")
            } else {
                format!("The user allowed changes of this document, and {name} was called")
            };
            if failed.stays {
                format!("{came}; it failed after it made its change, which stays. Do not run it again as it is.")
            } else {
                format!("{came}, but it failed; nothing was saved.")
            }
        }
    };
    if edited {
        line.push_str(" The user edited its parameters.");
    }
    answer.line = Some((line, grant.approval_id));
    Ok(answer.outcome(ran.map_err(|failed| RunError {
        error: ContextError::new(secrets.out_of(without_trace(failed.message()))),
        ..failed
    })))
}

/// Keep what undoes the call with it, when it is not too large. Answers whether it is kept: a call without is not undone
/// from its line.
fn keep_inverse(ctx: &TurnContext<'_>, facade: &EntityFacade, name: &str, inverse: &Json) -> bool {
    let text = inverse.to_string();
    if text.len() > INVERSE_MAX {
        tracing::warn!(
            "what undoes a call of {name} is {} bytes, so it cannot be taken back",
            text.len()
        );
        return false;
    }
    let Some(run) = ctx.run else {
        return false;
    };
    let _lifted = fence::lift();
    let kept = quietly(|| {
        in_tx(facade, || {
            run::held(facade, &run.run_id, ctx.events.holder(), run::Hold::Lease)?;
            facade
                .find(TOOL_CALL)?
                .eq("toolCallId", Value::string(&ctx.call.tool_call_id))
                .for_update(true)
                .disable_authz()
                .update_all([("inverseJson".to_string(), Value::string(&text))])
        })
    });
    match kept {
        Ok(count) => count > 0,
        Err(error) => {
            tracing::error!("what undoes a call of {name} was not kept: {error}");
            false
        }
    }
}

/// What the model reads of a call that ran.
#[derive(Default)]
struct Answer {
    tool: String,
    page: String,
    /// The document it changes.
    document: Option<String>,
    ignored: Vec<String>,
    resolved: BTreeMap<String, String>,
    /// How it came to run, and its approval.
    line: Option<(String, String)>,
}

impl Answer {
    fn outcome(self, ran: Result<ToolAnswer, RunError>) -> ToolOutcome {
        let ok = ran.is_ok();
        let mut body = Map::new();
        body.insert("ok".to_string(), json!(ok));
        body.insert("tool".to_string(), json!(self.tool));
        body.insert("page".to_string(), json!(self.page));
        if let Some(document) = &self.document {
            body.insert("document".to_string(), json!(document));
        }
        match &ran {
            Ok(answer) => {
                body.insert(
                    "result".to_string(),
                    lazy::strip_nulls(&lazy::plain_json(&answer.value, 0)),
                );
                if !answer.messages.is_empty() {
                    body.insert("messages".to_string(), json!(answer.messages));
                }
            }
            Err(failed) => {
                body.insert(
                    "error".to_string(),
                    json!(super::format::cut(without_trace(failed.message()), 1200)),
                );
            }
        }
        if !self.ignored.is_empty() {
            let ignored: Vec<String> = self
                .ignored
                .iter()
                .map(|name| format!("{name} (not a parameter of {})", self.tool))
                .collect();
            body.insert("ignored".to_string(), json!(ignored));
        }
        if !self.resolved.is_empty() {
            body.insert("resolved".to_string(), json!(self.resolved));
        }
        let mut data = json!({"ok": ok, "tool": self.tool, "path": self.page});
        let Some((line, approval_id)) = self.line else {
            let text = Json::Object(body).to_string();
            return if ok {
                ToolOutcome::Done(ToolResult {
                    text,
                    data: Some(data),
                    ..ToolResult::default()
                })
            } else {
                ToolOutcome::Failed(text)
            };
        };
        body.insert("approval".to_string(), json!(if ok { "executed" } else { "failed" }));
        data["approvalId"] = json!(approval_id);
        ToolOutcome::Done(ToolResult {
            text: format!("{line}\n{}", Json::Object(body)),
            data: Some(data),
            ..ToolResult::default()
        })
    }
}

/// Why a call was not taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeBackError {
    /// No such call of this user's.
    NotFound,
    /// It is not one to take back (it did not run, has nothing that undoes it, or was taken back), or its tool refused.
    Refused(String),
    Failed(String),
}

impl From<Error> for TakeBackError {
    fn from(error: Error) -> Self {
        Self::Failed(error.to_string())
    }
}

/// Take back the call `tool_call_id` of `user_id`, once: the tool's own `take-back` with what the call kept to undo it, as the
/// user, checked and held to its document as the call was. Answers what the script said it left (its messages). A failure
/// that changed nothing may be tried again.
///
/// # Errors
///
/// [`TakeBackError`].
pub(crate) fn take_back(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    user_id: &str,
    tool_call_id: &str,
) -> Result<(ApprovalView, Vec<String>), TakeBackError> {
    let refused = |why: &str| TakeBackError::Refused(why.to_string());
    let calls = || -> Result<moqui_core::entity::EntityFind, Error> {
        Ok(facade
            .find(TOOL_CALL)?
            .eq("toolCallId", Value::string(tool_call_id))
            .disable_authz())
    };
    let call = quietly(|| calls()?.one())?.ok_or(TakeBackError::NotFound)?;
    let approval_id = text_of(&call, "agentApprovalId").ok_or(TakeBackError::NotFound)?;
    let view = quietly(|| approval::load_for_owner(facade, &approval_id, user_id))?
        .filter(|view| view.target_kind == TargetKind::ScreenTool)
        .ok_or(TakeBackError::NotFound)?;
    if view.status == ApprovalStatus::Reverted {
        return Err(refused("this was taken back already"));
    }
    let inverse: Json = text_of(&call, "inverseJson")
        .filter(|_| view.status == ApprovalStatus::Executed)
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(|| refused("this cannot be taken back"))?;
    let held = Held::of(&view.args)?;
    // one of two clicks takes it
    let mark = |from: Condition, to: Value| {
        quietly(|| {
            in_tx(facade, || {
                calls()?
                    .condition(from)
                    .for_update(true)
                    .update_all([("takenBackDate".to_string(), to)])
            })
        })
    };
    if mark(Condition::is_null("takenBackDate"), run::stamp(run::now_millis()))? == 0 {
        return Err(refused("this was taken back already"));
    }
    let username = run::narrow::username_of(facade, user_id)?;
    let ran = run::narrow::on_own_context(factory, &username, None, || {
        held.with(factory, &view.agent_id, Some(&view.run_id), |call| {
            agent_tools::take_back(factory, call, &from_json(&inverse))
        })
        .map(|answer| answer.messages)
        .map_err(|failed| (failed.message().to_string(), failed.stays))
    });
    let free = || {
        if let Err(error) = mark(Condition::is_not_null("takenBackDate"), Value::Null) {
            tracing::error!("the call {tool_call_id}, not taken back, could not be offered again: {error}");
        }
    };
    match ran {
        Ok(Ok(messages)) => {
            let view = approval::reverted(facade, &view)?;
            Ok((view, messages))
        }
        Ok(Err((why, stays))) => {
            if !stays {
                free();
            }
            Err(TakeBackError::Refused(why))
        }
        Err(error) => {
            free();
            Err(TakeBackError::Failed(error.to_string()))
        }
    }
}

/// Whether a call can be taken back, by its approval's `status`: `open`, or `done` when it was; None for one that keeps
/// nothing to undo it, and for one whose taking back runs, or failed with a change that stays.
pub(crate) fn take_back_state(call: &EntityValue, status: ApprovalStatus) -> Option<&'static str> {
    let taken = call.get("takenBackDate").is_some_and(|date| !date.is_null());
    match status {
        ApprovalStatus::Reverted => Some("done"),
        ApprovalStatus::Executed if !taken => text_of(call, "inverseJson").map(|_| "open"),
        _ => None,
    }
}

/// The calls of the conversation that its user took back since their last message, each as `board_draw on wikiPageId 100`: ids
/// and names alone, for the agent to read.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn taken_back_since(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<String>, Error> {
    let runs: Vec<Value> = facade
        .find(run::RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .select_field("agentRunId")
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentRunId"))
        .map(Value::string)
        .collect();
    if runs.is_empty() {
        return Ok(Vec::new());
    }
    let calls = facade
        .find(TOOL_CALL)?
        .condition(Condition::is_in("agentRunId", runs))
        .condition(Condition::is_not_null("takenBackDate"))
        .order_by("takenBackDate", false)
        .disable_authz()
        .list()?;
    if calls.values().is_empty() {
        return Ok(Vec::new());
    }
    let last = facade
        .find(run::MESSAGE)?
        .eq("conversationId", Value::string(conversation_id))
        .eq("role", Value::string("user"))
        .order_by("messageSeq", true)
        .limit(1)
        .disable_authz()
        .list()?;
    let since = last
        .values()
        .first()
        .and_then(|row| row.get("createdDate"))
        .and_then(crate::millis_of);
    let mut told = Vec::new();
    for call in calls.values() {
        let at = call.get("takenBackDate").and_then(crate::millis_of);
        if at < since {
            continue;
        }
        let Some(view) = text_of(call, "agentApprovalId")
            .map(|id| approval::load(facade, &id))
            .transpose()?
            .flatten()
            .filter(|view| view.status == ApprovalStatus::Reverted)
        else {
            continue;
        };
        let document = &view.snapshot["document"];
        let tool = view.args["tool"].as_str().unwrap_or_default();
        let name = match (document["field"].as_str(), document["id"].as_str()) {
            (Some(field), Some(id)) => format!("{tool} on {field} {id}"),
            _ => tool.to_string(),
        };
        told.push(crate::prompt::one_line(&name, 120));
    }
    Ok(told)
}

#[cfg(test)]
#[path = "screen_tool_tests.rs"]
mod tests;
