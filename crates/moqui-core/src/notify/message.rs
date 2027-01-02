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

//! Notification message builder. Recipient rows are one find per source, not one find per user.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use indexmap::IndexMap;
use moqui_lib::object::{basic_convert, to_plain_string, Value};
use moqui_lib::sync::lock;

use super::links::{self, Addressed};
use super::topic::{self, TopicMessage, NOTIFICATION_MESSAGE};
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::entity::{Condition, EntityFacade, EntityValue};
use crate::transaction::{TransactionAttribute, TransactionManager};

const TOPIC: &str = "moqui.security.user.NotificationTopic";
const TOPIC_USER: &str = "moqui.security.user.NotificationTopicUser";
const MESSAGE: &str = "moqui.security.user.NotificationMessage";
const MESSAGE_USER: &str = "moqui.security.user.NotificationMessageUser";
const USER_ACCOUNT: &str = "moqui.security.UserAccount";
const TOPIC_REGISTRATION: &str = "moqui.server.TopicRegistration";
pub(super) const GROUP_MEMBER: &str = "moqui.security.UserGroupMember";
const EMAIL_SERVICE: &str = "org.moqui.mail.EmailServices.send#EmailTemplate";

/// The fields of a notification that say why it came, what it is about, who did it and from which app (IronStone
/// design-drawers-commons §19, "Notification fields and approvals"). They are stored on the `NotificationMessage` row
/// and sent in the wrapped message.
#[derive(Debug, Default, Clone)]
struct RecordFields {
    reason_enum_id: Option<String>,
    record_entity_name: Option<String>,
    record_id: Option<String>,
    actor_user_id: Option<String>,
    app_name: Option<String>,
}

/// The `enumCode` of each `NotificationReason` and its `enumId`, so a sender may name the reason by its short name.
const REASON_CODES: [(&str, &str); 7] = [
    ("mention", "NrMention"),
    ("assignment", "NrAssignment"),
    ("approval", "NrApproval"),
    ("dateAlert", "NrDateAlert"),
    ("reminder", "NrReminder"),
    ("comment", "NrComment"),
    ("system", "NrSystem"),
];

/// The link of a notification that every client may follow, by the browser's rule (MoquiLib.js `followableLink`): a path,
/// or an http, https, mailto or tel URL, the spaces around it cut; none for another scheme, an empty link or one with a
/// control character anywhere, which each reader treats in its own way.
pub(super) fn followable_link(link: &str) -> Option<String> {
    if link.contains(char::is_control) {
        return None;
    }
    let link = link.trim();
    let scheme = link.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| {
        scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
    });
    let followed = scheme.is_none_or(|scheme| {
        ["http", "https", "mailto", "tel"]
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    });
    (followed && !link.is_empty()).then(|| link.to_string())
}

