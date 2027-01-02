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

//! Web Push to the browsers a user subscribed (the installed PWA or a browser tab; plans/archive/Comms-Framework.md §7.2 P0), in
//! `org.moqui.ui.NotificationServices`:
//!
//! - `store#WebPushSubscription`, `delete#WebPushSubscription` and `get#WebPushStatus` work on the current user's
//!   subscriptions only. A browser's endpoint stored for another user moves to them, so a push never crosses an
//!   account switch; logout deletes the visit's subscriptions ([`forget_visit`]), and so does the end of its session by
//!   a password change, a revoke or a limit ([`forget_sessions`]); one that only timed out keeps them, and its browser
//!   stores its own again after the next sign-in ([`get_status`]).
//! - [`queue`], from [`crate::notify::NotificationMessage::send`] once a persisted message's rows are written, runs
//!   `send#WebPush` on a service worker for the recipients who want push on the topic and have a subscription.
//! - `send#WebPush` encrypts a small payload (title, link, topic, the message id; never the message body) for each
//!   subscription and posts it to its push service with a VAPID token. An endpoint answered 404 or 410 is disabled; one
//!   that fails [`MAX_FAILURES`] times in a row too. Each endpoint fails on its own, logged by subscription id.
//!
//! - `register#PushDevice` and `unregister#PushDevice` keep a native app's FCM registration (plans/archive/Mobile-Desktop.md §5,
//!   "Native push") in the same entity, as provider `PushFcm`, or its UnifiedPush distributor endpoint (`PushUnified`,
//!   plans/archive/Comms-Messaging.md §7.4), tied to the device key the request signed in with, with the app's push keys: the
//!   key's revoke deletes it ([`forget_device_key`]), its renewal moves it ([`move_device_key`]), and one whose key has
//!   ended is deleted at the next push. `send#WebPush` sends to FCM through [`super::fcm`], with a call's ring as a
//!   high-priority data message and a notification sealed to a device that gave its keys, and to UnifiedPush as a Web
//!   Push of the same fields, encrypted. Chat messages go through [`super::chat_push`] instead; each send keeps the
//!   device's health counts.
//!
//! Push is a hint: the notification list and counts are the server's, and the client reads them again when it
//! reconnects. Without the `web-push` feature the Web Push services answer that push is not supported; FCM needs only
//! HTTP.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "web-push")]
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use sha2::Digest;

use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::notify::push_crypto;
use crate::transaction::TransactionAttribute;

const SUBSCRIPTION: &str = "moqui.security.user.WebPushSubscription";
const USER_LOGIN_KEY: &str = "moqui.security.UserLoginKey";
/// `pushProviderEnumId`: a browser's Web Push subscription, or a native app's FCM registration.
const PROVIDER_WEB: &str = "PushWeb";
const PROVIDER_FCM: &str = "PushFcm";
/// A native app's UnifiedPush distributor endpoint, pushed to as Web Push is (plans/archive/Comms-Messaging.md §7.4).
const PROVIDER_UNIFIED: &str = "PushUnified";
/// The longest FCM token, or endpoint of a push service, and app id stored, in characters (a token is about 160).
const MAX_TOKEN: usize = 4096;
const MAX_APP_ID: usize = 255;
const SEND_SERVICE: &str = "org.moqui.ui.NotificationServices.send#WebPush";
const KEY_PROPERTY: &str = "push/web@vapid-key";
const SUBJECT_PROPERTY: &str = "push/web@subject";
const MAX_SUBSCRIPTIONS_PROPERTY: &str = "push/web@max-subscriptions";
/// Whether a push may go to a service on this host itself (`localhost`, `127.0.0.1`, `[::1]`): false, as every internal
/// address is refused; true only for a test or development run with a local push service (a local ntfy server).
#[cfg_attr(not(feature = "web-push"), allow(dead_code))]
const ALLOW_LOOPBACK_PROPERTY: &str = "push/web@allow-loopback";
const DEFAULT_MAX_SUBSCRIPTIONS: usize = 10;
/// A subscription is disabled after this many failed pushes in a row.
pub(crate) const MAX_FAILURES: i64 = 5;
/// How long a push service keeps an undelivered message, at most (a call's ring asks for less).
const TTL_SECONDS: u32 = 86_400;
/// The time to live of a contacts change (`kind` contactsChanged): the phone's periodic sync brings it after that.
const CONTACTS_TTL_SECONDS: u32 = 3_600;
/// The time to live of a SIM bridge's send (`kind` simSend): the adapter pushes again after its wait, and the phone takes
/// at its start, when it comes to the front and every 15 minutes.
const SIM_SEND_TTL_SECONDS: u32 = 600;
/// A Web Push or UnifiedPush POST's whole time: a push service answers in well under a second, and one endpoint a
/// user names holds the one push worker no longer (SEC-COM-81).
#[cfg(feature = "web-push")]
const TIMEOUT: Duration = Duration::from_secs(3);
/// The longest title and link put in a payload, in characters.
const MAX_TITLE: usize = 300;
const MAX_LINK: usize = 1000;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, store_subscription)?;
    rust_service!(map, delete_subscription)?;
    rust_service!(map, forget_user_subscriptions)?;
    rust_service!(map, get_status)?;
    rust_service!(map, send_web_push)?;
    rust_service!(map, register_device)?;
    rust_service!(map, unregister_device)?;
    rust_service!(map, get_device_status)?;
    Ok(())
}

