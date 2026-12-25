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

//! The `private` call: a conversation of the user's made private or taken back ([`crate::private`]), and what the other
//! calls say of it. The user alone does either, at any time; a run that goes on works by it from its next model call.

use moqui_core::entity::EntityValue;
use serde_json::{json, Value as Json};

use super::{Answer, Caller, DrawerError, Params};
use crate::private::{self, Privacy, Start};
use crate::prompt::Surface;
use crate::registry::{Registry, Target, Want};
use crate::run::{in_tx, model, quietly, AgentDef};
use crate::{flag_of, millis_of, text_of};

const DAY_MILLIS: i64 = 86_400_000;

/// Where a private conversation goes with no local model: the model's and the endpoint's names, and `told`, which a first
/// message sends back to say that its user saw them.
fn goes_to(target: &Target) -> Json {
    json!({"model": target.model.name, "endpoint": target.endpoint.id, "told": private::place(Some(target))})
}

/// What a client shows before the first message of a conversation with `agent`: the days a private one is kept, and where
/// it goes when that is elsewhere.
pub(super) fn of_agent(registry: &Registry, agent: &AgentDef) -> Json {
    let elsewhere = model::private_elsewhere_new(registry, agent);
    json!({"days": days(), "goesTo": elsewhere.as_ref().map(goes_to)})
}

fn days() -> i64 {
    i64::from(crate::retention::Retention::from_conf().private_days)
}

/// Whether the conversation is private, for the history; a worker's is never in it.
pub(super) fn is_marked(row: &EntityValue) -> bool {
    flag_of(row, "isPrivate") == Some(true)
}

/// What the header shows of the conversation: `on`, `since`, `deleteAfter` (null when private ones are kept), `goesTo` when
/// its calls go elsewhere, `keeps`, how many memories and approved lessons stay from before it was private (null while it is
/// not), and `offered`, whether its user can choose.
pub(super) fn state(caller: &Caller, row: &EntityValue) -> Result<Json, DrawerError> {
    let on = is_marked(row);
    let stamp = |field: &str| row.get(field).and_then(millis_of);
    let since = stamp("privateDate");
    let last = stamp("lastMessageDate").max(since);
    let days = days();
    let elsewhere = quietly(|| elsewhere_of(caller, row))?;
    let conversation_id = text_of(row, "conversationId").unwrap_or_default();
    let keeps = on
        .then(|| quietly(|| crate::memory::kept_of(&caller.facade, &caller.user_id, &conversation_id)))
        .transpose()?;
    Ok(json!({
        "on": on,
        "offered": has_choice(row),
        "days": days,
        "since": since,
        "deleteAfter": last.filter(|_| on && days > 0).map(|last| last + days * DAY_MILLIS),
        "goesTo": elsewhere.as_ref().map(goes_to),
        "keeps": keeps.map(|kept| json!({"memories": kept.memories, "lessons": kept.lessons})),
    }))
}

fn elsewhere_of(caller: &Caller, row: &EntityValue) -> Result<Option<Target>, moqui_lib::error::Error> {
    let agent_id = text_of(row, "agentId").unwrap_or_default();
    let Some(agent) = AgentDef::load(&caller.facade, &agent_id)? else {
        return Ok(None);
    };
    let registry = crate::facade(&caller.factory).registry(&caller.facade);
    let conversation_id = text_of(row, "conversationId").unwrap_or_default();
    model::private_elsewhere(&registry, &caller.facade, &conversation_id, &agent)
}

/// A conversation of the drawer or the terminal on our own engine, and no worker's, which goes by its manager's.
fn has_choice(row: &EntityValue) -> bool {
    let surface = text_of(row, "surfaceEnumId").unwrap_or_default();
    [Surface::Drawer.enum_id(), Surface::Tui.enum_id()].contains(&surface.as_str())
        && crate::conversation::uses_native(row)
        && text_of(row, "parentRunId").is_none()
}

fn told_of(params: &Params) -> Option<String> {
    params.text("privateTold").filter(|told| told.len() <= 255)
}

/// `private` of a turn: a new conversation starts private, with what its user was told (`privateTold`).
pub(super) fn of_turn(params: &Params, conversation: Option<&EntityValue>) -> Option<Start> {
    (conversation.is_none() && params.flag("private") == Some(true)).then(|| Start { told: told_of(params) })
}

/// `POST private`: make a conversation of the user's private (`private` true) or take that back (false):
/// `{conversationId, private}`, with what [`state`] says.
pub(super) fn private(caller: &Caller, params: &Params) -> Answer {
    let conversation_id = params.required("conversationId")?;
    let on = params
        .flag("private")
        .ok_or_else(|| DrawerError::invalid("private (true or false) is required"))?;
    let row = caller.conversation(&conversation_id)?;
    if !has_choice(&row) {
        return Err(DrawerError::invalid("this conversation cannot be made private"));
    }
    if on != is_marked(&row) {
        let facade = &caller.facade;
        let elsewhere = quietly(|| elsewhere_of(caller, &row))?;
        quietly(|| {
            in_tx(facade, || {
                if on {
                    private::make(facade, &conversation_id, elsewhere.as_ref())
                } else {
                    private::take_back(facade, &conversation_id)
                }
            })
        })?;
    }
    let state = state(caller, &caller.conversation(&conversation_id)?)?;
    super::canvas::signal(
        caller,
        &json!({"conversationId": conversation_id, "event": "private.changed", "private": state}),
    );
    Ok(json!({"conversationId": conversation_id, "private": state}))
}

/// What a call beside the conversation's own (dictation, reading aloud, a text action) goes by: the conversation the
/// client names, or that the one to come is private (`private` with none named, and `privateTold`).
///
/// # Errors
///
/// The conversation is not the user's, or cannot be read.
pub(super) fn beside(caller: &Caller, params: &Params) -> Result<Option<Privacy>, DrawerError> {
    match params.text("conversationId") {
        Some(id) => {
            caller.conversation(&id)?;
            Ok(quietly(|| private::of(&caller.facade, &id))?)
        }
        None => Ok((params.flag("private") == Some(true)).then(|| Privacy::to_come(told_of(params)))),
    }
}

/// The model of `feature` for such a call: with a private conversation a local one when it has that, and never one
/// elsewhere that its user was not told of.
///
/// # Errors
///
/// 503 with why there is none; 409 `private` when it would go elsewhere.
pub(super) fn feature_model(
    registry: &Registry,
    feature: &str,
    privacy: Option<&Privacy>,
) -> Result<Target, DrawerError> {
    let want = |local_only: bool| {
        registry.resolve(&Want {
            feature: Some(feature),
            local_only,
            ..Want::default()
        })
    };
    let found = match privacy {
        Some(_) => want(true).or_else(|_| want(false)),
        None => want(false),
    };
    let target = found.map_err(|error| DrawerError {
        status: 503,
        code: "unavailable",
        message: error.message().to_string(),
        retry_after: None,
    })?;
    if privacy.is_some_and(|privacy| !privacy.may_go(&target)) {
        return Err(DrawerError::new(
            409,
            "private",
            format!(
                "this conversation is private, and this would send it to {} at {}, which is not on this server",
                target.model.name, target.endpoint.id
            ),
        ));
    }
    Ok(target)
}
