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

//! Assist looks at a screen shared in a call when someone asks it to (docs/ai/Assist.md, A shared screen): one picture,
//! taken at that request by the sharer's own page, which draws its share to a canvas. Never a watch, and never a picture
//! nobody asked for.
//!
//! - **The switches.** A host lets Assist look in the call (`CallCaptions.assistLookOn`, `set#CallAssistLook`), while it
//!   listens there. The sharer turns it off for their share (the stage's `assistLook`, which every leg is told).
//! - **Who may ask.** Whoever may ask Assist in the call ([`crate::call_assist::directs`]) and is in it now, by voice or
//!   by naming Assist in the call's chat: their run gets the tool `call_screen` ([`offer`], [`crate::tools::call_screen`]).
//! - **The round trip.** The tool checks all of it ([`share_of`]) and pauses the run as a question to the user's page does
//!   ([`crate::run::waits`]); once the pause commits, [`observe`] has the sharer's page asked over the call's own socket
//!   (`ask#AssistLook`, an `rtc` frame to that leg alone), and the page posts the picture ([`answer_assist_look`]). The
//!   request is bound to the call, the share and the asker's run by the pause's key ([`Asked`]), all is checked again when the
//!   answer comes, and it is taken once. No answer in ten seconds ends it.
//! - **The picture** is stored with the asker's conversation ([`crate::images::store`]), so it has that one's retention and
//!   no one else gets it, whoever could not see the share least of all. Once it came everyone in the call is told whose
//!   screen Assist looked at, when and for whom (`note#AssistLooked`).

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::web::multipart::UploadedFile;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::images::store::{self, Place};
use crate::prompt::one_line;
use crate::run::observe::RunEvents;
use crate::run::{self, quietly, waits};
use crate::text_of;
use crate::tools::{caps, PauseKind};

/// The event of a run that asks for a picture.
pub(crate) const REQUEST: &str = "call.look";
/// The pictures of one call in a minute, whoever asks.
pub(crate) const A_MINUTE: i64 = 4;
/// What a sharer's page says it could not do.
const PROBLEMS: [&str; 4] = ["off", "gone", "hidden", "failed"];
/// The media protection the server can see through (CallCaptions.js): anything else is end to end.
const SERVER_READABLE: [&str; 2] = ["", "dtls-srtp"];
/// The capability that names the call a run was asked in.
const CALL_CAP: &str = "call:";

const SERVICES: &str = "org.moqui.call.CallCaptionServices";
const LOOK: &str = "moqui.call.CallAssistLook";
const LEG: &str = "moqui.call.CallLeg";
const PARTICIPANT: &str = "moqui.call.CallParticipant";

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, answer_assist_look)?;
    Ok(())
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

fn text(row: &EntityValue, field: &str) -> String {
    text_of(row, field).unwrap_or_default()
}

/// What a run asked in a call is given: its capabilities, and the line of its context about what is shared.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Offer {
    pub caps: Vec<String>,
    pub line: Option<String>,
}

/// The call going on in the chat room `room_id`.
fn call_of_room(facade: &EntityFacade, room_id: &str) -> Result<Option<String>, Error> {
    Ok(facade
        .find("moqui.call.CallSession")?
        .eq("chatRoomId", Value::string(room_id))
        .condition(Condition::not_equals("statusId", Value::string("CssEnded")))
        .order_by("startedDate", true)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| text_of(row, "callSessionId")))
}

/// [`offer`] for a request in the chat of the room `room_id`, whose call it is; nothing when none goes on.
pub(crate) fn offer_in_room(facade: &EntityFacade, room_id: &str, user_id: &str) -> Offer {
    quietly(|| call_of_room(facade, room_id))
        .unwrap_or_else(|error| {
            tracing::error!("the call of chat room {room_id} was not read: {error}");
            None
        })
        .map(|call| offer(facade, &call, user_id))
        .unwrap_or_default()
}

/// What a run of `user_id`, asked in `call`, is given. A failure is logged, and the run goes without.
pub(crate) fn offer(facade: &EntityFacade, call: &str, user_id: &str) -> Offer {
    quietly(|| make_offer(facade, call, user_id)).unwrap_or_else(|error| {
        tracing::error!("what is shared in call {call} was not read: {error}");
        Offer::default()
    })
}