fn text(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn field(row: &EntityValue, name: &str) -> String {
    row.get(name)
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .unwrap_or_default()
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn current_user() -> Option<String> {
    crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
}

/// A browser's subscription: `PushWeb`, or no provider (the entity's default).
fn web_provider() -> moqui_db::sql::Condition {
    moqui_db::sql::Condition::or(vec![
        moqui_db::sql::Condition::equals("pushProviderEnumId", Value::string(PROVIDER_WEB)),
        moqui_db::sql::Condition::is_null("pushProviderEnumId"),
    ])
}

pub(crate) fn endpoint_hash(endpoint: &str) -> String {
    sha2::Sha256::digest(endpoint.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn vapid() -> Result<push_crypto::Vapid, String> {
    let seed =
        crate::context::conf_env::secret_set(KEY_PROPERTY).ok_or_else(|| format!("{KEY_PROPERTY} is not set"))?;
    push_crypto::Vapid::from_seed(seed.trim())
}

/// `get#WebPushStatus`: whether this host can push (`supported`), has its key (`configured`, with the `publicKey` a
/// browser subscribes with), and whether the current user's browser with `endpoint` is subscribed. Each is answered on
/// its own; a host without push answers supported false and no error.
fn get_status(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::from([
        ("supported".to_string(), Value::Bool(push_crypto::BUILT)),
        ("configured".to_string(), Value::Bool(false)),
        ("publicKey".to_string(), Value::string("")),
        ("subscribed".to_string(), Value::Bool(false)),
        ("subscriptionCount".to_string(), Value::I64(0)),
    ]);
    if !push_crypto::BUILT {
        return Ok(out);
    }
    match vapid() {
        Ok(key) => {
            out.insert("configured".to_string(), Value::Bool(true));
            out.insert("publicKey".to_string(), Value::string(key.public_key()));
        }
        Err(reason) => {
            out.insert("unavailableReason".to_string(), Value::string(reason));
        }
    }
    let Some(user_id) = current_user() else {
        return Ok(out);
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let active = || {
        facade.find(SUBSCRIPTION).map(|find| {
            find.eq("userId", Value::string(&user_id))
                .condition(web_provider())
                .condition(moqui_db::sql::Condition::is_null("disabledDate"))
        })
    };
    out.insert("subscriptionCount".to_string(), Value::I64(active()?.count()?));
    if let Some(endpoint) = text(parameters, "endpoint") {
        let found = active()?
            .eq("endpointHash", Value::string(endpoint_hash(&endpoint)))
            .one()?;
        // one its browser stored in an earlier session is not this session's: the browser stores it again, so it ends with
        // the session the browser has now
        let visit_id = crate::user::session_key().unwrap_or_default();
        let subscribed = found.is_some_and(|row| field(&row, "visitId") == visit_id);
        out.insert("subscribed".to_string(), Value::Bool(subscribed));
    }
    Ok(out)
}

/// `store#WebPushSubscription`: keep the current user's browser subscription (endpoint, p256dhKey, authSecret). The
/// same endpoint stored before, for this user or another, is replaced: it is now this user's, enabled, with the new
/// keys and visit.
fn store_subscription(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(user_id) = current_user() else {
        add_error("Sign in to turn on notifications");
        return Ok(BTreeMap::new());
    };
    if !push_crypto::BUILT {
        add_error("Notifications to this device are not available on this server");
        return Ok(BTreeMap::new());
    }
    let (Some(endpoint), Some(p256dh), Some(auth)) = (
        text(parameters, "endpoint"),
        text(parameters, "p256dhKey"),
        text(parameters, "authSecret"),
    ) else {
        add_error("endpoint, p256dhKey and authSecret are required");
        return Ok(BTreeMap::new());
    };
    if endpoint.chars().count() > MAX_TOKEN {
        add_error("The browser's subscription is not valid: its endpoint is too long");
        return Ok(BTreeMap::new());
    }
    if let Err(reason) = push_crypto::origin(&endpoint).and_then(|_| push_crypto::check_keys(&p256dh, &auth)) {
        add_error(format!("The browser's subscription is not valid: {reason}"));
        return Ok(BTreeMap::new());
    }
    let hash = endpoint_hash(&endpoint);
    let user_agent: String = text(parameters, "userAgent")
        .unwrap_or_default()
        .chars()
        .take(250)
        .collect();
    let visit_id = crate::user::session_key().unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let existing = facade
        .find(SUBSCRIPTION)?
        .eq("endpointHash", Value::string(&hash))
        .one()?;
    let mut row = match &existing {
        Some(row) => row.clone(),
        None => {
            let mut row = facade.make_value(SUBSCRIPTION)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("createdDate", crate::user::now_value());
            row
        }
    };
    if let Some(previous) = existing
        .as_ref()
        .map(|row| field(row, "userId"))
        .filter(|id| id != &user_id)
    {
        tracing::info!(
            subscription_id = %field(&row, "webPushSubscriptionId"),
            "Web Push subscription moved from user {previous} to the user now signed in"
        );
        super::chat_push::forget_device_pushes(facade, &field(&row, "webPushSubscriptionId"));
    }
    row.set("userId", Value::string(&user_id));
    row.set("pushProviderEnumId", Value::string(PROVIDER_WEB));
    row.set("endpoint", Value::string(&endpoint));
    row.set("endpointHash", Value::string(&hash));
    row.set("p256dhKey", Value::string(&p256dh));
    row.set("authSecret", Value::string(&auth));
    row.set("userAgent", Value::string(&user_agent));
    row.set(
        "visitId",
        if visit_id.is_empty() {
            Value::Null
        } else {
            Value::string(&visit_id)
        },
    );
    keep_failures(&mut row, existing.as_ref(), &user_id);
    row.set("lastRegisteredDate", crate::user::now_value());
    let subscription_id = field(&row, "webPushSubscriptionId");
    if existing.is_some() {
        row.update(facade)?;
    } else {
        row.create(facade)?;
    }
    cap_subscriptions(facade, &user_id)?;
    Ok(BTreeMap::from([(
        "subscriptionId".to_string(),
        Value::string(subscription_id),
    )]))
}

/// A registration stored again by its user keeps its failures in a row, so storing an endpoint again does not undo the
/// late or failed answers that count toward its disabling, and one disabled for [`MAX_FAILURES`] stays disabled; only a
/// delivery that was not slow resets the count (`chat_push::device_result`). A new row, or one another user had, starts
/// with none (plans/archive/Security-Review-Medium.md SEC-COM-81).
fn keep_failures(row: &mut EntityValue, existing: Option<&EntityValue>, user_id: &str) {
    let failures = existing
        .filter(|kept| field(kept, "userId") == user_id)
        .map_or(0, |kept| field(kept, "failureCount").parse::<i64>().unwrap_or(0));
    row.set("failureCount", Value::I64(failures));
    if failures < MAX_FAILURES {
        row.set("disabledDate", Value::Null);
    }
}

/// The most push subscriptions one user keeps active, of browsers and of apps by UnifiedPush together:
/// `push/web@max-subscriptions` (10; 0 for no cap).
fn max_subscriptions() -> usize {
    crate::context::conf_env::setting(MAX_SUBSCRIPTIONS_PROPERTY)
        .trim()
        .parse()
        .unwrap_or(DEFAULT_MAX_SUBSCRIPTIONS)
}

/// Delete `user_id`'s active Web Push subscriptions and UnifiedPush registrations past [`max_subscriptions`], the longest
/// unregistered first, and forget their queued pushes: a user's endpoints, which may be any https host, do not fill the
/// push worker's rounds or have the server post to a host of the user's choice once for each of them on every message
/// without bound (plans/archive/Security-Review-Medium.md SEC-COM-81). A browser or app that is still there registers again
/// at its next start. FCM registrations go to Google's server alone and do not count.
fn cap_subscriptions(facade: &EntityFacade, user_id: &str) -> Result<(), LibError> {
    let max = max_subscriptions();
    if max == 0 {
        return Ok(());
    }
    let active = facade
        .find(SUBSCRIPTION)?
        .eq("userId", Value::string(user_id))
        .condition(moqui_db::sql::Condition::or(vec![
            web_provider(),
            moqui_db::sql::Condition::equals("pushProviderEnumId", Value::string(PROVIDER_UNIFIED)),
        ]))
        .condition(moqui_db::sql::Condition::is_null("disabledDate"))
        .order_by("lastRegisteredDate", true)
        .order_by("webPushSubscriptionId", true)
        .disable_authz()
        .list()?;
    for row in active.values().iter().skip(max) {
        let subscription = field(row, "webPushSubscriptionId");
        tracing::info!(subscription_id = %subscription, "push subscription past the user's {max}; deleted");
        super::chat_push::forget_device_pushes(facade, &subscription);
        facade
            .find(SUBSCRIPTION)?
            .eq("webPushSubscriptionId", Value::string(&subscription))
            .disable_authz()
            .delete_all()?;
    }
    Ok(())
}

/// `delete#WebPushSubscription`: forget the current user's subscription with `endpoint`. An endpoint that is not the
/// current user's is left alone, with no error, so the answer tells nothing about other users' browsers.
fn delete_subscription(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let (Some(user_id), Some(endpoint)) = (current_user(), text(parameters, "endpoint")) else {
        return Ok(BTreeMap::new());
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(SUBSCRIPTION)?
        .eq("endpointHash", Value::string(endpoint_hash(&endpoint)))
        .eq("userId", Value::string(&user_id))
        .condition(web_provider())
        .delete_all()?;
    Ok(BTreeMap::new())
}

/// `forget#UserWebPush`: delete every browser subscription of `userId` (SEC-COM-92), when the account is disabled for
/// good or terminated (an entity ECA on `UserAccount`) or its sessions are ended (`revoke#AccountAccess`,
/// `revoke#OwnAccess`), so its browsers get no more pushes of its rooms. A native app's registration ends with its
/// device key. Out: `deletedCount`.
fn forget_user_subscriptions(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(user_id) = text(parameters, "userId") else {
        return Ok(BTreeMap::new());
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let deleted = facade
        .find(SUBSCRIPTION)?
        .eq("userId", Value::string(&user_id))
        .condition(web_provider())
        .delete_all()?;
    Ok(BTreeMap::from([("deletedCount".to_string(), Value::I64(deleted))]))
}

/// The stored hash of the device key this request signed in with (its `login_key` header), when that is an unexpired
/// device key (one with a `deviceName`) of `user_id`. Authorization is the caller's to turn off.
pub(crate) fn request_device_key(facade: &EntityFacade, user_id: &str) -> Result<Option<String>, LibError> {
    let Some(hashed) = crate::web::current_request()
        .and_then(|request| request.header("login_key").map(str::to_string))
        .filter(|key| !key.is_empty())
        .and_then(|key| crate::user::hash_login_key(&key).ok())
    else {
        return Ok(None);
    };
    let Some(row) = facade
        .find(USER_LOGIN_KEY)?
        .eq("loginKey", Value::string(&hashed))
        .one()?
    else {
        return Ok(None);
    };
    let live = row
        .get("thruDate")
        .and_then(crate::user::value_millis)
        .is_none_or(|thru| thru > crate::user::now_millis());
    Ok((field(&row, "userId") == user_id && !field(&row, "deviceName").is_empty() && live).then_some(hashed))
}

/// `register#PushDevice`: keep the push registration of the native app this request comes from, for the current user,
/// tied to the device key the request signed in with: an FCM registration `token` (provider fcm), or a UnifiedPush
/// distributor's endpoint (provider unifiedpush, `token` the https endpoint; plans/archive/Comms-Messaging.md §7.4), with the
/// app's push public key and auth secret (`p256dhKey`, `authSecret`), which every push to it is encrypted with (RFC
/// 8291; required for UnifiedPush). A token stored before, for this user or another, becomes this registration (enabled
/// again); an older token of the same device key is replaced. Refused, with an error, for a request not signed in by a
/// device key of the user's, so a registration always ends with its device's key.
fn register_device(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(user_id) = current_user() else {
        add_error("Sign in to turn on notifications");
        return Ok(BTreeMap::new());
    };
    let provider = match text(parameters, "provider")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "fcm" | "pushfcm" => PROVIDER_FCM,
        "unifiedpush" | "pushunified" => PROVIDER_UNIFIED,
        _ => {
            add_error("provider must be fcm or unifiedpush");
            return Ok(BTreeMap::new());
        }
    };
    let Some(token) = text(parameters, "token")
        .filter(|token| token.chars().count() <= MAX_TOKEN && !token.chars().any(char::is_whitespace))
    else {
        add_error("token is required, with no spaces");
        return Ok(BTreeMap::new());
    };
    let keys = match (text(parameters, "p256dhKey"), text(parameters, "authSecret")) {
        (Some(p256dh), Some(auth)) => Some((p256dh, auth)),
        (None, None) => None,
        _ => {
            add_error("p256dhKey and authSecret go together");
            return Ok(BTreeMap::new());
        }
    };
    if let Some((p256dh, auth)) = &keys {
        if let Err(reason) = push_crypto::check_keys(p256dh, auth) {
            add_error(format!("The app's push keys are not valid: {reason}"));
            return Ok(BTreeMap::new());
        }
    }
    if provider == PROVIDER_UNIFIED {
        if keys.is_none() {
            add_error("A UnifiedPush registration needs the app's p256dhKey and authSecret");
            return Ok(BTreeMap::new());
        }
        if let Err(reason) = push_crypto::origin(&token) {
            add_error(format!("The UnifiedPush endpoint is not valid: {reason}"));
            return Ok(BTreeMap::new());
        }
    }
    let app_id: String = text(parameters, "appId")
        .unwrap_or_default()
        .chars()
        .take(MAX_APP_ID)
        .collect();
    let platform: String = text(parameters, "platform")
        .unwrap_or_else(|| "android".to_string())
        .to_ascii_lowercase()
        .chars()
        .take(20)
        .collect();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(login_key) = request_device_key(facade, &user_id)? else {
        add_error("Only an app signed in with its device key can register for push");
        return Ok(BTreeMap::new());
    };
    let hash = endpoint_hash(&token);
    let existing = facade
        .find(SUBSCRIPTION)?
        .eq("endpointHash", Value::string(&hash))
        .one()?;
    let mut row = match &existing {
        Some(row) => row.clone(),
        None => {
            let mut row = facade.make_value(SUBSCRIPTION)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("createdDate", crate::user::now_value());
            row
        }
    };
    if let Some(previous) = existing.as_ref().filter(|row| field(row, "userId") != user_id) {
        // One app holds one token. Another account signed in on the same app takes it over (an account switch that
        // did not unregister); whether the earlier account's key still works is logged, as a token seen under two live
        // keys at once means something other than a switch.
        let earlier_key = field(previous, "loginKey");
        let earlier_live = !earlier_key.is_empty()
            && facade
                .find(USER_LOGIN_KEY)?
                .eq("loginKey", Value::string(&earlier_key))
                .one()?
                .is_some_and(|key| {
                    key.get("thruDate")
                        .and_then(crate::user::value_millis)
                        .is_none_or(|thru| thru > crate::user::now_millis())
                });
        let subscription_id = field(&row, "webPushSubscriptionId");
        let earlier = field(previous, "userId");
        if earlier_live {
            tracing::warn!(
                subscription_id = %subscription_id,
                "FCM token moved from user {earlier}, whose device key is still good, to the user now signed in"
            );
        } else {
            tracing::info!(subscription_id = %subscription_id, "FCM registration moved from user {earlier} to the user now signed in");
        }
        super::chat_push::forget_device_pushes(facade, &subscription_id);
    }
    let subscription_id = field(&row, "webPushSubscriptionId");
    // one registration a device key: the app's token changed
    facade
        .find(SUBSCRIPTION)?
        .eq("loginKey", Value::string(&login_key))
        .condition(moqui_db::sql::Condition::not_equals(
            "webPushSubscriptionId",
            Value::string(&subscription_id),
        ))
        .delete_all()?;
    row.set("userId", Value::string(&user_id));
    row.set("pushProviderEnumId", Value::string(provider));
    row.set("endpoint", Value::string(&token));
    row.set("endpointHash", Value::string(&hash));
    row.set("loginKey", Value::string(&login_key));
    row.set("appId", Value::string(&app_id));
    row.set("platform", Value::string(&platform));
    let (p256dh, auth) = keys.map_or((Value::Null, Value::Null), |(p256dh, auth)| {
        (Value::string(p256dh), Value::string(auth))
    });
    row.set("p256dhKey", p256dh);
    row.set("authSecret", auth);
    for unused in ["userAgent", "visitId"] {
        row.set(unused, Value::Null);
    }
    keep_failures(&mut row, existing.as_ref(), &user_id);
    row.set("lastRegisteredDate", crate::user::now_value());
    if existing.is_some() {
        row.update(facade)?;
        cap_subscriptions(facade, &user_id)?;
        return Ok(BTreeMap::from([(
            "subscriptionId".to_string(),
            Value::string(subscription_id),
        )]));
    }
    // A new row in a transaction of its own: two registrations of one token at once (an app retrying) meet at the
    // unique endpointHash, and the one that loses updates the row the other made instead of failing the request.
    let created = facade
        .transactions_for(SUBSCRIPTION)?
        .run(TransactionAttribute::ForceNew, None, || row.create(facade));
    let subscription_id = match created {
        Ok(()) => subscription_id,
        Err(err) => {
            let Some(mut winner) = facade
                .find(SUBSCRIPTION)?
                .eq("endpointHash", Value::string(&hash))
                .one()?
            else {
                return Err(err);
            };
            for name in [
                "userId",
                "pushProviderEnumId",
                "endpoint",
                "loginKey",
                "appId",
                "platform",
                "p256dhKey",
                "authSecret",
                "failureCount",
                "disabledDate",
                "lastRegisteredDate",
            ] {
                winner.set(name, row.get(name).cloned().unwrap_or(Value::Null));
            }
            winner.update(facade)?;
            field(&winner, "webPushSubscriptionId")
        }
    };
    cap_subscriptions(facade, &user_id)?;
    Ok(BTreeMap::from([(
        "subscriptionId".to_string(),
        Value::string(subscription_id),
    )]))
}

/// `unregister#PushDevice`: forget the current user's FCM registration with `token`, or with no token every one of the
/// device key this request signed in with (the app turned notifications off, or is signing out). Another user's token
/// is left as it is, with no error.
fn unregister_device(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(user_id) = current_user() else {
        return Ok(BTreeMap::new());
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let find = facade
        .find(SUBSCRIPTION)?
        .eq("userId", Value::string(&user_id))
        .condition(moqui_db::sql::Condition::is_in(
            "pushProviderEnumId",
            vec![Value::string(PROVIDER_FCM), Value::string(PROVIDER_UNIFIED)],
        ));
    let deleted = if let Some(token) = text(parameters, "token") {
        find.eq("endpointHash", Value::string(endpoint_hash(&token)))
            .delete_all()?
    } else if let Some(login_key) = request_device_key(facade, &user_id)? {
        find.eq("loginKey", Value::string(login_key)).delete_all()?
    } else {
        0
    };
    Ok(BTreeMap::from([("deletedCount".to_string(), Value::I64(deleted))]))
}

/// `get#PushDeviceStatus`: whether this server sends FCM (`fcmConfigured`: its service account is set) and whether the
/// device key of this request has an enabled registration (`registered`). No error.
fn get_device_status(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::from([
        ("fcmConfigured".to_string(), Value::Bool(super::fcm::configured())),
        ("registered".to_string(), Value::Bool(false)),
    ]);
    let Some(user_id) = current_user() else {
        return Ok(out);
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    if let Some(login_key) = request_device_key(facade, &user_id)? {
        let found = facade
            .find(SUBSCRIPTION)?
            .eq("loginKey", Value::string(login_key))
            .condition(moqui_db::sql::Condition::is_null("disabledDate"))
            .count()?;
        out.insert("registered".to_string(), Value::Bool(found > 0));
    }
    Ok(out)
}

/// Delete the registrations of the device key `hashed_key` (the stored hash), as the key is revoked. In a transaction
/// of its own and logged: it commits even if the revoke's own transaction later rolls back, which costs only a
/// re-registration on the device's next start, and when it fails the next push deletes them anyway, as their key has
/// ended.
pub(crate) fn forget_device_key(facade: &EntityFacade, hashed_key: &str) {
    if hashed_key.is_empty() || !defined(facade) {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let deleted = facade.transactions_for(SUBSCRIPTION).and_then(|tx| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(SUBSCRIPTION)?
                .eq("loginKey", Value::string(hashed_key))
                .delete_all()
        })
    });
    if let Err(err) = deleted {
        tracing::warn!(error = %err, "the push registrations of a revoked device key were not deleted");
    }
}

/// Move the registrations of the device key `old_key` to its renewal `new_key` (both stored hashes), so the device keeps
/// its push past the old key's end. In the renewal's transaction: a registration never names a key that is not there,
/// which would end it ([`with_live_keys`]).
///
/// # Errors
///
/// Returns an error when a row cannot be read or written; the renewal then fails.
pub(crate) fn move_device_key(facade: &EntityFacade, old_key: &str, new_key: &str) -> Result<(), LibError> {
    if !defined(facade) {
        return Ok(());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(SUBSCRIPTION)?
        .eq("loginKey", Value::string(old_key))
        .update_all([("loginKey".to_string(), Value::string(new_key))])?;
    Ok(())
}

/// Delete the subscriptions the visit stored, at logout. A failure is logged: the browser's own unsubscribe and the
/// move on the next sign-in still keep pushes to the right user.
pub(crate) fn forget_visit(facade: &EntityFacade, user_id: &str, visit_id: &str) {
    if user_id.is_empty() || visit_id.is_empty() || !defined(facade) {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let deleted = facade.transactions_for(SUBSCRIPTION).and_then(|tx| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(SUBSCRIPTION)?
                .eq("userId", Value::string(user_id))
                .eq("visitId", Value::string(visit_id))
                .delete_all()
        })
    });
    if let Err(err) = deleted {
        tracing::warn!(error = %err, "the visit's Web Push subscriptions were not deleted at logout");
    }
}

/// Delete the browser subscriptions of the sessions of `user_id` that are ended: those the `visits` stored, or with none
/// every one but the `kept` visit's, one that names no visit too. A native app's registration ends with its device key.
/// In the caller's transaction, as the end of the visits; a failure is logged.
pub(crate) fn forget_sessions(
    facade: &EntityFacade,
    user_id: &str,
    visits: Option<&BTreeSet<String>>,
    kept: Option<&str>,
) {
    use moqui_db::sql::Condition;
    if visits.is_some_and(BTreeSet::is_empty) || !defined(facade) {
        return;
    }
    let of_sessions = match (visits, kept) {
        (Some(visits), _) => Some(Condition::is_in("visitId", visits.iter().map(Value::string).collect())),
        (None, Some(kept)) => Some(Condition::or(vec![
            Condition::is_null("visitId"),
            Condition::not_equals("visitId", Value::string(kept)),
        ])),
        (None, None) => None,
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let deleted = facade.find(SUBSCRIPTION).and_then(|find| {
        let find = find.eq("userId", Value::string(user_id)).condition(web_provider());
        match of_sessions {
            Some(condition) => find.condition(condition),
            None => find,
        }
        .delete_all()
    });
    if let Err(err) = deleted {
        tracing::error!(user_id, error = %err, "the Web Push subscriptions of ended sessions were not deleted");
    }
}

/// The subscription entity is in the model. A model without it (a test facade of a few entity files) sends no push,
/// and the caller's transaction sees no failed query.
fn defined(facade: &EntityFacade) -> bool {
    crate::entity::info::is_entity_defined(facade, SUBSCRIPTION)
}

/// The payload a push carries: the title, link and topic, and the message id as the tag that replaces an earlier
/// notice of the same message. The message body stays on the server.
pub(crate) struct PushNotice<'a> {
    pub title: &'a str,
    pub link: &'a str,
    pub topic: &'a str,
    pub tag: &'a str,
}

/// Run `send#WebPush` on a service worker for those of `user_ids` with an active subscription or FCM registration.
/// Logged, never an error for the caller: the notification is stored and on the socket already.
pub(crate) fn queue(facade: &EntityFacade, user_ids: &[String], notice: &PushNotice<'_>) {
    if user_ids.is_empty() || !defined(facade) {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let ids: Vec<Value> = user_ids.iter().map(Value::string).collect();
    // in a transaction of its own: a failed read must not mark the sender's for rollback
    let subscribed = facade.transactions_for(SUBSCRIPTION).and_then(|tx| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(SUBSCRIPTION)?
                .condition(moqui_db::sql::Condition::is_in("userId", ids.clone()))
                .condition(moqui_db::sql::Condition::is_null("disabledDate"))
                .select_field("userId")
                .distinct(true)
                .list()
        })
    });
    let users: Vec<Value> = match subscribed {
        Ok(rows) => rows.iter().map(|row| Value::string(field(row, "userId"))).collect(),
        Err(err) => {
            tracing::warn!(error = %err, "Web Push subscriptions could not be read; no push sent");
            return;
        }
    };
    if users.is_empty() {
        return;
    }
    let parameters = BTreeMap::from([
        ("userIdList".to_string(), Value::List(users)),
        ("title".to_string(), Value::string(notice.title)),
        ("link".to_string(), Value::string(notice.link)),
        ("topic".to_string(), Value::string(notice.topic)),
        ("tag".to_string(), Value::string(notice.tag)),
    ]);
    if let Err(err) = crate::service::call::async_call(SEND_SERVICE, &parameters) {
        tracing::warn!(error = %err, "send#WebPush was not started");
    }
}

/// What a push service's answer means for the subscription.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Delivered,
    /// 404 or 410: the subscription is gone; never send to it again.
    Gone,
    /// Any other answer, or no answer: count a failure.
    Failed,
}

pub(crate) fn outcome(status: Option<u16>) -> Outcome {
    match status {
        Some(200..=299) => Outcome::Delivered,
        Some(404 | 410) => Outcome::Gone,
        _ => Outcome::Failed,
    }
}

fn truncated(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// What one send counted.
#[derive(Default)]
struct Tally {
    sent: i64,
    failed: i64,
}

impl Tally {
    fn count(&mut self, delivered: bool) {
        if delivered {
            self.sent += 1;
        } else {
            self.failed += 1;
        }
    }
}

/// The push of one `send#WebPush` call, from its parameters: the Web Push payload and its delivery, and the FCM notice.
struct Push {
    payload: String,
    delivery: Delivery,
    notice: super::fcm::Notice,
}

fn push_of(parameters: &BTreeMap<String, Value>, link: &str) -> Push {
    let title = truncated(&text(parameters, "title").unwrap_or_default(), MAX_TITLE);
    let link = truncated(link, MAX_LINK);
    let topic = truncated(&text(parameters, "topic").unwrap_or_default(), MAX_TITLE);
    let tag = truncated(&text(parameters, "tag").unwrap_or_default(), MAX_TITLE);
    let payload = serde_json::json!({"title": title, "link": link, "topic": topic, "tag": tag}).to_string();
    // A call's ring is worth nothing once the call stops ringing: it expires at the push service (§7.2).
    let ttl = parameters
        .get("ttlSeconds")
        .and_then(|v| to_plain_string(v).parse::<u32>().ok())
        .filter(|t| *t > 0)
        .map_or(TTL_SECONDS, |t| t.min(TTL_SECONDS));
    let high = text(parameters, "urgency").as_deref() == Some("high");
    let kind = match (text(parameters, "kind").as_deref(), text(parameters, "callSessionId")) {
        (Some("ringEnded"), Some(call_session_id)) => super::fcm::Kind::RingEnded {
            call_session_id,
            reason: text(parameters, "reason").unwrap_or_default(),
        },
        (Some("contactsChanged"), _) => super::fcm::Kind::ContactsChanged,
        (Some("simSend"), _) => super::fcm::Kind::SimSend {
            chat_bridge_id: text(parameters, "chatBridgeId")
                .map(|id| id.trim().to_string())
                .unwrap_or_default(),
        },
        (_, Some(call_session_id)) => super::fcm::Kind::Ring(super::fcm::Ring {
            call_session_id,
            chat_room_id: text(parameters, "chatRoomId").unwrap_or_default(),
            caller: truncated(&text(parameters, "fromName").unwrap_or_default(), MAX_TITLE),
            video: text(parameters, "video").is_some_and(|video| video == "true" || video == "Y"),
            expires_at: text(parameters, "expiresAt")
                .and_then(|at| at.parse::<i64>().ok())
                .unwrap_or(0),
            caller_number: text(parameters, "callerNumber")
                .map(|number| number.trim().to_string())
                .filter(|number| number.len() <= 32)
                .unwrap_or_default(),
        }),
        _ => super::fcm::Kind::Notification,
    };
    // a contacts change is worth an hour, the periodic sync bringing it after that, and is never urgent; a SIM bridge's
    // send is worth 10 minutes and always urgent, the phone sending it at once
    let contacts = matches!(kind, super::fcm::Kind::ContactsChanged);
    let sim_send = matches!(kind, super::fcm::Kind::SimSend { .. });
    let ttl = if contacts {
        ttl.min(CONTACTS_TTL_SECONDS)
    } else if sim_send {
        SIM_SEND_TTL_SECONDS
    } else {
        ttl
    };
    let high = (high && !contacts) || sim_send;
    Push {
        payload,
        delivery: Delivery {
            ttl,
            urgency: if high { "high" } else { "normal" },
            topic: None,
        },
        notice: super::fcm::Notice {
            title,
            link,
            topic,
            tag,
            kind,
            high,
            ttl,
        },
    }
}

/// `send#WebPush`: push the notice to every active subscription and FCM registration of `userIdList`. Internal: run by
/// [`queue`] and by a call's ring. With a `linkList` in place of `link` each user gets the first they may open. Each provider and
/// each device fails on its own: a server without its VAPID key still sends FCM, and the other way around.
fn send_web_push(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut tally = Tally::default();
    let users = super::shell::user_ids(parameters.get("userIdList"));
    if !users.is_empty() {
        let links = super::shell::user_ids(parameters.get("linkList"));
        if links.is_empty() {
            let link = text(parameters, "link").unwrap_or_default();
            push_to(parameters, facade, &users, &link, &mut tally)?;
        } else {
            for group in crate::notify::for_recipients(facade, links, &users) {
                if let Err(err) = push_to(parameters, facade, &group.users, &group.link, &mut tally) {
                    tracing::error!(link = %group.link, error = %err, "The push to the users of one link was not sent");
                }
            }
        }
    }
    Ok(BTreeMap::from([
        ("sentCount".to_string(), Value::I64(tally.sent)),
        ("failedCount".to_string(), Value::I64(tally.failed)),
    ]))
}

/// The push of [`send_web_push`] to `users`, with `link` as its link.
fn push_to(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
    users: &[String],
    link: &str,
    tally: &mut Tally,
) -> Result<(), LibError> {
    let push = push_of(parameters, link);
    // only the registrations of these device keys (stored hashes), when given; a contacts change goes to none without
    let login_keys = parameters
        .get("loginKeyList")
        .filter(|value| !matches!(value, Value::Null))
        .map(|value| super::shell::user_ids(Some(value)));
    // a contacts change and a SIM bridge's send go only to the device keys named
    let keyed = matches!(
        push.notice.kind,
        super::fcm::Kind::ContactsChanged | super::fcm::Kind::SimSend { .. }
    );
    if keyed && login_keys.as_ref().is_none_or(Vec::is_empty) {
        tracing::debug!("send#WebPush of a device's own kind with no loginKeyList: nothing sent");
        return Ok(());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut find = facade
        .find(SUBSCRIPTION)?
        .condition(moqui_db::sql::Condition::is_in(
            "userId",
            users.iter().map(Value::string).collect(),
        ))
        .condition(moqui_db::sql::Condition::is_null("disabledDate"));
    if let Some(keys) = &login_keys {
        find = find.condition(moqui_db::sql::Condition::is_in(
            "loginKey",
            keys.iter().map(Value::string).collect(),
        ));
    }
    let mut rows = find.list()?.into_values();
    // a registration whose secret could not be decrypted is sent nothing for now, and it is no failure of its own
    rows.retain(|row| match row.secret_text("authSecret") {
        Ok(_) => true,
        Err(err) => {
            tracing::warn!("Push not sent: {err}");
            tally.count(false);
            false
        }
    });
    let (native, rest): (Vec<&EntityValue>, Vec<&EntityValue>) = rows
        .iter()
        .partition(|row| field(row, "pushProviderEnumId") == PROVIDER_FCM);
    let (unified, browsers): (Vec<&EntityValue>, Vec<&EntityValue>) = rest
        .into_iter()
        .partition(|row| field(row, "pushProviderEnumId") == PROVIDER_UNIFIED);
    // a ring's end is for an app's ring screen; a browser's notification of the ring is replaced by the call's state;
    // a contacts change is for an app's sync adapter, a SIM bridge's send for the phone's SIM texts
    let app_only = matches!(
        push.notice.kind,
        super::fcm::Kind::RingEnded { .. } | super::fcm::Kind::ContactsChanged | super::fcm::Kind::SimSend { .. }
    );
    let mut results = Results::default();
    if push_crypto::BUILT && !app_only && !browsers.is_empty() {
        send_browsers(&browsers, &push, tally, &mut results);
    }
    if !native.is_empty() {
        send_native(facade, &native, &push.notice, tally, &mut results);
    }
    if push_crypto::BUILT && !unified.is_empty() {
        send_unified(facade, &unified, &push, tally, &mut results);
    }
    results.store(facade);
    Ok(())
}

/// What the pushes came to, written after them: the service holds no transaction across its HTTP calls, and the rows
/// go in one transaction-cache frame, one batch (plans/archive/TX-Cache.md, second set 8).
#[derive(Default)]
struct Results<'a> {
    outcomes: Vec<(&'a EntityValue, Outcome)>,
    /// FCM registrations whose device key has ended.
    ended: Vec<&'a EntityValue>,
}

impl Results<'_> {
    /// Write them all in one frame; when that fails (a subscription deleted meanwhile), each on its own, a failure
    /// logged and the rest written, as each was before.
    fn store(&self, facade: &EntityFacade) {
        if self.outcomes.is_empty() && self.ended.is_empty() {
            return;
        }
        let Ok(tx) = facade.transactions_for(SUBSCRIPTION) else {
            return;
        };
        let all = tx.run(crate::transaction::TransactionAttribute::ForceCache, None, || {
            for row in &self.ended {
                row.delete(facade)?;
            }
            for (row, outcome) in &self.outcomes {
                record(facade, row, outcome)?;
            }
            Ok(())
        });
        let Err(err) = all else {
            return;
        };
        tracing::debug!(error = %err, "push results not stored together; storing each");
        for row in &self.ended {
            let deleted = tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
                row.delete(facade)
            });
            if let Err(err) = deleted {
                tracing::warn!(subscription_id = %field(row, "webPushSubscriptionId"), error = %err, "FCM registration not deleted");
            }
        }
        for (row, outcome) in &self.outcomes {
            let stored = tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
                record(facade, row, outcome)
            });
            if let Err(err) = stored {
                tracing::warn!(subscription_id = %field(row, "webPushSubscriptionId"), error = %err, "push result was not stored");
            }
        }
    }
}

