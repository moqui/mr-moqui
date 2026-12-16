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

//! The `present` tool (docs/ai/Assist.md, Presenter in a call; plans/archive/Assist-Presenter.md D9, D22): an MCP
//! client works the presenter itself, the browser people in a call see as a screen share, with no run of the
//! profile's.
//!
//! `start` is `start#PresenterSession` as the caller, so only an admitted host of the call starts one; it also makes
//! the caller's request of the session, running while the client directs it (the call's queue waits), whose key the
//! browser provider finds the session by. Each later call finds that request again (the caller's, still running, and
//! the caller still directs the session: a host of its call or a director still in it), and its browser acts go
//! through the provider of the `browser` tool, with that tool's checks: live or paused, the hosts' leave to change the
//! size, the node of its browser. The browser's account only reads (D22): `look`, `go`, `find` and a `do` on a `ref`
//! read and show. A `do` that `press`es a button runs through the `screen` tool as the caller on the content tab's
//! screen, so a write is held by the transition gate and waits for the caller's approval (by the MCP client's link, and
//! as a card in the call's room); once it runs, or a press moves the screen, the content tab opens where the screen
//! went. `start` and `stop` are the host's own acts, as the call's panel has them, and write the presenter's rows past
//! the read fence.

use std::sync::Arc;

use serde_json::{json, Value as Json};

use super::schema::{object, Property};
use super::screen::ScreenTool;
use super::{caps, AgentTool, Classification, Pause, PauseKind, ToolInput, ToolOutcome, ToolResult, ToolSpec};
use crate::approval::{self, Resumed};
use crate::browser::{self, BrowserCommand, BrowserError};
use crate::presenter::{self, Control, ControlStart};
use crate::prompt::untrusted;
use crate::run::context::TurnContext;
use crate::screen::ScreenState;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::fence;
use moqui_lib::object::Value;

pub const NAME: &str = "present";

/// Why a browser command is not sent from this node.
const OTHER_NODE: &str = "This presenter's browser is worked by another node of the cluster, and present's calls must \
                          reach that node: route this MCP client's requests to one node (sticky sessions).";

/// The actions, in the order the description gives them.
const ACTIONS: [&str; 7] = ["start", "look", "go", "find", "do", "size", "stop"];

pub struct PresentTool(ToolSpec);

impl Default for PresentTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Present a browser in a call: the people in the call watch it as a screen share. action: start \
             (callSessionId, profileId; you must be a host of the call), look (the page as text, each element with a \
             ref), go (path: a screen path, or url), find (text), do (ref with kind click, type, select, check, scroll \
             or press and a value: act in the browser, which only reads; or press: a button to press as you, with set \
             {field: value}: a save waits for your approval), size (size: 1024, 1440, 1920, with -tall, or \
             WIDTHxHEIGHT, when the hosts allow it), stop (end the presentation). Pass session when you present in \
             more than one call. Never types passwords or codes.",
            object(&[
                Property::required("action", "string", "start, look, go, find, do, size or stop"),
                Property::optional("callSessionId", "string", "For start: the call to present in"),
                Property::optional(
                    "profileId",
                    "string",
                    "For start: the presenter profile; left out, your only one",
                ),
                Property::optional(
                    "session",
                    "string",
                    "The presenter session start named; left out, your only one",
                ),
                Property::optional("path", "string", "For go: a screen path (/qapps/...)"),
                Property::optional("url", "string", "For go: an http(s) URL"),
                Property::optional("text", "string", "For find: the text to scroll to"),
                Property::optional(
                    "ref",
                    "string",
                    "For do in the browser: an element ref from the last look",
                ),
                Property::optional(
                    "kind",
                    "string",
                    "For do with ref: click (default), type, select, check, scroll or press",
                ),
                Property::optional(
                    "value",
                    "string",
                    "For do with ref: text, option, key, up/down, true/false",
                ),
                Property::optional(
                    "press",
                    "string",
                    "For do as you: a button, link or row of the page's screen",
                ),
                Property::optional("set", "object", "For do with press: {field: value} to fill first"),
                Property::optional("size", "string", "For start and size: a preset or WIDTHxHEIGHT"),
                Property::optional("max_chars", "integer", "For look: cut the page text, 12000 default"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::PRESENT]);
        // a press may be held for its approval, and the browser's acts run in the order given
        spec.may_pause = true;
        spec.mcp = true;
        Self(spec)
    }
}

