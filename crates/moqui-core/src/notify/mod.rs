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

//! In-process notifications. The host WebSocket subscribes; cluster fan-out is [`crate::cluster::publish`].

pub mod capture;
mod links;
mod message;
#[cfg(feature = "web-push")]
pub(crate) mod push_crypto;
#[cfg(not(feature = "web-push"))]
#[path = "push_crypto_off.rs"]
pub(crate) mod push_crypto;
mod topic;

pub(crate) use links::{for_recipients, opens_link};
pub(crate) use message::service_job_error;
pub use message::{mark_sent, mark_viewed, NotificationMessage, ROUTE_USER_IDS};
pub use topic::{
    has_listeners, install, origin_id, publish, subscribe, Listener, Subscription, TopicMessage, CALC_PRESENCE,
    CALC_UPDATE, CALL_ASSIST, COLLAB_RECHECK, COLLAB_UPDATE, COMPONENT_DEPLOY, EDGE_REPLICA_NOTE, EDGE_STATE,
    ENTITY_CACHE_INVALIDATE, ENTITY_WATCH, FORM_DRAFT, GIT_REACH, INSTANCE_LINK, KEYRING_RELOAD, LISTENER_CHANGE,
    NOTIFICATION_MESSAGE, PRESENTER, ROOM_PRESENCE, RTC_SIGNAL, RUNTIME_SETTINGS, SESSION_END, TOPICS, VAULT_LEASE,
    WEB_BAN,
};

#[cfg(test)]
mod service_tests;
#[cfg(test)]
mod tests;