/// Web Push to each browser, encrypted to it with the server's VAPID token.
fn send_browsers<'a>(rows: &[&'a EntityValue], push: &Push, tally: &mut Tally, results: &mut Results<'a>) {
    let key = match vapid() {
        Ok(key) => key,
        Err(reason) => {
            tracing::warn!("Web Push not sent: {reason}");
            return;
        }
    };
    let subject = Some(crate::context::conf_env::setting(SUBJECT_PROPERTY))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "mailto:admin@localhost".to_string());
    let now_secs = u64::try_from(jiff::Timestamp::now().as_second()).unwrap_or(0);
    for row in rows {
        let id = field(row, "webPushSubscriptionId");
        let endpoint = field(row, "endpoint");
        let status = push_crypto::encrypt(
            push.payload.as_bytes(),
            &field(row, "p256dhKey"),
            &field(row, "authSecret"),
        )
        .and_then(|body| Ok((body, key.authorization(&endpoint, &subject, now_secs)?)))
        .and_then(|(body, authorization)| {
            post(&endpoint, body, Some(&authorization), &push.delivery).map(|(status, _)| status)
        });
        let result = match status {
            Ok(status) => outcome(Some(status)),
            Err(reason) => {
                tracing::warn!(subscription_id = %id, "Web Push failed: {reason}");
                Outcome::Failed
            }
        };
        tally.count(result == Outcome::Delivered);
        results.outcomes.push((row, result));
    }
}