fn non_empty(text: String) -> Option<String> {
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// A notification to send. A title template and the topic's own templates expand once, in [`Self::send`].
#[derive(Debug, Default)]
pub struct NotificationMessage {
    topic: String,
    sub_topic: Option<String>,
    user_ids: Vec<String>,
    user_group_id: Option<String>,
    direct_only: bool,
    message_map: Option<moqui_lib::object::ValueMap>,
    message_json: Option<String>,
    given_title: Option<GivenTitle>,
    /// The links given, in the order they are tried ([`Self::links`]); none for the topic's own.
    given_links: Vec<String>,
    title_text: Option<String>,
    /// The first link, everyone's but the recipients' who may open only a later one.
    link_text: Option<String>,
    type_name: Option<String>,
    show_alert: Option<bool>,
    alert_no_auto_hide: Option<bool>,
    persist: Option<bool>,
    email_template_id: Option<String>,
    email_message_save: Option<bool>,
    record: RecordFields,
    notification_message_id: Option<String>,
    notify_user_ids: Vec<String>,
    email_message_id_by_user_id: HashMap<String, String>,
}

/// The title a caller gave.
#[derive(Debug, Clone)]
enum GivenTitle {
    /// As written ([`NotificationMessage::title`]).
    Text(String),
    /// Expanded when it is sent ([`NotificationMessage::title_template`]).
    Template(String),
}

impl NotificationMessage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn topic(&mut self, topic: impl Into<String>) -> &mut Self {
        self.topic = topic.into();
        self
    }

    pub fn sub_topic(&mut self, sub_topic: impl Into<String>) -> &mut Self {
        self.sub_topic = Some(sub_topic.into());
        self
    }

    pub fn user_id(&mut self, user_id: impl Into<String>) -> &mut Self {
        let user_id = user_id.into();
        if !user_id.is_empty() && !self.user_ids.iter().any(|id| id == &user_id) {
            self.user_ids.push(user_id);
        }
        self
    }

    pub fn user_ids<I, S>(&mut self, user_ids: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for user_id in user_ids {
            self.user_id(user_id);
        }
        self
    }

    pub fn user_group_id(&mut self, user_group_id: impl Into<String>) -> &mut Self {
        self.user_group_id = Some(user_group_id.into());
        self
    }

    /// Send to the named users and group alone: a user who subscribed to every message of the topic
    /// (`NotificationTopicUser.allNotifications`) does not receive it. For a message whose content is only its
    /// recipients' to read, such as a business alert's values (moqui-report alert_delivery.rs).
    pub fn direct_only(&mut self, direct_only: bool) -> &mut Self {
        self.direct_only = direct_only;
        self
    }

    pub fn message_map(&mut self, message: moqui_lib::object::ValueMap) -> &mut Self {
        self.message_json = None;
        self.message_map = Some(message);
        self
    }

    pub fn message_json(&mut self, message: impl Into<String>) -> &mut Self {
        self.message_map = None;
        self.message_json = Some(message.into());
        self
    }

    /// The title, a text taken as written: callers build it from names, addresses and what a person or another server
    /// wrote, where `${...}` would run as script. One with values to expand is a [`Self::title_template`].
    pub fn title(&mut self, title: impl Into<String>) -> &mut Self {
        self.given_title = Some(GivenTitle::Text(title.into()));
        self
    }

    /// The title as a template, expanded as script with the message's fields when it is sent: a fixed text of the
    /// caller's, or one only a holder of `DATABASE_ADMIN` writes, that takes each value by its name in the message.
    pub fn title_template(&mut self, template: impl Into<String>) -> &mut Self {
        self.given_title = Some(GivenTitle::Template(template.into()));
        self
    }

    /// The link, a path or an http, https, mailto or tel URL; the message goes without any other ([`followable_link`]).
    /// It is taken as written: unlike the title and the topic's `linkTemplate`, a caller's link is not expanded, since
    /// callers build it from request and record values, where `${...}` would run as script
    /// (plans/archive/Security-Review.md SEC-SCR-05). No caller passed a template here.
    pub fn link(&mut self, link: impl Into<String>) -> &mut Self {
        self.links([link])
    }

    /// Several links, for a record that more than one app has a page for: each recipient gets the first they may open, as
    /// with the links of a topic. Each is taken as [`Self::link`] takes its one; the empty ones are left out.
    pub fn links<I, S>(&mut self, links: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.given_links = links
            .into_iter()
            .map(Into::into)
            .filter(|link: &String| !link.is_empty())
            .collect();
        self
    }

    /// `info`, `success`, `warning`, or `danger`. An unknown value fails in [`Self::send`].
    pub fn notification_type(&mut self, type_name: impl Into<String>) -> &mut Self {
        self.type_name = Some(type_name.into());
        self
    }

    pub fn show_alert(&mut self, show: bool) -> &mut Self {
        self.show_alert = Some(show);
        self
    }

    pub fn alert_no_auto_hide(&mut self, no_auto_hide: bool) -> &mut Self {
        self.alert_no_auto_hide = Some(no_auto_hide);
        self
    }

    /// When unset, [`Self::send`] uses the topic's `persistOnSend`. A missing topic does not persist.
    pub fn persist(&mut self, persist: bool) -> &mut Self {
        self.persist = Some(persist);
        self
    }

    pub fn email_template_id(&mut self, email_template_id: impl Into<String>) -> &mut Self {
        let email_template_id = email_template_id.into();
        self.email_template_id = if email_template_id.is_empty() {
            None
        } else {
            Some(email_template_id)
        };
        self
    }

    pub fn email_message_save(&mut self, save: bool) -> &mut Self {
        self.email_message_save = Some(save);
        self
    }

    /// The `NotificationReason` of the notification: an `enumId` (`NrMention`), or the short name of one of the seeded
    /// reasons (`mention`, `assignment`, `approval`, `dateAlert`, `reminder`, `comment`, `system`). Empty clears it.
    pub fn reason(&mut self, reason: impl Into<String>) -> &mut Self {
        let reason = reason.into();
        let enum_id = REASON_CODES
            .iter()
            .find(|(code, _)| *code == reason)
            .map(|(_, enum_id)| (*enum_id).to_string())
            .unwrap_or(reason);
        self.record.reason_enum_id = non_empty(enum_id);
        self
    }

    /// The record the notification is about. Empty clears it.
    pub fn record(&mut self, entity_name: impl Into<String>, record_id: impl Into<String>) -> &mut Self {
        self.record_entity_name(entity_name).record_id(record_id)
    }

    pub fn record_entity_name(&mut self, entity_name: impl Into<String>) -> &mut Self {
        self.record.record_entity_name = non_empty(entity_name.into());
        self
    }

    pub fn record_id(&mut self, record_id: impl Into<String>) -> &mut Self {
        self.record.record_id = non_empty(record_id.into());
        self
    }

    /// Who did what the notification tells of. When unset, [`Self::send`] uses the current user, if any.
    pub fn actor_user_id(&mut self, actor_user_id: impl Into<String>) -> &mut Self {
        self.record.actor_user_id = non_empty(actor_user_id.into());
        self
    }

    /// The app the notification comes from: an app root's name, as in its `/qapps` path.
    pub fn app_name(&mut self, app_name: impl Into<String>) -> &mut Self {
        self.record.app_name = non_empty(app_name.into());
        self
    }

    pub fn reason_enum_id(&self) -> Option<&str> {
        self.record.reason_enum_id.as_deref()
    }

    pub fn topic_name(&self) -> &str {
        &self.topic
    }

    /// Java's `getNotificationTopic`: the `NotificationTopic` row of the topic, `None` when the topic has none.
    ///
    /// # Errors
    ///
    /// Returns an error when the entity facade is not installed or the find fails.
    pub fn notification_topic(&self) -> Result<Option<EntityValue>, Error> {
        if self.topic.is_empty() {
            return Ok(None);
        }
        let facade = current_facade()?;
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        Ok(facade.find(TOPIC)?.eq("topic", Value::string(&self.topic)).one()?)
    }

    /// Expanded title from the last [`Self::send`]. Not expanded again.
    pub fn title_text(&self) -> Option<&str> {
        self.title_text.as_deref()
    }

    /// The expanded link from the last [`Self::send`], the first when there are more: a recipient who may open only a
    /// later one has that one on their `NotificationMessageUser` row. Not expanded again.
    pub fn link_text(&self) -> Option<&str> {
        self.link_text.as_deref()
    }

    pub fn notification_message_id(&self) -> Option<&str> {
        self.notification_message_id.as_deref()
    }

    /// Recipients from the last [`Self::send`].
    pub fn notify_user_ids(&self) -> &[String] {
        &self.notify_user_ids
    }

    /// The `EmailMessage` id each recipient's email saved in the last [`Self::send`], when the send
    /// created one (`emailMessageSave`). Empty for a send that waits for its transaction's commit.
    pub fn email_message_id_by_user_id(&self) -> &HashMap<String, String> {
        &self.email_message_id_by_user_id
    }

    /// Resolve recipients, persist when required, publish, then try email and Web Push.
    ///
    /// Inside a transaction the topic, the settings and the recipients are read in it and the rows written in it, so
    /// they commit or roll back with it, but nothing leaves the process until it commits: the socket message, the
    /// emails and the pushes go then, and none of them if it rolls back. A row write that fails is a statement of that
    /// transaction, so besides this call's error it marks the transaction rollback-only. The rest runs in a commit hook
    /// on this thread, in the context the commit ran in (so as the user signed in there, with authorization disabled as
    /// in this call), or in a new context with no user when none is entered then. [`Self::email_message_id_by_user_id`]
    /// stays empty, the emails being sent later. With no transaction in place all of it happens in this call, the rows
    /// in a transaction of their own.
    ///
    /// A failed email or push is logged. It does not fail this call, nor does a failed publish stop the emails and
    /// pushes.
    ///
    /// # Errors
    ///
    /// Returns an error when the topic name or type is invalid, expansion fails, or the rows cannot be written. A failed
    /// publish is logged, not returned, as its rows are stored and its emails and pushes tried by then: a caller that
    /// retries on an error sends nothing twice. After a commit every failure is logged.
    pub fn send(&mut self) -> Result<(), Error> {
        if self.topic.is_empty() {
            return Err(Error::new("notification topic is required"));
        }
        // under the read fence or in a sim preview nothing is published
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Notify, &self.topic)?;
        let facade = current_facade()?;
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let topic = facade.find(TOPIC)?.eq("topic", Value::string(&self.topic)).one()?;
        let type_name = resolve_type(self.type_name.as_deref(), topic.as_ref())?;
        let persist = resolve_persist(self.persist, topic.as_ref());
        let show_alert = resolve_bool(self.show_alert, topic.as_ref(), "showAlert");
        let alert_no_auto_hide = resolve_bool(self.alert_no_auto_hide, topic.as_ref(), "alertNoAutoHide");
        let message = self.resolved_message()?;
        if self.record.actor_user_id.is_none() {
            self.record.actor_user_id = crate::user::current_user_id()
                .ok()
                .flatten()
                .filter(|id| !id.is_empty());
        }
        self.title_text = Some(match &self.given_title {
            Some(GivenTitle::Text(text)) if !text.is_empty() => text.clone(),
            Some(GivenTitle::Template(template)) if !template.is_empty() => expand_template(template, &message)?,
            _ => {
                let template = topic_title(topic.as_ref(), &type_name);
                expand_template(template.as_deref().unwrap_or(""), &message)?
            }
        });
        let links = if self.given_links.is_empty() {
            links::of_topic(&facade, &self.topic, topic.as_ref(), &message)?
        } else {
            links::given(&self.topic, &self.given_links)
        };
        self.link_text = Some(links.first().cloned().unwrap_or_default());
        let resolved = resolve_users(
            &facade,
            &self.topic,
            &self.user_ids,
            self.user_group_id.as_deref(),
            topic.as_ref(),
            self.direct_only,
        )?;
        self.notify_user_ids = resolved.users;
        let addressed = links::for_recipients(&facade, links, &self.notify_user_ids);
        let caller_tx = open_transaction(&facade);
        // whose row says from the start that a mail is under way, so a digest made meanwhile leaves it
        let mailed: HashSet<String> = match template_of(self.email_template_id.as_deref(), topic.as_ref()) {
            Some(_) => self
                .notify_user_ids
                .iter()
                .filter(|user_id| mailed_at(user_id, &resolved.emails, &resolved.topic_users, topic.as_ref()).is_some())
                .cloned()
                .collect(),
            None => HashSet::new(),
        };
        let (stored, sent) = if persist {
            let sent = now_value();
            let row = message_row(
                &facade,
                &self.topic,
                self.sub_topic.as_deref(),
                self.user_group_id.as_deref(),
                &sent,
                stored_json(&message, self.message_json.as_deref()),
                self.title_text.as_deref().unwrap_or(""),
                self.link_text.as_deref().unwrap_or(""),
                &type_name,
                // the message's own showAlert, unset unless show_alert was called; the topic's default is for the
                // message sent now, which wrapped_message gives it
                self.show_alert.unwrap_or(false),
                &self.record,
            )?;
            let id = field_str(&row, "notificationMessageId").unwrap_or_default();
            // In a transaction the rows are its own: they commit or roll back with the change they tell of, a write
            // that fails is this call's error, and a later find in the transaction sees them. Else they go out with
            // the rest, below.
            let stored = if caller_tx.is_some() {
                persist_rows(
                    &facade,
                    &row,
                    &id,
                    &addressed,
                    &mailed,
                    TransactionAttribute::UseOrBegin,
                )?;
                None
            } else {
                Some(row)
            };
            self.notification_message_id = Some(id);
            (stored, Some(sent))
        } else {
            (None, None)
        };
        let wrapped = wrapped_message(
            self,
            topic.as_ref(),
            message,
            &type_name,
            persist,
            show_alert,
            alert_no_auto_hide,
            sent.as_ref(),
        );
        let message_id = match self.notification_message_id.clone() {
            Some(id) => id,
            None => new_id()?,
        };
        // A persisted message is in its users' lists; those who want it pushed get a Web Push to each browser they
        // subscribed. A socket-only message (a chat event, a signal) never is, nor a topic the chat push worker pushes
        // (a mention goes with its message, by the room's level: plans/archive/Comms-Messaging.md §7.3), so none goes twice.
        let push_users: Vec<String> =
            if persist && !crate::service::chat_push::PUSHED_TOPICS.contains(&self.topic.as_str()) {
                self.notify_user_ids
                    .iter()
                    .filter(|user_id| wants_push(user_id, &resolved.topic_users, topic.as_ref()))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
        let delivery = Delivery {
            topic_name: self.topic.clone(),
            stored,
            notification_message_id: self.notification_message_id.clone(),
            message_id,
            wrapped,
            topic,
            topic_users: resolved.topic_users,
            emails: resolved.emails,
            addressed,
            mailed,
            email_template_id: self.email_template_id.clone(),
            email_message_save: self.email_message_save,
            push_users,
            title: self.title_text.clone().unwrap_or_default(),
        };
        self.email_message_id_by_user_id = match caller_tx {
            Some(tx) => {
                defer_to_commit(&tx, facade, delivery);
                HashMap::new()
            }
            None => match delivery.deliver(&facade) {
                // the rows are stored and the emails and pushes went out: a publish failure is logged, not returned,
                // so a caller that retries on an error sends nothing twice
                Ok(delivered) => {
                    if let Some(err) = delivered.publish_error {
                        tracing::error!(
                            topic = %self.topic,
                            error = %err,
                            "A notification was stored and its emails and pushes tried, but it was not published"
                        );
                    }
                    delivered.email_message_ids
                }
                // no row was written: no id to give
                Err(err) => {
                    self.notification_message_id = None;
                    return Err(err);
                }
            },
        };
        Ok(())
    }

    /// The message map, or the message JSON read as one: a copy, which the wrapped message takes.
    fn resolved_message(&self) -> Result<moqui_lib::object::ValueMap, Error> {
        if let Some(message) = &self.message_map {
            return Ok(message.clone());
        }
        let Some(json) = self.message_json.as_deref().filter(|json| !json.is_empty()) else {
            return Ok(IndexMap::default());
        };
        let parsed = serde_json::from_str::<serde_json::Value>(json)
            .map_err(|err| Error::new(format!("notification message is not JSON: {err}")))?;
        match moqui_lib::json::from_json(&parsed) {
            Value::Map(message) => Ok(message),
            _ => Err(Error::new("notification message JSON must be an object")),
        }
    }
}

