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

//! The bridge layer's web side (plans/archive/Comms-Framework.md §4.3 "Webhooks", C4-SMS): what the host's `/channels/` routes
//! call, and the files that go with a network's messages.
//!
//! - [`webhook`]: a request to `/channels/{chatBridgeId}/webhook`, handed to the bridge's adapter
//!   ([`super::ChatBridgeAdapter::webhook`]) with its raw body, which the adapter checks (a signature over the bytes, a replay
//!   window) before it parses anything. An unknown bridge, or one whose adapter this build lacks, answers as a request
//!   with no signature does (401, [`WebhookResponse::not_signed`]); a disabled one checks the signature first
//!   ([`super::ChatBridgeAdapter::verify_webhook`]) and answers its network 503, so the network tries again once it is
//!   enabled, and anyone else as an unknown bridge: no bridge id can be told from another by its answers.
//! - [`replay_take`] and [`replay_finish`]: the webhooks' replay keys, in the `moqui.security.SignatureReplay` table
//!   the system-message HMAC check uses too (`service::replay_store`, SEC-DAT-90), so a copy of a request is caught on
//!   every cluster member; the `moqui.security.hmac.replay` cache's live time only bounds the window
//!   ([`replay_window_ms`]) and how long a key is held.
//! - [`media_url`] and [`media`]: a file of a message that goes out by address (MMS), at
//!   `/channels/{chatBridgeId}/media/{token}` under `channels@public-url`. The token names the `ChatAttachment` and an
//!   expiry, signed with HMAC-SHA-256 under `channels@media-key`; only a file of a message delivered to that bridge is
//!   served, and none without the key or the public URL.
//! - `store#BridgeMedia`: a file a network's message names, fetched by its adapter ([`super::ChatBridgeAdapter::fetch_media`])
//!   within a size bound and kept as a `ChatAttachment` of the room with no uploader, for `ingest#Event` to send with the
//!   message.
//! - `send#BridgeDirect`: one message straight to an adapter, outside any room (a sign-in code by SMS): no delivery row,
//!   no retry; the caller has checked it.
//!
//! On an edge node (`moqui_conf__instance__node_role=front_edge`) [`webhook`] and [`media`] are the edge node's own (`chat_bridge_edge.rs`): a
//! webhook is checked with the local node's replicated bridge and queued, and a file is one the local node put there.

use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;

use base64::Engine;
use hmac::{KeyInit, Mac};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use super::{
    adapter_of, bridge_info, current_factory, now_millis, param, stamp, text_of, DeliveryKind, DeliveryOutcome,
    DeliveryRequest, BRIDGE, DELIVERY,
};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::resource::malware;

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, store_bridge_media)?;
    rust_service!(map, send_bridge_direct)?;
    Ok(())
}

/// The base URL the network reaches this server at, for the files of messages that go out by address.
const PUBLIC_URL_PROPERTY: &str = "channels@public-url";
/// The key a file's address is signed with (generated when unset).
const MEDIA_KEY_PROPERTY: &str = "channels@media-key";
/// How long a file's address works, in minutes.
const MEDIA_MINUTES_PROPERTY: &str = "channels@media-minutes";
/// The largest file `store#BridgeMedia` takes when the caller names no bound.
const DEFAULT_MEDIA_BYTES: u64 = 5 * 1024 * 1024;
/// The file types kept as they are; any other is kept as `application/octet-stream`, so a file from a network is never
/// served as a page or a script.
const SAFE_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/heic",
    "image/heif",
    "audio/",
    "video/",
    "text/vcard",
    "text/x-vcard",
    "text/plain",
    "application/pdf",
];

// ---- the webhook ----

/// The shared-map key that names the bridge whose webhook the current context is working (`ingest#Event`
/// `transportVerified` checks it).
pub const WEBHOOK_MARK: &str = "_chatBridgeWebhook";

/// A request to a bridge's webhook route.
#[derive(Clone, Debug, Default)]
pub struct WebhookRequest {
    pub method: String,
    /// The request's path and query as received (`/channels/{chatBridgeId}/webhook?...`), for a network that signs the
    /// URL it posted to ([`webhook_public_url`]).
    pub url: String,
    /// Header names in lower case; a repeated header joined with `, `.
    pub headers: Vec<(String, String)>,
    /// The raw body, as the network signed it.
    pub body: Vec<u8>,
    pub client_ip: String,
    /// The time the request is checked at (a test's clock).
    pub now_millis: i64,
}

impl WebhookRequest {
    /// A header's value, by its lower-case name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    /// Whether the secret a network posted in the URL's query as `parameter` is `secret` (in constant time); for a
    /// request an edge node queued, whose URL keeps no secret, whether its [`QUERY_DIGEST_HEADER`] is the secret's
    /// SHA-256. That header is honoured only on a queued request: [`webhook`] drops it from a request that came here.
    pub fn secret_matches(&self, parameter: &str, secret: &str) -> bool {
        if secret.is_empty() {
            return false;
        }
        if let Some(given) = self.query(parameter) {
            return moqui_lib::codec::constant_time_eq(given.as_bytes(), secret.as_bytes());
        }
        let Some(digest) = self.header(QUERY_DIGEST_HEADER) else {
            return false;
        };
        let expected = moqui_lib::codec::hex_encode(&<sha2::Sha256 as sha2::Digest>::digest(secret.as_bytes()));
        moqui_lib::codec::constant_time_eq(digest.trim().as_bytes(), expected.as_bytes())
    }

    /// A query parameter's first value of the URL it came to, decoded ([`crate::web::form_pairs`]).
    pub fn query(&self, name: &str) -> Option<String> {
        let (_, query) = self.url.split_once('?')?;
        let query = query.split('#').next().unwrap_or_default();
        crate::web::form_pairs(query)
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

/// The header an edge node's queued webhook carries in place of a secret its network posted in the URL's query
/// ([`super::WebhookVerification::CoreQuery`]): the secret's SHA-256 in hex, so the queue and the refused webhooks never
/// keep the secret itself ([`WebhookRequest::secret_matches`]).
pub const QUERY_DIGEST_HEADER: &str = "x-moqui-query-secret-sha256";

/// What the route answers. `auth_failure` counts the request for the host's web protection, as a refused login does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub auth_failure: bool,
}

impl WebhookResponse {
    pub fn text(status: u16, text: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8".to_string(),
            body: text.as_bytes().to_vec(),
            auth_failure: false,
        }
    }

    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        Self {
            status,
            content_type: "application/json".to_string(),
            body: value.to_string().into_bytes(),
            auth_failure: false,
        }
    }

    /// A refused signature or credential.
    pub fn refused(status: u16, text: &str) -> Self {
        Self {
            auth_failure: true,
            ..Self::text(status, text)
        }
    }

    /// The one answer to a request whose signature is missing, out of its window or wrong, and to any request to an
    /// unknown bridge, one whose adapter this build lacks, or a disabled one (before its network's signature): 401,
    /// counted by web protection.
    pub fn not_signed() -> Self {
        Self::refused(401, "not signed")
    }
}