/// FCM to each native app whose device key is still good; a registration whose key has ended (revoked, expired, or
/// deleted) is deleted instead. Without `push/fcm@service-account` nothing is sent, with one info line in the log.
fn send_native<'a>(
    facade: &EntityFacade,
    rows: &[&'a EntityValue],
    notice: &super::fcm::Notice,
    tally: &mut Tally,
    results: &mut Results<'a>,
) {
    let Some(rows) = with_live_keys(facade, rows, results) else {
        return;
    };
    let config = match super::fcm::config() {
        Ok(Some(config)) => config,
        Ok(None) => {
            super::fcm::note_unset();
            return;
        }
        Err(reason) => {
            tracing::warn!("FCM push not sent: {reason}");
            return;
        }
    };
    let sender = super::fcm::sender(&config);
    let now_secs = jiff::Timestamp::now().as_second();
    for (index, row) in rows.iter().enumerate() {
        let id = field(row, "webPushSubscriptionId");
        let (p256dh, auth) = (field(row, "p256dhKey"), field(row, "authSecret"));
        let keys = (!p256dh.is_empty() && !auth.is_empty()).then_some((p256dh.as_str(), auth.as_str()));
        let result = match sender.deliver_notice(&id, &field(row, "endpoint"), keys, notice, now_secs) {
            super::fcm::Outcome::Delivered => Outcome::Delivered,
            super::fcm::Outcome::Gone => Outcome::Gone,
            // the message's fault, logged as an error: the device is left as it is
            super::fcm::Outcome::Rejected => {
                tally.count(false);
                continue;
            }
            // FCM or Google not taking messages (no access token, credentials refused, 429 or 5xx after the tries, no
            // answer), already logged: it would be the same for the rest, so they are not tried, and no device is
            // counted against.
            super::fcm::Outcome::Unsent => {
                tally.failed += i64::try_from(rows.len() - index).unwrap_or(i64::MAX);
                break;
            }
        };
        tally.count(result == Outcome::Delivered);
        results.outcomes.push((row, result));
    }
}

