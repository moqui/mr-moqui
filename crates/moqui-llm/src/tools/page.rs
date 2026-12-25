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

//! The `page` tool (docs/ai/Assist.md "The user's page"): the page the user has open, read and pointed at in their own
//! browser, where `screen` works a text rendering of its own on the server. It reads the outline of the page
//! (`js/WebrootAssistPage.js` makes it, in the format of the presenter's `browser`), points at an element of it, and goes
//! to another screen, and it takes a picture of the page ([`super::page_picture`]). With `act` it clicks, types, chooses,
//! checks and scrolls there (`js/WebrootAssistAct.js`), only where that stays in the page: it never sends a write. The tab
//! does an act only on the framework's own controls, whose whole effect is known, and refuses all else
//! ([`moqui_core::screen::reads`] tells it what a screen or a transition does).
//!
//! The tool only asks: the run pauses ([`PauseKind::Page`](super::PauseKind::Page), `run/waits.rs`), so no worker is held
//! and any node takes the answer, and the request goes out as a [`REQUEST`] event when the pause commits. The tab that
//! owns the follow answers it with `POST /assist/page` ([`crate::assist::page`]): the answer is bound to the run, the
//! call, the tab and the version of its page, which the pause's reference names ([`Asked`]), and is taken once. With no
//! answer in ten seconds the call says so and names `screen`.
//!
//! What comes back is data from a browser, so it is checked and capped there, and the model gets it as untrusted. The page
//! shows what the user may see, not what they let agents see: when they turned something off for agents, the screens of
//! the page are checked as the agent's own would be, and a page with a refused one is not read.

use std::sync::Arc;

use serde_json::{json, Value as Json};

use super::schema::{object, Property};
use super::screen_tool::ScreenBinding;
use super::{caps, page_picture, AgentTool, Classification, ToolInput, ToolOutcome, ToolResult, ToolSpec};
use crate::assist::{follow_stamp, FollowStamp};
use crate::prompt::untrusted;
use crate::run::context::TurnContext;
use crate::run::{screen_note, waits};
use crate::screen;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

/// The event that carries a request to the tab.
pub const REQUEST: &str = "page.request";
/// Characters of a read when the call names none, as `browser`'s, and at most.
const DEFAULT_MAX_CHARS: usize = 12_000;
pub(crate) const MAX_CHARS: usize = 60_000;
/// Room in the model's result for what stands around the outline.
const AROUND: usize = 600;
/// The outline that answers an act, when the call names no more: what opened is at its top.
const ACT_CHARS: usize = 4_000;
/// The most characters typed in a field.
const MAX_TYPED: usize = 20_000;
/// The acts, as the tab knows them.
const ACTS: [&str; 5] = ["click", "type", "select", "check", "scroll"];
/// The most characters of a pointer's words.
const LABEL_CHARS: usize = 80;

pub struct PageTool(ToolSpec);

impl Default for PageTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "page",
            "Read and point at the page the user has open in their browser, as they see it (screen works a page of its \
             own). action: read (the page as text, each element with a ref; what is in the window now is marked with a *; \
             ref: only that part), point (ref, label: show the user an element, with a few words by it), go (path: take \
             the user's page to a screen; answers with its text; refused while they have unsaved input there, until they agree \
             to lose it), act (ref, do, value: work the lists and forms of ordinary screens: open a menu, dialog or section, \
             fill a field, sort, page, find; answers with the page after it), screenshot (a picture of what is in the window, \
             or of a ref; text first: take one for layout, charts, maps, colors, or a page whose text does not explain it, not \
             at each step). Read and point work everywhere; act never saves or sends. A control marked user-only is not yours \
             to press: point at it and let the user, or use screen, where a write waits for approval. Parts kept from agents \
             are named as left out.",
            object(&[
                Property::required("action", "string", "read, point, act, go or screenshot"),
                Property::optional(
                    "ref",
                    "string",
                    "An element ref from the last read: for point and act, and for read or screenshot of only that part",
                ),
                Property::optional("do", "string", "For act: click, type, select, check or scroll"),
                Property::optional(
                    "value",
                    "string",
                    "For act: the whole text to type, the option to select, true or false for check (true default), up, down, top \
                     or bottom for scroll (down default)",
                ),
                Property::optional("label", "string", "For point and act: a few words shown by the pointer"),
                Property::optional("path", "string", "For go: a screen path (/apps/...), with ?query"),
                Property::optional(
                    "discard",
                    "boolean",
                    "For go: true only when a go was refused for what the user typed and has not saved, and they then \
                     agreed to lose it",
                ),
                Property::optional("max_chars", "integer", "Cut the page text: 12000 default, 4000 for act"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::PAGE]);
        spec.title = "The user's page".to_string();
        // it waits for the tab, so it never runs beside other reads
        spec.may_pause = true;
        spec.lazy = true;
        Self(spec)
    }
}