struct Resolved {
    users: Vec<String>,
    emails: HashMap<String, String>,
    topic_users: Vec<EntityValue>,
}

fn resolve_users(
    facade: &EntityFacade,
    topic_name: &str,
    explicit: &[String],
    user_group_id: Option<&str>,
    topic: Option<&EntityValue>,
    direct_only: bool,
) -> Result<Resolved, Error> {
    let topic_users = facade
        .find(TOPIC_USER)?
        .eq("topic", Value::string(topic_name))
        .list()?
        .values()
        .to_vec();
    let now = jiff::Timestamp::now();
    let mut recipients = BTreeSet::new();
    let mut checked = BTreeSet::new();
    for user_id in explicit {
        checked.insert(user_id.clone());
        if receives(user_id, &topic_users, topic) {
            recipients.insert(user_id.clone());
        }
    }
    if let Some(user_group_id) = user_group_id.filter(|id| !id.is_empty()) {
        // read through a cursor, as Java iterates a group's members: a group of every user holds no list of them
        let mut members = facade
            .find(GROUP_MEMBER)?
            .eq("userGroupId", Value::string(user_group_id))
            .iterator()?;
        while let Some(member) = members.next_value()? {
            if !member_active(&member, now) {
                continue;
            }
            let user_id = field_str(&member, "userId").unwrap_or_default();
            if user_id.is_empty() || !checked.insert(user_id.clone()) {
                continue;
            }
            if receives(&user_id, &topic_users, topic) {
                recipients.insert(user_id);
            }
        }
    }
    // a direct-only message is its named recipients' alone: a subscription to the whole topic adds nobody
    let every: Vec<&EntityValue> = topic_users
        .iter()
        .filter(|row| !direct_only && yn(row, "allNotifications") == Some(true))
        .collect();
    // a private topic's every message goes only to a subscriber in its registered audience; with no audience, to none
    let audience = match (every.is_empty(), topic.and_then(|row| yn(row, "isPrivate"))) {
        (false, Some(true)) => Some(private_audience(facade, topic_name)?),
        _ => None,
    };
    for row in every {
        let Some(user_id) = field_str(row, "userId") else {
            continue;
        };
        if let Some(audience) = &audience {
            let holds = match audience {
                Some(permission) => crate::user::user_has_permission(&user_id, permission)?,
                None => false,
            };
            if !holds {
                continue;
            }
        }
        recipients.insert(user_id);
    }
    let mut emails = HashMap::new();
    if !recipients.is_empty() {
        let ids: Vec<Value> = recipients.iter().cloned().map(Value::string).collect();
        let accounts = facade
            .find(USER_ACCOUNT)?
            .condition(Condition::is_in("userId", ids))
            .list()?;
        for account in accounts.values() {
            let Some(user_id) = field_str(account, "userId") else {
                continue;
            };
            if terminated(account, now) {
                recipients.remove(&user_id);
                continue;
            }
            if let Some(email) = field_str(account, "emailAddress") {
                emails.insert(user_id, email);
            }
        }
    }
    Ok(Resolved {
        users: recipients.into_iter().collect(),
        emails,
        topic_users,
    })
}

