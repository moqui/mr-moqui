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

//! `tools/list` and `tools/call` of the MCP server (plans/archive/LLM-A2A-Assist.md 4.16, 4.6, 4.8).
//!
//! The tools are the registry's, as the MCP agent is offered them on the `mcp` surface (whose one capability is
//! `approval.link`, plus `screen` when the host has screen sessions): the read tools `screen`, `search`, `data`,
//! `discover` and `skill`, then the services an exposure opts in with `exposeMcp` that the agent's policy and role group and the
//! caller's own permissions let run, each by its tool name made safe for MCP (`[A-Za-z0-9_.-]`, at most 128), with
//! the exposure's title and description (an admin renames them for local terms) and `lockVersion`; past
//! `max-direct-tools` services, `find_tools`, `describe_tools` and `run_tool` stand for them. `run_tool` is there wherever
//! `screen` is: it runs the tools of the screen of the page its `screen` names. Sorted by name.
//!
//! `present` (the presenter in a call, [`crate::tools::present`]) is listed when this node can work one.
//!
//! `chat_reply` is listed only for a remote chat member, a caller that is the chat user of an agent with a remote
//! endpoint ([`crate::remote_member`]): the member's answer in the turn its wake gave it. It is the member's own speech
//! in a room it belongs to, so it is no run and asks no approval; it is not offered as a tool of the registry either,
//! so no policy or exposure can hand it to anyone else, and it counts against the turn's replies. A call carrying the
//! turn's token in `_meta` (`org.moqui/turn`) is bound to the turn: its write's conversation names the turn's room, so
//! its approval is a card there that a person in the room decides as a chat agent's ([`crate::chat::room_approval`]),
//! and it answers `input_required` with its `requestState` and no URL elicitation; the retry runs it once decided.
//!
//! A call of a read tool runs with no run, under the read fence, as the caller. A call that may write (a write
//! service, `run_tool`, `screen` or a `present` press, whose press of a saving button is held) is a run of the `mcp`
//! surface: a conversation (for `screen` the one its `session` argument names, so a screen session goes on across
//! calls; it answers the session with each result), one tool call, and the run's lease while it works, so its
//! approvals, events and card are those of any run. The run ends with the call and stores the result; a write pauses
//! it AuthRequired for its owner and answers `input_required` ([`super::state`]). The engine never steps such a run: a
//! decision is read by the client's retry, which runs the approved call here, once.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::server::{McpError, Meta};
use super::{code, state, Caller};
use crate::approval::{self, ApprovalStatus, ApprovalView, Resumed};
use crate::conf::PromptVariant;
use crate::prompt::Surface;
use crate::provider::CancelToken;
use crate::run::context::{Approvals, RunRef, ScreenHandle, Spill, ToolCallRef, UserRef};
use crate::run::step::{self, Part};
use crate::run::{self, in_tx, quietly, AgentDef, Budget, Change, EventSink, RunState, TurnContext};
use crate::tools::catalog::{Catalog, Entry};
use crate::tools::{self, caps, AgentTool, Classification, ClientCaps, ToolInput, ToolOutcome, ToolPolicy};
use crate::{flag_of, text_of};
use moqui_core::context::{AgentOrigin, Authz, ErrorKind, ExecutionContext, ExecutionContextFactory, Tarpit};
use moqui_core::entity::EntityFacade;

/// The registry's tools the server lists by their own names.
const READ_TOOLS: [&str; 5] = ["data", "discover", "screen", "search", "skill"];
/// The lazy trio, listed instead of the services past `max-direct-tools`.
const LAZY_TOOLS: [&str; 3] = ["describe_tools", "find_tools", "run_tool"];
const RUN_TOOL: &str = "run_tool";
const SCREEN: &str = "screen";
/// A remote member's answer in its turn ([`crate::remote_member::reply`]).
pub const CHAT_REPLY: &str = "chat_reply";
/// The `_meta` key of a call made in a remote member's turn: the turn's token.
pub const META_TURN: &str = "org.moqui/turn";
const PRESENT: &str = crate::tools::present::NAME;
/// The argument of `screen` that names its session.
const SESSION: &str = "session";
/// The key of the approval's input request.
const APPROVAL_INPUT: &str = "approval";
/// How the reference of a call's run begins; the client's name is the rest.
const CLIENT: &str = moqui_core::watch::OUTSIDE_CLIENT;

/// The agent the server works as for `user_id` (the conf's `agent`), while it is there, enabled, exposed over MCP,
/// serves it and is offered to them.
///
/// # Errors
///
/// When it cannot be read.
pub(crate) fn server_agent(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    user_id: &str,
) -> Result<Option<AgentDef>, Error> {
    let agent = AgentDef::load(facade, &crate::facade(factory).conf().mcp.agent)?;
    Ok(agent.filter(|agent| {
        !agent.disabled
            && agent.serves(Surface::Mcp)
            && agent.row.as_ref().and_then(|row| flag_of(row, "exposeMcp")) == Some(true)
            && agent.offered_to(user_id)
    }))
}

/// What a call of the server works with: the caller, the MCP agent and its policy, the surface's capabilities.
pub struct Ctx<'a> {
    pub factory: &'a Arc<ExecutionContextFactory>,
    pub facade: EntityFacade,
    pub caller: &'a Caller,
    pub user: UserRef,
    pub agent: AgentDef,
    pub policy: ToolPolicy,
    pub caps: ClientCaps,
    /// The remote member's turn a call is made in (`_meta` `org.moqui/turn`).
    pub turn: Option<crate::remote_member::Turn>,
    /// The caller is a remote chat member's user (an outside agent's), or was: its reads keep to its turns' rooms.
    pub remote_member: bool,
    /// For a remote member, whether its agent allows writes ([`crate::remote_member::member_writes`]); `true` for any
    /// other caller.
    pub writes_allowed: bool,
}

impl<'a> Ctx<'a> {
    /// The context of `caller`'s request.
    ///
    /// # Errors
    ///
    /// An internal error when the MCP agent is missing, disabled, not exposed over MCP, does not serve `mcp` or is not
    /// offered to the caller.
    pub fn new(factory: &'a Arc<ExecutionContextFactory>, caller: &'a Caller) -> Result<Self, McpError> {
        let facade = factory
            .entity()
            .ok_or_else(|| McpError::internal("the entity facade is not available"))?;
        let agent_id = crate::facade(factory).conf().mcp.agent.clone();
        let agent = quietly(|| server_agent(factory, &facade, &caller.user_id))
            .map_err(|error| {
                tracing::error!("the MCP agent {agent_id} could not be read: {error}");
                McpError::internal("the MCP agent could not be read")
            })?
            .ok_or_else(|| {
                tracing::error!(
                    "the MCP agent {agent_id} is missing, disabled, not exposed over MCP (exposeMcp), does not serve \
                     mcp, or is not offered to user {} (usePermissionId)",
                    caller.user_id
                );
                McpError::internal(format!("the MCP agent {agent_id} is not set up on this server"))
            })?;
        // the policy is the server's allowlist: one that cannot be read refuses the request, as a missing agent does,
        // rather than offer every tool but the destructive ones
        let policy = quietly(|| ToolPolicy::load(&facade, &agent.agent_id)).map_err(|error| {
            tracing::error!(
                "the tool policy of the MCP agent {} could not be read: {error}",
                agent.agent_id
            );
            McpError::internal("the MCP agent's tool policy could not be read")
        })?;
        let mut caps = ClientCaps::for_surface(Surface::Mcp);
        if crate::screen::installed() {
            caps = caps.with([caps::SCREEN]);
        }
        // the dev tools (artifact, source, check) for a dev-aide user on a dev instance
        if moqui_core::devtools::dev_aide_user(factory, &caller.user_id) {
            caps = caps.with([caps::DEV]);
        }
        // the presenter in a call, when this node can start and work one (the `present` tool)
        if crate::presenter::controls(factory) {
            caps = caps.with([caps::PRESENT]);
        }
        // a remote member's user, and whether its agent allows writes: one that cannot be told refuses the request, as
        // a policy that cannot be read does
        let member = quietly(|| crate::remote_member::member_writes(&facade, &caller.user_id)).map_err(|error| {
            tracing::error!(
                "whether MCP caller {} is a remote chat member could not be read: {error}",
                caller.user_id
            );
            McpError::internal("whether the caller is a remote chat member could not be read")
        })?;
        Ok(Self {
            factory,
            facade,
            caller,
            user: UserRef {
                user_id: caller.user_id.clone(),
                username: caller.username.clone(),
            },
            agent,
            policy,
            caps,
            turn: None,
            remote_member: member.is_some(),
            writes_allowed: member.unwrap_or(true),
        })
    }

    /// Whether the caller reads only: a read-only OAuth grant, or a remote member whose agent does not allow writes.
    fn reads_only(&self) -> bool {
        self.caller.read_only || !self.writes_allowed
    }

    fn result_cap(&self) -> usize {
        usize::try_from(crate::facade(self.factory).conf().mcp.max_result_bytes).unwrap_or(usize::MAX)
    }
}

