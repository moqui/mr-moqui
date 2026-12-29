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

//! `assist <instructions>` of chat commands (plans/archive/Chat-Mesh.md §4.5, docs/tools/Chat-Commands.md):
//! moqui-core's node handler (`moqui_core::service::chat_command`) hands the instructions of a user's line in their
//! room with the node to [`start_chat_command_assist`]. It starts a run of an agent as the user, with the user's own
//! authorization and no more, on the chat surface, in the user's conversation of that room; the observer
//! ([`crate::chat`]) posts the run's answer, its cards and, when it takes long, a line that it is working, as the node.
//! The agent is the one the user chose (the preference [`AGENT_PREFERENCE`]) among those serving chat, else `assist`,
//! else the first that serves chat. An approval is decided from a browser session, as everywhere (the card in the room,
//! or the drawer); a run started from an unlocked mesh admin session also asks its address for a confirmation number
//! ([`crate::chat`], `decide#MeshApproval`, [`crate::approval::Decider::mesh`]; plans/archive/Chat-Mesh.md §4.5).

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::prompt::Surface;
use crate::run::{self, AgentDef};
use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

/// The user's choice of agent for `assist` in their room with the node: an agent id.
pub const AGENT_PREFERENCE: &str = "CHAT_ASSIST_AGENT";

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, start_chat_command_assist)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;

fn param(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// The answer of a run that did not start: a reason code and the one line the node says.
fn not_started(code: &str, message: &str) -> Result<BTreeMap<String, Value>, Error> {
    Ok(BTreeMap::from([
        ("reasonCode".to_string(), Value::string(code)),
        ("message".to_string(), Value::string(message)),
    ]))
}

/// The agent of `user_id`'s `assist`: their choice among the agents serving chat that are offered to them, else
/// `assist`, else the first that is listed.
fn agent_for(facade: &EntityFacade, user_id: &str) -> Result<Option<AgentDef>, Error> {
    let rows = facade
        .find("moqui.agent.AgentDefinition")?
        .order_by("agentId", false)
        .use_cache(true)
        .disable_authz()
        .list()?;
    let mut agents: Vec<AgentDef> = rows
        .values()
        .iter()
        .map(AgentDef::of)
        .filter(|agent| !agent.disabled && agent.serves(Surface::Chat) && agent.offered_to(user_id))
        .collect();
    let chosen = moqui_core::user::get_preference_for(AGENT_PREFERENCE, Some(user_id))
        .ok()
        .flatten();
    let at = chosen
        .and_then(|chosen| agents.iter().position(|agent| agent.agent_id == chosen))
        .or_else(|| {
            agents
                .iter()
                .position(|agent| agent.agent_id == "assist" && !agent.unlisted)
        })
        .or_else(|| agents.iter().position(|agent| !agent.unlisted));
    Ok(at.map(|at| agents.swap_remove(at)))
}

/// `start#ChatCommandAssist`: a run of the user's agent on `text`, answering in `chatRoomId` (the user's room with the
/// node). Out: `runId` when it started, else `reasonCode` (`noModel`, `notAllowed`, `noAgent`, `failed`) with the one
/// line `message` the node says.
fn start_chat_command_assist(parameters: &Parameters, facade: &EntityFacade) -> Result<BTreeMap<String, Value>, Error> {
    let (Some(room_id), Some(user_id), Some(text), Some(factory)) = (
        param(parameters, "chatRoomId"),
        param(parameters, "userId"),
        param(parameters, "text"),
        ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory())),
    ) else {
        ExecutionContext::with_current(|ec| {
            ec.message()
                .add_error("start#ChatCommandAssist needs chatRoomId, userId and text")
        });
        return Ok(BTreeMap::new());
    };
    let seq = param(parameters, "eventSeq").unwrap_or_default();
    let llm = crate::facade(&factory);
    if !llm.enabled() {
        return not_started("noModel", "No model is reachable for assist here.");
    }
    // the run is the user's: they must be allowed to use the agents, as in any room
    let may_use = moqui_core::user::user_has_permission(&user_id, "AgentUse").unwrap_or(false);
    if !may_use || moqui_core::user::models_refused(&user_id, moqui_core::user::ModelUse::Agent) {
        return not_started("notAllowed", "Assist is not available to you here.");
    }
    if !crate::chat::is_node_room(facade, &room_id)? {
        return not_started("notAllowed", "Assist is not available to you here.");
    }
    let Some(agent) = agent_for(facade, &user_id)? else {
        return not_started("noAgent", "No agent answers in chat here.");
    };
    // the model the run would call must be one that can take a call; one that cannot be reached at call time falls
    // back to the binding's fallback or a local endpoint (run/step.rs)
    if let Err(error) = run::model::of_agent(&llm.registry(facade), &agent, None) {
        tracing::info!("assist in chat room {room_id} for {user_id}: no model: {error}");
        return not_started("noModel", "No model is reachable for assist here.");
    }
    let conversation_id = crate::chat::conversation_of(facade, &room_id, None, &user_id, &agent.agent_id)?;
    // what the line in the room asks, and not a text of the caller's own
    let in_room = match seq.parse() {
        Ok(seq) => crate::chat::room_message(facade, &room_id, seq)?
            .is_some_and(|message| message.body_text.trim().ends_with(text.trim())),
        Err(_) => false,
    };
    let request_id = format!("chatcmd:{room_id}:{seq}");
    let request = run::StartRequest {
        user_id: user_id.clone(),
        agent_id: agent.agent_id.clone(),
        conversation_id: conversation_id.clone(),
        surface: Surface::Chat,
        text: text.clone(),
        client_request_id: Some(request_id.clone()),
        client_message_id: Some(request_id),
        answers_all: in_room,
        defer_submit: true,
        ..run::StartRequest::default()
    };
    let started = match run::start_run(&factory, &request) {
        Ok(started) => started,
        Err(error) => {
            tracing::error!("assist in chat room {room_id} for {user_id} did not start: {error}");
            return not_started(
                "failed",
                &format!(
                    "Assist could not start on that: {}",
                    crate::tools::format::cut(&error.to_string(), 200)
                ),
            );
        }
    };
    if conversation_id.is_none() && !started.existing && !started.queued {
        crate::chat::tie_conversation(facade, &started, &room_id, None, &text);
    }
    // a line over a mesh: the run is noted on it before it is handed on, so every step and tool call runs marked
    // (plans/archive/Chat-Mesh.md §4.6)
    if let Some(line_hash) = param(parameters, "meshLineHash") {
        moqui_core::service::mesh_admin::note_run(facade, &line_hash, &started.run_id);
        moqui_core::service::mesh_admin::mark_run(facade, &started.run_id, &format!("assist line {line_hash}"))?;
    }
    run::submit_started(&factory, &started)?;
    Ok(BTreeMap::from([("runId".to_string(), Value::string(&started.run_id))]))
}