/// The audience of a private topic: the `subscriptionPermission` of its `TopicRegistration`, None when it has no
/// registration or no permission.
fn private_audience(facade: &EntityFacade, topic_name: &str) -> Result<Option<String>, Error> {
    let registration = facade
        .find(TOPIC_REGISTRATION)?
        .eq("topic", Value::string(topic_name))
        .one()?;
    Ok(registration
        .and_then(|row| field_str(&row, "subscriptionPermission"))
        .filter(|permission| !permission.is_empty()))
}

fn receives(user_id: &str, topic_users: &[EntityValue], topic: Option<&EntityValue>) -> bool {
    if let Some(row) = topic_user(topic_users, user_id) {
        if let Some(flag) = yn(row, "receiveNotifications") {
            return flag;
        }
    }
    if let Some(flag) = topic.and_then(|row| yn(row, "receiveNotifications")) {
        return flag;
    }
    true
}

fn topic_user<'a>(topic_users: &'a [EntityValue], user_id: &str) -> Option<&'a EntityValue> {
    topic_users
        .iter()
        .find(|row| field_str(row, "userId").as_deref() == Some(user_id))
}

pub(super) fn member_active(row: &EntityValue, now: jiff::Timestamp) -> bool {
    if let Some(from) = row.get("fromDate").filter(|value| !value.is_null()) {
        match as_timestamp(from) {
            Some(stamp) if stamp <= now => {}
            _ => return false,
        }
    }
    if let Some(thru) = row.get("thruDate").filter(|value| !value.is_null()) {
        match as_timestamp(thru) {
            Some(stamp) if stamp > now => {}
            _ => return false,
        }
    }
    true
}

fn terminated(row: &EntityValue, now: jiff::Timestamp) -> bool {
    row.get("terminateDate")
        .filter(|value| !value.is_null())
        .and_then(as_timestamp)
        .is_some_and(|stamp| now > stamp)
}

fn as_timestamp(value: &Value) -> Option<jiff::Timestamp> {
    match &crate::l10n::basic_convert(value, "Timestamp").value {
        Value::Timestamp(stamp) => Some(*stamp),
        _ => None,
    }
}

/// The `NotificationMessage` row, its id sequenced (from the in-memory bank, so in no transaction of the caller's) and not
/// yet written.
#[allow(clippy::too_many_arguments)]
fn message_row(
    facade: &EntityFacade,
    topic: &str,
    sub_topic: Option<&str>,
    user_group_id: Option<&str>,
    sent: &Value,
    message_json: Option<String>,
    title: &str,
    link: &str,
    type_name: &str,
    show_alert: bool,
    record: &RecordFields,
) -> Result<EntityValue, Error> {
    let mut row = facade.make_value(MESSAGE)?;
    row.set_sequenced_id_primary(facade)?;
    if field_str(&row, "notificationMessageId").is_none() {
        return Err(Error::new("notification message id was not sequenced"));
    }
    row.set("topic", Value::string(topic));
    if let Some(sub_topic) = sub_topic.filter(|text| !text.is_empty()) {
        row.set("subTopic", Value::string(sub_topic));
    }
    if let Some(user_group_id) = user_group_id.filter(|text| !text.is_empty()) {
        row.set("userGroupId", Value::string(user_group_id));
    }
    row.set("sentDate", sent.clone());
    if let Some(message_json) = &message_json {
        row.set("messageJson", Value::string(message_json));
    }
    if !title.is_empty() {
        row.set("titleText", Value::string(title));
    }
    if !link.is_empty() {
        row.set("linkText", Value::string(link));
    }
    row.set("typeString", Value::string(type_name));
    row.set("showAlert", Value::string(if show_alert { "Y" } else { "N" }));
    for (field, value) in record.fields() {
        if let Some(value) = value {
            row.set(field, Value::string(value));
        }
    }
    Ok(row)
}