/// What a listed tool runs.
#[derive(Clone)]
pub enum Runs {
    /// A tool of the registry, by its own name.
    Tool(Arc<dyn AgentTool>),
    /// An exposed service, through `run_tool`.
    Service(Box<Entry>),
    /// `chat_reply`, a remote member's answer in its turn: no run.
    Reply,
    /// `watch` of an agent outside ([`super::watch`]): no run, and a read.
    Watch,
}

/// One tool of `tools/list`.
#[derive(Clone)]
pub struct Listed {
    /// The MCP name.
    pub name: String,
    pub title: String,
    pub description: String,
    pub schema: Json,
    pub classification: Classification,
    pub runs: Runs,
    pub lock_version: Option<i64>,
    /// The MCP Apps panel of its results (`AgentToolExposure.uiResourceUri`), for a client that renders apps.
    pub ui_resource: Option<String>,
}

impl Listed {
    /// The registry tool the call goes to.
    fn tool(&self) -> Option<Arc<dyn AgentTool>> {
        match &self.runs {
            Runs::Tool(tool) => Some(Arc::clone(tool)),
            Runs::Service(_) => tools::registered()
                .iter()
                .find(|tool| tool.spec().name == RUN_TOOL)
                .cloned(),
            Runs::Reply | Runs::Watch => None,
        }
    }

    /// Whether a call may write, so it needs a run that can wait for an approval.
    fn may_write(&self) -> bool {
        match &self.runs {
            Runs::Tool(tool) => tool.spec().may_pause || !tool.spec().classification.is_read(),
            Runs::Service(entry) => !entry.classification.is_read(),
            Runs::Reply => true,
            Runs::Watch => false,
        }
    }

    /// Whether this call of it may write: `present` only when it presses a button, its other actions read.
    fn may_write_with(&self, arguments: &Json) -> bool {
        self.may_write() && (self.name != PRESENT || crate::tools::present::may_write(arguments))
    }

    /// The arguments of the registry tool: a service's go to `run_tool` by its catalog name, and `screen`'s session is
    /// the server's, not the tool's.
    fn tool_args(&self, arguments: &Json) -> Json {
        match &self.runs {
            Runs::Service(entry) => json!({"name": entry.name, "parameters": arguments}),
            Runs::Tool(tool) if tool.spec().name == SCREEN => {
                let mut args = arguments.clone();
                if let Some(map) = args.as_object_mut() {
                    map.remove(SESSION);
                }
                args
            }
            Runs::Tool(_) | Runs::Reply | Runs::Watch => arguments.clone(),
        }
    }

    /// The tool as `tools/list` names it; with `apps` (a client that renders MCP Apps), its panel in `_meta.ui`.
    pub fn to_json(&self, apps: bool) -> Json {
        let read = self.classification.is_read() && !self.may_write();
        let mut annotations =
            json!({"readOnlyHint": read, "openWorldHint": self.classification == Classification::External});
        if !read {
            annotations["destructiveHint"] = json!(self.classification == Classification::Destructive);
            annotations["idempotentHint"] = json!(false);
        }
        let mut meta = json!({"org.moqui/classification": self.classification.as_str()});
        if let Some(version) = self.lock_version {
            meta["org.moqui/lockVersion"] = json!(version);
        }
        if let Some(uri) = self.ui_resource.as_ref().filter(|_| apps) {
            meta["ui"] = json!({"resourceUri": uri, "visibility": ["model", "app"]});
        }
        let mut tool = Map::new();
        tool.insert("name".to_string(), json!(self.name));
        if !self.title.is_empty() {
            tool.insert("title".to_string(), json!(self.title));
        }
        tool.insert("description".to_string(), json!(self.description));
        tool.insert("inputSchema".to_string(), self.schema.clone());
        tool.insert("annotations".to_string(), annotations);
        tool.insert("_meta".to_string(), meta);
        Json::Object(tool)
    }
}

/// `name` as an MCP tool name: the characters outside `[A-Za-z0-9_.-]` as `_`, at most 128.
pub fn mcp_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect()
}

/// An input schema as MCP takes it: an object schema; none is one that takes no properties.
fn input_schema(schema: &Json) -> Json {
    match schema {
        Json::Object(map) => {
            let mut map = map.clone();
            map.entry("type".to_string()).or_insert_with(|| json!("object"));
            Json::Object(map)
        }
        _ => json!({"type": "object", "additionalProperties": false}),
    }
}

/// `screen`'s schema with its `session`.
fn screen_schema(schema: &Json) -> Json {
    let mut schema = input_schema(schema);
    if let Some(properties) = schema.get_mut("properties").and_then(Json::as_object_mut) {
        properties.insert(
            SESSION.to_string(),
            json!({"type": "string", "description":
                "The session a result named, to go on from that screen; leave it out to start a new one"}),
        );
    }
    schema
}

