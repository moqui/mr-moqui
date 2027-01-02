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

//! The `screen` tool (plans/archive/LLM-A2A-Assist.md 7.3, 7.4, 7.7): the apps as the user, through the run's screen session
//! ([`crate::screen`]). One call runs its steps in order, `go`, `set`, `find`, `do` and `key`, and a failed step
//! stops the rest; with none it looks again. A filter in one call (`set` and `do` Find) whose set named a field out of
//! reach before the list's find was open runs again with the find open. The answer is the screen as text, `--- ok` or
//! `--- error <why>` last, with a `did you mean:` clause for a name that finds no element.
//!
//! Every render of the session is fenced and its writes are held. A press that writes becomes an approval
//! ([`crate::approval`], plan 4.8): the precheck (the agent's policy lets it write, its role group permits the
//! transition, the user may run it, since the gate holds a write before the transition's own check, and a press of an
//! edit form that changed none of its filled fields is said back once instead of proposed), the snapshot
//! (the changed fields, current against proposed, titled from the tui labels), the `AgentApproval` row bound to the
//! held request's canonical hash, and a pause. The call resumes with the decision: approved, the screen is rendered
//! again and compared with the originals (a change meanwhile is a conflict), and the exact request is sent again
//! under the approval's grant ([`ScreenSessions::execute_approved`]); rejected, the feedback is the result; edited in
//! the screen, the user's own save is. When the user's page follows (the drawer's `screen.follow`), the session's
//! follow events are stored events of the run. The session's state is kept on the conversation after each call, so a
//! later run or another node opens where this one stood.
//!
//! An agent with `screenPaths` is kept to those screens ([`AgentDef::may_be_at`]): a `go` elsewhere runs nothing, and
//! what a press, a key or the user's own page led to elsewhere is not told, kept or followed.

use std::sync::Arc;

use serde_json::{json, Value as Json};

use super::schema::{object, Property};
use super::screen_tool::{ScreenBinding, HIDDEN};
use super::{caps, AgentTool, Classification, ToolInput, ToolOutcome, ToolResult, ToolSpec};
use crate::approval::{self, ApprovalRequest, ChangeRow, HandoffTarget, PreviewMode, Requested, Resumed, TargetKind};
use crate::assist::FollowStamp;
use crate::run::context::{AgentDef, ScreenHandle, TurnContext};
use crate::run::screen_note;
use crate::screen::{
    self, ApprovalGrant, FieldChange, OpenSpec, PendingWrite, PostedOrigin, PostedValue, ScreenAnswer, ScreenCommand,
    ScreenError, ScreenSessions, ScreenState, StateWriter,
};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};

const NAME: &str = "screen";

pub struct ScreenTool(ToolSpec);