// ---- the replay cache ----

/// The distributed cache the system-message HMAC check keeps its signatures in; a webhook's go there too.
const REPLAY_CACHE: &str = "moqui.security.hmac.replay";

/// What the replay cache knows of a webhook's signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// Not seen in the window: it is now held for this request.
    New,
    /// Taken by another request (on any node) that is still being worked.
    Working,
    /// Its request was worked.
    Done,
}

fn replay_cache() -> Result<moqui_lib::cache::MCache<String, Value>, String> {
    crate::context::ExecutionContext::with_current(|ec| ec.factory().cache().get(REPLAY_CACHE))
        .ok_or("no execution context is entered")?
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("cache {REPLAY_CACHE} is not configured"))
}

fn replay_key(bridge_id: &str, signature: &str) -> String {
    format!("chatBridge:{bridge_id}:{}", signature.trim())
}

/// The replay window a webhook can have, either side of now: `wanted_ms`, or half the time the replay cache holds an
/// entry (its live or idle time, the shorter) when that is less. A timestamp up to the window ahead of now is taken
/// until the window past it, so a signature must be held for twice the window from when it is first seen.
pub fn replay_window_ms(wanted_ms: i64) -> i64 {
    match replay_cache() {
        Ok(cache) => {
            let info = cache.info();
            window_within(wanted_ms, info.expire_live_ms, info.expire_idle_ms)
        }
        Err(_) => wanted_ms,
    }
}

/// [`replay_window_ms`] for a cache that holds an entry `live_ms` from when it is made and `idle_ms` from when it is
/// last read (0: no limit).
pub(super) fn window_within(wanted_ms: i64, live_ms: i64, idle_ms: i64) -> i64 {
    match [live_ms, idle_ms].into_iter().filter(|ms| *ms > 0).min() {
        Some(held) => wanted_ms.min(held / 2),
        None => wanted_ms,
    }
}

/// Whether `signature` was taken on bridge `bridge_id` within the cache's live time; when not, it is held from now
/// (one atomic check and store, so two copies at once are not both worked).
///
/// # Errors
///
/// Returns why the cache could not be read (strict: the caller refuses the request).
pub fn replay_take(bridge_id: &str, signature: &str) -> Result<Replay, String> {
    // held as long as the replay cache would hold it, which bounds the window (replay_window_ms); the keys are a
    // table's, so a webhook sent again to another cluster member is a replay there too (SEC-DAT-90)
    let held = replay_cache()?.info().expire_live_ms;
    let held = if held > 0 { held } else { 600_000 };
    let taken = crate::service::replay_store::take(&replay_key(bridge_id, signature), held)
        .map_err(|error| error.to_string())?;
    Ok(match taken {
        crate::service::replay_store::Taken::New => Replay::New,
        crate::service::replay_store::Taken::Working => Replay::Working,
        crate::service::replay_store::Taken::Done => Replay::Done,
    })
}

/// The request of `signature` was worked (`true`: kept as done) or not (`false`: let go, so the network's retry goes
/// through). A failure is logged.
pub fn replay_finish(bridge_id: &str, signature: &str, worked: bool) {
    crate::service::replay_store::finish(&replay_key(bridge_id, signature), worked);
}

/// A file fetched from a network.
#[derive(Clone, Debug, Default)]
pub struct FetchedMedia {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
}

/// A request to `/channels/{chatBridgeId}/webhook`, in the current context (the host's request worker): the bridge's
/// adapter answers it. See the module notes.
pub fn webhook(factory: &ExecutionContextFactory, bridge_id: &str, request: &WebhookRequest) -> WebhookResponse {
    let request = &*without_digest(request);
    let Some(facade) = factory.entity() else {
        return WebhookResponse::text(503, "the server is starting");
    };
    let (row, info, adapter) = match taker(factory, &facade, bridge_id, request) {
        Taker::Own(row, info, adapter) => (row, info, adapter),
        Taker::Paired(node, fields) => {
            return super::edge::paired_webhook(factory, &facade, bridge_id, request, &node, &fields)
        }
        Taker::Nobody(answer) => return answer,
    };
    if super::is_stopped(factory, &facade, &row) {
        return refused_by(adapter.as_ref(), &info, request)
            .unwrap_or_else(|| WebhookResponse::text(503, "the bridge is disabled"));
    }
    let answer = marked(bridge_id, || {
        std::panic::catch_unwind(AssertUnwindSafe(|| adapter.webhook(&info, request)))
    });
    match answer {
        Ok(response) => response,
        Err(_) => {
            tracing::error!(
                "the chat bridge adapter {} failed on a webhook of {bridge_id}",
                adapter.name()
            );
            WebhookResponse::text(500, "the request failed")
        }
    }
}

/// The signature step of [`webhook`] alone, in the current context: the answer to a request that is not the network's,
/// none for one that goes on to [`webhook`], which checks it again. The host asks it before a request takes one of its
/// bridge's places. A request whose signature only a paired node checks goes on: an edge node bounds those by their own
/// rates.
pub fn webhook_refused(
    factory: &ExecutionContextFactory,
    bridge_id: &str,
    request: &WebhookRequest,
) -> Option<WebhookResponse> {
    let request = &*without_digest(request);
    let Some(facade) = factory.entity() else {
        return Some(WebhookResponse::text(503, "the server is starting"));
    };
    match taker(factory, &facade, bridge_id, request) {
        Taker::Own(_, info, adapter) => refused_by(adapter.as_ref(), &info, request),
        Taker::Paired(node, fields) => {
            super::edge::paired_refused(factory, &facade, bridge_id, request, &node, &fields)
        }
        Taker::Nobody(answer) => Some(answer),
    }
}