/// Write the message and its users, a user who gets another link than the message's with that link: in the sender's
/// transaction (`UseOrBegin`), so they are kept only if it commits, or with none in place in one of their own,
/// force-cache, so they go to the database in one batch at its commit (plans/archive/TX-Cache.md F1).
fn persist_rows(
    facade: &EntityFacade,
    row: &EntityValue,
    id: &str,
    addressed: &[Addressed],
    mailed: &HashSet<String>,
    attribute: TransactionAttribute,
) -> Result<(), Error> {
    let tx = facade.transactions_for(MESSAGE)?;
    let message_link = field_str(row, "linkText").unwrap_or_default();
    tx.run(attribute, None, || {
        row.create(facade)?;
        for group in addressed {
            for user_id in &group.users {
                let mut user = facade.make_value(MESSAGE_USER)?;
                user.set("notificationMessageId", Value::string(id));
                user.set("userId", Value::string(user_id));
                if group.link != message_link {
                    user.set("linkText", Value::string(&group.link));
                }
                if mailed.contains(user_id) {
                    user.set(EMAIL_OUTCOME, Value::string("sending"));
                }
                user.create(facade)?;
            }
        }
        Ok(())
    })
    .map_err(Error::from)
}

/// What [`Delivery::deliver`] did once the rows were written.
struct Delivered {
    email_message_ids: HashMap<String, String>,
    /// The publish's failure: the emails and pushes were still tried.
    publish_error: Option<Error>,
}

/// What a send does once its recipients, title and link are known: publish to the sockets, email and push, and with no
/// transaction in place write the rows first. Built in [`NotificationMessage::send`] from the topic, the user settings
/// and the recipients read then, in the sender's transaction, so a setting the sender just changed counts; done at
/// once, or at the sender's commit.
struct Delivery {
    topic_name: String,
    /// The `NotificationMessage` row still to write: a persisted message sent with no transaction in place.
    stored: Option<EntityValue>,
    notification_message_id: Option<String>,
    message_id: String,
    wrapped: moqui_lib::object::ValueMap,
    topic: Option<EntityValue>,
    topic_users: Vec<EntityValue>,
    emails: HashMap<String, String>,
    /// The recipients by the link they get: one group but for a topic with more links.
    addressed: Vec<Addressed>,
    /// The recipients a mail goes to.
    mailed: HashSet<String>,
    email_template_id: Option<String>,
    email_message_save: Option<bool>,
    push_users: Vec<String>,
    title: String,
}

impl Delivery {
    /// Persist (when the rows are still to write), publish, then email and push. A failed write is an error and nothing
    /// after it is done; a failed publish is kept in the result and the emails and pushes still go, as one recipient's
    /// email or push failing leaves the rest.
    fn deliver(self, facade: &EntityFacade) -> Result<Delivered, Error> {
        let notification_message_id = self.notification_message_id;
        if let (Some(row), Some(id)) = (&self.stored, &notification_message_id) {
            persist_rows(
                facade,
                row,
                id,
                &self.addressed,
                &self.mailed,
                TransactionAttribute::ForceCache,
            )?;
        }
        let mut delivered = Delivered {
            email_message_ids: HashMap::new(),
            publish_error: None,
        };
        let mut wrapped = self.wrapped;
        // the recipients of each link get the message with it, on its own: nobody's names another's
        for (index, group) in self.addressed.iter().enumerate() {
            wrapped.insert("link".to_string(), Value::string(&group.link));
            // The topic carries who the message is for, beside Java's wrapped message, so a socket (here or on a cluster
            // peer) can pick its users. The socket sends the client the wrapped message without it.
            let mut routed = wrapped.clone();
            routed.insert(
                ROUTE_USER_IDS.to_string(),
                Value::List(group.users.iter().map(Value::string).collect()),
            );
            let publish_error = crate::cluster::publish(
                facade,
                NOTIFICATION_MESSAGE,
                &TopicMessage {
                    origin_id: topic::origin_id().to_string(),
                    // the bus delivers an id once
                    message_id: match index {
                        0 => self.message_id.clone(),
                        _ => format!("{}-{index}", self.message_id),
                    },
                    body: moqui_lib::json::to_json(&Value::Map(routed)),
                },
            )
            .err();
            delivered.publish_error = delivered.publish_error.or(publish_error);
            delivered.email_message_ids.extend(send_emails(
                facade,
                self.topic.as_ref(),
                &self.topic_users,
                &self.emails,
                &group.users,
                self.email_template_id.as_deref(),
                self.email_message_save,
                &wrapped,
                notification_message_id.as_deref(),
            ));
            let push_users: Vec<String> = match self.addressed.len() {
                1 => self.push_users.clone(),
                _ => {
                    let in_group = |user_id: &&String| group.users.contains(user_id);
                    self.push_users.iter().filter(in_group).cloned().collect()
                }
            };
            crate::service::web_push::queue(
                facade,
                &push_users,
                &crate::service::web_push::PushNotice {
                    title: &self.title,
                    link: &group.link,
                    topic: &self.topic_name,
                    tag: notification_message_id.as_deref().unwrap_or(""),
                },
            );
        }
        Ok(delivered)
    }
}

/// The transaction a send joins, if any: the default group's or the notification group's. The rows are written through
/// the notification group's manager (`UseOrBegin`), so they roll back with the caller only when that group shares the
/// caller's transaction, as every linked group does (`link_groups`); a notification group of its own, apart from a
/// caller in the default group, commits the rows at once, while delivery still waits for the caller's commit.
fn open_transaction(facade: &EntityFacade) -> Option<TransactionManager> {
    [facade.default_transactions(), facade.transactions_for(MESSAGE)]
        .into_iter()
        .flatten()
        .find(TransactionManager::in_transaction)
}