impl Default for ScreenTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Use the apps as the user: open a screen, fill fields, press buttons, links and rows. Steps run in order go, \
             set, find, do; none looks again. Answers the screen as text (focus in [[ ]]), then --- ok or --- error and \
             why. A write waits for approval. To filter: do Find, set its fields, do Find; set a dialog's fields after \
             do on its button.",
            object(&[
                Property::optional("go", "string", "A screen path, with ?query"),
                Property::optional("set", "object", "{element: value}; an element is its label, id or #n"),
                Property::optional("find", "string", "Text to move to"),
                Property::optional("do", "string", "A button, link, list row or menu to press"),
                Property::optional("key", "string", "Keys (Enter, F10) when no element fits"),
                Property::optional("elements", "boolean", "Add the list of elements"),
                Property::optional("rows", "integer", "Screen rows, 30 default, 100 max"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::SCREEN]);
        // A held write becomes an approval the run waits for, so it never runs beside other reads.
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for ScreenTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    /// What it does, in the order it is done: the press on the page it opens, else the page; the fields it fills, by
    /// name only.
    fn title(&self, args: &Json) -> Option<String> {
        let text = |key| super::title::text(args, key);
        let mut did: Vec<String> = Vec::new();
        if let Some(fields) = args
            .get("set")
            .and_then(Json::as_object)
            .filter(|fields| !fields.is_empty())
        {
            let names: Vec<String> = fields.keys().cloned().collect();
            did.push(format!("fill {}", super::title::names(&names, 3)));
        }
        did.extend(text("find").map(|words| format!("find \"{words}\"")));
        did.extend(text("do").map(str::to_string));
        did.extend(text("key").map(|keys| format!("keys {keys}")));
        let did = did.join(", ");
        Some(match (did.is_empty(), text("go")) {
            (true, Some(path)) => path.to_string(),
            (false, Some(path)) => format!("{did} on {path}"),
            (true, None) => "read the screen".to_string(),
            (false, None) => did,
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let Some(sessions) = screen::sessions() else {
            return ToolOutcome::Failed("screens are not available on this server".to_string());
        };
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return ToolOutcome::Failed("the screen tool runs only in a run's context".to_string());
        };
        let mut command = match command_of(&args) {
            Ok(command) => command,
            Err(problem) => return ToolOutcome::Failed(problem),
        };
        // judged before the path is looked up, so that nothing is said of what is there
        if command.go.as_deref().is_some_and(|path| !ctx.agent.may_be_at(path)) {
            return elsewhere(ctx.agent);
        }
        command.agent_id.clone_from(&ctx.agent.agent_id);
        command.run_id = ctx.run.map(|run| run.run_id.clone());
        // a go that is not a screen the user may open runs nothing: the screen as it is, and why, with the nearest
        // screens of the user's menus when the path names none (as the data tool's no_screen does)
        let refused = command.go.as_deref().and_then(|path| {
            screen::refused_screen_path(&factory, path).err().map(|refused| {
                let mut near = if refused.missing {
                    super::apps::nearest_screens(ctx, path, 3)
                } else {
                    Vec::new()
                };
                near.retain(|path| ctx.agent.may_be_at(path));
                if near.is_empty() {
                    refused.message
                } else {
                    format!("{}. Did you mean {}?", refused.message, near.join(", "))
                }
            })
        });
        if refused.is_some() {
            command = ScreenCommand {
                agent_id: command.agent_id,
                run_id: command.run_id,
                rows: command.rows,
                ..ScreenCommand::default()
            };
        }
        let follow = ctx.caps.has(caps::SCREEN_FOLLOW);
        // the follow owner and its page version as the command starts: a page the user moved on from since drops what
        // this command makes
        let stamp = follow.then(|| follow_stamp_of(&factory, ctx)).flatten();
        let Some(handle) = ctx.screen.as_deref_mut() else {
            return ToolOutcome::Failed("this run has no screen session".to_string());
        };
        let mut answer = match run_command(
            &factory,
            sessions.as_ref(),
            handle,
            ctx.user,
            ctx.agent,
            follow,
            &command,
        ) {
            Ok(answer) => answer,
            Err(error) => return ToolOutcome::Failed(error.to_string()),
        };
        if !is_shown(ctx.agent, &answer) {
            return elsewhere(ctx.agent);
        }
        // a filter in one call (`set` its find fields, `do` Find): the set ran before the list's find was open and
        // named a field out of reach, so the find opens first and the set and the press run again, the description's
        // steps (do Find, set its fields, do Find)
        if refused.is_none() && !answer.ok && filters_before_its_find(&command, &answer.text) {
            let open = ScreenCommand {
                agent_id: command.agent_id.clone(),
                run_id: command.run_id.clone(),
                press: command.press.clone(),
                rows: command.rows,
                ..ScreenCommand::default()
            };
            let opened = run_command(&factory, sessions.as_ref(), handle, ctx.user, ctx.agent, follow, &open);
            if opened.as_ref().is_ok_and(|opened| !is_shown(ctx.agent, opened)) {
                return elsewhere(ctx.agent);
            }
            if let Some(opened) = opened.ok().filter(|opened| opened.ok && opened.held.is_none()) {
                let again = ScreenCommand {
                    go: None,
                    ..command.clone()
                };
                let retried = run_command(&factory, sessions.as_ref(), handle, ctx.user, ctx.agent, follow, &again);
                if retried.as_ref().is_ok_and(|retried| !is_shown(ctx.agent, retried)) {
                    return elsewhere(ctx.agent);
                }
                let mut events = std::mem::take(&mut answer.follow);
                events.extend(opened.follow.iter().cloned());
                // the session now has the find open: an answer that is not the retried one is the opened one, with why
                answer = match retried {
                    Ok(mut retried) if retried.held.is_none() => {
                        events.append(&mut retried.follow);
                        retried
                    }
                    // the find's values set and its press held: the session stands where the retried answer says
                    Ok(mut retried) => {
                        events.append(&mut retried.follow);
                        ScreenAnswer {
                            ok: false,
                            text: replace_outcome(
                                &opened.text,
                                "--- error the find opened, and pressing Find would write, so nothing ran",
                            ),
                            state: retried.state,
                            ..opened
                        }
                    }
                    // the screen session failed: no answer says where it stands, so the opened one's state is kept
                    Err(error) => ScreenAnswer {
                        ok: false,
                        text: replace_outcome(
                            &opened.text,
                            &format!("--- error the find opened, and then the screen session failed: {error}"),
                        ),
                        ..opened
                    },
                };
                answer.follow = events;
            }
        }
        // a record's text cannot write a block of the server's, such as the screen's tools told after it
        answer.text = crate::prompt::elide_markers(&answer.text);
        if let Some(problem) = refused {
            answer.ok = false;
            answer.text = replace_outcome(&answer.text, &format!("--- error {problem}"));
        }
        let conversation_id = handle.conversation_id.clone();
        // the unchanged press said back last, read before this answer's state takes its place; `None` when it could
        // not be read, and then the press goes on to its approval
        let said_unchanged = if answer.held.as_ref().is_some_and(unchanged_candidate) {
            said_unchanged(&factory, &conversation_id)
        } else {
            Some(None)
        };
        keep_state(ctx, &factory, &conversation_id, &answer.state);
        let told = (answer.held.is_none())
            .then(|| told_of(ctx, &answer, command.go.is_some()))
            .flatten();
        // the lessons of the screen it went to (plan 7.5): the approved ones and the user's own, wrapped as untrusted
        if command.go.is_some() && answer.held.is_none() {
            add_lessons(ctx, &mut answer.text, &answer.path);
        }
        if follow {
            emit_follow(ctx, &answer.follow, stamp.as_ref());
        }
        match answer.held.take() {
            Some(write) => held_write(ctx, &factory, &answer, &write, said_unchanged),
            None => ToolOutcome::Done(ToolResult {
                text: answer.text.clone(),
                data: Some(
                    json!({"ok": answer.ok, "path": answer.path, "parameters": answer.parameters,
                    "title": answer.title}),
                ),
                told,
                ..ToolResult::default()
            }),
        }
    }

    /// The decision came: an approved write runs, anything else is what the model reads.
    fn resume(&self, ctx: &mut TurnContext<'_>, _args: Json, _input: &ToolInput) -> ToolOutcome {
        let view = match approval::for_call(ctx) {
            Ok(Some(view)) => view,
            Ok(None) => return ToolOutcome::Failed("this call has no approval to go on with".to_string()),
            Err(error) => return ToolOutcome::Failed(format!("the approval could not be read: {error}")),
        };
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return ToolOutcome::Failed("the screen tool runs only in a run's context".to_string());
        };
        match approval::resumed(&view) {
            Ok(Resumed::Approved) => execute(ctx, &factory, &view),
            Ok(Resumed::Waiting(pause)) => ToolOutcome::Pause(pause),
            Ok(Resumed::HandedOff(text)) => {
                // the user's own save changed the screen the session shows: it reads it again
                if let Ok(write) = serde_json::from_value::<PendingWrite>(view.args.clone()) {
                    refresh(ctx, &factory, &write);
                }
                ToolOutcome::text(text)
            }
            Ok(Resumed::Done(text)) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::Failed(format!("the approval could not be read: {error}")),
        }
    }
}

/// Whether the agent may be told of `answer`: the session stands on one of its screens, with nothing of another over
/// it.
fn is_shown(agent: &AgentDef, answer: &ScreenAnswer) -> bool {
    agent.screen_paths.is_empty() || (agent.may_be_at(&answer.path) && !answer.over)
}

/// The answer of a call that asked for, or came to, a screen the agent may not be at: where it may be, and nothing
/// else. The session stays where it is, and a `go` to one of those takes it from there.
fn elsewhere(agent: &AgentDef) -> ToolOutcome {
    ToolOutcome::Failed(format!(
        "This agent works only in the screens under {}. This is not one of them, so nothing of it is told: go to one of \
         those.",
        agent.screen_paths.join(", ")
    ))
}

/// The tools of the page an answer came to, by a `go` or by a press that led there.
fn told_of(ctx: &TurnContext<'_>, answer: &ScreenAnswer, went: bool) -> Option<Box<screen_note::Told>> {
    let page = ScreenBinding::new(&answer.path, &answer.parameters)?;
    screen_note::on_go(ctx, &page, went)
}