/// Whether a call with these arguments may write, so it needs a run that can wait for an approval: a `do` that
/// presses a button through the screen. The others read, or are the host's own start and stop.
#[must_use]
pub fn may_write(arguments: &Json) -> bool {
    text(arguments, "action") == Some("do") && text(arguments, "press").is_some()
}

fn text<'a>(arguments: &'a Json, name: &str) -> Option<&'a str> {
    arguments
        .get(name)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

impl AgentTool for PresentTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let action = super::title::text(args, "action")?;
        Some(super::title::page_act(
            args,
            action,
            &["path", "url", "press", "kind", "ref", "text", "size"],
        ))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return ToolOutcome::Failed("the present tool runs only in a request's context".to_string());
        };
        let user = ctx.user.user_id.clone();
        let action = text(&args, "action").unwrap_or_default();
        if !ACTIONS.contains(&action) {
            return ToolOutcome::Failed(format!("action is one of {}", ACTIONS.join(", ")));
        }
        // what it starts, stops and shows is seen by the people in the call
        if let Some(refused) = approval::mode::refuse(ctx).filter(|_| action != "look") {
            return refused;
        }
        if action == "start" {
            return start(&factory, &user, &args);
        }
        if action == "stop" {
            // the host's own act, as the panel's End, with no hold needed: it writes the presenter's rows
            let _lifted = fence::lift();
            return match presenter::control_stop(&factory, &user, text(&args, "session")) {
                Ok(said) => ToolOutcome::text(said),
                Err(why) => ToolOutcome::Failed(why),
            };
        }
        let control = match held(&factory, &user, &args, true) {
            Ok(control) => control,
            Err(why) => return ToolOutcome::Failed(why),
        };
        if action == "do" && text(&args, "press").is_some() {
            if text(&args, "ref").is_some() {
                return ToolOutcome::Failed(
                    "do takes a ref (an act in the browser) or a press (a button pressed as you), not both".to_string(),
                );
            }
            return press(ctx, &factory, &control, &args);
        }
        let command = match command_of(action, &args) {
            Ok(command) => command,
            Err(problem) => return ToolOutcome::Failed(problem),
        };
        if let BrowserCommand::Open { url } = &command {
            if let Some(problem) = super::browser::refused_open(url) {
                return ToolOutcome::Failed(problem);
            }
        }
        browse(&control, &user, &command)
    }

    /// The decision on a press's write came: the screen tool runs it (or says why not), then the content tab follows.
    ///
    /// An approved write runs only while the caller still holds the presenter and it is live: a pause, a revoked
    /// director, a host's cancel or a lapsed hold since the press leaves it unrun. No new hold is taken here.
    fn resume(&self, ctx: &mut TurnContext<'_>, args: Json, input: &ToolInput) -> ToolOutcome {
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return ToolOutcome::Failed("the present tool runs only in a request's context".to_string());
        };
        let user = ctx.user.user_id.clone();
        let control = held(&factory, &user, &args, false);
        let approved = match approval::for_call(ctx) {
            Ok(Some(view)) if matches!(approval::resumed(&view), Ok(Resumed::Approved)) => Some(view),
            _ => None,
        };
        if let Some(view) = approved {
            let approval_id = view.approval_id.clone();
            // the presenter's rows could not be read now: this retry runs nothing, and the approval waits for the next
            if let Err(why) = &control {
                if why == presenter::UNREADABLE {
                    return ToolOutcome::Pause(Pause {
                        kind: PauseKind::Approval,
                        reference: approval_id,
                        expires: view.expires,
                        event: None,
                    });
                }
            }
            let refused = match &control {
                Ok(control) if control.status == "AgpnLive" => None,
                Ok(control) => Some(format!(
                    "The presenter is not live now ({}), so the approved write was not run.",
                    control.status
                )),
                Err(why) => Some(format!(
                    "{why}: you no longer direct the presenter, so the approved write was not run."
                )),
            };
            if let Some(refused) = refused {
                // settled, so a later hold never runs it
                approval::not_run(ctx, &approval_id, &refused);
                return ToolOutcome::Failed(refused);
            }
        }
        let outcome = ScreenTool::default().resume(ctx, args, input);
        match control {
            Ok(control) => follow(&control, &user, outcome),
            Err(_) => outcome,
        }
    }
}

/// The caller's hold on the session (`session`, else their only one), checked again; with `take`, a new hold when they
/// hold none. Its bookkeeping (a new hold, the session kept from its idle stop) is the presenter's own rows, written
/// past the read fence.
fn held(factory: &Arc<ExecutionContextFactory>, user: &str, args: &Json, take: bool) -> Result<Control, String> {
    let _lifted = fence::lift();
    presenter::control(factory, user, text(args, "session"), take)
}

