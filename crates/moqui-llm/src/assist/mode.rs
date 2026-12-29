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
//! The `mode` call: the mode of one of the user's conversations ([`crate::approval::mode`]), chosen by the user alone (a
//! call from inside an agent's run is refused as every drawer call is). A run that goes on works in it from its next
//! step; a card that waits stays as it is, whatever the new mode.

use moqui_core::entity::EntityValue;
use serde_json::{json, Value as Json};

use super::{Answer, Caller, DrawerError, Params};
use crate::approval::auto;
use crate::approval::mode::{self, Mode};
use crate::prompt::Surface;
use crate::run::{self, in_tx, quietly, AgentDef};
use crate::text_of;

/// The names of the modes a user may choose for `agent`, for a client.
pub(super) fn names(agent: &AgentDef) -> Json {
    mode::offered(agent).into_iter().map(Mode::as_str).collect()
}

/// [`names`] for the agent of a conversation; a chat room's conversation has none.
pub(super) fn of_conversation(caller: &Caller, conversation: &EntityValue) -> Json {
    agent_of(caller, conversation).map_or_else(|_| json!([]), |agent| names(&agent))
}

/// The agent of a conversation that has modes: one of the drawer's or the terminal's.
fn agent_of(caller: &Caller, conversation: &EntityValue) -> Result<AgentDef, DrawerError> {
    has_modes(conversation)?;
    let agent_id = text_of(conversation, "agentId").unwrap_or_default();
    quietly(|| AgentDef::load(&caller.facade, &agent_id))?.ok_or_else(|| DrawerError::not_found("agent", &agent_id))
}

fn has_modes(conversation: &EntityValue) -> Result<(), DrawerError> {
    let surface = text_of(conversation, "surfaceEnumId").unwrap_or_default();
    if [Surface::Drawer.enum_id(), Surface::Tui.enum_id()].contains(&surface.as_str()) {
        Ok(())
    } else {
        Err(DrawerError::invalid("this conversation has no modes"))
    }
}

/// The mode the `mode` parameter names.
pub(super) fn named(params: &Params) -> Result<Mode, DrawerError> {
    parsed(&params.required("mode")?)
}

fn parsed(name: &str) -> Result<Mode, DrawerError> {
    Mode::parse(name).ok_or_else(|| DrawerError::invalid(format!("{name} is not a mode; it is manual, plan or auto")))
}

/// The `mode` parameter, when there is one that `agent` has.
fn asked(params: &Params, agent: &AgentDef) -> Result<Option<Mode>, DrawerError> {
    if params.text("mode").is_none() {
        return Ok(None);
    }
    let mode = named(params)?;
    mode::choosable(agent, mode).map_err(DrawerError::invalid)?;
    // it decides in the user's place, so only one who may decide turns it on: never a program by a key
    if mode == Mode::Auto {
        super::write::drawer_decider(params)?;
    }
    Ok(Some(mode))
}

/// The mode a turn carries (`mode`): the first message of a conversation starts it in that mode, and one that comes with
/// a change (`/plan <text>`) is read in it.
pub(super) fn of_turn(
    params: &Params,
    agent: &AgentDef,
    conversation: Option<&EntityValue>,
) -> Result<Option<Mode>, DrawerError> {
    let mode = asked(params, agent)?;
    if mode.is_some() {
        conversation.map_or(Ok(()), has_modes)?;
    }
    Ok(mode)
}

/// The mode the client shows (`shownMode`), checked against the conversation's: 409 `mode_changed` when that is another
/// now, so a tab that did not hear of a change runs nothing in a mode its user does not see. The start checks it again
/// under the conversation's lock.
pub(super) fn shown_of(
    caller: &Caller,
    params: &Params,
    conversation: Option<&EntityValue>,
) -> Result<Option<Mode>, DrawerError> {
    let told = match params.text("shownMode") {
        Some(name) => Some(parsed(&name)?),
        None => None,
    };
    if let Some(conversation) = conversation.filter(|_| params.text("mode").is_none()) {
        if let Some(why) = quietly(|| mode::stale(&caller.facade, conversation, told))? {
            return Err(DrawerError::new(409, "mode_changed", why));
        }
    }
    Ok(told)
}

/// The mode the conversation works in now, for an answer.
pub(super) fn now(caller: &Caller, conversation: &EntityValue) -> Result<&'static str, DrawerError> {
    Ok(quietly(|| mode::shown(&caller.facade, conversation))?.as_str())
}

/// The user's other tabs show the conversation's new mode at once, whether a run works or not; a run says so itself
/// when it takes it up.
pub(super) fn tell_tabs(caller: &Caller, conversation_id: &str, mode: Mode) {
    super::canvas::signal(
        caller,
        &json!({"conversationId": conversation_id, "event": "mode.chosen", "mode": mode.as_str()}),
    );
}

/// `POST mode`: choose the mode (`manual`, `plan`, or `auto` where the server has it on) of a conversation of the user's. `{conversationId, mode, modes,
/// running}`: with `running` a run works or waits, and takes it up at its next step.
pub(super) fn mode(caller: &Caller, params: &Params) -> Answer {
    let conversation_id = params.required("conversationId")?;
    params.required("mode")?;
    let conversation = caller.conversation(&conversation_id)?;
    let agent = agent_of(caller, &conversation)?;
    let Some(chosen) = asked(params, &agent)? else {
        return Err(DrawerError::invalid("mode is required"));
    };
    quietly(|| {
        in_tx(&caller.facade, || {
            mode::choose(&caller.facade, &conversation_id, chosen)
        })
    })?;
    let active = match text_of(&conversation, "activeRunId") {
        Some(run_id) => quietly(|| run::load_run(&caller.facade, &run_id))?.filter(|run| !run.state.is_terminal()),
        None => None,
    };
    tell_tabs(caller, &conversation_id, chosen);
    if chosen == Mode::Auto {
        auto::ready::begin_for(&caller.factory, &caller.facade, &conversation_id, &agent);
    }
    Ok(json!({
        "conversationId": conversation_id,
        "mode": chosen.as_str(),
        "modes": names(&agent),
        "running": active.is_some(),
    }))
}
