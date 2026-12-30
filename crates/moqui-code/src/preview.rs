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

//! Preview, HTML render and MCP App checks (plan 08 §5). These run before a browser worker gets any work.
//!
//! - [`check_action`]: one `act#PreviewTab` input. Exactly one action discriminant, only that action's fields, and
//!   one target where the action takes one. The tab's control generation must match.
//! - [`admit_tab`] and [`idle`]: 16 tabs per environment, 6 per thread, and close after 30 idle minutes.
//! - [`check_render`]: exactly one of path or html. `html_render` height is 80 to 2,000 CSS px.
//! - [`start_recording`], [`stop_recording`], [`interrupt_recordings`]: one recording per tab. A retry returns the
//!   running ID, another caller cannot take it over, a repeat stop returns the same reference, and worker loss
//!   gives `interrupted`.
//! - [`update_app_context`]: text from a bound MCP App instance for its registered `ui://` resource on its pinned
//!   server. 16 KiB at most (LIM-134). One row per tool call; empty text clears it.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use crate::support::{in_tx, int_of, stamp, text_of};

pub(crate) const TAB: &str = "moqui.agent.code.AgentPreviewTab";
pub(crate) const RECORDING: &str = "moqui.agent.code.AgentPreviewRecording";
pub(crate) const APP_CONTEXT: &str = "moqui.agent.code.AgentMcpAppContext";

/// Tabs per environment (seed for `ResourceLimit`).
pub const TABS_PER_ENVIRONMENT: usize = 16;
/// Tabs per thread.
pub const TABS_PER_THREAD: usize = 6;
/// Idle agent tabs close after 30 minutes.
pub const IDLE_MS: i64 = 30 * 60 * 1000;
/// LIM-134: MCP App model context text.
pub const APP_CONTEXT_MAX: usize = 16 * 1024;
/// `html_render` height bounds in CSS px.
pub const RENDER_HEIGHT: std::ops::RangeInclusive<i64> = 80..=2000;

/// The eight `act#PreviewTab` actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Click,
    Hover,
    Type,
    Select,
    Drag,
    Upload,
    Press,
    Scroll,
}

impl Action {
    const ALL: [Self; 8] = [
        Self::Click,
        Self::Hover,
        Self::Type,
        Self::Select,
        Self::Drag,
        Self::Upload,
        Self::Press,
        Self::Scroll,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Hover => "hover",
            Self::Type => "type",
            Self::Select => "select",
            Self::Drag => "drag",
            Self::Upload => "upload",
            Self::Press => "press",
            Self::Scroll => "scroll",
        }
    }

    /// The fields this action accepts besides the tab binding.
    const fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Click => &["locator", "selector", "x", "y", "button", "clickCount"],
            Self::Hover => &["locator", "selector", "x", "y"],
            Self::Type => &["locator", "selector", "text", "clear"],
            Self::Select => &["locator", "selector", "values", "labels"],
            Self::Drag => &["source", "target"],
            Self::Upload => &["locator", "selector", "paths"],
            Self::Press => &["key", "modifiers"],
            Self::Scroll => &["locator", "selector", "deltaX", "deltaY"],
        }
    }
}