/// `start`: the presenter as the caller, a host of the call.
fn start(factory: &Arc<ExecutionContextFactory>, user: &str, args: &Json) -> ToolOutcome {
    let Some(call) = text(args, "callSessionId") else {
        return ToolOutcome::Failed("start needs the callSessionId of the call to present in".to_string());
    };
    let request = ControlStart {
        user_id: user.to_string(),
        call_session_id: call.to_string(),
        profile_id: text(args, "profileId").unwrap_or_default().to_string(),
        size: text(args, "size").unwrap_or_default().to_string(),
    };
    // the host's own act, as the call's Present: it writes the presenter's rows
    let started = {
        let _lifted = fence::lift();
        presenter::control_start(factory, &request)
    };
    match started {
        Ok(control) => {
            let state = if control.status == "AgpnLive" {
                "live: the people in the call see its browser"
            } else {
                "starting: it goes live when its call tab has joined the call, in a few seconds"
            };
            ToolOutcome::Done(ToolResult {
                text: format!(
                    "Presenting in call {call}, session {}, {state}. look reads the page, go opens a screen, find \
                     scrolls to text, do acts on it (a save waits for your approval), stop ends it.",
                    control.presenter_session_id
                ),
                data: Some(json!({"session": control.presenter_session_id, "status": control.status})),
                ..ToolResult::default()
            })
        }
        Err(why) => ToolOutcome::Failed(why),
    }
}

/// The browser command of a reading action.
fn command_of(action: &str, args: &Json) -> Result<BrowserCommand, String> {
    let mut browser_args = args.clone();
    let renamed = match action {
        "look" => "read",
        "go" => {
            let url = text(args, "path").or_else(|| text(args, "url"));
            let Some(url) = url else {
                return Err("go needs a path or a url".to_string());
            };
            browser_args["url"] = json!(url);
            "open"
        }
        "find" => "find",
        "size" => "size",
        "do" => {
            if text(args, "ref").is_none() {
                return Err("do needs a ref from the last look, or a press".to_string());
            }
            if text(args, "kind").is_none() {
                browser_args["kind"] = json!("click");
            }
            "act"
        }
        "" => return Err("action is required".to_string()),
        other => {
            return Err(format!(
                "unknown action {other}: start, look, go, find, do, size or stop"
            ))
        }
    };
    browser_args["action"] = json!(renamed);
    BrowserCommand::parse(&browser_args)
}

/// Run a browser command on the session of `control`, through the provider's checks.
fn browse(control: &Control, user: &str, command: &BrowserCommand) -> ToolOutcome {
    let Some(sessions) = browser::sessions() else {
        return ToolOutcome::Failed(presenter::NOT_AVAILABLE.to_string());
    };
    if control.status == "AgpnStarting" {
        return ToolOutcome::Failed(
            "The presenter is still starting: its call tab joins the call in a few seconds; try again then."
                .to_string(),
        );
    }
    if !control.local {
        return ToolOutcome::Failed(OTHER_NODE.to_string());
    }
    match sessions.command(&control.key, user, command) {
        Ok(answer) => {
            let from = if answer.internal { "record" } else { "web" };
            ToolOutcome::Done(ToolResult {
                text: untrusted(from, &answer.text),
                data: Some(
                    json!({"url": answer.url, "title": answer.title, "action": command.action(),
                    "session": control.presenter_session_id}),
                ),
                ..ToolResult::default()
            })
        }
        Err(BrowserError::NoSession) => ToolOutcome::Failed(format!(
            "The presenter session {} is not live, or you no longer direct it.",
            control.presenter_session_id
        )),
        Err(error) => ToolOutcome::Failed(error.to_string()),
    }
}

/// A `do` with `press`: the button pressed as the caller through the screen tool, on the content tab's screen.
fn press(ctx: &mut TurnContext<'_>, factory: &ExecutionContextFactory, control: &Control, args: &Json) -> ToolOutcome {
    // a paused presenter stops acting at once (plans/archive/Assist-Presenter.md §2.11)
    if control.status != "AgpnLive" {
        return ToolOutcome::Failed(format!(
            "The presenter is not live ({}), so nothing is pressed: a host resumes it.",
            control.status
        ));
    }
    let Some(path) = page_path(&control.url, &control.origin) else {
        return ToolOutcome::Failed(
            "The presenter's page is not one of this server's screens, so there is nothing to press as you."
                .to_string(),
        );
    };
    tie_to_room(ctx, factory, &control.room_id);
    let mut screen_args = json!({"go": path, "do": text(args, "press").unwrap_or_default()});
    if let Some(set) = args.get("set").filter(|set| set.is_object()) {
        screen_args["set"] = set.clone();
    }
    let outcome = ScreenTool::default().call(ctx, screen_args);
    follow(control, &ctx.user.user_id, outcome)
}