/// `request` with no digest of its query's secret, which is the edge queue's alone: never taken from the network's
/// request.
fn without_digest(request: &WebhookRequest) -> std::borrow::Cow<'_, WebhookRequest> {
    if request.header(QUERY_DIGEST_HEADER).is_none() {
        return std::borrow::Cow::Borrowed(request);
    }
    std::borrow::Cow::Owned(WebhookRequest {
        headers: request
            .headers
            .iter()
            .filter(|(name, _)| name != QUERY_DIGEST_HEADER)
            .cloned()
            .collect(),
        ..request.clone()
    })
}

/// The adapter's refusal of a request that is not its network's.
fn refused_by(
    adapter: &dyn super::ChatBridgeAdapter,
    info: &super::BridgeInfo,
    request: &WebhookRequest,
) -> Option<WebhookResponse> {
    std::panic::catch_unwind(AssertUnwindSafe(|| adapter.verify_webhook(info, request)))
        .unwrap_or_else(|_| Some(WebhookResponse::not_signed()))
}

/// Who takes a bridge's webhook.
enum Taker {
    /// This server's own bridge.
    Own(
        Box<crate::entity::EntityValue>,
        super::BridgeInfo,
        std::sync::Arc<dyn super::ChatBridgeAdapter>,
    ),
    /// A paired node's, by its replicated copy.
    Paired(String, serde_json::Value),
    /// Nobody: the answer.
    Nobody(WebhookResponse),
}

fn taker(factory: &ExecutionContextFactory, facade: &EntityFacade, bridge_id: &str, request: &WebhookRequest) -> Taker {
    let settings = crate::edge::settings(factory);
    // an edge node checks the signature with its local node's replicated bridge and queues the request for it
    if settings.edge_node() {
        return match super::edge::paired_bridge(facade, bridge_id, request) {
            Ok((node, fields)) => Taker::Paired(node, fields),
            Err(answer) => Taker::Nobody(answer),
        };
    }
    let row = facade
        .find(BRIDGE)
        .and_then(|find| find.eq("chatBridgeId", Value::string(bridge_id)).disable_authz().one());
    let row = match row {
        Ok(row) => row,
        Err(error) => {
            tracing::error!("chat bridge {bridge_id}: its webhook could not read the bridge: {error}");
            return Taker::Nobody(WebhookResponse::text(500, "the bridge could not be read"));
        }
    };
    // an all-in-one node (plans/archive/Edge-Node.md §10): the server's own bridge, else a paired node's copy, never both
    if settings.all_in_one() {
        match super::edge::bridge_owner(facade, bridge_id, row.is_some(), request) {
            Ok(super::edge::BridgeOwner::Paired(node, fields)) => return Taker::Paired(node, fields),
            Ok(super::edge::BridgeOwner::Both(node)) => {
                return Taker::Nobody(super::edge::both_refused(bridge_id, &node))
            }
            Ok(_) => {}
            Err(error) => {
                tracing::error!(
                    "chat bridge {bridge_id}: its webhook could not read the paired nodes' bridges: {error}"
                );
                return Taker::Nobody(WebhookResponse::text(503, "try again later"));
            }
        }
    }
    // an unknown bridge, one with no adapter here, and a disabled one before its network's signature all answer as an
    // unsigned request does, so bridge ids cannot be probed
    let Some(row) = row else {
        return Taker::Nobody(WebhookResponse::not_signed());
    };
    let info = bridge_info(&row);
    match adapter_of(factory, facade, &info) {
        Some(adapter) => Taker::Own(Box::new(row), info, adapter),
        None => Taker::Nobody(WebhookResponse::not_signed()),
    }
}

/// Run `work` with the current context marked as working bridge `bridge_id`'s webhook: what `ingest#Event`
/// `transportVerified` asks for, so only a batch of that bridge goes in without a token (a parameter alone, from any
/// caller, is refused). The mark is taken off after.
pub(super) fn marked<T>(bridge_id: &str, work: impl FnOnce() -> T) -> T {
    let marked = crate::context::ExecutionContext::with_current(|ec| {
        ec.shared_map()
            .insert(WEBHOOK_MARK.to_string(), Value::string(bridge_id));
    })
    .is_some();
    let answer = work();
    if marked {
        let _ = crate::context::ExecutionContext::with_current(|ec| ec.shared_map().shift_remove(WEBHOOK_MARK));
    }
    answer
}

// ---- the files of messages that go out ----

/// A file served at `/channels/{chatBridgeId}/media/{token}`.
#[derive(Clone, Debug)]
pub struct MediaFile {
    pub content_type: String,
    pub file_name: String,
    pub bytes: Vec<u8>,
}

/// The keys file addresses are signed and checked with: the keyring's `channels-media` purpose, each version a key of
/// its own, so a rotation leaves the addresses of the version before working for their life (plans/archive/Sealed-Secrets.md
/// §3.11); with no keyring (no seal) `channels@media-key`, as before. None when neither gives one.
pub(super) fn media_keys() -> Option<crate::seal::keyring::SigningKeys> {
    crate::seal::keyring::signing_keys(crate::seal::keyring::CHANNELS_MEDIA, "channels-media", || {
        crate::context::conf_env::secret_set(MEDIA_KEY_PROPERTY)
            .map(|key| zeroize::Zeroizing::new(key.as_bytes().to_vec()))
            .ok_or_else(|| crate::context::Error::new("channels@media-key is not set"))
    })
    .map_err(|err| tracing::debug!(error = %err, "no key for the chat bridges' file addresses"))
    .ok()
}

fn media_signature(key: &[u8], bridge_id: &str, attachment_id: &str, expiry: i64) -> Option<Vec<u8>> {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).ok()?;
    mac.update(format!("{bridge_id}|{attachment_id}|{expiry}").as_bytes());
    Some(mac.finalize().into_bytes().to_vec())
}

/// The address a network fetches file `attachment_id` of a message to bridge `bridge_id` at, good for
/// `channels@media-minutes` from `now`; none without `channels@public-url` or `channels@media-key`.
pub fn media_url(bridge_id: &str, attachment_id: &str, now: i64) -> Option<String> {
    let base = public_base()?;
    let keys = media_keys()?;
    let expiry = now + media_minutes() * 60_000;
    let signature = media_signature(keys.signing_key(), bridge_id, attachment_id, expiry)?;
    let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signature);
    Some(format!(
        "{base}/channels/{bridge_id}/media/{attachment_id}.{expiry}.{signature}"
    ))
}