/// What a call asks the page for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageAct {
    Read {
        reference: Option<String>,
        max_chars: usize,
    },
    Point {
        reference: String,
        label: String,
    },
    Act {
        kind: &'static str,
        reference: String,
        value: String,
        label: String,
        max_chars: usize,
    },
    Go {
        path: String,
        discard: bool,
        max_chars: usize,
    },
    Screenshot {
        reference: Option<String>,
    },
}

impl PageAct {
    /// The act of `args`, with its text cut to `room` characters unless the call names more.
    pub(crate) fn parse(args: &Json, room: usize) -> Result<Self, String> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let reference = text("ref").map(|named| named.trim_matches(['[', ']']).to_string());
        if reference.as_deref().is_some_and(|named| {
            !named
                .strip_prefix('e')
                .is_some_and(|id| id.len() < 12 && id.parse::<u64>().is_ok())
        }) {
            return Err("a ref is as the last read gave it, such as e12".to_string());
        }
        let max_chars = args
            .get("max_chars")
            .and_then(Json::as_u64)
            .and_then(|max| usize::try_from(max).ok())
            .map_or(room.min(DEFAULT_MAX_CHARS), |max| max.clamp(500, MAX_CHARS));
        let label = || {
            text("label")
                .map(|label| crate::prompt::one_line(&label, LABEL_CHARS))
                .unwrap_or_default()
        };
        match text("action").as_deref() {
            Some("read") => Ok(Self::Read { reference, max_chars }),
            Some("point") => Ok(Self::Point {
                reference: reference.ok_or("point needs a ref from the last read")?,
                label: label(),
            }),
            Some("act") => {
                let kind = text("do")
                    .and_then(|named| ACTS.iter().find(|kind| **kind == named))
                    .copied()
                    .ok_or("act needs do: click, type, select, check or scroll")?;
                Ok(Self::Act {
                    kind,
                    reference: reference.ok_or("act needs a ref from the last read")?,
                    value: value_of(kind, args)?,
                    label: label(),
                    max_chars: args.get("max_chars").map_or(room.min(ACT_CHARS), |_| max_chars),
                })
            }
            Some("go") => Ok(Self::Go {
                path: text("path").ok_or("go needs a path")?,
                discard: args.get("discard").and_then(Json::as_bool).unwrap_or(false),
                max_chars,
            }),
            Some("screenshot") => Ok(Self::Screenshot { reference }),
            _ => Err("action is read, point, act, go or screenshot".to_string()),
        }
    }

    /// The request as the tab reads it.
    fn to_json(&self) -> Json {
        match self {
            Self::Read { reference, max_chars } => json!({"action": "read", "ref": reference, "maxChars": max_chars}),
            Self::Point { reference, label } => json!({"action": "point", "ref": reference, "label": label}),
            Self::Act {
                kind,
                reference,
                value,
                label,
                max_chars,
            } => {
                json!({"action": "act", "kind": kind, "ref": reference, "value": value, "label": label, "maxChars": max_chars})
            }
            Self::Go {
                path,
                discard,
                max_chars,
            } => json!({"action": "go", "path": path, "discard": discard, "maxChars": max_chars}),
            Self::Screenshot { reference } => json!({"action": "screenshot", "ref": reference}),
        }
    }
}

/// The value of an act: the text as given (a space counts), or the one word the act takes.
fn value_of(kind: &str, args: &Json) -> Result<String, String> {
    let value = match args.get("value") {
        None | Some(Json::Null) => None,
        Some(Json::String(text)) => Some(text.clone()),
        Some(other @ (Json::Bool(_) | Json::Number(_))) => Some(other.to_string()),
        Some(_) => return Err("value is a text".to_string()),
    };
    let one_of = |words: &[&str], value: Option<String>| {
        let value = value.unwrap_or_else(|| words[0].to_string());
        let found = words.iter().any(|word| *word == value);
        found
            .then_some(value)
            .ok_or(format!("value for {kind} is {}", words.join(" or ")))
    };
    match kind {
        "type" | "select" => {
            let value = value.ok_or(format!("{kind} needs a value"))?;
            if value.chars().count() > MAX_TYPED {
                return Err(format!("value is longer than {MAX_TYPED} characters"));
            }
            Ok(value)
        }
        "check" => one_of(&["true", "false"], value),
        "scroll" => one_of(&["down", "up", "top", "bottom"], value),
        _ => Ok(String::new()),
    }
}