#[cfg(test)]
mod tests {
    use moqui_core::context::ExecutionContextFactory;

    use super::*;

    /// A `!` command starts the user's `assist`, else the first agent that is listed, of those offered to them.
    #[test]
    fn the_agent_of_a_command_is_one_the_user_is_offered_and_none_begins_with_one_that_is_not_listed() {
        let context = ExecutionContextFactory::test_context_with_conf("<moqui-conf><llm-facade/></moqui-conf>");
        let facade = moqui_core::testing::open();
        context.factory().set_entity(facade.clone());
        let _entered = context.enter();
        let agent = |fields: &[(&str, &str)]| {
            let mut row = facade.make_value("moqui.agent.AgentDefinition").unwrap();
            row.set("surfaces", Value::string("chat"));
            for (name, value) in fields {
                row.set(*name, Value::string(*value));
            }
            row.create(&facade).unwrap();
        };
        let found = || agent_for(&facade, "ann").unwrap().map(|agent| agent.agent_id);
        agent(&[("agentId", "a-hidden"), ("isListed", "N")]);
        assert_eq!(found(), None);
        agent(&[("agentId", "b-open")]);
        assert_eq!(found().as_deref(), Some("b-open"));
        agent(&[("agentId", "assist"), ("usePermissionId", "TestOffer")]);
        assert_eq!(found().as_deref(), Some("b-open"));
        crate::run::test_support::grant(&facade, "ann", "TestOffer");
        assert_eq!(found().as_deref(), Some("assist"));
    }
}