/// Fields every action may carry.
const BINDING: &[&str] = &["tabId", "action", "generation", "timeoutMs"];
const MODIFIERS: &[&str] = &["Alt", "Control", "Meta", "Shift"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionFault {
    NotObject,
    /// Missing or unknown action discriminant.
    Action,
    /// A field from another action schema, or an unknown field.
    Field(String),
    /// Not exactly one locator, selector or coordinate pair.
    Target,
    /// A value outside its bounds.
    Bound(&'static str),
    StaleGeneration,
}

fn present(input: &serde_json::Map<String, Json>, key: &str) -> bool {
    input.get(key).is_some_and(|v| !v.is_null())
}

fn targets(input: &serde_json::Map<String, Json>) -> Result<usize, ActionFault> {
    let x = present(input, "x");
    let y = present(input, "y");
    if x != y {
        return Err(ActionFault::Target);
    }
    if x && !(input["x"].as_f64().is_some_and(f64::is_finite) && input["y"].as_f64().is_some_and(f64::is_finite)) {
        return Err(ActionFault::Target);
    }
    Ok(usize::from(present(input, "locator")) + usize::from(present(input, "selector")) + usize::from(x))
}

/// Check one `preview_act` input against the tab's current control generation.
pub fn check_action(input: &Json, generation: i64) -> Result<Action, ActionFault> {
    let Some(map) = input.as_object() else {
        return Err(ActionFault::NotObject);
    };
    let action = map
        .get("action")
        .and_then(Json::as_str)
        .and_then(|a| Action::ALL.into_iter().find(|x| x.as_str() == a))
        .ok_or(ActionFault::Action)?;
    for key in map.keys() {
        if !BINDING.contains(&key.as_str()) && !action.fields().contains(&key.as_str()) {
            return Err(ActionFault::Field(key.clone()));
        }
    }
    if map.get("generation").and_then(Json::as_i64) != Some(generation) {
        return Err(ActionFault::StaleGeneration);
    }
    let n = targets(map)?;
    match action {
        Action::Click | Action::Hover => {
            if n != 1 {
                return Err(ActionFault::Target);
            }
            if let Some(count) = map.get("clickCount").filter(|v| !v.is_null()) {
                if !count.as_i64().is_some_and(|c| (1..=3).contains(&c)) {
                    return Err(ActionFault::Bound("clickCount"));
                }
            }
        }
        Action::Type => {
            if n > 1 || !map.get("text").is_some_and(Json::is_string) {
                return Err(ActionFault::Target);
            }
        }
        Action::Select => {
            if n != 1 {
                return Err(ActionFault::Target);
            }
            let count = ["values", "labels"]
                .iter()
                .filter_map(|k| map.get(*k).and_then(Json::as_array))
                .map(Vec::len)
                .sum::<usize>();
            if count > 100 {
                return Err(ActionFault::Bound("values"));
            }
        }
        Action::Drag => {
            if !present(map, "source") || !present(map, "target") {
                return Err(ActionFault::Target);
            }
        }
        Action::Upload => {
            if n > 1 {
                return Err(ActionFault::Target);
            }
            let paths = map
                .get("paths")
                .and_then(Json::as_array)
                .ok_or(ActionFault::Bound("paths"))?;
            if paths.len() > 20 || !paths.iter().all(Json::is_string) {
                return Err(ActionFault::Bound("paths"));
            }
        }
        Action::Press => {
            if !map.get("key").and_then(Json::as_str).is_some_and(|k| !k.is_empty()) {
                return Err(ActionFault::Bound("key"));
            }
            if let Some(mods) = map.get("modifiers").filter(|v| !v.is_null()) {
                let ok = mods
                    .as_array()
                    .is_some_and(|m| m.iter().all(|v| v.as_str().is_some_and(|s| MODIFIERS.contains(&s))));
                if !ok {
                    return Err(ActionFault::Bound("modifiers"));
                }
            }
        }
        Action::Scroll => {
            if n > 1 {
                return Err(ActionFault::Target);
            }
            let finite = |k: &str| map.get(k).and_then(Json::as_f64).is_some_and(f64::is_finite);
            let bad = |k: &str| present(map, k) && !finite(k);
            if bad("deltaX") || bad("deltaY") || !(finite("deltaX") || finite("deltaY")) {
                return Err(ActionFault::Bound("delta"));
            }
        }
    }
    Ok(action)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabRefusal {
    Environment,
    Thread,
}

/// Count open tabs before worker allocation. A new tab must fit both limits.
pub fn admit_tab(
    facade: &EntityFacade,
    environment_id: &str,
    thread_id: &str,
) -> Result<Result<(), TabRefusal>, Error> {
    let open: Vec<EntityValue> = facade
        .find(TAB)?
        .eq("environmentId", Value::string(environment_id))
        .disable_authz()
        .list()?
        .iter()
        .filter(|r| r.get("closedDate").is_none_or(Value::is_null))
        .cloned()
        .collect();
    if open.len() >= TABS_PER_ENVIRONMENT {
        return Ok(Err(TabRefusal::Environment));
    }
    let in_thread = open
        .iter()
        .filter(|r| text_of(r, "conversationId").as_deref() == Some(thread_id))
        .count();
    if in_thread >= TABS_PER_THREAD {
        return Ok(Err(TabRefusal::Thread));
    }
    Ok(Ok(()))
}

/// An agent tab with no activity for 30 minutes closes.
#[must_use]
pub const fn idle(last_active: i64, now: i64) -> bool {
    now - last_active >= IDLE_MS
}

/// One `html_preview` or `html_render` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderInput<'a> {
    pub path: Option<&'a str>,
    pub html: Option<&'a str>,
    /// `html_render` only.
    pub height: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderFault {
    /// Not exactly one of path or html.
    Source,
    Height,
}

/// Check a render input before staging.
pub fn check_render(input: &RenderInput<'_>) -> Result<(), RenderFault> {
    if input.path.is_some() == input.html.is_some() {
        return Err(RenderFault::Source);
    }
    if input.height.is_some_and(|h| !RENDER_HEIGHT.contains(&h)) {
        return Err(RenderFault::Height);
    }
    Ok(())
}

/// A recording reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub recording_id: String,
    pub status: String,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingRefusal {
    NoTab,
    NotController,
    /// Another caller's recording runs on the tab.
    Taken(String),
    NoRecording,
}

fn recording_of(row: &EntityValue) -> Recording {
    Recording {
        recording_id: text_of(row, "recordingId").unwrap_or_default(),
        status: text_of(row, "statusId").unwrap_or_default(),
        location: text_of(row, "location"),
    }
}

fn running(facade: &EntityFacade, tab_id: &str) -> Result<Option<EntityValue>, Error> {
    Ok(facade
        .find(RECORDING)?
        .eq("tabId", Value::string(tab_id))
        .eq("statusId", Value::string("running"))
        .for_update(true)
        .disable_authz()
        .list()?
        .iter()
        .next()
        .cloned())
}

/// Start one recording per tab. A retry by the same caller and request returns the running recording.
pub fn start_recording(
    facade: &EntityFacade,
    tab_id: &str,
    user: &str,
    request_id: &str,
    run_id: &str,
    now: i64,
) -> Result<Result<Recording, RecordingRefusal>, Error> {
    in_tx(facade, RECORDING, || {
        let Some(tab) = facade
            .find(TAB)?
            .eq("tabId", Value::string(tab_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(RecordingRefusal::NoTab));
        };
        if text_of(&tab, "controlUserId").as_deref() != Some(user) {
            return Ok(Err(RecordingRefusal::NotController));
        }
        if let Some(row) = running(facade, tab_id)? {
            let same = text_of(&row, "ownerUserId").as_deref() == Some(user)
                && text_of(&row, "requestId").as_deref() == Some(request_id);
            return Ok(if same {
                Ok(recording_of(&row))
            } else {
                Err(RecordingRefusal::Taken(
                    text_of(&row, "recordingId").unwrap_or_default(),
                ))
            });
        }
        let mut row = facade.make_value(RECORDING)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("tabId", Value::string(tab_id));
        row.set("runId", Value::string(run_id));
        row.set("ownerUserId", Value::string(user));
        row.set("requestId", Value::string(request_id));
        row.set("statusId", Value::string("running"));
        row.set("startedDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(recording_of(&row)))
    })
}

/// Finish a recording with its ContentBlob location. A repeat stop returns the same reference.
pub fn stop_recording(
    facade: &EntityFacade,
    recording_id: &str,
    user: &str,
    location: &str,
    now: i64,
) -> Result<Result<Recording, RecordingRefusal>, Error> {
    in_tx(facade, RECORDING, || {
        let Some(mut row) = facade
            .find(RECORDING)?
            .eq("recordingId", Value::string(recording_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(RecordingRefusal::NoRecording));
        };
        if text_of(&row, "ownerUserId").as_deref() != Some(user) {
            return Ok(Err(RecordingRefusal::NotController));
        }
        if text_of(&row, "statusId").as_deref() != Some("running") {
            return Ok(Ok(recording_of(&row)));
        }
        row.set("statusId", Value::string("succeeded"));
        row.set("location", Value::string(location));
        row.set("endedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(recording_of(&row)))
    })
}

/// Worker loss or a forced close: mark running recordings on the tabs `interrupted` and close the tabs.
/// The control generation advances, so a held command fails.
pub fn interrupt_recordings(facade: &EntityFacade, tab_ids: &[&str], now: i64) -> Result<usize, Error> {
    in_tx(facade, RECORDING, || {
        let mut n = 0;
        for tab_id in tab_ids {
            while let Some(mut row) = running(facade, tab_id)? {
                row.set("statusId", Value::string("interrupted"));
                row.set("endedDate", stamp(now));
                row.update(facade)?;
                n += 1;
            }
            if let Some(mut tab) = facade
                .find(TAB)?
                .eq("tabId", Value::string(*tab_id))
                .for_update(true)
                .disable_authz()
                .one()?
            {
                let generation = int_of(&tab, "controlGeneration").unwrap_or(0) + 1;
                tab.set("controlGeneration", Value::I64(generation));
                if tab.get("closedDate").is_none_or(Value::is_null) {
                    tab.set("closedDate", stamp(now));
                }
                tab.update(facade)?;
            }
        }
        Ok(n)
    })
}

/// The registered binding of one MCP App instance.
#[derive(Debug, Clone)]
pub struct AppBinding {
    pub tool_call_id: String,
    pub thread_id: String,
    /// The pinned MCP server.
    pub server_id: String,
    /// The registered `ui://` resource.
    pub resource_uri: String,
    /// Registered and granted app instances for this run.
    pub granted: bool,
}

/// One `update#McpAppContext` request.
#[derive(Debug, Clone)]
pub struct AppUpdate<'a> {
    pub server_id: &'a str,
    pub resource_uri: &'a str,
    pub text: &'a str,
    /// The user's exact post approval, when present.
    pub approval_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRefusal {
    NotGranted,
    NoApproval,
    Server,
    Resource,
    TooLarge,
}

/// Replace or clear the context row for one tool call. Returns `true` when text is stored, `false` when cleared.
pub fn update_app_context(
    facade: &EntityFacade,
    binding: &AppBinding,
    update: &AppUpdate<'_>,
    now: i64,
) -> Result<Result<bool, AppRefusal>, Error> {
    if !binding.granted {
        return Ok(Err(AppRefusal::NotGranted));
    }
    if update.server_id != binding.server_id {
        return Ok(Err(AppRefusal::Server));
    }
    if !update.resource_uri.starts_with("ui://") || update.resource_uri != binding.resource_uri {
        return Ok(Err(AppRefusal::Resource));
    }
    if update.text.len() > APP_CONTEXT_MAX {
        return Ok(Err(AppRefusal::TooLarge));
    }
    let Some(approval) = update.approval_id.filter(|a| !a.is_empty()) else {
        return Ok(Err(AppRefusal::NoApproval));
    };
    in_tx(facade, APP_CONTEXT, || {
        let existing = facade
            .find(APP_CONTEXT)?
            .eq("toolCallId", Value::string(&binding.tool_call_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        if update.text.is_empty() {
            if let Some(row) = existing {
                row.delete(facade)?;
            }
            return Ok(Ok(false));
        }
        let fresh = existing.is_none();
        let mut row = match existing {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(APP_CONTEXT)?;
                row.set("toolCallId", Value::string(&binding.tool_call_id));
                row
            }
        };
        row.set("threadId", Value::string(&binding.thread_id));
        row.set("serverId", Value::string(&binding.server_id));
        row.set("resourceUri", Value::string(&binding.resource_uri));
        row.set("contextText", Value::string(update.text));
        row.set("approvalId", Value::string(approval));
        row.set("updatedDate", stamp(now));
        if fresh {
            row.create(facade)?;
        } else {
            row.update(facade)?;
        }
        Ok(Ok(true))
    })
}

/// The checked context text for the next eligible turn of one thread, in tool call order.
pub fn app_context_for(facade: &EntityFacade, thread_id: &str) -> Result<Vec<(String, String)>, Error> {
    Ok(facade
        .find(APP_CONTEXT)?
        .eq("threadId", Value::string(thread_id))
        .order_by("toolCallId", false)
        .disable_authz()
        .list()?
        .iter()
        .filter_map(|r| Some((text_of(r, "toolCallId")?, text_of(r, "contextText")?)))
        .collect())
}