/// The public URL a network posted `request` to, as it signed it (Twilio signs the exact URL with its query): the
/// bridge's `webhookUrl` (its `configJson`) when set, used as it is, else `channels@public-url` and the request's path
/// and query as received. Behind a proxy or an edge node the address the server sees is not the one the network used;
/// `channels@public-url` names the public one (on a paired local node, the edge node's), and `webhookUrl` covers a
/// bridge whose URL is another. None when neither is set.
pub fn webhook_public_url(bridge: &super::BridgeInfo, request: &WebhookRequest) -> Option<String> {
    let configured = bridge.config.get("webhookUrl").and_then(serde_json::Value::as_str);
    public_url_of(configured, public_base().as_deref(), &request.url)
}

/// [`webhook_public_url`] from its parts: the configured URL, else the base (no trailing `/`) and the path and query.
pub(super) fn public_url_of(configured: Option<&str>, base: Option<&str>, path_and_query: &str) -> Option<String> {
    if let Some(configured) = configured.map(str::trim).filter(|url| !url.is_empty()) {
        return Some(configured.to_string());
    }
    let base = base?;
    let path = if path_and_query.starts_with('/') {
        path_and_query.to_string()
    } else {
        format!("/{path_and_query}")
    };
    Some(format!("{base}{path}"))
}

/// `channels@public-url` with no trailing `/`, when it is an http or https address.
pub(super) fn public_base() -> Option<String> {
    let base = crate::context::conf_env::setting(PUBLIC_URL_PROPERTY);
    let base = base.trim().trim_end_matches('/');
    (base.starts_with("https://") || base.starts_with("http://")).then(|| base.to_string())
}

/// How long a file's address works, in minutes: `channels@media-minutes` (60), from 1 minute to 7 days.
pub(super) fn media_minutes() -> i64 {
    crate::context::conf_env::setting(MEDIA_MINUTES_PROPERTY)
        .trim()
        .parse::<i64>()
        .unwrap_or(60)
        .clamp(1, 7 * 24 * 60)
}

/// Whether `token` (`attachment.expiry.signature`) is a file address of bridge `bridge_id` that still works at `now`;
/// the attachment id when it is.
pub fn media_token_valid(bridge_id: &str, token: &str, now: i64) -> Option<String> {
    let mut parts = token.splitn(3, '.');
    let (attachment, expiry, signature) = (parts.next()?, parts.next()?, parts.next()?);
    if attachment.is_empty()
        || attachment.len() > 64
        || !attachment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return None;
    }
    let expiry: i64 = expiry.parse().ok()?;
    if expiry < now {
        return None;
    }
    let given = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(signature)
        .ok()?;
    let keys = media_keys()?;
    let signed = keys.verifying().any(|(_, key)| {
        hmac::Hmac::<sha2::Sha256>::new_from_slice(key).is_ok_and(|mut mac| {
            mac.update(format!("{bridge_id}|{attachment}|{expiry}").as_bytes());
            mac.verify_slice(&given).is_ok()
        })
    });
    signed.then(|| attachment.to_string())
}

/// The file a token names, in the current context: only a file of a message with a delivery to that bridge, while the
/// token works.
pub fn media(factory: &ExecutionContextFactory, bridge_id: &str, token: &str, now: i64) -> Option<MediaFile> {
    media_at(factory, None, bridge_id, token, now)
}

/// [`media`] for a request to host name `host` (its `Host`): on a node that takes links, a pairing's host name serves
/// only that pairing's files (plans/archive/Edge-Node2.md §4.1).
pub fn media_at(
    factory: &ExecutionContextFactory,
    host: Option<&str>,
    bridge_id: &str,
    token: &str,
    now: i64,
) -> Option<MediaFile> {
    match media_answer(factory, host, bridge_id, token, now) {
        MediaAnswer::File(file) => Some(file),
        MediaAnswer::HeldByBoth(_) | MediaAnswer::NotFound => None,
    }
}

/// What the media route answers: the file, a refusal of a bridge both sides of an all-in-one node have (409), or not
/// found, which also stands for a token that does not check out, so bridge ids cannot be probed.
#[derive(Debug)]
pub enum MediaAnswer {
    File(MediaFile),
    /// The bridge is the server's own and a paired node's too: the text to answer with.
    HeldByBoth(String),
    NotFound,
}

/// [`media_at`] with the all-in-one node's refusal: a bridge held by the server and a paired node is refused once a
/// token checks out on either side, as its webhook is (plans/archive/Edge-Node.md §10).
pub fn media_answer(
    factory: &ExecutionContextFactory,
    host: Option<&str>,
    bridge_id: &str,
    token: &str,
    now: i64,
) -> MediaAnswer {
    let settings = crate::edge::settings(factory);
    // an edge node serves the files its local node put there (chatMedia), by their own tokens
    if settings.edge_node() {
        return super::edge::media(factory, host, bridge_id, token, now)
            .map_or(MediaAnswer::NotFound, MediaAnswer::File);
    }
    // an all-in-one node (plans/archive/Edge-Node.md §10): a token of the server's own first, else a paired node's file
    let mut file = own_media(factory, bridge_id, token, now);
    if settings.all_in_one() {
        if file.is_none() {
            file = super::edge::media(factory, host, bridge_id, token, now);
        }
        if file.is_some() {
            let held = factory
                .entity()
                .map(|facade| super::edge::media_held_by_both(&facade, host, bridge_id));
            match held {
                Some(Ok(Some(_))) => {
                    return MediaAnswer::HeldByBoth(format!(
                        "chat bridge {bridge_id} is held by both the server and a paired node"
                    ))
                }
                Some(Ok(None)) => {}
                Some(Err(error)) => {
                    tracing::warn!("chat bridge {bridge_id}: whether a paired node also has it was not read: {error}");
                    return MediaAnswer::NotFound;
                }
                None => return MediaAnswer::NotFound,
            }
        }
    }
    file.map_or(MediaAnswer::NotFound, MediaAnswer::File)
}

/// [`media`] of the server's own messages.
fn own_media(factory: &ExecutionContextFactory, bridge_id: &str, token: &str, now: i64) -> Option<MediaFile> {
    let attachment_id = media_token_valid(bridge_id, token, now)?;
    delivery_file(factory, bridge_id, &attachment_id)
}