fn make_offer(facade: &EntityFacade, call: &str, user_id: &str) -> Result<Offer, Error> {
    let Some(session) = one(facade, "moqui.call.CallSession", "callSessionId", call)? else {
        return Ok(Offer::default());
    };
    let captions = one(facade, "moqui.call.CallCaptions", "callSessionId", call)?;
    let is = |field: &str| captions.as_ref().is_some_and(|row| text(row, field) == "Y");
    if !is("captionsOn") || !is("assistOn") || !may_ask(facade, &session, user_id)? {
        return Ok(Offer::default());
    }
    let stage = stage_of(&session);
    let shared = match (&stage["kind"], stage["callLegId"].as_str()) {
        (kind, Some(leg)) if kind == "screen" => Some(sharer(facade, leg)?.map_or_else(someone, |found| found.name)),
        _ => None,
    };
    if !is("assistLookOn") {
        let line = shared.map(|name| {
            format!(
                "{name} shares a screen in this call, which you cannot see: a host of the call can let you look at it, in \
                 the call's controls."
            )
        });
        return Ok(Offer { caps: Vec::new(), line });
    }
    Ok(Offer {
        caps: vec![caps::CALL_LOOK.to_string(), format!("{CALL_CAP}{call}")],
        line: shared.map(|name| {
            format!(
                "{name} shares a screen in this call. When the request is about what it shows, call_screen gives you a \
                 picture of it; otherwise leave it."
            )
        }),
    })
}

fn someone() -> String {
    "Someone".to_string()
}

/// The stage of a call, as the call engine keeps it (CallStage.js).
fn stage_of(session: &EntityValue) -> Json {
    text_of(session, "stageStateJson")
        .and_then(|stage| serde_json::from_str(&stage).ok())
        .unwrap_or(Json::Null)
}

/// Whose leg it is.
struct Sharer {
    leg: EntityValue,
    participant: EntityValue,
    name: String,
}

fn sharer(facade: &EntityFacade, leg_id: &str) -> Result<Option<Sharer>, Error> {
    let Some(leg) = one(facade, LEG, "callLegId", leg_id)? else {
        return Ok(None);
    };
    let Some(participant) = one(
        facade,
        PARTICIPANT,
        "callParticipantId",
        &text(&leg, "callParticipantId"),
    )?
    else {
        return Ok(None);
    };
    let name = text_of(&participant, "displayName")
        .or_else(|| text_of(&participant, "userId").map(|user| crate::chat::display_name(facade, &user)))
        .unwrap_or_else(someone);
    Ok(Some(Sharer {
        leg,
        participant,
        name: one_line(&name, 60),
    }))
}