/// The native registrations of `rows` whose device key is still good; one whose key has ended (revoked, expired or
/// deleted) goes to `results` to be deleted. None when the keys cannot be read: nothing is sent to them then.
fn with_live_keys<'a>(
    facade: &EntityFacade,
    rows: &[&'a EntityValue],
    results: &mut Results<'a>,
) -> Option<Vec<&'a EntityValue>> {
    let keys: Vec<Value> = rows.iter().map(|row| Value::string(field(row, "loginKey"))).collect();
    let live = match live_device_keys(facade, keys) {
        Ok(live) => live,
        Err(err) => {
            tracing::warn!(error = %err, "device keys of the native push registrations not read; no native push sent");
            return None;
        }
    };
    let (rows, ended): (Vec<&EntityValue>, Vec<&EntityValue>) =
        rows.iter().partition(|row| live.contains(&field(row, "loginKey")));
    for row in ended {
        tracing::info!(subscription_id = %field(row, "webPushSubscriptionId"), "native push registration's device key has ended; deleted");
        results.ended.push(row);
    }
    (!rows.is_empty()).then_some(rows)
}

/// Of the device keys `keys` (stored hashes), those that have not ended.
pub(crate) fn live_device_keys(
    facade: &EntityFacade,
    keys: Vec<Value>,
) -> Result<std::collections::HashSet<String>, LibError> {
    let now = crate::user::now_millis();
    let found = facade
        .find(USER_LOGIN_KEY)?
        .condition(moqui_db::sql::Condition::is_in("loginKey", keys))
        .disable_authz()
        .list()?;
    Ok(found
        .iter()
        .filter(|key| {
            key.get("thruDate")
                .and_then(crate::user::value_millis)
                .is_none_or(|thru| thru > now)
        })
        .map(|key| field(key, "loginKey"))
        .collect())
}