/// File `attachment_id` of a message that goes to bridge `bridge_id`, read for an adapter that uploads it to its
/// network (GroupMe's image service) rather than give an address: only a file of a message with a delivery to that
/// bridge. None when it is not one, or cannot be read.
pub fn delivery_file(factory: &ExecutionContextFactory, bridge_id: &str, attachment_id: &str) -> Option<MediaFile> {
    let facade = factory.entity()?;
    let row = facade
        .find("moqui.chat.ChatAttachment")
        .and_then(|find| {
            find.eq("chatAttachmentId", Value::string(attachment_id))
                .disable_authz()
                .one()
        })
        .ok()
        .flatten()?;
    let room = text_of(&row, "chatRoomId")?;
    let seq = super::int_of(&row, "eventSeq")?;
    let delivered = facade
        .find(DELIVERY)
        .and_then(|find| {
            find.eq("chatRoomId", Value::string(&room))
                .eq("eventSeq", Value::I64(seq))
                .eq("chatBridgeId", Value::string(bridge_id))
                .disable_authz()
                .count()
        })
        .unwrap_or(0);
    if delivered == 0 {
        return None;
    }
    let location = text_of(&row, "location")?;
    let bytes = match factory.resource().location_bytes(&location) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(error) => {
            tracing::warn!("chat file {attachment_id} ({location}) could not be read for bridge {bridge_id}: {error}");
            return None;
        }
    };
    Some(MediaFile {
        content_type: safe_type(text_of(&row, "contentType").as_deref()),
        file_name: text_of(&row, "fileName").unwrap_or_else(|| "file".to_string()),
        bytes,
    })
}

// ---- store#BridgeMedia ----

/// A content type as it is kept: one of [`SAFE_TYPES`], else `application/octet-stream`.
pub(super) fn safe_type(given: Option<&str>) -> String {
    let base = given
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let safe = !base.is_empty()
        && base.len() <= 100
        && base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/.+-_".contains(&byte))
        && SAFE_TYPES.iter().any(|known| {
            if known.ends_with('/') {
                base.starts_with(known) && base.len() > known.len()
            } else {
                base == *known
            }
        });
    if safe {
        base
    } else {
        "application/octet-stream".to_string()
    }
}

/// A file name to keep: the last part of what was given, with no control characters, at most 120 characters; else
/// `file` with the type's extension.
fn safe_name(given: Option<&str>, content_type: &str) -> String {
    let name: String = given
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let name = name.trim();
    if !name.is_empty() && name != "." && name != ".." {
        let start = name.chars().count().saturating_sub(120);
        return name.chars().skip(start).collect();
    }
    let extension = match content_type {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/bmp" => ".bmp",
        "image/heic" => ".heic",
        "image/heif" => ".heif",
        "application/pdf" => ".pdf",
        "text/vcard" | "text/x-vcard" => ".vcf",
        "text/plain" => ".txt",
        _ => "",
    };
    format!("file{extension}")
}

/// `channels@inbound-media-bytes-per-day`: 0 for no limit.
fn day_quota() -> u64 {
    crate::context::conf_env::setting("channels@inbound-media-bytes-per-day")
        .trim()
        .parse::<u64>()
        .unwrap_or(0)
}

/// Bridge `bridge_id`'s inbound file bytes today, read with no lock so the fetch holds none.
fn media_day_bytes(facade: &EntityFacade, bridge_id: &str) -> Result<u64, LibError> {
    let bucket =
        crate::service::bucket::Bucket::new("BridgeMedia", bridge_id, now_millis(), crate::service::bucket::DAY)?;
    Ok(u64::try_from(bucket.count(facade)?).unwrap_or_default())
}

/// What bridge `bridge_id`'s files may still take today under `channels@inbound-media-bytes-per-day`: none when that
/// is not set (no limit). For what is made of a bridge's file later (moqui-host's chat media: a poster, a playable
/// variant), counted as its rendition is.
///
/// # Errors
///
/// The day's row not read.
pub fn bridge_media_left(facade: &EntityFacade, bridge_id: &str) -> Result<Option<u64>, LibError> {
    let day_quota = day_quota();
    if day_quota == 0 {
        return Ok(None);
    }
    Ok(Some(day_quota.saturating_sub(media_day_bytes(facade, bridge_id)?)))
}

/// Add the derived file's size after the file is made, in a short transaction of its own.
pub fn count_media_day(facade: &EntityFacade, bridge_id: &str, size: i64) {
    if let Err(error) = adjust_media(facade, bridge_id, now_millis(), size, None) {
        tracing::error!("chat bridge {bridge_id}: its file bytes of today were not counted: {error}");
    }
}

fn adjust_media(
    facade: &EntityFacade,
    bridge_id: &str,
    when: i64,
    size: i64,
    limit: Option<i64>,
) -> Result<bool, LibError> {
    use crate::service::bucket::{Bucket, DAY, ENTITY};
    super::force_new(facade, ENTITY, || {
        Ok(Bucket::new("BridgeMedia", bridge_id, when, DAY)?
            .adjust(facade, size, limit)?
            .is_some())
    })
}