/// Who was asked, from the key of the pause: the call, the version of the page, and the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub tool_call_id: String,
    pub context_version: i64,
    pub client_id: String,
}

impl Asked {
    /// The pause's key; a client id may hold a `:`, so it comes last.
    fn key(&self) -> String {
        format!("{}:{}:{}", self.tool_call_id, self.context_version, self.client_id)
    }

    /// From a pause's reference (a request's `requestId`).
    pub(crate) fn of(reference: &str) -> Option<Self> {
        let (key, _) = waits::parts(reference);
        let mut parts = key.splitn(3, ':');
        Some(Self {
            tool_call_id: parts.next()?.to_string(),
            context_version: parts.next()?.parse().ok()?,
            client_id: parts.next()?.to_string(),
        })
    }
}

impl AgentTool for PageTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let text = |key| super::title::text(args, key);
        Some(match (text("action")?, text("ref"), text("label"), text("path")) {
            ("read", None, ..) => "read the page".to_string(),
            ("read", Some(_), ..) => "read a part of the page".to_string(),
            ("screenshot", None, ..) => "take a picture of the page".to_string(),
            ("screenshot", Some(_), ..) => "take a picture of a part of the page".to_string(),
            ("point", _, Some(label), _) => format!("point: {label}"),
            ("go", _, _, Some(path)) => format!("go to {path}"),
            ("act", _, label, _) => {
                let act = text("do").unwrap_or("act");
                label.map_or_else(|| format!("{act} on the page"), |label| format!("{act}: {label}"))
            }
            (action, ..) => action.to_string(),
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let Some(run) = ctx.run else {
            return ToolOutcome::Failed("the page tool works only in a conversation of the Assist drawer".to_string());
        };
        let Some((factory, facade)) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
            .and_then(|factory| factory.entity().map(|facade| (factory, facade)))
        else {
            return ToolOutcome::Failed("the page tool runs only in a run's context".to_string());
        };
        let room = match ctx.spill.result_cap {
            0 => DEFAULT_MAX_CHARS,
            cap => cap.saturating_sub(AROUND).max(500),
        };
        let mut act = match PageAct::parse(&args, room) {
            Ok(act) => act,
            Err(problem) => return ToolOutcome::Failed(problem),
        };
        if let PageAct::Go { path, .. } = &act {
            if let Some(problem) = refused_go(ctx, &factory, path) {
                return ToolOutcome::Failed(problem);
            }
        }
        // the tab says what is not saved until its user was asked, whatever the model says they agreed to
        if let PageAct::Go { discard, .. } = &mut act {
            *discard = *discard && agreed_to_lose(&facade, &run.conversation_id);
        }
        let pictured = matches!(act, PageAct::Screenshot { .. });
        if pictured {
            if let Some(problem) = page_picture::refused(ctx, &factory, &facade) {
                return ToolOutcome::Failed(problem);
            }
        }
        let stamp = follow_stamp(&facade, &run.conversation_id);
        if pictured && stamp.client_id.is_none() {
            return page_picture::take(ctx, &args, None);
        }
        let Some(client_id) = stamp.client_id.clone() else {
            return ToolOutcome::Failed(format!(
                "No tab of the user's browser follows this conversation now, so their page cannot be reached. {USE_SCREEN}"
            ));
        };
        ask(ctx, &stamp, client_id, act.to_json())
    }

    /// What the tab answered, or why nothing came.
    fn resume(&self, ctx: &mut TurnContext<'_>, args: Json, input: &ToolInput) -> ToolOutcome {
        let Some(ended) = waits::Ended::of(input) else {
            return ToolOutcome::Failed("no answer came from the user's page".to_string());
        };
        let pictured = args["action"] == "screenshot";
        match ended.why {
            waits::Why::Over => {}
            // the server draws the page without the tab too
            waits::Why::Time | waits::Why::Lost if pictured => return page_picture::take(ctx, &args, None),
            waits::Why::Message => {
                return ToolOutcome::Failed(
                    "The user wrote before their page answered: read that first, then ask the page again if it is still \
                     wanted."
                        .to_string(),
                )
            }
            waits::Why::Time | waits::Why::Lost => {
                return ToolOutcome::Failed(format!(
                    "The user's page did not answer in {} seconds: its tab is closed, out of sight or of an older version. \
                     {USE_SCREEN}",
                    waits::PAGE_WAIT.as_secs()
                ))
            }
        }
        let found = &ended.found;
        if let Some(problem) = found["problem"].as_str() {
            // another tab now, or one from before it could answer this
            if pictured && matches!(problem, "elsewhere" | "failed") {
                return page_picture::take(ctx, &args, None);
            }
            return ToolOutcome::Failed(problem_text(problem, found));
        }
        if let Some(refused) = withheld_screen(found) {
            let what = if refused.is_empty() {
                "a part whose screen is not known, and they turned things off for agents".to_string()
            } else {
                format!("{refused}, which they turned off for agents")
            };
            return ToolOutcome::Failed(format!(
                "The user's page shows {what}, so it was not read. Do not work around it; tell the user, who can turn it back \
                 on in Assist settings."
            ));
        }
        if pictured {
            return page_picture::take(ctx, &args, Some(found));
        }
        let field = |key: &str| found[key].as_str().unwrap_or_default();
        let action = args
            .get("action")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        let text = format!("url: {}\ntitle: {}\n{}", field("path"), field("title"), field("text"));
        let told = (action == "go")
            .then(|| came_to(ctx, &args, field("path")))
            .flatten()
            .and_then(|page| screen_note::on_go(ctx, &page, true));
        ToolOutcome::Done(ToolResult {
            text: untrusted("page", &text),
            data: Some(json!({"action": action, "path": field("path"), "title": field("title")})),
            brief: found["elements"]
                .as_u64()
                .map(|count| super::title::counted(usize::try_from(count).unwrap_or(0), "element")),
            told,
            ..ToolResult::default()
        })
    }
}