/// UnifiedPush to each native app's distributor endpoint whose device key is still good (plans/archive/Comms-Messaging.md §7.4,
/// step 2h): every field of the FCM data message (a ring with its call, a ring's end), encrypted to the app as a Web
/// Push is, with the server's VAPID token when it has its key (a distributor may ask for none).
fn send_unified<'a>(
    facade: &EntityFacade,
    rows: &[&'a EntityValue],
    push: &Push,
    tally: &mut Tally,
    results: &mut Results<'a>,
) {
    let Some(rows) = with_live_keys(facade, rows, results) else {
        return;
    };
    let signer = vapid_signer();
    let now_secs = jiff::Timestamp::now().as_second();
    for row in rows {
        let id = field(row, "webPushSubscriptionId");
        let endpoint = field(row, "endpoint");
        let payload = serde_json::Value::Object(super::fcm::device_data(&id, &push.notice, now_secs)).to_string();
        let authorization = signer.as_ref().and_then(|(key, subject)| {
            key.authorization(&endpoint, subject, u64::try_from(now_secs).unwrap_or(0))
                .ok()
        });
        let status = push_crypto::encrypt(payload.as_bytes(), &field(row, "p256dhKey"), &field(row, "authSecret"))
            .and_then(|body| post(&endpoint, body, authorization.as_deref(), &push.delivery).map(|(status, _)| status));
        let result = match status {
            Ok(status) => outcome(Some(status)),
            Err(reason) => {
                tracing::warn!(subscription_id = %id, "UnifiedPush failed: {reason}");
                Outcome::Failed
            }
        };
        tally.count(result == Outcome::Delivered);
        results.outcomes.push((row, result));
    }
}

