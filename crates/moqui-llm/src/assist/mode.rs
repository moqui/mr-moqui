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
use crate::approval::mode::{self, Mode};
use crate::prompt::Surface;
use crate::run::{self, in_tx, quietly, AgentDef, EventSink};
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
    let surface = text_of(conversation, "surfaceEnumId").unwrap_or_default();
    if ![Surface::Drawer.enum_id(), Surface::Tui.enum_id()].contains(&surface.as_str()) {
        return Err(DrawerError::invalid("this conversation has no modes"));
    }
    let agent_id = text_of(conversation, "agentId").unwrap_or_default();
    quietly(|| AgentDef::load(&caller.facade, &agent_id))?.ok_or_else(|| DrawerError::not_found("agent", &agent_id))
}

/// The mode the `mode` parameter names.
pub(super) fn named(params: &Params) -> Result<Mode, DrawerError> {
    let name = params.required("mode")?;
    Mode::parse(&name).ok_or_else(|| DrawerError::invalid(format!("{name} is not a mode; it is manual, plan or auto")))
}

/// The `mode` parameter, when there is one that `agent` has.
fn asked(params: &Params, agent: &AgentDef) -> Result<Option<Mode>, DrawerError> {
    if params.text("mode").is_none() {
        return Ok(None);
    }
    let mode = named(params)?;
    mode::choosable(agent, mode).map_err(DrawerError::invalid)?;
    Ok(Some(mode))
}

/// The mode a turn carries (`mode`): the first message of a conversation starts it in that mode, and one that comes with
/// a change (`/plan <text>`) is read in it.
pub(super) fn of_turn(params: &Params, agent: &AgentDef) -> Result<Option<Mode>, DrawerError> {
    asked(params, agent)
}

/// `POST mode`: choose the mode (`manual` or `plan`) of a conversation of the user's. `{conversationId, mode, modes,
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
    if let Some(run) = &active {
        // the user's other tabs show it at once; the run says so itself when it takes it up
        let mut sink = EventSink::new(&caller.factory, &caller.facade, &run.run_id, &caller.user_id);
        sink.signal(
            json!({"runId": run.run_id, "conversationId": conversation_id, "event": "mode.chosen",
            "mode": chosen.as_str()}),
        );
        sink.flush_logged();
    }
    Ok(json!({
        "conversationId": conversation_id,
        "mode": chosen.as_str(),
        "modes": names(&agent),
        "running": active.is_some(),
    }))
}