/// The tools of the caller, sorted by name: what [`list`] answers and [`call`] runs.
pub fn listed(ctx: &Ctx<'_>) -> Vec<Listed> {
    let offered = tools::offered(
        &ctx.caps,
        PromptVariant::Standard,
        &ctx.policy,
        &ctx.agent.role_groups(),
        &[],
    );
    let registry_tool = |name: &str| {
        offered
            .iter()
            .find(|offered| offered.tool.spec().name == name)
            .map(|offered| Arc::clone(&offered.tool))
    };
    let of_tool = |tool: Arc<dyn AgentTool>| {
        let spec = tool.spec().clone();
        Listed {
            name: spec.name.clone(),
            title: spec.title.clone(),
            schema: if spec.name == SCREEN {
                screen_schema(&spec.parameters)
            } else {
                input_schema(&spec.parameters)
            },
            description: spec.description.clone(),
            classification: spec.classification,
            // the record card beside a screen's page, for a client that renders apps
            ui_resource: (spec.name == SCREEN).then(|| super::apps::RECORD_CARD.to_string()),
            runs: Runs::Tool(tool),
            lock_version: None,
        }
    };
    let mut out: Vec<Listed> = READ_TOOLS
        .iter()
        .filter_map(|name| registry_tool(name))
        .map(of_tool)
        .collect();
    // the read tools a component registers for MCP whose capabilities the caller has (the dev tools)
    out.extend(
        offered
            .iter()
            .filter(|offered| {
                let spec = offered.tool.spec();
                spec.mcp && spec.classification.is_read() && !READ_TOOLS.contains(&spec.name.as_str())
            })
            .map(|offered| of_tool(Arc::clone(&offered.tool))),
    );
    if super::watch::offered(ctx) {
        out.push(super::watch::listed());
    }
    // a remote chat member's answer in its turn, for that member alone
    match quietly(|| crate::remote_member::agent_of_member(&ctx.facade, &ctx.user.user_id)) {
        Ok(Some(_)) => out.push(reply_listed()),
        Ok(None) => {}
        Err(error) => tracing::error!(
            "whether MCP caller {} is a remote chat member could not be read: {error}",
            ctx.user.user_id
        ),
    }
    let catalog = Catalog::for_mcp(&ctx.facade, &ctx.caps, &ctx.policy, &ctx.agent.role_groups());
    let services: Vec<&Entry> = catalog
        .entries
        .iter()
        .filter(|entry| entry.allowed && entry.exposure().is_some() && entry.user_may_run())
        .collect();
    let max = usize::try_from(crate::facade(ctx.factory).conf().mcp.max_direct_tools).unwrap_or(usize::MAX);
    if services.len() > max {
        out.extend(LAZY_TOOLS.iter().filter_map(|name| registry_tool(name)).map(of_tool));
    } else {
        for entry in services {
            let name = mcp_name(&entry.name);
            if out.iter().any(|listed| listed.name == name) {
                tracing::error!(
                    "the exposed tool {} is left out of the MCP tools: its MCP name {name} is taken",
                    entry.name
                );
                continue;
            }
            let schema = match quietly(|| entry.schema(&ctx.facade)) {
                Ok(schema) => schema,
                Err(error) => {
                    tracing::error!(
                        "the exposed tool {} is left out of the MCP tools: its schema: {error}",
                        entry.name
                    );
                    continue;
                }
            };
            let mut description = if entry.description.is_empty() {
                entry.title.clone()
            } else {
                entry.description.clone()
            };
            if description.is_empty() {
                description = format!("Runs {} as the user.", entry.service_name().unwrap_or(&entry.name));
            }
            if waits(entry, ctx.remote_member) {
                description.push_str(" It waits for the user's approval in Moqui before it changes anything.");
            } else if !entry.classification.is_read() {
                description.push_str(" It runs at once, and Moqui audits it.");
            }
            out.push(Listed {
                name,
                title: entry.title.clone(),
                description,
                schema: input_schema(&schema),
                classification: entry.classification,
                lock_version: entry.exposure().map(|exposure| exposure.lock_version),
                // a panel goes with a read: its Refresh calls the tool again
                ui_resource: entry
                    .exposure()
                    .and_then(|exposure| exposure.ui_resource_uri.clone())
                    .filter(|_| entry.classification.is_read()),
                runs: Runs::Service(Box::new(entry.clone())),
            });
        }
    }
    // the tools of a screen are run by it on the page `screen` answered, so it is there wherever `screen` is
    let has = |name: &str| out.iter().any(|listed| listed.name == name);
    if has(SCREEN) && !has(RUN_TOOL) {
        out.extend(registry_tool(RUN_TOOL).map(of_tool));
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    out
}

/// `chat_reply` as listed.
fn reply_listed() -> Listed {
    Listed {
        name: CHAT_REPLY.to_string(),
        title: "Reply in the chat room".to_string(),
        description: "Post your answer in the chat room of the turn you were woken for, as your chat user: plain text \
            (blank lines part paragraphs), in the turn's thread unless threadRootEventSeq names another message of the \
            room. A turn takes a few replies; the last closes it. Read the room first with chat_get_timeline."
            .to_string(),
        schema: json!({"type": "object", "additionalProperties": false, "required": ["turn", "text"], "properties": {
            "turn": {"type": "string", "description": "The turn token your wake gave you"},
            "text": {"type": "string", "description": "Your reply, plain text"},
            "threadRootEventSeq": {"type": "integer",
                "description": "Post in the thread of this message of the room instead of the turn's"}}}),
        classification: Classification::Write,
        runs: Runs::Reply,
        lock_version: None,
        ui_resource: None,
    }
}

/// `tools/list`: every tool in one page, private to the caller, fresh for the conf's `tools-ttl-ms`.
///
/// # Errors
///
/// A cursor this server did not make, or no MCP agent.
pub fn list(
    factory: &Arc<ExecutionContextFactory>,
    caller: &Caller,
    params: &Json,
    meta: &Meta,
) -> Result<Json, McpError> {
    if params
        .get("cursor")
        .is_some_and(|cursor| !cursor.is_null() && cursor.as_str() != Some(""))
    {
        return Err(McpError::invalid_params(
            "this server answers tools/list in one page, so the cursor is not one it made",
        ));
    }
    count_hit("tools/list")?;
    let ctx = Ctx::new(factory, caller)?;
    // a read-only OAuth grant sees no tool that may change data, nor does a remote member whose agent does not allow
    // writes, but for its own chat_reply and screen to read with
    let tools: Vec<Json> = cached(&ctx)
        .iter()
        .filter(|listed| !ctx.reads_only() || read_only_may_list(listed) || member_reads_with(&ctx, listed))
        .map(|listed| listed.to_json(meta.mcp_apps()))
        .collect();
    Ok(json!({"resultType": "complete", "tools": tools,
        "ttlMs": crate::facade(factory).conf().mcp.tools_ttl_ms, "cacheScope": "private"}))
}

/// [`listed`] for the caller, from the factory's cache while it is fresh ([`super::lists::cached`]): by the user alone,
/// a read-only grant's filter run after it. What a call runs is checked again as it runs.
fn cached(ctx: &Ctx<'_>) -> Arc<[Listed]> {
    let ttl = Duration::from_millis(crate::facade(ctx.factory).conf().mcp.tools_ttl_ms);
    super::lists::cached(ctx.factory, &ctx.user.user_id, ttl, || listed(ctx))
}

/// A wait of a call, which ends early once its client or the server is gone.
pub type Waiter = Box<dyn FnOnce(crate::a2a::Stop<'_>) -> Json + Send>;

/// What a call answers.
pub enum Called {
    Now(Json),
    /// The answer comes after a wait, on a thread of the host's own.
    Wait(Waiter),
}

/// What a panel's tool answered, as JSON for its panel (`structuredContent`): the text when it is a JSON object within
/// the result cap (a service tool's `{ok, tool, result}`), else none and the panel reads the text.
///
/// `screen`'s is its page for the record card: the title, the path and parameters, the page's URL on this server and
/// the screen as text (`fitted`, as the model read it, cut to the result cap).
fn structured(ctx: &Ctx<'_>, name: &str, result: &tools::ToolResult, fitted: &str) -> Option<Json> {
    if name == SCREEN {
        let data = result.data.as_ref()?;
        let path = data.get("path").and_then(Json::as_str).unwrap_or_default();
        // a page of this server: a path from its root (never `//host` or a relative one), each segment encoded
        let mut url = format!(
            "{}/{}",
            ctx.caller.base_url.trim_end_matches('/'),
            super::resources::encode_path(path)
        );
        if let Some(parameters) = data
            .get("parameters")
            .and_then(Json::as_object)
            .filter(|map| !map.is_empty())
        {
            let query: Vec<String> = parameters
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{}={}",
                        super::resources::encode(key),
                        super::resources::encode(value.as_str().unwrap_or_default())
                    )
                })
                .collect();
            url.push('?');
            url.push_str(&query.join("&"));
        }
        let from_root = path.starts_with('/') && !path.starts_with("//") && !path.split('/').any(|part| part == "..");
        let url = from_root.then_some(url);
        return Some(json!({"ok": data.get("ok"), "title": data.get("title"), "path": path,
            "parameters": data.get("parameters"), "url": url, "text": fitted}));
    }
    if result.text.len() > ctx.result_cap() {
        return None;
    }
    let mut answer = serde_json::from_str::<Json>(&result.text)
        .ok()
        .filter(Json::is_object)?;
    // the name the panel calls it again by: the MCP name, not the catalog's
    answer["tool"] = json!(name);
    Some(answer)
}

/// A `CallToolResult` of text.
pub fn tool_result(text: &str, is_error: bool) -> Json {
    json!({"resultType": "complete", "content": [{"type": "text", "text": text}], "isError": is_error})
}

/// Count a request against the caller's AT_LLM tarpit (`mcp:tools/call`, `mcp:tools/list`): by the method, never by a
/// tool name the caller chose, so a caller who changes the name has no fresh count each time (SEC-AI-99).
pub(crate) fn count_hit(name: &str) -> Result<(), McpError> {
    let artifact = format!("mcp:{name}");
    let counted = ExecutionContext::with_current(|ec| {
        let pushed = ec.push_checked("AT_LLM", &artifact, "view", Authz::NotRequired, Tarpit::Count, None);
        if pushed.is_ok() {
            let _ = ec.pop();
        }
        pushed
    })
    .unwrap_or(Ok(()));
    match counted {
        Ok(()) => Ok(()),
        Err(error) if ErrorKind::of(&error) == ErrorKind::Tarpit => {
            let seconds = error.retry_after().unwrap_or(60);
            Err(
                McpError::new(429, code::TOO_MANY, "too many tool calls; try again later")
                    .data(json!({"retryAfterSeconds": seconds}))
                    .header("retry-after", seconds.to_string()),
            )
        }
        Err(error) => {
            tracing::error!("the MCP call of {name} could not be counted: {error}");
            Err(McpError::internal("the call could not be counted"))
        }
    }
}

