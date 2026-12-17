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
//! what the card showed, or whose document someone new from outside sees, runs nothing.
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
use super::{Classification, ToolOutcome, ToolPolicy, ToolResult};
use crate::approval::grant::DocumentAsk;
use crate::approval::{
    self, audience, ApprovalRequest, ApprovalStatus, ApprovalView, ChangeRow, PreviewMode, Requested, Resumed,
    TargetKind,
};
use crate::run::context::TurnContext;
use crate::run::{self, in_tx, quietly, CONVERSATION, TOOL_CALL};
use crate::text_of;
use moqui_core::context::{Error as ContextError, ErrorKind, ExecutionContextFactory};
use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_core::screen::agent_tools::{self, CheckedCall, RunError, ScreenTool, ScreenTools, ToolAnswer, ToolCall};
use moqui_core::screen::RenderOrigin;
use moqui_lib::error::Error;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::Value;

/// The most pages kept for a conversation, the last told ones.
const OFFERS: usize = 12;
/// The most bytes of what undoes a call that are kept with it.
const INVERSE_MAX: usize = 256 * 1024;
/// The most characters of a preview, and of a value, that the card shows.
const PREVIEW_CHARS: usize = 4_000;
const VALUE_CHARS: usize = 2_000;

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
        "replaceable": json_map(&checked.replaceable), "document": checked.document.as_ref().map(|document| &document.id),
        "authzAction": checked.tool.authz_action, "service": checked.tool.service})
}

/// The rows of the card: what the call gives, the defaults, and the page's values, each said to be so (`origin`).
fn rows(checked: &CheckedCall) -> Vec<ChangeRow> {
    let row = |name: &String, value: &Value, origin: &str| {
        let shown = if super::data::secret_name(name) {
            "(hidden)".to_string()
        } else {
            super::format::cut(&lazy::plain(&to_json(value)), VALUE_CHARS)
        };
        ChangeRow {
            field: name.clone(),
            label: name.clone(),
            current: String::new(),
            proposed: shown,
            origin: origin.to_string(),
        }
    };
    let call = checked.arguments.iter().map(|(name, value)| {
        let origin = if checked.defaults.contains(name) { "default" } else { "" };
        row(name, value, origin)
    });
    let page = checked.page_values.iter().map(|(name, value)| row(name, value, "page"));
    let replaceable = checked
        .replaceable
        .iter()
        .map(|(name, value)| row(name, value, "replaceable"));
    call.chain(page).chain(replaceable).collect()
}

/// Run a call of a screen's tool: a read now, a write through its approval.
pub(super) fn run(ctx: &mut TurnContext<'_>, entry: &Entry, target: &ScreenTarget, parameters: &Json) -> ToolOutcome {
    if !entry.classification.is_read() {
        if let Some(refused) = approval::mode::refuse(ctx) {
            return refused;
        }
    }
    match begin(ctx, entry, target, parameters) {
        Ok(outcome) => outcome,
        Err(error) => error.outcome(),
    }
}

