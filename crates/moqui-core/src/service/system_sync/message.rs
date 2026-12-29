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

//! `send#SystemMessageRest`, from its Groovy script, and the `/rest/sm` receive, from `WebFacadeImpl.handleSystemMessage`.
//! The HMAC values are `WebUtilities.hmacSha256Base64`, `hmacSha256Hex`, and `hmacSha256TimestampHeader`; MR Moqui adds
//! `SmatHmacSha512` (hex HMAC-SHA512 of the body, as Authorize.Net's `X-ANET-Signature: sha512=<HEX>`) and
//! `SmatUrlToken` (a secret query parameter of the webhook URL, as Shippo's self-generated `?token=`).

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use indexmap::IndexMap;
use moqui_lib::codec::hex_encode;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use sha2::{Sha256, Sha512};

use super::{add_error, has_error, param_text, text_of};
use crate::context::{Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue};
use crate::service::call::{sync_with, CallOptions};
use crate::user::signin_core::{self, PeerKind, Verifier};
use crate::web::{self, WebRequest};

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, send_rest)?;
    Ok(())
}

const MESSAGE: &str = "moqui.service.message.SystemMessage";
const MESSAGE_TYPE: &str = "moqui.service.message.SystemMessageType";
const REMOTE: &str = "moqui.service.message.SystemMessageRemote";
const RECEIVE: &str = "org.moqui.impl.SystemMessageServices.receive#IncomingSystemMessage";
/// Clock skew allowed ahead of now for a timestamped HMAC, and how old one may be.
const SKEW_MILLIS: i64 = 10_000;
const MAX_AGE_MILLIS: i64 = 300_000;

type HmacSha256 = Hmac<Sha256>;
type HmacSha512 = Hmac<Sha512>;

/// The remotes that take messages of any type at `/rest/sm` (SEC-RTE-86): those checked by an HMAC or a URL token that
/// name no `systemMessageTypeId`, whose partner may deliver a type other than its own. One warning each, at startup,
/// naming the remote, so it is given its type; they are still served. Answers their ids. A failed read is logged.
pub fn warn_untyped_remotes(factory: &crate::context::ExecutionContextFactory) -> Vec<String> {
    let Some(facade) = factory.entity() else {
        return Vec::new();
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = match facade.find(REMOTE).and_then(|find| {
        find.disable_authz()
            .condition(moqui_db::sql::Condition::is_null("systemMessageTypeId"))
            .list()
    }) {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!("System message remotes could not be read for their message types: {err}");
            return Vec::new();
        }
    };
    let mut untyped = Vec::new();
    for row in rows.iter() {
        let auth = field(row, "messageAuthEnumId");
        if auth.starts_with("SmatHmac") || auth == "SmatUrlToken" {
            let id = field(row, "systemMessageRemoteId");
            tracing::warn!(
                "System message remote {id} ({auth}) names no systemMessageTypeId: /rest/sm takes a message of any type \
                 from whoever passes its check; give it the type it sends"
            );
            untyped.push(id);
        }
    }
    untyped
}