/// Keep the session's state for the conversation: a step writes it only while its node holds the run's lease, a
/// call with no run only for its own user. A state with no path (a write run with no session) is not kept. Answers
/// whether it was stored.
fn keep_state(
    ctx: &TurnContext<'_>,
    factory: &ExecutionContextFactory,
    conversation_id: &str,
    state: &ScreenState,
) -> bool {
    if state.path.is_empty() {
        return false;
    }
    let Some(facade) = factory.entity() else {
        return false;
    };
    let writer = match ctx.run {
        Some(run) => StateWriter::Run {
            run_id: &run.run_id,
            holder: ctx.events.holder(),
        },
        None => StateWriter::Owner(&ctx.user.user_id),
    };
    match screen::store_state(&facade, conversation_id, writer, state) {
        Ok(()) => true,
        Err(error) => {
            tracing::error!("the screen state of conversation {conversation_id} was not kept: {error}");
            false
        }
    }
}

/// The conversation's live session on this node, if it has one.
fn session_of(ctx: &TurnContext<'_>, sessions: &dyn ScreenSessions) -> String {
    match ctx.screen.as_deref() {
        Some(handle) if !handle.session_id.is_empty() => handle.session_id.clone(),
        Some(handle) => sessions
            .find(&ctx.user.user_id, &handle.conversation_id)
            .unwrap_or_default(),
        None => String::new(),
    }
}

/// The text of a held write that will not become an approval: the screen as it is, and why, with nothing saved.
fn refused(answer: &ScreenAnswer, why: &str) -> ToolOutcome {
    ToolOutcome::Done(ToolResult {
        text: replace_outcome(&answer.text, &format!("--- error {why}")),
        data: Some(
            json!({"ok": false, "path": answer.path, "parameters": answer.parameters, "title": answer.title,
            "approval": "refused"}),
        ),
        ..ToolResult::default()
    })
}

/// A write the gate held: its precheck, then its approval. A write that would be refused is an error the model can
/// act on, never a card the user cannot approve.
fn held_write(
    ctx: &mut TurnContext<'_>,
    factory: &ExecutionContextFactory,
    answer: &ScreenAnswer,
    write: &PendingWrite,
    said_unchanged: Option<Option<String>>,
) -> ToolOutcome {
    let transition = write.transition().to_string();
    let location = write.held["screenLocation"].as_str().unwrap_or_default().to_string();
    let path = write.url.split('?').next().unwrap_or(&write.url).to_string();
    // the agent's role group bounds what it may do, the transition included
    let groups = ctx.agent.role_groups();
    if !groups.is_empty() {
        let action = write.held["authzAction"].as_str().unwrap_or("all").to_string();
        let name = format!("{location}/{transition}");
        match moqui_core::user::group_permits(&groups, "AT_XML_SCREEN_TRANS", &name, &action) {
            Ok(true) => {}
            Ok(false) => {
                return refused(
                    answer,
                    &format!("this agent's role does not permit {transition}, so nothing was saved"),
                )
            }
            Err(error) => {
                tracing::error!("whether the role group permits {name} could not be read: {error}");
                return refused(
                    answer,
                    &format!("{transition} could not be checked, so nothing was saved"),
                );
            }
        }
    }
    // the gate held the write before the transition's own permission check: the user's permission is checked here,
    // and a refusal says what the user turned off in Assist settings or what would grant it
    match super::discover::path_access(factory, &screen::root_screen(factory), &path) {
        Ok(super::discover::Access::Permitted) => {}
        Ok(access) => return refused(answer, &not_allowed(&transition, &access)),
        Err(error) => {
            return refused(
                answer,
                &format!("{transition} could not be checked ({error}), so nothing was saved"),
            )
        }
    }
    // a press of a record's edit form that shows no change would save the record as it was, and ask the user to
    // approve nothing: said once, so the agent sets what it means to change; the same press again goes on. The mark is
    // kept with the conversation's screen state, so another node or a rebuilt session reads it. It fails open: a mark
    // that could not be read or stored is no say-back, or a save as it is would never reach its approval
    let caller = ctx
        .run
        .map_or_else(|| ctx.user.user_id.clone(), |run| run.run_id.clone());
    if let Some(key) = said_unchanged.and_then(|earlier| say_back_unchanged(write, &caller, earlier.as_deref())) {
        let conversation_id = ctx.screen.as_deref().map(|handle| handle.conversation_id.clone());
        let stored = conversation_id.is_some_and(|conversation_id| {
            let state = ScreenState {
                said_unchanged: Some(key),
                ..answer.state.clone()
            };
            keep_state(ctx, factory, &conversation_id, &state)
        });
        if stored {
            return refused(answer, &unchanged(&transition, &write.prefilled));
        }
    }
    let redact_keys = crate::facade(factory).conf().content_log.redact_keys.clone();
    let request = approval_request(answer, write, &redact_keys);
    match approval::request(ctx, &request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Refused(why) => refused(answer, &why),
        Requested::Denied(why) => ToolOutcome::Failed(why),
        Requested::Approved(grant) => {
            // a background agent's policy approved it: it runs now
            let view = factory
                .entity()
                .and_then(|facade| crate::run::quietly(|| approval::load(&facade, &grant.approval_id)).ok())
                .flatten();
            match view {
                Some(view) => execute(ctx, factory, &view),
                None => refused(answer, "the approval could not be read, so nothing was saved"),
            }
        }
    }
}

/// Whether a held write could be an unchanged press of a record's edit form: a form that came filled, an update
/// transition by its name (`update…`, `store…`, `edit…`; an action such as a test or a send is never one), no change
/// the session saw, and no password field changed (the session flags one, never shows it).
fn unchanged_candidate(write: &PendingWrite) -> bool {
    let transition = write.transition().to_ascii_lowercase();
    write.changes.is_empty()
        && !write.hidden_changes
        && !write.prefilled.is_empty()
        && ["update", "store", "edit"]
            .iter()
            .any(|verb| transition.starts_with(verb))
}

/// The key of an unchanged press: the caller (a run, else a user), the transition, the form it posted and the screen's
/// parameters (the record). Not the request's hash, which a time default or a rebuilt session changes.
fn unchanged_key(caller: &str, write: &PendingWrite) -> String {
    let location = write.held["screenLocation"].as_str().unwrap_or_default();
    let parameters: Vec<String> = write
        .parameters
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!(
        "{caller} {location}#{} {} {}",
        write.transition(),
        write.form,
        parameters.join("&")
    )
}