/// `tools/call`: a read now; a write as a run that waits for its owner (MRTR); a retry with its `requestState`.
///
/// # Errors
///
/// A JSON-RPC error: no such tool, bad parameters or state, a client that cannot open the approval link, the tarpit.
pub fn call(
    factory: &Arc<ExecutionContextFactory>,
    caller: &Caller,
    params: &Json,
    meta: &Meta,
) -> Result<Called, McpError> {
    let name = params
        .get("name")
        .and_then(Json::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| McpError::invalid_params("tools/call needs the name of a tool"))?;
    let arguments = match params.get("arguments") {
        None | Some(Json::Null) => json!({}),
        Some(arguments @ Json::Object(_)) => arguments.clone(),
        Some(_) => return Err(McpError::invalid_params("arguments must be an object")),
    };
    // counted before anything is built, every name under the method's one count
    count_hit("tools/call")?;
    let mut ctx = Ctx::new(factory, caller)?;
    let list = cached(&ctx);
    let Some(listed) = list.iter().find(|listed| listed.name == name).cloned() else {
        return Err(McpError::invalid_params(format!("Unknown tool: {name}")));
    };
    if caller.read_only && !read_only_may_call(&ctx, &listed, &arguments) {
        return Err(McpError::invalid_params(format!(
            "{name} may change data, and this connection was granted read-only access; connect again with \"Ask \
             before changes\" to use it"
        )));
    }
    if !ctx.writes_allowed && !member_reads_with(&ctx, &listed) && !read_only_may_call(&ctx, &listed, &arguments) {
        return Err(McpError::invalid_params(format!(
            "{name} may change data, and this agent's writes are not turned on; an administrator turns them on in \
             the agent's Remote member settings (Allow writes)"
        )));
    }
    // a present press runs the screen tool: never for a caller the policy, role group or host does not offer it
    if listed.name == PRESENT && crate::tools::present::may_write(&arguments) && !list.iter().any(|l| l.name == SCREEN)
    {
        return Ok(Called::Now(tool_result(
            "present presses a button through the screen tool, which this MCP client is not offered, so nothing was \
             pressed.",
            true,
        )));
    }
    // a first call in a remote member's turn: the token must open a live turn of the caller's (a retry goes on with the
    // turn its first call had, kept on its conversation). With no token, a remote member's call is bound to its newest
    // live turn when all its live turns are in one room and thread (a client whose model cannot set _meta, as a
    // routine's); when they are in more than one, a write must name one, since its card goes to that turn's room
    let first = matches!(params.get("requestState"), None | Some(Json::Null));
    if first {
        match params.get("_meta").and_then(|meta| meta.get(META_TURN)) {
            None | Some(Json::Null) => {
                let live = quietly(|| crate::remote_member::member_live_turns(&ctx.facade, &ctx.user.user_id))
                    .map_err(|error| {
                        tracing::error!(
                            "the turns of MCP caller {} could not be read: {error}",
                            ctx.user.user_id
                        );
                        McpError::internal("the caller's turns could not be read")
                    })?;
                if let Some(mut turns) = live.filter(|turns| !turns.is_empty()) {
                    let one_thread = turns
                        .iter()
                        .all(|turn| turn.room_id == turns[0].room_id && turn.thread_root == turns[0].thread_root);
                    if one_thread {
                        ctx.turn = turns.pop();
                    } else if !matches!(listed.runs, Runs::Reply) && listed.may_write_with(&arguments) {
                        return Err(McpError::invalid_params(format!(
                            "you have {} open turns, in more than one chat room or thread: name the one this call is \
                             for with _meta {META_TURN} (the turn token of its wake), so its approval goes to that room",
                            turns.len()
                        )));
                    }
                }
            }
            Some(Json::String(token)) => {
                let turn = crate::remote_member::open_turn(&ctx.facade, token, &ctx.user.user_id)
                    .map_err(|why| McpError::invalid_params(format!("_meta {META_TURN}: {why}")))?;
                ctx.turn = Some(turn);
            }
            Some(_) => {
                return Err(McpError::invalid_params(format!(
                    "_meta {META_TURN} is the turn token of your wake"
                )))
            }
        }
    }
    let digest = state::digest(name, &arguments);
    let origin = ExecutionContext::with_current(|ec| {
        let before = ec.agent_origin();
        ec.set_agent_origin(Some(AgentOrigin {
            mesh_session: None,
            floor_scope: None,
            agent_id: ctx.agent.agent_id.clone(),
            run_id: None,
            withheld: None,
        }));
        before
    })
    .flatten();
    // put back as it was however the call ends, a panic too
    let restore = super::resources::RestoreOrigin(Some(origin));
    let called = match params.get("requestState") {
        _ if matches!(listed.runs, Runs::Reply) => Ok(Called::Now(
            match crate::remote_member::reply(ctx.factory, &ctx.facade, &ctx.user.user_id, &arguments) {
                Ok(text) => tool_result(&text, false),
                Err(why) => tool_result(&why, true),
            },
        )),
        _ if matches!(listed.runs, Runs::Watch) => Ok(super::watch::call(&ctx, &arguments)),
        Some(Json::String(text)) => retry(
            &ctx,
            &listed,
            &arguments,
            text,
            params.get("inputResponses"),
            &digest,
            meta,
        ),
        Some(Json::Null) | None => fresh(&ctx, &listed, &arguments, &digest, meta),
        Some(_) => Err(McpError::invalid_params(
            "requestState must be the string the server gave",
        )),
    };
    drop(restore);
    called
}

/// A first call.
fn fresh(ctx: &Ctx<'_>, listed: &Listed, arguments: &Json, digest: &str, meta: &Meta) -> Result<Called, McpError> {
    let tool = listed
        .tool()
        .ok_or_else(|| McpError::internal("the tool is not registered on this server"))?;
    if !listed.may_write_with(arguments) {
        let structure = (meta.mcp_apps() && listed.ui_resource.is_some()).then_some(listed.name.as_str());
        return Ok(Called::Now(direct(
            ctx,
            tool.as_ref(),
            &listed.tool_args(arguments),
            structure,
        )));
    }
    // a write is approved by its owner through a link: a client that cannot show one cannot make it (one in a remote
    // member's turn is approved by a card in the room instead)
    if ctx.turn.is_none() && !meta.url_elicitation() && writes(ctx, listed, arguments) {
        return Err(missing_url_elicitation());
    }
    let key = match state::keys(ctx.factory) {
        Ok(mut keys) => keys.swap_remove(0),
        Err(error) => {
            tracing::error!("an MCP write was refused: {error}");
            return Ok(Called::Now(tool_result(
                "Writes are not available on this MCP server (it has no key for approvals), so nothing was changed.",
                true,
            )));
        }
    };
    let session = match arguments.get(SESSION) {
        Some(Json::String(id)) if listed.name == SCREEN && !id.trim().is_empty() => Some(id.trim().to_string()),
        _ => None,
    };
    let call_run = match CallRun::start(ctx, listed, tool.as_ref(), arguments, session.as_deref(), meta)? {
        Ok(call_run) => call_run,
        Err(busy) => return Ok(Called::Now(tool_result(&busy, true))),
    };
    let outcome = call_run.invoke(ctx, tool.as_ref(), &listed.tool_args(arguments), None);
    call_run.finish(ctx, listed, outcome, digest, &key, meta, false)
}

/// Whether a read-only OAuth grant sees `listed`: a tool that cannot write, and `run_tool`, the lazy way to the read
/// services past `max-direct-tools`, which refuses a write by name ([`read_only_may_call`]).
fn read_only_may_list(listed: &Listed) -> bool {
    !listed.may_write() || listed.name == RUN_TOOL
}

/// Whether a read-only OAuth grant may make the call: a tool that cannot write, or `run_tool` naming a read service.
fn read_only_may_call(ctx: &Ctx<'_>, listed: &Listed, arguments: &Json) -> bool {
    if !listed.may_write() {
        return true;
    }
    if listed.name != RUN_TOOL {
        return false;
    }
    named_entry(ctx, arguments).as_ref().is_some_and(entry_reads)
}

