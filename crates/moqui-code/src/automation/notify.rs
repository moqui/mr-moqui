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

//! Attention: the notification inbox and push alerts (plan 08 §1, K6c).
//!
//! [`record`] runs after an event commits. It writes one inbox entry per recipient and event, honoring the topic and
//! thread preferences, and one push alert per user and event. A push carries the phase, the link and the event ID,
//! never the message body. Reading and opening recheck thread access each time.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{Refusal, INBOX, PUSH};
use crate::effect::{self, EffectSpec};
use crate::support::{in_tx, json_of, json_text, millis_of, stamp, text_of};

/// The push effect.
pub const PUSH_EFFECT: &str = "push.send";
const SEND_SERVICE: &str = "org.moqui.ui.NotificationServices.send#WebPush";
const TOPIC_USER: &str = "moqui.security.user.NotificationTopicUser";
const TOPIC: &str = "moqui.security.user.NotificationTopic";
const SUBSCRIPTION: &str = "moqui.security.user.WebPushSubscription";

/// What happened, as the inbox names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Completion,
    Failure,
    Approval,
    Input,
    Guest,
}

impl Kind {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Failure => "failure",
            Self::Approval => "approval",
            Self::Input => "input",
            Self::Guest => "guest",
        }
    }

    /// The `NotificationTopic` the kind belongs to.
    #[must_use]
    pub const fn topic(self) -> &'static str {
        match self {
            Self::Completion | Self::Failure => "AgentCode",
            Self::Approval => "AgentCodeApproval",
            Self::Input => "AgentCodeInput",
            Self::Guest => "AgentCodeGuest",
        }
    }

    // the agentPrefs flag that turns this kind's push off
    const fn pref(self) -> &'static str {
        match self {
            Self::Completion => "notifyOnCompletion",
            Self::Failure => "notifyOnFailure",
            Self::Approval => "notifyOnApproval",
            Self::Input => "notifyOnInput",
            Self::Guest => "notifyOnGuest",
        }
    }
}

/// One committed event.
#[derive(Debug, Clone)]
pub struct Event<'a> {
    pub event_id: &'a str,
    pub kind: Kind,
    pub conversation_id: &'a str,
    /// The run phase for the push (for example `completed`, `waiting`).
    pub phase: &'a str,
}

fn thread(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(crate::shell::CONVERSATION)?
        .eq("conversationId", Value::string(id))
        .disable_authz()
        .one()
}

fn may_read(facade: &EntityFacade, user: &str, conversation_id: &str) -> Result<bool, Error> {
    Ok(thread(facade, conversation_id)?.is_some_and(|t| {
        text_of(&t, "userId").as_deref() == Some(user) && text_of(&t, "statusId").as_deref() != Some("AgcDeleted")
    }))
}

fn flag(row: Option<&EntityValue>, field: &str) -> Option<bool> {
    row.and_then(|r| text_of(r, field)).map(|v| v == "Y")
}

/// Write the inbox entries and push alerts for one committed event. A replay of the event writes nothing new.
/// Returns the number of new inbox entries.
///
/// # Errors
///
/// A storage failure.
pub fn record(facade: &EntityFacade, event: &Event<'_>, now: i64) -> Result<usize, Error> {
    in_tx(facade, INBOX, || {
        let Some(t) = thread(facade, event.conversation_id)? else {
            return Ok(0);
        };
        let Some(user) = text_of(&t, "userId") else {
            return Ok(0);
        };
        if !may_read(facade, &user, event.conversation_id)? {
            return Ok(0);
        }
        let topic = event.kind.topic();
        let topic_row = facade
            .find(TOPIC)?
            .eq("topic", Value::string(topic))
            .disable_authz()
            .one()?;
        let user_row = facade
            .find(TOPIC_USER)?
            .eq("topic", Value::string(topic))
            .eq("userId", Value::string(&user))
            .disable_authz()
            .one()?;
        let receive = flag(user_row.as_ref(), "receiveNotifications")
            .or_else(|| flag(topic_row.as_ref(), "receiveNotifications"))
            .unwrap_or(true);
        let thread_pref = facade
            .find(crate::shell::CONVERSATION_USER)?
            .eq("conversationId", Value::string(event.conversation_id))
            .eq("userId", Value::string(&user))
            .disable_authz()
            .one()?
            .and_then(|r| text_of(&r, "notifyEnumId"));
        if !receive || thread_pref.as_deref() == Some("AgcnNone") {
            return Ok(0);
        }
        let seen = facade
            .find(INBOX)?
            .eq("userId", Value::string(&user))
            .eq("eventId", Value::string(event.event_id))
            .disable_authz()
            .one()?;
        if seen.is_some() {
            return Ok(0);
        }
        let mut entry = facade.make_value(INBOX)?;
        entry.set("userId", Value::string(&user));
        entry.set("eventId", Value::string(event.event_id));
        entry.set("topic", Value::string(topic));
        entry.set("kind", Value::string(event.kind.name()));
        entry.set("conversationId", Value::string(event.conversation_id));
        entry.set("createdDate", stamp(now));
        entry.create(facade)?;
        let push = flag(user_row.as_ref(), "pushNotifications")
            .or_else(|| flag(topic_row.as_ref(), "pushNotifications"))
            .unwrap_or(true);
        if push {
            alert(facade, &user, event, now)?;
        }
        Ok(1)
    })
}