/// The key to say an unchanged press back with, or `None` to go on: not a candidate, or the same press said back
/// last (`said_unchanged`, the conversation's mark).
fn say_back_unchanged(write: &PendingWrite, caller: &str, said_unchanged: Option<&str>) -> Option<String> {
    if !unchanged_candidate(write) {
        return None;
    }
    let key = unchanged_key(caller, write);
    (said_unchanged != Some(key.as_str())).then_some(key)
}

/// The unchanged press the screen tool said back last in the conversation, from its kept screen state.
fn said_unchanged(factory: &ExecutionContextFactory, conversation_id: &str) -> Option<Option<String>> {
    let facade = factory.entity()?;
    match screen::load_state(&facade, conversation_id) {
        Ok(state) => Some(state.and_then(|state| state.said_unchanged)),
        Err(error) => {
            tracing::error!("the screen state of conversation {conversation_id} could not be read: {error}");
            None
        }
    }
}

/// Why a press of an edit form that shows no change proposed nothing, with the fields it could change.
fn unchanged(transition: &str, prefilled: &[String]) -> String {
    let shown: Vec<&str> = prefilled.iter().take(4).map(String::as_str).collect();
    let more = if prefilled.len() > shown.len() { ", …" } else { "" };
    format!(
        "the form's fields show no change from what it came with ({}{more}), so {transition} was not proposed: set \
         the fields to change in the same call as the press. To save the form as it is, press it again",
        shown.join(", ")
    )
}

/// Why a held write the user may not run saved nothing: what they turned off for agents in Assist settings, or what
/// would grant it.
fn not_allowed(transition: &str, access: &super::discover::Access) -> String {
    use super::discover::Access;
    let key = super::discover::key_note();
    match access {
        Access::Off(what) => format!(
            "the user turned off {what} for agents in Assist settings, so nothing was saved; tell the user they can \
             turn it back on there"
        ),
        Access::Needs(grants) if !grants.is_empty() => format!(
            "the user is not allowed to run {transition} ({grants} would grant it){key}; that is the answer about \
             permission, and nothing was saved"
        ),
        _ => format!(
            "the user is not allowed to run {transition}{key}; that is the answer about permission, and nothing was saved"
        ),
    }
}

/// The most values of a form, as the page had them, that a card lists; one more row says how many others there are.
const AS_IT_WAS_ROWS: usize = 40;

/// The rows of a held write's card for what it posts besides the changed fields, each saying where it comes from. What the
/// page's address gives, and that a password was set, is always shown; hidden fields and a button's own parameters are under
/// Details, named on the fold, unless no field was changed and they are all the write says; the form's other fields are
/// under Details. A secret's value is hidden.
fn posted_rows(write: &PendingWrite, redact_keys: &[String]) -> Vec<ChangeRow> {
    let row = |posted: &PostedValue| {
        let secret = super::data::credential_name(&posted.field, redact_keys);
        let proposed = match posted.origin {
            PostedOrigin::Password => "set".to_string(),
            _ if secret => HIDDEN.to_string(),
            _ => super::title::without_secrets(&posted.value, redact_keys),
        };
        let folded = match posted.origin {
            PostedOrigin::Address | PostedOrigin::Password => false,
            PostedOrigin::Hidden => !write.changes.is_empty(),
            PostedOrigin::AsItWas => true,
        };
        ChangeRow {
            field: posted.field.clone(),
            label: if posted.label.is_empty() {
                posted.field.clone()
            } else {
                posted.label.clone()
            },
            current: String::new(),
            proposed,
            origin: posted.origin.as_str().to_string(),
            folded,
            more: folded && posted.origin == PostedOrigin::Hidden,
        }
    };
    let (kept, said): (Vec<&PostedValue>, Vec<&PostedValue>) = write
        .posted
        .iter()
        .partition(|posted| posted.origin == PostedOrigin::AsItWas);
    let mut rows: Vec<ChangeRow> = said.into_iter().map(row).collect();
    rows.extend(kept.iter().take(AS_IT_WAS_ROWS).copied().map(row));
    if kept.len() > AS_IT_WAS_ROWS {
        rows.push(ChangeRow {
            label: "Other fields".to_string(),
            proposed: (kept.len() - AS_IT_WAS_ROWS).to_string(),
            origin: PostedOrigin::AsItWas.as_str().to_string(),
            folded: true,
            ..ChangeRow::default()
        });
    }
    rows
}

/// A change as its card shows it: both values with the secrets in them taken out, and of a field that is a secret only
/// whether there is a value and that another is set, as of a password.
fn change_row(change: &FieldChange, redact_keys: &[String]) -> ChangeRow {
    let (current, proposed) = if super::data::credential_name(&change.field, redact_keys) {
        let proposed = match (change.original.is_empty(), change.proposed.is_empty()) {
            (_, true) => "",
            (true, false) => "set",
            (false, false) => "set to another value",
        };
        let current = if change.original.is_empty() { "" } else { HIDDEN };
        (current.to_string(), proposed.to_string())
    } else {
        let shown = |value: &str| super::title::without_secrets(value, redact_keys);
        (shown(&change.original), shown(&change.proposed))
    };
    ChangeRow {
        field: change.field.clone(),
        label: change.label.clone(),
        current,
        proposed,
        ..ChangeRow::default()
    }
}

/// The approval a held write asks for: the held request as its arguments, the changed fields and what else it posts
/// ([`posted_rows`]) as the snapshot, the screen and the form for an Edit in screen.
fn approval_request(answer: &ScreenAnswer, write: &PendingWrite, redact_keys: &[String]) -> ApprovalRequest {
    let transition = write.transition().to_string();
    let location = write.held["screenLocation"].as_str().unwrap_or_default().to_string();
    let changes: Vec<ChangeRow> = write
        .changes
        .iter()
        .map(|change| change_row(change, redact_keys))
        .collect();
    let screen_title = answer.title.rsplit(" ▸ ").next().unwrap_or_default().trim().to_string();
    let summary = if screen_title.is_empty() {
        transition.clone()
    } else {
        format!("{transition} on {screen_title}")
    };
    let extra_path: Vec<String> = write.held["extraPath"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_string)
        .collect();
    let edits = !changes.is_empty();
    let changes = [changes, posted_rows(write, redact_keys)].concat();
    let handoff = (!write.form.is_empty() && edits).then(|| HandoffTarget {
        path: write.path.clone(),
        parameters: write.parameters.clone(),
        form: write.form.clone(),
        screen_location: location.clone(),
        transition: transition.clone(),
        extra_path,
        fields: write.fields.keys().cloned().collect(),
    });
    ApprovalRequest {
        target_kind: TargetKind::Screen,
        target_name: format!("{location}#{transition}"),
        classification: Classification::Write,
        args: serde_json::to_value(write).unwrap_or(Json::Null),
        summary,
        changes,
        snapshot: json!({"path": write.path, "parameters": write.parameters, "element": write.element,
            "service": write.held.get("service")}),
        record_refs: json!({"path": write.path, "parameters": write.parameters}),
        preview: PreviewMode::OnDemand,
        handoff,
        always_asks: false,
        outside_read: false,
        place: approval::ActPlace::Live,
        kept: Json::Null,
        sign_in: approval::SignIn::None,
        plan_allows: None,
        asks: None,
        facts: json!({"screen": write.path, "transition": transition, "service": write.held.get("service")}),
        document: None,
    }
}