/// The path and query of the content tab's page, when it is on this server: a URL of `origin` (or a bare path).
fn page_path(url: &str, origin: &str) -> Option<String> {
    let url = url.trim();
    let path = if url.starts_with('/') {
        url.to_string()
    } else {
        let (scheme_host, path) = url.split_once("://").map(|(scheme, rest)| {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            (format!("{scheme}://{host}"), path)
        })?;
        let origin = normal_origin(origin);
        if origin.is_empty() || normal_origin(&scheme_host) != origin {
            return None;
        }
        format!("/{path}")
    };
    let path = path.split_once('#').map_or(path.as_str(), |(path, _)| path);
    Some(path.to_string())
}

/// An origin as compared: lowercase, no trailing slash, and no port that is its scheme's default.
fn normal_origin(origin: &str) -> String {
    let origin = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    for (scheme, port) in [("https://", ":443"), ("http://", ":80")] {
        if origin.starts_with(scheme) {
            if let Some(bare) = origin.strip_suffix(port) {
                return bare.to_string();
            }
        }
    }
    origin
}

/// The screen's path with its parameters (a result's `parameters`) as a query.
fn screen_url(path: &str, parameters: Option<&serde_json::Map<String, Json>>) -> String {
    let parameters = parameters
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
        .collect();
    ScreenState {
        path: path.to_string(),
        parameters,
        ..ScreenState::default()
    }
    .url()
}

/// After a press: the content tab opens where the screen went, once a write ran or a press moved it, so the people in
/// the call see it. A press refused, failed or waiting moves nothing.
fn follow(control: &Control, user: &str, outcome: ToolOutcome) -> ToolOutcome {
    let ToolOutcome::Done(mut result) = outcome else {
        return outcome;
    };
    let data = result.data.clone().unwrap_or(Json::Null);
    let moved = data.get("ok").and_then(Json::as_bool) == Some(true)
        && !matches!(data.get("approval").and_then(Json::as_str), Some("refused" | "failed"));
    let Some(path) = data
        .get("path")
        .and_then(Json::as_str)
        .filter(|path| moved && !path.is_empty())
    else {
        return ToolOutcome::Done(result);
    };
    let url = screen_url(path, data.get("parameters").and_then(Json::as_object));
    let note = match browse(control, user, &BrowserCommand::Open { url: url.clone() }) {
        ToolOutcome::Done(_) => format!("The people in the call now see {url}."),
        ToolOutcome::Failed(why) => format!("The presenter's browser did not open {url}: {why}"),
        ToolOutcome::Pause(_) => String::new(),
    };
    result.text = format!("{}\n{note}", result.text);
    ToolOutcome::Done(result)
}

/// The call's room on the press's conversation, so its approval card is posted there too (chat's observer), where the
/// people in the call see it. Logged when it cannot be.
fn tie_to_room(ctx: &TurnContext<'_>, factory: &ExecutionContextFactory, room_id: &str) {
    let (Some(run), false) = (ctx.run, room_id.is_empty()) else {
        return;
    };
    let Some(facade) = factory.entity() else {
        return;
    };
    // the run's own conversation, which a read tool's fence leaves to the runtime
    let _lifted = fence::lift();
    let tied = crate::run::quietly(|| {
        crate::run::in_tx(&facade, || {
            let Some(mut row) = facade
                .find(crate::run::CONVERSATION)?
                .eq("conversationId", Value::string(&run.conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?
            else {
                return Ok(());
            };
            if crate::text_of(&row, "chatRoomId").as_deref() == Some(room_id) {
                return Ok(());
            }
            row.set("chatRoomId", Value::string(room_id));
            row.update(&facade)
        })
    });
    if let Err(error) = tied {
        tracing::error!(
            "the conversation {} of a presenter press could not be tied to room {room_id}: {error}",
            run.conversation_id
        );
    }
}

crate::submit_tool!(PresentTool);

#[cfg(test)]
#[path = "present_tests.rs"]
mod tests;