/// `store#BridgeMedia`: fetch the file at `url` of a message from bridge `chatBridgeId` (its adapter's
/// [`fetch_media`](super::ChatBridgeAdapter::fetch_media), at most `maxBytes`) and keep it as a `ChatAttachment` of room
/// `chatRoomId` with no uploader and no event yet, at `chat@attachment-root`/(room)/(attachment)/(name). The fetch is made
/// outside a transaction (the service has none), and what it brought kept in one of its own. Out: chatAttachmentId,
/// fileName, contentType, fileSize; or `error` (and no chatAttachmentId) when the file cannot be fetched or the malware
/// scan refuses it, which is not an error of the call, so the message goes on without it.
fn store_bridge_media(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let room = param(parameters, "chatRoomId").unwrap_or_default();
    let url = param(parameters, "url").unwrap_or_default();
    if bridge_id.is_empty() || room.is_empty() || url.is_empty() {
        return Err(LibError::new("A file from a bridge names its bridge, room and address"));
    }
    let max = param(parameters, "maxBytes")
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|max| *max > 0)
        .unwrap_or(DEFAULT_MEDIA_BYTES);
    let row = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(&bridge_id))
        .disable_authz()
        .one()?
        .ok_or_else(|| LibError::new(format!("Chat bridge {bridge_id} not found")))?;
    let info = bridge_info(&row);
    let adapter = adapter_of(&factory, facade, &info)
        .ok_or_else(|| LibError::new(format!("No adapter for bridge {bridge_id}")))?;
    // the bridge's files of a day, at most channels@inbound-media-bytes-per-day: files from outside senders are no one's
    // upload, so no user's quota counts them (SEC-COM-91); past it a file is named as not received
    let day_quota = day_quota();
    let day_left = if day_quota > 0 {
        let used = media_day_bytes(facade, &bridge_id)?;
        if used >= day_quota {
            tracing::warn!(
                "chat bridge {bridge_id}: its files of today are past {day_quota} bytes; a file is not fetched"
            );
            return not_fetched(format!("the bridge's files of today are past {day_quota} bytes"));
        }
        Some(day_quota - used)
    } else {
        None
    };
    let max = day_left.map_or(max, |left| max.min(left));
    let fetched = match std::panic::catch_unwind(AssertUnwindSafe(|| adapter.fetch_media(&info, &url, max))) {
        Ok(Ok(fetched)) => fetched,
        Ok(Err(error)) => return not_fetched(error),
        Err(_) => return not_fetched("the adapter failed".to_string()),
    };
    if u64::try_from(fetched.bytes.len()).unwrap_or(u64::MAX) > max {
        return not_fetched(format!("it is over {max} bytes"));
    }
    let content_type = safe_type(
        param(parameters, "contentType")
            .as_deref()
            .or(fetched.content_type.as_deref()),
    );
    let file_name = safe_name(param(parameters, "fileName").as_deref(), &content_type);
    let place = format!("room {room}");
    let bridge = format!("chat bridge {bridge_id}");
    let file = malware::Incoming {
        name: &file_name,
        place: &place,
        giver: malware::Giver::Stranger(&bridge),
    };
    if let Err(refused) = malware::take(&file, fetched.bytes.len() as u64, &mut fetched.bytes.as_slice()) {
        return not_kept(refused.message());
    }
    super::force_new(facade, "moqui.chat.ChatAttachment", || {
        keep_media(
            &factory,
            facade,
            (&bridge_id, &room),
            &fetched.bytes,
            (&file_name, &content_type),
            day_left,
        )
    })
}

fn not_kept(why: &str) -> Result<BTreeMap<String, Value>, LibError> {
    Ok(BTreeMap::from([("error".to_string(), Value::string(why))]))
}

fn not_fetched(error: String) -> Result<BTreeMap<String, Value>, LibError> {
    Ok(BTreeMap::from([(
        "error".to_string(),
        Value::string(format!("The file was not fetched: {error}")),
    )]))
}

/// Keep `bytes` of a message from bridge `bridge_id` as a `ChatAttachment` of `room`, in the transaction in place:
/// `store#BridgeMedia`'s answer. `day_left` is what the bridge's files may still take today, none for no limit.
fn keep_media(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    (bridge_id, room): (&str, &str),
    bytes: &[u8],
    (file_name, content_type): (&str, &str),
    day_left: Option<u64>,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut attachment = facade.make_value("moqui.chat.ChatAttachment")?;
    attachment.set_sequenced_id_primary(facade)?;
    let id = text_of(&attachment, "chatAttachmentId").unwrap_or_default();
    let root = Some(crate::context::conf_env::setting("chat@attachment-root"))
        .filter(|root| !root.trim().is_empty())
        .unwrap_or_else(|| "dbresource://chat".to_string());
    let location = format!("{}/{room}/{id}/{file_name}", root.trim_end_matches('/'));
    let day_quota = day_quota();
    // A concurrent fetch can spend the last bytes while this one is in flight.
    let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    let when = now_millis();
    if day_left.is_some()
        && !adjust_media(
            facade,
            bridge_id,
            when,
            size,
            Some(i64::try_from(day_quota).unwrap_or(i64::MAX)),
        )?
    {
        return not_fetched(format!("the bridge's files of today are past {day_quota} bytes"));
    }
    if let Err(error) = factory.resource().write_bytes(&location, bytes) {
        if day_left.is_some() {
            if let Err(release) = adjust_media(facade, bridge_id, when, -size, None) {
                tracing::error!("chat bridge {bridge_id}: its file reservation was not released: {release}");
            }
        }
        return Err(LibError::new(format!("The file was not kept: {}", error.message())));
    }
    attachment.set("chatRoomId", Value::string(room));
    attachment.set("location", Value::string(&location));
    attachment.set("fileName", Value::string(file_name));
    attachment.set("contentType", Value::string(content_type));
    attachment.set("fileSize", Value::I64(size));
    attachment.set("uploadedDate", stamp(now_millis()));
    attachment.create(facade)?;
    // a HEIC photo gets a JPEG rendition for the room to show (plans/archive/Media.md §2.1), once its row is kept; a bridged
    // room is never an encrypted one, whose files only the browsers read. Its bytes count against the bridge's day
    // (channels@inbound-media-bytes-per-day) when that is set, and against nothing else: a bridge's file is no user's
    // upload. One that is not made leaves the file as it came.
    if crate::service::chat_rendition::wants_rendition(file_name, content_type) {
        let left = day_left.map(|left| left.saturating_sub(u64::try_from(size).unwrap_or(u64::MAX)));
        if let Some(made) = crate::service::chat_rendition::make_rendition(bytes, room, &id, file_name, left) {
            let made_size = i64::try_from(made.size).unwrap_or(i64::MAX);
            attachment.set("renditionLocation", Value::string(&made.location));
            attachment.set("renditionSize", Value::I64(made_size));
            match attachment.update(facade) {
                Ok(_) if day_left.is_some() => count_media_day(facade, bridge_id, made_size),
                Ok(_) => {}
                Err(error) => {
                    tracing::error!("chat bridge {bridge_id}: file {id}'s rendition was not recorded: {error}");
                    crate::service::chat_rendition::remove_rendition(&made.location);
                }
            }
        }
    }
    // a sound's or a video's length, waveform and poster, and for AMR or 3GP a variant a browser plays (plans/archive/Media.md
    // §2.5, docs/interfaces/SMS.md), made by moqui-host's chat media once the message is kept, so its transaction never
    // waits on the media helper; counted against the bridge's day as the rendition is
    if crate::service::chat_rendition::wants_media(file_name, content_type) {
        register_attachment_media(&id, bridge_id);
    }
    Ok(BTreeMap::from([
        ("chatAttachmentId".to_string(), Value::string(id)),
        ("fileName".to_string(), Value::string(file_name)),
        ("contentType".to_string(), Value::string(content_type)),
        ("fileSize".to_string(), Value::I64(size)),
    ]))
}