/// Run an approved held write: the conflict check first (the screen rendered again and its values compared with the
/// originals), then the exact request under the approval's grant, then the result recorded on the approval.
fn execute(ctx: &mut TurnContext<'_>, factory: &ExecutionContextFactory, view: &approval::ApprovalView) -> ToolOutcome {
    let write: PendingWrite = match serde_json::from_value(view.args.clone()) {
        Ok(write) => write,
        Err(error) => return ToolOutcome::Failed(format!("the approved write does not read: {error}")),
    };
    let Some(sessions) = screen::sessions() else {
        return ToolOutcome::Failed("screens are not available on this server, so nothing was saved".to_string());
    };
    let transition = write.transition().to_string();
    let owner = ctx.user.user_id.clone();
    let session_id = session_of(ctx, sessions.as_ref());
    match sessions.recheck(&session_id, &owner, &write) {
        Ok(mut conflicts) if !conflicts.is_empty() => {
            // the values as the card showed them: a secret's are neither told nor kept
            let redact_keys = crate::facade(factory).conf().content_log.redact_keys.clone();
            for conflict in &mut conflicts {
                let secret = super::data::credential_name(&conflict.field, &redact_keys);
                for value in [&mut conflict.original, &mut conflict.current, &mut conflict.proposed] {
                    if secret && !value.is_empty() {
                        *value = HIDDEN.to_string();
                    } else {
                        *value = super::title::without_secrets(value, &redact_keys);
                    }
                }
            }
            let changed: Vec<String> = conflicts
                .iter()
                .map(|conflict| {
                    format!(
                        "{} is {} now (it was {}, you proposed {})",
                        if conflict.label.is_empty() {
                            &conflict.field
                        } else {
                            &conflict.label
                        },
                        conflict.current,
                        conflict.original,
                        conflict.proposed
                    )
                })
                .collect();
            approval::conflict(
                ctx,
                &view.approval_id,
                &serde_json::to_value(&conflicts).unwrap_or(Json::Null),
            );
            return ToolOutcome::text(format!(
                "The record changed after {transition} was proposed, so nothing was saved: {}. Read the screen again \
                 and propose the write anew if it is still wanted.",
                changed.join(", ")
            ));
        }
        Ok(_) => {}
        Err(error) => {
            return ToolOutcome::text(format!(
                "The screen of {transition} could not be checked again ({error}), so nothing was saved."
            ))
        }
    }
    let grant = match approval::begin(ctx, &view.approval_id, &view.args) {
        Ok(grant) => grant,
        Err(why) => return ToolOutcome::text(why),
    };
    let screen_grant = ApprovalGrant {
        approval_id: grant.approval_id.clone(),
        args_hash: write.args_hash.clone(),
        agent_id: ctx.agent.agent_id.clone(),
        run_id: ctx.run.map(|run| run.run_id.clone()),
    };
    match sessions.execute_approved(&session_id, &owner, &write, &screen_grant) {
        Ok(mut answer) => {
            // a save may answer with a secret it made, in a message ("token: …"): the user reads it in their own page
            let llm = crate::facade(factory);
            answer.text = super::title::without_secrets(&answer.text, &llm.conf().content_log.redact_keys);
            answer.text = crate::prompt::elide_markers(&answer.text);
            if !is_shown(ctx.agent, &answer) {
                // where the save led is a screen the agent may not be at: it is told how the save came out, no more
                answer = ScreenAnswer {
                    ok: answer.ok,
                    text: answer.text.rsplit('\n').next().unwrap_or_default().to_string(),
                    ..ScreenAnswer::default()
                };
            }
            approval::finish(
                ctx,
                &grant.approval_id,
                answer.ok,
                &json!({"ok": answer.ok, "path": answer.path, "text": super::format::cut(&answer.text, 2000)}),
            );
            let mut told = None;
            if let Some(conversation_id) = ctx.screen.as_deref().map(|handle| handle.conversation_id.clone()) {
                keep_state(ctx, factory, &conversation_id, &answer.state);
                told = told_of(ctx, &answer, false);
            }
            if ctx.caps.has(caps::SCREEN_FOLLOW) {
                let stamp = follow_stamp_of(factory, ctx);
                emit_follow(ctx, &answer.follow, stamp.as_ref());
            }
            let line = if answer.ok {
                format!("The user approved {transition}, and it was saved.")
            } else {
                format!("The user approved {transition}, but the save reported an error, below.")
            };
            ToolOutcome::Done(ToolResult {
                text: format!("{line}\n{}", answer.text),
                data: Some(
                    json!({"ok": answer.ok, "path": answer.path, "parameters": answer.parameters, "title": answer.title,
                    "approval": if answer.ok { "executed" } else { "failed" }, "approvalId": grant.approval_id}),
                ),
                told,
                ..ToolResult::default()
            })
        }
        Err(error) => {
            approval::finish(ctx, &grant.approval_id, false, &json!({"error": error.to_string()}));
            ToolOutcome::text(format!(
                "The user approved {transition}, but it did not run ({error}), so nothing was saved."
            ))
        }
    }
}

/// Lessons a screen answer shows: up to this many.
const SCREEN_LESSONS: usize = 2;

/// Append the `lesson:` lines of `path` (and the screens above it) for the run's user to a screen answer.
fn add_lessons(ctx: &TurnContext<'_>, text: &mut String, path: &str) {
    let Some(anchor) =
        crate::memory::Anchor::parse(path).filter(|anchor| matches!(anchor, crate::memory::Anchor::Screen(_)))
    else {
        return;
    };
    let Some(facade) = crate::skills::facade() else {
        return;
    };
    let lessons = crate::memory::active_lessons(&facade, &ctx.user.user_id, &anchor, SCREEN_LESSONS);
    for line in crate::memory::lesson_lines(&lessons) {
        text.push('\n');
        text.push_str(&line);
    }
}