/// Whether the user wrote or answered after their page was not left for what they had not saved there: in this run, or in
/// one of the two before it when the model ended with its question. What they had sent before that and a run took in only
/// then is no agreement, and a `go` that left the page since has used theirs up. When that cannot be read they did not.
pub(crate) fn agreed_to_lose(facade: &EntityFacade, conversation_id: &str) -> bool {
    crate::run::quietly(|| asked_and_answered(facade, conversation_id)).unwrap_or_else(|error| {
        tracing::error!("what the user of agent conversation {conversation_id} answered could not be read: {error}");
        false
    })
}

fn asked_and_answered(facade: &EntityFacade, conversation_id: &str) -> Result<bool, moqui_lib::error::Error> {
    use moqui_core::entity::Condition;
    use moqui_lib::object::Value;
    let runs: Vec<Value> = facade
        .find(crate::run::RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .select_field("agentRunId")
        .select_field("submittedDate")
        .order_by("submittedDate", true)
        .limit(3)
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| crate::text_of(row, "agentRunId").map(Value::string))
        .collect();
    let refused = facade
        .find(crate::run::TOOL_CALL)?
        .condition(Condition::is_in("agentRunId", runs.clone()))
        .eq("statusId", Value::string("AgtcFailed"))
        .condition(Condition::contains("resultSummary", Value::string(UNSAVED)))
        .order_by("endedDate", true)
        .limit(1)
        .disable_authz()
        .list()?;
    let Some(asked) = refused.values().first().and_then(|row| row.get("endedDate")).cloned() else {
        return Ok(false);
    };
    let went = facade
        .find(crate::run::TOOL_CALL)?
        .condition(Condition::is_in("agentRunId", runs.clone()))
        .condition(Condition::is_in(
            "toolName",
            ["page", "run_tool"].map(Value::string).to_vec(),
        ))
        .eq("statusId", Value::string("AgtcDone"))
        .condition(Condition::greater("endedDate", asked.clone()))
        .select_field("argumentsJson")
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| serde_json::from_str::<Json>(&crate::text_of(row, "argumentsJson")?).ok())
        // called by its own name, or through run_tool
        .any(|args| args["action"] == "go" || (args["name"] == "page" && args["parameters"]["action"] == "go"));
    if went {
        return Ok(false);
    }
    // a message to a run at work is dated by when it came, and one that starts a run by the run's start
    let sent = facade
        .find(crate::run::INPUT)?
        .condition(Condition::is_in("agentRunId", runs.clone()))
        .eq("inputKindEnumId", Value::string("AgikMessage"))
        .condition(Condition::greater("receivedDate", asked.clone()))
        .disable_authz()
        .count()?;
    if sent > 0 {
        return Ok(true);
    }
    let since: Vec<Value> = facade
        .find(crate::run::RUN)?
        .condition(Condition::is_in("agentRunId", runs.clone()))
        .condition(Condition::greater("submittedDate", asked.clone()))
        .select_field("agentRunId")
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| crate::text_of(row, "agentRunId").map(Value::string))
        .collect();
    if !since.is_empty() {
        let wrote = facade
            .find(crate::run::MESSAGE)?
            .condition(Condition::is_in("agentRunId", since))
            .eq("role", Value::string("user"))
            .disable_authz()
            .count()?;
        if wrote > 0 {
            return Ok(true);
        }
    }
    let answered = facade
        .find(crate::run::QUESTION)?
        .condition(Condition::is_in("agentRunId", runs))
        .eq("statusId", Value::string("AgqAnswered"))
        .condition(Condition::greater("answeredDate", asked))
        .disable_authz()
        .count()?;
    Ok(answered > 0)
}