fn begin(
    ctx: &mut TurnContext<'_>,
    entry: &Entry,
    target: &ScreenTarget,
    parameters: &Json,
) -> Result<ToolOutcome, ToolError> {
    let factory = factory()?;
    let facade = lazy::facade()?;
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
        .map_err(|error| refused_by_check(entry, &error))?;
    held.arguments = given(&checked);
    let ignored: Vec<String> = repaired
        .ignored
        .into_iter()
        .filter(|name| !checked.page_values.contains_key(name) && !checked.replaceable.contains_key(name))
        .collect();
    lazy::claim(ctx, entry)?;
    let mut answer = Answer {
        tool: entry.name.clone(),
        page: target.binding.url(),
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
    let document = checked.document.as_ref().map(|document| {
        let audience = audience::of(
            &facade,
            &ctx.user.user_id,
            &document.field,
            &document.id,
            checked.tool.readers.as_deref(),
        );
        let title = audience
            .title
            .clone()
            .unwrap_or_else(|| format!("{} {}", target.screen_title, document.id));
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
        .is_some_and(|document| approval::granted(ctx, document));
    let preview = if covered || !checked.tool.has_preview {
        None
    } else {
        let shown = held
            .with(&factory, &agent_id, run_id.as_deref(), |call| {
                agent_tools::preview(&factory, call)
            })
            .map_err(|error| {
                ToolError::new(
                    "preview",
                    format!(
                        "{} could not say what it would change: {}. So nothing was asked; fix the call.",
                        entry.name,
                        super::format::cut(error.message(), 600)
                    ),
                )
            })?;
        shown.map(|shown| {
            let text = match &shown.value {
                Value::String(text) => text.to_string(),
                other => {
                    serde_json::to_string_pretty(&lazy::strip_nulls(&lazy::plain_json(other, 0))).unwrap_or_default()
                }
            };
            super::format::cut(text.trim(), PREVIEW_CHARS)
        })
    };
    answer.document = document.as_ref().map(named);
    let label = if entry.title.is_empty() {
        &entry.name
    } else {
        &entry.title
    };
    let summary = match &document {
        Some(document) => format!("{label}: {}", document.title),
        None => label.clone(),
    };
    let facts = json!({"tool": entry.name, "description": entry.description, "screen": target.screen_title,
        "service": checked.tool.service, "document": answer.document, "preview": preview,
        "outsideReaders": document.as_ref().map(|document| document.audience.outside.len())});
    let request = ApprovalRequest {
        target_kind: TargetKind::ScreenTool,
        target_name: checked.tool.artifact.clone(),
        classification: entry.classification,
        args: serde_json::to_value(&held).map_err(|error| ToolError::new("unavailable", error.to_string()))?,
        summary,
        changes: rows(&checked),
        snapshot: json!({"tool": entry.name, "title": label, "page": answer.page, "screen": target.screen_title,
            "preview": preview, "around": around(&checked)}),
        preview: PreviewMode::OnDemand,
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

fn refused_by_check(entry: &Entry, error: &ContextError) -> ToolError {
    let message = super::format::cut(error.message(), 600);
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
    answer.page = held.binding.url();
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
            let why = format!("the call is not valid: {}", super::format::cut(error.message(), 600));
            return Ok(lazy::refuse_approved(ctx, view, &name, &why));
        }
    };
    let edited = view.snapshot["edited"] == json!(true);
    let shown = &view.snapshot["screenTool"]["around"];
    let mut now = around(&checked);
    if edited {
        // the user's own values: a default they gave a value for, or took one from, is no change behind their back
        now["defaults"].clone_from(&shown["defaults"]);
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
    let grant = match approval::begin(ctx, &view.approval_id, &view.args) {
        Ok(grant) => grant,
        Err(why) => return Ok(ToolOutcome::text(why)),
    };
    let ran = {
        let _lifted = fence::lift();
        held.with(factory, &agent_id, run_id.as_deref(), |call| {
            agent_tools::run(factory, call)
        })
    };
    let result = match &ran {
        Ok(ran) => json!({"ok": true, "result": lazy::strip_nulls(&lazy::plain_json(&ran.value, 0))}),
        Err(failed) => json!({"ok": false, "error": failed.message(), "stays": failed.stays}),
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
        (Err(failed), _) if failed.stays => {
            format!("The user approved {name}; it failed after it made its change, which stays. Do not run it again as it is.")
        }
        (Err(_), _) => format!("The user approved {name}, but it failed; nothing was saved."),
    };
    if edited {
        line.push_str(" The user edited its parameters.");
    }
    answer.line = Some((line, grant.approval_id));
    Ok(answer.outcome(ran))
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
                body.insert("error".to_string(), json!(super::format::cut(failed.message(), 1200)));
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

/// Whether a call can be taken back: `open`, or `done` when it was; None for one that keeps nothing to undo it.
pub(crate) fn take_back_state(call: &EntityValue) -> Option<&'static str> {
    if call.get("takenBackDate").is_some_and(|date| !date.is_null()) {
        return Some("done");
    }
    text_of(call, "inverseJson").map(|_| "open")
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