/// The session reads its screen again after the user saved the write themselves.
fn refresh(ctx: &mut TurnContext<'_>, factory: &ExecutionContextFactory, write: &PendingWrite) {
    let Some(sessions) = screen::sessions() else {
        return;
    };
    let session_id = session_of(ctx, sessions.as_ref());
    if session_id.is_empty() {
        return;
    }
    let url = ScreenState {
        path: write.path.clone(),
        parameters: write.parameters.clone(),
        values: std::collections::BTreeMap::new(),
        said_unchanged: None,
    }
    .url();
    let command = ScreenCommand {
        agent_id: ctx.agent.agent_id.clone(),
        run_id: ctx.run.map(|run| run.run_id.clone()),
        go: Some(url),
        ..ScreenCommand::default()
    };
    match sessions.command(&session_id, &ctx.user.user_id, &command) {
        Ok(answer) if !is_shown(ctx.agent, &answer) => {}
        Ok(answer) => {
            if let Some(conversation_id) = ctx.screen.as_deref().map(|handle| handle.conversation_id.clone()) {
                keep_state(ctx, factory, &conversation_id, &answer.state);
            }
        }
        Err(error) => tracing::warn!("the screen session did not read its screen again after a hand-off: {error}"),
    }
}

crate::submit_tool!(ScreenTool);