/// Whether `user_id` is in the call now and may ask Assist there.
fn may_ask(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<bool, Error> {
    let participants = facade
        .find(PARTICIPANT)?
        .eq("callSessionId", Value::string(text(session, "callSessionId")))
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .list()?;
    for participant in participants.values() {
        let in_call = facade
            .find(LEG)?
            .eq(
                "callParticipantId",
                Value::string(text(participant, "callParticipantId")),
            )
            .eq("statusId", Value::string("ClsAnswered"))
            .disable_authz()
            .count()?
            > 0;
        if in_call && crate::call_assist::directs(facade, session, participant)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A share Assist may look at now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Share {
    pub call: String,
    /// The sharer's leg and user.
    pub leg: String,
    pub user: String,
    pub name: String,
    /// The number of this share in the call.
    pub epoch: i64,
}

/// The share `user_id` may have Assist look at in `call`, or why there is none, for the model to tell them.
pub(crate) fn share_of(facade: &EntityFacade, call: &str, user_id: &str) -> Result<Result<Share, String>, Error> {
    let refused = |why: &str| Ok(Err(why.to_string()));
    let session = one(facade, "moqui.call.CallSession", "callSessionId", call)?
        .filter(|session| text(session, "statusId") != "CssEnded");
    let Some(session) = session else {
        return refused("The call is over.");
    };
    if !SERVER_READABLE.contains(&text(&session, "encryptionMode").trim()) {
        return refused("The call is end-to-end encrypted, so Assist looks at nothing in it.");
    }
    let captions = one(facade, "moqui.call.CallCaptions", "callSessionId", call)?;
    let is = |field: &str| captions.as_ref().is_some_and(|row| text(row, field) == "Y");
    if !(is("captionsOn") && is("assistOn") && is("assistLookOn")) {
        return refused(
            "No host of the call lets Assist look at shared screens now. A host can, in the call's controls.",
        );
    }
    if !may_ask(facade, &session, user_id)? {
        return refused(
            "The person who asks is not in the call now, or may not ask Assist there: a host chooses who may, in the \
             call's people list.",
        );
    }
    let stage = stage_of(&session);
    let found = match stage["callLegId"].as_str() {
        Some(leg) => sharer(facade, leg)?,
        None => None,
    };
    let Some(Sharer { leg, participant, name }) = found.filter(|found| text(&found.leg, "statusId") == "ClsAnswered")
    else {
        return refused("Nobody shares a screen in the call now.");
    };
    match stage["kind"].as_str() {
        Some("screen") => {}
        Some("browser") => return refused(
            "What the call shows is the Assist presenter's own browser: whoever asks can ask the presenter about it.",
        ),
        Some("follow") => {
            return Ok(Err(format!(
                "{name} presents a screen of this system, which is followed and not filmed. Ask which one, and open it \
                 with the screen tool."
            )))
        }
        Some("board") => return refused("A whiteboard is shown in the call, not a screen."),
        _ => return refused("Nobody shares a screen in the call now."),
    }
    let user = text(&participant, "userId");
    if user.is_empty()
        || text(&participant, "identityKindEnumId") == "CikGuest"
        || text(&participant, "roleEnumId") == "CprGuest"
    {
        return Ok(Err(format!(
            "{name} is a guest of the call, and Assist never looks at a guest's screen."
        )));
    }
    if text(&leg, "legTypeEnumId") != "CltWeb" {
        return Ok(Err(format!(
            "{name} shares from a phone, whose app cannot give a picture. They can send a screenshot in the call's chat."
        )));
    }
    // the person's own choice in the call, and the share on the stage that says it
    if stage["assistLook"] != "on" || text(&participant, "assistLookOff") == "Y" {
        return Ok(Err(format!(
            "{name} turned off Assist's looking at their screen. Do not ask them to turn it on."
        )));
    }
    Ok(Ok(Share {
        call: call.to_string(),
        leg: text(&leg, "callLegId"),
        user,
        name,
        epoch: stage["inkEpoch"].as_i64().unwrap_or(0),
    }))
}

/// The call a run was asked in, by its capabilities.
pub(crate) fn call_of(caps: &crate::tools::ClientCaps) -> Option<String> {
    caps.iter()
        .find_map(|cap| cap.strip_prefix(CALL_CAP))
        .map(str::to_string)
}

/// Why the run `run_id` asks for no picture now though the share may be looked at: it has had one for each thing its user
/// asked (a try that gave none does not count), or the sharers' pages were asked a few times this minute.
pub(crate) fn too_many(facade: &EntityFacade, call: &str, run_id: &str) -> Result<Option<&'static str>, Error> {
    let looks = |field: &str, id: &str| -> Result<moqui_core::entity::EntityFind, Error> {
        Ok(facade.find(LOOK)?.eq(field, Value::string(id)).disable_authz())
    };
    let asked = 1 + facade
        .find(run::INPUT)?
        .eq("agentRunId", Value::string(run_id))
        .eq("inputKindEnumId", Value::string("AgikMessage"))
        .disable_authz()
        .count()?;
    let taken = looks("agentRunId", run_id)?.condition(Condition::is_not_null("takenDate"));
    if taken.count()? >= asked {
        return Ok(Some(
            "This request has had its picture, the one before. Work with that; for a newer one the person asks again.",
        ));
    }
    let since = moqui_core::user::stamp_value(run::now_millis() - 60_000);
    let lately = looks("callSessionId", call)?
        .condition(Condition::greater("askedDate", since))
        .count()?;
    Ok((lately >= A_MINUTE).then_some(
        "Assist asked for pictures of this call's screens a few times in the last minute. Say so, and to ask again in \
                    a minute.",
    ))
}

/// What a pause on a look names: the call, the share, and the call of the tool. A name of this kind is never a user's own
/// page's ([`crate::tools::page::Asked`]), whose second part is a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub call: String,
    pub leg: String,
    pub epoch: i64,
}

impl Asked {
    /// The pause's key for `share`, for the tool call `tool_call_id`.
    pub(crate) fn key(share: &Share, tool_call_id: &str) -> String {
        format!("look:c{}:{}:{}:{tool_call_id}", share.call, share.leg, share.epoch)
    }

    pub(crate) fn of(reference: &str) -> Option<Self> {
        let (key, _) = waits::parts(reference);
        let mut parts = key.strip_prefix("look:c")?.splitn(4, ':');
        Some(Self {
            call: parts.next()?.to_string(),
            leg: parts.next()?.to_string(),
            epoch: parts.next()?.parse().ok()?,
        })
    }
}

/// Call a service of the call engine, in the authorization in place; its errors come back as one.
fn call_service(verb_noun: &str, parameters: &Json) -> Result<(), Error> {
    let parameters: BTreeMap<String, Value> = match moqui_lib::json::from_json(parameters) {
        Value::Map(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    moqui_core::service::sync(&format!("{SERVICES}.{verb_noun}"), &parameters)?;
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::new(errors.join("; ")))
    }
}

/// A run that now waits for a picture: the sharer's page is asked. One that could not be is logged, and the run goes on
/// without when its time is over.
pub(crate) fn observe(factory: &Arc<ExecutionContextFactory>, batch: &RunEvents) {
    let asked = batch.events.iter().filter(|(_, event_type, _)| event_type == REQUEST);
    for (_, _, payload) in asked {
        let sent = factory
            .entity()
            .ok_or_else(|| Error::new("the entity facade is not installed"))
            .and_then(|facade| quietly(|| run::load_run(&facade, &batch.run_id)))
            .and_then(|run| run.ok_or_else(|| Error::new("the run is gone")))
            .and_then(|run| {
                call_service(
                    "ask#AssistLook",
                    &json!({"callSessionId": payload["callSessionId"], "callLegId": payload["callLegId"],
                        "requestId": payload["requestId"], "runId": batch.run_id, "askedByUserId": run.user_id}),
                )
            });
        if let Err(error) = sent {
            tracing::error!(
                "the sharer was not asked for the picture agent run {} waits for: {error}",
                batch.run_id
            );
        }
    }
}

type Out = Result<BTreeMap<String, Value>, Error>;

/// `answer#AssistLook`: the sharer's page gives the picture it was asked for, or says why it gives none.
fn answer_assist_look(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let param = |key: &str| {
        parameters
            .get(key)
            .filter(|value| !is_empty(value))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    let out = |taken: bool| Ok(BTreeMap::from([("taken".to_string(), Value::Bool(taken))]));
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return out(false);
    };
    let (run_id, request_id) = (param("runId"), param("requestId"));
    let me = moqui_core::user::current_user_id()?.unwrap_or_default();
    // every reason to refuse reads the same: the request is over
    let waiting = quietly(|| run::load_run(facade, &run_id))?.filter(|run| {
        run.state.is_paused()
            && run.pause_kind == Some(PauseKind::Page)
            && run.pause_ref.as_deref() == Some(request_id.as_str())
    });
    let (Some(run), Some(asked)) = (waiting, Asked::of(&request_id)) else {
        return out(false);
    };
    let mine = quietly(|| sharer(facade, &asked.leg))?.is_some_and(|found| {
        !me.is_empty() && text(&found.participant, "userId") == me && text(&found.leg, "callSessionId") == asked.call
    });
    if !mine {
        return out(false);
    }
    let file = parameters.get("frameFile").and_then(|value| match value {
        Value::Object(object) => object.downcast::<UploadedFile>(),
        _ => None,
    });
    let problem = |code: &str| json!({"problem": code});
    // what held when it was asked holds still
    let share = quietly(|| share_of(facade, &asked.call, &run.user_id))?;
    let most = crate::facade(&factory).conf().assist.max_attachment_bytes;
    let mut stored = None;
    let found = match (&share, file) {
        (Err(why), _) => json!({"problem": "refused", "why": why}),
        (Ok(share), _) if share.leg != asked.leg || share.epoch != asked.epoch => problem("gone"),
        (Ok(share), Some(file)) if file.size() > 0 && file.size() <= most => {
            let place = Place {
                user_id: &run.user_id,
                conversation_id: Some(&run.conversation_id),
                run_id: Some(&run.run_id),
            };
            let name = format!("{}'s shared screen", share.name);
            let kept = file
                .read_bytes()
                .and_then(|bytes| store::store(factory.resource(), facade, &place, &name, &bytes));
            match kept {
                Ok(image) => {
                    let found = json!({"image": image.reference(), "of": share.name});
                    stored = Some(image);
                    found
                }
                Err(error) => {
                    tracing::error!(
                        "the picture of a screen shared in call {} was not kept: {error}",
                        asked.call
                    );
                    problem("failed")
                }
            }
        }
        _ => {
            let said = param("problem");
            problem(PROBLEMS.iter().find(|code| **code == said).unwrap_or(&"failed"))
        }
    };
    let taken = quietly(|| waits::answered(&factory, facade, &run_id, &request_id, &found))?;
    let Some(image) = stored else {
        return out(taken);
    };
    if !taken {
        store::forget(factory.resource(), facade, &[&image.artifact_id]);
        return out(false);
    }
    let told = quietly(|| {
        call_service(
            "note#AssistLooked",
            &json!({"callSessionId": asked.call, "runId": run_id}),
        )
    });
    if let Err(error) = told {
        tracing::error!(
            "the people in call {} were not told that Assist looked at a screen: {error}",
            asked.call
        );
    }
    if let Ok(share) = &share {
        say_to_phones(&factory, facade, &run, share);
    }
    out(true)
}

/// A person on a phone line reads nothing: that Assist looked at a screen for a request in the chat is said aloud to a call
/// with one. A request that was heard is answered aloud, and says so itself.
fn say_to_phones(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run: &run::RunRow, share: &Share) {
    let leg = quietly(|| -> Result<Option<String>, Error> {
        let heard = one(facade, run::RUN, "agentRunId", &run.run_id)?
            .is_some_and(|row| text(&row, "clientRequestId").starts_with("call:"));
        let phones = facade
            .find(LEG)?
            .eq("callSessionId", Value::string(&share.call))
            .eq("statusId", Value::string("ClsAnswered"))
            .condition(Condition::is_in(
                "legTypeEnumId",
                vec![Value::string("CltPstn"), Value::string("CltSipDevice")],
            ))
            .disable_authz()
            .count()?;
        if heard || phones == 0 {
            return Ok(None);
        }
        let captions = one(facade, "moqui.call.CallCaptions", "callSessionId", &share.call)?;
        Ok(captions.and_then(|row| text_of(&row, "assistLegId")))
    });
    match leg {
        Ok(Some(leg)) => {
            let by = one_line(&crate::chat::display_name(facade, &run.user_id), 60);
            let id = format!("{}-looked-{}", run.run_id, run::now_millis());
            let line = format!("I looked at the screen {} shares: {by} asked in the chat.", share.name);
            crate::call_assist::announce(factory, &leg, &id, &line);
        }
        Ok(None) => {}
        Err(error) => tracing::error!(
            "the phones in call {} were not told that Assist looked at a screen: {error}",
            share.call
        ),
    }
}

/// Whose shared screens a run was given a picture of, for the answer's card ([`crate::chat_pictures::names_of_run`]).
pub(crate) fn names_of_run(facade: &EntityFacade, run_id: &str) -> Vec<Json> {
    let names = quietly(|| -> Result<Vec<Json>, Error> {
        let looks = facade
            .find(LOOK)?
            .eq("agentRunId", Value::string(run_id))
            .condition(Condition::is_not_null("takenDate"))
            .order_by("askedDate", false)
            .disable_authz()
            .list()?;
        let mut names = Vec::new();
        for look in looks.iter() {
            let name = sharer(facade, &text(look, "callLegId"))?.map_or_else(someone, |found| found.name);
            names.push(json!({"name": name, "screen": true}));
        }
        Ok(names)
    });
    names.unwrap_or_else(|error| {
        tracing::error!("the looks of agent run {run_id} were not read: {error}");
        Vec::new()
    })
}

#[cfg(test)]
#[path = "call_look_tests.rs"]
mod tests;