/// The push payload: phase, link and event ID. No message body.
#[must_use]
pub fn payload(event: &Event<'_>) -> serde_json::Value {
    json!({
        "eventId": event.event_id,
        "kind": event.kind.name(),
        "phase": event.phase,
        "link": format!("/agent/thread/{}", event.conversation_id),
    })
}

fn alert(facade: &EntityFacade, user: &str, event: &Event<'_>, now: i64) -> Result<(), Error> {
    let devices = facade
        .find(SUBSCRIPTION)?
        .eq("userId", Value::string(user))
        .condition(Condition::is_null("disabledDate"))
        .disable_authz()
        .list()?
        .into_values();
    let allowed: Vec<String> = devices
        .iter()
        .filter(|d| {
            let prefs = json_of(d, "agentPrefs");
            prefs["notificationsEnabled"].as_bool() != Some(false) && prefs[event.kind.pref()].as_bool() != Some(false)
        })
        .filter_map(|d| text_of(d, "webPushSubscriptionId"))
        .collect();
    if allowed.is_empty() {
        return Ok(());
    }
    let sent = facade
        .find(PUSH)?
        .eq("userId", Value::string(user))
        .eq("eventId", Value::string(event.event_id))
        .disable_authz()
        .one()?;
    if sent.is_some() {
        return Ok(());
    }
    let body = payload(event);
    let mut row = facade.make_value(PUSH)?;
    row.set("userId", Value::string(user));
    row.set("eventId", Value::string(event.event_id));
    row.set("subscriptionIds", Value::string(allowed.join(",")));
    row.set("payloadJson", Value::string(json_text(&body)));
    row.set("createdDate", stamp(now));
    row.create(facade)?;
    effect::enqueue(
        facade,
        &EffectSpec {
            effect_type: PUSH_EFFECT.into(),
            conversation_id: Some(event.conversation_id.into()),
            payload: json!({"userId": user, "eventId": event.event_id}),
        },
    )?;
    Ok(())
}

/// One inbox item the user may still read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub event_id: String,
    pub kind: String,
    pub topic: String,
    pub conversation_id: String,
    pub read: bool,
}

/// The user's inbox, newest first, with the unread count. Items of threads the user lost access to are left out.
///
/// # Errors
///
/// A storage failure.
pub fn inbox(facade: &EntityFacade, user: &str) -> Result<(Vec<Item>, usize), Error> {
    let rows = facade
        .find(INBOX)?
        .eq("userId", Value::string(user))
        .order_by("createdDate", true)
        .disable_authz()
        .list()?
        .into_values();
    let mut items = Vec::new();
    for row in rows {
        let conversation_id = text_of(&row, "conversationId").unwrap_or_default();
        if !may_read(facade, user, &conversation_id)? {
            continue;
        }
        items.push(Item {
            event_id: text_of(&row, "eventId").unwrap_or_default(),
            kind: text_of(&row, "kind").unwrap_or_default(),
            topic: text_of(&row, "topic").unwrap_or_default(),
            conversation_id,
            read: millis_of(&row, "readDate").is_some(),
        });
    }
    let unread = items.iter().filter(|i| !i.read).count();
    Ok((items, unread))
}

/// Open an item from the inbox or a push link: thread access is checked again. Marks it read.
///
/// # Errors
///
/// A storage failure.
pub fn open(facade: &EntityFacade, user: &str, event_id: &str, now: i64) -> Result<Result<String, Refusal>, Error> {
    in_tx(facade, INBOX, || {
        let Some(mut row) = facade
            .find(INBOX)?
            .eq("userId", Value::string(user))
            .eq("eventId", Value::string(event_id))
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NotFound));
        };
        let conversation_id = text_of(&row, "conversationId").unwrap_or_default();
        if !may_read(facade, user, &conversation_id)? {
            return Ok(Err(Refusal::Forbidden));
        }
        if millis_of(&row, "readDate").is_none() {
            row.set("readDate", stamp(now));
            row.update(facade)?;
        }
        Ok(Ok(conversation_id))
    })
}

/// The `push.send` effect: `send#WebPush` to the user's devices, tagged by event ID so a repeat replaces the alert.
fn send(facade: &EntityFacade, effect: &crate::effect::Effect) -> Result<(), Error> {
    let user = effect.payload["userId"].as_str().unwrap_or_default();
    let event_id = effect.payload["eventId"].as_str().unwrap_or_default();
    let Some(row) = facade
        .find(PUSH)?
        .eq("userId", Value::string(user))
        .eq("eventId", Value::string(event_id))
        .disable_authz()
        .one()?
    else {
        return Ok(());
    };
    let body = json_of(&row, "payloadJson");
    let link = body["link"].as_str().unwrap_or_default();
    let conversation = link.rsplit('/').next().unwrap_or_default();
    if !may_read(facade, user, conversation)? {
        return Ok(());
    }
    let parameters = std::collections::BTreeMap::from([
        ("userIdList".to_string(), Value::List(vec![Value::string(user)])),
        (
            "title".to_string(),
            Value::string(format!("Agent {}", body["phase"].as_str().unwrap_or("update"))),
        ),
        ("link".to_string(), Value::string(link)),
        ("topic".to_string(), Value::string("AgentCode")),
        ("tag".to_string(), Value::string(event_id)),
    ]);
    moqui_core::service::call::async_call(SEND_SERVICE, &parameters).map_err(|err| Error::new(err.to_string()))
}

inventory::submit! { crate::effect::EffectHandler { effect_type: PUSH_EFFECT, run: send } }