/// The command of a call's arguments.
fn command_of(args: &Json) -> Result<ScreenCommand, String> {
    let text = |name: &str| {
        args.get(name)
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let mut set = Vec::new();
    match args.get("set") {
        None | Some(Json::Null) => {}
        Some(Json::Object(values)) => {
            for (element, value) in values {
                let value = match value {
                    Json::String(text) => text.clone(),
                    Json::Null => String::new(),
                    Json::Bool(flag) => if *flag { "Y" } else { "N" }.to_string(),
                    other => other.to_string(),
                };
                set.push((element.clone(), value));
            }
        }
        Some(_) => {
            return Err("set is an object of element names and their values, as {\"Name\": \"Ann\"}".to_string())
        }
    }
    let rows = match args.get("rows") {
        None | Some(Json::Null) => None,
        Some(value) => {
            let rows = value
                .as_u64()
                .and_then(|rows| u16::try_from(rows).ok())
                .filter(|rows| (10..=screen::MAX_ROWS).contains(rows))
                .ok_or_else(|| {
                    format!(
                        "rows is the screen's height, a number from 10 to {}; to read a list a few rows at a time, \
                         call data with path, limit and offset",
                        screen::MAX_ROWS
                    )
                })?;
            Some(rows)
        }
    };
    Ok(ScreenCommand {
        go: text("go"),
        set,
        find: text("find"),
        press: text("do"),
        key: text("key"),
        elements: args.get("elements").and_then(Json::as_bool).unwrap_or(false),
        rows,
        ..ScreenCommand::default()
    })
}

/// Run `command` in the conversation's session, opening it (or opening it again, when this node no longer has it)
/// from the state the conversation kept.
fn run_command(
    factory: &ExecutionContextFactory,
    sessions: &dyn ScreenSessions,
    handle: &mut ScreenHandle,
    user: &crate::run::context::UserRef,
    agent: &AgentDef,
    follow: bool,
    command: &ScreenCommand,
) -> Result<ScreenAnswer, ScreenError> {
    for attempt in 0..2 {
        if handle.session_id.is_empty() {
            handle.session_id = match sessions.find(&user.user_id, &handle.conversation_id) {
                Some(id) => id,
                None => sessions.open(&open_spec(factory, handle, user, agent, follow, command))?,
            };
        }
        match sessions.command(&handle.session_id, &user.user_id, command) {
            Err(ScreenError::NotFound) if attempt == 0 => handle.session_id.clear(),
            other => return other,
        }
    }
    Err(ScreenError::NotFound)
}

fn open_spec(
    factory: &ExecutionContextFactory,
    handle: &ScreenHandle,
    user: &crate::run::context::UserRef,
    agent: &AgentDef,
    follow: bool,
    command: &ScreenCommand,
) -> OpenSpec {
    let state = factory
        .entity()
        .and_then(|facade| match screen::load_state(&facade, &handle.conversation_id) {
            Ok(state) => state,
            Err(error) => {
                tracing::error!(
                    "the screen state of conversation {} could not be read: {error}",
                    handle.conversation_id
                );
                None
            }
        });
    OpenSpec {
        user_id: user.user_id.clone(),
        username: user.username.clone(),
        conversation_id: handle.conversation_id.clone(),
        agent_id: agent.agent_id.clone(),
        run_id: command.run_id.clone(),
        start_path: agent
            .start_path
            .clone()
            .filter(|path| screen::path_problem(path).is_none())
            .or_else(|| agent.screen_paths.first().cloned())
            .unwrap_or_else(|| screen::DEFAULT_START_PATH.to_string()),
        columns: handle.size.map_or(screen::DEFAULT_COLUMNS, |(columns, _)| columns),
        rows: command
            .rows
            .unwrap_or_else(|| handle.size.map_or(screen::DEFAULT_ROWS, |(_, rows)| rows)),
        follow,
        state,
    }
}

/// Whether a call that sets fields and presses Find failed on a field out of reach before the find was open: a find
/// field of a list whose find is closed, or a field the closed dialog of the same screen also has (a create form's
/// Username beside the list's).
fn filters_before_its_find(command: &ScreenCommand, text: &str) -> bool {
    let presses_find = command
        .press
        .as_deref()
        .is_some_and(|press| press.trim().eq_ignore_ascii_case("find"));
    let why = text.rsplit_once("\n--- error ").map_or("", |(_, why)| why);
    presses_find
        && !command.set.is_empty()
        && command.key.is_none()
        && (why.contains(" is a find field of the list ") || why.contains(" is a field of the dialog "))
}

/// `text` with its last line, the outcome, replaced by `outcome`.
fn replace_outcome(text: &str, outcome: &str) -> String {
    let kept = match text.rsplit_once("\n--- ") {
        Some((kept, _)) => kept,
        None if text.starts_with("--- ") => "",
        None => text,
    };
    if kept.is_empty() {
        outcome.to_string()
    } else {
        format!("{kept}\n{outcome}")
    }
}

/// The follow stamp of the run's conversation ([`crate::assist::follow_stamp`]), when it has one.
fn follow_stamp_of(factory: &ExecutionContextFactory, ctx: &TurnContext<'_>) -> Option<FollowStamp> {
    let conversation_id = ctx.screen.as_deref().map(|handle| handle.conversation_id.clone())?;
    let facade = factory.entity()?;
    Some(crate::assist::follow_stamp(&facade, &conversation_id))
}

/// The session's follow events as stored events of the run, each stamped with the follow owner and its page version.
fn emit_follow(ctx: &mut TurnContext<'_>, events: &[screen::FollowEvent], stamp: Option<&FollowStamp>) {
    for event in events {
        let mut payload = event.payload.clone();
        if let Some(stamp) = stamp {
            stamp.apply(&mut payload);
        }
        ctx.events.emit(&event.event_type, payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_become_one_command_in_order() {
        let command = command_of(
            &json!({"go": " /apps/x?a=1 ", "set": {"Name": "Ann", "Count": 3, "Done": true},
            "do": "Save", "elements": true, "rows": 40}),
        )
        .unwrap();
        assert_eq!(command.go.as_deref(), Some("/apps/x?a=1"));
        assert_eq!(
            command.set,
            [
                ("Count".to_string(), "3".to_string()),
                ("Done".to_string(), "Y".to_string()),
                ("Name".to_string(), "Ann".to_string())
            ]
        );
        assert_eq!(command.press.as_deref(), Some("Save"));
        assert!(command.elements);
        assert_eq!(command.rows, Some(40));
        assert!(command_of(&json!({"rows": 500})).is_err());
        assert!(command_of(&json!({"set": ["Name", "Ann"]})).is_err());
        assert_eq!(command_of(&json!({})).unwrap(), ScreenCommand::default());
    }

    /// What an agent with `screenPaths` may be told of: a screen under one of them with nothing of another over it.
    #[test]
    fn an_answer_is_shown_only_from_the_screens_the_agent_may_be_at() {
        let agent = AgentDef {
            screen_paths: vec!["/apps/Warehouse".to_string(), "/apps/Shipping".to_string()],
            ..AgentDef::default()
        };
        let at = |path: &str, over: bool| ScreenAnswer {
            path: path.to_string(),
            over,
            ..ScreenAnswer::default()
        };
        assert!(is_shown(&agent, &at("/qapps/Warehouse/Home", false)));
        assert!(!is_shown(&agent, &at("/apps/Warehouse/Home", true)), "the palette");
        assert!(!is_shown(&agent, &at("/apps/Accounting", false)));
        assert!(
            !is_shown(&agent, &ScreenAnswer::default()),
            "an answer that names no path"
        );
        assert!(is_shown(&AgentDef::default(), &at("/apps/Accounting", true)));
        let ToolOutcome::Failed(text) = elsewhere(&agent) else {
            panic!("not a failure");
        };
        assert!(text.contains("/apps/Warehouse, /apps/Shipping"), "{text}");
    }

    /// A filter in one call (set and do Find) that failed on a field out of reach is run again with the find open; any
    /// other failure, or a call that does not press Find, is answered as it is.
    #[test]
    fn a_filter_in_one_call_runs_again_with_its_find_open() {
        let filter = command_of(&json!({"set": {"Username": "john"}, "do": "Find"})).unwrap();
        let dialog =
            "path /a\n--- error Username is a field of the dialog \"Create User Account\", which is closed; open \
                      it first with do \"Create User Account\", then set it";
        let find = "path /a\n--- error Username is a find field of the list UserList; do Find to open its find, set \
                    it, then do Find to filter";
        assert!(filters_before_its_find(&filter, dialog));
        assert!(filters_before_its_find(&filter, find));
        assert!(!filters_before_its_find(
            &filter,
            "path /a\n--- error no element named \"Username\"; see elements"
        ));
        let save = command_of(&json!({"set": {"Username": "john"}, "do": "Save"})).unwrap();
        assert!(!filters_before_its_find(&save, dialog));
        let open_only = command_of(&json!({"do": "Find"})).unwrap();
        assert!(!filters_before_its_find(&open_only, find));
    }

    /// An unchanged press of a record's edit form is said back once, keyed by caller, transition and form (not the
    /// request's hash, with the record's parameters), and goes on the second time; a changed password, an action
    /// transition, a form that came empty or a change the session saw goes on at once.
    #[test]
    fn an_unchanged_edit_form_press_is_said_back_once() {
        let write = PendingWrite {
            held: json!({"transition": "updateUserGroup", "screenLocation": "component://tools/screen/G.xml"}),
            args_hash: "h1".to_string(),
            form: "UserGroupForm".to_string(),
            prefilled: vec!["Description".to_string()],
            parameters: std::collections::BTreeMap::from([("userGroupId".to_string(), "G1".to_string())]),
            ..PendingWrite::default()
        };
        let key = say_back_unchanged(&write, "run-1", None).expect("said back the first time");
        assert_eq!(
            key,
            "run-1 component://tools/screen/G.xml#updateUserGroup UserGroupForm userGroupId=G1"
        );
        let other_record = PendingWrite {
            parameters: std::collections::BTreeMap::from([("userGroupId".to_string(), "G2".to_string())]),
            ..write.clone()
        };
        assert!(
            say_back_unchanged(&other_record, "run-1", Some(&key)).is_some(),
            "another record's press is its own"
        );
        assert_eq!(
            say_back_unchanged(&write, "run-1", Some(&key)),
            None,
            "pressed again: it goes on"
        );
        let rehashed = PendingWrite {
            args_hash: "h2".to_string(),
            ..write.clone()
        };
        assert_eq!(
            say_back_unchanged(&rehashed, "run-1", Some(&key)),
            None,
            "a new hash is the same press"
        );
        assert!(
            say_back_unchanged(&write, "run-2", Some(&key)).is_some(),
            "another run's press is its own"
        );
        let secret = PendingWrite {
            hidden_changes: true,
            ..write.clone()
        };
        assert_eq!(
            say_back_unchanged(&secret, "run-1", None),
            None,
            "a changed password goes on"
        );
        let action = PendingWrite {
            held: json!({"transition": "testAccount", "screenLocation": "component://x/A.xml"}),
            ..write.clone()
        };
        assert_eq!(
            say_back_unchanged(&action, "run-1", None),
            None,
            "an action is not an edit"
        );
        let empty = PendingWrite {
            prefilled: Vec::new(),
            ..write.clone()
        };
        assert_eq!(say_back_unchanged(&empty, "run-1", None), None);
        let changed = PendingWrite {
            changes: vec![crate::screen::FieldChange::default()],
            ..write.clone()
        };
        assert_eq!(say_back_unchanged(&changed, "run-1", None), None);
        let fields: Vec<String> = ["Description", "IPs allowed", "A", "B", "C"]
            .iter()
            .map(|f| f.to_string())
            .collect();
        let why = unchanged("updateUserGroup", &fields);
        assert!(
            why.starts_with(
                "the form's fields show no change from what it came with (Description, IPs allowed, A, B, …), so \
                 updateUserGroup was not proposed: set the fields to change in the same call as the press"
            ),
            "{why}"
        );
    }

    #[test]
    fn an_outcome_line_is_replaced_and_a_held_write_asks_for_its_approval() {
        assert_eq!(
            replace_outcome("path /a\n--- ok", "--- error no"),
            "path /a\n--- error no"
        );
        assert_eq!(replace_outcome("--- ok", "--- error no"), "--- error no");
        let answer = ScreenAnswer {
            ok: true,
            text: "path /apps/x\nerror held\n--- ok".to_string(),
            path: "/apps/x".to_string(),
            title: "apps ▸ Thing Detail".to_string(),
            ..ScreenAnswer::default()
        };
        let write = PendingWrite {
            held: json!({"transition": "updateThing", "screenLocation": "component://x/Thing.xml", "argsHash": "h",
                "extraPath": ["T1"]}),
            args_hash: "h".to_string(),
            url: "/apps/x/updateThing/T1".to_string(),
            path: "/apps/x".to_string(),
            form: "EditThing".to_string(),
            fields: std::collections::BTreeMap::from([("description".to_string(), "New".to_string())]),
            changes: vec![crate::screen::FieldChange {
                field: "description".to_string(),
                label: "Description".to_string(),
                original: "Old".to_string(),
                proposed: "New".to_string(),
            }],
            ..PendingWrite::default()
        };
        let request = approval_request(&answer, &write, &[]);
        assert_eq!(request.target_kind, TargetKind::Screen);
        assert_eq!(request.target_name, "component://x/Thing.xml#updateThing");
        assert_eq!(request.summary, "updateThing on Thing Detail");
        assert_eq!(
            request.changes,
            [ChangeRow {
                field: "description".to_string(),
                label: "Description".to_string(),
                current: "Old".to_string(),
                proposed: "New".to_string(),
                ..ChangeRow::default()
            }]
        );
        assert_eq!(request.args["argsHash"], "h", "the held request is what runs");
        let handoff = request.handoff.expect("a form's write may be edited in the screen");
        assert_eq!(
            (handoff.form.as_str(), handoff.transition.as_str()),
            ("EditThing", "updateThing")
        );
        assert_eq!(handoff.extra_path, ["T1"]);
        assert_eq!(handoff.fields, ["description"]);
        // what else it posts has a row that says where it is from; the short card of an edit names the page's record
        let value = |field: &str, value: &str, origin| PostedValue {
            field: field.to_string(),
            label: String::new(),
            value: value.to_string(),
            origin,
        };
        let write = PendingWrite {
            posted: vec![
                value("comments", "As before", PostedOrigin::AsItWas),
                value("newPassword", "", PostedOrigin::Password),
                value("statusId", "ThgActive", PostedOrigin::Hidden),
                value("thingId", "T1", PostedOrigin::Address),
            ],
            ..write
        };
        let rows = |write: &PendingWrite| {
            let changes = approval_request(&answer, write, &[]).changes;
            let row = |row: &ChangeRow| {
                (
                    row.field.clone(),
                    row.proposed.clone(),
                    row.origin.clone(),
                    row.folded,
                    row.more,
                )
            };
            changes.iter().map(row).collect::<Vec<_>>()
        };
        let row = |field: &str, proposed: &str, origin: &str, folded, more| {
            (
                field.to_string(),
                proposed.to_string(),
                origin.to_string(),
                folded,
                more,
            )
        };
        assert_eq!(
            rows(&write),
            [
                row("description", "New", "", false, false),
                row("newPassword", "set", "password", false, false),
                row("statusId", "ThgActive", "hidden", true, true),
                row("thingId", "T1", "address", false, false),
                row("comments", "As before", "asItWas", true, false),
            ]
        );
        // of a changed secret the card says that it changes, and what runs has its value
        let secret = PendingWrite {
            changes: vec![crate::screen::FieldChange {
                field: "apiToken".to_string(),
                label: "API Token".to_string(),
                original: "first-1".to_string(),
                proposed: "second-2".to_string(),
            }],
            posted: Vec::new(),
            ..write.clone()
        };
        let request = approval_request(&answer, &secret, &[]);
        let (told, held) = (&request.changes[0], &request.args["changes"][0]);
        assert_eq!(
            (told.current.as_str(), told.proposed.as_str()),
            (HIDDEN, "set to another value")
        );
        assert_eq!(held["proposed"], "second-2");
        // a count and an identifier are seen, whatever word is in their names
        let change = |field: &str, original: &str, proposed: &str| crate::screen::FieldChange {
            field: field.to_string(),
            label: field.to_string(),
            original: original.to_string(),
            proposed: proposed.to_string(),
        };
        let ordinary = PendingWrite {
            changes: vec![
                change("dailyTokens", "1000", "50000"),
                change("preferenceKey", "", "theme"),
            ],
            posted: vec![value("settingKey", "locale", PostedOrigin::Hidden)],
            ..write.clone()
        };
        let request = approval_request(&answer, &ordinary, &[]);
        let told: Vec<_> = (request.changes.iter())
            .map(|row| (row.current.as_str(), row.proposed.as_str()))
            .collect();
        assert_eq!(told, [("1000", "50000"), ("", "theme"), ("", "locale")]);
        // a button's own parameters are all its card can say, so they are not folded
        let pressed = PendingWrite {
            changes: Vec::new(),
            posted: vec![value("statusId", "ThgClosed", PostedOrigin::Hidden)],
            ..write
        };
        assert_eq!(rows(&pressed), [row("statusId", "ThgClosed", "hidden", false, false)]);
        let refused = refused(&answer, "no");
        let ToolOutcome::Done(result) = refused else {
            panic!("a refusal is a result");
        };
        assert!(result.text.ends_with("error held\n--- error no"), "{}", result.text);
    }
}