/// Publish, email and push at the commit of `tx`, and never on its rollback, so no notice leaves the process for a change
/// that did not happen (plans/ui-review-basic-comms.md COM-UI-032); the rows are written in `tx` already. The hook runs
/// after the commit, on this thread, with no transaction in place, so its failures are logged and reach no caller, and
/// a send from inside it goes at once. A hook that cannot be registered delivers now.
fn defer_to_commit(tx: &TransactionManager, facade: EntityFacade, delivery: Delivery) {
    let factory = ExecutionContext::with_current(|ec| Arc::downgrade(ec.factory()));
    let topic_name = delivery.topic_name.clone();
    let pending = Arc::new(Mutex::new(Some((facade, delivery))));
    let held = Arc::clone(&pending);
    let registered = tx.on_commit(move || {
        if let Some((facade, delivery)) = lock(&held).take() {
            deliver_after_commit(factory.as_ref(), &facade, delivery);
        }
    });
    if let Err(err) = registered {
        tracing::error!(topic = %topic_name, error = %err, "Could not wait for the commit to send a notification, sending now");
        if let Some((facade, delivery)) = lock(&pending).take() {
            deliver_after_commit(None, &facade, delivery);
        }
    }
}

/// Deliver in the thread's context, or in a new one of `factory` when the hook runs where none is entered.
fn deliver_after_commit(factory: Option<&Weak<ExecutionContextFactory>>, facade: &EntityFacade, delivery: Delivery) {
    let topic_name = delivery.topic_name.clone();
    let outcome = if ExecutionContext::with_current(|_| ()).is_some() {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        delivery.deliver(facade)
    } else if let Some(factory) = factory.and_then(Weak::upgrade) {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        delivery.deliver(facade)
    } else {
        tracing::error!(topic = %topic_name, "A notification was not sent: its server stopped before the commit");
        return;
    };
    match outcome {
        Ok(Delivered {
            publish_error: Some(err),
            ..
        }) => tracing::error!(
            topic = %topic_name,
            error = %err,
            "A notification was not published after its transaction committed; its emails and pushes were tried"
        ),
        Ok(_) => {}
        Err(err) => {
            tracing::error!(topic = %topic_name, error = %err, "A notification was not sent after its transaction committed")
        }
    }
}

/// The key of the recipients in a `notification-message` topic body. It is for routing and is not sent to a client.
pub const ROUTE_USER_IDS: &str = "userIds";

#[allow(clippy::too_many_arguments)]
fn wrapped_message(
    message: &NotificationMessage,
    topic: Option<&EntityValue>,
    body: moqui_lib::object::ValueMap,
    type_name: &str,
    persist: bool,
    show_alert: bool,
    alert_no_auto_hide: bool,
    sent: Option<&Value>,
) -> moqui_lib::object::ValueMap {
    let mut wrapped = IndexMap::default();
    wrapped.insert("topic".to_string(), Value::string(&message.topic));
    wrapped.insert(
        "subTopic".to_string(),
        message
            .sub_topic
            .as_ref()
            .filter(|text| !text.is_empty())
            .map(Value::string)
            .unwrap_or(Value::Null),
    );
    wrapped.insert("sentDate".to_string(), sent.cloned().unwrap_or(Value::Null));
    wrapped.insert(
        "notificationMessageId".to_string(),
        message
            .notification_message_id
            .as_ref()
            .map(Value::string)
            .unwrap_or(Value::Null),
    );
    wrapped.insert(
        "topicDescription".to_string(),
        topic
            .and_then(|row| field_str(row, "description"))
            .map(Value::string)
            .unwrap_or(Value::Null),
    );
    wrapped.insert("message".to_string(), Value::Map(body));
    wrapped.insert(
        "title".to_string(),
        Value::string(message.title_text.as_deref().unwrap_or("")),
    );
    wrapped.insert(
        "link".to_string(),
        Value::string(message.link_text.as_deref().unwrap_or("")),
    );
    wrapped.insert("type".to_string(), Value::string(type_name));
    wrapped.insert("persistOnSend".to_string(), Value::Bool(persist));
    wrapped.insert("showAlert".to_string(), Value::Bool(show_alert));
    wrapped.insert("alertNoAutoHide".to_string(), Value::Bool(alert_no_auto_hide));
    for (field, value) in message.record.fields() {
        wrapped.insert(field.to_string(), value.map(Value::string).unwrap_or(Value::Null));
    }
    // The inbox is the topic's, so the client tells the actionable notifications from the automatic updates.
    wrapped.insert(
        "inboxEnumId".to_string(),
        Value::string(
            topic
                .and_then(|row| field_str(row, "inboxEnumId"))
                .unwrap_or_else(|| DEFAULT_INBOX.to_string()),
        ),
    );
    wrapped
}

/// The `NotificationInbox` of a topic that names none, and of a topic with no `NotificationTopic` record.
pub const DEFAULT_INBOX: &str = "NinNotifications";

impl RecordFields {
    /// Each field by its `NotificationMessage` field name, also its key in the wrapped message.
    fn fields(&self) -> [(&'static str, Option<&str>); 5] {
        [
            ("reasonEnumId", self.reason_enum_id.as_deref()),
            ("recordEntityName", self.record_entity_name.as_deref()),
            ("recordId", self.record_id.as_deref()),
            ("actorUserId", self.actor_user_id.as_deref()),
            ("appName", self.app_name.as_deref()),
        ]
    }
}

/// The field of a user's row that says what became of the mail of the notification, which the daily digest goes by
/// (`send#NotificationDigests`): `sending`, `sent`, `uncertain` or `failed`.
const EMAIL_OUTCOME: &str = "emailOutcome";

/// The template a notification is mailed by: the caller's, else the topic's. None mails nobody.
fn template_of(caller_template: Option<&str>, topic: Option<&EntityValue>) -> Option<String> {
    caller_template
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .or_else(|| topic.and_then(|row| field_str(row, "emailTemplateId")))
}

/// The address a user is mailed at; none for one who has none or does not want the topic by email.
fn mailed_at<'a>(
    user_id: &str,
    emails: &'a HashMap<String, String>,
    topic_users: &[EntityValue],
    topic: Option<&EntityValue>,
) -> Option<&'a String> {
    emails
        .get(user_id)
        .filter(|address| !address.is_empty() && wants_email(user_id, topic_users, topic))
}