/// `make#AttachmentMedia` of bridged file `id` registered to run once the transaction commits, as the framework's own
/// work (authorization off); nothing where its Rust function is not linked (a build with no moqui-host: the service is
/// defined in ChatServices.xml either way, so its registration is what tells). One not registered is logged and the
/// file stays as it came.
fn register_attachment_media(id: &str, bridge_id: &str) {
    const MAKE: &str = "org.moqui.chat.ChatServices.make#AttachmentMedia";
    if crate::service::rust_services::get("moqui_host::chat_media::make_attachment_media").is_none() {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let parameters = BTreeMap::from([
        ("chatAttachmentId".to_string(), Value::string(id)),
        ("chatBridgeId".to_string(), Value::string(bridge_id)),
    ]);
    if let Err(error) = crate::service::call::register_on_end(MAKE, &parameters, crate::service::OnEnd::Commit) {
        tracing::warn!("chat bridge {bridge_id}: file {id}'s media were not asked for: {error}");
    }
}

// ---- send#BridgeDirect ----

/// `send#BridgeDirect`: one message straight to bridge `chatBridgeId`'s adapter, to `externalRoomId`, outside any room:
/// `text`, `idempotencyKey` (made when empty), `senderUserId`, `rcsOnly`. `rich` (plans/archive/Comms-Messaging2.md §1) is
/// checked by `ChatRichServices.normalize#Rich` as an app's (its own postbacks and template) with no files, so no
/// pictures; its text form is then the text, as a room's rich message's is. No delivery row is kept and nothing is tried
/// again; the caller checked what the network's rules need. Out: outcome (accepted, retry, failed, uncertain),
/// remoteEventId, reasonCode, error.
fn send_bridge_direct(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let answer = |outcome: &str, remote: Option<String>, reason: Option<&str>, error: Option<String>| {
        let text = |value: Option<String>| value.map_or(Value::Null, Value::string);
        Ok(BTreeMap::from([
            ("outcome".to_string(), Value::string(outcome)),
            ("remoteEventId".to_string(), text(remote)),
            ("reasonCode".to_string(), text(reason.map(str::to_string))),
            ("error".to_string(), text(error)),
        ]))
    };
    // a rich message: checked and cleaned as an app's, its text form the text (no files: a direct send has no room),
    // refused before anything of the bridge is asked
    let mut text = parameters
        .get("text")
        .filter(|value| !is_empty(value))
        .map(to_plain_string);
    let mut rich = None;
    if let Some(given) = parameters.get("rich").filter(|value| !is_empty(value)) {
        match normalize_rich(given) {
            Ok((clean, fallback)) => {
                rich = Some(clean);
                text = Some(fallback);
            }
            Err((reason, error)) => return answer("failed", None, Some(&reason), Some(error)),
        }
    }
    let Some(row) = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(&bridge_id))
        .disable_authz()
        .one()?
    else {
        return answer(
            "failed",
            None,
            Some("unknownBridge"),
            Some("Unknown chat bridge".to_string()),
        );
    };
    if super::is_stopped(&factory, facade, &row) {
        return answer(
            "failed",
            None,
            Some("bridgeDisabled"),
            Some("The chat bridge is disabled".to_string()),
        );
    }
    let info = bridge_info(&row);
    let Some(adapter) = adapter_of(&factory, facade, &info) else {
        return answer(
            "failed",
            None,
            Some("noAdapter"),
            Some(format!("No chat bridge adapter for {bridge_id} in this build")),
        );
    };
    let rcs_only = match parameters.get("rcsOnly") {
        Some(Value::Bool(only)) => Some(*only),
        Some(value) if !is_empty(value) => match to_plain_string(value).as_str() {
            "true" | "Y" => Some(true),
            "false" | "N" => Some(false),
            _ => None,
        },
        _ => None,
    };
    let key = param(parameters, "idempotencyKey").unwrap_or_else(|| {
        let mut bytes = [0u8; 12];
        getrandom::fill(&mut bytes).expect("the system random source works");
        format!(
            "moqui-direct:{}",
            bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>()
        )
    });
    let request = DeliveryRequest {
        chat_bridge_delivery_id: String::new(),
        idempotency_key: key,
        chat_room_id: String::new(),
        event_seq: 0,
        external_room_id: param(parameters, "externalRoomId").unwrap_or_default(),
        external_thread_id: None,
        kind: DeliveryKind::Message,
        text,
        html: None,
        sender_name: None,
        sender_user_id: param(parameters, "senderUserId"),
        origin_network: None,
        relay_mark: None,
        attachments: Vec::new(),
        target_remote_id: None,
        reply_to_remote_id: None,
        reaction_key: None,
        rich,
        location: None,
        text_form: None,
        poll: None,
        rcs_only,
        attempt: 1,
    };
    match std::panic::catch_unwind(AssertUnwindSafe(|| adapter.deliver(&info, &request))) {
        Ok(DeliveryOutcome::Accepted { remote_event_id }) => answer("accepted", Some(remote_event_id), None, None),
        Ok(DeliveryOutcome::Retry { error, .. } | DeliveryOutcome::Wait { error, .. }) => {
            answer("retry", None, Some("retry"), Some(error))
        }
        Ok(DeliveryOutcome::Failed { reason_code, error }) => answer("failed", None, Some(&reason_code), Some(error)),
        Ok(DeliveryOutcome::Uncertain { error }) => answer("uncertain", None, Some("uncertain"), Some(error)),
        Err(_) => answer(
            "uncertain",
            None,
            Some("uncertain"),
            Some("the adapter failed while it sent".to_string()),
        ),
    }
}