/// Pause the call for what the tab `client_id` is asked.
fn ask(ctx: &TurnContext<'_>, stamp: &FollowStamp, client_id: String, mut request: Json) -> ToolOutcome {
    let asked = Asked {
        tool_call_id: ctx.call.tool_call_id.clone(),
        context_version: stamp.context_version,
        client_id,
    };
    request["toolCallId"] = json!(asked.tool_call_id);
    // with something turned off for agents the tab asks whether an act's screen may be worked, before it does it
    request["guarded"] = json!(moqui_core::user::withhold::withheld().is_some());
    stamp.apply(&mut request);
    ToolOutcome::Pause(waits::ask_page(&asked.key(), REQUEST, request))
}

/// Ask the user's tab to turn Mermaid `source` into shapes, for a screen's tool that draws them: Mermaid is laid out only in
/// a browser. None when no tab that answers follows the conversation. The wait ends as one of the `page` tool, with the
/// shapes in `found`.
pub(super) fn ask_shapes(ctx: &TurnContext<'_>, facade: &EntityFacade, source: &str) -> Option<ToolOutcome> {
    let run = ctx.run.filter(|_| ctx.caps.has(caps::PAGE))?;
    let stamp = follow_stamp(facade, &run.conversation_id);
    let client_id = stamp.client_id.clone()?;
    Some(ask(
        ctx,
        &stamp,
        client_id,
        json!({"action": "mermaid", "source": source}),
    ))
}

/// The page a `go` came to, which the tab said is at `path`: with the parameters the conversation's own screen took from
/// the tab's page state, else those of the path asked for.
fn came_to(ctx: &TurnContext<'_>, args: &Json, path: &str) -> Option<ScreenBinding> {
    let none = std::collections::BTreeMap::new();
    let page = ScreenBinding::new(path, &none)?;
    let conversation_id = &ctx.run?.conversation_id;
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()?;
    let kept = crate::run::quietly(|| screen::load_state(&facade, conversation_id))
        .ok()
        .flatten()
        .and_then(|state| ScreenBinding::new(&state.path, &state.parameters));
    let asked = || ScreenBinding::new(args["path"].as_str()?, &none);
    let same = |found: &ScreenBinding| found.path == page.path;
    kept.filter(same)
        .or_else(|| asked().filter(same))
        .or(Some(page.clone()))
}

pub(super) const USE_SCREEN: &str =
    "Use the screen tool, which works a page of its own, and tell the user in words where to look.";

/// How the refusal begins of a `go` that would lose what the user has not saved.
const UNSAVED: &str = "The user has unsaved input on their page";