fn record(facade: &EntityFacade, row: &EntityValue, result: &Outcome) -> Result<(), LibError> {
    let mut row = row.clone();
    let now = crate::user::now_value();
    let count = |row: &EntityValue, name: &str| field(row, name).parse::<i64>().unwrap_or(0) + 1;
    match result {
        Outcome::Delivered => {
            row.set("lastSuccessDate", now.clone());
            row.set("lastPushDate", now);
            row.set("failureCount", Value::I64(0));
            row.set("sentCount", Value::I64(count(&row, "sentCount")));
        }
        Outcome::Gone => {
            tracing::info!(subscription_id = %field(&row, "webPushSubscriptionId"), "push subscription expired (gone at its push service); disabled");
            row.set("lastFailureDate", now.clone());
            row.set("disabledDate", now);
            row.set("failedCount", Value::I64(count(&row, "failedCount")));
        }
        Outcome::Failed => {
            let failures = field(&row, "failureCount").parse::<i64>().unwrap_or(0) + 1;
            row.set("lastFailureDate", now.clone());
            row.set("failureCount", Value::I64(failures));
            row.set("failedCount", Value::I64(count(&row, "failedCount")));
            if failures >= MAX_FAILURES {
                tracing::info!(
                    subscription_id = %field(&row, "webPushSubscriptionId"),
                    "push subscription failed {failures} times; disabled"
                );
                row.set("disabledDate", now);
            }
        }
    }
    row.update(facade)?;
    Ok(())
}