/// A direct send's `rich`, by `ChatRichServices.normalize#Rich` as an app's with no files: the clean rich message and its
/// text form, or the reason code and the error of its refusal (the refusal's errors taken, so the caller sees an
/// outcome, as for any other failed send).
fn normalize_rich(given: &Value) -> Result<(serde_json::Value, String), (String, String)> {
    let parameters = BTreeMap::from([
        ("rich".to_string(), given.clone()),
        ("attachmentTypeList".to_string(), Value::List(Vec::new())),
        ("allowProviderContent".to_string(), Value::Bool(true)),
    ]);
    let mark = crate::context::ExecutionContext::with_current(|ec| ec.message().error_mark());
    let result = crate::service::call::sync_with(
        "org.moqui.chat.ChatRichServices.normalize#Rich",
        &parameters,
        // it reads nothing: outside the caller's transaction, so its refusal marks none for rollback
        &crate::service::call::CallOptions {
            ignore_transaction: Some(true),
            ..crate::service::call::CallOptions::default()
        },
    );
    let errors: Vec<String> = mark
        .and_then(|mark| crate::context::ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    let out = match result {
        Ok(out) => out,
        Err(error) => return Err(("badRich".to_string(), error.to_string())),
    };
    let reason = out
        .get("reasonCode")
        .filter(|value| !is_empty(value))
        .map(to_plain_string);
    let clean = out.get("rich").filter(|value| !is_empty(value));
    let fallback = out
        .get("fallbackText")
        .filter(|value| !is_empty(value))
        .map(to_plain_string);
    match (errors.is_empty(), reason, clean, fallback) {
        (true, None, Some(clean), Some(fallback)) => Ok((moqui_lib::json::to_json(clean), fallback)),
        (_, reason, ..) => Err((
            reason.unwrap_or_else(|| "badRich".to_string()),
            if errors.is_empty() {
                "The rich message was refused".to_string()
            } else {
                errors.join("; ")
            },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{media_token_valid, media_url, public_url_of, safe_name, safe_type};

    /// The URL a network signed: the bridge's webhookUrl as it is, else the public base with the path and query as
    /// received (query kept, for a network that signs it).
    #[test]
    fn a_webhooks_public_url_is_the_configured_one_else_the_base_and_its_path() {
        let path = "/channels/B1/webhook?x=1&y=two";
        assert_eq!(
            public_url_of(None, Some("https://edge.example"), path).as_deref(),
            Some("https://edge.example/channels/B1/webhook?x=1&y=two")
        );
        assert_eq!(
            public_url_of(
                Some(" https://hooks.example/sms/B1 "),
                Some("https://edge.example"),
                path
            )
            .as_deref(),
            Some("https://hooks.example/sms/B1")
        );
        assert_eq!(public_url_of(Some(""), None, path), None);
        assert_eq!(
            public_url_of(None, Some("https://edge.example"), "channels/B1/webhook").as_deref(),
            Some("https://edge.example/channels/B1/webhook")
        );
    }

    #[test]
    fn a_file_address_is_signed_for_its_bridge_and_runs_out() {
        moqui_lib::env::set_property("moqui_conf__channels__public_url", "https://example.test/");
        moqui_lib::env::set_property("moqui_conf__channels__media_key", "a-test-key");
        moqui_lib::env::set_property("moqui_conf__channels__media_minutes", "10");
        let url = media_url("B1", "100200", 1_000).unwrap();
        let token = url.rsplit('/').next().unwrap();
        assert!(url.starts_with("https://example.test/channels/B1/media/100200."));
        assert_eq!(media_token_valid("B1", token, 2_000).as_deref(), Some("100200"));
        // another bridge, after it runs out, a changed attachment or signature
        assert!(media_token_valid("B2", token, 2_000).is_none());
        assert!(media_token_valid("B1", token, 1_000 + 10 * 60_000 + 1).is_none());
        assert!(media_token_valid("B1", &token.replacen("100200", "100201", 1), 2_000).is_none());
        assert!(media_token_valid("B1", &format!("{token}x"), 2_000).is_none());
        assert!(media_token_valid("B1", "../x.1.2", 2_000).is_none());
    }

    /// Under a keyring (plans/archive/Sealed-Secrets.md §3.11) a file address is signed by the `channels-media` purpose: one
    /// made before a rotation still works for its life, and after an emergency rotation it does not.
    #[test]
    fn a_file_address_outlives_a_rotation_and_not_an_emergency() {
        use crate::seal::keyring::{rotate, with_test_ring, CHANNELS_MEDIA};
        let dir = std::env::temp_dir().join(format!("moqui-channels-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keeper = crate::seal::Keeper::open(
            &crate::seal::file::path_in(&dir),
            crate::seal::SealConf::with_purpose("dev"),
        )
        .unwrap();
        keeper.start(crate::seal::Mode::Unattended).unwrap();
        let keeper = std::sync::Arc::new(keeper);
        let facade = crate::testing::open();
        moqui_lib::env::set_property("moqui_conf__channels__public_url", "https://example.test/");
        moqui_lib::env::set_property("moqui_conf__channels__media_minutes", "10");
        with_test_ring(std::sync::Arc::clone(&keeper), facade.clone(), || {
            let url = media_url("B1", "300400", 1_000).unwrap();
            let token = url.rsplit('/').next().unwrap().to_string();
            assert_eq!(media_token_valid("B1", &token, 2_000).as_deref(), Some("300400"));
            rotate(&keeper, &facade, CHANNELS_MEDIA, false).unwrap();
            assert_eq!(media_token_valid("B1", &token, 2_000).as_deref(), Some("300400"));
            rotate(&keeper, &facade, CHANNELS_MEDIA, true).unwrap();
            assert!(media_token_valid("B1", &token, 2_000).is_none());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_a_network_is_never_kept_as_a_page() {
        assert_eq!(safe_type(Some("image/jpeg; q=1")), "image/jpeg");
        assert_eq!(safe_type(Some("video/mp4")), "video/mp4");
        assert_eq!(safe_type(Some("text/html")), "application/octet-stream");
        assert_eq!(safe_type(Some("image/svg+xml")), "application/octet-stream");
        assert_eq!(safe_type(Some("audio/")), "application/octet-stream");
        assert_eq!(safe_type(None), "application/octet-stream");
        assert_eq!(
            safe_name(Some("https://x/y/photo.jpg?sig=1"), "image/jpeg"),
            "photo.jpg"
        );
        assert_eq!(safe_name(Some(".."), "image/png"), "file.png");
        assert_eq!(safe_name(None, "text/plain"), "file.txt");
    }
}