/// What the tab could not do ([`crate::assist::page`] lets only these codes in), for the model.
fn problem_text(problem: &str, found: &Json) -> String {
    let detail = || match found["detail"].as_str().unwrap_or_default() {
        "" => String::new(),
        detail => format!(" ({})", untrusted("page", detail)),
    };
    match problem {
        "write" => format!(
            "Not done: this would send something that may write{}, and Assist never does that from the user's own page. {} Or \
             make the change with the screen tool, where it waits for approval.",
            detail(),
            if found["pointed"].as_bool() == Some(true) {
                "The button is marked for the user: tell them to press it when the page is right."
            } else {
                "Leave it to the user: point at it and say what to press."
            }
        ),
        "unknown" => format!(
            "Not done: what this does cannot be told from the page{}, so it counts as a write, which is never sent from the \
             user's own page. Leave it to the user (point at it), or use the screen tool.",
            detail()
        ),
        "link" => format!(
            "Not done: this leads to another screen. Use action go with its path: {}",
            untrusted("page", found["path"].as_str().unwrap_or_default())
        ),
        "leave" => format!(
            "Not done: this leaves the application or opens another window or a file{}. Point at it and leave it to the user.",
            detail()
        ),
        "refused" => format!(
            "What this loads tried to write, and the server refused it, so the page may not show now. {USE_SCREEN} Or ask the user \
             to press it."
        ),
        "secret" => "Not done: a secret field is for the user alone to fill.".to_string(),
        "disabled" => "Not done: it is disabled or read only now.".to_string(),
        "kind" => format!("Not done: that act does not fit this element{}.", detail()),
        "choice" => format!("Not done: there is no such option. The options:{}", detail()),
        "withheld" => "Not done: the user turned this screen off for agents. Do not work around it; tell the user, who can turn \
                       it back on in Assist settings."
            .to_string(),
        "changed" => "The user went to another page meanwhile, so this was not done. Read the page again.".to_string(),
        "elsewhere" => format!("The user went on in another tab meanwhile, so this was not done. {USE_SCREEN}"),
        "gone" => {
            "That element is not on the page any more (the page was drawn again, or the ref is of another page). Read \
                   the page again for new refs."
                .to_string()
        }
        "hidden" => {
            "That element is not shown now (in a closed menu, tab or section). Read the page again, or tell the user \
                     in words where it is."
                .to_string()
        }
        "closed" => "That part of the page is kept from agents.".to_string(),
        "off" => {
            format!("The user turned Follow on this page off, so Assist does not move or mark their page. {USE_SCREEN}")
        }
        "loading" => "The user's page is still loading, so it was not read. Try again.".to_string(),
        "unsaved" => {
            let names: Vec<&str> = found["forms"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect();
            format!(
                "{UNSAVED}, so it stays as it is: {}. Ask them first; go with discard: true only when they answered that \
                 they agree to lose it, or use the screen tool.",
                untrusted("page", &names.join("; "))
            )
        }
        "busy" => {
            "The user is working on their page, so nothing was done to it. Tell them in words where to look, or try \
                   again later."
                .to_string()
        }
        "path" => "The user's page refused that path.".to_string(),
        _ => format!("The user's page could not do that. {USE_SCREEN}"),
    }
}

/// Why a `go` asks the page for nothing: no screen, or one the agent may not open.
fn refused_go(ctx: &TurnContext<'_>, factory: &Arc<ExecutionContextFactory>, path: &str) -> Option<String> {
    if let Err(refused) = screen::refused_screen_path(factory, path) {
        let near = if refused.missing {
            super::apps::nearest_screens(ctx, path, 3)
        } else {
            Vec::new()
        };
        return Some(if near.is_empty() {
            refused.message
        } else {
            format!("{}. Did you mean {}?", refused.message, near.join(", "))
        });
    }
    (!may_open(factory, path))
        .then(|| format!("{path} may not be opened by the user, or they turned it off for agents"))
}

/// Whether the current user, narrowed as the run is, may open the screen at `path`.
fn may_open(factory: &Arc<ExecutionContextFactory>, path: &str) -> bool {
    let bare = path.split(['?', '#']).next().unwrap_or(path);
    matches!(
        moqui_core::screen::path_decision(factory, &screen::root_screen(factory), bare),
        Ok(moqui_core::screen::PathDecision::Permitted)
    )
}

/// The first screen of the page that the user turned off for agents: its own, or one loaded in a part of it. With
/// nothing turned off the user's own access has decided already, so nothing is checked.
pub(crate) fn withheld_screen(found: &Json) -> Option<String> {
    let screens = std::iter::once(&found["path"]).chain(found["parts"].as_array().into_iter().flatten());
    withheld_among(screens.filter_map(Json::as_str))
}

/// The first of the screens `paths` that the user turned off for agents; one that is not known (an empty path) counts as
/// such when anything is turned off.
pub(super) fn withheld_among<'a>(mut paths: impl Iterator<Item = &'a str>) -> Option<String> {
    moqui_core::user::withhold::withheld()?;
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))?;
    paths.find(|path| !may_open(&factory, path)).map(str::to_string)
}

crate::submit_tool!(PageTool);
