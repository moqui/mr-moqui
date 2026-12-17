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

//! Who sees the document an agent asks to change ([`super::grant`]): what a [`grant`](super::grant) is given for, and why
//! it asks again.
//!
//! Who sees a document is known by its kind, so the tool names a service that tells it (`agent-tool.readers`, the
//! interface `org.moqui.agent.AgentServices.get#DocumentReaders`): a title and a line for the card, and the people outside
//! who see it. The calls are looked at here, for a document of any kind. A guest of a live call sees the board opened in
//! it (`CallBoard`) and what is on its stage; when that is a shared screen or page, what it shows cannot be told, so in a
//! call of the user's with a guest in it the document is taken to be there.

use std::collections::BTreeMap;

use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::run::quietly;
use crate::text_of;

const CALL: &str = "moqui.call.CallSession";
const PERSON: &str = "moqui.call.CallParticipant";
const BOARD: &str = "moqui.call.CallBoard";
/// The id field of the pages a call opens as its board.
const PAGE: &str = "wikiPageId";

/// The longest title, name and line of readers kept.
const TEXT_MAX: usize = 200;

/// Someone outside who sees a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outsider {
    /// Who and how, the same at each look: another share or another guest is another key.
    pub key: String,
    /// For the card.
    pub name: String,
}

/// Who sees a document, as of now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audience {
    /// What the document is called, when its kind tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Who else sees it, in a line for the card, when its kind tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<String>,
    #[serde(default)]
    pub outside: Vec<Outsider>,
    /// It could not be told: nothing is allowed for longer than one call.
    #[serde(default)]
    pub unknown: bool,
}

impl Audience {
    /// Those outside here that `before` did not have.
    pub fn newly_outside(&self, before: &Audience) -> Vec<&Outsider> {
        self.outside
            .iter()
            .filter(|now| !before.outside.iter().any(|was| was.key == now.key))
            .collect()
    }
}

/// Who sees the document `id`, an id of `field`, that `user_id` (the current user) asks an agent to change; `readers` is
/// the service that tells it for its kind, without which it is not known.
pub fn of(facade: &EntityFacade, user_id: &str, field: &str, id: &str, readers: Option<&str>) -> Audience {
    let _fence = fence::enter(format!("who sees {field} {id}"));
    let mut audience = match readers.map(|service| told(service, id)).transpose() {
        Ok(told) => told.unwrap_or_else(|| Audience {
            unknown: true,
            ..Audience::default()
        }),
        Err(error) => {
            tracing::error!("who sees the document {id} could not be told: {error}");
            Audience {
                unknown: true,
                ..Audience::default()
            }
        }
    };
    match quietly(|| in_calls(facade, user_id, field, id)) {
        Ok(guests) => audience.outside.extend(guests),
        Err(error) => {
            tracing::error!("whether a guest of a call sees the document {id} could not be told: {error}");
            audience.unknown = true;
        }
    }
    audience.outside.sort_by(|left, right| left.key.cmp(&right.key));
    audience.outside.dedup_by(|later, earlier| later.key == earlier.key);
    audience
}

/// What the document's own kind tells.
fn told(service: &str, id: &str) -> Result<Audience, Error> {
    let parameters = BTreeMap::from([("documentId".to_string(), Value::string(id))]);
    let mark = moqui_core::context::ExecutionContext::with_current(|ec| ec.message().error_mark());
    // the screen names the service, and it checks itself what the user may see: a user need hold no right to it
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let out = sync_checked(service, &parameters, &options);
    if let Some(mark) = mark {
        moqui_core::context::ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark));
    }
    let out = out.map_err(|error| Error::new(error.message().to_string()))?;
    let text = |name: &str| {
        out.get(name)
            .map(to_plain_string)
            .map(|text| crate::prompt::one_line(&text, TEXT_MAX))
            .filter(|text| !text.is_empty())
    };
    let listed = out.get("outsideList").map_or(Json::Null, moqui_lib::json::to_json);
    let outside = match listed {
        Json::Null => Vec::new(),
        Json::Array(list) => list
            .iter()
            .map(|one| {
                let id = one["id"].as_str().filter(|id| !id.is_empty())?;
                Some(Outsider {
                    key: format!("{service}:{id}"),
                    name: crate::prompt::one_line(one["name"].as_str().unwrap_or(id), TEXT_MAX),
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| Error::new(format!("{service} answered someone outside with no id")))?,
        _ => return Err(Error::new(format!("{service} answered an outsideList that is no list"))),
    };
    Ok(Audience {
        title: text("title"),
        readers: text("readers"),
        outside,
        unknown: false,
    })
}

/// The guests in live calls who see it, or may.
fn in_calls(facade: &EntityFacade, user_id: &str, field: &str, id: &str) -> Result<Vec<Outsider>, Error> {
    let rows = |entity: &str, conditions: Vec<Condition>| -> Result<Vec<EntityValue>, Error> {
        let mut find = facade.find(entity)?;
        for condition in conditions {
            find = find.condition(condition);
        }
        Ok(find.disable_authz().list()?.values().to_vec())
    };
    let is = |name: &str, value: &str| Condition::equals(name, Value::string(value));
    let live = rows(CALL, vec![is("statusId", "CssActive")])?;
    if live.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Value> = live
        .iter()
        .filter_map(|call| text_of(call, "callSessionId"))
        .map(Value::string)
        .collect();
    let people = rows(
        PERSON,
        vec![
            Condition::is_in("callSessionId", ids),
            is("admissionStatusId", "CasAdmitted"),
        ],
    )?;
    let boards = if field == PAGE {
        rows(BOARD, vec![is(PAGE, id), Condition::is_null("closedDate")])?
    } else {
        Vec::new()
    };
    let mut seen = Vec::new();
    for call in &live {
        let call_id = text_of(call, "callSessionId").unwrap_or_default();
        let of_call = |row: &&EntityValue| text_of(row, "callSessionId").as_deref() == Some(call_id.as_str());
        let guests: Vec<&EntityValue> = people
            .iter()
            .filter(of_call)
            .filter(|person| text_of(person, "identityKindEnumId").as_deref() == Some("CikGuest"))
            .collect();
        if guests.is_empty() {
            continue;
        }
        let stage: Json = match text_of(call, "stageStateJson") {
            Some(text) => serde_json::from_str(&text)
                .map_err(|error| Error::new(format!("the stage of call {call_id} does not read: {error}")))?,
            None => Json::Null,
        };
        let kind = stage["kind"].as_str().unwrap_or_default();
        let board = boards.iter().any(|board| of_call(&board))
            || (kind == "board" && field == PAGE && stage[PAGE] == json!(id));
        let is_in = people
            .iter()
            .filter(of_call)
            .any(|person| text_of(person, "userId").as_deref() == Some(user_id));
        // a screen, a page others follow or the presenter's browser: what it shows is not said
        let shared = is_in && !kind.is_empty() && kind != "board";
        if !board && !shared {
            continue;
        }
        let way = if board {
            "board".to_string()
        } else {
            format!("{kind}:{}", stage["callLegId"].as_str().unwrap_or_default())
        };
        for guest in guests {
            let person = text_of(guest, "callParticipantId").unwrap_or_default();
            let name = text_of(guest, "displayName").unwrap_or_else(|| "Guest".to_string());
            let name = crate::prompt::one_line(&name, 60);
            seen.push(Outsider {
                key: format!("{call_id}:{way}:{person}"),
                name: if board {
                    format!("{name} (a guest of a call)")
                } else {
                    format!("{name} (a guest of a call, where a screen is shared)")
                },
            });
        }
    }
    Ok(seen)
}