/// `send#SystemMessageRest`: POST the message text to the remote's `sendUrl` and read the remote message ID from a
/// JSON reply of `{systemMessageIdList: [...]}`. A failure is a message error, so `send#ProducedSystemMessage` puts the
/// status back.
pub(super) fn send_rest(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let message_id = param_text(parameters, "systemMessageId");
    let Some(message) = find_one(facade, MESSAGE, "systemMessageId", &message_id)? else {
        add_error(format!("System message {message_id} not found, not sending."));
        return Ok(BTreeMap::new());
    };
    let message_type = find_one(
        facade,
        MESSAGE_TYPE,
        "systemMessageTypeId",
        &field(&message, "systemMessageTypeId"),
    )?;
    let remote_id = field(&message, "systemMessageRemoteId");
    if remote_id.is_empty() {
        add_error(format!(
            "System message {message_id} has no systemMessageRemoteId, not sending."
        ));
        return Ok(BTreeMap::new());
    }
    let Some(remote) = find_one(facade, REMOTE, "systemMessageRemoteId", &remote_id)? else {
        add_error(format!(
            "System message {message_id} remote {remote_id} not found, not sending."
        ));
        return Ok(BTreeMap::new());
    };
    // A remote an administrator disabled, or whose endpoint changed and has not passed a test since
    // (org.moqui.admin.ConfigurationServices store#Connection), is sent nothing.
    if field(&remote, "disabled") == "Y" {
        add_error(format!(
            "System message {message_id} remote {remote_id} is disabled until a test of it passes, not sending."
        ));
        return Ok(BTreeMap::new());
    }

    let url = {
        let _frame = crate::script::ContextFrame::push();
        crate::script::set_context_name("remoteMessageId", Value::string(&message_id))?;
        crate::script::set_context_name(
            "systemMessageTypeId",
            Value::string(field(&message, "systemMessageTypeId")),
        )?;
        crate::script::set_context_name("systemMessageRemoteId", Value::string(&remote_id))?;
        crate::script::expand(&field(&remote, "sendUrl"))?
    };
    let content_type = message_type
        .as_ref()
        .map(|row| field(row, "contentType"))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "text/plain".to_string());
    let body = field(&message, "messageText");
    let mut headers = vec![("content-type".to_string(), content_type)];
    // How a message sent is signed in or signed: sendAuthEnumId when the remote has one ("if send and receive auth
    // mechanisms are different"), else messageAuthEnumId, which is also how a received message is verified. A remote
    // started in Admin (org.moqui.admin.ConfigurationServices) keeps the two apart, so choosing how it sends never
    // opens how it receives.
    let auth = Some(field(&remote, "sendAuthEnumId"))
        .filter(|auth| !auth.is_empty())
        .unwrap_or_else(|| field(&remote, "messageAuthEnumId"));
    match auth.as_str() {
        "" | "SmatLogin" => {
            let Some(password) = send_secret(&remote, "password", &message_id) else {
                return Ok(BTreeMap::new());
            };
            let credentials = format!("{}:{password}", field(&remote, "username"));
            headers.push((
                "Authorization".to_string(),
                format!("Basic {}", STANDARD.encode(credentials)),
            ));
        }
        "SmatHmacSha256" | "SmatHmacSha256Timestamp" | "SmatHmacSha512" => {
            let header_name = field(&remote, "authHeaderName");
            // sendSharedSecret when the secret for sending differs from the one received messages are verified by
            let secret = match send_secret(&remote, "sendSharedSecret", &message_id) {
                Some(secret) if secret.is_empty() => send_secret(&remote, "sharedSecret", &message_id),
                secret => secret,
            };
            let Some(secret) = secret else {
                return Ok(BTreeMap::new());
            };
            if header_name.is_empty() || secret.is_empty() {
                add_error(format!(
                    "Send REST HMAC for remote {remote_id} needs authHeaderName and sharedSecret"
                ));
                return Ok(BTreeMap::new());
            }
            let value = match auth.as_str() {
                "SmatHmacSha256" => hmac_base64(&secret, &body),
                "SmatHmacSha512" => hmac_sha512_hex(&secret, &body),
                _ => timestamp_header(&secret, &body, super::now_millis() / 1000),
            };
            headers.push((header_name, value));
        }
        "SmatNone" => {}
        other => {
            add_error(format!(
                "Send REST message auth type {other} not supported for remote {remote_id}"
            ));
            return Ok(BTreeMap::new());
        }
    }

    if facade.sim_active() {
        return Err(LibError::new(format!(
            "HTTP POST {} denied because sim mode is active",
            crate::outbound::redacted(&url)
        )));
    }
    if field(&remote, "holdOnSendError") == "Y" {
        if headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("idempotency-key"))
        {
            return Err(LibError::new("the signing header conflicts with the delivery key"));
        }
        // The message identifies the operation across a manual retry. Never use the attempt or request time.
        let key = <Sha256 as sha2::Digest>::digest(format!("system-message:{message_id}"));
        headers.push(("Idempotency-Key".to_string(), hex_encode(&key)));
    }
    crate::entity::fence::check_effect(
        crate::entity::fence::Effect::RemoteCall,
        &format!("HTTP POST {}", crate::outbound::redacted(&url)),
    )?;
    crate::outbound::check_listed(&url)?;
    let response = crate::outbound::send(crate::outbound::Request {
        method: crate::outbound::Method::Post,
        url,
        headers,
        body: Some(body),
        timeout: None,
        // a remote that may not use the private network: N, or not Y on a production instance
        deny_internal: crate::outbound::deny_private_network(&field(&remote, "allowPrivateNetwork")),
    })?;
    let status = response.status;
    if !(200..300).contains(&status) {
        add_error(format!(
            "System message {message_id} send error response ({status}): {}",
            response.body
        ));
        return Ok(BTreeMap::new());
    }
    // A body that is not JSON is still a successful send.
    let mut out = BTreeMap::new();
    if let Ok(Value::Map(reply)) = super::super::parse_json(&response.body) {
        match reply.get("systemMessageIdList") {
            Some(Value::List(ids)) => {
                if let Some(id) = ids.first() {
                    out.insert("remoteMessageId".to_string(), id.clone());
                }
            }
            Some(Value::String(id)) => {
                out.insert("remoteMessageId".to_string(), Value::string(id));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The answer of every refused `/rest/sm` receive: an unknown type or remote, a missing or wrong signature, token or
/// login, a stale or replayed timestamp. One 403 text, so the answer tells a sender nothing of what exists or how a
/// remote checks; the reason goes to the log (SEC-RTE-13).
const RECEIVE_REFUSED: &str = "System message not accepted";

/// A remote's credential did not verify: refused, and counted for the remote and the client's address by the sign-in
/// core, never toward an account (plans/archive/Sealed-Secrets.md §3.6).
fn peer_refused(remote_id: &str, reason: &str) {
    signin_core::note_peer_failure(PeerKind::RemoteSystem, remote_id);
    refuse(reason);
}

/// Sign the request in as anonymous for the remote `remote_id`, whose credential its path verified under `verifier`,
/// through the sign-in core's one check for a machine peer; false (and refused) when the core refuses it.
fn peer_login(remote_id: &str, verifier: Verifier) -> Result<bool, Error> {
    if signin_core::admit_peer(PeerKind::RemoteSystem, remote_id, verifier).is_err() {
        refuse(&format!("remote system {remote_id} named its own verifier"));
        return Ok(false);
    }
    crate::user::login_anonymous()?;
    Ok(true)
}

fn refuse(reason: &str) {
    tracing::warn!("System message receive refused: {reason}");
    web::send_json_error(403, RECEIVE_REFUSED);
}

/// The `sm` transition of `rest.xml`: `/rest/sm/{systemMessageTypeId}/{systemMessageRemoteId}/{remoteMessageId}` with
/// the message as the request body. The remote's `messageAuthEnumId` picks the check: a logged-in user who is the
/// remote's `receiveUserId` and is authorized for `receive#IncomingSystemMessage` (SmatLogin or none set), an HMAC
/// header (SmatHmacSha256, SmatHmacSha512, or SmatHmacSha256Timestamp with a five minute window and a replay cache), a
/// secret URL query parameter
/// (SmatUrlToken), or nothing (SmatNone). The reply is
/// `{systemMessageIdList: [...]}`.
pub(crate) fn receive_rest_message(request: &WebRequest, extra: &[String]) -> Result<bool, Error> {
    let [type_id, remote_id, more @ ..] = extra else {
        web::send_json_error(400, "No message type or remote system specified");
        return Ok(true);
    };
    let (type_id, remote_id) = (type_id.as_str(), remote_id.as_str());
    let remote_message_id = more.first().map(String::as_str);
    // serve_at moves the body into the web state for web scripts; a direct call keeps it on the request
    let body = if request.body.is_empty() {
        web::request_body()
    } else {
        bytes::Bytes::from(request.body.clone())
    };
    let text = String::from_utf8_lossy(&body).into_owned();
    if text.is_empty() {
        web::send_json_error(400, "Request body empty");
        return Ok(true);
    }
    if let Err(err) = receive_checked(request, type_id, remote_id, remote_message_id, &text) {
        // the detail in the log under an id, whatever the instance purpose: the sender may be anyone (SEC-RTE-13)
        let id = web::log_error_id(&format!(
            "Error handling system message type {type_id} remote {remote_id} remote msg {}: {err}",
            remote_message_id.unwrap_or("")
        ));
        web::send_json_error(500, &format!("Error receiving message, id {id}"));
    }
    Ok(true)
}

fn receive_checked(
    request: &WebRequest,
    type_id: &str,
    remote_id: &str,
    remote_message_id: Option<&str>,
    text: &str,
) -> Result<(), Error> {
    let facade = ExecutionContext::with_current(|ctx| ctx.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade is installed"))?;
    // Make sure the type and the remote are valid before the service call.
    if find_one(&facade, MESSAGE_TYPE, "systemMessageTypeId", type_id)?.is_none() {
        refuse(&format!("message type {type_id} not valid, remote {remote_id}"));
        return Ok(());
    }
    let Some(remote) = find_one(&facade, REMOTE, "systemMessageRemoteId", remote_id)? else {
        refuse(&format!("remote system {remote_id} not valid"));
        return Ok(());
    };
    let auth = field(&remote, "messageAuthEnumId");
    // A remote for one type (`systemMessageTypeId`) delivers that type alone, so passing its check does not deliver an
    // order import, an EDI interchange or a git webhook; an unauthenticated remote (SmatNone) must name its type, as
    // anyone passes its check (SEC-RTE-86).
    let remote_type = field(&remote, "systemMessageTypeId");
    if !remote_type.is_empty() && remote_type != type_id {
        refuse(&format!(
            "remote system {remote_id} is for message type {remote_type}, not {type_id}"
        ));
        return Ok(());
    }
    if remote_type.is_empty() && auth == "SmatNone" {
        refuse(&format!(
            "remote system {remote_id} takes no message: an unauthenticated remote needs its systemMessageTypeId"
        ));
        return Ok(());
    }
    // The replay key a timestamped HMAC spent, given back when the message is not kept, so the provider's retry of a
    // delivery that failed here (a 500) is not refused as a replay.
    let mut spent_key: Option<String> = None;
    match auth.as_str() {
        "" | "SmatLogin" => {
            // The user is logged in by this point, by the request's credentials, or not at all.
            let Some(user_id) = crate::user::current_user_id()? else {
                refuse(&format!("receive for remote system {remote_id} requires login"));
                return Ok(());
            };
            // The remote's own account only: any account allowed to receive could otherwise deliver as every login
            // remote, another partner's or a bank's (SEC-BAP-96). A remote with none takes no post by login.
            let receive_user = field(&remote, "receiveUserId");
            if receive_user.is_empty() || receive_user != user_id {
                refuse(&format!(
                    "receive for remote system {remote_id} is not taken from user with ID {user_id}: the remote's \
                     receiveUserId is {}",
                    if receive_user.is_empty() {
                        "not set"
                    } else {
                        "another user"
                    }
                ));
                return Ok(());
            }
            if let Err(err) = crate::user::authorize("AT_SERVICE", RECEIVE, "all") {
                refuse(&format!(
                    "receive for remote system {remote_id} not authorized for user with ID {user_id}: {err}"
                ));
                return Ok(());
            }
        }
        "SmatHmacSha256" => {
            let Some((header_name, secret)) = hmac_settings(&remote, remote_id) else {
                refuse(&format!("remote system {remote_id} auth configuration not valid"));
                return Ok(());
            };
            let Some(header) = request.header(&header_name).filter(|value| !value.is_empty()) else {
                refuse(&format!(
                    "no HMAC header {header_name} value found, for remote {remote_id}"
                ));
                return Ok(());
            };
            let signature = hmac_base64(&secret, text);
            if !same_text(header, &signature) {
                peer_refused(remote_id, &format!("HMAC verify did not match for remote {remote_id}"));
                return Ok(());
            }
            if !peer_login(remote_id, Verifier::Configured)? {
                return Ok(());
            }
        }
        // Hex HMAC-SHA512 of the body, in any case, after an optional `<algorithm>=` (Authorize.Net's `sha512=`). It
        // has no timestamp, so no replay window: the receive service keeps each provider event once.
        "SmatHmacSha512" => {
            let Some((header_name, secret)) = hmac_settings(&remote, remote_id) else {
                refuse(&format!("remote system {remote_id} auth configuration not valid"));
                return Ok(());
            };
            let Some(header) = request.header(&header_name).filter(|value| !value.is_empty()) else {
                refuse(&format!(
                    "no HMAC header {header_name} value found, for remote {remote_id}"
                ));
                return Ok(());
            };
            if !sha512_hex_matches(header, &secret, text) {
                peer_refused(remote_id, &format!("HMAC verify did not match for remote {remote_id}"));
                return Ok(());
            }
            if !peer_login(remote_id, Verifier::Configured)? {
                return Ok(());
            }
        }
        "SmatHmacSha256Timestamp" => {
            let Some((header_name, secret)) = hmac_settings(&remote, remote_id) else {
                refuse(&format!("remote system {remote_id} auth configuration not valid"));
                return Ok(());
            };
            let Some(header) = request.header(&header_name).filter(|value| !value.is_empty()) else {
                refuse(&format!(
                    "no HMAC header {header_name} value found, for remote {remote_id}"
                ));
                return Ok(());
            };
            // A header like `t=1492774577,v1=5257a869...`, signed over the timestamp, a period, and the body.
            let (timestamp, incoming) = timestamp_parts(header);
            let signature = hmac_hex(&secret, &format!("{}.{text}", timestamp.as_deref().unwrap_or("null")));
            if !same_text(incoming.as_deref().unwrap_or(""), &signature) {
                peer_refused(remote_id, &format!("HMAC verify did not match for remote {remote_id}"));
                return Ok(());
            }
            let Ok(seconds) = timestamp.as_deref().unwrap_or("").parse::<i64>() else {
                refuse(&format!(
                    "HMAC timestamp {timestamp:?} is not a number, for remote {remote_id}"
                ));
                return Ok(());
            };
            let incoming_millis = seconds.saturating_mul(1000);
            let now = super::now_millis() + SKEW_MILLIS;
            if incoming_millis >= now || incoming_millis <= now - MAX_AGE_MILLIS {
                refuse(&format!(
                    "HMAC invalid incoming timestamp {incoming_millis} for remote {remote_id}"
                ));
                return Ok(());
            }
            let replay_key = format!(
                "{remote_id}:{}:{}",
                timestamp.unwrap_or_default(),
                incoming.unwrap_or_default()
            );
            if !first_use(&replay_key)? {
                refuse(&format!("HMAC replay for remote {remote_id}"));
                return Ok(());
            }
            spent_key = Some(replay_key);
            if !peer_login(remote_id, Verifier::Configured)? {
                return Ok(());
            }
        }
        // A secret token the provider sends back as a query parameter of the webhook URL it was given (Shippo's
        // self-generated `?token=`), compared in constant time with the remote's sharedSecret; authHeaderName names the
        // parameter (`token` when empty). No signature over the body and no replay window: the receive service keeps
        // each provider event once.
        "SmatUrlToken" => {
            let secret = receive_secret(&remote, remote_id);
            if secret.is_empty() {
                tracing::error!("System message receive URL token for remote {remote_id} needs a sharedSecret");
                refuse(&format!("remote system {remote_id} auth configuration not valid"));
                return Ok(());
            }
            let name = Some(field(&remote, "authHeaderName"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "token".to_string());
            if !url_token_matches(&request.query, &name, &secret) {
                peer_refused(
                    remote_id,
                    &format!("URL token verify failed for remote system {remote_id}"),
                );
                return Ok(());
            }
            if !peer_login(remote_id, Verifier::Configured)? {
                return Ok(());
            }
        }
        // An explicit unauthenticated remote, with the same anonymous login as the HMAC paths, through the sign-in
        // core: its row says it takes no credential, and it delivers only the one type it names (checked above).
        "SmatNone" => {
            if !peer_login(remote_id, Verifier::ConfiguredNone)? {
                return Ok(());
            }
        }
        other => {
            tracing::error!("Got system message for remote {remote_id} with unsupported messageAuthEnumId {other}");
            refuse(&format!("remote system {remote_id} auth configuration not valid"));
            return Ok(());
        }
    }

    // Authorization is disabled for the call since the check above already ran when it applies.
    let mut parameters = BTreeMap::new();
    parameters.insert("systemMessageTypeId".to_string(), Value::string(type_id));
    parameters.insert("systemMessageRemoteId".to_string(), Value::string(remote_id));
    if let Some(id) = remote_message_id {
        parameters.insert("remoteMessageId".to_string(), Value::string(id));
    }
    parameters.insert("messageText".to_string(), Value::string(text));
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let result = sync_with(RECEIVE, &parameters, &options);
    if has_error() || result.is_err() {
        if let Some(key) = &spent_key {
            give_back(key);
        }
    }
    if has_error() {
        let errors = ExecutionContext::with_current(|ctx| ctx.message().errors().join("\n")).unwrap_or_default();
        let id = web::log_error_id(&format!(
            "System message type {type_id} remote {remote_id} not received: {errors}"
        ));
        web::send_json_error(500, &format!("Error receiving message, id {id}"));
        return Ok(());
    }
    let ids = match result?.remove("systemMessageIdList") {
        Some(Value::List(ids)) => ids,
        _ => Vec::new(),
    };
    let mut reply = IndexMap::default();
    reply.insert("systemMessageIdList".to_string(), Value::List(ids));
    web::send_json_response(Value::Map(reply));
    Ok(())
}

fn find_one(facade: &EntityFacade, entity: &str, field: &str, value: &str) -> Result<Option<EntityValue>, LibError> {
    if value.is_empty() {
        return Ok(None);
    }
    facade
        .find(entity)?
        .disable_authz()
        .eq(field, Value::string(value))
        .one()
}

fn field(row: &EntityValue, name: &str) -> String {
    text_of(row.get(name))
}

/// The remote's secret `name` for sending `message_id`; `None`, with an error for the message, when it could not be
/// decrypted.
fn send_secret(remote: &EntityValue, name: &str, message_id: &str) -> Option<String> {
    remote
        .secret_text(name)
        .map(Option::unwrap_or_default)
        .map_err(|err| add_error(format!("System message {message_id} is not sent: {err}")))
        .ok()
}

/// The remote's shared secret, which what it sends is checked with; empty, as with none set, when it could not be
/// decrypted (logged): nothing passes a check against it.
fn receive_secret(remote: &EntityValue, remote_id: &str) -> String {
    remote
        .secret_text("sharedSecret")
        .unwrap_or_else(|err| {
            tracing::error!("System message receive for remote {remote_id}: {err}");
            None
        })
        .unwrap_or_default()
}

/// The remote's HMAC header name and shared secret. Both are required: anyone can sign with an empty secret.
fn hmac_settings(remote: &EntityValue, remote_id: &str) -> Option<(String, String)> {
    let header_name = field(remote, "authHeaderName");
    let secret = receive_secret(remote, remote_id);
    if header_name.is_empty() || secret.is_empty() {
        tracing::error!("System message receive HMAC for remote {remote_id} needs authHeaderName and sharedSecret");
        return None;
    }
    Some((header_name, secret))
}

fn hmac_bytes(secret: &str, message: &str) -> Vec<u8> {
    match HmacSha256::new_from_slice(secret.as_bytes()) {
        Ok(mut mac) => {
            mac.update(message.as_bytes());
            mac.finalize().into_bytes().to_vec()
        }
        // HMAC takes a key of any length, so this is not reached, and an empty signature matches nothing.
        Err(_) => Vec::new(),
    }
}

/// Standard Base64 of HMAC-SHA256(`secret`, `message`): System Message `SmatHmacSha256`.
pub fn hmac_base64(secret: &str, message: &str) -> String {
    STANDARD.encode(hmac_bytes(secret, message))
}

fn hmac_hex(secret: &str, message: &str) -> String {
    hex_encode(&hmac_bytes(secret, message))
}

/// Lower-case hex HMAC-SHA512(`secret`, `message`): System Message `SmatHmacSha512`, the secret's text as the key.
pub fn hmac_sha512_hex(secret: &str, message: &str) -> String {
    match HmacSha512::new_from_slice(secret.as_bytes()) {
        Ok(mut mac) => {
            mac.update(message.as_bytes());
            hex_encode(&mac.finalize().into_bytes())
        }
        // As hmac_bytes: not reached, and an empty signature matches nothing.
        Err(_) => String::new(),
    }
}

/// Whether a `SmatHmacSha512` header (`<hex>` or `<algorithm>=<hex>`, in either case) signs `body`.
fn sha512_hex_matches(header: &str, secret: &str, body: &str) -> bool {
    let incoming = header.rsplit_once('=').map_or(header, |(_, hex)| hex).trim();
    let expected = hmac_sha512_hex(secret, body);
    !expected.is_empty() && same_text(&incoming.to_ascii_lowercase(), &expected)
}

/// The Stripe-style `t=<epochSeconds>,v1=<hex>` header of `SmatHmacSha256Timestamp`.
pub fn timestamp_header(secret: &str, message: &str, epoch_seconds: i64) -> String {
    format!(
        "t={epoch_seconds},v1={}",
        hmac_hex(secret, &format!("{epoch_seconds}.{message}"))
    )
}

fn timestamp_parts(header: &str) -> (Option<String>, Option<String>) {
    let mut timestamp = None;
    let mut signature = None;
    for item in header.split(',') {
        let mut parts = item.split('=');
        let key = parts.next().unwrap_or("").trim();
        let value = parts.next().map(|value| value.trim().to_string());
        match key {
            "t" => timestamp = value,
            "v1" => signature = value,
            _ => {}
        }
    }
    (timestamp, signature)
}

/// Whether the query has exactly one parameter `name`, equal to `secret` (`SmatUrlToken`); a repeated parameter is
/// refused, so a second value cannot be slipped in beside the right one.
fn url_token_matches(query: &[(String, String)], name: &str, secret: &str) -> bool {
    let mut values = query
        .iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.as_str());
    match (values.next(), values.next()) {
        (Some(given), None) => !given.is_empty() && same_text(given, secret),
        _ => false,
    }
}

/// Compare without stopping at the first difference, so the time does not show how much of a signature matched.
fn same_text(left: &str, right: &str) -> bool {
    moqui_lib::codec::constant_time_eq(left.as_bytes(), right.as_bytes())
}

/// True the first time `key` is seen on any cluster member within twice the timestamp window: a timestamp up to
/// [`MAX_AGE_MILLIS`] old is taken, so the key is held past it. The keys are a table's, one insert taking each, so a
/// captured message passes once in all, not once on each member (`service::replay_store`, SEC-DAT-90).
fn first_use(key: &str) -> Result<bool, Error> {
    Ok(crate::service::replay_store::take(key, 2 * MAX_AGE_MILLIS)? == crate::service::replay_store::Taken::New)
}

/// Forget a replay key whose message was not kept, so its retry goes through; a failure to forget is logged, and the
/// retry is then refused as a replay until the key expires.
fn give_back(key: &str) {
    crate::service::replay_store::finish(key, false);
}

#[cfg(test)]
pub(super) fn sha512_hex_matches_for_test(header: &str, secret: &str, body: &str) -> bool {
    sha512_hex_matches(header, secret, body)
}

#[cfg(test)]
pub(super) fn hmac_base64_for_test(secret: &str, message: &str) -> String {
    hmac_base64(secret, message)
}