/// How long the push service keeps a push for an offline device, its urgency, and the topic that replaces a push of
/// the same topic the device has not yet received (RFC 8030 §5.2, §5.3, §5.4).
#[cfg_attr(not(feature = "web-push"), allow(dead_code))]
pub(crate) struct Delivery {
    pub ttl: u32,
    pub urgency: &'static str,
    /// At most 32 characters of the base64url alphabet.
    pub topic: Option<String>,
}

/// POST the encrypted body, with the VAPID `authorization` when there is one; the push service's status and its
/// Retry-After in seconds. A push service is a public host: internal addresses are refused, as for any URL a browser
/// hands the server.
#[cfg(feature = "web-push")]
pub(crate) fn post(
    endpoint: &str,
    body: Vec<u8>,
    authorization: Option<&str>,
    delivery: &Delivery,
) -> Result<(u16, Option<i64>), String> {
    use std::sync::OnceLock;
    crate::entity::fence::check_effect(crate::entity::fence::Effect::RemoteCall, "a Web Push")
        .map_err(|err| err.message().to_string())?;
    static CLIENT: OnceLock<moqui_lib::http::RestClient> = OnceLock::new();
    static LOOPBACK: OnceLock<moqui_lib::http::RestClient> = OnceLock::new();
    let setting = crate::context::conf_env::setting(ALLOW_LOOPBACK_PROPERTY);
    let production = crate::web::is_production();
    loopback_refused_in_production(&setting, production);
    let loopback = loopback_url(endpoint, &setting, production);
    let client = if loopback.is_some() {
        // a push service on this host itself (a local ntfy server for a test run), allowed by push/web@allow-loopback:
        // to its loopback address, never through a proxy
        LOOPBACK.get_or_init(|| {
            moqui_lib::http::RestClient::new()
                .no_proxy(true)
                .timeout(TIMEOUT)
                .redirects(0, false)
        })
    } else {
        CLIENT.get_or_init(|| {
            moqui_lib::http::RestClient::new()
                .deny_internal_addresses(true)
                .timeout(TIMEOUT)
                .redirects(0, false)
        })
    };
    let url = loopback.unwrap_or_else(|| endpoint.to_string());
    let mut headers = vec![
        ("content-type".to_string(), "application/octet-stream".to_string()),
        ("content-encoding".to_string(), "aes128gcm".to_string()),
        ("ttl".to_string(), delivery.ttl.to_string()),
        ("urgency".to_string(), delivery.urgency.to_string()),
    ];
    if let Some(authorization) = authorization {
        headers.push(("authorization".to_string(), authorization.to_string()));
    }
    if let Some(topic) = &delivery.topic {
        headers.push(("topic".to_string(), topic.clone()));
    }
    let response = client
        .open(moqui_lib::http::OpenRequest {
            method: moqui_lib::http::Method::Post,
            url,
            headers,
            body: Some(bytes::Bytes::from(body)),
            timeout: Some(TIMEOUT),
        })
        // the endpoint is a capability: the log names its push service only
        .map_err(|err| {
            let service = push_crypto::origin(endpoint).unwrap_or_default();
            let cause = std::error::Error::source(&err)
                .map(ToString::to_string)
                .unwrap_or_default();
            format!("the push service {service} did not answer: {cause}")
        })?;
    let retry_after = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .and_then(|(_, value)| value.trim().parse::<i64>().ok());
    Ok((response.status, retry_after))
}

#[cfg(not(feature = "web-push"))]
pub(crate) fn post(
    _endpoint: &str,
    _body: Vec<u8>,
    _authorization: Option<&str>,
    _delivery: &Delivery,
) -> Result<(u16, Option<i64>), String> {
    Err("Web Push is not built into this host".to_string())
}

/// The URL a push to `endpoint` goes to past the internal-address refusal, or None for the guarded client: only when
/// `setting` (`push/web@allow-loopback`) is true, the instance is not a production one, and the endpoint's host is this
/// host's loopback (`localhost`, `127.0.0.1`, `[::1]`, with or without a port). `localhost` is written as `127.0.0.1`,
/// so the name never goes to a resolver. Any other internal address stays refused.
#[cfg_attr(not(feature = "web-push"), allow(dead_code))]
pub(crate) fn loopback_url(endpoint: &str, setting: &str, production: bool) -> Option<String> {
    if !setting.trim().eq_ignore_ascii_case("true") || production {
        return None;
    }
    let (scheme, rest) = endpoint.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return None;
    }
    let (host, port) = split_authority(authority);
    let host = match host {
        "localhost" | "127.0.0.1" => "127.0.0.1",
        "[::1]" => "[::1]",
        _ => return None,
    };
    Some(format!("{scheme}://{host}{port}{tail}"))
}

/// An authority's host (an IPv6 address with its brackets) and its port with the colon, or "".
#[cfg_attr(not(feature = "web-push"), allow(dead_code))]
pub(crate) fn split_authority(authority: &str) -> (&str, &str) {
    if authority.starts_with('[') {
        return match authority.find(']') {
            Some(close) => authority.split_at(close + 1),
            None => (authority, ""),
        };
    }
    match authority.rfind(':') {
        Some(colon) => authority.split_at(colon),
        None => (authority, ""),
    }
}

/// `push/web@allow-loopback` set on a production instance: refused, and said once in the log.
#[cfg_attr(not(feature = "web-push"), allow(dead_code))]
fn loopback_refused_in_production(setting: &str, production: bool) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if production && setting.trim().eq_ignore_ascii_case("true") {
        SAID.call_once(|| {
            tracing::error!(
                "push/web@allow-loopback is true on a production instance: refused, every push to an internal \
                 address stays refused (it is for test and development runs only)"
            );
        });
    }
}

/// The server's VAPID key and subject, for a push to a Web Push endpoint: None while `push/web@vapid-key` is not set.
pub(crate) fn vapid_signer() -> Option<(push_crypto::Vapid, String)> {
    let key = vapid().ok()?;
    let subject = Some(crate::context::conf_env::setting(SUBJECT_PROPERTY))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "mailto:admin@localhost".to_string());
    Some((key, subject))
}

#[cfg(test)]
#[path = "web_push_tests.rs"]
mod tests;