/// Java's `NotificationMessageImpl.send` email loop: `send#EmailTemplate` for each recipient who wants
/// email and has an address, with the wrapped message as `bodyParameters`. A saved `EmailMessage` id is
/// returned by user and, when the notification was persisted, stored on its `NotificationMessageUser`
/// row with the sent date; that row has what became of the mail in any case ([`EMAIL_OUTCOME`]). A failed email is
/// logged; the messages and errors of the caller are restored, so it never fails the in-app send.
#[allow(clippy::too_many_arguments)]
fn send_emails(
    facade: &EntityFacade,
    topic: Option<&EntityValue>,
    topic_users: &[EntityValue],
    emails: &HashMap<String, String>,
    users: &[String],
    caller_template: Option<&str>,
    caller_save: Option<bool>,
    wrapped: &moqui_lib::object::ValueMap,
    notification_message_id: Option<&str>,
) -> HashMap<String, String> {
    let mut sent_ids = HashMap::new();
    let Some(template_id) = template_of(caller_template, topic) else {
        return sent_ids;
    };
    let save = caller_save
        .or_else(|| topic.and_then(|row| yn(row, "emailMessageSave")))
        .unwrap_or(false);
    let saved = save_messages();
    for user_id in users {
        let Some(address) = mailed_at(user_id, emails, topic_users, topic) else {
            continue;
        };
        let mut params = std::collections::BTreeMap::new();
        params.insert("emailTemplateId".to_string(), Value::string(&template_id));
        params.insert("toAddresses".to_string(), Value::string(address));
        params.insert("bodyParameters".to_string(), Value::Map(wrapped.clone()));
        params.insert("toUserId".to_string(), Value::string(user_id));
        params.insert("createEmailMessage".to_string(), Value::Bool(save));
        params.insert("keepIfFailed".to_string(), Value::Bool(true));
        // A caller's error, or an earlier recipient's, must not suppress another independent send.
        let out = match crate::service::call::sync_with(
            EMAIL_SERVICE,
            &params,
            &crate::service::call::CallOptions {
                ignore_previous_error: true,
                ..Default::default()
            },
        ) {
            Ok(out) => out,
            Err(err) => {
                tracing::warn!(user_id = %user_id, error = %err, "notification email was not sent");
                // only the refusal for want of permission is known to be from before it was handed over
                let outcome = if Error::denied_of(&err).is_some() {
                    "not-sent"
                } else {
                    "uncertain"
                };
                std::collections::BTreeMap::from([("deliveryOutcome".to_string(), Value::string(outcome))])
            }
        };
        let said = |name: &str| out.get(name).map(to_plain_string).filter(|text| !text.is_empty());
        let outcome = match said("deliveryOutcome").as_deref() {
            _ if said("messageId").is_some() => "sent",
            Some("not-sent" | "retryable" | "permanent") => "failed",
            _ => "uncertain",
        };
        // one kept only as it failed is the mail queue's
        let email_message_id = said("emailMessageId").filter(|_| save);
        if let Some(id) = notification_message_id.filter(|id| !id.is_empty()) {
            if let Err(err) = store_email_result(facade, id, user_id, email_message_id.as_deref(), outcome) {
                tracing::warn!(user_id = %user_id, error = %err, "what became of a notification email was not stored");
            }
        }
        if let Some(email_message_id) = email_message_id {
            sent_ids.insert(user_id.clone(), email_message_id);
        }
    }
    log_new_email_errors(user_errors(&saved));
    ExecutionContext::with_current(|ctx| {
        for note in ctx
            .message()
            .messages()
            .iter()
            .filter(|note| !saved.messages.contains(note))
        {
            tracing::info!(message = %note, "notification email delivery note");
        }
    });
    restore_messages(saved);
    sent_ids
}

/// `store#NotificationMessageUser` with what became of the email, and the id and sent date of a stored one: an update of
/// the row the persist created, or a new row.
fn store_email_result(
    facade: &EntityFacade,
    notification_message_id: &str,
    user_id: &str,
    email_message_id: Option<&str>,
    outcome: &str,
) -> Result<(), Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let existing = facade
        .find(MESSAGE_USER)?
        .eq("notificationMessageId", Value::string(notification_message_id))
        .eq("userId", Value::string(user_id))
        .one()?;
    let mut row = facade.make_value(MESSAGE_USER)?;
    row.set("notificationMessageId", Value::string(notification_message_id));
    row.set("userId", Value::string(user_id));
    row.set(EMAIL_OUTCOME, Value::string(outcome));
    if let Some(email_message_id) = email_message_id {
        row.set("emailMessageId", Value::string(email_message_id));
        if outcome == "sent" {
            row.set("sentDate", now_value());
        }
    }
    if existing.is_some() {
        row.update(facade)?;
    } else {
        row.create(facade)?;
    }
    Ok(())
}

fn wants_email(user_id: &str, topic_users: &[EntityValue], topic: Option<&EntityValue>) -> bool {
    if let Some(row) = topic_user(topic_users, user_id) {
        if let Some(flag) = yn(row, "emailNotifications") {
            return flag;
        }
    }
    topic.and_then(|row| yn(row, "emailNotifications")) == Some(true)
}

/// The user's `pushNotifications` on the topic, else the topic's, else Y but for a topic of the NinUpdates inbox.
fn wants_push(user_id: &str, topic_users: &[EntityValue], topic: Option<&EntityValue>) -> bool {
    if let Some(flag) = topic_user(topic_users, user_id).and_then(|row| yn(row, "pushNotifications")) {
        return flag;
    }
    if let Some(flag) = topic.and_then(|row| yn(row, "pushNotifications")) {
        return flag;
    }
    topic.and_then(|row| field_str(row, "inboxEnumId")).as_deref() != Some("NinUpdates")
}

struct SavedMessages {
    messages: Vec<String>,
    errors: Vec<String>,
    /// For each error, its class (a fault, a refusal), so it is put back as it was.
    classes: Vec<crate::context::ErrorClass>,
}

fn save_messages() -> SavedMessages {
    ExecutionContext::with_current(|ctx| {
        let messages = ctx.message();
        SavedMessages {
            messages: messages.messages().to_vec(),
            errors: messages.errors().to_vec(),
            classes: messages.classes().to_vec(),
        }
    })
    .unwrap_or(SavedMessages {
        messages: Vec::new(),
        errors: Vec::new(),
        classes: Vec::new(),
    })
}

