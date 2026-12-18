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

//! Run Agent Code text turns through the installed Assist engine, on its own model binding.

use std::sync::Arc;

use moqui_code::native::{Engine, Turn, AGENT};
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_llm::approval::mode::{self, Mode};
use moqui_llm::prompt::Surface;
use moqui_llm::run::{self, AgentDef, StartRequest};

pub(crate) fn install(factory: &ExecutionContextFactory) {
    factory.extension(|_| run::events::CodeProjection(moqui_code::native::project));
    factory.extension(|_| Engine { ready, start, cancel });
}

fn ready(factory: &ExecutionContextFactory, facade: &EntityFacade) -> bool {
    if !moqui_code::enabled_on(factory) {
        return false;
    }
    let Ok(Some(agent)) = AgentDef::load(facade, AGENT) else {
        return false;
    };
    !agent.disabled
        && agent.serves(Surface::Code)
        && mode::choosable(&agent, Mode::Manual).is_ok()
        && moqui_llm::facade(factory)
            .resolve_feature(facade, agent.feature_id.as_deref().unwrap_or(AGENT))
            .is_ok()
}

fn request(turn: &Turn<'_>) -> StartRequest {
    StartRequest {
        user_id: turn.user.into(),
        agent_id: AGENT.into(),
        conversation_id: Some(turn.thread.into()),
        surface: Surface::Code,
        text: turn.text.into(),
        client_request_id: Some(turn.request.into()),
        client_message_id: Some(turn.message.into()),
        client_caps: Some(Vec::new()),
        defer_submit: true,
        mode: Some(Mode::Manual),
        ..StartRequest::default()
    }
}

fn start(factory: &Arc<ExecutionContextFactory>, turn: &Turn<'_>) -> Result<(String, &'static str), Error> {
    let started = run::start_run(factory, &request(turn))?;
    // Assist looks up request and message ids across all conversations of the user.
    // Replays belong to the outer command receipt, which also verifies the original payload.
    if started.existing || started.queued || started.conversation_id != turn.thread {
        return Err(Error::new("this message already exists or the conversation is busy"));
    }
    // This registers the pool handoff on commit. Rollback discards it with the receipt.
    run::submit_started(factory, &started)?;
    Ok((started.run_id, started.state.status_id()))
}

fn cancel(factory: &Arc<ExecutionContextFactory>, run_id: &str, user: &str) -> Result<(), Error> {
    run::cancel_run(factory, run_id, Some(user)).map(|_| ())
}