/// The catalog entry a call of `run_tool` names: a tool of the page its `screen` is, or a service of the MCP catalog.
fn named_entry(ctx: &Ctx<'_>, arguments: &Json) -> Option<Entry> {
    let text = |key: &str| {
        arguments
            .get(key)
            .and_then(Json::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let (name, screen) = (text("name"), text("screen"));
    let roles = ctx.agent.role_groups();
    let mut catalog = Catalog::for_mcp(&ctx.facade, &ctx.caps, &ctx.policy, &roles);
    if !screen.is_empty() {
        catalog = catalog
            .with_page(ctx.factory, screen, &[name.to_string()], &ctx.policy, &roles)
            .ok()?;
    }
    catalog.get(name).cloned()
}

/// Whether a catalog entry only reads, as [`Listed::may_write`] judges a tool: a read service, or an add-on tool that is a
/// read and never pauses (`save_skill`, a READ that waits for its user, may not run under a read-only grant).
pub(super) fn entry_reads(entry: &Entry) -> bool {
    entry.classification.is_read()
        && match &entry.target {
            tools::catalog::Target::AddOn(tool) => !tool.spec().may_pause && tool.spec().classification.is_read(),
            tools::catalog::Target::Service(_) | tools::catalog::Target::ScreenTool(_) => true,
        }
}

/// Whether the call is a write known before it runs that waits for its approval: a write service, or `run_tool` naming
/// one, whose exposure's MCP approval mode is not policy (a `screen` press is known only once the screen holds it).
fn writes(ctx: &Ctx<'_>, listed: &Listed, arguments: &Json) -> bool {
    match &listed.runs {
        Runs::Service(entry) => waits(entry, ctx.remote_member),
        Runs::Tool(tool) if tool.spec().name == RUN_TOOL => {
            named_entry(ctx, arguments).is_some_and(|entry| waits(&entry, ctx.remote_member))
        }
        Runs::Tool(_) | Runs::Reply | Runs::Watch => false,
    }
}

/// The tools a remote member whose agent does not allow writes has beside a read-only grant's: its own `chat_reply`,
/// and `screen` to read with (its presses that would save are refused, [`approvals`]). Never for a read-only OAuth
/// grant, which has neither.
fn member_reads_with(ctx: &Ctx<'_>, listed: &Listed) -> bool {
    ctx.remote_member && !ctx.caller.read_only && (matches!(listed.runs, Runs::Reply) || listed.name == SCREEN)
}

/// Whether a call of the catalog entry is a write that waits for its approval: every write of a remote member's
/// (`remote_member`), whose writes never run at once.
fn waits(entry: &Entry, remote_member: bool) -> bool {
    !entry.classification.is_read()
        && (remote_member
            || entry
                .exposure()
                .is_none_or(|exposure| exposure.mcp_approval != tools::ApprovalMode::Policy))
}

/// The error of a write for a client that does not take URL elicitations.
fn missing_url_elicitation() -> McpError {
    McpError::new(
        400,
        code::MISSING_CLIENT_CAPABILITY,
        "a write waits for its user's approval in Moqui, through a link the client shows (a URL elicitation), and \
         this client does not take them",
    )
    .data(json!({"requiredCapabilities": {"elicitation": {"url": {}}}}))
}

/// A read with no run: fenced as a READ, as the caller.
fn direct(ctx: &Ctx<'_>, tool: &dyn AgentTool, args: &Json, structure: Option<&str>) -> Json {
    let tool_call_id = format!("mcp-{}", state::nonce().unwrap_or_default());
    let mut sink = EventSink::new(ctx.factory, &ctx.facade, "", &ctx.user.user_id).detached();
    let mut budget = Budget::default();
    let cancel = CancelToken::new();
    let reference = ToolCallRef {
        tool_call_id: tool_call_id.clone(),
        provider_call_id: tool_call_id.clone(),
        name: tool.spec().name.clone(),
        classification: tool.spec().classification,
    };
    let spill = Spill {
        result_cap: ctx.result_cap(),
        list_limit: 0,
        run_id: None,
        tool_call_id: &tool_call_id,
    };
    let turn = TurnContext {
        run: None,
        user: &ctx.user,
        agent: &ctx.agent,
        surface: Surface::Mcp,
        caps: &ctx.caps,
        budget: &mut budget,
        cancel: &cancel,
        events: &mut sink,
        screen: None,
        approvals: approvals(ctx, tool, false),
        spill,
        call: &reference,
    };
    let outcome = step::invoke(tool, turn, args.clone(), None);
    let fit = |text: &str| {
        Spill {
            result_cap: ctx.result_cap(),
            list_limit: 0,
            run_id: None,
            tool_call_id: &tool_call_id,
        }
        .fit(text)
    };
    match outcome {
        ToolOutcome::Done(result) => {
            let mut answer = tool_result(&(fit(&result.text) + &unsent(&result.images)), false);
            if let Some(structured) = structure.and_then(|name| structured(ctx, name, &result, &fit(&result.text))) {
                answer["structuredContent"] = structured;
            }
            answer
        }
        ToolOutcome::Failed(text) => tool_result(&fit(&text), true),
        ToolOutcome::Pause(_) => tool_result(
            "This call needs an answer the MCP server cannot ask for, so it did not run.",
            true,
        ),
    }
}

/// The line that names the images of a result, which this server does not send yet.
fn unsent(images: &[crate::images::ToolImage]) -> String {
    use crate::images::ToolImage::{Made, Stored, Taken};
    images
        .iter()
        .map(|image| match image {
            Stored(image) => &image.name,
            Taken { name, .. } | Made { name, .. } => name,
        })
        .map(|name| format!("\n[image {name}, not shown]"))
        .collect()
}

/// How the writes of a call of `tool` are approved: by link (`can_ask`), its policy rule for a write of it (a READ
/// tool's held writes are judged as a WRITE), the conf's time to live.
fn approvals(ctx: &Ctx<'_>, tool: &dyn AgentTool, can_ask: bool) -> Approvals<'static> {
    let spec = tool.spec();
    let mut rule = if spec.classification.is_read() {
        ctx.policy.rule_as(&spec.name, Classification::Write)
    } else {
        ctx.policy.rule_for(spec)
    };
    // a remote member whose agent does not allow writes asks for none: a screen press that would save is refused
    // before any approval or card is made, as is any other tool's write that got past the list
    if !ctx.writes_allowed {
        rule.offered = false;
    }
    Approvals::new(rule.mode, can_ask)
        .with_write_rule(rule)
        .with_ttl_minutes(crate::facade(ctx.factory).conf().limits.approval_ttl_minutes)
}

/// The run of a call that may write, held by this node while the call works.
struct CallRun {
    run: RunRef,
    tool_call_id: String,
    local: Arc<run::LocalRun>,
}

impl Drop for CallRun {
    fn drop(&mut self) {
        self.local.busy.store(false, Ordering::SeqCst);
    }
}

/// A screen session that is busy with another call.
type Busy = String;

impl CallRun {
    /// A run of the call: in the conversation `session` names (the caller's, on the `mcp` surface), else a new one;
    /// Working, with this node's lease, its one tool call running and the messages the owner reads in the drawer.
    ///
    /// # Errors
    ///
    /// A session that is not the caller's, or rows that cannot be written; `Ok(Err(why))` when the session is busy.
    fn start(
        ctx: &Ctx<'_>,
        listed: &Listed,
        tool: &dyn AgentTool,
        arguments: &Json,
        session: Option<&str>,
        meta: &Meta,
    ) -> Result<Result<Self, Busy>, McpError> {
        let facade = &ctx.facade;
        let engine = run::engine(ctx.factory);
        let node = engine.node().to_string();
        let lease = run::lease::lease_millis(ctx.factory);
        let now = moqui_core::cluster::db_now(facade);
        let spec = tool.spec();
        let started = quietly(|| {
            in_tx(
                facade,
                || -> Result<Result<(String, String, String), Busy>, moqui_lib::error::Error> {
                    let conversation_id = match session {
                        Some(id) => {
                            let row = facade
                                .find(run::CONVERSATION)?
                                .eq("conversationId", Value::string(id))
                                .for_update(true)
                                .disable_authz()
                                .one()?
                                .filter(|row| {
                                    text_of(row, "userId").as_deref() == Some(ctx.user.user_id.as_str())
                                        && text_of(row, "surfaceEnumId").as_deref() == Some(Surface::Mcp.enum_id())
                                });
                            let Some(row) = row else {
                                return Ok(Err(format!(
                                    "There is no screen session {id} of yours; leave session out to start a new one."
                                )));
                            };
                            if let Some(active) = text_of(&row, "activeRunId") {
                                match run::load_run(facade, &active)? {
                                    Some(other) if !other.state.is_terminal() => {
                                        return Ok(Err(format!(
                                            "Screen session {id} is busy: another call runs in it or waits for its \
                                         approval. Wait for it, or leave session out to start a new one."
                                        )))
                                    }
                                    _ => run::clear_active(facade, id, &active)?,
                                }
                            }
                            // the session's room is this call's turn's, or none: a turn it had before does not carry
                            // over to a call made outside it (after the busy check, so a waiting card keeps its room)
                            let tie = match &ctx.turn {
                                Some(turn) => Some(turn_fields(Some(turn))),
                                None if text_of(&row, "remoteTurnId").is_some() => Some(turn_fields(None)),
                                None => None,
                            };
                            if let Some(fields) = tie {
                                facade
                                    .find(run::CONVERSATION)?
                                    .eq("conversationId", Value::string(id))
                                    .disable_authz()
                                    .update_all(fields)?;
                            }
                            id.to_string()
                        }
                        None => {
                            let mut row = facade.make_value(run::CONVERSATION)?;
                            row.set_sequenced_id_primary(facade)?;
                            row.set("userId", Value::string(&ctx.user.user_id));
                            row.set("agentId", Value::string(&ctx.agent.agent_id));
                            row.set("surfaceEnumId", Value::string(Surface::Mcp.enum_id()));
                            row.set("statusId", Value::string("AgcActive"));
                            row.set("title", Value::string(format!("MCP: {}", listed.name)));
                            row.set("lastMessageSeq", Value::I64(0));
                            row.set("createdDate", run::stamp(now));
                            if ctx.turn.is_some() {
                                for (field, value) in turn_fields(ctx.turn.as_ref()) {
                                    row.set(&field, value);
                                }
                            }
                            row.create(facade)?;
                            text_of(&row, "conversationId").unwrap_or_default()
                        }
                    };
                    let mut row = facade.make_value(run::RUN)?;
                    row.set_sequenced_id_primary(facade)?;
                    let run_id = text_of(&row, "agentRunId").unwrap_or_default();
                    for (field, value) in [
                        ("conversationId", Value::string(&conversation_id)),
                        ("agentId", Value::string(&ctx.agent.agent_id)),
                        ("userId", Value::string(&ctx.user.user_id)),
                        ("surfaceEnumId", Value::string(Surface::Mcp.enum_id())),
                        ("capsText", Value::string(ctx.caps.to_text())),
                        // who calls, as others at a page it edits are told (`moqui_collab::agents`)
                        ("triggerRef", Value::string(format!("{CLIENT}{}", meta.client_name()))),
                        ("statusId", Value::string(RunState::Submitted.status_id())),
                        ("attempt", Value::I64(1)),
                        ("cancelRequested", Value::string("N")),
                        ("lastEventSeq", Value::I64(0)),
                        ("stepCount", Value::I64(1)),
                        ("toolCallCount", Value::I64(1)),
                        ("submittedDate", run::stamp(now)),
                        ("leaseOwner", Value::string(&node)),
                        ("leaseExpireDate", run::stamp(now.saturating_add(lease))),
                        ("leaseGeneration", Value::I64(1)),
                    ] {
                        row.set(field, value);
                    }
                    row.create(facade)?;
                    if !run::take_active(facade, &conversation_id, &run_id)? {
                        return Err(moqui_lib::error::Error::new("the conversation was taken meanwhile"));
                    }
                    let mut call = facade.make_value(run::TOOL_CALL)?;
                    call.set_sequenced_id_primary(facade)?;
                    let tool_call_id = text_of(&call, "toolCallId").unwrap_or_default();
                    let args = listed.tool_args(arguments);
                    for (field, value) in [
                        ("providerCallId", Value::string(format!("mcp-{tool_call_id}"))),
                        ("agentRunId", Value::string(&run_id)),
                        ("stepSeq", Value::I64(1)),
                        ("toolName", Value::string(&spec.name)),
                        ("classificationEnumId", Value::string(spec.classification.enum_id())),
                        ("argumentsJson", Value::string(args.to_string())),
                        ("argumentsHash", Value::string(moqui_lib::json::canonical_sha256(&args))),
                        ("statusId", Value::string("AgtcRunning")),
                        ("startedDate", run::stamp(now)),
                        ("surfaceEnumId", Value::string(Surface::Mcp.enum_id())),
                        ("userId", Value::string(&ctx.user.user_id)),
                    ] {
                        call.set(field, value);
                    }
                    call.create(facade)?;
                    step::append_message(
                        facade,
                        &conversation_id,
                        Some(&run_id),
                        "user",
                        Some(&ctx.user.user_id),
                        None,
                        &[Part::text(&format!(
                            "{} called {} over MCP.",
                            meta.client_name(),
                            listed.name
                        ))],
                        None,
                        None,
                    )?;
                    step::append_message(
                        facade,
                        &conversation_id,
                        Some(&run_id),
                        "assistant",
                        None,
                        None,
                        &[Part {
                            kind: "AgpkToolCall",
                            data: Some(
                                json!({"id": format!("mcp-{tool_call_id}"), "name": spec.name, "arguments": args}),
                            ),
                            tool_call_id: Some(tool_call_id.clone()),
                            ..Part::default()
                        }],
                        None,
                        None,
                    )?;
                    Ok(Ok((conversation_id, run_id, tool_call_id)))
                },
            )
        });
        let (conversation_id, run_id, tool_call_id) = match started {
            Ok(Ok(ids)) => ids,
            Ok(Err(busy)) => return Ok(Err(busy)),
            Err(error) => {
                tracing::error!("the run of an MCP call of {} could not be made: {error}", listed.name);
                return Err(McpError::internal("the call could not be started"));
            }
        };
        let local = engine.claimed(&run_id, 1);
        local.busy.store(true, Ordering::SeqCst);
        let call_run = Self {
            run: RunRef {
                run_id: run_id.clone(),
                conversation_id,
                step_seq: 1,
            },
            tool_call_id,
            local,
        };
        let mut sink = EventSink::new(ctx.factory, facade, &run_id, &ctx.user.user_id);
        sink.hold_at(Some(1));
        if let Err(error) =
            quietly(|| run::transition(facade, &mut sink, &run_id, RunState::Working, &Change::default()))
        {
            tracing::error!("the run {run_id} of an MCP call could not start: {error}");
            engine.forget(&run_id);
            return Err(McpError::internal("the call could not be started"));
        }
        Ok(Ok(call_run))
    }

    /// Call (or resume, with `input`) the tool in the run, as the caller.
    fn invoke(&self, ctx: &Ctx<'_>, tool: &dyn AgentTool, args: &Json, input: Option<&ToolInput>) -> ToolOutcome {
        let mut sink = EventSink::new(ctx.factory, &ctx.facade, &self.run.run_id, &ctx.user.user_id);
        sink.hold_at(self.local.generation());
        let mut budget = Budget::default();
        let mut screen =
            matches!(tool.spec().name.as_str(), SCREEN | PRESENT).then(|| ScreenHandle::new(&self.run.conversation_id));
        let reference = ToolCallRef {
            tool_call_id: self.tool_call_id.clone(),
            provider_call_id: format!("mcp-{}", self.tool_call_id),
            name: tool.spec().name.clone(),
            classification: tool.spec().classification,
        };
        ExecutionContext::with_current(|ec| {
            ec.set_agent_origin(Some(AgentOrigin {
                mesh_session: None,
                floor_scope: None,
                agent_id: ctx.agent.agent_id.clone(),
                run_id: Some(self.run.run_id.clone()),
                withheld: None,
            }));
        });
        let turn = TurnContext {
            run: Some(&self.run),
            user: &ctx.user,
            agent: &ctx.agent,
            surface: Surface::Mcp,
            caps: &ctx.caps,
            budget: &mut budget,
            cancel: &self.local.cancel,
            events: &mut sink,
            screen: screen.as_mut(),
            approvals: approvals(ctx, tool, true),
            spill: Spill {
                result_cap: ctx.result_cap(),
                list_limit: 0,
                run_id: None,
                tool_call_id: &self.tool_call_id,
            },
            call: &reference,
        };
        let outcome = step::invoke(tool, turn, args.clone(), input);
        sink.flush_logged();
        outcome
    }

    /// What the call came to: a result ends the run with it stored; an approval pauses the run and answers
    /// `input_required`.
    #[allow(clippy::too_many_arguments)]
    fn finish(
        self,
        ctx: &Ctx<'_>,
        listed: &Listed,
        outcome: ToolOutcome,
        digest: &str,
        key: &[u8],
        meta: &Meta,
        retried: bool,
    ) -> Result<Called, McpError> {
        let fit = |text: &str| {
            Spill {
                result_cap: ctx.result_cap(),
                list_limit: 0,
                run_id: None,
                tool_call_id: &self.tool_call_id,
            }
            .fit(text)
        };
        let session_note = |text: String| {
            if listed.name == SCREEN {
                format!(
                    "{text}\nsession: {} (pass it as session to go on from this screen)",
                    self.run.conversation_id
                )
            } else {
                text
            }
        };
        match outcome {
            ToolOutcome::Done(result) => {
                // a client keeps a context of its own, so each go to a screen with tools has them whole
                let told = result.told.as_ref().map(|told| format!("\n{}", told.text));
                let text = session_note(fit(&result.text)) + &unsent(&result.images) + &told.unwrap_or_default();
                let mut answer = tool_result(&text, false);
                if meta.mcp_apps() && listed.ui_resource.is_some() {
                    if let Some(structured) = structured(ctx, &listed.name, &result, &fit(&result.text)) {
                        answer["structuredContent"] = structured;
                    }
                }
                if listed.name == SCREEN {
                    answer["_meta"] = json!({"org.moqui/session": self.run.conversation_id});
                }
                self.end(ctx, &text, false, &answer)?;
                Ok(Called::Now(answer))
            }
            ToolOutcome::Failed(text) => {
                let text = session_note(fit(&text));
                let answer = tool_result(&text, true);
                self.end(ctx, &text, true, &answer)?;
                Ok(Called::Now(answer))
            }
            ToolOutcome::Pause(pause) if pause.kind == tools::PauseKind::Approval => {
                let view = quietly(|| approval::load(&ctx.facade, &pause.reference)).ok().flatten();
                let Some(view) = view else {
                    self.cancel(ctx, "the approval could not be read");
                    return Err(McpError::internal("the approval could not be read"));
                };
                // a call in a remote member's turn is decided by its card in the room: no link
                let turn_room = turn_room(ctx, &self.run.conversation_id, &self.run.run_id, retried);
                if turn_room.is_none() && !meta.url_elicitation() {
                    self.cancel(ctx, "the MCP client takes no URL elicitations");
                    return Err(missing_url_elicitation());
                }
                self.pause(ctx, pause)?;
                let mut answer = input_required(ctx, &view, listed, digest, key, turn_room.is_none())?;
                if let Some((room_id, thread_root)) = turn_room {
                    let approval = &mut answer["_meta"]["org.moqui/approval"];
                    approval["chatRoomId"] = json!(room_id);
                    approval["threadRootEventSeq"] = json!(thread_root);
                    approval["message"] = json!(
                        "This waits for a person in the chat room to approve its card. Call again with the same \
                         arguments and this requestState: the call goes on once it is decided."
                    );
                }
                Ok(Called::Now(answer))
            }
            ToolOutcome::Pause(_) => {
                self.cancel(ctx, "the tool asked for input the MCP server cannot ask for");
                Ok(Called::Now(tool_result(
                    "This call needs an answer the MCP server cannot ask for, so it did not run.",
                    true,
                )))
            }
        }
    }

    /// The call ended: its result on the tool call and in the conversation, and the run Completed with `answer`.
    fn end(&self, ctx: &Ctx<'_>, text: &str, is_error: bool, answer: &Json) -> Result<(), McpError> {
        let facade = &ctx.facade;
        let mut sink = EventSink::new(ctx.factory, facade, &self.run.run_id, &ctx.user.user_id);
        sink.hold_at(self.local.generation());
        let holder = sink.holder().clone();
        let status = if is_error { "AgtcFailed" } else { "AgtcDone" };
        let ended = quietly(|| {
            in_tx(facade, || {
                run::held(facade, &self.run.run_id, &holder, run::Hold::Lease)?;
                facade
                    .find(run::TOOL_CALL)?
                    .eq("toolCallId", Value::string(&self.tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([
                        ("statusId".to_string(), Value::string(status)),
                        ("endedDate".to_string(), run::stamp(run::now_millis())),
                        (
                            "resultSummary".to_string(),
                            Value::string(text.chars().take(4000).collect::<String>()),
                        ),
                    ])?;
                step::append_message(
                    facade,
                    &self.run.conversation_id,
                    Some(&self.run.run_id),
                    "tool",
                    None,
                    None,
                    &[Part {
                        kind: "AgpkToolResult",
                        text: Some(text.to_string()),
                        tool_call_id: Some(self.tool_call_id.clone()),
                        metadata: Some(json!({"providerCallId": format!("mcp-{}", self.tool_call_id),
                            "isError": is_error})),
                        ..Part::default()
                    }],
                    None,
                    None,
                )?;
                sink.emit(
                    "tool.result",
                    json!({"toolCallId": self.tool_call_id, "status": if is_error { "failed" } else { "done" },
                        "isError": is_error, "text": text.chars().take(2000).collect::<String>()}),
                );
                let mut stored = answer.clone();
                if let Some(map) = stored.as_object_mut() {
                    map.remove("_meta");
                }
                run::transition(
                    facade,
                    &mut sink,
                    &self.run.run_id,
                    RunState::Completed,
                    &Change {
                        result: Some(json!({"mcp": stored, "meta": answer.get("_meta")})),
                        ..Change::default()
                    },
                )
            })
        });
        run::engine(ctx.factory).forget(&self.run.run_id);
        ended.map_err(|error| {
            tracing::error!("the MCP call run {} could not end: {error}", self.run.run_id);
            McpError::internal("the call's result could not be stored")
        })
    }

    /// The call waits for its approval: the run pauses AuthRequired for it.
    fn pause(&self, ctx: &Ctx<'_>, pause: tools::Pause) -> Result<(), McpError> {
        let facade = &ctx.facade;
        let mut sink = EventSink::new(ctx.factory, facade, &self.run.run_id, &ctx.user.user_id);
        sink.hold_at(self.local.generation());
        let holder = sink.holder().clone();
        if let Some((event, payload)) = &pause.event {
            sink.emit(event, payload.clone());
        }
        let to = approval::pause_state(pause.kind, Surface::Mcp);
        let paused = quietly(|| {
            in_tx(facade, || {
                run::held(facade, &self.run.run_id, &holder, run::Hold::Lease)?;
                facade
                    .find(run::TOOL_CALL)?
                    .eq("toolCallId", Value::string(&self.tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("statusId".to_string(), Value::string("AgtcAwaiting"))])?;
                run::transition(
                    facade,
                    &mut sink,
                    &self.run.run_id,
                    to,
                    &Change {
                        pause: Some(pause),
                        ..Change::default()
                    },
                )
            })
        });
        run::engine(ctx.factory).forget(&self.run.run_id);
        paused.map_err(|error| {
            tracing::error!("the MCP call run {} could not pause: {error}", self.run.run_id);
            McpError::internal("the approval could not be asked for")
        })
    }

    /// The call cannot go on here: the run is Canceled, which expires its approval.
    fn cancel(&self, ctx: &Ctx<'_>, why: &str) {
        let mut sink = EventSink::new(ctx.factory, &ctx.facade, &self.run.run_id, &ctx.user.user_id);
        sink.hold_at(self.local.generation());
        let canceled = quietly(|| {
            run::transition(
                &ctx.facade,
                &mut sink,
                &self.run.run_id,
                RunState::Canceled,
                &Change::reason(why).unleased(),
            )
        });
        if let Err(error) = canceled {
            tracing::error!("the MCP call run {} could not be canceled: {error}", self.run.run_id);
        }
        run::engine(ctx.factory).forget(&self.run.run_id);
    }
}

/// The fields that tie a conversation of an MCP call to a remote member's turn (its room, its thread and the turn, so
/// its approval's card goes to the room, [`crate::chat`]), or untie it with `None`.
fn turn_fields(turn: Option<&crate::remote_member::Turn>) -> Vec<(String, Value)> {
    vec![
        (
            "chatRoomId".to_string(),
            turn.map_or(Value::Null, |turn| Value::string(&turn.room_id)),
        ),
        (
            "threadRootEventSeq".to_string(),
            turn.and_then(|turn| turn.thread_root).map_or(Value::Null, Value::I64),
        ),
        (
            "remoteTurnId".to_string(),
            turn.map_or(Value::Null, |turn| Value::string(&turn.turn_id)),
        ),
    ]
}

/// The room and thread of the turn a call is in: this call's turn on a first call; on a retry (`retried`), the turn its
/// conversation is tied to, when that turn was open as the run began. `None` for a call in no turn.
fn turn_room(ctx: &Ctx<'_>, conversation_id: &str, run_id: &str, retried: bool) -> Option<(String, Option<i64>)> {
    if let Some(turn) = &ctx.turn {
        return Some((turn.room_id.clone(), turn.thread_root));
    }
    if !retried {
        return None;
    }
    let found = quietly(|| -> Result<Option<(String, Option<i64>)>, moqui_lib::error::Error> {
        let Some(conversation) = ctx
            .facade
            .find(run::CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        let Some(turn_id) = text_of(&conversation, "remoteTurnId") else {
            return Ok(None);
        };
        let turn = ctx
            .facade
            .find(crate::remote_member::TURN)?
            .eq("turnId", Value::string(&turn_id))
            .disable_authz()
            .one()?;
        let began = ctx
            .facade
            .find(run::RUN)?
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .one()?
            .and_then(|row| row.get("submittedDate").and_then(crate::millis_of));
        let (Some(turn), Some(began)) = (turn, began) else {
            return Ok(None);
        };
        let at = |field: &str| turn.get(field).and_then(crate::millis_of);
        let open = at("createdDate").is_some_and(|created| created <= began)
            && at("expireDate").is_some_and(|expires| began < expires)
            && at("closedDate").is_none_or(|closed| began < closed);
        Ok(open
            .then(|| text_of(&conversation, "chatRoomId"))
            .flatten()
            .map(|room| (room, crate::int_of(&conversation, "threadRootEventSeq"))))
    });
    found.unwrap_or_else(|error| {
        tracing::error!("the turn of MCP call run {run_id} could not be read: {error}");
        None
    })
}

/// The `input_required` answer of a call waiting for `view`: the link the owner decides at (with the elicitation,
/// when `ask`), and the state the retry echoes.
fn input_required(
    ctx: &Ctx<'_>,
    view: &ApprovalView,
    listed: &Listed,
    digest: &str,
    key: &[u8],
    ask: bool,
) -> Result<Json, McpError> {
    let run = quietly(|| run::load_run(&ctx.facade, &view.run_id))
        .ok()
        .flatten()
        .ok_or_else(|| McpError::internal("the call's run could not be read"))?;
    let url = approval::link(&ctx.caller.base_url, &run.conversation_id);
    let claims = state::Claims {
        v: state::VERSION,
        aid: view.approval_id.clone(),
        sub: ctx.user.user_id.clone(),
        cid: view.run_id.clone(),
        tool: listed.name.clone(),
        dig: digest.to_string(),
        exp: view.expires.unwrap_or_else(|| run::now_millis() + 30 * 60_000),
        n: state::nonce().map_err(|error| McpError::internal(error.to_string()))?,
    };
    let mut result = json!({"resultType": "input_required", "requestState": state::seal(key, &claims),
        "_meta": {"org.moqui/approval": approval::link_data(view, &url)}});
    if ask {
        let summary = view.said();
        let what = if summary.is_empty() {
            listed.name.clone()
        } else {
            summary
        };
        result["inputRequests"] = json!({APPROVAL_INPUT: {"method": "elicitation/create", "params": {"mode": "url",
            "url": url, "message": format!(
                "{what}: this waits for your approval in Moqui. Open the link, signed in to Moqui, and approve or \
                 reject it there; the call goes on when you come back.")}}});
    }
    Ok(result)
}

/// The retry of a call with the `requestState` its `input_required` gave.
fn retry(
    ctx: &Ctx<'_>,
    listed: &Listed,
    arguments: &Json,
    text: &str,
    responses: Option<&Json>,
    digest: &str,
    meta: &Meta,
) -> Result<Called, McpError> {
    let keys = state::keys(ctx.factory).map_err(|error| {
        tracing::error!("an MCP retry was refused: {error}");
        McpError::invalid_params("the requestState cannot be checked on this server")
    })?;
    let expect = state::Expect {
        user_id: &ctx.user.user_id,
        tool: &listed.name,
        digest,
        now: run::now_millis(),
    };
    let claims = state::open_any(&keys, text, &expect).map_err(|refused| {
        tracing::warn!("an MCP requestState of {} was refused: {refused:?}", ctx.user.user_id);
        McpError::invalid_params(refused.message())
    })?;
    let view = quietly(|| approval::load_for_owner(&ctx.facade, &claims.aid, &ctx.user.user_id))
        .ok()
        .flatten()
        .filter(|view| view.run_id == claims.cid)
        .ok_or_else(|| McpError::invalid_params("the approval of this requestState is not there"))?;
    let run = quietly(|| run::load_run(&ctx.facade, &claims.cid))
        .ok()
        .flatten()
        .ok_or_else(|| McpError::invalid_params("the call of this requestState is not there"))?;
    if run.state.is_terminal() {
        return Ok(Called::Now(replay(&ctx.facade, &claims.cid)));
    }
    if !run.state.is_paused() {
        // another retry runs it now: its answer, once it ends
        return Ok(Called::Wait(waiter(ctx, &claims.cid, &claims.aid, text, false)));
    }
    let waiting = matches!(approval::resumed(&view), Ok(Resumed::Waiting(_)));
    if waiting {
        let action = responses
            .and_then(|responses| responses.get(APPROVAL_INPUT))
            .and_then(|response| response.get("action"))
            .and_then(Json::as_str);
        if matches!(action, Some("decline" | "cancel")) {
            return Ok(Called::Now(tool_result(
                "The approval link was not opened, so nothing was changed. The approval waits in Moqui until it \
                 expires; call again with the same requestState after deciding it there.",
                true,
            )));
        }
        return Ok(Called::Wait(waiter(ctx, &claims.cid, &claims.aid, text, true)));
    }
    resume(ctx, listed, arguments, &claims, text, digest, &keys[0], meta)
}

/// The decided call goes on: this node takes the run, and the tool reads the decision (an approved write runs once).
/// A run another retry works (here, or on a node that holds its lease) is waited for.
#[allow(clippy::too_many_arguments)]
fn resume(
    ctx: &Ctx<'_>,
    listed: &Listed,
    arguments: &Json,
    claims: &state::Claims,
    state_text: &str,
    digest: &str,
    key: &[u8],
    meta: &Meta,
) -> Result<Called, McpError> {
    let tool = listed
        .tool()
        .ok_or_else(|| McpError::internal("the tool is not registered on this server"))?;
    let engine = run::engine(ctx.factory);
    let wait = || Ok(Called::Wait(waiter(ctx, &claims.cid, &claims.aid, state_text, false)));
    let local = engine.local(&claims.cid);
    if local.busy.swap(true, Ordering::SeqCst) {
        return wait();
    }
    let facade = &ctx.facade;
    // from here the run is this request's on this node until the call run drops
    let mut call_run = CallRun {
        run: RunRef {
            run_id: claims.cid.clone(),
            conversation_id: String::new(),
            step_seq: 1,
        },
        tool_call_id: quietly(|| approval::load(facade, &claims.aid))
            .ok()
            .flatten()
            .map(|view| view.tool_call_id)
            .unwrap_or_default(),
        local,
    };
    let lease = run::lease::lease_millis(ctx.factory);
    let Ok(Some(generation)) = quietly(|| run::lease::claim_generation(facade, &claims.cid, engine.node(), lease))
    else {
        engine.forget(&claims.cid);
        return wait();
    };
    call_run.local.set_generation(generation);
    let row = quietly(|| run::load_run(facade, &claims.cid)).ok().flatten();
    let Some(row) = row.filter(|row| row.state.is_paused()) else {
        if let Err(error) =
            quietly(|| run::lease::release_generation(facade, &claims.cid, engine.node(), Some(generation)))
        {
            tracing::error!(
                "the lease of MCP call run {} could not be given up: {error}",
                claims.cid
            );
        }
        engine.forget(&claims.cid);
        drop(call_run);
        let ended = quietly(|| run::load_run(facade, &claims.cid))
            .ok()
            .flatten()
            .is_none_or(|row| row.state.is_terminal());
        return if ended {
            Ok(Called::Now(replay(facade, &claims.cid)))
        } else {
            wait()
        };
    };
    call_run.run.conversation_id.clone_from(&row.conversation_id);
    let mut sink = EventSink::new(ctx.factory, facade, &claims.cid, &ctx.user.user_id);
    sink.hold_at(Some(generation));
    let went_on = quietly(|| -> Result<(), moqui_lib::error::Error> {
        run::transition(facade, &mut sink, &claims.cid, RunState::Working, &Change::default())?;
        // the decision's input is read here, from the approval, not by a step
        for input in step::open_inputs(facade, &claims.cid)? {
            step::consume_input(facade, &input.input_id)?;
        }
        in_tx(facade, || {
            facade
                .find(run::TOOL_CALL)?
                .eq("toolCallId", Value::string(&call_run.tool_call_id))
                .for_update(true)
                .disable_authz()
                .update_all([("statusId".to_string(), Value::string("AgtcRunning"))])
                .map(|_| ())
        })
    });
    if let Err(error) = went_on {
        tracing::error!("the MCP call run {} could not go on: {error}", claims.cid);
        engine.forget(&claims.cid);
        return Err(McpError::internal("the call could not go on"));
    }
    let view = quietly(|| approval::load(facade, &claims.aid)).ok().flatten();
    let input = ToolInput {
        kind: "decision".to_string(),
        text: view
            .as_ref()
            .map(|view| view.status.as_str().to_string())
            .unwrap_or_default(),
        data: Some(json!({"approvalId": claims.aid})),
    };
    let outcome = call_run.invoke(ctx, tool.as_ref(), &listed.tool_args(arguments), Some(&input));
    // a write that will not run (rejected, expired, a conflict, refused) is an error result, its text the why
    let ran_not = view.as_ref().is_some_and(|view| {
        matches!(
            view.status,
            ApprovalStatus::Rejected | ApprovalStatus::Expired | ApprovalStatus::Conflict | ApprovalStatus::Failed
        )
    });
    let outcome = match outcome {
        ToolOutcome::Done(result) if ran_not => ToolOutcome::Failed(result.text),
        outcome => outcome,
    };
    call_run.finish(ctx, listed, outcome, digest, key, meta, true)
}

/// The stored answer of a call whose run ended: its result, else why it has none.
fn replay(facade: &EntityFacade, run_id: &str) -> Json {
    let row = quietly(|| {
        facade
            .find(run::RUN)?
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .one()
    })
    .ok()
    .flatten();
    let stored = row
        .as_ref()
        .and_then(|row| text_of(row, "resultJson"))
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    if let Some(stored) = stored {
        if let Some(mut answer) = stored.get("mcp").cloned().filter(Json::is_object) {
            if let Some(meta) = stored.get("meta").filter(|meta| !meta.is_null()) {
                answer["_meta"] = meta.clone();
            }
            return answer;
        }
    }
    let error = row.as_ref().and_then(|row| text_of(row, "errorCode"));
    let state = row
        .as_ref()
        .and_then(|row| text_of(row, "statusId"))
        .and_then(|status| RunState::from_status_id(&status));
    let text = match (state, error.as_deref()) {
        (_, Some("pause_expired")) => "The approval expired before the user decided, so nothing was changed.",
        (Some(RunState::Canceled), _) => "The call was canceled, so nothing was changed.",
        _ => "The call ended without a result, so nothing more was changed.",
    };
    tool_result(text, true)
}

/// The wait of a retry on a thread of its own: until the approval is decided (`for_decision`) or the run ends or
/// pauses again, at most `approval-wait-seconds`; then the stored answer of an ended run, else `input_required` with the same
/// state (no new elicitation), which the client retries at once.
fn waiter(ctx: &Ctx<'_>, run_id: &str, approval_id: &str, state_text: &str, for_decision: bool) -> Waiter {
    let factory = Arc::clone(ctx.factory);
    let run_id = run_id.to_string();
    let approval_id = approval_id.to_string();
    let state_text = state_text.to_string();
    let wait = Duration::from_secs(crate::facade(ctx.factory).conf().mcp.approval_wait);
    Box::new(move |_stop: crate::a2a::Stop<'_>| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let Some(facade) = factory.entity() else {
            return tool_result("The server could not read the call, so try again.", true);
        };
        let deadline = Instant::now() + wait;
        loop {
            let run = run::load_run(&facade, &run_id).ok().flatten();
            match &run {
                Some(run) if run.state.is_terminal() => return replay(&facade, &run_id),
                None => return tool_result("The call is not there any more.", true),
                _ => {}
            }
            let paused = run.as_ref().is_some_and(|run| run.state.is_paused());
            // decided is what the call resumes with that is not a wait: a hand-off waits for the user's own save
            let decided = for_decision
                && approval::load(&facade, &approval_id)
                    .ok()
                    .flatten()
                    .is_none_or(|view| !matches!(approval::resumed(&view), Ok(Resumed::Waiting(_))));
            if decided || (!for_decision && paused) || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut answer = json!({"resultType": "input_required"});
        if !state_text.is_empty() {
            answer["requestState"] = json!(state_text);
        }
        answer
    })
}