fn user_errors(saved: &SavedMessages) -> Vec<String> {
    ExecutionContext::with_current(|ctx| {
        ctx.message()
            .errors()
            .iter()
            .filter(|error| !saved.errors.iter().any(|prior| prior == *error))
            .cloned()
            .collect()
    })
    .unwrap_or_default()
}

fn log_new_email_errors(errors: Vec<String>) {
    for error in errors {
        tracing::warn!(error = %error, "notification email was not sent");
    }
}

fn restore_messages(saved: SavedMessages) {
    ExecutionContext::with_current(|ctx| {
        let mut messages = ctx.message();
        if messages.messages() == saved.messages.as_slice() && messages.errors() == saved.errors.as_slice() {
            return;
        }
        messages.clear();
        for message in saved.messages {
            messages.add_message(message);
        }
        for (index, error) in saved.errors.into_iter().enumerate() {
            messages.add_classed(error, saved.classes.get(index).copied().unwrap_or_default());
        }
    });
}

pub(super) fn expand_template(template: &str, message: &moqui_lib::object::ValueMap) -> Result<String, Error> {
    if !template.contains('$') || template.ends_with('$') {
        return Ok(template.to_string());
    }
    let _frame = crate::script::ContextFrame::push();
    for (key, value) in message {
        if key == "context" {
            continue;
        }
        crate::script::set_context_name(key, value.clone())?;
    }
    crate::script::expand(template)
}

fn topic_title(topic: Option<&EntityValue>, type_name: &str) -> Option<String> {
    let topic = topic?;
    if type_name == "danger" {
        if let Some(title) = field_str(topic, "errorTitleTemplate") {
            return Some(title);
        }
    }
    field_str(topic, "titleTemplate")
}

fn resolve_type(set: Option<&str>, topic: Option<&EntityValue>) -> Result<String, Error> {
    let chosen = set
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .or_else(|| topic.and_then(|row| field_str(row, "typeString")))
        .unwrap_or_else(|| "info".to_string());
    match chosen.as_str() {
        "info" | "success" | "warning" | "danger" => Ok(chosen),
        other => Err(Error::new(format!(
            "notification type {other} is not info, success, warning, or danger"
        ))),
    }
}

fn resolve_persist(set: Option<bool>, topic: Option<&EntityValue>) -> bool {
    if let Some(persist) = set {
        return persist;
    }
    topic.and_then(|row| yn(row, "persistOnSend")).unwrap_or(false)
}

fn resolve_bool(set: Option<bool>, topic: Option<&EntityValue>, field: &str) -> bool {
    if let Some(value) = set {
        return value;
    }
    topic.and_then(|row| yn(row, field)).unwrap_or(false)
}

fn stored_json(message: &moqui_lib::object::ValueMap, raw: Option<&str>) -> Option<String> {
    if let Some(raw) = raw.filter(|text| !text.is_empty()) {
        return Some(raw.to_string());
    }
    if message.is_empty() {
        return None;
    }
    Some(moqui_lib::json::to_json(&Value::Map(message.clone())).to_string())
}

pub(super) fn field_str(row: &EntityValue, name: &str) -> Option<String> {
    let value = row.get(name)?;
    if value.is_null() {
        return None;
    }
    let text = match value {
        Value::String(text) => text.clone(),
        other => to_plain_string(other),
    };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn yn(row: &EntityValue, name: &str) -> Option<bool> {
    field_str(row, name).map(|text| text.eq_ignore_ascii_case("Y"))
}

fn now_value() -> Value {
    basic_convert(&Value::I64(jiff::Timestamp::now().as_millisecond()), "Timestamp").value
}

fn new_id() -> Result<String, Error> {
    crate::entity::uuid_v4().map_err(Error::from)
}

fn current_facade() -> Result<EntityFacade, Error> {
    ExecutionContext::with_current(|ctx| ctx.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade is installed"))
}

/// No persisted id does nothing. A missing user is an error.
///
/// # Errors
///
/// Returns an error when `user_id` is empty or the row cannot be updated.
pub fn mark_sent(notification_message_id: &str, user_id: &str) -> Result<(), Error> {
    if notification_message_id.is_empty() {
        return Ok(());
    }
    if user_id.is_empty() {
        return Err(Error::new("userId is required to mark a notification sent"));
    }
    touch_user(notification_message_id, user_id, "sentDate")
}

/// No id or no user is an error.
///
/// # Errors
///
/// Returns an error when either id is empty or the row cannot be updated.
pub fn mark_viewed(notification_message_id: &str, user_id: &str) -> Result<(), Error> {
    if notification_message_id.is_empty() {
        return Err(Error::new(
            "notificationMessageId is required to mark a notification viewed",
        ));
    }
    if user_id.is_empty() {
        return Err(Error::new("userId is required to mark a notification viewed"));
    }
    touch_user(notification_message_id, user_id, "viewedDate")
}

fn touch_user(notification_message_id: &str, user_id: &str, field: &str) -> Result<(), Error> {
    let facade = current_facade()?;
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let mut row = facade.make_value(MESSAGE_USER)?;
    row.set("notificationMessageId", Value::string(notification_message_id));
    row.set("userId", Value::string(user_id));
    row.set(field, now_value());
    row.update(&facade)?;
    Ok(())
}

/// Topic `ServiceJobError`, type `danger`, with the job name and the error text.
///
/// # Errors
///
/// Returns an error when the notification cannot be published.
pub(crate) fn service_job_error(
    job_name: &str,
    job_run_id: &str,
    errors: &str,
    user_ids: &[String],
    extra: moqui_lib::object::ValueMap,
) -> Result<(), Error> {
    let mut message = IndexMap::default();
    message.insert("jobName".to_string(), Value::string(job_name));
    message.insert("errors".to_string(), Value::string(errors));
    message.insert("message".to_string(), Value::string(errors));
    // Java's `serviceCallRun`, `parameters` and `results`.
    message.extend(extra);
    let mut note = NotificationMessage::new();
    note.topic("ServiceJobError")
        .notification_type("danger")
        // The title is a template expanded as a script: the job's name and its errors (which may quote stored or
        // entered text) are taken from the message by name, so nothing in them runs.
        .title_template(format!("Job Error ${{jobName}} [{job_run_id}] ${{errors}}"))
        .message_map(message)
        .user_ids(user_ids.iter().cloned())
        .send()
}
